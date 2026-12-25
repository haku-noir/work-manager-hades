//! コマンドの返事が、約束の形に合うことを確かめる（docs/io.md、contracts/wmh-io/examples/）。

use std::process::{Command, Output};

use serde_json::{Value, json};

fn wmh(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_wmh"))
        .args(args)
        .env_remove("WMH_ACTOR")
        .env_remove("WMH_FOR")
        .output()
        .unwrap()
}

fn example(name: &str) -> Value {
    let path = format!(
        "{}/../../contracts/wmh-io/examples/{name}.json",
        env!("CARGO_MANIFEST_DIR")
    );
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

/// 例の引数のうち、実行ファイルの名前より後
fn argv(example: &Value) -> Vec<&str> {
    let argv = example["argv"].as_array().unwrap();
    argv[1..].iter().map(|a| a.as_str().unwrap()).collect()
}

fn reply(out: &Output) -> Value {
    serde_json::from_slice(&out.stdout).unwrap()
}

/// 断りの返事の全体を確かめる。理由の文は、空でないことだけを見る
fn assert_refused(args: &[&str], code: &str, space: Value) {
    let out = wmh(args);
    let mut got = reply(&out);
    let message = got["error"]["message"].take();
    assert!(!message.as_str().unwrap().is_empty(), "{args:?}");
    assert_eq!(out.status.code(), Some(2), "{args:?}");
    assert_eq!(
        got,
        json!({
            "contract": "0.9", "ok": false, "space": space, "op": null,
            "error": {
                "code": code, "message": null, "rule": null,
                "missing": [], "next": [], "refs": []
            }
        }),
        "{args:?}"
    );
}

#[test]
fn version_json_matches_the_example() {
    let example = example("version.ok");
    let mut expected = example["stdout"].clone();
    expected["data"]["product"] = json!(env!("CARGO_PKG_VERSION"));
    for args in [argv(&example), vec!["version", "--json"]] {
        let out = wmh(&args);
        assert_eq!(out.status.code(), Some(0), "{args:?}");
        assert_eq!(reply(&out), expected, "{args:?}");
    }
}

#[test]
fn version_is_shown_to_people_without_json() {
    let out = wmh(&["version"]);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(
        String::from_utf8(out.stdout).unwrap(),
        format!("wmh {}（約束 0.9、DBの形 1）\n", env!("CARGO_PKG_VERSION"))
    );
}

#[test]
fn unknown_operation_is_unsupported() {
    let example = example("list.unsupported");
    assert_refused(&argv(&example), "unsupported", json!("main"));
    assert_refused(&["frobnicate", "--json"], "unsupported", json!("main"));
}

/// 複数の領域は扱わない（docs/detail.md 1章）
#[test]
fn another_space_is_unsupported() {
    assert_refused(
        &["version", "--space", "other", "--json"],
        "unsupported",
        Value::Null,
    );
}

#[test]
fn bad_arguments_are_invalid_input() {
    for args in [
        &["--json"][..],
        &["version", "--bogus", "--json"],
        &["version", "extra", "--json"],
        &["version", "--json", "--space"],
        &["version", "--space", "--json"],
    ] {
        assert_refused(args, "invalid_input", json!("main"));
    }
}

#[test]
fn refusal_for_people_goes_to_stderr() {
    let out = wmh(&["frobnicate"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(out.stdout.is_empty());
    assert!(!out.stderr.is_empty());
}

/// `contracts/world.py` にある、codex に送れない対象の題（架空）
const WITHHELD_TITLE: &str = "預かった写真で試す";

/// WMH-17。断りの文に、渡された値を出さない
#[test]
fn wmh_17_refusals_never_echo_the_input() {
    let title = WITHHELD_TITLE;
    let option = format!("--{title}");
    let space = format!("--space={title}");
    let json_value = format!("--json={title}");
    let joined = format!("--space {title}");
    for args in [
        &[title][..],
        &["list", title],
        &["version", title],
        &["version", "--space", title],
        &["version", &space],
        &["version", &json_value],
        &["version", &joined],
        &["version", &option],
        &[&option, "version"],
        &["version", "--", title],
    ] {
        for json in [&[][..], &["--json"]] {
            let out = Command::new(env!("CARGO_BIN_EXE_wmh"))
                .args(json)
                .args(args)
                .env("WMH_FOR", "ai:codex")
                .output()
                .unwrap();
            assert_eq!(out.status.code(), Some(2), "{args:?}");
            for stream in [&out.stdout, &out.stderr] {
                let text = String::from_utf8_lossy(stream);
                assert!(!text.contains(title), "{args:?}: {text}");
            }
        }
    }
}

/// どの指定が悪いかを、名前で示す。値は出さない（WMH-17）
#[test]
fn wmh_17_bad_options_are_told_by_name() {
    const VALUE: &str = "ひみつの値";
    let told = |args: &[&str]| {
        let own = wmh(args);
        assert_eq!(own.status.code(), Some(2), "{args:?}");
        let own = String::from_utf8(own.stderr).unwrap();
        assert!(!own.contains(VALUE), "{args:?}: {own}");
        own
    };
    for (args, wanted) in [
        // JSONでだけ渡せるものは、形まで示す
        (
            &["task", "add", "--goals", "wmh:goal/A"][..],
            &["--goals", "--input", r#"["wmh:goal/<ID>"]"#][..],
        ),
        (
            &["task", "edit", "A", "--conditions=x"],
            &["--conditions", "--input", r#"["<受入条件>"]"#],
        ),
        (
            &["goal", "add", "--derived-from", VALUE],
            &["--derived-from", "derived_from", "--input"],
        ),
        // 似た名前
        (&["task", "add", "--titel", VALUE], &["--titel", "--title"]),
        (&["list", "task", "--stat=x"], &["--stat", "--state"]),
        // その操作にないもの、どこにもないもの
        (
            &["task", "take", "A", "--purpose", VALUE],
            &["--purpose", "task take --help"],
        ),
        (
            &["version", "--frobnicate"],
            &["知らない指定", "--frobnicate"],
        ),
        // 操作の名前より前に書いた
        (&["--as", VALUE, "next"], &["--as", "操作の名前の後"]),
        // 値がない
        (&["task", "add", "--title"], &["--title", "値がない"]),
        (
            &["task", "add", "--title", "--purpose", VALUE],
            &["--title", "値がない"],
        ),
        (
            &["task", "add", "--title", "--secret-word"],
            &["--title", "値がない", "--title=<値>"],
        ),
        // 二度書いた
        (
            &["task", "add", "--title", VALUE, "--title", VALUE],
            &["--title", "二度"],
        ),
        (&["task", "add", "--ready", "--ready"], &["--ready", "二度"]),
        (
            &["version", "--space", "main", "--space", "main"],
            &["--space", "二度"],
        ),
        // 値を取らないもの、決まった値だけを取るもの
        (
            &["task", "add", "--dry-run=yes"],
            &["--dry-run", "値を取らない"],
        ),
        (
            &["task", "add", "--ready=ひみつの値"],
            &["--ready yes か --ready no"],
        ),
        // 余分な語
        (&["task", "add", VALUE], &["引用符"]),
    ] {
        let own = told(args);
        for word in wanted {
            assert!(own.contains(word), "{args:?}: {word}: {own}");
        }
    }
    // 値の要る指定の後に続いた、`-` で始まる語は、値の書き損じかもしれないので出さない
    let own = told(&["task", "add", "--title", "--secret-word"]);
    assert!(!own.contains("secret-word"), "{own}");
    // 名前らしくない語も出さない
    for bad in ["--ひみつの値", "--sk-1234567890", "-x9"] {
        assert!(!told(&["version", bad]).contains(&bad[2..]), "{bad}");
    }
}

/// `--` を挟んでも、同じ指定を操作名の前後に分けても、確かめを飛び越せない
#[test]
fn double_dash_and_repeated_options_are_refused() {
    let main = json!("main");
    for (args, space) in [
        (&["--json", "--", "version"][..], &main),
        (&["--json", "--", "version", "extra"], &main),
        (
            &["--json", "--", "version", "--space", "other"],
            &Value::Null,
        ),
        (&["--", "version", "--json"], &main),
        (&["version", "--json", "--"], &main),
        (&["--json", "version", "--json"], &main),
        (
            &["--space", "main", "version", "--space", "main", "--json"],
            &main,
        ),
        (
            &["--space", "other", "version", "--space", "main", "--json"],
            &Value::Null,
        ),
        (
            &["--space=main", "version", "--space=other", "--json"],
            &Value::Null,
        ),
    ] {
        assert_refused(args, "invalid_input", space.clone());
    }
}

#[test]
fn unknown_operation_with_another_space_is_unsupported() {
    for args in [
        &["--space", "other", "export", "--json"][..],
        &["export", "--space", "other", "--json"],
        &["export", "--space=other", "--json"],
    ] {
        assert_refused(args, "unsupported", Value::Null);
    }
}
