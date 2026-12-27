//! 規則の試験と同じ無作為の操作の列を、メモリの世界と実際のDBの両方に流し、答えと状態が同じに
//! なることを確かめる。

use std::collections::{BTreeMap, BTreeSet};

use proptest::collection::vec as many;
use wmh_rules::change::{Change, Event, EventKind, State, Value};
use wmh_rules::ids::{
    ArtifactId, DocId, GoalId, QuestionId, ReportId, Rev, RunId, TaskId, TextId, Ulid, Ver,
};
use wmh_rules::refs::{Kind, Obj, Ref};
use wmh_rules::rows::{
    ActorKind, AnswerKind, Assessed, Availability, DocState, End, Fixed, Handed, Node, Object,
    QuestionKind, ReportState, Right, Role, Row, RunState, TaskState,
};
use wmh_rules::{
    Ai, Conversation, CriterionInput, DependKind, Ending, GoalAchieve, GoalAdd, GoalAssess,
    GoalEdit, GoalFields, GoalRequire, GoalStep, GoalTurn, GrantGive, GrantRevoke, GrantTakeOver,
    Op, Origin, Permission, Power, ProjectAdd, Reader, Reported, Request, RunReport, RunSettle,
    Settled, TaskAccept, TaskAdd, TaskCancel, TaskCorrect, TaskDepend, TaskEdit, TaskFields,
    TaskReopen, TaskReturn, TaskStep, TaskWait, View, Visibility, WaitKind, WaitStep, audience_of,
};
use wmh_rules::{
    ArtifactAdd, ArtifactContent, ArtifactIntegrated, ArtifactVersionAdd, ReportedArtifact,
};
use wmh_rules::{
    ConcludeItem, ConclusionInput, OptionInput, QuestionAnswer, QuestionAsk, QuestionConclude,
    QuestionDefer, QuestionDraft, QuestionEdit, QuestionTurn,
};
use wmh_rules::{
    DocAdd, DocRevise, LinkRole, LinkStep, ProxyReview, ReviewAction, ReviewItem, TEXT_COLUMNS,
};
use wmh_store::{Position, Shown, StoreError};

mod both;

use both::desk::{Desk, accept, hand_in_result};
use both::world::{
    World, add_project, by, close_only, deny, dice, fixed, from, provider, proxy, read, read_all,
    read_only_artifacts, read_only_docs, read_only_goals, read_only_questions, read_only_reviews,
    read_only_visibility, read_whole, rescope,
};
use both::{Both, scenes};

/// 権利と許可を渡し、それぞれを取り消す
fn hand_and_end(both: &mut Both) {
    let (admin, on) = (by(both.world.actors[0]), both.world.nodes[4]);
    for power in [Power::Right(Right::Accept), Power::OwnResults] {
        let give = GrantGive {
            on,
            expect: None,
            power,
            to: both.world.actors[2],
            may_delegate: false,
            on_behalf_of: None,
        };
        both.step(&admin, &Op::GrantGive(give)).unwrap();
        let revoke = GrantRevoke {
            grant: *both.world.handed.last_key_value().unwrap().0,
            expect: None,
            reason: Some("架空の理由".into()),
        };
        both.step(&admin, &Op::GrantRevoke(revoke)).unwrap();
    }
}

/// 人の操作の多くを、自分の端末からのものにする。AIに渡す環境では、人は何も変えられないので（WMH-40）、短い列では、
/// まれな場面に届かなくなる
fn at_own_terminal(request: &mut Request, dice: &[u8], world: &World) {
    let given = &mut request.given;
    let who = given.actor_env.or(given.actor_arg);
    let person = who.is_some_and(|own| {
        world.actors.contains(&own) && world.actor(own).kind == ActorKind::Person
    });
    let sum: usize = dice.iter().map(|die| usize::from(*die)).sum();
    if person && given.reader_env != Some(Reader::Human) && !sum.is_multiple_of(4) {
        given.reader_env = None;
    }
}

#[test]
fn the_database_answers_like_the_world_in_memory() {
    const THREADS: usize = 8;
    let all = fixed(many(dice(), 30), 6 * THREADS);
    let seen: Vec<BTreeSet<String>> = std::thread::scope(|scope| {
        let parts = all.chunks(6).enumerate().map(|(part, sequences)| {
            scope.spawn(move || {
                let mut seen = BTreeSet::new();
                for (at, steps) in sequences.iter().enumerate() {
                    let name = format!("same-{part}-{at}");
                    // 半分は、権利を任せられる対象のある世界
                    let mut both = match at % 2 {
                        0 => Both::with_nodes(&name),
                        _ => Both::team(&name),
                    };
                    // 無作為の列ではまれにしか起きない取り消しを、必ず通る列を混ぜる
                    if at % 4 == 0 {
                        hand_and_end(&mut both);
                    }
                    for dice in steps {
                        let (mut request, op) = read(dice, &both.world);
                        at_own_terminal(&mut request, dice, &both.world);
                        let name = match both.step(&request, &op) {
                            Ok(()) => format!("{op:?}").split('(').next().unwrap().into(),
                            Err(reason) => reason,
                        };
                        seen.insert(name);
                    }
                    both.compare();
                    for (own, live) in both.world.handed.values() {
                        let name = match own {
                            Handed::Grant(_) => "EndedGrant",
                            Handed::Permit(_) => "EndedPermit",
                        };
                        seen.extend((!live).then(|| name.into()));
                    }
                    let entrusted = !both.world.entrusted.is_empty();
                    seen.extend(entrusted.then(|| "Entrusted".into()));
                }
                seen
            })
        });
        let parts: Vec<_> = parts.collect();
        parts.into_iter().map(|own| own.join().unwrap()).collect()
    });
    // 空振りでないこと。どの操作も通り、多くの理由で断られている
    let seen: BTreeSet<String> = seen.into_iter().flatten().collect();
    for op in [
        "ActorAdd",
        "ActorEdit",
        "ProjectAdd",
        "ProjectEdit",
        "GrantGive",
        "GrantRevoke",
        "GrantTakeOver",
        "EndedGrant",
        "EndedPermit",
        "Entrusted",
    ] {
        assert!(seen.contains(op), "{op}");
    }
    assert!(seen.len() >= 30, "{seen:?}");
}

/// いろいろな状態のTaskを置き、Taskの操作を多くした列でも、答えと状態が同じになる
#[test]
fn tasks_are_the_same_in_the_database() {
    let all = fixed(many(dice(), 32), 16);
    let seen: Vec<BTreeSet<String>> = std::thread::scope(|scope| {
        let parts = all.chunks(2).enumerate().map(|(part, sequences)| {
            scope.spawn(move || {
                let mut seen = BTreeSet::new();
                for (at, steps) in sequences.iter().enumerate() {
                    let both = Both::with_nodes(&format!("same-tasks-{part}-{at}"));
                    let mut both = put_tasks(both);
                    pass_rare_steps(&mut both);
                    seen.extend(
                        ["TaskReady", "TaskReopen", "TaskDepend", "RunsLeft"].map(String::from),
                    );
                    for (at, dice) in steps.iter().enumerate() {
                        let mut dice = dice.clone();
                        // 4回に3回は、Taskの操作にする
                        *dice.last_mut().unwrap() = if at % 4 == 0 { 0 } else { 3 };
                        let (request, op) = read_all(&dice, &both.world);
                        let name = match both.step(&request, &op) {
                            Ok(()) => format!("{op:?}").split('(').next().unwrap().into(),
                            Err(reason) => reason,
                        };
                        seen.insert(name);
                    }
                    both.compare();
                    let world = &both.world;
                    let ended = world.waits.values().any(|(_, live)| !live);
                    seen.extend(ended.then(|| "EndedWait".into()));
                    let compared = both.store.read(|view| {
                        for ((task, version), def) in &world.task_versions {
                            assert_eq!(view.task_def(*task, *version)?.as_ref(), Some(def));
                        }
                        for on in &world.nodes {
                            if let Node::Task(task) = on {
                                let sorted = |mut own: Vec<(TaskId, Option<TextId>)>| {
                                    own.sort();
                                    own
                                };
                                let expected = world.dependencies(*task).unwrap();
                                assert_eq!(view.dependencies(*task)?, sorted(expected));
                            }
                            for number in 1..5 {
                                let (of, version) = ((*on).into(), Ver::new(number).unwrap());
                                let expected = world.has_version(of, version).unwrap();
                                assert_eq!(view.has_version(of, version)?, expected);
                            }
                        }
                        Ok::<_, StoreError>(())
                    });
                    compared.unwrap();
                }
                seen
            })
        });
        let parts: Vec<_> = parts.collect();
        parts.into_iter().map(|own| own.join().unwrap()).collect()
    });
    let seen: BTreeSet<String> = seen.into_iter().flatten().collect();
    for name in [
        "TaskAdd",
        "TaskEdit",
        "TaskReady",
        "TaskTake",
        "TaskDepend",
        "TaskCancel",
        "TaskReopen",
        "RunStart",
        "RunReport",
        "RunSettle",
        "TaskAccept",
        "TaskReturn",
        "TaskCorrect",
        "RunsLeft",
        "TaskWait",
        "EndedWait",
        "NotTied",
        "WrongState",
        "NotReady(Lack",
        "NotFound",
        "Withheld",
    ] {
        assert!(seen.contains(name), "{name} {seen:?}");
    }
}

/// 下書きの資料を替えると、使わなくなった資料だけが外れる。無作為の列ではまれなので、決まった
/// 手順で確かめる
#[test]
fn dropped_inputs_are_the_same_in_the_database() {
    let mut both = Both::with_nodes("same-inputs");
    let person = both.world.actors[0];
    let admin = by(person);
    let fields = |turns: &[u32]| {
        let input = |turn| format!("acz:thread/01QAP30VM0P3WHJWZ8S2GTZJ0Y#turn={turn}");
        let inputs = turns.iter().map(|turn| Ref::parse(&input(turn)).unwrap());
        TaskFields {
            inputs: Some(inputs.collect()),
            ..TaskFields::default()
        }
    };
    let add = TaskAdd {
        title: "題".into(),
        fields: fields(&[11, 12]),
        ..TaskAdd::default()
    };
    both.step(&admin, &Op::TaskAdd(add)).unwrap();
    let Some(Node::Task(draft)) = both.world.nodes.last().copied() else {
        panic!("Taskではない")
    };
    // 第1版が決まった後に、下書きへ戻ったTask。決まった版の資料は、外れずに残る
    let fixed = both.place(|world| world.put_fixed_task(person, None, TaskState::Draft));
    for (task, inputs, dropped) in [
        (draft, &[12, 13][..], 1),
        (draft, &[], 2),
        (fixed, &[14], 0),
        (fixed, &[15], 1),
        (fixed, &[], 1),
    ] {
        let edit = TaskEdit {
            fields: fields(inputs),
            ..no_edit(task)
        };
        let before = both.world.changes.len();
        both.step(&admin, &Op::TaskEdit(edit)).unwrap();
        let ended = both.world.changes[before..].iter();
        let ended = ended.filter(|own| matches!(own, Change::End(End::Ref { .. })));
        assert_eq!(ended.count(), dropped, "{inputs:?}");
        both.compare();
    }
}

/// 何も変えない編集
fn no_edit(task: TaskId) -> TaskEdit {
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
        derived_from: Vec::new(),
        reason: None,
    }
}

/// 動いている実行がある間は、担当を外せない。実行のないTaskなら外せる
#[test]
fn a_running_run_is_seen_by_the_rules() {
    let mut both = Both::with_nodes("same-running");
    let [person, worker] = [0, 4].map(|at| both.world.actors[at]);
    let working = TaskState::InProgress;
    for (running, expected) in [(true, Err("RunActive".into())), (false, Ok(()))] {
        let task = both.place(|world| world.put_fixed_task(person, Some(worker), working));
        if running {
            both.place(|world| world.put_running(task, worker));
        }
        let edit = TaskEdit {
            assignee: Some(None),
            ..no_edit(task)
        };
        assert_eq!(both.step(&by(person), &Op::TaskEdit(edit)), expected);
        both.compare();
    }
}

/// WMH-5、16。親子と依存を、結び、替え、外しても、答えと状態が同じになる
#[test]
fn wmh_5_16_task_ties_are_the_same_in_the_database() {
    let mut both = Both::with_nodes("ties");
    let user = both.world.actors[0];
    let admin = by(user);
    let ready = TaskState::Ready;
    let [a, b, c] = [ready; 3].map(|state| both.place(|own| own.put_fixed_task(user, None, state)));
    let bare = both.place(|world| world.put_task(user, None, &[]));
    let gone = both.place(|world| world.put_fixed_task(user, None, TaskState::Cancelled));
    let under = |task, parent| {
        Op::TaskEdit(TaskEdit {
            parent: Some(parent),
            reason: Some("架空の理由".into()),
            ..no_edit(task)
        })
    };
    let depend = |task, on, kind, remove| {
        Op::TaskDepend(TaskDepend {
            task,
            expect: None,
            on,
            kind,
            remove,
            reason: Some("架空の理由".into()),
        })
    };
    let (done, integrated) = (DependKind::Done, DependKind::Integrated);
    for (op, refused) in [
        (under(b, Some(a)), None),
        (depend(b, c, integrated, false), None),
        (under(a, Some(c)), Some("Cycle")),
        (depend(c, a, done, false), Some("Cycle")),
        (depend(c, bare, done, false), None),
        (depend(a, bare, integrated, false), Some("Unmeetable")),
        (depend(a, gone, done, false), Some("Unmeetable")),
        (depend(b, c, done, true), Some("NotTied")),
        (depend(b, c, integrated, true), None),
        (under(b, Some(bare)), None),
        (under(a, Some(c)), None),
        (under(b, None), None),
    ] {
        let got = both.step(&admin, &op);
        assert_eq!(got, refused.map_or(Ok(()), |own| Err(own.into())), "{op:?}");
        both.compare();
    }
}

/// WMH-2、18、20。下のTask、実行、報告を含めて中止し、再開しても、答えと状態が同じになる
#[test]
fn wmh_20_cancelling_is_the_same_in_the_database() {
    let mut both = Both::with_nodes("cancel");
    let [top, one, two, three, low] = put_family(&mut both);
    let mut codex = by(both.world.actors[0]);
    codex.given.reader_arg = Some(Reader::Ai(provider("codex")));
    let cancel = |task, keep: &[TaskId], end_runs| {
        Op::TaskCancel(TaskCancel {
            task,
            expect: None,
            reason: "架空の理由".into(),
            keep: keep.into(),
            end_runs,
        })
    };
    let reopen = |task, detach| {
        Op::TaskReopen(TaskReopen {
            task,
            expect: None,
            reason: "架空の理由".into(),
            detach,
        })
    };
    for (op, refused) in [
        (cancel(top, &[], false), Some("RunsLeft")),
        (cancel(top, &[three], true), Some("Withheld")),
        (cancel(top, &[low], true), None),
        (cancel(two, &[], true), Some("WrongState")),
        (reopen(two, false), Some("WrongState")),
        (reopen(two, true), None),
        (reopen(top, false), None),
        (reopen(one, false), None),
        (reopen(one, true), Some("WrongState")),
    ] {
        let got = both.step(&codex, &op);
        assert_eq!(got, refused.map_or(Ok(()), |own| Err(own.into())), "{op:?}");
        both.compare();
    }
    // 残したTaskの下の、読めないTaskは残る
    let worker = both.world.actors[4];
    let hidden = both.place(|world| world.put_task(worker, Some(one), &[]));
    both.step(&by(worker), &close_only(hidden.into(), "codex"))
        .unwrap();
    both.step(&codex, &cancel(top, &[one], true)).unwrap();
    both.compare();
    let states = [top, one, hidden].map(|id| match &both.world.objects[&id.into()] {
        Object::Task(own) => own.now.state,
        other => panic!("{other:?}"),
    });
    let kept = TaskState::Draft;
    assert_eq!(states, [TaskState::Cancelled, kept, kept]);
}

/// WMH-2、13、18、19。始め、報告し、不明にし、遅れて報告しても、答えと状態が同じになる
#[test]
fn wmh_2_19_runs_are_the_same_in_the_database() {
    let mut both = Both::with_nodes("runs");
    let [person, lead, worker] = [0, 2, 4].map(|at| both.world.actors[at]);
    let working = TaskState::InProgress;
    let task = both.place(|world| world.put_fixed_task(person, Some(worker), working));
    let [artifact, second] =
        [0; 2].map(|_| both.place(|world| world.put_artifact(person, &[], None)));
    let doc = both.world.nodes[5];
    let expect = None;
    let start = || Op::RunStart(TaskStep { task, expect });
    let report = |on, result| {
        let to = Ref::Wmh(doc.into(), None, None);
        Op::RunReport(RunReport {
            corrects: None,
            executor: None,
            on,
            expect,
            result,
            summary: "架空の要点".into(),
            body: "架空の本文".into(),
            checked: Some("確かめたこと".into()),
            unchecked: Some(" ".into()),
            checks: Vec::new(),
            artifacts: vec![(artifact, Ver::new(1).unwrap()).into()],
            ai: Some(deny("other")),
            external: None,
            derived_from: vec![Origin { to, audience: None }],
        })
    };
    let settle = |run, to| {
        Op::RunSettle(RunSettle {
            run,
            expect,
            to,
            reason: "架空の理由".into(),
        })
    };
    let last = |both: &Both| {
        let runs = both.world.objects.values().filter_map(|own| match own {
            Object::Run(own) => Some(own.id),
            _ => None,
        });
        runs.max().unwrap()
    };
    let step = |both: &mut Both, who, op: &Op, refused: Option<&str>| {
        // 報告は、送れない相手がいる
        let mut request = by(who);
        request.given.reader_arg = Some(Reader::Ai(provider("claude")));
        let got = both.step(&request, op);
        assert_eq!(got, refused.map_or(Ok(()), |own| Err(own.into())), "{op:?}");
        both.compare();
    };
    use {Ending::*, Settled::Unknown};
    let on_task = Reported::Task(task, None);
    step(&mut both, worker, &start(), None);
    let first = last(&both);
    step(&mut both, worker, &start(), Some("AlreadyRunning"));
    step(
        &mut both,
        person,
        &settle(first, Settled::Failed),
        Some("WrongState"),
    );
    step(&mut both, person, &settle(first, Unknown), None);
    // 次の実行の間に、遅れて届く。残った実行は、受入待ちに進む
    let assign = TaskEdit {
        assignee: Some(Some(lead)),
        ..no_edit(task)
    };
    step(&mut both, person, &Op::TaskEdit(assign), None);
    step(&mut both, lead, &start(), None);
    step(
        &mut both,
        worker,
        &report(Reported::Run(first), Succeeded),
        None,
    );
    step(
        &mut both,
        worker,
        &report(on_task, Failed),
        Some("NotExecutor"),
    );
    step(&mut both, lead, &report(on_task, Interrupted), None);
    // 始めずに報告し、一度に受入待ちへ進む
    step(&mut both, lead, &report(on_task, Succeeded), None);
    step(
        &mut both,
        lead,
        &report(on_task, Succeeded),
        Some("WrongState"),
    );

    // 受入待ちの訂正は、代わりに受入待ちになる。そのほかの訂正は、記録だけを足す
    let reports = |both: &Both| {
        let reports = both.world.objects.values().filter_map(|own| match own {
            Object::Report(own) => Some(own.clone()),
            _ => None,
        });
        reports.collect::<Vec<_>>()
    };
    let one = Ver::new(1).unwrap();
    let (a, b) = ((artifact, one), (second, one));
    let correct = |both: &Both, at: usize, artifacts: &[(ArtifactId, Ver)]| {
        let old = &reports(both)[at];
        let result = match old.result {
            RunState::Succeeded => Succeeded,
            _ => Interrupted,
        };
        let Op::RunReport(own) = report(Reported::Run(old.run), result) else {
            panic!()
        };
        Op::RunReport(RunReport {
            corrects: Some(old.id),
            artifacts: artifacts.iter().copied().map(Into::into).collect(),
            ..own
        })
    };
    assert_eq!(reports(&both).len(), 3);
    let elsewhere = correct(&both, 1, &[]);
    step(&mut both, lead, &elsewhere, None);
    let pending = correct(&both, 2, &[b]);
    step(&mut both, lead, &pending, None);
    step(&mut both, lead, &pending, Some("AlreadyCorrected"));
    let last_one = correct(&both, 4, &[b, a]);
    step(&mut both, lead, &last_one, None);
    let now = &reports(&both)[5];
    assert_eq!(
        (now.corrects, now.now.state),
        (Some(reports(&both)[4].id), ReportState::Pending)
    );

    // 成果物は、それぞれの訂正に挙げたものが、挙げた順に残り、最後のものが受入に残る
    let listed: Vec<_> = reports(&both)
        .into_iter()
        .map(|own| own.artifacts)
        .collect();
    let expected = [vec![a], vec![a], vec![a], vec![], vec![b], vec![b, a]];
    assert_eq!(listed, expected);
    let Object::Task(own) = &both.world.objects[&task.into()] else {
        panic!()
    };
    let accept = TaskAccept {
        task,
        expect: Some(own.now.held.rev),
        report: own.now.in_review.unwrap(),
        meets_current: false,
        note: None,
    };
    step(&mut both, person, &Op::TaskAccept(accept), None);
    let row = both.store.read(|view| view.accepted(task)).unwrap();
    assert_eq!(row.unwrap().artifacts, [b, a]);

    // 人の実行を、エージェントが、始めたところから代わりに記録する
    let mine = both.place(|world| world.put_fixed_task(lead, Some(person), working));
    let Op::RunReport(own) = report(Reported::Task(mine, None), Failed) else {
        panic!()
    };
    let executor = Some(person);
    let proxied = Op::RunReport(RunReport { executor, ..own });
    step(&mut both, worker, &proxied, Some("Missing(Source)"));
    let sourced = Request {
        source: Ref::parse("acz:thread/01QAP30VM0P3WHJWZ8S2GTZJ0Y#turn=5"),
        ..by(worker)
    };
    both.step(&sourced, &proxied).unwrap();
    both.compare();

    // 中止した後に届く。結果は、報告がなくても決められる
    let other = both.place(|world| world.put_fixed_task(person, Some(worker), working));
    for result in [None, Some(Succeeded)] {
        let run: RunId = both.place(|world| world.put_running(other, worker));
        step(&mut both, worker, &settle(run, Unknown), None);
        if let Some(result) = result {
            let cancel = TaskCancel {
                task: other,
                expect,
                reason: "架空の理由".into(),
                keep: vec![],
                end_runs: false,
            };
            step(&mut both, person, &Op::TaskCancel(cancel), None);
            step(&mut both, worker, &report(Reported::Run(run), result), None);
        } else {
            step(&mut both, worker, &settle(run, Settled::Interrupted), None);
        }
    }
    // 起票から開始までを、代理でも一度に行う
    let add = Op::TaskAdd(TaskAdd {
        title: "題".into(),
        fields: TaskFields {
            purpose: Some("目的".into()),
            conditions: Some(vec!["条件".into()]),
            ..TaskFields::default()
        },
        requester: Some(person),
        start: true,
        ..TaskAdd::default()
    });
    for request in [by(person), proxy(worker, person)] {
        both.step(&request, &add).unwrap();
        both.compare();
        let Object::Run(run) = &both.world.objects[&last(&both).into()] else {
            panic!()
        };
        assert_eq!(run.now.state, RunState::Running);
    }
}

/// WMH-1、3、22、25。受け入れ、差し戻し、受入を取り消しても、答えと状態が同じになる
#[test]
fn wmh_1_3_judgements_are_the_same_in_the_database() {
    let mut both = Both::with_nodes("judgements");
    let [person, lead, worker] = [0, 2, 4].map(|at| both.world.actors[at]);
    let working = TaskState::InProgress;
    let artifact = both.place(|world| world.put_artifact(person, &[], None));
    let on = both.place(|world| world.put_fixed_task(person, Some(lead), working));
    let user = both.place(|world| world.put_fixed_task(person, Some(worker), working));
    let now = |both: &Both| match &both.world.objects[&on.into()] {
        Object::Task(own) => (own.now.held.rev, own.now.in_review),
        other => panic!("{other:?}"),
    };
    let report = Op::RunReport(RunReport {
        on: Reported::Task(on, None),
        expect: None,
        result: Ending::Succeeded,
        summary: "架空の要点".into(),
        body: "架空の本文".into(),
        checked: None,
        unchecked: None,
        checks: Vec::new(),
        artifacts: vec![(artifact, Ver::new(1).unwrap()).into()],
        corrects: None,
        executor: None,
        ai: None,
        external: None,
        derived_from: vec![],
    });
    let accept = |both: &Both, meets_current| {
        let (rev, report) = now(both);
        Op::TaskAccept(TaskAccept {
            task: on,
            expect: Some(rev),
            report: report.unwrap(),
            meets_current,
            note: Some("架空の注記".into()),
        })
    };
    let back = |both: &Both| {
        Op::TaskReturn(TaskReturn {
            task: on,
            expect: Some(now(both).0),
            reason: "架空の理由".into(),
        })
    };
    let correct = || {
        Op::TaskCorrect(TaskCorrect {
            task: on,
            expect: None,
            reason: "架空の理由".into(),
        })
    };
    let step = |both: &mut Both, request: &Request, op: &Op, refused: Option<&str>| {
        let got = both.step(request, op);
        assert_eq!(got, refused.map_or(Ok(()), |own| Err(own.into())), "{op:?}");
        both.compare();
    };
    let depend = TaskDepend {
        task: user,
        expect: None,
        on,
        kind: DependKind::Done,
        remove: false,
        reason: None,
    };
    step(&mut both, &by(person), &Op::TaskDepend(depend), None);

    // 差し戻しを、本人と代理で
    for request in [by(person), proxy(worker, person)] {
        step(&mut both, &by(lead), &report, None);
        let op = back(&both);
        step(&mut both, &request, &op, None);
    }
    // 受入を任されたエージェントの、自分の結果。許可があれば受け入れられる
    step(&mut both, &by(lead), &report, None);
    for (power, refused) in [
        (Power::Right(Right::Accept), Some("OwnResult")),
        (Power::OwnResults, None),
    ] {
        let give = GrantGive {
            on: Node::Task(on),
            expect: None,
            power,
            to: lead,
            may_delegate: false,
            on_behalf_of: None,
        };
        step(&mut both, &by(person), &Op::GrantGive(give), None);
        let op = accept(&both, false);
        step(&mut both, &by(lead), &op, refused);
    }
    // 使い始めた相手がいても、取り消せる
    let start = Op::RunStart(TaskStep {
        task: user,
        expect: None,
    });
    step(&mut both, &by(worker), &start, None);
    step(&mut both, &proxy(lead, person), &correct(), None);
    assert!(both.world.used_corrected(user, on).unwrap());
    step(&mut both, &by(person), &correct(), Some("WrongState"));

    // 古い版の報告を、今の条件も満たすと示して、実行した本人が代理で受け入れる
    step(&mut both, &by(lead), &report, None);
    let edit = TaskEdit {
        fields: TaskFields {
            scope: Some("架空の範囲".into()),
            ..TaskFields::default()
        },
        ..no_edit(on)
    };
    step(&mut both, &by(person), &Op::TaskEdit(edit), None);
    for (meets_current, refused) in [(false, Some("OldVersion")), (true, None)] {
        let op = accept(&both, meets_current);
        step(&mut both, &proxy(lead, person), &op, refused);
    }
}

fn question_rev(both: &Both, id: QuestionId) -> Rev {
    match &both.world.objects[&id.into()] {
        Object::Question(own) => own.now.held.rev,
        other => panic!("{other:?}"),
    }
}

/// 無作為の列ではまれにしか起きない、問いの操作
fn pass_question_steps(both: &mut Both) {
    let [person, lead, worker] = [0, 2, 4].map(|at| both.world.actors[at]);
    let on = both.world.nodes[1];
    let give = GrantGive {
        on,
        expect: None,
        power: Power::Right(Right::Answer),
        to: lead,
        may_delegate: true,
        on_behalf_of: None,
    };
    both.step(&by(person), &Op::GrantGive(give)).unwrap();
    let say = || ConclusionInput {
        choice: Some(1),
        text: Some("架空の答え".into()),
        scope: Some("架空の範囲".into()),
        evidence: vec![Ref::parse("git:9f1c2d3@1111aaaa:docs/list.md").unwrap()],
    };
    let draft = |person_only| QuestionDraft {
        kind: QuestionKind::Decide,
        to: Some(person),
        title: "架空の問い".into(),
        summary: Some("架空の要点".into()),
        text: "一".into(),
        options: ["一", "二"]
            .map(|label| OptionInput {
                label: label.into(),
                text: (label == "二").then(|| "架空の説明".into()),
            })
            .into(),
        recommended: Some(1),
        recommended_reason: Some("架空の理由".into()),
        targets: vec![],
        links: vec![on],
        person_only,
        requester: None,
        ai: None,
        external: None,
        derived_from: vec![],
        conclusion: None,
    };
    let ask = |both: &mut Both, request: &Request, questions: Vec<QuestionDraft>| {
        let before: BTreeSet<Obj> = both.world.objects.keys().copied().collect();
        let group_title = (questions.len() > 1).then(|| "架空の組".into());
        let op = Op::QuestionAsk(QuestionAsk {
            group_title,
            questions,
        });
        both.step(request, &op).unwrap();
        both.compare();
        let all = both
            .world
            .objects
            .keys()
            .filter(|own| !before.contains(own));
        all.map(|own| QuestionId(own.id)).collect::<Vec<_>>()
    };
    let item = |both: &Both, question: QuestionId, for_old_target| ConcludeItem {
        question,
        expect: Some(question_rev(both, question)),
        answer: say(),
        for_old_target,
    };
    let conclude = |items| Op::QuestionConclude(QuestionConclude { items });
    let turn = |question| QuestionTurn {
        question,
        expect: None,
        reason: "架空の理由".into(),
    };
    let step = |both: &mut Both, request: &Request, op: Op, refused: Option<&str>| {
        let got = both.step(request, &op);
        assert_eq!(got, refused.map_or(Ok(()), |own| Err(own.into())), "{op:?}");
        both.compare();
    };
    let (user, proxied) = (by(person), proxy(lead, person));
    // 組で尋ね、一つだけを一度に確定する。代理でも、問いごとに記録が残る
    let decided = QuestionDraft {
        conclusion: Some(say()),
        ..draft(false)
    };
    let pair = ask(both, &proxied, vec![decided, draft(false)]);
    step(both, &proxied, Op::QuestionReopen(turn(pair[0])), None);
    // まとめて確定し、片方は、宛先が認めた相手にも取り消せない
    let two = ask(both, &by(worker), vec![draft(false), draft(false)]);
    let all = two.iter().map(|id| item(both, *id, false)).collect();
    step(both, &proxied, conclude(all), None);
    let back = Op::QuestionReopen(turn(two[0]));
    step(both, &by(lead), back.clone(), Some("ConcludedByAsked"));
    step(both, &proxied, back, None);
    // 認めた相手が保留にし、確定し、再開する
    let defer = QuestionDefer {
        question: two[0],
        expect: None,
        condition: "架空の条件".into(),
        reason: Some("架空の理由".into()),
    };
    step(both, &by(lead), Op::QuestionDefer(defer), None);
    let op = conclude(vec![item(both, two[0], false)]);
    step(both, &by(lead), op, None);
    step(both, &by(lead), Op::QuestionReopen(turn(two[0])), None);
    // 「本人が答える」問いは、代理では確定できない
    let marked = ask(both, &by(worker), vec![draft(true)])[0];
    let op = conclude(vec![item(both, marked, false)]);
    step(both, &proxied, op.clone(), Some("AskedOnly"));
    step(both, &user, op, None);
    // 対象に新しい版が出たら、印がなければ確定できない
    let about = QuestionDraft {
        targets: vec![Ref::Wmh(two[0].into(), Ver::new(3), None)],
        ..draft(false)
    };
    let about = ask(both, &by(worker), vec![about])[0];
    let edit = QuestionEdit {
        question: two[0],
        expect: None,
        title: None,
        summary: None,
        text: Some("二".into()),
        options: None,
        recommended: None,
        recommended_reason: None,
        targets: None,
        links: Some(vec![]),
        person_only: Some(true),
        derived_from: vec![],
    };
    step(both, &by(worker), Op::QuestionEdit(edit), None);
    let op = conclude(vec![item(both, about, false)]);
    step(both, &user, op, Some("TargetChanged"));
    let op = conclude(vec![item(both, about, true)]);
    step(both, &proxied, op, None);
    // 答え、取り下げ、取り下げから戻す
    for kind in [AnswerKind::Counter, AnswerKind::Answer] {
        let answer = QuestionAnswer {
            question: pair[1],
            expect: None,
            kind,
            text: "架空の回答".into(),
            evidence: say().evidence,
        };
        step(both, &proxied, Op::QuestionAnswer(answer), None);
    }
    step(both, &by(lead), Op::QuestionWithdraw(turn(pair[1])), None);
    step(both, &by(lead), Op::QuestionReopen(turn(pair[1])), None);
}

/// 無作為の列ではまれにしか起きない、成果物の操作
fn pass_artifact_steps(both: &mut Both) {
    let [person, lead, worker] = [0, 2, 4].map(|at| both.world.actors[at]);
    let content = |place: &str, from: Option<Ref>| ArtifactContent {
        place: Some(place.into()),
        digest: from.is_some().then(|| "架空の照合値".into()),
        made_from: from.map(|to| vec![to]),
        availability: None,
    };
    let step = |both: &mut Both, who, op: Op, refused: Option<&str>| {
        let mut request = by(who);
        request.given.reader_arg = Some(Reader::Ai(provider("claude")));
        let got = both.step(&request, &op);
        assert_eq!(got, refused.map_or(Ok(()), |own| Err(own.into())), "{op:?}");
        both.compare();
    };
    let last = |both: &Both| {
        let mut all = both.world.records.iter().copied();
        let own = all.rfind(|own| own.kind == Kind::Artifact);
        ArtifactId(own.unwrap().id)
    };
    let version = |artifact, content| {
        Op::ArtifactVersion(ArtifactVersionAdd {
            artifact,
            expect: None,
            content,
        })
    };
    let outside = Ref::parse("git:9f1c2d3@1111aaaa:docs/list.md#sec=a").unwrap();
    let add = ArtifactAdd {
        title: "架空の成果物".into(),
        summary: Some("架空の要点".into()),
        kind: "video".into(),
        content: content("file:a.mp4", Some(outside)),
        ai: None,
        external: None,
        derived_from: vec![],
    };
    step(both, worker, Op::ArtifactAdd(add), None);
    let first = last(both);
    // 同じ内容、状態だけ、新しい版、失われた版
    for (place, availability) in [
        ("file:a.mp4", None),
        ("file:a.mp4", Some(Availability::Lost)),
        ("file:a.mp4", Some(Availability::Unverified)),
        ("file:b.mp4", None),
        ("file:c.mp4", Some(Availability::Lost)),
        ("file:d.mp4", Some(Availability::Lost)),
    ] {
        let content = ArtifactContent {
            availability,
            ..content(place, None)
        };
        step(both, worker, version(first, content), None);
    }
    let own = Ref::Wmh(first.into(), Ver::new(1), None);
    step(
        both,
        lead,
        version(first, content("file:e.mp4", Some(own))),
        None,
    );

    // 版を足す成果物自身を元にするなら、どの版かが要る
    let own = Ref::Wmh(first.into(), None, None);
    let op = version(first, content("file:z.mp4", Some(own)));
    step(both, lead, op, Some("Unfit(MadeFrom)"));

    let integrate = |artifact, no| {
        Op::ArtifactIntegrated(ArtifactIntegrated {
            artifact,
            version: Ver::new(no).unwrap(),
            expect: None,
            into: "架空の取り込み先".into(),
            integrated_as: Ref::parse("git:9f1c2d3@2222bbbb").unwrap(),
        })
    };
    // Taskのない成果物の取り込みは、登録した人だけが記録できる
    step(both, worker, integrate(first, 1), None);
    step(both, lead, integrate(first, 1), Some("NotRegistrant"));

    // 報告と一緒に登録し、版を足し、前からの版も挙げる。訂正でも足す
    let task =
        both.place(|world| world.put_fixed_task(person, Some(worker), TaskState::InProgress));
    let report = |corrects, artifacts| {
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
            corrects,
            executor: None,
            ai: Some(deny("codex")),
            external: None,
            derived_from: vec![],
        })
    };
    let new = |place: &str| ReportedArtifact::New {
        title: "架空の成果物".into(),
        kind: "code".into(),
        content: content(place, None),
    };
    let artifacts = vec![
        ReportedArtifact::Listed(first, Ver::new(2).unwrap()),
        ReportedArtifact::Version {
            artifact: first,
            content: content("file:f.mp4", None),
        },
        new("file:g.mp4"),
    ];
    step(both, worker, report(None, artifacts), None);
    let made = last(both);
    let mut all = both.world.records.iter().copied();
    let old = all.rfind(|own| own.kind == Kind::Report).unwrap();
    let again = ReportedArtifact::Version {
        artifact: made,
        content: content("file:h.mp4", None),
    };
    let corrects = Some(ReportId(old.id));
    step(
        both,
        worker,
        report(corrects, vec![again, new("file:i.mp4")]),
        None,
    );
    step(both, worker, integrate(made, 1), None);
    step(both, lead, integrate(made, 2), Some("NotEntrusted"));
    step(both, worker, integrate(made, 9), Some("NotFound"));
    let Object::Task(own) = &both.world.objects[&task.into()] else {
        panic!()
    };
    let accept = TaskAccept {
        task,
        expect: Some(own.now.held.rev),
        report: own.now.in_review.unwrap(),
        meets_current: false,
        note: None,
    };
    step(both, person, Op::TaskAccept(accept), None);
    step(both, worker, integrate(made, 2), None);
}

/// 文書を足し、直し、置き換え、結び付きを足し、外す。無作為の列ではまれな順も、必ず通す
fn pass_doc_steps(both: &mut Both) {
    let [person, lead, worker] = [0, 2, 4].map(|at| both.world.actors[at]);
    let reads = |who, name| {
        let mut request = by(who);
        request.given.reader_arg = Some(Reader::Ai(provider(name)));
        request
    };
    let step = |both: &mut Both, request: &Request, op: Op, refused: Option<&str>| {
        let got = both.step(request, &op);
        assert_eq!(got, refused.map_or(Ok(()), |own| Err(own.into())), "{op:?}");
        both.compare();
    };
    let project = both.world.projects[0];
    let mut docs = Vec::new();
    for state in [Some(DocState::Draft), Some(DocState::Current), None] {
        let add = DocAdd {
            title: "架空の文書".into(),
            summary: Some("架空の要点".into()),
            body: "架空の本文".into(),
            state,
            projects: vec![project],
            ..DocAdd::default()
        };
        step(both, &reads(lead, "claude"), Op::DocAdd(add), None);
        let Some(Node::Doc(id)) = both.world.nodes.last().copied() else {
            panic!("文書ではない")
        };
        docs.push(id);
    }
    let [first, second, third] = docs[..] else {
        panic!()
    };
    let revise = |both: &Both, doc: DocId, edit: &dyn Fn(&mut DocRevise)| {
        let Object::Doc(own) = &both.world.objects[&doc.into()] else {
            panic!()
        };
        let mut own = DocRevise {
            doc,
            expect: Some(own.now.held.rev),
            title: None,
            body: None,
            summary: None,
            projects: None,
            state: None,
            replaced_by: None,
            note: Some("架空の注記".into()),
            derived_from: vec![],
        };
        edit(&mut own);
        Op::DocRevise(own)
    };
    // 版を足す、同じ本文、要点だけ、状態だけ、置き換え、後の文書の替え、置き換えをやめる
    type Edit<'a> = &'a dyn Fn(&mut DocRevise);
    let origin = Origin {
        to: Ref::Wmh(third.into(), None, None),
        audience: None,
    };
    let steps: [(DocId, Edit, Option<&str>); 12] = [
        (first, &|own| own.title = Some("別の架空の題".into()), None),
        (first, &|own| own.projects = Some(vec![]), None),
        (first, &|own| own.projects = Some(vec![project]), None),
        (first, &|own| own.body = Some("直した本文".into()), None),
        (first, &|own| own.body = Some("直した本文".into()), None),
        (first, &|own| own.summary = Some(" ".into()), None),
        (first, &|own| own.state = Some(DocState::Rejected), None),
        (first, &|own| own.replaced_by = Some(second), None),
        (second, &|own| own.replaced_by = Some(first), Some("Cycle")),
        (first, &|own| own.replaced_by = Some(third), None),
        (first, &|own| own.state = Some(DocState::Current), None),
        (first, &|own| own.derived_from = vec![origin.clone()], None),
    ];
    for (doc, edit, refused) in steps {
        let op = revise(both, doc, edit);
        step(both, &reads(lead, "claude"), op, refused);
    }
    let mut told = reads(lead, "claude");
    told.conversation = Conversation::Value(deny("codex"));
    let op = revise(both, third, &|own| own.body = Some("制限のある本文".into()));
    step(both, &told, op, None);
    // 元にした文書にも伝わる
    let Object::Doc(own) = &both.world.objects[&first.into()] else {
        panic!()
    };
    assert_eq!(own.now.held.audience.ai, deny("codex"));
    let op = revise(both, second, &|own| own.state = Some(DocState::Rejected));
    step(both, &proxy(lead, person), op, Some("NotEntrusted"));
    let give = GrantGive {
        on: Node::Doc(second),
        expect: None,
        power: Power::Right(Right::Manage),
        to: person,
        may_delegate: false,
        on_behalf_of: None,
    };
    step(both, &by(lead), Op::GrantGive(give), None);
    let op = revise(both, second, &|own| own.state = Some(DocState::Rejected));
    step(both, &proxy(lead, person), op, None);

    // すべての種類の対象に結び、外す。文書には、パスだけが送れない結び付きもある
    let task =
        both.place(|world| world.put_fixed_task(person, Some(worker), TaskState::InProgress));
    let artifact = both.place(|world| world.put_artifact(person, &[], None));
    let report = RunReport {
        on: Reported::Task(task, None),
        expect: None,
        result: Ending::Failed,
        summary: "架空の要点".into(),
        body: "架空の本文".into(),
        checked: None,
        unchecked: None,
        checks: Vec::new(),
        artifacts: vec![],
        corrects: None,
        executor: None,
        ai: None,
        external: None,
        derived_from: vec![],
    };
    step(both, &by(worker), Op::RunReport(report), None);
    let mut all = both.world.records.iter().copied();
    let report = all.rfind(|own| own.kind == Kind::Report).unwrap();
    let nodes = both.world.nodes.clone();
    let question = both.place(|world| world.put_question(lead, person, &[]));
    let path = "git:9f1c2d3@1111aaaa:docs/list.md#sec=架空の見出し";
    let link = |from: Obj, to: &str, role| LinkStep {
        from,
        expect: None,
        to: Ref::parse(to).unwrap(),
        role,
    };
    let (reflected, related) = (LinkRole::ReflectedIn, LinkRole::Related);
    let inside = format!("{}@1", Obj::from(second));
    for (from, who) in [
        (project.into(), person),
        (nodes[0].into(), lead),
        (question.into(), person),
        (task.into(), person),
        (report, worker),
        (artifact.into(), person),
        (second.into(), lead),
    ] {
        for (to, role) in [(path, reflected), (&inside, related)] {
            let own = link(from, to, role);
            step(both, &by(who), Op::LinkAdd(own.clone()), None);
            step(both, &by(who), Op::LinkAdd(own), Some("AlreadyTied"));
        }
        let own = link(from, path, reflected);
        step(both, &by(who), Op::LinkRemove(own.clone()), None);
        step(both, &by(who), Op::LinkRemove(own), Some("NotTied"));
    }
    let own = link(second.into(), path, reflected);
    step(both, &told, Op::LinkAdd(own.clone()), None);
    let codex = reads(lead, "codex");
    step(both, &codex, Op::LinkRemove(own.clone()), Some("Withheld"));
    step(both, &codex, Op::LinkAdd(own.clone()), None);
    let before = both.world.refs.len();
    step(both, &reads(lead, "claude"), Op::LinkRemove(own), None);
    assert_eq!(both.world.refs.len(), before - 2);
}

/// `World::with_proxies` と同じ判断を、代理で残す
fn pass_proxied_steps(both: &mut Both) {
    let [person, lead, worker] = [0, 2, 4].map(|at| both.world.actors[at]);
    let told = proxy(lead, person);
    let step = |both: &mut Both, request: &Request, op: Op| {
        assert_eq!(both.step(request, &op), Ok(()), "{op:?}");
    };
    let last_task = |both: &Both| match both.world.nodes.last() {
        Some(Node::Task(id)) => *id,
        other => panic!("{other:?}"),
    };
    let ready = |both: &mut Both, parent| {
        let add = TaskAdd {
            title: "架空の作業".into(),
            fields: TaskFields {
                purpose: Some("架空の目的".into()),
                conditions: Some(vec!["架空の条件".into()]),
                ..TaskFields::default()
            },
            requester: Some(person),
            assignee: Some(worker),
            parent,
            ready: true,
            ..TaskAdd::default()
        };
        step(both, &told, Op::TaskAdd(add));
        last_task(both)
    };
    let hand_in = |both: &mut Both, task| {
        let take = TaskStep { task, expect: None };
        step(both, &by(worker), Op::TaskTake(take));
        let report = RunReport {
            on: Reported::Task(task, None),
            expect: None,
            result: Ending::Succeeded,
            summary: "架空の要点".into(),
            body: "架空の本文".into(),
            checked: None,
            unchecked: None,
            checks: Vec::new(),
            artifacts: vec![],
            corrects: None,
            executor: None,
            ai: None,
            external: None,
            derived_from: vec![],
        };
        step(both, &by(worker), Op::RunReport(report));
        let Object::Task(own) = &both.world.objects[&task.into()] else {
            panic!()
        };
        let accept = TaskAccept {
            task,
            expect: Some(own.now.held.rev),
            report: own.now.in_review.unwrap(),
            meets_current: false,
            note: None,
        };
        step(both, &told, Op::TaskAccept(accept));
    };
    // 依頼した親と子、受け入れた親と子、中止した親と子
    let top = ready(both, None);
    ready(both, Some(top));
    let parent = ready(both, None);
    let child = ready(both, Some(parent));
    hand_in(both, child);
    hand_in(both, parent);
    let user = ready(both, None);
    let take = TaskStep {
        task: user,
        expect: None,
    };
    let depend = TaskDepend {
        task: user,
        expect: None,
        on: child,
        kind: DependKind::Done,
        remove: false,
        reason: None,
    };
    step(both, &told, Op::TaskDepend(depend));
    step(both, &by(worker), Op::TaskTake(take.clone()));
    step(both, &by(worker), Op::RunStart(take));
    let parent = ready(both, None);
    let child = ready(both, Some(parent));
    for task in [child, parent] {
        let cancel = TaskCancel {
            task,
            expect: None,
            reason: "架空の理由".into(),
            keep: vec![],
            end_runs: false,
        };
        step(both, &told, Op::TaskCancel(cancel));
    }
    // 始めた、達成した、中止したGoal
    for kind in 0..4 {
        let add = GoalAdd {
            title: "架空の目標".into(),
            fields: GoalFields {
                criteria: Some(vec![CriterionInput {
                    id: None,
                    text: "一".into(),
                    requires: None,
                }]),
                ..GoalFields::default()
            },
            requester: Some(person),
            assignee: Some(lead),
            ..GoalAdd::default()
        };
        step(both, &told, Op::GoalAdd(add));
        let Some(Node::Goal(goal)) = both.world.nodes.last().copied() else {
            panic!()
        };
        if kind < 3 {
            step(both, &told, Op::GoalStart(GoalStep { goal, expect: None }));
        }
        if kind == 1 {
            let Object::Goal(own) = &both.world.objects[&goal.into()] else {
                panic!()
            };
            let (criterion, rev) = (both.world.goal_now(own).criteria[0].0, own.now.held.rev);
            let assess = GoalAssess {
                goal,
                expect: None,
                criterion,
                result: Assessed::Met,
                evidence: vec![Ref::parse("git:9f1c2d3@1111aaaa:docs/list.md").unwrap()],
                note: None,
            };
            step(both, &told, Op::GoalAssess(assess));
            let achieve = GoalAchieve {
                goal,
                expect: Some(Rev(rev.0 + 1)),
                note: None,
            };
            step(both, &told, Op::GoalAchieve(achieve));
        }
        if kind > 1 {
            let turn = GoalTurn {
                goal,
                expect: None,
                reason: "架空の理由".into(),
            };
            step(both, &told, Op::GoalAbandon(turn));
        }
    }
    // 確定した問い、渡した権利と許可、厳しくした対象
    let question = both.place(|world| world.put_question(lead, person, &[]));
    let conclude = QuestionConclude {
        items: vec![ConcludeItem {
            question,
            expect: Some(Rev(1)),
            answer: ConclusionInput {
                text: Some("架空の答え".into()),
                ..ConclusionInput::default()
            },
            for_old_target: false,
        }],
    };
    step(both, &told, Op::QuestionConclude(conclude));
    for power in [Power::Right(Right::Accept), Power::OwnResults] {
        let give = GrantGive {
            on: Node::Task(top),
            expect: None,
            power,
            to: worker,
            may_delegate: false,
            on_behalf_of: None,
        };
        step(both, &told, Op::GrantGive(give));
    }
    step(both, &told, close_only(question.into(), "codex"));
    both.compare();
}

/// 種類の違う代理の記録を、すべてまとめて確かめても、答えと状態が同じになる。二度は確かめられない
#[test]
fn wmh_25_reviews_are_the_same_in_the_database() {
    let mut both = Both::with_nodes("same-reviews");
    pass_proxied_steps(&mut both);
    let person = both.world.actors[0];
    let mut request = by(person);
    request.given.reader_arg = Some(Reader::Human);
    let items = both
        .world
        .proxies
        .values()
        .enumerate()
        .map(|(at, (own, _))| {
            // 動いている実行のあるTaskの依頼は、取り消せない
            let running = own.obj.kind == Kind::Task
                && both.world.running(TaskId(own.obj.id)).unwrap().is_some();
            ReviewItem {
                record: own.id,
                action: match running {
                    true => ReviewAction::Confirm,
                    false => ReviewAction::Cancel,
                },
                // 取り違えに気付けるように、記録ごとに変える
                reason: Some(format!("架空の理由{at}")),
            }
        });
    let items: Vec<ReviewItem> = items.collect();
    let op = Op::Review(ProxyReview {
        items: items.clone(),
    });
    let old = both.world.clone();
    let outcome = scenes::Stage::see(&mut both, &request, &op);
    scenes::check_reasons(&old, &items, &outcome);
    both.compare();
    assert_eq!(both.world.unreviewed(person), Ok(vec![]));
    assert_eq!(both.step(&request, &op), Err("AlreadyReviewed".into()));
}

/// すべての操作を混ぜた長い列を、並べて流す
fn mix_everything(count: usize, steps: usize) {
    let all = fixed(many(dice(), steps), count);
    let seen: Vec<BTreeMap<String, usize>> = std::thread::scope(|scope| {
        let parts = all
            .chunks(count.div_ceil(8))
            .enumerate()
            .map(|(part, all)| {
                scope.spawn(move || {
                    let mut seen = BTreeMap::new();
                    for (at, steps) in all.iter().enumerate() {
                        let mut both = Both::with_nodes(&format!("mixed-{part}-{at}"));
                        if at % 2 == 1 {
                            pass_proxied_steps(&mut both);
                        }
                        for (at, dice) in steps.iter().enumerate() {
                            let (request, op) = read_whole(dice, &both.world);
                            if both.step(&request, &op).is_ok() {
                                let name = format!("{op:?}").split('(').next().unwrap().into();
                                *seen.entry(name).or_default() += 1;
                            }
                            // 答えは毎回比べる。すべての行は、間を置いて比べる
                            if at % 25 == 24 {
                                both.compare();
                            }
                        }
                        both.compare();
                        both.check_text_columns();
                    }
                    seen
                })
            });
        let parts: Vec<_> = parts.collect();
        parts.into_iter().map(|own| own.join().unwrap()).collect()
    });
    let mut passed: BTreeMap<String, usize> = BTreeMap::new();
    for (name, count) in seen.into_iter().flatten() {
        *passed.entry(name).or_default() += count;
    }
    assert!(passed.len() >= 45, "{} {passed:?}", passed.len());
}

/// ふだん流す分
#[test]
fn everything_mixed_is_the_same_in_the_database() {
    mix_everything(24, 500);
}

/// 長く流す分。`cargo test -p wmh-store --test same_as_rules -- --ignored` で流す
#[test]
#[ignore = "長い。変える前後に、別に流す"]
fn everything_mixed_for_long_is_the_same_in_the_database() {
    mix_everything(48, 1_000);
}

/// 代理の判断と、その確かめの無作為の列でも、答えと状態が同じになる
#[test]
fn proxies_are_the_same_in_the_database() {
    let all = fixed(many(dice(), 30), 16);
    let seen: Vec<BTreeSet<String>> = std::thread::scope(|scope| {
        let parts = all.chunks(2).enumerate().map(|(part, sequences)| {
            scope.spawn(move || {
                let mut seen = BTreeSet::new();
                for (at, steps) in sequences.iter().enumerate() {
                    let mut both = Both::with_nodes(&format!("same-proxies-{part}-{at}"));
                    pass_proxied_steps(&mut both);
                    for (at, dice) in steps.iter().enumerate() {
                        let (request, op) = match at % 3 {
                            0 => read_all(dice, &both.world),
                            _ => read_only_reviews(dice, &both.world),
                        };
                        let name = match both.step(&request, &op) {
                            Ok(()) => format!("{op:?}").split('(').next().unwrap().into(),
                            Err(reason) => reason,
                        };
                        seen.insert(name);
                        both.compare();
                    }
                }
                seen
            })
        });
        let parts: Vec<_> = parts.collect();
        parts.into_iter().map(|own| own.join().unwrap()).collect()
    });
    let seen: BTreeSet<String> = seen.into_iter().flatten().collect();
    for name in ["Review", "AlreadyReviewed", "RunsLeft", "Missing(Reason)"] {
        assert!(seen.contains(name), "{name} {seen:?}");
    }
}

/// 文書の版を、問い、Task、Goalから挙げ、挙げている相手が終わる前と後に、新しい版を足す
fn pass_citing_steps(both: &mut Both) {
    let person = both.world.actors[0];
    let request = by(person);
    let step = |both: &mut Both, op: Op| {
        assert_eq!(both.step(&request, &op), Ok(()), "{op:?}");
        both.compare();
    };
    let revise = |both: &mut Both, doc: DocId, text: &str, told: usize| {
        let Object::Doc(own) = &both.world.objects[&doc.into()] else {
            panic!()
        };
        assert_eq!(both.world.citing(doc).unwrap().len(), told);
        let op = Op::DocRevise(DocRevise {
            doc,
            expect: Some(own.now.held.rev),
            title: None,
            body: Some(text.into()),
            summary: None,
            projects: None,
            state: None,
            replaced_by: None,
            note: None,
            derived_from: vec![],
        });
        step(both, op);
    };
    let doc = both.place(|world| world.put_doc(person));
    let first = Ref::Wmh(doc.into(), Ver::new(1), None);
    let inputs = |all: &[&Ref]| TaskFields {
        purpose: Some("架空の目的".into()),
        conditions: Some(vec!["架空の条件".into()]),
        inputs: Some(all.iter().map(|to| (*to).clone()).collect()),
        ..TaskFields::default()
    };
    let add = TaskAdd {
        title: "架空の作業".into(),
        fields: inputs(&[&first]),
        requester: Some(person),
        ready: true,
        ..TaskAdd::default()
    };
    step(both, Op::TaskAdd(add));
    let Some(Node::Task(task)) = both.world.nodes.last().copied() else {
        panic!()
    };
    let question = QuestionDraft {
        kind: QuestionKind::Decide,
        to: Some(person),
        title: "架空の問い".into(),
        summary: None,
        text: "架空の文".into(),
        options: vec![],
        recommended: None,
        recommended_reason: None,
        targets: vec![first.clone(), first.clone()],
        links: vec![],
        person_only: false,
        requester: None,
        ai: None,
        external: None,
        derived_from: vec![],
        conclusion: None,
    };
    step(
        both,
        Op::QuestionAsk(QuestionAsk {
            group_title: None,
            questions: vec![question],
        }),
    );
    let asked = QuestionId(both.world.records.last().unwrap().id);
    let add = GoalAdd {
        title: "架空の目標".into(),
        fields: GoalFields {
            criteria: Some(vec![CriterionInput {
                id: None,
                text: "架空の条件".into(),
                requires: None,
            }]),
            ..GoalFields::default()
        },
        assignee: Some(person),
        ..GoalAdd::default()
    };
    step(both, Op::GoalAdd(add));
    let Some(Node::Goal(goal)) = both.world.nodes.last().copied() else {
        panic!()
    };
    step(both, Op::GoalStart(GoalStep { goal, expect: None }));
    let Object::Goal(own) = &both.world.objects[&goal.into()] else {
        panic!()
    };
    let criterion = both.world.goal_now(own).criteria[0].0;
    let assess = |result| {
        Op::GoalAssess(GoalAssess {
            goal,
            expect: None,
            criterion,
            result,
            evidence: vec![first.clone()],
            note: None,
        })
    };
    step(both, assess(Assessed::Met));
    revise(both, doc, "二つ目の本文", 3);
    // 「満たした」でなくなった、下書きに戻って資料を替えた、終わった相手は、知らせない
    step(both, assess(Assessed::Unknown));
    revise(both, doc, "三つ目の本文", 2);
    step(both, assess(Assessed::Met));
    let cancel = TaskCancel {
        task,
        expect: None,
        reason: "架空の理由".into(),
        keep: vec![],
        end_runs: false,
    };
    step(both, Op::TaskCancel(cancel));
    revise(both, doc, "四つ目の本文", 2);
    let reopen = TaskReopen {
        task,
        expect: None,
        reason: "架空の理由".into(),
        detach: false,
    };
    step(both, Op::TaskReopen(reopen));
    revise(both, doc, "五つ目の本文", 3);
    // 保留の問いは、まだ生きている。対象から外せば、前の版に残っていても、知らせない
    let defer = QuestionDefer {
        question: asked,
        expect: None,
        condition: "架空の条件".into(),
        reason: None,
    };
    step(both, Op::QuestionDefer(defer));
    revise(both, doc, "保留の間の本文", 3);
    for (targets, told) in [(vec![], 2), (vec![first.clone()], 3)] {
        let edit = QuestionEdit {
            question: asked,
            expect: None,
            title: None,
            summary: None,
            text: None,
            options: None,
            recommended: None,
            recommended_reason: None,
            targets: Some(targets),
            links: None,
            person_only: None,
            derived_from: vec![],
        };
        step(both, Op::QuestionEdit(edit));
        revise(both, doc, &format!("{told}つに知らせる本文"), told);
    }
    let edit = TaskEdit {
        fields: TaskFields {
            inputs: Some(vec![]),
            ..TaskFields::default()
        },
        ..no_edit(task)
    };
    step(both, Op::TaskEdit(edit));
    revise(both, doc, "六つ目の本文", 2);
    let turn = QuestionTurn {
        question: asked,
        expect: None,
        reason: "架空の理由".into(),
    };
    step(both, Op::QuestionWithdraw(turn));
    let turn = GoalTurn {
        goal,
        expect: None,
        reason: "架空の理由".into(),
    };
    revise(both, doc, "七つ目の本文", 1);
    step(both, Op::GoalAbandon(turn));
    revise(both, doc, "八つ目の本文", 0);
}

/// 文書と結び付きの無作為の列でも、答えと状態が同じになる
#[test]
fn documents_and_links_are_the_same_in_the_database() {
    let all = fixed(many(dice(), 30), 16);
    let seen: Vec<BTreeSet<String>> = std::thread::scope(|scope| {
        let parts = all.chunks(2).enumerate().map(|(part, sequences)| {
            scope.spawn(move || {
                let mut seen = BTreeSet::new();
                for (at, steps) in sequences.iter().enumerate() {
                    let mut both = Both::with_nodes(&format!("same-docs-{part}-{at}"));
                    pass_doc_steps(&mut both);
                    pass_citing_steps(&mut both);
                    for (at, dice) in steps.iter().enumerate() {
                        let (request, op) = match at % 4 {
                            0 => read_all(dice, &both.world),
                            _ => read_only_docs(dice, &both.world),
                        };
                        let name = match both.step(&request, &op) {
                            Ok(()) => format!("{op:?}").split('(').next().unwrap().into(),
                            Err(reason) => reason,
                        };
                        seen.insert(name);
                    }
                    both.compare();
                }
                seen
            })
        });
        let parts: Vec<_> = parts.collect();
        parts.into_iter().map(|own| own.join().unwrap()).collect()
    });
    let seen: BTreeSet<String> = seen.into_iter().flatten().collect();
    for name in [
        "DocAdd",
        "DocRevise",
        "LinkAdd",
        "LinkRemove",
        "NotEntrusted",
        "Withheld",
        "NotTied",
        "Unfit(To)",
    ] {
        assert!(seen.contains(name), "{name} {seen:?}");
    }
}

/// 成果物を登録し、版を足し、報告に挙げ、取り込みを記録する無作為の列でも、答えと状態が同じになる
#[test]
fn artifacts_are_the_same_in_the_database() {
    let all = fixed(many(dice(), 30), 16);
    let seen: Vec<BTreeSet<String>> = std::thread::scope(|scope| {
        let parts = all.chunks(2).enumerate().map(|(part, sequences)| {
            scope.spawn(move || {
                let mut seen = BTreeSet::new();
                for (at, steps) in sequences.iter().enumerate() {
                    let mut both = Both::with_nodes(&format!("same-artifacts-{part}-{at}"));
                    pass_artifact_steps(&mut both);
                    for (at, dice) in steps.iter().enumerate() {
                        // 4回に2回は成果物、1回はTaskと実行の操作にする
                        let mut other = dice.clone();
                        *other.last_mut().unwrap() = 3;
                        let (request, op) = match at % 4 {
                            0 => read_all(dice, &both.world),
                            1 => read_all(&other, &both.world),
                            _ => read_only_artifacts(dice, &both.world),
                        };
                        let name = match both.step(&request, &op) {
                            Ok(()) => format!("{op:?}").split('(').next().unwrap().into(),
                            Err(reason) => reason,
                        };
                        seen.insert(name);
                    }
                    both.compare();
                }
                seen
            })
        });
        let parts: Vec<_> = parts.collect();
        parts.into_iter().map(|own| own.join().unwrap()).collect()
    });
    let seen: BTreeSet<String> = seen.into_iter().flatten().collect();
    for name in [
        "ArtifactAdd",
        "ArtifactVersion",
        "ArtifactIntegrated",
        "NotEntrusted",
        "Withheld",
        "Missing(Place)",
    ] {
        assert!(seen.contains(name), "{name} {seen:?}");
    }
}

/// 問いを尋ね、直し、答え、確定し、保留し、取り下げ、再開する無作為の列でも、答えと状態が同じになる
#[test]
fn questions_are_the_same_in_the_database() {
    let all = fixed(many(dice(), 30), 16);
    let seen: Vec<BTreeSet<String>> = std::thread::scope(|scope| {
        let parts = all.chunks(2).enumerate().map(|(part, sequences)| {
            scope.spawn(move || {
                let mut seen = BTreeSet::new();
                for (at, steps) in sequences.iter().enumerate() {
                    let mut both = Both::with_nodes(&format!("same-questions-{part}-{at}"));
                    pass_question_steps(&mut both);
                    for (at, dice) in steps.iter().enumerate() {
                        // 4回に3回は、問いの操作にする
                        let (request, op) = match at % 4 {
                            0 => read_all(dice, &both.world),
                            _ => read_only_questions(dice, &both.world),
                        };
                        let name = match both.step(&request, &op) {
                            Ok(()) => format!("{op:?}").split('(').next().unwrap().into(),
                            Err(reason) => reason,
                        };
                        seen.insert(name);
                    }
                    both.compare();
                }
                seen
            })
        });
        let parts: Vec<_> = parts.collect();
        parts.into_iter().map(|own| own.join().unwrap()).collect()
    });
    let seen: BTreeSet<String> = seen.into_iter().flatten().collect();
    for name in [
        "QuestionAsk",
        "QuestionEdit",
        "QuestionAnswer",
        "QuestionConclude",
        "QuestionDefer",
        "QuestionWithdraw",
        "QuestionReopen",
        "NotConcluder",
        "TargetChanged",
        "AskedOnly",
    ] {
        assert!(seen.contains(name), "{name} {seen:?}");
    }
}

/// Goalを作り、直し、始め、必要な子を結ぶ無作為の列でも、答えと状態が同じになる
#[test]
fn goals_are_the_same_in_the_database() {
    let all = fixed(many(dice(), 30), 16);
    let seen: Vec<BTreeSet<String>> = std::thread::scope(|scope| {
        let parts = all.chunks(2).enumerate().map(|(part, sequences)| {
            scope.spawn(move || {
                let mut seen = BTreeSet::new();
                for (at, steps) in sequences.iter().enumerate() {
                    // 根拠にできる、受け入れた報告と成果物がある
                    let mut both = put_tasks(Both::with_nodes(&format!("same-goals-{part}-{at}")));
                    pass_goal_steps(&mut both);
                    seen.extend(["GoalStart", "GoalAchieve", "CriteriaUnmet"].map(String::from));
                    for (at, dice) in steps.iter().enumerate() {
                        // 4回に3回は、Goalの操作にする
                        // 問いは、まだ保存できないので、Taskの操作に替える
                        let mut other = dice.clone();
                        let last = other.last_mut().unwrap();
                        *last = if *last % 10 == 8 { 3 } else { *last };
                        let (mut request, op) = match at % 4 {
                            0 => read_all(&other, &both.world),
                            _ => read_only_goals(dice, &both.world),
                        };
                        at_own_terminal(&mut request, dice, &both.world);
                        let name = match both.step(&request, &op) {
                            Ok(()) => format!("{op:?}").split('(').next().unwrap().into(),
                            Err(reason) => reason,
                        };
                        seen.insert(name);
                    }
                    both.compare();
                }
                seen
            })
        });
        let parts: Vec<_> = parts.collect();
        parts.into_iter().map(|own| own.join().unwrap()).collect()
    });
    let seen: BTreeSet<String> = seen.into_iter().flatten().collect();
    for name in [
        "GoalAdd",
        "GoalEdit",
        "GoalStart",
        "GoalRequire",
        "GoalAbandon",
        "GoalReopen",
        "GoalAssess",
        "GoalAchieve",
        "CriteriaUnmet",
        "GoalNotReady(GoalLack",
        "Unfit(Criteria)",
        "WrongState",
        "AlreadyTied",
        "NotEntrusted",
    ] {
        assert!(seen.contains(name), "{name} {seen:?}");
    }
}

/// WMH-5、13。作り、始め、子を結び、条件を直し、外す。無作為の列ではまれなので、必ず通る列を混ぜる
fn pass_goal_steps(both: &mut Both) {
    let [person, lead] = [0, 2].map(|at| both.world.actors[at]);
    let admin = by(person);
    let input = |id, text: &str, requires| CriterionInput {
        id,
        text: text.into(),
        requires,
    };
    let goals = [0; 2].map(|_| {
        let add = GoalAdd {
            title: "架空の目標".into(),
            fields: GoalFields {
                outcome: Some("架空の姿".into()),
                criteria: Some(vec![input(None, "一", None), input(None, "二", None)]),
                ..GoalFields::default()
            },
            requester: Some(person),
            assignee: Some(lead),
            ..GoalAdd::default()
        };
        both.step(&proxy(lead, person), &Op::GoalAdd(add)).unwrap();
        let Some(Node::Goal(goal)) = both.world.nodes.last().copied() else {
            panic!("Goalではない")
        };
        both.step(&admin, &Op::GoalStart(GoalStep { goal, expect: None }))
            .unwrap();
        goal
    });
    let criteria = |both: &Both| match &both.world.objects[&goals[0].into()] {
        Object::Goal(own) => both.world.goal_now(own).criteria,
        other => panic!("{other:?}"),
    };
    let require = |goal, criterion, child, remove| {
        Op::GoalRequire(GoalRequire {
            goal,
            expect: None,
            criterion,
            child,
            remove,
        })
    };
    let first = criteria(both)[0];
    for (remove, refused) in [(false, None), (false, Some("AlreadyTied")), (true, None)] {
        let got = both.step(&admin, &require(goals[0], first.0, goals[1], remove));
        assert_eq!(got, refused.map_or(Ok(()), |own| Err(own.into())));
        both.compare();
    }
    // 文面を直し、残し、足し、子も一緒に結ぶ
    let edit = GoalEdit {
        goal: goals[0],
        expect: None,
        title: None,
        summary: None,
        fields: GoalFields {
            scope: Some("架空の範囲".into()),
            criteria: Some(vec![
                input(Some(first.0), "直した", Some(vec![goals[1]])),
                input(None, "二", None),
                input(None, "三", None),
            ]),
            ..GoalFields::default()
        },
        requester: None,
        assignee: None,
        projects: Some(vec![both.world.projects[0]]),
        derived_from: vec![],
        reason: Some("架空の理由".into()),
    };
    both.step(&admin, &Op::GoalEdit(edit)).unwrap();
    both.compare();
    // 中止し、再開する
    let turn = || GoalTurn {
        goal: goals[0],
        expect: None,
        reason: "架空の理由".into(),
    };
    for op in [Op::GoalAbandon(turn()), Op::GoalReopen(turn())] {
        both.step(&proxy(lead, person), &op).unwrap();
        both.compare();
    }
    let revisions: Vec<_> = criteria(both).into_iter().map(|own| own.1).collect();
    assert_eq!(revisions, [4, 1, 1]);

    // 必要な子を達成し、それを根拠に、親の条件の一つを「満たした」とする
    let achieve = |both: &Both| {
        let Object::Goal(own) = &both.world.objects[&goals[1].into()] else {
            panic!()
        };
        Op::GoalAchieve(GoalAchieve {
            goal: goals[1],
            expect: Some(own.now.held.rev),
            note: None,
        })
    };
    let op = achieve(both);
    assert_eq!(both.step(&admin, &op), Err("CriteriaUnmet".into()));
    let assess = |goal, criterion, evidence: &[&str]| {
        let evidence = evidence.iter().map(|to| Ref::parse(to).unwrap());
        Op::GoalAssess(GoalAssess {
            goal,
            expect: None,
            criterion,
            result: Assessed::Met,
            evidence: evidence.collect(),
            note: None,
        })
    };
    let Object::Goal(child) = both.world.objects[&goals[1].into()].clone() else {
        panic!()
    };
    for (criterion, _) in both.world.goal_now(&child).criteria {
        let op = assess(goals[1], criterion, &["git:9f1c2d3@1111aaaa:docs/list.md"]);
        both.step(&admin, &op).unwrap();
    }
    let op = achieve(both);
    both.step(&proxy(lead, person), &op).unwrap();
    both.step(&admin, &assess(goals[0], first.0, &[])).unwrap();
    both.compare();
}

/// WMH-6、7、25。評価し、達成し、取り消し、根拠が崩れても、答えと状態が同じになる
#[test]
fn wmh_6_goal_judgements_are_the_same_in_the_database() {
    let mut both = Both::with_nodes("goal-judgements");
    let [person, lead, worker] = [0, 2, 4].map(|at| both.world.actors[at]);
    let task =
        both.place(|world| world.put_fixed_task(person, Some(worker), TaskState::InProgress));
    let mut desk = Desk::on(both, task);
    let (report, artifact) = hand_in_result(&mut desk, &[]);
    accept(&mut desk, &report);
    both = desk.both;
    let goals = [None, Some(0)].map(|_| {
        let add = GoalAdd {
            title: "架空の目標".into(),
            fields: GoalFields {
                criteria: Some(vec![CriterionInput {
                    text: "架空の条件".into(),
                    ..CriterionInput::default()
                }]),
                ..GoalFields::default()
            },
            requester: Some(person),
            assignee: Some(lead),
            ..GoalAdd::default()
        };
        both.step(&by(person), &Op::GoalAdd(add)).unwrap();
        let Some(Node::Goal(goal)) = both.world.nodes.last().copied() else {
            panic!()
        };
        both.step(&by(person), &Op::GoalStart(GoalStep { goal, expect: None }))
            .unwrap();
        goal
    });
    let [child, parent] = goals;
    let own = |both: &Both, id: GoalId| match &both.world.objects[&id.into()] {
        Object::Goal(own) => own.clone(),
        other => panic!("{other:?}"),
    };
    let criterion = |both: &Both, id| both.world.goal_now(&own(both, id)).criteria[0].0;
    let require = Op::GoalRequire(GoalRequire {
        goal: parent,
        expect: None,
        criterion: criterion(&both, parent),
        child,
        remove: false,
    });
    both.step(&by(person), &require).unwrap();
    let assess = |both: &Both, goal, evidence: &[&str]| {
        let evidence = evidence.iter().map(|to| Ref::parse(to).unwrap());
        Op::GoalAssess(GoalAssess {
            goal,
            expect: None,
            criterion: criterion(both, goal),
            result: Assessed::Met,
            evidence: evidence.collect(),
            note: Some("架空の注記".into()),
        })
    };
    let achieve = |both: &Both, goal| {
        Op::GoalAchieve(GoalAchieve {
            goal,
            expect: Some(own(both, goal).now.held.rev),
            note: None,
        })
    };
    let reopen = |goal| {
        Op::GoalReopen(GoalTurn {
            goal,
            expect: None,
            reason: "架空の理由".into(),
        })
    };
    let step = |both: &mut Both, request: &Request, op: &Op, refused: Option<&str>| {
        let got = both.step(request, op);
        assert_eq!(got, refused.map_or(Ok(()), |own| Err(own.into())), "{op:?}");
        both.compare();
    };
    let (admin, proxied) = (by(person), proxy(lead, person));
    let to_report = Obj::from(report.id).to_string();
    let outside = "git:9f1c2d3@1111aaaa:docs/list.md";

    // 子を達成し、それだけで親を達成する。代理でも同じ
    let op = assess(&both, parent, &[]);
    step(&mut both, &by(lead), &op, Some("ChildNotAchieved"));
    let op = assess(&both, child, &[&to_report, outside]);
    step(&mut both, &by(lead), &op, None);
    let op = achieve(&both, child);
    step(&mut both, &proxied, &op, None);
    let op = assess(&both, parent, &[]);
    step(&mut both, &proxied, &op, None);
    let op = achieve(&both, parent);
    step(&mut both, &admin, &op, None);
    // 子を取り消すと、親は要再確認になる。達成し直しても、評価し直すまで達成できない
    step(&mut both, &proxied, &reopen(child), None);
    let op = achieve(&both, child);
    step(&mut both, &admin, &op, None);
    step(&mut both, &admin, &reopen(parent), None);
    let op = achieve(&both, parent);
    step(&mut both, &admin, &op, Some("CriteriaUnmet"));

    // 受入を取り消す
    step(&mut both, &admin, &reopen(child), None);
    let correct = TaskCorrect {
        task,
        expect: None,
        reason: "架空の理由".into(),
    };
    step(&mut both, &admin, &Op::TaskCorrect(correct), None);
    let op = achieve(&both, child);
    step(&mut both, &admin, &op, Some("CriteriaUnmet"));
    let op = assess(&both, child, &[&to_report]);
    step(&mut both, &admin, &op, Some("EvidenceNotAccepted"));

    // 参照の中のパスが消される
    let op = assess(&both, child, &[outside]);
    step(&mut both, &admin, &op, None);
    let last = both.world.assessments.last().unwrap().evidence[0].0;
    let mut texts = Vec::new();
    let _ = both.world.refs[&last].2.clone().map(|id| texts.push(id));
    let sql = "UPDATE texts SET body = '［消去］', erasures = erasures + 1 WHERE id = ?1";
    for id in texts {
        assert_eq!(both.raw().execute(sql, [id.0.to_string()]), Ok(1));
        both.world.texts.get_mut(&id).unwrap().body = "［消去］".into();
        both.world.erased.insert(id);
    }
    let op = achieve(&both, child);
    step(&mut both, &admin, &op, Some("CriteriaUnmet"));

    // 成果物の版が失われる
    let to_artifact = format!("{}@1", Obj::from(artifact.id));
    let op = assess(&both, child, &[&to_artifact]);
    step(&mut both, &admin, &op, None);
    let Object::Artifact(mut lost) = both.world.objects[&artifact.id.into()].clone() else {
        panic!()
    };
    let state = |own| Some(Value::State(State::Artifact(own)));
    let event = Event {
        kind: EventKind::Lost,
        obj: artifact.id.into(),
        version: lost.now.version.now,
        field: None,
        from: state(lost.now.availability),
        to: state(Availability::Lost),
        reason: None,
    };
    (lost.now.availability, lost.now.held.rev.0) = (Availability::Lost, lost.now.held.rev.0 + 1);
    let put = Change::Put(Row::Artifact(lost.id, lost.now));
    both.hand(|_| vec![put, Change::Event(event)]).unwrap();
    let op = achieve(&both, child);
    step(&mut both, &admin, &op, Some("CriteriaUnmet"));
    let op = assess(&both, child, &[&to_artifact]);
    step(&mut both, &admin, &op, Some("EvidenceLost"));
}

/// WMH-26。GoalとProjectを結び、外しても、答えと状態が同じになる
#[test]
fn wmh_26_goal_and_project_ties_are_the_same_in_the_database() {
    let mut both = Both::with_nodes("retie");
    let person = both.world.actors[0];
    let mut human = by(person);
    human.given.reader_arg = Some(Reader::Human);
    let [one, other] = [0; 2].map(|_| both.place(|world| world.put_goal(person, &[])));
    let task = both.place(|world| world.put_task(person, None, &[one]));
    let projects = [0, 1].map(|at| both.world.projects[at]);
    both.step(&human, &close_only(projects[1].into(), "codex"))
        .unwrap();
    for (goals, projects) in [
        (Some(vec![other]), Some(vec![projects[0]])),
        (None, Some(vec![projects[1]])),
        (Some(vec![one, other]), None),
        (Some(vec![]), Some(vec![])),
    ] {
        let edit = TaskEdit {
            goals,
            projects,
            ..no_edit(task)
        };
        both.step(&human, &Op::TaskEdit(edit)).unwrap();
        both.compare();
        let expected = both.world.projects(task.into()).unwrap();
        let read = both.store.read(|view| view.projects(task.into())).unwrap();
        assert_eq!(read, expected);
    }
}

/// `World::with_tasks` と同じTaskと、成果物のある報告を持つ、受入待ちと完了のTaskを置く。問いと、それを
/// 待つTaskもある
fn put_tasks(mut both: Both) -> Both {
    let [person, lead, automation, worker] = [0, 2, 3, 4].map(|at| both.world.actors[at]);
    let Node::Task(upper) = both.world.nodes[2] else {
        panic!()
    };
    let task = both.place(|world| world.put_unrequested(worker, Some(upper)));
    both.place(|world| world.put_task(lead, Some(task), &[]));
    let on = Node::Task(both.place(|world| world.put_unrequested(lead, None)));
    let take_over = GrantTakeOver { on, expect: None };
    both.step(&by(person), &Op::GrantTakeOver(take_over))
        .unwrap();
    let mut waiting = upper;
    for (owner, assignee, state) in [
        (lead, None, TaskState::Draft),
        (person, None, TaskState::Ready),
        (person, Some(automation), TaskState::Ready),
        (lead, Some(worker), TaskState::InProgress),
        (person, Some(worker), TaskState::InProgress),
        (lead, None, TaskState::Cancelled),
        (lead, Some(worker), TaskState::InReview),
        (person, Some(worker), TaskState::Done),
    ] {
        let task = both.place(|world| world.put_fixed_task(owner, assignee, state));
        if (owner, state) == (person, TaskState::InProgress) {
            both.place(|world| world.put_running(task, worker));
            waiting = task;
        }
    }
    // 作業中に、版が変わった
    for owner in [person, lead] {
        let working = TaskState::InProgress;
        let task = both.place(|world| world.put_fixed_task(owner, Some(worker), working));
        both.step(&by(owner), &rescope(task)).unwrap();
    }
    // 無作為の列ではまれにしか起きないので、待つ理由を足し、外す列を必ず通す。一つは残す
    let mut wait = |step| {
        let expect = None;
        let op = Op::TaskWait(TaskWait {
            task: waiting,
            expect,
            step,
        });
        both.step(&by(person), &op).unwrap();
        *both.world.waits.last_key_value().unwrap().0
    };
    for text in [Some("架空の都合"), None, Some("残す都合")] {
        let id = wait(WaitStep::Add {
            kind: WaitKind::External,
            on: None,
            text: text.map(Into::into),
            blocks: true,
        });
        if text != Some("残す都合") {
            wait(WaitStep::Clear(id));
        }
    }
    let question = both.place(|world| world.put_question(lead, person, &[Node::Task(waiting)]));
    let step = WaitStep::Add {
        kind: WaitKind::Question,
        on: Some(question),
        text: None,
        blocks: true,
    };
    let (task, expect) = (waiting, None);
    let op = Op::TaskWait(TaskWait { task, expect, step });
    both.step(&by(person), &op).unwrap();
    both.compare();
    for (owner, done) in [(lead, false), (person, true)] {
        let working = TaskState::InProgress;
        let task = both.place(|world| world.put_fixed_task(owner, Some(worker), working));
        let mut desk = Desk::on(both, task);
        let (own, _) = hand_in_result(&mut desk, &[]);
        let accepted = done.then(|| accept(&mut desk, &own).row.id);
        let read = desk.read(|view| view.accepted(task));
        assert_eq!(read.map(|own| own.id), accepted);
        both = desk.both;
    }
    put_family(&mut both);
    both
}

/// 起票してから、依頼し、依存を足し、中止し、再開する。動いている実行があれば、中止を断る。無作為の列では
/// まれなので、必ず通る列を混ぜる
fn pass_rare_steps(both: &mut Both) {
    let admin = by(both.world.actors[0]);
    let add = TaskAdd {
        title: "題".into(),
        fields: TaskFields {
            purpose: Some("目的".into()),
            conditions: Some(vec!["条件".into()]),
            ..TaskFields::default()
        },
        ..TaskAdd::default()
    };
    both.step(&admin, &Op::TaskAdd(add)).unwrap();
    let Some(Node::Task(task)) = both.world.nodes.last().copied() else {
        panic!("Taskではない")
    };
    let (expect, reason) = (None, String::from("架空の理由"));
    let cancel = TaskCancel {
        task,
        expect,
        reason: reason.clone(),
        keep: vec![],
        end_runs: false,
    };
    let reopen = TaskReopen {
        task,
        expect,
        reason,
        detach: false,
    };
    let Node::Task(on) = both.world.nodes[4] else {
        panic!()
    };
    let depend = TaskDepend {
        task,
        expect,
        on,
        kind: DependKind::Done,
        remove: false,
        reason: None,
    };
    for op in [
        Op::TaskReady(TaskStep { task, expect }),
        Op::TaskDepend(depend),
        Op::TaskCancel(cancel.clone()),
        Op::TaskReopen(reopen),
    ] {
        both.step(&admin, &op).unwrap();
    }
    let (person, working) = (both.world.actors[0], TaskState::InProgress);
    let task = both.place(|world| world.put_fixed_task(person, None, working));
    both.place(|world| world.put_running(task, person));
    let cancel = Op::TaskCancel(TaskCancel { task, ..cancel });
    assert_eq!(both.step(&admin, &cancel), Err("RunsLeft".into()));
    // 始めずに報告すると、作業中になった時の版しか、読んだとみなさない
    let task = both.place(|world| world.put_fixed_task(person, Some(person), working));
    both.step(&admin, &rescope(task)).unwrap();
    let report = |version| {
        Op::RunReport(RunReport {
            on: Reported::Task(task, version),
            expect: None,
            result: Ending::Failed,
            summary: "架空の要点".into(),
            body: "架空の本文".into(),
            checked: None,
            unchecked: None,
            checks: Vec::new(),
            artifacts: vec![],
            corrects: None,
            executor: None,
            ai: None,
            external: None,
            derived_from: vec![],
        })
    };
    let got = both.step(&admin, &report(None));
    assert_eq!(got, Err("VersionMoved".into()));
    for number in [1, 2] {
        both.step(&admin, &report(Ver::new(number))).unwrap();
    }
}

/// 終わっていない下のTaskを持つ親。実行、受入待ち、読めない相手のいる子、孫がある
fn put_family(both: &mut Both) -> [TaskId; 5] {
    let [person, lead, worker] = [0, 2, 4].map(|at| both.world.actors[at]);
    let working = TaskState::InProgress;
    let top = both.place(|world| world.put_fixed_task(person, None, working));
    let states = [working, TaskState::InReview, TaskState::Ready];
    let [one, two, three] = states.map(|state| {
        let child = both.place(|world| world.put_fixed_task(lead, None, state));
        let manage = GrantGive {
            on: Node::Task(child),
            expect: None,
            power: Power::Right(Right::Manage),
            to: person,
            may_delegate: false,
            on_behalf_of: None,
        };
        both.step(&by(lead), &Op::GrantGive(manage)).unwrap();
        let under = TaskEdit {
            parent: Some(Some(top)),
            ..no_edit(child)
        };
        both.step(&by(person), &Op::TaskEdit(under)).unwrap();
        child
    });
    both.place(|world| world.put_running(one, worker));
    let low = both.place(|world| world.put_task(worker, Some(one), &[]));
    let close = close_only(three.into(), "codex");
    both.step(&by(lead), &close).unwrap();
    [top, one, two, three, low]
}

/// 半分を公開範囲の操作にした列でも、答えと状態が同じになる
#[test]
fn visibility_is_the_same_in_the_database() {
    let all = fixed(many(dice(), 20), 24);
    let seen: Vec<BTreeSet<String>> = std::thread::scope(|scope| {
        let parts = all.chunks(3).enumerate().map(|(part, sequences)| {
            scope.spawn(move || {
                let mut seen = BTreeSet::new();
                for (at, steps) in sequences.iter().enumerate() {
                    let mut both = Both::with_nodes(&format!("same-visibility-{part}-{at}"));
                    // Projectの記録にも伝わる
                    let [one, other] = [0, 1].map(|at| both.world.projects[at]);
                    let nodes = both.world.nodes.clone();
                    for (project, node) in [(one, 1), (one, 4), (other, 4), (other, 5)] {
                        both.place(|world| world.put_in_project(project, nodes[node].into()));
                    }
                    // 結んだ問いにも伝わる
                    let [person, lead] = [0, 2].map(|at| both.world.actors[at]);
                    for (asker, to, on) in [
                        (lead, person, &[nodes[1], nodes[2]][..]),
                        (person, lead, &[nodes[4]]),
                    ] {
                        let own = both.place(|world| world.put_question(asker, to, on));
                        both.place(|world| world.put_in_project(other, own.into()));
                    }
                    let mut copies = Vec::new();
                    for (at, dice) in steps.iter().enumerate() {
                        copies.push(both.copied());
                        let (request, op) = match at % 2 {
                            0 => read_only_visibility(dice, &both.world),
                            _ => read(dice, &both.world),
                        };
                        let before = both.world.changes.len();
                        if let Err(reason) = both.step(&request, &op) {
                            seen.insert(reason);
                        } else if let Op::Visibility(change) = &op {
                            let after = both.world.changes[before..].iter();
                            let count = after.filter(|own| matches!(own, Change::Event(_)));
                            let spread = count.count() > change.targets.len();
                            if spread && change.reason.is_some() {
                                seen.insert("SharedReason".into());
                            }
                            seen.insert(if spread { "Spread" } else { "Visibility" }.into());
                        }
                    }
                    both.compare();
                    if both.check_notes(&copies) > 0 {
                        seen.insert("Noted".into());
                    }
                }
                seen
            })
        });
        let parts: Vec<_> = parts.collect();
        parts.into_iter().map(|own| own.join().unwrap()).collect()
    });
    let seen: BTreeSet<String> = seen.into_iter().flatten().collect();
    for name in [
        "Visibility",
        "Spread",
        "Noted",
        "SharedReason",
        "NeedsPersonToLoosen",
        "NeedsPersonToLink",
        "Withheld",
        "NotEntrusted",
    ] {
        assert!(seen.contains(name), "{name} {seen:?}");
    }
}

/// WMH-26、32。結び付きと内容の元を、表の行からたどって、公開範囲を伝え、緩められないものを断る
#[test]
fn wmh_26_32_visibility_follows_the_stored_rows() {
    let mut both = Both::with_nodes("visibility");
    let user = both.world.actors[0];
    let mut admin = by(user);
    admin.given.reader_arg = Some(Reader::Human);
    let foreign = "kbp:source/01QAP30VM0P3WHJWZ8S2GTZJ0Y@1";
    let goal = both.place(|world| world.put_goal(user, &[]));
    let top = both.place(|world| world.put_task(user, None, &[goal]));
    let child = both.place(|world| world.put_task(user, Some(top), &[]));
    let made = both.place(|world| {
        let made = world.put_task(user, None, &[]);
        world.put_ref(made.into(), Role::MadeFrom, child.into());
        // ほかの製品の `made_from` は、元に数えない
        world.put_outside_ref(made.into(), Role::MadeFrom, foreign);
        made
    });
    both.compare();
    let turn = |obj: Obj, ai: Ai, linked| {
        Op::Visibility(Visibility {
            targets: vec![(obj, None)],
            ai: Some(ai),
            external: None,
            linked,
            reason: Some("架空の理由".into()),
        })
    };
    let open = || Ai::new(Permission::Allow, BTreeMap::new());
    let all = [goal.into(), top.into(), child.into(), Obj::from(made)];
    let closed = |both: &Both| {
        both.compare();
        let ai = |obj| {
            audience_of(&both.world, &both.world.objects[&obj])
                .unwrap()
                .ai
        };
        all.map(|obj| ai(obj) == deny("codex"))
    };
    both.step(&admin, &turn(goal.into(), deny("codex"), None))
        .unwrap();
    assert_eq!(closed(&both), [true; 4]);
    both.step(&admin, &turn(goal.into(), open(), None)).unwrap();
    assert_eq!(closed(&both), [false, true, true, true]);
    both.step(&admin, &turn(top.into(), open(), Some(true)))
        .unwrap();
    assert_eq!(closed(&both), [false; 4]);

    // Projectを厳しくすると、その記録から先へ伝わる
    let project = both.world.projects[0];
    both.place(|world| world.put_in_project(project, goal.into()));
    both.step(&admin, &turn(project.into(), deny("codex"), None))
        .unwrap();
    assert_eq!(closed(&both), [true; 4]);
    both.step(&admin, &turn(project.into(), open(), Some(true)))
        .unwrap();
    assert_eq!(closed(&both), [false; 4]);

    // ほかの製品の内容も元にしていれば、一緒には緩められない
    both.place(|world| {
        let both = world.put_task(user, None, &[]);
        world.put_ref(both.into(), Role::DerivedFrom, top.into());
        world.put_outside_ref(both.into(), Role::DerivedFrom, foreign);
    });
    both.step(&admin, &turn(goal.into(), deny("codex"), None))
        .unwrap();
    let refused = both.step(&admin, &turn(goal.into(), open(), Some(true)));
    assert_eq!(refused, Err("SourceStillClosed".into()));
    assert_eq!(closed(&both), [true; 4]);
}

/// WMH-25。二つの対象の公開範囲を代理で変えると、確かめを待つ記録が、対象ごとに一つ残る
#[test]
fn wmh_25_a_proxied_visibility_is_noted_for_each_target() {
    let mut both = Both::with_nodes("proxied-visibility");
    let [admin, agent] = [0, 2].map(|at| both.world.actors[at]);
    let targets = [0, 1].map(|_| both.place(|world| world.put_task(admin, None, &[])));
    let close = Op::Visibility(Visibility {
        targets: targets.map(|task| (task.into(), None)).into(),
        ai: Some(deny("codex")),
        external: None,
        linked: None,
        reason: None,
    });
    let before = both.world.changes.len();
    both.step(&proxy(agent, admin), &close).unwrap();
    let noted = both.world.changes[before..].iter();
    let noted = noted.filter(|own| matches!(own, Change::Add(Fixed::Proxy(_))));
    assert_eq!(noted.count(), 2);
    both.compare();

    // 結んだ問いに伝わっただけなら、問いには付けない
    let top = both.place(|world| world.put_goal(admin, &[]));
    let asked = both.place(|world| world.put_question(admin, admin, &[Node::Goal(top)]));
    let before = both.world.changes.len();
    both.step(&proxy(agent, admin), &close_only(top.into(), "codex"))
        .unwrap();
    let after = &both.world.changes[before..];
    let moved = |own: &&Change| matches!(own, Change::Put(own) if own.obj() == asked.into());
    assert_eq!(after.iter().filter(moved).count(), 1);
    let noted = after.iter().filter_map(|own| match own {
        Change::Add(Fixed::Proxy(own)) => Some(own.obj),
        _ => None,
    });
    assert_eq!(noted.collect::<Vec<_>>(), [top.into()]);
    both.compare();

    // 前から厳しい目標を指定し、結んだ作業だけが変わったら、変わらない目標に付ける
    let goal = both.place(|world| world.put_goal(admin, &[]));
    both.step(&by(admin), &close_only(goal.into(), "codex"))
        .unwrap();
    both.place(|world| world.put_task(admin, None, &[goal]));
    let close = Op::Visibility(Visibility {
        targets: vec![(goal.into(), None)],
        ai: Some(deny("codex")),
        external: None,
        linked: Some(true),
        reason: None,
    });
    let before = both.world.changes.len();
    let mut claude = proxy(agent, admin);
    claude.given.reader_arg = Some(Reader::Ai(provider("claude")));
    both.step(&claude, &close).unwrap();
    let after = &both.world.changes[before..];
    let moved = |own: &&Change| matches!(own, Change::Put(own) if own.obj() == goal.into());
    assert_eq!(after.iter().find(moved), None);
    let noted =
        |own: &&Change| matches!(own, Change::Add(Fixed::Proxy(own)) if own.obj == goal.into());
    assert_eq!(after.iter().filter(noted).count(), 1);
    both.compare();
}

/// 同じものを二度、内容の元に挙げても、元としては一度だけ答える
#[test]
fn a_source_named_twice_is_answered_once() {
    let mut both = Both::team("twice");
    let admin = by(both.world.actors[0]);
    let source = both.world.projects[0];
    let add = ProjectAdd {
        derived_from: [from(source), from(source)].into(),
        ..add_project()
    };
    both.step(&admin, &Op::ProjectAdd(add)).unwrap();
    both.compare();
}

#[test]
fn positions_are_written_and_read_back() {
    let text = "01QAP30VM0WSGZ9J9NX2JTGCT9:412";
    let position = Position::parse(text).unwrap();
    assert_eq!((position.seq, position.to_string()), (412, text.into()));
    assert_eq!(Some(position.generation), Ulid::parse(&text[..26]));
    for wrong in ["", "412", "01QAP30VM0WSGZ9J9NX2JTGCT9", "x:1"] {
        assert_eq!(Position::parse(wrong), None, "{wrong}");
    }
    for end in ["", "-1", "+1", " 1", "1:1", "99999999999999999999"] {
        let wrong = format!("{}:{end}", &text[..26]);
        assert_eq!(Position::parse(&wrong), None, "{wrong}");
    }
}

/// 規則の側と同じ場面を、DBを通して演じる。並べて流せるように、場面ごとに分ける
fn play(name: &str, scene: fn(&mut dyn scenes::Stage)) {
    let mut both = Both::team(name);
    scene(&mut both);
    both.compare();
    both.check_text_columns();
}

#[test]
fn wmh_26_33_made_from_carries_words_in_the_database() {
    play("made-from", scenes::made_from_carries_words);
}

#[test]
fn wmh_1_direct_reports_name_the_version_read_in_the_database() {
    play("read-version", scenes::direct_reports_name_the_version_read);
}

#[test]
fn wmh_1_reports_keep_a_settled_version_in_the_database() {
    play("settled-version", scenes::reports_keep_a_settled_version);
}

#[test]
fn wmh_17_moved_versions_are_told_last_in_the_database() {
    play("moved-version", scenes::moved_versions_are_told_last);
}

#[test]
fn wmh_8_lacking_rights_are_told_in_the_database() {
    play("lacking-rights", scenes::lacking_rights_are_told);
}

#[test]
fn wmh_17_unseen_owners_are_not_told_in_the_database() {
    play("unseen-owners", scenes::unseen_owners_are_not_told);
}

#[test]
fn refusals_name_the_target_in_the_database() {
    play("named-targets", scenes::refusals_name_the_target);
}

#[test]
fn wmh_26_33_shared_reasons_are_carried_in_the_database() {
    play("shared-reasons", scenes::shared_reasons_are_carried);
}

#[test]
fn wmh_26_33_shared_sources_are_carried_in_the_database() {
    play("shared-sources", scenes::shared_sources_are_carried);
}

#[test]
fn wmh_17_26_group_titles_are_carried_in_the_database() {
    play("group-titles", scenes::group_titles_are_carried_when_shown);
}

#[test]
fn wmh_26_33_notes_and_titles_are_carried_in_the_database() {
    play("notes-and-titles", scenes::notes_and_titles_are_carried);
}

#[test]
fn wmh_16_integrations_name_their_version_in_the_database() {
    play("integrations", scenes::integrations_name_their_version);
}

#[test]
fn wmh_11_link_events_name_the_row_in_the_database() {
    play("link-events", scenes::link_events_name_the_row);
}

#[test]
fn wmh_17_unseen_parents_do_not_change_the_order_in_the_database() {
    play(
        "unseen-parents",
        scenes::unseen_parents_do_not_change_the_order,
    );
}

#[test]
fn any_order_is_refused_alike_in_the_database() {
    play("any-order", scenes::any_order_is_refused_alike);
}

#[test]
fn remedies_restore_links_in_the_database() {
    play("restore-links", scenes::links_are_restored);
}

#[test]
fn remedies_restore_waiting_in_the_database() {
    play("restore-waiting", scenes::waiting_is_restored);
}

#[test]
fn remedies_restore_edits_in_the_database() {
    play("restore-edits", scenes::edits_are_restored);
}

#[test]
fn remedies_restore_turns_in_the_database() {
    play("restore-turns", scenes::turns_are_restored);
}

#[test]
fn wmh_17_26_words_along_unseen_partners_are_not_carried_in_the_database() {
    play(
        "unseen-partners",
        scenes::words_along_unseen_partners_are_not_carried,
    );
}

#[test]
fn remedies_stop_when_restored_in_the_database() {
    play("restored", scenes::remedies_stop_when_restored);
}

#[test]
fn remedies_stop_when_replaced_in_the_database() {
    play("replaced", scenes::remedies_stop_when_replaced);
}

/// 名前は文章のようで、`texts` を指さない列。決まった名前か、文章そのものか、控えの後の記録
const NOT_TEXTS: [&str; 6] = [
    "entrustments.reason",
    // 消した後に、控えの中で直す文章。片付けが済めば空になり、誰にも示さない
    "erasing.body",
    "erasing.text",
    "notes.place",
    "texts.body",
    "unsaid.body",
];

/// 文章を指す列は、どれも一覧に載っている。新しい列を足したら、`TEXT_COLUMNS` と `docs/detail.md` の7章の表に、
/// 誰に示してよいかを足す
#[test]
fn wmh_17_every_text_column_is_listed() {
    let both = Both::team("text-columns");
    let conn = both.raw();
    let sql = "SELECT tables.name || '.' || keys.\"from\"
               FROM sqlite_schema tables, pragma_foreign_key_list(tables.name) keys
               WHERE tables.type = 'table' AND keys.\"table\" = 'texts'
                 AND (keys.\"to\" IS NULL OR keys.\"to\" = 'id')";
    let mut found = conn.prepare(sql).unwrap();
    let found = found.query_map([], |row| row.get(0)).unwrap();
    let found: BTreeSet<String> = found.map(Result::unwrap).collect();
    let listed = TEXT_COLUMNS.iter().map(|own| own.column.to_string());
    assert_eq!(found, listed.collect());
    // 外部キーを付け忘れた列も、名前から見つける
    let sql = "SELECT tables.name || '.' || own.name
               FROM sqlite_schema tables, pragma_table_info(tables.name) own
               WHERE tables.type = 'table'
                 AND (own.name GLOB '*text' OR own.name GLOB '*note' OR own.name GLOB '*reason'
                      OR own.name IN ('title', 'summary', 'name', 'body', 'place', 'digest'))";
    let mut named = conn.prepare(sql).unwrap();
    let named = named.query_map([], |row| row.get(0)).unwrap();
    let named: BTreeSet<String> = named.map(Result::unwrap).collect();
    let left: Vec<_> = named.difference(&found).map(String::as_str).collect();
    // `texts` の文章ではないもの
    assert_eq!(left, NOT_TEXTS);
}

#[test]
fn wmh_17_remedies_tell_nothing_unseen_in_the_database() {
    play("remedies-unseen", scenes::remedies_tell_nothing_unseen);
}

/// 変化を種類で絞って、少しずつ読む相手
struct Follower {
    reader: Reader,
    kinds: &'static [EventKind],
    limit: u32,
    position: Position,
    /// 返されたものと、その時に送れずに飛ばされたものの、通し番号
    returned: Vec<u64>,
    passed: BTreeSet<u64>,
}

impl Follower {
    /// 1回だけ読み、前の位置と、その時の公開範囲から求めたものと比べる。残りの件数を返す
    fn read(&mut self, both: &Both) -> u64 {
        let world = &both.world;
        // 公開範囲と消去の変化は、送れない相手にも示す
        let shows = |kind, obj: Obj| {
            let always = [EventKind::Visibility, EventKind::Redacted].contains(&kind);
            always
                || audience_of(world, &world.objects[&obj])
                    .unwrap()
                    .readable(&self.reader)
        };
        let after = self.position.seq;
        let typed = both
            .events()
            .zip(1..)
            .filter(|(own, seq)| *seq > after && self.kinds.contains(&own.kind));
        let (open, shut): (Vec<_>, Vec<_>) = typed.partition(|(own, _)| shows(own.kind, own.obj));
        let open: Vec<u64> = open.into_iter().map(|own| own.1).collect();
        let (own, now) = both
            .store
            .read(|view| {
                let shows = |kind, obj| {
                    let always = [EventKind::Visibility, EventKind::Redacted].contains(&kind);
                    let object = View::object(view, obj)?.unwrap();
                    let own = always || audience_of(view, &object).unwrap().readable(&self.reader);
                    Ok::<_, StoreError>(if own { Shown::All } else { Shown::Nothing })
                };
                let own = view.changes_shown(self.position, self.kinds, self.limit, shows)?;
                Ok::<_, StoreError>((own, view.position()?))
            })
            .unwrap();
        let (page, rest) = open.split_at(open.len().min(self.limit as usize));
        let seqs: Vec<u64> = own.items.iter().map(|own| own.seq).collect();
        assert_eq!((&seqs[..], own.remaining), (page, rest.len() as u64));
        // 位置は、最後に返したものか、今の位置のどちらか。飛ばしたものの番号にはならない
        let expected = match rest {
            [] => now.seq,
            _ => *page.last().unwrap(),
        };
        assert_eq!(
            own.position,
            Position {
                seq: expected,
                ..now
            }
        );
        let events: Vec<&Event> = both.events().collect();
        for own in &own.items {
            assert_eq!(&own.event, events[own.seq as usize - 1]);
        }
        self.returned.extend(&seqs);
        let passed = shut
            .into_iter()
            .map(|own| own.1)
            .filter(|seq| *seq <= expected);
        self.passed.extend(passed);
        self.position = own.position;
        own.remaining
    }
}

/// WMH-17。種類で絞った変化は、送れるものだけで上限と残りを数えても、読み漏れない。読む間に公開範囲が変わって
/// も、どの変化も、一度だけ返るか、読んだ時に送れなかったかのどちらかになる
#[test]
fn wmh_17_typed_changes_are_read_without_gaps() {
    use EventKind::*;
    const KINDS: [&[EventKind]; 4] = [
        &[Created, State],
        &[Edited, Link, Version],
        &[Visibility, Created],
        &[Assignment, Rights, Run, Acceptance, Answer, Assessment],
    ];
    let all = fixed(many(dice(), 36), 16);
    let seen: Vec<[usize; 4]> = std::thread::scope(|scope| {
        let parts = all.chunks(2).enumerate().map(|(part, sequences)| {
            scope.spawn(move || {
                let mut seen = [0; 4];
                for (at, steps) in sequences.iter().enumerate() {
                    let mut both = Both::with_nodes(&format!("typed-changes-{part}-{at}"));
                    let start = both.store.read(|view| view.position()).unwrap();
                    let start = Position { seq: 0, ..start };
                    let mut followers = Vec::new();
                    for reader in ["claude", "codex"] {
                        for (kinds, limit) in KINDS.into_iter().zip([1, 2, 3, 200]) {
                            followers.push(Follower {
                                reader: Reader::Ai(provider(reader)),
                                kinds,
                                limit,
                                position: start,
                                returned: Vec::new(),
                                passed: BTreeSet::new(),
                            });
                        }
                    }
                    for (no, dice) in steps.iter().enumerate() {
                        // 2回に1回は、公開範囲を変える
                        let (request, op) = match no % 2 {
                            0 => read_only_visibility(dice, &both.world),
                            _ => read_all(dice, &both.world),
                        };
                        let _ = both.step(&request, &op);
                        // 毎回は読まず、溜まってから読むこともある
                        for (own, follower) in followers.iter_mut().enumerate() {
                            if (no + own) % 3 > 0 {
                                seen[0] += usize::from(follower.read(&both) > 0);
                            }
                        }
                    }
                    for follower in &mut followers {
                        while follower.read(&both) > 0 {}
                        let typed = both.events().zip(1_u64..);
                        let typed: BTreeSet<u64> = typed
                            .filter(|(own, _)| follower.kinds.contains(&own.kind))
                            .map(|own| own.1)
                            .collect();
                        let returned: BTreeSet<u64> = follower.returned.iter().copied().collect();
                        assert_eq!(returned.len(), follower.returned.len(), "二度返った");
                        assert!(returned.is_disjoint(&follower.passed));
                        assert_eq!(&returned | &follower.passed, typed);
                        seen[1] += returned.len();
                        seen[2] += follower.passed.len();
                        // 飛ばした後に緩められたもの。絞らないときと同じに、後から返さない
                        let events: Vec<&Event> = both.events().collect();
                        let opened = follower.passed.iter().filter(|seq| {
                            let obj = events[**seq as usize - 1].obj;
                            let own = audience_of(&both.world, &both.world.objects[&obj]);
                            own.unwrap().readable(&follower.reader)
                        });
                        seen[3] += opened.count();
                    }
                }
                seen
            })
        });
        let parts: Vec<_> = parts.collect();
        parts.into_iter().map(|own| own.join().unwrap()).collect()
    });
    // 空振りでないこと：残りのある頁、返ったもの、飛ばしたもの、飛ばした後に緩められたもの
    for at in 0..4 {
        assert!(
            seen.iter().map(|own| own[at]).sum::<usize>() > 0,
            "{at} {seen:?}"
        );
    }
}
