//! Goalを作る、直す、始める、必要な子を結ぶ試験。別の判定は、前の世界と入力から、あるはずの世界を
//! 作って比べる。

use std::{
    array,
    collections::{BTreeMap, BTreeSet},
    format, vec,
};

use super::{
    examples::refused,
    tasks::*,
    visibility::{Bits, bits, check_values, from_origin, open},
    *,
};

pub fn goal(world: &World, id: GoalId) -> Goal {
    match &world.objects[&id.into()] {
        Object::Goal(own) => own.clone(),
        other => panic!("{other:?}"),
    }
}

// ---- 別の判定 ----

/// 条件の中身。ID、改訂番号、文面、必要な子。新しい条件には、IDがまだない。
type Row = (Option<CriterionId>, u32, String, BTreeSet<GoalId>);

type Told = (EventKind, Option<Field>, Option<Value>, Option<Value>);

fn content(world: &World, id: GoalId) -> ([Option<String>; 3], Vec<Row>) {
    let def = world.goal_now(&goal(world, id));
    let texts = [def.outcome, def.scope, def.out_of_scope];
    let rows = def.criteria.into_iter().map(|(id, revision)| {
        let (text, children) = &world.criteria[&(id, revision)];
        let children = children.iter().copied().collect();
        (Some(id), revision, body(world, *text), children)
    });
    (texts.map(|id| id.map(|id| body(world, id))), rows.collect())
}

/// 渡された条件を当てた後の、あるはずの条件。挙げられない条件があれば `None`。
fn planned(old: &[Row], given: &[CriterionInput]) -> Option<Vec<Row>> {
    let named: Vec<_> = given.iter().filter_map(|own| own.id).collect();
    let twice = named.iter().collect::<BTreeSet<_>>().len() < named.len();
    if twice
        || named
            .iter()
            .any(|id| old.iter().all(|own| own.0 != Some(*id)))
    {
        return None;
    }
    // IDを書いたもの、文面と必要な子の両方が合うもの、文面だけが合うものの順に、まだ取られていない
    // 条件を取る
    let mut taken: BTreeMap<usize, &Row> = BTreeMap::new();
    for round in 0..3 {
        for (at, own) in given.iter().enumerate() {
            let fits = |row: &&Row| match (round, own.id, &own.requires) {
                (0, Some(id), _) => row.0 == Some(id),
                (1, None, Some(all)) => row.2 == own.text && row.3 == all.iter().copied().collect(),
                (2, None, _) => row.2 == own.text,
                _ => false,
            };
            let free = |row: &&Row| taken.values().all(|own| own.0 != row.0);
            if !taken.contains_key(&at)
                && let Some(row) = old.iter().filter(free).find(fits)
            {
                taken.insert(at, row);
            }
        }
    }
    let rows = given.iter().enumerate().map(|(at, own)| {
        let known = taken.get(&at);
        let before = known.map(|old| old.3.clone()).unwrap_or_default();
        let given = own.requires.as_ref();
        let children = given.map_or(before, |own| own.iter().copied().collect());
        match known {
            None => (None, 1, own.text.clone(), children),
            Some(old) => {
                let changed = old.2 != own.text || old.3 != children;
                (
                    old.0,
                    old.1 + u32::from(changed),
                    own.text.clone(),
                    children,
                )
            }
        }
    });
    Some(rows.collect())
}

/// `require` を当てた後の、あるはずの条件。
fn required(old: &[Row], own: &GoalRequire) -> Option<Vec<Row>> {
    let mut new = old.to_vec();
    let row = new.iter_mut().find(|row| row.0 == Some(own.criterion))?;
    let moved = match own.remove {
        true => row.3.remove(&own.child),
        false => row.3.insert(own.child),
    };
    row.1 += 1;
    moved.then_some(new)
}

fn needed(world: &World, id: GoalId) -> BTreeSet<GoalId> {
    content(world, id)
        .1
        .into_iter()
        .flat_map(|own| own.3)
        .collect()
}

/// `id` と、必要な子をたどって着くGoal。
fn whole(world: &World, id: GoalId) -> BTreeSet<GoalId> {
    let (mut all, mut todo) = (BTreeSet::new(), vec![id]);
    while let Some(id) = todo.pop() {
        if all.insert(id) {
            todo.extend(needed(world, id));
        }
    }
    all
}

/// 触れる子。結ぶもの、外すもの、挙げ直したもの。
fn touched(old: &[Row], new: &[Row], given: &[CriterionInput]) -> BTreeSet<GoalId> {
    let mut all = BTreeSet::new();
    for own in old {
        match new.iter().position(|row| row.0 == own.0) {
            Some(at) if given[at].requires.is_none() => {}
            _ => all.extend(&own.3),
        }
    }
    let given = given.iter().flat_map(|own| own.requires.iter().flatten());
    all.extend(given);
    all
}

/// 新しく結ぶ子が、どれも、中止していなくて、循環しないか。
fn fits(world: &World, own: Option<GoalId>, old: &[Row], new: &[Row]) -> bool {
    new.iter().all(|row| {
        let before = old.iter().find(|old| old.0 == row.0 && old.0.is_some());
        let before = before.map(|old| old.3.clone()).unwrap_or_default();
        row.3.difference(&before).all(|child| {
            goal(world, *child).now.state != GoalState::Abandoned
                && own.is_none_or(|own| !whole(world, *child).contains(&own))
        })
    })
}

fn is_blank(fields: &GoalFields) -> bool {
    let mut criteria = fields.criteria.iter().flatten();
    criteria.any(|own| filled(&own.text).is_none())
}

/// 3章から5章の条件。`judge` は、渡し方の決まりに合う、判断した人。
pub fn allowed(world: &World, request: &Request, op: &Op, judge: &Actor) -> bool {
    let shows = |obj: Obj| shown(world, obj, reader_of(request));
    let active = |id: ActorId| world.actor(id).now.state == Life::Active;
    let requests = |id: ActorId| active(id) && world.actor(id).kind != ActorKind::Automation;
    let person = |id: Option<ActorId>| id.is_none_or(|id| shows(id.into()));
    let origins = |all: &[Origin]| {
        all.iter().all(|own| match own.to {
            Ref::Wmh(obj, ..) => shows(obj),
            _ => own.audience.is_some(),
        })
    };
    let find = |id: GoalId, expect: Option<Rev>| {
        let own = shows(id.into()).then(|| goal(world, id));
        own.filter(|own| expect.is_none_or(|rev| rev == own.now.held.rev))
    };
    let may = |own: &Goal, right| holds(world, judge.id, right, Node::Goal(own.id));
    let makes = |own: &Goal| own.now.state == GoalState::Candidate && own.made.by == judge.id;
    let is_open = |own: &Goal| [GoalState::Candidate, GoalState::Active].contains(&own.now.state);
    judge.kind != ActorKind::Automation
        && match op {
            Op::GoalAdd(add) => {
                let given = add.fields.criteria.as_deref().unwrap_or_default();
                filled(&add.title).is_some()
                    && !is_blank(&add.fields)
                    && planned(&[], given).is_some_and(|new| {
                        let all = touched(&[], &new, given);
                        all.iter().all(|id| shows((*id).into())) && fits(world, None, &[], &new)
                    })
                    && person(add.requester)
                    && person(add.assignee)
                    && add.requester.is_none_or(requests)
                    && add.assignee.is_none_or(active)
                    && add.projects.iter().all(|id| shows((*id).into()))
                    && origins(&add.derived_from)
            }
            Op::GoalEdit(edit) => find(edit.goal, edit.expect).is_some_and(|own| {
                let now = &own.now;
                let (_, old) = content(world, own.id);
                let new = match &edit.fields.criteria {
                    Some(given) => planned(&old, given),
                    None => Some(old.clone()),
                };
                let Some(new) = new else { return false };
                let given = edit.fields.criteria.as_ref();
                let named = given.map(|given| touched(&old, &new, given));
                let ties = tasks::projects_of(world, own.id.into());
                let kept = edit
                    .projects
                    .clone()
                    .unwrap_or(ties.iter().copied().collect());
                let mut projects = kept
                    .iter()
                    .chain(ties.iter().filter(|id| !kept.contains(id)));
                let assigns = edit.assignee.is_some_and(|to| to != now.assignee);
                let names = edit
                    .requester
                    .is_some_and(|id| now.held.requester != Some(id));
                let worker = edit.assignee.unwrap_or(now.assignee);
                let redefines = edit.fields != GoalFields::default();
                let only_assigns = !redefines
                    && edit.title.is_none()
                    && edit.summary.is_none()
                    && edit.requester.is_none()
                    && edit.projects.is_none()
                    && edit.derived_from.is_empty()
                    && edit.assignee.is_some();
                edit.title
                    .as_deref()
                    .is_none_or(|text| filled(text).is_some())
                    && !is_blank(&edit.fields)
                    && named.iter().flatten().all(|id| shows((*id).into()))
                    && (edit.projects.is_none() || projects.all(|id| shows((*id).into())))
                    && person(edit.requester)
                    && person(edit.assignee.flatten())
                    && origins(&edit.derived_from)
                    && (makes(&own) || only_assigns || may(&own, Right::Manage))
                    && (makes(&own) || edit.assignee.is_none() || may(&own, Right::Plan))
                    && (edit.requester.is_none()
                        || now.held.requester.is_some()
                        || now.held.owner == judge.id)
                    && (!names
                        || (now.held.requester.is_none()
                            && now.state == GoalState::Candidate
                            && edit.requester.is_some_and(requests)))
                    && (is_open(&own) || (!redefines && !assigns))
                    && (!assigns || edit.assignee.flatten().is_none_or(active))
                    && fits(world, Some(own.id), &old, &new)
                    && (now.state != GoalState::Active || (worker.is_some() && !new.is_empty()))
            }),
            Op::GoalStart(own) => find(own.goal, own.expect).is_some_and(|own| {
                may(&own, Right::Manage)
                    && own.now.state == GoalState::Candidate
                    && own.now.held.requester.is_some()
                    && own.now.assignee.is_some()
                    && !content(world, own.id).1.is_empty()
            }),
            Op::GoalRequire(require) => find(require.goal, require.expect).is_some_and(|own| {
                let (_, old) = content(world, own.id);
                shows(require.child.into())
                    && (makes(&own) || may(&own, Right::Manage))
                    && is_open(&own)
                    && required(&old, require)
                        .is_some_and(|new| fits(world, Some(own.id), &old, &new))
            }),
            other => panic!("{other:?}"),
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
    let reader = reader_of(request);
    let agent = world.actor(act.by).kind == ActorKind::Agent;
    let changed = !outcome.changes.is_empty();
    let id = match op {
        Op::GoalAdd(_) => GoalId(outcome.items[0].obj.id),
        Op::GoalEdit(own) => own.goal,
        Op::GoalStart(own) => own.goal,
        Op::GoalRequire(own) => own.goal,
        other => panic!("{other:?}"),
    };
    let (obj, new) = (Obj::from(id), goal(world, id));
    let before = old.objects.contains_key(&obj).then(|| goal(old, id));
    let (had, old_rows) = before
        .as_ref()
        .map(|_| content(old, id))
        .unwrap_or_default();
    let (has, new_rows) = content(world, id);
    let id_of = |id: ActorId| Value::Obj(id.into());
    let state = |own| Some(Value::State(State::Goal(own)));
    let mut told: Vec<Told> = Vec::new();

    // 入力と前の状態から、あるはずの定義を求める
    let empty = GoalFields::default();
    let (title, summary, fields) = match op {
        Op::GoalAdd(own) => (Some(&own.title), own.summary.as_ref(), &own.fields),
        Op::GoalEdit(own) => (own.title.as_ref(), own.summary.as_ref(), &own.fields),
        _ => (None, None, &empty),
    };
    let given = [&fields.outcome, &fields.scope, &fields.out_of_scope];
    for ((had, has), given) in had.iter().zip(&has).zip(given) {
        assert_eq!(*has, given.as_deref().map_or(had.clone(), filled), "{op:?}");
    }
    let expected = match (op, &fields.criteria) {
        (Op::GoalRequire(own), _) => required(&old_rows, own),
        (_, Some(given)) => planned(&old_rows, given),
        _ => Some(old_rows.clone()),
    };
    let expected = expected.unwrap();
    assert_eq!(new_rows.len(), expected.len());
    for (own, expected) in new_rows.iter().zip(&expected) {
        // 新しい条件のIDは、これまでにない
        let fresh = old.criteria.keys().all(|key| Some(key.0) != own.0);
        assert_eq!(expected.0.is_none(), fresh);
        assert_eq!(
            (own.1, &own.2, &own.3),
            (expected.1, &expected.2, &expected.3)
        );
    }
    // WMH-13：決まった条件と版は、変わらない
    assert!(
        old.criteria
            .iter()
            .all(|(key, own)| &world.criteria[key] == own)
    );
    assert!(
        old.goal_versions
            .iter()
            .all(|(key, own)| &world.goal_versions[key] == own)
    );

    let mut now = before
        .as_ref()
        .map_or(new.now.clone(), |own| own.now.clone());
    if let Op::GoalAdd(add) = op {
        let person = (!agent).then_some(act.by);
        let requester = add.requester.or(person);
        now = GoalNow {
            held: Held {
                requester,
                owner: requester.unwrap_or(act.by),
                rev: Rev(1),
                audience: new.now.held.audience.clone(),
            },
            state: GoalState::Candidate,
            version: Version::default(),
            draft: Some(world.goal_now(&new)),
            assignee: add.assignee,
            ..new.now.clone()
        };
        told.push((EventKind::Created, None, None, state(GoalState::Candidate)));
        told.extend(
            add.assignee
                .map(|to| (EventKind::Assignment, None, None, Some(id_of(to)))),
        );
    }
    let text = |own: &Option<TextId>, world: &World| own.map(|id| body(world, id));
    let old_title = before.as_ref().map(|own| body(old, own.now.title));
    let old_summary = before.as_ref().and_then(|own| text(&own.now.summary, old));
    assert_eq!(
        Some(body(world, new.now.title)),
        title.cloned().or(old_title.clone())
    );
    let new_summary = summary.map_or(old_summary.clone(), |text| filled(text));
    assert_eq!(text(&new.now.summary, world), new_summary);
    if let Some(own) = &before {
        let pairs = [
            (Field::Title, Some(own.now.title), Some(new.now.title)),
            (Field::Summary, own.now.summary, new.now.summary),
        ];
        for (field, from, to) in pairs {
            assert_eq!(from == to, text(&from, old) == text(&to, world));
            let [from, to] = [from, to].map(|id| id.map(Value::Text));
            told.extend((from != to).then_some((EventKind::Edited, Some(field), from, to)));
        }
    }
    (now.title, now.summary) = (new.now.title, new.now.summary);

    // WMH-18：版と状態
    let same = before.is_some() && had == has && old_rows == new_rows;
    let starts = matches!(op, Op::GoalStart(_));
    if before.is_some() && (starts || (!same && now.state != GoalState::Candidate)) {
        let next = Ver::new(now.version.used + 1).unwrap();
        let from = now.version.now.map(Value::Version);
        told.push((EventKind::Version, None, from, Some(Value::Version(next))));
        now.version = Version {
            now: Some(next),
            used: next.number(),
        };
        now.draft = None;
        seen.insert(
            if starts {
                "始めて版になる"
            } else {
                "目標の版が増える"
            }
            .into(),
        );
        let fixed = &world.goal_versions[&(id, next)];
        assert_eq!(fixed.criteria.len(), new_rows.len());
    } else if before.is_some() && !same {
        let [was, is] =
            [(old, before.as_ref().unwrap()), (world, &new)].map(|own| own.0.goal_now(own.1));
        for (field, from, to) in [
            (Field::Outcome, was.outcome, is.outcome),
            (Field::Scope, was.scope, is.scope),
            (Field::OutOfScope, was.out_of_scope, is.out_of_scope),
        ] {
            let [from, to] = [from, to].map(|id| id.map(Value::Text));
            told.extend((from != to).then_some((EventKind::Edited, Some(field), from, to)));
        }
        let moved = (EventKind::Edited, Some(Field::Criterion), None, None);
        told.extend((old_rows != new_rows).then_some(moved));
        now.draft = Some(is);
        seen.insert("候補を直す".into());
    }
    if starts {
        told.push((
            EventKind::State,
            None,
            state(now.state),
            state(GoalState::Active),
        ));
        now.state = GoalState::Active;
    }
    let mut joins = Vec::new();
    let mut requested = false;
    let mut assigned = before.is_none().then_some(new.now.assignee).flatten();
    if let Op::GoalEdit(edit) = op {
        if let Some(requester) = edit.requester.filter(|_| now.held.requester.is_none()) {
            let from = Some(id_of(now.held.owner));
            told.push((EventKind::Rights, None, from, Some(id_of(requester))));
            (now.held.requester, now.held.owner) = (Some(requester), requester);
            requested = true;
            seen.insert("目標の依頼者を決める".into());
        }
        if let Some(to) = edit.assignee.filter(|to| *to != now.assignee) {
            let [from, value] = [now.assignee, to].map(|own| own.map(id_of));
            told.push((EventKind::Assignment, None, from, value));
            (now.assignee, assigned) = (to, to);
        }
        let [was, is] = [old, world].map(|world| tasks::projects_of(world, obj));
        let given = |own: &Vec<ProjectId>| own.iter().copied().collect();
        assert_eq!(is, edit.projects.as_ref().map_or(was.clone(), given));
        let link = |id: &ProjectId| Some(Value::Obj((*id).into()));
        joins.extend(is.difference(&was).copied());
        told.extend(
            is.difference(&was)
                .map(|id| (EventKind::Link, None, None, link(id))),
        );
        told.extend(
            was.difference(&is)
                .map(|id| (EventKind::Link, None, link(id), None)),
        );
        for origin in &edit.derived_from {
            let to = match origin.to {
                Ref::Wmh(to, ..) => Some(Value::Obj(to)),
                _ => None,
            };
            told.push((EventKind::Link, Some(Field::DerivedFrom), None, to));
        }
    }
    if let Op::GoalAdd(add) = op {
        joins.extend(add.projects.iter().copied());
        let own: BTreeSet<_> = add.projects.iter().copied().collect();
        assert_eq!(tasks::projects_of(world, obj), own);
    }

    // WMH-26、33：値。子の値は合わせない
    let both = |a: Bits, b: Bits| -> Bits { array::from_fn(|at| a[at] && b[at]) };
    let value = |obj: Obj| bits(old.objects[&obj].audience().unwrap());
    let first = match op {
        Op::GoalAdd(add) => bits(&Audience {
            ai: add.ai.clone().unwrap_or(open()),
            external: add.external.unwrap_or(External::None),
        }),
        _ => value(obj),
    };
    let origins = match op {
        Op::GoalAdd(add) => &add.derived_from[..],
        Op::GoalEdit(edit) => &edit.derived_from,
        _ => &[],
    };
    let mut closed = joins
        .iter()
        .fold(first, |now, id| both(now, value((*id).into())));
    for origin in origins {
        closed = both(closed, from_origin(old, request, agent, origin));
    }
    let wrote = outcome.changes.iter().any(|change| match change {
        Change::Text(own) => {
            assert_eq!(own.of, obj);
            let apart = [Field::Reference, Field::Reason].contains(&own.field);
            assert_eq!(own.audience.is_some(), apart && agent);
            !apart
        }
        _ => false,
    });
    if let (true, true, Conversation::Value(ai)) = (wrote, agent, &request.conversation) {
        let (ai, external) = (ai.clone(), External::Public);
        closed = both(closed, bits(&Audience { ai, external }));
    }
    assert_eq!(bits(&new.now.held.audience), closed, "{op:?}");
    let turned = match before.is_some() {
        true => vec![(obj, new.now.held.audience.clone())],
        false => vec![],
    };
    check_values(world, old, &turned, false, None);
    let warning = Warning {
        code: WarningCode::StricterApplied,
        obj: Some((obj, None)),
    };
    assert_eq!(
        others(outcome),
        Vec::from_iter((closed != first).then_some(warning))
    );
    now.held.audience = new.now.held.audience.clone();
    let old_rev = before.as_ref().map_or(0, |own| own.now.held.rev.0);
    now.held.rev = Rev(old_rev + u64::from(changed));
    assert_eq!(new.now, now, "{op:?}");
    assert_eq!(
        changed,
        before.is_none() || !told.is_empty() || closed != first
    );

    // WMH-7：ほかの対象は、値と、そのための更新番号のほかは変わらない
    let mut items = vec![(obj, new.now.held.rev, before.is_none())];
    for (other, was) in old.objects.iter().filter(|own| *own.0 != obj) {
        let is = &world.objects[other];
        let mut expected = was.clone();
        if is.audience() != was.audience() {
            *expected.audience_mut().unwrap() = is.audience().unwrap().clone();
            expected.rev_mut().0 += 1;
            items.extend(shown(old, *other, reader).then_some((*other, is.rev(), false)));
        }
        assert_eq!(*is, expected, "{op:?}");
    }
    assert_eq!(
        world.objects.len(),
        old.objects.len() + usize::from(before.is_none())
    );
    let returned = outcome.items.iter().map(|own| (own.obj, own.rev, own.made));
    let returned: Vec<_> = returned.collect();
    assert_eq!(returned[0], items[0]);
    let set = |all: Vec<(Obj, Rev, bool)>| all.into_iter().collect::<BTreeSet<_>>();
    assert_eq!((returned.len(), set(returned)), (items.len(), set(items)));

    // WMH-22：任せた相手
    let gained = new_rows.iter().any(|row| {
        let was = old_rows.iter().find(|old| old.0 == row.0);
        row.3
            .iter()
            .any(|child| was.is_none_or(|old| !old.3.contains(child)))
    });
    let mut pairs = BTreeSet::new();
    if let Some(worker) = assigned {
        pairs.extend(tasks::pairs(world, [act.decided_by], [worker]));
    }
    let owner_of = |on: &Node| world.objects[&(*on).into()].held().unwrap().owner;
    if gained || requested {
        let on = Node::Goal(id);
        let uppers = rights::above(world, on);
        let lowers = world
            .nodes
            .iter()
            .filter(|low| rights::above(world, **low).contains(&on));
        let lowers: Vec<_> = lowers.map(owner_of).collect();
        pairs.extend(tasks::pairs(world, uppers.iter().map(owner_of), lowers));
        seen.extend(gained.then(|| "必要な子を結ぶ".into()));
    }
    let known: BTreeSet<_> = old.entrusted.iter().copied().collect();
    let added: Vec<_> = world.entrusted[old.entrusted.len()..].to_vec();
    let expected: BTreeSet<_> = pairs.difference(&known).copied().collect();
    assert_eq!(added.len(), expected.len());
    assert_eq!(
        added.into_iter().collect::<BTreeSet<_>>(),
        expected,
        "{op:?}"
    );

    // 履歴と理由
    if before.is_some() && closed != first {
        let from = before
            .as_ref()
            .map(|own| Value::Audience(own.now.held.audience.clone()));
        let to = Some(Value::Audience(new.now.held.audience.clone()));
        told.push((EventKind::Visibility, None, from, to));
    }
    let given = match op {
        Op::GoalEdit(edit) => edit.reason.as_deref().and_then(filled),
        _ => None,
    };
    let reasons = outcome.changes.iter().filter_map(|change| match change {
        Change::Text(own) if own.field == Field::Reason => Some(own),
        _ => None,
    });
    let reasons: Vec<_> = reasons.collect();
    assert!(
        reasons
            .iter()
            .map(|own| own.body.clone())
            .eq(given.filter(|_| changed))
    );
    let reason = reasons.first().map(|own| own.id);
    let mut happened = Vec::new();
    for change in &outcome.changes {
        let Change::Event(own) = change else { continue };
        if own.obj != obj {
            assert_eq!(own.kind, EventKind::Visibility);
            continue;
        }
        let made = own.kind == EventKind::Created;
        let turned = own.kind == EventKind::Visibility;
        assert_eq!(own.version, now.version.now.filter(|_| !made));
        assert_eq!(own.reason, reason.filter(|_| !turned));
        happened.push((own.kind, own.field, own.from.clone(), own.to.clone()));
    }
    assert_eq!(happened.len(), told.len(), "{happened:?} {told:?}");
    assert!(
        told.iter().all(|own| happened.contains(own)),
        "{happened:?} {told:?}"
    );

    // WMH-25
    let decision = match op {
        Op::GoalAdd(_) => Decision::Register,
        Op::GoalStart(_) => Decision::Ready,
        Op::GoalEdit(edit) => {
            let only = GoalEdit {
                expect: edit.expect,
                assignee: edit.assignee,
                reason: edit.reason.clone(),
                ..edit_goal(id)
            };
            match edit.assignee.is_some() && *edit == only {
                true => Decision::Assign,
                false => Decision::Edit,
            }
        }
        _ => Decision::Edit,
    };
    let noted = outcome.changes.iter().filter_map(|change| match change {
        Change::Add(Fixed::Proxy(own)) => Some((own.obj, own.version, own.decision, own.act)),
        _ => None,
    });
    let expected =
        (changed && act.by != act.decided_by).then_some((obj, now.version.now, decision, act));
    assert!(noted.eq(expected), "{op:?}");
    for (name, happened) in [
        ("候補から外す", new_rows.len() < old_rows.len()),
        (
            "評価を引き継ぐ条件がある",
            !same && old_rows.iter().any(|own| new_rows.contains(own)),
        ),
        ("同じ内容で目標を直す", same && fields != &empty),
        (
            "必要な子で条件を見分ける",
            fields
                .criteria
                .iter()
                .flatten()
                .zip(&new_rows)
                .any(|(given, row)| {
                    let mut twins = old_rows.iter().filter(|own| own.2 == row.2);
                    given.id.is_none()
                        && twins.next().is_some_and(|own| own.0 != row.0)
                        && old_rows.contains(row)
                }),
        ),
        ("目標を厳しくする", closed != first && before.is_some()),
    ] {
        seen.extend(happened.then(|| name.into()));
    }
}

/// 目標の親子に、循環がない（WMH-5）。
pub fn check_circles(world: &World) {
    for on in &world.nodes {
        if let Node::Goal(id) = on {
            let below = needed(world, *id);
            let below = below.into_iter().flat_map(|child| whole(world, child));
            assert!(!below.collect::<BTreeSet<_>>().contains(id));
        }
    }
}

// ---- 場面 ----

/// 条件と担当のある、`requester` の候補。
pub fn candidate(requester: ActorId) -> GoalAdd {
    GoalAdd {
        title: "題".into(),
        fields: GoalFields {
            criteria: Some(vec![criterion("条件")]),
            ..GoalFields::default()
        },
        requester: Some(requester),
        assignee: Some(requester),
        ..GoalAdd::default()
    }
}

pub fn criterion(text: &str) -> CriterionInput {
    CriterionInput {
        text: text.into(),
        ..CriterionInput::default()
    }
}

/// 何も変えない編集。
pub fn edit_goal(goal: GoalId) -> GoalEdit {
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

pub fn with_criteria(goal: GoalId, criteria: Vec<CriterionInput>) -> Op {
    Op::GoalEdit(GoalEdit {
        fields: GoalFields {
            criteria: Some(criteria),
            ..GoalFields::default()
        },
        ..edit_goal(goal)
    })
}

pub fn start_goal(goal: GoalId) -> Op {
    Op::GoalStart(GoalStep { goal, expect: None })
}

pub fn require(world: &World, goal: GoalId, child: GoalId, remove: bool) -> Op {
    Op::GoalRequire(GoalRequire {
        goal,
        expect: None,
        criterion: rows(world, goal)[0].0,
        child,
        remove,
    })
}

pub fn add(world: &mut World, request: &Request, add: GoalAdd) -> GoalId {
    GoalId(world.run(request, &Op::GoalAdd(add)).items[0].obj.id)
}

/// 取り組み中のGoal。
pub fn active(world: &mut World, owner: ActorId) -> GoalId {
    let id = add(world, &by(owner), candidate(owner));
    world.run(&by(owner), &start_goal(id));
    id
}

/// 今の条件の、IDと改訂番号。
pub fn rows(world: &World, id: GoalId) -> Vec<(CriterionId, u32)> {
    world.goal_now(&goal(world, id)).criteria
}

fn version(world: &World, id: GoalId) -> Option<u64> {
    goal(world, id).now.version.now.map(Ver::number)
}

fn children(world: &World, id: GoalId) -> Vec<Vec<GoalId>> {
    let all = rows(world, id).into_iter();
    all.map(|own| world.criteria[&own].1.clone()).collect()
}

fn set_state(world: &mut World, id: GoalId, state: GoalState) {
    let Some(Object::Goal(own)) = world.objects.get_mut(&id.into()) else {
        panic!()
    };
    own.now.state = state;
}

fn close(world: &mut World, obj: Obj) {
    let own = world.objects.get_mut(&obj).unwrap();
    own.audience_mut().unwrap().ai = deny("codex");
}

/// `contracts/wmh-io/examples` の `goal-add`、`goal-start`、`goal-edit`、`goal-require` の返す形。
#[test]
fn answers_look_like_the_examples() {
    let (mut world, [user, _, lead, ..]) = team_of_five();
    let row = |outcome: &Outcome| {
        let [own] = &outcome.items[..] else { panic!() };
        let version = own.version.map(Ver::number);
        (own.state.name(), version, own.rev.0, own.made)
    };
    let bare = GoalAdd {
        title: "題".into(),
        requester: Some(user),
        projects: vec![world.projects.first().copied()]
            .into_iter()
            .flatten()
            .collect(),
        ..GoalAdd::default()
    };
    let outcome = world.run(&by(lead), &Op::GoalAdd(bare));
    assert_eq!(row(&outcome), ("candidate", None, 1, true));
    let id = GoalId(outcome.items[0].obj.id);
    let own = goal(&world, id);
    assert_eq!((own.now.held.requester, own.made.by), (Some(user), lead));

    // 足りないものがそろうまで、始められない
    let reject = refused(world.decide(&by(user), &start_goal(id)));
    assert_eq!((reject.code(), reject.rule()), (Code::Blocked, Some(18)));
    assert_eq!(
        (reject.missing(), reject.next()),
        (
            vec![Input::Assignee, Input::Criteria],
            &[Next::GoalEdit][..]
        )
    );
    let edit = GoalEdit {
        assignee: Some(Some(lead)),
        fields: GoalFields {
            criteria: Some(vec![criterion("一つ"), criterion("二つ")]),
            ..GoalFields::default()
        },
        ..edit_goal(id)
    };
    let outcome = world.run(&by(user), &Op::GoalEdit(edit));
    assert_eq!(row(&outcome), ("candidate", None, 2, false));
    let outcome = world.run(&by(user), &start_goal(id));
    assert_eq!(row(&outcome), ("active", Some(1), 3, false));

    let old = rows(&world, id);
    let same = CriterionInput {
        id: Some(old[0].0),
        ..criterion("一つ")
    };
    let other = CriterionInput {
        id: Some(old[1].0),
        ..criterion("三つ")
    };
    let outcome = world.run(&by(user), &with_criteria(id, vec![same, other]));
    assert_eq!(row(&outcome), ("active", Some(2), 4, false));
    assert_eq!(rows(&world, id), [old[0], (old[1].0, 2)]);
    let child = active(&mut world, user);
    let op = require(&world, id, child, false);
    let outcome = world.run(&by(user), &op);
    assert_eq!(row(&outcome), ("active", Some(3), 5, false));
}

/// WMH-18：始められるのは候補だけ。終わったGoalの、定義、担当、必要な子は変えられない。
#[test]
fn wmh_18_what_each_state_allows() {
    use GoalState::*;
    for state in GoalState::ALL.iter().copied() {
        let (mut world, [user, other, ..]) = team_of_five();
        let id = match state {
            Candidate => add(&mut world, &by(user), candidate(user)),
            _ => active(&mut world, user),
        };
        let child = active(&mut world, user);
        set_state(&mut world, id, state);
        let assign = GoalEdit {
            assignee: Some(Some(other)),
            ..edit_goal(id)
        };
        let retitle = GoalEdit {
            title: Some("別".into()),
            ..edit_goal(id)
        };
        let open = matches!(state, Candidate | Active);
        for (op, allowed) in [
            (start_goal(id), state == Candidate),
            (with_criteria(id, vec![criterion("別")]), open),
            (require(&world, id, child, false), open),
            (Op::GoalEdit(assign), open),
            (Op::GoalEdit(retitle), true),
        ] {
            match world.decide(&by(user), &op) {
                Ok(_) => assert!(allowed, "{state:?} {op:?}"),
                got => {
                    assert!(!allowed, "{state:?} {op:?} {got:?}");
                    assert_eq!(why(got), (Reason::WrongState, vec![id.into()]));
                }
            }
        }
    }
}

/// 4章：取り組み中に、依頼者、担当、達成条件をなくす直しは断る。候補なら外せる。
#[test]
fn an_active_goal_stays_complete() {
    let (mut world, [user, ..]) = team_of_five();
    let drop = |id| {
        Op::GoalEdit(GoalEdit {
            assignee: Some(None),
            ..edit_goal(id)
        })
    };
    let open = add(&mut world, &by(user), candidate(user));
    let busy = active(&mut world, user);
    for (op, missing) in [
        (drop(busy), Input::Assignee),
        (with_criteria(busy, vec![]), Input::Criteria),
    ] {
        let reject = refused(world.decide(&by(user), &op));
        assert_eq!((reject.rule(), reject.missing()), (Some(18), vec![missing]));
    }
    world.run(&by(user), &drop(open));
    world.run(&by(user), &with_criteria(open, vec![]));
}

/// WMH-13、4章：条件は、版をまたいで同じIDを持つ。文面か必要な子が変わったものだけ、改訂番号が増える。
#[test]
fn wmh_13_a_criterion_keeps_its_id() {
    let (mut world, [user, ..]) = team_of_five();
    let id = active(&mut world, user);
    let child = active(&mut world, user);
    let two = vec![criterion("条件"), criterion("もう一つ")];
    // IDを省いても、同じ文面なら同じ条件
    let first = rows(&world, id)[0];
    world.run(&by(user), &with_criteria(id, two.clone()));
    let [kept, added] = rows(&world, id)[..] else {
        panic!()
    };
    assert_eq!((kept, added.1, version(&world, id)), (first, 1, Some(2)));
    assert_ne!(added.0, first.0);

    // 同じ内容なら、版も更新番号も変わらない
    let outcome = world.run(&by(user), &with_criteria(id, two.clone()));
    assert_eq!((outcome.changes, version(&world, id)), (vec![], Some(2)));

    // 必要な子が変わっても、文面が変わっても、1ずつ増える。前の版はそのまま残る
    let old = world.goal_versions.clone();
    let op = require(&world, id, child, false);
    world.run(&by(user), &op);
    assert_eq!(rows(&world, id), [(first.0, 2), added]);
    let named = |text: &str| CriterionInput {
        id: Some(first.0),
        ..criterion(text)
    };
    // 子を省けば変えない。並びを変えただけでも、次の版になる
    let turned = vec![criterion("もう一つ"), named("条件")];
    world.run(&by(user), &with_criteria(id, turned));
    assert_eq!(rows(&world, id), [added, (first.0, 2)]);
    world.run(&by(user), &with_criteria(id, vec![named("直した")]));
    assert_eq!(rows(&world, id), [(first.0, 3)]);
    assert_eq!(children(&world, id), [vec![child]]);
    assert_eq!(version(&world, id), Some(5));
    assert!(
        old.iter()
            .all(|(key, def)| &world.goal_versions[key] == def)
    );

    // 今の版にない条件や、同じ条件を二度は挙げられない
    let gone = CriterionInput {
        id: Some(added.0),
        ..criterion("もう一つ")
    };
    for wrong in [vec![gone], vec![named("一"), named("二")]] {
        let got = world.decide(&by(user), &with_criteria(id, wrong));
        assert_eq!(why(got), (Reason::Unfit(Input::Criteria), vec![id.into()]));
    }
    let foreign = GoalAdd {
        fields: GoalFields {
            criteria: Some(vec![named("条件")]),
            ..GoalFields::default()
        },
        ..candidate(user)
    };
    let got = world.decide(&by(user), &Op::GoalAdd(foreign));
    assert_eq!(why(got).0, Reason::Unfit(Input::Criteria));
}

/// WMH-6、13：IDを省いた条件は、文面が同じものが複数あれば、必要な子も同じものに合わせる。並べ替えても、
/// 一部だけ残しても、改訂も評価も変わらない。
#[test]
fn wmh_6_13_criteria_with_the_same_text_keep_their_children() {
    let (mut world, [user, ..]) = team_of_five();
    let [a, b] = [0; 2].map(|_| active(&mut world, user));
    let own = |requires: &[GoalId]| CriterionInput {
        requires: Some(requires.into()),
        ..criterion("同じ文面")
    };
    let id = active(&mut world, user);
    let bare = criterion("同じ文面");
    let start = with_criteria(id, vec![own(&[a]), own(&[b]), own(&[])]);
    world.run(&by(user), &start);
    let [of_a, of_b, of_none] = [0, 1, 2].map(|at| rows(&world, id)[at].0);
    let named = |id| CriterionInput {
        id: Some(id),
        ..criterion("同じ文面")
    };
    for (given, expected) in [
        (
            vec![own(&[]), own(&[b]), own(&[a])],
            vec![(of_none, 1), (of_b, 1), (of_a, 1)],
        ),
        (vec![own(&[b])], vec![(of_b, 1)]),
        (vec![own(&[])], vec![(of_none, 1)]),
        // 必要な子を書かないものは、残りの先頭から取る
        (vec![bare.clone(), own(&[a])], vec![(of_b, 1), (of_a, 1)]),
        // IDを書いたものが、先に取る
        (vec![own(&[a]), named(of_a)], vec![(of_b, 2), (of_a, 1)]),
        // 合うものがなければ、文面だけで合わせ、改訂が変わる
        (vec![own(&[a, b]), own(&[a])], vec![(of_b, 2), (of_a, 1)]),
        (vec![own(&[b, b])], vec![(of_b, 1)]),
    ] {
        let mut world = world.clone();
        world.run(&by(user), &with_criteria(id, given));
        assert_eq!(rows(&world, id), expected);
    }
}

/// 3章の表：候補を直しても、版にはならない。始めたときに第1版になる。
#[test]
fn a_candidate_has_no_version() {
    let (mut world, [user, ..]) = team_of_five();
    let id = add(&mut world, &by(user), candidate(user));
    let child = add(&mut world, &by(user), candidate(user));
    let op = require(&world, id, child, false);
    let outcome = world.run(&by(user), &op);
    let told = outcome.changes.iter().filter_map(|change| match change {
        Change::Event(own) => Some((own.kind, own.field, own.obj)),
        _ => None,
    });
    let expected = (EventKind::Edited, Some(Field::Criterion), id.into());
    assert!(told.eq([expected]));
    assert_eq!((version(&world, id), world.goal_versions.len()), (None, 0));
    world.run(&by(user), &start_goal(id));
    let def = world.goal_versions[&(id, Ver::new(1).unwrap())].clone();
    assert_eq!(def.criteria, rows(&world, id));
    assert_eq!(goal(&world, id).now.draft, None);
}

/// 3章の表、WMH-5：子は、循環せず、中止していなければ結べる。二重には結べず、ないものは外せない。
#[test]
fn wmh_5_children_never_circle() {
    let (mut world, [user, ..]) = team_of_five();
    let [a, b, c] = [0; 3].map(|_| active(&mut world, user));
    for (goal, child) in [(a, b), (b, c)] {
        let op = require(&world, goal, child, false);
        world.run(&by(user), &op);
        let got = world.decide(&by(user), &require(&world, goal, child, false));
        assert_eq!(why(got), (Reason::AlreadyTied, vec![child.into()]));
    }
    for (goal, child) in [(c, a), (b, a), (a, a)] {
        let circle = (Reason::Cycle, vec![Obj::from(child)]);
        let got = world.decide(&by(user), &require(&world, goal, child, false));
        assert_eq!(why(got), circle);
        // 定義を直す道でも、同じに断る
        let own = CriterionInput {
            requires: Some(vec![child]),
            ..criterion("新しい条件")
        };
        let got = world.decide(&by(user), &with_criteria(goal, vec![own]));
        assert_eq!(why(got), circle);
    }
    // 途中の目標を送れなければ、循環することも示さない（WMH-17）
    let mut hidden = world.clone();
    let own = hidden.objects.get_mut(&b.into()).unwrap();
    own.audience_mut().unwrap().ai = deny("codex");
    let mut request = by(user);
    request.given.reader_arg = Some(Reader::Ai(provider("codex")));
    let own = CriterionInput {
        requires: Some(vec![a]),
        ..criterion("新しい条件")
    };
    for op in [require(&hidden, c, a, false), with_criteria(c, vec![own])] {
        let got = hidden.decide(&request, &op);
        assert_eq!(why(got), (Reason::HiddenBlocks, vec![c.into()]));
    }
    let got = hidden.decide(&request, &require(&hidden, a, a, false));
    assert_eq!(why(got), (Reason::Cycle, vec![a.into()]));
    let got = world.decide(&by(user), &require(&world, a, c, true));
    assert_eq!(why(got), (Reason::NotTied, vec![c.into()]));
    // 外せば、逆向きに結べる
    let op = require(&world, a, b, true);
    world.run(&by(user), &op);
    assert_eq!(children(&world, a), [vec![]]);
    let op = require(&world, c, a, false);
    world.run(&by(user), &op);

    let d = active(&mut world, user);
    for state in GoalState::ALL.iter().copied() {
        set_state(&mut world, c, state);
        let got = world.decide(&by(user), &require(&world, d, c, false));
        match state {
            GoalState::Abandoned => assert_eq!(why(got), (Reason::WrongState, vec![c.into()])),
            _ => assert!(got.is_ok(), "{got:?}"),
        }
    }
    let unknown = GoalRequire {
        goal: a,
        expect: None,
        criterion: CriterionId(Ulid::from_bits(5)),
        child: d,
        remove: false,
    };
    let got = world.decide(&by(user), &Op::GoalRequire(unknown));
    assert_eq!(why(got), (Reason::Unfit(Input::Criterion), vec![a.into()]));
}

/// 5章、WMH-8：定義と子は `manage`、担当は `plan`。候補の間は、起票者も直せる。子の側の権利は要らない。
#[test]
fn wmh_8_who_changes_a_goal() {
    let (mut world, [user, other, lead, worker, automation]) = team_of_five();
    let id = add(&mut world, &by(lead), candidate(user));
    let child = active(&mut world, other);
    let assign = Op::GoalEdit(GoalEdit {
        assignee: Some(Some(worker)),
        ..edit_goal(id)
    });
    let ops = |world: &World| {
        [
            with_criteria(id, vec![criterion("別")]),
            require(world, id, child, false),
            assign.clone(),
        ]
    };
    // 担当だけを替えるには `plan`、ほかは `manage` が要る
    let lacks = |op: &Op| {
        let rights: &[Right] = match *op == assign {
            true => &[Right::Plan],
            false => &[Right::Manage],
        };
        no_right(Kind::Goal, rights)
    };
    for op in ops(&world) {
        assert!(world.decide(&by(lead), &op).is_ok());
        let got = why(world.decide(&by(worker), &op));
        assert_eq!(got, (lacks(&op), vec![id.into()]));
        assert!(world.decide(&by(automation), &op).is_err());
    }
    // 始めるのは、起票者でも `manage` が要る
    assert_eq!(
        why(world.decide(&by(lead), &start_goal(id))),
        (no_right(Kind::Goal, &[Right::Manage]), vec![id.into()])
    );
    world.run(&by(user), &start_goal(id));
    for (right, allowed) in [
        (Right::Manage, [true, true, false]),
        (Right::Plan, [false, false, true]),
    ] {
        let mut world = world.clone();
        for op in ops(&world) {
            assert_eq!(why(world.decide(&by(lead), &op)).0, lacks(&op));
        }
        let give = GrantGive {
            on: Node::Goal(id),
            expect: None,
            power: Power::Right(right),
            to: lead,
            may_delegate: false,
            on_behalf_of: None,
        };
        world.run(&by(user), &Op::GrantGive(give));
        let got = ops(&world).map(|op| world.decide(&by(lead), &op).is_ok());
        assert_eq!(got, allowed, "{right:?}");
    }
}

/// WMH-8：依頼者を初めて決められるのは、候補の、今の決定権者だけ。
#[test]
fn wmh_8_the_owner_names_the_requester_once() {
    let (mut world, [user, other, lead, worker, automation]) = team_of_five();
    let bare = GoalAdd {
        requester: None,
        ..candidate(user)
    };
    let id = add(&mut world, &by(lead), bare);
    assert_eq!(goal(&world, id).now.held.requester, None);
    let reject = refused(world.decide(&by(lead), &start_goal(id)));
    assert_eq!(reject.missing(), [Input::Requester]);
    let name = |requester| {
        Op::GoalEdit(GoalEdit {
            requester: Some(requester),
            ..edit_goal(id)
        })
    };
    assert_eq!(
        why(world.decide(&by(worker), &name(user))).0,
        no_right(Kind::Goal, &[Right::Manage])
    );
    let got = world.decide(&by(lead), &name(automation));
    assert_eq!(why(got).0, Reason::Unfit(Input::Requester));
    world.run(&by(lead), &name(user));
    let held = goal(&world, id).now.held;
    assert_eq!((held.requester, held.owner), (Some(user), user));
    assert_eq!(
        why(world.decide(&by(user), &name(other))).0,
        Reason::RequesterFixed
    );
}

/// WMH-17：読めない子は、結ぶことも外すこともできない。外さなければ、条件の文面は直せる。
#[test]
fn wmh_17_children_are_read_first() {
    let (mut world, [user, ..]) = team_of_five();
    let id = active(&mut world, user);
    let [tied, free] = [0; 2].map(|_| active(&mut world, user));
    let op = require(&world, id, tied, false);
    world.run(&by(user), &op);
    close(&mut world, tied.into());
    close(&mut world, free.into());
    let own = rows(&world, id)[0].0;
    let named = |requires| CriterionInput {
        id: Some(own),
        requires,
        ..criterion("直した")
    };
    for (op, hidden) in [
        (require(&world, id, free, false), free),
        (require(&world, id, tied, true), tied),
        (with_criteria(id, vec![named(Some(vec![tied]))]), tied),
        (with_criteria(id, vec![named(Some(vec![]))]), tied),
        (with_criteria(id, vec![criterion("別")]), tied),
    ] {
        let got = world.decide(&by(user), &op);
        assert_eq!(why(got), (Reason::Withheld, vec![hidden.into()]), "{op:?}");
    }
    world.run(&by(user), &with_criteria(id, vec![named(None)]));
    assert_eq!(children(&world, id), [vec![tied]]);
}

/// WMH-26、33：値は、指定、Project、元、会話の値の、最も厳しいもの。子の値は引き継がない。
#[test]
fn wmh_26_33_a_goal_is_as_closed_as_its_projects() {
    let mut world = World::with_nodes();
    let [person, lead] = [0, 2].map(|at| world.actors[at]);
    let project = world.projects[0];
    let secret = add(&mut world, &by(person), candidate(person));
    close(&mut world, project.into());
    close(&mut world, secret.into());
    let mut human = by(person);
    human.given.reader_arg = Some(Reader::Human);
    let tied = GoalAdd {
        projects: vec![project],
        ..candidate(person)
    };
    let of_child = GoalAdd {
        fields: GoalFields {
            criteria: Some(vec![CriterionInput {
                requires: Some(vec![secret]),
                ..criterion("条件")
            }]),
            ..GoalFields::default()
        },
        ..candidate(person)
    };
    let [tied, free] = [tied, of_child].map(|own| add(&mut world, &human, own));
    let ai = |world: &World, id| goal(world, id).now.held.audience.ai;
    assert_eq!(
        [tied, free].map(|id| ai(&world, id)),
        [deny("codex"), Ai::open()]
    );
    let tie = GoalEdit {
        projects: Some(vec![project]),
        ..edit_goal(free)
    };
    world.run(&human, &Op::GoalEdit(tie));
    assert_eq!(ai(&world, free), deny("codex"));

    // エージェントが定義を書けば、会話の値に合わせる
    let own = add(&mut world, &by(lead), candidate(lead));
    let mut told = by(lead);
    told.conversation = Conversation::Value(deny("claude"));
    let op = with_criteria(own, vec![criterion("別")]);
    let outcome = world.run(&told, &op);
    assert_eq!(ai(&world, own), deny("claude"));
    assert_eq!(outcome.warnings[0].code, WarningCode::StricterApplied);
}

/// WMH-22：子を結ぶと、上の決定権者は、下の決定権者を任せた相手になる。担当に決めたときも同じ。
#[test]
fn wmh_22_owners_below_become_entrusted() {
    let mut world = World::with_nodes();
    let [person, lead, worker] = [0, 2, 4].map(|at| world.actors[at]);
    let low = add(&mut world, &by(worker), candidate(worker));
    let middle = add(&mut world, &by(person), candidate(person));
    let op = require(&world, middle, low, false);
    world.run(&by(person), &op);
    let top = add(&mut world, &by(lead), candidate(lead));
    let pair = (lead, worker);
    assert!(!world.entrusted.contains(&pair));
    let mut tied = world.clone();
    let op = require(&tied, top, middle, false);
    tied.run(&by(lead), &op);
    assert!(tied.entrusted.contains(&pair));
    // 作るときに結んでも同じ
    let mut made = world.clone();
    let mut own = candidate(lead);
    own.fields.criteria.as_mut().unwrap()[0].requires = Some(vec![middle]);
    add(&mut made, &by(lead), own);
    assert!(made.entrusted.contains(&pair));
    let assign = GoalEdit {
        assignee: Some(Some(worker)),
        ..edit_goal(top)
    };
    world.run(&by(lead), &Op::GoalEdit(assign));
    assert!(world.entrusted.contains(&pair));
}

/// WMH-25：代理の記録は、Goalの今の版を指す。
#[test]
fn wmh_25_proxies_name_the_goal() {
    let (mut world, [user, _, lead, ..]) = team_of_five();
    let request = proxy(lead, user);
    let id = add(&mut world, &request, candidate(user));
    let edit = with_criteria(id, vec![criterion("別")]);
    for (op, decision, version) in [
        (edit, Decision::Edit, None),
        (start_goal(id), Decision::Ready, Ver::new(1)),
    ] {
        let outcome = world.run(&request, &op);
        let noted = outcome.changes.iter().filter_map(|change| match change {
            Change::Add(Fixed::Proxy(own)) => Some((own.obj, own.decision, own.version)),
            _ => None,
        });
        assert!(
            noted.eq([(id.into(), decision, version)]),
            "{}",
            format!("{op:?}")
        );
    }
}

/// WMH-22：依頼者が決まって決定権者が替わったときも、上と下の決定権者の間を残す。
#[test]
fn wmh_22_a_new_owner_entrusts_those_below() {
    let mut world = World::with_nodes();
    let [person, lead, worker] = [0, 2, 4].map(|at| world.actors[at]);
    let low = add(&mut world, &by(worker), candidate(worker));
    let mut own = candidate(person);
    own.requester = None;
    own.fields.criteria.as_mut().unwrap()[0].requires = Some(vec![low]);
    // 起票者が引き取られるまでの決定権者。名指した相手が、次の決定権者になる
    world.run(&by(person), &add_actor(ActorKind::Agent, false));
    let maker = *world.actors.last().unwrap();
    let top = add(&mut world, &by(maker), own);
    assert!(!world.entrusted.contains(&(lead, worker)));
    let name = GoalEdit {
        requester: Some(lead),
        ..edit_goal(top)
    };
    world.run(&by(maker), &Op::GoalEdit(name));
    assert!(world.entrusted.contains(&(lead, worker)));
}

/// WMH-23：自動処理は、`manage` を任されていても、目標を判断できない。
#[test]
fn wmh_23_automation_does_not_start_a_goal() {
    let (mut world, [user, .., automation]) = team_of_five();
    let id = add(&mut world, &by(user), candidate(user));
    let give = GrantGive {
        on: Node::Goal(id),
        expect: None,
        power: Power::Right(Right::Manage),
        to: automation,
        may_delegate: false,
        on_behalf_of: None,
    };
    world.run(&by(user), &Op::GrantGive(give));
    let ops = [
        start_goal(id),
        with_criteria(id, vec![criterion("別")]),
        Op::GoalAdd(candidate(user)),
    ];
    for op in ops {
        let got = world.decide(&by(automation), &op);
        assert_eq!(why(got).0, Reason::AutomationCannotDecide);
    }
}

/// WMH-17：読めないProjectは、結ぶことも外すこともできない。担当には、活動中の相手だけを決められる。
#[test]
fn wmh_17_what_a_goal_names_is_read_and_active() {
    let mut world = World::with_nodes();
    let [person, worker] = [0, 4].map(|at| world.actors[at]);
    let [first, second] = [0, 1].map(|at| world.projects[at]);
    let tied = GoalAdd {
        projects: vec![first],
        ..candidate(person)
    };
    let id = add(&mut world, &by(person), tied);
    for project in [first, second] {
        close(&mut world, project.into());
    }
    let tie = |projects| {
        Op::GoalEdit(GoalEdit {
            projects: Some(projects),
            ..edit_goal(id)
        })
    };
    for (projects, hidden) in [
        (vec![], first),
        (vec![first], first),
        (vec![first, second], first),
    ] {
        let got = world.decide(&by(person), &tie(projects));
        assert_eq!(why(got), (Reason::Withheld, vec![hidden.into()]));
    }
    let retire = ActorEdit {
        state: Some(Life::Retired),
        ..edit_actor(worker)
    };
    world.run(&by(person), &Op::ActorEdit(retire));
    let assign = GoalEdit {
        assignee: Some(Some(worker)),
        ..edit_goal(id)
    };
    let got = world.decide(&by(person), &Op::GoalEdit(assign));
    assert_eq!(why(got), (Reason::RetiredActor, vec![worker.into()]));
    let made = GoalAdd {
        assignee: Some(worker),
        ..candidate(person)
    };
    let got = world.decide(&by(person), &Op::GoalAdd(made));
    assert_eq!(why(got), (Reason::RetiredActor, vec![worker.into()]));
}
