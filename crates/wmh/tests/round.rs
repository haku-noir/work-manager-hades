//! 小さな一巡。コマンドだけで、起票から、受入の訂正と再度の受入まで進める（docs/detail.md 13章）。目標を
//! 達成して崩れるまでと、問いの答えを待って始めるまでも、同じに進める。
//!
//! 人が一人、エージェントが二人（実行する人と、受入を任された人）。二人の会話は、codex に送れない。
//! 段ごとに、人、送れるAI（claude）、送れないAI（codex）が、`show`、`changes`、`history` で何を見るかを
//! 確かめる。

mod common;

use std::fs;

use common::{Caller, Place, no_codex};
use serde_json::{Value, json};

/// 二人の会話で書いた文章に、必ず入れる語。codex には、どこにも出てはいけない
const SECRET: &str = "預かった";

struct Round {
    place: Place,
    person: String,
    worker: String,
    reviewer: String,
    task: String,
    position: String,
}

/// 変わった対象
#[derive(Clone, Copy, PartialEq)]
enum On {
    Task,
    Run,
    Report,
}
use On::{Report, Run, Task};

impl Round {
    fn new() -> Self {
        let place = Place::new();
        let person = place.init();
        let add = |name: &str| {
            let own = json!({"name": name, "kind": "agent"});
            place.with(&[]).make("actor add", &["--as", &person], own)
        };
        let (worker, reviewer) = (add("実行する担当"), add("受け入れる担当"));
        for name in ["worker", "reviewer"] {
            let line = json!({"ai": no_codex()}).to_string() + "\n";
            fs::write(place.dir.join(format!("{name}.jsonl")), line).unwrap();
        }
        let start = place.with(&[]).ok("changes", &[], None);
        let position = start["data"]["position"].as_str().unwrap().into();
        Self {
            place,
            person,
            worker,
            reviewer,
            task: String::new(),
            position,
        }
    }

    fn person(&self) -> Caller<'_> {
        self.place.with(&[("WMH_FOR", "human")])
    }

    /// エージェントの会話の中から呼ぶ
    fn agent(&self, name: &str) -> Caller<'_> {
        let own = if name == "worker" {
            &self.worker
        } else {
            &self.reviewer
        };
        let file = format!("@{name}.jsonl");
        let env = [
            ("WMH_FOR", "ai:claude"),
            ("WMH_ACTOR", own),
            ("WMH_AI", &file),
        ];
        self.place.with(&env)
    }

    fn by_person(&self, op: &str, args: &[&str], input: Value) -> Value {
        let args = [&[self.task.as_str(), "--as", &self.person][..], args].concat();
        self.person().ok(op, &args, Some(&input.to_string()))
    }

    fn by_agent(&self, name: &str, op: &str, args: &[&str]) -> Value {
        let args = [&[self.task.as_str()][..], args].concat();
        self.agent(name).ok(op, &args, None)
    }

    /// 判断する前に、今の更新番号を読む
    fn rev(&self) -> String {
        let own = self.agent("reviewer").ok("show", &[&self.task], None);
        own["data"]["items"][0]["rev"].to_string()
    }

    fn report(&self, no: u32) -> String {
        let (summary, body) = (format!("{SECRET}要点{no}"), format!("{SECRET}本文{no}"));
        let args = [
            "--result",
            "succeeded",
            "--summary",
            &summary,
            "--body",
            &body,
        ];
        let done = self.by_agent("worker", "run report", &args);
        assert_eq!(done["warnings"][0]["code"], "stricter_applied");
        done["data"]["items"][1]["ref"].as_str().unwrap().into()
    }

    /// 段の終わりに、三通りの相手で読む。`events` は、前の段の後の変化
    fn look(&mut self, state: &str, report: Option<(&str, &str)>, events: &[(&str, On)]) {
        let own = &*self;
        let next = std::thread::scope(|scope| {
            // 送れるのは、人と claude だけ
            let readers = [("human", true), ("ai:claude", true), ("ai:codex", false)];
            let readers = readers.map(|(who, may)| {
                scope.spawn(move || own.look_as(who, may, state, report, events))
            });
            readers.map(|own| own.join().unwrap())
        });
        // 調べ終えた所は、誰が読んでも同じ
        assert!(next.iter().all(|own| *own == next[0]), "{next:?}");
        [self.position, ..] = next;
    }

    fn look_as(
        &self,
        who: &str,
        may: bool,
        state: &str,
        report: Option<(&str, &str)>,
        events: &[(&str, On)],
    ) -> String {
        let caller = self.place.with(&[("WMH_FOR", who)]);
        let me = ["--as", self.person.as_str()];
        let me = if who == "human" { &me[..] } else { &[] };
        let refs = [Some(self.task.as_str()), report.map(|own| own.0)];
        let refs: Vec<&str> = refs.into_iter().flatten().collect();
        let shown = caller.ok("show", &[&refs[..], me].concat(), None);
        self.check_shown(&shown, state, report, may);

        let after = ["--after", self.position.as_str(), "--limit", "200"];
        let changes = caller.ok("changes", &[&after[..], me].concat(), None);
        // 送れない報告の変化は、件数だけが分かる
        let seen = events.iter().filter(|(_, on)| may || *on != Report);
        let mut expected: Vec<_> = seen.map(|(kind, on)| (*kind, prefix(*on))).collect();
        let withheld = events.len() - expected.len();
        assert_eq!(changes["more"]["withheld"], withheld, "{state}: {changes}");
        let items = changes["data"]["items"].as_array().unwrap().iter();
        let mut got: Vec<(&str, &str)> = items
            .map(|own| {
                let on = own["ref"].as_str().unwrap();
                let on = [Task, Run, Report]
                    .map(prefix)
                    .into_iter()
                    .find(|own| on.starts_with(own));
                (own["type"].as_str().unwrap(), on.unwrap())
            })
            .collect();
        expected.sort_unstable();
        got.sort_unstable();
        assert_eq!(got, expected, "{who} {state}");

        let history = caller.ok("history", &[&[self.task.as_str()][..], me].concat(), None);
        let events = history["data"]["events"].as_array().unwrap();
        let moves = |own: &&Value| ["created", "state"].contains(&own["type"].as_str().unwrap());
        assert_eq!(events.iter().rfind(moves).unwrap()["to"], state);
        if let Some((report, _)) = report {
            let own = caller.call("history", &[&[report][..], me].concat(), None);
            assert_eq!(own["ok"], may, "{own}");
            assert!(may || own["error"]["code"] == "withheld");
        }
        for own in [&shown, &changes, &history] {
            assert!(may || !own.to_string().contains(SECRET), "{state}: {own}");
        }
        changes["data"]["position"].as_str().unwrap().into()
    }

    fn check_shown(&self, shown: &Value, state: &str, report: Option<(&str, &str)>, may: bool) {
        let items = &shown["data"]["items"];
        assert_eq!(
            (&items[0]["status"], &items[0]["state"]),
            (&json!("ok"), &json!(state))
        );
        let detail = &items[0]["detail"];
        let waiting = report.filter(|(_, own)| *own == "pending").map(|own| own.0);
        assert_eq!(detail["report_in_review"], json!(waiting.filter(|_| may)));
        let accepted = state == "done";
        assert_eq!(detail["acceptance"].is_object(), accepted && may);
        // 送れないものがあることだけは、伏せた印で分かる
        let mut hidden = Vec::new();
        if !may {
            hidden.extend(waiting.map(|_| "report_in_review"));
            hidden.extend(accepted.then_some("acceptance"));
        }
        assert_eq!(
            items[0].get("hidden").cloned().unwrap_or(json!([])),
            json!(hidden),
            "{state}"
        );
        let Some((report, now)) = report else { return };
        match may {
            true => {
                assert_eq!(
                    (&items[1]["state"], &items[1]["ai"]),
                    (&json!(now), &no_codex())
                );
                assert!(
                    items[1]["detail"]["body"]
                        .as_str()
                        .unwrap()
                        .starts_with(SECRET)
                );
            }
            false => assert_eq!(items[1], json!({"ref": report, "status": "withheld"})),
        }
    }
}

/// 三通りの相手が見たもの。順は、人、claude、codex
struct Seen {
    /// 開いた対象
    items: Vec<Value>,
    /// 前に見た後の変化の、種類と対象
    changes: Vec<(String, String)>,
    withheld: u64,
}

impl Round {
    /// `refs` を開き、履歴と変化も読む。codex には、二人の会話で書いた文章がどこにも出ないことを確かめる
    fn see(&mut self, refs: &[&str]) -> [Seen; 3] {
        let own = &*self;
        let all = std::thread::scope(|scope| {
            let readers = ["human", "ai:claude", "ai:codex"];
            let readers = readers.map(|who| scope.spawn(move || own.see_as(who, refs)));
            readers.map(|own| own.join().unwrap())
        });
        let [one, two, three] = all;
        assert!(
            one.1 == two.1 && two.1 == three.1,
            "調べ終えた所は、誰が読んでも同じ"
        );
        self.position = one.1;
        [one.0, two.0, three.0]
    }

    fn see_as(&self, who: &str, refs: &[&str]) -> (Seen, String) {
        let caller = self.place.with(&[("WMH_FOR", who)]);
        let me: &[&str] = if who == "human" {
            &["--as", &self.person]
        } else {
            &[]
        };
        let mut shown = caller.ok("show", &[refs, me].concat(), None);
        let after = ["--after", self.position.as_str(), "--limit", "200"];
        let changes = caller.ok("changes", &[&after[..], me].concat(), None);
        let mut told = vec![shown.to_string(), changes.to_string()];
        for (own, item) in refs.iter().zip(shown["data"]["items"].as_array().unwrap()) {
            let history = caller.call("history", &[&[*own][..], me].concat(), None);
            assert_eq!(history["ok"], item["status"] == "ok", "{history}");
            told.push(history.to_string());
        }
        assert!(
            who != "ai:codex" || !told.iter().any(|own| own.contains(SECRET)),
            "{told:?}"
        );
        let text = |own: &Value| own.as_str().unwrap().split('@').next().unwrap().to_owned();
        let items = changes["data"]["items"].as_array().unwrap().iter();
        let seen = Seen {
            items: std::mem::take(shown["data"]["items"].as_array_mut().unwrap()),
            changes: items
                .map(|own| (text(&own["type"]), text(&own["ref"])))
                .collect(),
            withheld: changes["more"]["withheld"].as_u64().unwrap(),
        };
        (seen, text(&changes["data"]["position"]))
    }

    fn rev_of(&self, on: &str) -> String {
        let own = self.agent("worker").ok("show", &[on], None);
        own["data"]["items"][0]["rev"].to_string()
    }

    /// 人が、今の更新番号を付けて判断する
    fn judge(&self, op: &str, on: &str, args: &[&str]) -> Value {
        let rev = self.rev_of(on);
        let args = [&[on, "--as", &self.person, "--expect", &rev], args].concat();
        self.person().ok(op, &args, None)
    }
}

fn prefix(on: On) -> &'static str {
    match on {
        Task => "wmh:task/",
        Run => "wmh:run/",
        Report => "wmh:report/",
    }
}

#[test]
fn a_small_piece_of_work_goes_all_the_way_round() {
    let mut own = Round::new();

    // 起票
    let person = own.person.clone();
    own.task = own.person().make(
        "task add",
        &["--as", &person],
        json!({"title": "一覧を直す"}),
    );
    own.look("draft", None, &[("created", Task)]);

    // 依頼。担当を決め、受入をもう一人に任せる。目的と条件の直しは、項目ごとに残る
    let ready =
        json!({"purpose": "見やすくする", "conditions": ["崩れない"], "assignee": own.worker});
    own.by_person("task edit", &[], ready);
    let reviewer = own.reviewer.clone();
    own.by_person(
        "grant give",
        &[],
        json!({"right": "accept", "to": reviewer}),
    );
    own.by_person("task ready", &["--expect", "3"], json!({}));
    let events = [
        "assignment",
        "edited",
        "edited",
        "rights",
        "version",
        "state",
    ]
    .map(|kind| (kind, Task));
    own.look("ready", None, &events);

    // 引き受けと実行。受入を任されただけの人は、引き受けられない
    let error = own
        .agent("reviewer")
        .refused("task take", &[&own.task], None, "not_permitted");
    assert_eq!(error["rule"], "WMH-8");
    own.by_agent("worker", "task take", &[]);
    own.look("in_progress", None, &[("state", Task)]);
    own.by_agent("worker", "run start", &[]);
    own.look("in_progress", None, &[("created", Run)]);

    // 報告
    let first = own.report(1);
    let reported = [("run", Run), ("created", Report), ("state", Task)];
    own.look("in_review", Some((&first, "pending")), &reported);

    // 差し戻し。読んだときの更新番号が要り、版を付けただけでは足りない（WMH-11）
    let reason = format!("{SECRET}写真で崩れる");
    let current = format!("{}@1", own.task);
    let refused = |args: &[&str], code: &str| {
        let args = [&[current.as_str(), "--reason", &reason][..], args].concat();
        own.agent("reviewer")
            .refused("task return", &args, None, code)
    };
    assert_eq!(
        refused(&[], "invalid_input")["missing"][0]["field"],
        "expect"
    );
    refused(&["--expect", "1"], "conflict");
    let rev = own.rev();
    own.by_agent(
        "reviewer",
        "task return",
        &["--expect", &rev, "--reason", &reason],
    );
    let judged = [("acceptance", Report), ("state", Task)];
    own.look("in_progress", Some((&first, "returned")), &judged);
    let shown = own.agent("worker").ok("show", &[&first], None);
    let returned = &shown["data"]["items"][0]["detail"]["returned"];
    assert_eq!(
        (
            &returned["kind"],
            &returned["reason"],
            &returned["decided_by"]
        ),
        (&json!("returned"), &json!(reason), &json!(own.reviewer))
    );

    // やり直し
    own.by_agent("worker", "run start", &[]);
    let second = own.report(2);
    let again = [&[("created", Run)][..], &reported].concat();
    own.look("in_review", Some((&second, "pending")), &again);

    // 受入。差し戻した報告は、もう受け入れられない（WMH-1）
    let rev = own.rev();
    let old = [own.task.as_str(), "--expect", &rev, "--report", &first];
    assert_eq!(
        own.agent("reviewer")
            .refused("task accept", &old, None, "blocked")["rule"],
        "WMH-1"
    );
    own.by_agent(
        "reviewer",
        "task accept",
        &[
            "--expect",
            &rev,
            "--report",
            &second,
            "--note",
            &format!("{SECRET}注記"),
        ],
    );
    own.look("done", Some((&second, "accepted")), &judged);

    // 受入の訂正
    let wrong = format!("{SECRET}写真でまだ崩れる");
    own.by_agent("reviewer", "task correct", &["--reason", &wrong]);
    own.look("in_progress", Some((&second, "returned")), &judged);
    let shown = own.agent("worker").ok("show", &[&second], None);
    assert_eq!(
        shown["data"]["items"][0]["detail"]["returned"]["kind"],
        "withdrawn"
    );

    // 再び報告。受入を任されていても、自分の結果は、許可がなければ受け入れられない（WMH-22）
    let third = own.report(3);
    let worker = own.worker.clone();
    own.by_person("grant give", &[], json!({"right": "accept", "to": worker}));
    let events = [&again[..], &[("rights", Task)]].concat();
    own.look("in_review", Some((&third, "pending")), &events);
    let rev = own.rev();
    let accept = [own.task.as_str(), "--expect", &rev, "--report", &third];
    let error = own
        .agent("worker")
        .refused("task accept", &accept, None, "not_permitted");
    assert_eq!(
        (&error["rule"], &error["next"]),
        (&json!("WMH-22"), &json!(["grant give"]))
    );
    // 自分で自分に許可は出せない
    let mine = [
        own.task.as_str(),
        "--right",
        "own-results",
        "--to",
        &own.worker,
    ];
    own.agent("worker")
        .refused("grant give", &mine, None, "not_permitted");
    own.by_person(
        "grant give",
        &[],
        json!({"right": "own-results", "to": worker}),
    );
    let rev = own.rev();
    own.by_agent(
        "worker",
        "task accept",
        &["--expect", &rev, "--report", &third],
    );
    let events = [&judged[..], &[("rights", Task)]].concat();
    own.look("done", Some((&third, "accepted")), &events);

    let shown = own.agent("worker").ok("show", &[&own.task], None);
    let detail = &shown["data"]["items"][0]["detail"];
    let acceptance = &detail["acceptance"];
    assert_eq!(
        (
            &acceptance["decided_by"],
            &acceptance["own_result"],
            &acceptance["report"]
        ),
        (&json!(own.worker), &json!(true), &json!(third))
    );
    assert_eq!(detail["runs"].as_array().unwrap().len(), 3);
}

/// 目標の条件の、結果と、「要再確認」の記号
fn standing(goal: &Value) -> (&Value, Vec<&str>) {
    let own = &goal["detail"]["criteria"][0];
    let codes = own["needs_recheck"].as_array().unwrap().iter();
    (
        &own["result"],
        codes.map(|own| own["code"].as_str().unwrap()).collect(),
    )
}

/// 目標を立て、子の目標のTaskを受け入れ、評価して達成する。受入を訂正すると「要再確認」になり、評価し直して、
/// もう一度達成する（WMH-6、7）
#[test]
fn a_goal_is_achieved_shaken_and_achieved_again() {
    let mut own = Round::new();
    let (person, worker) = (own.person.clone(), own.worker.clone());
    let open = json!({"all": "allow"});
    let me = ["--as", person.as_str()];
    let add = |own: &Round, title: &str, criterion: Value| {
        let input =
            json!({"title": title, "assignee": worker, "criteria": [criterion], "ai": open});
        let goal = own.person().make("goal add", &me, input);
        own.person()
            .ok("goal start", &[&goal, "--as", &person], None);
        goal
    };
    let child = add(&own, "子の目標", json!({"text": "崩れない"}));
    let parent = add(
        &own,
        "親の目標",
        json!({"text": "子がそろう", "requires": [child]}),
    );
    let task = json!({
        "title": "一覧を直す", "purpose": "見やすくする", "conditions": ["崩れない"], "ready": true,
        "assignee": worker, "goals": [child], "ai": open,
    });
    own.task = own.person().make("task add", &me, task);
    own.by_agent("worker", "task take", &[]);
    let [_, _, codex] = own.see(&[&parent, &child, &own.task.clone()]);
    assert_eq!(
        (
            &codex.items[0]["detail"]["criteria"][0]["requires"],
            codex.withheld
        ),
        (&json!([child]), 0)
    );
    assert_eq!(codex.items[2]["detail"]["goals"], json!([child]));

    let criterion = |own: &Round, goal: &str| {
        let shown = own.agent("worker").ok("show", &[goal], None);
        shown["data"]["items"][0]["detail"]["criteria"][0]["id"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let (of_child, of_parent) = (criterion(&own, &child), criterion(&own, &parent));
    let assess = |own: &Round, goal: &str, id: &str, evidence: &[&str]| {
        let input = json!({"evidence": evidence, "note": format!("{SECRET}注記")}).to_string();
        own.agent("worker").call(
            "goal assess",
            &[goal, "--criterion", id, "--result", "met"],
            Some(&input),
        )
    };
    let deliver = |own: &Round, no: u32| {
        own.by_agent("worker", "run start", &[]);
        own.report(no)
    };

    // 受け入れる前の報告は、根拠にできない。子が達成されるまで、親の条件も満たせない
    let first = deliver(&own, 1);
    assert_eq!(
        assess(&own, &child, &of_child, &[&first])["error"]["rule"],
        "WMH-6"
    );
    own.judge("task accept", &own.task.clone(), &["--report", &first]);
    assert_eq!(
        assess(&own, &parent, &of_parent, &[])["error"]["refs"],
        json!([child])
    );
    assert_eq!(assess(&own, &child, &of_child, &[&first])["ok"], true);
    own.judge("goal achieve", &child, &[]);
    assert_eq!(assess(&own, &parent, &of_parent, &[])["ok"], true);
    own.judge("goal achieve", &parent, &[]);
    let [human, claude, codex] = own.see(&[&parent, &child]);
    for seen in [&human, &claude] {
        assert_eq!(
            (standing(&seen.items[0]), standing(&seen.items[1])),
            ((&json!("met"), vec![]), (&json!("met"), vec![]))
        );
        assert_eq!(
            seen.items[1]["detail"]["criteria"][0]["evidence"],
            json!([first])
        );
        let judged = [
            ("assessment", &child),
            ("state", &child),
            ("assessment", &parent),
            ("state", &parent),
        ];
        let judged = judged.map(|(kind, on)| (kind.to_owned(), on.clone()));
        assert!(
            judged.iter().all(|own| seen.changes.contains(own)),
            "{:?}",
            seen.changes
        );
    }
    // codex には、満たしたことだけが分かり、送れない報告は伏せる
    assert_eq!(standing(&codex.items[1]).0, "met");
    assert_eq!(codex.items[1]["hidden"], json!(["evidence", "note"]));

    // 受入を訂正する。使っていた目標を知らせ、「要再確認」にするが、達成は取り消さない
    let told = own.person().ok(
        "task correct",
        &[&own.task, "--as", &person, "--reason", "まだ崩れる"],
        None,
    );
    assert!(
        told["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|own| own["code"] == "used_by" && own["ref"] == format!("{child}@1")),
        "{told}"
    );
    let [human, claude, codex] = own.see(&[&parent, &child]);
    for seen in [&human, &claude] {
        assert_eq!(
            standing(&seen.items[1]),
            (&json!("met"), vec!["report_not_accepted"])
        );
        assert_eq!(
            (&seen.items[1]["state"], standing(&seen.items[0]).1),
            (&json!("achieved"), vec![])
        );
    }
    // 送れない報告に何かが起きたことは、示さない（WMH-17）
    assert_eq!(standing(&codex.items[1]), (&json!("met"), vec![]));

    // 子の達成を取り消すと、親も「要再確認」になる
    own.judge("goal reopen", &child, &["--reason", "確かめ直す"]);
    let [_, _, codex] = own.see(&[&parent, &child]);
    assert_eq!(
        (standing(&codex.items[0]).1, &codex.items[0]["state"]),
        (vec!["child_reopened"], &json!("achieved"))
    );
    let rev = own.rev_of(&child);
    let args = [child.as_str(), "--as", &person, "--expect", &rev];
    let error = own.person().refused("goal achieve", &args, None, "blocked");
    assert_eq!(error["missing"][0]["field"], of_child);

    // やり直して、評価し直す。同じ達成には戻らないので、親も評価し直す
    let second = deliver(&own, 2);
    own.judge("task accept", &own.task.clone(), &["--report", &second]);
    assert_eq!(assess(&own, &child, &of_child, &[&second])["ok"], true);
    own.judge("goal achieve", &child, &[]);
    let [human, ..] = own.see(&[&parent, &child]);
    assert_eq!(
        (standing(&human.items[0]).1, standing(&human.items[1]).1),
        (vec!["child_reopened"], vec![])
    );
    own.judge("goal reopen", &parent, &["--reason", "確かめ直す"]);
    assert_eq!(assess(&own, &parent, &of_parent, &[])["ok"], true);
    own.judge("goal achieve", &parent, &[]);
    for seen in own.see(&[&parent, &child]) {
        for goal in &seen.items {
            assert_eq!(
                (&goal["state"], standing(goal)),
                (&json!("achieved"), (&json!("met"), vec![]))
            );
        }
    }
}

/// 問いを尋ね、質問を返し、答え、確定すると、待っていたTaskを始められる（WMH-14、15、21）
#[test]
fn a_task_starts_when_its_question_is_settled() {
    let mut own = Round::new();
    let (person, worker) = (own.person.clone(), own.worker.clone());
    let task = json!({
        "title": "一覧を直す", "purpose": "見やすくする", "conditions": ["崩れない"], "ready": true,
        "assignee": worker, "ai": {"all": "allow"},
    });
    own.task = own.person().make("task add", &["--as", &person], task);
    own.by_agent("worker", "task take", &[]);
    let ask = json!({
        "kind": "decide", "to": person, "title": format!("{SECRET}題"), "text": format!("{SECRET}本文"),
        "options": [{"label": "上"}, {"label": "下"}], "links": [own.task],
    });
    let made = own
        .agent("worker")
        .ok("question ask", &[], Some(&ask.to_string()));
    assert_eq!(made["warnings"][0]["code"], "stricter_applied");
    let question = made["data"]["items"][0]["ref"]
        .as_str()
        .unwrap()
        .split('@')
        .next()
        .unwrap()
        .to_owned();
    let wait = ["--kind", "question", "--on", &question, "--blocks"];
    own.by_person("task wait", &wait, json!({}));

    let task = own.task.clone();
    let start = [task.as_str()];
    let look = |own: &mut Round, state: &str, cleared: bool, kinds: &[&str]| {
        let [human, claude, codex] = own.see(&[&question, &task]);
        for seen in [&human, &claude] {
            assert_eq!(
                (
                    &seen.items[0]["state"],
                    &seen.items[1]["detail"]["waits"][0]["cleared"]
                ),
                (&json!(state), &json!(cleared))
            );
            let told = seen.changes.iter().filter(|(_, on)| *on == question);
            assert_eq!(told.map(|own| own.0.as_str()).collect::<Vec<_>>(), kinds);
        }
        // codex には、送れない問いの答えが出たかも示さない（WMH-17）
        assert_eq!(
            codex.items[0],
            json!({"ref": question, "status": "withheld"})
        );
        assert_eq!(
            (
                &codex.items[1]["detail"]["waits"],
                &codex.items[1]["hidden"]
            ),
            (&json!([]), &json!(["waits"]))
        );
        assert_eq!(codex.withheld, kinds.len() as u64);
        human.items
    };
    look(&mut own, "open", false, &["created"]);
    let error = own
        .agent("worker")
        .refused("run start", &start, None, "blocked");
    assert_eq!(
        (&error["rule"], &error["refs"]),
        (&json!("WMH-15"), &json!([question]))
    );

    // 質問を返しても、答えても、問いは未解決のまま。尋ねた側は、確定できない
    let text = format!("{SECRET}枚数は");
    let counter = [
        question.as_str(),
        "--as",
        &person,
        "--kind",
        "counter",
        "--text",
        &text,
    ];
    own.person().ok("question answer", &counter, None);
    let text = format!("{SECRET}34枚");
    let answer = [question.as_str(), "--kind", "answer", "--text", &text];
    own.agent("worker").ok("question answer", &answer, None);
    let shown = look(&mut own, "open", false, &["answer", "answer"]);
    let answers = shown[0]["detail"]["answers"].as_array().unwrap();
    let answers: Vec<&Value> = answers.iter().map(|own| &own["by"]).collect();
    assert_eq!(answers, [&json!(person), &json!(worker)]);
    own.agent("worker")
        .refused("run start", &start, None, "blocked");
    let conclude = [question.as_str(), "--expect", "3", "--choice", "2"];
    let error = own
        .agent("worker")
        .refused("question conclude", &conclude, None, "not_permitted");
    assert_eq!(error["rule"], "WMH-21");

    own.judge("question conclude", &question, &["--choice", "2"]);
    let shown = look(&mut own, "resolved", true, &["state"]);
    assert_eq!(shown[0]["detail"]["conclusion"]["choice"], 2);
    own.agent("worker").ok("run start", &start, None);
}
