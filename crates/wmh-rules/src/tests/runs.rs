//! 実行の開始、報告、確定の試験。別の判定は、前の世界と入力から、あるはずの世界を作って比べる。

use std::{array, collections::BTreeSet, vec};

use super::{
    examples::refused,
    tasks::*,
    visibility::{Bits, bits, open},
    *,
};

pub fn run_of(world: &World, id: RunId) -> Run {
    match &world.objects[&id.into()] {
        Object::Run(own) => own.clone(),
        other => panic!("{other:?}"),
    }
}

fn report_of(world: &World, id: Obj) -> Report {
    match &world.objects[&id] {
        Object::Report(own) => own.clone(),
        other => panic!("{other:?}"),
    }
}

// ---- 別の判定 ----

/// 実行を始めるのを止める相手が、残っているか。表の行を直接見る。
fn waits(world: &World, id: TaskId) -> bool {
    let integrated = |on: TaskId, into: TextId| {
        let mut accepted = world.acceptances.values();
        let accepted = accepted.find(|(own, live)| *live && own.task == on);
        accepted.is_some_and(|(own, _)| {
            let placed = |listed: &(ArtifactId, Ver)| {
                let mut all = world.integrations.iter();
                all.any(|own| (own.0, own.1) == *listed && body(world, own.2) == body(world, into))
            };
            !own.artifacts.is_empty() && own.artifacts.iter().all(placed)
        })
    };
    let resolved = |id: QuestionId| match &world.objects[&id.into()] {
        Object::Question(own) => own.now.state == QuestionState::Resolved,
        other => panic!("{other:?}"),
    };
    let mut depends = world.dependencies.iter().filter(|own| own.0 == id);
    let mut waits = world.waits.values().filter(|(own, _)| own.task == id);
    depends.any(|(_, on, into)| match into {
        None => task(world, *on).now.state != TaskState::Done,
        Some(into) => !integrated(*on, *into),
    }) || waits.any(|(own, live)| *live && own.blocks && !own.on.is_some_and(resolved))
}

/// 動いている実行。
fn running(world: &World, id: TaskId) -> Vec<RunId> {
    let runs = world.objects.values().filter_map(|own| match own {
        Object::Run(own) if own.task == id && own.now.state == RunState::Running => Some(own.id),
        _ => None,
    });
    runs.collect()
}

/// 3章と5章の条件。`by` は、操作する、渡し方の決まりに合う人。
pub fn allowed(world: &World, request: &Request, op: &Op, by: ActorId) -> bool {
    let reader = reader_of(request);
    let shows = |obj: Obj| shown(world, obj, reader);
    let find = |id: TaskId| shows(id.into()).then(|| task(world, id));
    let find_run = |id: RunId| shows(id.into()).then(|| run_of(world, id));
    let begins = |own: &Task| {
        own.now.state == TaskState::InProgress
            && own.now.assignee == Some(by)
            && running(world, own.id).is_empty()
            && !waits(world, own.id)
    };
    let stands = |run: &Run| run.executor == by || task(world, run.task).now.assignee == Some(by);
    let same = |expect: Option<Rev>, now: Rev| expect.is_none_or(|own| own == now);
    // 作業は、操作した人が自分として行う
    request.decided_by.is_none_or(|own| own == by)
        && match op {
            Op::RunStart(own) => find(own.task)
                .is_some_and(|task| same(own.expect, task.now.held.rev) && begins(&task)),
            Op::RunReport(own) => {
                let told = |run: &Run| {
                    stands(run) && [RunState::Running, RunState::Unknown].contains(&run.now.state)
                };
                let on = match own.on {
                    Reported::Run(id) => {
                        find_run(id).is_some_and(|run| same(own.expect, run.now.rev) && told(&run))
                    }
                    Reported::Task(id) => find(id).is_some_and(|task| {
                        let known = running(world, id);
                        let known = known.first().map(|id| told(&run_of(world, *id)));
                        same(own.expect, task.now.held.rev) && known.unwrap_or(begins(&task))
                    }),
                };
                on && filled(&own.summary).is_some()
                    && filled(&own.body).is_some()
                    && own.artifacts.iter().all(|(id, at)| {
                        shows((*id).into()) && world.versions.contains(&((*id).into(), *at))
                    })
                    && own.derived_from.iter().all(|own| match own.to {
                        Ref::Wmh(obj, ..) => shows(obj),
                        _ => own.audience.is_some(),
                    })
            }
            Op::RunSettle(own) => find_run(own.run).is_some_and(|run| {
                let from = match own.to {
                    Settled::Unknown => RunState::Running,
                    _ => RunState::Unknown,
                };
                run.now.state == from
                    && filled(&own.reason).is_some()
                    && same(own.expect, run.now.rev)
                    && (stands(&run) || holds(world, by, Right::Plan, Node::Task(run.task)))
            }),
            other => panic!("{other:?}"),
        }
}

type Told = (Obj, EventKind, Option<Value>, Option<Value>);

/// 始めたばかりの実行の、あるはずの行。
pub fn begun(world: &World, id: RunId, on: TaskId, act: Act) -> Run {
    Run {
        id,
        task: on,
        task_version: task(world, on).now.version.now.unwrap(),
        executor: act.by,
        made: act,
        now: RunNow {
            state: RunState::Running,
            ended_at: None,
            rev: Rev(1),
        },
    }
}

/// 通った操作の、前と後を比べる。
pub fn check(
    world: &World,
    old: &World,
    request: &Request,
    op: &Op,
    outcome: &Outcome,
    seen: &mut BTreeSet<String>,
) {
    let act = outcome.act;
    let agent = world.actor(act.by).kind == ActorKind::Agent;
    let is_new = |obj: &Obj| !old.objects.contains_key(obj);
    let new: Vec<Obj> = world.objects.keys().copied().filter(is_new).collect();
    let made = |kind| new.iter().find(|obj| obj.kind == kind).copied();
    let run_state = |own| Some(Value::State(State::Run(own)));
    let task_state = |own| Some(Value::State(State::Task(own)));
    let mut expected = old.objects.clone();
    let mut events: Vec<Told> = Vec::new();

    // 実行と、その前の状態
    let (known, on) = match op {
        Op::RunStart(own) => (None, own.task),
        Op::RunSettle(own) => (Some(own.run), run_of(old, own.run).task),
        Op::RunReport(own) => match own.on {
            Reported::Run(id) => (Some(id), run_of(old, id).task),
            Reported::Task(id) => (running(old, id).first().copied(), id),
        },
        other => panic!("{other:?}"),
    };
    let mut run = match known {
        Some(id) => run_of(old, id),
        None => {
            let id = RunId(made(Kind::Run).unwrap().id);
            let to = run_state(RunState::Running);
            events.push((id.into(), EventKind::Created, None, to));
            begun(old, id, on, act)
        }
    };
    let was = run.now.state;
    let ends = match op {
        Op::RunStart(_) => None,
        Op::RunReport(own) => Some(RunState::from(own.result)),
        Op::RunSettle(own) => Some(own.to.into()),
        other => panic!("{other:?}"),
    };
    if let Some(to) = ends {
        run.now.state = to;
        run.now.ended_at = (to != RunState::Unknown).then_some(act.at);
        run.now.rev.0 += u32::from(known.is_some());
        events.push((run.id.into(), EventKind::Run, run_state(was), run_state(to)));
    }
    let mut own = task(old, on);
    own.now.held.rev.0 += 1;
    let mut order = vec![Obj::from(run.id), on.into()];
    let mut warned = Vec::new();
    let mut texts: Vec<(Field, String)> = Vec::new();

    if let Op::RunReport(told) = op {
        let obj = made(Kind::Report).unwrap();
        order.insert(1, obj);
        let new = report_of(world, obj);
        // WMH-2、18：受入待ちになるのは、作業中で、ほかに動いている実行がないときの成功だけ
        let busy = running(old, on).iter().any(|id| *id != run.id);
        let free = own.now.state == TaskState::InProgress && !busy;
        let reviewed = told.result == Ending::Succeeded && free;
        let state = [ReportState::Recorded, ReportState::Pending][usize::from(reviewed)];
        // WMH-26、33：値
        let both = |a: Bits, b: Bits| -> Bits { array::from_fn(|at| a[at] && b[at]) };
        let value = |obj: Obj| bits(old.objects[&obj].audience().unwrap());
        let given = bits(&Audience {
            ai: told.ai.clone().unwrap_or(open()),
            external: told.external.unwrap_or(External::None),
        });
        let mut closed = both(given, value(on.into()));
        for origin in &told.derived_from {
            closed = both(closed, origin.audience.as_ref().map_or([true; 6], bits));
            if let Ref::Wmh(obj, ..) = origin.to {
                closed = both(closed, value(obj));
            }
        }
        if let (true, Conversation::Value(ai)) = (agent, &request.conversation) {
            let (ai, external) = (ai.clone(), External::Public);
            closed = both(closed, bits(&Audience { ai, external }));
        }
        assert_eq!(bits(&new.now.audience), closed, "{op:?}");
        let mut listed: Vec<(ArtifactId, Ver)> = Vec::new();
        for own in &told.artifacts {
            listed.extend((!listed.contains(own)).then_some(*own));
        }
        let expected_report = Report {
            id: ReportId(obj.id),
            task: on,
            task_version: run.task_version,
            run: run.id,
            executor: run.executor,
            result: told.result.into(),
            artifacts: listed,
            corrects: None,
            made: act,
            now: ReportNow {
                state,
                corrected_by: None,
                rev: Rev(1),
                audience: new.now.audience.clone(),
            },
            ..new.clone()
        };
        expected.insert(obj, Object::Report(expected_report));
        let to = Some(Value::State(State::Report(state)));
        events.push((obj, EventKind::Created, None, to));
        for (field, text, id) in [
            (Field::Summary, Some(&told.summary), Some(new.summary)),
            (Field::Body, Some(&told.body), Some(new.body)),
            (Field::Checked, told.checked.as_ref(), new.checked),
            (Field::Unchecked, told.unchecked.as_ref(), new.unchecked),
        ] {
            let text = text.and_then(|text| filled(text));
            assert_eq!(id.map(|id| body(world, id)), text);
            texts.extend(text.map(|text| (field, text)));
        }
        if reviewed {
            let [from, to] = [TaskState::InProgress, TaskState::InReview].map(task_state);
            events.push((on.into(), EventKind::State, from, to));
            (own.now.state, own.now.in_review) = (TaskState::InReview, Some(ReportId(obj.id)));
        }
        let old_version = own.now.version.now != Some(run.task_version);
        for (code, happened) in [
            (WarningCode::StricterApplied, closed != given),
            (WarningCode::OlderVersion, old_version),
        ] {
            let obj = Some((obj, None));
            warned.extend(happened.then_some(Warning { code, obj }));
        }
        let origins = world.refs.values().filter(|own| own.0 == obj);
        let origins = origins.filter(|own| own.1 == Role::DerivedFrom);
        assert_eq!(origins.count(), told.derived_from.len());
        let late = was == RunState::Unknown;
        for (name, happened) in [
            ("始めて報告する", known.is_none()),
            ("受入待ちに進む", reviewed),
            ("遅れて受入待ちに進む", reviewed && late),
            ("中止の後に報告する", own.now.state == TaskState::Cancelled),
            ("ほかの実行の間に報告する", busy),
            (
                "前の担当が報告する",
                run.executor == act.by && own.now.assignee != Some(act.by),
            ),
            ("替わった担当が報告する", run.executor != act.by),
            ("古い版で報告する", old_version),
        ] {
            seen.extend(happened.then(|| name.into()));
        }
    }
    if let Op::RunSettle(told) = op {
        texts.push((Field::Reason, told.reason.clone()));
        let name = [
            ("不明を確定する", RunState::Unknown),
            ("不明にする", RunState::Running),
        ];
        seen.extend(
            name.iter()
                .filter(|own| own.1 == was)
                .map(|own| own.0.into()),
        );
    }

    // WMH-13：変わるのはこれだけ
    let version = own.now.version.now;
    let run_obj = Obj::from(run.id);
    expected.insert(run_obj, Object::Run(run));
    expected.insert(on.into(), Object::Task(own));
    assert_eq!(world.objects, expected, "{op:?}");
    assert_eq!(world.task_versions, old.task_versions);
    assert_eq!(world.acceptances, old.acceptances);
    assert_eq!(
        (&world.dependencies, &world.waits),
        (&old.dependencies, &old.waits)
    );
    assert_eq!(
        (&world.handed, &world.entrusted),
        (&old.handed, &old.entrusted)
    );

    // 返すのは、実行、報告、Taskの順
    let items = outcome.items.iter();
    let items = items.map(|own| (own.obj, own.rev, own.version, own.made));
    let order = order.into_iter().map(|obj| {
        let own = &world.objects[&obj];
        (obj, own.rev(), flow::version_of(own), is_new(&obj))
    });
    assert_eq!(items.collect::<Vec<_>>(), order.collect::<Vec<_>>());
    assert_eq!((&outcome.warnings, outcome.grant), (&warned, None));

    // 履歴。理由は、確定した実行にだけ付く
    let mut reason = None;
    let mut written = Vec::new();
    for change in &outcome.changes {
        match change {
            Change::Text(own) if own.field == Field::Reference => {}
            Change::Text(own) => {
                let apart = own.field == Field::Reason;
                assert_eq!(own.audience.is_some(), apart && agent);
                assert_eq!(own.of == run_obj, apart);
                reason = reason.or(apart.then_some(own.id));
                written.push((own.field, own.body.clone()));
            }
            Change::Add(Fixed::Proxy(_)) => panic!("代理の記録がある"),
            _ => {}
        }
    }
    assert_eq!(written, texts);
    let mut happened = Vec::new();
    for change in &outcome.changes {
        let Change::Event(own) = change else { continue };
        assert_eq!(own.version, version.filter(|_| own.obj.kind == Kind::Task));
        let settled = own.kind == EventKind::Run;
        assert_eq!((own.field, own.reason), (None, reason.filter(|_| settled)));
        happened.push((own.obj, own.kind, own.from.clone(), own.to.clone()));
    }
    assert_eq!(happened, events, "{op:?}");
    let target = match op {
        Op::RunReport(_) => made(Kind::Report).unwrap(),
        _ => run_obj,
    };
    let source = act.source.map(|id| (world.refs[&id].0, world.refs[&id].1));
    assert_eq!(
        source,
        request.source.as_ref().map(|_| (target, Role::Source))
    );
}

// ---- 場面 ----

pub fn start(task: TaskId) -> Op {
    Op::RunStart(TaskStep { task, expect: None })
}

pub fn told(on: Reported, result: Ending) -> RunReport {
    RunReport {
        on,
        expect: None,
        result,
        summary: "要点".into(),
        body: "本文".into(),
        checked: None,
        unchecked: None,
        artifacts: vec![],
        ai: None,
        external: None,
        derived_from: vec![],
    }
}

fn report(run: RunId, result: Ending) -> Op {
    Op::RunReport(told(Reported::Run(run), result))
}

fn report_task(task: TaskId, result: Ending) -> Op {
    Op::RunReport(told(Reported::Task(task), result))
}

fn settle(run: RunId, to: Settled) -> Op {
    Op::RunSettle(RunSettle {
        run,
        expect: None,
        to,
        reason: "理由".into(),
    })
}

fn state(world: &World, task: TaskId) -> TaskState {
    self::task(world, task).now.state
}

/// 報告した実行、報告、Taskの状態。
fn end(world: &mut World, who: ActorId, op: &Op) -> (RunState, ReportState, TaskState) {
    let outcome = world.run(&by(who), op);
    let [run, report, task] = [0, 1, 2].map(|at| outcome.items[at].state);
    match (run, report, task) {
        (State::Run(run), State::Report(report), State::Task(task)) => (run, report, task),
        other => panic!("{other:?}"),
    }
}

/// `contracts/wmh-io/examples` の `run-start`、`run-report`、`run-settle`、`task-add.start` の返す形。
#[test]
fn answers_look_like_the_examples() {
    let (mut world, [user, _, _, worker, _]) = team_of_five();
    let rows = |outcome: &Outcome| {
        let row = |own: &Item| {
            let version = own.version.map(Ver::number);
            (
                own.obj.kind.name(),
                own.state.name(),
                version,
                own.rev.0,
                own.made,
            )
        };
        outcome.items.iter().map(row).collect::<Vec<_>>()
    };
    let task = world.put_fixed_task(user, Some(worker), TaskState::InProgress);

    let outcome = world.run(&by(worker), &start(task));
    let run = RunId(outcome.items[0].obj.id);
    assert_eq!(
        rows(&outcome),
        [
            ("run", "running", None, 1, true),
            ("task", "in_progress", Some(1), 2, false)
        ]
    );
    for (op, run_state, report_state, task_state) in [
        (
            report(run, Ending::Succeeded),
            "succeeded",
            "pending",
            "in_review",
        ),
        (
            report(run, Ending::Failed),
            "failed",
            "recorded",
            "in_progress",
        ),
    ] {
        assert_eq!(
            rows(&world.clone().run(&by(worker), &op)),
            [
                ("run", run_state, None, 2, false),
                ("report", report_state, None, 1, true),
                ("task", task_state, Some(1), 3, false)
            ]
        );
    }
    assert_eq!(
        rows(&world.run(&by(user), &settle(run, Settled::Unknown))),
        [
            ("run", "unknown", None, 2, false),
            ("task", "in_progress", Some(1), 3, false)
        ]
    );
    let add = TaskAdd {
        assignee: Some(user),
        start: true,
        ..whole(user)
    };
    assert_eq!(
        rows(&world.run(&by(user), &Op::TaskAdd(add))),
        [
            ("task", "in_progress", Some(1), 1, true),
            ("run", "running", None, 1, true)
        ]
    );

    // run-start.waiting
    let other = world.put_fixed_task(user, None, TaskState::Ready);
    let question = world.put_question(worker, user, &[]);
    world.put_dependency(task, other, true);
    world.put_wait(task, Some(question), true);
    let reject = refused(world.decide(&by(worker), &start(task)));
    assert_eq!((reject.code(), reject.rule()), (Code::Blocked, Some(15)));
    assert_eq!((reject.missing(), reject.next()), (vec![], &[] as &[Next]));
    let refs = [(other.into(), None), (question.into(), None)];
    assert_eq!(reject.refs, refs);
}

/// WMH-18、19：始められるのは、作業中で、動いている実行のないTaskの、担当だけ。
#[test]
fn wmh_18_19_one_run_at_a_time_in_progress() {
    for from in TaskState::ALL.iter().copied() {
        let (mut world, [user, _, _, worker, _]) = team_of_five();
        let task = world.put_fixed_task(user, Some(worker), from);
        // Taskを指した報告も、同じ条件で始める
        for op in [start(task), report_task(task, Ending::Succeeded)] {
            let got = world.decide(&by(worker), &op);
            match from {
                TaskState::InProgress => assert!(got.is_ok(), "{got:?}"),
                _ => assert_eq!(why(got), (Reason::WrongState, vec![])),
            }
            // 決定権者でも、担当でなければ行えない
            assert_eq!(why(world.decide(&by(user), &op)).0, Reason::NotAssignee);
        }
    }
    let (mut world, [user, _, _, worker, _]) = team_of_five();
    let task = world.put_fixed_task(user, Some(worker), TaskState::InProgress);
    let outcome = world.run(&by(worker), &start(task));
    let run = outcome.items[0].obj;
    let own = run_of(&world, RunId(run.id));
    assert_eq!((own.executor, own.task), (worker, task));
    let reject = refused(world.decide(&by(worker), &start(task)));
    assert_eq!(
        (reject.reason, reject.rule()),
        (Reason::AlreadyRunning, Some(19))
    );
    assert_eq!(reject.next(), [Next::RunReport, Next::RunSettle]);
    assert_eq!(reject.refs, [(run, None)]);
}

/// WMH-15、17：待つ相手がいれば始められない。読めない相手は示さず、止めない理由では断らない。
#[test]
fn wmh_15_a_run_waits() {
    let (mut world, [user, _, _, worker, _]) = team_of_five();
    let task = world.put_fixed_task(user, Some(worker), TaskState::InProgress);
    let tries = |world: &mut World| {
        // Taskを指した報告でも、待つことは飛ばせない
        let [one, other] = [start(task), report_task(task, Ending::Failed)]
            .map(|op| world.decide(&by(worker), &op).map(|_| ()));
        match (one, other) {
            (Ok(()), Ok(())) => None,
            (Err(Stop::Reject(one)), Err(Stop::Reject(other))) => {
                assert_eq!(one, other);
                let refs = one.refs.iter().map(|own| own.0);
                Some((one.reason, refs.collect::<Vec<_>>()))
            }
            other => panic!("{other:?}"),
        }
    };
    world.put_wait(task, None, false);
    assert_eq!(tries(&mut world), None);

    let mut outside = world.clone();
    outside.put_wait(task, None, true);
    let waiting = Reason::StillWaiting;
    assert_eq!(tries(&mut outside), Some((waiting, vec![])));

    let on = world.put_fixed_task(user, Some(user), TaskState::InReview);
    world.put_dependency(task, on, true);
    assert_eq!(tries(&mut world), Some((waiting, vec![on.into()])));
    let mut hidden = world.clone();
    let own = hidden.objects.get_mut(&on.into()).unwrap();
    own.audience_mut().unwrap().ai = deny("codex");
    assert_eq!(tries(&mut hidden), Some((waiting, vec![])));

    // 取り込むものがなければ、待っても解けないことを示す。読めない相手なら、待つとだけ示す
    let (_, own, artifact) = world.put_report(on, user, &[]);
    let mut empty = world.clone();
    empty.put_accepted(on, own, &[]);
    let nothing = Reason::NothingToIntegrate;
    assert_eq!(tries(&mut empty), Some((nothing, vec![on.into()])));
    let on_empty = empty.objects.get_mut(&on.into()).unwrap();
    on_empty.audience_mut().unwrap().ai = deny("codex");
    assert_eq!(tries(&mut empty), Some((waiting, vec![])));

    world.put_accepted(on, own, &[artifact]);
    world.put_integrated(artifact, "題");
    assert_eq!(tries(&mut world), None);
}

/// 3章「実行と報告」：成功だけが受入待ちに進む。Taskを指せば、動いている実行に報告する。
#[test]
fn wmh_2_18_only_a_success_goes_to_review() {
    use ReportState::*;
    for (result, run_state, report_state, task_state) in [
        (
            Ending::Succeeded,
            RunState::Succeeded,
            Pending,
            TaskState::InReview,
        ),
        (
            Ending::Failed,
            RunState::Failed,
            Recorded,
            TaskState::InProgress,
        ),
        (
            Ending::Interrupted,
            RunState::Interrupted,
            Recorded,
            TaskState::InProgress,
        ),
    ] {
        let (mut world, [user, _, _, worker, _]) = team_of_five();
        let task = world.put_fixed_task(user, Some(worker), TaskState::InProgress);
        let expected = (run_state, report_state, task_state);
        // 始めていなければ、開始と報告を一度に行う。どちらの記録も残る
        let mut fresh = world.clone();
        let outcome = fresh.run(&by(worker), &report_task(task, result));
        let made: Vec<_> = outcome.items.iter().map(|own| own.made).collect();
        assert_eq!(made, [true, true, false]);
        let own = run_of(&fresh, RunId(outcome.items[0].obj.id));
        assert_eq!((own.now.state, own.now.rev), (run_state, Rev(1)));
        assert_eq!(state(&fresh, task), task_state);
        let turns = outcome.changes.iter().filter_map(|change| match change {
            Change::Event(own) if own.obj.kind == Kind::Run => Some(own.to.clone()),
            _ => None,
        });
        let states = [RunState::Running, run_state];
        assert!(turns.eq(states.map(|own| Some(Value::State(State::Run(own))))));

        let run = world.put_running(task, worker);
        for op in [report(run, result), report_task(task, result)] {
            let mut world = world.clone();
            assert_eq!(end(&mut world, worker, &op), expected);
            assert_eq!(run_of(&world, run).now.state, run_state);
            // 結果の決まった実行には、もう報告できない
            let again = why(world.decide(&by(worker), &report(run, result)));
            assert_eq!(again, (Reason::WrongState, vec![]));
        }
    }
}

/// 3章「実行と報告」：遅れた報告は、作業中で、ほかに動いている実行がなければ、普通の報告と同じ。
#[test]
fn wmh_2_18_a_late_report_moves_only_a_free_task() {
    use TaskState::*;
    let (mut world, [user, _, _, worker, _]) = team_of_five();
    let task = world.put_fixed_task(user, Some(worker), InProgress);
    let late = world.put_running(task, worker);
    world.run(&by(user), &settle(late, Settled::Unknown));
    let success = report(late, Ending::Succeeded);
    let kept = |task| (RunState::Succeeded, ReportState::Recorded, task);

    let mut free = world.clone();
    let reviewed = (RunState::Succeeded, ReportState::Pending, InReview);
    assert_eq!(end(&mut free, worker, &success), reviewed);
    let mut failed = world.clone();
    let expected = (RunState::Failed, ReportState::Recorded, InProgress);
    assert_eq!(
        end(&mut failed, worker, &report(late, Ending::Failed)),
        expected
    );

    // 次の実行が動いている
    let mut busy = world.clone();
    let next = RunId(busy.run(&by(worker), &start(task)).items[0].obj.id);
    assert_eq!(end(&mut busy, worker, &success), kept(InProgress));
    assert_eq!(run_of(&busy, next).now.state, RunState::Running);
    // 残った実行は、普通に受入待ちへ進める
    assert_eq!(
        end(&mut busy, worker, &report(next, Ending::Succeeded)),
        reviewed
    );
    // もう受入待ちなら、その報告が受入待ちのまま
    let mut waiting = world.clone();
    waiting.run(&by(worker), &report_task(task, Ending::Succeeded));
    let first = self::task(&waiting, task).now.in_review;
    assert_eq!(end(&mut waiting, worker, &success), kept(InReview));
    assert_eq!(self::task(&waiting, task).now.in_review, first);

    // 中止した後、担当を外した後
    let mut gone = world.clone();
    let cancel = TaskCancel {
        task,
        expect: None,
        reason: "理由".into(),
        keep: vec![],
        end_runs: false,
    };
    gone.run(&by(user), &Op::TaskCancel(cancel));
    assert_eq!(end(&mut gone, worker, &success), kept(Cancelled));
    world.run(&by(user), &assign(task, None));
    assert_eq!(end(&mut world, worker, &success), kept(Ready));
}

/// 3章の表：担当が替わっても、始めた人が報告できる。新しい担当も報告でき、実行した人は変わらない。
#[test]
fn wmh_13_a_run_keeps_its_executor() {
    let (mut world, [user, other, lead, worker, _]) = team_of_five();
    let task = world.put_fixed_task(user, Some(worker), TaskState::InProgress);
    let run = world.put_running(task, worker);
    world.run(&by(user), &assign(task, Some(lead)));
    for op in [
        report(run, Ending::Succeeded),
        report_task(task, Ending::Succeeded),
    ] {
        for who in [worker, lead] {
            let mut world = world.clone();
            let outcome = world.run(&by(who), &op);
            let own = report_of(&world, outcome.items[1].obj);
            assert_eq!((own.executor, own.made.by, own.run), (worker, who, run));
            assert_eq!(state(&world, task), TaskState::InReview);
        }
        for who in [user, other] {
            assert_eq!(why(world.decide(&by(who), &op)).0, Reason::NotExecutor);
        }
    }
    // 前の担当は、次の実行を始められない
    world.run(&by(worker), &report(run, Ending::Failed));
    let got = world.decide(&by(worker), &start(task));
    assert_eq!(why(got), (Reason::NotAssignee, vec![]));
}

/// WMH-18：`running` は `unknown` に、`unknown` は `failed` か `interrupted` にだけ決められる。
#[test]
fn wmh_18_what_can_be_settled() {
    let (mut world, [user, other, lead, worker, _]) = team_of_five();
    let task = world.put_fixed_task(user, Some(worker), TaskState::InProgress);
    let run = world.put_running(task, worker);
    let wrong = (Reason::WrongState, vec![]);
    for to in [Settled::Failed, Settled::Interrupted] {
        assert_eq!(why(world.decide(&by(user), &settle(run, to))), wrong);
    }
    world.run(&by(user), &assign(task, Some(lead)));
    // 実行した本人、担当、`plan` を持つ人
    for who in [user, lead, worker] {
        let mut world = world.clone();
        world.run(&by(who), &settle(run, Settled::Unknown));
        assert_eq!(run_of(&world, run).now.ended_at, None);
        for to in [Settled::Failed, Settled::Interrupted] {
            let mut world = world.clone();
            world.run(&by(who), &settle(run, to));
            let own = run_of(&world, run).now;
            assert_eq!((own.state, own.ended_at), (to.into(), Some(Time(1))));
            // 結果が決まったら、もう変えられない
            for op in [
                settle(run, Settled::Unknown),
                settle(run, to),
                report(run, Ending::Succeeded),
            ] {
                assert_eq!(why(world.decide(&by(worker), &op)), wrong, "{op:?}");
            }
        }
        assert_eq!(
            why(world.decide(&by(who), &settle(run, Settled::Unknown))),
            wrong
        );
        // 終わったものとして扱うので、次の実行を始められる
        world.run(&by(lead), &start(task));
    }
    let got = world.decide(&by(other), &settle(run, Settled::Unknown));
    assert_eq!(why(got), (Reason::NotEntrusted, vec![]));

    let mut quiet = settle(run, Settled::Unknown);
    let Op::RunSettle(own) = &mut quiet else {
        panic!()
    };
    own.reason = " ".into();
    let reject = refused(world.decide(&by(user), &quiet));
    assert_eq!(reject.missing(), [Input::Reason]);
}

/// WMH-13：実行と報告には、始めた時の版が残る。今の版が進んでいれば知らせる。
#[test]
fn wmh_13_a_report_keeps_the_version_of_its_run() {
    let (mut world, [user, _, _, worker, _]) = team_of_five();
    let task = world.put_fixed_task(user, Some(worker), TaskState::InProgress);
    let run = RunId(world.run(&by(worker), &start(task)).items[0].obj.id);
    let scope = TaskFields {
        scope: Some("範囲".into()),
        ..TaskFields::default()
    };
    world.run(&by(user), &redefine(task, scope));
    let outcome = world.run(&by(worker), &report(run, Ending::Failed));
    let old = outcome.items[1].obj;
    let warning = Warning {
        code: WarningCode::OlderVersion,
        obj: Some((old, None)),
    };
    assert_eq!(outcome.warnings, [warning]);
    let outcome = world.run(&by(worker), &report_task(task, Ending::Failed));
    assert_eq!(outcome.warnings, []);
    let versions = [old, outcome.items[1].obj].map(|id| {
        let own = report_of(&world, id);
        assert_eq!(run_of(&world, own.run).task_version, own.task_version);
        own.task_version.number()
    });
    assert_eq!(versions, [1, 2]);
}

/// WMH-26、33：報告の値は、指定、Task、元、会話の値の、最も厳しいもの。
#[test]
fn wmh_26_33_a_report_is_as_closed_as_what_it_tells() {
    let (mut world, [user, _, _, worker, _]) = team_of_five();
    let task = world.put_fixed_task(user, Some(worker), TaskState::InProgress);
    let run = world.put_running(task, worker);
    let secret = world.put_doc(user);
    for obj in [task.into(), secret.into()] {
        let own = world.objects.get_mut(&obj).unwrap();
        let name = if obj.kind == Kind::Task { "a" } else { "b" };
        own.audience_mut().unwrap().ai = deny(name);
    }
    let mut request = by(worker);
    request.given.reader_arg = Some(Reader::Ai(provider("claude")));
    request.conversation = Conversation::Value(deny("c"));
    let to = Ref::Wmh(secret.into(), None, None);
    let op = Op::RunReport(RunReport {
        ai: Some(deny("d")),
        external: Some(External::Public),
        derived_from: vec![Origin { to, audience: None }],
        ..told(Reported::Run(run), Ending::Failed)
    });
    let before = world.objects[&task.into()].audience().cloned();
    let outcome = world.run(&request, &op);
    let obj = outcome.items[1].obj;
    let all = ["a", "b", "c", "d"].map(|name| (provider(name), Permission::Deny));
    let expected = Audience {
        ai: Ai::new(Permission::Allow, all.into()),
        external: External::None,
    };
    assert_eq!(world.objects[&obj].audience(), Some(&expected));
    let warning = Warning {
        code: WarningCode::StricterApplied,
        obj: Some((obj, None)),
    };
    assert_eq!(outcome.warnings, [warning]);
    // Taskの値は変わらない。後から元を厳しくすれば、報告にも伝わる
    assert_eq!(world.objects[&task.into()].audience().cloned(), before);
    assert_eq!(world.derived(secret.into()).unwrap(), [obj]);
    assert_eq!(world.derived(task.into()).unwrap(), [obj]);

    request.conversation = Conversation::Unreadable;
    let got = world.decide(&request, &report_task(task, Ending::Failed));
    assert_eq!(why(got).0, Reason::ConversationUnreadable);
}

/// WMH-17：報告に挙げる成果物は、読む相手に送れて、その版があるものだけ。
#[test]
fn wmh_17_a_report_lists_what_can_be_read() {
    let (mut world, [user, _, _, worker, _]) = team_of_five();
    let task = world.put_fixed_task(user, Some(worker), TaskState::InProgress);
    let run = world.put_running(task, worker);
    let [open, closed] = [0; 2].map(|_| world.put_artifact(user, &[], None));
    let own = world.objects.get_mut(&closed.into()).unwrap();
    own.audience_mut().unwrap().ai = deny("codex");
    let version = |number| Ver::new(number).unwrap();
    let list = |artifacts: &[(ArtifactId, u32)]| {
        let artifacts = artifacts.iter().map(|own| (own.0, version(own.1)));
        Op::RunReport(RunReport {
            artifacts: artifacts.collect(),
            ..told(Reported::Run(run), Ending::Succeeded)
        })
    };
    let missing = ArtifactId(Ulid::from_bits(5));
    for (id, number, reason) in [
        (open, 2, Reason::NotFound),
        (missing, 1, Reason::NotFound),
        (closed, 1, Reason::Withheld),
        (closed, 2, Reason::Withheld),
    ] {
        let got = world.decide(&by(worker), &list(&[(open, 1), (id, number)]));
        assert_eq!(why(got), (reason, vec![id.into()]));
    }
    // 同じ版を二度挙げても、一度だけ残る
    let outcome = world.run(&by(worker), &list(&[(open, 1), (open, 1)]));
    let own = report_of(&world, outcome.items[1].obj);
    assert_eq!(own.artifacts, [(open, version(1))]);
}

/// WMH-23、25：実行は判断ではない。代理では記録できず、自動処理は、自分の担当なら行える。
#[test]
fn wmh_23_25_runs_are_facts_not_judgements() {
    let (mut world, [user, _, _, worker, automation]) = team_of_five();
    let task = world.put_fixed_task(user, Some(automation), TaskState::InProgress);
    let run = RunId(world.run(&by(automation), &start(task)).items[0].obj.id);
    let mut settled = world.clone();
    settled.run(&by(automation), &settle(run, Settled::Unknown));
    settled.run(&by(automation), &settle(run, Settled::Failed));
    let theirs = world.put_fixed_task(user, Some(user), TaskState::InProgress);
    let mine = world.put_running(theirs, user);
    for op in [
        start(theirs),
        report(mine, Ending::Failed),
        report_task(theirs, Ending::Failed),
        settle(mine, Settled::Unknown),
    ] {
        let got = world.decide(&proxy(worker, user), &op);
        assert_eq!(why(got), (Reason::ProxyNotAllowed, vec![]), "{op:?}");
    }
    world.run(&by(automation), &report(run, Ending::Succeeded));
    assert_eq!(state(&world, task), TaskState::InReview);
}

/// 3章の `task add --start`：判断は判断した人、実行は操作した人。省いた手順の記録も残る。
#[test]
fn wmh_18_a_small_task_starts_at_once() {
    let (mut world, [user, other, _, worker, automation]) = team_of_five();
    let begin = |requester, assignee| {
        Op::TaskAdd(TaskAdd {
            assignee,
            start: true,
            ..whole(requester)
        })
    };
    // 担当を省けば、操作した人が引き受ける
    for (request, who, requester, assignee) in [
        (by(user), user, user, None),
        (by(worker), worker, worker, Some(worker)),
        (proxy(worker, user), worker, user, None),
    ] {
        let outcome = world.run(&request, &begin(requester, assignee));
        let [task, run] = [0, 1].map(|at| outcome.items[at].obj);
        let own = self::task(&world, TaskId(task.id));
        assert_eq!(own.now.assignee, Some(who));
        assert_eq!(own.now.state, TaskState::InProgress);
        assert_eq!(run_of(&world, RunId(run.id)).executor, who);
        let kinds = outcome.changes.iter().filter_map(|change| match change {
            Change::Event(own) => Some((own.kind, own.obj)),
            _ => None,
        });
        use EventKind::*;
        let steps = [Created, Assignment, Version, State, State].map(|kind| (kind, task));
        let kinds: Vec<_> = kinds.collect();
        assert_eq!(kinds.len(), 6);
        assert!(
            steps
                .iter()
                .chain(&[(Created, run)])
                .all(|own| kinds.contains(own))
        );
        // 代理の記録は、依頼の判断の一つだけ
        let noted = outcome.changes.iter().filter_map(|change| match change {
            Change::Add(Fixed::Proxy(own)) => Some((own.obj, own.decision)),
            _ => None,
        });
        assert!(noted.eq((who != requester).then_some((task, Decision::Ready))));
    }
    for (request, op, reason) in [
        (by(user), begin(user, Some(worker)), Reason::NotAssignee),
        (
            proxy(worker, user),
            begin(user, Some(user)),
            Reason::NotAssignee,
        ),
        (by(user), begin(other, None), Reason::NotEntrusted),
        (
            by(automation),
            begin(user, None),
            Reason::AutomationCannotDecide,
        ),
    ] {
        assert_eq!(why(world.decide(&request, &op)).0, reason, "{op:?}");
    }
    let bare = TaskAdd {
        start: true,
        ..draft()
    };
    let reject = refused(world.decide(&by(user), &Op::TaskAdd(bare)));
    assert_eq!(reject.missing(), [Input::Purpose, Input::Conditions]);
}

/// WMH-11：読んだ後に、指した相手が変わっていたら断る。
#[test]
fn wmh_11_the_named_target_has_not_changed() {
    let (mut world, [user, ..]) = team_of_five();
    let task = world.put_fixed_task(user, Some(user), TaskState::InProgress);
    let run = world.put_running(task, user);
    // 実行と作業の更新番号を違う数にする
    let title = TaskEdit {
        title: Some("別".into()),
        ..edit(task)
    };
    world.run(&by(user), &Op::TaskEdit(title));
    for (on, obj, now) in [
        (Reported::Run(run), Obj::from(run), 1),
        (Reported::Task(task), task.into(), 2),
    ] {
        for expect in [1, 2] {
            let op = Op::RunReport(RunReport {
                expect: Some(Rev(expect)),
                ..told(on, Ending::Failed)
            });
            let got = world.decide(&by(user), &op);
            match expect == now {
                true => assert!(got.is_ok()),
                false => assert_eq!(why(got), (Reason::Changed { now: Rev(now) }, vec![obj])),
            }
        }
    }
}
