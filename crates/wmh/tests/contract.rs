//! 約束（`contracts/WMH-IO.md`、`COMMON-CONTRACT.md` の1章）の全体を、漏れなく呼んでいるかを確かめる。
//! 一つずつの例との比べは、`examples.rs`、`cli.rs`、`redact.rs`、`export.rs` にある。

mod common;

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use common::world::World;
use common::{Caller, Out, Place, contract};
use serde_json::{Value, json};

/// 呼べない例と、そのわけ。例が増えて、どの試験も呼ばなければ落ちる
const NOT_CALLED: [(&str, &str); 0] = [];

/// 呼ぶが、返事の全体は比べられない例と、比べていない所
const PARTLY: [(&str, &str); 22] = [
    ("backup-create.ok", "控えの番号、日時、位置、件数、名前"),
    (
        "backup-create.to-by-person",
        "控えの番号、日時、位置、件数、名前",
    ),
    (
        "backup-list.ok",
        "控えの番号、日時、位置、件数、名前、作った順",
    ),
    ("backup-restore.cannot-reapply", "操作ID"),
    (
        "backup-restore.database-broken",
        "返す値。項目の名前と、番号の引き継ぎ方は比べる",
    ),
    ("backup-restore.ok", "控えの番号、位置、当て直した数、名前"),
    ("backup-restore.tried", "控えと、当て直した数"),
    ("backup-restore.tried-broken", "控えと、当て直した数"),
    ("backup-verify.ok", "控えの番号、日時、位置、件数、名前"),
    (
        "changes.acceptance",
        "操作IDと時刻。取り消しは、試験の中で行う",
    ),
    (
        "changes.after-restore",
        "位置、時刻、文書の参照と、例の世界で前に緩めた報告の1件（例に載っていない）。控え、変更、戻しは、試験の中で行う",
    ),
    (
        "changes.denied-for-index",
        "位置と時刻。変更は、試験の中で行う",
    ),
    ("changes.more", "残りの件数"),
    ("changes.ok", "位置"),
    ("changes.visibility", "位置と時刻。変更は、試験の中で行う"),
    ("doc-add.secret", "渡す本文。例の文は、鍵の代わりの文"),
    ("history.ok", "題と権利の直し。例に載っていない"),
    (
        "history.report-returned",
        "題と権利の直し。例に載っていない",
    ),
    (
        "history.rights",
        "権利のほかの変化。例に載っていない。取り消しは、試験の中で行う",
    ),
    ("redact.count-given", "控えの数と、秘密を無効にする知らせ"),
    ("redact.ok", "控えの数、場所、時刻"),
    (
        "resolve.lost-version",
        "版と更新番号、時刻。控えから戻すのは、試験の中で行う",
    ),
];

/// `unsupported` を返す呼び方と、そのわけ
const UNSUPPORTED: [(&str, &str); 3] = [
    ("backup create --dry-run", NEW_FILE),
    ("export --dry-run", NEW_FILE),
    ("init --dry-run", NEW_FILE),
];
const NEW_FILE: &str = "今ある内容を変えず、新しいファイルを作るだけの操作";

fn examples() -> BTreeMap<String, Value> {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../contracts/wmh-io/examples");
    let all = fs::read_dir(folder).unwrap().map(|own| {
        let name = own.unwrap().file_name().into_string().unwrap();
        let name = name.strip_suffix(".json").unwrap().to_owned();
        let own = contract(&format!("wmh-io/examples/{name}.json"));
        (name, own)
    });
    all.collect()
}

/// どの例も、どれかの試験が呼ぶか、呼べないわけがある
#[test]
fn every_example_is_called() {
    let sources = [
        include_str!("cli.rs"),
        include_str!("examples.rs"),
        include_str!("export.rs"),
        include_str!("redact.rs"),
    ];
    let lines = sources.iter().flat_map(|own| own.lines());
    let code: Vec<&str> = lines
        .filter(|own| !own.trim_start().starts_with("//"))
        .collect();
    let code = code.join("\n");
    let all: BTreeSet<String> = examples().into_keys().collect();
    let left = all
        .iter()
        .filter(|own| !code.contains(&format!("\"{own}\"")));
    let left: Vec<&str> = left.map(String::as_str).collect();
    let known = NOT_CALLED.map(|own| own.0);
    assert_eq!(left, known, "どの試験も呼んでいない例");
    for (name, why) in NOT_CALLED.iter().chain(&PARTLY) {
        assert!(all.contains(*name) && !why.is_empty(), "{name}");
    }
}

/// 例の引数。`--json` を除く。例にある絶対パスは、本物の場所を触らないように、一時フォルダの中に替える
fn argv(place: &Place, example: &Value) -> Vec<String> {
    let all = example["argv"].as_array().unwrap()[1..].iter();
    let all = all.map(|own| {
        own.as_str()
            .unwrap()
            .replace("D:/cosmos", &place.path("ours"))
    });
    let all: Vec<String> = all.filter(|own| own != "--json").collect();
    assert!(
        all.iter()
            .all(|own| !own.contains(":/") || own.contains(&place.path("")[..]))
    );
    all
}

fn caller<'a>(place: &'a Place, example: &Value) -> Caller<'a> {
    let mut own = place.with(&[]);
    for (name, value) in example["env"].as_object().unwrap() {
        own = own.set(name, value.as_str().unwrap());
    }
    own
}

fn call(place: &Place, example: &Value, args: &[String]) -> Out {
    let input = Some(&example["input"]).filter(|own| !own.is_null());
    let mut input = input.map(Value::to_string);
    if args.iter().any(|own| own == "--match") {
        input = Some("どこにもない文字列".into());
    }
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    caller(place, example).run(&args, input.as_deref().map(str::as_bytes))
}

/// 対象の参照を、指定の後に回す。操作の名前と、値を取る指定の組は、崩さない
fn turned(op: &str, args: &[String]) -> Vec<String> {
    let words = op.split(' ').count();
    let (name, rest) = args.split_at(words);
    let at = rest.iter().position(|own| own.starts_with("--"));
    let (targets, options) = rest.split_at(at.unwrap_or(rest.len()));
    [name, options, targets].concat()
}

/// 新しく作られるもののIDをそろえる
fn even(out: &Out) -> Value {
    let mut own = out.json();
    for item in own["data"]["items"].as_array_mut().into_iter().flatten() {
        if item["made"] == true {
            item["ref"] = "作られたもの".into();
        }
    }
    for warning in own["warnings"].as_array_mut().into_iter().flatten() {
        warning["ref"].take();
    }
    for key in ["grant", "record"] {
        if own["data"][key].is_string() {
            own["data"][key].take();
        }
    }
    own
}

/// DBのフォルダの、ファイルの名前と中身。共有メモリのファイルは、読むだけでも変わる
fn saved(place: &Place) -> BTreeMap<String, Vec<u8>> {
    let mut all = BTreeMap::new();
    let mut folders = vec![place.db().parent().unwrap().to_path_buf()];
    while let Some(folder) = folders.pop() {
        for own in fs::read_dir(folder).unwrap() {
            let own = own.unwrap().path();
            let name = own.to_str().unwrap().to_owned();
            if own.is_dir() {
                folders.push(own);
            } else if !name.ends_with("-shm") {
                let bytes = fs::read(&own).unwrap();
                if !(name.ends_with("-wal") && bytes.is_empty()) {
                    all.insert(name, bytes);
                }
            }
        }
    }
    all
}

/// `ops.json` のすべての操作が、成功の例のとおりに呼べる。変更の操作は `--dry-run` で呼び、何も保存しない。
/// 対象と指定の順を入れ替えても、同じ返事になる。`--json` を付けなければ、同じ終了コードで、人向けに出る
#[test]
fn every_operation_works() {
    let examples = examples();
    let ops = contract("wmh-io/ops.json");
    let ops = ops["ops"].as_array().unwrap();
    let work = |ops: &[Value]| -> Vec<String> {
        let mut unsupported = Vec::new();
        for own in ops {
            let op = own["op"].as_str().unwrap();
            let changes = own["type"] == "change";
            // 会話の値のファイルが要る例は、`examples.rs` で用意する
            // 位置を渡す例は、世代が例の世界のものなので、位置を省く例を使う
            let example = examples.iter().find(|(name, own)| {
                let plain = own["env"]["WMH_AI"].is_null() && !own.to_string().contains("--after");
                own["op"] == op
                    // 今のDBが読めない場面は、`usage.rs` で作る
                    && ![
                        "backup-restore.database-broken",
                        "backup-restore.tried-broken",
                    ]
                    .contains(&name.as_str())
                    && own["stdout"]["ok"] == true
                    && (plain || *name == "changes.start")
            });
            let (_, example) = example.unwrap_or_else(|| panic!("成功の例がない: {op}"));
            let mut example = example.clone();
            let place = Place::new();
            World::full(&place);
            let mut args = argv(&place, &example);
            if changes && !args.iter().any(|own| own == "--dry-run") {
                args.push("--dry-run".into());
            }
            if ["backup verify", "backup restore"].contains(&op) {
                let made = place.with(&[]).ok("backup list", &[], None);
                let made = &made["data"]["backups"][0]["id"];
                match op {
                    "backup verify" => args[2] = made.as_str().unwrap().into(),
                    _ => example["input"]["backup"] = made.clone(),
                }
            }
            let example = &example;
            let before = saved(&place);
            let json = |args: &[String]| {
                let out = call(&place, example, &[args, &["--json".into()]].concat());
                common::shape::check(op, &out.json(), out.code, &out);
                out
            };
            let first = json(&args);
            if first.json()["error"]["code"] == "unsupported" {
                unsupported.push(format!("{op} --dry-run"));
                continue;
            }
            assert_eq!(first.code, 0, "{first}");
            let other = json(&turned(op, &args));
            assert_eq!(even(&other), even(&first), "{op}");
            // 人向け。標準エラーには、変更の操作の、操作IDの行だけが出る
            let human = call(&place, example, &args);
            assert_eq!((human.code, &human.stderr), (0, &first.stderr), "{human}");
            assert!(!human.stdout.trim().is_empty(), "{human}");
            assert!(!human.stdout.starts_with('{'), "{human}");
            assert_eq!(human.stderr.starts_with("op: "), changes, "{human}");
            assert_eq!(
                human.stderr.lines().count(),
                usize::from(changes),
                "{human}"
            );
            assert!(before == saved(&place), "{op}: ファイルが変わった");
        }
        unsupported
    };
    let mut unsupported: Vec<String> = std::thread::scope(|scope| {
        let parts = ops.chunks(ops.len().div_ceil(6));
        let parts: Vec<_> = parts.map(|own| scope.spawn(|| work(own))).collect();
        let parts = parts.into_iter().flat_map(|own| own.join().unwrap());
        parts.collect()
    });
    unsupported.sort();
    assert_eq!(unsupported, UNSUPPORTED.map(|own| own.0));
    assert!(UNSUPPORTED.iter().all(|own| !own.1.is_empty()));
}

/// 成功の例から項目を一つ除いた呼び方。除けなければ `None`
fn without(example: &Value, args: &[String], name: &str) -> Option<(Value, Vec<String>)> {
    let (mut example, mut args) = (example.clone(), args.to_vec());
    let given = example["input"].as_object_mut();
    let given = given.and_then(|own| own.remove(name)).is_some();
    let option = format!("--{}", name.replace('_', "-"));
    let at = args.iter().position(|own| *own == option);
    if let Some(at) = at {
        args.drain(at..at + 2);
    }
    (given || at.is_some()).then_some((example, args))
}

/// どの成功の例でも、除くと断られるが、場面によっては要らない項目と、そのわけ
const SOMETIMES: [(&str, &str, &str); 2] = [
    ("question edit", "recommended", "推奨する理由を直すときだけ"),
    ("visibility", "ai", "external か、どちらか"),
];

/// 使い方に「必ず要る」とある項目は、除けば、足りないものとして断られ、渡し方が出る。書いていない項目は、除いても
/// 断られない呼び方がある
#[test]
fn required_items_are_marked_in_the_help() {
    let examples = examples();
    let listed = contract("wmh-io/ops.json");
    let defs = contract("wmh-io/wmh.schema.json")["$defs"].take();
    let ops = listed["ops"].as_array().unwrap();
    let place = Place::new();
    World::full(&place);
    let apart = Place::new();
    let work = |ops: &[Value]| {
        let mut marked = 0;
        for own in ops {
            let op = own["op"].as_str().unwrap();
            // `init` は設定ファイルも作り、ほかの操作の行き先を変えるので、場所を分ける
            let place = if op == "init" { &apart } else { &place };
            let words: Vec<&str> = op.split(' ').chain(["--help"]).collect();
            let help = place.run(&words).stdout;
            // `artifact integrated` の項目の `as` は、指定の `--as` と、別の行にある
            let line = |heads: &[String]| {
                let mut lines = help.lines().map(str::trim_start);
                let own = lines.find(|own| heads.iter().any(|head| own.starts_with(head)));
                own.unwrap_or_default().to_owned()
            };
            let mut names: BTreeSet<&str> = BTreeSet::from(["expect"]);
            let shape = own["input"].as_str().map(|own| &defs[own]);
            let each = shape.and_then(|own| own["anyOf"].as_array());
            for own in each.map_or(Vec::from_iter(shape), |all| all.iter().collect()) {
                names.extend(
                    own["properties"]
                        .as_object()
                        .unwrap()
                        .keys()
                        .map(|own| &own[..]),
                );
            }
            let ok = examples
                .values()
                .filter(|own| own["op"] == op && own["stdout"]["ok"] == true);
            let calls: Vec<_> = ok
                .map(|own| {
                    let mut args = argv(place, own);
                    let dry = args.iter().any(|own| own == "--dry-run");
                    let can = !UNSUPPORTED
                        .iter()
                        .any(|own| own.0 == format!("{op} --dry-run"));
                    // `redact` は、試すだけなら理由が要らない
                    if own_changes(&listed, op) && can && !dry && op != "redact" {
                        args.push("--dry-run".into());
                    }
                    // 一度済んだ操作の、送り直しにしない
                    args.drain(
                        args.iter()
                            .position(|own| own == "--op")
                            .map_or(0..0, |at| at..at + 2),
                    );
                    args.push("--json".into());
                    (own, args)
                })
                .collect();
            // 足りないと言われた項目の、説明
            let lacks = |example: &Value, args: &[String], name: &str| {
                let own = call(place, example, args).json();
                let missing = own["error"]["missing"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default();
                let mut missing = missing.iter().filter(|own| own["field"] == name);
                let told = missing
                    .next()
                    .map(|own| own["message"].as_str().unwrap().to_owned());
                told.filter(|_| own["error"]["code"] == "invalid_input")
            };
            for name in names {
                let option = format!("--{} ", name.replace('_', "-"));
                let told = line(&match name {
                    "as" => vec!["as ".into()],
                    _ => vec![option.clone(), format!("{name} ")],
                });
                let needs = told.contains("必ず要る");
                // 印に添えた、要らなくなる項目か指定を使っているか
                let unless = told.split_once("必ず要る（").map(|own| own.1);
                let unless = unless.and_then(|own| own.split(' ').next());
                let unless = unless.map(|own| own.trim_start_matches("--"));
                let uses = |example: &Value, args: &[String]| {
                    unless.is_some_and(|own| {
                        !example["input"][own].is_null() || args.contains(&format!("--{own}"))
                    })
                };
                let mut free = false;
                for (example, args) in &calls {
                    let other = uses(example, args);
                    match without(example, args, name) {
                        None => {
                            assert!(!needs || other, "{op}: なくても通る {name}");
                            free = true;
                        }
                        Some((example, args)) => match lacks(&example, &args, name) {
                            Some(hint) if needs => {
                                let way = [option.trim_end(), &format!("JSONの {name} ")];
                                let has = way.iter().any(|own| hint.contains(own));
                                assert!(has, "{op} {name}: {hint}");
                                marked += 1;
                            }
                            Some(_) => {}
                            None => {
                                assert!(!needs || other, "{op}: 断られない {name}");
                                free = true;
                            }
                        },
                    }
                }
                let either = SOMETIMES.iter().any(|own| (own.0, own.1) == (op, name));
                assert!(
                    needs || either || free || calls.is_empty(),
                    "{op}: 印がない {name}"
                );
            }
            // 操作する人
            let needs = line(&["--as ".into()]).contains("必ず要る");
            for (example, args) in &calls {
                let mut example = Value::clone(example);
                example["env"].as_object_mut().unwrap().remove("WMH_ACTOR");
                example["env"]["WMH_FOR"] = "ai:claude".into();
                let args = without(&json!({}), args, "as").map_or(args.clone(), |own| own.1);
                let own = call(place, &example, &args);
                let told = own.stdout.contains("\"field\":\"as\"");
                assert_eq!(told, needs, "{op} --as: {own}");
            }
        }
        marked
    };
    let marked: usize = std::thread::scope(|scope| {
        let parts = ops.chunks(ops.len().div_ceil(6));
        let parts: Vec<_> = parts.map(|own| scope.spawn(|| work(own))).collect();
        parts.into_iter().map(|own| own.join().unwrap()).sum()
    });
    assert!(marked > 60, "{marked}");
}

fn own_changes(listed: &Value, op: &str) -> bool {
    let mut all = listed["ops"].as_array().unwrap().iter();
    all.any(|own| own["op"] == op && own["type"] == "change")
}

/// 断る例は、`--json` を付けなければ、同じ終了コードで、理由を標準エラーに出す。標準出力には何も出さない。
/// 終了コードの0から4までが、どれも一度は出る
#[test]
fn refusals_are_told_to_people_with_the_same_exit_code() {
    let place = Place::new();
    World::full(&place);
    let mut codes = BTreeSet::from([0]);
    let mut names = BTreeSet::new();
    let listed = contract("wmh-io/ops.json");
    let listed = &listed["exit_codes"];
    for (name, example) in examples() {
        let args = argv(&place, &example);
        let error = &example["stdout"]["error"];
        // 用意の要る例は、`--json` でも、例とは違う答えになる。`init` は、設定ファイルを作ることがある
        if example["exit"] == 0 || example["op"] == "init" {
            continue;
        }
        let with = call(&place, &example, &[&args[..], &["--json".into()]].concat());
        if with.json()["error"]["code"] != error["code"] {
            continue;
        }
        let without = call(&place, &example, &args);
        assert_eq!(without.code, with.code, "{name}\n{without}\n{with}");
        assert_eq!(json!(without.code), example["exit"], "{name}\n{without}");
        assert_eq!(without.stdout, "", "{name}\n{without}");
        let told = without.stderr.strip_prefix(&with.stderr);
        let told = told.unwrap_or_else(|| panic!("{name}\n{without}\n{with}"));
        assert!(told.starts_with("wmh: "), "{name}: {told}");
        let code = error["code"].as_str().unwrap();
        assert!(told.contains(&format!("（{code}")), "{name}: {told}");
        for own in error["refs"].as_array().unwrap() {
            assert!(told.contains(own.as_str().unwrap()), "{name}: {told}");
        }
        codes.insert(without.code);
        names.insert(code.to_owned());
    }
    // 接続できないものと、内部の異常
    let example = contract("wmh-io/examples/resolve.internal.json");
    for (sql, code) in [("UPDATE tasks SET ai = '{'", 4), ("", 3)] {
        if sql.is_empty() {
            fs::write(place.db(), "DBではないもの").unwrap();
        } else {
            let conn = rusqlite::Connection::open(place.db()).unwrap();
            conn.execute_batch(sql).unwrap();
        }
        let out = call(&place, &example, &argv(&place, &example));
        assert_eq!((out.code, out.stdout.as_str()), (code, ""), "{out}");
        assert!(out.stderr.starts_with("wmh: "), "{out}");
        codes.insert(out.code);
    }
    let all: BTreeSet<i32> = listed
        .as_object()
        .unwrap()
        .keys()
        .map(|own| own.parse().unwrap())
        .collect();
    assert_eq!(codes, all);
    assert!(names.len() >= 7, "{names:?}");
}
