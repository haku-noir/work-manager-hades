#![allow(clippy::disallowed_methods, reason = "重ねた状態の答えを直接見る")]

use std::{convert::Infallible, vec};

use super::*;
use crate::{
    Ending, External, Op, Reported, RunReport,
    change::*,
    tests::{
        runs::told,
        world::{World, by},
    },
};

fn id(number: u128) -> Ulid {
    Ulid::from_bits(number)
}

fn act() -> Act {
    let by = ActorId(id(1));
    Act {
        by,
        decided_by: by,
        channel: Channel::Cli,
        source: None,
        at: Time(1),
        op: OpId(id(100)),
    }
}

fn actor_now(admin: bool, rev: u64) -> ActorNow {
    ActorNow {
        name: TextId(id(50)),
        admin,
        state: Life::Active,
        rev: Rev(rev),
    }
}

fn actor(number: u128, admin: bool) -> Object {
    Object::Actor(Actor {
        id: ActorId(id(number)),
        kind: ActorKind::Person,
        made: act(),
        now: actor_now(admin, 1),
    })
}

fn put(number: u128, admin: bool) -> Change {
    Change::Put(Row::Actor(ActorId(id(number)), actor_now(admin, 2)))
}

fn text(number: u128, body: &str) -> Change {
    Change::Text(NewText {
        id: TextId(id(number)),
        of: ActorId(id(1)).into(),
        field: Field::Title,
        body: body.into(),
        audience: None,
    })
}

fn object(view: &impl View<Error = Infallible>, number: u128) -> Option<Object> {
    view.object(ActorId(id(number)).into()).unwrap()
}

/// 後の段が、前の段の変更を読める。元の状態は変わらない。
#[test]
fn later_steps_see_earlier_changes() {
    let empty = World::empty();
    let mut base = Overlay::new(&empty);
    let made = [
        text(50, "古い名前"),
        Change::Make(actor(1, true)),
        Change::Make(actor(2, true)),
    ];
    made.iter()
        .for_each(|change| base.push(change.clone()).unwrap());

    let mut over = Overlay::new(&base);
    let changes = vec![
        put(1, false),
        Change::Make(actor(3, true)),
        text(51, "新しい名前"),
    ];
    changes
        .iter()
        .for_each(|change| over.push(change.clone()).unwrap());

    let Some(Object::Actor(first)) = object(&over, 1) else {
        panic!()
    };
    assert_eq!(
        (first.now.admin, first.now.rev, first.made),
        (false, Rev(2), act())
    );
    assert_eq!(over.admins().unwrap(), [2, 3].map(|n| ActorId(id(n))));
    assert!(over.same_text(TextId(id(50)), "古い名前").unwrap());
    assert!(over.same_text(TextId(id(51)), "新しい名前").unwrap());
    assert!(!over.same_text(TextId(id(51)), "古い名前").unwrap());
    assert_eq!(object(&over, 2), Some(actor(2, true)));
    assert_eq!(object(&over, 4), None);

    assert_eq!(object(&base, 1), Some(actor(1, true)));
    assert_eq!(object(&base, 3), None);
    assert_eq!(base.admins().unwrap(), [1, 2].map(|n| ActorId(id(n))));
    assert_eq!(over.into_changes(), changes);
}

/// WMH-13：作ったときに決まる分は、置き換えられない。違う対象の行も受けない。
#[test]
fn putting_a_row_changes_only_the_present() {
    let mut object = actor(1, true);
    assert!(object.set(Row::Actor(ActorId(id(1)), actor_now(false, 2))));
    let Object::Actor(own) = &object else {
        panic!()
    };
    let whole = Actor {
        now: actor_now(false, 2),
        ..match actor(1, true) {
            Object::Actor(first) => first,
            _ => panic!(),
        }
    };
    assert_eq!(*own, whole);

    let before = object.clone();
    assert!(!object.set(Row::Actor(ActorId(id(2)), actor_now(true, 3))));
    let run = RunNow {
        state: RunState::Failed,
        ended_at: None,
        rev: Rev(3),
    };
    assert!(!object.set(Row::Run(RunId(id(1)), run)));
    assert_eq!(object, before);
}

/// 当てられない変更は、重ねずに断る。
#[test]
fn impossible_changes_are_refused() {
    let empty = World::empty();
    let mut base = Overlay::new(&empty);
    base.push(Change::Make(actor(1, true))).unwrap();
    base.push(text(50, "名前")).unwrap();
    let mut over = Overlay::new(&base);
    for change in [Change::Make(actor(1, true)), put(2, true)] {
        assert!(matches!(over.push(change), Err(Stop::Broken(_))));
    }
    over.push(text(51, "名前")).unwrap();
    assert!(matches!(over.push(text(51, "")), Err(Stop::Broken(_))));
    assert_eq!(over.into_changes(), [text(51, "名前")]);
}

/// 重ねた文章の値は、書いたとおりに返る。指定がなければ対象の値に従い、行がなければ壊れている。
#[test]
fn a_new_text_answers_with_its_own_value() {
    let empty = World::empty();
    let mut over = Overlay::new(&empty);
    let closed = Audience {
        ai: crate::tests::world::deny("codex"),
        external: External::None,
    };
    for (number, audience) in [(20, None), (21, Some(closed.clone()))] {
        let (id, of) = (TextId(id(number)), ProjectId(id(1)).into());
        let (field, body) = (Field::Title, "題".into());
        let text = NewText {
            id,
            of,
            field,
            body,
            audience,
        };
        over.push(Change::Text(text)).unwrap();
    }
    let answers = [20, 21, 22].map(|number| over.text_audience(TextId(id(number))).unwrap());
    let expected = [
        TextAudience::Follows,
        TextAudience::Own(closed),
        TextAudience::Missing,
    ];
    assert_eq!(answers, expected);
}

/// 内容の元にした対象は、元の状態の分と、重ねた分の両方を返す。
#[test]
fn derived_objects_come_from_both_layers() {
    let [a, b, c] = [1, 2, 3].map(|number| Obj::from(ProjectId(id(number))));
    let refer = |number, from, role, to| {
        let (id, to) = (RefId(id(number)), Ref::Wmh(to, None, None));
        Change::Add(Fixed::Ref { id, from, role, to })
    };
    let empty = World::empty();
    let mut base = Overlay::new(&empty);
    base.push(refer(10, b, Role::DerivedFrom, a)).unwrap();
    base.push(refer(11, a, Role::Source, b)).unwrap();
    let mut over = Overlay::new(&base);
    over.push(refer(12, c, Role::MadeFrom, a)).unwrap();
    assert_eq!(over.derived(a).unwrap(), [b, c]);
    assert_eq!(over.derived(b).unwrap(), []);
    assert_eq!(base.derived(a).unwrap(), [b]);
}

/// 報告はTaskを、訂正と、一緒に登録した成果物は報告を、内容の元にする。前からある版は、挙げても含まない。
#[test]
fn reports_and_their_artifacts_are_derived() {
    let mut whole = World::with_records();
    // 同じ実行が作っても、報告に挙げていない版は、一緒に登録したものではない
    let run = whole
        .records
        .iter()
        .find(|obj| obj.kind == Kind::Run)
        .unwrap();
    let (run, owner) = (RunId(run.id), whole.actors[0]);
    whole.put_artifact(owner, &[], Some(run));
    let old = whole.records.iter().find(|obj| obj.kind == Kind::Report);
    let old = ReportId(old.unwrap().id);
    let Object::Run(ran) = whole.objects[&run.into()].clone() else {
        panic!()
    };
    let correction = RunReport {
        corrects: Some(old),
        ..told(Reported::Run(run), Ending::Succeeded)
    };
    whole.run(&by(ran.executor), &Op::RunReport(correction));
    let empty = World::empty();
    let mut over = Overlay::new(&empty);
    for change in whole.changes.clone() {
        // 権利の行は、ここでは要らない
        if !matches!(change, Change::Add(Fixed::Grant(_)) | Change::End(_)) {
            over.push(change).unwrap();
        }
    }
    let (mut reports, mut artifacts) = (0, 0);
    for obj in whole.objects.keys() {
        let sorted = |mut all: Vec<Obj>| {
            all.sort();
            all
        };
        let expected = sorted(whole.derived(*obj).unwrap());
        assert_eq!(sorted(over.derived(*obj).unwrap()), expected, "{obj}");
        reports += expected
            .iter()
            .filter(|user| user.kind == Kind::Report)
            .count();
        let of_report = obj.kind == Kind::Report;
        artifacts += expected
            .iter()
            .filter(|user| of_report && user.kind == Kind::Artifact)
            .count();
    }
    assert_eq!((reports, artifacts), (3, 1));
}

/// 読み出しの失敗は、そのまま返る。
#[test]
fn a_failed_read_is_passed_on() {
    struct Broken;
    impl View for Broken {
        type Error = &'static str;
        fn object(&self, _: Obj) -> Result<Option<Object>, Self::Error> {
            Err("object")
        }
        fn is_empty(&self) -> Result<bool, Self::Error> {
            Err("empty")
        }
        fn text_audience(&self, _: TextId) -> Result<TextAudience, Self::Error> {
            Err("audience")
        }
        fn admins(&self) -> Result<Vec<ActorId>, Self::Error> {
            Err("admins")
        }
        fn same_text(&self, _: TextId, _: &str) -> Result<bool, Self::Error> {
            Err("text")
        }
        fn derived(&self, _: Obj) -> Result<Vec<Obj>, Self::Error> {
            Err("derived")
        }
        fn sources(&self, _: Obj) -> Result<Vec<Source>, Self::Error> {
            Err("sources")
        }
        fn linked(&self, _: Obj) -> Result<Vec<Obj>, Self::Error> {
            Err("linked")
        }
        fn projects(&self, _: Obj) -> Result<Vec<ProjectId>, Self::Error> {
            Err("projects")
        }
        fn tasks_of(&self, _: ArtifactId) -> Result<Vec<TaskId>, Self::Error> {
            Err("tasks_of")
        }
        fn task_def(&self, _: TaskId, _: Ver) -> Result<Option<TaskDef>, Self::Error> {
            Err("task_def")
        }
        fn goal_def(&self, _: GoalId, _: Ver) -> Result<Option<GoalDef>, Self::Error> {
            Err("goal_def")
        }
        fn question_def(&self, _: QuestionId, _: Ver) -> Result<Option<QuestionDef>, Self::Error> {
            Err("question_def")
        }
        fn asked_on(&self, _: QuestionId) -> Result<Vec<Node>, Self::Error> {
            Err("asked_on")
        }
        fn artifact_version(
            &self,
            _: ArtifactId,
            _: Ver,
        ) -> Result<Option<ArtifactVersion>, Self::Error> {
            Err("artifact_version")
        }
        fn is_accepted(&self, _: ArtifactId, _: Ver) -> Result<bool, Self::Error> {
            Err("is_accepted")
        }
        fn doc_body(&self, _: DocId, _: Ver) -> Result<Option<TextId>, Self::Error> {
            Err("doc_body")
        }
        fn citing(&self, _: DocId) -> Result<Vec<(Obj, Option<Ver>)>, Self::Error> {
            Err("citing")
        }
        fn related(&self, _: Obj, _: Role) -> Result<Vec<RefId>, Self::Error> {
            Err("related")
        }
        fn beside(&self, _: Obj) -> Result<Vec<TextId>, Self::Error> {
            Err("beside")
        }
        fn written(&self, _: TextId) -> Result<Option<(Obj, Field)>, Self::Error> {
            Err("written")
        }
        fn needed(&self, _: TextId, _: Needs) -> Result<Vec<Obj>, Self::Error> {
            Err("needed")
        }
        fn removed(&self, _: RefId) -> Result<Option<(Role, Ref<TextId>)>, Self::Error> {
            Err("removed")
        }
        fn conclusion(&self, _: QuestionId, _: Ver) -> Result<Option<Conclusion>, Self::Error> {
            Err("conclusion")
        }
        fn group(&self, _: GroupId) -> Result<Option<(TextId, Vec<QuestionId>)>, Self::Error> {
            Err("group")
        }
        fn criterion(
            &self,
            _: CriterionId,
            _: u32,
        ) -> Result<Option<(TextId, Vec<GoalId>)>, Self::Error> {
            Err("criterion")
        }
        fn assessment(&self, _: CriterionId, _: u32) -> Result<Option<Assessment>, Self::Error> {
            Err("assessment")
        }
        fn achievement(&self, _: GoalId) -> Result<Option<AchievementId>, Self::Error> {
            Err("achievement")
        }
        fn is_lost(&self, _: Obj, _: Option<Ver>) -> Result<bool, Self::Error> {
            Err("is_lost")
        }
        fn is_erased(&self, _: TextId) -> Result<bool, Self::Error> {
            Err("is_erased")
        }
        fn has_version(&self, _: Obj, _: Ver) -> Result<bool, Self::Error> {
            Err("has_version")
        }
        fn reference(&self, _: RefId) -> Result<Option<Ref<TextId>>, Self::Error> {
            Err("reference")
        }
        fn dependencies(&self, _: TaskId) -> Result<Vec<(TaskId, Option<TextId>)>, Self::Error> {
            Err("dependencies")
        }
        fn waits(&self, _: TaskId) -> Result<Vec<Wait>, Self::Error> {
            Err("waits")
        }
        fn accepted(&self, _: TaskId) -> Result<Option<Acceptance>, Self::Error> {
            Err("accepted")
        }
        fn integrated_into(&self, _: ArtifactId, _: Ver) -> Result<Vec<TextId>, Self::Error> {
            Err("integrated_into")
        }
        fn same_words(&self, _: TextId, _: TextId) -> Result<bool, Self::Error> {
            Err("same_words")
        }
        fn used_corrected(&self, _: TaskId, _: TaskId) -> Result<bool, Self::Error> {
            Err("used_corrected")
        }
        fn users(&self, _: AcceptanceId) -> Result<Vec<(Obj, Option<Ver>)>, Self::Error> {
            Err("users")
        }
        fn running(&self, _: TaskId) -> Result<Option<RunId>, Self::Error> {
            Err("running")
        }
        fn turns(&self, _: Obj) -> Result<Vec<Turned>, Self::Error> {
            Err("turns")
        }
        fn told(&self, _: Obj, _: OpId) -> Result<Vec<Event>, Self::Error> {
            Err("told")
        }
        fn since(&self, _: Obj, _: OpId) -> Result<Vec<Event>, Self::Error> {
            Err("since")
        }
        fn answers(&self, _: QuestionId) -> Result<Vec<Answer>, Self::Error> {
            Err("answers")
        }
        fn proxy(&self, _: ProxyId) -> Result<Option<(Proxy, Option<Reviewed>)>, Self::Error> {
            Err("proxy")
        }
        fn unreviewed(&self, _: ActorId) -> Result<Vec<Proxy>, Self::Error> {
            Err("unreviewed")
        }
        fn grants(&self, _: Node) -> Result<Vec<Grant>, Self::Error> {
            Err("grants")
        }
        fn permits(&self, _: TaskId) -> Result<Vec<Permit>, Self::Error> {
            Err("permits")
        }
        fn handed(&self, _: Ulid) -> Result<Option<(Handed, bool)>, Self::Error> {
            Err("handed")
        }
        fn entrusted(&self, _: ActorId) -> Result<Vec<ActorId>, Self::Error> {
            Err("entrusted")
        }
        fn above(&self, _: Node) -> Result<Vec<Node>, Self::Error> {
            Err("above")
        }
        fn below(&self, _: Node) -> Result<Vec<Node>, Self::Error> {
            Err("below")
        }
    }
    let mut over = Overlay::new(&Broken);
    assert_eq!(over.push(put(1, true)), Err(Stop::Read("object")));
    assert_eq!(
        over.push(Change::Make(actor(1, true))),
        Err(Stop::Read("object"))
    );
    assert_eq!(over.admins(), Err("admins"));
    assert_eq!(over.is_empty(), Err("empty"));
    assert_eq!(over.text_audience(TextId(id(1))), Err("audience"));
    assert_eq!(over.same_text(TextId(id(1)), ""), Err("text"));
    assert_eq!(over.derived(ActorId(id(1)).into()), Err("derived"));
    let version = Ver::new(1).unwrap();
    assert_eq!(over.task_def(TaskId(id(1)), version), Err("task_def"));
    let of = Obj::from(TaskId(id(1)));
    assert_eq!(over.has_version(of, version), Err("has_version"));
    assert_eq!(over.reference(RefId(id(1))), Err("reference"));
    let (own, text) = (TaskId(id(1)), TextId(id(1)));
    assert_eq!(over.running(own), Err("running"));
    assert_eq!(over.projects(own.into()), Err("projects"));
    assert_eq!(over.dependencies(own), Err("dependencies"));
    assert_eq!(over.waits(own), Err("waits"));
    assert_eq!(over.accepted(own), Err("accepted"));
    let artifact = ArtifactId(id(1));
    assert_eq!(
        over.integrated_into(artifact, version),
        Err("integrated_into")
    );
    assert_eq!(over.same_words(text, text), Err("same_words"));
    assert_eq!(over.used_corrected(own, own), Err("used_corrected"));
    assert_eq!(over.users(AcceptanceId(id(1))), Err("users"));
    let first = Ver::new(1).unwrap();
    assert_eq!(over.goal_def(GoalId(id(1)), first), Err("goal_def"));
    assert_eq!(over.criterion(CriterionId(id(1)), 1), Err("criterion"));
    let asked = QuestionId(id(1));
    assert_eq!(over.question_def(asked, first), Err("question_def"));
    assert_eq!(over.asked_on(asked), Err("asked_on"));
    let thing = ArtifactId(id(1));
    assert_eq!(over.artifact_version(thing, first), Err("artifact_version"));
    assert_eq!(over.is_accepted(thing, first), Err("is_accepted"));
    assert_eq!(over.beside(thing.into()), Err("beside"));
    let gone = Ulid::from_bits(1);
    assert_eq!(over.written(TextId(gone)), Err("written"));
    assert_eq!(over.needed(TextId(gone), Needs::Target), Err("needed"));
    assert_eq!(over.removed(RefId(gone)), Err("removed"));
    assert_eq!(over.doc_body(DocId(id(1)), first), Err("doc_body"));
    assert_eq!(over.citing(DocId(id(1))), Err("citing"));
    assert_eq!(over.turns(thing.into()), Err("turns"));
    assert_eq!(
        over.told(thing.into(), OpId(Ulid::from_bits(1))),
        Err("told")
    );
    assert_eq!(over.proxy(ProxyId(id(1))), Err("proxy"));
    assert_eq!(over.unreviewed(ActorId(id(1))), Err("unreviewed"));
    let related = over.related(thing.into(), Role::Related);
    assert_eq!(related, Err("related"));
    assert_eq!(over.conclusion(asked, first), Err("conclusion"));
    assert_eq!(over.group(GroupId(id(1))), Err("group"));
    assert_eq!(over.assessment(CriterionId(id(1)), 1), Err("assessment"));
    assert_eq!(over.achievement(GoalId(id(1))), Err("achievement"));
    assert_eq!(over.is_lost(GoalId(id(1)).into(), None), Err("is_lost"));
    assert_eq!(over.is_erased(TextId(id(1))), Err("is_erased"));
    assert_eq!(over.into_changes(), []);
}
