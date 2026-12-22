//! DBの場所と、作り方、開き方。

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use rusqlite::config::DbConfig;
use rusqlite::{Connection, OpenFlags, OptionalExtension, TransactionBehavior};

use crate::config::{DataRoot, MAX_WAIT};
use crate::lock::Lock;
use crate::{SCHEMA_VERSION, Settings, StoreError};

/// 表の定義。`meta` の `schema_version` は、形の版が変わっても、同じ名前で同じ所に置く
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
            db: folder.join("wmh.sqlite3"),
            folder,
            wait: settings.lock_wait.min(MAX_WAIT),
        }
    }

    /// DBを作る。`generation` は、最初の世代のULID
    pub fn init(&self, generation: &str) -> Result<(), StoreError> {
        fs::create_dir_all(&self.folder)?;
        let deadline = self.deadline();
        let _lock = Lock::acquire(&self.folder.join("lock"), deadline)?;
        #[cfg(test)]
        crate::stop::at("init:locked");
        match self.open(deadline) {
            Err(StoreError::Missing) => self.create(generation, deadline),
            Err(error) => Err(error),
            Ok(_) => Err(StoreError::AlreadyExists),
        }
    }

    /// DBの世代。控えから戻すと変わる
    pub fn generation(&self) -> Result<String, StoreError> {
        let conn = self.open(self.deadline())?;
        Ok(conn.query_row("SELECT generation FROM meta", [], |r| r.get(0))?)
    }

    fn deadline(&self) -> Instant {
        Instant::now() + self.wait
    }

    /// 今あるDBを開き、形の版を確かめる。
    ///
    /// 閉じるときにWALを反映しない。新しい形のDBに何も書かないため（WMH-38）
    pub(crate) fn open(&self, deadline: Instant) -> Result<Connection, StoreError> {
        if size(&self.db)? == 0 {
            // 空のDBを開くと、SQLiteは残っているWALを消す
            return Err(match size(&self.wal())? {
                0 => StoreError::Missing,
                _ => StoreError::Unavailable("DBがなく、WALだけが残っている".into()),
            });
        }
        let conn = connect(&self.db, OpenFlags::empty(), deadline)?;
        conn.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)?;
        check_form(&conn)?;
        configure(&conn)?;
        let mode: String = conn.pragma_query_value(None, "journal_mode", |r| r.get(0))?;
        require_wal(&mode)?;
        Ok(conn)
    }

    /// 表のないDBに、表と世代を一度に書く。途中で落ちて表がないまま残れば、やり直せる
    fn create(&self, generation: &str, deadline: Instant) -> Result<(), StoreError> {
        let mut conn = connect(&self.db, OpenFlags::SQLITE_OPEN_CREATE, deadline)?;
        configure(&conn)?;
        #[cfg(test)]
        crate::stop::at("init:opened");
        let mode: String =
            conn.pragma_update_and_check(None, "journal_mode", "wal", |r| r.get(0))?;
        require_wal(&mode)?;
        #[cfg(test)]
        crate::stop::at("init:wal");
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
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
        Ok(())
    }

    fn wal(&self) -> PathBuf {
        self.folder.join("wmh.sqlite3-wal")
    }
}

/// ファイルの大きさ。なければ0
fn size(path: &Path) -> Result<u64, StoreError> {
    match fs::metadata(path) {
        Ok(found) => Ok(found.len()),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(0),
        Err(error) => Err(error.into()),
    }
}

/// SQLiteの待ちも、`deadline` までにする
fn connect(path: &Path, more: OpenFlags, deadline: Instant) -> Result<Connection, StoreError> {
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX | more;
    let conn = Connection::open_with_flags(path, flags)?;
    conn.busy_timeout(deadline.saturating_duration_since(Instant::now()))?;
    Ok(conn)
}

/// WMHの、扱える形のDBかを確かめる。読むだけで、何も書かない
fn check_form(conn: &Connection) -> Result<(), StoreError> {
    let (objects, meta): (i64, i64) = conn.query_row(
        "SELECT count(*), count(*) FILTER (WHERE name = 'meta') FROM sqlite_schema",
        [],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    if objects == 0 {
        return Err(StoreError::Missing);
    }
    let unknown = || StoreError::Unavailable("WMHのDBの形ではない".into());
    if meta == 0 || !conn.column_exists(None, "meta", "schema_version")? {
        return Err(unknown());
    }
    let found: Option<i64> = conn
        .query_row("SELECT schema_version FROM meta", [], |r| r.get(0))
        .optional()?;
    let known = SCHEMA_VERSION;
    match found {
        Some(found) if found == i64::from(known) => Ok(()),
        Some(found) if found > i64::from(known) => Err(StoreError::NewerSchema { found, known }),
        _ => Err(unknown()),
    }
}

/// 接続ごとの設定。効いたことを、読み返して確かめる
fn configure(conn: &Connection) -> Result<(), StoreError> {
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

fn require_wal(mode: &str) -> Result<(), StoreError> {
    if mode == "wal" {
        return Ok(());
    }
    Err(StoreError::Unavailable("DBがWALを使っていない".into()))
}
