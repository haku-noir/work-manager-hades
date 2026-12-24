//! 控え（docs/detail.md 12章）。SQLiteの控えの機能で、読むだけの別の接続から写し、壊れていないことと件数を
//! 確かめてから、決まった名前にする。どれも、鍵を持って行う。

use std::cell::RefCell;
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
use crate::export::part_of;
use crate::lock::Lock;
use crate::notes::{self, Book, Effect, FOLDER};
use crate::request::{Key, Record};
use crate::schema::OBJECTS;
use crate::store::{
    DB, ENDS, check_mark, configure, connect, read_header, set_journal_mode, sync_folder,
};
use crate::{ChangeError, DbView, Input, Position, Store, StoreError};

/// 控えの名前の初めと終わり。間は、PCの時刻の `年月日-時分`
const HEAD: &str = "wmh-";
pub(crate) const TAIL: &str = ".sqlite3";
/// ほかの場所に書く、控えの後の記録の名前の終わり。前は、組にする控えと同じ
const RECORD: &str = ".notes.jsonl";
/// 作っている途中の控えの名前の初め。後にIDが続く
const MAKING: &str = "making-";
/// 戻す前に直している、控えの写しの名前の初め。後にIDが続く
pub(crate) const RESTORING: &str = "restoring-";
/// 読めなくなって、戻すときに移したDBのフォルダの名前の初め
const BROKEN: &str = "broken-";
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

/// 控えの場所で起きた、知らせること。名前は、約束の知らせの記号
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

    /// 起きたことを残し、操作の結果と一緒に返すために集める。どちらも、ここだけを通る
    pub(crate) fn told(self, tx: &Transaction, at: Time, met: &Met) -> Result<(), StoreError> {
        let sql = "INSERT INTO troubles(code, at) VALUES (?1, ?2)
                   ON CONFLICT(code) DO UPDATE SET at = ?2";
        tx.execute(sql, (self.name(), number(at.0)?))?;
        let mut all = met.0.borrow_mut();
        if !all.contains(&self) {
            all.push(self);
        }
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
}

/// 消してよい控えの番号（WMH-42）。作ってから30日の間のものと、作り手ごとの、今の月を含む12か月の各月の
/// 最初の1個を残す。同じ時刻に並んで最初が決まらなければ、どれも残す。
///
/// 最初の1個に数えるのは、検査に通るものだけ。`sound` での検査は重いので、消すものがある月だけで行う。
/// 検査に通らないものは、消さない
pub(crate) fn expired(
    all: &[Kept],
    now: &Local,
    mut sound: impl FnMut(usize) -> bool,
) -> Vec<usize> {
    let mut months: BTreeMap<_, Vec<usize>> = BTreeMap::new();
    for (no, own) in all.iter().enumerate() {
        months.entry((own.by, own.month)).or_default().push(no);
    }
    let mut gone = Vec::new();
    for ((_, month), mut own) in months {
        own.sort_by_key(|no| all[*no].at);
        let mut old = own.clone();
        old.retain(|no| now.day - all[*no].day > DAYS);
        if now.month - month < MONTHS {
            let earliest = all[own[0]].at;
            if old.iter().all(|no| all[*no].at == earliest) {
                continue;
            }
            let first = own.into_iter().find(|no| sound(*no));
            old.retain(|no| first.is_some_and(|first| all[*no].at > all[first].at));
        }
        gone.extend(old);
    }
    gone.sort_unstable();
    gone
}

/// 自分が作ったファイル。最後まで進まなければ消す
#[derive(Default)]
pub(crate) struct Made(pub Vec<PathBuf>);

impl Made {
    /// 今あるファイルには触れず、新しく作る
    pub fn create(&mut self, path: &Path) -> Result<(), StoreError> {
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
    for end in ENDS {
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
pub(crate) fn new_id(at: Time) -> Result<Ulid, StoreError> {
    let random = notes::random_id()?.bits() & ((1 << 80) - 1);
    Ok(Ulid::from_bits(
        u128::from(at.0 & 0xffff_ffff_ffff) << 80 | random,
    ))
}

/// 控えが壊れていないかを調べて、見つけたことを返す
pub(crate) fn problems(conn: &Connection, own: &Backup) -> Result<Vec<String>, StoreError> {
    let mut all = look(conn)?;
    if count(conn)? != own.objects {
        all.push("対象の数が、作ったときと違う".into());
    }
    Ok(all)
}

/// 対象の数のほかの検査
pub(crate) fn look(conn: &Connection) -> Result<Vec<String>, StoreError> {
    let mut all = Vec::new();
    let check: String = conn.query_row("PRAGMA integrity_check(1)", [], |row| row.get(0))?;
    if check != "ok" {
        all.push("ファイルの中が壊れている".into());
    }
    if conn.prepare("PRAGMA foreign_key_check")?.exists([])? {
        all.push("指す先のない行がある".into());
    }
    Ok(all)
}

/// 対象の数
pub(crate) fn count(conn: &Connection) -> Result<u64, StoreError> {
    let mut sum = 0;
    for table in OBJECTS {
        let sql = format!("SELECT count(*) FROM {table}");
        sum += conn.query_row(&sql, [], |row| row.get::<_, i64>(0))?;
    }
    u64::try_from(sum).map_err(|_| broken())
}

/// 内容を、メモリに写す。試すときに使い、ファイルは作らない
pub(crate) fn in_memory(from: &Connection) -> Result<Connection, StoreError> {
    let mut own = Connection::open_in_memory()?;
    if Copy::new(from, &mut own)?.step(-1)? != StepResult::Done {
        return Err(StoreError::Busy);
    }
    configure(&own)?;
    Ok(own)
}

/// 控えのファイルを、変えずに開く
pub(crate) fn open(path: &Path) -> Result<Connection, StoreError> {
    check_mark(&read_header(path)?)?;
    connect(path, OpenFlags::SQLITE_OPEN_READ_ONLY, Instant::now())
}

/// 控えの中の印と、控えが覚えている、記録の最後の行。まだ書けていない分を残した控えでは、行を返さない
pub(crate) fn describe(
    conn: &Connection,
    place: String,
) -> Result<(Backup, Option<String>), StoreError> {
    let view = DbView(conn);
    let sql = "SELECT id, at, by_actor, objects,
                      (SELECT sum FROM notes WHERE NOT EXISTS (SELECT 1 FROM unsaid)) AS seen
               FROM backup_info";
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
pub(crate) fn from_note(own: &Value) -> Option<Backup> {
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
pub(crate) struct Found {
    pub path: PathBuf,
    pub backup: Backup,
    /// 覚えている、記録の最後の行。読めないか、たどれなければ `None`
    seen: Option<String>,
    /// 開けて、中の番号が、自分の記録にある
    ours: bool,
}

/// 一つの操作の間に、控えの場所で起きたこと。`troubles` の表には最後のものしか残らず、ほかの操作のものと
/// 区別できないので、操作の中で集める
#[derive(Default)]
pub(crate) struct Met(RefCell<Vec<Trouble>>);

impl Met {
    pub fn all(self) -> Vec<Trouble> {
        self.0.into_inner()
    }
}

/// これから作る控え
pub(crate) struct Making<'a> {
    pub tx: &'a Transaction<'a>,
    pub at: Time,
    pub by: Option<ActorId>,
    pub deadline: Instant,
    pub met: &'a Met,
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
        met: &Met,
    ) -> Result<(), StoreError> {
        let made = Local::of(tx, at).and_then(|now| {
            // 名前だけでは決めない。人のファイルや、壊れた控えのことがある。世代が違えば、ほかのDBか、戻す
            // 前のもの
            let today = format!("{HEAD}{}", &now.stamp[..now.stamp.len() - 4]);
            let generation = DbView(tx).position()?.generation;
            let usable = |name: &String| {
                let own = open(&self.backups_folder().join(name));
                let own = own.and_then(|conn| describe(&conn, String::new()));
                own.is_ok_and(|(own, _)| own.position.generation == generation)
            };
            let known = self.backup_names()?;
            let mut known = known.iter().filter(|name| name.starts_with(&today));
            if known.any(usable) {
                return Ok(());
            }
            let by = None;
            let making = Making {
                tx,
                at,
                by,
                deadline,
                met,
            };
            self.remove_unfinished_backups()?;
            self.make_here(&making, &now)?;
            // 消せなくても、控えはできている。次に作るときに、また消す
            let _ = self.prune(tx, &now, at, met);
            Ok(())
        });
        match made {
            Ok(()) => Ok(()),
            Err(_) => Trouble::BackupFailed.told(tx, at, met),
        }
    }

    /// 控えを作る。`to` があれば、決まった場所でなく、そのフォルダに、控えの後の記録と一緒に書く。
    ///
    /// 作った控えと、その間に控えの場所で起きたことを返す。同じ操作の再送には、最初の返事を返し、起きたことは
    /// 空になる。返事を残すのは、すべてがそろった後だけ
    pub fn back_up(
        &self,
        request: &Request,
        input: &Input,
        to: Option<&str>,
    ) -> Result<(Backup, Vec<Trouble>), ChangeError> {
        let (deadline, met) = (self.deadline(), Met::default());
        if !fs::exists(&self.folder).map_err(StoreError::from)? {
            return Err(StoreError::Missing.into());
        }
        let _lock = Lock::acquire(&self.folder.join("lock"), deadline)?;
        let mut conn = self.open_to_write(deadline)?;
        self.finish_erasing(&mut conn, deadline)?;
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(StoreError::from)?;
        let (view, op) = (DbView(&tx), request.op);
        let key = Key::of(&view, request, input);
        if let Some(record) = Record::find(&tx, op)? {
            let own = serde_json::from_str(record.reply(&key?)?).ok();
            let own = own.and_then(|own: Value| from_note(&own["backup"]));
            return Ok((placed(own.ok_or_else(broken)?, to), Vec::new()));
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
            met: &met,
        };
        let now = Local::of(&tx, request.at)?;
        self.remove_unfinished_copies();
        self.remove_unfinished_backups()?;
        let own = match to {
            Some(to) => self.make_elsewhere(&making, &now, Path::new(to))?,
            None => {
                let own = self.make_here(&making, &now)?;
                let _ = self.prune(&tx, &now, request.at, &met);
                own
            }
        };
        let reply = json!({"backup": to_note(&own)}).to_string();
        tx.execute(
            "INSERT INTO requests(op_id, who, input, reply) VALUES (?1, ?2, ?3, ?4)",
            (op.0.to_string(), key.who, key.input, reply),
        )
        .map_err(StoreError::from)?;
        tx.commit().map_err(StoreError::from)?;
        Ok((placed(own, to), met.all()))
    }

    /// 決まった場所に作り、確かめる。古いものは、呼んだ側が、後で消す
    pub(crate) fn make_here(&self, making: &Making, now: &Local) -> Result<Backup, StoreError> {
        let folder = self.backups_folder();
        fs::create_dir_all(&folder)?;
        let id = new_id(making.at)?;
        let part = folder.join(format!("{MAKING}{id}{TAIL}"));
        let mut made = Made::default();
        made.create(&part)?;
        #[cfg(test)]
        crate::stop::at("backup:created");
        let conn = self.copy(&self.db, &part, making.deadline)?;
        let name = free_name(&folder, &now.stamp)?;
        let own = mark(&conn, id, making, &name)?;
        #[cfg(test)]
        crate::stop::at("backup:copied");
        // 前の操作で書けなかった分は、この控えの後に書くと、人が緩めたものまで、戻すときに厳しくなる。書け
        // なくても、控えは使える。控えが覚えている行は、写したときのまま
        if tell(making, &Book::new(&self.folder), &to_note(&own))? {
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
        Ok(own)
    }

    /// ほかの場所に、控えの後の記録と組にして書く。途中で止まると、書きかけにも本文が残るので、場所を先に
    /// 記録する。記録が先に決まった名前になるので、控えがあれば、記録もある。名前に番号を入れるので、同じ場所に書く、
    /// ほかのDBの控えとも、人のファイルとも重ならない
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
        let name = format!("{HEAD}{}-{id}{TAIL}", now.stamp);
        let [whole, record, part, record_part] = files_of(&to.join(&name));
        let line = json!({"kind": "copy", "id": id.to_string(), "at": number(making.at.0)?,
                          "by": making.by.map(|own| own.0.to_string()),
                          "place": whole.to_string_lossy()});
        if !self.tell_elsewhere(making, &line)? {
            return Err(unavailable(
                "ほかの場所へ書くことを、控えの場所に記録できない",
            ));
        }
        #[cfg(test)]
        crate::stop::at("copy:told");
        let mut made = Made::default();
        for path in [&part, &record_part] {
            made.create(path)?;
        }
        #[cfg(test)]
        crate::stop::at("copy:created");
        let conn = self.copy(&self.db, &part, making.deadline)?;
        let own = mark(&conn, id, making, &name)?;
        notes::remember(making.tx, &conn)?;
        finish(conn, &part, &own)?;
        notes::copy(&self.folder, making.at, &record_part)?;
        #[cfg(test)]
        crate::stop::at("copy:checked");
        fs::rename(&record_part, &record)?;
        made.0.push(record);
        #[cfg(test)]
        crate::stop::at("copy:half");
        fs::rename(&part, &whole)?;
        made.0.clear();
        sync_folder(&to)?;
        #[cfg(test)]
        crate::stop::at("copy:placed");
        // 書けなくても、写しはそろっている。次に片付けるときに、もう一度見るだけ
        self.tell_elsewhere(making, &json!({"kind": "copied", "id": id.to_string()}))?;
        Ok(own)
    }

    /// ほかの場所に書くファイルのことを、控えの後の記録に書く。前に書けなかった分も足す。書けなければ偽
    pub(crate) fn tell_elsewhere(&self, making: &Making, line: &Value) -> Result<bool, StoreError> {
        tell(making, &Book::new(&self.folder), line)
    }

    /// DBの、確定した内容を写す。書いている接続からは写せないので、読むだけの別の接続を使う
    pub(crate) fn copy(
        &self,
        from: &Path,
        to: &Path,
        deadline: Instant,
    ) -> Result<Connection, StoreError> {
        check_mark(&read_header(from)?)?;
        let from = connect(from, OpenFlags::SQLITE_OPEN_READ_ONLY, deadline)?;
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

    /// 控えの写しの中で書き換え、開けることを確かめてから入れ替える。書き換える前のページは、写しにも残さない
    pub(crate) fn rewrite_backup(
        &self,
        name: &str,
        deadline: Instant,
        write: impl FnOnce(&Connection) -> Result<(), StoreError>,
    ) -> Result<(), StoreError> {
        let folder = self.backups_folder();
        let path = folder.join(name);
        let part = folder.join(format!("{MAKING}{}{TAIL}", notes::random_id()?));
        let mut made = Made::default();
        made.create(&part)?;
        let conn = self.copy(&path, &part, deadline)?;
        let (own, _) = describe(&conn, format!("{FOLDER}/{name}"))?;
        // 書き換える前のページを、ファイルに書き出さない
        set_journal_mode(&conn, "memory")?;
        #[cfg(test)]
        crate::stop::at("redact:copied");
        write(&conn)?;
        conn.execute_batch("VACUUM")?;
        finish(conn, &part, &own)?;
        #[cfg(test)]
        crate::stop::at("redact:checked");
        fs::rename(&part, &path)?;
        made.0.clear();
        sync_folder(&folder)?;
        #[cfg(test)]
        crate::stop::at("redact:placed");
        Ok(())
    }

    /// 決まった場所にある、控えの名前
    pub(crate) fn backup_names(&self) -> Result<Vec<String>, StoreError> {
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

    /// ほかの場所に書いている途中で止まったものを消す。触れるのは、番号の入った、先に記録した名前のものだけ。
    /// 場所が今なければ、次に任せる
    pub(crate) fn remove_unfinished_copies(&self) {
        let lines = notes::read(&self.folder).unwrap_or_default().bodies();
        let of = |kind: &'static str| lines.iter().filter(move |own| own["kind"] == kind);
        for own in of("copy") {
            let (Some(id), Some(place)) = (own["id"].as_str(), own["place"].as_str()) else {
                continue;
            };
            if of("copied").any(|done| done["id"] == id) {
                continue;
            }
            let [_, record, part, record_part] = files_of(Path::new(place));
            // 控えが書きかけなら、記録が先に決まった名前になっていても、組になっていない
            if part.exists() {
                let _ = fs::remove_file(record);
            }
            remove_whole(&record_part);
            remove_whole(&part);
        }
        for own in of("export") {
            let (Some(id), Some(place)) = (own["id"].as_str(), own["place"].as_str()) else {
                continue;
            };
            let (whole, part) = (Path::new(place), part_of(Path::new(place), id));
            if of("exported").any(|done| done["id"] == id) || !part.exists() {
                continue;
            }
            // 書きかけが残っていれば、空のファイルは、名前を取っただけのもの
            if fs::metadata(whole).is_ok_and(|own| own.is_file() && own.len() == 0) {
                let _ = fs::remove_file(whole);
            }
            let _ = fs::remove_file(part);
        }
    }

    /// 読めないDBを移すフォルダを作り、名前を返す
    pub(crate) fn broken_folder(&self, now: &Local) -> Result<String, StoreError> {
        let mut number = 1;
        loop {
            let name = match number {
                1 => format!("{BROKEN}{}", now.stamp),
                _ => format!("{BROKEN}{}-{number}", now.stamp),
            };
            match fs::create_dir(self.backups_folder().join(&name)) {
                Err(error) if error.kind() == ErrorKind::AlreadyExists => number += 1,
                made => return Ok(made.map(|()| name)?),
            }
        }
    }

    /// 移してから30日を過ぎた、読めないDBを消す。消すのは、記録にあるフォルダの、DBのファイルだけ。同じ名前の
    /// 場所に、二度は触れないよう、先に記録し、書けたときだけ消す
    fn prune_broken(
        &self,
        tx: &Transaction,
        now: &Local,
        at: Time,
        lines: &[Value],
        met: &Met,
    ) -> Result<(), StoreError> {
        // フォルダごとの、最後の行
        let mut last = BTreeMap::new();
        for own in lines {
            if let ("broken" | "broken_gone", Some(name)) = (
                own["kind"].as_str().unwrap_or_default(),
                own["folder"].as_str(),
            ) {
                last.insert(name, own);
            }
        }
        for (name, own) in last {
            let moved = own["at"].as_u64().filter(|_| own["kind"] == "broken");
            let Some(moved) = moved else { continue };
            if now.day - Local::of(tx, Time(moved))?.day <= DAYS {
                continue;
            }
            let tell = |line: String| {
                let write = || notes::write(tx, &self.folder, at, 0, &[line], met);
                notes::beside(tx, &Book::new(&self.folder), write)
            };
            if !tell(json!({"kind": "broken_gone", "folder": name}).to_string())? {
                continue;
            }
            let folder = self.backups_folder().join(name);
            remove_whole(&folder.join(DB));
            let _ = fs::remove_dir(&folder);
            let mut left = ENDS.iter().map(|end| folder.join(format!("{DB}{end}")));
            if left.any(|own| own.exists()) {
                // 消せなかった。次に、また消す
                tell(own.to_string())?;
            }
        }
        Ok(())
    }

    /// 途中で落ちた、作りかけの控えと、戻しかけの写しを消す。自分の写しを消さないよう、操作の初めにだけ呼ぶ
    pub(crate) fn remove_unfinished_backups(&self) -> Result<(), StoreError> {
        let all = match fs::read_dir(self.backups_folder()) {
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
            all => all?,
        };
        for entry in all {
            let entry = entry?;
            let name = entry.file_name();
            let ours = name.to_str().and_then(|name| {
                let own = name.strip_prefix(MAKING);
                let own = own.or_else(|| name.strip_prefix(RESTORING))?;
                let (id, end) = own.split_at_checked(26)?;
                let end = end.strip_prefix(TAIL)?;
                Ulid::parse(id)?;
                ENDS.contains(&end).then_some(())
            });
            if ours.is_some() {
                fs::remove_file(entry.path())?;
            }
        }
        Ok(())
    }

    /// 控えのファイルのすべて。読めないものは、記録の行から補う。何の控えか分からないものは返さない
    pub(crate) fn found(&self, lines: &[Value]) -> Result<Vec<Found>, StoreError> {
        let mut all = Vec::new();
        for name in self.backup_names()? {
            let (path, place) = (
                self.backups_folder().join(&name),
                format!("{FOLDER}/{name}"),
            );
            let own = open(&path).and_then(|conn| describe(&conn, place));
            let mut noted = lines.iter().rev().filter(|own| own["kind"] == "backup");
            let found = match own {
                Ok((backup, seen)) => {
                    let ours = noted.any(|own| own["id"] == backup.id.to_string());
                    Some((backup, seen, ours))
                }
                Err(_) => {
                    let own = noted.find(|own| own["file"] == *name).and_then(from_note);
                    own.map(|backup| (backup, None, false))
                }
            };
            all.extend(found.map(|(backup, seen, ours)| Found {
                path,
                backup,
                seen,
                ours,
            }));
        }
        Ok(all)
    }

    /// 古い控えを消す。自分が作ったと確かめられないものには、触れない
    pub(crate) fn prune(
        &self,
        tx: &Transaction,
        now: &Local,
        at: Time,
        met: &Met,
    ) -> Result<(), StoreError> {
        let lines = notes::read(&self.folder).unwrap_or_default();
        self.prune_broken(tx, now, at, &lines.bodies(), met)?;
        let mut all = self.found(&lines.bodies())?;
        all.retain(|own| own.ours);
        let mut kept = Vec::new();
        for own in &all {
            let local = Local::of(tx, own.backup.at)?;
            kept.push(Kept {
                by: own.backup.by,
                at: own.backup.at,
                day: local.day,
                month: local.month,
            });
        }
        let sound = |at: usize| all[at].problems().is_empty();
        for at in expired(&kept, now, sound) {
            fs::remove_file(&all[at].path)?;
        }
        Ok(())
    }

    /// 控えの一覧。今のDBが読めなくても返す。戻す控えを選ぶときに要る
    pub fn backups(&self) -> Result<Backups, StoreError> {
        let lines = notes::read(&self.folder).unwrap_or_default();
        let found = self.found(&lines.bodies())?;
        // 今のDBが読めなければ、記録の行だけから決める
        let now = self.read_until(self.deadline(), |tx| {
            Ok((lines.is_current(tx)?, Trouble::all(tx)?))
        });
        let (current, troubles) = match now {
            Ok(now) => now,
            Err(StoreError::Missing) if found.is_empty() => return Err(StoreError::Missing),
            Err(_) => (true, Vec::new()),
        };
        let mut items: Vec<_> = found
            .into_iter()
            .map(|own| {
                let whole = own.seen.is_some_and(|seen| lines.whole_since(&seen));
                (own.backup, whole && current)
            })
            .collect();
        items.sort_by_key(|(own, _)| std::cmp::Reverse((own.at, own.id)));
        Ok(Backups { items, troubles })
    }

    /// 控えが壊れていないかと、見つけたこと。なければ `None`
    pub fn verify(&self, id: Ulid) -> Result<Option<(Backup, Vec<String>)>, StoreError> {
        let lines = notes::read(&self.folder).unwrap_or_default();
        let mut all = self.found(&lines.bodies())?.into_iter();
        let Some(own) = all.find(|own| own.backup.id == id) else {
            return Ok(None);
        };
        let found = own.problems();
        Ok(Some((own.backup, found)))
    }
}

impl Found {
    /// 壊れていないかを、中まで調べる。途中で読めなくなることも、壊れていることに入る
    fn problems(&self) -> Vec<String> {
        let found = open(&self.path).and_then(|conn| {
            let (backup, _) = describe(&conn, self.backup.place.clone())?;
            problems(&conn, &backup)
        });
        found.unwrap_or_else(|_| vec!["控えとして開けない".into()])
    }
}

/// 作る控えのことを、控えの後の記録に書く。前に書けなかった分も足す。書けなければ偽
pub(crate) fn tell(making: &Making, book: &Book, line: &Value) -> Result<bool, StoreError> {
    let Making { tx, at, met, .. } = *making;
    notes::beside(tx, book, || {
        notes::note_in(tx, book, at, &Effect::default(), met)?;
        notes::write_in(tx, book, at, 0, &[line.to_string()], met)
    })
}

/// 頼まれた場所の書き方で、場所を示す
fn placed(own: Backup, to: Option<&str>) -> Backup {
    let Some(to) = to else { return own };
    let name = file_name(&own.place);
    let place = format!("{}/{name}", to.trim_end_matches(['/', '\\']));
    Backup { place, ..own }
}

/// 場所の、フォルダを除いた名前。区切りは、OSの決まりで読む
fn file_name(place: &str) -> String {
    let own = Path::new(place).file_name();
    own.unwrap_or_default().to_string_lossy().into_owned()
}

/// ほかの場所に書く控え、組にする記録、それぞれの書きかけの名前
fn files_of(whole: &Path) -> [PathBuf; 4] {
    let name = whole.to_string_lossy();
    let record = PathBuf::from(format!("{}{RECORD}", name.trim_end_matches(TAIL)));
    let [part, record_part] = [whole, &record].map(|own| beside(own, ".part"));
    [whole.to_owned(), record, part, record_part]
}

/// まだない名前。同じ分に作ったものがあれば、番号を付ける
fn free_name(folder: &Path, stamp: &str) -> Result<String, StoreError> {
    let mut number = 1;
    loop {
        let name = match number {
            1 => format!("{HEAD}{stamp}{TAIL}"),
            _ => format!("{HEAD}{stamp}-{number}{TAIL}"),
        };
        if !fs::exists(folder.join(&name))? {
            return Ok(name);
        }
        number += 1;
    }
}

/// 写した内容に、控えの印を付ける
fn mark(conn: &Connection, id: Ulid, making: &Making, name: &str) -> Result<Backup, StoreError> {
    // 片付けは、今のDBが行う。控えには要らない
    conn.execute_batch("DELETE FROM erasing; DELETE FROM unpacked;")?;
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

/// 直した写しが、壊れていないか
pub(crate) fn finish_with(conn: &Connection) -> Result<(), StoreError> {
    match look(conn)?.is_empty() {
        true => Ok(()),
        false => Err(unavailable("戻す内容が、壊れている")),
    }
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
pub(crate) fn to_note(own: &Backup) -> Value {
    json!({
        "kind": "backup", "id": own.id.to_string(), "at": own.at.0,
        "by": own.by.map(|own| own.0.to_string()), "file": file_name(&own.place),
        "schema": own.schema, "position": own.position.to_string(), "objects": own.objects,
    })
}
