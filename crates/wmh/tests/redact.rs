//! 本文を消す操作（8章。WMH-27、28、41）を、コマンドを起動して確かめる。

mod common;

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use common::world::{World, reference};
use common::{Place, contract};
use rusqlite::Connection;
use serde_json::{Value, json};
use wmh_rules::TEXT_COLUMNS;

/// どの8文字も、ほかの所にはない文字
const SECRET: &str = "Zq7-hX2kPv9_Lm4RtW8sYc3";
const HUMAN: [(&str, &str); 1] = [("WMH_FOR", "human")];

/// `--match -` で呼ぶ。`words` は標準入力に渡す
fn redact(place: &Place, words: &str, more: &[&str]) -> Value {
    let args = [&["redact", "--match", "-", "--json"], more].concat();
    place.with(&HUMAN).reply("redact", &args, Some(words))
}

fn done(place: &Place, words: &str, more: &[&str]) -> Value {
    let own = redact(place, words, more);
    assert_eq!(own["ok"], true, "{own}");
    own["data"].clone()
}

fn files(folder: &Path) -> Vec<PathBuf> {
    let all = fs::read_dir(folder).unwrap().map(|own| own.unwrap().path());
    let all = all.flat_map(|own| match own.is_dir() {
        true => files(&own),
        false => vec![own],
    });
    all.collect()
}

fn holding(place: &Place) -> usize {
    let parts: Vec<&str> = (0..=SECRET.len() - 8)
        .map(|at| &SECRET[at..at + 8])
        .collect();
    let all = files(&place.root()).into_iter().filter(|path| {
        let bytes = fs::read(path).unwrap();
        let mut chunks = bytes.utf8_chunks();
        chunks.any(|own| parts.iter().any(|part| own.valid().contains(part)))
    });
    all.count()
}

/// 例と同じ所に、`secret` を書いておく
fn hide(place: &Place, secret: &str) {
    let conn = Connection::open(place.db()).unwrap();
    let report = reference("R4");
    let report = report.split('/').nth(1).unwrap();
    let doc = reference("N1");
    let doc = doc.split('/').nth(1).unwrap();
    let sql = "UPDATE texts SET body = body || ?1, erasures = erasures + 1
               WHERE id IN (SELECT body FROM reports WHERE id = ?2
                            UNION SELECT body FROM document_versions WHERE doc = ?2)";
    conn.execute(sql, [secret, report]).unwrap();
    conn.execute(sql, [&*format!("{secret}\n{secret}"), doc])
        .unwrap();
}

#[test]
fn redacting_matches_the_examples() {
    let place = Place::new();
    World::full(&place);
    hide(&place, SECRET);
    let to = place.path("外付けの保存場所");
    fs::create_dir(&to).unwrap();
    let person = reference("U");
    place
        .with(&HUMAN)
        .ok("backup create", &["--as", &person, "--to", &to], None);
    place
        .with(&HUMAN)
        .ok("backup create", &["--as", &person], None);
    for name in ["redact.look", "redact.ok"] {
        let example = contract(&format!("wmh-io/examples/{name}.json"));
        let argv = example["argv"].as_array().unwrap()[1..].iter();
        let argv: Vec<&str> = argv.map(|own| own.as_str().unwrap()).collect();
        let mut got = place.with(&HUMAN).reply("redact", &argv, Some(SECRET));
        let mut wanted = example["stdout"].clone();
        // 控えの数、場所、時刻、文は、この世界のもの
        for own in [&mut got, &mut wanted] {
            own["data"]["backups_erased"] = (own["data"]["backups_erased"] != 0).into();
            for own in own["data"]["outside"].as_array_mut().unwrap() {
                let place = own["place"].as_str().unwrap();
                assert!(place.contains("外付けの保存場所") && own["at"].is_string());
                (own["place"], own["at"]) = (Value::Null, Value::Null);
            }
            for own in own["warnings"].as_array_mut().unwrap() {
                assert!(
                    own["message"]
                        .as_str()
                        .unwrap()
                        .contains("無効にしてください")
                );
                own["message"] = Value::Null;
            }
        }
        assert_eq!(got, wanted, "{name}");
    }
    assert_eq!(holding(&place), 0);
}

/// 消した後に、同じ文字列がまた書かれたら、同じ操作IDで送り直しても消さない（WMH-10）
#[test]
fn a_resend_after_new_writing_matches_the_example() {
    let place = Place::new();
    World::full(&place);
    let name = "redact.op-mismatch";
    let example = contract(&format!("wmh-io/examples/{name}.json"));
    let argv = example["argv"].as_array().unwrap()[1..].iter();
    let argv: Vec<&str> = argv.map(|own| own.as_str().unwrap()).collect();
    let play = || {
        hide(&place, SECRET);
        place.with(&HUMAN).reply("redact", &argv, Some(SECRET))
    };
    assert_eq!(play()["ok"], true);
    let (mut got, mut wanted) = (play(), example["stdout"].clone());
    for own in [&mut got, &mut wanted] {
        assert!(own["error"]["message"].take().is_string());
    }
    assert_eq!(got, wanted);
}

/// 短い文字列は、件数を渡したときだけ消す
#[test]
fn a_short_string_matches_the_examples() {
    const SHORT: &str = "7391";
    let place = Place::new();
    World::full(&place);
    hide(&place, SHORT);
    for name in ["redact.count-needed", "redact.count-given"] {
        let example = contract(&format!("wmh-io/examples/{name}.json"));
        let argv = example["argv"].as_array().unwrap()[1..].iter();
        let argv: Vec<&str> = argv.map(|own| own.as_str().unwrap()).collect();
        let mut got = place.with(&HUMAN).reply("redact", &argv, Some(SHORT));
        let mut wanted = example["stdout"].clone();
        let asked = got["error"]["message"].take();
        assert_eq!(asked.is_string(), name == "redact.count-needed", "{got}");
        if let Some(asked) = asked.as_str() {
            assert!(asked.contains("5件"), "{asked}");
        }
        wanted["error"]["message"].take();
        if got["ok"] == true {
            for own in [&mut got, &mut wanted] {
                own["error"].take();
                own["data"]["backups_erased"].take();
            }
            // 消したので、秘密を無効にするよう知らせる。例には、短い文字列の分がない
            let told = got["warnings"].as_array_mut().unwrap().pop();
            assert_eq!(told.unwrap()["code"], "revoke_secret");
        }
        assert_eq!(got, wanted, "{name}");
    }
}

/// 文章を持つどの列に書いてあっても、見つけて消す。消した後も、すべての対象を開け、履歴を読める
#[test]
fn wmh_27_every_text_column_is_erased() {
    let place = Place::new();
    World::full(&place);
    let conn = Connection::open(place.db()).unwrap();
    // 一覧の列が指す文章のすべてに、秘密を足す
    let mut filled = 0;
    for own in TEXT_COLUMNS {
        let (table, column) = own.column.split_once('.').unwrap();
        let sql = format!(
            "UPDATE texts SET body = body || ?1, erasures = erasures + 1
             WHERE instr(body, ?1) = 0 AND id IN (SELECT {column} FROM {table})"
        );
        filled += usize::from(conn.execute(&sql, [SECRET]).unwrap() > 0);
    }
    assert!(filled > 30, "{filled}");
    let left = "SELECT count(*) FROM texts WHERE instr(body, ?1) = 0";
    let left: i64 = conn.query_row(left, [SECRET], |row| row.get(0)).unwrap();
    let all: Vec<String> = {
        let kinds = [
            ("project", "projects"),
            ("actor", "actors"),
            ("goal", "goals"),
            ("task", "tasks"),
            ("question", "questions"),
            ("run", "runs"),
            ("report", "reports"),
            ("artifact", "artifacts"),
            ("doc", "documents"),
        ];
        let each = kinds.iter().flat_map(|(kind, table)| {
            let mut all = conn.prepare(&format!("SELECT id FROM {table}")).unwrap();
            let all = all.query_map([], |row| row.get::<_, String>(0)).unwrap();
            all.map(|id| format!("wmh:{kind}/{}", id.unwrap()))
                .collect::<Vec<_>>()
        });
        each.collect()
    };
    drop(conn);
    // どの列にもない文章は、下書きから外れた前の内容だけ
    assert!(left < 10, "{left}");

    let person = reference("U");
    let human = place.with(&HUMAN);
    let me = ["--as", person.as_str()];
    let start = human.ok("changes", &me, None)["data"]["position"].take();
    let own = done(
        &place,
        SECRET,
        &["--as", &person, "--reason", "誤って書いた"],
    );
    assert_eq!(
        (&own["erased"], &own["pending"]),
        (&json!(true), &json!(false))
    );
    assert_eq!(holding(&place), 0);

    // 消したところは、参照と版を付けて、変化に出る
    let found: BTreeSet<&str> = own["found"]
        .as_array()
        .unwrap()
        .iter()
        .map(|own| own["ref"].as_str().unwrap())
        .collect();
    let mut told = BTreeSet::new();
    let mut after = start.as_str().unwrap().to_owned();
    loop {
        let own = human.ok(
            "changes",
            &[
                &me[..],
                &["--after", &after, "--type", "redacted", "--limit", "200"],
            ]
            .concat(),
            None,
        );
        for own in own["data"]["items"].as_array().unwrap() {
            told.insert(own["ref"].as_str().unwrap().to_owned());
        }
        match own["more"]["next"].as_str() {
            Some(next) => after = next.into(),
            None => break,
        }
    }
    assert_eq!(
        told.iter().map(String::as_str).collect::<BTreeSet<_>>(),
        found
    );

    for own in &all {
        let state = human.ok("resolve", &[own, "--as", &person], None)["data"]["items"][0].take();
        assert!(
            ["ok", "lost"].contains(&state["status"].as_str().unwrap()),
            "{state}"
        );
        if !own.starts_with("wmh:doc/") {
            let shown = human.ok("show", &[own, "--as", &person], None);
            assert_eq!(shown["data"]["items"][0]["status"], "ok", "{own}");
        }
        let past = human
            .ok("history", &[own, "--limit", "200", "--as", &person], None)
            .to_string();
        assert!(
            past.contains("redacted") || !found.iter().any(|at| at.starts_with(own.as_str())),
            "{own}"
        );
        assert!(!past.contains(SECRET));
    }
    human.ok("backup create", &me, None);
}

/// 参照の全体や、パスの全体を消しても、参照として読める
#[test]
fn wmh_27_an_erased_reference_can_still_be_read() {
    let place = Place::new();
    let person = place.init();
    let own = place.with(&HUMAN);
    let me = ["--as", person.as_str()];
    let url = "url:https://example.com/Zq7-hX2k";
    let input =
        json!({"title": "架空の題", "inputs": [url, "git:example@abcdef0:docs/Zq7-hX2k.md"]});
    let task = own.make("task add", &me, input);
    for words in [url, "docs/Zq7-hX2k.md"] {
        done(
            &place,
            words,
            &["--as", &person, "--reason", "誤って書いた"],
        );
    }
    let shown = own.ok("show", &[&task, "--as", &person], None);
    let inputs = &shown["data"]["items"][0]["detail"]["inputs"];
    assert_eq!(inputs[0]["ref"], "url:［消去］");
    assert_eq!(inputs[1]["ref"], "git:example@abcdef0:［消去］");
}

/// 条件をどう確かめたかの文も、文字列で消せ、報告を対象にしても消える。控えにもWALにも残らず、控えから戻しても
/// 戻らない
#[test]
fn wmh_27_37_how_a_condition_was_checked_is_erased_too() {
    let place = Place::new();
    let person = place.init();
    let human = place.with(&HUMAN);
    let me = ["--as", person.as_str()];
    let report = |how: &str| {
        let task =
            json!({"title": "架空の題", "purpose": "目的", "conditions": ["条件"], "start": true});
        let task = human.make("task add", &me, task);
        let args = [&[&task[..]][..], &me].concat();
        let shown = human.ok("show", &args, None);
        let id = &shown["data"]["items"][0]["detail"]["conditions"][0]["id"];
        let input = json!({"result": "succeeded", "summary": "要点", "body": "本文",
            "checks": [{"condition": id, "result": "met", "how": how}]});
        let own = human.ok("run report", &args, Some(&input.to_string()));
        let all = own["data"]["items"].as_array().unwrap();
        let mut all = all.iter().filter_map(|own| own["ref"].as_str());
        all.find(|own| own.starts_with("wmh:report"))
            .unwrap()
            .to_owned()
    };
    let how = |on: &str| {
        let own = human.ok("show", &[on, "--as", &person], None);
        own["data"]["items"][0]["detail"]["checks"][0]["how"].clone()
    };
    let (one, two) = (
        report(&format!("鍵 {SECRET} で開いた")),
        report("別の文 Zq7-other-9"),
    );
    let backup = human.ok("backup create", &me, None)["data"]["backup"]["id"].take();
    assert!(holding(&place) > 0);
    let reason = ["--as", person.as_str(), "--reason", "誤って書いた"];
    let start = human.ok("changes", &me, None)["data"]["position"].take();
    let own = done(&place, SECRET, &reason);
    assert_eq!(
        own["found"],
        json!([{"ref": one, "field": "how", "count": 1}])
    );
    assert_eq!(
        (how(&one), holding(&place)),
        (json!("鍵 ［消去］ で開いた"), 0)
    );
    let past = human.ok(
        "changes",
        &[&["--after", start.as_str().unwrap()][..], &me].concat(),
        None,
    );
    assert_eq!(past["data"]["items"][0]["ref"], one);
    // もうないものを消しても、同じ操作として覚えている（WMH-10）
    let op = "01QAP8QZ00YYPN7BZNJT28ZW04";
    let again = [&reason[..], &["--op", op]].concat();
    let none = done(&place, SECRET, &again);
    assert_eq!(
        (&none["found"], &none["erased"]),
        (&json!([]), &json!(false))
    );
    assert_eq!(done(&place, SECRET, &again), none);

    // 報告を対象にすると、ほかの本文と一緒に消える
    let args = [&reason[..], &["--target", &two]].concat();
    let own = human.ok("redact", &args, None)["data"].take();
    let fields = own["found"].as_array().unwrap().iter();
    let fields: Vec<&str> = fields.map(|own| own["field"].as_str().unwrap()).collect();
    assert!(fields.contains(&"how") && fields.contains(&"body"), "{own}");

    let args = [&me[..], &["--backup", backup.as_str().unwrap()]].concat();
    human.ok("backup restore", &args, None);
    assert_eq!(
        (how(&one), holding(&place)),
        (json!("鍵 ［消去］ で開いた"), 0)
    );
    let shown = human.ok("resolve", &[&two, "--as", &person], None);
    assert_eq!(shown["data"]["items"][0]["status"], "lost");
    for file in files(&place.root()) {
        let bytes = fs::read(&file).unwrap();
        let word = b"Zq7-other-9";
        assert!(
            !bytes.windows(word.len()).any(|own| own == word),
            "{file:?}"
        );
    }
}

/// 直した版が前の版と同じ文章を使っていれば、どちらの版も一覧と変化に出す。写しは版ごとにあるため
#[test]
fn wmh_27_every_version_with_the_words_is_told() {
    let place = Place::new();
    let person = place.init();
    let human = place.with(&HUMAN);
    let me = ["--as", person.as_str()];
    let input = json!({
        "title": "架空の題", "purpose": format!("目的 {SECRET}"), "conditions": ["条件"],
        "ready": true,
    });
    let task = human.make("task add", &me, input);
    let edit = json!({"scope": "範囲"}).to_string();
    human.ok("task edit", &[&task, "--as", &person], Some(&edit));
    let start = human.ok("changes", &me, None)["data"]["position"].take();
    let own = done(
        &place,
        SECRET,
        &["--as", &person, "--reason", "誤って書いた"],
    );
    let both = [1, 2].map(|no| format!("{task}@{no}"));
    let found = both
        .each_ref()
        .map(|own| json!({"ref": own, "field": "purpose", "count": 1}));
    assert_eq!(own["found"], json!(found));
    let after = ["--after", start.as_str().unwrap(), "--as", &person];
    let told = human.ok("changes", &after, None);
    let told = told["data"]["items"].as_array().unwrap().iter();
    assert_eq!(told.map(|own| own["ref"].clone()).collect::<Vec<_>>(), both);
}

/// 控えの後に消したことは、戻した後も、同じ形で `changes` に出る。対象ごと失われたものは、参照だけを示す。
/// 送れるかを決められないので、発端は示さない
#[test]
fn wmh_27_37_changes_tell_erasures_after_a_restore() {
    let place = Place::new();
    let person = place.init();
    let human = place.with(&HUMAN);
    let me = ["--as", person.as_str()];
    let input =
        |no: u32| json!({"title": format!("架空の題{no}"), "summary": format!("鍵 {SECRET}")});
    let sourced = [&me[..], &["--source", "url:https://example.com/plan"]].concat();
    let kept = human.make("task add", &sourced, input(1));
    let backup = human.ok("backup create", &me, None)["data"]["backup"]["id"].take();
    let lost = human.make("task add", &sourced, input(2));
    done(
        &place,
        SECRET,
        &["--as", &person, "--reason", "誤って書いた"],
    );
    let told = |env: &[(&str, &str)]| {
        let caller = place.with(env);
        let now = caller.ok("changes", &me, None)["data"]["position"].take();
        let (generation, _) = now.as_str().unwrap().split_once(':').unwrap();
        let start = format!("{generation}:0");
        let args = [&me[..], &["--after", &start, "--type", "redacted"]].concat();
        let own = caller.ok("changes", &args, None)["data"]["items"].take();
        own.as_array().unwrap().clone()
    };
    let before = told(&HUMAN);
    let refs: Vec<&Value> = before.iter().map(|own| &own["ref"]).collect();
    assert_eq!(refs, [&json!(kept), &json!(lost)]);
    let args = [&me[..], &["--backup", backup.as_str().unwrap()]].concat();
    human.ok("backup restore", &args, None);
    for env in [HUMAN, [("WMH_FOR", "ai:claude")]] {
        let after = told(&env);
        assert_eq!(after[0], before[0], "{env:?}");
        let mut wanted = before[1].clone();
        wanted["source"] = Value::Null;
        assert_eq!(after[1], wanted, "{env:?}");
    }
    human.refused("history", &[&[&*lost], &me[..]].concat(), None, "not_found");
    let past = human.ok("history", &[&[&*kept], &me[..]].concat(), None);
    let past = past["data"]["events"].as_array().unwrap().clone();
    let own = past.iter().find(|own| own["type"] == "redacted").unwrap();
    assert_eq!(own["reason"], "誤って書いた");
    assert_eq!(own["field"], "summary");
}

/// 最初の結果が失われた消去の送り直しは、`--json` でも人向けでも、なかったのではないと示す。消した文字列も、題も
/// 出さない
#[test]
fn wmh_10_27_37_a_lost_result_is_said() {
    let place = Place::new();
    let person = place.init();
    let human = place.with(&HUMAN);
    let me = ["--as", person.as_str()];
    let input = json!({"title": "架空の題", "summary": format!("鍵 {SECRET}")});
    human.make("task add", &me, input);
    let backup = human.ok("backup create", &me, None)["data"]["backup"]["id"].take();
    let op = "01QAP8QZ00YYPN7BZNJT28ZW04";
    let args = ["--as", &person, "--reason", "誤って書いた", "--op", op];
    assert_eq!(done(&place, SECRET, &args)["found"][0]["count"], 1);
    // 確定した後、済んだことを記録に書く前に止まり、DBも読めなくなった形にする
    let record = place.db().with_file_name("backups").join("notes.jsonl");
    let text = fs::read_to_string(&record).unwrap();
    let (kept, last) = text.trim_end().rsplit_once('\n').unwrap();
    assert!(last.contains(r#""kind":"erased""#), "{last}");
    fs::write(&record, format!("{kept}\n")).unwrap();
    let _ = fs::remove_file(place.db().with_file_name("wmh.sqlite3-wal"));
    fs::write(place.db(), "壊れた").unwrap();
    let back = [&me[..], &["--backup", backup.as_str().unwrap()]].concat();
    human.ok("backup restore", &back, None);

    let told = "空の項目は、なかったという意味ではない";
    for _ in 0..2 {
        let own = redact(&place, SECRET, &args);
        assert_eq!(own["data"]["found"], json!([]));
        assert_eq!(own["data"]["erased"], true);
        let all = own["warnings"].as_array().unwrap();
        let all: Vec<&Value> = all
            .iter()
            .filter(|own| own["code"] == "result_lost")
            .collect();
        assert!(all.len() == 1 && all[0]["message"].as_str().unwrap().contains(told));
        let args = [&["redact", "--match", "-"], &args[..]].concat();
        let shown = human.run(&args, Some(SECRET.as_bytes()));
        assert!(
            shown.code == 0 && shown.stdout.contains(told),
            "{}",
            shown.stdout
        );
        for text in [own.to_string(), shown.stdout] {
            assert!(!text.contains(SECRET) && !text.contains("架空の題"));
        }
    }
}

/// 対象で消すと、その版を開いても `lost` と返る。ほかの版と題は残る。根拠にしていた目標は「要再確認」になる
#[test]
fn wmh_27_an_erased_version_is_lost() {
    let place = Place::new();
    World::full(&place);
    let person = reference("U");
    let human = place.with(&HUMAN);
    let erase = |target: &str| {
        let args = [
            "--as",
            &person,
            "--target",
            target,
            "--reason",
            "誤って書いた",
        ];
        human.ok("redact", &args, None)["data"].take()
    };
    let status = |own: &str| {
        let mut own = human.ok("resolve", &[own, "--as", &person], None)["data"]["items"][0].take();
        assert_ne!(own["title"], "［消去］");
        own["status"].take()
    };
    let doc = reference("N1");
    let (old, now) = (format!("{doc}@1"), format!("{doc}@2"));
    let own = erase(&old);
    assert_eq!(
        own["found"],
        json!([{"ref": old, "field": "body", "count": 1}])
    );
    assert_eq!(
        [status(&old), status(&now), status(&doc)],
        ["lost", "ok", "ok"]
    );
    erase(&now);
    assert_eq!([status(&now), status(&doc)], ["lost", "lost"]);
    // もう消してあれば、消すものはない
    let again = erase(&now);
    assert_eq!(
        (&again["found"], &again["erased"]),
        (&json!([]), &json!(false))
    );

    // 根拠にした報告と、文書の版を消す
    for (goal, evidence, version) in [("G2", "R4", ""), ("G5", "N5", "@1")] {
        let (goal, evidence) = (reference(goal), reference(evidence) + version);
        let recheck = || {
            let own = human.ok("show", &[&goal, "--as", &person], None);
            own["data"]["items"][0]["detail"]["criteria"][0]["needs_recheck"].clone()
        };
        assert_eq!(recheck(), json!([]));
        erase(&evidence);
        assert_eq!(
            recheck(),
            json!([{"code": "evidence_lost", "ref": evidence}])
        );
        assert_eq!(status(&evidence), "lost");
    }
}

/// 文字列の渡し方。引数に書いたもの、改行だけのもの、理由に入っているものを断り、文字列を返事に出さない
#[test]
fn wmh_27_words_come_only_from_stdin() {
    let place = Place::new();
    let person = place.init();
    let own = place.with(&HUMAN);
    let me = ["--as", person.as_str()];
    let title = format!("題 {SECRET}");
    let task = own.make(
        "task add",
        &me,
        json!({"title": title, "purpose": "一行目\nKx7-secret-2\n三行目"}),
    );
    let refused = |args: &[&str], input: &str| {
        let args = [&["redact", "--json"], &me[..], args].concat();
        let out = own.run(&args, Some(input.as_bytes()));
        assert_eq!(out.code, 2, "{out}");
        let shown = [&out.stdout, &out.stderr].map(|own| own.contains(SECRET));
        assert_eq!(shown, [false; 2], "{out}");
    };
    let reason = ["--reason", "誤って書いた"];
    refused(&[&["--match", SECRET][..], &reason].concat(), "");
    refused(&reason, SECRET);
    refused(
        &[&["--match", "-", "--target", &task][..], &reason].concat(),
        SECRET,
    );
    refused(&[&["--target", &task][..], &reason].concat(), "");
    refused(&["--match", "-"], SECRET);
    refused(&["--match", "-", "--input", "-"], r#"{"reason": "理由"}"#);
    refused(&[&["--match", "-"][..], &reason].concat(), "\r\n");
    refused(&["--match", "-", "--reason", &title], SECRET);
    refused(
        &[&["--match", "-", "--count", "多い"][..], &reason].concat(),
        SECRET,
    );
    let out = own.run(
        &[&["redact", "--json", "--match", "-"], &me[..], &reason].concat(),
        Some(&[0xff, 0xfe]),
    );
    assert_eq!(out.code, 2, "{out}");

    // Windowsの道具が付ける改行と、改行の書き方の違いを問わない
    let args = [&me[..], &reason].concat();
    let found = done(&place, "一行目\r\nKx7-secret-2\r\n", &args);
    assert_eq!(
        found["found"],
        json!([{"ref": task, "field": "purpose", "count": 1}])
    );
    let found = done(&place, &format!("{SECRET}\n"), &args);
    assert_eq!(
        found["found"],
        json!([{"ref": task, "field": "title", "count": 1}])
    );
    let shown = own.ok("show", &[&task, "--as", &person], None)["data"]["items"][0].take();
    assert_eq!(
        (&shown["title"], &shown["detail"]["purpose"]),
        (&json!("題 ［消去］"), &json!("［消去］\n三行目"))
    );
    assert_eq!(holding(&place), 0);
}

/// 短い文字列は、一覧で見た件数を渡すまで消さない
#[test]
fn wmh_27_short_words_are_counted_first() {
    let place = Place::new();
    let person = place.init();
    let own = place.with(&HUMAN);
    let me = ["--as", person.as_str()];
    let task = own.make(
        "task add",
        &me,
        json!({"title": "暗証の話", "purpose": "2468と2468"}),
    );
    let looked = done(&place, "2468", &["--as", &person, "--dry-run"]);
    assert_eq!(
        looked["found"],
        json!([{"ref": task, "field": "purpose", "count": 2}])
    );
    let args = ["--as", person.as_str(), "--reason", "誤って書いた"];
    let error = redact(&place, "2468", &args)["error"].take();
    assert_eq!(
        (&error["code"], &error["rule"]),
        (&json!("blocked"), &json!("WMH-27"))
    );
    assert_eq!(error["next"], json!(["redact --dry-run"]));
    let told = error["message"].as_str().unwrap();
    assert!(told.contains("2件") && !told.contains("2468"), "{told}");
    let own = done(&place, "2468", &[&args[..], &["--count", "2"]].concat());
    assert_eq!(own["erased"], true);
}

/// エージェントも、代理の記録もできない。あるかどうかも分からない
#[test]
fn wmh_41_only_a_person_erases() {
    let place = Place::new();
    let person = place.init();
    let me = ["--as", person.as_str()];
    let human = place.with(&HUMAN);
    let agent = human.make(
        "actor add",
        &me,
        json!({"name": "実装担当", "kind": "agent"}),
    );
    human.make("task add", &me, json!({"title": SECRET}));
    let claude = place.with(&[("WMH_FOR", "ai:claude")]);
    let ask = |words: &str, more: &[&str]| {
        let args = [
            &[
                "redact",
                "--match",
                "-",
                "--json",
                "--as",
                &agent,
                "--reason",
                "理由",
                "--op",
                "01QAP8QZ00YYPN7BZNJT28ZW04",
            ],
            more,
        ]
        .concat();
        claude.reply("redact", &args, Some(words))
    };
    for more in [&[][..], &["--dry-run"], &["--decided-by", &person]] {
        let own = ask(SECRET, more);
        assert_eq!(own["error"]["code"], "needs_person");
        assert_eq!(own, ask("どこにもない文字列", more));
    }
}

/// 文章だけの値で送れない文章を消しても、送れない相手の `history` に、その項目と、消した理由を出さない
#[test]
fn wmh_17_a_protected_text_is_not_told_in_history() {
    let place = Place::new();
    let person = place.init();
    let human = place.with(&HUMAN);
    let me = ["--as", person.as_str()];
    let agent = human.make(
        "actor add",
        &me,
        json!({"name": "実装担当", "kind": "agent"}),
    );
    let own = place
        .with(&[("WMH_FOR", "ai:claude")])
        .set("WMH_AI", "@ai.jsonl");
    let ai = place.with(&[("WMH_FOR", "ai:claude")]);
    let task = ai.make("task add", &["--as", &agent], json!({"title": "架空の題"}));
    fs::write(
        place.dir.join("ai.jsonl"),
        "{\"ai\":{\"all\":\"allow\",\"except\":{\"codex\":\"deny\"}}}\n",
    )
    .unwrap();
    own.ok(
        "task cancel",
        &[&task, "--as", &agent, "--reason", &format!("理由 {SECRET}")],
        None,
    );
    let codex = place.with(&[("WMH_FOR", "ai:codex")]);
    done(
        &place,
        SECRET,
        &["--as", &person, "--reason", "codexに見せない事情"],
    );
    let past = codex.ok("history", &[&task], None).to_string();
    assert!(!past.contains("codexに見せない事情"));
}

/// 控えを写した場所の名前に同じ文字列があっても、返事に、その文字列を出さない
#[test]
fn wmh_27_the_reply_does_not_repeat_the_words_in_a_path() {
    let place = Place::new();
    let person = place.init();
    let human = place.with(&HUMAN);
    let me = ["--as", person.as_str()];
    human.make("task add", &me, json!({"title": format!("題 {SECRET}")}));
    let to = place.path(&format!("保存 {SECRET}"));
    fs::create_dir(&to).unwrap();
    human.ok(
        "backup create",
        &["--as", &person, "--to", &to, "--secret-checked"],
        None,
    );
    let own = redact(
        &place,
        SECRET,
        &["--as", &person, "--reason", "誤って書いた"],
    );
    assert!(!own.to_string().contains(SECRET));
}

/// 一覧には、公開範囲によらず、すべての所が出る。読む相手が人のときだけにする
#[test]
fn wmh_17_only_for_a_human_reader() {
    let place = Place::new();
    let person = place.init();
    let human = place.with(&HUMAN);
    let me = ["--as", person.as_str()];
    human.make("task add", &me, json!({"title": SECRET}));
    let claude = [("WMH_FOR", "ai:claude")];
    // 端末で相手を省いたときと、AIに渡す環境で人を名乗ったとき（WMH-40）
    for (env, code, rule) in [
        (&[][..], "not_permitted", "WMH-17"),
        (&claude, "needs_person", "WMH-40"),
    ] {
        let told = [SECRET, "どこにもない文字列"].map(|words| {
            let args = [
                "redact",
                "--match",
                "-",
                "--dry-run",
                "--json",
                "--as",
                &person,
                "--op",
                "01QAP8QZ00YYPN7BZNJT28ZW04",
            ];
            place.with(env).reply("redact", &args, Some(words))
        });
        assert_eq!(told[0]["error"]["code"], code);
        assert_eq!(told[0]["error"]["rule"], rule);
        assert_eq!(told[0], told[1]);
    }
}

/// 消した対象の更新番号が進む。消す前に読んだ番号では、消した本文を書き戻せない（WMH-11）
#[test]
fn wmh_11_27_the_revision_moves_on() {
    let place = Place::new();
    let person = place.init();
    let human = place.with(&HUMAN);
    let me = ["--as", person.as_str()];
    let doc = human.make(
        "doc add",
        &me,
        json!({"title": "題", "body": format!("一 {SECRET}")}),
    );
    let rev =
        || human.ok("resolve", &[&doc, "--as", &person], None)["data"]["items"][0]["rev"].take();
    let before = rev().as_u64().unwrap();
    done(
        &place,
        SECRET,
        &["--as", &person, "--reason", "誤って書いた"],
    );
    assert_eq!(rev(), before + 1);
    let old = json!({"body": format!("一 {SECRET} 直した")}).to_string();
    let args = [&doc, "--as", &person, "--expect", &before.to_string()];
    human.refused("doc revise", &args, Some(&old), "conflict");
    assert_eq!(holding(&place), 0);
}

/// 控えが使用中なら、何も変えずに断り、どの控えかを示す。空けば、同じ操作IDで送り直せる
#[test]
fn wmh_27_a_backup_in_use_is_named() {
    let place = Place::new();
    let person = place.init();
    let human = place.with(&HUMAN);
    let me = ["--as", person.as_str()];
    human.make("task add", &me, json!({"title": format!("題 {SECRET}")}));
    let backup = human.ok("backup create", &me, None)["data"]["backup"].take();
    let name = backup["place"].as_str().unwrap();
    let held = Connection::open(place.db().with_file_name(name)).unwrap();
    held.execute_batch("BEGIN EXCLUSIVE").unwrap();
    let op = "01QAP8QZ00YYPN7BZNJT28ZW04";
    let args = [
        "--as",
        person.as_str(),
        "--reason",
        "誤って書いた",
        "--op",
        op,
    ];
    for more in [&[][..], &["--dry-run"]] {
        let error = redact(&place, SECRET, &[&args[..], more].concat())["error"].take();
        assert_eq!(error["code"], "busy");
        let told = error["message"].as_str().unwrap();
        assert!(told.contains(name) && !told.contains(SECRET), "{told}");
    }
    drop(held);
    let own = done(&place, SECRET, &args);
    assert_eq!(
        (&own["erased"], &own["pending"]),
        (&json!(true), &json!(false))
    );
    assert_eq!(holding(&place), 0);
}
