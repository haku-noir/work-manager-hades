//! 設計が前提にしている SQLite の振る舞いを、同梱の版で確かめる（docs/reasons.md「確かめたこと」）。
//! データはすべて架空で、一時フォルダにだけ作る。

use std::fs;
use std::path::{Path, PathBuf};

use rusqlite::backup::{Backup, StepResult};
use rusqlite::config::DbConfig;
use rusqlite::{Connection, ErrorCode};

mod common;
use common::TempDir;

/// 消す対象の、架空の秘密
const SECRET: &str = "KAKUU-AIKOTOBA-7Q2M";

/// WALの接続を開く。待たずに結果が返り、WALは自動で反映しない
fn open(path: &Path) -> Connection {
    let conn = Connection::open(path).unwrap();
    conn.busy_timeout(std::time::Duration::ZERO).unwrap();
    conn.pragma_update(None, "journal_mode", "wal").unwrap();
    conn.pragma_update(None, "wal_autocheckpoint", 0).unwrap();
    conn
}

fn secure_delete(conn: &Connection) -> i64 {
    conn.query_row("PRAGMA secure_delete", [], |r| r.get(0))
        .unwrap()
}

fn overwrite_on_delete(conn: &Connection) {
    conn.pragma_update(None, "secure_delete", "on").unwrap();
    assert_eq!(secure_delete(conn), 1);
}

/// WALを反映して切り詰める。ほかの接続が妨げてできなければ偽
fn truncate_wal(conn: &Connection) -> bool {
    let busy: i64 = conn
        .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| r.get(0))
        .unwrap();
    busy == 0
}

fn wal_of(db: &Path) -> PathBuf {
    let mut name = db.as_os_str().to_owned();
    name.push("-wal");
    name.into()
}

fn holds(path: &Path, needle: &[u8]) -> bool {
    match fs::read(path) {
        Ok(bytes) => bytes.windows(needle.len()).any(|w| w == needle),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
        Err(e) => panic!("{e}"),
    }
}

/// ファイルに、秘密か、その8バイト以上の切れ端があるか
fn holds_secret(path: &Path) -> bool {
    SECRET.as_bytes().windows(8).any(|part| holds(path, part))
}

/// 4,096バイトのページで、秘密がページの境をまたぐ長い本文
fn straddling() -> String {
    format!("{}{SECRET}{}", "a".repeat(466), "b".repeat(7726))
}

/// 秘密を含む短い文章と長い文章（1ページに収まらない）を足す
fn add_secrets(conn: &Connection) {
    let filler = "架空の文章。".repeat(500);
    for body in [
        format!("合言葉は {SECRET} です"),
        format!("{filler}{SECRET}{filler}"),
    ] {
        conn.execute("INSERT INTO texts(body) VALUES (?1)", [body])
            .unwrap();
    }
}

fn create_texts(conn: &Connection) {
    conn.execute_batch(
        "CREATE TABLE texts(id INTEGER PRIMARY KEY, body TEXT NOT NULL);
         INSERT INTO texts(body) VALUES ('関係のない文章');
         INSERT INTO texts(body) VALUES (printf('%.9000c', 'z'));",
    )
    .unwrap();
}

/// 秘密を「［消去］」に置き換える
fn erase(conn: &Connection) {
    conn.execute(
        "UPDATE texts SET body = replace(body, ?1, '［消去］') WHERE instr(body, ?1) > 0",
        [SECRET],
    )
    .unwrap();
}

type Bodies = Vec<(i64, String)>;

/// 全部の行の、IDと本文
fn bodies(conn: &Connection) -> Bodies {
    let mut all = conn
        .prepare("SELECT id, body FROM texts ORDER BY id")
        .unwrap();
    let rows = all.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
    rows.map(Result::unwrap).collect()
}

/// 開き直して、秘密がSQLで0件で、秘密の所のほかは `before` と同じことを確かめる
fn assert_erased(path: &Path, before: &Bodies) {
    let conn = Connection::open(path).unwrap();
    let hits = "SELECT count(*) FROM texts WHERE instr(body, ?1) > 0";
    let hits: i64 = conn.query_row(hits, [SECRET], |r| r.get(0)).unwrap();
    assert_eq!(hits, 0);
    let expected: Bodies = before
        .iter()
        .map(|(id, body)| (*id, body.replace(SECRET, "［消去］")))
        .collect();
    assert_eq!(bodies(&conn), expected);
    assert_eq!(integrity(&conn), "ok");
}

fn integrity(conn: &Connection) -> String {
    conn.query_row("PRAGMA integrity_check", [], |r| r.get(0))
        .unwrap()
}

/// SQLiteの控えの機能で、`from` の内容を `to` へ一度に書く
fn copy_database(from: &Connection, to: &mut Connection) {
    let step = Backup::new(from, to).unwrap().step(-1).unwrap();
    assert_eq!(step, StepResult::Done);
}

#[test]
fn bundled_sqlite_is_3_51_3_or_newer() {
    assert!(
        rusqlite::version_number() >= 3_051_003,
        "{}",
        rusqlite::version()
    );
}

/// WMH-27
#[test]
fn wmh_27_default_settings_leave_rewritten_text_in_the_file() {
    let dir = TempDir::new("default");
    let db = dir.join("wmh.sqlite3");
    let conn = open(&db);
    assert_eq!(secure_delete(&conn), 0);
    create_texts(&conn);
    add_secrets(&conn);
    assert!(truncate_wal(&conn));
    assert!(holds_secret(&db));
    let before = bodies(&conn);

    erase(&conn);
    assert!(truncate_wal(&conn));
    assert!(holds_secret(&db));
    drop(conn);
    assert_erased(&db, &before);
}

/// WMH-27
#[test]
fn wmh_27_secure_delete_and_truncation_remove_text_from_db_and_wal() {
    let dir = TempDir::new("secure");
    let db = dir.join("wmh.sqlite3");
    let conn = open(&db);
    overwrite_on_delete(&conn);
    create_texts(&conn);
    add_secrets(&conn);
    assert!(truncate_wal(&conn));
    add_secrets(&conn);
    assert!(holds_secret(&db) && holds_secret(&wal_of(&db)));
    let before = bodies(&conn);

    erase(&conn);
    assert!(truncate_wal(&conn));
    assert!(!holds_secret(&db));
    assert!(!holds_secret(&wal_of(&db)));
    drop(conn);
    assert_erased(&db, &before);
}

/// WMH-27。ページの境をまたぐ秘密は、全体を探すだけでは見つからない
#[test]
fn wmh_27_text_across_pages_is_removed() {
    let dir = TempDir::new("across");
    let db = dir.join("wmh.sqlite3");
    let conn = open(&db);
    overwrite_on_delete(&conn);
    create_texts(&conn);
    conn.execute("INSERT INTO texts(body) VALUES (?1)", [straddling()])
        .unwrap();
    assert!(truncate_wal(&conn));
    assert!(!holds(&db, SECRET.as_bytes()) && holds_secret(&db));
    let before = bodies(&conn);

    erase(&conn);
    assert!(truncate_wal(&conn));
    assert!(!holds_secret(&db) && !holds_secret(&wal_of(&db)));
    drop(conn);
    assert_erased(&db, &before);
}

/// WMH-27。読み取りが続く間は、WALにもDBファイルにも残り得る
#[test]
fn wmh_27_a_reader_blocks_truncation_until_it_ends() {
    let dir = TempDir::new("reader");
    let db = dir.join("wmh.sqlite3");
    let conn = open(&db);
    overwrite_on_delete(&conn);
    create_texts(&conn);
    add_secrets(&conn);
    assert!(truncate_wal(&conn)); // この分はDBファイルにある
    add_secrets(&conn); // この分はWALにある

    let reader = open(&db);
    reader.execute_batch("BEGIN").unwrap();
    let count = || -> i64 {
        reader
            .query_row(
                "SELECT count(*) FROM texts WHERE instr(body, ?1) > 0",
                [SECRET],
                |r| r.get(0),
            )
            .unwrap()
    };
    assert_eq!(count(), 4);
    let before = bodies(&conn);

    erase(&conn);
    assert!(!truncate_wal(&conn));
    assert!(holds_secret(&wal_of(&db)));
    assert!(holds_secret(&db));

    reader.execute_batch("COMMIT").unwrap();
    assert!(truncate_wal(&conn));
    assert!(!holds_secret(&db));
    assert!(!holds_secret(&wal_of(&db)));
    drop((reader, conn));
    assert_erased(&db, &before);
}

/// WMH-27。WMH-36・WMH-37 の前提
#[test]
fn wmh_27_text_is_removed_from_a_backup_by_rewriting_a_copy_and_swapping() {
    // 本文の並びで残り方が変わるので、ページの境をまたぐ本文がない控えと、ある控えで確かめる
    for across_pages in [false, true] {
        let dir = TempDir::new("backup-erase");
        let live = open(&dir.join("wmh.sqlite3"));
        create_texts(&live);
        add_secrets(&live);
        if across_pages {
            live.execute("INSERT INTO texts(body) VALUES (?1)", [straddling()])
                .unwrap();
        }
        let backups = dir.join("backups");
        fs::create_dir(&backups).unwrap();
        let backup = backups.join("1.sqlite3");
        let copy = backups.join("1.sqlite3.new");
        copy_database(&live, &mut Connection::open(&backup).unwrap());
        assert!(holds_secret(&backup));
        let before = bodies(&live);
        assert_eq!(bodies(&Connection::open(&backup).unwrap()), before);

        fs::copy(&backup, &copy).unwrap();
        {
            let conn = open(&copy);
            overwrite_on_delete(&conn);
            erase(&conn);
            assert_eq!(integrity(&conn), "ok");
            assert!(truncate_wal(&conn));
        }
        fs::rename(&copy, &backup).unwrap();

        // 控えの場所に、秘密が残り得るほかのファイルがない
        let names: Vec<_> = fs::read_dir(&backups)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, ["1.sqlite3"]);
        assert!(!holds_secret(&backup));
        assert_erased(&backup, &before);
    }
}

const ROWS: i64 = 2000;

/// 値ごとの行数（`old`、`nw1`、`nw2` の順）
fn counts(conn: &Connection) -> [i64; 3] {
    ["old", "nw1", "nw2"].map(|v| {
        conn.query_row("SELECT count(*) FROM t WHERE v = ?1", [v], |r| r.get(0))
            .unwrap()
    })
}

/// 全部の行の、ID、値、`pad`
fn rows(conn: &Connection) -> Vec<(i64, String, String)> {
    let mut all = conn
        .prepare("SELECT id, v, pad FROM t ORDER BY id")
        .unwrap();
    let rows = all
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .unwrap();
    rows.map(Result::unwrap).collect()
}

/// 控えにあるはずの全部の行
fn backed_up() -> Vec<(i64, String, String)> {
    (1..=ROWS)
        .map(|i| (i, "old".into(), format!("{i:0100}")))
        .collect()
}

/// 値はどれも3文字にして、控えと今のDBでページの並びを同じにする
/// （並びが違うと、混ざった結果を検査が見つけることがある）。
///
/// 控え（全行が `old`）と、落ちた後のDB（DBファイルは全行が `nw1`、
/// 先頭の1,300行を `nw2` にした分はWALだけにある）を作る
fn crashed_database(dir: &TempDir) -> (PathBuf, PathBuf) {
    let live_path = dir.join("live.sqlite3");
    let backup = dir.join("backup.sqlite3");
    let live = open(&live_path);
    live.execute_batch(&format!(
        "CREATE TABLE t(id INTEGER PRIMARY KEY, v TEXT NOT NULL, pad TEXT NOT NULL);
         WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < {ROWS})
         INSERT INTO t SELECT i, 'old', printf('%0100d', i) FROM n;"
    ))
    .unwrap();
    copy_database(&live, &mut Connection::open(&backup).unwrap());
    assert_eq!(rows(&Connection::open(&backup).unwrap()), backed_up());
    live.execute("UPDATE t SET v = 'nw1'", []).unwrap();
    assert!(truncate_wal(&live));
    live.execute("UPDATE t SET v = 'nw2' WHERE id <= 1300", [])
        .unwrap();

    // 接続を開いたまま写すと、落ちた後と同じく、WALが残った形になる
    let crashed = dir.join("crashed.sqlite3");
    fs::copy(&live_path, &crashed).unwrap();
    fs::copy(wal_of(&live_path), wal_of(&crashed)).unwrap();
    (crashed, backup)
}

/// 12章「控えから戻す」。WMH-36・WMH-37 の前提
#[test]
fn overwriting_only_the_db_file_mixes_contents() {
    let dir = TempDir::new("overwrite");
    let (crashed, backup) = crashed_database(&dir);
    let untouched = dir.join("untouched.sqlite3");
    fs::copy(&crashed, &untouched).unwrap();
    fs::copy(wal_of(&crashed), wal_of(&untouched)).unwrap();
    assert_eq!(counts(&open(&untouched)), [0, 700, 1300]);

    fs::copy(&backup, &crashed).unwrap();
    let conn = open(&crashed);
    let [old, nw1, nw2] = counts(&conn);
    // WALにあるページは今の内容、ほかは控えの内容になる
    assert_eq!(nw2, 1300);
    assert!(old > 0 && nw1 < 700, "old={old} nw1={nw1}");
    assert_eq!(old + nw1 + nw2, ROWS);
    assert_eq!(integrity(&conn), "ok");
}

/// 12章「控えから戻す」。WMH-36・WMH-37 の前提
#[test]
fn restoring_with_the_backup_function_does_not_mix_contents() {
    let dir = TempDir::new("restore");
    let (crashed, backup) = crashed_database(&dir);
    let mut conn = open(&crashed);
    copy_database(&Connection::open(&backup).unwrap(), &mut conn);
    assert_eq!(rows(&conn), backed_up());
    assert_eq!(integrity(&conn), "ok");
}

/// 12章「控えから戻す」。WMH-36・WMH-37 の前提
#[test]
fn restoring_works_while_another_connection_is_open() {
    let dir = TempDir::new("restore-open");
    let (crashed, backup) = crashed_database(&dir);
    let mut conn = open(&crashed);
    let other = open(&crashed);
    assert_eq!(counts(&other), [0, 700, 1300]);

    copy_database(&Connection::open(&backup).unwrap(), &mut conn);
    assert_eq!(rows(&other), backed_up());
    assert_eq!(integrity(&other), "ok");
}

/// 12章「控えから戻す」。WMH-36・WMH-37 の前提。読むだけなら鍵を取らないので、
/// 読み取りの途中でも書き戻しが起こる
#[test]
fn restoring_works_while_another_connection_is_reading() {
    let dir = TempDir::new("restore-reading");
    let (crashed, backup) = crashed_database(&dir);
    let mut conn = open(&crashed);
    let reader = open(&crashed);
    reader.execute_batch("BEGIN").unwrap();
    assert_eq!(counts(&reader), [0, 700, 1300]);

    copy_database(&Connection::open(&backup).unwrap(), &mut conn);
    // 読み取りが終わるまでは前の内容、終わると控えの内容が見える
    assert_eq!(counts(&reader), [0, 700, 1300]);
    reader.execute_batch("COMMIT").unwrap();
    assert_eq!(rows(&reader), backed_up());
    assert_eq!(integrity(&reader), "ok");
}

/// 12章「控え」。WMH-36・WMH-37 の前提
#[test]
fn a_backup_can_be_made_while_holding_the_write_right() {
    let dir = TempDir::new("write-held");
    let db = dir.join("wmh.sqlite3");
    let writer = open(&db);
    create_texts(&writer);
    let committed = bodies(&writer);
    writer
        .execute_batch("BEGIN IMMEDIATE; INSERT INTO texts(body) VALUES ('未確定')")
        .unwrap();
    let other = open(&db);
    let refused = other.execute_batch("BEGIN IMMEDIATE").unwrap_err();
    assert_eq!(refused.sqlite_error_code(), Some(ErrorCode::DatabaseBusy));

    // 書いている接続そのものは、控えの元にできない
    let mut unused = Connection::open(dir.join("unused.sqlite3")).unwrap();
    let step = Backup::new(&writer, &mut unused).unwrap().step(-1);
    assert_eq!(step.unwrap(), StepResult::Busy);

    // 別の接続を元にすると作れて、確定した分だけが入る
    let backup = dir.join("backup.sqlite3");
    copy_database(&other, &mut Connection::open(&backup).unwrap());
    assert_eq!(bodies(&Connection::open(&backup).unwrap()), committed);
    writer.execute_batch("COMMIT").unwrap();
    assert_eq!(bodies(&writer).len(), committed.len() + 1);
}

/// WMH-38 の前提。落ちた後にWALが残ったDBは、読むだけで閉じても書き換わる。
/// 閉じるときの反映を止めると、DBファイルもWALも変わらない
#[test]
fn wmh_38_closing_rewrites_a_crashed_database_unless_checkpointing_is_off() {
    let dir = TempDir::new("close");
    let (crashed, _) = crashed_database(&dir);
    let files = || (fs::read(&crashed).unwrap(), fs::read(wal_of(&crashed)).ok());
    let before = files();
    assert!(before.1.as_ref().is_some_and(|wal| !wal.is_empty()));

    let conn = Connection::open(&crashed).unwrap();
    conn.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)
        .unwrap();
    assert_eq!(counts(&conn), [0, 700, 1300]);
    drop(conn);
    assert!(files() == before);

    let conn = Connection::open(&crashed).unwrap();
    assert_eq!(counts(&conn), [0, 700, 1300]);
    drop(conn);
    let after = files();
    assert!(after.0 != before.0 && after.1.is_none());
}
