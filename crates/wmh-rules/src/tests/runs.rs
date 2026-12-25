//! 実行の開始、報告、確定の試験。別の判定は、前の世界と入力から、あるはずの世界を作って比べる。

use std::{
    array,
    collections::{BTreeMap, BTreeSet},
    vec,
};

use super::{
    examples::refused,
    scenes,
    tasks::*,
    visibility::{Bits, bits, check_values, from_origin, from_source, made_with, open},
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

/// 報告した結果の、あるはずの実行の状態。本体の変換は使わない。
fn ended(result: Ending) -> RunState {
    match result {
        Ending::Succeeded => RunState::Succeeded,
        Ending::Failed => RunState::Failed,
        Ending::Interrupted => RunState::Interrupted,
    }
}

fn settled(to: Settled) -> RunState {
    match to {
        Settled::Unknown => RunState::Unknown,
        Settled::Failed => RunState::Failed,
        Settled::Interrupted => RunState::Interrupted,
    }
}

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
    let begins = |own: &Task, executor: ActorId| {
        own.now.state == TaskState::InProgress
            && own.now.assignee == Some(executor)
            && running(world, own.id).is_empty()
            && !waits(world, own.id)
    };
    // 付けた版は、実際にあるもの。決まっている版があれば、それと同じもの
    let named = |id: TaskId, version: Option<Ver>, settled: Option<Ver>| {
        version.is_none_or(|own| {
            let exists = world.task_versions.contains_key(&(id, own));
            exists && settled.is_none_or(|settled| own == settled)
        })
    };
    let stands = |run: &Run| run.executor == by || task(world, run.task).now.assignee == Some(by);
    let same = |expect: Option<Rev>, now: Rev| expect.is_none_or(|own| own == now);
    // 作業は、操作した人が自分として行う
    request.decided_by.is_none_or(|own| own == by)
        && match op {
            Op::RunStart(own) => find(own.task)
                .is_some_and(|task| same(own.expect, task.now.held.rev) && begins(&task, by)),
            Op::RunReport(own) => {
                // 実行した人として示せるのは本人だけ。自分として報告できなければ、エージェントが
                // 発端を付けて、活動中の人の分を記録するときだけ
                let records = |executor: ActorId, stands: bool| {
                    let person = world.actor(executor);
                    let proxied = own.executor.is_some()
                        && world.actor(by).kind == ActorKind::Agent
                        && person.kind == ActorKind::Person
                        && person.now.state == Life::Active
                        && request.source.is_some();
                    own.executor.is_none_or(|id| id == executor) && (stands || proxied)
                };
                let told = |run: &Run| {
                    records(run.executor, stands(run))
                        && [RunState::Running, RunState::Unknown].contains(&run.now.state)
                };
                let executor = own.executor.unwrap_or(by);
                let known = own.executor.is_none_or(|id| shows(id.into()));
                let corrects = |id: ReportId| {
                    let old = report_of(world, id.into());
                    let now = match own.on {
                        Reported::Run(id) => find_run(id)
                            .filter(|_| old.run == id)
                            .map(|own| own.now.rev),
                        Reported::Task(id, version) => find(id)
                            .filter(|_| old.task == id)
                            .filter(|_| named(id, version, Some(old.task_version)))
                            .map(|own| own.now.held.rev),
                    };
                    let mine = [old.executor, old.made.by].contains(&by)
                        || task(world, old.task).now.assignee == Some(by);
                    now.is_some_and(|now| same(own.expect, now))
                        && records(old.executor, mine)
                        && old.now.corrected_by.is_none()
                        && old.result == ended(own.result)
                };
                let on = match own.on {
                    _ if !known => false,
                    _ if own.corrects.is_some() => {
                        let old = own.corrects.filter(|id| shows((*id).into()));
                        old.is_some_and(corrects)
                    }
                    Reported::Run(id) => {
                        find_run(id).is_some_and(|run| same(own.expect, run.now.rev) && told(&run))
                    }
                    Reported::Task(id, version) => find(id).is_some_and(|task| {
                        let known = running(world, id);
                        let known = known.first().map(|id| run_of(world, *id));
                        let settled = known.as_ref().map(|own| own.task_version);
                        let known = known.map(|own| told(&own));
                        same(own.expect, task.now.held.rev)
                            && named(id, version, settled)
                            && known.unwrap_or_else(|| {
                                // WMH-1：省けるのは、作業中に入ってから版が変わっていないとき
                                let read = world.entered.get(&id).copied();
                                begins(&task, executor)
                                    && records(executor, executor == by)
                                    && (version.is_some() || read == task.now.version.now)
                            })
                    }),
                };
                // 報告する版。どの条件を挙げてよいかを決める
                let reported = || {
                    let run = match (own.corrects, own.on) {
                        (Some(id), _) => {
                            let old = report_of(world, id.into());
                            return (old.task, Some(old.task_version));
                        }
                        (None, Reported::Run(id)) => Some(id),
                        (None, Reported::Task(id, _)) => running(world, id).first().copied(),
                    };
                    match (run.map(|id| run_of(world, id)), own.on) {
                        (Some(run), _) => (run.task, Some(run.task_version)),
                        (None, Reported::Task(id, version)) => {
                            (id, version.or(task(world, id).now.version.now))
                        }
                        (None, Reported::Run(_)) => unreachable!(),
                    }
                };
                let fits = || {
                    let (id, version) = reported();
                    let def = &world.task_versions[&(id, version.unwrap())];
                    let listed: BTreeSet<_> = def.conditions.iter().map(|own| own.0).collect();
                    let mut left = listed;
                    own.checks.iter().all(|own| left.remove(&own.condition))
                };
                on && (own.checks.is_empty() || fits())
                    && filled(&own.summary).is_some()
                    && filled(&own.body).is_some()
                    && artifacts::reported_well(world, reader, &own.artifacts)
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
pub fn begun(world: &World, id: RunId, on: TaskId, executor: ActorId, act: Act) -> Run {
    Run {
        id,
        task: on,
        task_version: task(world, on).now.version.now.unwrap(),
        executor,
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
    let new_objs: Vec<Obj> = world.objects.keys().copied().filter(is_new).collect();
    let made = |kind| new_objs.iter().find(|obj| obj.kind == kind).copied();
    let run_state = |own| Some(Value::State(State::Run(own)));
    let task_state = |own| Some(Value::State(State::Task(own)));
    let mut expected = old.objects.clone();
    let mut events: Vec<Told> = Vec::new();

    // 実行と、その前の状態
    let (known, on) = match op {
        Op::RunStart(own) => (None, own.task),
        Op::RunSettle(own) => (Some(own.run), run_of(old, own.run).task),
        Op::RunReport(RunReport {
            corrects: Some(id), ..
        }) => {
            let own = report_of(old, (*id).into());
            (Some(own.run), own.task)
        }
        Op::RunReport(own) => match own.on {
            Reported::Run(id) => (Some(id), run_of(old, id).task),
            Reported::Task(id, _) => (running(old, id).first().copied(), id),
        },
        other => panic!("{other:?}"),
    };
    let mut run = match known {
        Some(id) => run_of(old, id),
        None => {
            let id = RunId(made(Kind::Run).unwrap().id);
            let to = run_state(RunState::Running);
            events.push((id.into(), EventKind::Created, None, to));
            let given = match op {
                Op::RunReport(own) => own.executor,
                _ => None,
            };
            let mut own = begun(old, id, on, given.unwrap_or(act.by), act);
            if let Op::RunReport(RunReport {
                on: Reported::Task(_, Some(version)),
                ..
            }) = op
            {
                own.task_version = *version;
            }
            own
        }
    };
    let was = run.now.state;
    let ends = match op {
        Op::RunStart(_) => None,
        Op::RunReport(own) if own.corrects.is_some() => None,
        Op::RunReport(own) => Some(ended(own.result)),
        Op::RunSettle(own) => Some(settled(own.to)),
        other => panic!("{other:?}"),
    };
    if let Some(to) = ends {
        run.now.state = to;
        run.now.ended_at = (to != RunState::Unknown).then_some(act.at);
        run.now.rev.0 += u64::from(known.is_some());
        events.push((run.id.into(), EventKind::Run, run_state(was), run_state(to)));
    }
    let is_correction = matches!(op, Op::RunReport(own) if own.corrects.is_some());
    let mut own = task(old, on);
    own.now.held.rev.0 += 1;
    let mut order = vec![Obj::from(run.id), on.into()];
    let mut warned = Vec::new();
    let mut registered = Vec::new();
    let mut texts: Vec<(Obj, Field, String)> = Vec::new();
    let mut turned: Vec<(Obj, Audience)> = Vec::new();
    let mut grown = 0;

    if let Op::RunReport(told) = op {
        let obj = made(Kind::Report).unwrap();
        order.insert(1, obj);
        let new = report_of(world, obj);
        let replaced = told.corrects.map(|id| report_of(old, id.into()));
        if let Some(old) = &replaced {
            order = vec![obj, old.id.into(), on.into()];
        }
        // WMH-2、18：受入待ちになるのは、作業中で、ほかに動いている実行がないときの成功だけ
        let busy = running(old, on).iter().any(|id| *id != run.id);
        let free = own.now.state == TaskState::InProgress && !busy;
        let was_pending = |own: &Report| own.now.state == ReportState::Pending;
        let reviewed = match &replaced {
            Some(old) => was_pending(old),
            None => told.result == Ending::Succeeded && free,
        };
        let state = [ReportState::Recorded, ReportState::Pending][usize::from(reviewed)];
        // WMH-26、33：値
        let both = |a: Bits, b: Bits| -> Bits { array::from_fn(|at| a[at] && b[at]) };
        let value = |obj: Obj| bits(old.objects[&obj].audience().unwrap());
        let given = bits(&Audience {
            ai: told.ai.clone().unwrap_or(open()),
            external: told.external.unwrap_or(External::None),
        });
        let mut closed = both(given, value(on.into()));
        if let Some(old) = &replaced {
            closed = both(closed, value(old.id.into()));
        }
        for origin in &told.derived_from {
            closed = both(closed, from_origin(old, request, agent, origin));
        }
        if let (true, Conversation::Value(ai)) = (agent, &request.conversation) {
            let (ai, external) = (ai.clone(), External::Public);
            closed = both(closed, bits(&Audience { ai, external }));
        }
        // 版を足す成果物が、報告か、一緒に登録するものの元にもなるなら、その版の元の値も合わせる
        let made_from = |one: &ReportedArtifact| match one {
            ReportedArtifact::Listed(..) => vec![],
            ReportedArtifact::Version { content, .. } | ReportedArtifact::New { content, .. } => {
                content.made_from.iter().flatten().cloned().collect()
            }
        };
        let object = |to: &Ref| match to {
            Ref::Wmh(obj, ..) => Some(*obj),
            _ => None,
        };
        let mut used = vec![Obj::from(on)];
        used.extend(replaced.iter().map(|own| Obj::from(own.id)));
        used.extend(told.derived_from.iter().filter_map(|own| match own.to {
            Ref::Wmh(obj, ..) => Some(obj),
            _ => None,
        }));
        for (at, one) in told.artifacts.iter().enumerate() {
            let ReportedArtifact::Version { artifact, content } = one else {
                continue;
            };
            if artifacts::unchanged(old, *artifact, content) {
                continue;
            }
            let others = told.artifacts.iter().enumerate();
            let others = others
                .filter(|own| own.0 != at)
                .flat_map(|own| made_from(own.1))
                .filter_map(|to| object(&to));
            let below = made_with(old, (*artifact).into());
            if used
                .iter()
                .copied()
                .chain(others)
                .any(|obj| below.contains(&obj))
            {
                closed = made_from(one).iter().fold(closed, |now, to| {
                    both(now, from_source(old, request, agent, to))
                });
                seen.insert("報告に、版の元の値も合わせる".into());
            }
        }
        assert_eq!(bits(&new.now.audience), closed, "{op:?}");
        // 一緒に登録した成果物。値は報告に合わせ、依頼者と決定権者はTaskと同じ
        let limits = artifacts::Limits {
            request,
            agent,
            report: closed,
            spread: [true; 6],
        };
        // 一緒に版を足す成果物どうしが、元と、それを元にしたものなら、厳しくなった分が伝わる
        let mut values: Vec<(ArtifactId, Bits)> = Vec::new();
        for one in &told.artifacts {
            if let ReportedArtifact::Version { artifact, content } = one {
                values.push((
                    *artifact,
                    artifacts::direct(old, *artifact, content, limits),
                ));
            }
        }
        for _ in 0..values.len() {
            for (from, after) in values.clone() {
                let before = value(from.into());
                let below = made_with(old, from.into());
                for (to, now) in &mut values {
                    if *to != from && below.contains(&Obj::from(*to)) {
                        let kept: Bits = array::from_fn(|at| after[at] || !before[at]);
                        *now = both(*now, kept);
                    }
                }
            }
        }
        let spread_to = |id: ArtifactId| values.iter().find(|own| own.0 == id).unwrap().1;
        let mut listed: Vec<(ArtifactId, Ver)> = Vec::new();
        let mut filed = Vec::new();
        let is_artifact = |obj: &&Obj| obj.kind == Kind::Artifact;
        let mut fresh = new_objs.iter().filter(is_artifact);
        for one in &told.artifacts {
            let version = match one {
                ReportedArtifact::Listed(id, version) => (*id, *version),
                ReportedArtifact::Version { artifact, content } => {
                    let by = Some(run.id);
                    let limits = artifacts::Limits {
                        spread: spread_to(*artifact),
                        ..limits
                    };
                    let own = artifacts::revised(world, old, *artifact, content, by, limits);
                    let version = (*artifact, own.version);
                    let was = artifacts::artifact(old, *artifact).now.version;
                    grown += usize::from(was != own.own.now.version);
                    seen.insert(
                        if own.changed {
                            "報告で版を足す"
                        } else {
                            "報告で同じ版を挙げる"
                        }
                        .into(),
                    );
                    filed.push(own);
                    version
                }
                ReportedArtifact::New {
                    title,
                    kind,
                    content,
                } => {
                    let id = ArtifactId(fresh.next().unwrap().id);
                    let bare = bits(&Audience {
                        ai: open(),
                        external: External::None,
                    });
                    let held = &task(old, on).now.held;
                    let row = (Some(run.id), (held.requester, held.owner), act);
                    let names = (&title[..], None, &kind[..]);
                    let own = artifacts::registered(
                        world,
                        old,
                        id,
                        names,
                        content,
                        (bare, bare),
                        row,
                        limits,
                    );
                    grown += 1;
                    seen.insert("報告と一緒に登録する".into());
                    filed.push(own);
                    (id, Ver::new(1).unwrap())
                }
            };
            listed.extend((!listed.contains(&version)).then_some(version));
        }
        assert_eq!(fresh.count(), 0);
        let expected_report = Report {
            id: ReportId(obj.id),
            task: on,
            task_version: run.task_version,
            run: run.id,
            executor: run.executor,
            result: ended(told.result),
            artifacts: listed,
            corrects: told.corrects,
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
            texts.extend(text.map(|text| (obj, field, text)));
        }
        // 条件ごとの確かめは、報告する版の条件の並びの順に、書いたものだけが残る
        let def = world.task_versions.get(&(on, run.task_version));
        let conditions = def.iter().flat_map(|own| &own.conditions);
        let told_of = |id| told.checks.iter().find(|own| own.condition == id);
        let listed: Vec<_> = conditions.filter_map(|own| told_of(own.0)).collect();
        assert_eq!(
            (listed.len(), new.checks.len()),
            (told.checks.len(), listed.len())
        );
        for (told, kept) in listed.into_iter().zip(&new.checks) {
            assert_eq!((told.condition, told.result), (kept.condition, kept.result));
            let text = told.how.as_deref().and_then(filled);
            assert_eq!(kept.how.map(|id| body(world, id)), text);
            texts.extend(text.map(|text| (obj, Field::How, text)));
            seen.insert("条件ごとに確かめる".into());
        }
        if let Some(mut old) = replaced.clone() {
            // WMH-13：前の報告は、印と、受入待ちだったときの状態だけが変わる
            let states = [ReportState::Pending, ReportState::Corrected];
            let states = states.map(|own| Some(Value::State(State::Report(own))));
            let [from, to] = if reviewed { states } else { [None, None] };
            events.push((old.id.into(), EventKind::Replaced, from, to));
            old.now.corrected_by = Some(ReportId(obj.id));
            old.now.rev.0 += 1;
            if reviewed {
                old.now.state = ReportState::Corrected;
                own.now.in_review = Some(ReportId(obj.id));
            }
            expected.insert(old.id.into(), Object::Report(old));
        } else if reviewed {
            let [from, to] = [TaskState::InProgress, TaskState::InReview].map(task_state);
            events.push((on.into(), EventKind::State, from, to));
            (own.now.state, own.now.in_review) = (TaskState::InReview, Some(ReportId(obj.id)));
        }
        let old_version = own.now.version.now != Some(run.task_version);
        for (code, about, happened) in [
            (WarningCode::StricterApplied, obj, closed != given),
            (WarningCode::OlderVersion, obj, old_version),
        ]
        .into_iter()
        .chain(filed.iter().map(|own| {
            let obj = Obj::from(own.own.id);
            (WarningCode::StricterApplied, obj, own.warned)
        })) {
            let obj = Some((about, None));
            warned.extend(happened.then_some(Warning { code, obj }));
        }
        for own in filed {
            let obj = Obj::from(own.own.id);
            turned.extend(own.turned.then(|| (obj, own.own.now.held.audience.clone())));
            texts.extend(own.texts);
            events.extend(own.events);
            if own.changed {
                registered.push(obj);
            }
            expected.insert(obj, Object::Artifact(own.own));
        }
        let origins = world.refs.values().filter(|own| own.0 == obj);
        let origins = origins.filter(|own| own.1 == Role::DerivedFrom);
        assert_eq!(origins.count(), told.derived_from.len());
        let late = was == RunState::Unknown;
        let first = replaced.is_none();
        let stands = [run.executor, own.now.assignee.unwrap_or(act.by)].contains(&act.by);
        for (name, happened) in [
            ("訂正で置き換える", !first && reviewed),
            ("訂正だけを残す", !first && !reviewed),
            (
                "成果物を挙げて訂正する",
                !first && !told.artifacts.is_empty(),
            ),
            (
                "訂正を直す",
                replaced.is_some_and(|own| own.corrects.is_some()),
            ),
            ("人の分を記録する", first && !stands),
            ("人の分を始めて記録する", !stands && known.is_none()),
        ] {
            seen.extend(happened.then(|| name.into()));
        }
        for (name, happened) in [
            ("始めて報告する", known.is_none()),
            ("受入待ちに進む", first && reviewed),
            ("遅れて受入待ちに進む", first && reviewed && late),
            (
                "中止の後に報告する",
                first && own.now.state == TaskState::Cancelled,
            ),
            ("ほかの実行の間に報告する", first && busy),
            (
                "前の担当が報告する",
                run.executor == act.by && own.now.assignee != Some(act.by),
            ),
            (
                "替わった担当が報告する",
                first && stands && run.executor != act.by,
            ),
            ("古い版で報告する", old_version),
            ("始めずに古い版で報告する", old_version && known.is_none()),
        ] {
            seen.extend(happened.then(|| name.into()));
        }
    }
    if let Op::RunSettle(told) = op {
        texts.push((run.id.into(), Field::Reason, told.reason.clone()));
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
    let run_obj = Obj::from(run.id);
    expected.insert(run_obj, Object::Run(run));
    expected.insert(on.into(), Object::Task(own));
    // 厳しくした成果物を元にしたものには、値が伝わる
    check_values(world, old, &turned, false, None);
    let mut spread = Vec::new();
    for (other, own) in &mut expected {
        let is = &world.objects[other];
        if is.audience() != own.audience() {
            *own.audience_mut().unwrap() = is.audience().unwrap().clone();
            // 報告で変わった対象の更新番号は、一度だけ増える
            let was = old.objects.get(other).map(Object::rev);
            let known = was != Some(own.rev());
            own.rev_mut().0 += u64::from(!known);
            spread.push(*other);
        }
    }
    assert_eq!(world.objects, expected, "{op:?}");
    let count = world.artifact_versions.len() - old.artifact_versions.len();
    assert_eq!(count, grown);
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

    // 返すのは、実行、報告、登録した成果物、Taskの順。その後に、値が伝わったもの
    let at = order.len() - 1 - usize::from(is_correction);
    order.splice(at..at, registered.iter().copied());
    let reader = reader_of(request);
    let mut known = order.clone();
    known.extend(
        spread
            .iter()
            .copied()
            .filter(|obj| !order.contains(obj) && shown(old, *obj, reader)),
    );
    let items = outcome.items.iter();
    let items: Vec<_> = items
        .map(|own| (own.obj, own.rev, own.version, own.made))
        .collect();
    let row = |obj: &Obj| {
        let own = &world.objects[obj];
        (*obj, own.rev(), flow::version_of(own), is_new(obj))
    };
    let (first, rest) = items.split_at(order.len());
    assert_eq!(first, order.iter().map(row).collect::<Vec<_>>());
    let set = |all: &[(Obj, Rev, Option<Ver>, bool)]| all.iter().copied().collect::<BTreeSet<_>>();
    let expected: Vec<_> = known[order.len()..].iter().map(row).collect();
    assert_eq!((rest.len(), set(rest)), (expected.len(), set(&expected)));
    let kept = |own: &&Warning| {
        !own.obj
            .is_some_and(|own| old.objects.contains_key(&own.0) && !shown(old, own.0, reader))
    };
    warned = warned.iter().filter(kept).copied().collect();
    // 先に伝わった分で足りていれば、その成果物の知らせはない
    let quiet: Vec<Obj> = turned.iter().map(|own| own.0).collect();
    let set = |all: &[Warning]| {
        let mut all: Vec<_> = all.iter().map(|own| (own.code.name(), own.obj)).collect();
        all.sort();
        all
    };
    let missing = warned.iter().filter(|own| !others(outcome).contains(own));
    let missing: Vec<Obj> = missing.map(|own| own.obj.unwrap().0).collect();
    assert!(
        missing
            .iter()
            .all(|obj| quiet.len() > 1 && quiet.contains(obj)),
        "{op:?}"
    );
    warned.retain(|own| others(outcome).contains(own));
    assert_eq!((set(others(outcome)), outcome.grant), (set(&warned), None));

    // 履歴。理由は、確定した実行にだけ付く
    let mut reason = None;
    let mut written = Vec::new();
    for change in &outcome.changes {
        match change {
            Change::Text(own) if own.field == Field::Reference => {}
            Change::Text(own) => {
                let apart = own.field == Field::Reason;
                assert_eq!(own.audience.is_some(), apart && agent);
                reason = reason.or(apart.then_some(own.id));
                written.push((own.of, own.field, own.body.clone()));
            }
            Change::Add(Fixed::Proxy(_)) => panic!("代理の記録がある"),
            _ => {}
        }
    }
    let sorted = |mut all: Vec<(Obj, Field, String)>| {
        all.sort_by_key(|own| (own.0, own.1.name(), own.2.clone()));
        all
    };
    assert_eq!(sorted(written), sorted(texts));
    let mut happened = Vec::new();
    let mut closings = BTreeMap::new();
    for change in &outcome.changes {
        let Change::Event(own) = change else { continue };
        if own.kind == EventKind::Visibility {
            // 二度に分けて厳しくなっても、前後はつながる
            let own_change = (own.from.clone(), own.to.clone());
            let known: &mut (Option<Value>, Option<Value>) =
                closings.entry(own.obj).or_insert(own_change.clone());
            known.1 = own_change.1;
            continue;
        }
        assert_eq!(own.version, flow::version_of(&world.objects[&own.obj]));
        let settled = own.kind == EventKind::Run;
        assert_eq!((own.field, own.reason), (None, reason.filter(|_| settled)));
        happened.push((own.obj, own.kind, own.from.clone(), own.to.clone()));
    }
    let audience = |world: &World, obj: &Obj| {
        let own = world.objects[obj].audience();
        own.map(|own| Value::Audience(own.clone()))
    };
    let changed = old
        .objects
        .keys()
        .filter(|obj| audience(old, obj) != audience(world, obj));
    let changed = changed.map(|obj| (*obj, (audience(old, obj), audience(world, obj))));
    assert_eq!(closings, changed.collect(), "{op:?}");
    events.retain(|own| own.1 != EventKind::Visibility);
    assert_eq!(happened.len(), events.len(), "{op:?}");
    assert!(
        events.iter().all(|own| happened.contains(own)),
        "{happened:?} {events:?}"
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
        checks: Vec::new(),
        artifacts: vec![],
        corrects: None,
        executor: None,
        ai: None,
        external: None,
        derived_from: vec![],
    }
}

fn report(run: RunId, result: Ending) -> Op {
    Op::RunReport(told(Reported::Run(run), result))
}

fn report_task(task: TaskId, result: Ending) -> Op {
    Op::RunReport(told(Reported::Task(task, None), result))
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
                _ => assert_eq!(why(got), (Reason::WrongState, vec![task.into()])),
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
            assert_eq!(again, (Reason::WrongState, vec![run.into()]));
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
    assert_eq!(why(got), (Reason::NotAssignee, vec![task.into()]));
}

/// WMH-18：`running` は `unknown` に、`unknown` は `failed` か `interrupted` にだけ決められる。
#[test]
fn wmh_18_what_can_be_settled() {
    let (mut world, [user, other, lead, worker, _]) = team_of_five();
    let task = world.put_fixed_task(user, Some(worker), TaskState::InProgress);
    let run = world.put_running(task, worker);
    let wrong = (Reason::WrongState, vec![run.into()]);
    for to in [Settled::Failed, Settled::Interrupted] {
        assert_eq!(why(world.decide(&by(user), &settle(run, to))), wrong);
    }
    world.run(&by(user), &assign(task, Some(lead)));
    // 実行した本人、担当、`plan` を持つ人
    for who in [user, lead, worker] {
        let mut world = world.clone();
        world.run(&by(who), &settle(run, Settled::Unknown));
        assert_eq!(run_of(&world, run).now.ended_at, None);
        for (to, expected) in [
            (Settled::Failed, RunState::Failed),
            (Settled::Interrupted, RunState::Interrupted),
        ] {
            let mut world = world.clone();
            let outcome = world.run(&by(who), &settle(run, to));
            let own = run_of(&world, run).now;
            assert_eq!((own.state, own.ended_at), (expected, Some(Time(1))));
            // 返事と履歴も、同じ状態を示す
            let expected = State::Run(expected);
            assert_eq!(outcome.items[0].state, expected);
            let told = outcome.changes.iter().filter_map(|change| match change {
                Change::Event(own) if own.obj == run.into() => Some(own.to.clone()),
                _ => None,
            });
            assert!(told.eq([Some(Value::State(expected))]));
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
    let expected = vec![run.into(), task.into()];
    assert_eq!(why(got), (no_right(Kind::Task, &[Right::Plan]), expected));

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
    // 始めずに報告するときは、作業中に出た新しい版を読んだと示す
    let now = Reported::Task(task, Ver::new(2));
    let again = Op::RunReport(told(now, Ending::Failed));
    let outcome = world.run(&by(worker), &again);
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
    let list = |artifacts: &[(ArtifactId, u64)]| {
        let artifacts = artifacts.iter().map(|own| (own.0, version(own.1)).into());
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
    for (op, on) in [
        (start(theirs), theirs.into()),
        (report(mine, Ending::Failed), mine.into()),
        (report_task(theirs, Ending::Failed), theirs.into()),
        (settle(mine, Settled::Unknown), mine.into()),
    ] {
        let got = world.decide(&proxy(worker, user), &op);
        assert_eq!(why(got), (Reason::ProxyNotAllowed, vec![on]), "{op:?}");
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
        (
            by(user),
            begin(other, None),
            no_right(Kind::Task, &[Right::Manage]),
        ),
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
        (Reported::Task(task, None), task.into(), 2),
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

#[test]
fn wmh_1_direct_reports_name_the_version_read() {
    scenes::direct_reports_name_the_version_read(&mut World::team());
}

#[test]
fn wmh_1_reports_keep_a_settled_version() {
    scenes::reports_keep_a_settled_version(&mut World::team());
}

#[test]
fn wmh_17_moved_versions_are_told_last() {
    scenes::moved_versions_are_told_last(&mut World::team());
}

fn correct(world: &World, old: ReportId) -> RunReport {
    let own = report_of(world, old.into());
    let result = match own.result {
        RunState::Succeeded => Ending::Succeeded,
        RunState::Failed => Ending::Failed,
        _ => Ending::Interrupted,
    };
    RunReport {
        corrects: Some(old),
        ..told(Reported::Run(own.run), result)
    }
}

fn corrected(world: &mut World, who: ActorId, old: ReportId) -> ReportId {
    let op = Op::RunReport(correct(world, old));
    let outcome = world.run(&by(who), &op);
    ReportId(outcome.items[0].obj.id)
}

/// 3章「実行と報告」、WMH-13：受入待ちの訂正は、代わりに受入待ちになる。何度でも、最後の訂正を直す。
#[test]
fn wmh_13_a_correction_takes_the_place_of_a_pending_report() {
    use ReportState::*;
    let (mut world, [user, _, _, worker, _]) = team_of_five();
    let task = world.put_fixed_task(user, Some(worker), TaskState::InReview);
    let first = self::task(&world, task).now.in_review.unwrap();
    let before = report_of(&world, first.into());

    let op = Op::RunReport(correct(&world, first));
    let outcome = world.run(&by(worker), &op);
    let second = ReportId(outcome.items[0].obj.id);
    let rows = outcome
        .items
        .iter()
        .map(|own| (own.obj, own.rev.0, own.made));
    let rows: Vec<_> = rows.collect();
    assert_eq!(
        rows,
        [
            (second.into(), 1, true),
            (first.into(), 2, false),
            (task.into(), 3, false)
        ]
    );
    let told = outcome.changes.iter().filter_map(|change| match change {
        Change::Event(own) if own.obj == first.into() => Some((own.kind, own.to.clone())),
        _ => None,
    });
    let to = Some(Value::State(State::Report(Corrected)));
    assert!(told.eq([(EventKind::Replaced, to)]));
    let third = corrected(&mut world, worker, second);
    let own = [first, second, third].map(|id| report_of(&world, id.into()));
    assert_eq!(
        own.each_ref()
            .map(|own| (own.now.state, own.now.corrected_by)),
        [
            (Corrected, Some(second)),
            (Corrected, Some(third)),
            (Pending, None)
        ]
    );
    assert_eq!(
        own.each_ref().map(|own| own.corrects),
        [None, Some(first), Some(second)]
    );
    let now = self::task(&world, task).now;
    assert_eq!(
        (now.state, now.in_review),
        (TaskState::InReview, Some(third))
    );
    // 前の報告の中身と、実行、版、結果は変わらない
    let kept = Report {
        now: before.now.clone(),
        ..own[0].clone()
    };
    assert_eq!(kept, before);
    assert!(own.iter().all(|own| {
        (own.run, own.task_version, own.executor, own.result)
            == (
                before.run,
                before.task_version,
                before.executor,
                before.result,
            )
    }));

    // 訂正は、前の報告ごとに一つまで。読めない訂正は示さない
    let again = Op::RunReport(correct(&world, first));
    let reject = refused(world.decide(&by(worker), &again));
    assert_eq!(
        (reject.reason, reject.rule(), reject.refs),
        (
            Reason::AlreadyCorrected,
            Some(13),
            vec![(second.into(), None)]
        )
    );
    let mut hidden = world.clone();
    let own = hidden.objects.get_mut(&second.into()).unwrap();
    own.audience_mut().unwrap().ai = deny("codex");
    let got = hidden.decide(&by(worker), &again);
    assert_eq!(why(got), (Reason::AlreadyCorrected, vec![]));
}

/// WMH-1、13：訂正の成果物は、訂正に挙げたものになる。前の報告の分は変わらず、受入には最後の訂正の分が
/// 残る。受け入れた後の訂正でも、受入は変わらない。
#[test]
fn wmh_1_13_a_correction_lists_its_own_artifacts() {
    let (mut world, [user, _, _, worker, _]) = team_of_five();
    let task = world.put_fixed_task(user, Some(worker), TaskState::InProgress);
    let [a, b] = [0; 2].map(|_| (world.put_artifact(user, &[], None), Ver::new(1).unwrap()));
    let first = RunReport {
        artifacts: vec![a.into()],
        ..told(Reported::Task(task, None), Ending::Succeeded)
    };
    let outcome = world.run(&by(worker), &Op::RunReport(first));
    let mut all = vec![ReportId(outcome.items[1].obj.id)];
    let correct_last = |world: &mut World, all: &mut Vec<ReportId>, artifacts: Vec<_>| {
        let own = RunReport {
            artifacts: artifacts.into_iter().map(Into::into).collect(),
            ..correct(world, *all.last().unwrap())
        };
        let outcome = world.run(&by(worker), &Op::RunReport(own));
        all.push(ReportId(outcome.items[0].obj.id));
    };
    let listed = |world: &World, all: &[ReportId]| {
        let all = all
            .iter()
            .map(|id| report_of(world, (*id).into()).artifacts);
        all.collect::<Vec<_>>()
    };
    correct_last(&mut world, &mut all, vec![b]);
    correct_last(&mut world, &mut all, vec![b, a]);
    assert_eq!(listed(&world, &all), [vec![a], vec![b], vec![b, a]]);

    let accept = accept::accept(&world, task);
    assert_eq!(accept.report, all[2]);
    world.run(&by(user), &Op::TaskAccept(accept));
    let row = world.accepted(task).unwrap().unwrap();
    assert_eq!((row.report, &row.artifacts), (all[2], &vec![b, a]));
    correct_last(&mut world, &mut all, vec![a]);
    assert_eq!(
        listed(&world, &all),
        [vec![a], vec![b], vec![b, a], vec![a]]
    );
    assert_eq!(world.accepted(task), Ok(Some(row)));
}

/// 3章「実行と報告」：受入待ちでない報告の訂正は、記録だけを足し、元の状態も受入も変えない。
#[test]
fn a_correction_elsewhere_changes_no_state() {
    use ReportState::*;
    let (mut world, [user, _, _, worker, _]) = team_of_five();
    for (state, kept) in [
        (TaskState::Done, Accepted),
        (TaskState::InProgress, Recorded),
        (TaskState::Cancelled, Recorded),
    ] {
        let task = world.put_fixed_task(user, Some(worker), state);
        let old = match state {
            TaskState::Done => world.accepted(task).unwrap().unwrap().report,
            _ => world.put_report(task, worker, &[]).1,
        };
        assert_eq!(report_of(&world, old.into()).now.state, kept);
        let (before, accepted) = (self::task(&world, task).now, world.accepted(task));
        let new = corrected(&mut world, worker, old);
        let old = report_of(&world, old.into());
        assert_eq!((old.now.state, old.now.corrected_by), (kept, Some(new)));
        assert_eq!(report_of(&world, new.into()).now.state, Recorded);
        let now = self::task(&world, task).now;
        assert_eq!((now.state, now.in_review), (before.state, None));
        assert_eq!(world.accepted(task), accepted);
    }
}

/// 3章「実行と報告」：訂正できるのは、実行した本人、報告を記録した人、担当。
#[test]
fn who_corrects_a_report() {
    let (mut world, [user, other, lead, worker, _]) = team_of_five();
    let task = world.put_fixed_task(user, Some(worker), TaskState::InProgress);
    let run = world.put_running(task, worker);
    world.run(&by(user), &assign(task, Some(other)));
    // 実行はworker、記録はother、今の担当はlead
    let outcome = world.run(&by(other), &report(run, Ending::Succeeded));
    let old = ReportId(outcome.items[1].obj.id);
    world.run(&by(user), &assign(task, Some(lead)));
    let op = Op::RunReport(correct(&world, old));
    for who in [worker, other, lead] {
        let mut world = world.clone();
        let outcome = world.run(&by(who), &op);
        let own = report_of(&world, outcome.items[0].obj);
        assert_eq!((own.executor, own.made.by), (worker, who));
    }
    assert_eq!(why(world.decide(&by(user), &op)).0, Reason::NotExecutor);
    assert_eq!(
        why(world.decide(&proxy(lead, user), &op)).0,
        Reason::ProxyNotAllowed
    );
}

/// WMH-13：実行、版、結果は、訂正では変えられない。
#[test]
fn wmh_13_a_correction_keeps_the_result() {
    let (mut world, [user, _, _, worker, _]) = team_of_five();
    let task = world.put_fixed_task(user, Some(worker), TaskState::InProgress);
    let elsewhere = world.put_fixed_task(user, Some(worker), TaskState::InProgress);
    let run = world.put_running(task, worker);
    let old = ReportId(
        world.run(&by(worker), &report(run, Ending::Failed)).items[1]
            .obj
            .id,
    );
    let next = world.put_running(task, worker);
    let right = correct(&world, old);
    let about = vec![Obj::from(old)];
    for (own, reason) in [
        (
            RunReport {
                result: Ending::Succeeded,
                ..right.clone()
            },
            Reason::ResultFixed(ReportState::Recorded),
        ),
        (
            RunReport {
                on: Reported::Run(next),
                ..right.clone()
            },
            Reason::Unfit(Input::Corrects),
        ),
        (
            RunReport {
                on: Reported::Task(elsewhere, None),
                ..right.clone()
            },
            Reason::Unfit(Input::Corrects),
        ),
        (
            RunReport {
                corrects: Some(ReportId(Ulid::from_bits(5))),
                ..right.clone()
            },
            Reason::NotFound,
        ),
    ] {
        let (got, refs) = why(world.decide(&by(worker), &Op::RunReport(own)));
        assert_eq!(got, reason);
        assert!(reason == Reason::NotFound || refs == about);
    }
    // Taskを指しても、動いているほかの実行には触れない
    let on_task = RunReport {
        on: Reported::Task(task, None),
        ..right
    };
    world.run(&by(worker), &Op::RunReport(on_task));
    assert_eq!(run_of(&world, next).now.state, RunState::Running);
}

/// WMH-1、13：条件ごとの確かめは、報告する版の条件だけに書ける。訂正には引き継がない。結果が何でも、受入の決まり
/// は変わらない。
#[test]
fn wmh_1_13_checks_name_the_conditions_of_the_reported_version() {
    let (mut world, [user, _, _, worker, _]) = team_of_five();
    let task = world.put_fixed_task(user, Some(worker), TaskState::InProgress);
    let elsewhere = world.put_fixed_task(user, Some(worker), TaskState::InProgress);
    let run = world.put_running(task, worker);
    let condition = |world: &World, task, at| {
        world.task_versions[&(task, Ver::new(at).unwrap())].conditions[0].0
    };
    let first = condition(&world, task, 1);
    // 条件を差し替えた、次の版
    let fields = TaskFields {
        conditions: Some(vec!["替えた条件".into()]),
        ..TaskFields::default()
    };
    world.run(&by(user), &crate::tests::tasks::redefine(task, fields));
    let second = condition(&world, task, 2);
    assert_ne!(first, second);
    let one = |condition| CheckInput {
        condition,
        result: Assessed::Unmet,
        how: Some("手で確かめた".into()),
    };
    let with = |checks| {
        Op::RunReport(RunReport {
            checks,
            ..told(Reported::Run(run), Ending::Succeeded)
        })
    };
    let bad = (Reason::Unfit(Input::Checks), vec![run.into()]);
    for checks in [
        vec![one(second)],
        vec![one(condition(&world, elsewhere, 1))],
        vec![one(first), one(first)],
    ] {
        assert_eq!(why(world.decide(&by(worker), &with(checks))), bad);
    }
    // 「満たしていない」と書いても報告でき、受け入れられる
    let outcome = world.run(&by(worker), &with(vec![one(first)]));
    let old = ReportId(outcome.items[1].obj.id);
    let kept = &report_of(&world, old.into()).checks;
    assert_eq!((kept.len(), kept[0].condition), (1, first));
    assert_eq!(state(&world, task), TaskState::InReview);
    let outcome = world.run(&by(worker), &Op::RunReport(correct(&world, old)));
    let new = ReportId(outcome.items[0].obj.id);
    assert_eq!(report_of(&world, new.into()).checks, []);
    let accept = TaskAccept {
        task,
        expect: Some(self::task(&world, task).now.held.rev),
        report: new,
        meets_current: true,
        note: None,
    };
    world.run(&by(user), &Op::TaskAccept(accept));
    assert_eq!(state(&world, task), TaskState::Done);
}

/// WMH-26、32：訂正は、元の報告より緩くならない。元を後から厳しくしたときも伝わる。
#[test]
fn wmh_26_32_a_correction_is_as_closed_as_the_report() {
    let (mut world, [user, _, _, worker, _]) = team_of_five();
    let task = world.put_fixed_task(user, Some(worker), TaskState::InReview);
    let old = self::task(&world, task).now.in_review.unwrap();
    world.run(&by(user), &close_only(old.into(), "a"));
    let mut request = by(worker);
    request.given.reader_arg = Some(Reader::Ai(provider("claude")));
    let op = Op::RunReport(correct(&world, old));
    // 元を読めない相手には、訂正もできない
    assert_eq!(
        why(world.decide(&by(worker), &op)),
        (Reason::Withheld, vec![old.into()])
    );
    let outcome = world.run(&request, &op);
    let new = outcome.items[0].obj;
    let ai = |world: &World| world.objects[&new].audience().unwrap().ai.clone();
    assert_eq!(ai(&world), deny("a"));
    let code = WarningCode::StricterApplied;
    assert_eq!(
        outcome.warnings,
        [Warning {
            code,
            obj: Some((new, None))
        }]
    );

    let mut human = by(user);
    human.given.reader_arg = Some(Reader::Human);
    let two = ["a", "b"].map(|name| (provider(name), Permission::Deny));
    let two = Ai::new(Permission::Allow, two.into());
    let close = Visibility {
        targets: vec![(old.into(), None)],
        ai: Some(two.clone()),
        external: None,
        linked: None,
        reason: None,
    };
    world.run(&human, &Op::Visibility(close));
    assert_eq!(ai(&world), two);
}

/// WMH-26、32：成果物の値は、一緒に登録した報告からだけ伝わる。訂正で挙げ直しても、訂正からは伝わらない。
#[test]
fn wmh_26_32_an_artifact_follows_the_report_it_came_with() {
    let (mut world, [user, _, _, worker, _]) = team_of_five();
    let task = world.put_fixed_task(user, Some(worker), TaskState::InProgress);
    let (_, old, artifact) = world.put_report(task, worker, &[]);
    let own = RunReport {
        artifacts: vec![(artifact, Ver::new(1).unwrap()).into()],
        ai: Some(deny("a")),
        ..correct(&world, old)
    };
    let outcome = world.run(&by(worker), &Op::RunReport(own));
    let new = outcome.items[0].obj;
    let ai = |world: &World, obj: Obj| world.objects[&obj].audience().unwrap().ai.clone();
    assert_eq!(
        [new, artifact.into()].map(|obj| ai(&world, obj)),
        [deny("a"), open()]
    );
    let mut human = by(user);
    human.given.reader_arg = Some(Reader::Human);
    for (obj, name, closed) in [(new, "b", false), (old.into(), "c", true)] {
        world.run(&human, &close_only(obj, name));
        assert_eq!(ai(&world, artifact.into()) == deny("c"), closed);
        assert_eq!(ai(&world, artifact.into()) == open(), !closed);
    }
    let sources = world.sources(artifact.into()).unwrap();
    assert_eq!(sources, [Source::Wmh(old.into())]);
}

/// 3章「実行と報告」、WMH-25：人の実行は、エージェントだけが、発端を付けて、代わりに記録できる。
#[test]
fn wmh_25_an_agent_records_what_a_person_ran() {
    let (mut world, [user, other, lead, worker, automation]) = team_of_five();
    let task = world.put_fixed_task(lead, Some(user), TaskState::InProgress);
    let sourced = |who| Request {
        source: Ref::parse("acz:thread/01QAP30VM0P3WHJWZ8S2GTZJ0Y#turn=2"),
        ..by(who)
    };
    let of = |on, executor| {
        Op::RunReport(RunReport {
            executor: Some(executor),
            ..told(on, Ending::Succeeded)
        })
    };
    let run = world.put_running(task, user);
    let mut fresh = world.clone();
    fresh.run(&by(user), &settle(run, Settled::Unknown));
    for (mut world, on) in [
        (world.clone(), Reported::Run(run)),
        (world.clone(), Reported::Task(task, None)),
        // 開始と報告を、一度に代わりに記録する
        (fresh.clone(), Reported::Task(task, None)),
    ] {
        let outcome = world.run(&sourced(worker), &of(on, user));
        let own = report_of(&world, outcome.items[1].obj);
        assert_eq!((own.executor, own.made.by), (user, worker));
        assert_eq!(run_of(&world, own.run).executor, user);
        assert_eq!((outcome.act.by, outcome.act.decided_by), (worker, worker));
        let mut changes = outcome.changes.iter();
        assert!(!changes.any(|own| matches!(own, Change::Add(Fixed::Proxy(_)))));
        // 記録した人は、自分として訂正もできる。ほかのエージェントなら、代わりの記録になる
        let old = ReportId(own.id.0);
        let mut op = correct(&world, old);
        assert!(
            world
                .decide(&by(worker), &Op::RunReport(op.clone()))
                .is_ok()
        );
        assert_eq!(
            why(world.decide(&sourced(lead), &Op::RunReport(op.clone()))).0,
            Reason::NotExecutor
        );
        op.executor = Some(user);
        assert!(world.decide(&sourced(lead), &Op::RunReport(op)).is_ok());

        // 示さなければ、記録する人の実行とみなす
        let bare = Op::RunReport(told(on, Ending::Succeeded));
        assert!(world.decide(&sourced(worker), &bare).is_err());
    }
    let theirs = world.put_fixed_task(user, Some(lead), TaskState::InProgress);
    let agents = world.put_running(theirs, lead);
    let missing = Reason::Missing(Input::Source);
    for (request, on, executor, reason) in [
        (by(worker), Reported::Run(run), user, missing),
        (
            sourced(other),
            Reported::Run(run),
            user,
            Reason::ProxyNotAllowed,
        ),
        (
            sourced(automation),
            Reported::Run(run),
            user,
            Reason::ProxyNotAllowed,
        ),
        // エージェントの実行は、本人か担当だけが報告できる
        (
            sourced(worker),
            Reported::Run(agents),
            lead,
            Reason::ProxyNotAllowed,
        ),
        // 示した人が、始めた人と違う
        (
            sourced(worker),
            Reported::Run(run),
            other,
            Reason::Unfit(Input::Executor),
        ),
        (
            by(user),
            Reported::Run(run),
            worker,
            Reason::Unfit(Input::Executor),
        ),
    ] {
        let got = world.decide(&request, &of(on, executor));
        assert_eq!(why(got).0, reason, "{executor:?}");
    }
    // 担当でない人は、始められないので、始めたことにもできない
    let got = fresh.decide(&sourced(worker), &of(Reported::Task(task, None), other));
    assert_eq!(why(got).0, Reason::NotAssignee);
    // 担当は、前の担当の実行を、示しても示さなくても報告できる
    world.run(&by(lead), &assign(task, Some(worker)));
    assert!(
        world
            .decide(&by(worker), &of(Reported::Run(run), user))
            .is_ok()
    );
    // 活動を終えた人は報告できないので、代わりにも記録できない
    let Some(Object::Actor(own)) = world.objects.get_mut(&user.into()) else {
        panic!()
    };
    own.now.state = Life::Retired;
    let got = world.decide(&sourced(lead), &of(Reported::Run(run), user));
    assert_eq!(why(got), (Reason::Retired, vec![user.into()]));
}
