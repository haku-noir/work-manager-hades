//! Taskの中止と再開の試験。別の判定は、前の世界と入力から、あるはずの世界を作って比べる。

use std::{collections::BTreeSet, vec};

use super::{examples::refused, tasks::*, *};

// ---- 別の判定 ----

/// 下のTaskのすべて。親をさかのぼって見る。
fn below(world: &World, top: TaskId) -> Vec<TaskId> {
    let under = |own: &Task| {
        let (mut at, mut found) = (own.now.parent, false);
        while let Some(id) = at {
            found |= id == top;
            at = task(world, id).now.parent;
        }
        found
    };
    let tasks = world.objects.values().filter_map(|own| match own {
        Object::Task(own) if under(own) => Some(own.id),
        _ => None,
    });
    tasks.collect()
}

fn is_open(world: &World, id: TaskId) -> bool {
    !is_over(world, id.into())
}

/// 残るか。挙げたものと、残るものの子で、読めないもの。
fn stays(world: &World, cancel: &TaskCancel, reader: &Reader, id: TaskId) -> bool {
    let parent = task(world, id).now.parent.filter(|_| id != cancel.task);
    let hidden = !shown(world, id.into(), reader);
    let under = |parent| hidden && stays(world, cancel, reader, parent);
    cancel.keep.contains(&id) || parent.is_some_and(under)
}

/// 中止するTaskと、残るTask。
fn split(world: &World, cancel: &TaskCancel, reader: &Reader) -> [Vec<TaskId>; 2] {
    let all = below(world, cancel.task).into_iter();
    let (kept, mut gone): (Vec<_>, Vec<_>) = all
        .filter(|id| is_open(world, *id))
        .partition(|id| stays(world, cancel, reader, *id));
    gone.push(cancel.task);
    [gone, kept]
}

/// 3章と5章の条件。`own` は、読めて、更新番号の合う相手。
pub fn allowed(world: &World, op: &Op, own: &Task, judge: &Actor, reader: &Reader) -> bool {
    let (on, now) = (Node::Task(own.id), &own.now);
    let manages = holds(world, judge.id, Right::Manage, on);
    let decides = judge.kind != ActorKind::Automation;
    match op {
        Op::TaskCancel(cancel) => {
            let makes = now.state == TaskState::Draft && own.made.by == judge.id;
            let all = below(world, own.id);
            let fits = |id: &TaskId| all.contains(id) && is_open(world, *id);
            let shows = |id: &TaskId| shown(world, (*id).into(), reader);
            let running = |id: &TaskId| world.running(*id).unwrap().is_some();
            decides
                && (manages || makes)
                && filled(&cancel.reason).is_some()
                && is_open(world, own.id)
                && cancel.keep.iter().all(|id| shows(id) && fits(id))
                && (cancel.end_runs || !split(world, cancel, reader)[0].iter().any(running))
        }
        Op::TaskReopen(reopen) => {
            let ended = |id: TaskId| !is_open(world, id);
            let leaves =
                |id: TaskId| ended(id) || holds(world, judge.id, Right::Plan, Node::Task(id));
            decides
                && manages
                && filled(&reopen.reason).is_some()
                && now.state == TaskState::Cancelled
                && match (now.parent, reopen.detach) {
                    (None, detach) => !detach,
                    (Some(id), true) => shown(world, id.into(), reader) && leaves(id),
                    (Some(id), false) => shown(world, id.into(), reader) && !ended(id),
                }
        }
        other => panic!("{other:?}"),
    }
}

type Told = (Obj, EventKind, Option<Value>, Option<Value>, bool);

/// 通った中止か再開の、前と後を比べる。
pub fn check(
    world: &World,
    old: &World,
    request: &Request,
    op: &Op,
    outcome: &Outcome,
    seen: &mut BTreeSet<String>,
) {
    let act = outcome.act;
    let reader = reader_of(request);
    let mut expected = old.objects.clone();
    let mut told: Vec<Told> = Vec::new();
    let mut changed: BTreeSet<Obj> = BTreeSet::new();
    fn own(all: &mut std::collections::BTreeMap<Obj, Object>, id: TaskId) -> &mut TaskNow {
        match all.get_mut(&id.into()) {
            Some(Object::Task(own)) => &mut own.now,
            other => panic!("{other:?}"),
        }
    }
    let state = |own: TaskState| Some(Value::State(State::Task(own)));
    let (target, reason, decision) = match op {
        Op::TaskCancel(cancel) => {
            let [gone, kept] = split(old, cancel, reader);
            let unseen = |id: &TaskId| !shown(old, (*id).into(), reader);
            let hidden = kept.iter().any(unseen);
            let leaves = |id: &TaskId| {
                let parent = task(old, *id).now.parent;
                parent.is_some_and(|own| gone.contains(&own))
            };
            let kept: Vec<_> = kept.into_iter().filter(leaves).collect();
            for id in &gone {
                let now = own(&mut expected, *id);
                let from = std::mem::replace(&mut now.state, TaskState::Cancelled);
                let report = now.in_review.take();
                let direct = *id == cancel.task;
                let to = state(TaskState::Cancelled);
                told.push(((*id).into(), EventKind::State, state(from), to, direct));
                changed.insert((*id).into());
                let runs = old.objects.values().filter_map(|own| match own {
                    Object::Run(own) if own.task == *id => Some(own),
                    _ => None,
                });
                for run in runs.filter(|own| own.now.state == RunState::Running) {
                    let Some(Object::Run(own)) = expected.get_mut(&run.id.into()) else {
                        panic!()
                    };
                    own.now.state = RunState::Unknown;
                    let states = [RunState::Running, RunState::Unknown];
                    let [from, to] = states.map(|own| Some(Value::State(State::Run(own))));
                    told.push((run.id.into(), EventKind::Run, from, to, false));
                    changed.insert(run.id.into());
                    seen.insert("実行を不明にする".into());
                }
                if let Some(id) = report {
                    let Some(Object::Report(own)) = expected.get_mut(&id.into()) else {
                        panic!()
                    };
                    own.now.state = ReportState::Recorded;
                    let states = [ReportState::Pending, ReportState::Recorded];
                    let [from, to] = states.map(|own| Some(Value::State(State::Report(own))));
                    told.push((id.into(), EventKind::Acceptance, from, to, false));
                    changed.insert(id.into());
                    seen.insert("報告を受入から外す".into());
                }
            }
            for id in &kept {
                let from = own(&mut expected, *id).parent.take();
                let from = from.map(|id| Value::Obj(id.into()));
                told.push(((*id).into(), EventKind::Link, from, None, false));
                changed.insert((*id).into());
            }
            for (name, happened) in [
                ("下も中止する", gone.len() > 1),
                ("残して親から外す", !kept.is_empty()),
                ("読めない下も中止する", gone.iter().any(unseen)),
                ("読めない下を残す", hidden),
            ] {
                seen.extend(happened.then(|| name.into()));
            }
            (cancel.task, &cancel.reason, Decision::Cancel)
        }
        Op::TaskReopen(reopen) => {
            let id = reopen.task;
            let now = own(&mut expected, id);
            now.state = TaskState::Draft;
            let parent = now.parent.filter(|_| reopen.detach);
            let (from, to) = (state(TaskState::Cancelled), state(TaskState::Draft));
            told.push((id.into(), EventKind::State, from, to, true));
            changed.insert(id.into());
            if let Some(parent) = parent {
                now.parent = None;
                let from = Some(Value::Obj(parent.into()));
                told.push((id.into(), EventKind::Link, from, None, false));
                changed.insert(parent.into());
                seen.insert("外して再開する".into());
            }
            (id, &reopen.reason, Decision::Reopen)
        }
        other => panic!("{other:?}"),
    };
    // WMH-2、18、20：変わるのはこれだけ。更新番号は1ずつ増える
    for obj in &changed {
        expected.get_mut(obj).unwrap().rev_mut().0 += 1;
    }
    assert_eq!(world.objects, expected, "{op:?}");
    assert_eq!(world.task_versions, old.task_versions);
    assert_eq!(world.dependencies, old.dependencies);
    assert_eq!(
        (&world.task_goals, &world.project_links),
        (&old.task_goals, &old.project_links)
    );
    assert_eq!(
        (&world.handed, &world.entrusted),
        (&old.handed, &old.entrusted)
    );
    assert_eq!(world.waits, old.waits);

    // WMH-17：前から読めなかったものは返さない。指定したものが先
    let items: Vec<_> = outcome.items.iter().map(|own| own.obj).collect();
    let shows = changed
        .iter()
        .copied()
        .filter(|obj| shown(old, *obj, reader));
    assert_eq!(items[0], target.into());
    assert_eq!(items.len(), items.iter().collect::<BTreeSet<_>>().len());
    assert_eq!(
        items.iter().copied().collect::<BTreeSet<_>>(),
        shows.collect()
    );
    for item in &outcome.items {
        let own = &world.objects[&item.obj];
        assert_eq!(
            (item.rev, item.version, item.made),
            (own.rev(), flow::version_of(own), false)
        );
    }
    assert_eq!((others(outcome), outcome.grant), (&[][..], None));

    // WMH-13：履歴。理由は、指定したTaskの状態の履歴にだけ付く
    let mut texts = outcome.changes.iter().filter_map(|change| match change {
        Change::Text(own) if own.field == Field::Reason => Some(own),
        _ => None,
    });
    let text = texts.next().unwrap();
    assert_eq!(
        (&text.body, text.of, texts.next()),
        (reason, target.into(), None)
    );
    let events = outcome.changes.iter().filter_map(|change| match change {
        Change::Event(own) => Some(own),
        _ => None,
    });
    let mut happened: Vec<Told> = Vec::new();
    for own in events {
        assert_eq!(
            (own.version, own.field),
            (flow::version_of(&world.objects[&own.obj]), None)
        );
        assert!(own.reason.is_none_or(|id| id == text.id));
        let (from, to) = (own.from.clone(), own.to.clone());
        happened.push((own.obj, own.kind, from, to, own.reason.is_some()));
    }
    assert_eq!(happened.len(), told.len(), "{happened:?} {told:?}");
    assert!(
        told.iter().all(|own| happened.contains(own)),
        "{happened:?} {told:?}"
    );

    // WMH-25：代理の記録は、指定したTaskに一つ
    let proxies = outcome.changes.iter().filter_map(|change| match change {
        Change::Add(Fixed::Proxy(own)) => Some((own.obj, own.version, own.decision, own.act)),
        _ => None,
    });
    let version = flow::version_of(&world.objects[&target.into()]);
    let noted = (act.by != act.decided_by).then_some((target.into(), version, decision, act));
    assert!(proxies.eq(noted));
}

// ---- 場面 ----

fn cancel(task: TaskId, keep: &[TaskId], end_runs: bool) -> Op {
    Op::TaskCancel(TaskCancel {
        task,
        expect: None,
        reason: "理由".into(),
        keep: keep.into(),
        end_runs,
    })
}

fn reopen(task: TaskId, detach: bool) -> Op {
    Op::TaskReopen(TaskReopen {
        task,
        expect: None,
        reason: "理由".into(),
        detach,
    })
}

fn deny_ai(world: &mut World, obj: Obj, name: &str) {
    let own = world.objects.get_mut(&obj).unwrap();
    own.audience_mut().unwrap().ai = deny(name);
}

fn for_codex(person: ActorId) -> Request {
    let mut request = by(person);
    request.given.reader_arg = Some(Reader::Ai(provider("codex")));
    request
}

fn states<const N: usize>(world: &World, all: [TaskId; N]) -> [TaskState; N] {
    all.map(|id| task(world, id).now.state)
}

/// WMH-18：中止できるのは、終わっていないTaskだけ。再開できるのは、中止したTaskだけ。
#[test]
fn wmh_18_only_open_tasks_are_cancelled() {
    use TaskState::*;
    for from in TaskState::ALL.iter().copied() {
        let (mut world, [user, other, ..]) = team_of_five();
        let task = world.put_fixed_task(user, None, from);
        for (op, expected) in [
            (cancel(task, &[], false), !matches!(from, Done | Cancelled)),
            (reopen(task, false), from == Cancelled),
        ] {
            let got = world.decide(&by(user), &op);
            match expected {
                true => assert!(got.is_ok(), "{got:?}"),
                false => assert_eq!(why(got), (Reason::WrongState, vec![task.into()])),
            }
            let got = why(world.decide(&by(other), &op));
            assert_eq!(
                got,
                (no_right(Kind::Task, &[Right::Manage]), vec![task.into()])
            );
        }
    }
    let (mut world, [user, ..]) = team_of_five();
    let task = world.put_fixed_task(user, None, Ready);
    let mut quiet = cancel(task, &[], false);
    let Op::TaskCancel(own) = &mut quiet else {
        panic!()
    };
    own.reason = " ".into();
    let reject = refused(world.decide(&by(user), &quiet));
    assert_eq!(
        (reject.code(), reject.missing()),
        (Code::InvalidInput, vec![Input::Reason])
    );
}

/// 3章「親と子」、5章：親の中止は、ほかの人が決定権者の下のTaskにも及ぶ。残したものは独立する。
#[test]
fn wmh_20_a_parent_takes_the_open_ones_along() {
    use TaskState::*;
    let (mut world, [user, _, lead, worker, _]) = team_of_five();
    let put = |world: &mut World, owner, state, parent: Option<TaskId>| {
        let id = world.put_fixed_task(owner, None, state);
        parent
            .into_iter()
            .for_each(|parent| world.put_under(id, parent));
        id
    };
    let top = put(&mut world, user, InProgress, None);
    let one = put(&mut world, lead, Ready, Some(top));
    let low = put(&mut world, worker, InReview, Some(one));
    let done = put(&mut world, lead, Done, Some(top));
    let two = put(&mut world, lead, InProgress, Some(top));
    let under = put(&mut world, worker, Draft, Some(two));
    let all = [top, one, low, done, two, under];
    // 下のTaskの権利は、親の中止でだけ及ぶ
    for op in [cancel(one, &[], false), edit_title(one)] {
        let got = why(world.decide(&by(user), &op));
        assert_eq!(
            got,
            (no_right(Kind::Task, &[Right::Manage]), vec![one.into()])
        );
    }

    let mut every = world.clone();
    every.run(&by(user), &cancel(top, &[], false));
    assert_eq!(
        states(&every, all),
        [Cancelled, Cancelled, Cancelled, Done, Cancelled, Cancelled]
    );
    // `keep` に挙げたものだけが残る。その下も、挙げなければ中止する
    let outcome = world.run(&by(user), &cancel(top, &[two, low], false));
    assert_eq!(
        states(&world, all),
        [Cancelled, Cancelled, InReview, Done, InProgress, Cancelled]
    );
    let parents = all.map(|id| task(&world, id).now.parent);
    assert_eq!(parents, [None, Some(top), None, Some(top), None, Some(two)]);
    let order: Vec<_> = outcome.items.iter().map(|own| own.obj).collect();
    assert_eq!(order, [top, one, under, low, two].map(Obj::from));
    // 理由は、指定したTaskにだけ付く
    let reasons = outcome.changes.iter().filter_map(|change| match change {
        Change::Event(own) => own.reason.map(|_| own.obj),
        _ => None,
    });
    assert!(reasons.eq([Obj::from(top)]));

    // 残せるのは、下の終わっていないTaskだけ
    let top = put(&mut world, user, Ready, None);
    let ended = put(&mut world, user, Done, Some(top));
    for keep in [ended, two, top] {
        let got = world.decide(&by(user), &cancel(top, &[keep], false));
        assert_eq!(why(got), (Reason::Unfit(Input::Keep), vec![keep.into()]));
    }
}

fn edit_title(task: TaskId) -> Op {
    Op::TaskEdit(TaskEdit {
        title: Some("別".into()),
        ..edit(task)
    })
}

/// 残したTaskの下は、残したTaskに付いたまま残せる。
#[test]
fn a_kept_branch_stays_together() {
    let (mut world, [user, ..]) = team_of_five();
    let [top, one, low] = [user; 3].map(|own| world.put_fixed_task(own, None, TaskState::Ready));
    world.put_under(one, top);
    world.put_under(low, one);
    let outcome = world.run(&by(user), &cancel(top, &[one, low], false));
    let parents = [one, low].map(|id| task(&world, id).now.parent);
    assert_eq!(parents, [None, Some(one)]);
    assert_eq!(outcome.items.len(), 2);
}

/// WMH-2：動いている実行があれば、終わらせるか、不明にしないと中止できない。下のTaskの分も同じ。
#[test]
fn wmh_2_runs_are_settled_first() {
    let (mut world, [user, other, _, worker, _]) = team_of_five();
    let [top, low, free] =
        [user, other, user].map(|own| world.put_fixed_task(own, None, TaskState::InProgress));
    world.put_under(low, top);
    let [run, _] = [low, free].map(|task| world.put_running(task, worker));
    let reject = refused(world.decide(&by(user), &cancel(top, &[], false)));
    assert_eq!((reject.reason, reject.rule()), (Reason::RunsLeft, Some(2)));
    assert_eq!(reject.next(), [Next::RunSettle, Next::CancelEndRuns]);
    assert_eq!(reject.refs, [(run.into(), None)]);
    // 残すTaskの実行は、止まる理由にならず、そのまま動く
    let mut kept = world.clone();
    kept.run(&by(user), &cancel(top, &[low], false));
    assert_eq!(kept.running(low), Ok(Some(run)));
    world.run(&by(user), &cancel(top, &[], true));
    assert_eq!(world.running(low), Ok(None));
    assert!(world.running(free).unwrap().is_some());
}

/// WMH-17：読めない下のTaskも一緒に中止し、返事には示さない。実行で止まるときも、どれかを示さない。
#[test]
fn wmh_17_a_withheld_child_is_cancelled_quietly() {
    let (mut world, [user, other, _, worker, _]) = team_of_five();
    let [top, hidden, low] =
        [user, other, user].map(|own| world.put_fixed_task(own, None, TaskState::InProgress));
    world.put_under(hidden, top);
    world.put_under(low, hidden);
    let run = world.put_running(hidden, worker);
    deny_ai(&mut world, hidden.into(), "codex");
    let request = for_codex(user);
    let got = world.decide(&request, &cancel(top, &[], false));
    assert_eq!(why(got), (Reason::HiddenBlocks, vec![top.into()]));
    let got = world.decide(&request, &cancel(top, &[hidden], true));
    assert_eq!(why(got), (Reason::Withheld, vec![hidden.into()]));
    let outcome = world.run(&request, &cancel(top, &[], true));
    let items: Vec<_> = outcome.items.iter().map(|own| own.obj).collect();
    assert_eq!(items, [top, low].map(Obj::from));
    assert_eq!(
        states(&world, [top, hidden, low]),
        [TaskState::Cancelled; 3]
    );
    let Object::Run(own) = &world.objects[&run.into()] else {
        panic!()
    };
    assert_eq!(own.now.state, RunState::Unknown);
}

/// 5章：下書きの間は、起票者も中止できる。依頼した後と、中止した後の再開はできない。
#[test]
fn the_maker_cancels_only_a_draft() {
    let (mut world, [user, _, agent, ..]) = team_of_five();
    let task = added(&mut world, &by(agent), whole(user));
    let mut asked = world.clone();
    asked.run(
        &proxy(agent, user),
        &Op::TaskReady(TaskStep { task, expect: None }),
    );
    assert_eq!(
        why(asked.decide(&by(agent), &cancel(task, &[], false))).0,
        no_right(Kind::Task, &[Right::Manage])
    );
    world.run(&by(agent), &cancel(task, &[], false));
    assert_eq!(
        why(world.decide(&by(agent), &reopen(task, false))).0,
        no_right(Kind::Task, &[Right::Manage])
    );
    world.run(&proxy(agent, user), &reopen(task, false));
    assert_eq!(states(&world, [task]), [TaskState::Draft]);
}

/// WMH-20：親が終わっていれば、親から外さないと再開できない。
#[test]
fn wmh_20_a_task_comes_back_under_an_open_parent_only() {
    let (mut world, [user, _, _, worker, _]) = team_of_five();
    let [top, low] = [user, worker].map(|own| world.put_fixed_task(own, None, TaskState::Ready));
    world.put_under(low, top);
    let mut open = world.clone();
    world.run(&by(user), &cancel(top, &[], false));
    let got = world.decide(&by(worker), &reopen(low, false));
    assert_eq!(why(got), (Reason::WrongState, vec![top.into()]));
    // 終わった親から外すのに、親の権利は要らない
    let mut alone = world.clone();
    let outcome = alone.run(&by(worker), &reopen(low, true));
    assert_eq!(task(&alone, low).now.parent, None);
    assert_eq!(outcome.items.len(), 2);
    // 親を先に戻せば、付いたまま戻せる
    world.run(&by(user), &reopen(top, false));
    world.run(&by(worker), &reopen(low, false));
    assert_eq!(task(&world, low).now.parent, Some(top));

    // 終わっていない親から外すには、親の `plan` が要る
    open.run(&by(worker), &cancel(low, &[], false));
    let got = open.decide(&by(worker), &reopen(low, true));
    let no = no_right(Kind::Task, &[Right::Plan]);
    assert_eq!(why(got), (no, vec![top.into()]));
    // 読めない親は、状態と、外すかどうかに関係なく、同じに断る
    let mut hidden = open.clone();
    deny_ai(&mut hidden, top.into(), "codex");
    let mut ended = hidden.clone();
    ended.run(&for_human(user), &cancel(top, &[], false));
    let mut request = by(worker);
    request.given.reader_env = Some(Reader::Ai(provider("codex")));
    for mut world in [hidden, ended] {
        for detach in [false, true] {
            let got = world.decide(&request, &reopen(low, detach));
            assert_eq!(why(got), (Reason::Withheld, vec![top.into()]));
        }
    }
    // 親がなければ、外す指定は断る
    let free = open.put_fixed_task(user, None, TaskState::Cancelled);
    let got = open.decide(&by(user), &reopen(free, true));
    assert_eq!(why(got), (Reason::NotTied, vec![free.into()]));
}

fn for_human(person: ActorId) -> Request {
    let mut request = by(person);
    request.given.reader_arg = Some(Reader::Human);
    request
}

/// WMH-13：中止と再開では、定義も版も変わらない。変えずに依頼し直せば、同じ版のまま。
#[test]
fn wmh_13_a_reopened_task_keeps_its_definition() {
    let (mut world, [user, ..]) = team_of_five();
    let id = world.put_fixed_task(user, Some(user), TaskState::InReview);
    let before = task(&world, id).now;
    let report = before.in_review.unwrap();
    world.run(&by(user), &cancel(id, &[], false));
    let Object::Report(own) = &world.objects[&report.into()] else {
        panic!()
    };
    assert_eq!(own.now.state, ReportState::Recorded);
    world.run(&by(user), &reopen(id, false));
    world.run(
        &by(user),
        &Op::TaskReady(TaskStep {
            task: id,
            expect: None,
        }),
    );
    let now = task(&world, id).now;
    assert_eq!(
        (now.version, now.draft, now.assignee),
        (before.version, None, Some(user))
    );
    assert_eq!((now.in_review, now.state), (None, TaskState::Ready));
}

// ---- GoalとProjectの結び付き ----

fn tie(task: TaskId, goals: Option<Vec<GoalId>>, projects: Option<Vec<ProjectId>>) -> Op {
    Op::TaskEdit(TaskEdit {
        goals,
        projects,
        ..edit(task)
    })
}

/// 5章：Goalを結ぶ、外すには、GoalとTaskの両方の `plan` が要る。終わったGoalは変えられない。
#[test]
fn goals_are_tied_with_both_plans() {
    let (mut world, [user, _, lead, worker, _]) = team_of_five();
    let [first, second] = [lead, user].map(|own| world.put_goal(own, &[]));
    let own = world.put_task(worker, None, &[second]);
    let both = || Some(vec![first, second, first]);
    let no = |obj: Obj| (no_right(obj.kind, &[Right::Plan]), vec![obj]);
    assert_eq!(
        why(world.decide(&by(lead), &tie(own, both(), None))),
        no(own.into())
    );
    assert_eq!(
        why(world.decide(&by(worker), &tie(own, both(), None))),
        no(first.into())
    );
    let give = |on: Node, to| {
        Op::GrantGive(GrantGive {
            on,
            expect: None,
            power: Power::Right(Right::Plan),
            to,
            may_delegate: false,
            on_behalf_of: None,
        })
    };
    world.run(&by(lead), &give(Node::Goal(first), worker));
    let outcome = world.run(&by(worker), &tie(own, both(), None));
    assert_eq!(world.task_goals, [(own, second), (own, first)]);
    // 上の決定権者が任せた相手になる（WMH-22）。結んだGoalの更新番号は増えない
    assert_eq!(
        (outcome.items.len(), &world.entrusted[..]),
        (1, &[(lead, worker)][..])
    );
    // 挙げなかったものは外れるので、外すGoalの `plan` も要る
    let got = world.decide(&by(worker), &tie(own, Some(vec![first]), None));
    assert_eq!(why(got), no(second.into()));
    world.run(&by(user), &give(Node::Goal(second), worker));
    let mut ended = world.clone();
    let Some(Object::Goal(goal)) = ended.objects.get_mut(&second.into()) else {
        panic!()
    };
    goal.now.state = GoalState::Achieved;
    let got = ended.decide(&by(worker), &tie(own, Some(vec![first]), None));
    assert_eq!(why(got), (Reason::WrongState, vec![second.into()]));
    world.run(&by(worker), &tie(own, Some(vec![]), None));
    assert_eq!(world.task_goals, []);
}

/// WMH-17、26：読めない結び付きは、外さずに断る。結べば厳しくなり、外しても緩まない。
#[test]
fn wmh_17_26_ties_close_and_are_not_dropped_unseen() {
    let (mut world, [user, ..]) = team_of_five();
    for _ in 0..2 {
        world.run(&by(user), &Op::ProjectAdd(add_project()));
    }
    let [one, other] = [0, 1].map(|at| world.projects[at]);
    let goal = world.put_goal(user, &[]);
    let id = world.put_task(user, None, &[]);
    world.run(&by(user), &tie(id, None, Some(vec![one])));
    assert_eq!(world.project_links, [(one, id.into())]);
    for obj in [Obj::from(one), goal.into()] {
        deny_ai(&mut world, obj, "codex");
    }
    let request = for_codex(user);
    let got = world.decide(&request, &tie(id, None, Some(vec![other])));
    assert_eq!(why(got), (Reason::Withheld, vec![one.into()]));
    let got = world.decide(&request, &tie(id, Some(vec![goal]), None));
    assert_eq!(why(got), (Reason::Withheld, vec![goal.into()]));
    let value = |world: &World| task(world, id).now.held.audience.ai;
    // もう結んであるものは、値を合わせ直さない
    world.run(&for_human(user), &tie(id, None, Some(vec![one, other])));
    assert_eq!(value(&world), visibility::open());
    world.run(&for_human(user), &tie(id, Some(vec![goal]), None));
    assert_eq!(value(&world), deny("codex"));
    world.run(&for_human(user), &tie(id, Some(vec![]), Some(vec![])));
    assert_eq!(
        (value(&world), world.project_links.len()),
        (deny("codex"), 0)
    );
}

/// WMH-22：任せた権利がなくても、結んだGoalの決定権者は、Taskの決定権者を任せたことになる。Projectの
/// 結び付きは、内容を直せる人が変える。
#[test]
fn wmh_22_a_tied_goal_entrusts_the_owner_below() {
    let (mut world, [user, other, lead, worker, _]) = team_of_five();
    world.run(&by(user), &Op::ProjectAdd(add_project()));
    let project = world.projects[0];
    let goal = world.put_goal(lead, &[]);
    let id = world.put_task(worker, None, &[]);
    let plan = |on: Node| {
        Op::GrantGive(GrantGive {
            on,
            expect: None,
            power: Power::Right(Right::Plan),
            to: user,
            may_delegate: false,
            on_behalf_of: None,
        })
    };
    world.run(&by(lead), &plan(Node::Goal(goal)));
    world.run(&by(worker), &plan(Node::Task(id)));
    assert_eq!(world.entrusted, []);
    world.run(&by(user), &tie(id, Some(vec![goal]), None));
    assert_eq!(world.entrusted, [(lead, worker)]);

    // `plan` だけでは、Projectは変えられない
    for who in [user, other] {
        let got = world.decide(&by(who), &tie(id, None, Some(vec![project])));
        assert_eq!(
            why(got),
            (no_right(Kind::Task, &[Right::Manage]), vec![id.into()])
        );
    }
    // Goalと一緒に指定しても、同じ
    let both = tie(id, Some(vec![goal]), Some(vec![project]));
    let got = why(world.decide(&by(user), &both));
    assert_eq!(got.0, no_right(Kind::Task, &[Right::Manage]));
    deny_ai(&mut world, project.into(), "codex");
    let mut request = by(worker);
    request.given.reader_env = Some(Reader::Ai(provider("claude")));
    world.run(&request, &tie(id, None, Some(vec![project])));
    assert_eq!(task(&world, id).now.held.audience.ai, deny("codex"));

    // 読めないGoalも、黙って外さない
    deny_ai(&mut world, goal.into(), "codex");
    let own = world.objects.get_mut(&id.into()).unwrap();
    own.audience_mut().unwrap().ai = visibility::open();
    let got = world.decide(&for_codex(user), &tie(id, Some(vec![]), None));
    assert_eq!(why(got), (Reason::Withheld, vec![goal.into()]));
}

/// 3章「親と子」：残したTaskの子で、読めないものは、`keep` に挙げなくても残る。その子も同じ。
#[test]
fn wmh_17_what_is_hidden_under_a_kept_task_stays() {
    let (mut world, [user, other, _, worker, _]) = team_of_five();
    let [top, kept, hidden, deep, seen, apart] = [user, user, other, other, user, other]
        .map(|own| world.put_fixed_task(own, None, TaskState::InProgress));
    // top - kept - hidden - deep、hidden の下に読める seen、top の下に読めない apart
    for (low, up) in [
        (kept, top),
        (hidden, kept),
        (deep, hidden),
        (seen, hidden),
        (apart, top),
    ] {
        world.put_under(low, up);
    }
    for id in [hidden, deep, apart] {
        deny_ai(&mut world, id.into(), "codex");
    }
    // 残るものの実行は、止まる理由にならない
    world.put_running(deep, worker);
    let outcome = world.run(&for_codex(user), &cancel(top, &[kept], false));
    let gone = [top, kept, hidden, deep, seen, apart].map(|id| !is_open(&world, id));
    assert_eq!(gone, [true, false, false, false, true, true]);
    let parents = [kept, hidden, deep].map(|id| task(&world, id).now.parent);
    assert_eq!(parents, [None, Some(kept), Some(hidden)]);
    let items: Vec<_> = outcome.items.iter().map(|own| own.obj).collect();
    assert_eq!(items, [top, seen, kept].map(Obj::from));
}

/// WMH-25：中止と再開を代理で記録すると、対象の版も残る。
#[test]
fn wmh_25_a_proxy_notes_the_version() {
    let (mut world, [user, _, agent, ..]) = team_of_five();
    let id = world.put_fixed_task(user, None, TaskState::Ready);
    for (op, decision) in [
        (cancel(id, &[], false), Decision::Cancel),
        (reopen(id, false), Decision::Reopen),
    ] {
        let outcome = world.run(&proxy(agent, user), &op);
        let noted = outcome.changes.iter().find_map(|change| match change {
            Change::Add(Fixed::Proxy(own)) => Some((own.obj, own.version, own.decision)),
            _ => None,
        });
        assert_eq!(noted, Some((id.into(), Ver::new(1), decision)));
    }
}

/// 5章：Projectの結び付きは、下書きの間だけ、起票者も変えられる。
#[test]
fn the_maker_ties_projects_only_in_a_draft() {
    let (mut world, [user, _, agent, ..]) = team_of_five();
    world.run(&by(user), &Op::ProjectAdd(add_project()));
    let project = world.projects[0];
    let id = added(&mut world, &by(agent), whole(user));
    assert!(!holds(&world, agent, Right::Manage, Node::Task(id)));
    for projects in [vec![project], vec![]] {
        world.run(&by(agent), &tie(id, None, Some(projects.clone())));
        assert_eq!(world.project_links.len(), projects.len());
    }
    world.run(
        &proxy(agent, user),
        &Op::TaskReady(TaskStep {
            task: id,
            expect: None,
        }),
    );
    let op = tie(id, None, Some(vec![project]));
    assert_eq!(
        why(world.decide(&by(agent), &op)),
        (no_right(Kind::Task, &[Right::Manage]), vec![id.into()])
    );
    assert!(world.decide(&proxy(agent, user), &op).is_ok());
}
