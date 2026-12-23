//! Taskの起票、依頼、引き受け、定義と担当の試験。

use std::{collections::BTreeSet, string::ToString, vec};

use super::{examples::*, visibility::open, *};

fn task(world: &World, id: TaskId) -> Task {
    match &world.objects[&id.into()] {
        Object::Task(own) => own.clone(),
        other => panic!("{other:?}"),
    }
}

// ---- 場面 ----

/// 管理者の人、もう一人の人、エージェント二人、自動処理。
fn team_of_five() -> (World, [ActorId; 5]) {
    let mut world = World::new();
    let user = world.actors[0];
    for kind in [
        ActorKind::Person,
        ActorKind::Agent,
        ActorKind::Agent,
        ActorKind::Automation,
    ] {
        world.run(&by(user), &add_actor(kind, false));
    }
    let people = world.actors.clone().try_into().unwrap();
    (world, people)
}

fn texts(all: &[&str]) -> Option<Vec<String>> {
    Some(all.iter().map(|text| (*text).into()).collect())
}

/// 題だけの下書き。
fn draft() -> TaskAdd {
    TaskAdd {
        title: "題".into(),
        ..TaskAdd::default()
    }
}

/// 目的と受入条件のある、`requester` の依頼。
fn whole(requester: ActorId) -> TaskAdd {
    TaskAdd {
        requester: Some(requester),
        fields: TaskFields {
            purpose: Some("目的".into()),
            conditions: texts(&["条件"]),
            ..TaskFields::default()
        },
        ..draft()
    }
}

/// 何も変えない編集。
fn edit(task: TaskId) -> TaskEdit {
    TaskEdit {
        task,
        expect: None,
        title: None,
        summary: None,
        fields: TaskFields::default(),
        requester: None,
        assignee: None,
        derived_from: vec![],
        reason: None,
    }
}

fn redefine(task: TaskId, fields: TaskFields) -> Op {
    Op::TaskEdit(TaskEdit {
        fields,
        ..edit(task)
    })
}

fn assign(task: TaskId, to: Option<ActorId>) -> Op {
    Op::TaskEdit(TaskEdit {
        assignee: Some(to),
        ..edit(task)
    })
}

fn request_by(task: TaskId, requester: ActorId) -> Op {
    Op::TaskEdit(TaskEdit {
        requester: Some(requester),
        ..edit(task)
    })
}

fn ready(task: TaskId) -> Op {
    Op::TaskReady(TaskStep { task, expect: None })
}

fn take(task: TaskId) -> Op {
    Op::TaskTake(TaskStep { task, expect: None })
}

fn added(world: &mut World, request: &Request, add: TaskAdd) -> TaskId {
    let outcome = world.run(request, &Op::TaskAdd(add));
    TaskId(outcome.items[0].obj.id)
}

fn why(decided: Decided) -> (Reason, Vec<Obj>) {
    let reject = refused(decided);
    let refs = reject.refs.into_iter().map(|own| own.0);
    (reject.reason, refs.collect())
}

/// `contracts/wmh-io/examples` の `task-add`、`task-ready`、`task-take`、`task-edit` の返す形。
#[test]
fn answers_look_like_the_examples() {
    let (mut world, [user, _, lead, worker, _]) = team_of_five();
    let row = |item: &Item| {
        (
            item.state.name(),
            item.version.map(Ver::number),
            item.rev.0,
            item.made,
        )
    };
    let rows = |outcome: &Outcome| outcome.items.iter().map(row).collect::<Vec<_>>();

    // task-add.draft、task-ready.missing
    let outcome = world.run(&by(worker), &Op::TaskAdd(draft()));
    assert_eq!(rows(&outcome), [("draft", None, 1, true)]);
    let own = TaskId(outcome.items[0].obj.id);
    let fields = TaskFields {
        purpose: Some("目的".into()),
        ..TaskFields::default()
    };
    world.run(&by(worker), &redefine(own, fields));
    world.run(&by(worker), &request_by(own, worker));
    let reject = refused(world.decide(&by(worker), &ready(own)));
    assert_eq!((reject.code(), reject.rule()), (Code::Blocked, Some(18)));
    assert_eq!(
        (reject.missing(), reject.next()),
        (vec![Input::Conditions], Some(Next::TaskEdit))
    );
    assert_eq!(reject.refs, []);

    // task-add.child：すぐ依頼できる状態にし、親の更新番号も増える
    let parent = added(&mut world, &by(lead), whole(lead));
    let child = TaskAdd {
        parent: Some(parent),
        assignee: Some(worker),
        ready: true,
        ..whole(lead)
    };
    let outcome = world.run(&by(lead), &Op::TaskAdd(child));
    assert_eq!(
        rows(&outcome),
        [("ready", Some(1), 1, true), ("draft", None, 2, false)]
    );
    let child = TaskId(outcome.items[0].obj.id);

    // task-ready.ok、task-take.ok、task-edit.definition
    let outcome = world.run(&by(lead), &ready(parent));
    assert_eq!(rows(&outcome), [("ready", Some(1), 3, false)]);
    let outcome = world.run(&by(worker), &take(child));
    assert_eq!(rows(&outcome), [("in_progress", Some(1), 2, false)]);
    let theirs = added(&mut world, &by(user), whole(user));
    world.run(&by(user), &ready(theirs));
    let fields = TaskFields {
        conditions: texts(&["条件", "もう一つ"]),
        ..TaskFields::default()
    };
    let outcome = world.run(&proxy(lead, user), &redefine(theirs, fields));
    assert_eq!(rows(&outcome), [("ready", Some(2), 3, false)]);
}

/// WMH-18：移れる組は、3章の表のとおり。条件がそろっていても、ほかの状態からは移れない。
#[test]
fn wmh_18_only_listed_moves() {
    use TaskState::*;
    for from in TaskState::ALL.iter().copied() {
        let (mut world, [user, _, _, worker, _]) = team_of_five();
        let task = world.put_fixed_task(user, Some(worker), from);
        let fields = TaskFields {
            scope: Some("範囲".into()),
            ..TaskFields::default()
        };
        for (who, op, moves) in [
            (user, ready(task), [(Draft, Ready)].as_slice()),
            (worker, take(task), &[(Ready, InProgress)]),
            (
                user,
                assign(task, None),
                &[(Draft, Draft), (Ready, Ready), (InProgress, Ready)],
            ),
            (
                user,
                assign(task, Some(user)),
                &[
                    (Draft, Draft),
                    (Ready, Ready),
                    (InProgress, InProgress),
                    (InReview, InReview),
                ],
            ),
            (
                user,
                redefine(task, fields),
                &[
                    (Draft, Draft),
                    (Ready, Ready),
                    (InProgress, InProgress),
                    (InReview, InReview),
                ],
            ),
        ] {
            let mut world = world.clone();
            let expected = moves.iter().find(|own| own.0 == from).map(|own| own.1);
            match (world.decide(&by(who), &op), expected) {
                (Ok(outcome), Some(to)) => {
                    world.apply(&outcome);
                    assert_eq!(self::task(&world, task).now.state, to, "{op:?}");
                }
                (decided, None) => assert_eq!(why(decided), (Reason::WrongState, vec![]), "{op:?}"),
                (decided, _) => panic!("{from:?} {op:?} {decided:?}"),
            }
        }
    }
}

/// WMH-13：依頼した後に変えたときだけ、次の版になる。前の版は、そのまま残る。
#[test]
fn wmh_13_a_new_version_only_for_new_content() {
    let (mut world, [user, ..]) = team_of_five();
    let input = |text: &str| Ref::parse(text).unwrap();
    let list = "git:9f1c2d3@1111aaaa:docs/list.md#sec=a";
    let inputs = vec![
        input(list),
        input("acz:thread/01QAP30VM0P3WHJWZ8S2GTZJ0Y#turn=2"),
    ];
    let mut fields = TaskFields {
        purpose: Some("目的".into()),
        conditions: texts(&["甲", "乙", "甲"]),
        inputs: Some(inputs.clone()),
        ..TaskFields::default()
    };
    let add = TaskAdd {
        fields: fields.clone(),
        ..draft()
    };
    let task = added(&mut world, &by(user), add);
    let version = |world: &World| self::task(world, task).now.version.now.map(Ver::number);
    // 下書きを直しても、版はない
    fields.scope = Some("範囲".into());
    world.run(&by(user), &redefine(task, fields.clone()));
    assert_eq!(version(&world), None);
    world.run(&by(user), &ready(task));
    assert_eq!(version(&world), Some(1));

    // 同じ内容、題と要点、担当では、増えない
    fields.out_of_scope = Some(" ".into());
    let outcome = world.run(&by(user), &redefine(task, fields.clone()));
    assert_eq!(outcome.changes, []);
    let titled = TaskEdit {
        title: Some("新しい題".into()),
        summary: Some("要点".into()),
        assignee: Some(Some(user)),
        ..edit(task)
    };
    world.run(&by(user), &Op::TaskEdit(titled));
    assert_eq!(version(&world), Some(1));

    // 並び、数、箇所の違いも、内容の違い
    let first = world.task_versions[&(task, Ver::new(1).unwrap())].clone();
    let changed = [
        TaskFields {
            conditions: texts(&["乙", "甲", "甲"]),
            ..TaskFields::default()
        },
        TaskFields {
            conditions: texts(&["甲", "乙"]),
            ..TaskFields::default()
        },
        TaskFields {
            inputs: Some(vec![inputs[1].clone(), inputs[0].clone()]),
            ..TaskFields::default()
        },
        TaskFields {
            inputs: Some(vec![input(&list.replace("=a", "=b")), inputs[1].clone()]),
            ..TaskFields::default()
        },
        TaskFields {
            scope: Some("".into()),
            ..TaskFields::default()
        },
    ];
    for fields in changed {
        let mut world = world.clone();
        world.run(&by(user), &redefine(task, fields));
        assert_eq!(version(&world), Some(2));
        assert_eq!(world.task_versions[&(task, Ver::new(1).unwrap())], first);
        // 前の版の資料は、残っている
        assert!(first.inputs.iter().all(|id| world.refs.contains_key(id)));
    }
    // 変わらない条件は、版をまたいで同じID
    let more = TaskFields {
        conditions: texts(&["丙", "乙"]),
        ..TaskFields::default()
    };
    world.run(&by(user), &redefine(task, more));
    let second = &world.task_versions[&(task, Ver::new(2).unwrap())];
    assert_eq!(second.conditions[1], first.conditions[1]);
    assert!(
        first
            .conditions
            .iter()
            .all(|own| own.0 != second.conditions[0].0)
    );
}

/// WMH-13：下書きに戻したものは、変えたときだけ版が増える。飛んだ番号の後は、使った番号の次になる。
#[test]
fn wmh_13_a_reopened_draft_keeps_its_version() {
    let (mut world, [user, ..]) = team_of_five();
    let task = world.put_fixed_task(user, None, TaskState::Draft);
    let Some(Object::Task(own)) = world.objects.get_mut(&task.into()) else {
        panic!()
    };
    own.now.version.used = 7;
    let mut same = world.clone();
    same.run(&by(user), &ready(task));
    let versions = |world: &World| self::task(world, task).now.version;
    let (now, used) = (Ver::new(1), 7);
    assert_eq!(versions(&same), Version { now, used });
    assert_eq!(same.task_versions.len(), 1);

    let fields = TaskFields {
        scope: Some("範囲".into()),
        ..TaskFields::default()
    };
    world.run(&by(user), &redefine(task, fields));
    assert_eq!(versions(&world), Version { now, used });
    world.run(&by(user), &ready(task));
    let (now, used) = (Ver::new(8), 8);
    assert_eq!(versions(&world), Version { now, used });
}

/// 依頼した後は、依頼に要るものを消せない。
#[test]
fn wmh_18_what_was_requested_stays_complete() {
    let (mut world, [user, ..]) = team_of_five();
    let task = world.put_fixed_task(user, None, TaskState::Ready);
    let empty = TaskFields {
        purpose: Some("".into()),
        conditions: texts(&[]),
        ..TaskFields::default()
    };
    let reject = refused(world.decide(&by(user), &redefine(task, empty)));
    assert_eq!(reject.missing(), [Input::Purpose, Input::Conditions]);
}

/// 依頼者：人は省くと本人。エージェントは、依頼する前に必ず示す。一度決めたら変えられない。
#[test]
fn the_requester_is_named_once() {
    let (mut world, [user, other, agent, _, automation]) = team_of_five();
    let task = added(&mut world, &by(user), draft());
    assert_eq!(self::task(&world, task).now.held.requester, Some(user));

    let unnamed = TaskAdd {
        requester: None,
        ..whole(user)
    };
    let at_once = Op::TaskAdd(TaskAdd {
        ready: true,
        ..unnamed.clone()
    });
    for request in [by(agent), proxy(agent, user)] {
        let reject = refused(world.decide(&request, &at_once));
        assert_eq!(reject.missing(), [Input::Requester]);
    }
    // 代理で起票しても、依頼者は推し量らない
    let task = added(&mut world, &proxy(agent, user), unnamed);
    let held = self::task(&world, task).now.held;
    assert_eq!((held.requester, held.owner), (None, agent));
    let reject = refused(world.decide(&by(agent), &ready(task)));
    assert_eq!(reject.missing(), [Input::Requester]);

    let reason = Reason::Unfit(Input::Requester);
    let got = world.decide(&by(agent), &request_by(task, automation));
    assert_eq!(why(got), (reason, vec![automation.into()]));
    world.run(&by(agent), &request_by(task, user));
    let held = self::task(&world, task).now.held;
    assert_eq!((held.requester, held.owner), (Some(user), user));
    // 同じ人なら何も変わらず、違う人には変えられない
    let outcome = world.run(&by(agent), &request_by(task, user));
    assert_eq!(outcome.changes, []);
    for (who, to) in [(agent, agent), (user, other)] {
        let got = world.decide(&by(who), &request_by(task, to));
        assert_eq!(why(got), (Reason::RequesterFixed, vec![]));
    }
}

/// 5章：下書きの間は、依頼者が別にいても、起票者が内容と担当を直せる。依頼はできない。
#[test]
fn the_maker_edits_only_the_draft() {
    let (mut world, [user, _, agent, worker, _]) = team_of_five();
    let task = added(&mut world, &by(agent), whole(user));
    let scope = |text: &str| {
        let scope = Some(text.into());
        redefine(
            task,
            TaskFields {
                scope,
                ..TaskFields::default()
            },
        )
    };
    world.run(&by(agent), &scope("範囲"));
    world.run(&by(agent), &assign(task, Some(worker)));
    let no = (Reason::NotEntrusted, vec![]);
    assert_eq!(why(world.decide(&by(agent), &ready(task))), no);
    assert_eq!(why(world.decide(&by(worker), &scope("別"))), no);
    world.run(&proxy(agent, user), &ready(task));
    for op in [scope("別"), assign(task, None), Op::TaskEdit(edit(task))] {
        assert_eq!(why(world.decide(&by(agent), &op)), no);
    }
    // 依頼者のある依頼を、起票と一緒に依頼することもできない
    let at_once = Op::TaskAdd(TaskAdd {
        ready: true,
        ..whole(user)
    });
    assert_eq!(why(world.decide(&by(agent), &at_once)), no);
    assert!(world.decide(&proxy(agent, user), &at_once).is_ok());
}

/// 3章：担当を外せるのは、担当と `plan`。動いている実行があれば外せないが、替えることはできる。
#[test]
fn an_assignee_leaves_or_is_replaced() {
    let (mut world, [user, other, _, worker, _]) = team_of_five();
    let task = world.put_fixed_task(user, Some(worker), TaskState::InProgress);
    for (who, op, allowed) in [
        (worker, assign(task, None), true),
        (user, assign(task, None), true),
        (other, assign(task, None), false),
        (worker, assign(task, Some(other)), false),
        (user, assign(task, Some(other)), true),
    ] {
        let got = world.decide(&by(who), &op);
        assert_eq!(got.is_ok(), allowed, "{got:?}");
    }
    let run = world.put_running(task, worker);
    let got = world.decide(&by(worker), &assign(task, None));
    assert_eq!(why(got), (Reason::RunActive, vec![run.into()]));
    world.run(&by(user), &assign(task, Some(other)));
    let now = self::task(&world, task).now;
    assert_eq!(
        (now.assignee, now.state),
        (Some(other), TaskState::InProgress)
    );

    // `plan` を任された人も替えられるが、内容は直せない
    let plan = GrantGive {
        on: Node::Task(task),
        expect: None,
        power: Power::Right(Right::Plan),
        to: worker,
        may_delegate: false,
        on_behalf_of: None,
    };
    world.run(&by(user), &Op::GrantGive(plan));
    assert!(
        world
            .decide(&by(worker), &assign(task, Some(worker)))
            .is_ok()
    );
    let titled = Op::TaskEdit(TaskEdit {
        title: Some("別".into()),
        assignee: Some(Some(worker)),
        ..edit(task)
    });
    assert_eq!(
        why(world.decide(&by(worker), &titled)).0,
        Reason::NotEntrusted
    );
    let retire = Op::ActorEdit(ActorEdit {
        state: Some(Life::Retired),
        ..edit_actor(worker)
    });
    world.run(&by(user), &retire);
    let got = world.decide(&by(user), &assign(task, Some(worker)));
    assert_eq!(why(got), (Reason::RetiredActor, vec![worker.into()]));
}

/// WMH-23：自動処理は、起票も依頼もできない。引き受けられるのは、担当に決められたTaskだけ。
#[test]
fn wmh_23_automation_takes_only_what_it_was_given() {
    let (mut world, [user, _, agent, worker, automation]) = team_of_five();
    let task = world.put_fixed_task(user, None, TaskState::Ready);
    for op in [
        Op::TaskAdd(draft()),
        take(task),
        ready(task),
        assign(task, Some(automation)),
    ] {
        let got = world.decide(&by(automation), &op);
        assert_eq!(why(got).0, Reason::AutomationCannotDecide, "{op:?}");
    }
    world.run(&by(user), &assign(task, Some(automation)));
    assert_eq!(
        why(world.decide(&by(worker), &take(task))).0,
        Reason::NotAssignee
    );
    world.run(&by(automation), &take(task));
    // 自分から外れるのは、担当の決定なので、できない
    let got = world.decide(&by(automation), &assign(task, None));
    assert_eq!(why(got).0, Reason::AutomationCannotDecide);

    // 引き受けは判断ではないので、ほかの人の判断としては記録できない
    let task = world.put_fixed_task(user, None, TaskState::Ready);
    let got = world.decide(&proxy(agent, user), &take(task));
    assert_eq!(why(got).0, Reason::ProxyNotAllowed);
}

/// WMH-22：引き受けたか、担当に決めた相手は、任せた相手になり、自分の結果への許可を出せない。
#[test]
fn wmh_22_a_worker_cannot_permit_the_one_who_entrusted() {
    let (mut world, [_, _, lead, other, _]) = team_of_five();
    // 相手のGoalの下に、自分のTaskがある
    let goal = world.put_goal(other, &[]);
    let own = world.put_task(lead, None, &[goal]);
    let permit = Op::GrantGive(GrantGive {
        on: Node::Task(own),
        expect: None,
        power: Power::OwnResults,
        to: lead,
        may_delegate: false,
        on_behalf_of: None,
    });
    assert!(world.decide(&by(other), &permit).is_ok());
    let free = world.put_fixed_task(lead, None, TaskState::Ready);
    let set = world.put_fixed_task(lead, None, TaskState::Ready);
    let open = world.put_task(lead, None, &[]);
    let below = TaskAdd {
        parent: Some(open),
        ..whole(other)
    };
    let mut unnamed = world.clone();
    for (who, op) in [
        (other, take(free)),
        (lead, assign(set, Some(other))),
        (lead, Op::TaskAdd(below)),
    ] {
        let mut world = world.clone();
        world.run(&by(who), &op);
        assert_eq!(world.entrusted, [(lead, other)], "{op:?}");
        assert_eq!(
            why(world.decide(&by(other), &permit)).0,
            Reason::PermitNotAllowed
        );
    }
    // 後から依頼者になった相手も、もういる担当を任せたことになる
    let task = unnamed.put_task(other, None, &[]);
    unnamed.forget_requester(task);
    unnamed.run(&by(other), &assign(task, Some(other)));
    unnamed.run(&by(other), &request_by(task, lead));
    assert_eq!(unnamed.entrusted, [(lead, other)]);
}

/// 結ぶ相手には `plan` が要り、終わっていれば断る。値は、Project、親、Goalの、最も厳しいものになる。
#[test]
fn a_new_task_is_tied_to_what_is_above() {
    let (mut world, [user, other, _, _, _]) = team_of_five();
    world.run(&by(user), &Op::ProjectAdd(add_project()));
    let project = world.projects[0];
    let goal = world.put_goal(user, &[]);
    let parent = world.put_task(user, None, &[]);
    let tied = TaskAdd {
        parent: Some(parent),
        goals: vec![goal, goal],
        projects: vec![project],
        ..draft()
    };
    let op = Op::TaskAdd(tied.clone());
    let got = world.decide(&by(other), &op);
    assert_eq!(why(got), (Reason::NotEntrusted, vec![parent.into()]));
    for (obj, name) in [
        (Obj::from(project), "a"),
        (goal.into(), "b"),
        (parent.into(), "c"),
    ] {
        let own = world.objects.get_mut(&obj).unwrap();
        own.audience_mut().unwrap().ai = deny(name);
    }
    let mut request = by(user);
    request.given.reader_arg = Some(Reader::Human);
    let mut closed = world.clone();
    let outcome = closed.run(&request, &op);
    let task = TaskId(outcome.items[0].obj.id);
    let value = self::task(&closed, task).now.held.audience.ai;
    let names = value
        .exceptions()
        .map(|(name, _)| name.as_str().to_string());
    assert_eq!(names.collect::<Vec<_>>(), ["a", "b", "c"]);
    assert_eq!(outcome.warnings.len(), 1);
    assert_eq!(
        (closed.task_goals, closed.project_links.len()),
        (vec![(task, goal)], 1)
    );

    let mut over = world.clone();
    let Some(Object::Goal(own)) = over.objects.get_mut(&goal.into()) else {
        panic!()
    };
    own.now.state = GoalState::Achieved;
    assert_eq!(
        why(over.decide(&request, &op)),
        (Reason::WrongState, vec![goal.into()])
    );
    for state in [TaskState::Done, TaskState::Cancelled] {
        let parent = world.put_fixed_task(user, None, state);
        let op = Op::TaskAdd(TaskAdd {
            parent: Some(parent),
            ..draft()
        });
        let got = world.decide(&request, &op);
        assert_eq!(why(got), (Reason::WrongState, vec![parent.into()]));
    }
}

/// `task check` は、`task ready` が断るときの足りないものと同じものを示す。
#[test]
fn check_and_ready_agree() {
    let (mut world, [_, _, agent, ..]) = team_of_five();
    for (requester, purpose, conditions) in [false, true]
        .iter()
        .flat_map(|a| [false, true].map(|b| (*a, b)))
        .flat_map(|(a, b)| [false, true].map(|c| (a, b, c)))
    {
        let fields = TaskFields {
            purpose: purpose.then(|| "目的".into()),
            conditions: conditions.then(|| vec!["条件".into()]),
            ..TaskFields::default()
        };
        let add = TaskAdd {
            requester: requester.then_some(agent),
            fields,
            ..draft()
        };
        let task = added(&mut world, &by(agent), add);
        let check = check_task(&world, &Reader::AnyAi, task).unwrap();
        let missing = match world.decide(&by(agent), &ready(task)) {
            Ok(_) => vec![],
            stop => refused(stop).missing(),
        };
        assert_eq!(check.missing, missing);
        let given = [requester, purpose, conditions];
        assert_eq!(missing.len(), given.iter().filter(|own| !**own).count());
        assert_eq!(check.notes, [TaskNote::NoAssignee]);
    }
}

/// WMH-17：`task check` も、送れないTaskは示さず、送れない資料の新しい版も知らせない。
#[test]
fn wmh_17_check_hides_what_is_withheld() {
    let (mut world, [user, ..]) = team_of_five();
    let doc = world.put_doc(user);
    let to = format_ref(doc.into());
    let fields = TaskFields {
        inputs: Some(vec![to]),
        ..TaskFields::default()
    };
    let add = TaskAdd {
        fields,
        assignee: Some(user),
        ..draft()
    };
    let task = added(&mut world, &by(user), add);
    let claude = Reader::Ai(provider("claude"));
    let notes = |world: &World| check_task(world, &claude, task).unwrap().notes;
    assert_eq!(notes(&world), []);
    let Some(Object::Doc(own)) = world.objects.get_mut(&doc.into()) else {
        panic!()
    };
    own.now.version.now = Ver::new(2);
    assert_eq!(notes(&world), [TaskNote::InputChanged]);
    let close = |world: &mut World, obj: Obj, name: &str| {
        let own = world.objects.get_mut(&obj).unwrap();
        own.audience_mut().unwrap().ai = deny(name);
    };
    close(&mut world, doc.into(), "claude");
    assert_eq!(notes(&world), []);
    close(&mut world, task.into(), "codex");
    assert_eq!(notes(&world), [TaskNote::NotForAllProviders]);
    close(&mut world, task.into(), "claude");
    let Err(Stop::Reject(reject)) = check_task(&world, &claude, task) else {
        panic!()
    };
    assert_eq!((reject.reason, reject.refs), (Reason::Withheld, vec![]));
}

fn format_ref(obj: Obj) -> Ref {
    Ref::Wmh(obj, Ver::new(1), None)
}

/// WMH-17：資料に挙げた対象も、なければ断り、送れなければ断る。版のない参照は使えない。
#[test]
fn wmh_17_inputs_are_read_first() {
    let (mut world, [user, ..]) = team_of_five();
    let doc = world.put_doc(user);
    world
        .objects
        .get_mut(&doc.into())
        .unwrap()
        .audience_mut()
        .unwrap()
        .ai = deny("claude");
    let mut request = by(user);
    request.given.reader_arg = Some(Reader::Ai(provider("claude")));
    let nobody = Obj::from(DocId(Ulid::from_bits(5)));
    let bare = Ref::Wmh(doc.into(), None, None);
    let unfit = Reason::Unfit(Input::Inputs);
    for (to, expected) in [
        (format_ref(doc.into()), (Reason::Withheld, vec![doc.into()])),
        (format_ref(nobody), (Reason::NotFound, vec![nobody])),
        (bare, (unfit, vec![])),
        (Ref::parse("wmh:doc/bad@1").unwrap(), (unfit, vec![])),
        (Ref::Wmh(user.into(), None, None), (unfit, vec![])),
    ] {
        let fields = TaskFields {
            inputs: Some(vec![to]),
            ..TaskFields::default()
        };
        let op = Op::TaskAdd(TaskAdd { fields, ..draft() });
        assert_eq!(why(world.decide(&request, &op)), expected);
    }
}

/// WMH-26、33：直した文章には会話の値を、挙げた元にはその値を合わせ、元にした記録にも伝える。
#[test]
fn wmh_33_an_edit_closes_the_task() {
    let (mut world, [_, _, agent, _, _]) = team_of_five();
    let task = world.put_task(agent, None, &[]);
    let copy = world.put_task(agent, None, &[]);
    world.put_ref(copy.into(), Role::DerivedFrom, task.into());
    let secret = world.put_doc(agent);
    let own = world.objects.get_mut(&secret.into()).unwrap();
    own.audience_mut().unwrap().ai = deny("codex");
    let mut request = by(agent);
    request.given.reader_env = Some(Reader::Ai(provider("claude")));
    request.conversation = Conversation::Value(deny("other"));
    let value = |world: &World, task| self::task(world, task).now.held.audience.ai;
    // 担当を決めるだけでは、変わらない
    world.run(&request, &assign(task, Some(agent)));
    assert_eq!(value(&world, task), open());
    let op = TaskEdit {
        summary: Some("要点".into()),
        ..edit(task)
    };
    world.run(&request, &Op::TaskEdit(op));
    assert_eq!(
        [task, copy].map(|task| value(&world, task)),
        [deny("other"), deny("other")]
    );
    let op = TaskEdit {
        derived_from: vec![Origin {
            to: format_ref(secret.into()),
            audience: None,
        }],
        ..edit(task)
    };
    world.run(&request, &Op::TaskEdit(op));
    for task in [task, copy] {
        let names = value(&world, task);
        let names = names
            .exceptions()
            .map(|(name, _)| name.as_str().to_string());
        assert_eq!(names.collect::<Vec<_>>(), ["codex", "other"]);
    }
}

/// WMH-13：下書きを直して資料を外しても、前の版の資料は残る。下書きにだけあった資料は外れる。
#[test]
fn wmh_13_a_draft_does_not_drop_older_inputs() {
    let (mut world, [user, ..]) = team_of_five();
    let task = world.put_fixed_task(user, None, TaskState::Draft);
    let old: BTreeSet<_> = world.refs.keys().copied().collect();
    let to = Ref::parse("git:9f1c2d3@1111aaaa:docs/list.md").unwrap();
    for (inputs, more) in [(vec![to], 1), (vec![], 0)] {
        let fields = TaskFields {
            inputs: Some(inputs),
            ..TaskFields::default()
        };
        world.run(&by(user), &redefine(task, fields));
        let refs: BTreeSet<_> = world.refs.keys().copied().collect();
        assert!(refs.is_superset(&old));
        assert_eq!(refs.len(), old.len() + more);
    }
}
