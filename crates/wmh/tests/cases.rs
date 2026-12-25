//! 架空の二つの案件を、コマンドだけで、`init` から達成まで進める（`docs/detail.md` 13章の7）。
//!
//! 使ってよいIDと更新番号は、その人が受け取った出力に出てきたものだけ（[`Desk`] が確かめる）。DBは見ない。
//! 人だけの案件は人向けの文だけを、エージェントとの案件は `--json` だけを読んで進める。終わりに、控えを別の
//! 場所で戻し、文章を一つ消し、全部を書き出して読む。

mod common;

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use common::{Caller, Place, shape};
use regex::Regex;
use serde_json::{Value, json};

static ULID: LazyLock<Regex> = LazyLock::new(|| Regex::new("[0-9A-HJKMNP-TV-Z]{26}").unwrap());
static REV: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#""?rev"?: ?(\d+)"#).unwrap());

/// 一人の手元。出力で見たものだけを、次に使える
struct Desk<'a> {
    caller: Caller<'a>,
    /// 操作する人。人は `--as` で、エージェントは環境変数で渡す
    me: String,
    person: bool,
    seen: RefCell<BTreeSet<String>>,
}

impl<'a> Desk<'a> {
    /// 自分のIDだけは、管理者から聞いている
    fn new(place: &'a Place, me: &str, person: bool) -> Self {
        let caller = match person {
            true => place.with(&[("WMH_FOR", "human")]),
            false => place.with(&[("WMH_FOR", "ai:claude"), ("WMH_ACTOR", me)]),
        };
        let seen = ULID.find_iter(me).map(|own| own.as_str().to_owned());
        Self {
            caller,
            me: me.into(),
            person,
            seen: RefCell::new(seen.collect()),
        }
    }

    /// 見ていないIDか更新番号を使っていれば、止まる
    fn check(&self, text: &str) {
        for own in ULID.find_iter(text) {
            let seen = self.seen.borrow().contains(own.as_str());
            assert!(seen, "出力にないIDを使った: {text}");
        }
    }

    fn learn(&self, text: &str) {
        let mut seen = self.seen.borrow_mut();
        seen.extend(ULID.find_iter(text).map(|own| own.as_str().to_owned()));
        let revs = REV.captures_iter(text);
        seen.extend(revs.map(|own| format!("rev {}", &own[1])));
    }

    /// 呼んで、終了コードと、標準出力と標準エラーを返す
    fn call(&self, op: &str, args: &[&str], input: Option<Value>, json: bool) -> (i32, String) {
        let input = input.map(|own| own.to_string());
        let mut all: Vec<&str> = op.split(' ').chain(args.iter().copied()).collect();
        if self.person {
            all.extend(["--as", &self.me]);
        }
        if input.is_some() {
            all.extend(["--input", "-"]);
        }
        if json {
            all.push("--json");
        }
        self.check(&all.join(" "));
        self.check(input.as_deref().unwrap_or_default());
        if let Some(at) = all.iter().position(|own| *own == "--expect") {
            let rev = format!("rev {}", all[at + 1]);
            assert!(self.seen.borrow().contains(&rev), "見ていない番号: {all:?}");
        }
        let out = self.caller.run(&all, input.as_deref().map(str::as_bytes));
        if json {
            shape::check(op, &out.json(), out.code);
        }
        let told = match json || out.code == 0 {
            true => out.stdout,
            false => out.stderr,
        };
        self.learn(&told);
        (out.code, told)
    }

    // ---- 人向けの文を読む ----

    fn read(&self, op: &str, args: &[&str]) -> String {
        self.write(op, args, None)
    }

    fn write(&self, op: &str, args: &[&str], input: Option<Value>) -> String {
        let (code, told) = self.call(op, args, input, false);
        assert_eq!(code, 0, "{op} {args:?}: {told}");
        told
    }

    /// 断られ、次にすることを `told` で知る
    fn stopped(&self, op: &str, args: &[&str], input: Option<Value>, told: &str) {
        let (code, own) = self.call(op, args, input, false);
        assert_ne!(code, 0, "{op} {args:?}: {own}");
        assert!(own.contains(told), "{told}: {own}");
    }

    // ---- JSONを読む ----

    fn ok(&self, op: &str, args: &[&str], input: Option<Value>) -> Value {
        let (_, told) = self.call(op, args, input, true);
        let own: Value = serde_json::from_str(&told).unwrap();
        assert_eq!(own["ok"], true, "{op} {args:?}: {own}");
        own["data"].clone()
    }

    fn refused(&self, op: &str, args: &[&str], input: Option<Value>, code: &str) -> Value {
        let (_, told) = self.call(op, args, input, true);
        let own: Value = serde_json::from_str(&told).unwrap();
        assert_eq!(own["error"]["code"], code, "{op} {args:?}: {own}");
        own["error"].clone()
    }
}

/// 一覧の、`word` が始めの行にある1件。続きの行は、字下げしてある
fn part(told: &str, word: &str) -> String {
    let mut all: Vec<String> = Vec::new();
    for line in told.lines() {
        match (line.starts_with(' '), all.last_mut()) {
            (true, Some(last)) => *last += &format!("{line}\n"),
            _ => all.push(format!("{line}\n")),
        }
    }
    let first = |own: &&String| own.lines().next().unwrap().contains(word);
    let mut found = all.iter().filter(first);
    let own = found.next().unwrap_or_else(|| panic!("{word}: {told}"));
    assert!(found.next().is_none(), "二つある {word}: {told}");
    own.clone()
}

/// 項目の値。始めに出てくるもの
fn field(told: &str, name: &str) -> String {
    common::told(told, name).unwrap_or_else(|| panic!("{name}: {told}"))
}

/// 参照から、版を除く
fn plain(own: &str) -> String {
    own.split('@').next().unwrap().into()
}

/// 達成条件の一つのID。条件の文で選ぶ
fn criterion(goal: &str, word: &str) -> String {
    let (_, all) = goal.split_once("  criteria:\n").unwrap();
    let mut all = all.split("    - ").filter(|own| own.contains(word));
    field(all.next().unwrap_or_else(|| panic!("{word}: {goal}")), "id")
}

/// 番のもののうち、題が合う一つ
fn turn<'v>(inbox: &'v Value, kind: &str, title: &str) -> &'v Value {
    let all = inbox["items"].as_array().unwrap().iter();
    let mut all = all.filter(|own| own["kind"] == kind && own["title"] == title);
    all.next()
        .unwrap_or_else(|| panic!("{kind} {title}: {inbox}"))
}

fn text(own: &Value) -> String {
    own.as_str().unwrap_or_else(|| panic!("{own}")).into()
}

// ---- 人だけの案件 ----

const LEAK: &str = "倉庫の暗証は桜の木の下";

/// 予告編を作る。監督と、編集の二人。人向けの文だけを読む
#[test]
fn people_make_a_film_from_init_to_achievement() {
    let place = Place::new();
    let out = place.run(&["init", "--admin-name", "監督"]);
    assert_eq!(out.code, 0, "{}", out.stderr);
    let boss = Desk::new(&place, &field(&out.stdout, "admin"), true);
    let join = |name: &str| {
        let own = boss.read("actor add", &["--name", name, "--kind", "person"]);
        field(&own, "ref")
    };
    let editor = Desk::new(&place, &join("編集"), true);
    let second = Desk::new(&place, &join("応援の編集"), true);

    // 二つの目標。足りないものは、断る文が教える
    let me = boss.me.clone();
    let film = ["--title", "予告編を公開できる形にする", "--assignee", &me];
    let film = plain(&field(&boss.read("goal add", &film), "ref"));
    boss.stopped("goal start", &[&film], None, "次にできること: goal edit");
    let both = json!({"criteria": [{"text": "30秒に収まっている"}, {"text": "見どころが伝わる"}]});
    boss.write("goal edit", &[&film], Some(both));
    boss.read("goal start", &[&film]);
    let ways = ["--title", "試写の進め方をよくする", "--assignee", &me];
    let one = json!({"criteria": [{"text": "一日で感想がそろう"}]});
    let ways = plain(&field(&boss.write("goal add", &ways, Some(one)), "ref"));
    boss.read("goal start", &[&ways]);

    // 編集と試写を頼む。試写は、編集が終わるのを待つ。試写は、二つの目標のためのもの
    let ask = |title: &str, purpose: &str, condition: &str, goals: &[&str]| {
        let args = ["--title", title, "--purpose", purpose, "--assignee"];
        let args = [&args[..], &[&editor.me, "--ready"]].concat();
        let more = json!({"conditions": [condition], "goals": goals});
        plain(&field(&boss.write("task add", &args, Some(more)), "ref"))
    };
    boss.stopped(
        "task add",
        &["--title", "編集する", "--purpose", "つなぐ", "--ready"],
        None,
        "conditions",
    );
    // 担当のIDは、登録した時に見ている
    let cut = ask("編集する", "素材を一本につなぐ", "30秒に収める", &[&film]);
    let show = ask(
        "試写をする",
        "感想を集める",
        "3人に見てもらう",
        &[&film, &ways],
    );
    boss.read("task depend", &[&show, "--on", &cut, "--kind", "done"]);

    // 編集の人は、自分の番を `next` で知る
    let told = editor.read("next", &[]);
    assert!(part(&told, "試写をする").contains("「編集する」が終わるのを待っている"));
    let mine = part(&told, "編集する");
    assert!(mine.contains("まだ引き受けていない"), "{mine}");
    let task = field(&mine, "ref");
    editor.read("task take", &[&task]);
    assert_eq!(field(&editor.read("next", &[]), "can_start"), "はい");
    editor.read("run start", &[&task]);

    // 迷ったことを尋ねる。監督は、`inbox` で知って答える
    let question =
        json!({"options": [{"label": "静かな曲"}, {"label": "速い曲"}], "links": [plain(&task)]});
    // 宛先は、自分の作業の依頼者
    let asked = field(&editor.read("show", &[&task]), "requester");
    editor.write(
        "question ask",
        &[
            "--kind",
            "decide",
            "--title",
            "曲を選ぶ",
            "--text",
            "どちらにするか",
            "--to",
            &asked,
        ],
        Some(question),
    );
    let mine = part(&boss.read("inbox", &[]), "question_decide");
    let on = field(&mine, "ref");
    assert!(boss.read("show", &[&on]).contains("label: 速い曲"));
    let args = [
        on.as_str(),
        "--choice",
        "2",
        "--expect",
        &field(&mine, "rev"),
    ];
    boss.read("question conclude", &args);
    let found = part(
        &editor.read("find", &["曲を選ぶ", "--kind", "decision"]),
        "曲を選ぶ",
    );
    let shown = editor.read("show", &[&field(&found, "ref")]);
    assert_eq!(
        field(&shown[shown.find("conclusion:").unwrap()..], "choice"),
        "2"
    );

    // 作ったものと一緒に報告する
    let made =
        json!({"artifacts": [{"title": "予告編", "kind": "映像", "place": "棚1/予告編-1.mp4"}]});
    let report = |body: &str, summary: &str| {
        [
            "--result",
            "succeeded",
            "--summary",
            summary,
            "--body",
            body,
        ]
        .map(str::to_owned)
    };
    let send = |desk: &Desk, on: &str, own: &[String], more: Option<Value>| {
        let args: Vec<&str> = [on]
            .into_iter()
            .chain(own.iter().map(String::as_str))
            .collect();
        desk.write("run report", &args, more)
    };
    let body = format!("34秒になった。{LEAK}");
    send(&editor, &task, &report(&body, "つないだ"), Some(made));

    // 監督が見て、差し戻す
    let review = |title: &str| {
        let told = boss.read("inbox", &[]);
        let mine = part(&told, title);
        assert!(mine.contains("（task_review）"), "{mine}");
        let on = field(&mine, "ref");
        let shown = boss.read("show", &[&on]);
        let report = field(&shown, "report_in_review");
        (on, field(&mine, "rev"), report)
    };
    let (on, rev, sent) = review("編集する");
    assert!(boss.read("show", &[&sent]).contains("34秒になった"));
    let why = ["--reason", "30秒を超えている"];
    boss.read(
        "task return",
        &[&[on.as_str(), "--expect", &rev], &why[..]].concat(),
    );

    // 担当を替える。前の担当の実行は、前の担当のまま残る
    boss.read(
        "task edit",
        &[&on, "--assignee", &second.me, "--reason", "応援を頼む"],
    );
    let mine = part(&second.read("next", &[]), "編集する");
    assert_eq!(field(&mine, "can_start"), "はい");
    let task = field(&mine, "ref");
    // 差し戻された理由と、直す成果物は、`next` が示す、前の報告にある
    let old = second.read("show", &[&field(&mine, "returned")]);
    assert!(old.contains("30秒を超えている"));
    assert_eq!(field(&old, "executor"), editor.me);
    let film_file = Regex::new("wmh:artifact/[0-9A-Z]{26}").unwrap();
    let film_file = film_file.find(&old).unwrap().as_str().to_owned();
    second.read("run start", &[&task]);
    let next = json!({"artifacts": [{"artifact": film_file, "place": "棚1/予告編-2.mp4"}]});
    send(&second, &task, &report("29秒にした", "縮めた"), Some(next));
    let accept = |title: &str| {
        let (on, rev, report) = review(title);
        boss.read("task accept", &[&on, "--expect", &rev, "--report", &report]);
        report
    };
    let cut_report = accept("編集する");

    // 編集が終わったので、試写ができる
    let watch = |title: &str, body: &str| {
        let mine = part(&editor.read("next", &[]), title);
        let task = field(&mine, "ref");
        editor.read("task take", &[&task]);
        editor.read("run start", &[&task]);
        send(&editor, &task, &report(body, "見てもらった"), None);
        accept(title)
    };
    let seen = watch(
        "試写をする",
        "3人のうち1人だけが、見どころを言えた。感想は一日でそろった",
    );

    // 作業はすべて終わったが、目標は未達のまま。次の手は、`next` が促す
    let told = boss.read("next", &[]);
    assert!(part(&told, "予告編を公開できる形にする").contains("次の手を決める"));
    let assess = |goal: &str, word: &str, result: &str, report: &str| {
        let id = criterion(&boss.read("show", &[goal]), word);
        let args = [goal, "--criterion", &id, "--result", result];
        boss.write("goal assess", &args, Some(json!({"evidence": [report]})));
    };
    assess(&film, "30秒", "met", &cut_report);
    assess(&film, "見どころ", "unmet", &seen);
    let rev = field(&boss.read("resolve", &[&film]), "rev");
    boss.stopped(
        "goal achieve",
        &[&film, "--expect", &rev],
        None,
        "確かめていない",
    );
    // 同じ試写から、もう一つの目標は達成と判断できる
    assess(&ways, "感想がそろう", "met", &seen);
    let achieve = |title: &str| {
        let mine = part(&boss.read("inbox", &[]), title);
        assert!(mine.contains("（goal_judge）"), "{mine}");
        let on = field(&mine, "ref");
        let own = boss.read("goal achieve", &[&on, "--expect", &field(&mine, "rev")]);
        assert_eq!(field(&own, "state"), "achieved");
    };
    let told = boss.read("next", &[]);
    let ready = "達成を確定できる";
    assert!(part(&told, "試写の進め方をよくする").contains(ready));
    assert!(!part(&told, "予告編を公開できる形にする").contains(ready));
    achieve("試写の進め方をよくする");
    assert!(boss.read("show", &[&film]).starts_with("active  "));

    // もう一度試写をして、達成する
    ask(
        "試写をやり直す",
        "見どころが伝わるかを見る",
        "3人に見てもらう",
        &[&film],
    );
    let seen = watch("試写をやり直す", "3人とも、見どころを言えた");
    assess(&film, "見どころ", "met", &seen);
    achieve("予告編を公開できる形にする");
    assert!(boss.read("inbox", &[]).starts_with("自分の番のものはない"));
    assert!(boss.read("next", &[]).starts_with("担当の作業も"));

    ends_well(&place, &boss, LEAK);
}

// ---- エージェントとの案件 ----

/// 小さな道具を作る。依頼者と、ディレクター、リード、実装担当のエージェント。JSONだけを読む
#[test]
fn agents_make_a_tool_from_init_to_achievement() {
    let place = Place::new();
    let own = place
        .run(&["init", "--admin-name", "依頼者", "--json"])
        .json();
    let person = Desk::new(&place, own["data"]["admin"].as_str().unwrap(), true);
    let join = |name: &str| {
        let own = person.ok("actor add", &["--name", name, "--kind", "agent"], None);
        Desk::new(&place, own["items"][0]["ref"].as_str().unwrap(), false)
    };
    let (director, lead, worker) = (join("ディレクター"), join("リード"), join("実装担当"));
    // 組む相手は、人の一覧で知る
    let who = |desk: &Desk, name: &str| {
        let all = desk.ok("actor list", &[], None);
        let mut all = all["items"].as_array().unwrap().iter();
        text(&all.find(|own| own["title"] == name).unwrap()["ref"])
    };

    // 依頼者が、目標と、その進め方を任せる
    let goal = json!({
        "title": "表を読む道具を使えるようにする", "outcome": "表のファイルを、画面で読める",
        "criteria": [{"text": "空の行があっても読める"}], "assignee": director.me,
    });
    let made = person.ok("goal add", &[], Some(goal));
    let goal = text(&made["items"][0]["ref"]);
    person.ok("goal start", &[&goal], None);
    person.ok(
        "grant give",
        &[&goal, "--right", "plan", "--to", &director.me],
        None,
    );

    // ディレクターは、任された目標を `next` で知り、内容を読んで、リードに頼む
    let mine = director.ok("next", &[], None);
    let goal = plain(mine["goals"][0]["ref"].as_str().unwrap());
    let brief = director.ok("brief", &[&goal], None);
    let text_of = |own: &Value, name: &str| text(&own["sections"][name]["text"]);
    assert_eq!(text_of(&brief, "outcome"), "表のファイルを、画面で読める");
    let to_lead = who(&director, "リード");
    let task = |title: &str, to: &str, by: &str, more: Value| {
        let mut own = json!({
            "title": title, "purpose": "表を読めるようにする", "ready": true,
            "conditions": ["空の行があっても読める"], "assignee": to, "requester": by,
        });
        let more = more.as_object().unwrap().clone();
        own.as_object_mut().unwrap().extend(more);
        own
    };
    let input = task(
        "道具を作る",
        &to_lead,
        &director.me,
        json!({"goals": [goal]}),
    );
    let made = director.ok("task add", &[], Some(input));
    let whole = plain(made["items"][0]["ref"].as_str().unwrap());
    // 分けて頼めるように、内訳を足す権利を渡す
    director.ok(
        "grant give",
        &[&whole, "--right", "plan", "--to", &to_lead],
        None,
    );
    let position = text(&director.ok("changes", &[], None)["position"]);

    let own = lead.ok("next", &[], None);
    assert_eq!(own["tasks"][0]["reasons"][0]["code"], "not_taken");
    let whole = plain(own["tasks"][0]["ref"].as_str().unwrap());
    lead.ok("task take", &[&whole], None);
    let to_worker = who(&lead, "実装担当");
    let more = json!({"parent": whole, "integrate_into": "本体"});
    let input = task("行を読む", &to_worker, &lead.me, more);
    lead.ok("task add", &[], Some(input));

    // 実装担当が、引き受け、尋ね、答えを待つ
    let own = worker.ok("next", &[], None);
    let row = plain(own["tasks"][0]["ref"].as_str().unwrap());
    worker.ok("task take", &[&row], None);
    let brief = worker.ok("brief", &[&row], None);
    let asked = text(&brief["sections"]["acceptors"]["items"][0]["ref"]);
    let ask = json!({
        "kind": "decide", "to": asked, "title": "空の行の扱い", "text": "飛ばすか、空のまま残すか",
        "options": [{"label": "飛ばす"}, {"label": "残す"}], "recommended": 2,
        "recommended_reason": "行の番号がずれない", "links": [row],
    });
    let made = worker.ok("question ask", &[], Some(ask));
    let on = plain(made["items"][0]["ref"].as_str().unwrap());
    let wait = [&row, "--kind", "question", "--on", &on, "--blocks"];
    worker.ok("task wait", &wait, None);
    let error = worker.refused("run start", &[&row], None, "blocked");
    assert_eq!(error["refs"], json!([on]));

    let inbox = lead.ok("inbox", &[], None);
    let mine = turn(&inbox, "question_decide", "空の行の扱い");
    let shown = lead.ok("show", &[mine["ref"].as_str().unwrap()], None);
    let choice = shown["items"][0]["detail"]["recommended"].to_string();
    let rev = mine["rev"].to_string();
    let args = [
        mine["ref"].as_str().unwrap(),
        "--choice",
        &choice,
        "--expect",
        &rev,
    ];
    lead.ok("question conclude", &args, None);

    // 担当を替える。引き継いだ担当は、何が決まったかを、`brief` からたどれる
    let later = join("引き継いだ担当");
    let to_later = who(&lead, "引き継いだ担当");
    let args = [&row, "--assignee", &to_later, "--reason", "引き継ぐ"];
    lead.ok("task edit", &args, None);
    let worker = later;
    let own = worker.ok("next", &[], None);
    let row = plain(own["tasks"][0]["ref"].as_str().unwrap());
    let brief = worker.ok("brief", &[&row], None);
    assert_eq!(brief["sections"]["open_questions"]["items"], json!([]));
    let related = brief["sections"]["related"]["items"].as_array().unwrap();
    let settled = related
        .iter()
        .find(|own| own["role"] == "question")
        .unwrap();
    let on = text(&settled["ref"]);

    // 答えを読み、作って、報告する
    let shown = worker.ok("show", &[&on], None);
    assert_eq!(shown["items"][0]["state"], "resolved");
    assert_eq!(shown["items"][0]["detail"]["conclusion"]["choice"], 2);
    assert_eq!(worker.ok("next", &[], None)["tasks"][0]["can_start"], true);
    worker.ok("run start", &[&row], None);
    let report = json!({
        "result": "succeeded", "summary": "行を読めるようにした", "body": "空の行も、番号を保って残す",
        "checked": "空の行を含む表で試した",
        "artifacts": [{"title": "行を読む所", "kind": "code", "place": "git:tool@1a2b3c4:row.rs"}],
    });
    worker.ok("run report", &[&row], Some(report));

    // リードが受け入れ、取り込みを記録し、まとめて報告する
    let accept = |desk: &Desk, title: &str| {
        let inbox = desk.ok("inbox", &[], None);
        let mine = turn(&inbox, "task_review", title);
        let on = text(&mine["ref"]);
        let shown = desk.ok("show", &[&on], None);
        let report = text(&shown["items"][0]["detail"]["report_in_review"]);
        let read = desk.ok("show", &[&report], None);
        let artifacts = read["items"][0]["detail"]["artifacts"].clone();
        let rev = mine["rev"].to_string();
        desk.ok(
            "task accept",
            &[&on, "--expect", &rev, "--report", &report],
            None,
        );
        (report, artifacts)
    };
    let (_, artifacts) = accept(&lead, "行を読む");
    let input = json!({"into": "本体", "as": "git:tool@5d6e7f8:row.rs"});
    lead.ok(
        "artifact integrated",
        &[artifacts[0].as_str().unwrap()],
        Some(input),
    );
    lead.ok("run start", &[&whole], None);
    let report = json!({"result": "succeeded", "summary": "道具ができた", "body": "空の行がある表を画面で読めた",
                        "artifacts": [{"ref": artifacts[0]}]});
    lead.ok("run report", &[&whole], Some(report));

    // ディレクターは、変化を読んで知り、受け入れる
    let own = director.ok("changes", &["--after", &position], None);
    let told = own["items"].as_array().unwrap().iter();
    let mut told = told.filter(|own| own["type"] == "state");
    assert!(told.any(|own| plain(own["ref"].as_str().unwrap()) == whole));
    let (report, _) = accept(&director, "道具を作る");

    // 決めたことを、文書に残して結ぶ
    let doc = json!({"title": "表の読み方", "body": "空の行も残す", "state": "current"});
    let made = director.ok("doc add", &[], Some(doc));
    let doc = plain(made["items"][0]["ref"].as_str().unwrap());
    let revise = json!({"body": "空の行も、番号を保って残す"});
    director.ok("doc revise", &[&doc, "--expect", "1"], Some(revise));
    let found = director.ok("find", &["空の行の扱い", "--kind", "decision"], None);
    let decision = text(&found["items"][0]["ref"]);
    let to = format!("{doc}@2");
    let args = [decision.as_str(), "--to", &to, "--role", "reflected_in"];
    lead.ok("find", &["空の行の扱い", "--kind", "decision"], None);
    lead.ok("find", &["表の読み方", "--kind", "doc"], None);
    lead.ok("link add", &args, None);

    // 条件を評価すると、依頼者の番になる。会話で聞いた達成の判断を、ディレクターが代わりに記録する
    let own = director.ok("next", &[], None);
    assert_eq!(own["goals"][0]["title"], "表を読む道具を使えるようにする");
    let shown = director.ok("show", &[&goal], None);
    let id = text(&shown["items"][0]["detail"]["criteria"][0]["id"]);
    let input = json!({"evidence": [report]});
    let args = [goal.as_str(), "--criterion", &id, "--result", "met"];
    director.ok("goal assess", &args, Some(input));
    let mine = person.ok("inbox", &[], None);
    turn(&mine, "goal_judge", "表を読む道具を使えるようにする");
    // 確定できない人には、確定できるとは言わない
    let own = director.ok("next", &[], None);
    assert!(text(&own["goals"][0]["message"]).ends_with("次の手を決める"));
    let shown = director.ok("show", &[&goal], None);
    let shown = &shown["items"][0];
    let rev = shown["rev"].to_string();
    let boss = text(&shown["detail"]["requester"]);
    let achieve = [goal.as_str(), "--expect", &rev];
    director.refused("goal achieve", &achieve, None, "not_permitted");
    let source = "url:https://example.com/talk/12";
    let proxy = ["--decided-by", &boss, "--source", source];
    director.ok("goal achieve", &[&achieve[..], &proxy].concat(), None);

    // 依頼者が、代わりの記録を確かめる
    let inbox = person.ok("inbox", &[], None);
    let mine = turn(&inbox, "proxy_review", "表を読む道具を使えるようにする");
    let input = json!({"items": [{"record": mine["record"], "action": "confirm"}]});
    person.ok("review", &[], Some(input));
    assert_eq!(person.ok("inbox", &[], None)["items"], json!([]));
    let shown = person.ok("show", &[&goal], None);
    assert_eq!(shown["items"][0]["state"], "achieved");
    for desk in [&director, &lead, &worker] {
        let own = desk.ok("next", &[], None);
        assert_eq!((&own["tasks"], &own["goals"]), (&json!([]), &json!([])));
        assert_eq!(desk.ok("inbox", &[], None)["items"], json!([]));
    }

    ends_well(&place, &person, "行の番号がずれない");
}

// ---- 案件の終わり ----

const KINDS: [&str; 9] = [
    "actor", "project", "goal", "question", "task", "run", "report", "artifact", "doc",
];

/// すべての対象の参照
fn all_refs(desk: &Desk) -> Vec<String> {
    let mut all = Vec::new();
    for kind in KINDS {
        let own = desk.ok("list", &[kind, "--limit", "200"], None);
        let own = own["items"].as_array().unwrap().iter();
        all.extend(own.map(|own| plain(own["ref"].as_str().unwrap())));
    }
    all
}

fn files(folder: &Path) -> Vec<PathBuf> {
    let all = fs::read_dir(folder).unwrap().map(|own| own.unwrap().path());
    all.flat_map(|own| match own.is_dir() {
        true => files(&own),
        false => vec![own],
    })
    .collect()
}

fn holding(folder: &Path, words: &str) -> Vec<PathBuf> {
    let words = words.as_bytes();
    let holds = |own: &PathBuf| {
        let bytes = fs::read(own).unwrap();
        bytes.windows(words.len()).any(|own| own == words)
    };
    files(folder).into_iter().filter(holds).collect()
}

/// 控えを別の場所で戻し、参照を開く。`leak` を含む文章を消し、どこにも残っていないことを見る。書き出しを
/// 読み、すべての版が入っていることを見る（15章の4）
fn ends_well(place: &Place, person: &Desk, leak: &str) {
    // 控えを、ほかの場所に書く
    let shelf = place.dir.join("外の棚");
    fs::create_dir(&shelf).unwrap();
    let made = person.ok("backup create", &["--to", shelf.to_str().unwrap()], None);
    let copy = text(&made["backup"]["place"]);
    let refs = all_refs(person);
    let show = |desk: &Desk, all: &[String]| {
        let all: Vec<&str> = all.iter().map(String::as_str).collect();
        let parts = all.chunks(50);
        let parts = parts.flat_map(|own| match desk.ok("show", own, None)["items"].take() {
            Value::Array(own) => own,
            own => panic!("{own}"),
        });
        parts.collect::<Vec<_>>()
    };
    let before = show(person, &refs);
    assert!(before.iter().all(|own| own["status"] == "ok"));

    // 何もない別の場所で、`init` をせずに戻す
    let other = Place::new();
    let away = Desk::new(&other, &person.me, true);
    away.learn(&copy);
    let args = ["--place", copy.as_str()];
    let error = away.refused("backup restore", &args, None, "blocked");
    assert_eq!(error["next"], json!(["backup restore --accept-loss"]));
    away.ok(
        "backup restore",
        &[&args[..], &["--accept-loss"]].concat(),
        None,
    );
    assert_eq!(all_refs(&away).len(), refs.len());
    let even = |mut all: Vec<Value>| {
        // 番号は飛ぶことがあり、番号の動いた時刻も変わる
        for own in &mut all {
            (own["rev"], own["updated_at"]) = (Value::Null, Value::Null);
        }
        all
    };
    let now = show(&away, &refs);
    let current: Vec<u64> = now
        .iter()
        .map(|own| own["current_version"].as_u64().unwrap_or(0))
        .collect();
    assert_eq!(even(now), even(before));

    // 消す前に、どこに出るかを見る
    assert!(!holding(&place.root(), leak).is_empty());
    let redact = |more: &[&str]| {
        let args = ["redact", "--match", "-", "--as", &person.me, "--json"];
        person
            .caller
            .reply("redact", &[&args[..], more].concat(), Some(leak))["data"]
            .clone()
    };
    let looked = redact(&["--dry-run"]);
    assert_eq!(looked["erased"], false);
    let done = redact(&["--reason", "書くべきでなかった"]);
    assert_eq!(
        (&done["erased"], &done["pending"], &done["found"]),
        (&json!(true), &json!(false), &looked["found"])
    );
    assert_eq!(holding(&place.root(), leak), Vec::<PathBuf>::new());
    // 外の写しは消えないので、場所を知らせる
    assert_eq!(done["outside"][0]["kind"], "backup_copy");
    let found = done["found"][0]["ref"].as_str().unwrap();
    let shown = show(person, &[found.into()]);
    assert!(shown[0].to_string().contains("［消去］"));

    // 書き出したものに、すべての版の中身がある
    let to = place.path("全部.jsonl");
    let told = person.ok("export", &["--to", &to], None);
    assert_eq!(told["objects"], refs.len());
    let book = fs::read_to_string(&to).unwrap();
    assert!(!book.contains(leak));
    let lines: Vec<Value> = book
        .lines()
        .map(|own| serde_json::from_str(own).unwrap())
        .collect();
    let of = |kind: &'static str| lines.iter().filter(move |own| own["type"] == kind);
    let word = |own: &Value| {
        let mut all = of("text");
        all.find(|text| text["id"] == *own).unwrap()["text"].clone()
    };
    // 開いたものを、版ごとに、書き出しの行と比べる
    let versions = refs.iter().zip(current);
    let versions = versions.flat_map(|(on, last)| (1..=last).map(move |no| format!("{on}@{no}")));
    let versions: Vec<String> = versions.collect();
    assert!(versions.len() >= 5, "{versions:?}");
    for (at, shown) in versions.iter().zip(show(person, &versions)) {
        let (on, no) = at.split_once('@').unwrap();
        let no: u64 = no.parse().unwrap();
        let kind = on["wmh:".len()..].split('/').next().unwrap();
        let (table, items): (&'static str, &[&str]) = match kind {
            "goal" => ("goal_version", &["outcome", "scope", "out_of_scope"]),
            "task" => (
                "task_version",
                &["purpose", "out_of_scope", "integrate_into"],
            ),
            "question" => ("question_version", &["text", "recommended_reason"]),
            "artifact" => ("artifact_version", &["place", "digest"]),
            "doc" => ("doc_version", &["body", "note"]),
            _ => panic!("版のある、知らない種類: {at}"),
        };
        let mut rows = of(table).filter(|own| own[kind] == on && own["version"] == no);
        let row = rows.next().unwrap_or_else(|| panic!("版がない: {at}"));
        assert!(rows.next().is_none(), "{at}");
        for item in items {
            let own = Some(&row[item]).filter(|own| !own.is_null());
            let own = own.map_or(Value::Null, word);
            assert_eq!(own, shown["detail"][item], "{at} {item}");
        }
    }
}
