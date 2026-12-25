//! DBの場所と、作り方、開き方。

use std::fs::{self, File};
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use rusqlite::backup::{Backup as Copy, StepResult};
use rusqlite::config::DbConfig;
use rusqlite::{Connection, OpenFlags, Transaction, TransactionBehavior};
use serde_json::{Value, json};
use wmh_rules::change::Outcome;
use wmh_rules::ids::{OpId, Ulid};
use wmh_rules::reject::Stop;
use wmh_rules::{Reader, Request};

use crate::apply::apply;
use crate::backup::{Local, Met};
use crate::config::{CosmosFile, DataRoot, MAX_WAIT};
use crate::lock::Lock;
use crate::notes::{FOLDER, note};
use crate::request::{Key, Record};
use crate::schema::schema;
use crate::{ChangeError, DbView, Done, Input, Reply, SCHEMA_VERSION, Settings, StoreError};

/// SQLiteのファイルの先頭に書く、WMHのDBだという印（`WMHd`）。
/// 形の版は、同じ先頭の `user_version` にも書く。どちらも、形の版が変わっても動かさない
pub(crate) const APPLICATION_ID: i32 = 0x574d_4864;

/// DBのファイルの名前
pub(crate) const DB: &str = "wmh.sqlite3";
/// 入れ替えの途中の印の名前。`backups/` に置く
const REPLACING: &str = "replacing.json";
/// DBの本体と、SQLiteが隣に作るファイルの、名前の終わり
pub(crate) const ENDS: [&str; 4] = ["", "-journal", "-wal", "-shm"];
/// 読むだけの接続が待つ上限の、下限。SQLiteは、接続を開いた後の最初の読み込みと、最後の接続を閉じるときに、
/// 短く鍵を取る。読む操作を並べるだけでも当たるので、設定が0でも、ここまでは待つ
pub(crate) const READ_WAIT: Duration = Duration::from_secs(1);
/// 作っている途中のDBの名前の、世代の前の部分
const UNFINISHED: &str = "wmh.sqlite3.init-";

/// DBの入れ替え。移す先のフォルダの名前と、新しいDBの世代
pub(crate) struct Replacing {
    pub folder: Option<String>,
    pub generation: String,
}

/// 一つの領域の保存先。作っただけでは、何も開かない
#[derive(Debug, Clone)]
pub struct Store {
    pub(crate) folder: PathBuf,
    pub(crate) db: PathBuf,
    wait: Duration,
}

impl Store {
    pub fn new(root: &DataRoot, settings: &Settings) -> Self {
        let folder = root.path().join("main").join("underworld");
        Self {
            db: folder.join(DB),
            folder,
            wait: settings.lock_wait.min(MAX_WAIT),
        }
    }

    /// DBを作り、`decide` の結果を一緒に保存する。`generation` は、最初の世代。
    ///
    /// `settings` は、呼ぶ側が `cosmos.toml` にしたことで、返事と一緒に残す。
    /// DBがもうあるときは、同じ操作の再送なら最初の返事を返し、ほかは `AlreadyExists` で断る
    pub fn init(
        &self,
        generation: Ulid,
        op: OpId,
        reader: &Reader,
        input: &Input,
        settings: CosmosFile,
        decide: impl FnOnce(&DbView) -> Result<Outcome, Stop<StoreError>>,
    ) -> Result<Done, ChangeError> {
        let key = &Key::new(op, None, None, reader, input);
        fs::create_dir_all(&self.folder).map_err(StoreError::from)?;
        let deadline = self.deadline();
        let _lock = Lock::acquire(&self.folder.join("lock"), deadline)?;
        #[cfg(test)]
        crate::stop::at("init:locked");
        match self.read_until(deadline, |tx| Record::find(tx, op)) {
            Err(StoreError::Missing) => {}
            Err(error) => return Err(error.into()),
            Ok(None) => return Err(StoreError::AlreadyExists.into()),
            Ok(Some(record)) => return record.replay(key),
        }
        if self.replacing()?.is_some() {
            let why = "控えから戻している途中で止まっている。もう一度戻す";
            return Err(unavailable(why).into());
        }
        self.remove_unfinished()?;
        let made = self.create(&generation.to_string(), deadline, key, settings, decide);
        made.map(Done::Applied).inspect_err(|_| {
            // 残っても次の `init` が消すので、元の失敗を伝える
            let _ = self.remove_unfinished();
        })
    }

    /// 一つの変更。鍵と書き込みの権利を取り、`decide` が今の状態から決めた結果を、全部
    /// 保存するか、何も保存しない（WMH-12）。同じ操作の再送には、`decide` を呼ばずに
    /// 最初の返事を返す（WMH-10）。
    ///
    /// 再送でも、操作する人と読む相手の渡し方は先に規則で確かめ、断られたら返事を渡さない（WMH-40）
    pub fn change(
        &self,
        request: &Request,
        input: &Input,
        decide: impl FnOnce(&DbView) -> Result<Outcome, Stop<StoreError>>,
    ) -> Result<Done, ChangeError> {
        if !exists(&self.folder)? {
            return Err(StoreError::Missing.into());
        }
        let (deadline, met) = (self.deadline(), Met::default());
        let _lock = Lock::acquire(&self.folder.join("lock"), deadline)?;
        #[cfg(test)]
        crate::stop::at("change:locked");
        let mut conn = self.open_to_write(deadline)?;
        self.finish_erasing(&mut conn, deadline)?;
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(StoreError::from)?;
        #[cfg(test)]
        crate::stop::at("change:begun");
        let key = Key::of(&DbView(&tx), request, input);
        if let Some(record) = Record::find(&tx, request.op)? {
            return record.replay(&key?);
        }
        // 初めての操作では、断る理由の順を規則に任せる
        let outcome = decide(&DbView(&tx))?;
        let key = &key?;
        #[cfg(test)]
        crate::stop::at("change:decided");
        if !outcome.changes.is_empty() {
            self.back_up_daily(&tx, outcome.act.at, deadline, &met)?;
        }
        let mut reply = apply(&tx, key, &outcome, None, |effect| {
            note(&tx, &self.folder, outcome.act.at, effect, &met)
        })?;
        #[cfg(test)]
        crate::stop::at("change:applied");
        tx.commit().map_err(StoreError::from)?;
        #[cfg(test)]
        crate::stop::at("change:committed");
        reply.troubles = met.all();
        Ok(Done::Applied(reply))
    }

    /// [`Store::change`] と同じ確かめをして、返事だけを作る。鍵は取らず、何も保存しない。
    /// 新しく作るもののIDは、この返事の中だけのもの
    pub fn preview(
        &self,
        request: &Request,
        input: &Input,
        decide: impl FnOnce(&DbView) -> Result<Outcome, Stop<StoreError>>,
    ) -> Result<Done, ChangeError> {
        self.read(|view| {
            let key = Key::of(view, request, input);
            if let Some(record) = Record::find(view.0, request.op)? {
                return record.replay(&key?);
            }
            let outcome = decide(view)?;
            Ok(Done::Applied(Reply {
                items: outcome.items,
                withheld: outcome.withheld,
                grant: outcome.grant,
                warnings: outcome.warnings,
                troubles: Vec::new(),
                settings: None,
            }))
        })
    }

    /// 一つの時点の内容を読む。鍵は取らず、DBを変えない
    pub fn read<T, E: From<StoreError>>(
        &self,
        read: impl FnOnce(&DbView) -> Result<T, E>,
    ) -> Result<T, E> {
        self.read_until(self.deadline(), |tx| Ok(read(&DbView(tx))))?
    }

    /// DBの世代。控えから戻すと変わる
    pub(crate) fn generation(&self) -> Result<String, StoreError> {
        self.read_until(self.deadline(), |tx| {
            Ok(tx.query_row("SELECT generation FROM meta", [], |r| r.get(0))?)
        })
    }

    pub(crate) fn deadline(&self) -> Instant {
        Instant::now() + self.wait
    }

    /// 一つの時点の内容を読む。鍵は取らない。`deadline` が早くても、[`READ_WAIT`] までは待つ。
    ///
    /// DBの本体、WAL、ジャーナルは、どんな形のDBでも変えない（WMH-38）。先頭を見て、
    /// 知らない形なら開かない。開くときも読むだけの接続にし、閉じるときにWALを反映しない
    pub(crate) fn read_until<T>(
        &self,
        deadline: Instant,
        read: impl FnOnce(&Transaction) -> Result<T, StoreError>,
    ) -> Result<T, StoreError> {
        self.check_files()?;
        let deadline = deadline.max(Instant::now() + READ_WAIT);
        let mut conn = connect(&self.db, OpenFlags::SQLITE_OPEN_READ_ONLY, deadline)?;
        conn.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)?;
        let tx = conn.transaction()?;
        // 新しい形にした変更が、まだWALにだけあることもある
        check_form(&tx)?;
        read(&tx)
    }

    /// 書く接続を開く。鍵を持って呼ぶ。形を確かめ終わるまでは、読むときと同じく何も変えない
    pub(crate) fn open_to_write(&self, deadline: Instant) -> Result<Connection, StoreError> {
        self.check_files()?;
        let conn = connect(&self.db, OpenFlags::SQLITE_OPEN_READ_WRITE, deadline)?;
        let keep_wal = |on| conn.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, on);
        keep_wal(true)?;
        check_form(&conn)?;
        configure(&conn)?;
        keep_wal(false)?;
        // 入れ替えが済んでいれば、印は要らない。消す前に止まっていたら、ここで消す。中身の分からない印も、DBが
        // 開けたので消す
        if let Some(own) = self.replacing()? {
            let now: String = conn.query_row("SELECT generation FROM meta", [], |r| r.get(0))?;
            if own.generation.is_empty() || own.generation == now {
                self.end_replacing()?;
            }
        }
        Ok(conn)
    }

    /// 開く前に、ファイルだけを見て確かめる。
    ///
    /// WMHのDBはいつもWALで使うので、ジャーナルや、WALを使わない設定は、WMHの外の道具で触った印。
    /// 開くとSQLiteが本体を書き換え得るので、開かずに断る
    fn check_files(&self) -> Result<(), StoreError> {
        let beside = |end| exists(&self.folder.join(format!("{DB}{end}")));
        // 本体より先に見る。後に見ると、間にほかのプロセスが作ったDBを、壊れたものと見誤る
        let (journal, wal) = (beside("-journal")?, beside("-wal")?);
        #[cfg(test)]
        crate::stop::at("read:files");
        let header = read_header(&self.db)?;
        if header.is_empty() {
            // 本体が空のまま開くと、SQLiteは、残っているWALを消す
            return Err(if journal || wal {
                unavailable("DBの本体がなく、書き込み途中のファイルだけが残っている")
            } else {
                StoreError::Missing
            });
        }
        if journal {
            return Err(unavailable("ほかの道具の書き込みが、途中で止まっている"));
        }
        check_header(&header)
    }

    /// 別の名前で最後まで作ってから、DBの名前に変える。途中で落ちても、DBの名前では何も残らない
    fn create(
        &self,
        generation: &str,
        deadline: Instant,
        key: &Key,
        settings: CosmosFile,
        decide: impl FnOnce(&DbView) -> Result<Outcome, Stop<StoreError>>,
    ) -> Result<Reply, ChangeError> {
        let unfinished = self.folder.join(format!("{UNFINISHED}{generation}"));
        File::create_new(&unfinished).map_err(StoreError::from)?;
        #[cfg(test)]
        crate::stop::at("init:created");
        let reply = self.fill(&unfinished, generation, deadline, key, settings, decide)?;
        self.place(&unfinished, generation)?;
        Ok(reply)
    }

    /// 空のファイルを、WALを使う完成したDBにする
    fn fill(
        &self,
        unfinished: &Path,
        generation: &str,
        deadline: Instant,
        key: &Key,
        settings: CosmosFile,
        decide: impl FnOnce(&DbView) -> Result<Outcome, Stop<StoreError>>,
    ) -> Result<Reply, ChangeError> {
        let mut conn = connect(unfinished, OpenFlags::SQLITE_OPEN_READ_WRITE, deadline)?;
        configure(&conn)?;
        // 落ちたら捨てるファイルなので、復旧用のジャーナルは要らない
        set_journal_mode(&conn, "memory")?;
        let tx = begin_schema(&mut conn, generation)?;
        let outcome = decide(&DbView(&tx))?;
        let met = Met::default();
        let mut reply = apply(&tx, key, &outcome, Some(settings), |effect| {
            note(&tx, &self.folder, outcome.act.at, effect, &met)
        })?;
        reply.troubles = met.all();
        #[cfg(test)]
        crate::stop::at("init:written");
        tx.commit().map_err(StoreError::from)?;
        #[cfg(test)]
        crate::stop::at("init:committed");
        set_journal_mode(&conn, "wal")?;
        conn.close().map_err(|(_, error)| StoreError::from(error))?;
        Ok(reply)
    }

    /// 完成したDBを、決まった名前にする。鍵を取らない操作が置いたファイルは、上書きしない
    fn place(&self, unfinished: &Path, generation: &str) -> Result<(), StoreError> {
        File::options().write(true).open(unfinished)?.sync_all()?;
        #[cfg(test)]
        crate::stop::at("init:ready");
        if self.check_files() != Err(StoreError::Missing) {
            return Err(unavailable("作っている間に、DBのファイルが置かれた"));
        }
        #[cfg(test)]
        crate::stop::at("init:checked");
        fs::rename(unfinished, &self.db)?;
        sync_folder(&self.folder)?;
        #[cfg(test)]
        crate::stop::at("init:placed");
        // もう置いたので、確かめられないだけの失敗を `busy` とは返さない
        match self.generation() {
            Ok(found) if found == generation => Ok(()),
            Ok(_) => Err(unavailable("作ったDBに、別のDBの内容が混ざった")),
            Err(_) => Err(unavailable(
                "作ったDBを確かめられない。もう作れているかもしれない",
            )),
        }
    }

    /// DBの本体か、書き込み途中のファイルがあるか
    pub(crate) fn has_files(&self) -> Result<bool, StoreError> {
        for end in ENDS {
            if exists(&self.folder.join(format!("{DB}{end}")))? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn mark(&self) -> PathBuf {
        self.folder.join(FOLDER).join(REPLACING)
    }

    /// DBを入れ替えている途中の印。DBがないのが、まだ作っていないためか、入れ替えの途中だからかを、これで
    /// 見分ける。入れ替えが済むまで残る。中身が読めなければ、印だけがあるとして、どちらも空にする
    pub(crate) fn replacing(&self) -> Result<Option<Replacing>, StoreError> {
        let text = match fs::read(self.mark()) {
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
            text => text?,
        };
        let own: Value = serde_json::from_slice(&text).unwrap_or_default();
        Ok(Some(Replacing {
            folder: own["folder"].as_str().map(Into::into),
            generation: own["generation"].as_str().unwrap_or_default().into(),
        }))
    }

    /// 印を置き、届いたことを確かめる
    fn begin_replacing(&self, own: &Replacing) -> Result<(), StoreError> {
        let (mark, new) = (self.mark(), self.mark().with_extension("new"));
        let text = json!({"folder": own.folder, "generation": own.generation}).to_string();
        fs::write(&new, text)?;
        File::options().write(true).open(&new)?.sync_all()?;
        fs::rename(&new, &mark)?;
        Ok(sync_folder(&self.folder.join(FOLDER))?)
    }

    pub(crate) fn end_replacing(&self) -> Result<(), StoreError> {
        match fs::remove_file(self.mark()) {
            Err(error) if error.kind() != ErrorKind::NotFound => Err(error.into()),
            _ => Ok(()),
        }
    }

    /// 読めないDBを移す先。前の入れ替えが途中で止まっていれば、その続きにする。ただし、移した本体があり、
    /// 今も本体があれば、別のDBなので、新しい場所にする。ファイルがなければ `None`
    pub(crate) fn aside(&self, now: &Local) -> Result<Option<String>, StoreError> {
        let known = self.replacing()?.and_then(|own| own.folder);
        let known = known.filter(|name| {
            let moved = self.folder.join(FOLDER).join(name).join(DB);
            !(moved.exists() && self.db.exists())
        });
        match known {
            None if self.has_files()? => self.broken_folder(now).map(Some),
            known => Ok(known),
        }
    }

    /// 今のDBのファイルを、`own` に書いたフォルダに移し、`from` の内容で、DBを新しく作る。
    ///
    /// どこで止まっても、本体だけか、前の書き込み途中のファイルと新しい本体の組が、DBとして開けることは
    /// ない。本体を動かす前に、ほかのファイルの写しを `aside` にそろえ、新しい本体を置く前に、元を消す
    pub(crate) fn rebuild(
        &self,
        from: &Connection,
        own: &Replacing,
        deadline: Instant,
    ) -> Result<(), StoreError> {
        let generation = &*own.generation;
        let unfinished = self.folder.join(format!("{UNFINISHED}{generation}"));
        File::create_new(&unfinished)?;
        let mut conn = connect(&unfinished, OpenFlags::SQLITE_OPEN_READ_WRITE, deadline)?;
        configure(&conn)?;
        if Copy::new(from, &mut conn)?.step(-1)? != StepResult::Done {
            return Err(StoreError::Busy);
        }
        set_journal_mode(&conn, "wal")?;
        conn.close().map_err(|(_, error)| StoreError::from(error))?;
        #[cfg(test)]
        crate::stop::at("rebuild:built");
        self.begin_replacing(own)?;
        #[cfg(test)]
        crate::stop::at("rebuild:marked");
        let aside = own.folder.as_ref();
        if let Some(aside) = aside.map(|own| self.folder.join(FOLDER).join(own)) {
            fs::create_dir_all(&aside)?;
            let own = |end: &str| self.folder.join(format!("{DB}{end}"));
            let others = ENDS.iter().filter(|end| !end.is_empty());
            for end in others.clone() {
                if exists(&own(end))? {
                    let to = aside.join(format!("{DB}{end}"));
                    fs::copy(own(end), &to)?;
                    File::options().write(true).open(to)?.sync_all()?;
                }
            }
            sync_folder(&aside)?;
            #[cfg(test)]
            crate::stop::at("rebuild:saved");
            if exists(&self.db)? {
                fs::rename(&self.db, aside.join(DB))?;
                sync_folder(&aside)?;
                sync_folder(&self.folder)?;
            }
            #[cfg(test)]
            crate::stop::at("rebuild:moved");
            for end in others {
                if exists(&own(end))? {
                    fs::remove_file(own(end))?;
                }
            }
            sync_folder(&self.folder)?;
        }
        #[cfg(test)]
        crate::stop::at("rebuild:cleared");
        self.place(&unfinished, generation)?;
        // 残っても、次に開くときに消す
        let _ = self.end_replacing();
        Ok(())
    }

    /// 途中で落ちた `init` が残したファイルを消す。鍵を持って呼ぶ
    pub(crate) fn remove_unfinished(&self) -> Result<(), StoreError> {
        for entry in fs::read_dir(&self.folder)? {
            let entry = entry?;
            let name = entry.file_name();
            let ours = name
                .to_str()
                .and_then(|name| name.strip_prefix(UNFINISHED)?.split_at_checked(26))
                .is_some_and(|(generation, end)| {
                    Ulid::parse(generation).is_some() && ENDS.contains(&end)
                });
            if ours {
                fs::remove_file(entry.path())?;
            }
        }
        Ok(())
    }
}

/// 表と世代を書き、まだ確定していない変更を返す
fn begin_schema<'a>(
    conn: &'a mut Connection,
    generation: &str,
) -> Result<Transaction<'a>, StoreError> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    tx.pragma_update(None, "application_id", APPLICATION_ID)?;
    tx.pragma_update(None, "user_version", SCHEMA_VERSION)?;
    tx.execute_batch(&schema())?;
    tx.execute(
        "INSERT INTO meta(one, schema_version, generation) VALUES (1, ?1, ?2)",
        (SCHEMA_VERSION, generation),
    )?;
    Ok(tx)
}

fn unavailable(why: &str) -> StoreError {
    StoreError::Unavailable(why.into())
}

pub(crate) fn exists(path: &Path) -> Result<bool, StoreError> {
    Ok(fs::exists(path)?)
}

/// SQLiteのファイルの先頭の100バイト。ファイルがなければ空
pub(crate) fn read_header(path: &Path) -> Result<Vec<u8>, StoreError> {
    let mut header = Vec::new();
    match File::open(path) {
        Ok(file) => file.take(100).read_to_end(&mut header)?,
        Err(error) if error.kind() == ErrorKind::NotFound => 0,
        Err(error) => return Err(error.into()),
    };
    Ok(header)
}

/// 先頭だけを見て、WMHの、扱える形の、WALを使うDBかを確かめる
fn check_header(header: &[u8]) -> Result<(), StoreError> {
    check_mark(header)?;
    // 読み方と書き方の版。2がWAL
    match header[18..20] == [2, 2] {
        true => Ok(()),
        false => Err(unavailable("DBがWALを使っていない")),
    }
}

/// 先頭だけを見て、WMHの、扱える形のDBかを確かめる。控えは、WALを使わない
pub(crate) fn check_mark(header: &[u8]) -> Result<(), StoreError> {
    let number = |at: usize| {
        let bytes = header.get(at..at + 4)?.try_into().ok()?;
        Some(i32::from_be_bytes(bytes))
    };
    if header.len() < 100
        || !header.starts_with(b"SQLite format 3\0")
        || number(68) != Some(APPLICATION_ID)
    {
        return Err(unavailable("WMHのDBではない"));
    }
    check_version(number(60).unwrap_or_default().into())
}

fn check_version(found: i64) -> Result<(), StoreError> {
    let known = SCHEMA_VERSION;
    match found.cmp(&known.into()) {
        std::cmp::Ordering::Equal => Ok(()),
        std::cmp::Ordering::Greater => Err(StoreError::NewerSchema { found, known }),
        std::cmp::Ordering::Less => Err(unavailable("DBの形の版が正しくない")),
    }
}

/// 開いた後に、WALも含めた今の内容で確かめる
fn check_form(conn: &Connection) -> Result<(), StoreError> {
    let pragma = |name| conn.pragma_query_value(None, name, |r| r.get::<_, i64>(0));
    if pragma("application_id")? != i64::from(APPLICATION_ID) {
        return Err(unavailable("WMHのDBではない"));
    }
    check_version(pragma("user_version")?)?;
    let rows = conn
        .prepare("SELECT one, schema_version, generation FROM meta LIMIT 2")
        .and_then(|mut all| {
            all.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get::<_, String>(2)?)))?
                .collect::<Result<Vec<(i64, i64, String)>, _>>()
        })
        .map_err(|error| match error.into() {
            // 表か列がない、値の型が違う
            StoreError::Internal(_) => unavailable("DBの表の形が違う"),
            other => other,
        })?;
    match rows.as_slice() {
        [(1, version, generation)]
            if *version == i64::from(SCHEMA_VERSION) && Ulid::parse(generation).is_some() =>
        {
            Ok(())
        }
        _ => Err(unavailable("DBの世代か形の版が正しくない")),
    }
}

/// SQLiteの待ちも、`deadline` までにする
pub(crate) fn connect(
    path: &Path,
    access: OpenFlags,
    deadline: Instant,
) -> Result<Connection, StoreError> {
    let conn = Connection::open_with_flags(path, access | OpenFlags::SQLITE_OPEN_NO_MUTEX)?;
    conn.busy_timeout(deadline.saturating_duration_since(Instant::now()))?;
    // 読むだけの接続でも、一時ファイルに本文を書かない
    conn.pragma_update(None, "temp_store", 2)?;
    Ok(conn)
}

/// 書く接続の設定。効いたことを、読み返して確かめる
pub(crate) fn configure(conn: &Connection) -> Result<(), StoreError> {
    for (name, value) in [
        ("secure_delete", 1), // 消した所を上書きする
        ("foreign_keys", 1),
        ("recursive_triggers", 1), // `REPLACE` で消える行も、消せないトリガーで守る
        ("synchronous", 2),        // FULL。確定した変更を、停電でも失わない
        ("fullfsync", 1),          // macOSで、記憶装置まで届いたことを確かめる
        ("checkpoint_fullfsync", 1),
        ("temp_store", 2), // 並べ替えや詰め直しの途中の本文を、一時ファイルに書かない
    ] {
        conn.pragma_update(None, name, value)?;
        let now: i64 = conn.pragma_query_value(None, name, |r| r.get(0))?;
        if now != value {
            return Err(StoreError::Internal(format!("{name} を設定できない")));
        }
    }
    Ok(())
}

pub(crate) fn set_journal_mode(conn: &Connection, mode: &str) -> Result<(), StoreError> {
    let now: String = conn.pragma_update_and_check(None, "journal_mode", mode, |r| r.get(0))?;
    if now == mode {
        return Ok(());
    }
    Err(unavailable("この場所では、WALを使えない"))
}

/// 名前を変えたことを、記憶装置に届ける。Windowsでは、フォルダにこの操作がない
pub(crate) fn sync_folder(folder: &Path) -> std::io::Result<()> {
    if cfg!(unix) {
        File::open(folder)?.sync_all()?;
    }
    Ok(())
}
