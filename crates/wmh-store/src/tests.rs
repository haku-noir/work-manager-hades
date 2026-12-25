//! 鍵とDBを開く所の試験。ほかのプロセスは、この試験の実行ファイルをもう一度起こして作る。

use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use rusqlite::config::DbConfig;
use rusqlite::{Connection, OpenFlags};

use crate::common::TempDir;
use crate::lock::wait_until;
use crate::stop::{self, REACHED, STOP_AT, interrupt};
use crate::store::{APPLICATION_ID, READ_WAIT, configure, connect};
use crate::{
    ChangeError, CosmosFile, DataRoot, Places, SCHEMA_VERSION, Settings, Store, StoreError,
};
use crate::{claim_data_root, data_root};

mod backup;
mod change;
mod changes;
mod export;
mod notes;
mod redact;
mod restore;
use change::Fresh;
use wmh_rules::Ids;
use wmh_rules::ids::OpId;

const GENERATION: &str = "01QAP30VM0WSGZ9J9NX2JTGCT9";
const OTHER_GENERATION: &str = "01QAP30VM0EQENM13ZDN1N3G4V";
/// 子のプロセスに、データの根元を渡す環境変数
const ROOT: &str = "WMH_STORE_TEST_ROOT";
/// 子のプロセスにさせることを渡す環境変数
const TASK: &str = "WMH_STORE_TEST_TASK";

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

/// 読むだけの接続は、待つ上限が0でも、SQLiteが短く取る鍵が空くのを、少し待つ。書く接続は待たない
#[test]
fn reading_waits_a_little_whatever_the_setting() {
    let dir = TempDir::new("read-wait");
    let root = dir.join("root");
    init(&patient(&root), GENERATION).unwrap();
    let store = store(&root, Duration::ZERO);
    let held = || {
        let conn = Connection::open(&store.db).unwrap();
        let sql = "PRAGMA locking_mode = EXCLUSIVE; BEGIN EXCLUSIVE; COMMIT";
        conn.execute_batch(sql).unwrap();
        conn
    };
    let read = || store.read(|_| Ok::<_, StoreError>(()));
    let (conn, begun) = (held(), Instant::now());
    let own = store.open_to_write(Instant::now()).map(drop);
    assert_eq!(own, Err(StoreError::Busy));
    assert!(begun.elapsed() < READ_WAIT / 2, "{:?}", begun.elapsed());
    std::thread::scope(|scope| {
        scope.spawn(move || {
            std::thread::sleep(READ_WAIT / 4);
            drop(conn);
        });
        assert_eq!(read(), Ok(()));
    });
    // 空かなければ、いつまでも待たずに断る
    let (_conn, begun) = (held(), Instant::now());
    assert_eq!(read(), Err(StoreError::Busy));
    assert!(begun.elapsed() >= READ_WAIT / 2, "{:?}", begun.elapsed());
}

/// 最初の管理者だけがいるDBを作る。呼ぶたびに、違う操作になる
fn init(store: &Store, generation: &str) -> Result<(), StoreError> {
    match change::init(store, generation, OpId(Fresh.next())) {
        Ok(_) => Ok(()),
        Err(ChangeError::Store(error)) => Err(error),
        Err(other) => panic!("{other:?}"),
    }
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

fn journal(root: &Path) -> PathBuf {
    folder(root).join("wmh.sqlite3-journal")
}

/// 起こしたプロセス。試験が途中で失敗しても残さない
struct Process(Child);

impl Process {
    /// `init` を行う子のプロセスを起こす。`stop_at` があれば、そこで止まる
    fn init(root: &Path, stop_at: Option<&str>) -> Self {
        Self::start(root, stop_at, "init")
    }

    fn start(root: &Path, stop_at: Option<&str>, task: &str) -> Self {
        Self::start_in(root, stop_at, task, None)
    }

    /// `temporary` があれば、OSの一時フォルダの代わりにする
    fn start_in(root: &Path, stop_at: Option<&str>, task: &str, temporary: Option<&Path>) -> Self {
        let mut command = Command::new(std::env::current_exe().unwrap());
        command
            .args(["--exact", "tests::child_process", "--ignored"])
            .arg("--nocapture")
            .env(ROOT, root)
            .env(TASK, task)
            .env_remove(STOP_AT)
            .stdout(Stdio::piped());
        if let Some(point) = stop_at {
            command.env(STOP_AT, point);
        }
        for name in temporary.map_or(&[][..], |_| &["TMP", "TEMP", "TMPDIR", "SQLITE_TMPDIR"]) {
            command.env(name, temporary.unwrap());
        }
        Self(command.spawn().unwrap())
    }

    /// 終わるまで待ち、`result=` の後を順に返す
    fn results(mut self) -> Vec<String> {
        let output = BufReader::new(self.0.stdout.as_mut().unwrap());
        let results = output.lines().map(Result::unwrap);
        let results = results.filter_map(|line| Some(line.split_once("result=")?.1.to_owned()));
        let results = results.collect();
        assert!(self.0.wait().unwrap().success());
        results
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
    let root = Path::new(&root);
    match std::env::var(TASK).unwrap().as_str() {
        "init" => println!("result={:?}", init(&patient(root), GENERATION)),
        "claim" => println!("result={:?}", claim_data_root(&places(root))),
        task if task.starts_with("back ") => backup::child(&patient(root), &task[5..]),
        task if task.starts_with("export ") => export::child(&patient(root), &task[7..]),
        task if task.starts_with("redact ") => redact::child(&patient(root), &task[7..]),
        task if task.starts_with("rescue ") => restore::rescue(&patient(root), &task[7..]),
        task if task.starts_with("restore ") => restore::child(&patient(root), &task[8..]),
        task if task.starts_with("shut ") => notes::child(&patient(root), &task[5..]),
        task => change::child(&patient(root), task),
    }
}

fn places(root: &Path) -> Places {
    Places {
        data: None,
        config_dir: root.join("config"),
        default_root: root.join("default"),
    }
}

/// 設定ファイルを作る途中で止まっても、書きかけは見えず、やり直せる
#[test]
fn claiming_stopped_midway_can_be_done_again() {
    let results = [CosmosFile::Created, CosmosFile::Same];
    for (point, expected) in stop::CLAIM.into_iter().zip(results) {
        let dir = TempDir::new("claim-stop");
        let root = dir.join("root");
        let mut child = Process::start(&root, Some(point), "claim");
        child.wait_for(REACHED);
        child.kill();
        let places = places(&root);
        let cosmos = places.config_dir.join("cosmos.toml");
        assert_eq!(cosmos.exists(), expected == CosmosFile::Same, "{point}");
        let (claimed, file) = claim_data_root(&places).unwrap();
        assert_eq!((claimed.path(), file), (&*places.default_root, expected));
        assert_eq!(data_root(&places), Ok(claimed));
    }
}

#[test]
fn init_creates_the_database_once() {
    let dir = TempDir::new("init");
    let root = dir.join("root");
    let store = patient(&root);
    assert_eq!(init(&store, GENERATION), Ok(()));
    assert_eq!(store.generation().as_deref(), Ok(GENERATION));
    assert_eq!(
        init(&store, OTHER_GENERATION),
        Err(StoreError::AlreadyExists)
    );
    assert_eq!(store.generation().as_deref(), Ok(GENERATION));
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
    init(&store, GENERATION).unwrap();
    let conn = connect(
        &db(&root),
        OpenFlags::SQLITE_OPEN_READ_WRITE,
        Instant::now(),
    )
    .unwrap();
    configure(&conn).unwrap();
    for (name, expected) in [
        ("secure_delete", 1),
        ("foreign_keys", 1),
        ("recursive_triggers", 1),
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

/// ファイルを見ている間に、ほかのプロセスがDBを作っても、壊れたものと見誤らない
#[test]
fn a_database_made_while_looking_is_not_taken_for_broken() {
    let dir = TempDir::new("looking");
    let root = dir.join("root");
    fs::create_dir_all(folder(&root)).unwrap();
    let other = root.clone();
    interrupt("read:files", move || {
        assert_eq!(init(&patient(&other), GENERATION), Ok(()));
        assert!(wal(&other).exists());
    });
    assert_eq!(patient(&root).generation().as_deref(), Ok(GENERATION));
}

/// WMH-12。`init` の途中で止まると、確定の前なら何もなく、やり直せる。後ならすべてある
#[test]
fn wmh_12_init_stopped_midway_leaves_all_or_nothing() {
    for point in stop::INIT {
        let done = point == "init:placed";
        let dir = TempDir::new("init-stop");
        let root = dir.join("root");
        let mut child = Process::init(&root, Some(point));
        child.wait_for(REACHED);
        child.kill();

        let store = patient(&root);
        let started = Instant::now();
        if done {
            assert_eq!(store.generation().as_deref(), Ok(GENERATION), "{point}");
            let again = init(&store, OTHER_GENERATION);
            assert_eq!(again, Err(StoreError::AlreadyExists), "{point}");
        } else {
            assert_eq!(store.generation(), Err(StoreError::Missing), "{point}");
            assert_eq!(init(&store, OTHER_GENERATION), Ok(()), "{point}");
            let generation = store.generation();
            assert_eq!(generation.as_deref(), Ok(OTHER_GENERATION), "{point}");
        }
        assert!(started.elapsed() < Duration::from_secs(30), "{point}");
        let names: Vec<_> = contents(&root).into_iter().map(|(name, _)| name).collect();
        assert_eq!(names, ["lock", "wmh.sqlite3"], "{point}");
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
    assert_eq!(
        init(&store(&root, limit), GENERATION),
        Err(StoreError::Busy)
    );
    assert!(started.elapsed() >= limit);
    assert!(!db(&root).exists());

    std::thread::scope(|scope| {
        let waiting = scope.spawn(|| init(&patient(&root), OTHER_GENERATION));
        std::thread::sleep(Duration::from_millis(100));
        assert!(!waiting.is_finished());
        let killed = Instant::now();
        child.kill();
        assert_eq!(waiting.join().unwrap(), Ok(()));
        assert!(killed.elapsed() < Duration::from_secs(30));
    });
}

/// 眠っている間に上限を過ぎたら、その時に空いていても取らない
#[test]
fn nothing_is_tried_after_the_deadline() {
    let start = Instant::now();
    let at = |ms| start + Duration::from_millis(ms);
    for (limit, freed, expected) in [
        (25, 25, false),
        (25, 26, false),
        (25, 15, true),
        (0, 0, true),
    ] {
        let clock = std::cell::Cell::new(start);
        let taken = wait_until(
            at(limit),
            || clock.get(),
            |time| clock.set(clock.get() + time),
            || Ok::<_, ()>(clock.get() >= at(freed)),
        );
        assert_eq!(taken, Ok(expected), "{limit} {freed}");
    }
}

/// 読むだけなら、鍵を取らない
#[test]
fn reading_does_not_take_the_lock() {
    let dir = TempDir::new("read");
    let root = dir.join("root");
    init(&patient(&root), GENERATION).unwrap();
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
    let mut results: Vec<_> = children.into_iter().flat_map(Process::results).collect();
    results.sort();
    assert_eq!(results[..5], ["Err(AlreadyExists)"; 5]);
    assert_eq!(results[5], "Ok(())");
    assert_eq!(patient(&root).generation().as_deref(), Ok(GENERATION));
}

/// フォルダにあるもの全部の、名前と中身。共有メモリと、空のWALは、読むだけでもできてよいので除く
fn contents(root: &Path) -> Vec<(String, Vec<u8>)> {
    let mut all: Vec<_> = fs::read_dir(folder(root))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        // 控えの場所は、`notes` の試験で見る
        .filter(|path| !path.is_dir())
        .map(|path| {
            let name = path.file_name().unwrap().to_str().unwrap().to_owned();
            (name, fs::read(path).unwrap())
        })
        .filter(|(name, bytes)| {
            !name.ends_with("-shm") && !(name.ends_with("-wal") && bytes.is_empty())
        })
        .collect();
    all.sort();
    all
}

/// 読んでも `init` でも変更でも、`expected` で断り、何も変えない
fn assert_left_alone(root: &Path, name: &str, expected: impl Fn(&StoreError) -> bool) {
    // `init` が作る鍵のファイルは、先に置いておく
    fs::write(folder(root).join("lock"), "").unwrap();
    let before = contents(root);
    let store = patient(root);
    for operation in ["read", "init", "change"] {
        let result = match operation {
            "read" => store.generation().map(drop),
            "init" => init(&store, OTHER_GENERATION),
            _ => change::attempt(&store),
        };
        let refused = result.as_ref().is_err_and(&expected);
        assert!(refused, "{name} {operation}: {result:?}");
        assert!(
            contents(root) == before,
            "{name} {operation}: 中身が変わった"
        );
    }
}

fn unavailable(error: &StoreError) -> bool {
    matches!(error, StoreError::Unavailable(_))
}

fn newer(error: &StoreError) -> bool {
    *error
        == StoreError::NewerSchema {
            found: i64::from(SCHEMA_VERSION) + 1,
            known: SCHEMA_VERSION,
        }
}

/// 落ちた後のように、閉じてもWALを残す接続
fn raw(root: &Path) -> Connection {
    fs::create_dir_all(folder(root)).unwrap();
    let conn = Connection::open(db(root)).unwrap();
    conn.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)
        .unwrap();
    conn
}

/// WMHのDBだという印と、形の版を書く
fn mark(conn: &Connection, version: u32) {
    conn.pragma_update(None, "application_id", APPLICATION_ID)
        .unwrap();
    conn.pragma_update(None, "user_version", version).unwrap();
}

/// `init` で作ったDB
fn made(dir: &TempDir, name: &str) -> PathBuf {
    let root = dir.join(name);
    init(&patient(&root), GENERATION).unwrap();
    root
}

fn set_newer(conn: &Connection) {
    mark(conn, SCHEMA_VERSION + 1);
    conn.execute("UPDATE meta SET schema_version = schema_version + 1", [])
        .unwrap();
}

/// WMH-38。新しい版が本体にあっても、落ちた後のWALにだけあっても、変えない
#[test]
fn wmh_38_a_newer_database_is_left_untouched() {
    let dir = TempDir::new("newer");
    let root = made(&dir, "in-wal");
    set_newer(&raw(&root));
    assert!(!fs::read(wal(&root)).unwrap().is_empty());
    assert_left_alone(&root, "in-wal", newer);

    let root = made(&dir, "in-body");
    set_newer(&Connection::open(db(&root)).unwrap());
    assert_left_alone(&root, "in-body", newer);
    // 開く前に断るので、共有メモリもWALもできない
    assert!(!wal(&root).exists());
    assert_eq!(contents(&root).len(), 2);
}

/// WMH-38。WALを使わない設定にしたDBと、書き込みの途中で落ちてジャーナルが残ったDBは、WMHの外の
/// 道具で触ったもの。変更の操作でも、復旧も設定の直しもせず、何も変えない
#[test]
fn wmh_38_a_database_touched_by_other_tools_is_left_untouched() {
    let dir = TempDir::new("journal");
    for (name, is_newer) in [("same", false), ("newer", true)] {
        let source = made(&dir, &format!("{name}-source"));
        let conn = Connection::open(db(&source)).unwrap();
        if is_newer {
            set_newer(&conn);
        }
        let mode =
            conn.pragma_update_and_check(None, "journal_mode", "delete", |r| r.get::<_, String>(0));
        assert_eq!(mode.unwrap(), "delete");
        conn.execute_batch(
            "CREATE TABLE filler(x);
             INSERT INTO filler VALUES (zeroblob(400000));",
        )
        .unwrap();
        let expected = if is_newer { newer } else { unavailable };
        assert_left_alone(&source, "WALでない", expected);

        conn.execute_batch(
            "PRAGMA cache_size = 5;
             BEGIN IMMEDIATE;
             UPDATE filler SET x = randomblob(400000);",
        )
        .unwrap();
        let root = dir.join(name);
        fs::create_dir_all(folder(&root)).unwrap();
        fs::copy(db(&source), db(&root)).unwrap();
        fs::copy(journal(&source), journal(&root)).unwrap();
        assert!(fs::metadata(journal(&root)).unwrap().len() > 100_000);
        assert_left_alone(&root, name, unavailable);
    }

    // WALにだけ新しい版があり、ジャーナルもある
    let root = made(&dir, "both");
    set_newer(&raw(&root));
    fs::copy(journal(&dir.join("same")), journal(&root)).unwrap();
    assert_left_alone(&root, "both", unavailable);
}

/// 確定した内容がWALにだけあり、そのWALが壊れていても、未作成とみなして作り直さない
#[test]
fn a_database_with_a_broken_wal_is_not_replaced() {
    let dir = TempDir::new("broken-wal");
    for marked in [false, true] {
        // WALの印、検査値、フレームの見出し、フレームの中身
        for at in [0, 24, 40, 100] {
            let name = format!("{marked}-{at}");
            let root = dir.join(&name);
            let conn = raw(&root);
            if marked {
                mark(&conn, SCHEMA_VERSION);
            }
            conn.pragma_update(None, "journal_mode", "wal").unwrap();
            conn.execute_batch(
                "CREATE TABLE meta(one, schema_version, generation);
                 INSERT INTO meta VALUES (1, 1, '01QAP30VM0WSGZ9J9NX2JTGCT9');",
            )
            .unwrap();
            drop(conn);
            let mut bytes = fs::read(wal(&root)).unwrap();
            bytes[at] ^= 0xff;
            fs::write(wal(&root), bytes).unwrap();
            assert_left_alone(&root, &name, unavailable);
        }
    }
}

/// `init` の途中で、鍵を取らない操作が置いたファイルを、上書きしない
#[test]
fn files_placed_during_init_are_not_overwritten() {
    let dir = TempDir::new("placed");
    let other = made(&dir, "other");
    set_newer(&Connection::open(db(&other)).unwrap());
    for name in ["wmh.sqlite3", "wmh.sqlite3-wal", "wmh.sqlite3-journal"] {
        let root = dir.join(name);
        let (from, to) = (db(&other), folder(&root).join(name));
        interrupt("init:ready", move || {
            fs::copy(from, to).unwrap();
        });
        let refused = init(&patient(&root), GENERATION);
        assert!(
            refused.as_ref().is_err_and(unavailable),
            "{name}: {refused:?}"
        );
        let placed = (name.to_owned(), fs::read(db(&other)).unwrap());
        assert!(contents(&root) == [("lock".into(), Vec::new()), placed]);
    }
}

/// 名前を変えるのと同時に、別のDBのWALが置かれたら、作れたことにしない
#[test]
fn init_reads_back_what_it_made() {
    let dir = TempDir::new("mixed");
    let other = made(&dir, "other");
    raw(&other)
        .execute("UPDATE meta SET generation = ?1", [OTHER_GENERATION])
        .unwrap();
    let root = dir.join("root");
    let (from, to) = (wal(&other), wal(&root));
    interrupt("init:checked", move || {
        fs::copy(from, to).unwrap();
    });
    let refused = init(&patient(&root), GENERATION);
    assert!(refused.as_ref().is_err_and(unavailable), "{refused:?}");
}

/// WMHのものと分からないDBと、壊れたDBは、作り直さず、変えない
#[test]
fn an_unknown_or_broken_database_is_not_replaced() {
    let dir = TempDir::new("unknown");
    for (name, sql) in [
        ("no-mark", "CREATE TABLE meta(x);"),
        (
            "other-mark",
            "PRAGMA application_id = 7; PRAGMA user_version = 1;",
        ),
        ("only-mark", ""),
    ] {
        let root = dir.join(name);
        let conn = raw(&root);
        if name == "only-mark" {
            mark(&conn, SCHEMA_VERSION);
        }
        conn.pragma_update(None, "journal_mode", "wal").unwrap();
        conn.execute_batch(sql).unwrap();
        drop(conn);
        assert_left_alone(&root, name, unavailable);
    }

    let text = "架空の、DBではない中身";
    for (name, body, beside) in [
        ("not-a-database", Some(text.repeat(300)), None),
        ("too-short", Some("SQLite format 3\0".into()), None),
        ("empty-with-wal", Some(String::new()), Some("-wal")),
        ("empty-with-journal", Some(String::new()), Some("-journal")),
        ("only-wal", None, Some("-wal")),
        ("only-journal", None, Some("-journal")),
    ] {
        let root = dir.join(name);
        fs::create_dir_all(folder(&root)).unwrap();
        if let Some(body) = body {
            fs::write(db(&root), body).unwrap();
        }
        if let Some(end) = beside {
            fs::write(folder(&root).join(format!("wmh.sqlite3{end}")), text).unwrap();
        }
        assert_left_alone(&root, name, unavailable);
    }

    // 空の本体だけなら、まだ作っていないのと同じ
    let root = dir.join("empty");
    fs::create_dir_all(folder(&root)).unwrap();
    fs::write(db(&root), "").unwrap();
    assert_eq!(patient(&root).generation(), Err(StoreError::Missing));
    assert_eq!(init(&patient(&root), GENERATION), Ok(()));
}

/// 印と版が合っていても、`meta` の中身が決まった形でなければ読まない
#[test]
fn a_database_with_wrong_meta_is_not_read() {
    let dir = TempDir::new("meta");
    let good = "'01QAP30VM0WSGZ9J9NX2JTGCT9'";
    for (name, columns, rows) in [
        ("no-table", "", String::new()),
        ("no-row", "one, schema_version, generation", String::new()),
        ("no-column", "one, schema_version", "(1, 1)".into()),
        (
            "two-rows",
            "one, schema_version, generation",
            format!("(1, 1, {good}), (2, 2, {good})"),
        ),
        (
            "not-one",
            "one, schema_version, generation",
            format!("(2, 1, {good})"),
        ),
        (
            "old-version",
            "one, schema_version, generation",
            format!("(1, 0, {good})"),
        ),
        (
            "bad-generation",
            "one, schema_version, generation",
            "(1, 1, 'x')".into(),
        ),
        (
            "nul-generation",
            "one, schema_version, generation",
            format!("(1, 1, {good} || char(0) || 'extra')"),
        ),
        (
            "null-generation",
            "one, schema_version, generation",
            "(1, 1, NULL)".into(),
        ),
    ] {
        let root = dir.join(name);
        let conn = raw(&root);
        mark(&conn, SCHEMA_VERSION);
        conn.pragma_update(None, "journal_mode", "wal").unwrap();
        let table = if columns.is_empty() { "other" } else { "meta" };
        let columns = if columns.is_empty() { "x" } else { columns };
        conn.execute_batch(&format!("CREATE TABLE {table}({columns});"))
            .unwrap();
        if !rows.is_empty() {
            conn.execute_batch(&format!("INSERT INTO meta VALUES {rows};"))
                .unwrap();
        }
        drop(conn);
        assert_left_alone(&root, name, unavailable);
    }
}
