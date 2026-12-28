//! 引数、環境変数、入力、場所、会話の値と、`docs/detail.md` の9章の決まりを、コマンドを起動して確かめる。

mod common;

use std::fs;
use std::path::Path;

use common::world::World;
use common::{Caller, Place, contract, no_codex, records};
use serde_json::{Value, json};
use wmh_rules::ids::{ArtifactId, Ver};
use wmh_rules::refs::{Kind, Obj, Ref};
use wmh_rules::rows::QuestionKind;
use wmh_rules::{
    Ai, ArtifactAdd, ArtifactContent, ArtifactIntegrated, DocAdd, LinkRole, LinkStep, Op,
    Permission, Provider, QuestionAsk, QuestionDraft, Visibility,
};

const OP: &str = "01QAP8QZ00YYPN7BZNJT28ZW04";
const HUMAN: [(&str, &str); 1] = [("WMH_FOR", "human")];
const CLAUDE: [(&str, &str); 1] = [("WMH_FOR", "ai:claude")];

/// 領域と、最初の管理者、エージェント
fn team() -> (Place, String, String) {
    let place = Place::new();
    let person = place.init();
    let agent = json!({"name": "実装担当", "kind": "agent"});
    let agent = place.with(&[]).make("actor add", &["--as", &person], agent);
    (place, person, agent)
}

fn ready_task(ai: Value) -> Value {
    json!({"title": "架空の題", "purpose": "目的", "conditions": ["条件"], "ready": true, "ai": ai})
}

fn show(place: &Place, env: &[(&str, &str)], args: &[&str]) -> Value {
    place.with(env).ok("show", args, None)["data"]["items"].take()
}

// ---- 公開範囲の値 ----

/// `parse` の17件を、入力の文字のまま渡す
#[test]
fn every_visibility_value_is_read_as_the_shared_cases_say() {
    let (place, person, _) = team();
    let cases = contract("kbp-io/visibility-cases.json");
    let cases = cases["parse"].as_array().unwrap();
    assert_eq!(cases.len(), 17);
    let human = place.with(&HUMAN);
    for case in cases {
        let text = case["text"].as_str().unwrap();
        let input = format!(r#"{{"title": "架空の題", "ai": {text}}}"#);
        let args = ["--as", person.as_str()];
        if case["ok"] == false {
            human.refused("task add", &args, Some(&input), "invalid_input");
            continue;
        }
        let made = human.ok("task add", &args, Some(&input));
        let made = made["data"]["items"][0]["ref"].as_str().unwrap();
        let shown = show(&place, &HUMAN, &[made, "--as", &person]);
        assert_eq!(shown[0]["ai"], case["value"], "{}", case["name"]);
    }
}

// ---- 入力 ----

#[test]
fn wrong_input_is_refused_without_echoing_it() {
    let (place, person, _) = team();
    let long = "秘".repeat(121);
    for input in [
        r#"{"title": "題", "秘": 1}"#,
        r#"{"title": "題", "title": "秘"}"#,
        r#"{"title": "題", "derived_from": [{"ref": "acz:thread/秘"}]}"#,
        r#"{"title": ["秘"]}"#,
        r#"{"title": "秘\n秘"}"#,
        &format!(r#"{{"title": "{long}"}}"#),
        r#"{"title": "題", "summary": null}"#,
        r#"{"title": "題", "ready": "秘"}"#,
        r#"{"title": "題", "requester": "wmh:task/01QAP8QZ00YYPN7BZNJT28ZW04"}"#,
        r#"{"title": "題", "external": "秘"}"#,
        r#"["秘"]"#,
        r#"{"title": "秘"} 秘"#,
        "秘",
        "",
    ] {
        let error =
            place
                .with(&[])
                .refused("task add", &["--as", &person], Some(input), "invalid_input");
        assert!(!error.to_string().contains('秘'), "{error}");
    }
}

#[test]
fn input_comes_from_arguments_files_or_stdin() {
    let (place, person, _) = team();
    let me = ["--as", &person, "--op", OP];
    let args = [&me[..], &["--title", "架空の題", "--summary", "要点"]].concat();
    let own = place.with(&[]);
    let first = own.ok("task add", &args, None);
    // 渡し方が違っても、同じ内容なら、同じ操作の再送になる
    let text = "\u{feff}{\"summary\": \"要点\", \"title\": \"架空の題\"}";
    fs::write(place.dir.join("in.json"), text).unwrap();
    let file = own.ok(
        "task add",
        &[&me[..], &["--input", "in.json"]].concat(),
        None,
    );
    let split = [&me[..], &["--title", "架空の題"]].concat();
    let split = own.ok("task add", &split, Some(r#"{"summary": "要点"}"#));
    assert_eq!((&file, &split), (&first, &first));

    let twice = ["--as", &person, "--title", "題"];
    own.refused(
        "task add",
        &twice,
        Some(r#"{"title": "題"}"#),
        "invalid_input",
    );
    own.refused(
        "task add",
        &["--as", &person, "--input", "none.json"],
        None,
        "invalid_input",
    );
    let out = own.run(
        &["task", "add", "--as", &person, "--input", "-", "--json"],
        Some(b"{\"title\": \"\xff\"}"),
    );
    assert_eq!(out.json()["error"]["code"], "invalid_input");
}

#[test]
fn bad_option_values_are_refused_by_name() {
    let (place, person, _) = team();
    let own = place.with(&[]);
    for (name, value) in [
        ("--as", "秘"),
        ("--as", "wmh:task/01QAP8QZ00YYPN7BZNJT28ZW04"),
        ("--decided-by", "秘"),
        ("--channel", "秘"),
        ("--for", "ai:秘"),
        ("--for", "人"),
        ("--data", "秘"),
    ] {
        let error = own.refused(
            "task add",
            &[name, value, "--title", "題"],
            None,
            "invalid_input",
        );
        let message = error["message"].as_str().unwrap();
        assert!(
            message.contains(name) && !message.contains('秘'),
            "{message}"
        );
    }
    let error = own.refused(
        "task add",
        &["--as", &person, "--expect", "1", "--title", "題"],
        None,
        "invalid_input",
    );
    assert!(error["message"].as_str().unwrap().contains("--expect"));
    own.refused(
        "task add",
        &["--as", &person, "--source", "秘", "--title", "題"],
        None,
        "invalid_input",
    );
    for name in ["WMH_ACTOR", "WMH_FOR"] {
        let own = place.with(&[(name, "")]);
        let error = own.refused("task add", &["--title", "題"], None, "invalid_input");
        assert!(error["message"].as_str().unwrap().contains(name));
    }
    own.refused(
        "actor edit",
        &["秘", "--as", &person],
        None,
        "invalid_input",
    );
    own.refused("actor list", &["--limit", "201"], None, "invalid_input");
}

/// 領域の名前は、使えないものと、扱えないものを分ける。どちらも、領域は決まっていない
#[test]
fn only_the_main_space_is_known() {
    let place = Place::new();
    for (name, code) in [
        ("other", "unsupported"),
        ("Main", "invalid_input"),
        ("com1", "invalid_input"),
        ("", "invalid_input"),
    ] {
        for (env, args) in [
            (vec![("WMH_SPACE", name)], vec![]),
            (vec![], vec!["--space", name]),
        ] {
            let own = place.with(&env).call("version", &args, None);
            assert_eq!(
                (&own["error"]["code"], &own["space"]),
                (&json!(code), &Value::Null),
                "{name}"
            );
        }
    }
    let main = place.with(&[("WMH_SPACE", "other")]);
    main.ok("version", &["--space", "main"], None);
    // 引数の解釈に失敗しても、領域が決まっていたかは変わらない
    for (args, space) in [
        (vec!["--unknown"], Value::Null),
        (vec!["--unknown", "--space", "main"], json!("main")),
    ] {
        let own = main.call("version", &args, None);
        assert_eq!(
            (&own["error"]["code"], &own["space"]),
            (&json!("invalid_input"), &space)
        );
    }
}

// ---- 場所 ----

/// 場所を決める環境変数がなければ、ほかの場所を推し量らずに断る
#[test]
fn a_missing_place_is_refused() {
    let place = Place::new();
    let (data, config) = match () {
        () if cfg!(windows) => (vec!["LOCALAPPDATA"], vec!["APPDATA"]),
        () if cfg!(target_os = "macos") => (vec!["HOME"], vec!["HOME"]),
        () => (
            vec!["XDG_DATA_HOME", "HOME"],
            vec!["XDG_CONFIG_HOME", "HOME"],
        ),
    };
    for names in [data, config] {
        let mut own = place.with(&[]);
        for name in &names {
            own = own.unset(name);
        }
        for (op, args) in [("init", &["--admin-name", "名前"][..]), ("actor list", &[])] {
            let got = own.call(op, args, None);
            assert_eq!(
                (&got["error"]["code"], &got["space"]),
                (&json!("unavailable"), &Value::Null)
            );
        }
        let relative = own.set(names[0], "here");
        assert_eq!(relative.call("actor list", &[], None)["ok"], false);
    }
    assert_eq!(fs::read_dir(&place.dir).unwrap().count(), 0);

    // 両方を渡せば、OSごとの場所は要らない
    let mut own = place.with(&[("WMH_CONFIG", &place.path("conf"))]);
    for name in [
        "LOCALAPPDATA",
        "APPDATA",
        "HOME",
        "XDG_DATA_HOME",
        "XDG_CONFIG_HOME",
    ] {
        own = own.unset(name);
    }
    own.ok(
        "init",
        &["--admin-name", "名前", "--data", &place.path("data")],
        None,
    );
    // `cosmos.toml` が場所を決めた後は、`--data` も要らない
    own.ok("actor list", &[], None);
}

#[test]
fn init_refuses_two_different_places_and_a_second_run() {
    let place = Place::new();
    let (one, two) = (place.path("one"), place.path("two"));
    let own = place.with(&[("WMH_DATA", &one)]);
    let args = ["--admin-name", "名前", "--op", OP, "--data"];
    own.refused(
        "init",
        &[&args[..], &[&two]].concat(),
        None,
        "invalid_input",
    );
    own.refused("init", &["--admin-name", " "], None, "invalid_input");
    own.refused(
        "init",
        &["--admin-name", "名前", "--dry-run"],
        None,
        "unsupported",
    );
    own.set("WMH_AI", "@none.jsonl").refused(
        "init",
        &["--admin-name", "名前"],
        None,
        "unavailable",
    );
    // 断った後には、何も残らない
    assert_eq!(fs::read_dir(&place.dir).unwrap().count(), 0);

    let own = place.with(&[("WMH_DATA", &one)]);
    let first = own.ok("init", &[&args[..], &[&one]].concat(), None);
    // WMH-10
    let again = own.ok("init", &[&args[..], &[&one]].concat(), None);
    assert_eq!(again["data"]["settings"], "created");
    assert_eq!(again, first);
    own.refused("init", &["--admin-name", "名前"], None, "blocked");
    // WMH-40
    let other = own.set("WMH_FOR", "ai:codex");
    let error = other.refused(
        "init",
        &["--admin-name", "名前", "--for", "human"],
        None,
        "not_permitted",
    );
    assert_eq!(error["rule"], "WMH-40");
}

/// 設定ファイルを作った場所を、人向けの文で示す。`--data` だけを渡した人が、設定ファイルは別の所にできたと
/// 気付けるように、決まった場所に作ったときは、そのことも書く。JSONの形は変えない
#[test]
fn init_tells_people_where_the_settings_are() {
    let run = |place: &Place, env: &[(&str, &str)], args: &[&str]| {
        let args = [&["init", "--admin-name", "名前", "--op", OP], args].concat();
        place.with(env).run(&args, None)
    };
    let line = |text: &str| {
        let own = text.lines().map(str::trim);
        let own = own.filter_map(|own| own.strip_prefix("設定ファイル: "));
        let own: Vec<_> = own.collect();
        assert!(own.len() <= 1, "{text}");
        own.first().map(|own| (*own).to_owned())
    };
    let usual = "WMH_CONFIG";

    // 決まった場所
    let place = Place::new();
    let data = place.path("data");
    let own = run(&place, &[], &["--data", &data]).stdout;
    let file = place.config().join("cosmos.toml");
    assert!(file.exists());
    let told = line(&own).unwrap();
    assert!(told.starts_with(file.to_str().unwrap()), "{told}");
    assert!(
        told.contains("新しく作った") && own.contains(usual),
        "{own}"
    );
    // 送り直しでは、今回は作っていない
    let own = run(&place, &[], &["--data", &data]).stdout;
    assert!(!line(&own).unwrap().contains("新しく作った"), "{own}");
    // JSONには、足さない
    let own = run(&place, &[], &["--data", &data, "--json"]).json();
    let keys: Vec<&String> = own["data"].as_object().unwrap().keys().collect();
    assert_eq!(keys, ["admin", "data_root", "settings"]);

    // 渡された場所
    let place = Place::new();
    let config = place.path("config");
    let env = [("WMH_CONFIG", config.as_str())];
    let own = run(&place, &env, &["--data", &place.path("data")]).stdout;
    let told = line(&own).unwrap();
    let file = Path::new(&config).join("cosmos.toml");
    assert!(told.starts_with(file.to_str().unwrap()), "{told}");
    assert!(
        told.contains("新しく作った") && !own.contains(usual),
        "{own}"
    );
}

/// 領域は作れなくても、設定ファイルを作ってあれば、断る文で示す
#[test]
fn init_tells_of_the_settings_even_when_refused() {
    let place = Place::new();
    place.init();
    fs::remove_file(place.config().join("cosmos.toml")).unwrap();
    let args = ["init", "--admin-name", "名前"];
    let first = place.run(&args);
    assert_eq!(first.code, 1, "{first}");
    let file = place.config().join("cosmos.toml");
    assert!(file.exists());
    assert!(first.stderr.contains(file.to_str().unwrap()), "{first}");
    // 二度目は、もう作ってある
    let second = place.run(&args);
    assert!(!second.stderr.contains("cosmos.toml"), "{second}");
}

#[test]
fn there_is_no_database_before_init() {
    let place = Place::new();
    let error = place
        .with(&[])
        .refused("actor list", &[], None, "unavailable");
    assert_eq!(error["next"], json!(["init"]));
    assert_eq!(fs::read_dir(&place.dir).unwrap().count(), 0);
}

/// WMH-38。知らない形のDBには、何も書かない
#[test]
fn wmh_38_a_newer_database_is_left_alone() {
    let (place, person, _) = team();
    let mut bytes = fs::read(place.db()).unwrap();
    bytes[60..64].copy_from_slice(&2_u32.to_be_bytes());
    fs::write(place.db(), &bytes).unwrap();
    for (op, args) in [
        ("actor list", &[][..]),
        ("task add", &["--as", &person, "--title", "題"]),
    ] {
        let error = place.with(&[]).refused(op, args, None, "unsupported");
        assert_eq!(error["rule"], "WMH-38");
    }
    assert_eq!(fs::read(place.db()).unwrap(), bytes);
}

// ---- 変更 ----

/// 操作IDは、`--dry-run` でも、`--op` を省いても、返事の `op` に入れ、標準エラーに出す（WMH-10）。二つが同じことは、
/// 呼ぶたびに確かめている
#[test]
fn wmh_10_the_operation_id_is_told_without_being_given() {
    let (place, person, _) = team();
    let human = place.with(&[("WMH_FOR", "human")]);
    let me = ["--as", person.as_str()];
    let told = |own: Value| {
        assert!(
            own["op"].as_str().is_some_and(|own| own.len() == 26),
            "{own}"
        )
    };
    let made = human.ok("backup create", &me, None);
    let id = made["data"]["backup"]["id"].as_str().unwrap();
    let args = [&me[..], &["--backup", id, "--dry-run"]].concat();
    told(human.ok("backup restore", &args, None));
    let args = [&me[..], &["--title", "架空の題"]].concat();
    told(human.ok("task add", &args, None));
}

#[test]
fn wmh_10_a_resend_returns_the_first_reply() {
    let (place, person, _) = team();
    let own = place.with(&[]);
    let args = ["--as", &person, "--op", OP, "--title", "架空の題"];
    let dry = own.ok("task add", &[&args[..], &["--dry-run"]].concat(), None);
    let first = own.ok("task add", &args, None);
    // 試すだけの操作は、操作IDを使わない。作られるもののIDは、保存するときに決まる
    assert_ne!(dry, first);
    assert_eq!(own.ok("task add", &args, None), first);
    assert_eq!(
        own.ok("task add", &[&args[..], &["--dry-run"]].concat(), None),
        first
    );
    let other = ["--as", &person, "--op", OP, "--title", "ほかの題"];
    for more in [&[][..], &["--dry-run"]] {
        let error = own.refused(
            "task add",
            &[&other[..], more].concat(),
            None,
            "op_mismatch",
        );
        assert_eq!(error["rule"], "WMH-10");
    }
}

#[test]
fn dry_run_uses_the_same_rules_and_saves_nothing() {
    let (place, person, agent) = team();
    let own = place.with(&[]);
    let before = fs::read(place.db()).unwrap();
    let base = [agent.as_str(), "--as", &person, "--dry-run"];
    let got = own.ok(
        "actor edit",
        &[&base[..], &["--name", "新しい名前", "--state", "retired"]].concat(),
        None,
    );
    let expected =
        json!([{"ref": agent, "state": "retired", "version": null, "rev": 2, "made": false}]);
    assert_eq!(got["data"]["items"], expected);
    own.refused(
        "actor edit",
        &[&base[..], &["--expect", "7"]].concat(),
        None,
        "conflict",
    );
    own.refused(
        "actor edit",
        &[&base[..], &["--admin"]].concat(),
        None,
        "blocked",
    );
    let made = own.ok(
        "task add",
        &["--as", &person, "--title", "題", "--dry-run"],
        None,
    );
    let made = made["data"]["items"][0]["ref"].as_str().unwrap();
    assert_eq!(show(&place, &[], &[made])[0]["status"], "not_found");
    assert_eq!(show(&place, &[], &[&agent])[0]["rev"], 1);
    assert_eq!(fs::read(place.db()).unwrap(), before);
}

#[test]
fn wmh_11_a_stale_number_is_a_conflict() {
    let (place, person, agent) = team();
    let own = place.with(&[]);
    let edit = |name, rev| [&agent, "--as", &person, "--name", name, "--expect", rev];
    own.ok("actor edit", &edit("二つ目", "1"), None);
    let error = own.refused("actor edit", &edit("三つ目", "1"), None, "conflict");
    assert_eq!(
        (&error["rule"], &error["refs"]),
        (&json!("WMH-11"), &json!([agent]))
    );
    assert_eq!(show(&place, &[], &[&agent])[0]["title"], "二つ目");
}

/// WMH-1。作業へ直接報告すると、作業中になった時の版の報告になる。版が変わっていれば、どの版かを示させる
#[test]
fn wmh_1_a_direct_report_names_the_version_it_read() {
    let (place, person, agent) = team();
    let (human, own) = (place.with(&HUMAN), place.with(&CLAUDE));
    let mut add = ready_task(json!({"all": "allow"}));
    add["assignee"] = json!(agent);
    let task = human.make("task add", &["--as", &person], add);
    let at = |version: u64| format!("{task}@{version}");
    own.ok("task take", &[&task, "--as", &agent], None);
    let widen = |scope: &str| {
        let args = [task.as_str(), "--as", &person, "--scope", scope];
        human.ok("task edit", &args, None);
    };
    let told = |on: &str, result: &'static str| {
        let texts = ["--result", result, "--summary", "要点", "--body", "本文"];
        let args = [&[on, "--as", agent.as_str()][..], &texts].concat();
        args.into_iter().map(String::from).collect::<Vec<_>>()
    };
    let report = |on: &str, result| {
        let args = told(on, result);
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        own.ok("run report", &args, None)
    };
    let refuse = |on: &str, code| {
        let args = told(on, "failed");
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        own.refused("run report", &args, None, code)
    };
    let version_of = |done: &Value| {
        let report = done["data"]["items"][1]["ref"].as_str().unwrap();
        show(&place, &CLAUDE, &[report])[0]["detail"]["task"].clone()
    };

    let done = report(&task, "failed");
    assert_eq!((version_of(&done), codes(&done)), (json!(at(1)), vec![]));
    widen("範囲");
    let error = refuse(&task, "conflict");
    assert_eq!(
        (&error["rule"], &error["refs"], &error["next"]),
        (
            &json!("WMH-1"),
            &json!([at(2)]),
            &json!(["show", "run report"])
        )
    );
    let message = error["message"].as_str().unwrap();
    assert!(message.contains("<作業>@<版>"), "{message}");
    let done = report(&at(1), "failed");
    assert_eq!(
        (version_of(&done), codes(&done)),
        (json!(at(1)), vec!["older_version"])
    );
    let done = report(&at(2), "failed");
    assert_eq!((version_of(&done), codes(&done)), (json!(at(2)), vec![]));
    assert_eq!(refuse(&at(9), "not_found")["refs"], json!([at(9)]));

    // 始めるときと、ほかの操作では、今の版だけを受け付ける（WMH-11）
    let start = |on: &str| [on, "--as", agent.as_str()].map(String::from);
    let error = own.refused(
        "run start",
        &start(&at(1)).each_ref().map(|own| own.as_str()),
        None,
        "conflict",
    );
    assert_eq!(
        (&error["rule"], &error["refs"]),
        (&json!("WMH-11"), &json!([at(2)]))
    );
    let begun = own.ok(
        "run start",
        &start(&at(2)).each_ref().map(|own| own.as_str()),
        None,
    );
    let run = begun["data"]["items"][0]["ref"].as_str().unwrap();
    widen("広い範囲");
    let error = refuse(&at(3), "conflict");
    assert_eq!(
        (&error["rule"], &error["refs"]),
        (&json!("WMH-1"), &json!([run, at(2)]))
    );

    // 版を省けば、今までどおり、動いている実行の版の報告になる。受け入れるには、今の条件も満たすと示す
    let done = report(&task, "succeeded");
    assert_eq!(
        (version_of(&done), codes(&done)),
        (json!(at(2)), vec!["older_version"])
    );
    let review = &human.ok("inbox", &["--as", &person], None)["data"]["items"][0];
    assert_eq!(review["old_version"], json!(true), "{review}");
    let made = done["data"]["items"][1]["ref"].as_str().unwrap();
    let rev = show(&place, &CLAUDE, &[&task])[0]["rev"].to_string();
    let accept = [&task, "--as", &person, "--expect", &rev, "--report", made];
    human.refused("task accept", &accept, None, "blocked");
}

/// WMH-8、17。権利が足りないときは、要る権利と、任せてもらう相手を示す。送れない相手は、いることも示さない
#[test]
fn wmh_8_a_refusal_says_which_right_and_whom_to_ask() {
    let (place, person, agent) = team();
    let (human, claude) = (place.with(&HUMAN), place.with(&CLAUDE));
    let me = ["--as", person.as_str()];
    let draft = json!({"title": "架空の下書き", "assignee": agent});
    let draft = human.make("task add", &me, draft);
    let other = json!({"name": "ほかの担当", "kind": "agent"});
    let other = human.make("actor add", &me, other);
    let task = human.make("task add", &me, ready_task(json!({"all": "allow"})));
    let ask = format!("決定権者（{person}）に、`grant give` で任せてもらってください");
    for (op, args, refs, message) in [
        (
            "task ready",
            vec![draft.as_str()],
            json!([draft]),
            format!("この操作には、作業の `manage` の権利が要る。{ask}"),
        ),
        (
            "task wait",
            vec![&task, "--kind", "external", "--text", "都合", "--blocks"],
            json!([task]),
            format!("担当でなければ、この操作には、作業の `plan` の権利が要る。{ask}"),
        ),
        (
            "grant give",
            vec![&task, "--right", "plan", "--to", &agent],
            json!([task]),
            format!(
                "作業の `plan` を任せるには、自分が、さらに任せてよいと任されている必要がある。{ask}"
            ),
        ),
    ] {
        let args = [&args[..], &["--as", &other]].concat();
        let error = claude.refused(op, &args, None, "not_permitted");
        assert_eq!(
            (&error["rule"], &error["refs"], &error["message"]),
            (&json!("WMH-8"), &refs, &json!(message))
        );
    }
    let error = claude.refused("task take", &[&draft, "--as", &agent], None, "blocked");
    assert_eq!(error["refs"], json!([draft]));

    // 決定権者の名前を送れなければ、いることを示さない
    fs::write(
        place.dir.join("ai.jsonl"),
        json!({"ai": no_codex()}).to_string() + "\n",
    )
    .unwrap();
    let source = format!("acz:thread/{OP}#turn=3");
    let proxied = ["--as", &agent, "--decided-by", &person, "--source", &source];
    let hidden = json!({"name": "架空の人", "kind": "person"});
    let talk = claude.clone().set("WMH_AI", "@ai.jsonl");
    let hidden = talk.make("actor add", &proxied, hidden);
    let theirs = json!({"title": "架空の下書き", "ai": {"all": "allow"}});
    let theirs = human.make("task add", &["--as", &hidden], theirs);
    for (reader, tells) in [("ai:claude", true), ("ai:codex", false)] {
        let own = place.with(&[("WMH_FOR", reader)]);
        let error = own.refused(
            "task ready",
            &[&theirs, "--as", &other],
            None,
            "not_permitted",
        );
        let message = error["message"].as_str().unwrap();
        assert_eq!(error["refs"], json!([theirs]));
        assert_eq!(message.contains(&hidden), tells, "{message}");
        assert_eq!(message.contains("決定権者"), tells, "{message}");
        assert!(message.contains("`manage`"), "{message}");
    }
}

/// WMH-25、26、40、41。AIか自動処理に渡す環境では、人を名乗る変更を、どれも通さない。相手を `ai` に狭めても、
/// 試すだけでも、送り直しでも同じ。引数だけでプロバイダを挙げたときは、本人が行う操作だけを断る
#[test]
fn wmh_40_nobody_changes_as_a_person_in_an_ai_environment() {
    let (place, person, agent) = team();
    let human = place.with(&HUMAN);
    let me = ["--as", person.as_str()];
    let open = json!({"all": "allow"});
    let task = human.make("task add", &me, ready_task(open.clone()));
    let ask = json!({
        "kind": "decide", "to": person, "title": "架空の問い", "text": "どうするか",
        "person_only": true, "ai": open,
    });
    let claude = place.with(&CLAUDE);
    let question = claude.make("question ask", &["--as", &agent], ask.clone());
    let marked = claude.make("question ask", &["--as", &agent], ask);
    let source = format!("acz:thread/{OP}#turn=3");
    let proxied = [
        &task,
        "--as",
        &agent,
        "--decided-by",
        &person,
        "--source",
        &source,
    ];
    let retitle = [&proxied[..], &["--title", "架空の次の題"]].concat();
    claude.ok("task edit", &retitle, None);
    let record = records(&place).pop().unwrap();
    let backup = human.ok("backup create", &me, None);
    let backup = backup["data"]["backup"]["id"].as_str().unwrap().to_owned();
    let (out, copy) = (place.path("out.jsonl"), place.path("copies"));
    fs::create_dir(&copy).unwrap();

    let loosen = json!({"external": "public"}).to_string();
    let review = json!({"items": [{"record": record, "action": "confirm"}]}).to_string();
    let conclude = json!({"text": "架空の答え"}).to_string();
    let another = ready_task(json!({"all": "allow"})).to_string();
    let doc = json!({"title": "架空の覚え書き", "body": "架空の本文"}).to_string();
    // 操作、引数、入力、引数でプロバイダを挙げたときの決まりの番号（空なら通る）
    type Way<'a> = (&'a str, Vec<&'a str>, Option<&'a str>, &'a str);
    let ways: [Way; 15] = [
        ("export", vec!["--to", &out], None, "WMH-41"),
        ("backup create", vec!["--to", &copy], None, "WMH-41"),
        (
            "backup restore",
            vec!["--backup", &backup, "--dry-run"],
            None,
            "WMH-41",
        ),
        (
            "actor add",
            vec!["--kind", "person", "--name", "架空の人"],
            None,
            "",
        ),
        (
            "actor add",
            vec!["--kind", "person", "--name", "架空の人", "--admin"],
            None,
            "WMH-25",
        ),
        ("grant take-over", vec![&task], None, "WMH-25"),
        ("visibility", vec![&question], Some(&loosen), "WMH-26"),
        (
            "visibility",
            vec![&marked, "--dry-run"],
            Some(&loosen),
            "WMH-26",
        ),
        ("review", vec![], Some(&review), "WMH-25"),
        (
            "question answer",
            vec![&question, "--kind", "answer", "--text", "架空の答え"],
            None,
            "WMH-25",
        ),
        (
            "question conclude",
            vec![&marked, "--expect", "1"],
            Some(&conclude),
            "WMH-25",
        ),
        ("task add", vec![], Some(&another), ""),
        (
            "task edit",
            vec![&task, "--title", "架空の別の題"],
            None,
            "",
        ),
        ("doc add", vec![], Some(&doc), ""),
        ("backup create", vec![], None, ""),
    ];
    // 環境変数と、足す引数
    type Setting<'a> = (&'a [(&'a str, &'a str)], &'a [&'a str]);
    let settings: [Setting; 6] = [
        (&CLAUDE, &[]),
        (&CLAUDE, &["--for", "ai"]),
        (&CLAUDE, &["--for", "ai:claude"]),
        (&[("WMH_FOR", "ai")], &[]),
        (&[("WMH_FOR", "index")], &[]),
        (&[("WMH_FOR", "index")], &["--for", "ai"]),
    ];
    let shut = |op: &str, args: &[&str], input: Option<&str>| {
        for (env, more) in settings {
            let args = [args, more].concat();
            let error = place.with(env).refused(op, &args, input, "needs_person");
            assert_eq!(error["rule"], "WMH-40", "{op} {env:?} {more:?}");
            let message = error["message"].as_str().unwrap();
            let told = ["WMH_FOR", "自分の端末", "--decided-by"];
            assert!(told.iter().all(|own| message.contains(own)), "{message}");
        }
    };
    let own = place.with(&[]);
    let provider = ["--for", "ai:claude"];
    for (op, args, input, rule) in &ways {
        let args = [&args[..], &me].concat();
        shut(op, &args, *input);
        if !rule.is_empty() {
            let args = [&args[..], &provider].concat();
            let error = own.refused(op, &args, *input, "needs_person");
            assert_eq!(error["rule"], *rule, "{op}");
            assert!(error["message"].as_str().unwrap().contains("--for"));
        }
        // 端末で、相手を省いて行えば通る
        if args.contains(&"--dry-run") {
            own.ok(op, &args, *input);
            continue;
        }
        let id = ulid_after(op, rule, args.len());
        let args = [&args[..], &["--op", &id]].concat();
        let first = own.ok(op, &args, *input);
        // 同じ操作IDで送り直しても、済んだ操作を試しても、返事を渡さない
        shut(op, &args, *input);
        if !["export", "backup create"].contains(op) {
            shut(op, &[&args[..], &["--dry-run"]].concat(), *input);
        }
        // 引数の相手を替えた送り直しは、前と同じ操作ではない
        let other = [&args[..], &provider].concat();
        own.refused(op, &other, *input, "op_mismatch");
        // 本人の端末からなら、最初の返事を受け取れる
        assert_eq!(own.ok(op, &args, *input)["data"], first["data"], "{op}");
    }
    let redact = ["redact", "--match", "-", "--dry-run", "--json"];
    for (env, more) in settings {
        let args = [&redact[..], &me, more].concat();
        let own = place.with(env).reply("redact", &args, Some("架空"));
        assert_eq!(own["error"]["code"], "needs_person", "{more:?} {own}");
    }

    // エージェントが代理で記録するのと、人を名乗って読むのは、変わらず通る
    let title = [&proxied[..], &["--title", "架空のその次の題"]].concat();
    claude.ok("task edit", &title, None);
    claude.ok("inbox", &me, None);
    claude.ok("show", &[&[task.as_str()][..], &me].concat(), None);
}

/// WMH-40。最初の管理者は人なので、AIか自動処理に渡す環境からは作れない。何も作らない
#[test]
fn wmh_40_the_first_admin_is_not_made_in_an_ai_environment() {
    let place = Place::new();
    let input = json!({"admin_name": "架空の管理者"}).to_string();
    for env in ["ai:claude", "ai", "index"] {
        for more in [&[][..], &["--for", "ai"]] {
            let own = place.with(&[("WMH_FOR", env)]);
            let error = own.refused("init", more, Some(&input), "needs_person");
            assert_eq!(error["rule"], "WMH-40");
            let message = error["message"].as_str().unwrap();
            assert!(message.contains("WMH_FOR") && message.contains("自分の端末"));
        }
    }
    assert!(!place.db().exists());
    place.with(&HUMAN).ok("init", &[], Some(&input));
}

/// 試験の中で重ならない、操作ID
fn ulid_after(op: &str, rule: &str, count: usize) -> String {
    let sum: usize = op.bytes().chain(rule.bytes()).map(usize::from).sum();
    format!("01QAP8QZ00YYPN7BZNJT{:06}", sum * 10 + count)
}

/// WMH-25。代理の記録には、発端が要る。発端は、ファイルなら操作のたびに読む
#[test]
fn wmh_25_a_proxy_needs_a_source() {
    let (place, person, agent) = team();
    let args = [
        "--as",
        &agent,
        "--decided-by",
        &person,
        "--requester",
        &person,
        "--title",
        "題",
    ];
    let error = place
        .with(&CLAUDE)
        .refused("task add", &args, None, "invalid_input");
    assert_eq!(
        (&error["rule"], &error["missing"][0]["field"]),
        (&json!("WMH-25"), &json!("source"))
    );
    let own = place.with(&CLAUDE).set("WMH_SOURCE", "@turn.txt");
    own.refused("task add", &args, None, "unavailable");
    for turn in [3, 4] {
        let source = format!("acz:thread/{OP}#turn={turn}");
        fs::write(place.dir.join("turn.txt"), format!("{source}\n")).unwrap();
        let made = own.ok("task add", &args, None);
        let made = made["data"]["items"][0]["ref"].as_str().unwrap();
        let detail = &show(&place, &CLAUDE, &[made])[0]["detail"];
        assert_eq!(
            (
                &detail["source"],
                &detail["created_by"],
                &detail["requester"]
            ),
            (&json!(source), &json!(agent), &json!(person))
        );
    }
}

/// WMH-40。引き継いだ値と同じ値は渡せ、読む相手は `ai` にだけ狭められる
#[test]
fn wmh_40_inherited_values_cannot_be_replaced() {
    let (place, person, agent) = team();
    let own = place.with(&[("WMH_FOR", "ai:claude"), ("WMH_ACTOR", &agent)]);
    own.ok(
        "show",
        &[&agent, "--as", &agent, "--for", "ai:claude"],
        None,
    );
    own.ok("show", &[&agent, "--for", "ai"], None);
    for (name, value) in [
        ("--as", person.as_str()),
        ("--for", "ai:codex"),
        ("--for", "human"),
        ("--for", "index"),
    ] {
        for (op, args) in [
            ("show", vec![agent.as_str()]),
            ("actor list", vec![]),
            ("task add", vec!["--title", "題"]),
        ] {
            let error = own.refused(
                op,
                &[&args[..], &[name, value]].concat(),
                None,
                "not_permitted",
            );
            assert_eq!(error["rule"], "WMH-40");
        }
    }
}

// ---- 会話の値 ----

#[test]
fn wmh_33_agents_write_no_looser_than_the_conversation() {
    let (place, person, agent) = team();
    let own = place.with(&CLAUDE).set("WMH_AI", "@ai.jsonl");
    let file = place.dir.join("ai.jsonl");
    let args = ["--as", &agent, "--title", "題"];
    let open = json!({"ai": {"all": "allow"}}).to_string();
    let shut = json!({"ref": "kbp:entry/x", "ai": no_codex(), "later": 1}).to_string();
    // 1行目の改行がなくても、空の行があってもよい
    for (text, value) in [
        (open.clone(), json!({"all": "allow", "except": {}})),
        (format!("{open}\r\n\n{shut}\n{open}\n"), no_codex()),
    ] {
        fs::write(&file, text).unwrap();
        let made = own.ok("task add", &args, None);
        let made = made["data"]["items"][0]["ref"].as_str().unwrap();
        assert_eq!(
            show(&place, &HUMAN, &[made, "--as", &person])[0]["ai"],
            value
        );
    }
    for text in [
        "",
        "\n",
        "{}\n",
        &format!("{open}\nnot json\n"),
        &format!("{open}\n{{\"ai\": {{\"all\": \"allow\", \"all\": \"deny\"}}}}\n"),
    ] {
        fs::write(&file, text).unwrap();
        let error = own.refused("task add", &args, None, "unavailable");
        assert_eq!(error["rule"], "WMH-33", "{text:?}");
    }
    // `@` のない指定も、なかったことにはしない
    own.set("WMH_AI", "ai.jsonl")
        .refused("task add", &args, None, "unavailable");
}

/// WMH-34。改行で終わっていないファイルにも、行を分けて足す
#[test]
fn wmh_34_what_was_shown_is_added_to_the_file() {
    let (place, person, agent) = team();
    let human = place.with(&HUMAN);
    let task = human.make("task add", &["--as", &person], ready_task(no_codex()));
    let file = place.dir.join("ai.jsonl");
    let first = r#"{"ai":{"all":"allow","except":{}}}"#;
    let own = place.with(&CLAUDE).set("WMH_AI", "@ai.jsonl");
    fs::write(&file, first).unwrap();
    own.ok("show", &[&agent, &task, &task, "acz:thread/x"], None);
    let line = |own: &str, ai: Value| json!({"ref": own, "ai": ai}).to_string();
    let limited = line(&format!("{task}@1"), no_codex());
    let open = line(&agent, json!({"all": "allow", "except": {}}));
    let expected = [first, &open, &limited, &limited, ""].join("\n");
    assert_eq!(fs::read_to_string(&file).unwrap(), expected);

    // 人が読むときと、中身を返さないときは、書かない
    human
        .clone()
        .set("WMH_AI", "@ai.jsonl")
        .ok("show", &[&task, "--as", &person], None);
    own.ok("show", &[&task, "--for", "ai"], None);
    own.ok("task add", &["--as", &agent, "--title", "題"], None);
    assert_eq!(fs::read_to_string(&file).unwrap(), expected);

    // ファイルがなければ作らず、制限のないものだけを返す
    let none = own
        .set("WMH_AI", "@none.jsonl")
        .ok("show", &[&agent, &task], None);
    let status = |no: usize| none["data"]["items"][no]["status"].as_str().unwrap();
    assert_eq!((status(0), status(1)), ("ok", "unavailable"));
    assert_eq!(none["warnings"][0]["code"], "value_file_failed");
    assert!(!place.dir.join("none.jsonl").exists());
}

/// WMH-39。名前に制限のあるActorは、一覧では参照と値だけにする
#[test]
fn wmh_39_the_list_does_not_tighten_the_conversation() {
    let (place, person, agent) = team();
    let file = place.dir.join("ai.jsonl");
    let own = place.with(&CLAUDE).set("WMH_AI", "@ai.jsonl");
    let shut = json!({"ai": no_codex()}).to_string() + "\n";
    fs::write(&file, &shut).unwrap();
    let hidden = own.make(
        "actor add",
        &["--as", &agent],
        json!({"name": "預かった名前", "kind": "agent"}),
    );

    let first = json!({"ai": {"all": "allow"}}).to_string() + "\n";
    fs::write(&file, &first).unwrap();
    let list = own.ok("actor list", &[], None);
    assert_eq!(
        list["data"]["restricted"],
        json!([{"ref": hidden, "ai": no_codex()}])
    );
    assert!(!list.to_string().contains("預かった名前"));
    let added = fs::read_to_string(&file).unwrap();
    assert!(added.starts_with(&first) && !added.contains("deny"));
    // 会話が既に同じ制限なら、分けない
    fs::write(&file, &shut).unwrap();
    assert_eq!(
        own.ok("actor list", &[], None)["data"]["items"]
            .as_array()
            .unwrap()
            .len(),
        3
    );

    // WMH-17。送れない相手には、件数だけを示す
    let codex = place
        .with(&[("WMH_FOR", "ai:codex")])
        .ok("actor list", &[], None);
    assert_eq!(codex["more"]["withheld"], 1);
    assert!(!codex.to_string().contains(&hidden));

    // 上限は、分けたものも合わせて数え、続きは `next` から読める
    fs::write(&file, &first).unwrap();
    let mut seen = Vec::new();
    let mut after = Vec::new();
    loop {
        let args = [&["--limit".into(), "1".into()][..], &after].concat();
        let page = own.ok(
            "actor list",
            &args.iter().map(String::as_str).collect::<Vec<_>>(),
            None,
        );
        for own in ["items", "restricted"] {
            let own = page["data"][own].as_array().into_iter().flatten();
            seen.extend(own.map(|own| own["ref"].as_str().unwrap().to_owned()));
        }
        assert_eq!(page["more"]["limited"], 3 - seen.len());
        let Some(next) = page["more"]["next"].as_str() else {
            break;
        };
        after = vec!["--after".into(), next.into()];
    }
    assert_eq!(seen, [person, agent, hidden]);
}

// ---- 開く ----

/// WMH-17。送れない対象は参照だけを返し、結んだ相手が送れなければ、そのリンクだけを伏せる
#[test]
fn wmh_17_nothing_of_a_withheld_object_is_shown() {
    let place = Place::new();
    let mut world = World::new(&place);
    let person = format!("wmh:actor/{}", world.actors[0].0);
    let human = place.with(&HUMAN);
    let me = ["--as", person.as_str()];
    let make = |title: &str, more: Value| {
        let mut input = ready_task(json!({"all": "allow"}));
        input["title"] = title.into();
        input
            .as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        human.make("task add", &me, input)
    };
    let top = make("上の題", json!({}));
    let hidden = make("預かった題", json!({"parent": top, "ai": no_codex()}));
    let below = make(
        "下の題",
        json!({"parent": hidden, "inputs": [format!("{hidden}@1"), "git:abcdef0@abcdef0:docs/a.md"]}),
    );
    let id = below.split('/').nth(1).unwrap();
    // 下だけを、人が緩める
    let loosen = Visibility {
        targets: vec![(
            Obj {
                kind: Kind::Task,
                id: wmh_rules::ids::Ulid::parse(id).unwrap(),
            },
            None,
        )],
        ai: Some(Ai::new(Permission::Allow, Default::default())),
        external: None,
        linked: None,
        reason: None,
    };
    world.step(0, 90, Op::Visibility(loosen));

    let codex = [("WMH_FOR", "ai:codex")];
    let own = place
        .with(&codex)
        .ok("show", &[&top, &hidden, &below], None);
    let items = &own["data"]["items"];
    assert_eq!(items[1], json!({"ref": hidden, "status": "withheld"}));
    assert_eq!(own["more"]["withheld"], 1);
    assert_eq!(
        (&items[0]["detail"]["children"], &items[0]["hidden"]),
        (&json!([]), &Value::Null)
    );
    let detail = &items[2]["detail"];
    assert_eq!(detail["parent"], Value::Null);
    assert_eq!(
        detail["inputs"],
        json!([{"ref": "git:abcdef0@abcdef0:docs/a.md", "title": null, "changed": null, "state": null}])
    );
    assert_eq!(items[2]["hidden"], json!(["inputs", "parent"]));
    assert!(!own.to_string().contains("預かった題"));

    let all = show(&place, &HUMAN, &[&[top.as_str(), &below][..], &me].concat());
    assert_eq!(all[0]["detail"]["children"], json!([hidden]));
    assert_eq!(all[1]["detail"]["parent"], hidden);
    assert_eq!(
        all[1]["detail"]["inputs"][0],
        json!({"ref": format!("{hidden}@1"), "title": "預かった題", "changed": false, "state": "ready"})
    );
    assert_eq!(all[1]["detail"]["scope"], "目的のとおり");
    assert_eq!(all[1].get("hidden"), None);
}

#[test]
fn references_are_answered_one_by_one() {
    let (place, person, _) = team();
    let draft = place
        .with(&HUMAN)
        .make("task add", &["--as", &person], json!({"title": "題"}));
    let ready = place.with(&HUMAN).make(
        "task add",
        &["--as", &person],
        ready_task(json!({"all": "allow"})),
    );
    let unknown = format!("wmh:task/{OP}");
    let (drafted, future) = (format!("{draft}@1"), format!("{ready}@2"));
    let own = show(
        &place,
        &CLAUDE,
        &[
            &draft,
            &drafted,
            &ready,
            &future,
            &unknown,
            "kbp:entry/x",
            "wp:old",
        ],
    );
    let status: Vec<&str> = own
        .as_array()
        .unwrap()
        .iter()
        .map(|own| own["status"].as_str().unwrap())
        .collect();
    assert_eq!(
        status,
        [
            "ok",
            "not_found",
            "ok",
            "not_found",
            "not_found",
            "foreign",
            "foreign"
        ]
    );
    assert_eq!(
        (&own[0]["version"], &own[0]["detail"]["scope"]),
        (&Value::Null, &Value::Null)
    );
    assert_eq!(
        (&own[2]["version"], &own[2]["ref"]),
        (&json!(1), &json!(ready))
    );

    let own = place.with(&CLAUDE);
    for bad in ["秘", "wmh:task/秘", &format!("{person}@1")] {
        let error = own.refused("show", &[&ready, bad], None, "invalid_input");
        assert!(!error.to_string().contains('秘'));
    }
    own.refused("show", &vec![ready.as_str(); 51], None, "invalid_input");
    own.refused("show", &[], None, "invalid_input");
    // 中身を開かない `resolve` は、どの種類も受ける
    let own = own.ok("resolve", &[&ready, &format!("wmh:goal/{OP}")], None);
    let items = &own["data"]["items"];
    assert_eq!(
        (&items[0]["title"], &items[1]["status"]),
        (&json!("架空の題"), &json!("not_found"))
    );
    assert_eq!(items[0].get("detail"), None);
}

/// `show` は、合わせて4 MBで切る。返さなかったものの値は、会話の値のファイルに書かない
#[test]
fn show_stops_at_four_megabytes() {
    let (place, person, _) = team();
    let mut big = ready_task(json!({"all": "allow"}));
    big["purpose"] = "a".repeat(3 << 20).into();
    let task = place.with(&HUMAN).make("task add", &["--as", &person], big);
    fs::write(place.dir.join("ai.jsonl"), "{\"ai\":{\"all\":\"allow\"}}\n").unwrap();
    let own = place.with(&CLAUDE).set("WMH_AI", "@ai.jsonl");
    let own = own.ok("show", &[&task, &task, &task], None);
    assert_eq!(own["data"]["items"].as_array().unwrap().len(), 1);
    assert_eq!(own["more"]["limited"], 2);
    let file = fs::read_to_string(place.dir.join("ai.jsonl")).unwrap();
    assert_eq!(file.lines().count(), 2);
}

// ---- 人向けの表示 ----

/// 人向けの文は、空の項目を省く。題、本文、次に使う参照と番号は残し、省いたものの見方を示す
#[test]
fn people_see_what_they_need_and_where_the_rest_is() {
    let (place, person, agent) = team();
    let mut task = ready_task(no_codex());
    task["purpose"] = "一行目\n二行目\u{1b}[2J".into();
    let task = place
        .with(&HUMAN)
        .make("task add", &["--as", &person], task);
    let own = place.with(&[]);
    let read = |args: &[&str]| {
        let own = own.run(&[args, &["--for", "ai:claude"]].concat(), None);
        assert_eq!(own.code, 0, "{own}");
        // 端末を操作する文字は、そのまま出さない
        assert!(!own.stdout.contains('\u{1b}'));
        assert!(!own.stdout.contains("なし"), "{own}");
        own.stdout
    };
    let has = |text: &str, words: &[&str]| {
        for own in words {
            assert!(text.contains(own), "{own} がない:\n{text}");
        }
    };
    let id = format!("ref: {task}");
    let shown = read(&["show", &task, &agent]);
    has(
        &shown,
        &[
            "ready  架空の題",
            &id,
            "rev: 1",
            "一行目\n",
            "二行目\u{fffd}[2J",
            "text: 条件",
            "ai: all=allow,codex=deny",
            "active agent  実装担当",
            "--json",
            // 元にして書くときに要る知らせ
            "cite_source",
        ],
    );
    // 一覧は、1件が2行まで。続きの示し方もある
    let listed = read(&["actor", "list", "--limit", "1"]);
    has(&listed, &["active person", &person, "--json", "--after"]);
    assert_eq!(listed.lines().count(), 4, "{listed}");

    // 変更は、何がどうなったかを1件1行で示す
    let me = ["--as", person.as_str()];
    let edit = [&["actor", "edit", &agent, "--name", "次の名前"][..], &me].concat();
    let tried = read(&[&edit[..], &["--dry-run"]].concat());
    has(
        &tried,
        &["変える  ref: ", &agent, "rev: 2", "保存していない"],
    );
    let grant = ["grant", "give", &task, "--right", "plan", "--to", &agent];
    let new = json!({"title": "題", "ai": no_codex()}).to_string();
    fs::write(place.dir.join("new.json"), new).unwrap();
    // これから作るもののIDは、実際に作ると変わるので示さない
    for (args, kind) in [
        (
            &["task", "add", "--input", "new.json"][..],
            "作る  task  state: draft",
        ),
        (&grant, "grant: 作る"),
    ] {
        let args = [args, &me, &["--dry-run"]].concat();
        let tried = read(&args);
        has(&tried, &[kind, "IDは、保存するときに決まる"]);
        let json = [&args[..], &["--for", "ai:claude", "--json"]].concat();
        let json = own.run(&json, None).json();
        let made = &json["data"]["items"][0];
        let own = match made["made"] == true {
            true => made["ref"].as_str(),
            false => json["data"]["grant"].as_str(),
        };
        let id = own.unwrap().trim_start_matches("wmh:task/").len();
        assert!(id == 26, "{json}");
        let ids = tried.split(|c: char| !c.is_ascii_alphanumeric());
        let ids: Vec<&str> = ids.filter(|own| own.len() == 26).collect();
        assert!(ids.iter().all(|own| task.contains(own)), "{tried}");
    }
    let done = read(&edit);
    has(&done, &["変えた  ref: ", &agent, "state: active", "rev: 2"]);
    assert_eq!(done.lines().count(), 1, "{done}");
    let made = read(&[&["project", "add", "--title", "題"][..], &me].concat());
    has(&made, &["作った  ref: wmh:project/", "rev: 1"]);
    let goal = place
        .with(&HUMAN)
        .make("goal add", &me, json!({"title": "目標"}));
    let give = ["grant", "give", &goal, "--right", "plan", "--to", &agent];
    let given = read(&[&give[..], &me].concat());
    let grant = common::told(&given, "grant").unwrap();
    has(&read(&["grant", "list"]), &["plan  wmh:goal/", &grant]);

    let other = "01QAP8QZ00KS6GDKDDSRFWKH94";
    let refused = place
        .with(&CLAUDE)
        .run(&["task", "add", "--title", "題", "--op", other], None);
    assert_eq!(
        (refused.code, refused.stdout.as_str()),
        (2, ""),
        "{refused}"
    );
    for own in [
        other,
        "操作する人の指定がない",
        "invalid_input",
        "WMH_ACTOR",
    ] {
        assert!(refused.stderr.contains(own), "{own} がない\n{refused}");
    }
}

/// 人向けの表示は、読んでいる人が次に打てるものを示す。示したものは、そのまま打てる
#[test]
fn people_are_told_what_to_do_next() {
    let (place, person, agent) = team();
    let (boss, worker) = (["--as", person.as_str()], ["--as", agent.as_str()]);
    let human = place.with(&HUMAN);
    let claude = place.with(&CLAUDE);
    let read = |own: &Caller, args: &[&str], me: &[&str]| {
        let own = own.run(&[args, me].concat(), None);
        assert_eq!(own.code, 0, "{own}");
        own.stdout
    };
    // 示したもののうち、埋める所のないものを試す。操作の名前を返す
    let ways = |own: &Caller, text: &str, me: &[&str]| {
        let (_, all) = text.split_once("次に打てるもの:\n").unwrap_or_default();
        let all = all.lines().map_while(|own| own.strip_prefix("  wmh "));
        let all = all.map(|own| own.split("  ").next().unwrap());
        let all: Vec<&str> = all.collect();
        for line in all.iter().filter(|own| !own.contains(['<', '（'])) {
            let args: Vec<&str> = line.split(' ').collect();
            let report = ["--result", "failed", "--summary", "要点", "--body", "本文"];
            let more = if line.starts_with("run report") {
                &report[..]
            } else {
                &[]
            };
            read(own, &[&args[..], more, &["--dry-run"]].concat(), me);
        }
        let name = |own: &&str| own.split(' ').take(2).collect::<Vec<_>>().join(" ");
        all.iter().map(name).collect::<Vec<_>>()
    };
    let empty = read(&claude, &["next"], &worker);
    assert!(empty.contains("wmh list task --goal <目標>"), "{empty}");

    let criteria = json!([{"text": "条件"}]);
    let goal = json!({"title": "目標", "assignee": person, "criteria": criteria});
    let goal = human.make("goal add", &boss, goal);
    let brief = |on: &str| read(&human, &["brief", on], &boss);
    assert_eq!(ways(&human, &brief(&goal), &boss), ["goal start"]);
    human.ok("goal start", &[&[&goal[..]][..], &boss].concat(), None);
    assert_eq!(ways(&human, &brief(&goal), &boss), ["goal assess"]);

    let mut task = ready_task(json!({"all": "allow"}));
    (task["assignee"], task["goals"]) = (agent.as_str().into(), json!([goal]));
    let task = human.make("task add", &boss, task);
    let mine = |on: &str| ways(&claude, &read(&claude, &["brief", on], &worker), &worker);
    assert_eq!(mine(&task), ["task take", "question ask"]);
    // 担当でない人は、引き受けられない
    assert_eq!(ways(&human, &brief(&task), &boss), [""; 0]);

    let next = || read(&claude, &["next"], &worker);
    let took = read(&claude, &["task", "take", &task], &worker);
    assert!(took.contains(&format!("wmh run start {task}")), "{took}");
    assert_eq!(mine(&task), ["run start", "question ask"]);
    assert!(next().contains("can_start: はい"));
    let begun = read(&claude, &["run", "start", &task], &worker);
    assert!(begun.contains(&format!("wmh run report {task}")), "{begun}");
    assert_eq!(mine(&task), ["run report", "question ask"]);
    let own = next();
    assert!(
        own.contains("作業中。") && !own.contains("can_start"),
        "{own}"
    );

    // 問いを結ぶと、待っていることが分かる。待つ理由の足し方も、そのまま打てる
    let one = |title: &str| json!({"kind": "decide", "to": person, "title": title, "text": "文", "links": [task]});
    let ask = json!({"group_title": "組", "questions": [one("一"), one("二")]});
    fs::write(place.dir.join("ask.json"), ask.to_string()).unwrap();
    let asked = read(
        &claude,
        &["question", "ask", "--input", "ask.json"],
        &worker,
    );
    let waits = asked.lines().filter_map(|own| own.strip_prefix("  wmh "));
    let waits: Vec<Vec<&str>> = waits.map(|own| own.split(' ').collect()).collect();
    assert_eq!(waits.len(), 2);
    for own in &waits {
        assert!(read(&claude, own, &worker).contains("自動で外れる"));
    }
    // 待つ相手は、尋ねた問いの一つずつ
    let shown = claude.ok("show", &[&[&task[..]][..], &worker].concat(), None);
    let own = shown["data"]["items"][0]["detail"]["waits"]
        .as_array()
        .unwrap();
    let own: std::collections::BTreeSet<&str> =
        own.iter().map(|own| own["on"].as_str().unwrap()).collect();
    assert_eq!(own.len(), 2);
    assert!(next().contains("答えを待っている問い: wmh:question/"));
    // 送れない問いは、結んであることも示さない（WMH-17）
    let mut secret = one("秘密");
    secret["ai"] = no_codex();
    let secret = human.make("question ask", &boss, secret);
    let codex = read(&place.with(&[("WMH_FOR", "ai:codex")]), &["next"], &worker);
    assert!(
        next().contains(&secret) && !codex.contains(&secret),
        "{codex}"
    );
    // 組の問いは、まとめて開ける
    let inbox = read(&human, &["inbox"], &boss);
    let (_, show) = inbox.split_once("まとめて開く: wmh ").unwrap();
    let show: Vec<&str> = show.lines().next().unwrap().split(' ').collect();
    assert_eq!(show.len(), 3);
    let shown = read(&human, &show, &boss);
    assert!(shown.contains("open  一") && shown.contains("open  二"));

    let report = [
        "--result",
        "succeeded",
        "--summary",
        "要点",
        "--body",
        "本文",
    ];
    claude.ok(
        "run report",
        &[&[&task[..]][..], &report, &worker].concat(),
        None,
    );
    assert_eq!(mine(&task), [""; 0]);
    assert_eq!(
        ways(&human, &brief(&task), &boss),
        ["task accept", "task return"]
    );
    let shown = human.ok("show", &[&[&task[..]][..], &boss].concat(), None);
    let shown = &shown["data"]["items"][0];
    let (rev, report) = (
        shown["rev"].to_string(),
        text_of(&shown["detail"]["report_in_review"]),
    );
    let accept = [&task[..], "--expect", &rev, "--report", &report];
    human.ok("task accept", &[&accept[..], &boss].concat(), None);

    // 作業が終わっても、条件が残っていれば、評価を促す
    let own = read(&human, &["next"], &boss);
    assert!(own.contains("goal assess で評価するか"), "{own}");
    let goal_shown = human.ok("show", &[&[&goal[..]][..], &boss].concat(), None);
    let id = text_of(&goal_shown["data"]["items"][0]["detail"]["criteria"][0]["id"]);
    let assess = [&goal[..], "--criterion", &id, "--result", "met"];
    let evidence = json!({"evidence": [report]}).to_string();
    human.ok(
        "goal assess",
        &[&assess[..], &boss].concat(),
        Some(&evidence),
    );
    assert_eq!(ways(&human, &brief(&goal), &boss), ["goal achieve"]);
}

fn text_of(own: &Value) -> String {
    own.as_str().unwrap().to_owned()
}

/// 報告に、受入条件ごとの確かめを付ける。`show` では条件の並びの順になり、訂正には引き継がない（WMH-13）。書き方の
/// 誤りは、`--dry-run` でも同じに断り、中身の違う送り直しも断る（WMH-10）
#[test]
fn wmh_10_13_reports_tell_how_each_condition_was_checked() {
    let (place, person, agent) = team();
    let human = place.with(&HUMAN);
    let claude = place.with(&[("WMH_FOR", "ai:claude"), ("WMH_ACTOR", &agent)]);
    let me = ["--as", person.as_str()];
    let mut task = ready_task(json!({"all": "allow"}));
    task["assignee"] = agent.as_str().into();
    task["conditions"] = json!(["一つめ", "二つめ", "三つめ"]);
    let task = human.make("task add", &me, task);
    claude.ok("task take", &[&task], None);
    claude.ok("run start", &[&task], None);
    let shown = show(&place, &CLAUDE, &[&task])[0]["detail"]["conditions"].take();
    let ids: Vec<&str> = shown
        .as_array()
        .unwrap()
        .iter()
        .map(|own| own["id"].as_str().unwrap())
        .collect();
    let report = |checks: Value| {
        json!({"result": "succeeded", "summary": "要点", "body": "本文", "checks": checks})
            .to_string()
    };
    let one = |id: &str, result: &str| json!({"condition": id, "result": result});
    for (checks, field) in [
        (json!([one(OP, "met")]), true),
        (json!([one(ids[0], "met"), one(ids[0], "unmet")]), true),
        (json!([one(ids[0], "よい")]), false),
        (json!([{"condition": ids[0]}]), false),
        (
            json!([{"condition": ids[0], "result": "met", "ほか": 1}]),
            false,
        ),
        (json!("met"), false),
    ] {
        for dry in [&[][..], &["--dry-run"]] {
            let args = [&[&task[..]][..], dry].concat();
            let error = claude.refused(
                "run report",
                &args,
                Some(&report(checks.clone())),
                "invalid_input",
            );
            assert_eq!(error["missing"][0]["field"] == "checks", field, "{error}");
        }
    }
    // 書いた順によらず、条件の並びの順になる。「満たしていない」があっても報告できる
    let mut last = one(ids[2], "unmet");
    last["how"] = "手で試した\n動かなかった".into();
    let checks = json!([last, one(ids[0], "met")]);
    let args = [&task[..], "--op", OP];
    claude.ok("run report", &args, Some(&report(checks.clone())));
    let mut other = checks.clone();
    other[0]["how"] = "別の文".into();
    claude.refused("run report", &args, Some(&report(other)), "op_mismatch");
    claude.ok("run report", &args, Some(&report(checks)));
    let of = |on: &str| show(&place, &CLAUDE, &[on])[0].take();
    let first = text_of(&of(&task)["detail"]["report_in_review"]);
    let kept = json!([
        {"condition": ids[0], "text": "一つめ", "result": "met", "how": null},
        {"condition": ids[2], "text": "三つめ", "result": "unmet", "how": last["how"]},
    ]);
    assert_eq!(of(&first)["detail"]["checks"], kept);
    let told = claude.run(&["show", &first], None).stdout;
    for own in ["text: 一つめ", "text: 三つめ", "手で試した\n"] {
        assert!(told.contains(own), "{own}: {told}");
    }
    // 訂正は、自分の分だけを持つ
    let fix = [
        "--result",
        "succeeded",
        "--summary",
        "直した",
        "--body",
        "本文",
        "--corrects",
        &first,
    ];
    claude.ok("run report", &[&[&task[..]][..], &fix].concat(), None);
    let next = text_of(&of(&task)["detail"]["report_in_review"]);
    assert_eq!(of(&next)["detail"]["checks"], json!([]));
    assert_eq!(of(&first)["detail"]["checks"], kept);

    // 作業を送れない相手には、条件の文だけを伏せ、その1件に示す（WMH-17）
    let shut = ["--reason", "預かったもの", "--linked", "no"];
    let ai = json!({"ai": no_codex()}).to_string();
    human.ok(
        "visibility",
        &[&[&task[..]][..], &shut, &me].concat(),
        Some(&ai),
    );
    let loosen = json!({"ai": {"all": "allow"}}).to_string();
    let args = [
        &[&first[..]][..],
        &["--reason", "公開した", "--linked", "no"],
        &me,
    ]
    .concat();
    human.ok("visibility", &args, Some(&loosen));
    let codex = show(&place, &[("WMH_FOR", "ai:codex")], &[&first])[0].take();
    let mut wanted = kept;
    for own in wanted.as_array_mut().unwrap() {
        own["text"] = Value::Null;
        own["hidden"] = json!(["text"]);
    }
    assert_eq!(codex["detail"]["checks"], wanted, "{codex}");
}

/// 資料には、今の題を付ける。ほかの製品のものは `null`。作業を送れない報告は、`show` と同じに種類の名前にし、伏せた
/// ことを、その1件に示す（WMH-17）
#[test]
fn wmh_17_inputs_have_their_titles() {
    let (place, person, agent) = team();
    let human = place.with(&HUMAN);
    let me = ["--as", person.as_str()];
    let doc = json!({"title": "前の題", "body": "文", "state": "current"});
    let doc = human.make("doc add", &me, doc);
    // 送れない作業の、送れる報告
    let mut own = ready_task(no_codex());
    own["assignee"] = person.as_str().into();
    let secret = human.make("task add", &me, own);
    human.ok("task take", &[&[&secret[..]][..], &me].concat(), None);
    let report = ["--result", "failed", "--summary", "要点", "--body", "本文"];
    let made = human.ok(
        "run report",
        &[&[&secret[..]][..], &report, &me].concat(),
        None,
    );
    let made = made["data"]["items"].as_array().unwrap().iter();
    let mut made = made.filter_map(|own| own["ref"].as_str());
    let report = made.find(|own| own.starts_with("wmh:report")).unwrap();
    let args = [
        &[report][..],
        &["--reason", "公開した", "--linked", "no"],
        &me,
    ]
    .concat();
    human.ok("visibility", &args, Some(r#"{"ai": {"all": "allow"}}"#));
    let mut own = ready_task(json!({"all": "allow"}));
    let git = "git:abcdef0@abcdef1:docs/a.md";
    own["inputs"] = json!([format!("{doc}@1"), report, git]);
    let task = human.make("task add", &me, own);
    human.ok(
        "doc revise",
        &[&[&doc[..], "--title", "今の題", "--expect", "1"][..], &me].concat(),
        None,
    );

    let codex = place.with(&[("WMH_FOR", "ai:codex")]);
    let args = [&task[..], "--as", &agent];
    let brief = codex.ok("brief", &args, None)["data"].take();
    let shown = codex.ok("show", &args, None)["data"]["items"][0].take();
    let inputs = &brief["sections"]["inputs"]["items"];
    assert_eq!(inputs, &shown["detail"]["inputs"]);
    assert_eq!(inputs[0]["title"], "今の題");
    assert_eq!(
        (&inputs[1]["title"], &inputs[1]["hidden"]),
        (&json!("報告"), &json!(["title"]))
    );
    assert_eq!(
        (&inputs[2]["title"], &inputs[2]["state"]),
        (&Value::Null, &Value::Null)
    );
    assert!(inputs[2].get("hidden").is_none());
    // 全体の `hidden` には、混ぜない
    assert!(
        brief.get("hidden").is_none() && shown.get("hidden").is_none(),
        "{brief}"
    );
    let told = human.run(&["brief", &task, "--as", &person], None).stdout;
    assert!(told.contains("title: 今の題"), "{told}");
}

/// 確定した問いの答えを、`brief` で読める。範囲は、あるときだけ付く。未解決に戻せば、付かない
#[test]
fn briefs_tell_what_was_concluded() {
    let (place, person, agent) = team();
    let human = place.with(&HUMAN);
    let claude = place.with(&[("WMH_FOR", "ai:claude"), ("WMH_ACTOR", &agent)]);
    let me = ["--as", person.as_str()];
    let task = human.make("task add", &me, ready_task(json!({"all": "allow"})));
    let ask = |title: &str| {
        let own = json!({"kind": "decide", "to": person, "title": title, "text": "文", "links": [task],
            "options": [{"label": "上"}, {"label": "下"}]});
        claude.make("question ask", &[], own)
    };
    let end = |on: &str, answer: Value| {
        let args = [&[on, "--expect", "1"][..], &me].concat();
        human.ok("question conclude", &args, Some(&answer.to_string()));
    };
    let [one, two, three] = ["一", "二", "三"].map(ask);
    end(&one, json!({"choice": 2}));
    end(&two, json!({"text": "そのつど決める", "scope": "一覧だけ"}));
    end(&three, json!({"choice": 1, "text": "上"}));
    let args = [&[&three[..], "--reason", "決め直す"][..], &me].concat();
    human.ok("question reopen", &args, None);
    let brief = claude.ok("brief", &[&task], None)["data"]["sections"].take();
    let related = &brief["related"];
    let part = |name: &str| {
        let own = related["items"].as_array().unwrap().iter();
        let mut own = own.filter(|own| own["title"] == name);
        own.next().cloned().unwrap_or_default()
    };
    let own = part("一");
    let choice = json!({"no": 2, "label": "下"});
    assert_eq!((&own["choice"], &own["answer"]), (&choice, &Value::Null));
    assert!(own.get("scope").is_none() && own.get("hidden").is_none());
    let own = part("二");
    assert_eq!(
        (&own["choice"], &own["answer"], &own["scope"]),
        (&Value::Null, &json!("そのつど決める"), &json!("一覧だけ"))
    );
    assert_eq!(part("三"), Value::Null);
    assert_eq!(related["bytes"], related["items"].to_string().len());
    let told = claude.run(&["brief", &task], None).stdout;
    for own in ["choice: 2  下", "answer: そのつど決める", "scope: 一覧だけ"] {
        assert!(told.contains(own), "{own}: {told}");
    }
}

/// 二つを一度にする操作を断ったら、どちらも残らず、そのことを示す（WMH-12）
#[test]
fn wmh_12_refused_changes_say_that_nothing_is_saved() {
    let (place, person, agent) = team();
    let own = place.with(&[("WMH_FOR", "ai:claude"), ("WMH_ACTOR", &agent)]);
    let told = |args: &[&str]| {
        let own = own.run(args, None);
        assert_ne!(own.code, 0, "{own}");
        own.stderr
    };
    let kept = "何も保存していない";
    let add = [
        "task",
        "add",
        "--title",
        "題",
        "--purpose",
        "目的",
        "--ready",
    ];
    assert!(told(&add).contains(kept));
    let ask = json!({"questions": [
        {"kind": "decide", "to": person, "title": "一", "text": "一"},
        {"kind": "decide", "title": "二", "text": "二"},
    ], "group_title": "組"});
    fs::write(place.dir.join("ask.json"), ask.to_string()).unwrap();
    assert!(told(&["question", "ask", "--input", "ask.json"]).contains(kept));
    for kind in ["task", "question"] {
        let all = own.ok("list", &[kind], None);
        assert_eq!(all["data"]["items"], json!([]), "{kind}");
    }
    // 読む操作では、言うまでもない
    let missing = "wmh:task/01QAP8QZ00YYPN7BZNJT28ZW04";
    assert!(!told(&["brief", missing]).contains(kept));
}

/// 断った後にできない操作は、次にできることに挙げない。足りないものは、渡し方まで示す
#[test]
fn refusals_tell_only_what_can_be_done_next() {
    let (place, person, agent) = team();
    let human = place.with(&HUMAN);
    let worker = place.with(&[("WMH_FOR", "ai:claude"), ("WMH_ACTOR", &agent)]);
    let me = ["--as", person.as_str()];
    let open = || json!({"all": "allow"});
    let check = |own: Value, next: Value, words: &[&str]| {
        assert_eq!(own["next"], next, "{own}");
        for word in words {
            assert!(own.to_string().contains(word), "{word}: {own}");
        }
    };
    let no = |by: &Caller, op: &str, args: &[&str], input: Value, code: &str| {
        by.refused(op, args, Some(&input.to_string()), code)
    };

    // まだ起票していないので、直す相手がない
    let lacking = json!({"title": "題", "purpose": "目的", "ready": true});
    let own = no(&worker, "task add", &[], lacking, "blocked");
    let words = [
        "requester",
        "--requester",
        "自分のID",
        "conditions",
        "--input",
    ];
    check(own, json!([]), &words);
    // 起票してあれば、直せる
    let draft = human.make("task add", &me, json!({"title": "題"}));
    let own = human.refused(
        "task ready",
        &[&[&draft[..]][..], &me].concat(),
        None,
        "blocked",
    );
    check(
        own,
        json!(["task edit"]),
        &["task edit の --purpose", "task edit の --input"],
    );
    let goal = human.make("goal add", &me, json!({"title": "目標"}));
    let own = human.refused(
        "goal start",
        &[&[&goal[..]][..], &me].concat(),
        None,
        "blocked",
    );
    check(
        own,
        json!(["goal edit"]),
        &["goal edit の --assignee", "達成条件", "--input"],
    );

    // 渡し方の見本は、参照を入れれば、そのまま通る
    let to = "acz:thread/01QAP30VM0NM418HTA2QJPQM4A#turn=1";
    let own = json!({"title": "題", "body": "文", "derived_from": [to]});
    let own = no(&worker, "doc add", &[], own, "invalid_input");
    let hint = own["missing"][0]["message"].as_str().unwrap();
    let shape = hint.split_once("形は ").unwrap().1.replace("<参照>", to);
    let shape: Value = serde_json::from_str(&shape).unwrap();
    worker.make(
        "doc add",
        &[],
        json!({"title": "題", "body": "文", "derived_from": [shape]}),
    );
    // 値の分かる所も示す
    let own = human.refused(
        "goal achieve",
        &[&[&goal[..]][..], &me].concat(),
        None,
        "invalid_input",
    );
    check(own, json!([]), &["--expect <rev>", "show <対象>"]);

    // 真偽の項目は、打つ形で示す
    let mut own = ready_task(open());
    own["assignee"] = person.as_str().into();
    let task = human.make("task add", &me, own);
    let args = [
        &[&task[..], "--kind", "external", "--text", "都合"][..],
        &me,
    ]
    .concat();
    let own = human.refused("task wait", &args, None, "invalid_input");
    check(own, json!([]), &["--blocks yes か --blocks no"]);
    let own = json!({"kind": "external", "text": "都合", "blocks": "はい"});
    let own = no(
        &human,
        "task wait",
        &[&[&task[..]][..], &me].concat(),
        own,
        "invalid_input",
    );
    check(
        own,
        json!([]),
        &["--blocks yes か --blocks no", "true か false"],
    );

    // 尋ねる前の問いは、取り下げられない
    let ask = |more: Value| {
        let mut own = json!({"kind": "decide", "title": "問い", "text": "文", "to": person,
            "options": [{"label": "甲"}, {"label": "乙"}]});
        own.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        own
    };
    let own = ask(json!({"conclusion": {"choice": 1}}));
    let own = no(&worker, "question ask", &[], own, "not_permitted");
    check(own, json!([]), &["conclusion を外して"]);
    let doc = human.make(
        "doc add",
        &me,
        json!({"title": "文書", "body": "一", "state": "current"}),
    );
    let revise = [&[&doc[..], "--body", "二", "--expect", "1"][..], &me].concat();
    human.ok("doc revise", &revise, None);
    let own = ask(json!({"conclusion": {"choice": 1}, "targets": [format!("{doc}@1")]}));
    let own = no(&human, "question ask", &me, own, "conflict");
    check(own, json!(["show"]), &["今の版"]);
    // 決まった問いも、取り下げられない
    let question = worker.make("question ask", &[], ask(json!({})));
    let own = [&question[..], "--choice", "1", "--expect", "1"];
    human.ok("question conclude", &[&own[..], &me].concat(), None);
    let own = [&question[..], "--reason", "違った"];
    let own = worker.refused("question reopen", &own, None, "not_permitted");
    check(own, json!(["question ask"]), &["新しく尋ねて"]);

    // 代わりに依頼した作業が動いている。確かめる操作では、実行を一緒に終わらせられない
    let mut own = ready_task(open());
    own["assignee"] = agent.as_str().into();
    own["requester"] = person.as_str().into();
    let proxy = ["--decided-by", person.as_str(), "--source", "memo:会話"];
    let task = worker.make("task add", &proxy, own);
    worker.ok("task take", &[&task], None);
    worker.ok("run start", &[&task], None);
    let inbox = human.ok("inbox", &me, None);
    let mut all = inbox["data"]["items"].as_array().unwrap().iter();
    let mine = all.find(|own| own["kind"] == "proxy_review").unwrap();
    let own = json!({"items": [{"record": mine["record"], "action": "cancel", "reason": "違う"}]});
    let own = no(&human, "review", &me, own, "blocked");
    check(own, json!(["run settle"]), &["先に終わらせて"]);

    // 結果の違う訂正。直し方は、報告の状態で違う
    let report = |result: &str, more: &[&str]| {
        let own = [
            &task[..],
            "--result",
            result,
            "--summary",
            "要点",
            "--body",
            "本文",
        ];
        [&own[..], more]
            .concat()
            .into_iter()
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };
    let send = |result: &str| {
        let own = report(result, &[]);
        let own: Vec<&str> = own.iter().map(String::as_str).collect();
        let own = worker.ok("run report", &own, None);
        let mut all = own["data"]["items"].as_array().unwrap().iter();
        let own = all.find_map(|own| own["ref"].as_str().filter(|own| own.contains("report")));
        own.unwrap().to_owned()
    };
    let correct = |result: &str, old: &str, next: &str| {
        let own = report(result, &["--corrects", old]);
        let own: Vec<&str> = own.iter().map(String::as_str).collect();
        let own = worker.refused("run report", &own, None, "blocked");
        check(own, json!([next]), &["訂正では変えられない"]);
    };
    let failed = send("failed");
    correct("succeeded", &failed, "run report");
    let sent = send("succeeded");
    correct("failed", &sent, "task return");
    let rev = human.ok("show", &[&[&task[..]][..], &me].concat(), None);
    let rev = rev["data"]["items"][0]["rev"].to_string();
    let accept = [&task[..], "--report", &sent, "--expect", &rev];
    human.ok("task accept", &[&accept[..], &me].concat(), None);
    correct("failed", &sent, "task correct");
}

// ---- 作業を進める ----

/// 3章「親と子」。中止で変わるものを `--dry-run` で見てから、残すものを選ぶ
#[test]
fn cancelling_shows_the_tasks_below_before_choosing() {
    let place = Place::new();
    let world = World::new(&place);
    let me = format!("wmh:actor/{}", world.actors[0].0);
    let me = ["--as", me.as_str()];
    let human = place.with(&HUMAN);
    let make = |parent: Option<&String>, ai: Value| {
        let mut own = ready_task(ai);
        if let Some(parent) = parent {
            own["parent"] = parent.as_str().into();
        }
        human.make("task add", &me, own)
    };
    let open = json!({"all": "allow"});
    let top = make(None, open.clone());
    let [one, two] = [(); 2].map(|()| make(Some(&top), open.clone()));
    let below = make(Some(&one), open);
    let hidden = make(Some(&top), no_codex());
    let states = |own: &Value| {
        let items = own["data"]["items"].as_array().unwrap().iter();
        let text = |own: &Value| own.as_str().unwrap().split('@').next().unwrap().to_owned();
        let items = items.map(|own| (text(&own["ref"]), text(&own["state"])));
        items.collect::<std::collections::BTreeMap<_, _>>()
    };
    let expect = |all: &[(&String, &str)]| {
        let all = all
            .iter()
            .map(|(own, state)| ((*own).clone(), (*state).to_owned()));
        all.collect::<std::collections::BTreeMap<_, _>>()
    };
    let args = [&[top.as_str(), "--reason", "やめる"][..], &me].concat();
    let look = [&args[..], &["--dry-run"]].concat();
    let all = [&top, &one, &two, &below, &hidden].map(|own| (own, "cancelled"));
    assert_eq!(states(&human.ok("task cancel", &look, None)), expect(&all));
    // WMH-17。送れないものが一緒に中止されることは、示さない
    let codex = [&look[..], &["--for", "ai:codex"]].concat();
    let shown = place.with(&[]).ok("task cancel", &codex, None);
    assert_eq!(states(&shown), expect(&all[..4]));
    assert_eq!(
        shown["more"],
        json!({"limited": 0, "withheld": 0, "next": null})
    );

    let keep = json!({"keep": [one]}).to_string();
    let chosen = expect(&[
        (&top, "cancelled"),
        (&two, "cancelled"),
        (&below, "cancelled"),
        (&hidden, "cancelled"),
        (&one, "ready"),
    ]);
    assert_eq!(states(&human.ok("task cancel", &look, Some(&keep))), chosen);
    let unrelated = json!({"keep": [make(None, json!({"all": "allow"}))]}).to_string();
    human.refused("task cancel", &look, Some(&unrelated), "invalid_input");
    assert_eq!(show(&place, &[], &[&top])[0]["state"], "ready");

    assert_eq!(states(&human.ok("task cancel", &args, Some(&keep))), chosen);
    let kept = &show(&place, &[], &[&one])[0];
    assert_eq!(
        (&kept["state"], &kept["detail"]["parent"]),
        (&json!("ready"), &Value::Null)
    );
}

/// 題だけの下書きから、依頼、引き受け、手放し、中止、再開まで
#[test]
fn a_task_goes_from_draft_to_reopened() {
    let (place, person, agent) = team();
    let (human, claude) = (place.with(&HUMAN), place.with(&CLAUDE));
    let (me, them) = (["--as", person.as_str()], ["--as", agent.as_str()]);
    let task = human.make("task add", &me, json!({"title": "題"}));
    let check = |field: &str| claude.ok("task check", &[&task], None)["data"][field].take();
    let missing: Vec<Value> = check("missing")
        .as_array()
        .unwrap()
        .iter()
        .map(|own| own["field"].clone())
        .collect();
    assert_eq!(
        (missing, check("can_ready")),
        (vec![json!("purpose"), json!("conditions")], json!(false))
    );
    let on = |more: &[&'static str]| -> Vec<String> {
        std::iter::once(task.clone())
            .chain(more.iter().map(|own| own.to_string()))
            .collect()
    };
    let run = |caller: &common::Caller,
               op: &str,
               who: &[&str],
               more: &[&'static str],
               input: Option<Value>| {
        let args = on(more);
        let args: Vec<&str> = args
            .iter()
            .map(String::as_str)
            .chain(who.iter().copied())
            .collect();
        caller.ok(op, &args, input.map(|own| own.to_string()).as_deref())["data"]["items"][0].take()
    };
    let into = json!({"conditions": ["条件"], "summary": "要点", "integrate_into": "main", "assignee": agent});
    run(&human, "task edit", &me, &["--purpose", "目的"], Some(into));
    assert_eq!(check("can_ready"), true);
    assert_eq!(
        run(&human, "task ready", &me, &["--expect", "2"], None)["version"],
        1
    );
    assert_eq!(
        run(&claude, "task take", &them, &[], None)["state"],
        "in_progress"
    );
    // `null` は、担当と取り込み先を外す。空の文章は、要点を消す
    let clear = json!({"assignee": null, "integrate_into": null, "summary": ""});
    let own = run(&human, "task edit", &me, &[], Some(clear));
    assert_eq!(
        (&own["state"], &own["version"]),
        (&json!("ready"), &json!(2))
    );
    let shown = &show(&place, &[], &[&task])[0];
    assert_eq!(
        (
            &shown["summary"],
            &shown["detail"]["assignee"],
            &shown["detail"]["integrate_into"]
        ),
        (&Value::Null, &Value::Null, &Value::Null)
    );
    assert_eq!(
        run(&human, "task cancel", &me, &["--reason", "やめる"], None)["state"],
        "cancelled"
    );
    let own = run(&human, "task reopen", &me, &["--reason", "戻す"], None);
    assert_eq!(
        (&own["state"], &own["version"]),
        (&json!("draft"), &json!(2))
    );

    let base = [task.as_str(), "--as", &person];
    for (op, input) in [
        ("task cancel", json!({})),
        ("task edit", json!({"parent": null})),
        ("task edit", json!({"ai": {"all": "allow"}})),
        ("task edit", json!({"title": null})),
        ("task ready", json!({"title": "題"})),
        ("task wait", json!({"kind": "external"})),
        ("task wait", json!({"blocks": true})),
        ("task wait", json!({"clear": OP, "blocks": true})),
        ("task depend", json!({"kind": "done"})),
        ("task depend", json!({"on": task})),
    ] {
        human.refused(op, &base, Some(&input.to_string()), "invalid_input");
    }
    // 読むだけの確かめは、今の版だけを受ける
    claude.ok("task check", &[&format!("{task}@2")], None);
    claude.refused("task check", &[&format!("{task}@1")], None, "invalid_input");
}

/// Projectの登録、直し、一覧。一覧には、いつも `restricted` を付ける
#[test]
fn projects_are_added_edited_and_listed() {
    let (place, person, _) = team();
    let human = place.with(&HUMAN);
    let me = ["--as", person.as_str()];
    let add = |input: Value| human.make("project add", &me, input);
    let top = add(json!({"title": "上", "summary": "要点"}));
    let below = add(json!({"title": "下", "parent": top}));
    let hidden = add(json!({"title": "預かった名前", "ai": no_codex(), "external": "limited"}));
    let edit = |input: Value| {
        let args = [below.as_str(), "--as", &person];
        human.ok("project edit", &args, Some(&input.to_string()))
    };
    let own = edit(json!({"title": "独立", "parent": null, "state": "retired"}));
    assert_eq!(own["data"]["items"][0]["state"], "retired");
    let own = &show(&place, &[], &[&below])[0];
    assert_eq!(
        (&own["title"], &own["detail"]["parent"]),
        (&json!("独立"), &Value::Null)
    );

    let list = |env: &[(&str, &str)], args: &[&str]| place.with(env).ok("project list", args, None);
    let refs = |own: &Value| -> Vec<String> {
        own.as_array()
            .unwrap()
            .iter()
            .map(|own| own["ref"].as_str().unwrap().into())
            .collect()
    };
    let all = [top, below, hidden.clone()];
    // ファイルの指定がなければ、分けずに、元として挙げるよう知らせる（WMH-34）
    let own = list(&CLAUDE, &[]);
    assert_eq!(
        (refs(&own["data"]["items"]), &own["data"]["restricted"]),
        (all.to_vec(), &json!([]))
    );
    assert_eq!(own["warnings"][0]["code"], "cite_source");
    let codex = list(&[("WMH_FOR", "ai:codex")], &[]);
    assert_eq!(
        (refs(&codex["data"]["items"]), &codex["more"]["withheld"]),
        (all[..2].to_vec(), &json!(1))
    );

    // WMH-39。`--show-restricted` のときだけ、題を返し、書き足す
    let file = place.dir.join("ai.jsonl");
    fs::write(&file, "{\"ai\":{\"all\":\"allow\"}}\n").unwrap();
    let env = [("WMH_FOR", "ai:claude"), ("WMH_AI", "@ai.jsonl")];
    let own = list(&env, &[]);
    assert_eq!(
        own["data"]["restricted"],
        json!([{"ref": hidden, "ai": no_codex()}])
    );
    assert!(!own.to_string().contains("預かった名前"));
    assert!(!fs::read_to_string(&file).unwrap().contains("deny"));
    let own = list(&env, &["--show-restricted"]);
    assert_eq!(
        (refs(&own["data"]["items"]), &own["data"]["restricted"]),
        (all.to_vec(), &json!([]))
    );
    assert!(fs::read_to_string(&file).unwrap().contains("deny"));
}

/// 変える対象に付けた版は、今の版なら通し、違えば読み直しを求める。返事の `ref` を、そのまま渡せる
#[test]
fn a_target_may_name_the_current_version() {
    let (place, person, agent) = team();
    let human = place.with(&HUMAN);
    let me = ["--as", person.as_str()];
    let made = human.ok(
        "task add",
        &me,
        Some(&ready_task(json!({"all": "allow"})).to_string()),
    );
    let one = made["data"]["items"][0]["ref"].as_str().unwrap().to_owned();
    let task = one.split('@').next().unwrap();
    let edit = |own: &str, more: &[&str]| {
        [&[own][..], &me, more]
            .concat()
            .iter()
            .map(|own| own.to_string())
            .collect::<Vec<_>>()
    };
    let call = |args: Vec<String>, code: Option<&str>| {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        match code {
            None => human.ok("task edit", &args, None),
            Some(code) => human.refused("task edit", &args, None, code),
        }
    };
    let args = edit(&one, &["--purpose", "次の目的", "--op", OP]);
    let first = call(args.clone(), None);
    let two = first["data"]["items"][0]["ref"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(two, format!("{task}@2"));
    // WMH-10。版が進んだ後の再送にも、最初の返事を返す。参照の書き方が違えば、別の内容
    assert_eq!(call(args, None), first);
    call(
        edit(&two, &["--purpose", "次の目的", "--op", OP]),
        Some("op_mismatch"),
    );
    // WMH-11
    for more in [
        &["--title", "題"][..],
        &["--title", "題", "--dry-run"],
        &["--title", "題", "--expect", "2"],
    ] {
        let error = call(edit(&one, more), Some("conflict"));
        assert_eq!(
            (&error["rule"], &error["refs"], &error["next"]),
            (&json!("WMH-11"), &json!([two]), &json!(["show"]))
        );
    }
    call(
        edit(&format!("{task}@9"), &["--title", "題"]),
        Some("conflict"),
    );
    call(
        edit(&two, &["--title", "題", "--expect", "1"]),
        Some("conflict"),
    );
    call(edit(&two, &["--title", "題", "--expect", "2"]), None);

    // 権利がないことと、送れないことは、版の違いより先に示す（WMH-17）
    let own = [one.as_str(), "--as", &agent, "--title", "題"];
    place
        .with(&CLAUDE)
        .refused("task edit", &own, None, "not_permitted");
    let shut = human.make("task add", &me, ready_task(no_codex()));
    let own = [&format!("{shut}@7"), "--as", &agent, "--title", "題"];
    let error = place
        .with(&[("WMH_FOR", "ai:codex")])
        .refused("task edit", &own, None, "withheld");
    assert_eq!(error["refs"], json!([shut]));
    human.refused(
        "actor edit",
        &[&format!("{agent}@1"), "--as", &person],
        None,
        "invalid_input",
    );
    human.refused(
        "task edit",
        &[&format!("{task}#line=1"), "--as", &person],
        None,
        "invalid_input",
    );
}

/// 起票から報告までと、不明にした実行の報告
#[test]
fn a_run_is_started_reported_and_settled() {
    let (place, person, agent) = team();
    let (human, claude) = (place.with(&HUMAN), place.with(&CLAUDE));
    let them = ["--as", agent.as_str()];
    let mut input = ready_task(json!({"all": "allow"}));
    input["requester"] = person.as_str().into();
    input["start"] = true.into();
    // 人の依頼を、エージェントが自分の判断で依頼済みにはできない。人の判断として記録する
    let source = format!("acz:thread/{OP}#turn=1");
    let proxied = ["--as", &agent, "--decided-by", &person, "--source", &source];
    claude.refused("task add", &them, Some(&input.to_string()), "not_permitted");
    let made = claude.ok("task add", &proxied, Some(&input.to_string()));
    let (task, run) = (&made["data"]["items"][0], &made["data"]["items"][1]);
    assert_eq!(
        (&task["state"], &run["state"]),
        (&json!("in_progress"), &json!("running"))
    );
    let (task, run) = (task["ref"].as_str().unwrap(), run["ref"].as_str().unwrap());

    let base = [run, "--as", &agent];
    for (input, code) in [
        (
            json!({"result": "unknown", "summary": "要点", "body": "本文"}),
            "invalid_input",
        ),
        (json!({"summary": "要点", "body": "本文"}), "invalid_input"),
        (json!({"result": "failed", "body": "本文"}), "invalid_input"),
        (
            json!({"result": "failed", "summary": "要点"}),
            "invalid_input",
        ),
        (
            json!({"result": "failed", "summary": "要点", "body": "本文", "corrects": format!("wmh:report/{OP}")}),
            "not_found",
        ),
        (
            json!({"result": "failed", "summary": "要点", "body": "本文", "executor": person}),
            "invalid_input",
        ),
        (
            json!({"result": "failed", "summary": "要点", "body": "本文", "artifacts": [{"ref": format!("wmh:artifact/{OP}")}]}),
            "invalid_input",
        ),
        (
            json!({"result": "failed", "summary": "要点", "body": "本文", "artifacts": [{"ref": format!("wmh:artifact/{OP}@1")}]}),
            "not_found",
        ),
        (
            json!({"result": "failed", "summary": "要点", "body": "本文", "artifacts": [{"artifact": format!("wmh:artifact/{OP}"), "place": "x"}]}),
            "not_found",
        ),
    ] {
        claude.refused("run report", &base, Some(&input.to_string()), code);
    }
    claude.refused(
        "run report",
        &[&person, "--as", &agent],
        None,
        "invalid_input",
    );
    claude.refused(
        "run settle",
        &[run, "--as", &agent, "--reason", "理由"],
        None,
        "invalid_input",
    );
    claude.refused(
        "run settle",
        &[run, "--as", &agent, "--to", "unknown"],
        None,
        "invalid_input",
    );

    // 人が不明にした後で、報告が届く
    let lost = human.ok(
        "run settle",
        &[
            run,
            "--as",
            &person,
            "--to",
            "unknown",
            "--reason",
            "止まった",
        ],
        None,
    );
    assert_eq!(lost["data"]["items"][0]["state"], "unknown");
    let args = [
        "--result",
        "succeeded",
        "--summary",
        "要点",
        "--body",
        "本文",
    ];
    let done = claude.ok(
        "run report",
        &[&[task, "--as", &agent][..], &args].concat(),
        None,
    );
    // Taskを渡すと、不明の実行ではなく、新しい実行を始めて報告する
    let items = done["data"]["items"].as_array().unwrap();
    let states: Vec<&str> = items
        .iter()
        .map(|own| own["state"].as_str().unwrap())
        .collect();
    assert_eq!(states, ["succeeded", "pending", "in_review"]);
    assert_ne!(items[0]["ref"], run);
    let late = claude.ok("run report", &[&base[..], &args].concat(), None);
    assert_eq!(late["data"]["items"][1]["state"], "recorded");

    let shown = show(
        &place,
        &CLAUDE,
        &[task, run, items[1]["ref"].as_str().unwrap()],
    );
    assert_eq!(shown[0]["detail"]["runs"], json!([run, items[0]["ref"]]));
    assert_eq!(shown[0]["detail"]["report_in_review"], items[1]["ref"]);
    assert_eq!(shown[1]["title"], "架空の題（1回目）");
    assert_eq!(
        shown[1]["detail"]["report"],
        late["data"]["items"][1]["ref"]
    );
    assert_eq!(shown[2]["title"], "架空の題（2回目）");
}

/// 依存と待つ理由を、解けたかと一緒に見せる。送れない相手のことは、あることだけを伏せた印で示す（WMH-17）
#[test]
fn waits_and_dependencies_are_shown() {
    let (place, person, _) = team();
    let human = place.with(&HUMAN);
    let me = ["--as", person.as_str()];
    let open = || ready_task(json!({"all": "allow"}));
    let [own, first] = [(); 2].map(|()| human.make("task add", &me, open()));
    let hidden = human.make("task add", &me, ready_task(no_codex()));
    for on in [&first, &hidden] {
        human.ok(
            "task depend",
            &[&own, "--as", &person, "--on", on, "--kind", "done"],
            None,
        );
    }
    human.ok(
        "task wait",
        &[
            &own,
            "--as",
            &person,
            "--kind",
            "external",
            "--text",
            "架空の都合",
            "--blocks",
            "no",
        ],
        None,
    );
    human.ok(
        "task cancel",
        &[&hidden, "--as", &person, "--reason", "やめる"],
        None,
    );

    let shown = show(&place, &HUMAN, &[&own, "--as", &person]);
    let detail = &shown[0]["detail"];
    let depends = |on: &str| json!({"on": on, "kind": "done", "met": false});
    assert_eq!(
        detail["depends_on"],
        json!([depends(&first), depends(&hidden)])
    );
    assert_eq!(
        detail["needs_review"],
        json!([{"code": "dependency_cancelled", "ref": hidden}])
    );
    let wait = &detail["waits"][0];
    assert_eq!(
        (&wait["kind"], &wait["on"], &wait["text"]),
        (&json!("external"), &Value::Null, &json!("架空の都合"))
    );
    assert_eq!(
        (&wait["blocks"], &wait["cleared"]),
        (&json!(false), &json!(false))
    );

    let codex = show(&place, &[("WMH_FOR", "ai:codex")], &[&own]);
    let detail = &codex[0]["detail"];
    assert_eq!(detail["depends_on"], json!([depends(&first)]));
    // 送れない相手が中止されたことは、伏せた印も付けない
    assert_eq!(
        (&detail["needs_review"], &codex[0]["hidden"]),
        (&json!([]), &json!(["depends_on"]))
    );
}

/// WMH-17。Taskを送れない相手に報告だけを緩めても、Taskの題と、誰の依頼かは出さない。逆に、報告だけを
/// 送れなければ、Taskからのリンクを伏せる
#[test]
fn wmh_17_a_report_does_not_give_away_its_task() {
    let place = Place::new();
    let mut world = World::new(&place);
    let person = format!("wmh:actor/{}", world.actors[0].0);
    let human = place.with(&HUMAN);
    let me = ["--as", person.as_str()];
    let result = [
        "--result",
        "succeeded",
        "--summary",
        "要点",
        "--body",
        "本文",
    ];
    let report = |title: &str, task_ai: Value, report_ai: Value| {
        let mut input = ready_task(task_ai);
        (input["title"], input["start"]) = (title.into(), true.into());
        let task = human.make("task add", &me, input);
        let args = [&[task.as_str()][..], &me, &result].concat();
        let done = human.ok(
            "run report",
            &args,
            Some(&json!({"ai": report_ai}).to_string()),
        );
        (
            task,
            done["data"]["items"][1]["ref"].as_str().unwrap().to_owned(),
        )
    };
    let open = json!({"all": "allow"});
    let (hidden, loosened) = report("預かった題", no_codex(), open.clone());
    let (task, shut) = report("架空の題", open, no_codex());
    let id = loosened.split('/').nth(1).unwrap();
    let loosen = Visibility {
        targets: vec![(
            Obj {
                kind: Kind::Report,
                id: wmh_rules::ids::Ulid::parse(id).unwrap(),
            },
            None,
        )],
        ai: Some(Ai::new(Permission::Allow, Default::default())),
        external: None,
        linked: None,
        reason: None,
    };
    world.step(0, 90, Op::Visibility(loosen));

    let codex = place.with(&[("WMH_FOR", "ai:codex")]);
    let own = codex.ok("show", &[&loosened, &task, &shut, &hidden], None);
    assert!(!own.to_string().contains("預かった題"));
    let items = &own["data"]["items"];
    assert_eq!(
        (
            &items[0]["status"],
            &items[0]["title"],
            &items[0]["summary"]
        ),
        (&json!("ok"), &json!("報告"), &json!("要点"))
    );
    assert_eq!(
        (
            &items[0]["detail"]["requester"],
            &items[0]["detail"]["owner"]
        ),
        (&Value::Null, &Value::Null)
    );
    assert_eq!(items[0]["hidden"], json!(["title", "requester", "owner"]));
    assert_eq!(
        (&items[1]["detail"]["report_in_review"], &items[1]["hidden"]),
        (&Value::Null, &json!(["report_in_review"]))
    );
    assert_eq!(
        (&items[2]["status"], &items[3]["status"]),
        (&json!("withheld"), &json!("withheld"))
    );
    let own = codex.ok("resolve", &[&loosened], None);
    assert_eq!(own["data"]["items"][0]["title"], "報告");

    // WMH-34。報告の題はTaskの題なので、Taskの値も、会話の値に加える
    fs::write(place.dir.join("ai.jsonl"), "{\"ai\":{\"all\":\"allow\"}}\n").unwrap();
    let claude = place.with(&CLAUDE).set("WMH_AI", "@ai.jsonl");
    let own = claude.ok("show", &[&loosened], None);
    assert_eq!(own["data"]["items"][0]["title"], "預かった題（1回目）");
    let file = fs::read_to_string(place.dir.join("ai.jsonl")).unwrap();
    assert!(file.contains("deny"), "{file}");
}

/// WMH-17。待つ問いか、取り込んだ後の版の対象を送れなければ、一緒に示す文章も、`show`、`history` に出さず、元にして
/// 書いたものの値と知らせにも、会話の値のファイルにも表れない
#[test]
fn wmh_17_words_follow_what_they_are_shown_with() {
    let place = Place::new();
    let mut world = World::new(&place);
    let [person, agent] = [0, 3].map(|at| format!("wmh:actor/{}", world.actors[at].0));
    let human = place.with(&HUMAN);
    let me = ["--as", person.as_str()];
    let deny = |names: &[&str]| {
        let names = names.iter().map(|own| Provider::parse(own).unwrap());
        Ai::new(
            Permission::Allow,
            names.map(|own| (own, Permission::Deny)).collect(),
        )
    };
    let made = |reply: wmh_store::Reply| reply.items[0].obj;
    let ask = QuestionDraft {
        kind: QuestionKind::Decide,
        to: Some(world.actors[0]),
        title: "架空の問い".into(),
        summary: None,
        text: "どちらにするか".into(),
        options: vec![],
        recommended: None,
        recommended_reason: None,
        targets: vec![],
        links: vec![],
        person_only: false,
        requester: None,
        ai: Some(deny(&["codex"])),
        external: None,
        derived_from: vec![],
        conclusion: None,
    };
    let ask = QuestionAsk {
        group_title: None,
        questions: vec![ask],
    };
    let question = made(world.step(0, 90, Op::QuestionAsk(ask)));
    let doc = DocAdd {
        title: "架空の文書".into(),
        body: "本文".into(),
        ai: Some(deny(&["codex"])),
        ..DocAdd::default()
    };
    let doc = made(world.step(0, 91, Op::DocAdd(doc)));
    let artifact = ArtifactAdd {
        title: "架空の成果物".into(),
        summary: None,
        kind: "図".into(),
        content: ArtifactContent::default(),
        ai: None,
        external: None,
        derived_from: vec![],
    };
    let artifact = made(world.step(0, 92, Op::ArtifactAdd(artifact)));
    let integrated = ArtifactIntegrated {
        artifact: ArtifactId(artifact.id),
        version: Ver::new(1).unwrap(),
        expect: None,
        into: "伏せる取り込み先".into(),
        integrated_as: Ref::Wmh(doc, Ver::new(1), None),
    };
    world.step(0, 93, Op::ArtifactIntegrated(integrated));
    let artifact = artifact.to_string();
    let task = human.make("task add", &me, ready_task(json!({"all": "allow"})));
    let question = question.to_string();
    let wait = [
        &task, "--as", &person, "--kind", "question", "--on", &question,
    ];
    let more = ["--text", "伏せる控え", "--blocks", "no"];
    human.ok("task wait", &[&wait[..], &more].concat(), None);

    let codex = place.with(&[("WMH_FOR", "ai:codex")]);
    let own = codex.ok("show", &[&task, &artifact], None);
    let items = &own["data"]["items"];
    assert_eq!(
        (&items[0]["detail"]["waits"], &items[0]["hidden"]),
        (&json!([]), &json!(["waits"]))
    );
    assert_eq!(
        (&items[1]["detail"]["integrations"], &items[1]["hidden"]),
        (&json!([]), &json!(["integrations"]))
    );
    assert_eq!(own["warnings"], json!([]));
    for own in [&task, &artifact] {
        let history = codex.ok("history", &[own], None);
        assert!(!history.to_string().contains("伏せる"), "{history}");
        // 元にして書いても、表れない
        let input = json!({"title": "題", "derived_from": [own]}).to_string();
        let new = codex.ok("task add", &["--as", &agent], Some(&input));
        let new_ref = new["data"]["items"][0]["ref"].as_str().unwrap();
        let shown = show(&place, &HUMAN, &[new_ref, "--as", &person]);
        let open = json!({"all": "allow", "except": {}});
        assert_eq!((&new["warnings"], &shown[0]["ai"]), (&json!([]), &open));
    }

    // 送れる相手には示し、一緒に読む対象の値も、会話の値に加え、元にして書いたものに合わせる
    let file = place.dir.join("ai.jsonl");
    for (own, words) in [(&task, "伏せる控え"), (&artifact, "伏せる取り込み先")] {
        fs::write(&file, "{\"ai\":{\"all\":\"allow\"}}\n").unwrap();
        let claude = place.with(&CLAUDE);
        let told = claude.clone().set("WMH_AI", "@ai.jsonl");
        let shown = told.ok("show", &[own], None);
        assert!(shown.to_string().contains(words), "{shown}");
        let file = fs::read_to_string(&file).unwrap();
        assert!(file.contains(r#""codex":"deny""#), "{file}");
        let input = json!({"title": "題", "derived_from": [own]}).to_string();
        let new = claude.ok("task add", &["--as", &agent], Some(&input));
        assert_eq!(new["warnings"][0]["code"], "stricter_applied");
        let new = new["data"]["items"][0]["ref"].as_str().unwrap();
        let shown = show(&place, &HUMAN, &[new, "--as", &person]);
        assert_eq!(shown[0]["ai"], no_codex());
    }
}

/// 実行の題は、長さの上限いっぱいの題のTaskでも、約束の長さに収まる
#[test]
fn a_run_title_fits_the_limit() {
    let (place, person, _) = team();
    let mut input = ready_task(json!({"all": "allow"}));
    (input["title"], input["start"]) = ("題".repeat(120).into(), true.into());
    let human = place.with(&HUMAN);
    let made = human.ok("task add", &["--as", &person], Some(&input.to_string()));
    let run = made["data"]["items"][1]["ref"].as_str().unwrap();
    let title = show(&place, &[], &[run])[0]["title"].take();
    let title = title.as_str().unwrap();
    assert_eq!(title.chars().count(), 120);
    assert!(title.ends_with("…（1回目）"));
}

// ---- 変化と履歴 ----

/// 世界の対象の、公開範囲を変える。まだコマンドでは変えられない
fn set_ai(world: &mut World, all: &[&String], ai: Ai, reason: Option<&str>) {
    let targets = all.iter().map(|own| match Ref::parse(own) {
        Some(Ref::Wmh(obj, ..)) => (obj, None),
        other => panic!("{other:?}"),
    });
    let change = Visibility {
        targets: targets.collect(),
        ai: Some(ai),
        external: None,
        linked: Some(false),
        reason: reason.map(Into::into),
    };
    world.step(0, 90, Op::Visibility(change));
}

fn open_ai() -> Ai {
    Ai::new(Permission::Allow, Default::default())
}

fn without_codex() -> Ai {
    let codex = Provider::parse("codex").unwrap();
    Ai::new(Permission::Allow, [(codex, Permission::Deny)].into())
}

fn person_of(world: &World) -> String {
    format!("wmh:actor/{}", world.actors[0].0)
}

fn types(own: &Value) -> Vec<(String, String)> {
    let text = |own: &Value| own.as_str().unwrap().split('@').next().unwrap().to_owned();
    let items = own["data"]["items"].as_array().unwrap().iter();
    items
        .map(|own| (text(&own["type"]), text(&own["ref"])))
        .collect()
}

#[test]
fn changes_are_followed_from_a_position() {
    let (place, person, agent) = team();
    let human = place.with(&HUMAN);
    let me = ["--as", person.as_str()];
    let position = |own: &Value| own["data"]["position"].as_str().unwrap().to_owned();
    let start = position(&human.ok("changes", &me, None));
    let task = human.make("task add", &me, ready_task(json!({"all": "allow"})));
    let read = |more: &[&str]| human.ok("changes", &[&me[..], more].concat(), None);

    let all = read(&["--after", &start]);
    let expected = ["created", "version", "state"].map(|own| (own.to_owned(), task.clone()));
    assert_eq!(types(&all), expected);
    let now = position(&all);
    assert_eq!(types(&read(&["--after", &now])), []);
    // 種類で絞ると、合わない分も調べ終えた所まで進む
    let own = read(&["--after", &start, "--type", "rights,assignment"]);
    assert_eq!((types(&own), position(&own)), (vec![], now.clone()));

    // 実行と報告には、版を付けない（約束の参照の形）
    let args = [
        "--as",
        &agent,
        "--requester",
        &agent,
        "--purpose",
        "目的",
        "--start",
        "--title",
        "題",
    ];
    let made = place
        .with(&CLAUDE)
        .ok("task add", &args, Some(r#"{"conditions": ["条件"]}"#));
    let run = made["data"]["items"][1]["ref"].as_str().unwrap();
    let own = read(&["--after", &now, "--type", "created"]);
    assert_eq!(own["data"]["items"][1]["ref"], run);

    let refused =
        |args: &[&str], code: &str| human.refused("changes", &[&me[..], args].concat(), None, code);
    let (generation, seq) = now.split_once(':').unwrap();
    let ahead = format!("{generation}:{}", seq.parse::<u64>().unwrap() + 99);
    let error = refused(&["--after", &ahead], "resync");
    assert_eq!(error["next"], json!(["list", "changes"]));
    for args in [
        &["--after", "秘"][..],
        &["--after", &start, "--type", "秘"],
        &["--after", &start, "--type", ""],
        &["--after", &start, "--limit", "0"],
        &["--after", &start, "--wait", "秘"],
        &["--after", &start, "--wait", "9999"],
        // 待つなら、どこからかが要る
        &["--wait", "1"],
    ] {
        assert!(!refused(args, "invalid_input").to_string().contains('秘'));
    }
}

/// 変化があれば返り、合わない変化では待ち続ける。どちらの確かめも、PCの速さに頼らない
#[test]
fn waiting_returns_when_something_changes() {
    let (place, person, _) = team();
    let human = place.with(&HUMAN);
    let me = ["--as", person.as_str()];
    let start = human.ok("changes", &me, None)["data"]["position"].take();
    let after = ["--after", start.as_str().unwrap()];
    let args = [&me[..], &after, &["--type", "created", "--wait", "600"]].concat();
    let (found, task) = std::thread::scope(|scope| {
        let wait = scope.spawn(|| human.ok("changes", &args, None));
        // 変化がないうちは、遅い速いに関わらず、返らない
        std::thread::sleep(std::time::Duration::from_millis(300));
        assert!(!wait.is_finished());
        let task = human.make("task add", &me, json!({"title": "題"}));
        (wait.join().unwrap(), task)
    });
    assert_eq!(types(&found), [("created".to_owned(), task)]);

    let begun = std::time::Instant::now();
    let args = [&me[..], &after, &["--type", "rights", "--wait", "1"]].concat();
    let missed = human.ok("changes", &args, None);
    assert!(begun.elapsed().as_millis() >= 1000);
    assert_eq!(missed["data"]["items"], json!([]));
    // 調べ終えた所まで進む
    assert_eq!(missed["data"]["position"], found["data"]["position"]);
}

/// 読む操作と見回りは、変更の鍵を取らない。ほかの操作が鍵を持ち続けていても、待たずに読める
#[test]
fn reading_and_waiting_do_not_take_the_lock() {
    let (place, person, _) = team();
    fs::create_dir_all(place.dir.join("conf")).unwrap();
    fs::write(place.dir.join("conf/wmh.toml"), "lock_wait_seconds = 0\n").unwrap();
    let human = place.with(&HUMAN);
    let me = ["--as", person.as_str()];
    let start = human.ok("changes", &me, None)["data"]["position"].take();
    let lock = fs::File::open(place.db().with_file_name("lock")).unwrap();
    lock.lock().unwrap();
    let args = [
        &me[..],
        &["--after", start.as_str().unwrap(), "--wait", "1"],
    ]
    .concat();
    assert_eq!(human.ok("changes", &args, None)["data"]["items"], json!([]));
    human.ok("show", &[&person, "--as", &person], None);
    let quick = human.clone().set("WMH_CONFIG", &place.path("conf"));
    quick.refused(
        "task add",
        &[
            "--as",
            &person,
            "--title",
            "題",
            "--data",
            place.root().to_str().unwrap(),
        ],
        None,
        "busy",
    );
}

/// 読むだけの操作を並べても、待つ上限が0でも、`busy` にならない。SQLiteは、開いた後の最初の読み込みと、最後の
/// 接続を閉じるときに、短く鍵を取る
#[test]
fn reading_side_by_side_is_never_busy() {
    let (place, person, _) = team();
    let conf = place.dir.join("conf");
    fs::create_dir_all(&conf).unwrap();
    fs::copy(place.config().join("cosmos.toml"), conf.join("cosmos.toml")).unwrap();
    fs::write(conf.join("wmh.toml"), "lock_wait_seconds = 0\n").unwrap();
    let quick = place.with(&HUMAN).set("WMH_CONFIG", conf.to_str().unwrap());
    std::thread::scope(|scope| {
        for _ in 0..6 {
            scope.spawn(|| {
                for _ in 0..15 {
                    quick.ok("resolve", &[&person, "--as", &person], None);
                }
            });
        }
    });
}

/// WMH-17、39。送れない対象の変化は件数だけを示す。公開範囲の変化は、送れなくなったものも参照を示す。
/// 発端のパスは、それを書いた対象を送れるときだけ出し、AIには、制限のあるものも出さない
#[test]
fn wmh_17_changes_show_only_what_the_reader_may_know() {
    let place = Place::new();
    let mut world = World::new(&place);
    let person = person_of(&world);
    let human = place.with(&HUMAN);
    let make = |title: &str, source: &str, ai: Value| {
        human.make(
            "task add",
            &["--as", &person, "--source", source],
            json!({"title": title, "ai": ai}),
        )
    };
    let start = human.ok("changes", &["--as", &person], None)["data"]["position"].take();
    let start = start.as_str().unwrap();
    let turn = format!("acz:thread/{OP}#turn=1");
    let open = make("架空の題", "file:docs/open.md", json!({"all": "allow"}));
    make("預かった題", "file:預かった場所.md", no_codex());
    let late = make(
        "後で閉じる題",
        "file:後で閉じる場所.md",
        json!({"all": "allow"}),
    );
    let turned = make("数だけの発端", &turn, json!({"all": "allow"}));
    set_ai(&mut world, &[&late], without_codex(), None);
    set_ai(&mut world, &[&turned], without_codex(), None);

    let read = |env: &[(&str, &str)], args: &[&str]| {
        place
            .with(env)
            .ok("changes", &[&["--after", start][..], args].concat(), None)
    };
    let codex = read(&[("WMH_FOR", "ai:codex")], &[]);
    let row = |kind: &str, own: &String| (kind.to_owned(), own.clone());
    let expected = [
        row("created", &open),
        row("visibility", &late),
        row("visibility", &turned),
    ];
    assert_eq!(types(&codex), expected);
    assert_eq!(codex["more"]["withheld"], 3);
    let items = &codex["data"]["items"];
    assert_eq!(items[0]["source"], "file:docs/open.md");
    assert_eq!(
        (&items[1]["source"], &items[1]["hidden"]),
        (&Value::Null, &json!(["source"]))
    );
    // 数だけの発端には、文章がない
    assert_eq!(
        (&items[2]["source"], items[2].get("hidden")),
        (&json!(turn), None)
    );
    assert!(!codex.to_string().contains("場所.md"));

    // 送れる相手でも、AIなら、制限のある文章は出さず、会話の値を変えない
    let file = place.dir.join("ai.jsonl");
    let first = "{\"ai\":{\"all\":\"allow\"}}\n";
    fs::write(&file, first).unwrap();
    let claude = read(&[("WMH_FOR", "ai:claude"), ("WMH_AI", "@ai.jsonl")], &[]);
    assert_eq!(
        (
            claude["data"]["items"].as_array().unwrap().len(),
            &claude["more"]["withheld"]
        ),
        (6, &json!(0))
    );
    assert_eq!(claude["data"]["items"][1]["hidden"], json!(["source"]));
    assert!(!claude.to_string().contains("場所.md"));
    assert_eq!(fs::read_to_string(&file).unwrap(), first);
    let all = read(&HUMAN, &["--as", &person]);
    assert_eq!(all["data"]["items"][1]["source"], "file:預かった場所.md");

    // どこにも送れなくなったものも、索引を作る相手には、公開範囲の変化だけを示す
    set_ai(
        &mut world,
        &[&open],
        Ai::new(Permission::Deny, Default::default()),
        None,
    );
    let index = format!("wmh:actor/{}", world.actors[4].0);
    let own = read(&[("WMH_FOR", "index")], &["--as", &index]);
    let own: Vec<_> = types(&own)
        .into_iter()
        .filter(|(_, own)| *own == open)
        .collect();
    assert_eq!(own, [row("visibility", &open)]);
}

// ---- 履歴に示す権利の中身 ----

/// 履歴の、権利の変化
fn rights_of(caller: &common::Caller, on: &str, more: &[&str]) -> Vec<Value> {
    let got = caller.ok("history", &[&[on][..], more].concat(), None);
    let all = got["data"]["events"].as_array().unwrap().iter();
    for own in all.clone() {
        assert!(
            own["type"] == "rights" || own.get("grant").is_none(),
            "{own}"
        );
    }
    all.filter(|own| own["type"] == "rights").cloned().collect()
}

/// `grant list` の1件のうち、履歴にも示す中身
fn handed(list: &Value, id: &str) -> Value {
    let all = list["data"]["grants"].as_array().unwrap();
    let own = all.iter().find(|own| own["id"] == id).unwrap();
    let names = ["id", "right", "to", "may_delegate", "on_behalf_of"];
    Value::Object(
        names
            .map(|name| (name.to_owned(), own[name].clone()))
            .into_iter()
            .collect(),
    )
}

/// WMH-9、17、22、25。権利と許可を任せた変化と、取り消した変化に、`grant list` と同じ名前と値の中身を付ける。
/// 取り消した後も同じ。引き取りには付けない
#[test]
fn wmh_9_history_tells_what_was_entrusted() {
    let (place, person, agent) = team();
    let (human, claude) = (place.with(&HUMAN), place.with(&CLAUDE));
    let me = ["--as", person.as_str()];
    let index = json!({"name": "索引作り", "kind": "automation"});
    let index = human.make("actor add", &me, index);
    let goal = human.make("goal add", &me, json!({"title": "架空の目標"}));
    let task = human.make("task add", &me, ready_task(json!({"all": "allow"})));
    let give = |on: &str, right: &str, more: &[&str]| {
        let args = [on, "--as", &person, "--right", right, "--to", &agent];
        let got = human.ok("grant give", &[&args[..], more].concat(), None);
        got["data"]["grant"].as_str().unwrap().to_owned()
    };
    let given = [
        (&task, "manage", give(&task, "manage", &["--may-delegate"])),
        (&task, "plan", give(&task, "plan", &[])),
        (&task, "accept", give(&task, "accept", &["--may-delegate"])),
        (&goal, "achieve", give(&goal, "achieve", &[])),
        (&task, "answer", give(&task, "answer", &[])),
        (&task, "own-results", give(&task, "own-results", &[])),
    ];
    // 人の判断を、エージェントが代理で記録したもの
    let source = format!("acz:thread/{OP}#turn=1");
    let args = [
        goal.as_str(),
        "--as",
        &agent,
        "--decided-by",
        &person,
        "--source",
        &source,
        "--right",
        "plan",
        "--to",
        &agent,
    ];
    let proxied = claude.ok("grant give", &args, None)["data"]["grant"].take();
    let proxied = (&goal, "plan", proxied.as_str().unwrap().to_owned());
    let given: Vec<_> = given.into_iter().chain([proxied]).collect();

    let list = human.ok("grant list", &me, None);
    let wanted: Vec<Value> = given.iter().map(|own| handed(&list, &own.2)).collect();
    for ((_, right, id), own) in given.iter().zip(&wanted) {
        assert_eq!((&own["right"], &own["id"]), (&json!(right), &json!(id)));
    }
    assert_eq!(wanted[4]["on_behalf_of"], json!(person));
    assert_eq!(wanted[5]["may_delegate"], json!(false));

    let indexed = [&["--as", index.as_str()][..]].concat();
    let readers = [
        ("human", &me[..]),
        ("ai:codex", &[][..]),
        ("index", &indexed[..]),
    ];
    let check = |ended: &[usize]| {
        for (reader, who) in readers {
            let own = place.with(&[("WMH_FOR", reader)]);
            for on in [&task, &goal] {
                let got = rights_of(&own, on, who);
                let mine = given.iter().enumerate().filter(|own| own.1.0 == on);
                let (to, from): (Vec<_>, Vec<_>) =
                    got.iter().partition(|own| own["from"].is_null());
                let mine: Vec<_> = mine.collect();
                assert_eq!(to.len(), mine.len(), "{reader} {got:?}");
                for ((at, (_, _, id)), own) in mine.iter().copied().zip(to) {
                    assert_eq!(
                        (&own["to"], &own["grant"]),
                        (&json!(id), &wanted[at]),
                        "{reader}"
                    );
                }
                let mine = ended.iter().filter(|at| given[**at].0 == on);
                let mine: Vec<_> = mine.collect();
                assert_eq!(from.len(), mine.len(), "{reader} {got:?}");
                for (at, own) in mine.into_iter().zip(from) {
                    let told = (&own["from"], &own["grant"]);
                    assert_eq!(told, (&json!(given[*at].2), &wanted[*at]), "{reader}");
                }
            }
        }
    };
    check(&[]);
    // 取り消した後も、同じ中身を返す
    for at in [2, 5] {
        let (on, _, id) = &given[at];
        let own = human.ok("show", &[on, "--as", &person], None);
        let rev = own["data"]["items"][0]["rev"].to_string();
        let args = ["--grant", id, "--expect", &rev, "--as", &person];
        human.ok("grant revoke", &args, None);
    }
    check(&[2, 5]);

    // 人向けには、何の権利を、誰に任せたか、取り消したかを、1件で読める
    let out = human.run(&["history", &task, "--as", &person], None);
    let lines: Vec<&str> = out.stdout.lines().map(str::trim).collect();
    let line = |head: &str, right: &str| {
        let start = format!("{head}: right: {right}  to: {agent}");
        lines.iter().filter(|own| own.starts_with(&start)).count()
    };
    assert_eq!(
        (line("任せた", "accept"), line("取り消した", "accept")),
        (1, 1),
        "{out}"
    );
    assert_eq!(
        (line("任せた", "plan"), line("取り消した", "plan")),
        (1, 0),
        "{out}"
    );
    assert_eq!(line("取り消した", "own-results"), 1, "{out}");

    // 引き取りは、前と後の決定権者だけで、権利の中身はない
    let mut input = ready_task(json!({"all": "allow"}));
    input["requester"] = agent.as_str().into();
    let theirs = claude.make("task add", &["--as", &agent], input);
    human.ok("grant take-over", &[&theirs, "--as", &person], None);
    let got = rights_of(&human, &theirs, &me);
    assert_eq!(got.len(), 1, "{got:?}");
    assert_eq!(
        (&got[0]["from"], &got[0]["to"]),
        (&json!(agent), &json!(person))
    );
    assert_eq!(got[0].get("grant"), None);
}

/// 控えから戻した後の履歴は、戻した内容の権利を示す。権利の行がなくても、落ちずに、中身を付けない
#[test]
fn wmh_9_history_after_a_restore_tells_what_is_left() {
    let (place, person, agent) = team();
    let human = place.with(&HUMAN);
    let me = ["--as", person.as_str()];
    let task = human.make("task add", &me, ready_task(json!({"all": "allow"})));
    let give = |right: &str| {
        let args = [
            task.as_str(),
            "--as",
            &person,
            "--right",
            right,
            "--to",
            &agent,
        ];
        let got = human.ok("grant give", &args, None);
        got["data"]["grant"].as_str().unwrap().to_owned()
    };
    let (plan, own) = (give("plan"), give("own-results"));
    let made = human.ok("backup create", &me, None);
    give("accept");
    let id = made["data"]["backup"]["id"].as_str().unwrap();
    human.ok(
        "backup restore",
        &[&me[..], &["--backup", id]].concat(),
        None,
    );
    let told = || {
        let got = rights_of(&human, &task, &me);
        let part = |own: &Value| {
            (
                own["to"].as_str().unwrap().to_owned(),
                own["grant"]["right"].clone(),
            )
        };
        got.iter().map(part).collect::<Vec<_>>()
    };
    assert_eq!(
        told(),
        [
            (plan.clone(), json!("plan")),
            (own.clone(), json!("own-results"))
        ]
    );

    let conn = rusqlite::Connection::open(place.db()).unwrap();
    let triggers = "SELECT group_concat('DROP TRIGGER ' || name, ';') FROM sqlite_schema
                    WHERE type = 'trigger'";
    let triggers: String = conn.query_row(triggers, [], |row| row.get(0)).unwrap();
    conn.execute_batch(&format!(
        "{triggers}; PRAGMA foreign_keys = OFF;
         DELETE FROM grants; DELETE FROM own_result_permits"
    ))
    .unwrap();
    drop(conn);
    assert_eq!(told(), [(plan, Value::Null), (own, Value::Null)]);
    assert!(
        rights_of(&human, &task, &me)
            .iter()
            .all(|own| own.get("grant").is_none())
    );
}

/// 履歴の、文章、結んだ相手、公開範囲の値
#[test]
fn history_tells_what_changed() {
    let (place, person, agent) = team();
    let human = place.with(&HUMAN);
    let me = ["--as", person.as_str()];
    let parent = human.make("task add", &me, json!({"title": "親"}));
    let task = human.make(
        "task add",
        &me,
        json!({"title": "前の題", "parent": parent}),
    );
    let edit = json!({"title": "次の題", "assignee": agent, "parent": null, "reason": "外す理由"});
    human.ok(
        "task edit",
        &[&task, "--as", &person],
        Some(&edit.to_string()),
    );
    let read = |args: &[&str]| {
        place
            .with(&CLAUDE)
            .ok("history", &[&[task.as_str()][..], args].concat(), None)
    };
    let own = read(&[]);
    let events = own["data"]["events"].as_array().unwrap();
    let find = |kind: &str| events.iter().find(|own| own["type"] == kind).unwrap();
    let ends = |own: &Value| (own["from"].clone(), own["to"].clone());
    assert_eq!(ends(find("created")), (Value::Null, json!("draft")));
    assert_eq!(ends(find("edited")), (json!("前の題"), json!("次の題")));
    assert_eq!(find("edited")["field"], "title");
    assert_eq!(ends(find("assignment")), (Value::Null, json!(agent)));
    assert_eq!(ends(find("link")), (json!(parent), Value::Null));
    assert_eq!(
        (&find("link")["reason"], &find("link")["decided_by"]),
        (&json!("外す理由"), &json!(person))
    );

    // 続きは、`next` から読める
    let (mut seen, mut after) = (Vec::new(), None::<String>);
    loop {
        let more = after.iter().flat_map(|own| ["--after", own.as_str()]);
        let page = read(&["--limit", "2"].into_iter().chain(more).collect::<Vec<_>>());
        seen.extend(page["data"]["events"].as_array().unwrap().clone());
        assert_eq!(page["more"]["limited"], events.len() - seen.len());
        after = page["more"]["next"].as_str().map(Into::into);
        if after.is_none() {
            break;
        }
    }
    assert_eq!(&seen, events);
    let own = place.with(&CLAUDE);
    own.refused("history", &["wp:old"], None, "invalid_input");
    own.refused("history", &[&format!("{task}@1")], None, "invalid_input");
    own.refused("history", &[&format!("wmh:task/{OP}")], None, "not_found");
    own.refused("history", &[&task, "--after", "秘"], None, "invalid_input");
}

/// WMH-17。理由と発端は、書いた対象の公開範囲で伏せる。結んだ相手は、`show` と同じに伏せる
#[test]
fn wmh_17_history_hides_what_was_written_elsewhere() {
    let place = Place::new();
    let mut world = World::new(&place);
    let person = person_of(&world);
    let human = place.with(&HUMAN);
    let me = ["--as", person.as_str()];
    let make = |title: &str, more: Value| {
        let mut input = json!({"title": title});
        input
            .as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        human.make("task add", &me, input)
    };
    let hidden = make("預かった題", json!({}));
    let task = make("架空の題", json!({}));
    let origin = json!({"parent": hidden, "derived_from": [hidden]});
    human.ok(
        "task edit",
        &[&task, "--as", &person],
        Some(&origin.to_string()),
    );
    // 一度に二つを変えると、理由は初めの対象にだけ書かれ、もう一つの履歴からも指される
    set_ai(
        &mut world,
        &[&hidden, &task],
        without_codex(),
        Some("預かった理由"),
    );
    set_ai(&mut world, &[&task], open_ai(), None);

    let read = |env: &[(&str, &str)], own: &str| place.with(env).call("history", &[own], None);
    let codex = [("WMH_FOR", "ai:codex")];
    let own = read(&codex, &task);
    assert!(!own.to_string().contains("預かった"), "{own}");
    let events = own["data"]["events"].as_array().unwrap();
    let link = events.iter().find(|own| own["type"] == "link").unwrap();
    assert_eq!(
        (&link["to"], &link["hidden"]),
        (&Value::Null, &json!(["to"]))
    );
    let told = events
        .iter()
        .find(|own| own["type"] == "visibility")
        .unwrap();
    assert_eq!(
        (&told["reason"], &told["hidden"]),
        (&Value::Null, &json!(["reason"]))
    );
    let to: Value = serde_json::from_str(told["to"].as_str().unwrap()).unwrap();
    assert_eq!(to, json!({"ai": no_codex(), "external": "none"}));
    let refused = read(&codex, &hidden);
    assert_eq!(
        (&refused["error"]["code"], &refused["error"]["rule"]),
        (&json!("withheld"), &json!("WMH-17"))
    );

    // WMH-34。理由を返すときは、それを書いた対象の値も、会話の値に加える
    let file = place.dir.join("ai.jsonl");
    let first = "{\"ai\":{\"all\":\"allow\"}}\n";
    fs::write(&file, first).unwrap();
    let env = [("WMH_FOR", "ai:claude"), ("WMH_AI", "@ai.jsonl")];
    assert!(read(&env, &task).to_string().contains("預かった理由"));
    let added = fs::read_to_string(&file).unwrap();
    let line = json!({"ref": task, "ai": no_codex()}).to_string();
    assert!(added.lines().any(|own| own == line), "{added}");
    let none = read(
        &[("WMH_FOR", "ai:claude"), ("WMH_AI", "@none.jsonl")],
        &task,
    );
    assert_eq!(
        (&none["error"]["code"], &none["error"]["rule"]),
        (&json!("unavailable"), &json!("WMH-34"))
    );
    let cite = read(&CLAUDE, &task);
    assert_eq!(cite["warnings"][0]["code"], "cite_source");
}

/// WMH-17。Taskを渡した報告では、実行の発端が、報告の側に書かれる。報告を送れなければ、実行を開いても
/// 発端のパスを出さない。報告は、報告の側から実行に結ぶので、あることも示さない
#[test]
fn wmh_17_a_run_hides_the_source_written_on_its_report() {
    let place = Place::new();
    let world = World::new(&place);
    let person = person_of(&world);
    let human = place.with(&HUMAN);
    let me = ["--as", person.as_str()];
    let input = json!({"title": "題", "purpose": "目的", "conditions": ["条件"], "ready": true});
    let task = human.make("task add", &me, input);
    human.ok("task take", &[&task, "--as", &person], None);
    let report =
        json!({"result": "succeeded", "summary": "要点", "body": "本文", "ai": no_codex()});
    let args = [
        task.as_str(),
        "--as",
        &person,
        "--source",
        "file:預かった場所.md",
    ];
    let done = human.ok("run report", &args, Some(&report.to_string()));
    let run = done["data"]["items"][0]["ref"].as_str().unwrap();
    let codex = show(&place, &[("WMH_FOR", "ai:codex")], &[run]);
    assert_eq!(
        (&codex[0]["status"], &codex[0]["detail"]["source"]),
        (&json!("ok"), &Value::Null)
    );
    assert_eq!(codex[0]["detail"]["report"], Value::Null);
    assert_eq!(codex[0]["hidden"], json!(["source"]));
    assert_eq!(
        show(&place, &HUMAN, &[run, "--as", &person])[0]["detail"]["source"],
        "file:預かった場所.md"
    );
}

/// WMH-34。会話の値のファイルを、三つに分ける。読めれば、末尾の改行がなくても使う。読めないときは、
/// 書き足せるファイルでも書き足さず、制限のあるものを返さない。書き足せないときと同じになる
#[test]
fn wmh_34_an_unreadable_file_is_treated_as_unwritable() {
    let (place, person, agent) = team();
    let task = place
        .with(&HUMAN)
        .make("task add", &["--as", &person], ready_task(no_codex()));
    let file = place.dir.join("ai.jsonl");
    let own = place.with(&CLAUDE).set("WMH_AI", "@ai.jsonl");
    let good = r#"{"ai":{"all":"allow"}}"#;
    let torn = format!("{good}\n{{\"ref\":\"{task}@1\",\"ai\":{{\"all\":\"al");
    for (text, readable) in [
        (good.to_owned(), true),
        (format!("{good}\n"), true),
        // 最後の行が、途中で切れている
        (torn.clone(), false),
        (torn + "\n", false),
        (String::new(), false),
        ("\n".into(), false),
        ("{}\n".into(), false),
    ] {
        for op in ["show", "resolve", "history"] {
            fs::write(&file, &text).unwrap();
            let args = [agent.as_str(), &task];
            let args = if op == "history" {
                &args[1..]
            } else {
                &args[..]
            };
            let got = own.call(op, args, None);
            let now = fs::read_to_string(&file).unwrap();
            if readable {
                assert_eq!(got["ok"], true, "{op} {text:?}");
                assert_eq!(got["warnings"], json!([]));
                assert!(now.starts_with(good) && now.contains("deny"), "{now}");
                now.lines()
                    .for_each(|line| _ = serde_json::from_str::<Value>(line).unwrap());
                continue;
            }
            assert_eq!(now, text, "{op}");
            assert!(!got.to_string().contains("架空の題"), "{op} {text:?}");
            if op == "history" {
                assert_eq!(
                    (&got["error"]["code"], &got["error"]["rule"]),
                    (&json!("unavailable"), &json!("WMH-34"))
                );
                continue;
            }
            let items = &got["data"]["items"];
            assert_eq!(
                (&items[0]["title"], &items[1]),
                (
                    &json!("実装担当"),
                    &json!({"ref": task, "status": "unavailable"})
                )
            );
            assert_eq!(got["warnings"][0]["code"], "value_file_failed");
        }
    }
    // 一覧でも、制限のないものは返し、壊れたファイルには書き足さない
    fs::write(&file, "").unwrap();
    let list = own.ok("actor list", &[], None);
    assert_eq!(list["data"]["items"].as_array().unwrap().len(), 2);
    assert_eq!(fs::read_to_string(&file).unwrap(), "");
}

/// WMH-40。操作する人と読む相手は、入力のJSONでも、ほかの指定との組み合わせでも替えられない
#[test]
fn wmh_40_the_caller_cannot_be_given_in_another_way() {
    let (place, person, agent) = team();
    let shut = place
        .with(&HUMAN)
        .make("task add", &["--as", &person], ready_task(no_codex()));
    let own = place.with(&[("WMH_FOR", "ai:codex"), ("WMH_ACTOR", &agent)]);
    for key in [
        "as",
        "for",
        "decided_by",
        "actor",
        "WMH_FOR",
        "WMH_ACTOR",
        "source",
        "op",
        "expect",
    ] {
        for value in [json!(person), json!("human"), Value::Null] {
            let mut input = json!({"title": "題"});
            input[key] = value;
            own.refused("task add", &[], Some(&input.to_string()), "invalid_input");
        }
    }
    let input = json!({"title": "題"}).to_string();
    // JSONを一緒に渡しても、先に断る理由は変わらない
    for more in [
        &["--as", &person][..],
        &["--for", "human"],
        &["--for", "ai:claude"],
        &["--for", "ai:claude", "--as", &agent],
    ] {
        for dry in [&[][..], &["--dry-run"]] {
            let error = own.refused(
                "task add",
                &[more, dry].concat(),
                Some(&input),
                "not_permitted",
            );
            assert_eq!(error["rule"], "WMH-40");
        }
    }
    let both = format!("--as={person}");
    own.refused(
        "task add",
        &["--as", &agent, &both],
        Some(&input),
        "invalid_input",
    );
    let error = own.refused("task add", &[&both], Some(&input), "not_permitted");
    assert_eq!(error["rule"], "WMH-40");
    // 人の判断として記録しても、読む相手は広がらない
    let source = format!("acz:thread/{OP}#turn=1");
    let proxied = [
        shut.as_str(),
        "--decided-by",
        &person,
        "--source",
        &source,
        "--title",
        "題",
    ];
    own.refused("task edit", &proxied, None, "withheld");
    // `ai` に狭めた後も、広いほうで読めるものは出ない
    let claude = place.with(&[("WMH_FOR", "ai:claude"), ("WMH_ACTOR", &agent)]);
    let base = [shut.as_str(), "--for", "ai"];
    claude.refused("history", &base, None, "withheld");
    claude.refused(
        "task edit",
        &[&base[..], &["--title", "題"]].concat(),
        None,
        "withheld",
    );
    claude.refused(
        "task add",
        &["--for", "ai", "--parent", &shut, "--title", "題"],
        None,
        "withheld",
    );
}

/// WMH-17。送れない対象への操作は、版、更新番号、状態、権利がどうであっても、いつも同じ答えになる。
/// `args` は、その操作に要る指定
fn always_withheld(place: &Place, agent: &str, on: &str, all: &[(&str, &[&str])]) {
    let own = place.with(&[("WMH_FOR", "ai:codex")]);
    for (op, args) in all {
        let reads = ["task check", "history"].contains(op);
        let mut cases = vec![("", vec![])];
        if !on.contains(":run/") {
            cases.extend(["@1", "@2", "@9"].map(|version| (version, vec![])));
        }
        if !reads {
            let more = [
                vec!["--expect", "1"],
                vec!["--expect", "99"],
                vec!["--dry-run"],
            ];
            cases.extend(more.map(|more| ("", more)));
        }
        let who = if reads { &[][..] } else { &["--as", agent] };
        let answers = cases.iter().map(|(version, more)| {
            let on = format!("{on}{version}");
            let args = [&[on.as_str()][..], args, who, more].concat();
            own.refused(op, &args, None, "withheld")
        });
        let answers: Vec<Value> = answers.collect();
        assert!(
            answers.iter().all(|own| *own == answers[0]),
            "{op}: {answers:#?}"
        );
        assert_eq!(answers[0]["refs"], json!([on]), "{op}");
    }
}

const REPORT: [&str; 6] = ["--result", "failed", "--summary", "要点", "--body", "本文"];
const ON_TASK: [(&str, &[&str]); 10] = [
    ("task edit", &["--title", "題"]),
    ("task ready", &[]),
    ("task take", &[]),
    ("task cancel", &["--reason", "理由"]),
    ("task reopen", &["--reason", "理由"]),
    ("task wait", &["--kind", "external", "--blocks"]),
    ("run start", &[]),
    ("run report", &REPORT),
    ("task check", &[]),
    ("history", &[]),
];

#[test]
fn wmh_17_refusals_on_a_withheld_draft_are_all_alike() {
    let (place, person, agent) = team();
    let draft = json!({"title": "題", "ai": no_codex()});
    let draft = place
        .with(&HUMAN)
        .make("task add", &["--as", &person], draft);
    always_withheld(&place, &agent, &draft, &ON_TASK);
}

#[test]
fn wmh_17_refusals_on_withheld_work_are_all_alike() {
    let (place, person, agent) = team();
    let mut input = ready_task(no_codex());
    input["start"] = true.into();
    let made = place
        .with(&HUMAN)
        .ok("task add", &["--as", &person], Some(&input.to_string()));
    let on = |at: usize| {
        made["data"]["items"][at]["ref"]
            .as_str()
            .unwrap()
            .split('@')
            .next()
            .unwrap()
    };
    always_withheld(&place, &agent, on(0), &ON_TASK);
    let settle: &[&str] = &["--to", "failed", "--reason", "理由"];
    always_withheld(
        &place,
        &agent,
        on(1),
        &[
            ("run report", &REPORT),
            ("run settle", settle),
            ("history", &[]),
        ],
    );

    // 受入と差し戻しは、更新番号がなければ形で断るので、付けて比べる。訂正も同じに確かめる
    let codex = place.with(&[("WMH_FOR", "ai:codex")]);
    let report = format!("wmh:report/{OP}");
    for (op, args) in [
        ("task accept", vec!["--report", &report]),
        ("task return", vec!["--reason", "理由"]),
        ("task correct", vec!["--reason", "理由"]),
    ] {
        for (version, expect) in [("", "1"), ("", "99"), ("@1", "1"), ("@9", "99")] {
            let (on, given) = (on(0), format!("{}{version}", on(0)));
            let base = [given.as_str(), "--as", &agent, "--expect", expect];
            let error = codex.refused(op, &[&base[..], &args].concat(), None, "withheld");
            assert_eq!(error["refs"], json!([on]), "{op}");
        }
    }
}

/// WMH-10、17。読む相手か操作する人を替えた再送には、最初の返事を渡さない。何が違うかも示さない
#[test]
fn wmh_10_a_resend_for_another_reader_is_refused() {
    let (place, person, agent) = team();
    let other = json!({"name": "ほかの担当", "kind": "agent"});
    let other = place.with(&[]).make("actor add", &["--as", &person], other);
    let claude = place.with(&CLAUDE);
    let input = json!({"title": "預かった題", "ai": no_codex()}).to_string();
    let args = ["--as", agent.as_str(), "--op", OP];
    let first = claude.ok("task add", &args, Some(&input));
    let made = first["data"]["items"][0]["ref"].as_str().unwrap();
    let mut answers = Vec::new();
    for (env, who, more) in [
        ("ai:codex", &agent, &[][..]),
        ("ai", &agent, &[]),
        ("ai:claude", &agent, &["--for", "ai"]),
        ("ai:claude", &other, &[]),
        ("human", &person, &[]),
    ] {
        for dry in [&[][..], &["--dry-run"]] {
            let args = [&["--as", who.as_str(), "--op", OP][..], more, dry].concat();
            let own = place.with(&[("WMH_FOR", env)]);
            answers.push(own.refused("task add", &args, Some(&input), "op_mismatch"));
        }
    }
    assert!(
        answers
            .iter()
            .all(|own| *own == answers[0] && !own.to_string().contains(made))
    );
    // 替え方が許されないときは、照合より先に断る（WMH-40）
    let replaced = claude.clone().set("WMH_ACTOR", &agent);
    for more in [["--for", "ai:codex"], ["--as", &other]] {
        let args = [&["--op", OP][..], &more].concat();
        replaced.refused("task add", &args, Some(&input), "not_permitted");
    }
    assert_eq!(claude.ok("task add", &args, Some(&input)), first);
    // 活動を終えた人には、返事を渡さない
    place.with(&HUMAN).ok(
        "actor edit",
        &[&agent, "--as", &person, "--state", "retired"],
        None,
    );
    claude.refused("task add", &args, Some(&input), "not_permitted");
}

/// 報告の訂正と、人の実行の代わりの記録（WMH-13、25）
#[test]
fn reports_are_corrected_and_recorded_for_a_person() {
    let (place, person, agent) = team();
    let (human, claude) = (place.with(&HUMAN), place.with(&CLAUDE));
    let me = ["--as", person.as_str()];
    let mut input = ready_task(json!({"all": "allow"}));
    input["start"] = true.into();
    let made = human.ok("task add", &me, Some(&input.to_string()));
    let run = made["data"]["items"][1]["ref"].as_str().unwrap();
    let body = |more: Value| {
        let mut own = json!({"result": "succeeded", "summary": "要点", "body": "本文"});
        own.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        own.to_string()
    };
    // 人の実行を、エージェントが、発端を付けて記録する
    let base = [run, "--as", &agent];
    claude.refused("run report", &base, Some(&body(json!({}))), "not_permitted");
    let error = claude.refused(
        "run report",
        &base,
        Some(&body(json!({"executor": person}))),
        "invalid_input",
    );
    assert_eq!(
        (&error["rule"], &error["missing"][0]["field"]),
        (&json!("WMH-25"), &json!("source"))
    );
    let source = format!("acz:thread/{OP}#turn=1");
    let told = [&base[..], &["--source", &source]].concat();
    let done = claude.ok(
        "run report",
        &told,
        Some(&body(json!({"executor": person}))),
    );
    let old = done["data"]["items"][1]["ref"].as_str().unwrap().to_owned();
    let detail = show(&place, &CLAUDE, &[&old])[0]["detail"].take();
    assert_eq!(
        (&detail["executor"], &detail["recorded_by"]),
        (&json!(person), &json!(agent))
    );

    // 結果は変えられない。訂正は、受入待ちを引き継ぐ
    let wrong = json!({"corrects": old, "result": "failed"});
    let error = human.refused(
        "run report",
        &[&[run][..], &me].concat(),
        Some(&body(wrong)),
        "blocked",
    );
    assert_eq!(
        (&error["rule"], &error["next"]),
        (&json!("WMH-13"), &json!(["task return"]))
    );
    let own = human.ok(
        "run report",
        &[&[run][..], &me].concat(),
        Some(&body(json!({"corrects": old, "ai": no_codex()}))),
    );
    let states: Vec<&str> = own["data"]["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|own| own["state"].as_str().unwrap())
        .collect();
    assert_eq!(states, ["pending", "corrected", "in_review"]);
    let new = own["data"]["items"][0]["ref"].as_str().unwrap();
    let shown = show(&place, &CLAUDE, &[&old, new, run]);
    assert_eq!(
        (
            &shown[0]["detail"]["corrected_by"],
            &shown[1]["detail"]["corrects"]
        ),
        (&json!(new), &json!(old))
    );
    assert_eq!(shown[2]["detail"]["report"], old);
    let again = human.refused(
        "run report",
        &[&[run][..], &me].concat(),
        Some(&body(json!({"corrects": old}))),
        "blocked",
    );
    assert_eq!(
        (&again["rule"], &again["refs"]),
        (&json!("WMH-13"), &json!([new]))
    );

    // WMH-17。訂正を送れなければ、訂正があることだけを伏せた印で示す
    let codex = show(&place, &[("WMH_FOR", "ai:codex")], &[&old]);
    assert_eq!(
        (&codex[0]["detail"]["corrected_by"], &codex[0]["hidden"]),
        (&Value::Null, &json!(["corrected_by"]))
    );
}

// ---- 公開範囲と権利 ----

fn refs_of(own: &Value) -> Vec<String> {
    let items = own["data"]["items"].as_array().unwrap().iter();
    let text = |own: &Value| {
        own["ref"]
            .as_str()
            .unwrap()
            .split('@')
            .next()
            .unwrap()
            .to_owned()
    };
    items.map(text).collect()
}

/// 何が一緒に変わるかを `--dry-run` で見てから、当てはめる範囲を選ぶ
#[test]
fn visibility_shows_what_would_change_with_it() {
    let (place, person, _) = team();
    let human = place.with(&HUMAN);
    let me = ["--as", person.as_str()];
    let make = |more: Value| {
        let mut own = ready_task(json!({"all": "allow"}));
        own.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        human.make("task add", &me, own)
    };
    let top = make(json!({}));
    let below = make(json!({"parent": top}));
    let copied = make(json!({"derived_from": [top]}));
    let value = |own: &str| show(&place, &HUMAN, &[own, "--as", &person])[0]["ai"].take();
    let open = json!({"all": "allow", "except": {}});
    let shut = json!({"ai": no_codex()}).to_string();
    let args = [&[top.as_str()][..], &me].concat();
    let look = |more: &[&str], input: &str| {
        refs_of(&human.ok(
            "visibility",
            &[&args[..], more, &["--dry-run"]].concat(),
            Some(input),
        ))
    };
    // 元にした記録には必ず、結んだ記録には、外さなければ伝わる
    let sorted = |mut own: Vec<String>| {
        own.sort();
        own
    };
    assert_eq!(
        sorted(look(&[], &shut)),
        [top.clone(), below.clone(), copied.clone()]
    );
    assert_eq!(
        look(&["--linked", "no"], &shut),
        [top.clone(), copied.clone()]
    );
    for own in [&top, &below, &copied] {
        assert_eq!(value(own), open);
    }
    human.ok(
        "visibility",
        &[&args[..], &["--linked", "no", "--reason", "理由"]].concat(),
        Some(&shut),
    );
    assert_eq!(
        [&top, &below, &copied].map(|own| value(own)),
        [no_codex(), open.clone(), no_codex()]
    );

    // 緩めるのは、初めはそのものだけ。一緒に緩める分も、先に見られる
    let loosen = json!({"ai": {"all": "allow"}}).to_string();
    assert_eq!(look(&[], &loosen), std::slice::from_ref(&top));
    assert_eq!(look(&["--linked"], &loosen), [top.clone(), copied.clone()]);
    human.ok(
        "visibility",
        &[&args[..], &["--linked"]].concat(),
        Some(&loosen),
    );
    assert_eq!(value(&copied), open);

    // WMH-17。返事には、読む相手が前から読めなかったものを示さない
    let agentless = make(json!({"parent": top, "ai": {"all": "allow", "except": {"agy": "deny"}}}));
    let seen = refs_of(&place.with(&[]).ok(
        "visibility",
        &[&args[..], &["--dry-run", "--for", "ai:agy"]].concat(),
        Some(&shut),
    ));
    assert!(
        !seen.contains(&agentless) && seen.contains(&below),
        "{seen:?}"
    );
}

#[test]
fn visibility_takes_many_targets_and_checks_each() {
    let (place, person, agent) = team();
    let human = place.with(&HUMAN);
    let me = ["--as", person.as_str()];
    let [one, two] =
        [(); 2].map(|()| human.make("task add", &me, ready_task(json!({"all": "allow"}))));
    let (first, second) = (format!("{one}@1"), format!("{two}@1"));
    let shut = json!({"ai": no_codex()}).to_string();
    let call = |targets: &[&str], more: &[&str]| {
        human.call("visibility", &[targets, &me, more].concat(), Some(&shut))
    };
    let refused = |own: Value| (own["error"]["code"].clone(), own["error"]["refs"].clone());
    // 一つでも今の版でなければ、何も変えない
    let stale = format!("{two}@2");
    assert_eq!(
        refused(call(&[&first, &stale], &[])),
        (json!("conflict"), json!([second]))
    );
    // 更新番号は一つしか渡せないので、対象が一つのときだけ使える
    assert_eq!(
        refused(call(&[&one, &two], &["--expect", "1"])).0,
        "invalid_input"
    );
    assert_eq!(refused(call(&[&one], &["--expect", "9"])).0, "conflict");
    assert_eq!(show(&place, &[], &[&one])[0]["rev"], 1);
    let own = call(&[&first, &second], &[]);
    assert_eq!(refs_of(&own), [one.clone(), two]);

    let bad = |targets: &[&str], input: Value| {
        human.refused(
            "visibility",
            &[targets, &me].concat(),
            Some(&input.to_string()),
            "invalid_input",
        )
    };
    bad(&[&one], json!({}));
    bad(&[&one], json!({"ai": {"all": "allow", "codex": "deny"}}));
    bad(&[&one], json!({"ai": no_codex(), "title": "題"}));
    bad(&["秘"], json!({"ai": no_codex()}));
    bad(&[], json!({"ai": no_codex()}));
    // 名前と実行は、自分の公開範囲を持たない
    bad(&[&agent], json!({"ai": no_codex()}));
    bad(&[&format!("{agent}@1")], json!({"ai": no_codex()}));
    let own = human.ok(
        "visibility",
        &[&one, "--as", &person, "--external", "limited"],
        None,
    );
    assert_eq!(refs_of(&own), std::slice::from_ref(&one));
    assert_eq!(
        show(&place, &HUMAN, &[&one, "--as", &person])[0]["external"],
        "limited"
    );
    // 代理でも、緩めることはできない（WMH-26）
    let source = format!("acz:thread/{OP}#turn=1");
    let proxied = [
        one.as_str(),
        "--as",
        &agent,
        "--decided-by",
        &person,
        "--source",
        &source,
    ];
    let loosen = json!({"ai": {"all": "allow"}}).to_string();
    let error = place
        .with(&CLAUDE)
        .refused("visibility", &proxied, Some(&loosen), "needs_person");
    assert_eq!(error["rule"], "WMH-26");
}

/// 権利を任せ、一覧で見て、取り消し、引き取る。引き取ると、前の決定権者が任せた分は効かなくなる（WMH-9）
#[test]
fn grants_are_given_listed_and_stopped() {
    let (place, person, agent) = team();
    let (human, claude) = (place.with(&HUMAN), place.with(&CLAUDE));
    let me = ["--as", person.as_str()];
    let mut input = ready_task(json!({"all": "allow"}));
    input["requester"] = agent.as_str().into();
    let task = claude.make("task add", &["--as", &agent], input);
    let hidden = human.make("task add", &me, ready_task(no_codex()));
    let give = |caller: &common::Caller, who: &str, on: &str, right: &str, to: &str| {
        let args = [on, "--as", who, "--right", right, "--to", to];
        caller.ok("grant give", &args, None)["data"]["grant"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let first = give(&claude, &agent, &format!("{task}@1"), "plan", &person);
    let second = give(&human, &person, &hidden, "accept", &agent);
    let own = give(&human, &person, &hidden, "own-results", &agent);
    // 人の判断を代理で記録したものは、確かめるまで「未確認」と示す（WMH-25）
    let source = format!("acz:thread/{OP}#turn=1");
    let args = [
        hidden.as_str(),
        "--as",
        &agent,
        "--decided-by",
        &person,
        "--source",
        &source,
        "--right",
        "plan",
        "--to",
        &agent,
    ];
    let proxied = claude.ok("grant give", &args, None)["data"]["grant"]
        .as_str()
        .unwrap()
        .to_owned();

    let list = |caller: &common::Caller, args: &[&str]| caller.ok("grant list", args, None);
    let ids = |own: &Value| -> Vec<String> {
        own["data"]["grants"]
            .as_array()
            .unwrap()
            .iter()
            .map(|own| own["id"].as_str().unwrap().into())
            .collect()
    };
    let all = list(&claude, &[]);
    assert_eq!(
        ids(&all),
        [first.clone(), second.clone(), own.clone(), proxied]
    );
    let grants = &all["data"]["grants"];
    assert_eq!(
        (
            &grants[2]["right"],
            &grants[2]["from"],
            &grants[2]["may_delegate"]
        ),
        (&json!("own-results"), &json!(person), &json!(false))
    );
    assert_eq!(
        (&grants[1]["proxy"], &grants[3]["proxy"]),
        (&Value::Null, &json!("unreviewed"))
    );
    assert_eq!(
        ids(&list(&claude, &["--to", &person])),
        std::slice::from_ref(&first)
    );
    // WMH-17。送れない対象の分は、件数だけを示す
    let codex = list(&place.with(&[("WMH_FOR", "ai:codex")]), &[]);
    assert_eq!(
        (ids(&codex), &codex["more"]["withheld"]),
        (vec![first.clone()], &json!(3))
    );
    let page = list(&claude, &["--limit", "1", "--after", &first]);
    assert_eq!(
        (ids(&page), &page["more"]),
        (
            vec![second.clone()],
            &json!({"limited": 2, "withheld": 0, "next": second})
        )
    );

    let base = ["--grant", second.as_str(), "--as", &person];
    human.refused(
        "grant revoke",
        &[&base[..], &["--expect", "99"]].concat(),
        None,
        "conflict",
    );
    human.ok(
        "grant revoke",
        &[&base[..], &["--reason", "担当を替える"]].concat(),
        None,
    );
    human.refused("grant revoke", &[&base[..], &[]].concat(), None, "blocked");
    assert!(!ids(&list(&claude, &[])).contains(&second));
    // 前の頁で返した後に取り消しても、続きを読める
    let rest = list(&claude, &["--after", &second]);
    assert_eq!(ids(&rest), ids(&list(&claude, &[]))[1..]);

    let effective = || list(&claude, &["--to", &person])["data"]["grants"][0]["effective"].take();
    assert_eq!(effective(), true);
    human.ok("grant take-over", &[&task, "--as", &person], None);
    assert_eq!(effective(), false);

    for (op, args) in [
        ("grant give", vec![task.as_str(), "--to", &agent]),
        ("grant give", vec![&task, "--right", "plan"]),
        ("grant give", vec![&task, "--right", "秘", "--to", &agent]),
        (
            "grant give",
            vec![&task, "--right", "achieve", "--to", &agent],
        ),
        (
            "grant give",
            vec![&person, "--right", "plan", "--to", &agent],
        ),
        ("grant revoke", vec![]),
        ("grant revoke", vec!["--grant", "秘"]),
        ("grant take-over", vec![&person]),
    ] {
        let error = human.refused(op, &[&args[..], &me].concat(), None, "invalid_input");
        assert!(!error.to_string().contains('秘'));
    }
    human.refused("grant list", &["--to", &task], None, "invalid_input");
}

// ---- 控え ----

/// 自動で作り、頼んで作り、一覧と確かめに出る。記録を始め直したことと、当て直せない控えも、一覧で分かる
#[test]
fn backups_are_made_listed_and_verified() {
    let (place, person, agent) = team();
    let caller = place.with(&CLAUDE);
    let list = || caller.ok("backup list", &[], None)["data"].take();
    let first = list();
    // エージェントを足す前に、自動で作った
    assert_eq!(first["backups"].as_array().unwrap().len(), 1);
    assert_eq!(first["backups"][0]["by"], Value::Null);
    assert_eq!(first["backups"][0]["reapplicable"], true);
    assert_eq!(first.get("troubles"), None);

    let args = ["--as", agent.as_str(), "--op", OP];
    let made = caller.ok("backup create", &args, None);
    let own = &made["data"]["backup"];
    assert_eq!((&own["by"], &own["objects"]), (&json!(agent), &json!(2)));
    let again = caller.ok("backup create", &args, None);
    assert_eq!(again["data"], made["data"]);
    let id = own["id"].as_str().unwrap();
    let checked = caller.ok("backup verify", &[id], None);
    assert_eq!(
        (&checked["data"]["backup"], &checked["data"]["good"]),
        (own, &json!(true))
    );

    // ほかの場所
    fs::create_dir(place.dir.join("外")).unwrap();
    let human = place.with(&HUMAN);
    let to = ["--as", person.as_str(), "--to", "外"];
    let copied = human.ok("backup create", &to, None);
    let whole = place
        .dir
        .join(copied["data"]["backup"]["place"].as_str().unwrap());
    assert!(whole.is_file());
    assert_eq!(list()["backups"].as_array().unwrap().len(), 2);
    let missing = ["--as", person.as_str(), "--to", "ない"];
    human.refused("backup create", &missing, None, "unavailable");
    for (args, code) in [
        (&["--as", &person, "--to", " "][..], "invalid_input"),
        (&["--as", &person, "--dry-run"], "unsupported"),
        (&[], "invalid_input"),
    ] {
        human.refused("backup create", args, None, code);
    }
    caller.refused("backup verify", &["控え"], None, "invalid_input");
    caller.refused("backup verify", &[OP], None, "not_found");
    let both = place.with(&[("WMH_FOR", "ai:claude")]);
    let wrong = ["--for", "human", "--as", &person];
    assert_eq!(both.call("backup list", &wrong, None)["ok"], false);

    // 記録が消え、控えが壊れた
    let folder = place.db().with_file_name("backups");
    fs::remove_file(folder.join("notes.jsonl")).unwrap();
    let title = json!({"title": "架空の題"}).to_string();
    caller.ok(
        "task add",
        &[
            "--as",
            &agent,
            "--source",
            "acz:thread/01QAP30VM0P3WHJWZ8S2GTZJ0Y#turn=3",
        ],
        Some(&title),
    );
    let own_file = own["place"]
        .as_str()
        .unwrap()
        .trim_start_matches("backups/");
    let mut bytes = fs::read(folder.join(own_file)).unwrap();
    let half = bytes.len() / 2;
    bytes[half..half + 5000].fill(1);
    fs::write(folder.join(own_file), bytes).unwrap();
    let after = list();
    assert_eq!(after["troubles"][0]["code"], "backup_note_restarted");
    let whole = after["backups"].as_array().unwrap().iter();
    assert!(whole.clone().all(|own| own["reapplicable"] == false));
    let checked = caller.ok("backup verify", &[id], None)["data"].take();
    assert_eq!(checked["good"], false);
    assert_eq!(checked["problems"].as_array().unwrap().len(), 1);
    // DBが読めなくても、戻す控えを選べる
    fs::write(place.db(), "壊れた").unwrap();
    assert_eq!(list()["backups"], after["backups"]);
}

/// WMH-36。戻して失われた版は `lost`、記録ごと失われたものは `not_found` になる。次の版は、使っていない番号に
/// なる
#[test]
fn wmh_36_a_version_lost_by_a_restore_is_told() {
    let (place, person, _) = team();
    let human = place.with(&HUMAN);
    let by = ["--as", person.as_str()];
    let task = human.make(
        "task add",
        &by,
        ready_task(json!({"all": "allow", "except": {}})),
    );
    let made = human.ok("backup create", &by, None);
    let id = made["data"]["backup"]["id"].as_str().unwrap();
    let edit = |purpose: &str| {
        let args = [&task, "--as", &person, "--purpose", purpose];
        human.ok("task edit", &args, None)["data"]["items"][0]["version"].take()
    };
    assert_eq!(edit("二つ目"), 2);
    let gone = human.make("project add", &by, json!({"title": "後のProject"}));
    let args = [&by[..], &["--backup", id]].concat();
    let done = human.ok("backup restore", &args, None);
    assert_eq!(done["data"]["numbers"], "carried");
    let status = |own: &str| {
        let own = human.ok("resolve", &[own, "--as", &person], None)["data"]["items"][0].take();
        (own["status"].clone(), own["title"].clone())
    };
    let title = json!("架空の題");
    assert_eq!(status(&format!("{task}@1")), (json!("ok"), title.clone()));
    assert_eq!(status(&format!("{task}@2")), (json!("lost"), title));
    assert_eq!(status(&format!("{task}@3")).0, "not_found");
    assert_eq!(status(&gone).0, "not_found");
    assert_eq!(edit("三つ目"), 3);

    for (args, code) in [
        (&["--backup", OP][..], "not_found"),
        (&["--backup", "控え"], "invalid_input"),
        (&["--place", "ない"], "not_found"),
        (&["--backup", id, "--place", "x"], "invalid_input"),
        (&[], "invalid_input"),
    ] {
        for dry in [&[][..], &["--dry-run"]] {
            let args = [&by[..], args, dry].concat();
            human.refused("backup restore", &args, None, code);
        }
    }
}

/// WMH-17、37。控えの後に厳しくした対象が、戻して失われても、どの相手も、変化を読めば、参照だけは分かる。どう絞っても、
/// 1件ずつ読んでも同じ。書き出しもできる
#[test]
fn wmh_17_37_a_closing_of_a_lost_object_reaches_everyone() {
    let (place, person, agent) = team();
    let human = place.with(&HUMAN);
    let by = ["--as", person.as_str()];
    let reader = json!({"name": "索引作り", "kind": "automation"});
    let reader = human.make("actor add", &by, reader);
    let open = json!({"all": "allow", "except": {}});
    let kept = human.make("task add", &by, ready_task(open.clone()));
    let made = human.ok("backup create", &by, None);
    let backup = made["data"]["backup"]["id"].as_str().unwrap();
    let sourced = [&by[..], &["--source", "url:https://example.com/plan"]].concat();
    let lost = human.make("task add", &sourced, ready_task(open));
    for own in [&kept, &lost] {
        let args = [&[own.as_str()], &by[..]].concat();
        let shut = json!({"ai": no_codex()}).to_string();
        human.ok("visibility", &args, Some(&shut));
    }
    let args = [&by[..], &["--backup", backup]].concat();
    let tried = human.ok(
        "backup restore",
        &[&args[..], &["--dry-run"]].concat(),
        None,
    );
    let done = human.ok("backup restore", &args, None);
    // 当て直した数は、戻した内容にあるものだけ
    for own in [&tried, &done] {
        assert_eq!(
            own["data"]["reapplied"],
            json!({"visibility": 1, "redacted": 0})
        );
    }

    let codex = [("WMH_FOR", "ai:codex")];
    for (env, who) in [
        (HUMAN, &person),
        (codex, &agent),
        ([("WMH_FOR", "index")], &reader),
    ] {
        let caller = place.with(&env);
        let now = caller.ok("changes", &["--as", who], None)["data"]["position"].take();
        let (generation, _) = now.as_str().unwrap().split_once(':').unwrap();
        for kinds in [
            &["--type", "visibility"][..],
            &["--type", "redacted,visibility"],
            &[],
        ] {
            for limit in ["200", "1"] {
                let (mut after, mut found) = (format!("{generation}:0"), Vec::new());
                loop {
                    let args = ["--as", who, "--after", &after, "--limit", limit];
                    let own = caller.ok("changes", &[&args[..], kinds].concat(), None);
                    found.extend(own["data"]["items"].as_array().unwrap().clone());
                    match own["more"]["next"].as_str() {
                        Some(next) => after = next.into(),
                        None => break,
                    }
                }
                found.retain(|own| own["type"] == "visibility");
                let refs: Vec<&Value> = found.iter().map(|own| &own["ref"]).collect();
                assert_eq!(
                    refs,
                    [&json!(format!("{kept}@1")), &json!(lost)],
                    "{env:?} {kinds:?}"
                );
                let wanted = json!({
                    "ref": lost, "type": "visibility", "source": null, "actor": person,
                    "op": done["op"], "at": found[1]["at"],
                });
                assert_eq!(found[1], wanted);
                assert_eq!(found[0]["at"], found[1]["at"]);
            }
        }
    }
    human.refused("history", &[&[&*lost], &by[..]].concat(), None, "not_found");
    let state = human.ok("resolve", &[&[&*lost], &by[..]].concat(), None);
    assert_eq!(state["data"]["items"][0]["status"], "not_found");
    human.ok("export", &[&by[..], &["--to", "all.jsonl"]].concat(), None);
    let text = fs::read_to_string(place.dir.join("all.jsonl")).unwrap();
    let own = text
        .lines()
        .map(|own| serde_json::from_str::<Value>(own).unwrap());
    let own: Vec<Value> = own
        .filter(|own| own["type"] == "event" && own["of"] == *lost)
        .collect();
    assert_eq!(own.len(), 1);
    assert_eq!(
        (&own[0]["kind"], &own[0]["from"], &own[0]["to"]),
        (&json!("visibility"), &Value::Null, &Value::Null)
    );
}

/// WMH-10、37。済んだ操作IDで戻しを試すと、同じ入力なら最初の返事を返し、違う入力なら断る。どちらも何も変えない
#[test]
fn wmh_10_37_a_done_restore_tried_again_gives_the_first_reply() {
    let (place, person, _) = team();
    let human = place.with(&HUMAN);
    let by = ["--as", person.as_str()];
    let backup = || human.ok("backup create", &by, None)["data"]["backup"]["id"].take();
    let [first, second] = [backup(), backup()];
    let args = [&by[..], &["--backup", first.as_str().unwrap(), "--op", OP]].concat();
    let done = human.ok("backup restore", &args, None);
    assert!(done["data"]["position"].is_string(), "{done}");
    let position = || human.ok("changes", &by, None)["data"]["position"].take();
    let before = position();

    let dry = [&args[..], &["--dry-run"]].concat();
    assert_eq!(human.ok("backup restore", &dry, None), done);
    // 控えが違っても、`--accept-loss` を足しただけでも、違う入力
    let second = [
        &by[..],
        &[
            "--backup",
            second.as_str().unwrap(),
            "--op",
            OP,
            "--dry-run",
        ],
    ]
    .concat();
    let loss = [&args[..], &["--accept-loss", "--dry-run"]].concat();
    for other in [second, loss] {
        human.refused("backup restore", &other, None, "op_mismatch");
    }
    assert_eq!(position(), before);
}

/// WMH-37、41。試すと、戻したときと同じ形で、どの控えに戻り、何を当て直すかを返す。まだ決まらないものは
/// `null`。人の権利と、断り方も、戻すときと同じ。DBも控えも記録も、何も変えない
#[test]
fn wmh_37_41_a_restore_is_tried_without_changing_anything() {
    let (place, person, agent) = team();
    let human = place.with(&HUMAN);
    let by = ["--as", person.as_str()];
    let open = json!({"all": "allow", "except": {}});
    let task = human.make("task add", &by, ready_task(open));
    let made = human.ok("backup create", &by, None)["data"]["backup"].take();
    let id = made["id"].as_str().unwrap();
    let shut = json!({"ai": no_codex()}).to_string();
    human.ok("visibility", &[&task, "--as", &person], Some(&shut));
    let words = "消す文章";
    let doc = json!({"title": "文書", "body": words});
    human.make("doc add", &by, doc);
    let late = human.ok("backup create", &by, None)["data"]["backup"]["id"].take();
    let redact = [
        "redact", "--match", "-", "--reason", "誤り", "--as", &person, "--json",
    ];
    human.reply("redact", &redact, Some(words));

    let folder = place.db().parent().unwrap().to_owned();
    let files = || {
        let mut all = Vec::new();
        let mut todo = vec![folder.clone()];
        while let Some(own) = todo.pop() {
            for own in fs::read_dir(own).unwrap() {
                let path = own.unwrap().path();
                let name = path.to_str().unwrap().to_owned();
                match path.is_dir() {
                    true => todo.push(path),
                    // 共有メモリは、読むだけでも変わる
                    false if name.ends_with("-shm") => {}
                    false => all.push((name, fs::read(path).unwrap())),
                }
            }
        }
        all.retain(|(name, bytes)| !(name.ends_with("-wal") && bytes.is_empty()));
        all.sort();
        all
    };
    let before = files();
    let args = [&by[..], &["--backup", id]].concat();
    let dry = [&args[..], &["--dry-run"]].concat();
    let tried = human.ok("backup restore", &dry, None);
    let told = json!({
        "backup": made, "position": null, "numbers": "carried", "previous_place": null,
        "reapplied": {"visibility": 1, "redacted": 0}, "complete": true,
        "database": "readable", "resync": true,
    });
    assert_eq!((&tried["data"], &tried["warnings"]), (&told, &json!([])));
    // 消した文章は、控えも直してあるので、当て直さない
    let args_late = [&by[..], &["--backup", late.as_str().unwrap(), "--dry-run"]].concat();
    let other = human.ok("backup restore", &args_late, None);
    assert_eq!(
        other["data"]["reapplied"],
        json!({"visibility": 0, "redacted": 0})
    );
    // 人向けの文
    let words = ["backup", "restore"].into_iter().chain(dry.iter().copied());
    let out = human.run(&words.collect::<Vec<_>>(), None);
    assert_eq!(out.code, 0, "{out}");
    for word in [
        "まだ戻していない",
        "対象は3件",
        "公開範囲 1件",
        "引き継ぐ",
        "そろっている",
        "読める",
        "世代が替わる",
    ] {
        assert!(out.stdout.contains(word), "{word} がない\n{out}");
    }
    // 権利の確かめは、戻すときと同じ
    let claude = place.with(&[("WMH_FOR", "ai:claude")]);
    let refused = |own: &Caller, by: &str, dry: &[&str]| {
        let args = [&["--as", by, "--backup", id][..], dry].concat();
        own.call("backup restore", &args, None)["error"].clone()
    };
    let error = refused(&claude, &agent, &["--dry-run"]);
    assert_eq!(
        (&error["code"], &error["rule"]),
        (&json!("needs_person"), &json!("WMH-41"))
    );
    assert_eq!(error, refused(&claude, &agent, &[]));
    assert!(files() == before, "ファイルが変わった");

    // 今のDBが読めず、記録もなければ、承知した印が要ることを、断る文で示す
    let notes = folder.join("backups/notes.jsonl");
    let (record, whole) = (fs::read(&notes).unwrap(), fs::read(place.db()).unwrap());
    fs::remove_file(&notes).unwrap();
    fs::write(place.db(), "壊れた").unwrap();
    let before = files();
    let error = refused(&human, &person, &["--dry-run"]);
    assert_eq!(error["next"], json!(["backup restore --accept-loss"]));
    let own = human.ok(
        "backup restore",
        &[&dry[..], &["--accept-loss"]].concat(),
        None,
    );
    assert_eq!(
        (
            &own["data"]["complete"],
            &own["data"]["numbers"],
            &own["data"]["database"]
        ),
        (&json!(false), &json!("skipped"), &json!("broken"))
    );
    assert_eq!(codes(&own), ["restore_may_miss"]);
    assert!(
        !own["warnings"][0]["message"]
            .as_str()
            .unwrap()
            .contains("戻した")
    );
    assert!(files() == before, "ファイルが変わった");
    fs::write(&notes, record).unwrap();
    fs::write(place.db(), whole).unwrap();

    // 戻すと、試したとおりになる
    let done = human.ok("backup restore", &args, None)["data"].take();
    for name in ["backup", "numbers", "reapplied", "complete"] {
        assert_eq!(done[name], tried["data"][name], "{name}");
    }
}

fn codes(own: &Value) -> Vec<&str> {
    let all = own["warnings"].as_array().unwrap().iter();
    all.map(|own| own["code"].as_str().unwrap()).collect()
}

/// 控えの場所で起きたことは、それが起きた呼び出しの返事だけで知らせる。送り直しでは、何も起きていない
#[test]
fn trouble_with_backups_is_told_once() {
    let (place, person, _) = team();
    let human = place.with(&HUMAN);
    let folder = place.db().with_file_name("backups");
    let add = |op: &str| {
        let args = ["--as", person.as_str(), "--title", "題", "--op", op];
        human.ok("task add", &args, None)
    };
    let [first, second, third] = [1, 2, 3].map(|no| format!("01QAP8QZ00YYPN7BZNJT28ZW0{no}"));
    for own in fs::read_dir(&folder).unwrap() {
        let own = own.unwrap();
        if own.file_name().to_str().unwrap().starts_with("wmh-") {
            fs::remove_file(own.path()).unwrap();
        }
    }
    // 作りかけの控えを片付けられないので、その日の控えを作れない。変更は保存される
    let stuck = folder.join(format!("making-{OP}.sqlite3"));
    fs::create_dir(&stuck).unwrap();
    let dry = ["--as", person.as_str(), "--title", "題", "--dry-run"];
    assert_eq!(codes(&human.ok("task add", &dry, None)), [""; 0]);
    let told = add(&first);
    assert_eq!(codes(&told), ["backup_failed"]);
    assert_eq!(
        (&add(&first)["data"], codes(&add(&first))),
        (&told["data"], vec![])
    );
    fs::remove_dir(&stuck).unwrap();
    assert_eq!(codes(&add(&second)), [""; 0]);

    // 控えの後の記録が消えた
    fs::remove_file(folder.join("notes.jsonl")).unwrap();
    let told = add(&third);
    assert_eq!(codes(&told), ["backup_note_restarted"]);
    assert_eq!(
        (&add(&third)["data"], codes(&add(&third))),
        (&told["data"], vec![])
    );
    assert_eq!(codes(&add(OP)), [""; 0]);
    fs::remove_file(folder.join("notes.jsonl")).unwrap();
    let args = [
        "--as",
        person.as_str(),
        "--op",
        &first.replace("01QAP8", "01QAP9"),
    ];
    let told = human.ok("backup create", &args, None);
    assert_eq!(codes(&told), ["backup_note_restarted"]);
    let again = human.ok("backup create", &args, None);
    assert_eq!((&again["data"], codes(&again)), (&told["data"], vec![]));

    // 今のDBが読めないまま、控えから戻した
    let id = told["data"]["backup"]["id"].as_str().unwrap();
    let args = ["--as", person.as_str(), "--backup", id];
    assert_eq!(codes(&human.ok("backup restore", &args, None)), [""; 0]);
    fs::write(place.db(), "壊れた").unwrap();
    let last = OP.replace("01QAP8", "01QAPA");
    let args = [&args[..], &["--op", &last, "--accept-loss"]].concat();
    let done = human.ok("backup restore", &args, None);
    assert_eq!(codes(&done), ["restore_may_miss"]);
    assert_eq!(human.ok("backup restore", &args, None), done);

    // 戻すときに、控えの後の記録が消えていた
    fs::remove_file(folder.join("notes.jsonl")).unwrap();
    let args = ["--as", person.as_str(), "--backup", id, "--accept-loss"];
    let told = human.ok("backup restore", &args, None);
    assert_eq!(codes(&told), ["backup_note_restarted"]);
}

// ---- 使い方と、引数の順 ----

/// 使い方は、人向けの文章で標準出力に出す。`--json` があっても、領域がなくても同じ
#[test]
fn help_is_shown_for_every_operation() {
    let place = Place::new();
    let schema = contract("wmh-io/wmh.schema.json");
    let ops = contract("wmh-io/ops.json");
    let help = |words: &str, more: &[&str]| {
        let words = words.split(' ').filter(|own| !own.is_empty());
        let out = place.run(&words.chain(more.iter().copied()).collect::<Vec<_>>());
        assert_eq!((out.code, out.stderr.as_str()), (0, ""), "{out}");
        out.stdout
    };
    let help_for = |words: &str| help(words, &["--help"]);
    for words in ["", "task add"] {
        for more in [
            &["--help", "--json"][..],
            &["--as", "--help"],
            &["--title", "題", "--help"],
        ] {
            assert_eq!(help(words, more), help_for(words));
        }
    }
    let all = help_for("");
    let mut known = 0;
    for own in ops["ops"].as_array().unwrap() {
        let name = own["op"].as_str().unwrap();
        // まだ扱えない操作は、一覧に出さない
        let Some(line) = all
            .lines()
            .find(|line| line.trim_start().starts_with(&format!("{name}  ")))
        else {
            continue;
        };
        known += 1;
        let own_help = help_for(name);
        let about = line.trim_start()[name.len()..].trim();
        assert!(own_help.starts_with(about), "{name}");
        assert!(own_help.contains(&format!("使い方: wmh {name}")));
        // 約束の項目は、どれも載る
        if let Some(input) = own["input"].as_str() {
            let shape = &schema["$defs"][input];
            let shape = shape["anyOf"].get(0).unwrap_or(shape);
            for item in shape["properties"].as_object().unwrap().keys() {
                let listed = own_help.contains(item) || own_help.contains(&item.replace('_', "-"));
                assert!(listed, "{name} {item}");
            }
        }
    }
    assert!(known > 30, "{known}");
    let task = help_for("task");
    assert!(task.contains("task add") && !task.contains("actor add"));
    // 知らない語は、一覧を出すだけで、文に出さない
    assert_eq!(help_for("秘"), all);
    assert_eq!(fs::read_dir(&place.dir).unwrap().count(), 0);
}

/// 操作の使い方は、その操作だけのものと、必ず要るものを詳しく書き、ほかの共通の指定は、名前と、説明のある所だけを
/// 示す。どの共通の指定の説明も、`wmh --help` にある
#[test]
fn help_puts_what_is_common_in_one_place() {
    let place = Place::new();
    let help = |words: &str| {
        let words = words.split(' ').filter(|own| !own.is_empty());
        place
            .run(&words.chain(["--help"]).collect::<Vec<_>>())
            .stdout
    };
    let all = help("");
    let explained = |text: &str, name: &str| {
        let head = format!("--{name} ");
        text.lines().any(|own| own.trim_start().starts_with(&head))
    };
    let mut seen = 0;
    for own in contract("wmh-io/ops.json")["ops"].as_array().unwrap() {
        let op = own["op"].as_str().unwrap();
        let own = help(op);
        let (_, rest) = own.split_once("\nほかの共通の指定: ").unwrap();
        let (names, place) = rest.split_once('\n').unwrap();
        assert!(place.contains("wmh --help"), "{op}");
        for name in names.split('、').map(|own| own.trim_start_matches("--")) {
            assert!(explained(&all, name), "{op} --{name}");
            assert!(!explained(&own, name), "{op} --{name}");
            seen += 1;
        }
    }
    assert!(seen > 400, "{seen}");
    // 問いと待つ理由の関係は、どちらの使い方にもある
    for own in ["question ask", "task wait"] {
        assert!(help(own).contains("自動で外れる"), "{own}");
    }
    assert!(help("task wait").contains("--blocks <yes|no>"));
    // 何を書けばよいかの例
    for (own, word) in [
        ("task add", "自分が依頼するなら、自分のID"),
        ("run report", "変えたこと、決めたこと、そのわけ"),
        ("run report", "先に run start を打つ"),
        ("run report", "git:<リポジトリID>@<コミット>"),
        ("artifact add", "file:<相対パス>"),
    ] {
        assert!(help(own).contains(word), "{own}: {word}");
    }
    // 必ず要る共通の指定は、詳しい側に出す
    for (op, name) in [
        ("task take", "as"),
        ("task accept", "expect"),
        ("next", "as"),
    ] {
        assert!(explained(&help(op), name), "{op} --{name}");
    }
    assert!(!explained(&help("task take"), "expect"));
    // 進め方が、順に並ぶ
    let flow = all.split_once("作業の流れ:").unwrap().1;
    let steps = [
        "task add",
        "task ready",
        "task take",
        "run start",
        "run report",
        "task accept",
    ];
    let goals = ["goal add", "goal start", "goal assess", "goal achieve"];
    let mut at = 0;
    for own in steps.iter().chain(&goals) {
        let next = flow[at..].find(&format!("\n  {own} "));
        at += next.unwrap_or_else(|| panic!("{own}: {flow}")) + 1;
    }
    for own in ["\n  rev ", "\n  @1 "] {
        assert!(all.contains(own), "{own}");
    }
}

/// 選べる値は、約束にあるものがすべて載り、JSONの形は、そのまま約束に合う
#[test]
fn help_tells_what_to_write() {
    let place = Place::new();
    let schema = contract("wmh-io/wmh.schema.json");
    let defs = &schema["$defs"];
    let (mut choices, mut shapes) = (0, 0);
    for own in contract("wmh-io/ops.json")["ops"].as_array().unwrap() {
        let Some(input) = own["input"].as_str() else {
            continue;
        };
        let op = own["op"].as_str().unwrap();
        let words: Vec<&str> = op.split(' ').chain(["--help"]).collect();
        let help = place.run(&words).stdout;
        let line = |name: &str| {
            let heads = [format!("--{} ", name.replace('_', "-")), format!("{name} ")];
            let mut lines = help.lines().map(str::trim_start);
            let found = lines.find(|own| heads.iter().any(|head| own.starts_with(head)));
            found.unwrap_or_else(|| panic!("{op} {name}")).to_owned()
        };
        let input = &defs[input];
        let each = input["anyOf"].as_array();
        for shape in each.map_or(vec![input], |all| all.iter().collect()) {
            for (name, shape) in shape["properties"].as_object().unwrap() {
                let told = line(name);
                let named = shape["$ref"].as_str().map(|own| own.rsplit('/').next());
                let shape = named.map_or(shape, |own| &defs[own.unwrap()]);
                for value in shape["enum"].as_array().into_iter().flatten() {
                    choices += 1;
                    assert!(told.contains(value.as_str().unwrap()), "{op}: {told}");
                }
                let json = told.split_once("  ").map_or("", |own| own.1.trim());
                if !json.starts_with(['[', '{', '"']) {
                    assert_ne!(shape["type"], "array", "{op} {name}: 形がない");
                    continue;
                }
                shapes += 1;
                let json = json.replace("<ID>", "01QAP30VM0M9AH7HZ0YVNAG2HK");
                let json = json.replace("<版>", "1");
                let mut json = serde_json::Deserializer::from_str(&json).into_iter::<Value>();
                let json = json.next().unwrap().unwrap();
                let found = common::shape::differences(&json, shape, defs);
                assert!(found.is_empty(), "{op} {name}: {found:?}");
            }
        }
    }
    assert!(choices > 60 && shapes > 40, "{choices} {shapes}");
}

/// 対象と指定は、どちらを先に置いてもよい。真偽の指定の後に対象が続いても、その値とは読まない
#[test]
fn targets_and_options_come_in_any_order() {
    let (place, person, _) = team();
    let human = place.with(&HUMAN);
    let me = ["--as", person.as_str()];
    let [one, two] =
        [(); 2].map(|()| human.make("task add", &me, ready_task(json!({"all": "allow"}))));
    let first = human.ok("show", &[&one, &two, "--as", &person], None);
    for args in [["--as", &person, &one, &two], [&one, "--as", &person, &two]] {
        assert_eq!(human.ok("show", &args, None), first, "{args:?}");
    }
    human.ok(
        "task edit",
        &["--title", "次の題", &one, "--as", &person],
        None,
    );
    assert_eq!(show(&place, &[], &[&one])[0]["title"], "次の題");

    let shut = json!({"ai": no_codex()}).to_string();
    for args in [
        ["--linked", &one, "--dry-run", &two, "--as", &person].as_slice(),
        &[&one, &two, "--as", &person, "--linked", "--dry-run"],
        &["--dry-run", "--linked", "yes", &one, "--as", &person, &two],
    ] {
        let own = human.ok("visibility", args, Some(&shut));
        assert_eq!(refs_of(&own), [one.clone(), two.clone()], "{args:?}");
    }
    let edit = [
        person.as_str(),
        "--as",
        &person,
        "--name",
        "名前",
        "--dry-run",
    ];
    for flag in [&["--admin"][..], &["--admin", "yes"], &["--admin=yes"]] {
        human.ok("actor edit", &[flag, &edit].concat(), None);
    }
}

/// 結んだ相手は、保存の行のIDでなく、参照で示す。外した結び付きも同じ。送れない相手は伏せる（WMH-17）
#[test]
fn history_shows_what_a_link_points_to() {
    let place = Place::new();
    let mut world = World::new(&place);
    let person = person_of(&world);
    let human = place.with(&HUMAN);
    let me = ["--as", person.as_str()];
    let task = human.make("task add", &me, json!({"title": "題"}));
    let hidden = human.make(
        "task add",
        &me,
        json!({"title": "預かった題", "ai": no_codex()}),
    );
    let path = "git:abcdef0@abcdef0:docs/a.md#sec=見出し";
    let step = |to: &str| {
        let Some(Ref::Wmh(from, ..)) = Ref::parse(&task) else {
            panic!("{task}")
        };
        let role = LinkRole::Related;
        LinkStep {
            from,
            expect: None,
            to: Ref::parse(to).unwrap(),
            role,
        }
    };
    for to in [path, &hidden] {
        world.step(0, 90, Op::LinkAdd(step(to)));
        world.step(0, 91, Op::LinkRemove(step(to)));
    }
    let read = |env: &[(&str, &str)], more: &[&str]| {
        let own = place
            .with(env)
            .ok("history", &[&[task.as_str()][..], more].concat(), None);
        let events = own["data"]["events"].as_array().unwrap().clone();
        let links = events.into_iter().filter(|own| own["type"] == "link");
        links.collect::<Vec<Value>>()
    };
    let ends = |own: &Value| [own["from"].clone(), own["to"].clone()];
    let all: Vec<_> = read(&HUMAN, &me).iter().map(ends).collect();
    let (path, hidden) = (json!(path), json!(hidden));
    let none = Value::Null;
    assert_eq!(
        all,
        [
            [none.clone(), path.clone()],
            [path, none.clone()],
            [none.clone(), hidden.clone()],
            [hidden, none.clone()],
        ]
    );
    let codex = read(&[("WMH_FOR", "ai:codex")], &[]);
    assert_eq!(codex[..2].iter().map(ends).collect::<Vec<_>>(), all[..2]);
    for (own, end) in codex[2..].iter().zip(["to", "from"]) {
        assert_eq!(
            (ends(own), &own["hidden"]),
            ([none.clone(), none.clone()], &json!([end]))
        );
    }
}

// ---- 目標 ----

/// 目標を、候補から、直し、子、評価、達成、取り消し、中止、再開まで進める
#[test]
fn a_goal_goes_from_candidate_to_reopened() {
    let (place, person, agent) = team();
    let (human, claude) = (place.with(&HUMAN), place.with(&CLAUDE));
    let me = ["--as", person.as_str()];
    let on = |goal: &str, more: &[&str]| -> Vec<String> {
        [&[goal][..], &me, more]
            .concat()
            .iter()
            .map(|own| own.to_string())
            .collect()
    };
    let run = |op: &str, args: Vec<String>, input: Value| {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        human.call(op, &args, Some(&input.to_string()))
    };
    let state = |own: &Value| {
        (
            own["data"]["items"][0]["state"].clone(),
            own["data"]["items"][0]["version"].clone(),
        )
    };
    let detail = |goal: &str| show(&place, &CLAUDE, &[goal])[0]["detail"].take();

    let goal = human.make("goal add", &me, json!({"title": "親の目標"}));
    let lacking = run("goal start", on(&goal, &[]), json!({}));
    let fields = lacking["error"]["missing"].as_array().unwrap().iter();
    let fields: Vec<&str> = fields.map(|own| own["field"].as_str().unwrap()).collect();
    assert_eq!(
        (fields, &lacking["error"]["next"]),
        (vec!["assignee", "criteria"], &json!(["goal edit"]))
    );

    let child = json!({
        "title": "子の目標", "assignee": agent, "criteria": [{"text": "子の条件"}],
    });
    let child = human.make("goal add", &me, child);
    let edit = json!({
        "assignee": agent, "outcome": "目指す状態", "scope": "範囲", "out_of_scope": "対象外",
        "criteria": [{"text": "一つ目"}, {"text": "二つ目", "requires": [child]}],
    });
    run("goal edit", on(&goal, &["--reason", "そろえる"]), edit);
    let shown = detail(&goal);
    let ids: Vec<&str> = shown["criteria"]
        .as_array()
        .unwrap()
        .iter()
        .map(|own| own["id"].as_str().unwrap())
        .collect();
    assert_eq!(
        (&shown["outcome"], &shown["criteria"][1]["requires"]),
        (&json!("目指す状態"), &json!([child]))
    );
    assert_eq!(detail(&child)["parents"], json!([goal]));
    let unrated = json!({
        "id": ids[0], "text": "一つ目", "requires": [], "result": "unknown", "evidence": [], "note": null,
        "assessed_by": null, "needs_recheck": [],
    });
    assert_eq!(shown["criteria"][0], unrated);
    assert_eq!(
        state(&run("goal start", on(&goal, &[]), json!({}))),
        (json!("active"), json!(1))
    );

    // 子が達成されるまで、条件を「満たした」にできない（WMH-6）
    let rate = |goal: &str, criterion: &str, more: Value| {
        let mut input = json!({"criterion": criterion, "result": "met"});
        input
            .as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        claude.call(
            "goal assess",
            &[goal, "--as", &agent],
            Some(&input.to_string()),
        )
    };
    let refused = rate(&goal, ids[1], json!({}));
    assert_eq!(
        (&refused["error"]["rule"], &refused["error"]["refs"]),
        (&json!("WMH-6"), &json!([child]))
    );
    assert_eq!(
        rate(&goal, ids[0], json!({}))["error"]["missing"][0]["field"],
        "evidence"
    );
    let evidence = json!({"evidence": ["git:abcdef0@abcdef0:docs/a.md"], "note": "確かめた"});
    assert_eq!(rate(&goal, ids[0], evidence.clone())["ok"], true);
    run("goal start", on(&child, &[]), json!({}));
    let inner = detail(&child)["criteria"][0]["id"].take();
    assert_eq!(rate(&child, inner.as_str().unwrap(), evidence)["ok"], true);
    let expect = |goal: &str| show(&place, &[], &[goal])[0]["rev"].to_string();
    let without = run("goal achieve", on(&child, &[]), json!({}));
    assert_eq!(without["error"]["missing"][0]["field"], "expect");
    let done = run(
        "goal achieve",
        on(&child, &["--expect", &expect(&child)]),
        json!({"note": "注記"}),
    );
    assert_eq!(state(&done).0, "achieved");
    assert_eq!(rate(&goal, ids[1], json!({}))["ok"], true);
    run(
        "goal achieve",
        on(&goal, &["--expect", &expect(&goal)]),
        json!({}),
    );
    let shown = detail(&goal);
    assert_eq!(shown["achievement"]["decided_by"], person);
    assert_eq!(
        (
            &shown["criteria"][0]["evidence"],
            &shown["criteria"][0]["note"]
        ),
        (
            &json!(["git:abcdef0@abcdef0:docs/a.md"]),
            &json!("確かめた")
        )
    );

    // 子の達成を取り消すと、使っている親を知らせ、親の条件に「要再確認」が付く
    run("goal reopen", on(&goal, &["--reason", "見直す"]), json!({}));
    let reopened = run(
        "goal reopen",
        on(&child, &["--reason", "崩れた"]),
        json!({}),
    );
    assert_eq!(
        (
            &reopened["warnings"][0]["code"],
            &reopened["warnings"][0]["ref"]
        ),
        (&json!("used_by"), &json!(format!("{goal}@1")))
    );
    let recheck = detail(&goal)["criteria"][1]["needs_recheck"].take();
    assert_eq!(recheck, json!([{"code": "child_reopened", "ref": child}]));
    let left = run(
        "goal achieve",
        on(&goal, &["--expect", &expect(&goal)]),
        json!({}),
    );
    assert_eq!(
        (
            &left["error"]["missing"][0]["field"],
            &left["error"]["rule"]
        ),
        (&json!(ids[1]), &json!("WMH-6"))
    );

    // 外す、直す、消す。版の付いた対象は、今の版だけを受ける（WMH-11）
    let untie = json!({"criterion": ids[1], "child": child, "remove": true});
    assert_eq!(
        state(&run(
            "goal require",
            on(&format!("{goal}@1"), &[]),
            untie.clone()
        )),
        (json!("active"), json!(2))
    );
    assert_eq!(
        run("goal require", on(&format!("{goal}@1"), &[]), untie)["error"]["code"],
        "conflict"
    );
    assert_eq!(
        show(&place, &CLAUDE, &[&format!("{goal}@1")])[0]["detail"]["criteria"][1]["requires"],
        json!([child])
    );
    run(
        "goal edit",
        on(&goal, &[]),
        json!({"outcome": "", "projects": []}),
    );
    assert_eq!(detail(&goal)["outcome"], Value::Null);
    assert_eq!(
        state(&run(
            "goal abandon",
            on(&goal, &["--reason", "やめる"]),
            json!({})
        ))
        .0,
        "abandoned"
    );

    for (op, input) in [
        (
            "goal edit",
            json!({"criteria": [{"text": "条件", "result": "met"}]}),
        ),
        (
            "goal edit",
            json!({"criteria": [{"id": "秘", "text": "条件"}]}),
        ),
        ("goal edit", json!({"criteria": [{"requires": []}]})),
        ("goal edit", json!({"criteria": ["条件"]})),
        ("goal edit", json!({"ai": {"all": "allow"}})),
        ("goal start", json!({"title": "題"})),
        ("goal require", json!({"criterion": ids[0]})),
        ("goal require", json!({"child": child})),
        ("goal assess", json!({"criterion": ids[0]})),
        ("goal assess", json!({"result": "met"})),
        ("goal assess", json!({"criterion": ids[0], "result": "秘"})),
        ("goal abandon", json!({})),
        ("goal reopen", json!({"reason": " "})),
    ] {
        let error = run(op, on(&goal, &[]), input.clone());
        assert_eq!(
            error["error"]["code"], "invalid_input",
            "{op} {input}: {error}"
        );
        assert!(!error.to_string().contains('秘'));
    }
}

/// WMH-17。条件に結んだ子、根拠、注記、崩れたことは、相手ごとに、送れるものだけを見せる
#[test]
fn wmh_17_a_goal_shows_only_what_the_reader_may_know() {
    let place = Place::new();
    let mut world = World::new(&place);
    let person = person_of(&world);
    let human = place.with(&HUMAN);
    let me = ["--as", person.as_str()];
    let lead = format!("wmh:actor/{}", world.actors[2].0);
    let make = |title: &str, more: Value| {
        let mut input = json!({"title": title, "assignee": lead, "criteria": [{"text": "条件"}]});
        input
            .as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        let goal = human.make("goal add", &me, input);
        human.ok("goal start", &[&goal, "--as", &person], None);
        goal
    };
    let hidden = make("預かった子", json!({"ai": no_codex()}));
    let report = {
        let mut input = ready_task(json!({"all": "allow"}));
        (input["title"], input["start"]) = ("架空の題".into(), true.into());
        let task = human.make("task add", &me, input);
        let args = [
            task.as_str(),
            "--as",
            &person,
            "--result",
            "succeeded",
            "--summary",
            "預かった要点",
            "--body",
            "本文",
        ];
        let done = human.ok(
            "run report",
            &args,
            Some(&json!({"ai": no_codex()}).to_string()),
        );
        let report = done["data"]["items"][1]["ref"].as_str().unwrap().to_owned();
        let rev = show(&place, &HUMAN, &[&task, "--as", &person])[0]["rev"].to_string();
        human.ok(
            "task accept",
            &[
                &task, "--as", &person, "--report", &report, "--expect", &rev,
            ],
            None,
        );
        (task, report)
    };
    let (task, report) = report;
    let goal = make(
        "架空の目標",
        json!({"criteria": [{"text": "子の条件", "requires": [hidden]}, {"text": "報告の条件"}]}),
    );
    let criteria = |goal: &str, env: &[(&str, &str)], more: &[&str]| {
        show(&place, env, &[&[goal][..], more].concat())[0]["detail"]["criteria"].take()
    };
    let assess = |goal: &str, no: usize, input: Value| {
        let mut input = input;
        input["criterion"] = criteria(goal, &HUMAN, &me)[no]["id"].take();
        input["result"] = "met".into();
        human.ok(
            "goal assess",
            &[goal, "--as", &person],
            Some(&input.to_string()),
        );
    };
    let path = "git:abcdef0@abcdef0:docs/a.md";
    assess(&hidden, 0, json!({"evidence": [path]}));
    let rev = show(&place, &HUMAN, &[&hidden, "--as", &person])[0]["rev"].to_string();
    human.ok(
        "goal achieve",
        &[&hidden, "--as", &person, "--expect", &rev],
        None,
    );
    assess(&goal, 0, json!({}));
    assess(&goal, 1, json!({"evidence": [report, path]}));
    human.ok(
        "goal reopen",
        &[&hidden, "--as", &person, "--reason", "預かった理由"],
        None,
    );
    human.ok(
        "task correct",
        &[&task, "--as", &person, "--reason", "預かった理由"],
        None,
    );

    let all = criteria(&goal, &HUMAN, &me);
    assert_eq!(
        all[0]["needs_recheck"],
        json!([{"code": "child_reopened", "ref": hidden}])
    );
    assert_eq!(
        all[1]["needs_recheck"],
        json!([{"code": "report_not_accepted", "ref": report}])
    );
    let codex = place
        .with(&[("WMH_FOR", "ai:codex")])
        .ok("show", &[&goal], None);
    assert!(!codex.to_string().contains("預かった"));
    let item = &codex["data"]["items"][0];
    let own = &item["detail"]["criteria"];
    assert_eq!(
        (&own[0]["requires"], &own[1]["evidence"]),
        (&json!([]), &json!([path]))
    );
    // 崩れたことは、伏せた印も付けずに省く
    assert_eq!(
        [&own[0], &own[1]].map(|own| own["needs_recheck"].clone()),
        [json!([]), json!([])]
    );
    assert_eq!(item["hidden"], json!(["requires", "evidence"]));
    // 達成できない条件は、どれかだけを示す。崩れた相手は示さない
    let rev = item["rev"].to_string();
    let error = human.refused(
        "goal achieve",
        &[&goal, "--as", &person, "--expect", &rev],
        None,
        "blocked",
    );
    assert_eq!(
        (error["missing"].as_array().unwrap().len(), &error["refs"]),
        (2, &json!([goal]))
    );

    // エージェントの注記は、会話の値を持つ。目標は送れても、注記だけを伏せる（WMH-33）
    fs::write(
        place.dir.join("ai.jsonl"),
        json!({"ai": no_codex()}).to_string() + "\n",
    )
    .unwrap();
    let id = all[1]["id"].as_str().unwrap();
    let input = json!({"criterion": id, "result": "unmet", "note": "預かった注記"}).to_string();
    let agent = place.with(&CLAUDE).set("WMH_AI", "@ai.jsonl");
    agent.ok("goal assess", &[&goal, "--as", &lead], Some(&input));
    let codex = place
        .with(&[("WMH_FOR", "ai:codex")])
        .ok("show", &[&goal], None);
    let item = &codex["data"]["items"][0];
    assert_eq!(
        (
            &item["detail"]["criteria"][1]["result"],
            &item["detail"]["criteria"][1]["note"]
        ),
        (&json!("unmet"), &Value::Null)
    );
    assert_eq!(item["hidden"], json!(["requires", "note"]));
    assert_eq!(criteria(&goal, &CLAUDE, &[])[1]["note"], "預かった注記");

    // Projectは、結んだ後に、それだけを厳しくする
    let project = human.make(
        "project add",
        &me,
        json!({"title": "計画", "ai": {"all": "allow"}}),
    );
    let input = json!({"projects": [project]}).to_string();
    human.ok("goal edit", &[&goal, "--as", &person], Some(&input));
    let args = [&project, "--as", &person, "--linked", "no"];
    human.ok(
        "visibility",
        &args,
        Some(&json!({"ai": no_codex()}).to_string()),
    );
    let codex = place
        .with(&[("WMH_FOR", "ai:codex")])
        .ok("show", &[&goal], None);
    let item = &codex["data"]["items"][0];
    assert_eq!(item["detail"]["projects"], json!([]));
    assert_eq!(item["hidden"], json!(["requires", "note", "projects"]));

    // 親は、子の側に、送れるときだけ出る。結んだのは親の側なので、伏せた印も付けない（WMH-17）
    set_ai(&mut world, &[&goal], without_codex(), None);
    set_ai(&mut world, &[&hidden], open_ai(), None);
    let own = &show(&place, &[("WMH_FOR", "ai:codex")], &[&hidden])[0];
    assert_eq!(
        (&own["detail"]["parents"], &own["hidden"]),
        (&json!([]), &Value::Null)
    );
}

/// `words` を、消す操作で消す
fn erase(place: &Place, person: &str, words: &str) {
    let args = [
        "redact",
        "--match",
        "-",
        "--reason",
        "誤って書いた",
        "--as",
        person,
        "--json",
    ];
    let own = place.with(&HUMAN).reply("redact", &args, Some(words));
    assert_eq!(own["data"]["erased"], true, "{own}");
}

/// 根拠の参照の中が消されたら、指していた相手の代わりに、目標そのものを `evidence_lost` に示す
#[test]
fn evidence_with_an_erased_reference_needs_another_look() {
    let (place, person, _) = team();
    let human = place.with(&HUMAN);
    let me = ["--as", person.as_str()];
    let input = json!({"title": "目標", "assignee": person, "criteria": [{"text": "条件"}]});
    let goal = human.make("goal add", &me, input);
    human.ok("goal start", &[&goal, "--as", &person], None);
    let read =
        || show(&place, &HUMAN, &[&goal, "--as", &person])[0]["detail"]["criteria"][0].take();
    let id = read()["id"].take();
    let input = json!({"criteria": [{"id": id, "text": "直した条件"}]}).to_string();
    human.ok("goal edit", &[&goal, "--as", &person], Some(&input));
    let input =
        json!({"criterion": id, "result": "met", "evidence": ["git:abcdef0@abcdef0:docs/秘.md"]});
    human.ok(
        "goal assess",
        &[&goal, "--as", &person],
        Some(&input.to_string()),
    );
    assert_eq!(read()["needs_recheck"], json!([]));
    erase(&place, &person, "docs/秘.md");
    assert_eq!(
        read()["needs_recheck"],
        json!([{"code": "evidence_lost", "ref": goal}])
    );
    // 直す前の改訂は、評価していないまま
    let first = show(&place, &HUMAN, &[&format!("{goal}@1"), "--as", &person]);
    let first = &first[0]["detail"]["criteria"][0];
    assert_eq!(
        (&first["text"], &first["result"], &first["needs_recheck"]),
        (&json!("条件"), &json!("unknown"), &json!([]))
    );
}

/// 評価、達成、取り消しは、変化と履歴に出る。注記は、対象の値に従わないことがあるので、履歴には出さない
#[test]
fn goal_judgements_are_told_in_changes_and_history() {
    let (place, person, _) = team();
    let human = place.with(&HUMAN);
    let me = ["--as", person.as_str()];
    let input = json!({"title": "目標", "assignee": person, "criteria": [{"text": "条件"}]});
    let goal = human.make("goal add", &me, input);
    human.ok("goal start", &[&goal, "--as", &person], None);
    let start = human.ok("changes", &me, None)["data"]["position"].take();
    let own = show(&place, &HUMAN, &[&goal, "--as", &person]);
    let id = own[0]["detail"]["criteria"][0]["id"].as_str().unwrap();
    let evidence = json!({"evidence": ["git:abcdef0@abcdef0:a.md"], "note": "評価の注記"});
    let args = [&goal, "--as", &person, "--criterion", id, "--result", "met"];
    human.ok("goal assess", &args, Some(&evidence.to_string()));
    let args = [
        &goal,
        "--as",
        &person,
        "--expect",
        "3",
        "--note",
        "達成の注記",
    ];
    human.ok("goal achieve", &args, None);
    let args = [&goal, "--as", &person, "--reason", "取り消す理由"];
    human.ok("goal reopen", &args, None);

    let after = ["--after", start.as_str().unwrap(), "--as", &person];
    let changes = human.ok("changes", &after, None);
    assert_eq!(changes["data"]["items"][0]["ref"], format!("{goal}@1"));
    let told = |kind: &str| (kind.to_owned(), goal.clone());
    assert_eq!(
        types(&changes),
        [told("assessment"), told("state"), told("state")]
    );
    let history = human.ok("history", &[&goal, "--as", &person], None);
    let events = history["data"]["events"].as_array().unwrap();
    let last = events[events.len() - 3..].iter();
    let last: Vec<Value> = last
        .map(|own| json!([own["type"], own["from"], own["to"], own["reason"]]))
        .collect();
    let wanted = json!([
        ["assessment", null, null, null],
        ["state", "active", "achieved", null],
        ["state", "achieved", "active", "取り消す理由"],
    ]);
    assert_eq!(json!(last), wanted);
    assert!(!history.to_string().contains("注記"));
}

/// WMH-17。候補でも、達成した後でも、送れない目標への操作はどれも同じに断る
#[test]
fn wmh_17_refusals_on_a_withheld_goal_are_all_alike() {
    let (place, person, agent) = team();
    let human = place.with(&HUMAN);
    let input = json!({
        "title": "題", "ai": no_codex(), "assignee": person, "criteria": [{"text": "条件"}],
    });
    let goal = human.make("goal add", &["--as", &person], input);
    let child = format!("wmh:goal/{OP}");
    let assess: &[&str] = &["--criterion", OP, "--result", "unknown"];
    let all: [(&str, &[&str]); 7] = [
        ("goal edit", &["--title", "題"]),
        ("goal start", &[]),
        ("goal require", &["--criterion", OP, "--child", &child]),
        ("goal assess", assess),
        ("goal abandon", &["--reason", "理由"]),
        ("goal reopen", &["--reason", "理由"]),
        ("history", &[]),
    ];
    let codex = place.with(&[("WMH_FOR", "ai:codex")]);
    let check = || {
        always_withheld(&place, &agent, &goal, &all);
        for (version, expect) in [("", "1"), ("", "99"), ("@1", "1"), ("@9", "99")] {
            let on = format!("{goal}{version}");
            let args = [on.as_str(), "--as", &agent, "--expect", expect];
            let error = codex.refused("goal achieve", &args, None, "withheld");
            assert_eq!(error["refs"], json!([goal]));
        }
    };
    check();
    human.ok("goal start", &[&goal, "--as", &person], None);
    check();
}

/// WMH-33。達成を任されたエージェントの注記も、会話の値を持つ
#[test]
fn wmh_33_the_note_of_an_achievement_is_hidden_alone() {
    let (place, person, agent) = team();
    let human = place.with(&HUMAN);
    let me = ["--as", person.as_str()];
    let input = json!({"title": "目標", "assignee": agent, "criteria": [{"text": "条件"}]});
    let goal = human.make("goal add", &me, input);
    human.ok("goal start", &[&goal, "--as", &person], None);
    let args = [&goal, "--as", &person, "--right", "achieve", "--to", &agent];
    human.ok("grant give", &args, None);
    let read = |env: &[(&str, &str)]| show(&place, env, &[&goal])[0].take();
    let id = read(&CLAUDE)["detail"]["criteria"][0]["id"].take();
    let input = json!({"criterion": id, "result": "met", "evidence": ["git:abcdef0@abcdef0:a.md"]});
    let claude = place.with(&CLAUDE);
    claude.ok(
        "goal assess",
        &[&goal, "--as", &agent],
        Some(&input.to_string()),
    );
    fs::write(
        place.dir.join("ai.jsonl"),
        json!({"ai": no_codex()}).to_string() + "\n",
    )
    .unwrap();
    let rev = read(&CLAUDE)["rev"].to_string();
    let args = [
        goal.as_str(),
        "--as",
        &agent,
        "--expect",
        &rev,
        "--note",
        "預かった注記",
    ];
    claude
        .set("WMH_AI", "@ai.jsonl")
        .ok("goal achieve", &args, None);
    assert_eq!(
        read(&CLAUDE)["detail"]["achievement"]["note"],
        "預かった注記"
    );
    let codex = read(&[("WMH_FOR", "ai:codex")]);
    let own = &codex["detail"]["achievement"];
    assert_eq!(
        (&own["decided_by"], &own["note"]),
        (&json!(agent), &Value::Null)
    );
    assert_eq!(codex["hidden"], json!(["achievement"]));
}

// ---- 問い ----

/// 問いを、尋ね、直し、質問を返し、保留し、確定し、考え直し、取り下げるまで進める
#[test]
fn a_question_goes_from_open_to_withdrawn() {
    let (place, person, agent) = team();
    let (human, claude) = (place.with(&HUMAN), place.with(&CLAUDE));
    let run = |who: &str, op: &str, on: &str, more: &[&str], input: Value| {
        let (own, by) = if who == "human" {
            (&human, &person)
        } else {
            (&claude, &agent)
        };
        own.call(
            op,
            &[&[on, "--as", by], more].concat(),
            Some(&input.to_string()),
        )
    };
    let state = |own: &Value| {
        (
            own["data"]["items"][0]["state"].clone(),
            own["data"]["items"][0]["version"].clone(),
        )
    };
    let detail = |on: &str| show(&place, &CLAUDE, &[on])[0]["detail"].take();
    let path = "git:abcdef0@abcdef0:docs/a.md";

    let task = claude.make("task add", &["--as", &agent], json!({"title": "作業"}));
    let ask = json!({
        "kind": "decide", "to": person, "title": "題", "text": "本文", "summary": "要点",
        "options": [{"label": "一", "text": "一つ目の説明"}, {"label": "二"}],
        "recommended": 1, "recommended_reason": "推す理由", "targets": [path], "links": [task],
    });
    let question = claude.make("question ask", &["--as", &agent], ask);
    let shown = detail(&question);
    assert_eq!(
        shown["options"],
        json!([{"no": 1, "label": "一", "text": "一つ目の説明"}, {"no": 2, "label": "二"}])
    );
    assert_eq!(shown["targets"], json!([{"ref": path, "changed": null}]));
    assert_eq!(
        (
            &shown["requester"],
            &shown["links"],
            shown.get("group_title")
        ),
        (&json!(agent), &json!([task]), None)
    );

    // 番号の指すものが変わるので、推奨も渡し直す
    let options = json!({"options": [{"label": "二"}, {"label": "一"}]});
    let error = run("ai", "question edit", &question, &[], options.clone());
    assert_eq!(error["error"]["missing"][0]["field"], "recommended");
    let edited = run(
        "ai",
        "question edit",
        &question,
        &["--recommended", "2"],
        options,
    );
    assert_eq!(state(&edited), (json!("open"), json!(2)));
    assert_eq!(
        (
            &detail(&question)["recommended"],
            &detail(&format!("{question}@1"))["recommended"]
        ),
        (&json!(2), &json!(1))
    );

    // 質問返しと答えは、問いを終わらせない（WMH-14）
    run(
        "human",
        "question answer",
        &question,
        &["--kind", "counter", "--text", "何枚あるか"],
        json!({}),
    );
    let back = run(
        "ai",
        "question answer",
        &question,
        &["--kind", "answer", "--text", "34枚"],
        json!({"evidence": [path]}),
    );
    assert_eq!(state(&back).0, "open");
    let answers = detail(&question)["answers"].take();
    assert_eq!(
        (
            &answers[0]["kind"],
            &answers[0]["by"],
            answers[0].get("evidence")
        ),
        (&json!("counter"), &json!(person), None)
    );
    assert_eq!(
        (&answers[1]["evidence"], &answers[1]["question_version"]),
        (&json!([path]), &json!(2))
    );

    assert_eq!(
        state(&run(
            "human",
            "question defer",
            &question,
            &["--condition", "数えたら"],
            json!({})
        ))
        .0,
        "deferred"
    );
    assert_eq!(detail(&question)["deferred_until"], "数えたら");
    // 引数だけでも確定できる。更新番号は必ず要る（WMH-11）
    let lacking = run(
        "human",
        "question conclude",
        &question,
        &["--choice", "2"],
        json!({}),
    );
    assert_eq!(lacking["error"]["missing"][0]["field"], "expect");
    let rev = show(&place, &CLAUDE, &[&question])[0]["rev"].to_string();
    let args = [
        "--choice",
        "2",
        "--text",
        "一にする",
        "--scope",
        "今回だけ",
        "--expect",
        &rev,
    ];
    let done = run(
        "human",
        "question conclude",
        &question,
        &args,
        json!({"evidence": [path]}),
    );
    assert_eq!(state(&done).0, "resolved");
    let shown = detail(&question);
    let own = &shown["conclusion"];
    assert_eq!(
        (&own["choice"], &own["text"], &own["scope"]),
        (&json!(2), &json!("一にする"), &json!("今回だけ"))
    );
    assert_eq!(
        (&own["evidence"], &own["targets"], &own["on_behalf_of"]),
        (&json!([path]), &json!([path]), &Value::Null)
    );
    assert_eq!(
        (&own["decided_by"], &own["proxy"], &shown["deferred_until"]),
        (&json!(person), &Value::Null, &Value::Null)
    );

    // 考え直すと次の版になり、前の版の答えは残る。版の付いた対象は、今の版だけを受ける
    let first = format!("{question}@2");
    assert_eq!(
        state(&run(
            "human",
            "question reopen",
            &first,
            &["--reason", "見直す"],
            json!({})
        )),
        (json!("open"), json!(3))
    );
    assert_eq!(
        (
            &detail(&question)["conclusion"],
            &detail(&first)["conclusion"]["choice"]
        ),
        (&Value::Null, &json!(2))
    );
    // 版を指定すると、その版に届いた答えだけを示す
    let more = ["--kind", "answer", "--text", "次の答え"];
    run("ai", "question answer", &question, &more, json!({}));
    let told = |on: &str| {
        let all = detail(on)["answers"].take();
        let all = all.as_array().unwrap().iter();
        all.map(|own| own["question_version"].as_u64().unwrap())
            .collect::<Vec<_>>()
    };
    assert_eq!(told(&question), [2, 2, 3]);
    assert_eq!(
        [1, 2, 3].map(|no| told(&format!("{question}@{no}"))),
        [vec![], vec![2, 2], vec![3]]
    );
    for (op, args) in [
        ("question edit", &["--title", "次の題"][..]),
        ("question answer", &["--kind", "answer", "--text", "答え"]),
        ("question withdraw", &["--reason", "理由"]),
    ] {
        assert_eq!(
            run("ai", op, &first, args, json!({}))["error"]["code"],
            "conflict",
            "{op}"
        );
    }
    let rev = show(&place, &CLAUDE, &[&question])[0]["rev"].to_string();
    let args = ["--choice", "1", "--expect", &rev];
    assert_eq!(
        run("human", "question conclude", &first, &args, json!({}))["error"]["code"],
        "conflict"
    );
    assert_eq!(
        state(&run(
            "ai",
            "question withdraw",
            &question,
            &["--reason", "やめる"],
            json!({})
        ))
        .0,
        "withdrawn"
    );

    let after = human.ok("history", &[&question, "--as", &person], None);
    let events = after["data"]["events"].as_array().unwrap().iter();
    let told: Vec<Value> = events
        .map(|own| json!([own["type"], own["to"], own["reason"]]))
        .collect();
    assert_eq!(
        json!(told),
        json!([
            ["created", "open", null],
            ["version", "2", null],
            ["answer", null, null],
            ["answer", null, null],
            ["state", "deferred", null],
            ["state", "resolved", null],
            ["version", "3", "見直す"],
            ["state", "open", "見直す"],
            ["answer", null, null],
            ["state", "withdrawn", "やめる"],
        ])
    );
}

/// 項目の形は、中に並べたものまで確かめ、渡された文字を返さない
#[test]
fn wrong_questions_are_refused_without_echoing_them() {
    let (place, person, agent) = team();
    let claude = place.with(&CLAUDE);
    let ask = |more: Value| {
        let mut own = json!({"kind": "decide", "to": person, "title": "題", "text": "本文"});
        own.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        own
    };
    let question = claude.make(
        "question ask",
        &["--as", &agent],
        ask(json!({"options": [{"label": "一"}]})),
    );
    let one = |more: Value| {
        let mut own = json!({"question": question, "expect": 1, "choice": 1});
        own.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        json!({"items": [own]})
    };
    let refused = |op: &str, args: &[&str], input: &Value| {
        let args = [args, &["--as", &person]].concat();
        let error =
            place
                .with(&HUMAN)
                .refused(op, &args, Some(&input.to_string()), "invalid_input");
        assert!(!error.to_string().contains('秘'), "{error}");
        error
    };
    for input in [
        json!({"title": "題", "text": "本文"}),
        ask(json!({"kind": "秘"})),
        ask(json!({"to": "wmh:task/01QAP8QZ00YYPN7BZNJT28ZW04"})),
        ask(json!({"options": ["秘"]})),
        ask(json!({"options": [{"label": "一", "秘": 1}]})),
        ask(json!({"options": [{"text": "一"}]})),
        ask(json!({"recommended": 1})),
        ask(json!({"recommended": "1"})),
        ask(json!({"recommended": -1})),
        ask(json!({"links": ["wmh:doc/01QAP8QZ00YYPN7BZNJT28ZW04"]})),
        ask(json!({"conclusion": {"text": "決めた", "秘": 1}})),
        ask(json!({"conclusion": {}})),
        ask(json!({"group_title": "秘"})),
        json!({"questions": []}),
        json!({"questions": [ask(json!({}))], "title": "秘"}),
        json!({"questions": [ask(json!({"秘": 1}))]}),
        json!({"questions": [ask(json!({})), ask(json!({}))]}),
    ] {
        refused("question ask", &[], &input);
    }
    for (args, input) in [
        (&[][..], json!({})),
        (&[], json!({"items": []})),
        (&[], json!({"items": [{"expect": 1, "choice": 1}]})),
        (&[], one(json!({"秘": 1}))),
        (&[], one(json!({"expect": "1"}))),
        (&[], one(json!({"question": "秘"}))),
        (&[], one(json!({"choice": 9}))),
        (&[], json!({"items": [{"question": question, "choice": 1}]})),
        (&["--expect", "1"], one(json!({}))),
        (&["--choice", "1"], one(json!({}))),
        (&[&question], one(json!({}))),
        (&[&question, "--expect", "1", "--choice", "秘"], json!({})),
        (&[&question, "--expect", "1"], json!({})),
    ] {
        refused("question conclude", args, &input);
    }
    refused("question answer", &[&question], &json!({"text": "答え"}));
    refused(
        "question answer",
        &[&question],
        &json!({"kind": "answer", "text": " "}),
    );
    refused("question defer", &[&question], &json!({}));
}

/// まとめての確定では、問いごとの更新番号と版を確かめ、一つでも合わなければ、どれも確定しない（WMH-11、12）
#[test]
fn questions_are_concluded_together_or_not_at_all() {
    let (place, person, agent) = team();
    let ask = |title: &str| json!({"kind": "decide", "to": person, "title": title, "text": "本文", "options": [{"label": "一"}]});
    let input = json!({"group_title": "組の題", "questions": [ask("一つ目"), ask("二つ目")]});
    let made = place
        .with(&CLAUDE)
        .ok("question ask", &["--as", &agent], Some(&input.to_string()));
    let on = |no: usize| {
        let own = made["data"]["items"][no]["ref"].as_str().unwrap();
        own.split('@').next().unwrap().to_owned()
    };
    let (one, two) = (on(0), on(1));
    let shown = show(&place, &CLAUDE, &[&one, &two]);
    assert_eq!(
        (
            &shown[0]["detail"]["group_title"],
            &shown[0]["detail"]["group"]
        ),
        (&json!("組の題"), &shown[1]["detail"]["group"])
    );
    let human = place.with(&HUMAN);
    let conclude = |items: Value, more: &[&str]| {
        let args = [&["--as", person.as_str()], more].concat();
        human.call(
            "question conclude",
            &args,
            Some(&json!({"items": items}).to_string()),
        )
    };
    let item = |on: &str, expect: u32| json!({"question": on, "expect": expect, "choice": 1});
    // 古い番号も、違う版の参照も、同じに断る
    for wrong in [item(&two, 9), item(&format!("{two}@2"), 1)] {
        let refused = conclude(json!([item(&one, 1), wrong]), &[]);
        assert_eq!(
            (&refused["error"]["code"], &refused["error"]["refs"][0]),
            (&json!("conflict"), &json!(two))
        );
    }
    let states = || {
        let own = show(&place, &CLAUDE, &[&one, &two]);
        [own[0]["state"].clone(), own[1]["state"].clone()]
    };
    let both = json!([item(&format!("{one}@1"), 1), item(&two, 1)]);
    assert_eq!(
        conclude(both.clone(), &["--dry-run"])["data"]["items"][1]["state"],
        "resolved"
    );
    assert_eq!(states(), ["open", "open"]);
    let done = conclude(both.clone(), &["--op", OP]);
    assert_eq!(done["data"]["items"].as_array().unwrap().len(), 2, "{done}");
    assert_eq!(states(), ["resolved", "resolved"]);
    // WMH-10
    assert_eq!(conclude(both, &["--op", OP]), done);
}

/// WMH-17。問いに結んだもの、答え、確定した答え、組の題は、送れるものだけを見せる
#[test]
fn wmh_17_a_question_shows_only_what_the_reader_may_know() {
    let (place, person, agent) = team();
    let (human, claude) = (place.with(&HUMAN), place.with(&CLAUDE));
    let me = ["--as", person.as_str()];
    let open = json!({"all": "allow"});
    let goal = human.make("goal add", &me, json!({"title": "目標", "ai": open}));
    let task = human.make("task add", &me, ready_task(open.clone()));
    let ask = |title: &str| {
        json!({
            "kind": "decide", "to": person, "title": title, "text": "本文", "ai": open,
            "links": [goal, task], "targets": [format!("{task}@1")],
            "options": [{"label": "一"}, {"label": "二"}],
        })
    };
    let input =
        json!({"group_title": "預かった組の題", "questions": [ask("一つ目"), ask("二つ目")]});
    let made = claude.ok("question ask", &["--as", &agent], Some(&input.to_string()));
    let on = |no: usize| {
        let own = made["data"]["items"][no]["ref"].as_str().unwrap();
        own.split('@').next().unwrap().to_owned()
    };
    let (question, other) = (on(0), on(1));
    let codex = || {
        let own = place
            .with(&[("WMH_FOR", "ai:codex")])
            .ok("show", &[&question], None);
        own["data"]["items"][0].clone()
    };
    let shown = codex();
    assert_eq!(
        (&shown["detail"]["group_title"], shown.get("hidden")),
        (&json!("預かった組の題"), None)
    );

    // 組の、ほかの問いか、結んだ相手だけを厳しくする
    let close = |on: &str| {
        let args = [on, "--as", &person, "--linked", "no"];
        human.ok(
            "visibility",
            &args,
            Some(&json!({"ai": no_codex()}).to_string()),
        );
    };
    close(&other);
    let shown = codex();
    assert_eq!(
        (&shown["detail"]["group_title"], &shown["hidden"]),
        (&Value::Null, &json!(["group_title"]))
    );
    close(&task);
    let shown = codex();
    assert_eq!(
        (&shown["detail"]["links"], &shown["detail"]["targets"]),
        (&json!([goal]), &json!([]))
    );
    assert!(!shown.to_string().contains(&task));

    // 会話の中で書いた答えは、答えだけが、会話の値を持つ（WMH-33）
    fs::write(
        place.dir.join("ai.jsonl"),
        json!({"ai": no_codex()}).to_string() + "\n",
    )
    .unwrap();
    let talk = claude.clone().set("WMH_AI", "@ai.jsonl");
    let args = [
        &question,
        "--as",
        &agent,
        "--kind",
        "answer",
        "--text",
        "預かった答え",
    ];
    talk.ok("question answer", &args, None);
    let args = [
        &question,
        "--as",
        &agent,
        "--kind",
        "answer",
        "--text",
        "開いた答え",
    ];
    claude.ok(
        "question answer",
        &args,
        Some(&json!({"evidence": [format!("{other}@1")]}).to_string()),
    );
    let shown = codex();
    let answers = shown["detail"]["answers"].as_array().unwrap();
    assert_eq!(
        (
            answers.len(),
            &answers[0]["text"],
            answers[0].get("evidence")
        ),
        (1, &json!("開いた答え"), None)
    );
    // 保留の条件も同じ
    let proxied = [
        "--as",
        &agent,
        "--decided-by",
        &person,
        "--source",
        "acz:thread/01QAP30VM0P3WHJWZ8S2GTZJ0Y#turn=3",
    ];
    let args = [
        &[question.as_str(), "--condition", "預かった条件"][..],
        &proxied,
    ]
    .concat();
    talk.ok("question defer", &args, None);
    let shown = codex();
    assert_eq!(
        (&shown["state"], &shown["detail"]["deferred_until"]),
        (&json!("deferred"), &Value::Null)
    );
    assert!(
        shown["hidden"]
            .as_array()
            .unwrap()
            .contains(&json!("deferred_until"))
    );
    let own = show(&place, &CLAUDE, &[&question])[0]["detail"].take();
    assert_eq!(own["deferred_until"], "預かった条件");
    let rev = shown["rev"].to_string();
    let args = [
        &question,
        "--as",
        &agent,
        "--decided-by",
        &person,
        "--source",
        "acz:thread/01QAP30VM0P3WHJWZ8S2GTZJ0Y#turn=3",
        "--expect",
        &rev,
        "--choice",
        "2",
        "--text",
        "預かった決定",
        "--scope",
        "預かった範囲",
        "--for-old-target",
    ];
    let args = args.map(|own: &str| own);
    talk.ok(
        "question conclude",
        &args,
        Some(&json!({"evidence": [format!("{other}@1")]}).to_string()),
    );
    let shown = codex();
    let own = &shown["detail"]["conclusion"];
    assert_eq!(
        (
            &own["text"],
            &own["scope"],
            &own["evidence"],
            &own["targets"]
        ),
        (&Value::Null, &Value::Null, &json!([]), &json!([]))
    );
    // 番号だけでも、決めたことが分かる
    assert_eq!(own["choice"], Value::Null);
    assert_eq!(
        show(&place, &CLAUDE, &[&question])[0]["detail"]["conclusion"]["choice"],
        2
    );
    assert_eq!(
        (&own["decided_by"], &own["proxy"]),
        (&json!(person), &json!("unreviewed"))
    );
    assert_eq!(
        shown["hidden"],
        json!(["targets", "links", "answers", "conclusion", "group_title"])
    );
    assert!(!shown.to_string().contains("預かった"));
    let own = show(&place, &CLAUDE, &[&question])[0]["detail"].take();
    assert_eq!(
        (&own["conclusion"]["text"], &own["answers"][0]["text"]),
        (&json!("預かった決定"), &json!("預かった答え"))
    );
    let told = place
        .with(&[("WMH_FOR", "ai:codex")])
        .ok("history", &[&question], None);
    assert!(!told.to_string().contains("預かった"));
}

/// WMH-17。送れない問いへの操作は、どれも同じに断る。まとめての確定でも、どの問いかだけを示す
#[test]
fn wmh_17_refusals_on_a_withheld_question_are_all_alike() {
    let (place, person, agent) = team();
    let human = place.with(&HUMAN);
    let input =
        json!({"kind": "decide", "to": person, "title": "題", "text": "本文", "ai": no_codex()});
    let question = human.make("question ask", &["--as", &person], input);
    let reason: &[&str] = &["--reason", "理由"];
    always_withheld(
        &place,
        &agent,
        &question,
        &[
            ("question edit", &["--title", "題"]),
            ("question answer", &["--kind", "answer", "--text", "答え"]),
            ("question defer", &["--condition", "条件"]),
            ("question withdraw", reason),
            ("question reopen", reason),
            ("history", &[]),
        ],
    );
    let codex = place.with(&[("WMH_FOR", "ai:codex")]);
    let mut answers = Vec::new();
    for (version, expect) in [("", 1), ("", 99), ("@1", 1), ("@9", 99)] {
        let on = format!("{question}{version}");
        let args = [
            on.as_str(),
            "--as",
            &agent,
            "--expect",
            &expect.to_string(),
            "--choice",
            "7",
        ];
        answers.push(codex.refused("question conclude", &args, None, "withheld"));
        let items = json!({"items": [{"question": on, "expect": expect, "choice": 7}]}).to_string();
        answers.push(codex.refused(
            "question conclude",
            &["--as", &agent],
            Some(&items),
            "withheld",
        ));
    }
    assert!(answers.iter().all(|own| *own == answers[0]), "{answers:#?}");
}

/// WMH-15。問いを待つTaskは、答えが出るまで始められない
#[test]
fn a_task_waits_for_an_answer() {
    let (place, person, agent) = team();
    let (human, claude) = (place.with(&HUMAN), place.with(&CLAUDE));
    let mut task = ready_task(json!({"all": "allow"}));
    task["assignee"] = agent.clone().into();
    let task = human.make("task add", &["--as", &person], task);
    let ask = json!({"kind": "decide", "to": person, "title": "題", "text": "本文", "ai": {"all": "allow"}, "links": [task]});
    let question = claude.make("question ask", &["--as", &agent], ask);
    claude.ok("task take", &[&task, "--as", &agent], None);
    let wait = ["--kind", "question", "--on", &question, "--blocks"];
    human.ok(
        "task wait",
        &[&[task.as_str(), "--as", &person], &wait[..]].concat(),
        None,
    );
    let waits = |env: &[(&str, &str)]| show(&place, env, &[&task])[0].take();
    let own = waits(&CLAUDE)["detail"]["waits"][0].take();
    assert_eq!(
        (&own["kind"], &own["on"], &own["cleared"]),
        (&json!("question"), &json!(question), &json!(false))
    );
    let start = [task.as_str(), "--as", &agent];
    let error = claude.refused("run start", &start, None, "blocked");
    assert_eq!(
        (&error["refs"], &error["rule"]),
        (&json!([question]), &json!("WMH-15"))
    );
    let notes = claude.ok("task check", &[&task], None);
    assert!(notes["data"]["notes"].to_string().contains("question_open"));

    // 送れない問いを待っていることは、どの問いかも、答えが出たかも示さない（WMH-17）
    let args = [&question, "--as", &person, "--linked", "no"];
    human.ok(
        "visibility",
        &args,
        Some(&json!({"ai": no_codex()}).to_string()),
    );
    let codex = [("WMH_FOR", "ai:codex")];
    let own = waits(&codex);
    assert_eq!(
        (&own["detail"]["waits"], &own["hidden"]),
        (&json!([]), &json!(["waits"]))
    );
    let refused = place
        .with(&codex)
        .refused("run start", &start, None, "blocked");
    assert_eq!(refused["refs"], json!([]));
    let notes = place.with(&codex).ok("task check", &[&task], None);
    assert!(!notes.to_string().contains("question_open"));

    let args = [
        &question,
        "--as",
        &person,
        "--expect",
        "2",
        "--text",
        "進めてよい",
    ];
    human.ok("question conclude", &args, None);
    assert_eq!(waits(&CLAUDE)["detail"]["waits"][0]["cleared"], true);
    claude.ok("run start", &start, None);
}

/// WMH-17、34。組の題は、組のどの問いの値にも従うので、題を返したら、そのどれもを会話の値に残す
#[test]
fn wmh_34_a_group_title_leaves_the_values_of_the_whole_group() {
    let (place, person, agent) = team();
    let (human, claude) = (place.with(&HUMAN), place.with(&CLAUDE));
    let ask = |title: &str| json!({"kind": "decide", "to": person, "title": title, "text": "本文", "ai": {"all": "allow"}});
    let input = json!({"group_title": "組の題", "questions": [ask("一つ目"), ask("二つ目")]});
    let made = claude.ok("question ask", &["--as", &agent], Some(&input.to_string()));
    let on = |no: usize| {
        made["data"]["items"][no]["ref"]
            .as_str()
            .unwrap()
            .split('@')
            .next()
            .unwrap()
            .to_owned()
    };
    let (first, second) = (on(0), on(1));
    human.ok(
        "visibility",
        &[&second, "--as", &person],
        Some(&json!({"ai": no_codex()}).to_string()),
    );

    let file = place.dir.join("ai.jsonl");
    let open = json!({"all": "allow", "except": {}});
    let line = json!({"ai": open}).to_string() + "\n";
    let talk = claude.clone().set("WMH_AI", "@ai.jsonl");
    let read = |op: &str| {
        fs::write(&file, &line).unwrap();
        let shown = talk.ok(op, &[&first], None)["data"]["items"][0].take();
        let lines = fs::read_to_string(&file).unwrap();
        let lines = lines
            .lines()
            .skip(1)
            .map(|own| serde_json::from_str(own).unwrap());
        (shown, lines.collect::<Vec<Value>>())
    };
    let (shown, lines) = read("show");
    assert_eq!(
        (&shown["ai"], &shown["detail"]["group_title"]),
        (&open, &json!("組の題"))
    );
    let now = format!("{first}@1");
    assert_eq!(
        lines,
        [
            json!({"ref": now, "ai": open}),
            json!({"ref": now, "ai": no_codex()})
        ]
    );
    // 題を返さなければ、残さない
    assert_eq!(read("resolve").1, [json!({"ref": now, "ai": open})]);
    // 続きを書くと、会話の値になる（WMH-33）
    read("show");
    let next = talk.make("task add", &["--as", &agent], json!({"title": "次の作業"}));
    assert_eq!(show(&place, &CLAUDE, &[&next])[0]["ai"], no_codex());
    // ファイルがなければ、制限のある内容だと知らせる
    let told = claude.ok("show", &[&first], None);
    assert_eq!(codes(&told), ["cite_source"]);
    // 書けなければ、返さない
    fs::write(&file, "壊れた\n").unwrap();
    let refused = talk.ok("show", &[&first], None);
    assert!(!refused.to_string().contains("組の題"), "{refused}");
}

/// WMH-25。代理の評価には、誰が記録し、本人が確かめたかを付ける
#[test]
fn wmh_25_a_proxied_assessment_names_its_recorder() {
    let (place, person, agent) = team();
    let human = place.with(&HUMAN);
    let me = ["--as", person.as_str()];
    let input =
        json!({"title": "目標", "assignee": person, "criteria": [{"text": "一"}, {"text": "二"}]});
    let goal = human.make("goal add", &me, input);
    human.ok("goal start", &[&goal, "--as", &person], None);
    let read = || show(&place, &CLAUDE, &[&goal])[0]["detail"]["criteria"].take();
    let ids = [0, 1].map(|no| read()[no]["id"].as_str().unwrap().to_owned());
    let assess = |id: &str| {
        [
            goal.clone(),
            "--criterion".into(),
            id.into(),
            "--result".into(),
            "unmet".into(),
        ]
    };
    let [own, proxied] = ids.each_ref().map(|id| assess(id));
    let own: Vec<&str> = own.iter().map(String::as_str).chain(me).collect();
    human.ok("goal assess", &own, None);
    let by = [
        "--as",
        &agent,
        "--decided-by",
        &person,
        "--source",
        "acz:thread/01QAP30VM0P3WHJWZ8S2GTZJ0Y#turn=3",
        "--op",
        OP,
    ];
    let proxied: Vec<&str> = proxied.iter().map(String::as_str).chain(by).collect();
    place.with(&CLAUDE).ok("goal assess", &proxied, None);
    let shown = read();
    for key in ["recorded_by", "proxy", "op"] {
        assert_eq!(shown[0].get(key), None, "{key}");
    }
    let own = &shown[1];
    assert_eq!(
        (&own["assessed_by"], &own["recorded_by"]),
        (&json!(person), &json!(agent))
    );
    assert_eq!(
        (&own["proxy"], &own["op"]),
        (&json!("unreviewed"), &json!(OP))
    );
}

/// 足りないものは、項目の名前で示す
#[test]
fn what_is_left_out_is_named() {
    let (place, person, _) = team();
    let human = place.with(&HUMAN);
    let me = ["--as", person.as_str()];
    for op in [
        "goal achieve",
        "question conclude",
        "task ready",
        "run report",
        "visibility",
    ] {
        let error = human.refused(op, &me, None, "invalid_input");
        assert_eq!(error["missing"][0]["field"], "target", "{op}: {error}");
    }
    for op in ["show", "resolve", "history", "task check", "backup verify"] {
        let error = human.refused(op, &[], None, "invalid_input");
        assert_eq!(error["missing"][0]["field"], "target", "{op}: {error}");
    }

    // 古い版を付けた参照でも、必ず要る更新番号がなければ、それを示す。省ける操作では、古い版なので断る
    let input = json!({"title": "目標", "assignee": person, "criteria": [{"text": "条件"}]});
    let goal = human.make("goal add", &me, input);
    human.ok("goal start", &[&goal, "--as", &person], None);
    human.ok(
        "goal edit",
        &[&goal, "--as", &person, "--outcome", "次"],
        None,
    );
    let mut input = ready_task(json!({"all": "allow"}));
    input["start"] = true.into();
    let task = human.make("task add", &me, input);
    human.ok(
        "task edit",
        &[&task, "--as", &person, "--purpose", "次"],
        None,
    );
    let args = [&[task.as_str()][..], &me, &REPORT].concat();
    let report = human.ok("run report", &args, None);
    let report = report["data"]["items"][1]["ref"].as_str().unwrap();
    let ask = json!({"kind": "decide", "to": person, "title": "題", "text": "本文"});
    let question = human.make("question ask", &me, ask);
    human.ok(
        "question edit",
        &[&question, "--as", &person, "--text", "次"],
        None,
    );
    let [goal, task, question] = [goal, task, question].map(|own| format!("{own}@1"));
    for (op, on, more) in [
        ("goal achieve", &goal, &[][..]),
        ("task accept", &task, &["--report", report]),
        ("task return", &task, &["--reason", "理由"]),
        ("question conclude", &question, &["--text", "答え"]),
    ] {
        let args = [&[on.as_str()][..], &me, more].concat();
        let error = human.refused(op, &args, None, "invalid_input");
        assert_eq!(error["missing"][0]["field"], "expect", "{op}: {error}");
        let args = [&args[..], &["--expect", "2"]].concat();
        human.refused(op, &args, None, "conflict");
    }
    let items = json!({"items": [{"question": question, "text": "答え"}]}).to_string();
    let error = human.refused("question conclude", &me, Some(&items), "invalid_input");
    assert_eq!(error["missing"][0]["field"], "expect");
    human.refused(
        "goal edit",
        &[&goal, "--as", &person, "--title", "題"],
        None,
        "conflict",
    );
}

/// 履歴では、依存と内容の元を、親や参照と見分けられる。送れない相手は伏せる（WMH-17）
#[test]
fn history_tells_dependencies_and_origins_apart() {
    let (place, person, _) = team();
    let human = place.with(&HUMAN);
    let me = ["--as", person.as_str()];
    let open = json!({"all": "allow"});
    let [task, before, origin] = ["作業", "先の作業", "元の作業"]
        .map(|title| human.make("task add", &me, json!({"title": title, "ai": open})));
    let depend = [&task, "--as", &person, "--on", &before, "--kind", "done"];
    human.ok("task depend", &depend, None);
    let input = json!({"purpose": "目的", "derived_from": [origin]}).to_string();
    human.ok("task edit", &[&task, "--as", &person], Some(&input));
    let links = |env: &[(&str, &str)]| {
        let own = place.with(env).ok("history", &[&task], None);
        let events = own["data"]["events"].as_array().unwrap().iter();
        let events = events.filter(|own| own["type"] == "link");
        let part = |own: &Value| json!([own["field"], own["to"], own["hidden"]]);
        json!(events.map(part).collect::<Vec<_>>())
    };
    let from = json!(["derived_from", origin, null]);
    assert_eq!(links(&CLAUDE), json!([["dependency", before, null], from]));
    let args = [&before, "--as", &person, "--linked", "no"];
    human.ok(
        "visibility",
        &args,
        Some(&json!({"ai": no_codex()}).to_string()),
    );
    let codex = links(&[("WMH_FOR", "ai:codex")]);
    assert_eq!(codex, json!([["dependency", null, ["to"]], from]));
}

// ---- 成果物と文書 ----

fn first(own: &Value) -> &Value {
    &own["data"]["items"][0]
}

/// 登録し、版を足し、状態だけを変え、前の版の取り込みを記録する（WMH-13、16）
#[test]
fn an_artifact_goes_from_added_to_integrated() {
    let (place, person, agent) = team();
    let claude = place.with(&CLAUDE);
    let me = ["--as", agent.as_str()];
    let path = "git:abcdef0@abcdef0:a.csv";
    let input = json!({"kind": "data", "title": "表", "summary": "要点", "place": "file:a.csv", "digest": "sha256:00", "made_from": [path]});
    let own = claude.make("artifact add", &me, input);
    let detail = |on: &str| show(&place, &CLAUDE, &[on])[0].take();
    let shown = detail(&own);
    assert_eq!(
        (&shown["summary"], &shown["state"]),
        (&json!("要点"), &json!("available"))
    );
    let part = &shown["detail"];
    assert_eq!(
        (&part["kind"], &part["digest"], &part["made_from"]),
        (&json!("data"), &json!("sha256:00"), &json!([path]))
    );

    let version = |args: &[&str], input: Value| {
        let done = claude.ok(
            "artifact version",
            &[&[own.as_str()][..], &me, args].concat(),
            Some(&input.to_string()),
        );
        (
            first(&done)["version"].clone(),
            first(&done)["state"].clone(),
        )
    };
    // 内容が同じなら、版は増えず、状態だけが変わる
    assert_eq!(
        version(
            &["--place", "file:a.csv", "--availability", "lost"],
            json!({})
        ),
        (json!(1), json!("lost"))
    );
    assert_eq!(
        version(
            &["--place", "file:b.csv"],
            json!({"made_from": [format!("{own}@1")]})
        ),
        (json!(2), json!("available"))
    );
    let (now, before) = (detail(&own), detail(&format!("{own}@1")));
    assert_eq!(
        (&now["detail"]["place"], &before["detail"]["place"]),
        (&json!("file:b.csv"), &json!("file:a.csv"))
    );
    assert_eq!(
        (&now["detail"]["digest"], &now["detail"]["made_from"]),
        (&Value::Null, &json!([format!("{own}@1")]))
    );

    // どの版を取り込んだかは、対象の版で示す。今の版でなくてよい
    let input = json!({"into": "本体 main", "as": path}).to_string();
    let old = format!("{own}@1");
    let done = claude.ok(
        "artifact integrated",
        &[&[old.as_str()][..], &me].concat(),
        Some(&input),
    );
    assert_eq!(codes(&done), ["not_accepted"]);
    let told = detail(&own)["detail"]["integrations"].take();
    assert_eq!(
        (
            &told[0]["version"],
            &told[0]["into"],
            &told[0]["as"],
            &told[0]["accepted"]
        ),
        (&json!(1), &json!("本体 main"), &json!(path), &json!(false))
    );
    let error = claude.refused(
        "artifact integrated",
        &[&[own.as_str()][..], &me].concat(),
        Some(&input),
        "invalid_input",
    );
    assert!(error["message"].as_str().unwrap().contains("版"));
    claude.refused(
        "artifact integrated",
        &[&[format!("{own}@9").as_str()][..], &me].concat(),
        Some(&input),
        "not_found",
    );
    // ほかの操作は、今の版だけを受ける（WMH-11）
    claude.refused(
        "artifact version",
        &[&[old.as_str()][..], &me, &["--place", "x"]].concat(),
        None,
        "conflict",
    );

    for (op, on, input) in [
        ("artifact add", None, json!({"title": "表"})),
        (
            "artifact add",
            None,
            json!({"title": "表", "kind": "data", "availability": "秘"}),
        ),
        (
            "artifact add",
            None,
            json!({"title": "表", "kind": "data", "made_from": ["秘"]}),
        ),
        ("artifact version", Some(&own), json!({"digest": "x"})),
        (
            "artifact version",
            Some(&own),
            json!({"place": "x", "title": "秘"}),
        ),
        ("artifact version", Some(&person), json!({"place": "x"})),
        ("artifact integrated", Some(&old), json!({"into": "本体"})),
        ("artifact integrated", Some(&old), json!({"as": path})),
    ] {
        let args: Vec<&str> = on.map(String::as_str).into_iter().chain(me).collect();
        let error = claude.refused(op, &args, Some(&input.to_string()), "invalid_input");
        assert!(!error.to_string().contains('秘'), "{op} {error}");
    }
}

/// WMH-1、13。報告に、前からある版、前からあるものの新しい版、新しい成果物を、一緒に挙げる
#[test]
fn a_report_registers_what_its_run_made() {
    let (place, _, agent) = team();
    let claude = place.with(&CLAUDE);
    let me = ["--as", agent.as_str()];
    let add = |title: &str| {
        claude.make(
            "artifact add",
            &me,
            json!({"title": title, "kind": "data", "place": "file:a"}),
        )
    };
    let (kept, grown) = (add("前からある表"), add("育てる表"));
    let mut input = ready_task(json!({"all": "allow"}));
    (input["requester"], input["start"]) = (agent.clone().into(), true.into());
    let task = claude.make("task add", &me, input);
    let report = |artifacts: Value| {
        let args = [
            &[task.as_str()][..],
            &me,
            &[
                "--result",
                "succeeded",
                "--summary",
                "要点",
                "--body",
                "本文",
            ],
        ]
        .concat();
        claude.call(
            "run report",
            &args,
            Some(&json!({"artifacts": artifacts}).to_string()),
        )
    };
    for wrong in [
        json!([{"ref": kept}]),
        json!([{"ref": format!("{kept}@1"), "place": "秘"}]),
        json!([{"artifact": grown, "kind": "秘", "place": "x"}]),
        json!([{"artifact": grown}]),
        json!([{"title": "新しい表", "place": "x"}]),
        json!([{"title": "新しい表", "kind": "data", "place": "x", "summary": "秘"}]),
        json!([{"artifact": grown, "place": "x"}, {"artifact": grown, "place": "y"}]),
        json!(["秘"]),
    ] {
        let error = report(wrong.clone());
        assert_eq!(error["error"]["code"], "invalid_input", "{wrong}: {error}");
        assert!(!error.to_string().contains('秘'));
    }
    let done = report(json!([
        {"ref": format!("{kept}@1")}, {"artifact": grown, "place": "file:b"},
        {"title": "新しい表", "kind": "data", "place": "file:c", "made_from": [format!("{kept}@1")], "availability": "unverified"},
    ]));
    let items = done["data"]["items"]
        .as_array()
        .unwrap_or_else(|| panic!("{done}"))
        .iter();
    let of = |kind: &str| {
        items
            .clone()
            .filter(|own| own["ref"].as_str().unwrap().starts_with(kind))
            .collect::<Vec<_>>()
    };
    let (made, reports) = (of("wmh:artifact/"), of("wmh:report/"));
    assert_eq!(
        made.iter()
            .map(|own| (&own["version"], &own["made"]))
            .collect::<Vec<_>>(),
        [(&json!(2), &json!(false)), (&json!(1), &json!(true))]
    );
    let new = made[1]["ref"].as_str().unwrap();
    let shown = show(&place, &CLAUDE, &[reports[0]["ref"].as_str().unwrap(), new]);
    assert_eq!(
        shown[0]["detail"]["artifacts"],
        json!([format!("{kept}@1"), format!("{grown}@2"), new])
    );
    assert_eq!(
        (&shown[1]["state"], &shown[1]["detail"]["made_by"]),
        (&json!("unverified"), &shown[0]["detail"]["run"])
    );
}

/// 文書を足し、直し、置き換える。前の版も開ける（WMH-11、13）
#[test]
fn a_document_is_revised_and_replaced() {
    let (place, person, agent) = team();
    let claude = place.with(&CLAUDE);
    let me = ["--as", agent.as_str()];
    let project = place.with(&HUMAN).make(
        "project add",
        &["--as", &person],
        json!({"title": "計画", "ai": {"all": "allow"}}),
    );
    let doc = claude.make(
        "doc add",
        &me,
        json!({"title": "検討", "body": "初めの本文", "projects": [project]}),
    );
    let next = claude.make(
        "doc add",
        &me,
        json!({"title": "次の検討", "body": "本文", "state": "current"}),
    );
    let ask = json!({"kind": "decide", "to": person, "title": "採るか", "text": "本文", "targets": [format!("{doc}@1")]});
    let question = claude.make("question ask", &me, ask);
    let detail = |on: &str| show(&place, &CLAUDE, &[on])[0].take();
    let revise = |on: &str, args: &[&str], input: Value| {
        claude.call(
            "doc revise",
            &[&[on][..], &me, args].concat(),
            Some(&input.to_string()),
        )
    };
    let part = |own: &Value| {
        json!([
            first(own)["version"],
            first(own)["state"],
            first(own)["rev"]
        ])
    };

    let lacking = revise(&doc, &["--body", "次"], json!({}));
    assert_eq!(
        (
            &lacking["error"]["code"],
            &lacking["error"]["missing"][0]["field"]
        ),
        (&json!("invalid_input"), &json!("expect"))
    );
    let done = revise(
        &doc,
        &[
            "--expect",
            "1",
            "--body",
            "次の本文",
            "--note",
            "直した",
            "--state",
            "current",
        ],
        json!({}),
    );
    assert_eq!(part(&done), json!([2, "current", 2]));
    assert_eq!(
        (&done["warnings"][0]["code"], &done["warnings"][0]["ref"]),
        (&json!("used_by"), &json!(format!("{question}@1")))
    );
    // 題とProjectだけなら、版は増えない
    assert_eq!(
        part(&revise(
            &doc,
            &["--expect", "2", "--title", "読み方の検討"],
            json!({"projects": []})
        )),
        json!([2, "current", 3])
    );
    let (now, before) = (detail(&doc), detail(&format!("{doc}@1")));
    assert_eq!(
        (
            &now["title"],
            &now["detail"]["body"],
            &now["detail"]["note"]
        ),
        (&json!("読み方の検討"), &json!("次の本文"), &json!("直した"))
    );
    assert_eq!(
        (
            &before["detail"]["body"],
            &before["detail"]["note"],
            &before["changed"]
        ),
        (&json!("初めの本文"), &Value::Null, &json!(true))
    );
    assert_eq!(
        (&now["detail"]["projects"], &now["detail"]["owner"]),
        (&json!([]), &json!(agent))
    );

    assert_eq!(
        revise(&doc, &["--expect", "2", "--title", "題"], json!({}))["error"]["code"],
        "conflict"
    );
    assert_eq!(
        revise(
            &format!("{doc}@1"),
            &["--expect", "3", "--title", "題"],
            json!({})
        )["error"]["code"],
        "conflict"
    );
    let done = revise(&doc, &["--expect", "3", "--replaced-by", &next], json!({}));
    assert_eq!(part(&done), json!([2, "replaced", 4]));
    assert_eq!(detail(&doc)["replaced_by"], json!(next));
    // WMH-5
    let error = revise(&next, &["--expect", "1", "--replaced-by", &doc], json!({}));
    assert_eq!(
        (&error["error"]["code"], &error["error"]["rule"]),
        (&json!("blocked"), &json!("WMH-5"))
    );

    for (op, args, input) in [
        ("doc add", vec![], json!({"title": "題"})),
        ("doc add", vec![], json!({"body": "本文"})),
        (
            "doc add",
            vec![],
            json!({"title": "題", "body": "本文", "state": "replaced"}),
        ),
        (
            "doc add",
            vec![],
            json!({"title": "題", "body": "本文", "state": "秘"}),
        ),
        (
            "doc add",
            vec![],
            json!({"title": "題", "body": "本文", "projects": [doc]}),
        ),
        (
            "doc revise",
            vec![doc.as_str(), "--expect", "4"],
            json!({"state": "current", "replaced_by": next}),
        ),
        (
            "doc revise",
            vec![doc.as_str(), "--expect", "4"],
            json!({"body": " "}),
        ),
        (
            "doc revise",
            vec![doc.as_str(), "--expect", "4"],
            json!({"external": "none"}),
        ),
        (
            "doc revise",
            vec![question.as_str(), "--expect", "1"],
            json!({"title": "題"}),
        ),
    ] {
        let error = claude.refused(
            op,
            &[&args[..], &me].concat(),
            Some(&input.to_string()),
            "invalid_input",
        );
        assert!(!error.to_string().contains('秘'), "{op} {error}");
    }
}

/// 本文をまとめて消した版は `lost` になり、題は返す。一部だけを消した版は、残りを返す
#[test]
fn an_emptied_body_is_told_as_lost() {
    let (place, person, agent) = team();
    let claude = place.with(&CLAUDE);
    let me = ["--as", agent.as_str()];
    let doc = claude.make("doc add", &me, json!({"title": "検討", "body": "消す本文"}));
    let args = [
        doc.as_str(),
        "--as",
        &agent,
        "--expect",
        "1",
        "--body",
        "消す本文と残り",
    ];
    claude.ok("doc revise", &args, None);
    let mut input = ready_task(json!({"all": "allow"}));
    (input["requester"], input["start"]) = (agent.clone().into(), true.into());
    let task = claude.make("task add", &me, input);
    let args = [
        &[task.as_str()][..],
        &me,
        &[
            "--result",
            "failed",
            "--summary",
            "要点",
            "--body",
            "報告の本文",
        ],
    ]
    .concat();
    let report = claude.ok("run report", &args, None);
    let report = report["data"]["items"][1]["ref"].as_str().unwrap();
    let (first, second) = (format!("{doc}@1"), format!("{doc}@2"));
    let read = |op: &str| {
        let own = claude.ok(op, &[&first, &second, &doc, report], None);
        let items = own["data"]["items"].as_array().unwrap().iter();
        items
            .map(|own| own["status"].as_str().unwrap().to_owned())
            .collect::<Vec<_>>()
    };
    // 書いた人が、消した印と同じ文字を書いただけなら、失われていない
    let input = json!({"title": "印の説明", "body": "［消去］"});
    let mark = claude.make("doc add", &me, input);
    assert_eq!(show(&place, &CLAUDE, &[&mark])[0]["status"], "ok");
    assert_eq!(read("show"), ["ok"; 4]);
    // 第2版は、一部だけが消える
    erase(&place, &person, "消す本文");
    erase(&place, &person, "報告の本文");
    assert_eq!(read("show"), ["lost", "ok", "ok", "lost"]);
    assert_eq!(read("resolve"), ["lost", "ok", "ok", "lost"]);
    let shown = show(&place, &CLAUDE, &[&first, &second]);
    assert_eq!(
        (&shown[0]["title"], shown[0].get("detail")),
        (&json!("検討"), None)
    );
    assert_eq!(shown[1]["detail"]["body"], "［消去］と残り");
}

/// WMH-17。文書と成果物に結んだもの、注記、作った元は、送れるものだけを見せる
#[test]
fn wmh_17_documents_and_artifacts_show_only_what_the_reader_may_know() {
    let (place, person, agent) = team();
    let (human, claude) = (place.with(&HUMAN), place.with(&CLAUDE));
    let me = ["--as", person.as_str()];
    let open = json!({"all": "allow"});
    let project = human.make("project add", &me, json!({"title": "計画", "ai": open}));
    let source = human.make(
        "doc add",
        &me,
        json!({"title": "元の文書", "body": "本文", "ai": open}),
    );
    let doc = claude.make(
        "doc add",
        &["--as", &agent],
        json!({"title": "検討", "body": "本文", "projects": [project]}),
    );
    let made = json!({"title": "図", "kind": "図", "place": "file:a", "made_from": [format!("{source}@1#sec=預かった見出し")]});
    let artifact = human.make("artifact add", &me, made);
    let integrated = json!({"into": "預かった取り込み先", "as": format!("{source}@1")}).to_string();
    human.ok(
        "artifact integrated",
        &[&format!("{artifact}@1"), "--as", &person],
        Some(&integrated),
    );
    fs::write(
        place.dir.join("ai.jsonl"),
        json!({"ai": no_codex()}).to_string() + "\n",
    )
    .unwrap();
    // 会話の中の注記は、注記だけが、会話の値を持つ。本文を変えなければ、履歴の理由になる（WMH-33）
    let talk = claude.clone().set("WMH_AI", "@ai.jsonl");
    let args = [
        &doc,
        "--as",
        &agent,
        "--expect",
        "1",
        "--state",
        "current",
        "--note",
        "預かった注記",
    ];
    talk.ok("doc revise", &args, None);
    let codex = place.with(&[("WMH_FOR", "ai:codex")]);
    let close = |on: &str| {
        let args = [on, "--as", &person, "--linked", "no"];
        human.ok(
            "visibility",
            &args,
            Some(&json!({"ai": no_codex()}).to_string()),
        )
    };
    close(&project);
    let shown = codex.ok("show", &[&doc], None);
    let own = first(&shown);
    assert_eq!(
        (&own["status"], &own["detail"]["projects"], &own["hidden"]),
        (&json!("ok"), &json!([]), &json!(["projects"]))
    );
    let history = codex.ok("history", &[&doc], None);
    assert!(!history.to_string().contains("預かった"), "{history}");
    // 会話の中で本文と注記を書くと、文書も厳しくなる。人が文書を緩めても、注記は会話の値のまま
    let args = [
        &doc,
        "--as",
        &agent,
        "--expect",
        "2",
        "--body",
        "次の本文",
        "--note",
        "預かった注記",
    ];
    talk.ok("doc revise", &args, None);
    assert_eq!(
        first(&codex.ok("show", &[&doc], None))["status"],
        "withheld"
    );
    human.ok(
        "visibility",
        &[&doc, "--as", &person],
        Some(&json!({"ai": open}).to_string()),
    );
    let shown = codex.ok("show", &[&doc], None);
    let own = &first(&shown)["detail"];
    assert_eq!(
        (&own["body"], &own["note"]),
        (&json!("次の本文"), &Value::Null)
    );
    assert_eq!(first(&shown)["hidden"], json!(["projects", "note"]));
    assert_eq!(
        show(&place, &CLAUDE, &[&doc])[0]["detail"]["note"],
        "預かった注記"
    );
    // 元の文書を厳しくすると、元にした成果物も厳しくなる（WMH-26、32）
    close(&source);
    assert_eq!(
        first(&codex.ok("show", &[&artifact], None))["status"],
        "withheld"
    );
    let shown = show(&place, &CLAUDE, &[&artifact]);
    assert_eq!(
        (
            &shown[0]["ai"],
            &shown[0]["detail"]["integrations"][0]["into"]
        ),
        (&no_codex(), &json!("預かった取り込み先"))
    );
}

/// どの種類にも結べ、外せる。もう結んであるものと、ないものは断る（WMH-8、11、17）
#[test]
fn links_are_added_and_removed() {
    let (place, person, agent) = team();
    let (human, claude) = (place.with(&HUMAN), place.with(&CLAUDE));
    let me = ["--as", person.as_str()];
    let open = json!({"all": "allow"});
    let doc = human.make(
        "doc add",
        &me,
        json!({"title": "検討", "body": "本文", "ai": open}),
    );
    let ask = json!({"kind": "decide", "to": person, "title": "題", "text": "本文", "ai": open, "conclusion": {"text": "決めた"}});
    let question = human.make("question ask", &me, ask);
    let task = human.make("task add", &me, ready_task(open.clone()));
    let link = |op: &str, on: &str, to: &str, role: &str| {
        human.call(op, &[on, "--as", &person, "--to", to, "--role", role], None)
    };
    let path = "git:abcdef0@abcdef0:docs/a.md";
    let pinned = format!("{doc}@1#sec=見出し");
    for to in [path, pinned.as_str()] {
        assert_eq!(
            first(&link("link add", &question, to, "reflected_in"))["made"],
            false
        );
    }
    assert_eq!(
        show(&place, &CLAUDE, &[&question])[0]["detail"]["reflected_in"],
        json!([path, pinned])
    );
    assert_eq!(
        link("link add", &question, path, "reflected_in")["error"]["code"],
        "blocked"
    );
    assert_eq!(
        first(&link("link add", &question, path, "related"))["rev"],
        4
    );
    assert_eq!(
        first(&link("link remove", &question, path, "reflected_in"))["rev"],
        5
    );
    assert_eq!(
        link("link remove", &question, path, "reflected_in")["error"]["code"],
        "blocked"
    );
    assert_eq!(
        show(&place, &CLAUDE, &[&question])[0]["detail"]["reflected_in"],
        json!([pinned])
    );
    for on in [&task, &doc] {
        assert_eq!(
            first(&link(
                "link add",
                on,
                "acz:thread/01QAP30VM0P3WHJWZ8S2GTZJ0Y#turn=3",
                "related"
            ))["ref"]
                .as_str()
                .unwrap()
                .split('@')
                .next()
                .unwrap(),
            on
        );
    }
    // 反映した場所は、後から変わらない形だけ
    for (on, to, role) in [
        (&question, doc.as_str(), "reflected_in"),
        (&question, "wmh:doc/秘", "related"),
        (&question, path, "秘"),
        (&person, path, "related"),
    ] {
        let error = link("link add", on, to, role);
        assert_eq!(error["error"]["code"], "invalid_input", "{error}");
        assert!(!error.to_string().contains('秘'));
    }
    for args in [&["--to", path][..], &["--role", "related"]] {
        human.refused(
            "link add",
            &[&[question.as_str()][..], &me, args].concat(),
            None,
            "invalid_input",
        );
    }
    // 結べるのは、公開範囲を厳しくできる人
    let args = [
        task.as_str(),
        "--as",
        &agent,
        "--to",
        path,
        "--role",
        "related",
    ];
    assert_eq!(
        claude.refused("link add", &args, None, "not_permitted")["rule"],
        "WMH-8"
    );
    // 相手を送れなければ、結ぶことも、結んであるかを知ることもできない
    let args = [&doc, "--as", &person, "--linked", "no"];
    human.ok(
        "visibility",
        &args,
        Some(&json!({"ai": no_codex()}).to_string()),
    );
    let codex = place.with(&[("WMH_FOR", "ai:codex")]);
    let shown = codex.ok("show", &[&question], None);
    assert_eq!(
        (
            &first(&shown)["detail"]["reflected_in"],
            &first(&shown)["hidden"]
        ),
        (&json!([]), &json!(["reflected_in"]))
    );
    for op in ["link add", "link remove"] {
        let args = [
            question.as_str(),
            "--as",
            &agent,
            "--to",
            &pinned,
            "--role",
            "reflected_in",
        ];
        codex.refused(op, &args, None, "withheld");
    }
}

/// WMH-17。送れない成果物と文書への操作は、どれも同じに断る
#[test]
fn wmh_17_refusals_on_withheld_documents_are_all_alike() {
    let (place, person, agent) = team();
    let human = place.with(&HUMAN);
    let me = ["--as", person.as_str()];
    let artifact = human.make(
        "artifact add",
        &me,
        json!({"title": "図", "kind": "図", "place": "x", "ai": no_codex()}),
    );
    let doc = human.make(
        "doc add",
        &me,
        json!({"title": "題", "body": "本文", "ai": no_codex()}),
    );
    let link: &[&str] = &["--to", "git:abcdef0@abcdef0:a.md", "--role", "related"];
    always_withheld(
        &place,
        &agent,
        &artifact,
        &[
            ("artifact version", &["--place", "y"]),
            ("link add", link),
            ("link remove", link),
            ("history", &[]),
        ],
    );
    always_withheld(
        &place,
        &agent,
        &doc,
        &[("link add", link), ("history", &[])],
    );
    let codex = place.with(&[("WMH_FOR", "ai:codex")]);
    let mut answers = Vec::new();
    for (version, expect) in [("", "1"), ("", "99"), ("@1", "1"), ("@9", "99")] {
        let args = [
            &format!("{doc}{version}"),
            "--as",
            &agent,
            "--expect",
            expect,
            "--title",
            "題",
        ];
        answers.push(codex.refused("doc revise", &args, None, "withheld"));
    }
    let input = json!({"into": "本体", "as": "git:abcdef0@abcdef0:a.md"}).to_string();
    let integrated = ["@1", "@9"].map(|version| {
        let args = [&format!("{artifact}{version}"), "--as", &agent];
        codex.refused("artifact integrated", &args, Some(&input), "withheld")
    });
    for (on, answers) in [(doc, answers), (artifact, integrated.into())] {
        assert!(answers.iter().all(|own| *own == answers[0]), "{answers:#?}");
        assert_eq!(answers[0]["refs"], json!([on]));
    }
}

// ---- 代理の記録の確認 ----

/// 参照に付けた版と箇所を、黙って捨てない。箇所を使わない項目では断る。版は、今の版なら通し、違えば
/// 読み直しを求める（WMH-11）
#[test]
fn wmh_11_versions_and_places_in_fields_are_not_dropped() {
    let (place, person, agent) = team();
    let (human, claude) = (place.with(&HUMAN), place.with(&CLAUDE));
    let me = ["--as", person.as_str()];
    let open = json!({"all": "allow"});
    let task = |title: &str| {
        let mut input = ready_task(open.clone());
        (input["title"], input["assignee"]) = (title.into(), json!(agent));
        human.make("task add", &me, input)
    };
    let (own, on) = (task("作業"), task("相手"));
    human.ok(
        "task edit",
        &[&on, "--as", &person, "--purpose", "次の目的"],
        None,
    );
    let goal = json!({"title": "目標", "outcome": "成果", "assignee": person, "criteria": [{"text": "条件"}]});
    let goal = human.make("goal add", &me, goal);
    human.ok("goal start", &[&goal, "--as", &person], None);
    let ask = json!({"kind": "decide", "to": person, "title": "問い", "text": "文"});
    let question = human.make("question ask", &me, ask);
    let doc = json!({"title": "文書", "body": "本文", "state": "current"});
    let [old, new] = [0, 1].map(|_| human.make("doc add", &me, doc.clone()));
    human.ok(
        "doc revise",
        &[&new, "--as", &person, "--expect", "1", "--body", "次の本文"],
        None,
    );
    let artifact = json!({"title": "成果物", "kind": "code", "place": "file:a"});
    let artifact = human.make("artifact add", &me, artifact);

    let with = |own: &str, more: &str| format!("{own}{more}");
    let call = |op: &str, target: Option<&str>, input: &Value| {
        let mut args = vec!["--dry-run"];
        args.extend(target);
        args.extend(["--expect", "1"].iter().filter(|_| op == "doc revise"));
        args.extend(me);
        human.call(op, &args, Some(&input.to_string()))
    };
    let parent = |to: String| json!({"parent": to});
    type Shape<'a> = &'a dyn Fn(String) -> Value;
    let new_task = |to: String| json!({"title": "題", "goals": [to]});
    let requires =
        |to: String| json!({"title": "題", "criteria": [{"text": "条件", "requires": [to]}]});
    let linked = |to: String| json!({"kind": "decide", "to": person, "title": "題", "text": "文", "links": [to]});
    let wait = |to: String| json!({"kind": "question", "on": to, "blocks": true});
    let depend = |to: String| json!({"on": to, "kind": "done"});
    let replaced = |to: String| json!({"replaced_by": to});
    let project = |to: String| json!({"title": "題", "projects": [to]});
    let requester = |to: String| json!({"title": "題", "requester": to});
    // 操作、対象、項目、相手、相手の今の版。版のない種類では0
    let all: [(&str, Option<&str>, Shape, &str, u32); 9] = [
        ("task edit", Some(&own), &parent, &on, 2),
        ("task add", None, &new_task, &goal, 1),
        ("goal add", None, &requires, &goal, 1),
        ("question ask", None, &linked, &on, 2),
        ("task wait", Some(&own), &wait, &question, 1),
        ("task depend", Some(&own), &depend, &on, 2),
        ("doc revise", Some(&old), &replaced, &new, 2),
        (
            "task add",
            None,
            &project,
            "wmh:project/01QAP8QZ00YYPN7BZNJT28ZW04",
            0,
        ),
        ("task add", None, &requester, &person, 0),
    ];
    for (op, target, shape, to, now) in all {
        let got = |more: &str| call(op, target, &shape(with(to, more)));
        assert_eq!(got("#line=5")["error"]["code"], "invalid_input", "{op}");
        if now == 0 {
            assert_eq!(got("@1")["error"]["code"], "invalid_input", "{op}");
            continue;
        }
        for more in ["".into(), format!("@{now}")] {
            let got = got(&more);
            assert_eq!(got["ok"], true, "{op} {more} {got}");
        }
        assert_eq!(
            got(&format!("@{now}#line=5"))["error"]["code"],
            "invalid_input",
            "{op}"
        );
        for wrong in [now - 1, now + 1].into_iter().filter(|own| *own > 0) {
            let error = got(&format!("@{wrong}"))["error"].take();
            assert_eq!(
                (&error["code"], &error["rule"]),
                (&json!("conflict"), &json!("WMH-11")),
                "{op}"
            );
            assert_eq!(error["refs"], json!([format!("{to}@{now}")]), "{op}");
        }
    }

    // 報告に挙げる成果物は、版まで。版の全体を挙げるので、箇所は付けられない
    let them = ["--as", agent.as_str()];
    claude.ok("task take", &[&[own.as_str()], &them[..]].concat(), None);
    let report = |artifact: Value| {
        let input = json!({"result": "succeeded", "summary": "要点", "body": "本文", "artifacts": [artifact]});
        let args = [&[own.as_str(), "--dry-run"], &them[..]].concat();
        claude.call("run report", &args, Some(&input.to_string()))
    };
    let listed = |more: &str| report(json!({"ref": with(&artifact, more)}));
    assert_eq!(listed("@1")["ok"], true);
    for wrong in ["@1#line=5", "", "#line=5"] {
        assert_eq!(listed(wrong)["error"]["code"], "invalid_input", "{wrong}");
    }
    let next = |more: &str| report(json!({"artifact": with(&artifact, more), "place": "file:b"}));
    assert_eq!(next("@1")["ok"], true);
    assert_eq!(next("@2")["error"]["code"], "conflict");
    assert_eq!(next("@1#line=5")["error"]["code"], "invalid_input");

    // WMH-17。送れない相手では、版が違うことを示さずに断る。違う版でも、今の版でも、同じ答えになる
    let shut = json!({"ai": no_codex()}).to_string();
    human.ok("visibility", &[&on, "--as", &person], Some(&shut));
    let codex = place.with(&[("WMH_FOR", "ai:codex")]);
    let answers = ["", "@1", "@2"].map(|more| {
        let input = depend(with(&on, more)).to_string();
        let args = [&[own.as_str(), "--dry-run"], &them[..]].concat();
        codex.refused("task depend", &args, Some(&input), "withheld")
    });
    assert!(answers.iter().all(|own| *own == answers[0]), "{answers:#?}");
}

/// WMH-25。後の判断で直してあれば、初めの代理の判断を認めなくても、直す操作を案内しない
#[test]
fn wmh_25_a_replaced_judgement_needs_no_repair() {
    let (place, person, agent) = team();
    let (human, claude) = (place.with(&HUMAN), place.with(&CLAUDE));
    let goal = json!({"title": "目標", "outcome": "成果", "assignee": person, "criteria": [{"text": "条件"}]});
    let goal = human.make("goal add", &["--as", &person], goal);
    human.ok("goal start", &[&goal, "--as", &person], None);
    let id =
        show(&place, &HUMAN, &[&goal, "--as", &person])[0]["detail"]["criteria"][0]["id"].take();
    let assess = |own: &Caller, by: &[&str], result: &str, evidence: Value| {
        let input = json!({"criterion": id, "result": result, "evidence": evidence}).to_string();
        own.ok(
            "goal assess",
            &[&[goal.as_str()], by].concat(),
            Some(&input),
        );
    };
    let source = "acz:thread/01QAP30VM0P3WHJWZ8S2GTZJ0Y#turn=3";
    let proxied = ["--as", &agent, "--decided-by", &person, "--source", source];
    let review = || {
        let [record] = &records(&place)[..] else {
            panic!()
        };
        let input = json!({"items": [{"record": record, "action": "cancel"}]}).to_string();
        let own = human.ok("review", &["--as", &person], Some(&input));
        (own["warnings"].clone(), goal_state(&place, &goal, &person))
    };
    assess(&claude, &proxied, "unmet", json!([]));
    assess(
        &human,
        &["--as", &person],
        "met",
        json!(["git:abcdef0@abcdef1:a.md"]),
    );
    let rev = show(&place, &HUMAN, &[&goal, "--as", &person])[0]["rev"].to_string();
    human.ok(
        "goal achieve",
        &[&goal, "--as", &person, "--expect", &rev],
        None,
    );
    assert_eq!(review(), (json!([]), "achieved".into()));

    // 直していなければ、案内する
    human.ok(
        "goal reopen",
        &[&goal, "--as", &person, "--reason", "見直す"],
        None,
    );
    assess(&claude, &proxied, "unmet", json!([]));
    let (told, _) = review();
    assert_eq!(
        (&told[0]["code"], &told[0]["next"]),
        (&json!("not_undone"), &json!(["goal assess"]))
    );
}

fn goal_state(place: &Place, goal: &str, person: &str) -> String {
    let own = show(place, &HUMAN, &[goal, "--as", person])[0]["state"].take();
    own.as_str().unwrap().into()
}

/// 番になった時刻は、最後の答えと、最後の評価の時刻。保留か達成から戻しても変わらない
#[test]
fn waiting_starts_from_the_last_answer_or_assessment() {
    let (place, person, _) = team();
    let own = place.with(&HUMAN);
    let me = ["--as", person.as_str()];
    let run = |op: &str, on: &str, args: &[&str], input: Value| {
        let rev = show(&place, &HUMAN, &[on, "--as", &person])[0]["rev"].to_string();
        let expect = ["--expect", rev.as_str()];
        own.ok(
            op,
            &[&[on], &me[..], &expect, args].concat(),
            Some(&input.to_string()),
        );
    };
    let since = |on: &str| {
        let got = own.ok("inbox", &me, None);
        let items = got["data"]["items"].as_array().unwrap();
        let found = items
            .iter()
            .find(|own| own["ref"] == format!("{on}@1"))
            .unwrap();
        (found["kind"].clone(), found["since"].clone())
    };
    let ask = json!({"kind": "fact", "title": "問い", "text": "文", "requester": person});
    let question = own.make("question ask", &me, ask);
    run(
        "question answer",
        &question,
        &["--kind", "answer", "--text", "答え"],
        json!({}),
    );
    let first = since(&question);
    assert_eq!(first.0, "question_judge");
    run(
        "question defer",
        &question,
        &["--condition", "後で"],
        json!({}),
    );
    run(
        "question reopen",
        &question,
        &["--reason", "戻す"],
        json!({}),
    );
    assert_eq!(since(&question), first);

    let goal = json!({"title": "目標", "outcome": "成果", "assignee": person, "criteria": [{"text": "条件"}]});
    let goal = own.make("goal add", &me, goal);
    run("goal start", &goal, &[], json!({}));
    let id =
        show(&place, &HUMAN, &[&goal, "--as", &person])[0]["detail"]["criteria"][0]["id"].take();
    let met = json!({"criterion": id, "result": "met", "evidence": ["git:abcdef0@abcdef1:a.md"]});
    run("goal assess", &goal, &[], met);
    let first = since(&goal);
    assert_eq!(first.0, "goal_judge");
    run("goal achieve", &goal, &[], json!({}));
    run("goal reopen", &goal, &["--reason", "見直す"], json!({}));
    assert_eq!(since(&goal), first);
}

/// `items` がないか、重なっているときの文は、並べるものの呼び名を、操作に合わせる
#[test]
fn refusals_about_items_name_what_was_listed() {
    let (place, person, _) = team();
    let human = place.with(&HUMAN);
    let record = json!({"record": OP, "action": "confirm"});
    let question = json!({"question": format!("wmh:question/{OP}"), "expect": 1, "text": "決めた"});
    for (op, item, name) in [
        ("review", record, "確かめる記録"),
        ("question conclude", question, "確定する問い"),
    ] {
        for (items, message) in [
            (json!([]), format!("{name}がない")),
            (
                json!([item, item]),
                format!("同じ{name}を、2回以上並べている"),
            ),
        ] {
            let input = json!({"items": items}).to_string();
            let error = human.refused(op, &["--as", &person], Some(&input), "invalid_input");
            assert_eq!(error["message"], message);
            let missing = &error["missing"][0];
            assert_eq!(missing["field"], "items");
            assert!(missing["message"].as_str().unwrap().starts_with(name));
        }
    }
}

/// WMH-25。代わりに記録したら、本人に確かめてもらうよう知らせる。記録を残さなければ、知らせない
#[test]
fn wmh_25_a_proxied_change_asks_for_review() {
    let (place, person, agent) = team();
    let (human, claude) = (place.with(&HUMAN), place.with(&CLAUDE));
    let task = |title: &str| {
        let mut input = ready_task(json!({"all": "allow"}));
        input["title"] = title.into();
        human.make("task add", &["--as", &person], input)
    };
    let (one, two) = (task("一つ目"), task("二つ目"));
    let source = "acz:thread/01QAP30VM0P3WHJWZ8S2GTZJ0Y#turn=3";
    let proxied = ["--as", &agent, "--decided-by", &person, "--source", source];
    let edit = |more: &[&str]| {
        let args = [&[one.as_str(), "--purpose", "次の目的"][..], &proxied, more].concat();
        claude.ok("task edit", &args, None)["warnings"].take()
    };
    let told = edit(&["--dry-run"]);
    let message = told[0]["message"].as_str().unwrap();
    // 変えた後の版を示す
    let row = |own: String| json!({"code": "proxy_unreviewed", "message": message, "ref": own});
    assert_eq!(told, json!([row(format!("{one}@2"))]));
    let (person_name, agent_name) = (
        show(&place, &HUMAN, &[&person, "--as", &person])[0]["title"].take(),
        show(&place, &HUMAN, &[&agent, "--as", &person])[0]["title"].take(),
    );
    for name in [&json!("一つ目"), &person_name, &agent_name] {
        assert!(!message.contains(name.as_str().unwrap()), "{message}");
    }
    assert_eq!(records(&place).len(), 0);
    // 試すときと同じに付く。同じ操作IDで送り直しても、同じ知らせを返す
    assert_eq!(edit(&["--op", OP]), told);
    assert_eq!(edit(&["--op", OP]), told);
    assert_eq!(records(&place).len(), 1);
    // 何も変わらなければ、記録も残さない
    assert_eq!(edit(&[]), json!([]));
    assert_eq!(edit(&["--dry-run"]), json!([]));
    assert_eq!(records(&place).len(), 1);

    // 記録を残した対象ごとに、一つずつ付ける。変わらなかった対象には、記録も知らせもない
    let shut = json!({"ai": no_codex()}).to_string();
    let three = task("三つ目");
    let close = |all: &[&str]| {
        let own = claude.ok("visibility", &[all, &proxied].concat(), Some(&shut));
        let mut all = own["warnings"].as_array().unwrap().clone();
        all.retain(|own| own["code"] == "proxy_unreviewed");
        Value::from(all)
    };
    let both = json!([row(format!("{one}@2")), row(format!("{two}@1"))]);
    assert_eq!(close(&[&one, &two]), both);
    assert_eq!(records(&place).len(), 3);
    assert_eq!(close(&[&one, &three]), json!([row(format!("{three}@1"))]));
    assert_eq!(records(&place).len(), 4);

    // 判断した人が操作する本人なら、代理ではない
    let own = ["--as", person.as_str(), "--decided-by", &person];
    let own = human.ok(
        "task edit",
        &[&[&two, "--title", "次の題"], &own[..]].concat(),
        None,
    );
    assert_eq!(own["warnings"], json!([]));
    assert_eq!(records(&place).len(), 4);
}

/// 代わりに記録した差し戻しは、報告を開いても、本人が確かめたかが分かる。本人の差し戻しには付かない
#[test]
fn wmh_25_a_proxied_return_shows_its_review() {
    let (place, person, agent) = team();
    let (human, claude) = (place.with(&HUMAN), place.with(&CLAUDE));
    let task = human.make(
        "task add",
        &["--as", &person],
        ready_task(json!({"all": "allow"})),
    );
    claude.ok("task take", &[&task, "--as", &agent], None);
    let hand_in = || {
        let input = json!({"result": "succeeded", "summary": "要点", "body": "本文"}).to_string();
        let own = claude.ok("run report", &[&task, "--as", &agent], Some(&input));
        let items = own["data"]["items"].as_array().unwrap().iter();
        let mut items = items.map(|own| own["ref"].as_str().unwrap());
        let own = items.find(|own| own.starts_with("wmh:report/"));
        own.unwrap().to_owned()
    };
    let send_back = |own: &Caller, by: &[&str]| {
        let rev = show(&place, &HUMAN, &[&task, "--as", &person])[0]["rev"].to_string();
        let args = [&task, "--expect", &rev, "--reason", "足りない"];
        own.ok("task return", &[&args[..], by].concat(), None);
    };
    let returned = |report: &str| {
        show(&place, &HUMAN, &[report, "--as", &person])[0]["detail"]["returned"].take()
    };
    let first = hand_in();
    let source = "acz:thread/01QAP30VM0P3WHJWZ8S2GTZJ0Y#turn=3";
    let proxied = ["--as", &agent, "--decided-by", &person, "--source", source];
    send_back(&claude, &proxied);
    assert_eq!(returned(&first)["proxy"], "unreviewed");
    let [record] = &records(&place)[..] else {
        panic!()
    };
    let input = json!({"items": [{"record": record, "action": "confirm"}]}).to_string();
    human.ok("review", &["--as", &person], Some(&input));
    assert_eq!(returned(&first)["proxy"], "confirmed");
    let second = hand_in();
    send_back(&human, &["--as", &person]);
    assert_eq!(returned(&second).get("proxy"), None);
}

/// WMH-25。まだ有効な判断は取り消す。ほかの判断は、印を付け、直す操作を知らせる
#[test]
fn wmh_25_a_person_reviews_what_was_recorded_for_them() {
    let (place, person, agent) = team();
    let (human, claude) = (place.with(&HUMAN), place.with(&CLAUDE));
    let source = "acz:thread/01QAP30VM0P3WHJWZ8S2GTZJ0Y#turn=3";
    let proxied = [
        "--as",
        agent.as_str(),
        "--decided-by",
        &person,
        "--source",
        source,
    ];
    let by = |op: &str, args: &[&str], input: Value| {
        claude.ok(op, &[args, &proxied].concat(), Some(&input.to_string()))
    };
    let review = |items: Value, more: &[&str]| {
        let args = [&["--as", person.as_str()], more].concat();
        human.call("review", &args, Some(&json!({"items": items}).to_string()))
    };
    let open = json!({"all": "allow"});
    let ask = json!({"kind": "decide", "to": person, "title": "題", "text": "本文", "ai": open});
    let question = human.make("question ask", &["--as", &person], ask);
    let task = human.make("task add", &["--as", &person], ready_task(open));
    by(
        "question conclude",
        &[&question, "--expect", "1", "--text", "決めた"],
        json!({}),
    );
    by("task edit", &[&task, "--purpose", "次の目的"], json!({}));
    by("task edit", &[&task, "--title", "次の題"], json!({}));
    let [concluded, purpose, title] = &records(&place)[..] else {
        panic!()
    };

    // 人が本人として行う。理由は、まだ有効な判断を取り消すときに要る
    let item =
        |record: &str, action: &str| json!({"record": record, "action": action, "reason": "違う"});
    let input = json!({"items": [item(concluded, "cancel")]}).to_string();
    let error = claude.refused("review", &["--as", &agent], Some(&input), "needs_person");
    assert_eq!(error["rule"], "WMH-25");
    let lacking = review(json!([{"record": concluded, "action": "cancel"}]), &[]);
    assert_eq!(lacking["error"]["missing"][0]["field"], "reason");
    for wrong in [
        json!([]),
        json!([{"action": "confirm"}]),
        json!([{"record": concluded}]),
        json!([{"record": "秘", "action": "confirm"}]),
        json!([{"record": concluded, "action": "秘"}]),
        json!([{"record": concluded, "action": "confirm", "秘": 1}]),
        json!([item(concluded, "confirm"), item(concluded, "cancel")]),
    ] {
        let error = review(wrong.clone(), &[]);
        assert_eq!(error["error"]["code"], "invalid_input", "{wrong}: {error}");
        assert!(!error.to_string().contains('秘'));
    }
    assert_eq!(
        review(json!([item(OP, "confirm")]), &[])["error"]["code"],
        "not_found"
    );

    // 答えは取り消され、問いは次の版で未解決に戻る。前の版の答えには、認めなかったことが残る
    let done = review(json!([item(concluded, "cancel")]), &[]);
    assert_eq!(
        (
            &first(&done)["state"],
            &first(&done)["version"],
            codes(&done)
        ),
        (&json!("open"), &json!(2), vec![])
    );
    let before =
        show(&place, &CLAUDE, &[&format!("{question}@1")])[0]["detail"]["conclusion"].take();
    assert_eq!(
        (&before["text"], &before["proxy"]),
        (&json!("決めた"), &json!("rejected"))
    );
    assert_eq!(
        review(json!([item(concluded, "confirm")]), &[])["error"]["code"],
        "blocked"
    );

    // 定義の直しは、印を付けるだけで、直す操作を知らせる。試すときと、直した後の送り直しでは知らせない
    let both = json!([item(purpose, "cancel"), item(title, "confirm")]);
    assert_eq!(codes(&review(both.clone(), &["--dry-run"])), [""; 0]);
    let done = review(both.clone(), &["--op", OP]);
    let told = &done["warnings"][0];
    assert_eq!(
        (&told["code"], &told["ref"], &told["next"]),
        (&json!("not_undone"), &json!(task), &json!(["task edit"]))
    );
    assert_eq!(done["warnings"].as_array().unwrap().len(), 1);
    assert_eq!(
        show(&place, &CLAUDE, &[&task])[0]["detail"]["purpose"],
        "次の目的"
    );
    assert_eq!(review(both, &["--op", OP])["data"], done["data"]);
    assert_eq!(records(&place), [""; 0]);
    let history = human.ok("history", &[&task, "--as", &person], None);
    let events = history["data"]["events"].as_array().unwrap().iter();
    let marks: Vec<&Value> = events.filter_map(|own| own.get("proxy")).collect();
    assert_eq!(marks, ["rejected", "confirmed"]);
}

// ---- 自分の番 ----

/// 番のものの、種類と対象
fn turns(own: &Value) -> Vec<(String, String)> {
    let items = own["data"]["items"].as_array().unwrap().iter();
    let text = |own: &Value| own.as_str().unwrap().split('@').next().unwrap().to_owned();
    items
        .map(|own| (text(&own["kind"]), text(&own["ref"])))
        .collect()
}

/// 問いを、答える番、足りるかを決める番、確定する番に回す（WMH-14、21、23）
#[test]
fn questions_come_to_the_one_who_acts() {
    let (place, person, agent) = team();
    let (human, claude) = (place.with(&HUMAN), place.with(&CLAUDE));
    let inbox = |who: &str| match who == person {
        true => human.ok("inbox", &["--as", &person], None),
        false => claude.ok("inbox", &["--as", who], None),
    };
    let turn = |kind: &str, on: &str| (kind.to_owned(), on.to_owned());
    let fact = json!({"kind": "fact", "to": person, "title": "枚数", "text": "何枚あるか"});
    let fact = claude.make("question ask", &["--as", &agent], fact);
    let own = inbox(&person);
    assert_eq!(turns(&own), [turn("question_answer", &fact)]);
    let item = &own["data"]["items"][0];
    assert_eq!(
        (&item["from"], item.get("person_only")),
        (&json!(agent), None)
    );
    assert_eq!(turns(&inbox(&agent)), []);

    // 質問返しでは、番は移らない。今の版に答えが届くと、尋ねた側が、足りるかを決める
    let answer = |who: &Caller, by: &str, kind: &str| {
        who.ok(
            "question answer",
            &[&fact, "--as", by, "--kind", kind, "--text", "34枚"],
            None,
        );
    };
    answer(&human, &person, "counter");
    assert_eq!(turns(&inbox(&person)), [turn("question_answer", &fact)]);
    answer(&human, &person, "answer");
    assert_eq!(turns(&inbox(&person)), []);
    let own = inbox(&agent);
    assert_eq!(turns(&own), [turn("question_judge", &fact)]);
    assert_eq!(own["data"]["items"][0]["from"], json!(person));
    // 直すと次の版になり、前の版への答えでは足りない
    claude.ok(
        "question edit",
        &[&fact, "--as", &agent, "--text", "何組あるか"],
        None,
    );
    assert_eq!(
        (turns(&inbox(&agent)), turns(&inbox(&person))),
        (vec![], vec![turn("question_answer", &fact)])
    );

    // 決める問いは、宛先に来る。保留の間は来ない
    let ask = |more: Value| {
        let mut own = json!({"kind": "decide", "to": person, "title": "題", "text": "本文", "options": [{"label": "一"}]});
        own.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        claude.make("question ask", &["--as", &agent], own)
    };
    let decide = ask(json!({"person_only": true}));
    let own = inbox(&person);
    assert_eq!(
        turns(&own),
        [
            turn("question_decide", &decide),
            turn("question_answer", &fact)
        ]
    );
    assert_eq!(
        (
            &own["data"]["items"][0]["person_only"],
            &own["data"]["items"][0]["target_changed"]
        ),
        (&json!(true), &json!(false))
    );
    human.ok(
        "question defer",
        &[&decide, "--as", &person, "--condition", "後で"],
        None,
    );
    assert_eq!(turns(&inbox(&person)), [turn("question_answer", &fact)]);
    human.ok(
        "question reopen",
        &[&decide, "--as", &person, "--reason", "決める"],
        None,
    );
    assert_eq!(turns(&inbox(&person)).len(), 2);

    // 先に答えることを任された相手にも来る。「本人が答える」問いは来ない
    let other = claude.make(
        "actor add",
        &["--as", &agent],
        json!({"name": "リード", "kind": "agent"}),
    );
    let task = human.make(
        "task add",
        &["--as", &person],
        json!({"title": "作業", "ai": {"all": "allow"}}),
    );
    let linked = ask(json!({"links": [task]}));
    ask(json!({"links": [task], "person_only": true}));
    assert_eq!(turns(&inbox(&other)), []);
    human.ok(
        "grant give",
        &[&task, "--as", &person, "--right", "answer", "--to", &other],
        None,
    );
    assert_eq!(turns(&inbox(&other)), [turn("question_decide", &linked)]);

    // 操作する人が要る。自動処理には番がない
    let error = claude.refused("inbox", &[], None, "invalid_input");
    assert_eq!(error["missing"][0]["field"], "as");
    let clerk = claude.make(
        "actor add",
        &["--as", &agent],
        json!({"name": "索引作り", "kind": "automation"}),
    );
    assert_eq!(
        turns(
            &place
                .with(&[("WMH_FOR", "index")])
                .ok("inbox", &["--as", &clerk], None)
        ),
        []
    );
}

/// 受入、達成、代理の記録。代理の記録のIDは、そのまま `review` に渡せる（WMH-6、22、25）
#[test]
fn judgements_come_to_the_one_who_decides() {
    let (place, person, agent) = team();
    let (human, claude) = (place.with(&HUMAN), place.with(&CLAUDE));
    let (me, them) = (["--as", person.as_str()], ["--as", agent.as_str()]);
    let open = json!({"all": "allow"});
    let goal =
        json!({"title": "目標", "assignee": person, "criteria": [{"text": "条件"}], "ai": open});
    let goal = human.make("goal add", &me, goal);
    human.ok("goal start", &[&goal, "--as", &person], None);
    let mut task = ready_task(open);
    task["assignee"] = agent.clone().into();
    let task = human.make("task add", &me, task);
    human.ok(
        "grant give",
        &[&task, "--as", &person, "--right", "accept", "--to", &agent],
        None,
    );
    for op in ["task take", "run start"] {
        claude.ok(op, &[&[task.as_str()][..], &them].concat(), None);
    }
    assert_eq!(turns(&human.ok("inbox", &me, None)), []);
    let args = [
        &[task.as_str()][..],
        &them,
        &[
            "--result",
            "succeeded",
            "--summary",
            "要点",
            "--body",
            "本文",
        ],
    ]
    .concat();
    let done = claude.ok("run report", &args, None);
    let report = done["data"]["items"].as_array().unwrap().iter();
    let report = report
        .map(|own| own["ref"].as_str().unwrap())
        .find(|own| own.starts_with("wmh:report/"))
        .unwrap();
    // 受入を任されていれば、自分の結果でも来る。許可がなければ受け入れられないことを示す
    for (who, args, own_result) in [(&human, me, false), (&claude, them, true)] {
        let own = who.ok("inbox", &args, None);
        assert_eq!(turns(&own), [("task_review".to_owned(), task.clone())]);
        let item = &own["data"]["items"][0];
        assert_eq!(
            (&item["own_result"], &item["old_version"], &item["from"]),
            (&json!(own_result), &json!(false), &json!(agent))
        );
    }
    human.ok(
        "task edit",
        &[&task, "--as", &person, "--purpose", "次の目的"],
        None,
    );
    let own = human.ok("inbox", &me, None);
    assert_eq!(own["data"]["items"][0]["old_version"], true);

    // 受入を代理で記録すると、確かめる番が来る
    let rev = show(&place, &CLAUDE, &[&task])[0]["rev"].to_string();
    let source = "acz:thread/01QAP30VM0P3WHJWZ8S2GTZJ0Y#turn=3";
    let proxied = ["--decided-by", &person, "--source", source];
    let accept = [
        &task,
        "--expect",
        &rev,
        "--report",
        report,
        "--meets-current",
    ];
    claude.ok(
        "task accept",
        &[&accept[..], &them, &proxied].concat(),
        None,
    );
    let link = [
        &task,
        "--to",
        "git:abcdef0@abcdef0:a.md",
        "--role",
        "related",
    ];
    claude.ok("link add", &[&link[..], &them, &proxied].concat(), None);
    let own = human.ok("inbox", &me, None);
    let items = own["data"]["items"].as_array().unwrap();
    let part = |own: &Value| json!([own["judgment"], own["own_result"], own["from"]]);
    assert_eq!(
        items.iter().map(part).collect::<Vec<_>>(),
        [
            json!(["task accept", true, agent]),
            json!(["link add", false, agent])
        ]
    );
    let confirm = items
        .iter()
        .map(|own| json!({"record": own["record"], "action": "confirm"}));
    let confirm = json!({"items": confirm.collect::<Vec<_>>()}).to_string();
    human.ok("review", &me, Some(&confirm));
    assert_eq!(turns(&human.ok("inbox", &me, None)), []);

    // 条件がそろうと、達成を確定する番が来る。根拠が崩れると、来なくなる
    let id = show(&place, &CLAUDE, &[&goal])[0]["detail"]["criteria"][0]["id"].take();
    let assess = [
        &goal,
        "--as",
        &person,
        "--criterion",
        id.as_str().unwrap(),
        "--result",
        "met",
    ];
    human.ok(
        "goal assess",
        &assess,
        Some(&json!({"evidence": [report]}).to_string()),
    );
    assert_eq!(
        turns(&human.ok("inbox", &me, None)),
        [("goal_judge".to_owned(), goal.clone())]
    );
    human.ok(
        "task correct",
        &[&task, "--as", &person, "--reason", "違う"],
        None,
    );
    assert_eq!(turns(&human.ok("inbox", &me, None)), []);
}

/// WMH-17、34。送れないものは件数だけを示し、返したものの値は、会話の値に残す
#[test]
fn wmh_17_the_inbox_shows_only_what_the_reader_may_know() {
    let (place, person, agent) = team();
    let (human, claude) = (place.with(&HUMAN), place.with(&CLAUDE));
    let ask = |title: &str, ai: Value| {
        let ask = json!({"kind": "decide", "to": agent, "title": title, "text": "本文", "ai": ai});
        human.make("question ask", &["--as", &person], ask)
    };
    let open = ask("開いた問い", json!({"all": "allow"}));
    let hidden = ask("預かった問い", no_codex());
    let me = ["--as", agent.as_str()];
    let codex = place
        .with(&[("WMH_FOR", "ai:codex")])
        .ok("inbox", &me, None);
    assert_eq!(
        (turns(&codex), &codex["more"]["withheld"]),
        (vec![("question_decide".into(), open.clone())], &json!(1))
    );
    assert!(!codex.to_string().contains("預かった") && !codex.to_string().contains(&hidden));

    let file = place.dir.join("ai.jsonl");
    fs::write(&file, json!({"ai": {"all": "allow"}}).to_string() + "\n").unwrap();
    let talk = claude.clone().set("WMH_AI", "@ai.jsonl");
    assert_eq!(turns(&talk.ok("inbox", &me, None)).len(), 2);
    let lines = fs::read_to_string(&file).unwrap();
    assert!(
        lines.lines().count() == 3 && lines.contains(r#""codex":"deny""#),
        "{lines}"
    );
    // 書けなければ、制限のないものだけを返す
    fs::write(&file, "壊れた\n").unwrap();
    let own = talk.ok("inbox", &me, None);
    assert_eq!(
        (turns(&own), codes(&own)),
        (
            vec![("question_decide".into(), open)],
            vec!["value_file_failed"]
        )
    );
    assert_eq!(codes(&claude.ok("inbox", &me, None)), ["cite_source"]);
}

/// WMH-17、25。代理の記録には、いつも、発端と、記録した操作のIDを付ける。発端の指す先を送れなければ伏せ、その1件に
/// 示す
#[test]
fn wmh_17_25_a_proxy_in_the_inbox_tells_where_it_came_from() {
    let (place, person, agent) = team();
    let (human, claude) = (place.with(&HUMAN), place.with(&CLAUDE));
    let me = ["--as", person.as_str()];
    let task = human.make("task add", &me, ready_task(json!({"all": "allow"})));
    let secret = human.make("task add", &me, ready_task(no_codex()));
    let thread = format!("acz:thread/{OP}#turn=3");
    let gone = "wmh:task/01QAP8QZ00KS6GDKDDSRFWKH94";
    let sources = [thread.as_str(), &format!("{secret}@1"), gone];
    let mut ops = Vec::new();
    for (at, source) in sources.iter().enumerate() {
        let title = format!("架空の題{at}");
        let args = [
            &task,
            "--title",
            &title,
            "--as",
            &agent,
            "--decided-by",
            &person,
            "--source",
            source,
        ];
        let own = claude.ok("task edit", &args, None);
        ops.push(own["op"].clone());
    }
    // 代理のほかの番
    let ask = json!({"kind": "decide", "to": person, "title": "架空の問い", "text": "本文"});
    human.make("question ask", &me, ask);

    let told = |own: &Value| -> Vec<Value> {
        let items = own["data"]["items"].as_array().unwrap().iter();
        let (proxies, others): (Vec<&Value>, Vec<_>) =
            items.partition(|own| own["kind"] == "proxy_review");
        assert_eq!(others.len(), 1);
        for own in others {
            assert!(own.get("source").is_none() && own.get("op").is_none());
        }
        let ids = proxies.iter().map(|own| own["op"].clone());
        assert_eq!(ids.collect::<Vec<_>>(), ops);
        let pick = |own: &&Value| json!([own["source"], own["hidden"]]);
        proxies.iter().map(pick).collect()
    };
    let shown = |own: &str| json!([own, null]);
    let hidden = json!([null, ["source"]]);
    // 人には、もうない相手の参照も、たどる手がかりとして返す
    let all = human.ok("inbox", &me, None);
    assert_eq!(told(&all), sources.map(shown));
    let inbox = |name: &str| told(&place.with(&[("WMH_FOR", name)]).ok("inbox", &me, None));
    let by_claude = [shown(sources[0]), shown(sources[1]), hidden.clone()];
    assert_eq!(inbox("ai:claude"), by_claude);
    let by_codex = [shown(sources[0]), hidden.clone(), hidden];
    assert_eq!(inbox("ai:codex"), by_codex);

    // `history` の同じ操作と、同じ値
    let history = human.ok("history", &[&[task.as_str()][..], &me].concat(), None);
    let events = history["data"]["events"].as_array().unwrap();
    for (op, source) in ops.iter().zip(sources) {
        let mut same = events.iter().filter(|own| own["op"] == *op);
        assert_eq!(same.next().unwrap()["source"], source);
    }

    // 人向けの表示
    let text = human.run(&["inbox", "--as", &person], None).stdout;
    for own in ops.iter().map(|own| own.as_str().unwrap()).chain(sources) {
        assert!(text.contains(own), "{own} がない:\n{text}");
    }
    let codex = place.with(&[("WMH_FOR", "ai:codex")]);
    let text = codex.run(&["inbox", "--as", &person], None).stdout;
    assert!(!text.contains(&secret), "{text}");
}
