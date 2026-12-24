//! 記録が多いときの速さ。長いので、変える前後に、別に流す：
//! `cargo test -p wmh --test speed -- --ignored --nocapture`

mod common;

use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use common::Place;
use common::world::{World, reference};
use regex::{Captures, Regex};
use rusqlite::types::Value as Cell;
use rusqlite::{Connection, Transaction, params_from_iter};
use serde_json::Value;

/// 例の世界を写す回数。Taskは13件ずつ増える
const COPIES: usize = 770;
/// そのうち、まだ番の残る写し。ほかの写しは、もう片付いたものにする
const OPEN: usize = 20;
/// 写しごとの番号に替える所の印
const COPY: char = '\u{1}';

/// 例の世界を、IDを替えて重ね、Taskが1万件を超えるDBにする。ActorとProjectは、もとのものを使い回す。
/// 発端のThreadも同じなので、一つのThreadから、1万を超える記録が引ける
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
                  UNION SELECT summary FROM projects WHERE summary IS NOT NULL
                  UNION SELECT substr(target, 12) FROM refs WHERE target GLOB 'acz:thread/*'";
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
        "UPDATE tasks SET state = 'cancelled', in_review = NULL WHERE state <> 'done' AND id",
        "UPDATE goals SET state = 'abandoned' WHERE state = 'active' AND id",
        "UPDATE questions SET state = 'withdrawn' WHERE state = 'open' AND id",
        "DELETE FROM proxy_reviews WHERE id",
    ] {
        let done = format!("{done} BETWEEN '0{:04}' AND '0{:04}'", OPEN + 1, COPIES + 1);
        tx.execute_batch(&done).unwrap();
    }
    write_long(&tx);
    tx.execute_batch(&made.join(";")).unwrap();
    tx.commit().unwrap();
}

/// 文書の本文を、合わせて60 MBの、日本語の文章にする。当たるのは、一つの文書だけ
fn write_long(tx: &Transaction) {
    let ids = "SELECT body FROM documents own JOIN document_versions now
               ON now.doc = own.id AND now.version = own.version";
    let mut all = tx.prepare(ids).unwrap();
    let ids = all.query_map([], |row| row.get(0)).unwrap();
    let ids: Vec<String> = ids.map(Result::unwrap).collect();
    drop(all);
    let line = "一覧を、記録した順に並べ直す。Exifの値がなければ、日付なしとして残し、後から直せるようにする。\n";
    let count = 60_000_000 / ids.len() / line.len() + 1;
    for (at, id) in ids.iter().enumerate() {
        let mut body = line.repeat(count);
        if at == ids.len() / 2 {
            body += "ここにだけ、珍しい言葉と、ＲＡＲＥ な語がある。\n";
        }
        let sql = "UPDATE texts SET body = ?1 WHERE id = ?2";
        tx.execute(sql, [&body, id]).unwrap();
    }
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
    let (person, lead, worker) = (reference("U"), reference("L"), reference("K"));
    let (doc, thread) = (reference("N1"), "acz:thread/01QAP30VM0NM418HTA2QJPQM4A");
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
        ("next", &["--as", &lead]),
        ("next", &["--as", &worker]),
        ("links", &[&doc]),
        ("links", &[thread, "--limit", "200"]),
        ("brief", &[&goal, "--as", &lead]),
        ("find", &["珍しい言葉"]),
        ("find", &["rare"]),
        ("find", &["日付なし 珍しい"]),
        ("find", &["日付なし"]),
    ] {
        let (took, got) = measure(op, args);
        assert_eq!(got["ok"], true, "{got}");
        let data = &got["data"];
        let items = [&data["items"], &data["tasks"]].into_iter();
        let items: usize = items.filter_map(Value::as_array).map(Vec::len).sum();
        println!("{took:.2?}  {op} {}  {items}件", args.join(" "));
        // 目安は0.5秒、`find` は1秒。PCの混み具合で大きく揺れるので、走査を重ねたときだけ落ちる値にする
        assert!(took < Duration::from_secs(30), "{op} {args:?}");
    }
}
