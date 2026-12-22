//! 鍵とDBを開く所の試験。ほかのプロセスは、この試験の実行ファイルをもう一度起こして作る。

use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use rusqlite::Connection;
use rusqlite::config::DbConfig;

use crate::common::TempDir;
use crate::stop::{REACHED, STOP_AT};
use crate::{DataRoot, SCHEMA_VERSION, Settings, Store, StoreError};

const GENERATION: &str = "01QAP30VM0WSGZ9J9NX2JTGCT9";
const OTHER_GENERATION: &str = "01QAP30VM0EQENM13ZDN1N3G4V";
/// 子のプロセスに、データの根元を渡す環境変数
const ROOT: &str = "WMH_STORE_TEST_ROOT";

fn store(root: &Path, lock_wait: Duration) -> Store {
    let settings = Settings {
        lock_wait,
        ..Settings::default()
    };
    Store::new(&DataRoot::new(root.to_owned()).unwrap(), &settings)
}

/// 待たされるはずのない所で使う。上限が長いので、待てば時間で分かる
fn patient(root: &Path) -> Store {
    store(root, Duration::from_secs(60))
}

fn folder(root: &Path) -> PathBuf {
    root.join("main").join("underworld")
}

fn db(root: &Path) -> PathBuf {
    folder(root).join("wmh.sqlite3")
}

fn wal(root: &Path) -> PathBuf {
    folder(root).join("wmh.sqlite3-wal")
}

/// 起こしたプロセス。試験が途中で失敗しても残さない
struct Process(Child);

impl Process {
    /// `init` を行う子のプロセスを起こす。`stop_at` があれば、そこで止まる
    fn init(root: &Path, stop_at: Option<&str>) -> Self {
        let mut command = Command::new(std::env::current_exe().unwrap());
        command
            .args(["--exact", "tests::child_process", "--ignored"])
            .arg("--nocapture")
            .env(ROOT, root)
            .env_remove(STOP_AT)
            .stdout(Stdio::piped());
        if let Some(point) = stop_at {
            command.env(STOP_AT, point);
        }
        Self(command.spawn().unwrap())
    }

    /// 出力に `mark` が出るまで待つ。出ないまま終われば失敗
    fn wait_for(&mut self, mark: &str) {
        let output = BufReader::new(self.0.stdout.as_mut().unwrap());
        assert!(
            output.lines().any(|line| line.unwrap().contains(mark)),
            "「{mark}」が出ないまま終わった"
        );
    }

    fn kill(&mut self) {
        self.0.kill().unwrap();
        self.0.wait().unwrap();
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// 子のプロセスの中身。単独で流したときは何もしない
#[test]
#[ignore = "ほかの試験が、別のプロセスとして起こす"]
fn child_process() {
    let Some(root) = std::env::var_os(ROOT) else {
        return;
    };
    println!("result={:?}", patient(root.as_ref()).init(GENERATION));
}

#[test]
fn init_creates_the_database_once() {
    let dir = TempDir::new("init");
    let root = dir.join("root");
    let store = patient(&root);
    assert_eq!(store.init(GENERATION), Ok(()));
    assert_eq!(store.generation().as_deref(), Ok(GENERATION));
    assert_eq!(store.init(OTHER_GENERATION), Err(StoreError::AlreadyExists));
    assert_eq!(store.generation().as_deref(), Ok(GENERATION));
}

/// 断られた `init` は、やり直しを妨げない
#[test]
fn init_refuses_a_generation_that_is_not_an_ulid() {
    let dir = TempDir::new("generation");
    let store = patient(&dir.join("root"));
    for wrong in [
        "",
        "01qap30vm0wsgz9j9nx2jtgct9",
        "01QAP30VM0WSGZ9J9NX2JTGCTU",
    ] {
        let refused = store.init(wrong);
        assert!(matches!(refused, Err(StoreError::Internal(_))), "{wrong}");
        assert_eq!(store.generation(), Err(StoreError::Missing));
    }
    assert_eq!(store.init(GENERATION), Ok(()));
}

#[test]
fn only_init_creates_the_database() {
    let dir = TempDir::new("missing");
    let root = dir.join("root");
    assert_eq!(patient(&root).generation(), Err(StoreError::Missing));
    assert!(!root.exists());

    fs::create_dir_all(folder(&root)).unwrap();
    assert_eq!(patient(&root).generation(), Err(StoreError::Missing));
    assert!(!db(&root).exists());
}

/// WMH-31 の前提と、WMH-27 の前提
#[test]
fn connections_use_the_required_settings() {
    let dir = TempDir::new("pragmas");
    let root = dir.join("root");
    let store = patient(&root);
    store.init(GENERATION).unwrap();
    let conn = store.open(Instant::now()).unwrap();
    for (name, expected) in [
        ("secure_delete", 1),
        ("foreign_keys", 1),
        ("synchronous", 2),
        ("fullfsync", 1),
        ("checkpoint_fullfsync", 1),
    ] {
        let value: i64 = conn.pragma_query_value(None, name, |r| r.get(0)).unwrap();
        assert_eq!(value, expected, "{name}");
    }
    let mode: String = conn
        .pragma_query_value(None, "journal_mode", |r| r.get(0))
        .unwrap();
    assert_eq!(mode, "wal");
}

/// WMH-12。`init` の途中で止まると、確定の前なら何もなく、やり直せる。後ならすべてある
#[test]
fn wmh_12_init_stopped_midway_leaves_all_or_nothing() {
    for (point, done) in [
        ("init:locked", false),
        ("init:opened", false),
        ("init:wal", false),
        ("init:written", false),
        ("init:committed", true),
    ] {
        let dir = TempDir::new("init-stop");
        let root = dir.join("root");
        let mut child = Process::init(&root, Some(point));
        child.wait_for(REACHED);
        child.kill();

        let store = patient(&root);
        let started = Instant::now();
        if done {
            assert_eq!(store.generation().as_deref(), Ok(GENERATION), "{point}");
            let again = store.init(OTHER_GENERATION);
            assert_eq!(again, Err(StoreError::AlreadyExists), "{point}");
        } else {
            assert_eq!(store.generation(), Err(StoreError::Missing), "{point}");
            assert_eq!(store.init(OTHER_GENERATION), Ok(()), "{point}");
            let generation = store.generation();
            assert_eq!(generation.as_deref(), Ok(OTHER_GENERATION), "{point}");
        }
        assert!(started.elapsed() < Duration::from_secs(30), "{point}");
        let conn = Connection::open(db(&root)).unwrap();
        let check: String = conn
            .pragma_query_value(None, "integrity_check", |r| r.get(0))
            .unwrap();
        assert_eq!(check, "ok", "{point}");
    }
}

/// 12章「同じ鍵」。上限まで待って `busy` を返し、放されれば待っていた方が取る
#[test]
fn the_lock_is_waited_for_and_freed_when_its_holder_dies() {
    let dir = TempDir::new("lock");
    let root = dir.join("root");
    let mut child = Process::init(&root, Some("init:locked"));
    child.wait_for(REACHED);

    let limit = Duration::from_millis(300);
    let started = Instant::now();
    assert_eq!(store(&root, limit).init(GENERATION), Err(StoreError::Busy));
    assert!(started.elapsed() >= limit);
    assert!(!db(&root).exists());

    std::thread::scope(|scope| {
        let waiting = scope.spawn(|| patient(&root).init(OTHER_GENERATION));
        std::thread::sleep(Duration::from_millis(100));
        assert!(!waiting.is_finished());
        let killed = Instant::now();
        child.kill();
        assert_eq!(waiting.join().unwrap(), Ok(()));
        assert!(killed.elapsed() < Duration::from_secs(30));
    });
}

/// 読むだけなら、鍵を取らない
#[test]
fn reading_does_not_take_the_lock() {
    let dir = TempDir::new("read");
    let root = dir.join("root");
    patient(&root).init(GENERATION).unwrap();
    let mut child = Process::init(&root, Some("init:locked"));
    child.wait_for(REACHED);
    let reader = store(&root, Duration::ZERO);
    assert_eq!(reader.generation().as_deref(), Ok(GENERATION));
}

#[test]
fn concurrent_init_creates_the_database_once() {
    let dir = TempDir::new("init-race");
    let root = dir.join("root");
    let children: Vec<_> = (0..6).map(|_| Process::init(&root, None)).collect();
    let mut results: Vec<String> = children
        .into_iter()
        .map(|mut child| {
            let output = BufReader::new(child.0.stdout.as_mut().unwrap());
            let line = output.lines().map(Result::unwrap);
            line.filter_map(|l| Some(l.split_once("result=")?.1.to_owned()))
                .next()
                .unwrap()
        })
        .collect();
    results.sort();
    assert_eq!(results[..5], ["Err(AlreadyExists)"; 5]);
    assert_eq!(results[5], "Ok(())");
    assert_eq!(patient(&root).generation().as_deref(), Ok(GENERATION));
}

/// 落ちた後のように、WALにだけ新しい内容があるDBにする
fn set_version_only_in_wal(root: &Path, version: u32) {
    let conn = Connection::open(db(root)).unwrap();
    conn.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)
        .unwrap();
    conn.execute("UPDATE meta SET schema_version = ?1", [version])
        .unwrap();
}

/// WMH-38。落ちた後のWALが残っていても、DBファイルもWALも変えない
#[test]
fn wmh_38_a_newer_database_is_left_untouched() {
    let dir = TempDir::new("newer");
    let root = dir.join("root");
    let store = patient(&root);
    store.init(GENERATION).unwrap();
    set_version_only_in_wal(&root, SCHEMA_VERSION + 1);
    let files = || (fs::read(db(&root)).unwrap(), fs::read(wal(&root)).unwrap());
    let before = files();
    assert!(!before.1.is_empty());

    let newer = StoreError::NewerSchema {
        found: i64::from(SCHEMA_VERSION) + 1,
        known: SCHEMA_VERSION,
    };
    assert_eq!(store.generation(), Err(newer.clone()));
    assert_eq!(store.init(OTHER_GENERATION), Err(newer));
    assert!(files() == before);
    let mut names: Vec<_> = fs::read_dir(folder(&root))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|name| !name.ends_with("-shm"))
        .collect();
    names.sort();
    assert_eq!(names, ["lock", "wmh.sqlite3", "wmh.sqlite3-wal"]);
}

/// WMHのものと分からないDBと、壊れたDBは、作り直さず、変えない
#[test]
fn an_unknown_or_broken_database_is_not_replaced() {
    let dir = TempDir::new("unknown");
    for (name, sql) in [
        ("no-meta", "CREATE TABLE t(x);"),
        (
            "empty-meta",
            "CREATE TABLE meta(schema_version, generation);",
        ),
        (
            "other-meta",
            "CREATE TABLE meta(x); INSERT INTO meta VALUES (1);",
        ),
        ("not-a-database", ""),
        ("lost-database", ""),
    ] {
        let root = dir.join(name);
        fs::create_dir_all(folder(&root)).unwrap();
        match name {
            "not-a-database" => fs::write(db(&root), "架空の、DBではない中身".repeat(300)),
            // DBが空になり、WALだけに内容が残っている
            "lost-database" => {
                fs::write(db(&root), "").unwrap();
                fs::write(wal(&root), "架空の、残ったWAL")
            }
            _ => {
                let conn = Connection::open(db(&root)).unwrap();
                conn.execute_batch(sql).unwrap();
                Ok(())
            }
        }
        .unwrap();
        let files = || (fs::read(db(&root)).unwrap(), fs::read(wal(&root)).ok());
        let before = files();
        let store = patient(&root);
        for result in [store.generation().map(drop), store.init(GENERATION)] {
            let unavailable = matches!(result, Err(StoreError::Unavailable(_)));
            assert!(unavailable, "{name}: {result:?}");
        }
        assert!(files() == before, "{name}");
    }
}
