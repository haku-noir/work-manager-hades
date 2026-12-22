//! DBの場所と、作り方、開き方。

use std::fs::{self, File};
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use rusqlite::config::DbConfig;
use rusqlite::{Connection, OpenFlags, Transaction, TransactionBehavior};

use crate::config::{DataRoot, MAX_WAIT};
use crate::lock::Lock;
use crate::{SCHEMA_VERSION, Settings, StoreError};

/// SQLiteのファイルの先頭に書く、WMHのDBだという印（`WMHd`）。
/// 形の版は、同じ先頭の `user_version` にも書く。どちらも、形の版が変わっても動かさない
pub(crate) const APPLICATION_ID: i32 = 0x574d_4864;

/// DBのファイルの名前
const DB: &str = "wmh.sqlite3";
/// 作っている途中のDBの名前の、世代の前の部分
const UNFINISHED: &str = "wmh.sqlite3.init-";

const SCHEMA: &str = "
CREATE TABLE meta(
  one            INTEGER PRIMARY KEY CHECK (one = 1),
  schema_version INTEGER NOT NULL CHECK (schema_version >= 1),
  generation     TEXT NOT NULL
                 CHECK (length(generation) = 26 AND generation NOT GLOB '*[^0-9A-HJKMNP-TV-Z]*')
) STRICT;
";

/// 一つの領域の保存先。作っただけでは、何も開かない
#[derive(Debug, Clone)]
pub struct Store {
    folder: PathBuf,
    db: PathBuf,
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

    /// DBを作る。`generation` は、最初の世代のULID
    pub fn init(&self, generation: &str) -> Result<(), StoreError> {
        if !is_ulid(generation) {
            return Err(StoreError::Internal("世代がULIDではない".into()));
        }
        fs::create_dir_all(&self.folder)?;
        let deadline = self.deadline();
        let _lock = Lock::acquire(&self.folder.join("lock"), deadline)?;
        #[cfg(test)]
        crate::stop::at("init:locked");
        match self.read_until(deadline, |_| Ok(())) {
            Err(StoreError::Missing) => {}
            Err(error) => return Err(error),
            Ok(()) => return Err(StoreError::AlreadyExists),
        }
        self.remove_unfinished()?;
        self.create(generation, deadline).inspect_err(|_| {
            // 残っても次の `init` が消すので、元の失敗を伝える
            let _ = self.remove_unfinished();
        })
    }

    /// DBの世代。控えから戻すと変わる
    pub fn generation(&self) -> Result<String, StoreError> {
        self.read_until(self.deadline(), |tx| {
            Ok(tx.query_row("SELECT generation FROM meta", [], |r| r.get(0))?)
        })
    }

    fn deadline(&self) -> Instant {
        Instant::now() + self.wait
    }

    /// 一つの時点の内容を読む。鍵は取らない。
    ///
    /// DBの本体、WAL、ジャーナルは、どんな形のDBでも変えない（WMH-38）。先頭を見て、
    /// 知らない形なら開かない。開くときも読むだけの接続にし、閉じるときにWALを反映しない
    fn read_until<T>(
        &self,
        deadline: Instant,
        read: impl FnOnce(&Transaction) -> Result<T, StoreError>,
    ) -> Result<T, StoreError> {
        self.check_files()?;
        let mut conn = connect(&self.db, OpenFlags::SQLITE_OPEN_READ_ONLY, deadline)?;
        conn.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)?;
        let tx = conn.transaction()?;
        // 新しい形にした変更が、まだWALにだけあることもある
        check_form(&tx)?;
        read(&tx)
    }

    /// 開く前に、ファイルだけを見て確かめる
    fn check_files(&self) -> Result<(), StoreError> {
        let beside = |end| exists(&self.folder.join(format!("{DB}{end}")));
        let journal = beside("-journal")?;
        let header = read_header(&self.db)?;
        if header.is_empty() {
            // 本体が空のまま開くと、SQLiteは、残っているWALを消す
            return Err(if journal || beside("-wal")? {
                unavailable("DBの本体がなく、書き込み途中のファイルだけが残っている")
            } else {
                StoreError::Missing
            });
        }
        if journal {
            return Err(unavailable("書き込みの途中で止まったままになっている"));
        }
        check_header(&header)
    }

    /// 別の名前で最後まで作ってから、DBの名前に変える。途中で落ちても、DBの名前では何も残らない
    fn create(&self, generation: &str, deadline: Instant) -> Result<(), StoreError> {
        let unfinished = self.folder.join(format!("{UNFINISHED}{generation}"));
        File::create_new(&unfinished)?;
        #[cfg(test)]
        crate::stop::at("init:created");
        let mut conn = connect(&unfinished, OpenFlags::SQLITE_OPEN_READ_WRITE, deadline)?;
        configure(&conn)?;
        // 落ちたら捨てるファイルなので、復旧用のジャーナルは要らない
        set_journal_mode(&conn, "memory")?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.pragma_update(None, "application_id", APPLICATION_ID)?;
        tx.pragma_update(None, "user_version", SCHEMA_VERSION)?;
        tx.execute_batch(SCHEMA)?;
        tx.execute(
            "INSERT INTO meta(one, schema_version, generation) VALUES (1, ?1, ?2)",
            (SCHEMA_VERSION, generation),
        )?;
        #[cfg(test)]
        crate::stop::at("init:written");
        tx.commit()?;
        #[cfg(test)]
        crate::stop::at("init:committed");
        set_journal_mode(&conn, "wal")?;
        conn.close().map_err(|(_, error)| error)?;

        check_header(&read_header(&unfinished)?)?;
        File::options().write(true).open(&unfinished)?.sync_all()?;
        #[cfg(test)]
        crate::stop::at("init:ready");
        // 鍵を取らない操作が、作っている間にファイルを置いたかもしれない
        if self.check_files() != Err(StoreError::Missing) {
            return Err(unavailable("作っている間に、DBのファイルが置かれた"));
        }
        #[cfg(test)]
        crate::stop::at("init:checked");
        fs::rename(&unfinished, &self.db)?;
        sync_folder(&self.folder)?;
        #[cfg(test)]
        crate::stop::at("init:placed");
        match self.generation()? == generation {
            true => Ok(()),
            false => Err(unavailable("作ったDBに、別のDBの内容が混ざった")),
        }
    }

    /// 途中で落ちた `init` が残したファイルを消す。鍵を持って呼ぶ
    fn remove_unfinished(&self) -> Result<(), StoreError> {
        for entry in fs::read_dir(&self.folder)? {
            let entry = entry?;
            let name = entry.file_name();
            let ours = name
                .to_str()
                .and_then(|name| name.strip_prefix(UNFINISHED)?.split_at_checked(26))
                .is_some_and(|(generation, end)| {
                    is_ulid(generation) && ["", "-journal", "-wal", "-shm"].contains(&end)
                });
            if ours {
                fs::remove_file(entry.path())?;
            }
        }
        Ok(())
    }
}

fn unavailable(why: &str) -> StoreError {
    StoreError::Unavailable(why.into())
}

/// 大文字の26文字で、128ビットに収まるか
fn is_ulid(text: &str) -> bool {
    text.len() == 26
        && text.as_bytes()[0] <= b'7'
        && text
            .bytes()
            .all(|b| b"0123456789ABCDEFGHJKMNPQRSTVWXYZ".contains(&b))
}

fn exists(path: &Path) -> Result<bool, StoreError> {
    Ok(fs::exists(path)?)
}

/// SQLiteのファイルの先頭の100バイト。ファイルがなければ空
fn read_header(path: &Path) -> Result<Vec<u8>, StoreError> {
    let mut header = Vec::new();
    match File::open(path) {
        Ok(file) => file.take(100).read_to_end(&mut header)?,
        Err(error) if error.kind() == ErrorKind::NotFound => 0,
        Err(error) => return Err(error.into()),
    };
    Ok(header)
}

/// 先頭だけを見て、WMHの、扱える形のDBかを確かめる
fn check_header(header: &[u8]) -> Result<(), StoreError> {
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
    check_version(number(60).unwrap_or_default().into())?;
    // 読み方と書き方の版。2がWAL
    if header[18..20] != [2, 2] {
        return Err(unavailable("DBがWALを使っていない"));
    }
    Ok(())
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
    if pragma("application_id")? != APPLICATION_ID.into() {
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
            if *version == i64::from(SCHEMA_VERSION) && is_ulid(generation) =>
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
    Ok(conn)
}

/// 書く接続の設定。効いたことを、読み返して確かめる
pub(crate) fn configure(conn: &Connection) -> Result<(), StoreError> {
    for (name, value) in [
        ("secure_delete", 1), // 消した所を上書きする
        ("foreign_keys", 1),
        ("synchronous", 2), // FULL。確定した変更を、停電でも失わない
        ("fullfsync", 1),   // macOSで、記憶装置まで届いたことを確かめる
        ("checkpoint_fullfsync", 1),
    ] {
        conn.pragma_update(None, name, value)?;
        let now: i64 = conn.pragma_query_value(None, name, |r| r.get(0))?;
        if now != value {
            return Err(StoreError::Internal(format!("{name} を設定できない")));
        }
    }
    Ok(())
}

fn set_journal_mode(conn: &Connection, mode: &str) -> Result<(), StoreError> {
    let now: String = conn.pragma_update_and_check(None, "journal_mode", mode, |r| r.get(0))?;
    if now == mode {
        return Ok(());
    }
    Err(unavailable("この場所では、WALを使えない"))
}

/// 名前を変えたことを、記憶装置に届ける。Windowsでは、フォルダにこの操作がない
fn sync_folder(folder: &Path) -> std::io::Result<()> {
    if cfg!(unix) {
        File::open(folder)?.sync_all()?;
    }
    Ok(())
}
