//! いつも成り立つはずの決まり（`docs/detail.md` の9章）と、すべての操作を混ぜた長い列。
//!
//! 操作ごとの判定とは別に、当てた後の行だけを見て、番号ごとに確かめる。規則の関数は使わない。

use std::{
    collections::{BTreeMap, BTreeSet},
    format, vec,
};

use proptest::collection::vec as many;

use super::{
    flow::{is_admin, version_of, within},
    questions::{concludes, question},
    tasks::{definition, reader_of, shown},
    *,
};

/// 操作の名前。
fn name_of(op: &Op) -> String {
    format!("{op:?}").split('(').next().unwrap().into()
}

fn tasks(world: &World) -> impl Iterator<Item = &Task> {
    world.objects.values().filter_map(|own| match own {
        Object::Task(own) => Some(own),
        _ => None,
    })
}

fn goals(world: &World) -> impl Iterator<Item = &Goal> {
    world.objects.values().filter_map(|own| match own {
        Object::Goal(own) => Some(own),
        _ => None,
    })
}

fn reports(world: &World) -> impl Iterator<Item = &Report> {
    world.objects.values().filter_map(|own| match own {
        Object::Report(own) => Some(own),
        _ => None,
    })
}

fn runs(world: &World) -> impl Iterator<Item = &Run> {
    world.objects.values().filter_map(|own| match own {
        Object::Run(own) => Some(own),
        _ => None,
    })
}

fn is_over(own: &Task) -> bool {
    [TaskState::Done, TaskState::Cancelled].contains(&own.now.state)
}

/// 通った操作の後で、番号ごとに確かめる。
pub fn check(world: &World, old: &World, request: &Request, op: &Op, outcome: &Outcome) {
    wmh_1_3_acceptances(world);
    wmh_2_19_runs(world);
    wmh_4_20_children(world);
    wmh_5_circles(world);
    wmh_6_achievements(world, old);
    wmh_7_goals_stay(world, old, op);
    wmh_11_numbers(world, old, outcome);
    wmh_17_dates(world, old, outcome);
    wmh_13_nothing_fixed_changes(world, old);
    wmh_14_answers(world, old, op);
    wmh_15_16_waiting(world, old, op);
    wmh_18_turns(op, outcome);
    wmh_21_22_23_judges(world, old, op, outcome);
    wmh_24_admins(world);
    wmh_17_26_33_audiences(world, old, request, op, outcome);
}

/// 有効な受入は、完了したTaskの今の版、受け入れた報告、その成果物の版に、一つずつ付く。
fn wmh_1_3_acceptances(world: &World) {
    let live = world.acceptances.values().filter(|own| own.1);
    let live: BTreeMap<TaskId, &Acceptance> = live.map(|own| (own.0.task, &own.0)).collect();
    let count = world.acceptances.values().filter(|own| own.1).count();
    assert_eq!(live.len(), count, "WMH-3：有効な受入が二つある");
    let mut pending: BTreeMap<TaskId, Vec<ReportId>> = BTreeMap::new();
    for own in reports(world) {
        match own.now.state {
            ReportState::Pending => pending.entry(own.task).or_default().push(own.id),
            // 直接置いた記録には、Taskを動かさないものがある
            ReportState::Accepted => assert!(live.contains_key(&own.task), "WMH-1：{own:?}"),
            _ => {}
        }
    }
    for own in tasks(world) {
        let accepted = live.get(&own.id);
        assert_eq!(
            accepted.is_some(),
            own.now.state == TaskState::Done,
            "WMH-3：{own:?}"
        );
        let waits = pending.remove(&own.id).unwrap_or_default();
        assert_eq!(waits, Vec::from_iter(own.now.in_review), "WMH-1：{own:?}");
        let reviews = own.now.state == TaskState::InReview;
        assert_eq!(own.now.in_review.is_some(), reviews, "WMH-18：{own:?}");
        let Some(row) = accepted else { continue };
        let Object::Report(report) = &world.objects[&row.report.into()] else {
            panic!()
        };
        assert_eq!(Some(row.task_version), own.now.version.now, "WMH-1");
        assert_eq!(
            (report.task, &report.artifacts),
            (own.id, &row.artifacts),
            "WMH-1"
        );
        assert_eq!(report.now.state, ReportState::Accepted, "WMH-1");
        assert_eq!(report.result, RunState::Succeeded, "WMH-1");
        let same = report.task_version == row.task_version;
        assert!(
            same || row.meets_current,
            "WMH-1：古い版の報告を、断りなく受け入れた"
        );
    }
}

fn wmh_2_19_runs(world: &World) {
    let mut busy = BTreeSet::new();
    for own in runs(world).filter(|own| own.now.state == RunState::Running) {
        assert!(busy.insert(own.task), "WMH-19：{own:?}");
        let Object::Task(task) = &world.objects[&own.task.into()] else {
            panic!()
        };
        assert_eq!(task.now.state, TaskState::InProgress, "WMH-2：{own:?}");
    }
}

fn wmh_4_20_children(world: &World) {
    for own in tasks(world) {
        let Some(parent) = own.now.parent else {
            continue;
        };
        let Object::Task(parent) = &world.objects[&parent.into()] else {
            panic!()
        };
        match parent.now.state {
            TaskState::Done => assert_eq!(own.now.state, TaskState::Done, "WMH-4：{own:?}"),
            TaskState::Cancelled => assert!(is_over(own), "WMH-20：{own:?}"),
            _ => {}
        }
    }
}

/// 行から作った組をたどって、元に戻らないか。葉から順に取り除き、残りがなければ循環はない。
fn wmh_5_circles(world: &World) {
    let mut pairs: Vec<(Obj, Obj)> = Vec::new();
    for own in world.objects.values() {
        match own {
            Object::Project(own) => {
                pairs.extend(own.now.parent.map(|up| (own.id.into(), up.into())));
            }
            Object::Task(own) => {
                // 親は子の完了を待つ
                pairs.extend(own.now.parent.map(|up| (up.into(), own.id.into())));
            }
            Object::Goal(own) => {
                for row in world.goal_now(own).criteria {
                    let children = world.criteria[&row].1.iter();
                    pairs.extend(children.map(|low| (own.id.into(), (*low).into())));
                }
            }
            Object::Doc(own) => {
                pairs.extend(own.now.replaced_by.map(|next| (own.id.into(), next.into())));
            }
            _ => {}
        }
    }
    let waits = world.dependencies.iter();
    pairs.extend(waits.map(|own| (own.0.into(), own.1.into())));
    loop {
        let starts: BTreeSet<Obj> = pairs.iter().map(|own| own.0).collect();
        let before = pairs.len();
        pairs.retain(|own| starts.contains(&own.1));
        if pairs.len() == before {
            assert_eq!(pairs, [], "WMH-5：循環");
            return;
        }
    }
}

/// 達成した目標には、今の版への有効な達成が一つある。達成した操作の前に、どの条件も、崩れていない根拠で
/// 「満たした」になっている。
fn wmh_6_achievements(world: &World, old: &World) {
    let live = world.achievements.values().filter(|own| own.2);
    let live: Vec<(GoalId, Ver)> = live.map(|own| (own.0, own.1)).collect();
    for own in goals(world) {
        let mine: Vec<Ver> = live
            .iter()
            .filter(|row| row.0 == own.id)
            .map(|row| row.1)
            .collect();
        let achieved = own.now.state == GoalState::Achieved;
        let expected = own.now.version.now.filter(|_| achieved);
        assert_eq!(mine, Vec::from_iter(expected), "WMH-6：{own:?}");
        let Some(Object::Goal(before)) = old.objects.get(&own.id.into()) else {
            assert!(!achieved, "WMH-6：作ると同時に達成した");
            continue;
        };
        if !achieved || before.now.state == GoalState::Achieved {
            continue;
        }
        let rows = old.goal_now(before).criteria;
        assert!(!rows.is_empty(), "WMH-6：条件がない");
        for row in rows {
            let last = old
                .assessments
                .iter()
                .rfind(|own| (own.criterion, own.revision) == row);
            let last = last.unwrap_or_else(|| panic!("WMH-6：評価がない {own:?}"));
            assert_eq!(last.result, Assessed::Met, "WMH-6");
            let needs = old.criteria[&row].1.len();
            assert_eq!(last.children.len(), needs, "WMH-6：子の達成がない");
            assert!(needs > 0 || !last.evidence.is_empty(), "WMH-6：根拠がない");
            for (child, id) in &last.children {
                assert!(
                    old.achievements[id].2,
                    "WMH-6：{child:?} の達成が取り消された"
                );
            }
            for (id, accepted) in &last.evidence {
                let to = &old.refs[id].2;
                if let Ref::Wmh(to, at, _) = to {
                    assert!(!old.lost.contains(&(*to, *at)), "WMH-6：根拠が失われた");
                    let needs = to.kind == Kind::Report;
                    assert_eq!(accepted.is_some(), needs, "WMH-6");
                }
                let words = tasks::words_in(to);
                assert!(words.iter().all(|id| !old.erased.contains(id)), "WMH-6");
                assert!(
                    accepted.is_none_or(|id| old.acceptances[&id].1),
                    "WMH-6：根拠の受入が取り消された"
                );
            }
        }
    }
}

/// 目標の状態は、その目標への操作でだけ変わる。目標の操作で、作業は変わらない。
fn wmh_7_goals_stay(world: &World, old: &World, op: &Op) {
    let named: Vec<GoalId> = match op {
        Op::GoalStart(own) => vec![own.goal],
        Op::GoalAchieve(own) => vec![own.goal],
        Op::GoalAbandon(own) | Op::GoalReopen(own) => vec![own.goal],
        Op::Review(own) => {
            let all = own.items.iter().map(|own| old.proxies[&own.record].0.obj);
            all.filter(|own| own.kind == Kind::Goal)
                .map(|own| GoalId(own.id))
                .collect()
        }
        _ => vec![],
    };
    for own in goals(world) {
        if let Some(Object::Goal(before)) = old.objects.get(&own.id.into()) {
            let same = before.now.state == own.now.state;
            assert!(same || named.contains(&own.id), "WMH-7：{op:?} {own:?}");
        }
    }
    if name_of(op).starts_with("Goal") {
        for own in tasks(world) {
            let Object::Task(before) = &old.objects[&own.id.into()] else {
                panic!()
            };
            assert_eq!(before.now.state, own.now.state, "WMH-7：{op:?}");
        }
    }
}

/// 更新番号は、変わった対象だけが、一つの操作で1だけ増える。返すのは、当てた後の番号と版。
fn wmh_11_numbers(world: &World, old: &World, outcome: &Outcome) {
    for (obj, before) in &old.objects {
        let now = &world.objects[obj];
        let (from, to) = (before.rev().0, now.rev().0);
        assert!(to == from || to == from + 1, "WMH-11：{obj}");
        assert!(to != from || before == now, "WMH-11：{obj}");
    }
    for own in &outcome.items {
        let now = &world.objects[&own.obj];
        assert_eq!(
            (own.rev, own.version),
            (now.rev(), version_of(now)),
            "WMH-11"
        );
        assert_eq!(own.made, !old.objects.contains_key(&own.obj), "WMH-11");
    }
}

/// 対象の、親。
fn parent_of(object: &Object) -> Option<Obj> {
    match object {
        Object::Project(own) => own.now.parent.map(Obj::from),
        Object::Task(own) => own.now.parent.map(Obj::from),
        _ => None,
    }
}

/// 相手の側から結ばれたことは、更新日時に出さない。子が増えたか減っただけの親と、報告が訂正されただけのTaskは、
/// 更新番号だけが進む。更新日時が進むのは、内容が変わったか、自分の履歴か確かめた結果が残った対象だけ（WMH-17）。
fn wmh_17_dates(world: &World, old: &World, outcome: &Outcome) {
    let mut moved = BTreeSet::new();
    for (obj, now) in &world.objects {
        let ends = [old.objects.get(obj).and_then(parent_of), parent_of(now)];
        if ends[0] != ends[1] {
            moved.extend(ends.into_iter().flatten());
        }
    }
    // 実行は、Taskの値に従うので、Taskの記録とみなす。報告は、Taskより厳しい値を持てる
    let mut told = BTreeSet::new();
    for change in &outcome.changes {
        match change {
            Change::Event(own) => _ = told.insert(own.obj),
            Change::End(End::Proxy { id, .. }) => _ = told.insert(old.proxies[id].0.obj),
            Change::Make(Object::Run(own)) => _ = told.insert(own.task.into()),
            Change::Put(Row::Run(id, _)) => {
                let Object::Run(own) = &world.objects[&(*id).into()] else {
                    panic!()
                };
                told.insert(own.task.into());
            }
            Change::Make(Object::Report(own)) if own.corrects.is_some() => {
                moved.insert(own.task.into());
            }
            _ => {}
        }
    }
    for (obj, before) in &old.objects {
        let now = &world.objects[obj];
        let mut same = before.clone();
        *same.rev_mut() = now.rev();
        let own = same != *now || told.contains(obj);
        let dated = world.updated.get(obj) != old.updated.get(obj);
        assert_eq!(dated, own, "WMH-17：{obj}");
        let bumped = before.rev() != now.rev();
        assert_eq!(bumped, own || moved.contains(obj), "WMH-17：{obj}");
    }
}

/// `old` の行が、すべて同じ内容で残っているか。
fn kept<K: Ord + std::fmt::Debug, T: PartialEq + std::fmt::Debug>(
    old: &BTreeMap<K, T>,
    new: &BTreeMap<K, T>,
) {
    for (key, own) in old {
        assert_eq!(Some(own), new.get(key), "WMH-13：{key:?}");
    }
}

fn starts_with<T: PartialEq + std::fmt::Debug>(new: &[T], old: &[T]) {
    assert!(new.starts_with(old), "WMH-13：前の行が変わった {old:?}");
}

/// 決まった版、文章、報告、判断の行は、書き換わらない。版の番号は、減らず、使い回さない。
fn wmh_13_nothing_fixed_changes(world: &World, old: &World) {
    for (id, own) in &old.texts {
        let now = &world.texts[id];
        assert_eq!(
            (own.of, own.field, &own.body),
            (now.of, now.field, &now.body),
            "WMH-13"
        );
        assert_eq!(own.audience, now.audience, "WMH-13");
    }
    kept(&old.task_versions, &world.task_versions);
    kept(&old.goal_versions, &world.goal_versions);
    kept(&old.question_versions, &world.question_versions);
    kept(&old.doc_versions, &world.doc_versions);
    kept(&old.criteria, &world.criteria);
    kept(&old.groups, &world.groups);
    starts_with(&world.artifact_versions, &old.artifact_versions);
    starts_with(&world.versions, &old.versions);
    starts_with(&world.answers, &old.answers);
    starts_with(&world.conclusions, &old.conclusions);
    starts_with(&world.assessments, &old.assessments);
    starts_with(&world.integrations, &old.integrations);
    for (id, own) in &old.refs {
        // 外した資料と結び付きは、なくなる
        let ends = [Role::Input, Role::Related, Role::ReflectedIn].contains(&own.1);
        let now = world.refs.get(id);
        assert!(
            now == Some(own) || (now.is_none() && ends),
            "WMH-13：{own:?}"
        );
    }
    // 終わりの欄は、一度だけ埋まる
    for (id, (own, live)) in &old.acceptances {
        let (now, new) = &world.acceptances[id];
        assert!(own == now && (*live || !new), "WMH-13：{own:?}");
    }
    for (id, own) in &old.achievements {
        let now = &world.achievements[id];
        assert!(
            (own.0, own.1) == (now.0, now.1) && (own.2 || !now.2),
            "WMH-13"
        );
    }
    for (id, (own, live)) in &old.handed {
        let (now, new) = &world.handed[id];
        assert!(own == now && (*live || !new), "WMH-13：{own:?}");
    }
    for (obj, own) in &old.objects {
        let same = match (own, &world.objects[obj]) {
            (Object::Report(own), Object::Report(now)) => {
                let now = now.clone();
                *own == Report {
                    now: own.now.clone(),
                    ..now
                }
            }
            (Object::Run(own), Object::Run(now)) => {
                let now = now.clone();
                // 決まった結果は、変わらない
                let open = [RunState::Running, RunState::Unknown].contains(&own.now.state);
                (open || own.now == now.now)
                    && *own
                        == Run {
                            now: own.now.clone(),
                            ..now
                        }
            }
            (Object::Task(own), Object::Task(now)) => own.made == now.made,
            (Object::Goal(own), Object::Goal(now)) => own.made == now.made,
            (Object::Doc(own), Object::Doc(now)) => own.made == now.made,
            (Object::Project(own), Object::Project(now)) => own.made == now.made,
            (Object::Actor(own), Object::Actor(now)) => {
                (own.made, own.kind) == (now.made, now.kind)
            }
            (Object::Artifact(own), Object::Artifact(now)) => {
                (own.made, own.kind) == (now.made, now.kind)
            }
            (Object::Question(own), Object::Question(now)) => {
                (own.made, own.kind, own.to, own.group) == (now.made, now.kind, now.to, now.group)
            }
            _ => false,
        };
        assert!(same, "WMH-13：{own:?}");
    }
    let used = |own: &Object| match own {
        Object::Goal(own) => own.now.version,
        Object::Task(own) => own.now.version,
        Object::Doc(own) => own.now.version,
        Object::Question(own) => own.now.version,
        Object::Artifact(own) => own.now.version,
        _ => Version::default(),
    };
    for (obj, own) in &world.objects {
        let now = used(own);
        let rows = world.versions.iter().filter(|own| own.0 == *obj);
        let rows: Vec<Ver> = rows.map(|own| own.1).collect();
        assert!(rows.windows(2).all(|own| own[0] < own[1]), "WMH-13：{obj}");
        assert_eq!(rows.last().copied(), now.now, "WMH-13：{obj}");
        let before = old.objects.get(obj).map_or(0, |own| used(own).used);
        assert!(now.used >= before, "WMH-13：{obj}");
    }
}

/// 確定は、確定する操作だけで増え、終結した問いの今の版と、一つずつ対になる。
fn wmh_14_answers(world: &World, old: &World, op: &Op) {
    let concludes = matches!(op, Op::QuestionConclude(_) | Op::QuestionAsk(_));
    assert!(
        concludes || world.conclusions.len() == old.conclusions.len(),
        "WMH-14：{op:?}"
    );
    let mut rows = BTreeSet::new();
    for own in &world.conclusions {
        assert!(rows.insert((own.question, own.version)), "WMH-14：{own:?}");
    }
    for own in world.objects.values() {
        let Object::Question(own) = own else { continue };
        let answered = rows.contains(&(own.id, own.now.version.now.unwrap()));
        let resolved = own.now.state == QuestionState::Resolved;
        assert_eq!(answered, resolved, "WMH-14：{own:?}");
    }
}

/// 始めた時に、待つものがない。登録した依存は、満たしようがある。
fn wmh_15_16_waiting(world: &World, old: &World, op: &Op) {
    let state = |world: &World, id: TaskId| match &world.objects[&id.into()] {
        Object::Task(own) => own.now.state,
        other => panic!("{other:?}"),
    };
    for own in runs(world).filter(|own| !old.objects.contains_key(&own.id.into())) {
        for (_, on, into) in old.dependencies.iter().filter(|dep| dep.0 == own.task) {
            assert_eq!(state(old, *on), TaskState::Done, "WMH-15：{op:?}");
            let Some(into) = into else { continue };
            let row = old
                .acceptances
                .values()
                .find(|row| row.1 && row.0.task == *on);
            let artifacts = &row.unwrap().0.artifacts;
            assert!(!artifacts.is_empty(), "WMH-15：{op:?}");
            let to = &old.texts[into].body;
            for (artifact, version) in artifacts {
                let mut all = old.integrations.iter();
                let has = all.any(|own| {
                    (own.0, own.1) == (*artifact, *version) && old.texts[&own.2].body == *to
                });
                assert!(has, "WMH-15：取り込まれていない {op:?}");
            }
        }
        for (wait, _) in old.waits.values().filter(|own| own.1) {
            if wait.task != own.task || !wait.blocks {
                continue;
            }
            let on = wait.on.map(|id| question(old, id).now.state);
            assert_eq!(on, Some(QuestionState::Resolved), "WMH-15：{op:?}");
        }
    }
    for own in world
        .dependencies
        .iter()
        .filter(|own| !old.dependencies.contains(own))
    {
        assert_ne!(state(world, own.1), TaskState::Cancelled, "WMH-16：{op:?}");
        if let Some(into) = own.2 {
            let Object::Task(on) = &world.objects[&own.1.into()] else {
                panic!()
            };
            assert_eq!(definition(world, on).integrate_into, Some(into), "WMH-16");
        }
    }
}

/// 3章の表のとおりの、操作ごとの移り変わり。
fn wmh_18_turns(op: &Op, outcome: &Outcome) {
    let table: &[(&str, &[(&str, &str)])] = &[
        ("ActorEdit", &[("active", "retired"), ("retired", "active")]),
        (
            "ProjectEdit",
            &[("active", "retired"), ("retired", "active")],
        ),
        ("TaskAdd", &[("draft", "ready"), ("ready", "in_progress")]),
        ("TaskReady", &[("draft", "ready")]),
        ("TaskTake", &[("ready", "in_progress")]),
        ("TaskEdit", &[("in_progress", "ready")]),
        (
            "TaskCancel",
            &[
                ("draft", "cancelled"),
                ("ready", "cancelled"),
                ("in_progress", "cancelled"),
                ("in_review", "cancelled"),
                ("pending", "recorded"),
                ("running", "unknown"),
            ],
        ),
        ("TaskReopen", &[("cancelled", "draft")]),
        (
            "TaskAccept",
            &[("in_review", "done"), ("pending", "accepted")],
        ),
        (
            "TaskReturn",
            &[("in_review", "in_progress"), ("pending", "returned")],
        ),
        (
            "TaskCorrect",
            &[("done", "in_progress"), ("accepted", "returned")],
        ),
        (
            "RunReport",
            &[
                ("running", "succeeded"),
                ("running", "failed"),
                ("running", "interrupted"),
                ("unknown", "succeeded"),
                ("unknown", "failed"),
                ("unknown", "interrupted"),
                ("in_progress", "in_review"),
                ("pending", "corrected"),
                ("available", "unverified"),
                ("available", "lost"),
                ("unverified", "available"),
                ("unverified", "lost"),
                ("lost", "available"),
                ("lost", "unverified"),
            ],
        ),
        (
            "RunSettle",
            &[
                ("running", "unknown"),
                ("unknown", "failed"),
                ("unknown", "interrupted"),
            ],
        ),
        (
            "ArtifactVersion",
            &[
                ("available", "unverified"),
                ("available", "lost"),
                ("unverified", "available"),
                ("unverified", "lost"),
                ("lost", "available"),
                ("lost", "unverified"),
            ],
        ),
        ("GoalStart", &[("candidate", "active")]),
        ("GoalAchieve", &[("active", "achieved")]),
        (
            "GoalAbandon",
            &[("candidate", "abandoned"), ("active", "abandoned")],
        ),
        (
            "GoalReopen",
            &[
                ("achieved", "active"),
                ("abandoned", "active"),
                ("abandoned", "candidate"),
            ],
        ),
        ("QuestionAsk", &[("open", "resolved")]),
        (
            "QuestionConclude",
            &[("open", "resolved"), ("deferred", "resolved")],
        ),
        ("QuestionDefer", &[("open", "deferred")]),
        (
            "QuestionWithdraw",
            &[("open", "withdrawn"), ("deferred", "withdrawn")],
        ),
        (
            "QuestionReopen",
            &[
                ("deferred", "open"),
                ("withdrawn", "open"),
                ("resolved", "open"),
            ],
        ),
        (
            "Review",
            &[
                ("done", "in_review"),
                ("accepted", "pending"),
                ("draft", "cancelled"),
                ("ready", "cancelled"),
                ("in_progress", "cancelled"),
                ("in_review", "cancelled"),
                ("pending", "recorded"),
                ("cancelled", "draft"),
                ("active", "abandoned"),
                ("abandoned", "active"),
                ("abandoned", "candidate"),
                ("achieved", "active"),
                ("resolved", "open"),
            ],
        ),
    ];
    let name = name_of(op);
    let row = table
        .iter()
        .find(|own| own.0 == name)
        .map_or(&[][..], |own| own.1);
    for change in &outcome.changes {
        let Change::Event(own) = change else { continue };
        let (Some(Value::State(from)), Some(Value::State(to))) = (&own.from, &own.to) else {
            continue;
        };
        let pair = (from.name(), to.name());
        // 文書は、どの状態からどれへでも移れる
        let doc = own.obj.kind == Kind::Doc && name == "DocRevise";
        assert!(pair.0 != pair.1, "WMH-18：動かない移り変わり {own:?}");
        assert!(doc || row.contains(&pair), "WMH-18：{name} {pair:?}");
    }
}

/// 誰の判断か。足した行と、その前の世界から確かめる。
fn wmh_21_22_23_judges(world: &World, old: &World, op: &Op, outcome: &Outcome) {
    let act = outcome.act;
    let judge = world.actor(act.decided_by);
    for own in &world.conclusions[old.conclusions.len()..] {
        let Some(Object::Question(asked)) = old.objects.get(&own.question.into()) else {
            // 起票と一緒の確定は、決める問いなら宛先だけ、確かめる問いなら質問した側だけ
            let asked = question(world, own.question);
            let who = match asked.kind {
                QuestionKind::Decide => asked.to,
                QuestionKind::Fact => asked.now.held.requester,
            };
            assert_eq!(who, Some(judge.id), "WMH-21：{own:?}");
            continue;
        };
        assert!(concludes(old, asked, judge.id), "WMH-21：{own:?}");
        assert!(
            !asked.now.person_only || act.by == act.decided_by,
            "WMH-21：{own:?}"
        );
    }
    for (id, (own, _)) in &world.acceptances {
        if old.acceptances.contains_key(id) {
            continue;
        }
        let Object::Report(report) = &old.objects[&own.report.into()] else {
            panic!()
        };
        let mine = [report.executor, report.made.by].contains(&judge.id);
        assert_eq!(own.own_result, mine, "WMH-22：{own:?}");
        let agent = judge.kind == ActorKind::Agent;
        assert!(
            !(mine && agent) || accept::permitted(old, judge.id, own.task),
            "WMH-22：{own:?}"
        );
    }
    // 自動処理が行えるのは、事実の記録と、任された引き受けだけ
    if judge.kind == ActorKind::Automation {
        let facts = [
            "ActorAdd",
            "TaskTake",
            "RunStart",
            "RunReport",
            "RunSettle",
            "ArtifactAdd",
            "ArtifactVersion",
            "ArtifactIntegrated",
        ];
        assert!(facts.contains(&&name_of(op)[..]), "WMH-23：{op:?}");
    }
}

fn wmh_24_admins(world: &World) {
    let all: Vec<Actor> = world.actors.iter().map(|id| world.actor(*id)).collect();
    assert!(all.iter().any(is_admin), "WMH-24：管理者がいない");
    let people = |own: &Actor| !own.now.admin || own.kind == ActorKind::Person;
    assert!(all.iter().all(people), "WMH-24：人でない管理者がいる");
}

/// 返すのは、前に読めたか、作ったものだけ。緩むのは、人が本人として行う `visibility` だけ。エージェントが
/// 書いた文章は、会話の値より緩くない。
fn wmh_17_26_33_audiences(
    world: &World,
    old: &World,
    request: &Request,
    op: &Op,
    outcome: &Outcome,
) {
    let (act, reader) = (outcome.act, reader_of(request));
    let known = |obj: Obj| !old.objects.contains_key(&obj) || shown(old, obj, reader);
    assert!(
        outcome.items.iter().all(|own| known(own.obj)),
        "WMH-17：{op:?}"
    );
    let about = outcome.warnings.iter().filter_map(|own| own.obj);
    assert!(about.into_iter().all(|own| known(own.0)), "WMH-17：{op:?}");
    let by = world.actor(act.by);
    let person = by.kind == ActorKind::Person && act.by == act.decided_by;
    let opens = person && matches!(op, Op::Visibility(_));
    let value =
        |world: &World, obj: Obj| world.objects.get(&obj).and_then(Object::audience).cloned();
    for obj in old.objects.keys() {
        if let (Some(from), Some(to)) = (value(old, *obj), value(world, *obj)) {
            assert!(opens || within(&to, &from), "WMH-26：{obj} {op:?}");
        }
    }
    let Conversation::Value(ai) = &request.conversation else {
        return;
    };
    let limit = Audience {
        ai: ai.clone(),
        external: External::Public,
    };
    for change in &outcome.changes {
        let Change::Text(own) = change else { continue };
        let own_value = own.audience.clone().or_else(|| value(world, own.of));
        // 値を持たないActorの文章は、文章の値で決まる
        let agent = by.kind == ActorKind::Agent;
        let fits = own_value.is_some_and(|own| within(&own, &limit));
        assert!(!agent || fits, "WMH-33：{own:?} {op:?}");
    }
}

// ---- すべての操作を混ぜた長い列 ----

/// `count` 本の列を、`steps` 回ずつ、並べて流す。どの操作も、列の後の半分でも通っていることを確かめる。
fn run_long(count: usize, steps: usize) {
    let all = fixed(many(dice(), steps), count);
    let threads = 8;
    let seen: Vec<BTreeMap<String, usize>> = std::thread::scope(|scope| {
        let parts = all.chunks(count.div_ceil(threads)).map(|part| {
            scope.spawn(move || {
                let mut late = BTreeMap::new();
                for (at, steps) in part.iter().enumerate() {
                    let start = flow::STARTS[at % flow::STARTS.len()];
                    flow::run_with(start(), steps, read_whole, &mut |at, op| {
                        if at > steps.len() / 2 {
                            *late.entry(name_of(op)).or_default() += 1;
                        }
                    });
                }
                late
            })
        });
        let parts: Vec<_> = parts.collect();
        parts.into_iter().map(|own| own.join().unwrap()).collect()
    });
    let mut late: BTreeMap<String, usize> = BTreeMap::new();
    for (name, count) in seen.into_iter().flatten() {
        *late.entry(name).or_default() += count;
    }
    let every = [
        "ActorAdd",
        "ActorEdit",
        "ProjectAdd",
        "ProjectEdit",
        "GrantGive",
        "GrantRevoke",
        "GrantTakeOver",
        "Visibility",
        "TaskAdd",
        "TaskEdit",
        "TaskReady",
        "TaskTake",
        "TaskDepend",
        "TaskWait",
        "TaskCancel",
        "TaskReopen",
        "RunStart",
        "RunReport",
        "RunSettle",
        "TaskAccept",
        "TaskReturn",
        "TaskCorrect",
        "GoalAdd",
        "GoalEdit",
        "GoalStart",
        "GoalRequire",
        "GoalAssess",
        "GoalAchieve",
        "GoalAbandon",
        "GoalReopen",
        "QuestionAsk",
        "QuestionEdit",
        "QuestionAnswer",
        "QuestionConclude",
        "QuestionDefer",
        "QuestionWithdraw",
        "QuestionReopen",
        "ArtifactAdd",
        "ArtifactVersion",
        "ArtifactIntegrated",
        "DocAdd",
        "DocRevise",
        "LinkAdd",
        "LinkRemove",
        "Review",
    ];
    let missing: Vec<_> = every
        .iter()
        .filter(|name| !late.contains_key(**name))
        .collect();
    assert!(missing.is_empty(), "{missing:?} {late:?}");
}

/// ふだん流す分。
#[test]
fn everything_mixed_keeps_the_rules() {
    run_long(72, 1_200);
}

/// 長く流す分。`cargo test -p wmh-rules -- --ignored` で流す。
#[test]
#[ignore = "長い。変える前後に、別に流す"]
fn everything_mixed_for_long_keeps_the_rules() {
    run_long(720, 3_000);
}
