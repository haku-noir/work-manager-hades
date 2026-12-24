//! 書く前の検査（WMH-28）を、コマンドを起動して確かめる。鍵の形の文字列は、ソースに書かずに作る。

mod common;

use std::fs;
use std::path::Path;

use common::{Place, no_codex};
use serde_json::{Value, json};

const OP: &str = "01QAP8QZ00YYPN7BZNJT28ZW04";

fn key() -> String {
    ["sk-ant", "-", &"a1B2".repeat(12)].concat()
}

/// プロバイダの名前に入る長さの、鍵の切れ端
fn short() -> String {
    ["sk", "-a1b2c3d4e5f6"].concat()
}

/// 場所の下の、どのファイルにも、その文字がない
fn assert_absent(dir: &Path, words: &str) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            assert_absent(&path, words);
            continue;
        }
        let bytes = fs::read(&path).unwrap();
        let mut all = bytes.windows(words.len());
        assert!(!all.any(|own| own == words.as_bytes()), "{path:?}");
    }
}

/// 見つけたら、場所と種類だけを知らせて、何も保存しない。直すか、確かめた印を付ければ、同じ操作IDで通る
#[test]
fn wmh_28_a_secret_is_stopped_before_it_is_saved() {
    let place = Place::new();
    let person = place.init();
    let own = place.with(&[]);
    let place_now = || own.ok("changes", &["--as", &person], None)["data"]["position"].take();
    let before = place_now();
    let key = key();
    let args = ["--as", &person, "--op", OP];
    let with = |purpose: &str| json!({"title": "つなぎ方", "purpose": purpose}).to_string();
    let secret = with(&format!("使い方\n{key}"));
    for more in [&[][..], &["--dry-run"]] {
        let args = [&args[..], more].concat();
        let error = own.refused("task add", &args, Some(&secret), "blocked");
        assert_eq!(
            (&error["rule"], &error["next"], &error["refs"]),
            (
                &json!("WMH-28"),
                &json!(["task add --secret-checked"]),
                &json!([])
            )
        );
        let told = "purpose の2行目に、APIキーの形をした文字列がある。消すか、秘密ではないと確かめてください";
        assert_eq!(error["message"], told);
    }
    assert_eq!(place_now(), before);
    assert_absent(&place.dir, &key);
    // 人向けの返事にも出さない
    let out = own.run(&["task", "add", "--as", &person, "--title", &key], None);
    assert!(out.code == 1 && !(out.stdout + &out.stderr).contains(&key));

    let checked = [&args[..], &["--secret-checked"]].concat();
    let first = own.ok("task add", &checked, Some(&secret));
    // 印は照合値に入らない。保存した操作の送り直しには、印がなくても、最初の返事を返す（WMH-10）
    assert_eq!(own.ok("task add", &args, Some(&secret)), first);
    assert_eq!(own.ok("task add", &checked, Some(&secret)), first);
    own.refused("task add", &args, Some(&with("直した")), "op_mismatch");
}

/// 文章のほかの、入力から入る文字も見る
#[test]
fn wmh_28_every_way_in_is_watched() {
    let place = Place::new();
    let own = place.with(&[]);
    let (key, short) = (key(), short());
    own.refused("init", &["--admin-name", &key], None, "blocked");
    assert!(!place.root().exists());
    let person = place.init();
    let me = ["--as", person.as_str()];
    let task = own.make("task add", &me, json!({"title": "架空の題"}));
    let url = format!("url:https://example.com/{}", key.replace('-', "%2D"));
    let git = format!("git:example@abcdef0:docs/{key}.md");
    let part = format!("{task}@1#sec={key}");
    let names = json!({"all": "allow", "except": {&short: "deny"}});
    let origin = json!({"ref": "kbp:doc/a@1", "ai": names, "external": "public"});
    let blocked = |op: &str, args: &[&str], input: Value, at: &str| {
        let error = own.refused(
            op,
            &[&me[..], args].concat(),
            Some(&input.to_string()),
            "blocked",
        );
        let told = error["message"].as_str().unwrap();
        assert!(told.starts_with(at), "{at} {told}");
        assert!(!told.contains("a1") && error["rule"] == "WMH-28");
    };
    let title = |more: Value| {
        let mut own = json!({"title": "架空の題"});
        own.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        own
    };
    let named = "のプロバイダの名前に";
    for (more, at) in [
        (json!({"title": key}), "title の1行目に".to_owned()),
        (
            json!({"conditions": ["条件", key]}),
            "conditions の2件目の1行目に".into(),
        ),
        (json!({"inputs": [url]}), "inputs の1件目の1行目に".into()),
        (json!({"inputs": [git]}), "inputs の1件目の1行目に".into()),
        (
            json!({"inputs": ["git:example@abcdef0:a.md", part]}),
            "inputs の2件目の1行目に".into(),
        ),
        (
            json!({"integrate_into": git}),
            "integrate_into の1行目に".into(),
        ),
        (json!({"ai": names}), format!("ai {named}")),
        (
            json!({"derived_from": [origin]}),
            format!("derived_from の1件目{named}"),
        ),
    ] {
        blocked("task add", &[], title(more), &at);
    }
    blocked(
        "task cancel",
        &[&task],
        json!({"reason": key}),
        "reason の1行目に",
    );
    blocked(
        "task wait",
        &[&task],
        json!({"kind": "external", "text": key, "blocks": false}),
        "text の1行目に",
    );
    blocked(
        "visibility",
        &[&task],
        json!({"ai": names}),
        "ai のプロバイダの名前に",
    );
    blocked(
        "actor add",
        &[],
        json!({"name": key, "kind": "agent"}),
        "name の1行目に",
    );
    blocked(
        "project add",
        &[],
        json!({"title": "題", "summary": key}),
        "summary の1行目に",
    );
    blocked(
        "task add",
        &["--source", &url],
        title(json!({})),
        "発端の1行目に",
    );
    fs::write(place.dir.join("source.txt"), &url).unwrap();
    blocked(
        "task add",
        &["--source", "@source.txt"],
        title(json!({})),
        "発端の1行目に",
    );
    let to = place.path(&key);
    fs::create_dir(&to).unwrap();
    blocked("backup create", &["--to", &to], json!({}), "to の1行目に");
    assert!(fs::read_dir(&to).unwrap().next().is_none());

    // 会話の値のファイル。その値は、エージェントの書いたものに引き継がれる
    let agent = own.make(
        "actor add",
        &me,
        json!({"name": "実装担当", "kind": "agent"}),
    );
    let line = json!({"ref": task, "ai": names});
    fs::write(place.dir.join("ai.jsonl"), format!("{line}\n")).unwrap();
    let claude = place.with(&[("WMH_FOR", "ai:claude"), ("WMH_AI", "@ai.jsonl")]);
    let args = ["--as", agent.as_str(), "--title", "架空の題"];
    let error = claude.refused("task add", &args, None, "blocked");
    let told = error["message"].as_str().unwrap();
    assert!(
        told.starts_with("会話の値のファイルのプロバイダの名前に"),
        "{told}"
    );
    assert_absent(&place.root(), &short);
    assert_absent(&place.root(), "a1B2");
}

/// 対象がなくても、読む相手に送れなくても、版が違っても、断り方は同じ。検査からは、入力のことしか分からない
#[test]
fn wmh_17_28_the_check_tells_nothing_about_the_target() {
    let place = Place::new();
    let person = place.init();
    let own = place.with(&[]);
    let me = ["--as", person.as_str()];
    let make = |more: Value| own.make("task add", &me, more);
    let open = make(json!({"title": "架空の題"}));
    let hidden = make(json!({"title": "預かった題", "ai": no_codex()}));
    let agent = own.make(
        "actor add",
        &me,
        json!({"name": "実装担当", "kind": "agent"}),
    );
    let codex = place.with(&[("WMH_FOR", "ai:codex")]);
    let secret = json!({"reason": key()}).to_string();
    let none = "wmh:task/01QAP8QZ00KXPWZNCZD2D0RY74".to_owned();
    let old = format!("{open}@7");
    let told: Vec<Value> = [&open, &hidden, &none, &old]
        .map(|task| {
            let args = ["--as", agent.as_str(), task];
            codex.refused("task cancel", &args, Some(&secret), "blocked")
        })
        .into();
    assert!(told.iter().all(|own| *own == told[0]), "{told:?}");
}

/// 成果物、文書、結び付き、代理の記録の確認でも、入力のどの文章も見る。何も保存しない
#[test]
fn wmh_28_artifacts_documents_and_links_are_watched() {
    let place = Place::new();
    let own = place.with(&[]);
    let person = place.init();
    let me = ["--as", person.as_str()];
    let key = key();
    let path = format!("git:example@abcdef0:docs/{key}.md");
    let artifact = own.make(
        "artifact add",
        &me,
        json!({"title": "図", "kind": "図", "place": "x"}),
    );
    let doc = own.make("doc add", &me, json!({"title": "題", "body": "本文"}));
    let ready = json!({"title": "題", "purpose": "目的", "conditions": ["条件"], "start": true});
    let task = own.make("task add", &me, ready);
    let version = format!("{artifact}@1");
    let at = || own.ok("changes", &me, None)["data"]["position"].take();
    let before = at();
    let new = |field: &str| {
        let mut one = json!({"title": "図", "kind": "図", "place": "x"});
        one[field] = json!(key);
        json!({"result": "failed", "summary": "要点", "body": "本文", "artifacts": [{"ref": version}, one]})
    };
    let cases = [
        (
            "artifact add",
            None,
            json!({"title": key, "kind": "図"}),
            "title の",
        ),
        (
            "artifact add",
            None,
            json!({"title": "図", "kind": key}),
            "kind の",
        ),
        (
            "artifact add",
            None,
            json!({"title": "図", "kind": "図", "summary": key}),
            "summary の",
        ),
        (
            "artifact add",
            None,
            json!({"title": "図", "kind": "図", "place": format!("file:{key}")}),
            "place の",
        ),
        (
            "artifact add",
            None,
            json!({"title": "図", "kind": "図", "digest": key}),
            "digest の",
        ),
        (
            "artifact add",
            None,
            json!({"title": "図", "kind": "図", "made_from": [path]}),
            "made_from の1件目",
        ),
        (
            "artifact version",
            Some(&artifact),
            json!({"place": key}),
            "place の",
        ),
        (
            "artifact version",
            Some(&artifact),
            json!({"place": "y", "made_from": [path]}),
            "made_from の1件目",
        ),
        (
            "artifact integrated",
            Some(&version),
            json!({"into": key, "as": "git:example@abcdef0:a"}),
            "into の",
        ),
        (
            "artifact integrated",
            Some(&version),
            json!({"into": "本体", "as": path}),
            "as の",
        ),
        ("run report", Some(&task), new("title"), "artifacts の2件目"),
        ("run report", Some(&task), new("kind"), "artifacts の2件目"),
        ("run report", Some(&task), new("place"), "artifacts の2件目"),
        (
            "run report",
            Some(&task),
            new("digest"),
            "artifacts の2件目",
        ),
        (
            "doc add",
            None,
            json!({"title": key, "body": "本文"}),
            "title の",
        ),
        (
            "doc add",
            None,
            json!({"title": "題", "body": format!("本文\n{key}")}),
            "body の2行目",
        ),
        (
            "doc add",
            None,
            json!({"title": "題", "body": "本文", "summary": key}),
            "summary の",
        ),
        ("doc revise", Some(&doc), json!({"title": key}), "title の"),
        ("doc revise", Some(&doc), json!({"body": key}), "body の"),
        (
            "doc revise",
            Some(&doc),
            json!({"summary": key}),
            "summary の",
        ),
        (
            "doc revise",
            Some(&doc),
            json!({"body": "次", "note": key}),
            "note の",
        ),
        (
            "link add",
            Some(&doc),
            json!({"to": path, "role": "related"}),
            "to の",
        ),
        (
            "link remove",
            Some(&doc),
            json!({"to": path, "role": "related"}),
            "to の",
        ),
        (
            "review",
            None,
            json!({"items": [{"record": OP, "action": "cancel", "reason": key}]}),
            "items の1件目",
        ),
    ];
    for (op, on, input, wanted) in cases {
        let mut args: Vec<&str> = on.map(String::as_str).into_iter().chain(me).collect();
        if op == "doc revise" {
            args.extend(["--expect", "1"]);
        }
        let error = own.refused(op, &args, Some(&input.to_string()), "blocked");
        let told = error["message"].as_str().unwrap();
        assert!(told.starts_with(wanted), "{op} {input}: {told}");
        assert_eq!(
            (&error["rule"], &error["next"]),
            (&json!("WMH-28"), &json!([format!("{op} --secret-checked")]))
        );
        assert!(!told.contains("a1"));
    }
    assert_eq!(at(), before);
    assert_absent(&place.root(), "a1B2");
}
