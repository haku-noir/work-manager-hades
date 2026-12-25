//! 受入、差し戻し、受入の訂正の試験。別の判定は、前の世界と入力から、あるはずの世界を作って比べる。

use std::{collections::BTreeSet, vec};

use super::{examples::refused, runs::told, tasks::*, *};

fn report_of(world: &World, id: ReportId) -> Report {
    match &world.objects[&id.into()] {
        Object::Report(own) => own.clone(),
        other => panic!("{other:?}"),
    }
}

// ---- 別の判定 ----

fn mine(report: &Report, who: ActorId) -> bool {
    report.executor == who || report.made.by == who
}

/// 今も効く許可があるか。許した人の条件は、さかのぼる判定で見る。
pub fn permitted(world: &World, who: ActorId, task: TaskId) -> bool {
    world.live().any(|own| match own {
        Handed::Permit(own) => {
            let giver = own.act.decided_by;
            let (rows, pairs) = (&world.handed, &world.entrusted);
            (own.to, own.task) == (who, task)
                && rights::permits(world, rows, pairs, giver, who, task)
        }
        Handed::Grant(_) => false,
    })
}

fn accepted_of(world: &World, task: TaskId) -> Option<Acceptance> {
    let mut all = world.acceptances.values();
    let found = all.find(|(own, live)| *live && own.task == task);
    found.map(|own| own.0.clone())
}

/// 3章と5章の条件。`judge` は、渡し方の決まりに合う、判断した人。
pub fn allowed(world: &World, request: &Request, op: &Op, judge: &Actor) -> bool {
    let shows = |obj: Obj| shown(world, obj, reader_of(request));
    let step = |id: TaskId, expect: Option<Rev>| {
        let own = shows(id.into()).then(|| task(world, id));
        own.filter(|own| {
            expect.is_none_or(|rev| rev == own.now.held.rev)
                && judge.kind != ActorKind::Automation
                && holds(world, judge.id, Right::Accept, Node::Task(id))
        })
    };
    let state = |id: TaskId| task(world, id).now.state;
    match op {
        Op::TaskAccept(own) => step(own.task, own.expect).is_some_and(|task| {
            let children = world.objects.values().filter_map(|object| match object {
                Object::Task(low) if low.now.parent == Some(task.id) => Some(low.now.state),
                _ => None,
            });
            let fits = own.expect.is_some()
                && shows(own.report.into())
                && task.now.state == TaskState::InReview
                && task.now.in_review == Some(own.report)
                && children.into_iter().all(|own| own == TaskState::Done);
            fits && {
                let report = report_of(world, own.report);
                (own.meets_current || Some(report.task_version) == task.now.version.now)
                    && (judge.kind == ActorKind::Person
                        || !mine(&report, judge.id)
                        || permitted(world, judge.id, task.id))
            }
        }),
        Op::TaskReturn(own) => step(own.task, own.expect).is_some_and(|task| {
            own.expect.is_some()
                && filled(&own.reason).is_some()
                && task.now.state == TaskState::InReview
                && task.now.in_review.is_some_and(|id| shows(id.into()))
        }),
        Op::TaskCorrect(own) => step(own.task, own.expect).is_some_and(|task| {
            let over = [TaskState::Done, TaskState::Cancelled];
            filled(&own.reason).is_some()
                && accepted_of(world, task.id).is_some_and(|own| shows(own.report.into()))
                && task.now.state == TaskState::Done
                && task
                    .now
                    .parent
                    .is_none_or(|parent| shows(parent.into()) && !over.contains(&state(parent)))
        }),
        other => panic!("{other:?}"),
    }
}

/// 通った判断の、前と後を比べる。
pub fn check(
    world: &World,
    old: &World,
    request: &Request,
    op: &Op,
    outcome: &Outcome,
    seen: &mut BTreeSet<String>,
) {
    use ReportState::{Accepted, Pending, Returned};
    let act = outcome.act;
    let reader = reader_of(request);
    let (id, decision) = match op {
        Op::TaskAccept(own) => (own.task, Decision::Accept),
        Op::TaskReturn(own) => (own.task, Decision::Return),
        Op::TaskCorrect(own) => (own.task, Decision::Correct),
        other => panic!("{other:?}"),
    };
    let mut own = task(old, id);
    let live = accepted_of(old, id);
    let report = live.as_ref().map(|own| own.report).or(own.now.in_review);
    let mut report = report_of(old, report.unwrap());
    let (to, from_report, to_report) = match decision {
        Decision::Accept => (TaskState::Done, Pending, Accepted),
        Decision::Return => (TaskState::InProgress, Pending, Returned),
        _ => (TaskState::InProgress, Accepted, Returned),
    };

    // WMH-3、18：変わるのは、Taskと報告の状態と、更新番号だけ
    let from = std::mem::replace(&mut own.now.state, to);
    own.now.in_review = None;
    own.now.held.rev.0 += 1;
    assert_eq!(report.now.state, from_report);
    report.now.state = to_report;
    report.now.rev.0 += 1;
    let mut expected = old.objects.clone();
    let (obj, on_report) = (Obj::from(id), Obj::from(report.id));
    let version = own.now.version.now.unwrap();
    expected.insert(obj, Object::Task(own));
    expected.insert(on_report, Object::Report(report.clone()));
    assert_eq!(world.objects, expected, "{op:?}");
    assert_eq!(world.task_versions, old.task_versions);
    assert_eq!(
        (&world.dependencies, &world.waits, &world.handed),
        (&old.dependencies, &old.waits, &old.handed)
    );
    assert_eq!(world.entrusted, old.entrusted);

    // 書いた文章は、報告に付く一つだけ
    let (field, given) = match op {
        Op::TaskAccept(own) => (Field::Note, own.note.as_deref().and_then(filled)),
        Op::TaskReturn(TaskReturn { reason, .. }) | Op::TaskCorrect(TaskCorrect { reason, .. }) => {
            (Field::Reason, filled(reason))
        }
        other => panic!("{other:?}"),
    };
    let agent = world.actor(act.by).kind == ActorKind::Agent;
    let texts = outcome.changes.iter().filter_map(|change| match change {
        Change::Text(own) if own.field != Field::Reference => Some(own),
        _ => None,
    });
    let texts: Vec<_> = texts.collect();
    let bodies = texts
        .iter()
        .map(|own| (own.of, own.field, own.body.clone()));
    assert!(bodies.eq(given.map(|text| (on_report, field, text))));
    for own in &texts {
        // WMH-33
        assert_eq!(own.audience.is_some(), agent);
        if let (Some(own), Conversation::Value(ai)) = (&own.audience, &request.conversation) {
            let limit = Audience {
                ai: ai.clone(),
                external: External::Public,
            };
            assert!(flow::within(own, &limit));
        }
    }
    let text = texts.first().map(|own| own.id);

    // WMH-1、22：受入の行
    let trusted = |who| rights::trusts(&old.entrusted, report.executor, who, 6);
    let old_version = report.task_version != version;
    let rows = outcome
        .changes
        .iter()
        .filter(|change| matches!(change, Change::Add(Fixed::Acceptance(_)) | Change::End(_)));
    let rows: Vec<_> = rows.cloned().collect();
    let record = match (&rows[..], &live) {
        ([Change::Add(Fixed::Acceptance(row))], None) => {
            let judge = act.decided_by;
            let by_entrusted = judge != report.executor && trusted(judge);
            let row_expected = Acceptance {
                id: row.id,
                task: id,
                task_version: version,
                report: report.id,
                artifacts: report.artifacts.clone(),
                meets_current: old_version,
                own_result: mine(&report, judge),
                by_entrusted,
                note: text,
                act,
            };
            assert_eq!(*row, row_expected);
            assert_eq!(accepted_of(world, id), Some(row_expected));
            for (name, happened) in [
                ("任せた相手が受け入れる", by_entrusted),
                ("古い版を受け入れる", old_version),
                (
                    "許可で自分の結果を受け入れる",
                    row.own_result && agent && act.by == judge,
                ),
                ("成果物ごと受け入れる", !row.artifacts.is_empty()),
            ] {
                seen.extend(happened.then(|| name.into()));
            }
            row.id.0
        }
        (rows, live) => {
            let reason = text.unwrap();
            let kind = match live {
                Some(_) => ReturnKind::Withdrawn,
                None => ReturnKind::Returned,
            };
            let id = report.id;
            let mut all = vec![Change::End(End::Report {
                id,
                kind,
                reason,
                act,
            })];
            let ended = live.as_ref().map(|own| own.id);
            let reason = Some(reason);
            all.extend(ended.map(|id| Change::End(End::Acceptance { id, reason, act })));
            assert_eq!(rows, all);
            assert_eq!(accepted_of(world, self::task(world, own_id(op)).id), None);
            ended.map_or(report.id.0, |own| own.0)
        }
    };

    // WMH-25
    let noted = proxies(outcome);
    let marked = decision == Decision::Accept && (mine(&report, act.by) || trusted(act.by));
    let expected = (act.by != act.decided_by).then(|| Proxy {
        id: noted[0].id,
        decision,
        obj,
        version: Some(version),
        record: Some(record),
        own_result: marked,
        act,
    });
    seen.extend(
        expected
            .iter()
            .filter(|own| own.own_result)
            .map(|_| "本人の側が代理で受け入れる".into()),
    );
    assert_eq!(noted, Vec::from_iter(expected));

    // 返すのは、Taskと報告。知らせるのは、古い版と、読める、使い始めた相手
    let items = outcome.items.iter().map(|own| (own.obj, own.rev, own.made));
    let all = [obj, on_report].map(|obj| (obj, world.objects[&obj].rev(), false));
    assert!(items.eq(all));
    let mut warned = Vec::new();
    if decision == Decision::Accept && old_version {
        let obj = Some((on_report, None));
        warned.push(Warning {
            code: WarningCode::OlderVersion,
            obj,
        });
    }
    for (user, on, _) in &world.dependencies {
        let used = |world: &World| world.used_corrected(*user, *on).unwrap();
        if *on == id && used(world) && (decision == Decision::Correct && live_used(old, *user, id))
        {
            seen.insert("使った相手がいる".into());
            if shown(old, (*user).into(), reader) {
                let obj = Some(((*user).into(), None));
                warned.push(Warning {
                    code: WarningCode::UsedBy,
                    obj,
                });
            }
        }
    }
    // 根拠にして「満たした」としたGoal
    for object in old.objects.values() {
        let Object::Goal(own) = object else { continue };
        let uses = live
            .as_ref()
            .is_some_and(|live| achieve::rests_on(old, own.id, live.id));
        if decision == Decision::Correct && uses {
            seen.insert("根拠にした目標がある".into());
            if shown(old, own.id.into(), reader) {
                let obj = Some((own.id.into(), own.now.version.now));
                warned.push(Warning {
                    code: WarningCode::UsedBy,
                    obj,
                });
            }
        }
    }
    assert_eq!((others(outcome), outcome.grant), (&warned[..], None));

    // WMH-13：履歴。理由は、報告の履歴にだけ付く
    let events = outcome.changes.iter().filter_map(|change| match change {
        Change::Event(own) => Some(own.clone()),
        _ => None,
    });
    let state = |own| Some(Value::State(own));
    let told = [
        Event {
            version: Some(version),
            from: state(State::Task(from)),
            to: state(State::Task(to)),
            ..Event::new(EventKind::State, obj)
        },
        Event {
            from: state(State::Report(from_report)),
            to: state(State::Report(to_report)),
            reason: text.filter(|_| field == Field::Reason),
            ..Event::new(EventKind::Acceptance, on_report)
        },
    ];
    assert_eq!(events.collect::<Vec<_>>(), told);
}

fn own_id(op: &Op) -> TaskId {
    match op {
        Op::TaskReturn(own) => own.task,
        Op::TaskCorrect(own) => own.task,
        other => panic!("{other:?}"),
    }
}

/// `user` の最後の実行が、`on` の今の受入より後に始まったか。IDは、作った順に増える。
fn live_used(world: &World, user: TaskId, on: TaskId) -> bool {
    let accepted = accepted_of(world, on).unwrap().id.0;
    let runs = world.objects.values().filter_map(|own| match own {
        Object::Run(own) if own.task == user => Some(own.id.0),
        _ => None,
    });
    runs.max().is_some_and(|run| run > accepted)
}

/// どの受入待ちのTaskも、どのActorが、本人としてでも、代理でも、受け入れられるのは、許される
/// ときだけ（WMH-8、22）。
pub fn check_answers(world: &World) {
    let tasks = world.objects.values().filter_map(|own| match own {
        Object::Task(own) if own.now.state == TaskState::InReview => Some(own.id),
        _ => None,
    });
    for id in tasks {
        let op = Op::TaskAccept(TaskAccept {
            meets_current: true,
            ..accept(world, id)
        });
        for who in &world.actors {
            let mut request = by(*who);
            request.given.reader_arg = Some(Reader::Ai(provider("claude")));
            let expected = people(world, &request)
                .is_some_and(|(_, judge)| allowed(world, &request, &op, &judge));
            let got = world.clone().decide(&request, &op);
            assert_eq!(got.is_ok(), expected, "{who:?} {op:?} {got:?}");
        }
    }
}

// ---- 場面 ----

/// WMH-22：実行した人、記録した人、受け入れる人、許した人、任せた関係の、すべての組み合わせ。
#[test]
fn wmh_22_every_way_to_accept_one_s_own_result() {
    let (mut world, [user, person, a, b, _]) = team_of_five();
    world.run(&by(user), &add_actor(ActorKind::Agent, false));
    let c = *world.actors.last().unwrap();
    let everyone = [user, person, a, b, c];
    let (goal, task) = (world.put_goal(b, &[]), world.put_task(user, None, &[]));
    let _ = task;
    let mut counts = [0; 2];
    for owner in [user, a] {
        for executor in [person, a, b] {
            for recorder in [executor, a, c] {
                let mut world = world.clone();
                let task = world.put_fixed_task(owner, Some(executor), TaskState::InReview);
                world.task_goals.push((task, goal));
                let report = self::task(&world, task).now.in_review.unwrap();
                let Some(Object::Report(own)) = world.objects.get_mut(&report.into()) else {
                    panic!()
                };
                own.made.by = recorder;
                // 受入は全員に、さらに任せてよいとは、cにだけ任せる
                for to in everyone.into_iter().filter(|to| *to != owner) {
                    let further = to == c;
                    world.run(
                        &by(owner),
                        &give(task, Power::Right(Right::Accept), to, further),
                    );
                }
                for giver in [None, Some(user), Some(person), Some(a), Some(b), Some(c)] {
                    for pairs in [&[][..], &[(a, b)], &[(a, b), (b, c)], &[(b, a)]] {
                        for judge in everyone {
                            let mut world = world.clone();
                            if let Some(giver) = giver {
                                // 許したときの条件は問わず、許した記録だけを置く
                                let id = PermitId(world.ids.next());
                                let act = Act {
                                    by: giver,
                                    decided_by: giver,
                                    channel: Channel::Cli,
                                    source: None,
                                    at: Time(1),
                                    op: OpId(id.0),
                                };
                                let to = judge;
                                let own = Handed::Permit(Permit { id, task, to, act });
                                world.handed.insert(id.0, (own, true));
                            }
                            world.entrusted.extend(pairs);
                            let op = accepting(&world, task);
                            let request = by(judge);
                            let own = world.actor(judge);
                            let expected = allowed(&world, &request, &op, &own);
                            let got = world.decide(&request, &op);
                            assert_eq!(
                                got.is_ok(),
                                expected,
                                "{executor:?} {recorder:?} {giver:?} {pairs:?} {judge:?} {got:?}"
                            );
                            counts[usize::from(expected)] += 1;
                        }
                    }
                }
            }
        }
    }
    assert!(counts.iter().all(|count| *count > 200), "{counts:?}");
}

/// 今のTaskを読んで、受入待ちの報告を受け入れる。
pub fn accept(world: &World, id: TaskId) -> TaskAccept {
    let own = task(world, id);
    TaskAccept {
        task: id,
        expect: Some(own.now.held.rev),
        report: own.now.in_review.unwrap_or(ReportId(Ulid::from_bits(5))),
        meets_current: false,
        note: None,
    }
}

fn accepting(world: &World, id: TaskId) -> Op {
    Op::TaskAccept(accept(world, id))
}

fn returning(world: &World, task: TaskId) -> Op {
    Op::TaskReturn(TaskReturn {
        task,
        expect: Some(self::task(world, task).now.held.rev),
        reason: "理由".into(),
    })
}

fn correcting(task: TaskId) -> Op {
    Op::TaskCorrect(TaskCorrect {
        task,
        expect: None,
        reason: "理由".into(),
    })
}

fn give(on: TaskId, power: Power, to: ActorId, may_delegate: bool) -> Op {
    Op::GrantGive(GrantGive {
        on: Node::Task(on),
        expect: None,
        power,
        to,
        may_delegate,
        on_behalf_of: None,
    })
}

fn close(world: &mut World, obj: Obj) {
    let own = world.objects.get_mut(&obj).unwrap();
    own.audience_mut().unwrap().ai = deny("codex");
}

fn accepted(outcome: &Outcome) -> Acceptance {
    let mut all = outcome.changes.iter().filter_map(|change| match change {
        Change::Add(Fixed::Acceptance(own)) => Some(own.clone()),
        _ => None,
    });
    all.next().unwrap()
}

fn proxies(outcome: &Outcome) -> Vec<Proxy> {
    let all = outcome.changes.iter().filter_map(|change| match change {
        Change::Add(Fixed::Proxy(own)) => Some(own.clone()),
        _ => None,
    });
    all.collect()
}

/// `contracts/wmh-io/examples` の `task-accept`、`task-return`、`task-correct` の返す形。
#[test]
fn answers_look_like_the_examples() {
    let (mut world, [user, _, lead, worker, _]) = team_of_five();
    let rows = |outcome: &Outcome| {
        let row = |own: &Item| {
            let version = own.version.map(Ver::number);
            (own.obj.kind.name(), own.state.name(), version, own.rev.0)
        };
        outcome.items.iter().map(row).collect::<Vec<_>>()
    };
    let task = world.put_fixed_task(lead, Some(worker), TaskState::InReview);
    let report = self::task(&world, task).now.in_review.unwrap();
    assert_eq!(
        rows(&world.clone().run(&by(lead), &returning(&world, task))),
        [
            ("task", "in_progress", Some(1), 3),
            ("report", "returned", None, 2)
        ]
    );
    let outcome = world.run(&by(lead), &accepting(&world, task));
    assert_eq!(
        rows(&outcome),
        [
            ("task", "done", Some(1), 3),
            ("report", "accepted", None, 2)
        ]
    );
    assert_eq!(outcome.warnings, []);
    let outcome = world.run(&by(lead), &correcting(task));
    assert_eq!(
        rows(&outcome),
        [
            ("task", "in_progress", Some(1), 4),
            ("report", "returned", None, 3)
        ]
    );
    assert_eq!(world.accepted(task), Ok(None));

    // task-accept.old-version、meets-current、not-permitted、own-result、children
    let old = world.put_fixed_task(user, Some(worker), TaskState::InReview);
    let fields = TaskFields {
        scope: Some("範囲".into()),
        ..TaskFields::default()
    };
    world.run(&by(user), &redefine(old, fields));
    let report_of_old = self::task(&world, old).now.in_review.unwrap();
    let mut op = accept(&world, old);
    let reject = refused(world.decide(&by(user), &Op::TaskAccept(op.clone())));
    assert_eq!(
        (reject.code(), reject.rule(), reject.refs.clone()),
        (Code::Blocked, Some(1), vec![(report_of_old.into(), None)])
    );
    let next = reject.next().iter().map(|own| own.name());
    assert!(next.eq(["task accept --meets-current", "task return"]));
    (op.meets_current, op.note) = (true, Some("確かめた".into()));
    let reject = refused(world.decide(&by(worker), &Op::TaskAccept(op.clone())));
    assert_eq!(
        (reject.code(), reject.rule(), reject.refs),
        (Code::NotPermitted, Some(8), vec![(old.into(), None)])
    );
    let outcome = world.run(&by(user), &Op::TaskAccept(op));
    let warning = Warning {
        code: WarningCode::OlderVersion,
        obj: Some((report_of_old.into(), None)),
    };
    assert_eq!(outcome.warnings, [warning]);
    let row = accepted(&outcome);
    assert_eq!((row.task_version.number(), row.meets_current), (2, true));
    let note = &world.texts[&row.note.unwrap()];
    assert_eq!((note.of, note.field), (report_of_old.into(), Field::Note));
    assert_eq!(report_of(&world, report).now.state, ReportState::Returned);

    let goal = world.put_goal(user, &[]);
    let own = world.put_fixed_task(worker, Some(worker), TaskState::InReview);
    world.task_goals.push((own, goal));
    let reject = refused(world.decide(&by(worker), &accepting(&world, own)));
    assert_eq!(
        (reject.code(), reject.rule(), reject.refs.clone()),
        (Code::NotPermitted, Some(22), vec![(goal.into(), None)])
    );
    assert_eq!(reject.next(), [Next::GrantGive]);
    let top = world.put_fixed_task(user, Some(worker), TaskState::InReview);
    let low = world.put_fixed_task(user, None, TaskState::Ready);
    world.put_under(low, top);
    let reject = refused(world.decide(&by(user), &accepting(&world, top)));
    assert_eq!(
        (reject.code(), reject.rule(), reject.refs),
        (Code::Blocked, Some(4), vec![(low.into(), None)])
    );
}

/// WMH-3、18：受け入れ、差し戻せるのは受入待ちだけ。取り消せるのは完了だけ。
#[test]
fn wmh_3_18_only_listed_moves() {
    use TaskState::*;
    for from in TaskState::ALL.iter().copied() {
        let (mut world, [user, other, _, worker, automation]) = team_of_five();
        let task = world.put_fixed_task(user, Some(worker), from);
        // 受入待ちでないTaskには、あるほかの報告を挙げる
        let (_, elsewhere, _) = world.put_report(task, worker, &[]);
        let mut own = accept(&world, task);
        if from != InReview {
            own.report = elsewhere;
        }
        let steps = [
            (Op::TaskAccept(own), (from == InReview).then_some(Done)),
            (
                returning(&world, task),
                (from == InReview).then_some(InProgress),
            ),
            (
                correcting(task),
                (from == TaskState::Done).then_some(InProgress),
            ),
        ];
        for (op, expected) in steps {
            let mut world = world.clone();
            for who in [other, automation] {
                assert!(world.decide(&by(who), &op).is_err());
            }
            match expected {
                None => assert_eq!(
                    why(world.decide(&by(user), &op)),
                    (Reason::WrongState, vec![task.into()])
                ),
                Some(to) => {
                    world.run(&by(user), &op);
                    let now = self::task(&world, task).now;
                    assert_eq!((now.state, now.in_review), (to, None));
                    let live = world.accepted(task).unwrap().is_some();
                    assert_eq!(live, to == TaskState::Done);
                }
            }
        }
    }
}

/// WMH-1：受け入れられるのは、Taskが今指している報告だけ。
#[test]
fn wmh_1_only_the_report_in_review_is_accepted() {
    let (mut world, [user, _, _, worker, _]) = team_of_five();
    let task = world.put_fixed_task(user, Some(worker), TaskState::InReview);
    let first = self::task(&world, task).now.in_review.unwrap();
    let (_, elsewhere, _) = world.put_report(task, worker, &[]);
    let run = report_of(&world, first).run;
    let correction = RunReport {
        corrects: Some(first),
        ..told(Reported::Run(run), Ending::Succeeded)
    };
    world.run(&by(worker), &Op::RunReport(correction));
    // 読んだ後に訂正されていれば、前の報告では受け入れられない
    for (report, reason) in [
        (first, Reason::OtherReport),
        (elsewhere, Reason::OtherReport),
        (ReportId(Ulid::from_bits(5)), Reason::NotFound),
    ] {
        let own = TaskAccept {
            report,
            ..accept(&world, task)
        };
        let got = world.decide(&by(user), &Op::TaskAccept(own));
        assert_eq!(why(got), (reason, vec![report.into()]));
    }
    let new = accept(&world, task);
    let outcome = world.run(&by(user), &Op::TaskAccept(new.clone()));
    assert_eq!(accepted(&outcome).report, new.report);
}

/// WMH-11：受け入れと差し戻しには、読んだときの更新番号が必ず要る。
#[test]
fn wmh_11_a_judgement_names_what_was_read() {
    let (mut world, [user, _, _, worker, _]) = team_of_five();
    let task = world.put_fixed_task(user, Some(worker), TaskState::InReview);
    let of = |expect| {
        let accept = TaskAccept {
            expect,
            ..accept(&world, task)
        };
        let back = TaskReturn {
            task,
            expect,
            reason: "理由".into(),
        };
        [Op::TaskAccept(accept), Op::TaskReturn(back)]
    };
    let [missing, wrong] = [None, Some(Rev(9))].map(of);
    for op in missing {
        let reject = refused(world.decide(&by(user), &op));
        assert_eq!(
            (reject.code(), reject.missing()),
            (Code::InvalidInput, vec![Input::Expect])
        );
    }
    for op in wrong {
        let changed = Reason::Changed { now: Rev(2) };
        assert_eq!(
            why(world.decide(&by(user), &op)),
            (changed, vec![task.into()])
        );
    }
}

/// WMH-4、17：子がすべて完了するまで、受け入れられない。読めない子は示さない。
#[test]
fn wmh_4_17_children_come_first() {
    let (mut world, [user, _, lead, worker, _]) = team_of_five();
    let top = world.put_fixed_task(user, Some(worker), TaskState::InReview);
    let states = [TaskState::Done, TaskState::InReview, TaskState::Cancelled];
    let [done, open, gone] = states.map(|state| {
        let child = world.put_fixed_task(lead, Some(worker), state);
        world.put_under(child, top);
        child
    });
    let op = accepting(&world, top);
    let accept = Power::Right(Right::Accept);
    world.run(&by(lead), &give(open, accept, user, false));
    let open_ones = vec![Obj::from(open), gone.into()];
    assert_eq!(
        why(world.decide(&by(user), &op)),
        (Reason::ChildrenOpen, open_ones)
    );
    close(&mut world, open.into());
    close(&mut world, done.into());
    let got = world.decide(&by(user), &op);
    assert_eq!(why(got), (Reason::ChildrenOpen, vec![gone.into()]));
    // 不要になった子は、親から外す
    let leave = TaskEdit {
        parent: Some(None),
        reason: Some("理由".into()),
        ..edit(gone)
    };
    world.run(&by(user), &Op::TaskEdit(leave));
    let op = accepting(&world, top);
    assert_eq!(
        why(world.decide(&by(user), &op)),
        (Reason::HiddenBlocks, vec![top.into()])
    );
    let mut human = by(user);
    human.given.reader_arg = Some(Reader::Human);
    world.run(&human, &accepting(&world, open));
    world.run(&by(user), &accepting(&world, top));
}

/// WMH-22：エージェントは、自分が実行した結果と、自分が記録した報告を、許可なしに受け入れられない。
#[test]
fn wmh_22_an_agent_needs_a_permit_for_its_own_result() {
    let (mut world, [user, _, lead, worker, _]) = team_of_five();
    let goal = world.put_goal(user, &[]);
    let put = |world: &mut World, executor| {
        let task = world.put_fixed_task(lead, Some(executor), TaskState::InReview);
        world.task_goals.push((task, goal));
        task
    };
    let own = put(&mut world, lead);
    assert_eq!(
        why(world.decide(&by(lead), &accepting(&world, own))),
        (Reason::OwnResult, vec![goal.into()])
    );
    // 差し戻すのは、自分の結果でもよい
    assert!(world.decide(&by(lead), &returning(&world, own)).is_ok());

    // 自分が記録した、人の実行の報告
    let recorded = world.put_fixed_task(lead, Some(user), TaskState::InProgress);
    let request = Request {
        source: Ref::parse("acz:thread/01QAP30VM0P3WHJWZ8S2GTZJ0Y#turn=2"),
        ..by(lead)
    };
    let report = RunReport {
        executor: Some(user),
        ..told(Reported::Task(recorded, None), Ending::Succeeded)
    };
    world.run(&request, &Op::RunReport(report));
    let got = world.decide(&by(lead), &accepting(&world, recorded));
    assert_eq!(why(got).0, Reason::OwnResult);

    // ほかの人の結果なら、許可は要らない
    let theirs = put(&mut world, worker);
    let outcome = world.run(&by(lead), &accepting(&world, theirs));
    let row = accepted(&outcome);
    assert_eq!((row.own_result, row.by_entrusted), (false, false));

    // 許した人が立場を失えば、許可は効かない
    let director = {
        world.run(&by(user), &add_actor(ActorKind::Agent, false));
        *world.actors.last().unwrap()
    };
    let upper = world.put_goal(director, &[]);
    world.task_goals.push((own, upper));
    world.run(&by(director), &give(own, Power::OwnResults, lead, false));
    let mut lost = world.clone();
    let on = Node::Goal(upper);
    let take = GrantTakeOver { on, expect: None };
    lost.run(&by(user), &Op::GrantTakeOver(take));
    let got = lost.decide(&by(lead), &accepting(&lost, own));
    assert_eq!(why(got).0, Reason::OwnResult);
    let outcome = world.run(&by(lead), &accepting(&world, own));
    let row = accepted(&outcome);
    assert_eq!((row.own_result, row.by_entrusted), (true, false));
}

/// WMH-17、22：許可は、受けた本人にだけ効く。許せる相手は、読めるものだけを示す。
#[test]
fn wmh_17_22_a_permit_is_for_one_agent() {
    let (mut world, [user, _, lead, worker, _]) = team_of_five();
    let goal = world.put_goal(user, &[]);
    let task = world.put_fixed_task(lead, Some(lead), TaskState::InReview);
    world.task_goals.push((task, goal));
    world.run(&by(user), &give(task, Power::OwnResults, worker, false));
    let got = world.decide(&by(lead), &accepting(&world, task));
    assert_eq!(why(got), (Reason::OwnResult, vec![goal.into()]));
    close(&mut world, goal.into());
    let got = world.decide(&by(lead), &accepting(&world, task));
    assert_eq!(why(got), (Reason::OwnResult, vec![]));

    // 互いに任せ合っていても、本人の受入は、任せた相手による受入ではない
    world.put_entrusted(&[(lead, worker), (worker, lead)], EntrustedBy::Grant);
    world.run(&by(user), &give(task, Power::OwnResults, lead, false));
    let row = accepted(&world.run(&by(lead), &accepting(&world, task)));
    assert_eq!((row.own_result, row.by_entrusted), (true, false));
}

/// WMH-23：自動処理は、受入を任されていても判断できない。
#[test]
fn wmh_23_automation_does_not_judge() {
    let (mut world, [user, _, _, worker, automation]) = team_of_five();
    for state in [TaskState::InReview, TaskState::Done] {
        let task = world.put_fixed_task(user, Some(worker), state);
        let right = Power::Right(Right::Accept);
        world.run(&by(user), &give(task, right, automation, false));
        let ops = match state {
            TaskState::InReview => vec![accepting(&world, task), returning(&world, task)],
            _ => vec![correcting(task)],
        };
        for op in ops {
            let got = world.decide(&by(automation), &op);
            assert_eq!(
                why(got),
                (Reason::AutomationCannotDecide, vec![task.into()])
            );
        }
    }
}

/// WMH-22、25：三つの印。自分の結果か、本人が任せた相手による受入か、本人の側が代理で記録したか。
#[test]
fn wmh_22_25_three_marks() {
    let (mut world, [user, _, lead, worker, _]) = team_of_five();
    world.run(&by(user), &add_actor(ActorKind::Agent, false));
    let other = *world.actors.last().unwrap();
    // leadは、workerに任せたことがある
    world.put_entrusted(&[(lead, worker)], EntrustedBy::Grant);
    for (executor, request, own_result, by_entrusted, recorded) in [
        // 人は、自分の結果を受け入れてよい
        (user, by(user), true, false, None),
        (lead, by(user), false, false, None),
        (lead, by(worker), false, true, None),
        (worker, by(lead), false, false, None),
        // 代理：本人、本人が任せた相手、ほかのエージェント
        (lead, proxy(lead, user), false, false, Some(true)),
        (lead, proxy(worker, user), false, false, Some(true)),
        (lead, proxy(other, user), false, false, Some(false)),
        (worker, proxy(lead, user), false, false, Some(false)),
        (user, proxy(lead, user), true, false, Some(false)),
    ] {
        let mut world = world.clone();
        let task = world.put_fixed_task(user, Some(executor), TaskState::InReview);
        for who in [lead, worker] {
            world.run(
                &by(user),
                &give(task, Power::Right(Right::Accept), who, false),
            );
        }
        // 人が任せたことは、任せた相手に数えない
        let outcome = world.run(&request, &accepting(&world, task));
        let row = accepted(&outcome);
        assert_eq!(
            (row.own_result, row.by_entrusted),
            (own_result, by_entrusted),
            "{executor:?} {request:?}"
        );
        let noted = proxies(&outcome);
        let marks: Vec<_> = noted.iter().map(|own| own.own_result).collect();
        assert_eq!(marks, Vec::from_iter(recorded), "{executor:?} {request:?}");
        for own in noted {
            assert_eq!((own.obj, own.decision), (task.into(), Decision::Accept));
            assert_eq!((own.version, own.record), (Ver::new(1), Some(row.id.0)));
        }
    }
    // 人が実行し、leadが報告を記録した。記録したleadの受入の記録には、印が付く。leadが任せた相手には付かない
    let task = world.put_fixed_task(user, Some(user), TaskState::InProgress);
    let request = Request {
        source: Ref::parse("acz:thread/01QAP30VM0P3WHJWZ8S2GTZJ0Y#turn=2"),
        ..by(lead)
    };
    let report = RunReport {
        executor: Some(user),
        ..told(Reported::Task(task, None), Ending::Succeeded)
    };
    world.run(&request, &Op::RunReport(report));
    for (who, expected) in [(lead, true), (worker, false), (other, false)] {
        let mut world = world.clone();
        let outcome = world.run(&proxy(who, user), &accepting(&world, task));
        let [own] = &proxies(&outcome)[..] else {
            panic!()
        };
        assert_eq!(own.own_result, expected, "{who:?}");
    }
}

/// WMH-25：差し戻しの代理の記録は報告を、受入の訂正の代理の記録は受入を指す。発端は、どれもTaskに結ぶ。
#[test]
fn wmh_25_what_a_proxy_of_a_judgement_names() {
    let (mut world, [user, _, _, worker, _]) = team_of_five();
    let task = world.put_fixed_task(user, Some(worker), TaskState::InReview);
    let report = self::task(&world, task).now.in_review.unwrap();
    let mut other = world.clone();
    let back = other.run(&proxy(worker, user), &returning(&world, task));
    flow::check_source(
        &other,
        &proxy(worker, user),
        &returning(&world, task),
        &back,
    );
    let op = accepting(&world, task);
    let outcome = world.run(&proxy(worker, user), &op);
    flow::check_source(&world, &proxy(worker, user), &op, &outcome);
    let row = accepted(&outcome);
    let undone = world.run(&proxy(worker, user), &correcting(task));
    flow::check_source(&world, &proxy(worker, user), &correcting(task), &undone);
    for (outcome, decision, record, kind) in [
        (back, Decision::Return, report.0, ReturnKind::Returned),
        (undone, Decision::Correct, row.id.0, ReturnKind::Withdrawn),
    ] {
        let [own] = &proxies(&outcome)[..] else {
            panic!()
        };
        assert_eq!((own.decision, own.record), (decision, Some(record)));
        assert_eq!((own.obj, own.own_result), (task.into(), false));
        // 理由は報告に書き、報告の履歴にだけ付ける
        let ends = outcome.changes.iter().find_map(|change| match change {
            Change::End(End::Report {
                id, kind, reason, ..
            }) => Some((*id, *kind, *reason)),
            _ => None,
        });
        let (id, told, reason) = ends.unwrap();
        assert_eq!((id, told), (report, kind));
        let text = outcome.changes.iter().find_map(|change| match change {
            Change::Text(own) if own.id == reason => Some((own.of, own.field)),
            _ => None,
        });
        assert_eq!(text, Some((report.into(), Field::Reason)));
        let reasoned = outcome.changes.iter().filter_map(|change| match change {
            Change::Event(own) => own.reason.map(|id| (own.obj, id)),
            _ => None,
        });
        assert!(reasoned.eq([(report.into(), reason)]));
    }
}

/// 3章：親が終わっていれば、受入を訂正できない。親を読めなければ、終わったかも知らせない。
#[test]
fn wmh_4_17_an_ended_parent_keeps_the_acceptance() {
    let (mut world, [user, _, _, worker, _]) = team_of_five();
    for state in TaskState::ALL.iter().copied() {
        let parent = world.put_fixed_task(user, Some(worker), state);
        let child = world.put_fixed_task(user, Some(worker), TaskState::Done);
        world.put_under(child, parent);
        let got = world.decide(&by(user), &correcting(child));
        match state {
            TaskState::Done | TaskState::Cancelled => {
                assert_eq!(why(got), (Reason::WrongState, vec![parent.into()]));
            }
            _ => assert!(got.is_ok(), "{got:?}"),
        }
        close(&mut world, parent.into());
        let got = world.decide(&by(user), &correcting(child));
        assert_eq!(why(got), (Reason::Withheld, vec![parent.into()]));
    }
}

/// 3章「依存と待つ理由」：取り消した受入を使い始めた相手を知らせる。読めない相手は知らせず、止めない。
#[test]
fn a_correction_tells_who_used_it() {
    let (mut world, [user, _, _, worker, _]) = team_of_five();
    let put = |world: &mut World, on| {
        let task = world.put_fixed_task(user, Some(worker), TaskState::InProgress);
        world.put_dependency(task, on, false);
        task
    };
    let on = world.put_fixed_task(user, Some(worker), TaskState::InReview);
    let before = put(&mut world, on);
    world.put_running(before, worker);
    world.run(&by(user), &accepting(&world, on));
    let row = world.accepted(on).unwrap().unwrap();
    let [used, hidden, waiting] = [0; 3].map(|_| put(&mut world, on));
    let runs = [used, hidden].map(|task| world.put_running(task, worker));
    close(&mut world, hidden.into());
    let _ = waiting;

    // 評価の根拠にしたGoal。評価し直していれば、最後のものだけを見る
    let goals = [true, false].map(|last| {
        let goal = world.put_goal(user, &[]);
        let Some(Object::Goal(own)) = world.objects.get_mut(&goal.into()) else {
            panic!()
        };
        own.now.version.now = Ver::new(1);
        let (criterion, revision) = own.now.draft.as_ref().unwrap().criteria[0];
        let evidence = (RefId(Ulid::from_bits(6)), Some(row.id));
        for used in [true, last] {
            world.assessments.push(Assessment {
                id: AssessmentId(Ulid::from_bits(6)),
                goal,
                criterion,
                revision,
                result: Assessed::Met,
                evidence: Vec::from_iter(used.then_some(evidence)),
                children: vec![],
                note: None,
                act: row.act,
            });
        }
        goal
    });
    let outcome = world.run(&by(user), &correcting(on));
    let warned = [(used.into(), None), (goals[0].into(), Ver::new(1))];
    let warned = warned.map(|obj| Warning {
        code: WarningCode::UsedBy,
        obj: Some(obj),
    });
    assert_eq!(outcome.warnings, warned);
    assert_eq!(outcome.items.len(), 2);
    for run in runs {
        assert_eq!(runs::run_of(&world, run).now.state, RunState::Running);
    }
    assert!(world.used_corrected(used, on).unwrap());
    assert!(!world.used_corrected(before, on).unwrap());
}

/// WMH-17：報告を読めない相手は、Taskを読めても、受け入れも、差し戻しも、訂正もできない。
#[test]
fn wmh_17_the_report_is_read_first() {
    let (mut world, [user, _, _, worker, _]) = team_of_five();
    for state in [TaskState::InReview, TaskState::Done] {
        let task = world.put_fixed_task(user, Some(worker), state);
        let live = world.accepted(task).unwrap().map(|own| own.report);
        let report = self::task(&world, task).now.in_review.or(live).unwrap();
        close(&mut world, report.into());
        let ops = match state {
            TaskState::InReview => vec![accepting(&world, task), returning(&world, task)],
            _ => vec![correcting(task)],
        };
        for op in ops {
            let got = world.decide(&by(user), &op);
            assert_eq!(why(got), (Reason::Withheld, vec![report.into()]));
        }
    }
}

/// WMH-33：注記と理由は、報告の値と、書いたエージェントの会話の値の、両方に従う。対象の値は変わらない。
#[test]
fn wmh_33_a_judgement_is_as_closed_as_the_conversation() {
    let (mut world, [user, _, lead, worker, _]) = team_of_five();
    let task = world.put_fixed_task(lead, Some(worker), TaskState::InReview);
    let mut request = by(lead);
    request.conversation = Conversation::Value(deny("codex"));
    let own = TaskAccept {
        note: Some("注記".into()),
        ..accept(&world, task)
    };
    for op in [Op::TaskAccept(own), returning(&world, task)] {
        for (request, limited) in [(&request, true), (&proxy(lead, user), true)] {
            let mut world = world.clone();
            world.run(
                &by(lead),
                &give(task, Power::Right(Right::Accept), user, false),
            );
            let op = match op.clone() {
                Op::TaskAccept(own) => Op::TaskAccept(TaskAccept {
                    expect: Some(Rev(3)),
                    ..own
                }),
                Op::TaskReturn(own) => Op::TaskReturn(TaskReturn {
                    expect: Some(Rev(3)),
                    ..own
                }),
                other => other,
            };
            let before = world.objects[&task.into()].audience().cloned();
            let outcome = world.run(request, &op);
            assert_eq!(world.objects[&task.into()].audience().cloned(), before);
            let texts = outcome.changes.iter().filter_map(|change| match change {
                Change::Text(own) if own.of.kind == Kind::Report => Some(own),
                _ => None,
            });
            let texts: Vec<_> = texts.collect();
            assert_eq!(texts.len(), 1);
            assert_eq!(texts[0].audience.is_some(), limited);
            let told = texts[0].audience.as_ref().unwrap();
            let shut = !told.readable(&Reader::Ai(provider("codex")));
            assert_eq!(shut, request.conversation != Conversation::NotGiven);
        }
    }
}
