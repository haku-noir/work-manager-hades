//! 小さな一巡。コマンドだけで、起票から、受入の訂正と再度の受入まで進める（docs/detail.md 13章）。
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
