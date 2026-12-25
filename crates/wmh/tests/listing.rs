//! 一覧の絞り込み、並び、続き、読む相手による違いを、コマンドを起動して確かめる。

mod common;

use std::cmp::Reverse;
use std::collections::BTreeSet;
use std::fs;

use common::world::{World, own, reference};
use common::{Place, no_codex};
use serde_json::{Value, json};
use wmh_rules::refs::Kind;

const HUMAN: [(&str, &str); 1] = [("WMH_FOR", "human")];
const CLAUDE: [(&str, &str); 1] = [("WMH_FOR", "ai:claude")];

fn id(own: &str) -> String {
    own.split_once('/').unwrap().1.to_owned()
}

fn refs(own: &Value) -> Vec<String> {
    let all = own.as_array().into_iter().flatten();
    all.map(|own| own["ref"].as_str().unwrap().into()).collect()
}

/// DBから直に読んだ、対象の1件
#[derive(Debug, Clone)]
struct Row {
    own: String,
    id: String,
    state: String,
    ai: Value,
    updated: i64,
    assignee: Option<String>,
    projects: BTreeSet<String>,
}

/// 一覧に頼らずに、`kind` のすべてを、更新の新しい順に読む
fn rows(place: &Place, kind: Kind) -> Vec<Row> {
    let conn = rusqlite::Connection::open(place.db()).unwrap();
    let table = match kind {
        Kind::Doc => "documents".into(),
        _ => format!("{}s", kind.name()),
    };
    let ai = match kind {
        Kind::Actor => "(SELECT ai FROM texts WHERE id = own.name)",
        Kind::Run => "(SELECT ai FROM tasks WHERE id = own.task)",
        _ => "ai",
    };
    let assignee = match kind {
        Kind::Goal | Kind::Task => "assignee",
        _ => "NULL",
    };
    let sql = format!(
        "SELECT id, state, {ai}, (SELECT at FROM acts WHERE op_id = updated_op), {assignee},
           (SELECT group_concat(project) FROM project_links WHERE obj_kind = ?1 AND obj_id = id)
         FROM {table} own"
    );
    let mut all = conn.prepare(&sql).unwrap();
    let all = all.query_map([kind.name()], |row| {
        let id: String = row.get(0)?;
        let ai: Option<String> = row.get(2)?;
        let ai = ai.unwrap_or_else(|| r#"{"all":"allow","except":{}}"#.into());
        let projects: Option<String> = row.get(5)?;
        let projects = projects.unwrap_or_default();
        Ok(Row {
            own: format!("wmh:{}/{id}", kind.name()),
            id,
            state: row.get(1)?,
            ai: serde_json::from_str(&ai).unwrap(),
            updated: row.get(3)?,
            assignee: row.get(4)?,
            projects: projects.split(',').map(Into::into).collect(),
        })
    });
    let mut all: Vec<Row> = all.unwrap().map(Result::unwrap).collect();
    all.sort_by_key(|own| Reverse((own.updated, own.id.clone())));
    all
}

/// 読む相手に送れるか。規則の側を使わずに、約束の決め方から書き直したもの（WMH-17）
fn can_read(reader: &str, ai: &Value) -> bool {
    let except = ai["except"].as_object().unwrap();
    match reader.strip_prefix("ai:") {
        Some(own) => except.get(own).unwrap_or(&ai["all"]) == "allow",
        None if reader == "human" => true,
        None if reader == "index" => ai["all"] == "allow" || !except.is_empty(),
        None => ai["all"] == "allow" && except.is_empty(),
    }
}

/// 例の世界の、いくつかの対象を、読めない相手のあるものに変える
fn mixed(place: &Place) {
    World::full(place);
    for (key, ai) in [
        ("T2", no_codex()),
        ("T13", json!({"all": "deny"})),
        ("N1", no_codex()),
        ("Q1", json!({"all": "deny", "except": {"claude": "allow"}})),
        ("A1", no_codex()),
    ] {
        let input = json!({"ai": ai}).to_string();
        let owner = own(key)["owner"].as_str().unwrap();
        let args = [&reference(key), "--as", &reference(owner)];
        let env = if owner == "U" { HUMAN } else { CLAUDE };
        place.with(&env).ok("visibility", &args, Some(&input));
    }
}

/// 一人の読む相手について、すべての種類と絞り込みの頁を、DBから直に求めたものと比べる。送れなかった、
/// 延べの件数を返す
fn pages(place: &Place, reader: &str) -> usize {
    let (project, lead, indexer) = (reference("P"), reference("L"), reference("X"));
    let mut hidden = 0;
    for kind in Kind::ALL {
        let all = rows(place, *kind);
        let states: BTreeSet<&str> = all.iter().map(|own| own.state.as_str()).collect();
        let two: Vec<&str> = states.iter().copied().take(2).collect();
        let two = two.join(",");
        let mut filters = vec![vec![], vec!["--state", &two]];
        if matches!(kind, Kind::Goal | Kind::Task) {
            filters.push(vec!["--assignee", &lead]);
        }
        if matches!(kind, Kind::Task | Kind::Doc | Kind::Question) {
            filters.push(vec!["--project", &project, "--state", &two]);
        }
        for filter in &filters {
            let has = |name| filter.contains(&name);
            let fits = |own: &&Row| {
                (!has("--state") || two.split(',').any(|state| state == own.state))
                    && (!has("--assignee") || own.assignee == Some(id(&lead)))
                    && (!has("--project") || own.projects.contains(&id(&project)))
            };
            let (open, closed): (Vec<&Row>, Vec<&Row>) = all
                .iter()
                .filter(fits)
                .partition(|own| can_read(reader, &own.ai));
            hidden += closed.len();
            let caller = place.with(&[("WMH_FOR", reader)]);
            let limit = if reader == "ai:codex" { 2 } else { 200 };
            let (mut at, mut left) = (None, &open[..]);
            loop {
                let size = limit.to_string();
                let mut args = vec![kind.name(), "--limit", &size];
                if reader == "index" {
                    args.extend(["--as", &indexer]);
                }
                args.extend(filter);
                args.extend(at.iter().flat_map(|at: &String| ["--after", at.as_str()]));
                let got = caller.ok("list", &args, None);
                let (page, rest) = left.split_at(left.len().min(limit));
                let page: Vec<&str> = page.iter().map(|own| own.own.as_str()).collect();
                let why = format!("{reader} {args:?}");
                assert_eq!(refs(&got["data"]["items"]), page, "{why}");
                let more = &got["more"];
                assert_eq!(more["limited"], rest.len(), "{why}");
                // 絞り込んだときは、0件でも示さない
                let told = filter.is_empty().then_some(closed.len());
                assert_eq!(more["withheld"], json!(told), "{why}");
                for own in &closed {
                    assert!(!got["data"].to_string().contains(&own.id), "{why}");
                }
                let next = more["next"].as_str();
                assert_eq!(next.is_some(), !rest.is_empty(), "{why}");
                let Some(next) = next else { break };
                assert_eq!(
                    page.last(),
                    Some(&format!("wmh:{}/{next}", kind.name()).as_str())
                );
                (at, left) = (Some(next.to_owned()), rest);
            }
        }
    }
    hidden
}

/// WMH-17、39。どの種類、相手、絞り込みでも、返すものは、送れないものを除いた一覧と同じ。上限で
/// 区切っても、並び、残りの件数、続きの位置は、送れないものがあることで変わらない
#[test]
fn wmh_17_pages_are_those_of_a_world_without_the_withheld() {
    let place = Place::new();
    mixed(&place);
    let hidden: usize = std::thread::scope(|scope| {
        let place = &place;
        let each = ["ai:claude", "ai:codex", "index", "ai"];
        let each = each.map(|reader| scope.spawn(move || pages(place, reader)));
        each.map(|own| own.join().unwrap()).iter().sum()
    });
    // 送れないものが、十分に混ざっている
    assert!(hidden >= 40, "{hidden}");

    // 続きの位置に、送れないものを渡しても、ないものと同じに断る
    let caller = place.with(&[("WMH_FOR", "ai:codex")]);
    let refuse =
        |after: &str| caller.refused("list", &["task", "--after", after], None, "invalid_input");
    let missing = refuse("01QAP8QZ00YYPN7BZNJT28ZW04");
    assert_eq!(refuse(&id(&reference("T2"))), missing);
    // ほかの種類のものも、位置にはならない
    assert_eq!(refuse(&id(&reference("N1"))), missing);
    // 絞り込みから外れたものは、位置として使える
    let (after, args) = (
        id(&reference("T8")),
        ["task", "--state", "in_progress", "--after"],
    );
    let got = caller.ok("list", &[&args[..], &[&after]].concat(), None);
    assert_eq!(
        refs(&got["data"]["items"]),
        ["T5", "T3", "T1"].map(reference)
    );
}

/// 絞り込みの値と、使える種類
#[test]
fn wrong_filters_are_refused() {
    let place = Place::new();
    mixed(&place);
    let caller = place.with(&[("WMH_FOR", "ai:codex")]);
    let (project, goal, lead) = (reference("P"), reference("G1"), reference("L"));
    for args in [
        &["task", "--state", "秘"][..],
        &["task", "--state", "ready,"],
        &["doc", "--state", "ready"],
        &["task", "--project", &goal],
        &["task", "--assignee", "秘"],
        &["report", "--project", &project],
        &["goal", "--goal", &goal],
        &["doc", "--assignee", &lead],
        &["task", "--depth", "children"],
        &["task", "--goal", &goal, "--depth", "秘"],
        &["task", "--limit", "0"],
        &["task", "--limit", "201"],
        &["task", "--after", "秘"],
    ] {
        let error = caller.refused("list", args, None, "invalid_input");
        assert!(!error.to_string().contains('秘'), "{error}");
    }
    let error = caller.refused("list", &["秘"], None, "unsupported");
    assert!(!error.to_string().contains('秘'), "{error}");
    for (name, kind) in [
        ("--project", "project"),
        ("--goal", "goal"),
        ("--assignee", "actor"),
    ] {
        let missing = format!("wmh:{kind}/01QAP8QZ00YYPN7BZNJT28ZW04");
        caller.refused("list", &["task", name, &missing], None, "not_found");
    }
}

/// `--goal` は、直接結んだもの、その内訳、必要な子の目標のものを、道の順に返す。読めないものの先は、
/// たどらない（WMH-17）
#[test]
fn wmh_17_tasks_of_a_goal_are_found_only_through_what_can_be_read() {
    let place = Place::new();
    let person = place.init();
    let human = place.with(&HUMAN);
    let me = ["--as", person.as_str()];
    let goal = |title: &str, requires: Value, ai: Value| {
        let criteria = json!([{"text": "条件", "requires": requires}]);
        let input = json!({"title": title, "outcome": "成果", "criteria": criteria, "ai": ai});
        human.make("goal add", &me, input)
    };
    let task = |goals: Value, parent: Option<&String>, ai: Value| {
        let mut input = json!({"title": "架空の題", "goals": goals, "ai": ai});
        if let Some(parent) = parent {
            input["parent"] = json!(parent);
        }
        human.make("task add", &me, input)
    };
    let open = || json!({"all": "allow"});
    let far = goal("遠い", json!([]), open());
    let shut = goal("閉じた", json!([far]), no_codex());
    let near = goal("近い", json!([]), open());
    let top = goal("上", json!([near, shut]), open());

    let of_far = task(json!([far]), None, open());
    let of_near = task(json!([near]), None, open());
    let first = task(json!([top]), None, open());
    let closed = task(json!([top]), None, no_codex());
    let child = task(json!([]), Some(&first), open());
    let under = task(json!([]), Some(&child), open());
    let behind = task(json!([]), Some(&closed), open());
    // 二つの道で見つかるものは、先の道で一度だけ
    let both = task(json!([top, near]), Some(&first), open());
    let below_near = task(json!([]), Some(&of_near), open());

    let list = |reader: &str, depth: &str, more: &[&str]| {
        let args = ["task", "--goal", &top, "--depth", depth, "--as", &person];
        let args = [&args[..], more].concat();
        let got = place.with(&[("WMH_FOR", reader)]).ok("list", &args, None);
        let items = got["data"]["items"].as_array().unwrap().iter();
        let items = items.map(|own| {
            let text = |name: &str| own[name].as_str().unwrap().to_owned();
            (text("ref"), text("via"))
        });
        (items.collect::<Vec<_>>(), got["more"].clone())
    };
    let row = |own: &String, via: &str| (own.clone(), via.to_owned());
    let direct = [
        row(&first, "direct"),
        row(&closed, "direct"),
        row(&both, "direct"),
    ];
    let under_all = [
        row(&child, "child"),
        row(&under, "child"),
        row(&behind, "child"),
    ];
    let sub = [
        row(&of_far, "subgoal"),
        row(&of_near, "subgoal"),
        row(&below_near, "subgoal"),
    ];
    assert_eq!(list("human", "direct", &[]).0, direct);
    assert_eq!(
        list("human", "children", &[]).0,
        [&direct[..], &under_all].concat()
    );
    let all = [&direct[..], &under_all, &sub].concat();
    assert_eq!(list("human", "subgoals", &[]).0, all);

    // `closed` と、その先の `behind`、`shut` の先の `of_far` は出ず、件数も示さない
    let kept: Vec<_> = all
        .iter()
        .filter(|own| ![&closed, &behind, &of_far].contains(&&own.0))
        .cloned()
        .collect();
    let (found, more) = list("ai:codex", "subgoals", &[]);
    assert_eq!((found, &more["withheld"]), (kept.clone(), &Value::Null));
    let mut paged = Vec::new();
    let mut after: Option<String> = None;
    loop {
        let mut args = vec!["--limit", "2"];
        args.extend(after.iter().flat_map(|own| ["--after", own.as_str()]));
        let (found, more) = list("ai:codex", "subgoals", &args);
        paged.extend(found);
        assert_eq!(more["limited"], kept.len() - paged.len());
        assert_eq!(more["withheld"], Value::Null);
        match more["next"].as_str() {
            Some(next) => after = Some(next.into()),
            None => break,
        }
    }
    assert_eq!(paged, kept);

    // 目標やProjectを送れなければ、断る。続きの位置に、見つからないものは使えない
    let codex = place.with(&[("WMH_FOR", "ai:codex")]);
    codex.refused("list", &["task", "--goal", &shut], None, "withheld");
    let project = human.make(
        "project add",
        &me,
        json!({"title": "閉じた", "ai": no_codex()}),
    );
    codex.refused("list", &["task", "--project", &project], None, "withheld");
    let refuse = |own: &String| {
        let own = own.split_once('/').unwrap().1;
        let args = [
            "task", "--goal", &top, "--depth", "subgoals", "--after", own,
        ];
        codex.refused("list", &args, None, "invalid_input")
    };
    assert_eq!(refuse(&behind), refuse(&closed));
    assert_eq!(refuse(&of_far), refuse(&closed));
}

/// WMH-39。報告の題は、Taskの題から作る。報告だけを緩めても、Taskの値も合わせて、分けるかを決める
#[test]
fn wmh_39_a_report_is_set_apart_by_the_title_it_shows() {
    let place = Place::new();
    World::full(&place);
    let (person, report, task) = (reference("U"), reference("R0"), reference("T5"));
    let set = |on: &str, ai: Value| {
        let input = json!({"ai": ai}).to_string();
        let args = [on, "--as", &person];
        place.with(&HUMAN).ok("visibility", &args, Some(&input));
    };
    set(&task, no_codex());
    set(&report, json!({"all": "allow"}));
    let file = place.dir.join("ai.jsonl");
    fs::write(&file, "{\"ai\":{\"all\":\"allow\"}}\n").unwrap();
    let own = place.with(&CLAUDE).set("WMH_AI", "@ai.jsonl");
    let args = ["report", "--state", "recorded"];
    let got = own.ok("list", &args, None);
    let apart = json!([{"ref": report, "ai": no_codex()}]);
    assert_eq!(got["data"]["restricted"], apart);
    assert!(!fs::read_to_string(&file).unwrap().contains("deny"));
    // 見せるよう頼めば、題を返し、書き足す
    let got = own.ok("list", &[&args[..], &["--show-restricted"]].concat(), None);
    assert_eq!(refs(&got["data"]["items"]), [report]);
    assert!(fs::read_to_string(&file).unwrap().contains("deny"));
}
