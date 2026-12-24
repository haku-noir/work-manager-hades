//! 記録が多いときの速さ。長いので、変える前後に、別に流す：
//! `cargo test -p wmh --test speed -- --ignored --nocapture`

mod common;

use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use common::Place;
use common::world::{World, reference};
use regex::{Captures, Regex};
use rusqlite::types::Value as Cell;
use rusqlite::{Connection, params_from_iter};
use serde_json::Value;

/// 例の世界を写す回数。Taskは13件ずつ増える
const COPIES: usize = 770;
/// そのうち、まだ番の残る写し。ほかの写しは、もう片付いたものにする
const OPEN: usize = 20;
/// 写しごとの番号に替える所の印
const COPY: char = '\u{1}';

/// 例の世界を、IDを替えて重ね、Taskが1万件を超えるDBにする。ActorとProjectは、もとのものを使い回す
fn grow(place: &Place) {
    World::full(place);
    let mut conn = Connection::open(place.db()).unwrap();
    let off = "PRAGMA foreign_keys = OFF; PRAGMA synchronous = OFF; PRAGMA cache_size = -200000";
    conn.execute_batch(off).unwrap();
    let names = |conn: &Connection, sql: &str| -> Vec<String> {
        let mut all = conn.prepare(sql).unwrap();
        let all = all.query_map([], |row| row.get(0)).unwrap();
        all.map(Result::unwrap).collect()
    };
    let shared = "SELECT id FROM actors UNION SELECT id FROM projects
                  UNION SELECT name FROM actors UNION SELECT title FROM projects
                  UNION SELECT summary FROM projects WHERE summary IS NOT NULL";
    let shared: BTreeSet<String> = names(&conn, shared).into_iter().collect();
    let tables = "SELECT name FROM sqlite_schema WHERE type = 'table' AND name NOT LIKE 'sqlite_%'";
    let ulid = Regex::new("[0-9A-HJKMNP-TV-Z]{26}").unwrap();
    let mut rows = Vec::new();
    for table in names(&conn, tables) {
        if [
            "meta",
            "notes",
            "backup_info",
            "unsaid",
            "entrustments",
            "actors",
            "projects",
        ]
        .contains(&table.as_str())
        {
            continue;
        }
        let mut all = conn.prepare(&format!("SELECT * FROM {table}")).unwrap();
        let columns: Vec<String> = all.column_names().map(Into::into).collect();
        let read = |row: &rusqlite::Row| (0..columns.len()).map(|at| row.get(at)).collect();
        let all = all.query_map([], read).unwrap();
        let mut all: Vec<Vec<Cell>> = all.map(Result::unwrap).collect();
        // 使い回すものの文章は、写さない
        all.retain(|own| !matches!(&own[0], Cell::Text(id) if shared.contains(id)));
        for cell in all.iter_mut().flatten() {
            if let Cell::Text(own) = cell {
                let change = |id: &Captures| match shared.contains(&id[0]) {
                    true => id[0].to_owned(),
                    false => format!("0{COPY}{}", &id[0][5..]),
                };
                *own = ulid.replace_all(own, change).into_owned();
            }
        }
        let marks = vec!["?"; columns.len()].join(",");
        let seq = columns.iter().position(|own| own == "seq");
        rows.push((format!("INSERT INTO {table} VALUES ({marks})"), seq, all));
    }
    // 行を守るトリガーは、写す間だけ外す
    let triggers = "SELECT name FROM sqlite_schema WHERE type = 'trigger' ORDER BY name";
    let made = "SELECT sql FROM sqlite_schema WHERE type = 'trigger' ORDER BY name";
    let (triggers, made) = (names(&conn, triggers), names(&conn, made));
    let tx = conn.transaction().unwrap();
    for name in &triggers {
        tx.execute_batch(&format!("DROP TRIGGER {name}")).unwrap();
    }
    for copy in 1..=COPIES {
        let number = format!("{copy:04}");
        for (sql, seq, all) in &rows {
            let mut add = tx.prepare(sql).unwrap();
            for own in all {
                let cells = own.iter().enumerate().map(|(at, cell)| match cell {
                    Cell::Integer(own) if Some(at) == *seq => {
                        Cell::Integer(own + 100_000 * i64::try_from(copy).unwrap())
                    }
                    Cell::Text(own) => Cell::Text(own.replace(COPY, &number)),
                    other => other.clone(),
                });
                add.execute(params_from_iter(cells)).unwrap();
            }
        }
    }
    for done in [
        "UPDATE tasks SET state = 'cancelled', in_review = NULL WHERE state = 'in_review' AND id",
        "UPDATE goals SET state = 'abandoned' WHERE state = 'active' AND id",
        "UPDATE questions SET state = 'withdrawn' WHERE state = 'open' AND id",
        "DELETE FROM proxy_reviews WHERE id",
    ] {
        let done = format!("{done} BETWEEN '0{:04}' AND '0{:04}'", OPEN + 1, COPIES + 1);
        tx.execute_batch(&done).unwrap();
    }
    tx.execute_batch(&made.join(";")).unwrap();
    tx.commit().unwrap();
}

#[test]
#[ignore = "長い。変える前後に、別に流す"]
fn reading_stays_fast_with_ten_thousand_tasks() {
    let place = Place::new();
    let start = Instant::now();
    grow(&place);
    let conn = Connection::open(place.db()).unwrap();
    let count = |table: &str| -> i64 {
        let sql = format!("SELECT count(*) FROM {table}");
        conn.query_row(&sql, [], |row| row.get(0)).unwrap()
    };
    println!(
        "用意 {:.0?}。Task {}件、Goal {}件、問い {}件、履歴 {}件",
        start.elapsed(),
        count("tasks"),
        count("goals"),
        count("questions"),
        count("events"),
    );
    assert!(count("tasks") > 10_000);

    let caller = place.with(&[("WMH_FOR", "ai:claude")]);
    let measure = |op: &str, args: &[&str]| -> (Duration, Value) {
        // 返事の形の検査は、時間に入れない
        let args = [&[op], args, &["--json"]].concat();
        let each = (0..3).map(|_| {
            let start = Instant::now();
            let out = caller.run(&args, None);
            (start.elapsed(), out.json())
        });
        each.min_by_key(|own| own.0).unwrap()
    };
    let (person, lead) = (reference("U"), reference("L"));
    let (goal, project) = (reference("G1"), reference("P"));
    println!("{:.2?}  起動だけ", measure("version", &[]).0);
    for (op, args) in [
        ("list", &["task"][..]),
        ("list", &["task", "--limit", "200"]),
        (
            "list",
            &["task", "--state", "in_review", "--assignee", &lead],
        ),
        ("list", &["task", "--project", &project]),
        ("list", &["task", "--goal", &goal, "--depth", "subgoals"]),
        ("list", &["report", "--limit", "200"]),
        ("list", &["doc", "--limit", "200"]),
        ("inbox", &["--as", &person]),
        ("inbox", &["--as", &lead]),
    ] {
        let (took, got) = measure(op, args);
        assert_eq!(got["ok"], true, "{got}");
        let items = got["data"]["items"].as_array().unwrap().len();
        println!("{took:.2?}  {op} {}  {items}件", args.join(" "));
        // 目安は0.5秒。PCの混み具合で揺れるので、件数に比例した走査を重ねたときだけ落ちる値にする
        assert!(took < Duration::from_secs(5), "{op} {args:?}");
    }
}
