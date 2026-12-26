//! 探す、引く、比べる、仕事を渡す操作を、コマンドを起動して確かめる。

mod common;

use std::cmp::Reverse;
use std::fs;

use common::world::{World, reference};
use common::{Caller, Place, no_codex};
use serde_json::{Value, json};

const HUMAN: [(&str, &str); 1] = [("WMH_FOR", "human")];
const CLAUDE: [(&str, &str); 1] = [("WMH_FOR", "ai:claude")];
const CODEX: [(&str, &str); 1] = [("WMH_FOR", "ai:codex")];
const MISSING: &str = "01QAP8QZ00YYPN7BZNJT28ZW04";

fn open() -> Value {
    json!({"all": "allow"})
}

fn refs(own: &Value) -> Vec<String> {
    let all = own.as_array().into_iter().flatten();
    all.map(|own| own["ref"].as_str().unwrap().into()).collect()
}

/// 知らせの記号
fn codes(own: &Value) -> Vec<String> {
    let all = own.as_array().unwrap().iter();
    all.map(|own| own["code"].as_str().unwrap().into())
        .collect()
}

fn id(own: &str) -> &str {
    own.split_once('/').unwrap().1
}

/// 領域と、最初の管理者、エージェント
fn team() -> (Place, String, String) {
    let place = Place::new();
    let person = place.init();
    let agent = json!({"name": "実装担当", "kind": "agent"});
    let agent = place.with(&[]).make("actor add", &["--as", &person], agent);
    (place, person, agent)
}

// ---- 送れないもの ----

/// WMH-17。読めない記録を、結べる所のすべてに足しても、件数のほかの返事は、一字も変わらない
#[test]
fn wmh_17_hidden_records_change_nothing_but_the_count() {
    let place = Place::new();
    World::full(&place);
    let own = |key: &str| reference(key);
    let thread = "acz:thread/01QAP30VM0NM418HTA2QJPQM4A";
    let git = "git:abcdef0@abcdef1:docs/a.md";
    // 比べられるものがあるように、読めるものも一つ結んでおく
    let human = place.with(&HUMAN);
    let (person, lead, worker) = (own("U"), own("L"), own("K"));
    let me = ["--as", person.as_str()];
    let link = |from: &str, to: &str| {
        let args = [from, "--as", &person, "--to", to, "--role", "related"];
        human.ok("link add", &args, None);
    };
    let doc = |title: &str, ai: Value| {
        let body = "# 撮影日の控え\n\n並べ替えと、写真の話。\n";
        let input = json!({"title": title, "body": body, "state": "current", "ai": ai});
        let source = format!("{thread}#turn=13");
        human.make("doc add", &["--as", &person, "--source", &source], input)
    };
    link(&doc("開いた控え", open()), git);

    let (n1, a3) = (own("N1"), own("A3"));
    let calls: Vec<(&str, Vec<String>)> = [
        ("list", vec!["task"]),
        ("list", vec!["doc", "--limit", "2"]),
        ("list", vec!["question"]),
        (
            "list",
            vec!["task", "--goal", &own("G1"), "--depth", "children"],
        ),
        ("inbox", vec!["--as", &lead]),
        ("next", vec!["--as", &worker]),
        ("next", vec!["--as", &lead]),
        ("links", vec![&n1]),
        ("links", vec![&n1, "--limit", "1"]),
        ("links", vec![&format!("{n1}@2#line=4")]),
        ("links", vec![&format!("{n1}@2"), "--same-version"]),
        ("links", vec![&format!("{a3}@2#t=507")]),
        ("links", vec![thread, "--limit", "3"]),
        ("links", vec![&format!("{thread}#turn=13")]),
        ("links", vec![git]),
        ("brief", vec![&own("T3"), "--as", &worker]),
        ("brief", vec![&own("G1"), "--as", &lead]),
        ("find", vec!["撮影日"]),
        (
            "find",
            vec![
                "並べ替え 写真",
                "--kind",
                "doc,task,question,goal",
                "--limit",
                "1",
            ],
        ),
        ("diff", vec![&format!("{n1}@1"), &format!("{n1}@2")]),
    ]
    .into_iter()
    .map(|(op, args)| (op, args.into_iter().map(Into::into).collect()))
    .collect();
    let see = |env: &[(&str, &str)]| -> Vec<Value> {
        let see = |(op, args): &(&str, Vec<String>)| {
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            place.with(env).ok(op, &args, None)
        };
        calls.iter().map(see).collect()
    };
    let (before, all) = (see(&CODEX), see(&CLAUDE));

    let hidden = doc("撮影日の秘密 並べ替え 写真", no_codex());
    link(&hidden, &format!("{n1}@2#line=4"));
    link(&hidden, &format!("{a3}@2#t=505-510"));
    link(&hidden, git);
    let old = doc("前の秘密", no_codex());
    let input = json!({"replaced_by": n1}).to_string();
    human.ok(
        "doc revise",
        &[&old, "--as", &person, "--expect", "1"],
        Some(&input),
    );
    let ask = json!({
        "kind": "decide", "to": person, "title": "撮影日の秘密の問い 並べ替え 写真", "text": "本文",
        "targets": [format!("{n1}@2")], "links": [own("T3"), own("G1")], "ai": no_codex(),
    });
    human.make("question ask", &me, ask);
    let task = json!({
        "title": "撮影日の秘密の作業 並べ替え 写真", "purpose": "目的", "conditions": ["条件"],
        "inputs": [format!("{n1}@2")], "goals": [own("G1")], "assignee": worker, "ready": true,
        "ai": no_codex(),
    });
    let task = human.make("task add", &me, task);
    let goal = json!({
        "title": "上の秘密の目標 並べ替え 写真", "outcome": "成果", "assignee": lead, "ai": no_codex(),
        "criteria": [{"text": "条件", "requires": [own("G1")]}],
    });
    human.make("goal add", &me, goal);

    let (after, seen) = (see(&CODEX), see(&CLAUDE));
    for (at, call) in calls.iter().enumerate() {
        let shown = |own: &Value| {
            let mut own = own.clone();
            own["more"]["withheld"] = Value::Null;
            own
        };
        assert_eq!(shown(&after[at]), shown(&before[at]), "{call:?}");
        for own in [&hidden, &old, &task] {
            assert!(!after[at].to_string().contains(id(own)), "{call:?}");
        }
        // 読める相手には、見える。人の問いは、エージェントの番に関わらない
        let same = shown(&seen[at]) == shown(&all[at]);
        let quiet =
            call.0 == "diff" || call.0 == "inbox" || call.1.contains(&lead) && call.0 == "next";
        assert_eq!(same, quiet, "{call:?}");
    }
}

// ---- 検索 ----

/// `show` で見える文章から、当たるはずの項目を、順に並べる
fn haystack(own: &Value) -> Vec<(usize, &'static str, String)> {
    let detail = &own["detail"];
    let mut all = Vec::new();
    let mut add = |rank: usize, name: &'static str, text: &Value| {
        all.extend(text.as_str().map(|text| (rank, name, text.to_owned())));
    };
    let kind = own["ref"].as_str().unwrap().split('/').next().unwrap();
    // 実行と報告の題は、Taskの題
    if kind != "wmh:report" {
        add(0, "title", &own["title"]);
    }
    add(1, "summary", &own["summary"]);
    let names: &[&'static str] = match kind {
        "wmh:question" => &["text", "recommended_reason"],
        "wmh:task" => &["purpose", "scope", "out_of_scope", "integrate_into"],
        "wmh:goal" => &["outcome", "scope", "out_of_scope"],
        _ => &["body", "checked", "unchecked"],
    };
    for name in names {
        if detail[*name] != "目的のとおり" {
            add(2, name, &detail[*name]);
        }
    }
    for (name, parts) in [
        ("options", &["label", "text"][..]),
        ("answers", &["text"]),
        ("conditions", &["text"]),
        ("checks", &["how"]),
        ("criteria", &["text"]),
    ] {
        for own in detail[name].as_array().into_iter().flatten() {
            // 例の世界の答えは、どれも今の版へのもの
            parts.iter().for_each(|part| add(2, name, &own[*part]));
        }
    }
    for part in ["text", "scope"] {
        add(2, "conclusion", &detail["conclusion"][part]);
    }
    all
}

/// WMH-17。検索の結果は、その相手に `show` で見える文章だけから求めたものと同じ。順と、当たった項目も
/// 比べる
#[test]
fn wmh_17_find_matches_only_what_the_reader_can_open() {
    let place = Place::new();
    World::full(&place);
    let file = place.dir.join("ai.jsonl");
    fs::write(&file, json!({"ai": no_codex()}).to_string() + "\n").unwrap();
    // 問いは誰にも読めるが、答えの文章だけを codex に送れない
    let secret = "撮影日についての秘話。並べ替えはＡＢＣの順";
    let args = [
        &reference("Q1"),
        "--as",
        &reference("L"),
        "--kind",
        "answer",
        "--text",
        secret,
    ];
    let own = place.with(&CLAUDE).set("WMH_AI", "@ai.jsonl");
    own.ok("question answer", &args, None);

    let kinds = [
        ("decision", "question"),
        ("report", "report"),
        ("doc", "doc"),
        ("goal", "goal"),
        ("task", "task"),
        ("question", "question"),
    ];
    let words = [
        "撮影日",
        "並べ替え",
        "写真 一覧",
        "秘話",
        "abc",
        "1000",
        "ない　写真",
        "＃ 撮影",
    ];
    let mut found = 0;
    for env in [&CLAUDE, &CODEX] {
        let caller = place.with(env);
        for (name, kind) in kinds {
            let list = caller.ok("list", &[kind, "--limit", "200"], None);
            let all = refs(&list["data"]["items"]);
            let args: Vec<&str> = all.iter().map(String::as_str).collect();
            let shown = caller.ok("show", &args, None);
            let shown = shown["data"]["items"].as_array().unwrap();
            let old = ["replaced", "rejected", "returned"];
            for all in [false, true] {
                for word in words {
                    let wide = word.replace('＃', "#");
                    let wanted: Vec<&str> = wide.split_whitespace().collect();
                    let mut hits = Vec::new();
                    for own in shown {
                        let state = own["state"].as_str().unwrap();
                        let skip = name == "decision" && state != "resolved";
                        if skip || (!all && old.contains(&state)) {
                            continue;
                        }
                        let texts = haystack(own);
                        let has =
                            |text: &str, word: &str| text.replace("ＡＢＣ", "abc").contains(word);
                        let whole = |word: &&str| texts.iter().any(|own| has(&own.2, word));
                        if !wanted.iter().all(whole) {
                            continue;
                        }
                        let any = |own: &&(usize, &str, String)| {
                            wanted.iter().any(|word| has(&own.2, word))
                        };
                        let first = texts.iter().filter(any).min_by_key(|own| own.0).unwrap();
                        let (at, own) = (own["updated_at"].to_string(), own["ref"].to_string());
                        hits.push((first.0, Reverse((at, own.clone())), own));
                    }
                    hits.sort();
                    let mut args = vec![word, "--kind", name, "--limit", "200"];
                    args.extend(all.then_some("--all"));
                    let got = caller.ok("find", &args, None);
                    let items = got["data"]["items"].as_array().unwrap();
                    let refs: Vec<String> =
                        items.iter().map(|own| own["ref"].to_string()).collect();
                    let expected: Vec<String> = hits.iter().map(|own| own.2.clone()).collect();
                    assert_eq!(refs, expected, "{env:?} {args:?}");
                    assert_eq!(got["more"]["withheld"], Value::Null);
                    for (own, hit) in items.iter().zip(&hits) {
                        let rank = match own["hit"]["field"].as_str().unwrap() {
                            "title" => 0,
                            "summary" => 1,
                            _ => 2,
                        };
                        assert_eq!(rank, hit.0, "{own}");
                        let excerpt = own["hit"]["excerpt"].as_str().unwrap();
                        let texts = shown.iter().find(|all| all["ref"] == own["ref"]).unwrap();
                        let texts = haystack(texts);
                        assert!(texts.iter().any(|own| own.2.contains(excerpt)), "{own}");
                    }
                    found += items.len();
                }
            }
        }
    }
    assert!(found > 60, "{found}");
    let look = |env, word| {
        place
            .with(env)
            .ok("find", &[word, "--kind", "question"], None)
    };
    assert_eq!(
        refs(&look(&CLAUDE, "秘話 abc")["data"]["items"]),
        [reference("Q1")]
    );
    let (hit, miss) = (look(&CODEX, "秘話"), look(&CODEX, "どこにもない語"));
    assert_eq!(hit, miss);

    // WMH-39。題は誰にも送れても、当たった文章に制限があれば分ける
    fs::write(&file, json!({"ai": open()}).to_string() + "\n").unwrap();
    let args = ["秘話", "--kind", "question"];
    let got = own.ok("find", &args, None);
    let apart = json!([{"ref": format!("{}@1", reference("Q1")), "ai": no_codex()}]);
    assert_eq!(
        (&got["data"]["items"], &got["data"]["restricted"]),
        (&json!([]), &apart)
    );
    assert!(!got.to_string().contains("秘話"));
    let got = own.ok("find", &[&args[..], &["--show-restricted"]].concat(), None);
    assert_eq!(
        got["data"]["items"][0]["hit"],
        json!({"field": "answers", "excerpt": secret})
    );
    assert!(fs::read_to_string(&file).unwrap().contains("deny"));
}

#[test]
fn searches_are_paged_and_checked() {
    let place = Place::new();
    World::full(&place);
    let own = place.with(&CLAUDE);
    let all = refs(&own.ok("find", &["写真", "--kind", "task,goal"], None)["data"]["items"]);
    assert!(all.len() > 3);
    let (mut seen, mut after) = (Vec::new(), None::<String>);
    loop {
        let mut args = vec!["写真", "--kind", "task,goal", "--limit", "2"];
        args.extend(after.iter().flat_map(|own| ["--after", own.as_str()]));
        let got = own.ok("find", &args, None);
        seen.extend(refs(&got["data"]["items"]));
        assert_eq!(got["more"]["limited"], all.len() - seen.len());
        match got["more"]["next"].as_str() {
            Some(next) => after = Some(next.into()),
            None => break,
        }
    }
    assert_eq!(seen, all);
    // 語は、分けて渡しても同じ
    let joined = own.ok("find", &["写真 一覧"], None);
    assert_eq!(own.ok("find", &["写真", "一覧"], None), joined);
    for args in [
        &["　"][..],
        &["写真", "--kind", "artifact"],
        &["写真", "--kind", "秘"],
        &["写真", "--after", MISSING],
    ] {
        own.refused("find", args, None, "invalid_input");
    }
}

// ---- 使っている所 ----

fn uses(own: &Caller, args: &[&str]) -> Vec<(String, String, String)> {
    let got = own.ok("links", args, None);
    let items = got["data"]["items"].as_array().unwrap().iter();
    let part = |own: &Value, name: &str| own[name].as_str().unwrap().to_owned();
    items
        .map(|own| (part(own, "ref"), part(own, "role"), part(own, "to")))
        .collect()
}

/// WMH-17。どの行にも、使っている対象の値を、`show` と同じ形で付ける。人向けの文では、初めの値なら書かない
#[test]
fn wmh_17_each_use_carries_the_values_of_the_record_that_uses_it() {
    let (place, person, _) = team();
    let own = place.with(&HUMAN);
    let me = ["--as", person.as_str()];
    let index = json!({"name": "索引作り", "kind": "automation"});
    let index = own.make("actor add", &me, index);
    let doc = |title: &str, ai: Value, external: &str| {
        let input = json!({
            "title": title, "body": "本文", "state": "current", "ai": ai, "external": external,
        });
        own.make("doc add", &me, input)
    };
    let used = doc("使う", open(), "none");
    let narrow = doc("狭い値", no_codex(), "limited");
    for from in [&doc("初めの値", open(), "none"), &narrow] {
        let args = [from, "--as", &person, "--to", &used, "--role", "related"];
        own.ok("link add", &args, None);
    }

    let indexer = place.with(&[("WMH_FOR", "index")]);
    for (reader, args) in [
        (&own, vec![used.as_str(), "--as", &person]),
        (&indexer, vec![used.as_str(), "--as", &index]),
    ] {
        let got = reader.ok("links", &args, None);
        let items = got["data"]["items"].as_array().unwrap();
        assert_eq!(items.len(), 2, "{got}");
        for item in items {
            let at = item["ref"].as_str().unwrap();
            let shown = own.ok("show", &[at, "--as", &person], None)["data"]["items"][0].take();
            for name in ["ai", "external"] {
                assert_eq!(item[name], shown[name], "{at} {name}");
            }
        }
        let limited = items.iter().find(|own| own["external"] == "limited");
        assert_eq!(limited.unwrap()["ai"]["except"]["codex"], "deny");
    }

    let text = own.run(&["links", &used, "--as", &person], None).stdout;
    assert_eq!(
        text.matches("ai: all=allow,codex=deny").count(),
        1,
        "{text}"
    );
    assert_eq!(text.matches("external: limited").count(), 1, "{text}");
    assert_eq!(text.matches("ai: ").count(), 1, "{text}");
    assert_eq!(text.matches("external: ").count(), 1, "{text}");
}

/// どの版で使っているかを示し、外したものと、もう使っていない根拠は返さない
#[test]
fn links_tell_which_version_uses_it() {
    let (place, person, _) = team();
    let own = place.with(&HUMAN);
    let me = ["--as", person.as_str()];
    let doc = |title: &str| {
        let input = json!({"title": title, "body": "本文", "state": "current"});
        own.make("doc add", &me, input)
    };
    let (used, other) = (doc("使う"), doc("ほか"));
    let (one, two) = (format!("{used}@1"), format!("{other}@1"));
    let row = |own: &str, role: &str, to: &str| (own.to_owned(), role.to_owned(), to.to_owned());
    let edit = |op: &str, on: &str, input: Value| {
        let mut args = vec![on, "--as", &person];
        let needs = ["doc revise", "question conclude"].contains(&op);
        args.extend(["--expect", "1"].iter().filter(|_| needs));
        own.ok(op, &args, Some(&input.to_string()));
    };

    // 下書きから外した資料は、もう使っていない。決まった版で使ったものは、その版を示す
    let task =
        json!({"title": "作業", "purpose": "目的", "conditions": ["条件"], "inputs": [one, two]});
    let task = own.make("task add", &me, task);
    assert_eq!(
        uses(&own, &[&other, "--as", &person]),
        [row(&task, "input", &two)]
    );
    edit("task edit", &task, json!({"inputs": [one]}));
    assert_eq!(uses(&own, &[&other, "--as", &person]), []);
    own.ok("task ready", &[&task, "--as", &person], None);
    edit("task edit", &task, json!({"inputs": [two]}));
    let (first, second) = (format!("{task}@1"), format!("{task}@2"));
    assert_eq!(
        uses(&own, &[&used, "--as", &person]),
        [row(&first, "input", &one)]
    );
    assert_eq!(
        uses(&own, &[&other, "--as", &person]),
        [row(&second, "input", &two)]
    );

    // 次の版でも挙げていれば、新しい版だけを示す
    edit(
        "task edit",
        &task,
        json!({"purpose": "次の目的", "inputs": [two]}),
    );
    let third = format!("{task}@3");
    assert_eq!(
        uses(&own, &[&other, "--as", &person]),
        [row(&third, "input", &two)]
    );

    // 作った元は、版ごとに挙げ直す。最後の版だけを示す
    let source = format!("{}@1", doc("元"));
    let artifact =
        json!({"title": "成果物", "kind": "code", "place": "file:a", "made_from": [source]});
    let artifact = own.make("artifact add", &me, artifact);
    let next = json!({"place": "file:b", "made_from": [source]});
    edit("artifact version", &artifact, next);
    assert_eq!(
        uses(&own, &[&source, "--as", &person]),
        [row(&format!("{artifact}@2"), "made_from", &source)]
    );

    // 評価し直すと、前の根拠は使っていない
    let goal = json!({"title": "目標", "outcome": "成果", "assignee": person, "criteria": [{"text": "条件"}]});
    let goal = own.make("goal add", &me, goal);
    own.ok("goal start", &[&goal, "--as", &person], None);
    let shown = own.ok("show", &[&goal, "--as", &person], None);
    let id = shown["data"]["items"][0]["detail"]["criteria"][0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let assess = |evidence: &str| {
        let input = json!({"criterion": id, "result": "met", "evidence": [evidence]});
        edit("goal assess", &goal, input);
    };
    assess(&one);
    let found = uses(&own, &[&used, "--as", &person]);
    assert_eq!(found[1], row(&format!("{goal}@1"), "evidence", &one));
    assess(&two);
    assert_eq!(uses(&own, &[&used, "--as", &person]).len(), 1);

    // 問いの答えと、確定の根拠。外した `link` は返さない
    let ask =
        json!({"kind": "decide", "to": person, "title": "問い", "text": "文", "targets": [one]});
    let question = own.make("question ask", &me, ask);
    edit(
        "question conclude",
        &question,
        json!({"text": "決めた", "evidence": [one]}),
    );
    let link = |op: &str| {
        own.ok(
            op,
            &[
                &question,
                "--as",
                &person,
                "--to",
                &one,
                "--role",
                "reflected_in",
            ],
            None,
        );
    };
    link("link add");
    let asked = format!("{question}@1");
    let mut expected = vec![
        row(&first, "input", &one),
        row(&asked, "target", &one),
        row(&asked, "evidence", &one),
        row(&asked, "reflected_in", &one),
    ];
    assert_eq!(uses(&own, &[&used, "--as", &person]), expected);
    // 同じ記録が何度も出ても、頁の切れ目で落とさず、重ねない
    let (mut seen, mut after) = (Vec::new(), None::<String>);
    loop {
        let mut args = vec![used.as_str(), "--as", &person, "--limit", "1"];
        args.extend(after.iter().flat_map(|own| ["--after", own.as_str()]));
        let got = own.ok("links", &args, None);
        seen.extend(refs(&got["data"]["items"]));
        assert_eq!(got["more"]["limited"], expected.len() - seen.len());
        match got["more"]["next"].as_str() {
            Some(next) => after = Some(next.into()),
            None => break,
        }
    }
    let all: Vec<String> = expected.iter().map(|own| own.0.clone()).collect();
    assert_eq!(seen, all);

    link("link remove");
    expected.pop();
    assert_eq!(uses(&own, &[&used, "--as", &person]), expected);

    // 版が違うものは、後に並べて印を付け、頼まれれば省く
    edit("doc revise", &used, json!({"body": "次の本文"}));
    let now = format!("{used}@2");
    let ask = json!({"kind": "fact", "title": "次", "text": "文", "targets": [now]});
    let next = format!("{}@1", own.make("question ask", &me, ask));
    let got = own.ok("links", &[&now, "--as", &person], None);
    let marks: Vec<&Value> = got["data"]["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|own| &own["other_version"])
        .collect();
    assert_eq!(marks, [false, true, true, true]);
    let same = uses(&own, &[&now, "--as", &person, "--same-version"]);
    assert_eq!(same, [row(&next, "target", &now)]);
    for (args, code) in [
        (&[used.as_str(), "--same-version"][..], "invalid_input"),
        (&[used.as_str(), "--after", MISSING], "invalid_input"),
        (&["使う"], "invalid_input"),
        (&[&format!("{used}@9")], "not_found"),
        (&[&format!("wmh:doc/{MISSING}")], "not_found"),
    ] {
        own.refused("links", &[args, &me].concat(), None, code);
    }
}

/// WMH-13。発端は、それを残した操作が変えたもののすべてについて、そのときの版を示す。前の版への判断を、今の
/// 版へのものと示さない
#[test]
fn wmh_13_a_source_names_the_version_it_was_used_for() {
    let (place, person, agent) = team();
    let own = place.with(&HUMAN);
    let me = ["--as", person.as_str()];
    let commit = "git:abcdef0@abcdef1:docs/a.md";
    let row = |own: &str, role: &str| (own.to_owned(), role.to_owned(), commit.to_owned());
    let find = |to: &str| uses(&own, &[to, "--as", &person]);

    let ask = json!({"kind": "decide", "to": person, "title": "問い", "text": "文"});
    let question = own.make("question ask", &me, ask);
    let conclude = |source: &str| {
        let shown = own.ok("show", &[&question, "--as", &person], None);
        let rev = shown["data"]["items"][0]["rev"].to_string();
        let args = [
            &question, "--as", &person, "--expect", &rev, "--source", source,
        ];
        let input = json!({"text": "決めた", "evidence": [commit]}).to_string();
        own.ok("question conclude", &args, Some(&input));
    };
    let reopen = || {
        own.ok(
            "question reopen",
            &[&question, "--as", &person, "--reason", "見直す"],
            None,
        );
    };
    conclude(commit);
    reopen();
    let (first, second) = (format!("{question}@1"), format!("{question}@2"));
    // 第1版で決めたときの発端は、第2版になっても、第1版で使ったもの
    assert_eq!(
        find(commit),
        [row(&first, "evidence"), row(&first, "source")]
    );
    // 同じ発端を次の版でも使えば、ほかの使い方と同じに、新しい版だけを示す
    conclude(commit);
    assert_eq!(
        find(commit),
        [row(&second, "evidence"), row(&second, "source")]
    );

    // 起票から引き受けまでを一度に行うと、下書きにはなかった版が付く。結ぶ、担当を決めるなど、版を変えない
    // 操作には、そのときの版が付く
    let thread = "acz:thread/01QAP30VM0P3WHJWZ8S2GTZJ0Y";
    let turn = |no: u32| format!("{thread}#turn={no}");
    let at = |no: u32| -> Vec<(String, String)> {
        let found = find(&turn(no)).into_iter();
        found.map(|own| (own.0, own.1)).collect()
    };
    let made = json!({"title": "下書き"}).to_string();
    let args = ["--as", &person, "--source", &turn(1)];
    let draft = own.ok("task add", &args, Some(&made))["data"]["items"][0]["ref"].take();
    let draft = draft.as_str().unwrap();
    let source = "source".to_owned();
    // まだ版のないときに使ったものは、版を付けずに示す。後で版ができても、変わらない
    assert_eq!(at(1), [(draft.to_owned(), source.clone())]);
    let define = json!({"purpose": "目的", "conditions": ["条件"], "assignee": agent}).to_string();
    let args = [draft, "--as", &person, "--source", &turn(2)];
    own.ok("task edit", &args, Some(&define));
    let args = [draft, "--as", &person, "--source", &turn(3)];
    own.ok("task ready", &args, None);
    let version = format!("{draft}@1");
    assert_eq!(
        (at(1), at(2)),
        (
            vec![(draft.into(), source.clone())],
            vec![(draft.into(), source.clone())]
        )
    );
    assert_eq!(at(3), [(version.clone(), source.clone())]);

    // 一つの操作が変えたもののすべてを返す。実行と報告には版がない
    let claude = place.with(&CLAUDE);
    claude.ok("task take", &[draft, "--as", &agent], None);
    let args = [draft, "--as", &agent, "--source", &turn(4)];
    let input = json!({
        "result": "succeeded", "summary": "要点", "body": "本文",
        "artifacts": [{"title": "成果物", "kind": "code", "place": "file:a"}],
    });
    let done = claude.ok("run report", &args, Some(&input.to_string()));
    let mut expected = refs(&done["data"]["items"]);
    expected.sort();
    let mut found: Vec<String> = at(4).into_iter().map(|own| own.0).collect();
    found.sort();
    assert_eq!((found.len(), found), (4, expected));
    // Threadの全体を引くと、同じTaskが、使った所ごとに並ぶ
    let all = find(thread);
    assert_eq!(all.iter().filter(|own| own.0.starts_with(draft)).count(), 4);
}

/// 箇所のある参照は、箇所を比べられるものでだけ引ける
#[test]
fn a_place_in_a_whole_commit_is_refused() {
    let (place, person, _) = team();
    let own = place.with(&HUMAN);
    let commit = "git:abcdef0@abcdef1";
    let error = own.refused(
        "links",
        &[&format!("{commit}#line=6"), "--as", &person],
        None,
        "invalid_input",
    );
    assert!(!error.to_string().contains("abcdef0"), "{error}");
    own.ok("links", &[commit, "--as", &person], None);
}

/// WMH-17、39。参照の中の文字だけを送れないときは、使っていることも示さない。どの箇所で引いても、件数は
/// 変わらない
#[test]
fn wmh_17_a_hidden_heading_cannot_be_probed() {
    let (place, _, agent) = team();
    let doc = |title: &str| {
        let input = json!({"title": title, "body": "本文", "state": "current"});
        place
            .with(&CLAUDE)
            .make("doc add", &["--as", &agent], input)
    };
    let (to, from) = (doc("相手"), doc("結ぶ側"));
    let file = place.dir.join("ai.jsonl");
    let talk = place.with(&CLAUDE).set("WMH_AI", "@ai.jsonl");
    fs::write(&file, json!({"ai": no_codex()}).to_string() + "\n").unwrap();
    let link = |to: &str| {
        let args = [&from, "--as", &agent, "--to", to, "--role", "related"];
        talk.ok("link add", &args, None);
    };
    link(&format!("{to}@1#sec=秘密の見出し"));
    link("file:docs/秘密.md");

    let codex = place.with(&CODEX);
    let count = |spot: &str| {
        let got = codex.ok("links", &[&format!("{to}{spot}")], None);
        assert_eq!(got["data"]["items"], json!([]));
        got["more"]["withheld"].clone()
    };
    for spot in [
        "",
        "@1",
        "@1#sec=秘密の見出し",
        "@1#sec=違う見出し",
        "@1#line=1",
    ] {
        assert_eq!(count(spot), 1, "{spot}");
    }
    // 文字だけで比べる参照では、件数も示さない
    let look = |to: &str| {
        let mut got = codex.ok("links", &[to], None);
        got["data"]["ref"].take();
        got
    };
    assert_eq!(look("file:docs/秘密.md"), look("file:docs/ない.md"));
    assert_eq!(look("file:docs/ない.md")["more"]["withheld"], Value::Null);

    // 送れる相手でも、会話の値を厳しくするなら、文字を出さずに分ける
    fs::write(&file, json!({"ai": open()}).to_string() + "\n").unwrap();
    let got = talk.ok("links", &["file:docs/秘密.md"], None);
    let apart = json!([{"ref": format!("{from}@1"), "ai": no_codex()}]);
    assert_eq!(
        (&got["data"]["items"], &got["data"]["restricted"]),
        (&json!([]), &apart)
    );
    assert!(!fs::read_to_string(&file).unwrap().contains("deny"));
    let got = talk.ok("links", &["file:docs/秘密.md", "--show-restricted"], None);
    assert_eq!(got["data"]["items"][0]["to"], "file:docs/秘密.md");
    assert!(fs::read_to_string(&file).unwrap().contains("deny"));
    // 書けなければ、返さない
    fs::write(&file, "壊れた\n").unwrap();
    let got = talk.ok("links", &["file:docs/秘密.md", "--show-restricted"], None);
    assert_eq!(got["data"]["items"], json!([]));
    assert_eq!(got["warnings"][0]["code"], "value_file_failed");

    let shut = json!({"ai": no_codex()}).to_string();
    place
        .with(&CLAUDE)
        .ok("visibility", &[&to, "--as", &agent], Some(&shut));
    let error = codex.refused("links", &[&to], None, "withheld");
    assert_eq!(error["rule"], "WMH-17");
}

/// 発端を付けて、`person` が操作する引数
fn sourced<'a>(person: &'a str, source: &'a str) -> [&'a str; 4] {
    ["--as", person, "--source", source]
}

/// WMH-17。AIと `index` には、発端が指すWMHの対象が送れないときも、ないときも、`source` を返さず、その1件の
/// `hidden` に示す。人と、ほかの製品やGitの参照には、そのまま返す
#[test]
fn wmh_17_a_source_is_returned_only_when_its_target_can_be_sent() {
    let (place, person, _) = team();
    let human = place.with(&HUMAN);
    let me = ["--as", person.as_str()];
    let index = json!({"name": "索引作り", "kind": "automation"});
    let index = human.make("actor add", &me, index);
    let secret = json!({"title": "架空の控え", "body": "本文", "ai": no_codex()});
    let secret = human.make("doc add", &me, secret);
    let none = "wmh:doc/01QAP8QZ00YYPN7BZNJT28ZW04";
    let git = "git:abcdef0@abcdef1:docs/a.md";
    let start = human.ok("changes", &me, None)["data"]["position"].take();
    let task = |source: &str| {
        let input = json!({"title": "架空の作業"});
        human.make("task add", &sourced(&person, source), input)
    };
    let tasks = [&secret, none, git].map(|source| (task(source), source));
    let ask = json!({"kind": "decide", "to": person, "title": "架空の問い", "text": "文",
        "links": [tasks[0].0], "options": [{"label": "上"}, {"label": "下"}]});
    let question = human.make("question ask", &sourced(&person, &secret), ask);
    let args = [
        &[&*question, "--expect", "1"][..],
        &sourced(&person, &secret),
    ]
    .concat();
    human.ok("question conclude", &args, Some(r#"{"choice": 1}"#));
    let all = [&tasks[..], &[(question, &*secret)]].concat();

    for (reader, who, sees) in [
        ("human", &person, true),
        ("ai:codex", &person, false),
        ("index", &index, false),
    ] {
        let own = place.with(&[("WMH_FOR", reader)]);
        let who = ["--as", who.as_str()];
        let check = |value: &Value, holder: &Value, source: &str| {
            let hidden = holder["hidden"].as_array();
            let hidden = hidden.is_some_and(|own| own.contains(&json!("source")));
            let wanted = match source == git || sees {
                true => (json!(source), false),
                false => (Value::Null, true),
            };
            assert_eq!(
                (value.clone(), hidden),
                wanted,
                "{reader} {source} {holder}"
            );
        };
        let refs: Vec<&str> = all.iter().map(|own| own.0.as_str()).collect();
        let shown = own.ok("show", &[&refs[..], &who].concat(), None);
        for (at, (_, source)) in all.iter().enumerate() {
            let item = &shown["data"]["items"][at];
            check(&item["detail"]["source"], item, source);
        }
        let item = &shown["data"]["items"][3];
        check(&item["detail"]["conclusion"]["source"], item, &secret);

        let after = format!("{}:0", start.as_str().unwrap().split_once(':').unwrap().0);
        let changes = own.ok("changes", &[&["--after", &after][..], &who].concat(), None);
        for (of, source) in &all {
            let past = own.ok("history", &[&[of.as_str()][..], &who].concat(), None);
            let past = past["data"]["events"].as_array().unwrap().iter();
            let told = changes["data"]["items"].as_array().unwrap().iter();
            let told = told.filter(|own| own["ref"].as_str().unwrap().starts_with(of.as_str()));
            let (past, told): (Vec<_>, Vec<_>) = (past.collect(), told.collect());
            assert!(!past.is_empty() && !told.is_empty(), "{reader} {of}");
            past.into_iter()
                .chain(told)
                .for_each(|own| check(&own["source"], own, source));
        }
    }
}

/// WMH-17。どこにも送れない対象でも、状態、回答、受入の変化は、`index` に参照だけを返す。作った操作の変化と、
/// ほかの種類の変化は返さない。AIには件数だけ、人には今までどおり
#[test]
fn wmh_17_the_index_is_told_of_judgments_on_what_can_be_sent_nowhere() {
    const TOLD: [&str; 3] = ["state", "answer", "acceptance"];
    let (place, person, _) = team();
    let human = place.with(&HUMAN);
    let me = ["--as", person.as_str()];
    let index = json!({"name": "索引作り", "kind": "automation"});
    let index = human.make("actor add", &me, index);
    let start = human.ok("changes", &me, None)["data"]["position"].take();
    let start = format!("{}:0", start.as_str().unwrap().split_once(':').unwrap().0);
    let before = human.ok("changes", &["--after", &start, "--as", &person], None);
    let first = before["data"]["position"].as_str().unwrap().to_owned();
    let nowhere = || json!({"all": "deny"});
    // 読む相手ごとに、位置の後の変化を読む
    let since = |after: &str, reader: &str, more: &[&str]| {
        let who = if reader == "index" { &index } else { &person };
        let args = [&["--after", after, "--as", who][..], more].concat();
        place
            .with(&[("WMH_FOR", reader)])
            .ok("changes", &args, None)
    };
    let items = |got: &Value| got["data"]["items"].as_array().unwrap().clone();
    let rev = |on: &str| {
        let own = human.ok("show", &[on, "--as", &person], None);
        own["data"]["items"][0]["rev"].to_string()
    };

    // 作る操作に状態が付いても、どこにも送れない対象は、参照を出さず、件数に数える
    let ready = |title: &str, ai: Value| {
        let input = json!({"title": title, "purpose": "目的", "conditions": ["条件"],
            "assignee": person, "ready": true, "ai": ai});
        human.make("task add", &me, input)
    };
    let closed = ready("架空の下準備", nowhere());
    let decided = json!({"kind": "decide", "to": person, "title": "架空の決めごと", "text": "文",
        "options": [{"label": "上"}, {"label": "下"}], "conclusion": {"choice": 1}, "ai": nowhere()});
    human.make("question ask", &me, decided);
    let all = items(&since(&first, "human", &[]));
    let states = all.iter().filter(|own| own["type"] == "state").count();
    assert_eq!(states, 2, "{all:?}");
    let got = since(&first, "index", &[]);
    assert_eq!(items(&got), Vec::<Value>::new());
    assert_eq!(got["more"]["withheld"], all.len());
    let got = since(&first, "index", &["--type", "state", "--limit", "1"]);
    assert_eq!((items(&got).len(), &got["more"]["limited"]), (0, &json!(0)));

    // 送れる対象は、作る操作の状態も返す。送れない対象も、後の操作の判断は返す
    let narrow = ready("架空の片付け", no_codex());
    let at = rev(&closed);
    let args = [
        &*closed,
        "--as",
        &person,
        "--expect",
        &at,
        "--reason",
        "やめる",
    ];
    human.ok("task cancel", &args, None);
    let got = items(&since(&first, "index", &["--type", "state"]));
    let got: Vec<&str> = got.iter().map(|own| own["ref"].as_str().unwrap()).collect();
    assert_eq!(got.len(), 2, "{got:?}");
    assert!(
        got[0].starts_with(&narrow) && got[1].starts_with(&closed),
        "{got:?}"
    );

    let after = since(&first, "human", &[])["data"]["position"].take();
    let after = after.as_str().unwrap().to_owned();
    let read = |reader: &str, more: &[&str]| since(&after, reader, more);

    let ask = json!({"kind": "decide", "to": person, "title": "架空の問い", "text": "文",
        "options": [{"label": "上"}, {"label": "下"}], "ai": nowhere()});
    let question = human.make("question ask", &me, ask);
    let task = json!({"title": "架空の作業", "purpose": "目的", "conditions": ["条件"],
        "assignee": person, "ai": nowhere()});
    let task = human.make("task add", &me, task);
    // 作っただけでは、参照は出ない
    assert_eq!(items(&read("index", &[])), Vec::<Value>::new());

    let at = rev(&question);
    let args = [
        &*question, "--as", &person, "--expect", &at, "--kind", "answer",
    ];
    human.ok(
        "question answer",
        &[&args[..], &["--text", "上にする"]].concat(),
        None,
    );
    let at = rev(&question);
    let args = [&*question, "--as", &person, "--expect", &at];
    human.ok("question conclude", &args, Some(r#"{"choice": 1}"#));
    human.ok("task ready", &[&task, "--as", &person], None);
    human.ok("task take", &[&task, "--as", &person], None);
    let judge = |op: &str, more: &[&str]| {
        let at = rev(&task);
        let args = [&[&*task, "--as", &person, "--expect", &at][..], more].concat();
        human.ok(op, &args, None);
    };
    let report = || {
        let input = json!({"result": "succeeded", "summary": "要点", "body": "本文"}).to_string();
        let own = human.ok("run report", &[&task, "--as", &person], Some(&input));
        let all = refs(&own["data"]["items"]).into_iter();
        let mut all = all.filter(|own| own.starts_with("wmh:report/"));
        all.next().unwrap()
    };
    report();
    judge("task return", &["--reason", "足りない"]);
    human.ok("run start", &[&task, "--as", &person], None);
    let second = report();
    judge("task accept", &["--report", &second]);

    let all = read("human", &[]);
    let all = items(&all);
    let judged = all
        .iter()
        .filter(|own| TOLD.contains(&own["type"].as_str().unwrap()));
    let judged: Vec<&Value> = judged.collect();
    assert!(judged.len() < all.len(), "{all:?}");
    for kind in TOLD {
        assert!(judged.iter().any(|own| own["type"] == kind), "{kind}");
    }
    // 差し戻しと受入
    assert_eq!(
        judged
            .iter()
            .filter(|own| own["type"] == "acceptance")
            .count(),
        2
    );

    // 索引には、人が見るのと同じ判断を、参照だけで返す
    let got = read("index", &[]);
    assert_eq!(items(&got).iter().collect::<Vec<_>>(), judged);
    assert_eq!(got["more"]["withheld"], all.len() - judged.len());
    for own in items(&got) {
        let mut names: Vec<&str> = own
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        names.sort_unstable();
        assert_eq!(
            names,
            ["actor", "at", "op", "ref", "source", "type"],
            "{own}"
        );
    }
    for reader in ["ai", "ai:codex"] {
        let got = read(reader, &[]);
        assert_eq!(items(&got), Vec::<Value>::new(), "{reader}");
        assert_eq!(got["more"]["withheld"], all.len(), "{reader}");
    }

    // 種類で絞って1件ずつ読んでも、返す分だけを数える
    let kinds = TOLD.join(",");
    let (mut at, mut seen) = (after.clone(), Vec::new());
    loop {
        let args = [
            "--after", &at, "--as", &index, "--type", &kinds, "--limit", "1",
        ];
        let got = place
            .with(&[("WMH_FOR", "index")])
            .ok("changes", &args, None);
        assert_eq!(got["more"]["withheld"], Value::Null);
        seen.extend(items(&got));
        assert_eq!(got["more"]["limited"], judged.len() - seen.len());
        if seen.len() == judged.len() {
            break;
        }
        at = got["data"]["position"].as_str().unwrap().into();
    }
    assert_eq!(seen.iter().collect::<Vec<_>>(), judged);
    let got = read("index", &["--type", "created"]);
    assert_eq!((items(&got).len(), &got["more"]["limited"]), (0, &json!(0)));
    let got = read("ai:codex", &["--type", &kinds, "--limit", "1"]);
    assert_eq!((items(&got).len(), &got["more"]["limited"]), (0, &json!(0)));
}

// ---- 次にすること ----

/// WMH-15。始められるかは、`run start` の答えと同じ。待つ相手を送れなくても、始められないことは示す
#[test]
fn wmh_15_next_agrees_with_starting_a_run() {
    let (place, person, agent) = team();
    let (human, claude) = (place.with(&HUMAN), place.with(&CLAUDE));
    let (me, them) = (["--as", person.as_str()], ["--as", agent.as_str()]);
    let task = |title: &str, ai: Value, take: bool| {
        let input = json!({
            "title": title, "purpose": "目的", "conditions": ["条件"], "assignee": agent, "ready": true,
            "integrate_into": "本体", "ai": ai,
        });
        let own = human.make("task add", &me, input);
        if take {
            claude.ok("task take", &[&[own.as_str()], &them[..]].concat(), None);
        }
        own
    };
    let depend = |on: &str, to: &str, kind: &str| {
        human.ok(
            "task depend",
            &[on, "--as", &person, "--on", to, "--kind", kind],
            None,
        );
    };
    let (free, first, late) = (
        task("自由", open(), true),
        task("先", open(), true),
        task("後", open(), true),
    );
    let secret = task("秘密の先", no_codex(), false);
    let behind = task("秘密を待つ", open(), true);
    depend(&late, &first, "integrated");
    depend(&behind, &secret, "done");
    let wait = [
        &late, "--as", &person, "--kind", "external", "--blocks", "yes", "--text", "返事",
    ];
    human.ok("task wait", &wait, None);
    let wait = [
        &free, "--as", &person, "--kind", "external", "--blocks", "no",
    ];
    human.ok("task wait", &wait, None);
    let ready = task("引き受け前", open(), false);
    depend(&ready, &first, "done");
    claude.ok("run start", &[&[first.as_str()], &them[..]].concat(), None);
    let draft = human.make(
        "task add",
        &me,
        json!({"title": "下書き", "assignee": agent}),
    );

    let next = claude.ok("next", &them, None);
    let tasks = next["data"]["tasks"].as_array().unwrap();
    for own in tasks {
        let on = own["ref"].as_str().unwrap();
        let args = [&[on], &them[..], &["--dry-run"]].concat();
        let start = claude.call("run start", &args, None);
        assert_eq!(own["can_start"], start["ok"], "{own} {start}");
    }
    let row = |own: &str| {
        (0..tasks.len()).find(|at| tasks[*at]["ref"].as_str().unwrap().starts_with(own))
    };
    let order =
        [&free, &behind, &late, &first, &ready, &secret, &draft].map(|own| row(own).unwrap());
    assert_eq!(order, [0, 1, 2, 3, 4, 5, 6]);
    let reasons = |own: &str| {
        let all = tasks[row(own).unwrap()]["reasons"]
            .as_array()
            .unwrap()
            .iter();
        let part = |own: &Value| {
            (
                own["code"].to_string(),
                own["message"].as_str().unwrap().to_owned(),
            )
        };
        all.map(part)
            .map(|(code, text)| format!("{} {text}", code.trim_matches('"')))
            .collect::<Vec<_>>()
    };
    assert_eq!(reasons(&free), [""; 0]);
    assert_eq!(
        reasons(&late),
        [
            "dependency 「先」が、本体 に入るのを待っている",
            "external 外部の都合を待っている：返事"
        ]
    );
    assert_eq!(reasons(&first), ["running 動いている実行がある"]);
    assert_eq!(
        reasons(&ready),
        [
            "not_taken まだ引き受けていない",
            "dependency 「先」が終わるのを待っている"
        ]
    );
    assert_eq!(reasons(&draft), ["draft まだ下書きで、依頼されていない"]);

    let codex = place.with(&CODEX).ok("next", &them, None);
    let own = codex["data"]["tasks"].as_array().unwrap().iter();
    let own: Vec<&Value> = own.filter(|own| own["title"] == "秘密を待つ").collect();
    assert_eq!(
        (&own[0]["can_start"], &own[0]["reasons"], &own[0]["hidden"]),
        (&json!(false), &json!([]), &json!(["reasons"]))
    );
    assert_eq!(codex["more"]["withheld"], 1);
    assert!(!codex.to_string().contains("秘密の先"));
    claude.refused("next", &[], None, "invalid_input");
}

/// 取り組み中のGoalは、結んだTaskがないときと、すべて終わったときに、推進する担当に示す。文で、どちらかが
/// 分かる。送れないTaskは、ないものとして決める（WMH-17）
#[test]
fn goals_without_open_tasks_come_to_the_assignee() {
    const NONE: &str = "まだTaskがない";
    const OVER: &str = "結んだTaskは、すべて終わっている";
    let (place, person, agent) = team();
    let human = place.with(&HUMAN);
    let me = ["--as", person.as_str()];
    let add = |title: &str| {
        let goal = json!({"title": title, "outcome": "成果", "assignee": agent, "criteria": [{"text": "条件"}]});
        human.make("goal add", &me, goal)
    };
    let goal = add("目標");
    let goals = |env: &[(&str, &str)]| {
        let got = place.with(env).ok("next", &["--as", &agent], None);
        assert_eq!(got["more"]["withheld"], 0);
        let all = got["data"]["goals"].as_array().unwrap().iter();
        let part = |own: &Value| {
            let word = own["message"].as_str().unwrap();
            let word = word.split('。').next().unwrap();
            (own["title"].as_str().unwrap().to_owned(), word.to_owned())
        };
        all.map(part).collect::<Vec<_>>()
    };
    let row = |title: &str, word: &str| (title.to_owned(), word.to_owned());
    let task = |ai: Value| {
        human.make(
            "task add",
            &me,
            json!({"title": "作業", "goals": [goal], "ai": ai}),
        )
    };
    let cancel = |own: &str| {
        let args = [own, "--as", &person, "--reason", "不要"];
        human.ok("task cancel", &args, None);
    };
    // 候補の間は、まだ取り組まない
    assert_eq!(goals(&CLAUDE), []);
    human.ok("goal start", &[&goal, "--as", &person], None);
    assert_eq!(goals(&CLAUDE), [row("目標", NONE)]);

    // 送れないTaskだけなら、ないのと同じに答える
    let secret = task(no_codex());
    assert_eq!(
        (goals(&CLAUDE), goals(&CODEX)),
        (vec![], vec![row("目標", NONE)])
    );
    cancel(&secret);
    assert_eq!(
        (goals(&CLAUDE), goals(&CODEX)),
        (vec![row("目標", OVER)], vec![row("目標", NONE)])
    );

    // 送れるTaskがあれば、そのTaskだけで決まる
    let own = task(open());
    assert_eq!((goals(&CLAUDE), goals(&CODEX)), (vec![], vec![]));
    cancel(&own);
    assert_eq!(goals(&CLAUDE), [row("目標", OVER)]);
    task(no_codex());
    assert_eq!(
        (goals(&CLAUDE), goals(&CODEX)),
        (vec![], vec![row("目標", OVER)])
    );

    // 任されたばかりの目標を、先にする
    let late = add("後の目標");
    human.ok("goal start", &[&late, "--as", &person], None);
    assert_eq!(goals(&CODEX), [row("後の目標", NONE), row("目標", OVER)]);
    human.ok(
        "goal abandon",
        &[&late, "--as", &person, "--reason", "やめる"],
        None,
    );
    assert_eq!(goals(&CODEX), [row("目標", OVER)]);
}

/// 差し戻されたままのTaskに、その報告を示す。直す間（新しい実行、失敗の報告、担当の交代、定義の変更）は
/// 残り、受入待ちになるか、中止すると消える。報告を送れなければ、伏せたことだけを示す（WMH-17）
#[test]
fn next_names_the_report_that_was_returned() {
    let (place, person, agent) = team();
    let (human, claude) = (place.with(&HUMAN), place.with(&CLAUDE));
    let them = ["--as", agent.as_str()];
    let input = json!({
        "title": "作業", "purpose": "目的", "conditions": ["条件"], "assignee": agent, "ready": true,
        "ai": open(),
    });
    let task = human.make("task add", &["--as", &person], input);
    let act = |op: &str, args: &[&str]| {
        claude.ok(op, &[&[task.as_str()], &them[..], args].concat(), None)
    };
    let judge = |op: &str, args: &[&str]| {
        let own = human.ok("show", &[&task, "--as", &person], None);
        let rev = own["data"]["items"][0]["rev"].to_string();
        let args = [&[task.as_str(), "--as", &person, "--expect", &rev], args].concat();
        human.ok(op, &args, None)
    };
    let report = |result: &str, ai: Value| {
        let input =
            json!({"result": result, "summary": "要点", "body": "本文", "ai": ai}).to_string();
        let args = [&[task.as_str()], &them[..]].concat();
        let own = claude.ok("run report", &args, Some(&input));
        let items = own["data"]["items"].as_array().unwrap().iter();
        let mut items = items.map(|own| own["ref"].as_str().unwrap());
        items
            .find(|own| own.starts_with("wmh:report/"))
            .unwrap()
            .to_owned()
    };
    let row = |env: &[(&str, &str)]| {
        let got = place.with(env).ok("next", &them, None);
        let own = &got["data"]["tasks"][0];
        (own["returned"].clone(), own["hidden"].clone())
    };
    let seen = || row(&CLAUDE);
    let none = (Value::Null, Value::Null);
    act("task take", &[]);
    assert_eq!(seen(), none);
    let first = report("succeeded", no_codex());
    assert_eq!(seen(), none);

    judge("task return", &["--reason", "足りない"]);
    let told = (json!(first), Value::Null);
    assert_eq!(seen(), told);
    assert_eq!(row(&CODEX), (Value::Null, json!(["returned"])));
    // 直している間は、残る
    act("run start", &[]);
    assert_eq!(seen(), told);
    report("failed", open());
    assert_eq!(seen(), told);
    human.ok(
        "task edit",
        &[&task, "--as", &person, "--purpose", "次の目的"],
        None,
    );
    let leave = json!({"assignee": null}).to_string();
    let args = [&[task.as_str()], &them[..]].concat();
    claude.ok("task edit", &args, Some(&leave));
    act("task take", &[]);
    assert_eq!(seen(), told);

    // 報告し直すと消え、また差し戻されると、新しい方を示す
    let second = report("succeeded", open());
    assert_eq!(seen(), none);
    judge("task return", &["--reason", "まだ足りない"]);
    assert_eq!(seen(), (json!(second), Value::Null));
    let third = report("succeeded", open());
    judge("task accept", &["--report", &third]);
    // 受入の取り消しも、差し戻しと同じ
    human.ok(
        "task correct",
        &[&task, "--as", &person, "--reason", "違った"],
        None,
    );
    assert_eq!(seen(), (json!(third), Value::Null));

    // 中止して戻したら、頼み直しになる
    human.ok(
        "task cancel",
        &[&task, "--as", &person, "--reason", "止める"],
        None,
    );
    human.ok(
        "task reopen",
        &[&task, "--as", &person, "--reason", "戻す"],
        None,
    );
    assert_eq!(seen(), none);
}

// ---- 渡す仕事 ----

/// `brief` と `show` の資料には、今の状態を付け、適用中でないものを見分けられるようにする。`task check` も
/// 知らせる。ほかの製品の資料の状態は、分からない（WMH-17）
#[test]
fn wmh_17_inputs_come_with_their_state() {
    let (place, person, agent) = team();
    let human = place.with(&HUMAN);
    let me = ["--as", person.as_str()];
    let doc = |state: &str, ai: Value| {
        let input =
            json!({"title": format!("文書 {state}"), "body": "本文", "state": state, "ai": ai});
        human.make("doc add", &me, input)
    };
    let (now, old, draft) = (
        doc("current", open()),
        doc("current", open()),
        doc("draft", open()),
    );
    let secret = doc("draft", no_codex());
    let outside = "git:abcdef0@abcdef0:spec.md";
    let task = |inputs: Value| {
        let input = json!({"title": "作業", "purpose": "目的", "conditions": ["条件"], "ready": true,
                           "assignee": agent, "inputs": inputs, "ai": open()});
        human.make("task add", &me, input)
    };
    let at = |own: &str| format!("{own}@1");
    let all = task(json!([
        at(&now),
        at(&old),
        at(&draft),
        at(&secret),
        outside
    ]));
    let rows = |env: &[(&str, &str)], op: &str| {
        let got = place.with(env).ok(op, &[&all, "--as", &agent], None);
        let own = match op {
            "brief" => got["data"]["sections"]["inputs"]["items"].clone(),
            _ => got["data"]["items"][0]["detail"]["inputs"].clone(),
        };
        let own = own.as_array().unwrap().iter();
        let part = |own: &Value| {
            (
                own["ref"].as_str().unwrap().to_owned(),
                own["changed"].clone(),
                own["state"].clone(),
            )
        };
        own.map(part).collect::<Vec<_>>()
    };
    let row = |own: String, changed: Value, state: Value| (own, changed, state);
    let notes = |env: &[(&str, &str)], on: &str| {
        let got = place
            .with(env)
            .ok("task check", &[on, "--as", &agent], None);
        codes(&got["data"]["notes"])
    };
    let expected = |state: &str| {
        vec![
            row(at(&now), json!(false), json!("current")),
            row(at(&old), json!(false), json!(state)),
            row(at(&draft), json!(false), json!("draft")),
            row(at(&secret), json!(false), json!("draft")),
            row(outside.into(), Value::Null, Value::Null),
        ]
    };
    for op in ["brief", "show"] {
        assert_eq!(rows(&CLAUDE, op), expected("current"), "{op}");
    }
    let only = task(json!([at(&old)]));
    assert_eq!(notes(&CLAUDE, &only), [""; 0]);
    // 版を進めずに、別の文書で置き換える
    let args = [
        &old,
        "--as",
        &person,
        "--expect",
        "1",
        "--replaced-by",
        &now,
    ];
    human.ok("doc revise", &args, None);
    for op in ["brief", "show"] {
        assert_eq!(rows(&CLAUDE, op), expected("replaced"), "{op}");
        // 送れない資料は、状態も示さない
        let mut seen = expected("replaced");
        seen.remove(3);
        assert_eq!(rows(&CODEX, op), seen, "{op}");
    }
    assert_eq!(notes(&CLAUDE, &only), ["input_not_current"]);
    let hidden = task(json!([at(&secret)]));
    assert_eq!(notes(&CLAUDE, &hidden), ["input_not_current"]);
    assert_eq!(notes(&CODEX, &hidden), [""; 0]);
}

/// 確定した問いは、作業からも目標からも、`related` でたどれる。未解決のものは `open_questions` にあり、
/// 取り下げたものはどちらにもない。送れない問いは、あることも示さない（WMH-17）
#[test]
fn wmh_17_settled_questions_are_reached_from_a_brief() {
    let (place, person, agent) = team();
    let human = place.with(&HUMAN);
    let me = ["--as", person.as_str()];
    let goal =
        json!({"title": "目標", "criteria": [{"text": "条件"}], "assignee": agent, "ai": open()});
    let goal = human.make("goal add", &me, goal);
    let task = json!({"title": "作業", "purpose": "目的", "conditions": ["条件"], "assignee": agent, "ai": open()});
    let task = human.make("task add", &me, task);
    let ask = |title: &str, ai: Value| {
        let input = json!({"kind": "decide", "to": person, "title": title, "text": "問い",
                           "links": [goal, task], "ai": ai});
        human.make("question ask", &me, input)
    };
    let act = |op: &str, on: &str, args: &[&str]| {
        human.ok(op, &[&[on, "--as", &person], args].concat(), None);
    };
    let settle = |on: &str| {
        act(
            "question conclude",
            on,
            &["--expect", "1", "--text", "答え"],
        )
    };
    let [settled, secret, _, late, gone] = [
        ("決まった", open()),
        ("秘密の決定", no_codex()),
        ("未解決", open()),
        ("保留", open()),
        ("取り下げた", open()),
    ]
    .map(|(title, ai)| ask(title, ai));
    settle(&settled);
    settle(&secret);
    act("question defer", &late, &["--condition", "後で"]);
    act("question withdraw", &gone, &["--reason", "不要"]);

    for on in [&task, &goal] {
        let see = |env: &[(&str, &str)]| {
            let got = place.with(env).ok("brief", &[on, "--as", &agent], None);
            let own = got["data"]["sections"]["related"]["items"]
                .as_array()
                .unwrap();
            let own = own.iter().filter(|own| own["role"] == "question").cloned();
            let titles = got["data"]["sections"]["open_questions"]["items"].clone();
            let titles = titles.as_array().unwrap().iter();
            let titles = titles.map(|own| own["title"].as_str().unwrap().to_owned());
            (
                own.collect::<Vec<_>>(),
                titles.collect::<Vec<_>>(),
                got["data"]["hidden"].clone(),
            )
        };
        let row = |own: &str, title: &str| {
            json!({"ref": format!("{own}@1"), "title": title, "state": "resolved", "role": "question",
            "choice": null, "answer": "答え"})
        };
        let first = row(&settled, "決まった");
        let (related, open, _) = see(&CLAUDE);
        assert_eq!(related, [first.clone(), row(&secret, "秘密の決定")]);
        assert_eq!(open, ["未解決", "保留"]);
        assert_eq!(see(&CODEX), (vec![first], open, Value::Null));
    }
    // 決め直すと、未解決に戻る
    act("question reopen", &settled, &["--reason", "決め直す"]);
    let got = place
        .with(&CODEX)
        .ok("brief", &[&task, "--as", &agent], None);
    assert_eq!(got["data"]["sections"]["related"]["items"], json!([]));
}

/// 値は、入れたもののすべてを合わせたもの。大きさは、約束の数え方で付ける
#[test]
fn a_brief_carries_the_value_of_everything_in_it() {
    let (place, person, agent) = team();
    let human = place.with(&HUMAN);
    let me = ["--as", person.as_str()];
    let input = json!({
        "title": "作業", "purpose": "目的", "conditions": ["条件"], "requester": person, "assignee": agent,
        "ready": true, "integrate_into": "本体", "external": "public", "goals": [],
    });
    let task = human.make("task add", &me, input);
    let see = |own: &Caller, on: &str| own.ok("brief", &[on, "--as", &agent], None)["data"].take();
    let claude = place.with(&CLAUDE);
    let own = see(&claude, &task);
    // 担当と受け入れる人の名前は、外に出せない
    assert_eq!(
        (&own["ai"], &own["external"]),
        (&json!({"all": "allow", "except": {}}), &json!("none"))
    );
    let name = |own: &Value, name: &str| own["sections"][name].clone();
    assert_eq!(name(&own, "scope")["text"], "目的のとおり");
    assert_eq!(name(&own, "integrate_into")["text"], "本体");
    let check = |own: &Value| {
        for (name, part) in own["sections"].as_object().unwrap() {
            let size = match part.get("items") {
                Some(items) => items.to_string().len(),
                None => part["text"].as_str().unwrap_or_default().len(),
            };
            assert_eq!(part["bytes"], size, "{name}");
        }
    };
    check(&own);

    // 権利と許可。引き受ける人の分だけを示す
    let give = |args: &[&str]| {
        human.ok(
            "grant give",
            &[&[task.as_str(), "--as", &person, "--to", &agent], args].concat(),
            None,
        );
    };
    give(&["--right", "accept"]);
    give(&["--right", "answer", "--on-behalf-of", &person]);
    give(&["--right", "own-results"]);
    let own = see(&claude, &task);
    assert_eq!(
        name(&own, "my_rights")["items"],
        json!([{"right": "accept"}, {"right": "answer", "on_behalf_of": person}, {"right": "own-results"}])
    );
    assert_eq!(
        refs(&name(&own, "acceptors")["items"]),
        [person.clone(), agent.clone()]
    );

    // codex に送れない、待つ相手、資料、結び付きを足す
    let hidden = json!({"title": "秘密の先", "integrate_into": "本体", "ai": no_codex()});
    let hidden = human.make("task add", &me, hidden);
    let doc = json!({"title": "秘密の資料", "body": "本文", "state": "current", "ai": no_codex()});
    let doc = human.make("doc add", &me, doc);
    human.ok(
        "task depend",
        &[
            &task,
            "--as",
            &person,
            "--on",
            &hidden,
            "--kind",
            "integrated",
        ],
        None,
    );
    human.ok(
        "link add",
        &[&task, "--as", &person, "--to", &doc, "--role", "related"],
        None,
    );
    let file = place.dir.join("ai.jsonl");
    fs::write(&file, json!({"ai": open()}).to_string() + "\n").unwrap();
    let talk = claude.clone().set("WMH_AI", "@ai.jsonl");
    let own = see(&talk, &task);
    assert_eq!(own["ai"], no_codex());
    check(&own);
    let waits = json!([{
        "code": "dependency", "kind": "integrated", "ref": hidden,
        "message": "「秘密の先」が、本体 に入るのを待っている",
    }]);
    assert_eq!(name(&own, "waits")["items"], waits);
    let roles = |own: &Value| {
        let all = own["sections"]["related"]["items"]
            .as_array()
            .unwrap()
            .iter();
        all.map(|own| own["role"].as_str().unwrap().to_owned())
            .collect::<Vec<_>>()
    };
    assert_eq!(roles(&own), ["depends_on", "related"]);
    let lines = fs::read_to_string(&file).unwrap();
    assert!(
        lines.contains(&format!("{task}@1")) && lines.contains("deny"),
        "{lines}"
    );
    // 会話の値を書けなければ、渡さない
    fs::write(&file, "壊れた\n").unwrap();
    talk.refused("brief", &[&task, "--as", &agent], None, "unavailable");

    let codex = place.with(&CODEX);
    let own = see(&codex, &task);
    assert_eq!(own["ai"], json!({"all": "allow", "except": {}}));
    assert_eq!(own["hidden"], json!(["waits", "related"]));
    assert_eq!(
        (name(&own, "waits")["items"].clone(), roles(&own)),
        (json!([]), vec![])
    );
    assert!(!own.to_string().contains("秘密"));

    // 前の版の定義。今の版ではないことを示す
    let edit = json!({"purpose": "次の目的", "scope": "範囲"}).to_string();
    human.ok("task edit", &[&task, "--as", &person], Some(&edit));
    let (old, now) = (see(&claude, &format!("{task}@1")), see(&claude, &task));
    assert_eq!(
        (&old["changed"], &now["changed"]),
        (&json!(true), &json!(false))
    );
    assert_eq!(
        (&name(&old, "purpose")["text"], &name(&old, "scope")["text"]),
        (&json!("目的"), &json!("目的のとおり"))
    );
    assert_eq!(
        (&now["ref"], &name(&now, "scope")["text"]),
        (&json!(format!("{task}@2")), &json!("範囲"))
    );
    for (on, code) in [
        (doc.as_str(), "invalid_input"),
        (&format!("{task}@3"), "not_found"),
        (&format!("wmh:task/{MISSING}"), "not_found"),
        (&hidden, "withheld"),
    ] {
        codex.refused("brief", &[on, "--as", &agent], None, code);
    }
}

// ---- 版の違い ----

/// WMH-17。違う項目だけを示す。送れない資料だけが違うときは、違いがあることを示さない
#[test]
fn wmh_17_diff_shows_only_what_both_versions_let_through() {
    let (place, person, _) = team();
    let human = place.with(&HUMAN);
    let me = ["--as", person.as_str()];
    let doc = |ai: Value| {
        let input =
            json!({"title": "資料", "body": "1行目\n2行目\n", "state": "current", "ai": ai});
        human.make("doc add", &me, input)
    };
    let (seen, hidden) = (doc(open()), doc(no_codex()));
    let (seen_ref, hidden_ref) = (format!("{seen}@1"), format!("{hidden}@1"));
    let task = json!({"title": "作業", "purpose": "目的", "conditions": ["条件"], "inputs": [seen_ref], "ready": true});
    let task = human.make("task add", &me, task);
    let edit = |op: &str, on: &str, input: Value| {
        let mut args = vec![on, "--as", &person];
        args.extend(["--expect", "1"].iter().filter(|_| op == "doc revise"));
        human.ok(op, &args, Some(&input.to_string()));
    };
    let diff = |env: &[(&str, &str)], on: &str, from: u32, to: u32| {
        let args = [
            &format!("{on}@{from}"),
            &format!("{on}@{to}"),
            "--as",
            &person,
        ];
        place.with(env).ok("diff", &args, None)["data"].take()
    };
    let ai = [("WMH_FOR", "ai:codex")];
    edit(
        "task edit",
        &task,
        json!({"inputs": [seen_ref, hidden_ref]}),
    );
    let whole = json!([{"field": "inputs", "before": [seen_ref], "after": [seen_ref, hidden_ref]}]);
    assert_eq!(diff(&HUMAN, &task, 1, 2)["changes"], whole);
    let own = diff(&ai, &task, 1, 2);
    assert_eq!(
        (&own["changes"], &own["hidden"]),
        (&json!([]), &json!(["inputs"]))
    );
    edit("task edit", &task, json!({"purpose": "次の目的"}));
    let purpose = json!([{"field": "purpose", "before": "目的", "after": "次の目的"}]);
    assert_eq!(diff(&HUMAN, &task, 2, 3)["changes"], purpose);
    assert_eq!(
        diff(&HUMAN, &task, 3, 2)["changes"][0]["before"],
        "次の目的"
    );

    edit(
        "doc revise",
        &seen,
        json!({"body": "1行目\n間\n2行目\n", "note": "足した"}),
    );
    let expected = json!([
        {"field": "body", "before": null, "after": null, "unified": "@@ -1,0 +2 @@\n+間\n"},
        {"field": "note", "before": null, "after": "足した"},
    ]);
    assert_eq!(diff(&HUMAN, &seen, 1, 2)["changes"], expected);

    let goal = human.make(
        "goal add",
        &me,
        json!({
            "title": "目標", "outcome": "成果", "assignee": person, "criteria": [{"text": "条件"}],
        }),
    );
    human.ok("goal start", &[&goal, "--as", &person], None);
    edit(
        "goal edit",
        &goal,
        json!({"criteria": [{"text": "別の条件"}], "outcome": "成果"}),
    );
    let own = diff(&HUMAN, &goal, 1, 2);
    assert_eq!(own["changes"].as_array().unwrap().len(), 1);
    assert_eq!(own["changes"][0]["after"][0]["text"], "別の条件");

    let ask = json!({
        "kind": "decide", "to": person, "title": "問い", "text": "文", "options": [{"label": "一"}, {"label": "二"}],
        "recommended": 1,
    });
    let question = human.make("question ask", &me, ask);
    edit(
        "question edit",
        &question,
        json!({"text": "次の文", "recommended": 2}),
    );
    let names = |own: Value| {
        let all = own["changes"].as_array().unwrap().iter();
        all.map(|own| own["field"].as_str().unwrap().to_owned())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        names(diff(&HUMAN, &question, 1, 2)),
        ["text", "recommended"]
    );
    let artifact = json!({"title": "成果物", "kind": "code", "place": "file:a"});
    let artifact = human.make("artifact add", &me, artifact);
    edit(
        "artifact version",
        &artifact,
        json!({"place": "file:b", "made_from": [seen_ref]}),
    );
    assert_eq!(names(diff(&HUMAN, &artifact, 1, 2)), ["place", "made_from"]);

    let caller = place.with(&ai);
    let of = |on: &str, at: u32| format!("{on}@{at}");
    for (args, code) in [
        (vec![of(&task, 1)], "invalid_input"),
        (vec![of(&task, 1), of(&seen, 1)], "invalid_input"),
        (vec![task.clone(), of(&task, 1)], "invalid_input"),
        (vec![of(&task, 1), of(&task, 9)], "not_found"),
        (vec![of(&hidden, 1), of(&hidden, 1)], "withheld"),
    ] {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        caller.refused("diff", &args, None, code);
    }
}
