//! メモリの世界と実際のDBの両方で演じる場面。操作だけで組み立て、あるはずの結果を、値で書く。
//!
//! 公開している名前だけで書く。保存の側の試験も、このファイルをそのまま読み込む。

#![allow(dead_code, reason = "読み込む側ごとに、使うものが違う")]

use std::{collections::BTreeSet, format, string::String, vec, vec::Vec};

use wmh_rules::{change::*, ids::*, refs::*, reject::*, rows::*, *};

use super::world::*;

/// 場面を演じる所。
pub trait Stage {
    fn world(&self) -> &World;
    /// 操作を流す。断られたら、その理由を返す。
    fn act(&mut self, request: &Request, op: &Op) -> Result<(), String>;

    /// 通る操作を流し、答えを返す。
    fn see(&mut self, request: &Request, op: &Op) -> Outcome {
        let decided = self.world().clone().decide(request, op);
        let outcome = decided.unwrap_or_else(|stop| panic!("{stop:?} {op:?}"));
        pass(self, request, op);
        outcome
    }

    /// 断られる操作を流し、断る答えを返す。
    fn refuse(&mut self, request: &Request, op: &Op) -> Reject {
        let Err(Stop::Reject(reject)) = self.world().clone().decide(request, op) else {
            panic!("{op:?}")
        };
        assert!(self.act(request, op).is_err());
        reject
    }
}

impl Stage for World {
    fn world(&self) -> &World {
        self
    }

    fn act(&mut self, request: &Request, op: &Op) -> Result<(), String> {
        match self.decide(request, op) {
            Ok(outcome) => {
                self.apply(&outcome);
                Ok(())
            }
            Err(stop) => Err(format!("{stop:?}")),
        }
    }
}

fn pass<S: Stage + ?Sized>(stage: &mut S, request: &Request, op: &Op) {
    assert_eq!(stage.act(request, op), Ok(()), "{op:?}");
}

/// 最後に作った、その種類の対象。
pub fn last(world: &World, kind: Kind) -> Obj {
    let mut made = world.changes.iter().rev().filter_map(|own| match own {
        Change::Make(own) => Some(own.obj()),
        _ => None,
    });
    made.find(|own| own.kind == kind).unwrap()
}

fn value(world: &World, obj: Obj) -> Ai {
    audience_of(world, &world.objects[&obj]).unwrap().ai
}

/// 名前を挙げたプロバイダにだけ送れない値。
pub fn deny_all(names: &[&str]) -> Ai {
    let except = names.iter().map(|own| (provider(own), Permission::Deny));
    Ai::new(Permission::Allow, except.collect())
}

/// 人として、すべてを読める。
fn person(who: ActorId) -> Request {
    let mut request = by(who);
    request.given.reader_arg = Some(Reader::Human);
    request
}

fn reads(who: ActorId, name: &str) -> Request {
    let mut request = by(who);
    request.given.reader_arg = Some(Reader::Ai(provider(name)));
    request
}

/// 書く人の会話の値を決める。
fn told(mut request: Request, names: &[&str]) -> Request {
    request.conversation = Conversation::Value(deny_all(names));
    request
}

fn artifact_op(derived_from: Vec<Origin>, content: ArtifactContent) -> Op {
    Op::ArtifactAdd(ArtifactAdd {
        title: "架空の成果物".into(),
        summary: None,
        kind: "図".into(),
        content,
        ai: None,
        external: None,
        derived_from,
    })
}

fn content(place: &str, made_from: Option<Vec<Ref>>) -> ArtifactContent {
    ArtifactContent {
        place: Some(place.into()),
        made_from,
        ..ArtifactContent::default()
    }
}

fn new_artifact(stage: &mut dyn Stage, who: ActorId) -> ArtifactId {
    pass(stage, &by(who), &artifact_op(vec![], content("元", None)));
    ArtifactId(last(stage.world(), Kind::Artifact).id)
}

/// 依頼を受けて始められるTask。
fn ready_task(stage: &mut dyn Stage, requester: ActorId, assignee: ActorId) -> TaskId {
    let add = TaskAdd {
        title: "架空の作業".into(),
        fields: TaskFields {
            purpose: Some("架空の目的".into()),
            conditions: Some(vec!["架空の条件".into()]),
            ..TaskFields::default()
        },
        requester: Some(requester),
        assignee: Some(assignee),
        ready: true,
        ..TaskAdd::default()
    };
    pass(stage, &by(requester), &Op::TaskAdd(add));
    let task = TaskId(last(stage.world(), Kind::Task).id);
    let take = TaskStep { task, expect: None };
    pass(stage, &by(assignee), &Op::TaskTake(take));
    task
}

fn report(task: TaskId, artifacts: Vec<ReportedArtifact>) -> Op {
    Op::RunReport(RunReport {
        on: Reported::Task(task, None),
        expect: None,
        result: Ending::Succeeded,
        summary: "架空の要点".into(),
        body: "架空の本文".into(),
        checked: None,
        unchecked: None,
        checks: Vec::new(),
        artifacts,
        corrects: None,
        executor: None,
        ai: None,
        external: None,
        derived_from: vec![],
    })
}

/// `to` を、挙げ方をすべて変えて元にし、できた成果物の値がどれも `expected` になるか。
fn carries(stage: &mut dyn Stage, request: &Request, to: Obj, expected: &Ai) {
    let user = stage.world().actors[0];
    let who = request.given.actor_arg.unwrap();
    let origin = Origin {
        to: Ref::Wmh(to, None, None),
        audience: None,
    };
    // ほかの製品のものは、数えない
    let made_from = vec![origin.to.clone(), Ref::parse("acz:thread/x").unwrap()];
    let made = |place| content(place, Some(made_from.clone()));
    pass(
        stage,
        request,
        &artifact_op(vec![origin], content("一", None)),
    );
    let mut all = vec![("内容の元", last(stage.world(), Kind::Artifact))];
    pass(stage, request, &artifact_op(vec![], made("二")));
    all.push(("登録で作った元", last(stage.world(), Kind::Artifact)));
    let artifact = new_artifact(stage, who);
    let version = ArtifactVersionAdd {
        artifact,
        expect: None,
        content: made("三"),
    };
    pass(stage, request, &Op::ArtifactVersion(version));
    all.push(("足した版の元", artifact.into()));
    if who != user {
        let task = ready_task(stage, user, who);
        let artifact = new_artifact(stage, who);
        let artifacts = vec![
            ReportedArtifact::New {
                title: "架空の成果物".into(),
                kind: "図".into(),
                content: made("四"),
            },
            ReportedArtifact::Version {
                artifact,
                content: made("五"),
            },
        ];
        pass(stage, request, &report(task, artifacts));
        all.push(("報告で登録した元", last(stage.world(), Kind::Artifact)));
        all.push(("報告で足した版の元", artifact.into()));
    }
    for (name, own) in all {
        assert_eq!(value(stage.world(), own), *expected, "{name}");
    }
}

fn close(targets: &[Obj], names: &[&str], reason: Option<&str>) -> Op {
    Op::Visibility(Visibility {
        targets: targets.iter().map(|obj| (*obj, None)).collect(),
        ai: Some(deny_all(names)),
        external: None,
        linked: None,
        reason: reason.map(Into::into),
    })
}

/// 質問した側も、宛先と同じ人にする。代理で尋ねても、本人が取り下げられる。
fn ask_self(user: ActorId) -> Op {
    asking(user, None, Some(user))
}

fn ask(to: ActorId, group_title: Option<&str>) -> Op {
    asking(to, group_title, None)
}

fn asking(to: ActorId, group_title: Option<&str>, requester: Option<ActorId>) -> Op {
    let draft = || QuestionDraft {
        kind: QuestionKind::Decide,
        title: "架空の問い".into(),
        text: "どちらにするか".into(),
        to: Some(to),
        summary: None,
        options: vec![],
        recommended: None,
        recommended_reason: None,
        targets: vec![],
        links: vec![],
        person_only: false,
        requester,
        ai: None,
        external: None,
        derived_from: vec![],
        conclusion: None,
    };
    let count = 1 + usize::from(group_title.is_some());
    Op::QuestionAsk(QuestionAsk {
        group_title: group_title.map(Into::into),
        questions: (0..count).map(|_| draft()).collect(),
    })
}

/// 作った元は、内容の元と同じに、その対象の、読んだかもしれない文章の値も引き継ぐ。
pub fn made_from_carries_words(stage: &mut dyn Stage) {
    let [user, agent] = [0, 2].map(|at| stage.world().actors[at]);
    pass(stage, &by(agent), &ask(user, None));
    let question = QuestionId(last(stage.world(), Kind::Question).id);
    let answer = QuestionAnswer {
        question,
        expect: None,
        kind: AnswerKind::Counter,
        text: "架空の答え".into(),
        evidence: vec![],
    };
    pass(stage, &told(by(agent), &["d"]), &Op::QuestionAnswer(answer));
    let question = question.into();
    for (request, names) in [
        (reads(agent, "claude"), &["d"][..]),
        // 送れない文章があることは、値に表れない
        (reads(agent, "d"), &[]),
        (by(agent), &["d"]),
        (told(reads(agent, "claude"), &[]), &[]),
        (reads(user, "claude"), &[]),
    ] {
        carries(stage, &request, question, &deny_all(names));
    }
}

/// 一つの理由を、一緒に変えた対象のすべての履歴が指す。どの対象を元にしても、同じに引き継ぐ。
pub fn shared_reasons_are_carried(stage: &mut dyn Stage) {
    shared_words_are_carried(stage, Some("架空の理由"), None);
}

/// 操作の発端の中の文字も、変えた対象のすべての履歴に示す。
pub fn shared_sources_are_carried(stage: &mut dyn Stage) {
    // パス、見出し、形の分からない参照は、別の欄に残る
    for source in [
        "git:9f1c2d3@1111aaaa:docs/list.md",
        HEADING,
        "memo:架空の控え",
    ] {
        shared_words_are_carried(stage, None, Some(Ref::parse(source).unwrap()));
    }
}

/// 見出しだけが文字になる参照。
const HEADING: &str = "wmh:doc/01QAP30VM0P3WHJWZ8S2GTZJ0Y@1#架空の見出し";

fn shared_words_are_carried(stage: &mut dyn Stage, reason: Option<&str>, source: Option<Ref>) {
    let agent = stage.world().actors[2];
    for turned in [false, true] {
        let mut pair = [0, 1].map(|_| Obj::from(new_artifact(stage, agent)));
        if turned {
            pair.reverse();
        }
        let mut request = told(by(agent), &["d"]);
        request.source = source.clone();
        pass(stage, &request, &close(&pair, &["x"], reason));
        for own in pair {
            carries(stage, &reads(agent, "claude"), own, &deny_all(&["d", "x"]));
            carries(stage, &reads(agent, "d"), own, &deny_all(&["x"]));
        }
        // 書いた対象を送れない相手には、その文章も示さない
        let shut = close(&pair[..1], &["claude", "x"], None);
        pass(stage, &reads(agent, "codex"), &shut);
        let [_, second] = pair;
        carries(stage, &reads(agent, "claude"), second, &deny_all(&["x"]));
        let all = deny_all(&["claude", "d", "x"]);
        carries(stage, &reads(agent, "codex"), second, &all);
    }
}

/// 組の題は、組の問いのすべてを送れる相手だけが、読んだかもしれない。
pub fn group_titles_are_carried_when_shown(stage: &mut dyn Stage) {
    let [user, agent] = [0, 2].map(|at| stage.world().actors[at]);
    pass(
        stage,
        &told(by(agent), &["d"]),
        &ask(user, Some("架空の組")),
    );
    let made = stage.world().changes.iter().rev();
    let made = made.filter_map(|own| match own {
        Change::Make(Object::Question(own)) => Some(Obj::from(own.id)),
        _ => None,
    });
    let pair: Vec<Obj> = made.take(2).collect();
    pass(stage, &person(user), &close(&pair, &[], None));
    for own in &pair {
        carries(stage, &reads(agent, "claude"), *own, &deny_all(&["d"]));
        carries(stage, &reads(agent, "d"), *own, &deny_all(&[]));
    }
    for at in [0, 1] {
        let (shut, left) = (pair[at], pair[1 - at]);
        pass(stage, &person(user), &close(&[shut], &["claude"], None));
        carries(stage, &reads(agent, "claude"), left, &deny_all(&[]));
        let all = deny_all(&["claude", "d"]);
        carries(stage, &reads(agent, "codex"), left, &all);
        carries(stage, &by(agent), left, &all);
        pass(stage, &person(user), &close(&[shut], &[], None));
    }
}

/// Taskには有効な受入の注記を、報告にはTaskの題を示すので、その値も引き継ぐ。
pub fn notes_and_titles_are_carried(stage: &mut dyn Stage) {
    let [user, agent] = [0, 2].map(|at| stage.world().actors[at]);
    let task = ready_task(stage, user, agent);
    pass(stage, &by(agent), &report(task, vec![]));
    let filed = last(stage.world(), Kind::Report);
    carries(stage, &reads(agent, "claude"), task.into(), &deny_all(&[]));
    let Object::Task(own) = &stage.world().objects[&task.into()] else {
        panic!()
    };
    let accept = TaskAccept {
        task,
        expect: Some(own.now.held.rev),
        report: ReportId(filed.id),
        meets_current: false,
        note: Some("架空の注記".into()),
    };
    let request = told(proxy(agent, user), &["d"]);
    pass(stage, &request, &Op::TaskAccept(accept));
    carries(
        stage,
        &reads(agent, "claude"),
        task.into(),
        &deny_all(&["d"]),
    );
    carries(stage, &reads(agent, "d"), task.into(), &deny_all(&[]));

    let task = ready_task(stage, user, agent);
    pass(stage, &by(agent), &report(task, vec![]));
    let filed = last(stage.world(), Kind::Report);
    pass(stage, &person(user), &close(&[task.into()], &["d"], None));
    pass(stage, &person(user), &close(&[filed], &[], None));
    carries(stage, &reads(agent, "claude"), filed, &deny_all(&["d"]));
    carries(stage, &reads(agent, "d"), filed, &deny_all(&[]));
}

/// 示すときに、ほかの対象も読める必要のある文章。
#[derive(Clone, Copy, Debug)]
enum Along {
    /// 待つ問いに付けた文章。
    Wait,
    /// 取り込んだ後の版と一緒に示す、取り込み先。
    Integration,
    /// 資料、作った元、結び付きに挙げた文書の、見出し。
    Input,
    MadeFrom,
    Link,
}

/// 文章を示すときに読める必要のある対象が読めなければ、文章があってもなくても、その値がどうであっても、元に
/// して書いたものの値と知らせは同じ。読めれば、引き継ぐ。
pub fn words_along_unseen_partners_are_not_carried(stage: &mut dyn Stage) {
    let [user, agent] = [0, 2].map(|at| stage.world().actors[at]);
    let kinds = [
        Along::Wait,
        Along::Integration,
        Along::Input,
        Along::MadeFrom,
        Along::Link,
    ];
    for along in kinds {
        let mut found = vec![];
        for names in [None, Some(&[][..]), Some(&["d"][..]), Some(&["codex"][..])] {
            let doc = made(stage, &plain_doc(), Kind::Doc);
            let mut partner = doc;
            let mut request = by(agent);
            if let Some(names) = names {
                request.conversation = Conversation::Value(deny_all(names));
            }
            let spot = names.map(|_| Spot::Text("架空の見出し".into()));
            let to = Ref::Wmh(doc, Ver::new(1), spot);
            let origin = match along {
                Along::Wait => {
                    partner = made(stage, &ask(user, None), Kind::Question);
                    let task = ready_task(stage, user, agent);
                    let wait = TaskWait {
                        task,
                        expect: None,
                        step: WaitStep::Add {
                            kind: WaitKind::Question,
                            on: Some(QuestionId(partner.id)),
                            text: names.map(|_| "架空の控え".into()),
                            blocks: false,
                        },
                    };
                    pass(stage, &request, &Op::TaskWait(wait));
                    task.into()
                }
                Along::Integration => {
                    let artifact = new_artifact(stage, agent);
                    let step = ArtifactIntegrated {
                        artifact,
                        version: Ver::new(1).unwrap(),
                        expect: None,
                        into: "架空の取り込み先".into(),
                        integrated_as: Ref::Wmh(doc, Ver::new(1), None),
                    };
                    // 取り込み先は省けないので、なしの代わりに、記録そのものをなくす
                    if names.is_some() {
                        pass(stage, &request, &Op::ArtifactIntegrated(step));
                    }
                    artifact.into()
                }
                Along::Input => {
                    let task = plain_task(stage, agent);
                    let edit = TaskEdit {
                        fields: TaskFields {
                            inputs: Some(vec![to]),
                            ..TaskFields::default()
                        },
                        ..edit_task(task)
                    };
                    pass(stage, &request, &Op::TaskEdit(edit));
                    // 定義の値は、対象にも付くので、文章だけの値に戻す
                    let open = close(&[task.into()], &[], None);
                    pass(stage, &person(user), &open);
                    task.into()
                }
                Along::MadeFrom => {
                    let op = artifact_op(vec![], content("一", Some(vec![to])));
                    pass(stage, &request, &op);
                    let artifact = last(stage.world(), Kind::Artifact);
                    pass(stage, &person(user), &close(&[artifact], &[], None));
                    artifact
                }
                Along::Link => {
                    let artifact = new_artifact(stage, agent);
                    let step = LinkStep {
                        from: artifact.into(),
                        expect: None,
                        to,
                        role: LinkRole::Related,
                    };
                    pass(stage, &request, &Op::LinkAdd(step));
                    artifact.into()
                }
            };
            let derive = |stage: &mut dyn Stage, name| {
                let origin = Origin {
                    to: Ref::Wmh(origin, None, None),
                    audience: None,
                };
                let op = artifact_op(vec![origin], content("二", None));
                let outcome = stage.see(&reads(agent, name), &op);
                let own = last(stage.world(), Kind::Artifact);
                (value(stage.world(), own), outcome.warnings.len())
            };
            let limits = names.unwrap_or_default();
            // codex に送れない文章は、claude には送れる
            let warned = usize::from(!limits.is_empty());
            let expected = (deny_all(limits), warned);
            assert_eq!(derive(stage, "claude"), expected, "{along:?} {names:?}");
            pass(stage, &person(user), &close_alone(partner, &["claude"]));
            if let Along::MadeFrom = along {
                // 作った元の値は、作ったものにも伝わるので、作ったものだけを緩める
                pass(stage, &person(user), &close(&[origin], &[], None));
            }
            found.push(derive(stage, "claude"));
            // 相手を読めるほかの相手には、相手の値も合わせて引き継ぐ
            if let Some(names) = names.filter(|own| !own.contains(&"codex")) {
                let all = [&["claude"], names].concat();
                assert_eq!(derive(stage, "codex").0, deny_all(&all), "{along:?}");
            }
        }
        assert_eq!(found, vec![(deny_all(&[]), 0); 4], "{along:?}");
    }
}

// ---- 代理の記録を、まとめて確かめる ----

fn cancelling(record: ProxyId, reason: &str) -> ReviewItem {
    ReviewItem {
        record,
        action: ReviewAction::Cancel,
        reason: Some(reason.into()),
    }
}

fn reviewing(items: &[ReviewItem]) -> Op {
    Op::Review(ProxyReview {
        items: items.into(),
    })
}

fn close_alone(obj: Obj, names: &[&str]) -> Op {
    let Op::Visibility(own) = close(&[obj], names, None) else {
        panic!()
    };
    Op::Visibility(Visibility {
        linked: Some(false),
        ..own
    })
}

/// `on` への報告。
fn report_as(on: Reported, result: Ending) -> RunReport {
    let Op::RunReport(own) = report(TaskId(Ulid::from_bits(5)), vec![]) else {
        panic!()
    };
    RunReport { on, result, ..own }
}

fn version_now(world: &World, task: TaskId) -> Ver {
    let Object::Task(own) = &world.objects[&task.into()] else {
        panic!()
    };
    own.now.version.now.unwrap()
}

/// 依頼した人が、範囲を書き換える。前の版と、新しい版を返す。
fn renew(stage: &mut dyn Stage, task: TaskId) -> [Ver; 2] {
    let user = stage.world().actors[0];
    let old = version_now(stage.world(), task);
    let edit = TaskEdit {
        fields: TaskFields {
            scope: Some(format!("架空の範囲 {}", old.number())),
            ..TaskFields::default()
        },
        ..edit_task(task)
    };
    pass(stage, &by(user), &Op::TaskEdit(edit));
    let now = version_now(stage.world(), task);
    assert_ne!(old, now);
    [old, now]
}

/// 作業に直接報告する操作を流し、できた報告の版と、古い版だと知らせたかを返す。
fn reported_version(stage: &mut dyn Stage, request: &Request, own: RunReport) -> (Ver, bool) {
    let outcome = stage.see(request, &Op::RunReport(own));
    let id = last(stage.world(), Kind::Report);
    let Object::Report(own) = &stage.world().objects[&id] else {
        panic!()
    };
    let Object::Run(run) = &stage.world().objects[&own.run.into()] else {
        panic!()
    };
    assert_eq!(run.task_version, own.task_version);
    let older = Warning {
        code: WarningCode::OlderVersion,
        obj: Some((id, None)),
    };
    (own.task_version, outcome.warnings.contains(&older))
}

fn reasoned(reject: Reject) -> (Reason, Vec<(Obj, Option<Ver>)>) {
    (reject.reason, reject.refs)
}

/// 作業中のTaskに、始めずに報告するとき、読んでいない版の報告にはならない。
fn names_what_was_read(stage: &mut dyn Stage, request: &Request, task: TaskId, base: &RunReport) {
    let obj = Obj::from(task);
    let to = |version| RunReport {
        on: Reported::Task(task, version),
        result: Ending::Failed,
        ..base.clone()
    };
    let now = version_now(stage.world(), task);
    assert_eq!(reported_version(stage, request, to(None)), (now, false));
    let [old, now] = renew(stage, task);
    // 版を付けて報告した後も、入った時からの違いは残る
    for (version, older) in [(old, true), (now, false)] {
        let got = stage.refuse(request, &Op::RunReport(to(None)));
        assert_eq!(got.code(), Code::Conflict);
        let expected = (Reason::VersionMoved, vec![(obj, Some(now))]);
        assert_eq!(reasoned(got), expected);
        let got = reported_version(stage, request, to(Some(version)));
        assert_eq!(got, (version, older));
    }
    let missing = Ver::new(now.number() + 9);
    let got = stage.refuse(request, &Op::RunReport(to(missing)));
    assert_eq!(reasoned(got), (Reason::NotFound, vec![(obj, missing)]));
}

/// WMH-1：始めずに報告すると、作業中に入った時の版の報告になる。版が変わっていれば、どの版かを示させる。
pub fn direct_reports_name_the_version_read(stage: &mut dyn Stage) {
    let [user, agent, auto] = [0, 2, 3].map(|at| stage.world().actors[at]);
    let plain = report_as(
        Reported::Task(TaskId(Ulid::from_bits(5)), None),
        Ending::Failed,
    );
    let reason = || String::from("架空の理由");

    // 引き受けた後、差し戻された後、受入を取り消された後
    let task = ready_task(stage, user, agent);
    let obj = Obj::from(task);
    names_what_was_read(stage, &by(agent), task, &plain);
    for accepted in [false, true] {
        let now = version_now(stage.world(), task);
        let own = report_as(Reported::Task(task, Some(now)), Ending::Succeeded);
        pass(stage, &by(agent), &Op::RunReport(own));
        let Object::Task(own) = &stage.world().objects[&obj] else {
            panic!()
        };
        let (expect, report) = (Some(own.now.held.rev), own.now.in_review.unwrap());
        // 受入待ちの間に変わった版は、差し戻された時には読める
        renew(stage, task);
        let rev = rev(stage.world(), obj);
        assert_ne!(expect, Some(rev));
        if accepted {
            let accept = TaskAccept {
                task,
                expect: Some(rev),
                report,
                meets_current: true,
                note: None,
            };
            pass(stage, &by(user), &Op::TaskAccept(accept));
            let correct = TaskCorrect {
                task,
                expect: None,
                reason: reason(),
            };
            pass(stage, &by(user), &Op::TaskCorrect(correct));
        } else {
            let back = TaskReturn {
                task,
                expect: Some(rev),
                reason: reason(),
            };
            pass(stage, &by(user), &Op::TaskReturn(back));
        }
        names_what_was_read(stage, &by(agent), task, &plain);
    }

    // 担当を外して引き受け直した後、中止して再開した後
    let assign = |assignee| {
        Op::TaskEdit(TaskEdit {
            assignee: Some(assignee),
            ..edit_task(task)
        })
    };
    let step = || TaskStep { task, expect: None };
    pass(stage, &by(user), &assign(None));
    renew(stage, task);
    pass(stage, &by(user), &assign(Some(agent)));
    pass(stage, &by(agent), &Op::TaskTake(step()));
    names_what_was_read(stage, &by(agent), task, &plain);
    pass(stage, &by(user), &cancel_task(obj));
    let reopen = TaskReopen {
        task,
        expect: None,
        reason: reason(),
        detach: false,
    };
    pass(stage, &by(user), &Op::TaskReopen(reopen));
    pass(stage, &by(user), &Op::TaskReady(step()));
    pass(stage, &by(agent), &Op::TaskTake(step()));
    names_what_was_read(stage, &by(agent), task, &plain);

    // 起票と一緒に始めた実行が終わった後
    let add = TaskAdd {
        title: "架空の作業".into(),
        fields: TaskFields {
            purpose: Some("架空の目的".into()),
            conditions: Some(vec!["架空の条件".into()]),
            ..TaskFields::default()
        },
        requester: Some(user),
        start: true,
        ..TaskAdd::default()
    };
    pass(stage, &by(user), &Op::TaskAdd(add));
    let started = TaskId(last(stage.world(), Kind::Task).id);
    let run = RunId(last(stage.world(), Kind::Run).id);
    let own = report_as(Reported::Run(run), Ending::Failed);
    pass(stage, &by(user), &Op::RunReport(own));
    names_what_was_read(stage, &by(user), started, &plain);

    // エージェントが、人の実行を記録するとき。自動処理が、自分の実行を報告するとき
    let mut request = by(agent);
    request.source = Ref::parse("acz:thread/x");
    let recorded = RunReport {
        executor: Some(user),
        ..plain.clone()
    };
    renew(stage, started);
    let renewed = ready_task(stage, user, user);
    names_what_was_read(stage, &request, renewed, &recorded);
    let task = ready_task(stage, user, auto);
    names_what_was_read(stage, &by(auto), task, &plain);

    // 一緒に登録した成果物も、その版の報告のものになり、受け入れるには、今の条件も満たすと示す
    let version = version_now(stage.world(), task);
    let old = Ver::new(version.number() - 1);
    let new = ReportedArtifact::New {
        title: "架空の成果物".into(),
        kind: "図".into(),
        content: content("元", None),
    };
    let own = |version| RunReport {
        artifacts: vec![new.clone()],
        ..report_as(Reported::Task(task, version), Ending::Succeeded)
    };
    let got = stage.refuse(&by(auto), &Op::RunReport(own(None)));
    assert_eq!(got.reason, Reason::VersionMoved);
    let got = reported_version(stage, &by(auto), own(old));
    assert_eq!(got, (old.unwrap(), true));
    let Object::Task(now) = &stage.world().objects[&task.into()] else {
        panic!()
    };
    let accept = TaskAccept {
        task,
        expect: Some(now.now.held.rev),
        report: now.now.in_review.unwrap(),
        meets_current: false,
        note: None,
    };
    let got = stage.refuse(&by(user), &Op::TaskAccept(accept));
    assert_eq!(got.reason, Reason::OldVersion);
}

/// WMH-1：動いている実行と訂正は、版が決まっている。違う版を付けたら断る。
pub fn reports_keep_a_settled_version(stage: &mut dyn Stage) {
    let [user, other, agent] = [0, 1, 2].map(|at| stage.world().actors[at]);
    let task = ready_task(stage, user, agent);
    let obj = Obj::from(task);
    let start = TaskStep { task, expect: None };
    let to = |version, result| report_as(Reported::Task(task, version), result);
    let [mut old, mut now] = [version_now(stage.world(), task); 2];
    for named in [false, true] {
        pass(stage, &by(agent), &Op::RunStart(start.clone()));
        let run = last(stage.world(), Kind::Run);
        [old, now] = renew(stage, task);
        let got = stage.refuse(&by(agent), &Op::RunReport(to(Some(now), Ending::Succeeded)));
        assert_eq!(got.code(), Code::Conflict);
        let expected = vec![(run, None), (obj, Some(old))];
        assert_eq!(reasoned(got), (Reason::OtherVersion, expected));
        let missing = Ver::new(now.number() + 9);
        let got = stage.refuse(&by(agent), &Op::RunReport(to(missing, Ending::Failed)));
        assert_eq!(reasoned(got), (Reason::NotFound, vec![(obj, missing)]));
        // 担当でも、実行した人でもない人には、版が違うことを知らせない
        let got = stage.refuse(&by(other), &Op::RunReport(to(Some(now), Ending::Failed)));
        assert_eq!(got.reason, Reason::NotExecutor);
        let result = [Ending::Failed, Ending::Succeeded][usize::from(named)];
        let own = to(named.then_some(old), result);
        assert_eq!(reported_version(stage, &by(agent), own), (old, true));
    }
    let first = last(stage.world(), Kind::Report);
    let correct = |version| RunReport {
        corrects: Some(ReportId(first.id)),
        ..to(version, Ending::Succeeded)
    };
    let got = stage.refuse(&by(agent), &Op::RunReport(correct(Some(now))));
    let expected = vec![(first, None), (obj, Some(old))];
    assert_eq!(reasoned(got), (Reason::OtherVersion, expected));
    let own = correct(Some(old));
    assert_eq!(reported_version(stage, &by(agent), own), (old, true));
}

/// WMH-17：送れるか、行えるか、更新番号が合うか、始められるかを、版の違いより先に確かめる。
pub fn moved_versions_are_told_last(stage: &mut dyn Stage) {
    let [user, other, agent] = [0, 1, 2].map(|at| stage.world().actors[at]);
    let task = ready_task(stage, user, agent);
    let obj = Obj::from(task);
    let [old, _] = renew(stage, task);
    let missing = Ver::new(99);
    for version in [None, Some(old)] {
        let to = report_as(Reported::Task(task, version), Ending::Failed);
        let got = stage.refuse(&by(other), &Op::RunReport(to.clone()));
        assert_eq!(got.reason, Reason::NotAssignee);
        let late = RunReport {
            expect: Some(Rev(1)),
            ..to
        };
        let got = stage.refuse(&by(agent), &Op::RunReport(late));
        assert!(matches!(got.reason, Reason::Changed { .. }));
    }
    let draft = plain_task(stage, user);
    let own = report_as(Reported::Task(draft, None), Ending::Failed);
    let step = TaskEdit {
        assignee: Some(Some(agent)),
        ..edit_task(draft)
    };
    pass(stage, &by(user), &Op::TaskEdit(step));
    let got = stage.refuse(&by(agent), &Op::RunReport(own));
    assert_eq!(got.reason, Reason::WrongState);

    pass(stage, &person(user), &close_alone(obj, &["codex"]));
    for version in [None, Some(old), missing] {
        let own = report_as(Reported::Task(task, version), Ending::Failed);
        let got = stage.refuse(&reads(agent, "codex"), &Op::RunReport(own));
        assert_eq!(got.reason, Reason::Withheld);
    }
}

/// WMH-8：権利が足りないときは、要る権利と、その対象と、任せてもらう相手を示す。
pub fn lacking_rights_are_told(stage: &mut dyn Stage) {
    let [user, other, agent] = [0, 1, 2].map(|at| stage.world().actors[at]);
    let by_other = by(other);
    let goal = made(stage, &plain_goal(user), Kind::Goal);
    let id = GoalId(goal.id);
    let child = GoalId(made(stage, &plain_goal(user), Kind::Goal).id);
    let Object::Goal(own) = &stage.world().objects[&goal] else {
        panic!()
    };
    let criterion = stage.world().goal_now(own).criteria[0].0;
    let draft = plain_task(stage, user);
    let task = ready_task(stage, user, agent);
    let work = Obj::from(task);
    pass(
        stage,
        &by(agent),
        &Op::RunStart(TaskStep { task, expect: None }),
    );
    let run = last(stage.world(), Kind::Run);
    let doc = made(stage, &plain_doc(), Kind::Doc);
    let step = GoalStep {
        goal: id,
        expect: None,
    };
    let task_edit = |edit| Op::TaskEdit(edit);
    let give = |right, on_behalf_of| {
        Op::GrantGive(GrantGive {
            on: Node::Task(task),
            expect: None,
            power: Power::Right(right),
            to: agent,
            may_delegate: false,
            on_behalf_of,
        })
    };
    let bare = |parent, goals: &[GoalId], requester, ready| {
        Op::TaskAdd(TaskAdd {
            title: "架空の作業".into(),
            requester: Some(requester),
            parent,
            goals: goals.to_vec(),
            ready,
            ..TaskAdd::default()
        })
    };
    use Right::*;
    let [manage, plan]: [&[Right]; 2] = [&[Manage], &[Plan]];
    let all: Vec<(Op, Vec<Obj>, Kind, &[Right])> = vec![
        // 起票：上の対象の `plan`。依頼できる状態にするのは、依頼者
        (
            bare(Some(task), &[], other, false),
            vec![work],
            Kind::Task,
            plan,
        ),
        (
            bare(None, &[id], other, false),
            vec![goal],
            Kind::Goal,
            plan,
        ),
        (bare(None, &[], user, true), vec![], Kind::Task, manage),
        (
            Op::TaskReady(TaskStep {
                task: draft,
                expect: None,
            }),
            vec![draft.into()],
            Kind::Task,
            manage,
        ),
        (
            task_edit(TaskEdit {
                title: Some("別".into()),
                ..edit_task(task)
            }),
            vec![work],
            Kind::Task,
            manage,
        ),
        (
            task_edit(TaskEdit {
                assignee: Some(Some(other)),
                ..edit_task(task)
            }),
            vec![work],
            Kind::Task,
            plan,
        ),
        (
            Op::TaskDepend(TaskDepend {
                task,
                expect: None,
                on: draft,
                kind: DependKind::Done,
                remove: false,
                reason: None,
            }),
            vec![work],
            Kind::Task,
            plan,
        ),
        (
            Op::TaskWait(TaskWait {
                task,
                expect: None,
                step: WaitStep::Add {
                    kind: WaitKind::External,
                    on: None,
                    text: Some("架空の都合".into()),
                    blocks: true,
                },
            }),
            vec![work],
            Kind::Task,
            plan,
        ),
        (cancel_task(work), vec![work], Kind::Task, manage),
        (
            Op::TaskCorrect(TaskCorrect {
                task,
                expect: None,
                reason: "架空の理由".into(),
            }),
            vec![work],
            Kind::Task,
            &[Accept],
        ),
        (
            Op::RunSettle(RunSettle {
                run: RunId(run.id),
                expect: None,
                to: Settled::Unknown,
                reason: "架空の理由".into(),
            }),
            vec![run, work],
            Kind::Task,
            plan,
        ),
        (Op::GoalStart(step), vec![goal], Kind::Goal, manage),
        (
            Op::GoalRequire(GoalRequire {
                goal: id,
                expect: None,
                criterion,
                child,
                remove: false,
            }),
            vec![goal],
            Kind::Goal,
            manage,
        ),
        (
            Op::GoalEdit(GoalEdit {
                assignee: Some(Some(other)),
                ..edit_goal(id)
            }),
            vec![goal],
            Kind::Goal,
            plan,
        ),
        (
            Op::GoalAssess(GoalAssess {
                goal: id,
                expect: None,
                criterion,
                result: Assessed::Unknown,
                evidence: vec![],
                note: None,
            }),
            vec![goal],
            Kind::Goal,
            &[Plan, Achieve],
        ),
        (
            Op::GoalAchieve(GoalAchieve {
                goal: id,
                expect: Some(rev(stage.world(), goal)),
                note: None,
            }),
            vec![goal],
            Kind::Goal,
            &[Achieve],
        ),
        (
            Op::GoalAbandon(turn_goal(goal)),
            vec![goal],
            Kind::Goal,
            manage,
        ),
        (
            revise(stage.world(), doc, "別"),
            vec![doc],
            Kind::Doc,
            manage,
        ),
        (
            close(&[work], &["codex"], None),
            vec![work],
            Kind::Task,
            manage,
        ),
        (
            Op::LinkAdd(LinkStep {
                from: work,
                expect: None,
                to: Ref::Wmh(doc, None, None),
                role: LinkRole::Related,
            }),
            vec![work],
            Kind::Task,
            manage,
        ),
    ];
    for (op, refs, on, rights) in all {
        let got = stage.refuse(&by_other, &op);
        assert_eq!((got.code(), got.rule()), (Code::NotPermitted, Some(8)));
        let needed = Needed {
            on,
            rights,
            to_pass: false,
            root: Some(user),
        };
        let refs = refs.into_iter().map(|own| (own, None)).collect();
        assert_eq!(
            reasoned(got),
            (Reason::NotEntrusted(needed), refs),
            "{op:?}"
        );
    }

    // さらに任せるには、自分が任されているだけでは足りない。`answer` では、宛先に頼む
    pass(stage, &by(user), &give(Plan, None));
    for (request, op, right, root) in [
        (by(agent), give(Plan, None), plan, user),
        (by_other.clone(), give(Answer, Some(user)), &[Answer], user),
        (by(user), give(Answer, Some(other)), &[Answer], other),
    ] {
        let op = match op {
            Op::GrantGive(own) => Op::GrantGive(GrantGive {
                to: if request.given.actor_arg == Some(agent) {
                    other
                } else {
                    agent
                },
                ..own
            }),
            _ => panic!(),
        };
        let needed = Needed {
            on: Kind::Task,
            rights: right,
            to_pass: true,
            root: Some(root),
        };
        let expected = (Reason::NotEntrusted(needed), vec![(work, None)]);
        assert_eq!(reasoned(stage.refuse(&request, &op)), expected, "{op:?}");
    }
    // 取り消せるのは、任せた人、受け取った人、元の持ち主だけ
    let grant = stage.see(&by(user), &give(Manage, None)).grant.unwrap();
    let revoke = Op::GrantRevoke(GrantRevoke {
        grant,
        expect: None,
        reason: None,
    });
    let needed = Needed {
        on: Kind::Task,
        rights: &[],
        to_pass: false,
        root: Some(user),
    };
    let expected = (Reason::NotEntrusted(needed), vec![(work, None)]);
    assert_eq!(reasoned(stage.refuse(&by_other, &revoke)), expected);

    // 作ったTaskのある成果物の取り込みは、読めるTaskだけを示す
    let new = ReportedArtifact::New {
        title: "架空の成果物".into(),
        kind: "図".into(),
        content: content("元", None),
    };
    pass(stage, &by(agent), &report(task, vec![new]));
    let artifact = last(stage.world(), Kind::Artifact);
    let integrate = Op::ArtifactIntegrated(ArtifactIntegrated {
        artifact: ArtifactId(artifact.id),
        version: Ver::new(1).unwrap(),
        expect: None,
        into: "架空の置き場".into(),
        integrated_as: Ref::parse("git:9f1c2d3@1111aaaa:docs/list.md").unwrap(),
    });
    let needed = |root| {
        Reason::NotEntrusted(Needed {
            on: Kind::Task,
            rights: &[Plan, Accept],
            to_pass: false,
            root,
        })
    };
    let got = stage.refuse(&by_other, &integrate);
    let refs = vec![(artifact, None), (work, None)];
    assert_eq!(reasoned(got), (needed(Some(user)), refs));
    let accept = Op::TaskAccept(TaskAccept {
        task,
        expect: Some(rev(stage.world(), work)),
        report: ReportId(last(stage.world(), Kind::Report).id),
        meets_current: false,
        note: None,
    });
    let Reason::NotEntrusted(own) = stage.refuse(&by_other, &accept).reason else {
        panic!()
    };
    assert_eq!((own.rights, own.root), (&[Accept][..], Some(user)));
    // Taskを送れなくすると成果物にも伝わるので、成果物だけを緩める
    pass(stage, &person(user), &close_alone(work, &["codex"]));
    pass(stage, &person(user), &close_alone(artifact, &[]));
    let got = stage.refuse(&reads(other, "codex"), &integrate);
    assert_eq!(reasoned(got), (needed(None), vec![(artifact, None)]));
}

/// WMH-17：任せてもらう相手を送れなければ、いることも示さない。
pub fn unseen_owners_are_not_told(stage: &mut dyn Stage) {
    let [user, other, agent] = [0, 1, 2].map(|at| stage.world().actors[at]);
    // 名前に、書いたエージェントの読んだものの値が付く
    let secret = told(proxy(agent, user), &["codex"]);
    pass(stage, &secret, &add_actor(ActorKind::Person, false));
    let hidden = *stage.world().actors.last().unwrap();
    // 本人として起票する。名前を送れないことは、読む相手が人なら妨げない
    let add = TaskAdd {
        title: "架空の作業".into(),
        ai: Some(deny_all(&[])),
        ..TaskAdd::default()
    };
    pass(stage, &person(hidden), &Op::TaskAdd(add));
    let task = TaskId(last(stage.world(), Kind::Task).id);
    let step = Op::TaskReady(TaskStep { task, expect: None });
    for (name, root) in [("claude", Some(hidden)), ("codex", None)] {
        let got = stage.refuse(&reads(other, name), &step);
        let Reason::NotEntrusted(needed) = got.reason else {
            panic!("{got:?}")
        };
        assert_eq!((needed.root, needed.rights), (root, &[Right::Manage][..]));
        assert_eq!(got.refs, [(task.into(), None)], "{name}");
    }
}

/// 断るときは、渡された対象を示す。約束の例で空のものは、空のままにする。
pub fn refusals_name_the_target(stage: &mut dyn Stage) {
    let [user, other, agent] = [0, 1, 2].map(|at| stage.world().actors[at]);
    let draft = plain_task(stage, user);
    let assign = TaskEdit {
        assignee: Some(Some(agent)),
        ..edit_task(draft)
    };
    pass(stage, &by(user), &Op::TaskEdit(assign));
    let task = ready_task(stage, user, agent);
    let step = |task| TaskStep { task, expect: None };
    let start = Op::RunStart(step(task));
    pass(stage, &by(agent), &start);
    let run = last(stage.world(), Kind::Run);
    let told = |result| Op::RunReport(report_as(Reported::Run(RunId(run.id)), result));
    let question = made(stage, &ask(user, None), Kind::Question);
    let artifact = new_artifact(stage, agent);
    let goal = made(stage, &plain_goal(user), Kind::Goal);
    let bare = Op::GoalEdit(GoalEdit {
        requester: Some(other),
        ..edit_goal(GoalId(goal.id))
    });
    let link = LinkStep {
        from: draft.into(),
        expect: None,
        to: Ref::Wmh(goal, None, None),
        role: LinkRole::Related,
    };
    let integrate = Op::ArtifactIntegrated(ArtifactIntegrated {
        artifact,
        version: Ver::new(1).unwrap(),
        expect: None,
        into: "架空の置き場".into(),
        integrated_as: Ref::parse("git:9f1c2d3@1111aaaa:docs/list.md").unwrap(),
    });
    let conclude = Op::QuestionConclude(QuestionConclude {
        items: vec![ConcludeItem {
            question: QuestionId(question.id),
            expect: Some(Rev(1)),
            answer: ConclusionInput {
                text: Some("架空の答え".into()),
                ..ConclusionInput::default()
            },
            for_old_target: false,
        }],
    });
    let admin = Op::ActorEdit(ActorEdit {
        actor: agent,
        expect: None,
        name: None,
        admin: Some(true),
        state: None,
    });
    let misplaced = Op::GrantGive(GrantGive {
        on: Node::Task(draft),
        expect: None,
        power: Power::Right(Right::Plan),
        to: agent,
        may_delegate: false,
        on_behalf_of: Some(other),
    });
    let take_over = Op::GrantTakeOver(GrantTakeOver {
        on: Node::Task(draft),
        expect: None,
    });
    let unknown = TaskId(goal.id);
    use Reason::*;
    for (who, op, reason, on) in [
        (user, misplaced, Unfit(Input::OnBehalfOf), draft.into()),
        (agent, take_over, NeedsPerson, draft.into()),
        (agent, Op::TaskTake(step(unknown)), NotFound, unknown.into()),
        (agent, Op::TaskTake(step(draft)), WrongState, draft.into()),
        (user, Op::TaskReady(step(task)), WrongState, task.into()),
        (other, Op::TaskTake(step(task)), NotAssignee, task.into()),
        (other, start.clone(), NotAssignee, task.into()),
        (other, told(Ending::Failed), NotExecutor, run),
        (user, bare, RequesterFixed, goal),
        (user, Op::LinkRemove(link), NotTied, draft.into()),
        (user, integrate, NotRegistrant, artifact.into()),
        (other, conclude, NotConcluder, question),
        (
            other,
            Op::QuestionWithdraw(turn_question(question)),
            NotAsker,
            question,
        ),
        (user, admin.clone(), AdminNotPerson, agent.into()),
        (other, admin, NotAdmin, agent.into()),
    ] {
        let got = stage.refuse(&by(who), &op);
        assert_eq!(reasoned(got), (reason, vec![(on, None)]), "{op:?}");
    }
    pass(stage, &by(agent), &told(Ending::Failed));
    let got = stage.refuse(&by(agent), &told(Ending::Failed));
    assert_eq!(reasoned(got), (WrongState, vec![(run, None)]));
}

/// 最後に残した代理の記録。
pub fn last_proxy(world: &World) -> Proxy {
    world.proxies.last_key_value().unwrap().1.0.clone()
}

/// `judge` の依頼を、代理で記録したTask。
fn requested(stage: &mut dyn Stage, judge: ActorId, parent: Option<TaskId>) -> Proxy {
    let agent = stage.world().actors[2];
    let add = TaskAdd {
        title: "架空の作業".into(),
        fields: TaskFields {
            purpose: Some("架空の目的".into()),
            conditions: Some(vec!["架空の条件".into()]),
            ..TaskFields::default()
        },
        requester: Some(judge),
        assignee: Some(agent),
        parent,
        ready: true,
        ..TaskAdd::default()
    };
    pass(stage, &proxy(agent, judge), &Op::TaskAdd(add));
    last_proxy(stage.world())
}

/// 依頼を取り消せないように、実行を始める。
fn begin(stage: &mut dyn Stage, task: Obj) {
    let agent = stage.world().actors[2];
    let step = TaskStep {
        task: TaskId(task.id),
        expect: None,
    };
    pass(stage, &by(agent), &Op::TaskTake(step.clone()));
    pass(stage, &by(agent), &Op::RunStart(step));
}

/// WMH-17：まとめた記録のどれで断るかは、送れないTaskが上にいくつあっても変わらない。
pub fn unseen_parents_do_not_change_the_order(stage: &mut dyn Stage) {
    let user = stage.world().actors[0];
    for above in [[0, 0], [1, 0], [0, 1], [3, 1], [1, 3]] {
        let pair = above.map(|count| {
            let mut parent = None;
            let mut parents = vec![];
            for _ in 0..count {
                let add = TaskAdd {
                    title: "架空の親".into(),
                    requester: Some(user),
                    parent,
                    ..TaskAdd::default()
                };
                pass(stage, &by(user), &Op::TaskAdd(add));
                let id = last(stage.world(), Kind::Task);
                parents.push(id);
                parent = Some(TaskId(id.id));
            }
            let own = requested(stage, user, parent);
            begin(stage, own.obj);
            for id in parents {
                pass(stage, &by(user), &close_alone(id, &["codex"]));
            }
            own
        });
        let mut items = pair.each_ref().map(|own| cancelling(own.id, "架空の理由"));
        for _ in 0..2 {
            let got = stage.refuse(&reads(user, "codex"), &reviewing(&items));
            assert_eq!(got.reason, Reason::RunsLeft);
            assert_eq!(got.refs[0], (pair[0].obj, None), "{above:?}");
            items.reverse();
        }
    }
}

fn orders(all: &[usize]) -> Vec<Vec<usize>> {
    match all {
        [] => vec![vec![]],
        _ => {
            let each = all.iter().flat_map(|first| {
                let rest: Vec<_> = all.iter().filter(|own| *own != first).copied().collect();
                let rest = orders(&rest).into_iter();
                rest.map(|own| [vec![*first], own].concat())
            });
            each.collect()
        }
    }
}

/// 断る理由、記号、参照は、誤りがいくつあっても、渡した順で変わらない。
pub fn any_order_is_refused_alike(stage: &mut dyn Stage) {
    let [user, other] = [0, 1].map(|at| stage.world().actors[at]);
    let running = requested(stage, user, None);
    begin(stage, running.obj);
    let fine = requested(stage, user, None);
    let silent = requested(stage, user, None);
    let others = requested(stage, other, None);
    let hidden = requested(stage, user, None);
    pass(
        stage,
        &person(user),
        &close(&[hidden.obj], &["codex"], None),
    );
    let known = requested(stage, user, None);
    let confirm = ReviewItem {
        action: ReviewAction::Confirm,
        ..cancelling(known.id, "架空の理由")
    };
    pass(stage, &by(user), &reviewing(&[confirm]));
    let late = requested(stage, user, None);
    begin(stage, late.obj);
    let nothing = ProxyId(Ulid::from_bits(5));
    let ids = [
        nothing, running.id, fine.id, silent.id, others.id, hidden.id, known.id, late.id,
    ];
    let items = ids.map(|id| ReviewItem {
        reason: (id != silent.id).then(|| "架空の理由".into()),
        ..cancelling(id, "")
    });
    let request = reads(user, "codex");
    // 一つずつ渡したときの答え。確かめてよい記録かは、何かを取り消す前に、IDの順に見る
    let unfit = [nothing, silent.id, others.id, hidden.id, known.id];
    let alone = items.each_ref().map(|item| {
        let decided = stage
            .world()
            .clone()
            .decide(&request, &reviewing(std::slice::from_ref(item)));
        match decided {
            Ok(_) => None,
            Err(Stop::Reject(reject)) => Some(reject),
            Err(stop) => panic!("{stop:?}"),
        }
    });
    let reasons = alone
        .iter()
        .flatten()
        .map(|own| format!("{:?}", own.reason));
    assert_eq!(reasons.collect::<BTreeSet<_>>().len(), 6);
    let picks = (0..1_usize << items.len()).filter(|own| [2, 3].contains(&own.count_ones()));
    let picks = picks.map(|bits| (0..items.len()).filter(|at| bits >> at & 1 == 1).collect());
    let picks: Vec<Vec<usize>> = picks.collect();
    for pick in picks {
        let first = pick.iter().find(|at| unfit.contains(&ids[**at]));
        let mut expected = first.map(|at| alone[*at].clone().unwrap());
        for order in orders(&pick) {
            let items: Vec<ReviewItem> = order.iter().map(|at| items[*at].clone()).collect();
            let got = stage.refuse(&request, &reviewing(&items));
            assert_eq!(got, *expected.get_or_insert(got.clone()), "{order:?}");
        }
    }
}

/// まとめて確かめた記録ごとに、結果と理由と、取り消した行の理由が合うか。
pub fn check_reasons(old: &World, items: &[ReviewItem], outcome: &Outcome) {
    let body = |id: Option<TextId>| {
        let texts = outcome.changes.iter().filter_map(|own| match own {
            Change::Text(own) => Some(own),
            _ => None,
        });
        id.map(|id| texts.clone().find(|own| own.id == id).unwrap().body.clone())
    };
    let ended = |row: Option<Ulid>| {
        let mut all = outcome.changes.iter().filter_map(|own| match own {
            Change::End(End::Acceptance { id, reason, .. }) => Some((id.0, *reason)),
            Change::End(End::Achievement { id, reason, .. }) => Some((id.0, *reason)),
            Change::End(End::Grant { id, reason, .. }) => Some((id.0, *reason)),
            Change::End(End::Permit { id, reason, .. }) => Some((id.0, *reason)),
            _ => None,
        });
        all.find(|own| Some(own.0) == row).map(|own| body(own.1))
    };
    let got = outcome.changes.iter().filter_map(|own| match own {
        Change::End(End::Proxy {
            id, result, reason, ..
        }) => {
            let row = ended(old.proxies[id].0.record);
            Some((*id, *result, body(*reason), row))
        }
        _ => None,
    });
    let mut got: Vec<_> = got.collect();
    got.sort_by_key(|own| own.0);
    let expected = items.iter().map(|item| {
        let result = match item.action {
            ReviewAction::Confirm => Reviewed::Confirmed,
            ReviewAction::Cancel => Reviewed::Rejected,
        };
        let own = &old.proxies[&item.record].0;
        let live = match (item.action, own.decision) {
            (ReviewAction::Confirm, _) => false,
            (_, Decision::Accept) => old.acceptances[&AcceptanceId(own.record.unwrap())].1,
            (_, Decision::Achieve) => old.achievements[&AchievementId(own.record.unwrap())].2,
            (_, Decision::Grant | Decision::Permit) => old.handed[&own.record.unwrap()].1,
            _ => false,
        };
        let row = live.then(|| item.reason.clone());
        (item.record, result, item.reason.clone(), row)
    });
    let mut expected: Vec<_> = expected.collect();
    expected.sort_by_key(|own| own.0);
    assert_eq!(got, expected);
}

// ---- 版と履歴 ----

/// 取り込みの行と警告は、取り込んだ版のものになる。ほかの版の受入や、作ったTaskと取り違えない。
pub fn integrations_name_their_version(stage: &mut dyn Stage) {
    let [user, agent] = [0, 2].map(|at| stage.world().actors[at]);
    let task = ready_task(stage, user, agent);
    let own = ReportedArtifact::New {
        title: "架空の成果物".into(),
        kind: "図".into(),
        content: content("一", None),
    };
    pass(stage, &by(agent), &report(task, vec![own]));
    let filed = ReportId(last(stage.world(), Kind::Report).id);
    let obj = last(stage.world(), Kind::Artifact);
    let artifact = ArtifactId(obj.id);
    let version = ArtifactVersionAdd {
        artifact,
        expect: None,
        content: content("二", None),
    };
    pass(stage, &by(agent), &Op::ArtifactVersion(version));
    let mut integrate = |number: u64, warned: Option<Obj>| {
        let version = Ver::new(number).unwrap();
        let into = format!("架空の取り込み先{number}");
        let step = Op::ArtifactIntegrated(ArtifactIntegrated {
            artifact,
            version,
            expect: None,
            into: into.clone(),
            integrated_as: Ref::parse("git:9f1c2d3").unwrap(),
        });
        let outcome = stage.see(&by(agent), &step);
        let warnings: Vec<_> = warned
            .into_iter()
            .map(|obj| Warning {
                code: WarningCode::NotAccepted,
                obj: Some((obj, None)),
            })
            .collect();
        assert_eq!(outcome.warnings, warnings, "{number}");
        let rows = outcome.changes.iter().filter_map(|own| match own {
            Change::Add(Fixed::Integration {
                artifact,
                version,
                into,
                ..
            }) => Some((*artifact, *version, stage.world().texts[into].body.clone())),
            _ => None,
        });
        assert_eq!(rows.collect::<Vec<_>>(), [(artifact, version, into)]);
        let events = outcome.changes.iter().filter_map(|own| match own {
            Change::Event(own) => Some((own.obj, own.kind, own.version)),
            _ => None,
        });
        let told = (obj, EventKind::Integration, Some(version));
        assert_eq!(events.collect::<Vec<_>>(), [told]);
    };
    // 第2版は、どの実行も作っていない
    integrate(1, Some(task.into()));
    integrate(2, Some(obj));
    let accept = |stage: &mut dyn Stage| {
        let Object::Task(own) = &stage.world().objects[&task.into()] else {
            panic!()
        };
        let accept = TaskAccept {
            task,
            expect: Some(own.now.held.rev),
            report: filed,
            meets_current: false,
            note: None,
        };
        pass(stage, &by(user), &Op::TaskAccept(accept));
    };
    accept(stage);
    let mut integrate = |number: u64, warned: Option<Obj>| {
        let step = Op::ArtifactIntegrated(ArtifactIntegrated {
            artifact,
            version: Ver::new(number).unwrap(),
            expect: None,
            into: "架空の取り込み先".into(),
            integrated_as: Ref::parse("git:9f1c2d3").unwrap(),
        });
        let outcome = stage.see(&by(agent), &step);
        let got = outcome.warnings.iter().map(|own| (own.code, own.obj));
        let expected = warned.map(|obj| (WarningCode::NotAccepted, Some((obj, None))));
        assert_eq!(
            got.collect::<Vec<_>>(),
            Vec::from_iter(expected),
            "{number}"
        );
    };
    integrate(1, None);
    integrate(2, Some(obj));
}

/// 結び付きを足し、外した履歴は、今の版を付け、足した行を `to`、外した行を `from` だけに持つ。
pub fn link_events_name_the_row(stage: &mut dyn Stage) {
    let agent = stage.world().actors[2];
    let artifact = new_artifact(stage, agent);
    let version = ArtifactVersionAdd {
        artifact,
        expect: None,
        content: content("二", None),
    };
    pass(stage, &by(agent), &Op::ArtifactVersion(version));
    let step = LinkStep {
        from: artifact.into(),
        expect: None,
        to: Ref::parse("git:9f1c2d3@1111aaaa:docs/list.md").unwrap(),
        role: LinkRole::Related,
    };
    let events = |outcome: &Outcome| {
        let own = outcome.changes.iter().filter_map(|own| match own {
            Change::Event(own) => Some(own.clone()),
            _ => None,
        });
        own.collect::<Vec<_>>()
    };
    let added = stage.see(&by(agent), &Op::LinkAdd(step.clone()));
    let row = added.changes.iter().find_map(|own| match own {
        Change::Add(Fixed::Ref { id, .. }) => Some(id.0),
        _ => None,
    });
    let event = Event {
        kind: EventKind::Link,
        obj: artifact.into(),
        version: Ver::new(2),
        field: Some(Field::Reference),
        from: None,
        to: row.map(Value::Record),
        reason: None,
    };
    assert_eq!(events(&added), vec![event.clone()]);
    let removed = stage.see(&by(agent), &Op::LinkRemove(step));
    let event = Event {
        from: event.to,
        to: None,
        ..event
    };
    assert_eq!(events(&removed), [event]);
}

// ---- 認めなかった判断を直す ----

/// 操作の名前。
fn name_of(op: &Op) -> &'static str {
    match op {
        Op::Visibility(_) => "visibility",
        Op::RunReport(_) => "run report",
        Op::GoalEdit(_) => "goal edit",
        Op::GoalAssess(_) => "goal assess",
        Op::GoalAbandon(_) => "goal abandon",
        Op::GoalReopen(_) => "goal reopen",
        Op::QuestionEdit(_) => "question edit",
        Op::QuestionAnswer(_) => "question answer",
        Op::QuestionWithdraw(_) => "question withdraw",
        Op::QuestionReopen(_) => "question reopen",
        Op::GrantGive(_) => "grant give",
        Op::ProjectEdit(_) => "project edit",
        Op::ActorEdit(_) => "actor edit",
        Op::TaskEdit(_) => "task edit",
        Op::TaskDepend(_) => "task depend",
        Op::TaskWait(_) => "task wait",
        Op::TaskCancel(_) => "task cancel",
        Op::TaskReopen(_) => "task reopen",
        Op::TaskCorrect(_) => "task correct",
        Op::DocRevise(_) => "doc revise",
        Op::LinkAdd(_) => "link add",
        Op::LinkRemove(_) => "link remove",
        other => panic!("{other:?}"),
    }
}

/// 対象の、直せる内容。番号と、書き直した文章のIDは含まない。
fn contents(world: &World, obj: Obj) -> Vec<String> {
    let body = |id: TextId| world.texts[&id].body.clone();
    let some = |id: Option<TextId>| id.map(body);
    let mut all = match &world.objects[&obj] {
        Object::Project(own) => {
            let title = (body(own.now.title), some(own.now.summary));
            vec![format!(
                "{title:?} {:?} {:?}",
                own.now.parent, own.now.state
            )]
        }
        Object::Actor(own) => vec![format!("{} {:?}", body(own.now.name), own.now.state)],
        Object::Goal(own) => {
            let def = world.goal_now(own).criteria.into_iter();
            let def = def.map(|row| &world.criteria[&row]);
            let def: Vec<_> = def.map(|own| (body(own.0), own.1.clone())).collect();
            let now = &own.now;
            let title = (body(now.title), some(now.summary));
            vec![format!(
                "{title:?} {def:?} {:?} {:?}",
                now.state, now.assignee
            )]
        }
        Object::Question(own) => {
            let def = &world.question_versions[&(own.id, own.now.version.now.unwrap())];
            let (title, text) = (body(own.now.title), body(def.text));
            vec![format!(
                "{title} {text} {:?} {}",
                own.now.state, own.now.person_only
            )]
        }
        Object::Task(own) => {
            let now = &own.now;
            let fixed = || &world.task_versions[&(own.id, now.version.now.unwrap())];
            let def = now.draft.as_ref().unwrap_or_else(fixed);
            let title = (body(now.title), some(now.summary), some(def.purpose));
            let held = (now.state, now.assignee, now.parent, now.held.owner);
            vec![format!("{title:?} {held:?}")]
        }
        Object::Doc(own) => {
            let row = world.doc_versions[&(own.id, own.now.version.now.unwrap())].0;
            vec![format!(
                "{} {} {:?}",
                body(own.now.title),
                body(row),
                own.now.state
            )]
        }
        Object::Report(_) | Object::Artifact(_) => vec![],
        other => panic!("{other:?}"),
    };
    all.push(format!("{:?}", audience_of(world, &world.objects[&obj])));
    let refs = world.refs.values().filter(|own| own.0 == obj);
    let refs = refs.filter(|own| [Role::Related, Role::ReflectedIn].contains(&own.1));
    all.extend(refs.map(|own| format!("{:?} {:?}", own.1, own.2.clone().map(body))));
    let depends = world.dependencies.iter().filter(|own| obj == own.0.into());
    all.extend(depends.map(|own| format!("{:?} {:?}", own.1, some(own.2))));
    let waits = world
        .waits
        .values()
        .filter(|own| own.1 && obj == own.0.task.into());
    all.extend(waits.map(|(own, _)| format!("{:?} {:?} {}", own.on, some(own.text), own.blocks)));
    let ties = world.task_goals.iter().filter(|own| obj == own.0.into());
    all.extend(ties.map(|own| format!("{own:?}")));
    let ties = world
        .question_links
        .iter()
        .filter(|own| obj == own.0.into());
    all.extend(ties.map(|own| format!("{own:?}")));
    let ties = world.project_links.iter().filter(|own| own.1 == obj);
    all.extend(ties.map(|own| format!("{own:?}")));
    let grants = world.live().filter_map(|own| match own {
        Handed::Grant(own) if obj == own.on.into() => Some((own.right, own.to)),
        _ => None,
    });
    all.extend(grants.map(|own| format!("{own:?}")));
    all.sort();
    all
}

/// 代理で行った `op` を認めず、案内された操作の名前を返す。
fn marked(stage: &mut dyn Stage, op: &Op) -> Option<&'static str> {
    let [user, agent] = [0, 2].map(|at| stage.world().actors[at]);
    let before = stage.world().proxies.len();
    pass(stage, &proxy(agent, user), op);
    let own = last_proxy(stage.world());
    assert_eq!(stage.world().proxies.len(), before + 1);
    pass(
        stage,
        &person(user),
        &reviewing(&[cancelling(own.id, "架空の理由")]),
    );
    remedy(stage.world(), &Reader::Human, &own).unwrap()
}

/// 代理で行った `op` を、案内された操作 `undo` で、元に戻せるか。
fn restores(stage: &mut dyn Stage, obj: Obj, op: &Op, undo: impl FnOnce(&World) -> Op) {
    let user = stage.world().actors[0];
    let before = contents(stage.world(), obj);
    let fix = marked(stage, op);
    assert_ne!(contents(stage.world(), obj), before, "{op:?}");
    let undo = undo(stage.world());
    assert_eq!(fix, Some(name_of(&undo)), "{op:?}");
    pass(stage, &person(user), &undo);
    assert_eq!(contents(stage.world(), obj), before, "{op:?}");
}

/// 案内された操作 `undo` で、対象の状態を `to` にできるか。
fn leads_to(stage: &mut dyn Stage, obj: Obj, op: &Op, undo: Op, to: &str) {
    let user = stage.world().actors[0];
    assert_eq!(marked(stage, op), Some(name_of(&undo)), "{op:?}");
    pass(stage, &person(user), &undo);
    assert_eq!(state_name(stage.world(), obj), to, "{op:?}");
}

/// 今の更新番号。
fn rev(world: &World, obj: Obj) -> Rev {
    match &world.objects[&obj] {
        Object::Goal(own) => own.now.held.rev,
        Object::Task(own) => own.now.held.rev,
        Object::Doc(own) => own.now.held.rev,
        other => panic!("{other:?}"),
    }
}

fn state_name(world: &World, obj: Obj) -> &'static str {
    match &world.objects[&obj] {
        Object::Goal(own) => State::Goal(own.now.state).name(),
        Object::Question(own) => State::Question(own.now.state).name(),
        Object::Task(own) => State::Task(own.now.state).name(),
        other => panic!("{other:?}"),
    }
}

fn plain_task(stage: &mut dyn Stage, user: ActorId) -> TaskId {
    let add = TaskAdd {
        title: "架空の作業".into(),
        fields: TaskFields {
            purpose: Some("架空の目的".into()),
            integrate_into: Some("架空の取り込み先".into()),
            ..TaskFields::default()
        },
        requester: Some(user),
        ..TaskAdd::default()
    };
    pass(stage, &by(user), &Op::TaskAdd(add));
    TaskId(last(stage.world(), Kind::Task).id)
}

fn edit_task(task: TaskId) -> TaskEdit {
    TaskEdit {
        task,
        expect: None,
        title: None,
        summary: None,
        fields: TaskFields::default(),
        requester: None,
        assignee: None,
        parent: None,
        goals: None,
        projects: None,
        derived_from: vec![],
        reason: None,
    }
}

fn plain_goal(user: ActorId) -> Op {
    Op::GoalAdd(GoalAdd {
        title: "架空の目標".into(),
        fields: GoalFields {
            criteria: Some(vec![CriterionInput {
                id: None,
                text: "架空の条件".into(),
                requires: None,
            }]),
            ..GoalFields::default()
        },
        requester: Some(user),
        assignee: Some(user),
        ..GoalAdd::default()
    })
}

fn edit_goal(goal: GoalId) -> GoalEdit {
    GoalEdit {
        goal,
        expect: None,
        title: None,
        summary: None,
        fields: GoalFields::default(),
        requester: None,
        assignee: None,
        projects: None,
        derived_from: vec![],
        reason: None,
    }
}

fn plain_doc() -> Op {
    Op::DocAdd(DocAdd {
        title: "架空の文書".into(),
        body: "架空の本文".into(),
        ..DocAdd::default()
    })
}

fn revise(world: &World, doc: Obj, body: &str) -> Op {
    Op::DocRevise(DocRevise {
        doc: DocId(doc.id),
        expect: Some(rev(world, doc)),
        title: None,
        body: Some(body.into()),
        summary: None,
        projects: None,
        state: None,
        replaced_by: None,
        note: None,
        derived_from: vec![],
    })
}

fn plain_project() -> Op {
    Op::ProjectAdd(add_project())
}

fn turn_goal(goal: Obj) -> GoalTurn {
    GoalTurn {
        goal: GoalId(goal.id),
        expect: None,
        reason: "架空の理由".into(),
    }
}

fn turn_question(question: Obj) -> QuestionTurn {
    QuestionTurn {
        question: QuestionId(question.id),
        expect: None,
        reason: "架空の理由".into(),
    }
}

fn cancel_task(task: Obj) -> Op {
    Op::TaskCancel(TaskCancel {
        task: TaskId(task.id),
        expect: None,
        reason: "架空の理由".into(),
        keep: vec![],
        end_runs: false,
    })
}

fn made(stage: &mut dyn Stage, op: &Op, kind: Kind) -> Obj {
    let user = stage.world().actors[0];
    pass(stage, &by(user), op);
    last(stage.world(), kind)
}

/// 結び付きは、報告と成果物を含むどの種類でも、足したら `link remove`、外したら `link add` で戻せる。
pub fn links_are_restored(stage: &mut dyn Stage) {
    let [user, agent] = [0, 2].map(|at| stage.world().actors[at]);
    let task = ready_task(stage, user, agent);
    let own = ReportedArtifact::New {
        title: "架空の成果物".into(),
        kind: "図".into(),
        content: content("一", None),
    };
    pass(stage, &by(agent), &report(task, vec![own]));
    let filed = [Kind::Report, Kind::Artifact].map(|kind| last(stage.world(), kind));
    let mut all = vec![task.into(), filed[0], filed[1]];
    all.push(made(stage, &plain_goal(user), Kind::Goal));
    all.push(made(stage, &ask(user, None), Kind::Question));
    all.push(made(stage, &plain_doc(), Kind::Doc));
    all.push(made(stage, &plain_project(), Kind::Project));
    for (from, role) in all.iter().zip(LinkRole::ALL.iter().cycle()) {
        let step = LinkStep {
            from: *from,
            expect: None,
            to: Ref::parse("git:9f1c2d3@1111aaaa:docs/list.md").unwrap(),
            role: *role,
        };
        let [add, remove] = [Op::LinkAdd(step.clone()), Op::LinkRemove(step)];
        restores(stage, *from, &add, |_| remove.clone());
        // もう外してあれば、直すことはない
        let gone = last_proxy(stage.world());
        assert_eq!(remedy(stage.world(), &Reader::Human, &gone), Ok(None));
        pass(stage, &by(user), &add);
        restores(stage, *from, &remove, |_| add.clone());
    }
}

/// 依存と待つ理由は、それを足し外しする操作で戻せる。親の変更は、`task edit` で戻せる。
pub fn waiting_is_restored(stage: &mut dyn Stage) {
    let user = stage.world().actors[0];
    let [task, on] = [0, 1].map(|_| plain_task(stage, user));
    let obj = Obj::from(task);
    for kind in [DependKind::Done, DependKind::Integrated] {
        let depend = |remove| {
            Op::TaskDepend(TaskDepend {
                task,
                expect: None,
                on,
                kind,
                remove,
                reason: None,
            })
        };
        restores(stage, obj, &depend(false), |_| depend(true));
        let gone = last_proxy(stage.world());
        assert_eq!(remedy(stage.world(), &Reader::Human, &gone), Ok(None));
        pass(stage, &by(user), &depend(false));
        restores(stage, obj, &depend(true), |_| depend(false));
        let back = last_proxy(stage.world());
        assert_eq!(remedy(stage.world(), &Reader::Human, &back), Ok(None));
        pass(stage, &by(user), &depend(true));
    }
    let question = QuestionId(made(stage, &ask(user, None), Kind::Question).id);
    for (on, text) in [(Some(question), None), (None, Some("架空の都合"))] {
        let wait = |step| {
            Op::TaskWait(TaskWait {
                task,
                expect: None,
                step,
            })
        };
        let add = wait(WaitStep::Add {
            kind: match on {
                Some(_) => WaitKind::Question,
                None => WaitKind::External,
            },
            on,
            text: text.map(Into::into),
            blocks: true,
        });
        let clear = |world: &World| {
            let mut live = world
                .waits
                .values()
                .filter(|own| own.1 && own.0.task == task);
            wait(WaitStep::Clear(live.next().unwrap().0.id))
        };
        restores(stage, obj, &add, clear);
        let gone = last_proxy(stage.world());
        assert_eq!(remedy(stage.world(), &Reader::Human, &gone), Ok(None));
        pass(stage, &by(user), &add);
        let op = clear(stage.world());
        restores(stage, obj, &op, |_| add.clone());
        let op = clear(stage.world());
        pass(stage, &by(user), &op);
    }
    // 履歴の相手は、どれもTaskだけれど、親と、依存は、直す操作が違う
    let parent = |to| {
        Op::TaskEdit(TaskEdit {
            parent: Some(to),
            reason: Some("架空の理由".into()),
            ..edit_task(task)
        })
    };
    restores(stage, obj, &parent(Some(on)), |_| parent(None));
    pass(stage, &by(user), &parent(Some(on)));
    restores(stage, obj, &parent(None), |_| parent(Some(on)));
    // 終わったTaskの依存は変えられないので、先に戻す
    let other = plain_task(stage, user);
    let depend = |remove| {
        Op::TaskDepend(TaskDepend {
            task,
            expect: None,
            on: other,
            kind: DependKind::Done,
            remove,
            reason: None,
        })
    };
    assert_eq!(marked(stage, &depend(false)), Some("task depend"));
    let own = last_proxy(stage.world());
    pass(stage, &person(user), &cancel_task(obj));
    assert_eq!(
        remedy(stage.world(), &Reader::Human, &own),
        Ok(Some("task reopen"))
    );
    let reopen = TaskReopen {
        task,
        expect: None,
        reason: "架空の理由".into(),
        detach: true,
    };
    pass(stage, &person(user), &Op::TaskReopen(reopen));
    assert_eq!(
        remedy(stage.world(), &Reader::Human, &own),
        Ok(Some("task depend"))
    );
    pass(stage, &person(user), &depend(true));
}

/// 定義、題、結び付き、担当、公開範囲、権利を変えた操作は、その種類を直す操作で戻せる。
pub fn edits_are_restored(stage: &mut dyn Stage) {
    let [user, agent] = [0, 2].map(|at| stage.world().actors[at]);
    let project = stage.world().projects[0];
    let goal = made(stage, &plain_goal(user), Kind::Goal);
    let task = plain_task(stage, user);
    let edits = |title: Option<&str>, purpose: Option<&str>| TaskEdit {
        title: title.map(Into::into),
        fields: TaskFields {
            purpose: purpose.map(Into::into),
            ..TaskFields::default()
        },
        ..edit_task(task)
    };
    for [op, undo] in [
        [edits(Some("別"), None), edits(Some("架空の作業"), None)],
        [edits(None, Some("別")), edits(None, Some("架空の目的"))],
        [Some(vec![GoalId(goal.id)]), Some(vec![])].map(|goals| TaskEdit {
            goals,
            ..edit_task(task)
        }),
        [Some(vec![project]), Some(vec![])].map(|projects| TaskEdit {
            projects,
            ..edit_task(task)
        }),
        [Some(Some(agent)), Some(None)].map(|assignee| TaskEdit {
            assignee,
            ..edit_task(task)
        }),
    ] {
        restores(stage, task.into(), &Op::TaskEdit(op), |_| {
            Op::TaskEdit(undo)
        });
    }

    let id = GoalId(goal.id);
    let titled = |title: &str| {
        Op::GoalEdit(GoalEdit {
            title: Some(title.into()),
            ..edit_goal(id)
        })
    };
    restores(stage, goal, &titled("別"), |_| titled("架空の目標"));
    let child = GoalId(made(stage, &plain_goal(user), Kind::Goal).id);
    let Object::Goal(own) = &stage.world().objects[&goal] else {
        panic!()
    };
    let criterion = stage.world().goal_now(own).criteria[0].0;
    let require = GoalRequire {
        goal: id,
        expect: None,
        criterion,
        child,
        remove: false,
    };
    let needs = |requires| {
        Op::GoalEdit(GoalEdit {
            fields: GoalFields {
                criteria: Some(vec![CriterionInput {
                    id: Some(criterion),
                    text: "架空の条件".into(),
                    requires: Some(requires),
                }]),
                ..GoalFields::default()
            },
            ..edit_goal(id)
        })
    };
    restores(stage, goal, &Op::GoalRequire(require), |_| needs(vec![]));

    let question = made(stage, &ask(user, None), Kind::Question);
    let edit = |text: Option<&str>, person_only| {
        Op::QuestionEdit(QuestionEdit {
            question: QuestionId(question.id),
            expect: None,
            title: None,
            summary: None,
            text: text.map(Into::into),
            options: None,
            recommended: None,
            recommended_reason: None,
            targets: None,
            links: None,
            person_only,
            derived_from: vec![],
        })
    };
    let old = edit(Some("どちらにするか"), None);
    restores(stage, question, &edit(Some("別"), None), |_| old);
    let doc = made(stage, &plain_doc(), Kind::Doc);
    let op = revise(stage.world(), doc, "別");
    restores(stage, doc, &op, |world| revise(world, doc, "架空の本文"));
    let own = made(stage, &plain_project(), Kind::Project);
    let titled = |title: &str| {
        Op::ProjectEdit(ProjectEdit {
            title: Some(title.into()),
            ..edit_project(ProjectId(own.id))
        })
    };
    let Object::Project(now) = &stage.world().objects[&own] else {
        panic!()
    };
    let title = stage.world().texts[&now.now.title].body.clone();
    let fix = marked(stage, &titled("別"));
    assert_eq!(fix, Some("project edit"));
    pass(stage, &person(user), &titled(&title));
    let other = stage.world().actors[1];
    let named = |name: &str| {
        Op::ActorEdit(ActorEdit {
            name: Some(name.into()),
            ..edit_actor(other)
        })
    };
    let now = stage.world().actor(other).now.name;
    let name = stage.world().texts[&now].body.clone();
    restores(stage, other.into(), &named("別"), |_| named(&name));

    // 終わった後に直せないものは先に戻し、題は、そのまま直す
    let obj = Obj::from(task);
    let assigned = TaskEdit {
        assignee: Some(Some(agent)),
        ..edit_task(task)
    };
    let records = [
        assigned,
        edits(None, Some("別の目的")),
        edits(Some("別の題"), None),
    ];
    let records = records.map(|op| {
        marked(stage, &Op::TaskEdit(op));
        last_proxy(stage.world())
    });
    pass(stage, &person(user), &cancel_task(obj));
    let fixes = records.map(|own| remedy(stage.world(), &Reader::Human, &own).unwrap());
    let reopen = Some("task reopen");
    assert_eq!(fixes, [reopen, reopen, Some("task edit")]);
    let retitled = Op::TaskEdit(edits(Some("架空の作業"), None));
    pass(stage, &person(user), &retitled);
    let reopen = TaskReopen {
        task,
        expect: None,
        reason: "架空の理由".into(),
        detach: false,
    };
    pass(stage, &person(user), &Op::TaskReopen(reopen));

    // 公開範囲と権利
    restores(stage, obj, &close(&[obj], &["codex"], None), |_| {
        close(&[obj], &[], None)
    });
    let give = Op::GrantGive(GrantGive {
        on: Node::Task(task),
        expect: None,
        power: Power::Right(Right::Plan),
        to: agent,
        may_delegate: false,
        on_behalf_of: None,
    });
    pass(stage, &by(user), &give);
    let grant = stage.world().live().next().unwrap().id();
    let revoke = Op::GrantRevoke(GrantRevoke {
        grant,
        expect: None,
        reason: None,
    });
    restores(stage, obj, &revoke, |_| give);

    // 内容の元は外せない。それで厳しくなった値だけは、緩められる
    let from = |to: Obj| {
        Op::TaskEdit(TaskEdit {
            derived_from: vec![Origin {
                to: Ref::Wmh(to, None, None),
                audience: None,
            }],
            ..edit_task(task)
        })
    };
    assert_eq!(marked(stage, &from(doc)), None);
    pass(stage, &person(user), &close(&[doc], &["codex"], None));
    pass(stage, &person(user), &close(&[obj], &[], None));
    assert_eq!(marked(stage, &from(goal)), None);
    let shut = made(stage, &plain_doc(), Kind::Doc);
    pass(stage, &person(user), &close(&[shut], &["d"], None));
    let mut request = proxy(agent, user);
    request.given.reader_arg = Some(Reader::Ai(provider("claude")));
    pass(stage, &request, &from(shut));
    let own = last_proxy(stage.world());
    assert_eq!(
        remedy(stage.world(), &Reader::Human, &own),
        Ok(Some("visibility"))
    );
    pass(stage, &person(user), &close(&[obj], &[], None));
    // 依頼者は、一度だけ決まる
    let add = TaskAdd {
        title: "架空の作業".into(),
        ..TaskAdd::default()
    };
    pass(stage, &by(agent), &Op::TaskAdd(add));
    let bare = TaskId(last(stage.world(), Kind::Task).id);
    let take = GrantTakeOver {
        on: Node::Task(bare),
        expect: None,
    };
    pass(stage, &by(user), &Op::GrantTakeOver(take));
    let ask_by = TaskEdit {
        requester: Some(user),
        ..edit_task(bare)
    };
    assert_eq!(marked(stage, &Op::TaskEdit(ask_by)), None);
}

/// 状態を移した判断は、案内した操作で、次の状態に進めるか、前に戻せる。もう移っていれば、案内しない。
pub fn turns_are_restored(stage: &mut dyn Stage) {
    let [user, agent] = [0, 2].map(|at| stage.world().actors[at]);
    // 登録と再開は、取り下げるか中止する
    let abandon = |world: &World| Op::GoalAbandon(turn_goal(last(world, Kind::Goal)));
    let withdraw = |world: &World| Op::QuestionWithdraw(turn_question(last(world, Kind::Question)));
    let cancel = |world: &World| cancel_task(last(world, Kind::Task));
    let draft = Op::TaskAdd(TaskAdd {
        title: "架空の作業".into(),
        requester: Some(user),
        ..TaskAdd::default()
    });
    type Undo<'a> = &'a dyn Fn(&World) -> Op;
    let starts: [(Op, Kind, Undo, &str); 3] = [
        (plain_goal(user), Kind::Goal, &abandon, "abandoned"),
        (ask_self(user), Kind::Question, &withdraw, "withdrawn"),
        (draft, Kind::Task, &cancel, "cancelled"),
    ];
    for (op, kind, undo, to) in starts {
        let fix = marked(stage, &op);
        let undo = undo(stage.world());
        let own = last_proxy(stage.world());
        assert_eq!(fix, Some(name_of(&undo)), "{op:?}");
        pass(stage, &person(user), &undo);
        let obj = last(stage.world(), kind);
        assert_eq!(state_name(stage.world(), obj), to);
        assert_eq!(
            remedy(stage.world(), &Reader::Human, &own),
            Ok(None),
            "{op:?}"
        );
        let started = own;
        let reopen = match kind {
            Kind::Goal => Op::GoalReopen(turn_goal(obj)),
            Kind::Question => Op::QuestionReopen(turn_question(obj)),
            _ => Op::TaskReopen(TaskReopen {
                task: TaskId(obj.id),
                expect: None,
                reason: "架空の理由".into(),
                detach: false,
            }),
        };
        // 本人が戻したなら、起票ではなく、戻した判断で続いている
        pass(stage, &person(user), &reopen);
        let got = remedy(stage.world(), &Reader::Human, &started);
        assert_eq!(got, Ok(None), "{op:?}");
        pass(stage, &person(user), &undo);
        leads_to(stage, obj, &reopen, undo, to);
    }
    for (op, expected) in [
        (plain_project(), "project edit"),
        (add_actor(ActorKind::Person, false), "actor edit"),
        (plain_doc(), "doc revise"),
    ] {
        assert_eq!(marked(stage, &op), Some(expected));
    }

    // 問い
    let question = made(stage, &ask(user, None), Kind::Question);
    let answer = Op::QuestionAnswer(QuestionAnswer {
        question: QuestionId(question.id),
        expect: None,
        kind: AnswerKind::Answer,
        text: "架空の答え".into(),
        evidence: vec![],
    });
    leads_to(stage, question, &answer, answer.clone(), "open");
    let reopen = || Op::QuestionReopen(turn_question(question));
    let defer = Op::QuestionDefer(QuestionDefer {
        question: QuestionId(question.id),
        expect: None,
        condition: "架空の条件".into(),
        reason: None,
    });
    let withdraw = Op::QuestionWithdraw(turn_question(question));
    for op in [defer, withdraw] {
        leads_to(stage, question, &op, reopen(), "open");
    }

    // 評価。達成した後は、先に再開する
    let goal = made(stage, &plain_goal(user), Kind::Goal);
    let id = GoalId(goal.id);
    let start = GoalStep {
        goal: id,
        expect: None,
    };
    pass(stage, &by(user), &Op::GoalStart(start));
    let Object::Goal(own) = &stage.world().objects[&goal] else {
        panic!()
    };
    let assess = Op::GoalAssess(GoalAssess {
        goal: id,
        expect: None,
        criterion: stage.world().goal_now(own).criteria[0].0,
        result: Assessed::Met,
        evidence: vec![Ref::parse("git:9f1c2d3@1111aaaa:docs/list.md").unwrap()],
        note: None,
    });
    leads_to(stage, goal, &assess, assess.clone(), "active");
    pass(stage, &proxy(agent, user), &assess);
    let own = last_proxy(stage.world());
    let achieve = GoalAchieve {
        goal: id,
        expect: Some(rev(stage.world(), goal)),
        note: None,
    };
    pass(stage, &by(user), &Op::GoalAchieve(achieve));
    assert_eq!(
        remedy(stage.world(), &Reader::Human, &own),
        Ok(Some("goal reopen"))
    );
    pass(stage, &person(user), &Op::GoalReopen(turn_goal(goal)));
    assert_eq!(
        remedy(stage.world(), &Reader::Human, &own),
        Ok(Some("goal assess"))
    );

    // 差し戻しと、受入の訂正は、もう一度報告する
    let task = ready_task(stage, user, agent);
    let obj = Obj::from(task);
    pass(stage, &by(agent), &report(task, vec![]));
    let sent = Op::TaskReturn(TaskReturn {
        task,
        expect: Some(rev(stage.world(), obj)),
        reason: "架空の理由".into(),
    });
    assert_eq!(marked(stage, &sent), Some("run report"));
    let own = last_proxy(stage.world());
    pass(stage, &by(agent), &report(task, vec![]));
    assert_eq!(state_name(stage.world(), obj), "in_review");
    assert_eq!(remedy(stage.world(), &Reader::Human, &own), Ok(None));
    let Object::Task(own) = &stage.world().objects[&obj] else {
        panic!()
    };
    let accept = TaskAccept {
        task,
        expect: Some(own.now.held.rev),
        report: own.now.in_review.unwrap(),
        meets_current: false,
        note: None,
    };
    pass(stage, &by(user), &Op::TaskAccept(accept));
    let correct = Op::TaskCorrect(TaskCorrect {
        task,
        expect: None,
        reason: "架空の理由".into(),
    });
    assert_eq!(marked(stage, &correct), Some("run report"));
    pass(stage, &by(agent), &report(task, vec![]));
    assert_eq!(state_name(stage.world(), obj), "in_review");
}

/// 外した後に、本人がもう戻してある結び付きと権利には、足す操作を案内しない。
pub fn remedies_stop_when_restored(stage: &mut dyn Stage) {
    let [user, agent] = [0, 2].map(|at| stage.world().actors[at]);
    let [task, on] = [0, 1].map(|_| plain_task(stage, user));
    let link = |to: &str, role| LinkStep {
        from: task.into(),
        expect: None,
        to: Ref::parse(to).unwrap(),
        role,
    };
    let path = "git:9f1c2d3@1111aaaa:docs/list.md";
    let depend = |kind, remove| {
        Op::TaskDepend(TaskDepend {
            task,
            expect: None,
            on,
            kind,
            remove,
            reason: None,
        })
    };
    let wait = |step| {
        Op::TaskWait(TaskWait {
            task,
            expect: None,
            step,
        })
    };
    let question = QuestionId(made(stage, &ask(user, None), Kind::Question).id);
    let waiting = |on, text: Option<&str>| {
        wait(WaitStep::Add {
            kind: match on {
                Some(_) => WaitKind::Question,
                None => WaitKind::External,
            },
            on,
            text: text.map(Into::into),
            blocks: true,
        })
    };
    let clear = |world: &World| {
        let mut live = world.waits.values().filter(|own| own.1);
        wait(WaitStep::Clear(live.next().unwrap().0.id))
    };
    let giving = |right| {
        Op::GrantGive(GrantGive {
            on: Node::Task(task),
            expect: None,
            power: Power::Right(right),
            to: agent,
            may_delegate: false,
            on_behalf_of: None,
        })
    };
    let give = giving(Right::Plan);
    let revoke = |world: &World| {
        let mut live = world.live().filter(|own| match own {
            Handed::Grant(own) => own.right == Right::Plan,
            Handed::Permit(_) => false,
        });
        Op::GrantRevoke(GrantRevoke {
            grant: live.next().unwrap().id(),
            expect: None,
            reason: None,
        })
    };
    let related = LinkRole::Related;
    let unlink = Op::LinkRemove(link(path, related));
    type Undo<'a> = &'a dyn Fn(&World) -> Op;
    let same: [(Op, Undo, Op, &str); 7] = [
        // 同じ相手の、違う結び方と、違う所は、戻したことにならない
        (
            Op::LinkAdd(link(path, related)),
            &|_| unlink.clone(),
            Op::LinkAdd(link(path, LinkRole::ReflectedIn)),
            "link add",
        ),
        (
            Op::LinkAdd(link("git:9f1c2d3@1111aaaa:docs/a.md#line=1", related)),
            &|_| Op::LinkRemove(link("git:9f1c2d3@1111aaaa:docs/a.md#line=1", related)),
            Op::LinkAdd(link("git:9f1c2d3@1111aaaa:docs/a.md#line=2", related)),
            "link add",
        ),
        (
            depend(DependKind::Done, false),
            &|_| depend(DependKind::Done, true),
            depend(DependKind::Integrated, false),
            "",
        ),
        (
            waiting(Some(question), None),
            &clear,
            waiting(None, Some("別")),
            "task wait",
        ),
        (
            waiting(None, Some("都合")),
            &clear,
            waiting(None, Some("別")),
            "task wait",
        ),
        (give, &revoke, giving(Right::Accept), "grant give"),
        (
            Op::LinkAdd(link("memo:架空の控え", related)),
            &|_| Op::LinkRemove(link("memo:架空の控え", related)),
            Op::LinkAdd(link("memo:別の控え", related)),
            "link add",
        ),
    ];
    for (add, remove, other, fix) in same {
        pass(stage, &person(user), &add);
        let op = remove(stage.world());
        assert_eq!(marked(stage, &op), Some(name_of(&add)), "{op:?}");
        let own = last_proxy(stage.world());
        // ほかのものを足しただけなら、まだ案内する
        if !fix.is_empty() {
            pass(stage, &person(user), &other);
            assert_eq!(
                remedy(stage.world(), &Reader::Human, &own),
                Ok(Some(fix)),
                "{op:?}"
            );
        }
        pass(stage, &person(user), &add);
        assert_eq!(
            remedy(stage.world(), &Reader::Human, &own),
            Ok(None),
            "{op:?}"
        );
        // もう一度外せば、また案内する
        let again = stage.world().waits.values().filter(|own| own.1).count();
        if again > 1 {
            // 待つ理由は、足した順に外す
            let op = clear(stage.world());
            pass(stage, &person(user), &op);
        }
        let op = remove(stage.world());
        pass(stage, &person(user), &op);
        assert_eq!(
            remedy(stage.world(), &Reader::Human, &own),
            Ok(Some(name_of(&add))),
            "{op:?}"
        );
    }
}

/// 代理で行った `op` を認めず、案内を確かめる。関わりのない `other` の後は、まだ案内し、後の判断 `next` で
/// 置き換わったら、案内しない。
fn is_replaced(stage: &mut dyn Stage, fix: &str, op: &Op, other: Option<Op>, next: Vec<Op>) {
    let user = stage.world().actors[0];
    assert_eq!(marked(stage, op), Some(fix), "{op:?}");
    let own = last_proxy(stage.world());
    if let Some(other) = other {
        pass(stage, &person(user), &other);
        let got = remedy(stage.world(), &Reader::Human, &own);
        assert_eq!(got, Ok(Some(fix)), "{op:?} {other:?}");
    }
    for op in &next {
        pass(stage, &person(user), op);
    }
    let got = remedy(stage.world(), &Reader::Human, &own);
    assert_eq!(got, Ok(None), "{op:?} {next:?}");
}

/// 後の判断で置き換わった判断には、直す操作を案内しない。ほかの項目を変えただけなら、まだ案内する。
pub fn remedies_stop_when_replaced(stage: &mut dyn Stage) {
    let [user, other, agent] = [0, 1, 2].map(|at| stage.world().actors[at]);
    let project = stage.world().projects[0];
    let task = plain_task(stage, user);
    let obj = Obj::from(task);
    let edit = |edit: TaskEdit| Op::TaskEdit(edit);
    let title = |title: &str| {
        edit(TaskEdit {
            title: Some(title.into()),
            ..edit_task(task)
        })
    };
    let define = |fields: TaskFields| {
        edit(TaskEdit {
            fields,
            ..edit_task(task)
        })
    };
    let purpose = |text: &str| {
        define(TaskFields {
            purpose: Some(text.into()),
            ..TaskFields::default()
        })
    };
    let scope = |text: &str| {
        define(TaskFields {
            scope: Some(text.into()),
            ..TaskFields::default()
        })
    };
    let conditions = |all: &[&str]| {
        define(TaskFields {
            conditions: Some(all.iter().map(|own| (*own).into()).collect()),
            ..TaskFields::default()
        })
    };
    let assign = |to| {
        edit(TaskEdit {
            assignee: Some(to),
            ..edit_task(task)
        })
    };
    let projects = |all: Vec<ProjectId>| {
        edit(TaskEdit {
            projects: Some(all),
            ..edit_task(task)
        })
    };
    let fix = "task edit";
    // 下書きの間は項目ごとに、依頼した後は版ごとに残る。どちらでも、同じ項目を直したかで決まる
    for at in ["一", "二"] {
        let named = |own: &str| format!("{own}{at}");
        let [first, second, third] = ["別", "その次", "広さ"].map(named);
        is_replaced(
            stage,
            fix,
            &purpose(&first),
            Some(scope(&third)),
            vec![purpose(&second)],
        );
        let more = conditions(&["架空の条件", &first]);
        let less = conditions(&["架空の条件"]);
        is_replaced(stage, fix, &more, Some(purpose(&third)), vec![less]);
        is_replaced(
            stage,
            fix,
            &title(&first),
            Some(purpose(&first)),
            vec![title(&second)],
        );
        let some = assign(Some(agent));
        is_replaced(
            stage,
            fix,
            &some,
            Some(title(&third)),
            vec![assign(Some(other))],
        );
        pass(stage, &person(user), &assign(None));
        let some = projects(vec![project]);
        is_replaced(
            stage,
            fix,
            &some,
            Some(title(&first)),
            vec![projects(vec![])],
        );
        if at == "一" {
            let step = TaskStep { task, expect: None };
            // 下書きで決めた目的を、依頼した後に直しても、置き換わる
            let ready = Op::TaskReady(step);
            is_replaced(
                stage,
                fix,
                &purpose("下書きの"),
                Some(ready),
                vec![purpose("後の")],
            );
        }
    }

    // 公開範囲。同じ値に戻しても、後の判断がそうしたもの
    let shut = |names: &[&str]| close(&[obj], names, None);
    let next = vec![shut(&[]), shut(&["codex"])];
    is_replaced(
        stage,
        "visibility",
        &shut(&["codex"]),
        Some(shut(&["codex", "d"])),
        next,
    );
    pass(stage, &person(user), &shut(&[]));

    // 登録と再開。中止して、もう一度始めたなら、後の判断で続いている
    let reopen = Op::TaskReopen(TaskReopen {
        task,
        expect: None,
        reason: "架空の理由".into(),
        detach: false,
    });
    pass(stage, &person(user), &cancel_task(obj));
    let next = vec![cancel_task(obj), reopen.clone()];
    is_replaced(stage, "task cancel", &reopen, Some(title("再開の後")), next);

    // 文書
    let doc = made(stage, &plain_doc(), Kind::Doc);
    let turned = |world: &World, state| {
        let Op::DocRevise(own) = revise(world, doc, "") else {
            panic!()
        };
        Op::DocRevise(DocRevise {
            body: None,
            state: Some(state),
            ..own
        })
    };
    let op = turned(stage.world(), DocState::Rejected);
    assert_eq!(marked(stage, &op), Some("doc revise"));
    let state = last_proxy(stage.world());
    let op = revise(stage.world(), doc, "別の本文");
    assert_eq!(marked(stage, &op), Some("doc revise"));
    let body = last_proxy(stage.world());
    let see = |stage: &dyn Stage| {
        [&state, &body].map(|own| remedy(stage.world(), &Reader::Human, own).unwrap())
    };
    let op = turned(stage.world(), DocState::Current);
    pass(stage, &person(user), &op);
    assert_eq!(see(stage), [None, Some("doc revise")]);
    let op = revise(stage.world(), doc, "さらに別の本文");
    pass(stage, &person(user), &op);
    assert_eq!(see(stage), [None, None]);

    // 問い。答えは、同じ人が答え直すか、問いが次の版になれば、置き換わる
    let question = made(stage, &ask(user, None), Kind::Question);
    let id = QuestionId(question.id);
    let answer = |text: &str| {
        Op::QuestionAnswer(QuestionAnswer {
            question: id,
            expect: None,
            kind: AnswerKind::Answer,
            text: text.into(),
            evidence: vec![],
        })
    };
    let ask_again = |text: &str| {
        Op::QuestionEdit(QuestionEdit {
            question: id,
            expect: None,
            title: None,
            summary: None,
            text: Some(text.into()),
            options: None,
            recommended: None,
            recommended_reason: None,
            targets: None,
            links: None,
            person_only: None,
            derived_from: vec![],
        })
    };
    let fix = "question answer";
    assert_eq!(marked(stage, &answer("一つ目")), Some(fix));
    let own = last_proxy(stage.world());
    pass(stage, &by(agent), &answer("ほかの人の答え"));
    assert_eq!(remedy(stage.world(), &Reader::Human, &own), Ok(Some(fix)));
    pass(stage, &person(user), &answer("自分の答え"));
    assert_eq!(remedy(stage.world(), &Reader::Human, &own), Ok(None));
    is_replaced(
        stage,
        fix,
        &answer("二つ目"),
        None,
        vec![ask_again("次の文")],
    );
    let fix = "question edit";
    is_replaced(
        stage,
        fix,
        &ask_again("その次の文"),
        None,
        vec![ask_again("最後の文")],
    );
    let defer = Op::QuestionDefer(QuestionDefer {
        question: id,
        expect: None,
        condition: "架空の条件".into(),
        reason: None,
    });
    let reopen = || Op::QuestionReopen(turn_question(question));
    let withdraw = Op::QuestionWithdraw(turn_question(question));
    let fix = "question reopen";
    is_replaced(stage, fix, &defer, None, vec![reopen(), defer.clone()]);
    pass(stage, &person(user), &reopen());
    is_replaced(
        stage,
        fix,
        &withdraw,
        None,
        vec![reopen(), withdraw.clone()],
    );
    // 取り下げから戻した後に、もう一度取り下げたなら、戻したことは残っていない
    is_replaced(
        stage,
        "question withdraw",
        &reopen(),
        None,
        vec![withdraw.clone()],
    );

    // 評価。本人が評価し直して達成した後に、再開を勧めない
    let goal = made(stage, &plain_goal(user), Kind::Goal);
    let id = GoalId(goal.id);
    let start = GoalStep {
        goal: id,
        expect: None,
    };
    pass(stage, &by(user), &Op::GoalStart(start));
    let Object::Goal(own) = &stage.world().objects[&goal] else {
        panic!()
    };
    let criterion = stage.world().goal_now(own).criteria[0].0;
    let assess = |result| {
        let evidence = match result {
            Assessed::Met => vec![Ref::parse("git:9f1c2d3@1111aaaa:docs/list.md").unwrap()],
            _ => vec![],
        };
        Op::GoalAssess(GoalAssess {
            goal: id,
            expect: None,
            criterion,
            result,
            evidence,
            note: None,
        })
    };
    let next = vec![assess(Assessed::Met)];
    is_replaced(stage, "goal assess", &assess(Assessed::Unmet), None, next);
    let own = last_proxy(stage.world());
    let achieve = |stage: &dyn Stage| {
        Op::GoalAchieve(GoalAchieve {
            goal: id,
            expect: Some(rev(stage.world(), goal)),
            note: None,
        })
    };
    let op = achieve(stage);
    pass(stage, &person(user), &op);
    assert_eq!(remedy(stage.world(), &Reader::Human, &own), Ok(None));
    // 再開を認めなくても、もう一度達成していれば、直すことはない
    let reopen = Op::GoalReopen(turn_goal(goal));
    assert_eq!(marked(stage, &reopen), Some("goal abandon"));
    let own = last_proxy(stage.world());
    pass(stage, &person(user), &assess(Assessed::Met));
    let op = achieve(stage);
    pass(stage, &person(user), &op);
    assert_eq!(remedy(stage.world(), &Reader::Human, &own), Ok(None));

    // 差し戻し。報告し直したものを、本人がまた差し戻したなら、後の判断による
    let task = ready_task(stage, user, agent);
    let obj = Obj::from(task);
    pass(stage, &by(agent), &report(task, vec![]));
    let sent = |stage: &dyn Stage| {
        Op::TaskReturn(TaskReturn {
            task,
            expect: Some(rev(stage.world(), obj)),
            reason: "架空の理由".into(),
        })
    };
    let op = sent(stage);
    assert_eq!(marked(stage, &op), Some("run report"));
    let own = last_proxy(stage.world());
    pass(stage, &by(agent), &report(task, vec![]));
    let op = sent(stage);
    pass(stage, &person(user), &op);
    assert_eq!(remedy(stage.world(), &Reader::Human, &own), Ok(None));
}

/// 送れない相手の結び付きは、今あるかを見ずに案内する。戻してあるかが、答えに表れない。
pub fn remedies_tell_nothing_unseen(stage: &mut dyn Stage) {
    let user = stage.world().actors[0];
    let task = plain_task(stage, user);
    let on = plain_task(stage, user);
    let doc = made(stage, &plain_doc(), Kind::Doc);
    let question = made(stage, &ask(user, None), Kind::Question);
    let depend = |remove| {
        Op::TaskDepend(TaskDepend {
            task,
            expect: None,
            on,
            kind: DependKind::Done,
            remove,
            reason: None,
        })
    };
    let link = LinkStep {
        from: task.into(),
        expect: None,
        to: Ref::Wmh(doc, None, None),
        role: LinkRole::Related,
    };
    let wait = |step| {
        Op::TaskWait(TaskWait {
            task,
            expect: None,
            step,
        })
    };
    let waiting = wait(WaitStep::Add {
        kind: WaitKind::Question,
        on: Some(QuestionId(question.id)),
        text: Some("架空の控え".into()),
        blocks: true,
    });
    let clear = |world: &World| {
        let mut live = world.waits.values().filter(|own| own.1);
        wait(WaitStep::Clear(live.next().unwrap().0.id))
    };
    let codex = Reader::Ai(provider("codex"));
    type Undo<'a> = &'a dyn Fn(&World) -> Op;
    let all: [(Obj, Op, Undo); 3] = [
        (on.into(), depend(false), &|_| depend(true)),
        (doc, Op::LinkAdd(link.clone()), &|_| {
            Op::LinkRemove(link.clone())
        }),
        (question, waiting, &clear),
    ];
    for (partner, add, remove) in all {
        let name = Some(name_of(&add));
        pass(stage, &person(user), &add);
        let op = remove(stage.world());
        marked(stage, &op);
        let own = last_proxy(stage.world());
        pass(stage, &person(user), &close_alone(partner, &["codex"]));
        assert_eq!(remedy(stage.world(), &codex, &own), Ok(name));
        pass(stage, &person(user), &add);
        assert_eq!(remedy(stage.world(), &codex, &own), Ok(name));
        assert_eq!(remedy(stage.world(), &Reader::Human, &own), Ok(None));
    }

    // 資料と、結んだ目標。後で外してあるかも、送れなければ見ない
    let shut = made(stage, &plain_doc(), Kind::Doc);
    let goal = made(stage, &plain_goal(user), Kind::Goal);
    let add = TaskAdd {
        title: "架空の作業".into(),
        fields: TaskFields {
            purpose: Some("架空の目的".into()),
            conditions: Some(vec!["架空の条件".into()]),
            ..TaskFields::default()
        },
        requester: Some(user),
        ready: true,
        ..TaskAdd::default()
    };
    pass(stage, &by(user), &Op::TaskAdd(add));
    let task = TaskId(last(stage.world(), Kind::Task).id);
    let inputs = |all: Vec<Ref>| TaskEdit {
        fields: TaskFields {
            inputs: Some(all),
            ..TaskFields::default()
        },
        ..edit_task(task)
    };
    let goals = |all: Vec<GoalId>| TaskEdit {
        goals: Some(all),
        ..edit_task(task)
    };
    let used = Ref::Wmh(shut, Ver::new(1), None);
    for (partner, op, undo) in [
        (shut, inputs(vec![used]), inputs(vec![])),
        (goal, goals(vec![GoalId(goal.id)]), goals(vec![])),
    ] {
        assert_eq!(marked(stage, &Op::TaskEdit(op)), Some("task edit"));
        let own = last_proxy(stage.world());
        pass(stage, &person(user), &close_alone(partner, &["codex"]));
        pass(stage, &person(user), &Op::TaskEdit(undo));
        assert_eq!(remedy(stage.world(), &codex, &own), Ok(Some("task edit")));
        assert_eq!(remedy(stage.world(), &Reader::Human, &own), Ok(None));
    }
}
