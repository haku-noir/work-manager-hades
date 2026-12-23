//! 控え（docs/detail.md 12章）。SQLiteの控えの機能で、読むだけの別の接続から写し、壊れていないことと件数を
//! 確かめてから、決まった名前にする。どれも、鍵を持って行う。

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::Instant;

use rusqlite::backup::{Backup as Copy, StepResult};
use rusqlite::config::DbConfig;
use rusqlite::{Connection, OpenFlags, Transaction, TransactionBehavior};
use serde_json::{Value, json};
use wmh_rules::ids::{ActorId, Time, Ulid};
use wmh_rules::{Request, Special, authorize};

use crate::codec::{broken, number, optional_ulid, ulid};
use crate::lock::Lock;
use crate::notes::{self, FOLDER};
use crate::request::{Key, Record};
use crate::schema::OBJECTS;
use crate::store::{check_mark, configure, connect, read_header, set_journal_mode, sync_folder};
use crate::{ChangeError, DbView, Input, Position, Store, StoreError};

/// 控えの名前の初めと終わり。間は、PCの時刻の `年月日-時分`
const HEAD: &str = "wmh-";
const TAIL: &str = ".sqlite3";
/// ほかの場所に書く、控えの後の記録の名前の終わり。前は、組にする控えと同じ
const RECORD: &str = ".notes.jsonl";
/// 作っている途中の控えの名前の初め。後にIDが続く
const MAKING: &str = "making-";
/// 自動では消さない日数と、各月の最初の1個を残す月の数
const DAYS: i64 = 30;
const MONTHS: i64 = 12;

/// 一つの控え
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Backup {
    pub id: Ulid,
    pub at: Time,
    /// 作り手。自動で作ったものは `None`
    pub by: Option<ActorId>,
    /// データの根元の領域から見た場所か、頼まれた場所の下のファイル
    pub place: String,
    pub schema: u32,
    pub position: Position,
    /// 対象の数
    pub objects: u64,
}

/// 控えの一覧
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Backups {
    /// 新しい順。真は、その控えより後の記録が、途切れずにそろっている
    pub items: Vec<(Backup, bool)>,
    /// 起きたままの困りごと。今のDBが読めなければ、空
    pub troubles: Vec<(Trouble, Time)>,
}

/// 控えの場所で起きた、返事では知らせていないこと。約束に記号ができたら、[`Trouble::told`] から知らせる
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trouble {
    /// 自動の控えを作れなかった。次の変更で、また試す。作れたら消える
    BackupFailed,
    /// 控えの後の記録が失われていたので、新しく始めた。残すのは、最後のものだけ
    NotesRestarted,
}

impl Trouble {
    const ALL: [Self; 2] = [Self::BackupFailed, Self::NotesRestarted];

    pub fn name(self) -> &'static str {
        match self {
            Self::BackupFailed => "backup_failed",
            Self::NotesRestarted => "backup_note_restarted",
        }
    }

    /// 起きたことを残す。どちらも、ここだけを通る
    pub(crate) fn told(self, tx: &Transaction, at: Time) -> Result<(), StoreError> {
        let sql = "INSERT INTO troubles(code, at) VALUES (?1, ?2)
                   ON CONFLICT(code) DO UPDATE SET at = ?2";
        tx.execute(sql, (self.name(), number(at.0)?))?;
        Ok(())
    }

    fn solved(self, tx: &Transaction) -> Result<(), StoreError> {
        tx.execute("DELETE FROM troubles WHERE code = ?1", [self.name()])?;
        Ok(())
    }

    fn all(tx: &Transaction) -> Result<Vec<(Self, Time)>, StoreError> {
        let sql = "SELECT code, at FROM troubles ORDER BY code";
        DbView(tx).all(sql, [], |row| {
            let (code, at): (String, i64) = (row.get("code")?, row.get("at")?);
            let own = Self::ALL.into_iter().find(|own| own.name() == code);
            let at = at.try_into().map_err(|_| broken())?;
            Ok((own.ok_or_else(broken)?, Time(at)))
        })
    }
}

/// PCの時刻の暦での、日と月の通し番号と、名前に使う日時
pub(crate) struct Local {
    pub day: i64,
    pub month: i64,
    pub stamp: String,
}

impl Local {
    pub fn of(conn: &Connection, at: Time) -> Result<Self, StoreError> {
        let sql = "WITH own(at) AS (SELECT datetime(?1 / 1000, 'unixepoch', 'localtime'))
             SELECT unixepoch(date(at)) / 86400,
                    strftime('%Y', at) * 12 + strftime('%m', at), strftime('%Y%m%d-%H%M', at)
             FROM own";
        let read = |row: &rusqlite::Row| {
            Ok(Self {
                day: row.get(0)?,
                month: row.get(1)?,
                stamp: row.get(2)?,
            })
        };
        Ok(conn.query_row(sql, [number(at.0)?], read)?)
    }
}

/// 残すかを決めるための、控えの様子
pub(crate) struct Kept {
    pub by: Option<ActorId>,
    pub at: Time,
    pub day: i64,
    pub month: i64,
    /// 開いて、中の印を読めたか
    pub readable: bool,
}

/// 消してよい控えの番号（WMH-42）。作ってから30日の間のものと、作り手ごとの、今の月を含む12か月の各月の
/// 最初の1個を残す。同じ時刻に並んで最初が決まらなければ、どれも残す。読めない控えは、読めるものの代わりに
/// 数えない
pub(crate) fn expired(all: &[Kept], now: &Local) -> Vec<usize> {
    let mut first: BTreeMap<_, Time> = BTreeMap::new();
    for own in all {
        for group in [Some(false), own.readable.then_some(true)]
            .into_iter()
            .flatten()
        {
            let least = first.entry((own.by, own.month, group)).or_insert(own.at);
            *least = own.at.min(*least);
        }
    }
    let kept = |own: &Kept| {
        let firsts = [false, true].map(|group| first.get(&(own.by, own.month, group)));
        now.day - own.day <= DAYS
            || now.month - own.month < MONTHS && firsts.contains(&Some(&own.at))
    };
    let gone = all.iter().enumerate().filter(|(_, own)| !kept(own));
    gone.map(|(at, _)| at).collect()
}

/// 自分が作ったファイル。最後まで進まなければ消す
#[derive(Default)]
struct Made(Vec<PathBuf>);

impl Made {
    /// 今あるファイルには触れず、新しく作る
    fn create(&mut self, path: &Path) -> Result<(), StoreError> {
        File::create_new(path)?;
        self.0.push(path.to_owned());
        Ok(())
    }
}

impl Drop for Made {
    fn drop(&mut self) {
        for path in &self.0 {
            remove_whole(path);
        }
    }
}

/// DBのファイルと、SQLiteが隣に作るファイルを消す。消せなければ、次に任せる
fn remove_whole(path: &Path) {
    for end in ["", "-journal", "-wal", "-shm"] {
        let _ = fs::remove_file(beside(path, end));
    }
}

fn beside(path: &Path, end: &str) -> PathBuf {
    let mut own = path.as_os_str().to_owned();
    own.push(end);
    own.into()
}

fn unavailable(why: &str) -> StoreError {
    StoreError::Unavailable(why.into())
}

/// 時刻と乱数から作るID
fn new_id(at: Time) -> Result<Ulid, StoreError> {
    let random = notes::random_id()?.bits() & ((1 << 80) - 1);
    Ok(Ulid::from_bits(
        u128::from(at.0 & 0xffff_ffff_ffff) << 80 | random,
    ))
}

/// 控えが壊れていないかを調べて、見つけたことを返す
fn problems(conn: &Connection, own: &Backup) -> Result<Vec<String>, StoreError> {
    let mut all = Vec::new();
    let check: String = conn.query_row("PRAGMA integrity_check(1)", [], |row| row.get(0))?;
    if check != "ok" {
        all.push("ファイルの中が壊れている".into());
    }
    if conn.prepare("PRAGMA foreign_key_check")?.exists([])? {
        all.push("指す先のない行がある".into());
    }
    if count(conn)? != own.objects {
        all.push("対象の数が、作ったときと違う".into());
    }
    Ok(all)
}

/// 対象の数
fn count(conn: &Connection) -> Result<u64, StoreError> {
    let mut sum = 0;
    for table in OBJECTS {
        let sql = format!("SELECT count(*) FROM {table}");
        sum += conn.query_row(&sql, [], |row| row.get::<_, i64>(0))?;
    }
    u64::try_from(sum).map_err(|_| broken())
}

/// 控えのファイルを、変えずに開く
fn open(path: &Path) -> Result<Connection, StoreError> {
    check_mark(&read_header(path)?)?;
    connect(path, OpenFlags::SQLITE_OPEN_READ_ONLY, Instant::now())
}

/// 控えの中の印と、控えが覚えている、記録の最後の行
fn describe(conn: &Connection, place: String) -> Result<(Backup, Option<String>), StoreError> {
    let view = DbView(conn);
    let sql = "SELECT id, at, by_actor, objects, (SELECT sum FROM notes) AS seen FROM backup_info";
    let found = view.all(sql, [], |row| {
        let unsigned = |name| u64::try_from(row.get::<_, i64>(name)?).map_err(|_| broken());
        let own = Backup {
            id: ulid(row, "id")?,
            at: Time(unsigned("at")?),
            by: optional_ulid(row, "by_actor")?.map(ActorId),
            place: place.clone(),
            schema: conn.pragma_query_value(None, "user_version", |row| row.get(0))?,
            position: view.position()?,
            objects: unsigned("objects")?,
        };
        Ok((own, row.get("seen")?))
    });
    found?.into_iter().next().ok_or_else(broken)
}

/// 記録の行に残した控え。ファイルが読めなくても、何の控えかが分かる
fn from_note(own: &Value) -> Option<Backup> {
    let id = |name: &str| Ulid::parse(own[name].as_str()?);
    Some(Backup {
        id: id("id")?,
        at: Time(own["at"].as_u64()?),
        by: id("by").map(ActorId),
        place: format!("{FOLDER}/{}", own["file"].as_str()?),
        schema: own["schema"].as_u64()?.try_into().ok()?,
        position: Position::parse(own["position"].as_str()?)?,
        objects: own["objects"].as_u64()?,
    })
}

/// 見つけた控えのファイル
struct Found {
    path: PathBuf,
    backup: Backup,
    /// 覚えている、記録の最後の行。読めなければ `None`
    seen: Option<String>,
    readable: bool,
}

/// これから作る控え
struct Making<'a> {
    tx: &'a Transaction<'a>,
    at: Time,
    by: Option<ActorId>,
    deadline: Instant,
}

impl Store {
    fn backups_folder(&self) -> PathBuf {
        self.folder.join(FOLDER)
    }

    /// 変更の前に、その日の控えがまだなければ作る。作れなくても、変更は止めない。`tx` は、書き始める前の、
    /// 書き込みの権利を持つ変更
    pub(crate) fn back_up_daily(
        &self,
        tx: &Transaction,
        at: Time,
        deadline: Instant,
    ) -> Result<(), StoreError> {
        let made = Local::of(tx, at).and_then(|now| {
            let today = format!("{HEAD}{}", &now.stamp[..now.stamp.len() - 4]);
            let known = self.backup_names()?;
            if known.iter().any(|name| name.starts_with(&today)) {
                return Ok(());
            }
            let by = None;
            let making = Making {
                tx,
                at,
                by,
                deadline,
            };
            self.make_here(&making, &now).map(drop)
        });
        match made {
            Ok(()) => Ok(()),
            Err(_) => Trouble::BackupFailed.told(tx, at),
        }
    }

    /// 控えを作る。`to` があれば、決まった場所でなく、そのフォルダに、控えの後の記録と一緒に書く。
    ///
    /// 同じ操作の再送には、最初の返事を返す。返事を残すのは、すべてがそろった後だけ
    pub fn back_up(
        &self,
        request: &Request,
        input: &Input,
        to: Option<&str>,
    ) -> Result<Backup, ChangeError> {
        let deadline = self.deadline();
        if !fs::exists(&self.folder).map_err(StoreError::from)? {
            return Err(StoreError::Missing.into());
        }
        let _lock = Lock::acquire(&self.folder.join("lock"), deadline)?;
        let mut conn = self.open_to_write(deadline)?;
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(StoreError::from)?;
        let (view, op) = (DbView(&tx), request.op);
        let key = Key::of(&view, request, input);
        if let Some(record) = Record::find(&tx, op)? {
            let own = serde_json::from_str(record.reply(&key?)?).ok();
            let own = own.and_then(|own: Value| from_note(&own["backup"]));
            return Ok(placed(own.ok_or_else(broken)?, to));
        }
        let special = match to {
            Some(_) => Special::BackupElsewhere,
            None => Special::Backup,
        };
        let by = authorize(&view, &request.given, request.decided_by, special)?;
        let key = key?;
        let making = Making {
            tx: &tx,
            at: request.at,
            by: Some(by.id),
            deadline,
        };
        let now = Local::of(&tx, request.at)?;
        self.remove_unfinished_copies();
        let own = match to {
            Some(to) => self.make_elsewhere(&making, &now, Path::new(to))?,
            None => self.make_here(&making, &now)?,
        };
        let reply = json!({"backup": to_note(&own)}).to_string();
        tx.execute(
            "INSERT INTO requests(op_id, who, input, reply) VALUES (?1, ?2, ?3, ?4)",
            (op.0.to_string(), key.who, key.input, reply),
        )
        .map_err(StoreError::from)?;
        tx.commit().map_err(StoreError::from)?;
        Ok(placed(own, to))
    }

    /// 決まった場所に作り、確かめた後で、古いものを消す
    fn make_here(&self, making: &Making, now: &Local) -> Result<Backup, StoreError> {
        let folder = self.backups_folder();
        fs::create_dir_all(&folder)?;
        self.remove_unfinished_backups()?;
        let id = new_id(making.at)?;
        let part = folder.join(format!("{MAKING}{id}{TAIL}"));
        let mut made = Made::default();
        made.create(&part)?;
        #[cfg(test)]
        crate::stop::at("backup:created");
        let conn = self.copy(&part, making.deadline)?;
        let name = free_name(&folder, &now.stamp, |_| true)?;
        let own = mark(&conn, id, making, &name)?;
        #[cfg(test)]
        crate::stop::at("backup:copied");
        // 書けなくても、控えは使える。控えが覚えている行は、写したときのまま
        let line = to_note(&own).to_string();
        if notes::write(making.tx, &self.folder, making.at, 0, &[line])? {
            notes::remember(making.tx, &conn)?;
        }
        finish(conn, &part, &own)?;
        #[cfg(test)]
        crate::stop::at("backup:checked");
        fs::rename(&part, folder.join(&name))?;
        made.0.clear();
        sync_folder(&folder)?;
        sync_folder(&self.folder)?;
        #[cfg(test)]
        crate::stop::at("backup:placed");
        Trouble::BackupFailed.solved(making.tx)?;
        // 消せなくても、控えはできている。次に作るときに、また消す
        let _ = self.prune(making.tx, now);
        #[cfg(test)]
        crate::stop::at("backup:pruned");
        Ok(own)
    }

    /// ほかの場所に、控えの後の記録と組にして書く。途中で止まると、書きかけにも本文が残るので、場所を先に
    /// 記録する。記録が先に決まった名前になるので、控えがあれば、記録もある
    fn make_elsewhere(
        &self,
        making: &Making,
        now: &Local,
        to: &Path,
    ) -> Result<Backup, StoreError> {
        let to = std::path::absolute(to)?;
        if !to.is_dir() {
            return Err(unavailable("控えを書く場所に、フォルダがない"));
        }
        if fs::canonicalize(&to)?.starts_with(fs::canonicalize(&self.folder)?) {
            return Err(unavailable("DBのフォルダの中は、ほかの場所にならない"));
        }
        let id = new_id(making.at)?;
        let name = free_name(&to, &now.stamp, |name| {
            matches!(fs::exists(to.join(paired(name))), Ok(false))
        })?;
        let (whole, record) = (to.join(&name), to.join(paired(&name)));
        let [part, record_part] = [&whole, &record].map(|own| beside(own, &format!(".{id}.part")));
        let line = json!({"kind": "copy", "id": id.to_string(), "at": number(making.at.0)?,
                          "by": making.by.map(|own| own.0.to_string()),
                          "place": whole.to_string_lossy()});
        if !notes::write(making.tx, &self.folder, making.at, 0, &[line.to_string()])? {
            return Err(unavailable(
                "ほかの場所へ書くことを、控えの場所に記録できない",
            ));
        }
        #[cfg(test)]
        crate::stop::at("copy:told");
        let mut made = Made::default();
        for path in [&record, &whole, &record_part, &part] {
            made.create(path)?;
        }
        #[cfg(test)]
        crate::stop::at("copy:created");
        let conn = self.copy(&part, making.deadline)?;
        let own = mark(&conn, id, making, &name)?;
        notes::remember(making.tx, &conn)?;
        finish(conn, &part, &own)?;
        notes::copy(&self.folder, making.at, &record_part)?;
        #[cfg(test)]
        crate::stop::at("copy:checked");
        fs::rename(&record_part, &record)?;
        #[cfg(test)]
        crate::stop::at("copy:half");
        fs::rename(&part, &whole)?;
        made.0.clear();
        sync_folder(&to)?;
        #[cfg(test)]
        crate::stop::at("copy:placed");
        // 書けなくても、写しはそろっている。次に片付けるときに、もう一度見るだけ
        let line = json!({"kind": "copied", "id": id.to_string()}).to_string();
        notes::write(making.tx, &self.folder, making.at, 0, &[line])?;
        Ok(own)
    }

    /// 今のDBの、確定した内容を写す。書いている接続からは写せないので、読むだけの別の接続を使う
    fn copy(&self, to: &Path, deadline: Instant) -> Result<Connection, StoreError> {
        let from = connect(&self.db, OpenFlags::SQLITE_OPEN_READ_ONLY, deadline)?;
        from.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)?;
        let mut conn = connect(to, OpenFlags::SQLITE_OPEN_READ_WRITE, deadline)?;
        if Copy::new(&from, &mut conn)?.step(-1)? != StepResult::Done {
            return Err(StoreError::Busy);
        }
        configure(&conn)?;
        // 一つのファイルだけで完結させる
        set_journal_mode(&conn, "delete")?;
        Ok(conn)
    }

    /// 決まった場所にある、控えの名前
    fn backup_names(&self) -> Result<Vec<String>, StoreError> {
        let all = match fs::read_dir(self.backups_folder()) {
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
            all => all?,
        };
        let mut names = Vec::new();
        for entry in all {
            let name = entry?.file_name().into_string().unwrap_or_default();
            if name.starts_with(HEAD) && name.ends_with(TAIL) {
                names.push(name);
            }
        }
        names.sort();
        Ok(names)
    }

    /// ほかの場所に書いている途中で止まったものを消す。触れるのは、先に記録した名前のうち、中身から自分が
    /// 作ったと分かるものだけ。場所が今なければ、次に任せる
    fn remove_unfinished_copies(&self) {
        let lines = notes::read(&self.folder).unwrap_or_default().bodies();
        let of = |kind: &'static str| lines.iter().filter(move |own| own["kind"] == kind);
        for own in of("copy") {
            let (Some(id), Some(place)) = (own["id"].as_str(), own["place"].as_str()) else {
                continue;
            };
            if of("copied").any(|done| done["id"] == id) {
                continue;
            }
            let (whole, name) = (PathBuf::from(place), place.trim_end_matches(TAIL));
            let record = PathBuf::from(format!("{name}{RECORD}"));
            for path in [&whole, &record] {
                remove_whole(&beside(path, &format!(".{id}.part")));
            }
            let empty = |path: &Path| fs::metadata(path).is_ok_and(|own| own.len() == 0);
            let told = |path: &Path| fs::read_to_string(path).is_ok_and(|own| own.contains(id));
            // 控えの方が空なら、記録の方も、まだ組になっていない
            if empty(&record) || empty(&whole) && told(&record) {
                let _ = fs::remove_file(&record);
            }
            if empty(&whole) {
                let _ = fs::remove_file(&whole);
            }
        }
    }

    /// 途中で落ちた、作りかけの控えを消す
    fn remove_unfinished_backups(&self) -> Result<(), StoreError> {
        for entry in fs::read_dir(self.backups_folder())? {
            let entry = entry?;
            let name = entry.file_name();
            let ours = name.to_str().and_then(|name| {
                let (id, end) = name.strip_prefix(MAKING)?.split_at_checked(26)?;
                let end = end.strip_prefix(TAIL)?;
                Ulid::parse(id)?;
                ["", "-journal", "-wal", "-shm"]
                    .contains(&end)
                    .then_some(())
            });
            if ours.is_some() {
                fs::remove_file(entry.path())?;
            }
        }
        Ok(())
    }

    /// 控えのファイルのすべて。読めないものは、記録の行から補う。何の控えか分からないものは返さない
    fn found(&self, lines: &[Value]) -> Result<Vec<Found>, StoreError> {
        let mut all = Vec::new();
        for name in self.backup_names()? {
            let (path, place) = (
                self.backups_folder().join(&name),
                format!("{FOLDER}/{name}"),
            );
            let own = open(&path).and_then(|conn| describe(&conn, place));
            let noted = || {
                let mut all = lines.iter().rev();
                let own = all.find(|own| own["kind"] == "backup" && own["file"] == *name)?;
                from_note(own)
            };
            let found = match own {
                Ok((backup, seen)) => Some((backup, seen, true)),
                Err(_) => noted().map(|backup| (backup, None, false)),
            };
            all.extend(found.map(|(backup, seen, readable)| Found {
                path,
                backup,
                seen,
                readable,
            }));
        }
        Ok(all)
    }

    fn prune(&self, conn: &Connection, now: &Local) -> Result<(), StoreError> {
        let lines = notes::read(&self.folder).unwrap_or_default();
        let all = self.found(&lines.bodies())?;
        let mut kept = Vec::new();
        for own in &all {
            let local = Local::of(conn, own.backup.at)?;
            kept.push(Kept {
                by: own.backup.by,
                at: own.backup.at,
                day: local.day,
                month: local.month,
                readable: own.readable,
            });
        }
        for at in expired(&kept, now) {
            fs::remove_file(&all[at].path)?;
        }
        Ok(())
    }

    /// 控えの一覧。今のDBが読めなくても返す。戻す控えを選ぶときに要る
    pub fn backups(&self) -> Result<Backups, StoreError> {
        let lines = notes::read(&self.folder).unwrap_or_default();
        let found = self.found(&lines.bodies())?.into_iter();
        let mut items: Vec<_> = found
            .map(|own| {
                let whole = own.seen.is_some_and(|seen| lines.whole_since(&seen));
                (own.backup, whole)
            })
            .collect();
        items.sort_by_key(|(own, _)| std::cmp::Reverse((own.at, own.id)));
        let troubles = match self.read_until(self.deadline(), Trouble::all) {
            Ok(troubles) => troubles,
            Err(StoreError::Missing) if items.is_empty() => return Err(StoreError::Missing),
            Err(_) => Vec::new(),
        };
        Ok(Backups { items, troubles })
    }

    /// 控えが壊れていないかと、見つけたこと。なければ `None`
    pub fn verify(&self, id: Ulid) -> Result<Option<(Backup, Vec<String>)>, StoreError> {
        let lines = notes::read(&self.folder).unwrap_or_default();
        let mut all = self.found(&lines.bodies())?.into_iter();
        let Some(own) = all.find(|own| own.backup.id == id) else {
            return Ok(None);
        };
        let found = open(&own.path).and_then(|conn| {
            let (backup, _) = describe(&conn, own.backup.place.clone())?;
            problems(&conn, &backup)
        });
        // 途中で読めなくなることも、壊れていることに入る
        let found = found.unwrap_or_else(|_| vec!["控えとして開けない".into()]);
        Ok(Some((own.backup, found)))
    }
}

/// 頼まれた場所の書き方で、場所を示す
fn placed(own: Backup, to: Option<&str>) -> Backup {
    let Some(to) = to else { return own };
    let name = own.place.rsplit('/').next().unwrap_or_default();
    let place = format!("{}/{name}", to.trim_end_matches(['/', '\\']));
    Backup { place, ..own }
}

/// 組にする、控えの後の記録の名前
fn paired(name: &str) -> String {
    format!("{}{RECORD}", name.trim_end_matches(TAIL))
}

/// まだない名前。同じ分に作ったものがあれば、番号を付ける
fn free_name(
    folder: &Path,
    stamp: &str,
    also: impl Fn(&str) -> bool,
) -> Result<String, StoreError> {
    let mut number = 1;
    loop {
        let name = match number {
            1 => format!("{HEAD}{stamp}{TAIL}"),
            _ => format!("{HEAD}{stamp}-{number}{TAIL}"),
        };
        if !fs::exists(folder.join(&name))? && also(&name) {
            return Ok(name);
        }
        number += 1;
    }
}

/// 写した内容に、控えの印を付ける
fn mark(conn: &Connection, id: Ulid, making: &Making, name: &str) -> Result<Backup, StoreError> {
    conn.execute(
        "INSERT OR REPLACE INTO backup_info(one, id, at, by_actor, objects)
         VALUES (1, ?1, ?2, ?3, ?4)",
        (
            id.to_string(),
            number(making.at.0)?,
            making.by.map(|own| own.0.to_string()),
            number(count(conn)?)?,
        ),
    )?;
    Ok(describe(conn, format!("{FOLDER}/{name}"))?.0)
}

/// 閉じて、記憶装置に届け、開き直して確かめる
fn finish(conn: Connection, path: &Path, own: &Backup) -> Result<(), StoreError> {
    conn.close().map_err(|(_, error)| StoreError::from(error))?;
    File::options().write(true).open(path)?.sync_all()?;
    let conn = open(path)?;
    let (again, _) = describe(&conn, own.place.clone())?;
    match again == *own && problems(&conn, own)?.is_empty() {
        true => Ok(()),
        false => Err(unavailable("作った控えが、壊れている")),
    }
}

/// 記録と返事に残す形。場所は、名前だけを残す
fn to_note(own: &Backup) -> Value {
    json!({
        "kind": "backup", "id": own.id.to_string(), "at": own.at.0,
        "by": own.by.map(|own| own.0.to_string()), "file": own.place.rsplit('/').next(),
        "schema": own.schema, "position": own.position.to_string(), "objects": own.objects,
    })
}
