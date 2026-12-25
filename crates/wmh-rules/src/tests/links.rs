//! Taskの親子、依存、待つ理由の場面と、「始められるか」の部品。

use std::{collections::BTreeSet, vec};

use proptest::collection::vec as many;

use super::{examples::refused, tasks::*, *};
use crate::{
    decide::links::{Review, Waiting, standing},
    view::Overlay,
};

fn move_to(task: TaskId, parent: Option<TaskId>) -> Op {
    Op::TaskEdit(TaskEdit {
        parent: Some(parent),
        reason: Some("理由".into()),
        ..edit(task)
    })
}

fn depend(task: TaskId, on: TaskId, kind: DependKind, remove: bool) -> Op {
    Op::TaskDepend(TaskDepend {
        task,
        expect: None,
        on,
        kind,
        remove,
        reason: None,
    })
}

fn wait_for(task: TaskId, kind: WaitKind, on: Option<QuestionId>) -> Op {
    let (text, blocks) = (Some("届くのを待つ".into()), true);
    let step = WaitStep::Add {
        kind,
        on,
        text,
        blocks,
    };
    let expect = None;
    Op::TaskWait(TaskWait { task, expect, step })
}

fn clear(task: TaskId, wait: WaitId) -> Op {
    let (expect, step) = (None, WaitStep::Clear(wait));
    Op::TaskWait(TaskWait { task, expect, step })
}

fn give(on: TaskId, right: Right, to: ActorId) -> Op {
    Op::GrantGive(GrantGive {
        on: Node::Task(on),
        expect: None,
        power: Power::Right(right),
        to,
        may_delegate: false,
        on_behalf_of: None,
    })
}

fn deny_ai(world: &mut World, obj: Obj, name: &str) {
    let own = world.objects.get_mut(&obj).unwrap();
    own.audience_mut().unwrap().ai = deny(name);
}

fn set_state(world: &mut World, task: TaskId, state: TaskState) {
    let Some(Object::Task(own)) = world.objects.get_mut(&task.into()) else {
        panic!()
    };
    own.now.state = state;
}

/// 3章：結ぶには親の `plan` とTaskの `manage`、外すには親の `plan` と理由が要る。
#[test]
fn a_child_moves_with_the_rights_of_both_sides() {
    let (mut world, [user, other, lead, worker, _]) = team_of_five();
    let [first, second] = [user, lead].map(|own| world.put_task(own, None, &[]));
    let child = world.put_task(worker, None, &[]);
    world.run(&by(user), &give(first, Right::Plan, worker));
    let no = |obj: TaskId| (no_right(Kind::Task, &[Right::Plan]), vec![obj.into()]);
    assert_eq!(
        why(world.decide(&by(worker), &move_to(child, Some(second)))),
        no(second)
    );
    // 親の `plan` だけでは、ほかの人のTaskを結べない
    let got = world.decide(&by(user), &move_to(child, Some(first)));
    assert_eq!(
        why(got),
        (no_right(Kind::Task, &[Right::Manage]), vec![child.into()])
    );
    let outcome = world.run(&by(worker), &move_to(child, Some(first)));
    let revs: Vec<_> = outcome
        .items
        .iter()
        .map(|own| (own.obj, own.rev.0))
        .collect();
    assert_eq!(revs, [(child.into(), 2), (first.into(), 3)]);

    // 外すのは、親の側だけでできる。理由が要る
    let quiet = Op::TaskEdit(TaskEdit {
        parent: Some(None),
        ..edit(child)
    });
    let reject = refused(world.decide(&by(user), &quiet));
    assert_eq!(
        (reject.code(), reject.missing()),
        (Code::InvalidInput, vec![Input::Reason])
    );
    assert_eq!(
        why(world.decide(&by(other), &move_to(child, None))),
        no(first)
    );
    let mut free = world.clone();
    let outcome = free.run(&by(user), &move_to(child, None));
    assert_eq!(outcome.items.len(), 2);
    let link = outcome.changes.iter().find_map(|change| match change {
        Change::Event(own) => Some((own.kind, own.obj, own.from.clone(), own.to.clone())),
        _ => None,
    });
    let from = Some(Value::Obj(first.into()));
    assert_eq!(link, Some((EventKind::Link, child.into(), from, None)));

    // 替えるには、前の親の `plan` も要る
    world.run(&by(lead), &give(second, Right::Plan, worker));
    world.run(&by(worker), &move_to(child, Some(second)));
    let revoke = world
        .handed
        .iter()
        .find(|(_, (own, _))| own.on() == Node::Task(second));
    let grant = *revoke.unwrap().0;
    let (expect, reason) = (None, None);
    let revoke = GrantRevoke {
        grant,
        expect,
        reason,
    };
    world.run(&by(lead), &Op::GrantRevoke(revoke));
    assert_eq!(
        why(world.decide(&by(worker), &move_to(child, Some(first)))),
        no(second)
    );
}

/// WMH-4、20：終わった親には結べず、完了した親からは外せない。中止したTaskは、子にできない。
#[test]
fn wmh_4_20_ended_tasks_keep_their_place() {
    use TaskState::*;
    let (mut world, [user, ..]) = team_of_five();
    let free = world.put_task(user, None, &[]);
    for (parent, child, leaves, joins) in [
        (Draft, Draft, true, true),
        (InReview, Done, true, true),
        (Done, Done, false, false),
        (Cancelled, Cancelled, true, false),
        (Cancelled, Done, true, false),
        (Draft, Cancelled, true, false),
    ] {
        let mut world = world.clone();
        let [parent, alone, child] =
            [parent, parent, child].map(|state| world.put_fixed_task(user, None, state));
        world.put_under(child, parent);
        let wrong = |decided: Decided, allowed: bool, about: TaskId| match allowed {
            true => assert!(decided.is_ok(), "{decided:?}"),
            false => {
                let (reason, refs) = why(decided);
                assert_eq!(reason, Reason::WrongState);
                assert_eq!(refs, [about.into()]);
            }
        };
        wrong(
            world.decide(&by(user), &move_to(child, None)),
            leaves,
            parent,
        );
        let got = world.decide(&by(user), &move_to(child, Some(free)));
        let cancelled = task(&world, child).now.state == Cancelled;
        // 中止した子そのものを動かせないときは、子を示す
        let or_child = |on| if cancelled { child } else { on };
        wrong(got, leaves && !cancelled, or_child(parent));
        let mut apart = world.clone();
        let Some(Object::Task(own)) = apart.objects.get_mut(&child.into()) else {
            panic!()
        };
        own.now.parent = None;
        let got = apart.decide(&by(user), &move_to(child, Some(alone)));
        wrong(got, joins, or_child(alone));
    }
}

/// WMH-5：親子と依存を合わせて、循環になる結び方を断る。示すのは、渡された相手だけ。
#[test]
fn wmh_5_parents_and_dependencies_never_circle() {
    let (mut world, [user, ..]) = team_of_five();
    let [a, b, c, d] = [user; 4].map(|own| world.put_fixed_task(own, None, TaskState::Ready));
    // aの子がb、bはcを待ち、cの子がd
    world.run(&by(user), &move_to(b, Some(a)));
    world.run(&by(user), &depend(b, c, DependKind::Done, false));
    world.run(&by(user), &move_to(d, Some(c)));
    // 途中の記録を読めない相手には、循環することも示さず、状態が合わないときと同じに断る（WMH-17）
    let open = world.clone();
    deny_ai(&mut world, c.into(), "codex");
    let mut request = by(user);
    request.given.reader_arg = Some(Reader::Ai(provider("codex")));
    for (op, target, given, through) in [
        (move_to(a, Some(d)), a, d, true),
        (move_to(a, Some(b)), a, b, false),
        (move_to(a, Some(a)), a, a, false),
        (depend(d, a, DependKind::Done, false), d, a, true),
        (depend(d, b, DependKind::Integrated, false), d, b, true),
        (depend(b, a, DependKind::Done, false), b, a, false),
        (depend(d, d, DependKind::Done, false), d, d, false),
    ] {
        let circle = ((Reason::Cycle, Some(5)), vec![(given.into(), None)]);
        let hidden = (
            (Reason::HiddenBlocks, Some(18)),
            vec![(target.into(), None)],
        );
        for (world, expected) in [
            (&mut open.clone(), &circle),
            (&mut world, if through { &hidden } else { &circle }),
        ] {
            let got = refused(world.decide(&request, &op));
            let rule = got.rule();
            assert_eq!(((got.reason, rule), got.refs), *expected, "{op:?}");
        }
    }
    // 読めるものだけでできた循環が、ほかに一つでもあれば、そう示す
    let mut other = world.clone();
    other.run(&by(user), &depend(b, d, DependKind::Done, false));
    let got = refused(other.decide(&request, &move_to(a, Some(d))));
    assert_eq!(
        (got.reason, got.refs),
        (Reason::Cycle, vec![(d.into(), None)])
    );
    // 向きが同じなら、輪にならない
    assert!(
        world
            .decide(&request, &depend(a, d, DependKind::Done, false))
            .is_ok()
    );
    // 依存を外した後なら、結べる
    let mut later = world.clone();
    later.run(&by_human(user), &depend(b, c, DependKind::Done, true));
    assert!(
        later
            .decide(&request, &depend(d, a, DependKind::Done, false))
            .is_ok()
    );
}

fn by_human(person: ActorId) -> Request {
    let mut request = by(person);
    request.given.reader_arg = Some(Reader::Human);
    request
}

/// WMH-16：満たしようのない依存は登録できない。取り込み先は、登録した時のものを写す。
#[test]
fn wmh_16_a_dependency_can_be_met() {
    let (mut world, [user, other, ..]) = team_of_five();
    let task = world.put_fixed_task(user, None, TaskState::Ready);
    let [planned, bare] = [
        world.put_fixed_task(user, None, TaskState::Ready),
        world.put_task(user, None, &[]),
    ];
    let gone = world.put_fixed_task(user, None, TaskState::Cancelled);
    for (on, kind) in [
        (gone, DependKind::Done),
        (gone, DependKind::Integrated),
        (bare, DependKind::Integrated),
    ] {
        let reject = refused(world.decide(&by(user), &depend(task, on, kind, false)));
        assert_eq!(
            (reject.reason, reject.rule()),
            (Reason::Unmeetable, Some(16))
        );
        assert_eq!(reject.refs, [(on.into(), None)]);
    }
    let got = world.decide(&by(other), &depend(task, planned, DependKind::Done, false));
    let no = no_right(Kind::Task, &[Right::Plan]);
    assert_eq!(why(got), (no, vec![task.into()]));
    let op = depend(task, planned, DependKind::Integrated, false);
    let outcome = world.run(&by(user), &op);
    assert_eq!((outcome.items.len(), outcome.items[0].rev), (1, Rev(2)));
    let version = Ver::new(1).unwrap();
    let into = world.task_versions[&(planned, version)].integrate_into;
    assert_eq!(world.dependencies, [(task, planned, into)]);

    // 二重には結べず、種類の違うものは外せない
    for kind in [DependKind::Done, DependKind::Integrated] {
        let got = world.decide(&by(user), &depend(task, planned, kind, false));
        assert_eq!(why(got), (Reason::AlreadyTied, vec![planned.into()]));
    }
    let got = world.decide(&by(user), &depend(task, planned, DependKind::Done, true));
    assert_eq!(why(got), (Reason::NotTied, vec![planned.into()]));
    // 取り込み先の予定が後で変わっても、写したものは変わらない
    let fields = TaskFields {
        integrate_into: Some("別の場所".into()),
        ..TaskFields::default()
    };
    world.run(&by(user), &redefine(planned, fields));
    assert_eq!(world.dependencies, [(task, planned, into)]);
    let own = standing(&world, task).unwrap();
    assert_eq!(own.review, [Review::IntegrationPlanChanged(planned)]);
    world.run(
        &by(user),
        &depend(task, planned, DependKind::Integrated, true),
    );
    assert_eq!(world.dependencies, []);
    // 終わったTaskの依存は、変えられない
    let done = world.put_fixed_task(user, None, TaskState::Done);
    let got = world.decide(&by(user), &depend(done, planned, DependKind::Done, false));
    assert_eq!(why(got), (Reason::WrongState, vec![done.into()]));
}

/// 5章：待つ理由は、担当と `plan` を持つ人が足し、外す。
#[test]
fn reasons_to_wait_come_and_go() {
    let (mut world, [user, other, _, worker, automation]) = team_of_five();
    let task = world.put_fixed_task(user, Some(worker), TaskState::InProgress);
    let question = world.put_question(user, other, &[]);
    for (kind, on, reason) in [
        (WaitKind::Question, None, Reason::Missing(Input::On)),
        (WaitKind::External, Some(question), Reason::Unfit(Input::On)),
    ] {
        let got = world.decide(&by(worker), &wait_for(task, kind, on));
        assert_eq!(why(got), (reason, vec![task.into()]));
    }
    let outside = wait_for(task, WaitKind::External, None);
    let got = world.decide(&by(other), &outside);
    let no = no_right(Kind::Task, &[Right::Plan]);
    assert_eq!(why(got), (no, vec![task.into()]));
    let got = world.decide(&by(automation), &outside);
    assert_eq!(why(got).0, Reason::AutomationCannotDecide);

    let mut request = by(worker);
    request.conversation = Conversation::Value(deny("codex"));
    world.run(&request, &outside);
    let wait = world.waits(task).unwrap()[0].clone();
    // 添えた文章だけに、会話の値を合わせる（WMH-33）
    let text = &world.texts[&wait.text.unwrap()];
    assert_eq!(text.audience.as_ref().unwrap().ai, deny("codex"));
    assert_eq!(
        self::task(&world, task).now.held.audience.ai,
        visibility::open()
    );
    let asked = wait_for(task, WaitKind::Question, Some(question));
    world.run(&by(user), &asked);
    assert_eq!(world.waits(task).unwrap().len(), 2);

    let elsewhere = world.put_fixed_task(user, Some(worker), TaskState::Ready);
    let got = world.decide(&by(worker), &clear(elsewhere, wait.id));
    assert_eq!(why(got).0, Reason::NotTied);
    world.run(&by(worker), &clear(task, wait.id));
    assert_eq!(world.waits(task).unwrap().len(), 1);
    let got = world.decide(&by(worker), &clear(task, wait.id));
    assert_eq!(why(got).0, Reason::NotTied);
}

/// WMH-17：送れない親や先のTask、問いは、参照だけを示して断る。前の親も同じ。
#[test]
fn wmh_17_ties_are_read_first() {
    let (mut world, [user, ..]) = team_of_five();
    let [task, parent, secret] =
        [user; 3].map(|own| world.put_fixed_task(own, None, TaskState::Ready));
    let question = world.put_question(user, user, &[]);
    world.put_under(task, parent);
    for obj in [Obj::from(parent), secret.into(), question.into()] {
        deny_ai(&mut world, obj, "codex");
    }
    let mut request = by(user);
    request.given.reader_arg = Some(Reader::Ai(provider("codex")));
    let free = world.put_task(user, None, &[]);
    for (op, hidden) in [
        (move_to(task, None), Obj::from(parent)),
        (move_to(task, Some(free)), parent.into()),
        // 今の親かどうかも、答えに表さない
        (move_to(task, Some(parent)), parent.into()),
        (move_to(task, Some(secret)), secret.into()),
        (depend(task, secret, DependKind::Done, false), secret.into()),
        (depend(task, secret, DependKind::Done, true), secret.into()),
        (
            wait_for(task, WaitKind::Question, Some(question)),
            question.into(),
        ),
    ] {
        let got = world.decide(&request, &op);
        assert_eq!(why(got), (Reason::Withheld, vec![hidden]), "{op:?}");
    }
}

/// WMH-22、26：後から親に結ぶと、上の決定権者が任せた相手になり、親の値に合わせて厳しくなる。
#[test]
fn a_late_parent_entrusts_and_closes() {
    let (mut world, [user, _, lead, worker, _]) = team_of_five();
    let parent = world.put_task(lead, None, &[]);
    let task = world.put_task(worker, None, &[]);
    let copy = world.put_task(worker, None, &[]);
    world.put_ref(copy.into(), Role::DerivedFrom, task.into());
    world.run(&by(lead), &give(parent, Right::Plan, user));
    world.run(&by(worker), &give(task, Right::Manage, user));
    deny_ai(&mut world, parent.into(), "codex");
    world.run(&by_human(user), &move_to(task, Some(parent)));
    assert_eq!(world.entrusted, [(lead, worker)]);
    for own in [task, copy] {
        assert_eq!(self::task(&world, own).now.held.audience.ai, deny("codex"));
    }
    // 外しても、緩めない
    world.run(&by_human(user), &move_to(task, None));
    assert_eq!(self::task(&world, task).now.held.audience.ai, deny("codex"));
}

/// WMH-15：依存が解けるとき。3章の「依存と待つ理由」の表。
#[test]
fn wmh_15_what_a_task_waits_for() {
    let (mut world, [user, ..]) = team_of_five();
    let version = Ver::new(1).unwrap();
    let task = world.put_fixed_task(user, Some(user), TaskState::InProgress);
    let on = world.put_fixed_task(user, Some(user), TaskState::InReview);
    let waits = |world: &World| standing(world, task).unwrap();
    let held = vec![(Waiting::Dependency(on), true)];
    assert_eq!(waits(&world).waiting, []);

    let mut done = world.clone();
    done.put_dependency(task, on, false);
    assert_eq!(waits(&done).waiting, held);
    set_state(&mut done, on, TaskState::Done);
    assert_eq!(waits(&done).waiting, []);
    set_state(&mut done, on, TaskState::Cancelled);
    assert_eq!(waits(&done).waiting, held);
    assert_eq!(waits(&done).review, [Review::DependencyCancelled(on)]);

    world.put_dependency(task, on, true);
    let (_, report, artifact) = world.put_report(on, user, &[]);
    let more = world.put_artifact(user, &[], None);
    assert_eq!(waits(&world).waiting, held);
    set_state(&mut world, on, TaskState::Done);
    let mut empty = world.clone();
    empty.put_accepted(on, report, &[]);
    assert_eq!(
        waits(&empty).waiting,
        [(Waiting::NothingToIntegrate(on), true)]
    );
    // 成果物が一つなら、それだけで解ける。二つなら、どちらが欠けても解けない
    for (accepted, integrated, met) in [
        (&[artifact][..], artifact, true),
        (&[artifact, more], artifact, false),
        (&[artifact, more], more, false),
    ] {
        let mut world = world.clone();
        world.put_accepted(on, report, accepted);
        world.put_integrated(integrated, "題");
        assert_eq!(waits(&world).waiting.is_empty(), met, "{accepted:?}");
    }
    let accepted = world.put_accepted(on, report, &[artifact, more]);
    assert_eq!(waits(&world).waiting, held);
    // すべての成果物が、登録した時の取り込み先に入るまで解けない
    world.put_integrated(artifact, "題");
    world.put_integrated(more, "ほかの場所");
    assert_eq!(waits(&world).waiting, held);
    world.put_integrated(more, "題");
    assert_eq!(waits(&world), Default::default());

    // 使い始めた後に受入が取り消されたら、見直しを示す。始める前なら示さない
    let mut before = world.clone();
    before.put_unaccepted(accepted);
    before.put_running(task, user);
    assert_eq!(waits(&before).review, []);
    world.put_running(task, user);
    assert_eq!(waits(&world).review, []);
    world.put_unaccepted(accepted);
    assert_eq!(waits(&world).review, [Review::DependencyCorrected(on)]);
    assert_eq!(waits(&world).waiting, held);
    assert!(world.task_versions.contains_key(&(on, version)));
}

/// WMH-17：送れない相手のことは、終わったかどうかに関わらず、あることだけを示す。始められるかには数える。
#[test]
fn wmh_17_unseen_partners_are_always_told_as_hidden() {
    let (mut world, [user, ..]) = team_of_five();
    let task = world.put_fixed_task(user, Some(user), TaskState::InProgress);
    let on = world.put_fixed_task(user, Some(user), TaskState::InReview);
    let question = world.put_question(user, user, &[]);
    let reader = Reader::Ai(provider("codex"));
    let shown = |world: &World, reader: &Reader| shown_standing(world, reader, task).unwrap();
    assert_eq!(shown(&world, &reader), ShownStanding::default());
    world.put_dependency(task, on, false);
    // 始めるのを止めない理由でも、同じに伏せる
    world.put_wait(task, Some(question), false);
    let outside = world.put_wait(task, None, false);

    // すべて送れれば、`standing` と同じ
    let all = standing(&world, task).unwrap();
    let own = shown(&world, &reader);
    assert_eq!((&own.waiting, &own.review), (&all.waiting, &all.review));
    assert_eq!((own.hides(), own.blocked), (false, true));

    for obj in [Obj::from(on), question.into()] {
        let own = world.objects.get_mut(&obj).unwrap();
        own.audience_mut().unwrap().ai = deny("codex");
    }
    let expected = |blocked| ShownStanding {
        waiting: vec![(Waiting::External(outside), false)],
        review: vec![],
        hidden_task: true,
        hidden_question: true,
        blocked,
    };
    assert_eq!(shown(&world, &reader), expected(true));
    set_state(&mut world, on, TaskState::Cancelled);
    assert_eq!(shown(&world, &reader), expected(true));
    let review = shown(&world, &Reader::Human).review;
    assert_eq!(review, [Review::DependencyCancelled(on)]);
    set_state(&mut world, on, TaskState::Done);
    let Some(Object::Question(own)) = world.objects.get_mut(&question.into()) else {
        panic!()
    };
    own.now.state = QuestionState::Resolved;
    assert_eq!(shown(&world, &reader), expected(false));
}

/// WMH-15：問いは終結まで、外部の都合は外すまで待つ。止めないと決めたものは、止めない。
#[test]
fn wmh_15_questions_and_outside_reasons() {
    let (mut world, [user, ..]) = team_of_five();
    let task = world.put_fixed_task(user, Some(user), TaskState::InProgress);
    let question = world.put_question(user, user, &[]);
    world.put_wait(task, Some(question), true);
    let outside = world.put_wait(task, None, false);
    let mut own = |state: QuestionState| {
        let Some(Object::Question(asked)) = world.objects.get_mut(&question.into()) else {
            panic!()
        };
        asked.now.state = state;
        standing(&world, task).unwrap()
    };
    let asked = (Waiting::Question(question), true);
    let other = (Waiting::External(outside), false);
    for state in [QuestionState::Open, QuestionState::Deferred] {
        assert_eq!(
            (own(state).waiting, own(state).review),
            (vec![asked, other], vec![])
        );
    }
    assert_eq!(own(QuestionState::Resolved).waiting, [other]);
    let gone = own(QuestionState::Withdrawn);
    let review = vec![Review::QuestionWithdrawn(question)];
    assert_eq!((gone.waiting, gone.review), (vec![asked, other], review));
    let on = world.put_task(user, None, &[]);
    world.put_dependency(task, on, false);
    let notes = check_task(&world, &Reader::AnyAi, task).unwrap().notes;
    assert_eq!(notes, [TaskNote::DependencyOpen, TaskNote::QuestionOpen]);
}

/// 操作の途中で重ねた状態は、上と下について、当てた後と同じに答える。作ったばかりのTaskも含む。
#[test]
fn ties_look_the_same_before_and_after_they_are_applied() {
    let mut seen = [0; 4];
    for (at, steps) in fixed(many(dice(), 24), 90).into_iter().enumerate() {
        // 三つに一つは、Goalの操作の列
        let goals = at % 3 == 0;
        let mut world = if goals {
            World::with_goals()
        } else {
            World::with_tasks()
        };
        for mut dice in steps {
            *dice.last_mut().unwrap() = if goals { 9 } else { 3 };
            let (request, op) = read_all(&dice, &world);
            let old = world.clone();
            let Ok(outcome) = world.decide(&request, &op) else {
                continue;
            };
            world.apply(&outcome);
            let mut over = Overlay::new(&old);
            for change in &outcome.changes {
                over.push(change.clone()).unwrap();
            }
            let sorted = |own: Vec<Node>| own.into_iter().collect::<BTreeSet<_>>();
            for on in &world.nodes {
                let [now, then] = [over.above(*on), world.above(*on)].map(Result::unwrap);
                assert_eq!(
                    (now.len(), sorted(now)),
                    (then.len(), sorted(then)),
                    "{op:?}"
                );
                let [now, then] = [over.below(*on), world.below(*on)].map(Result::unwrap);
                assert_eq!(
                    (now.len(), sorted(now)),
                    (then.len(), sorted(then)),
                    "{op:?}"
                );
            }
            let made = world.nodes.len() > old.nodes.len();
            let tied = made
                && !world
                    .above(*world.nodes.last().unwrap())
                    .unwrap()
                    .is_empty();
            seen[0] += usize::from(tied);
            seen[1] += usize::from(world.task_goals != old.task_goals && !made);
            let parents = |world: &World| {
                let tasks = world.nodes.iter().filter(|on| old.nodes.contains(on));
                tasks
                    .map(|on| world.above(*on).unwrap().len())
                    .sum::<usize>()
            };
            seen[2] += usize::from(!made && parents(&world) != parents(&old));
            let below = |world: &World| {
                let goals = world.nodes.iter().filter(|on| matches!(on, Node::Goal(_)));
                goals
                    .map(|on| world.below(*on).unwrap().len())
                    .sum::<usize>()
            };
            seen[3] += usize::from(goals && below(&world) != below(&old));
        }
    }
    assert!(seen.iter().all(|count| *count > 0), "{seen:?}");
}
