//! Taskの起票、依頼、引き受け、定義と担当の試験。
//!
//! 通るはずか、通った後にどうなるはずかを、行と入力から求める。規則の関数は使わない。

use std::{array, collections::BTreeSet, format, string::ToString, vec};

use super::{
    examples::*,
    flow::{is_admin, sends},
    visibility::{Bits, bits, check_values, from_origin, open},
    *,
};

// ---- 別の判定 ----

pub fn task(world: &World, id: TaskId) -> Task {
    match &world.objects[&id.into()] {
        Object::Task(own) => own.clone(),
        other => panic!("{other:?}"),
    }
}

pub fn body(world: &World, id: TextId) -> String {
    world.texts[&id].body.clone()
}

/// 定義の内容。文章と参照を、文字で並べる。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Content {
    texts: [Option<String>; 4],
    conditions: Vec<String>,
    inputs: Vec<Ref>,
}

fn content(world: &World, def: &TaskDef) -> Content {
    let text = |id: Option<TextId>| id.map(|id| body(world, id));
    let input = |id: &RefId| written(world, &world.refs[id].2);
    Content {
        texts: [def.purpose, def.scope, def.out_of_scope, def.integrate_into].map(text),
        conditions: def
            .conditions
            .iter()
            .map(|own| body(world, own.1))
            .collect(),
        inputs: def.inputs.iter().map(input).collect(),
    }
}

pub fn definition(world: &World, own: &Task) -> TaskDef {
    let fixed = || world.task_versions[&(own.id, own.now.version.now.unwrap())].clone();
    own.now.draft.clone().unwrap_or_else(fixed)
}

pub fn filled(text: &str) -> Option<String> {
    (!text.trim().is_empty()).then(|| text.into())
}

/// `new` に、`old` より多くあるものがあるか。
fn fresh<T: PartialEq>(old: &[T], new: &[T]) -> bool {
    let count = |all: &[T], one| all.iter().filter(|own| *own == one).count();
    new.iter().any(|one| count(new, one) > count(old, one))
}

fn applied(old: &Content, fields: &TaskFields) -> Content {
    let given = [
        &fields.purpose,
        &fields.scope,
        &fields.out_of_scope,
        &fields.integrate_into,
    ];
    let mut new = old.clone();
    for (own, given) in new.texts.iter_mut().zip(given) {
        if let Some(text) = given {
            *own = filled(text);
        }
    }
    if let Some(conditions) = &fields.conditions {
        new.conditions = conditions.clone();
    }
    if let Some(inputs) = &fields.inputs {
        new.inputs = inputs.clone();
    }
    new
}

/// 依頼できる内容か。
fn complete(requester: Option<ActorId>, own: &Content) -> bool {
    requester.is_some() && own.texts[0].is_some() && !own.conditions.is_empty()
}

pub fn reader_of(request: &Request) -> &Reader {
    let given = &request.given;
    let reader = given.reader_arg.as_ref().or(given.reader_env.as_ref());
    reader.unwrap_or(&Reader::AnyAi)
}

/// あって、読む相手に送れるか。Actorは名前の値で見る。
pub fn shown(world: &World, obj: Obj, reader: &Reader) -> bool {
    let value = match world.objects.get(&obj) {
        None => return false,
        Some(Object::Actor(own)) => world.texts[&own.now.name].audience.as_ref(),
        Some(Object::Run(own)) => world.objects[&own.task.into()].audience(),
        Some(own) => own.audience(),
    };
    value.is_none_or(|own| sends(own, reader))
}

/// 引数で、読む相手にプロバイダを挙げて、人を名乗っているか。
pub fn borrows(world: &World, request: &Request) -> bool {
    let given = &request.given;
    let by = given.actor_env.or(given.actor_arg);
    let person = by.is_some_and(|id| world.actor(id).kind == ActorKind::Person);
    person && matches!(given.reader_arg, Some(Reader::Ai(_)))
}

/// 操作する人、判断した人、読む相手が、渡し方の決まりに合うか。合えば、操作した人と判断した人。
pub fn people(world: &World, request: &Request) -> Option<(Actor, Actor)> {
    let given = &request.given;
    let find = |id: ActorId| match world.objects.get(&id.into()) {
        Some(Object::Actor(own)) => Some(own.clone()),
        _ => None,
    };
    let by = find(given.actor_env.or(given.actor_arg)?)?;
    let same = given.actor_env.is_none() || given.actor_arg.is_none_or(|id| id == by.id);
    let narrowed = match (&given.reader_env, &given.reader_arg) {
        (Some(env), Some(own)) => own == env || *own == Reader::AnyAi,
        _ => true,
    };
    let fits = match reader_of(request) {
        Reader::Human => by.kind == ActorKind::Person,
        Reader::Index => by.kind == ActorKind::Automation,
        _ => true,
    };
    // 環境変数の相手が人でなければ、人として変更できない（WMH-40）
    let terminal = [None, Some(Reader::Human)].contains(&given.reader_env);
    let by_env = by.kind == ActorKind::Person && (given.actor_env.is_some() || !terminal);
    let judge = find(request.decided_by.unwrap_or(by.id))?;
    let proxy = by.kind == ActorKind::Agent
        && judge.kind == ActorKind::Person
        && request.source.is_some()
        && shown(world, judge.id.into(), reader_of(request));
    let reads = by.kind != ActorKind::Agent || request.conversation != Conversation::Unreadable;
    let live = by.now.state == Life::Active && judge.now.state == Life::Active;
    let ok = same && narrowed && fits && !by_env && live && reads && (proxy || by.id == judge.id);
    ok.then_some((by, judge))
}

/// 約束の2章の表。種類ごとに、版が要るか、付けられないか、使えないか。文字のまま見る。
pub fn pinned(to: &Ref) -> bool {
    let text = to.to_string();
    let (body, spot) = text.split_once('#').unwrap_or((&text, "-"));
    let (product, rest) = body.split_once(':').unwrap();
    if product == "git" {
        let Some((_, place)) = rest.split_once('@') else {
            return false;
        };
        let (commit, path) = place.split_once(':').unwrap_or((place, "-"));
        let hex = commit.len() > 6 && commit.chars().all(|c| "0123456789abcdef".contains(c));
        return hex && !path.is_empty() && !spot.is_empty();
    }
    if !["wmh", "kbp", "acz"].contains(&product) {
        return true;
    }
    if matches!(to, Ref::Unknown(_)) {
        return false;
    }
    let versioned = [
        "goal",
        "question",
        "task",
        "artifact",
        "doc",
        "source",
        "knowledge",
        "proposal",
    ];
    match rest.split_once('/').unwrap().0 {
        kind if versioned.contains(&kind) => rest.contains('@'),
        "report" | "entry" | "message" => !rest.contains('@'),
        "thread" => !rest.contains('@') && spot.starts_with("turn="),
        _ => false,
    }
}

/// 今の資料の文章に、読む相手に送れないものがあるか。
fn hides_input(world: &World, own: &Task, reader: &Reader) -> bool {
    definition(world, own).inputs.iter().any(|id| {
        words_in(&world.refs[id].2).into_iter().any(|id| {
            let value = world.texts[&id].audience.as_ref();
            value.is_some_and(|own| !sends(own, reader))
        })
    })
}

/// 参照の中の文章のIDを、書いた文章に戻す。形ごとに、直接組み立てる。
pub fn written(world: &World, to: &Ref<TextId>) -> Ref {
    let spot = |spot: &Option<Spot<TextId>>| match spot {
        Some(Spot::Text(id)) => Some(Spot::Text(body(world, *id))),
        Some(Spot::Range(unit, from, to)) => Some(Spot::Range(*unit, *from, *to)),
        None => None,
    };
    match to {
        Ref::Wmh(obj, version, at) => Ref::Wmh(*obj, *version, spot(at)),
        Ref::Foreign(kind, id, version, at) => Ref::Foreign(*kind, *id, *version, spot(at)),
        Ref::Git {
            repo,
            commit,
            path,
            spot: at,
        } => Ref::Git {
            repo: repo.clone(),
            commit: commit.clone(),
            path: path.map(|id| body(world, id)),
            spot: spot(at),
        },
        Ref::Unknown(all) => Ref::Unknown(body(world, *all)),
    }
}

/// 参照の中の文章。形ごとに、直接取り出す。
pub fn words_in(to: &Ref<TextId>) -> Vec<TextId> {
    let (path, spot) = match to {
        Ref::Wmh(.., spot) | Ref::Foreign(.., spot) => (None, spot),
        Ref::Git { path, spot, .. } => (*path, spot),
        Ref::Unknown(all) => return vec![*all],
    };
    let spot = match spot {
        Some(Spot::Text(own)) => Some(*own),
        _ => None,
    };
    path.into_iter().chain(spot).collect()
}

pub fn holds(world: &World, who: ActorId, right: Right, on: Node) -> bool {
    rights::holds(world, &world.handed, who, (on, right, None), false)
}

pub fn is_over(world: &World, obj: Obj) -> bool {
    match &world.objects[&obj] {
        Object::Goal(own) => [GoalState::Achieved, GoalState::Abandoned].contains(&own.now.state),
        Object::Task(own) => [TaskState::Done, TaskState::Cancelled].contains(&own.now.state),
        other => panic!("{other:?}"),
    }
}

fn requester_of(add: &TaskAdd, by: &Actor) -> Option<ActorId> {
    let own = (by.kind == ActorKind::Person).then_some(by.id);
    add.requester.or(own)
}

/// 待つ側と、待つ相手の組。親は子を、待つ側は先のTaskを待つ。
fn waiting(world: &World) -> Vec<(TaskId, TaskId)> {
    let tasks = world.objects.values().filter_map(|own| match own {
        Object::Task(own) => Some((own.now.parent?, own.id)),
        _ => None,
    });
    let on = world.dependencies.iter().map(|own| (own.0, own.1));
    tasks.chain(on).collect()
}

/// WMH-4、5、20：待つ組に循環がなく、終わった親の下に、合わない子がない。
pub fn check_tree(world: &World) {
    // 待つ相手のないものから順に外すと、すべてなくなる
    let mut left = waiting(world);
    loop {
        let waiters: BTreeSet<_> = left.iter().map(|own| own.0).collect();
        let count = left.len();
        left.retain(|own| waiters.contains(&own.1));
        if left.len() == count {
            break;
        }
    }
    assert_eq!(left, [], "循環");
    for own in world.objects.values() {
        let Object::Task(own) = own else { continue };
        let Some(parent) = own.now.parent else {
            continue;
        };
        match task(world, parent).now.state {
            TaskState::Done => assert_eq!(own.now.state, TaskState::Done),
            TaskState::Cancelled => assert!(is_over(world, own.id.into())),
            _ => {}
        }
    }
}

/// `waiter` が `on` を待つと循環するか。`on` が、もう `waiter` を待っているか。
fn circles(world: &World, waiter: TaskId, on: TaskId) -> bool {
    let pairs = waiting(world);
    let mut all = BTreeSet::from([on]);
    for _ in 0..pairs.len() {
        all.extend(
            pairs
                .iter()
                .filter(|own| all.contains(&own.0))
                .map(|own| own.1)
                .collect::<Vec<_>>(),
        );
    }
    all.contains(&waiter)
}

/// 上の対象との結び付きを変える指定か。
fn ties(edit: &TaskEdit, own: &Task) -> bool {
    edit.goals.is_some() || moves(edit, own)
}

fn goals_of(world: &World, id: TaskId) -> BTreeSet<GoalId> {
    let own = world.task_goals.iter().filter(|own| own.0 == id);
    own.map(|own| own.1).collect()
}

pub fn projects_of(world: &World, obj: Obj) -> BTreeSet<ProjectId> {
    let own = world.project_links.iter().filter(|own| own.1 == obj);
    own.map(|own| own.0).collect()
}

/// GoalとProjectの指定が、5章に合うか。
fn can_retie(world: &World, id: TaskId, edit: &TaskEdit, judge: ActorId, reader: &Reader) -> bool {
    let shows = |obj: Obj| shown(world, obj, reader);
    let (goals, projects) = (goals_of(world, id), projects_of(world, id.into()));
    let plans = |on: Node| holds(world, judge, Right::Plan, on);
    edit.goals.as_ref().is_none_or(|given| {
        let given: BTreeSet<_> = given.iter().copied().collect();
        plans(Node::Task(id))
            && given.union(&goals).all(|own| shows((*own).into()))
            && given
                .symmetric_difference(&goals)
                .all(|own| plans(Node::Goal(*own)) && !is_over(world, (*own).into()))
    }) && edit.projects.as_ref().is_none_or(|given| {
        given
            .iter()
            .chain(&projects)
            .all(|own| shows((*own).into()))
    })
}

/// 親に結ぶか、今の親から外す指定か。
fn moves(edit: &TaskEdit, own: &Task) -> bool {
    edit.parent.is_some() && (edit.parent.flatten().is_some() || own.now.parent.is_some())
}

fn writes(edit: &TaskEdit) -> bool {
    edit.title.is_some()
        || edit.summary.is_some()
        || edit.requester.is_some()
        || !edit.derived_from.is_empty()
        || edit.projects.is_some()
        || edit.fields != TaskFields::default()
}

/// 通るはずか。3章から5章の条件を、一つずつ見る。
pub fn allowed(world: &World, request: &Request, op: &Op) -> bool {
    let Some((by, judge)) = people(world, request) else {
        return false;
    };
    let reader = reader_of(request);
    let shows = |obj: Obj| shown(world, obj, reader);
    let kind = |id: ActorId| world.actor(id).kind;
    let active = |id: ActorId| world.actor(id).now.state == Life::Active;
    let people_shown =
        |ids: [Option<ActorId>; 2]| ids.iter().flatten().all(|id| shows((*id).into()));
    let form = |title: Option<&String>, fields: &TaskFields| {
        let mut conditions = fields.conditions.iter().flatten();
        let mut inputs = fields.inputs.iter().flatten();
        title.is_none_or(|text| filled(text).is_some())
            && conditions.all(|text| filled(text).is_some())
            && inputs.all(pinned)
    };
    let refers = |fields: &TaskFields, origins: &[Origin]| {
        let mut inputs = fields.inputs.iter().flatten();
        inputs.all(|to| match to {
            Ref::Wmh(obj, version, _) => {
                shows(*obj) && version.is_none_or(|at| world.versions.contains(&(*obj, at)))
            }
            _ => true,
        }) && origins.iter().all(|own| match own.to {
            Ref::Wmh(obj, ..) => shows(obj),
            _ => own.audience.is_some(),
        })
    };
    let step = |id: TaskId, expect: Option<Rev>| {
        let known = shows(id.into()) && world.objects.contains_key(&id.into());
        known
            .then(|| task(world, id))
            .filter(|own| expect.is_none_or(|rev| rev == own.now.held.rev))
    };
    match op {
        Op::TaskAdd(add) => {
            let uppers = add.goals.iter().map(|id| Node::Goal(*id));
            let mut uppers = uppers.chain(add.parent.map(Node::Task));
            let requester = requester_of(add, &by);
            let new = applied(&Content::default(), &add.fields);
            judge.kind != ActorKind::Automation
                && form(Some(&add.title), &add.fields)
                && refers(&add.fields, &add.derived_from)
                && people_shown([add.requester, add.assignee])
                && add.projects.iter().all(|id| shows((*id).into()))
                && uppers.all(|on| {
                    shows(on.into())
                        && holds(world, judge.id, Right::Plan, on)
                        && !is_over(world, on.into())
                })
                && add
                    .requester
                    .is_none_or(|id| active(id) && kind(id) != ActorKind::Automation)
                && add.assignee.is_none_or(active)
                && (!(add.ready || add.start)
                    || (complete(requester, &new) && requester == Some(judge.id)))
                && (!add.start || add.assignee.is_none_or(|id| id == by.id))
        }
        Op::TaskReady(own) => step(own.task, own.expect).is_some_and(|own| {
            own.now.state == TaskState::Draft
                && holds(world, judge.id, Right::Manage, Node::Task(own.id))
                && judge.kind != ActorKind::Automation
                && complete(
                    own.now.held.requester,
                    &content(world, &definition(world, &own)),
                )
        }),
        Op::TaskTake(own) => step(own.task, own.expect).is_some_and(|own| {
            let free = own.now.assignee.is_none() && by.kind != ActorKind::Automation;
            own.now.state == TaskState::Ready
                && by.id == judge.id
                && (free || own.now.assignee == Some(by.id))
        }),
        Op::TaskEdit(edit) => step(edit.task, edit.expect).is_some_and(|own| {
            let (now, on) = (&own.now, Node::Task(own.id));
            let draft = now.state == TaskState::Draft;
            let makes = draft && own.made.by == judge.id;
            let old = content(world, &definition(world, &own));
            let new = applied(&old, &edit.fields);
            let turns = edit.assignee.is_some_and(|to| to != now.assignee);
            let drops = turns && edit.assignee == Some(None);
            let running = world.running(own.id).unwrap().is_some();
            let leaves = edit.assignee == Some(None) && now.assignee == Some(judge.id);
            let requests = edit
                .requester
                .is_some_and(|id| now.held.requester != Some(id));
            let manages = makes || holds(world, judge.id, Right::Manage, on);
            let plans = makes || leaves || holds(world, judge.id, Right::Plan, on);
            judge.kind != ActorKind::Automation
                && form(edit.title.as_ref(), &edit.fields)
                && refers(&edit.fields, &edit.derived_from)
                && people_shown([edit.requester, edit.assignee.flatten()])
                && (manages || (!writes(edit) && (edit.assignee.is_some() || ties(edit, &own))))
                && can_move(world, &own, edit, judge.id, reader)
                && can_retie(world, own.id, edit, judge.id, reader)
                && (plans || edit.assignee.is_none())
                && (!is_over(world, own.id.into())
                    || (!turns && edit.fields == TaskFields::default()))
                && !(drops && (now.state == TaskState::InReview || running))
                && (!requests || (now.held.requester.is_none() && draft))
                && (!requests || now.held.owner == judge.id)
                && (edit.fields.inputs.is_none() || !hides_input(world, &own, reader))
                && (!requests
                    || edit
                        .requester
                        .is_some_and(|id| active(id) && kind(id) != ActorKind::Automation))
                && (!turns || edit.assignee.flatten().is_none_or(active))
                && (draft || new == old || complete(now.held.requester, &new))
        }),
        Op::TaskCancel(TaskCancel { task, expect, .. })
        | Op::TaskReopen(TaskReopen { task, expect, .. }) => {
            step(*task, *expect).is_some_and(|own| cancel::allowed(world, op, &own, &judge, reader))
        }
        Op::TaskDepend(own) => step(own.task, own.expect).is_some_and(|task| {
            let known = world
                .dependencies
                .iter()
                .find(|dep| (dep.0, dep.1) == (own.task, own.on));
            let integrated = own.kind == DependKind::Integrated;
            shows(own.on.into())
                && judge.kind != ActorKind::Automation
                && holds(world, judge.id, Right::Plan, Node::Task(own.task))
                && !is_over(world, task.id.into())
                && match own.remove {
                    true => known.is_some_and(|own| own.2.is_some() == integrated),
                    false => {
                        let on = self::task(world, own.on);
                        let planned = definition(world, &on).integrate_into.is_some();
                        known.is_none()
                            && on.now.state != TaskState::Cancelled
                            && (!integrated || planned)
                            && !circles(world, own.task, own.on)
                    }
                }
        }),
        Op::TaskWait(own) => step(own.task, own.expect).is_some_and(|task| {
            let stands = task.now.assignee == Some(judge.id)
                || holds(world, judge.id, Right::Plan, Node::Task(task.id));
            stands
                && judge.kind != ActorKind::Automation
                && !is_over(world, task.id.into())
                && match &own.step {
                    WaitStep::Add { kind, on, .. } => {
                        (*kind == WaitKind::Question) == on.is_some()
                            && on.is_none_or(|on| shows(on.into()))
                    }
                    WaitStep::Clear(id) => world
                        .waits
                        .get(id)
                        .is_some_and(|(own, live)| *live && own.task == task.id),
                }
        }),
        other => panic!("{other:?}"),
    }
}

/// 親の指定が、3章の「親と子」と5章に合うか。
fn can_move(world: &World, own: &Task, edit: &TaskEdit, judge: ActorId, reader: &Reader) -> bool {
    let Some(to) = edit.parent else { return true };
    let left = own.now.parent.filter(|left| to != Some(*left));
    let plans = |id: TaskId| holds(world, judge, Right::Plan, Node::Task(id));
    let state = |id: TaskId| task(world, id).now.state;
    (to.is_some() || edit.reason.as_deref().and_then(filled).is_some())
        && to.is_none_or(|to| {
            shown(world, to.into(), reader)
                && plans(to)
                && holds(world, judge, Right::Manage, Node::Task(own.id))
        })
        && left.is_none_or(|left| {
            shown(world, left.into(), reader) && plans(left) && state(left) != TaskState::Done
        })
        && (to == own.now.parent
            || to.is_none_or(|to| {
                own.now.state != TaskState::Cancelled
                    && !is_over(world, to.into())
                    && !circles(world, to, own.id)
            }))
}

/// `on` と、その上のすべて。
fn above(world: &World, on: Node) -> BTreeSet<Node> {
    rights::above(world, on).into_iter().collect()
}

/// 任せた組のうち、残すはずのもの。エージェントどうしで、違う相手だけ。
pub fn pairs(
    world: &World,
    from: impl IntoIterator<Item = ActorId>,
    to: impl IntoIterator<Item = ActorId> + Clone,
) -> BTreeSet<(ActorId, ActorId)> {
    let agent = |id: ActorId| world.actor(id).kind == ActorKind::Agent;
    let all = from
        .into_iter()
        .flat_map(|from| to.clone().into_iter().map(move |to| (from, to)));
    all.filter(|(from, to)| from != to && agent(*from) && agent(*to))
        .collect()
}

type Told = (EventKind, Option<Field>, Option<Value>, Option<Value>);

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
    let (by, judge) = people(old, request).unwrap();
    assert_eq!((act.by, act.decided_by), (by.id, judge.id));
    let reader = reader_of(request);
    let id = match op {
        Op::TaskAdd(_) => match world.nodes.last() {
            Some(Node::Task(id)) if !old.objects.contains_key(&Obj::from(*id)) => *id,
            other => panic!("{other:?}"),
        },
        Op::TaskEdit(edit) => edit.task,
        Op::TaskReady(step) | Op::TaskTake(step) => step.task,
        Op::TaskDepend(own) => own.task,
        Op::TaskWait(own) => own.task,
        other => panic!("{other:?}"),
    };
    let (obj, on, new) = (Obj::from(id), Node::Task(id), task(world, id));
    let before = old.objects.get(&obj).map(|_| task(old, id));
    let had = before
        .as_ref()
        .map(|own| content(old, &definition(old, own)));
    let had = had.unwrap_or_default();
    let has = content(world, &definition(world, &new));
    let changed = !outcome.changes.is_empty();
    let events = outcome.changes.iter().filter_map(|change| match change {
        Change::Event(own) => Some(own),
        _ => None,
    });
    let events: Vec<_> = events.collect();
    let id_of = |id: ActorId| Value::Obj(id.into());
    let state = |own: TaskState| Some(Value::State(State::Task(own)));

    // 入力と前の状態から、あるはずの今の状態を作る。文章のIDは、内容を別に比べる
    let mut now = match (&before, op) {
        (Some(own), _) => own.now.clone(),
        (None, Op::TaskAdd(add)) => {
            let requester = requester_of(add, &by);
            assert_eq!(new.made, act);
            TaskNow {
                held: Held {
                    requester,
                    owner: requester.unwrap_or(by.id),
                    rev: Rev(1),
                    audience: new.now.held.audience.clone(),
                },
                assignee: add.assignee.or(add.start.then_some(by.id)),
                parent: add.parent,
                ..TaskNow {
                    state: TaskState::Draft,
                    version: Version::default(),
                    draft: Some(definition(world, &new)),
                    in_review: None,
                    ..new.now.clone()
                }
            }
        }
        other => panic!("{other:?}"),
    };
    let mut expected: Vec<Told> = Vec::new();
    if before.is_none() {
        expected.push((EventKind::Created, None, None, state(TaskState::Draft)));
        let (to, kind) = (now.assignee.map(id_of), EventKind::Assignment);
        expected.extend(to.map(|to| (kind, None, None, Some(to))));
    }
    let empty = TaskFields::default();
    let (title, summary, fields) = match op {
        Op::TaskAdd(add) => (Some(&add.title), add.summary.as_ref(), &add.fields),
        Op::TaskEdit(edit) => (edit.title.as_ref(), edit.summary.as_ref(), &edit.fields),
        _ => (None, None, &empty),
    };
    assert_eq!(has, applied(&had, fields), "{op:?}");
    let was = |id: Option<TextId>| id.map(|id| body(world, id));
    let old_title = before.as_ref().map(|own| body(world, own.now.title));
    let old_summary = before.as_ref().and_then(|own| was(own.now.summary));
    let new_title = title.cloned().or(old_title.clone());
    let new_summary = summary.map_or(old_summary.clone(), |text| filled(text));
    assert_eq!(Some(body(world, new.now.title)), new_title);
    assert_eq!(was(new.now.summary), new_summary);
    let retitled = before.is_some() && old_title != new_title;
    let resummed = before.is_some() && old_summary != new_summary;
    let text = |id: TextId| Value::Text(id);
    if let Some(own) = &before {
        // 同じ内容なら、前の行を使い続ける
        assert_eq!(own.now.title == new.now.title, !retitled);
        assert_eq!(own.now.summary == new.now.summary, !resummed);
        let kind = EventKind::Edited;
        expected.extend(retitled.then(|| {
            let [from, to] = [own.now.title, new.now.title].map(|id| Some(text(id)));
            (kind, Some(Field::Title), from, to)
        }));
        expected.extend(resummed.then(|| {
            let [from, to] = [own.now.summary, new.now.summary].map(|id| id.map(text));
            (kind, Some(Field::Summary), from, to)
        }));
    }
    (now.title, now.summary) = (new.now.title, new.now.summary);

    // WMH-13、18：版と状態
    let same = had == has;
    let mut fix = |now: &mut TaskNow, expected: &mut Vec<Told>| {
        let next = Ver::new(now.version.used + 1).unwrap();
        let from = now.version.now.map(Value::Version);
        expected.push((EventKind::Version, None, from, Some(Value::Version(next))));
        now.version = Version {
            now: Some(next),
            used: next.number(),
        };
        now.draft = None;
        seen.insert("版が増える".into());
    };
    let turn = |now: &mut TaskNow, to: TaskState, expected: &mut Vec<Told>| {
        expected.push((EventKind::State, None, state(now.state), state(to)));
        now.state = to;
    };
    let mut becomes = None;
    let mut joins: Vec<Obj> = Vec::new();
    match op {
        Op::TaskAdd(add) if add.ready || add.start => {
            fix(&mut now, &mut expected);
            turn(&mut now, TaskState::Ready, &mut expected);
            if add.start {
                turn(&mut now, TaskState::InProgress, &mut expected);
            }
        }
        Op::TaskAdd(_) => {}
        Op::TaskReady(_) => {
            if now.draft.is_some() {
                fix(&mut now, &mut expected);
            }
            turn(&mut now, TaskState::Ready, &mut expected);
        }
        Op::TaskTake(_) => {
            if now.assignee.is_none() {
                becomes = Some(Some(by.id));
            }
            turn(&mut now, TaskState::InProgress, &mut expected);
        }
        Op::TaskEdit(edit) => {
            let own = before.as_ref().unwrap();
            if !same && now.state != TaskState::Draft {
                fix(&mut now, &mut expected);
            } else if !same {
                let new_def = new.now.draft.clone().unwrap();
                let old_def = definition(old, own);
                let ids =
                    |def: &TaskDef| [def.purpose, def.scope, def.out_of_scope, def.integrate_into];
                let names = [
                    Field::Purpose,
                    Field::Scope,
                    Field::OutOfScope,
                    Field::IntegrateInto,
                ];
                for (at, field) in names.into_iter().enumerate() {
                    let [from, to] = [ids(&old_def)[at], ids(&new_def)[at]];
                    assert_eq!(from == to, had.texts[at] == has.texts[at]);
                    if from != to {
                        let (from, to) = (from.map(text), to.map(text));
                        expected.push((EventKind::Edited, Some(field), from, to));
                    }
                }
                for (field, moved) in [
                    (Field::Condition, had.conditions != has.conditions),
                    (Field::Reference, had.inputs != has.inputs),
                ] {
                    let kind = EventKind::Edited;
                    expected.extend(moved.then_some((kind, Some(field), None, None)));
                }
                now.draft = Some(new_def);
                seen.insert("下書きを直す".into());
            }
            let turns = edit.assignee.filter(|to| *to != now.assignee);
            if let Some(requester) = edit.requester.filter(|_| now.held.requester.is_none()) {
                let from = Some(id_of(now.held.owner));
                expected.push((EventKind::Rights, None, from, Some(id_of(requester))));
                (now.held.requester, now.held.owner) = (Some(requester), requester);
                seen.insert("依頼者を決める".into());
            }
            if turns == Some(None) && now.state == TaskState::InProgress {
                turn(&mut now, TaskState::Ready, &mut expected);
                seen.insert("担当を外して戻る".into());
            }
            becomes = turns;
            if let Some(to) = edit.parent.filter(|to| *to != now.parent) {
                let [from, to] = [now.parent, to].map(|own| own.map(|id| Value::Obj(id.into())));
                seen.insert(match (&from, &to) {
                    (None, _) => "親に結ぶ".into(),
                    (_, None) => "親から外す".into(),
                    _ => "親を替える".into(),
                });
                expected.push((EventKind::Link, None, from, to));
                now.parent = edit.parent.unwrap();
            }
            let obj_of = |obj: Obj| Some(Value::Obj(obj));
            let goals = [old, world].map(|world| goals_of(world, id));
            let projects = [old, world].map(|world| projects_of(world, id.into()));
            let given = |own: &Vec<GoalId>| own.iter().copied().collect();
            assert_eq!(
                goals[1],
                edit.goals.as_ref().map_or(goals[0].clone(), given)
            );
            let given = |own: &Vec<ProjectId>| own.iter().copied().collect();
            assert_eq!(
                projects[1],
                edit.projects.as_ref().map_or(projects[0].clone(), given)
            );
            let all = goals.map(|own| own.into_iter().map(Obj::from).collect::<BTreeSet<_>>());
            let more = projects.map(|own| own.into_iter().map(Obj::from).collect::<BTreeSet<_>>());
            for ([was, is], what) in [(all, "Goal"), (more, "Project")] {
                for obj in is.difference(&was) {
                    expected.push((EventKind::Link, None, None, obj_of(*obj)));
                    joins.push(*obj);
                    seen.insert(format!("{what}を結ぶ"));
                }
                for obj in was.difference(&is) {
                    expected.push((EventKind::Link, None, obj_of(*obj), None));
                    seen.insert(format!("{what}を外す"));
                }
            }
            for origin in &edit.derived_from {
                let to = match origin.to {
                    Ref::Wmh(to, ..) => Some(Value::Obj(to)),
                    _ => None,
                };
                expected.push((EventKind::Link, Some(Field::DerivedFrom), None, to));
            }
        }
        Op::TaskDepend(own) => {
            let other = Some(Value::Obj(own.on.into()));
            let (from, to) = match own.remove {
                true => (other, None),
                false => (None, other),
            };
            expected.push((EventKind::Link, Some(Field::Dependency), from, to));
            seen.extend(own.remove.then(|| "依存を外す".into()));
        }
        Op::TaskWait(own) => {
            let what = |id: &WaitId| {
                let own = &world.waits[id].0;
                let text = own.text.map(Value::Text);
                own.on.map(|on| Value::Obj(on.into())).or(text)
            };
            let (from, to) = match &own.step {
                WaitStep::Clear(id) => {
                    assert!(!world.waits[id].1);
                    seen.insert("待つ理由を外す".into());
                    (what(id), None)
                }
                WaitStep::Add {
                    on, text, blocks, ..
                } => {
                    let id = *world
                        .waits
                        .keys()
                        .find(|id| !old.waits.contains_key(id))
                        .unwrap();
                    let (made, live) = &world.waits[&id];
                    assert_eq!(
                        (made.task, made.on, made.blocks, live),
                        (own.task, *on, *blocks, &true)
                    );
                    let given = text.as_deref().and_then(filled);
                    assert_eq!(made.text.map(|id| body(world, id)), given);
                    (None, what(&id))
                }
            };
            expected.push((EventKind::Link, Some(Field::Wait), from, to));
        }
        other => panic!("{other:?}"),
    }
    let mut depends = old.dependencies.clone();
    if let Op::TaskDepend(own) = op {
        let into = definition(old, &task(old, own.on)).integrate_into;
        let into = into.filter(|_| own.kind == DependKind::Integrated);
        match own.remove {
            true => depends.retain(|dep| (dep.0, dep.1) != (id, own.on)),
            false => depends.push((id, own.on, into)),
        }
    }
    assert_eq!(world.dependencies, depends);
    let waits =
        usize::from(matches!(op, Op::TaskWait(own) if matches!(own.step, WaitStep::Add { .. })));
    assert_eq!(world.waits.len(), old.waits.len() + waits);
    if let Some(to) = becomes {
        let [from, to] = [now.assignee, to].map(|own| own.map(id_of));
        expected.push((EventKind::Assignment, None, from, to));
        now.assignee = becomes.unwrap();
    }
    let was_draft = before
        .as_ref()
        .is_some_and(|own| own.now.state == TaskState::Draft);
    if same && fields != &empty && before.is_some() && !was_draft {
        seen.insert("同じ内容で直す".into());
    }
    now.held.audience = new.now.held.audience.clone();
    now.held.rev = Rev(before
        .as_ref()
        .map_or(1, |own| own.now.held.rev.0 + u64::from(changed)));
    assert_eq!(new.now, now, "{op:?}");
    assert_eq!(new.made, before.as_ref().map_or(act, |own| own.made));
    let quiet = before.is_some() && expected.is_empty();
    assert_eq!(changed, !quiet, "{op:?}");

    // WMH-13：前からの版は変わらず、足した版は今の内容だけ
    for (key, def) in &old.task_versions {
        assert_eq!(&world.task_versions[key], def);
        assert_eq!(content(world, def), content(old, def));
    }
    let more = world.task_versions.len() - old.task_versions.len();
    let raised = before.as_ref().map(|own| own.now.version) != Some(now.version);
    assert_eq!(more, usize::from(raised && now.version.now.is_some()));
    // 資料の参照は、どれかの版か下書きが使っているものだけが残る
    let mut used: BTreeSet<RefId> = BTreeSet::new();
    for ((_, _), def) in world.task_versions.iter().filter(|own| own.0.0 == id) {
        used.extend(&def.inputs);
    }
    used.extend(new.now.draft.iter().flat_map(|def| &def.inputs));
    let kept = world
        .refs
        .iter()
        .filter(|(_, own)| (own.0, own.1) == (obj, Role::Input));
    assert_eq!(kept.map(|(id, _)| *id).collect::<BTreeSet<_>>(), used);
    if let Some(own) = before.as_ref().filter(|_| had.conditions == has.conditions) {
        let old = definition(old, own);
        assert_eq!(old.conditions, definition(world, &new).conditions);
    }

    // WMH-26、33：値
    let both = |a: Bits, b: Bits| -> Bits { array::from_fn(|at| a[at] && b[at]) };
    let told = match &request.conversation {
        Conversation::Value(ai) if by.kind == ActorKind::Agent => bits(&Audience {
            ai: ai.clone(),
            external: External::Public,
        }),
        _ => [true; 6],
    };
    let own = |obj: Obj| bits(old.objects[&obj].audience().unwrap());
    let origins = match op {
        Op::TaskAdd(add) => &add.derived_from[..],
        Op::TaskEdit(edit) => &edit.derived_from,
        _ => &[],
    };
    let first = match op {
        Op::TaskAdd(add) => bits(&Audience {
            ai: add.ai.clone().unwrap_or(open()),
            external: add.external.unwrap_or(External::None),
        }),
        _ => own(obj),
    };
    let mut value = first;
    for origin in origins {
        value = both(
            value,
            from_origin(old, request, by.kind == ActorKind::Agent, origin),
        );
    }
    let new_text = |old: &Option<String>, new: &Option<String>| new.is_some() && old != new;
    let wrote = retitled
        || new_text(&old_summary, &new_summary)
        || (had.texts.iter().zip(&has.texts)).any(|(old, new)| new_text(old, new))
        || fresh(&had.conditions, &has.conditions)
        || fresh(&had.inputs, &has.inputs);
    if wrote || before.is_none() {
        value = both(value, told);
    }
    let left = before.as_ref().and_then(|own| own.now.parent);
    let joined = new
        .now
        .parent
        .filter(|to| before.is_some() && left != Some(*to));
    value = joined.map_or(value, |to| both(value, own(to.into())));
    value = joins.iter().fold(value, |now, tie| both(now, own(*tie)));
    let mut turns = Vec::new();
    if let Op::TaskAdd(add) = op {
        let ties = add.goals.iter().map(|id| Obj::from(*id));
        let ties = ties.chain(add.projects.iter().map(|id| (*id).into()));
        let ties: Vec<_> = ties.chain(add.parent.map(Obj::from)).collect();
        value = ties.iter().fold(value, |now, tie| both(now, own(*tie)));
        let goals: BTreeSet<_> = add.goals.iter().map(|goal| (id, *goal)).collect();
        let projects: BTreeSet<_> = add.projects.iter().map(|own| (*own, obj)).collect();
        let linked = &world.task_goals[old.task_goals.len()..];
        assert!(linked.iter().copied().eq(goals));
        let linked = &world.project_links[old.project_links.len()..];
        assert!(linked.iter().copied().eq(projects));
    } else {
        let others = |world: &World| {
            let goals = world.task_goals.iter().filter(|own| own.0 != id);
            let projects = world.project_links.iter().filter(|own| own.1 != obj);
            (
                goals.copied().collect::<Vec<_>>(),
                projects.copied().collect::<Vec<_>>(),
            )
        };
        assert_eq!(others(world), others(old));
        turns.push((obj, new.now.held.audience.clone()));
    }
    assert_eq!(bits(&new.now.held.audience), value, "{op:?}");
    check_values(world, old, &turns, false, None);
    let warning = Warning {
        code: WarningCode::StricterApplied,
        obj: Some((obj, None)),
    };
    let warned = Vec::from_iter((value != first).then_some(warning));
    assert_eq!(others(outcome), warned);

    // WMH-22：任せた相手
    let owner = new.now.held.owner;
    let requested = before
        .as_ref()
        .is_some_and(|own| own.now.held.requester != new.now.held.requester);
    let owner_of = |on: &Node| world.objects[&(*on).into()].held().unwrap().owner;
    let mut entrusts = BTreeSet::new();
    let mut workers = BTreeSet::new();
    if before.is_none() || becomes.is_some() || matches!(op, Op::TaskTake(_)) {
        workers.extend([judge.id, owner]);
    }
    if requested {
        workers.insert(owner);
    }
    entrusts.extend(pairs(world, workers, new.now.assignee));
    let joins = joins.iter().any(|own| own.kind == Kind::Goal);
    if before.is_none() || requested || joined.is_some() || joins {
        let uppers = above(world, on);
        let lowers = world
            .nodes
            .iter()
            .filter(|low| above(world, **low).contains(&on));
        let lowers: Vec<_> = lowers.map(owner_of).collect();
        entrusts.extend(pairs(world, uppers.iter().map(owner_of), lowers));
    }
    let known: BTreeSet<_> = old.entrusted.iter().copied().collect();
    let added = &world.entrusted[old.entrusted.len()..];
    let expected_pairs: BTreeSet<_> = entrusts.difference(&known).copied().collect();
    assert_eq!(added.len(), expected_pairs.len());
    assert_eq!(
        added.iter().copied().collect::<BTreeSet<_>>(),
        expected_pairs,
        "{op:?}"
    );
    seen.extend((!added.is_empty()).then(|| "Taskで任せる".into()));
    let assigned = outcome.changes.iter().filter_map(|change| match change {
        Change::Add(Fixed::Assignment { on, to, act }) => Some((*on, *to, *act)),
        _ => None,
    });
    let first_worker = before
        .is_none()
        .then_some(new.now.assignee)
        .filter(Option::is_some);
    let to = becomes.or(first_worker);
    assert!(assigned.eq(to.map(|to| (on, to, act))));

    // ほかの対象は、公開範囲と、子が増えた親の更新番号のほかは変わらない
    let moved = left != new.now.parent;
    let parents = [left, new.now.parent].map(|own| own.filter(|_| moved).map(Obj::from));
    let mut items = vec![(obj, new.now.held.rev, before.is_none())];
    let mut others = Vec::new();
    for (other, was) in old.objects.iter().filter(|own| *own.0 != obj) {
        let is = &world.objects[other];
        let moved = is.audience() != was.audience();
        let mut expected = was.clone();
        if moved {
            *expected.audience_mut().unwrap() = is.audience().unwrap().clone();
            let [from, to] = [was, is].map(|own| Value::Audience(own.audience().unwrap().clone()));
            others.push((*other, from, to));
        }
        let bumped = moved || parents.contains(&Some(*other));
        expected.rev_mut().0 += u64::from(bumped);
        assert_eq!(*is, expected, "{op:?}");
        // 子が増えたか減っただけなら、更新日時は変わらない（WMH-17）
        let dated = old.updated.get(other) != world.updated.get(other);
        assert_eq!(dated, moved, "WMH-17：{op:?}");
        if bumped && shown(old, *other, reader) {
            items.push((*other, is.rev(), false));
        }
    }
    // 一度に始めたときだけ、実行が一つ増える
    let starts = matches!(op, Op::TaskAdd(add) if add.start);
    let added = world.objects.iter().filter(|own| *own.0 != obj);
    let added = added.filter(|own| !old.objects.contains_key(own.0));
    let added: Vec<_> = added.collect();
    assert_eq!(added.len(), usize::from(starts));
    for (other, own) in added {
        let run = runs::begun(world, RunId(other.id), id, act.by, act);
        assert_eq!(*own, Object::Run(run));
        items.push((*other, Rev(1), true));
        seen.insert("一度に始める".into());
    }
    let returned = outcome.items.iter().map(|own| (own.obj, own.rev, own.made));
    let returned: Vec<_> = returned.collect();
    assert_eq!(returned[0], items[0]);
    let set = |all: Vec<(Obj, Rev, bool)>| all.into_iter().collect::<BTreeSet<_>>();
    assert_eq!((returned.len(), set(returned)), (items.len(), set(items)));

    // 履歴
    if let Some(own) = before.as_ref().filter(|_| value != first) {
        let [from, to] =
            [own, &new].map(|own| Some(Value::Audience(own.now.held.audience.clone())));
        expected.push((EventKind::Visibility, None, from, to));
    }
    let given = match op {
        Op::TaskEdit(edit) => edit.reason.as_deref().and_then(filled),
        Op::TaskDepend(own) => own.reason.as_deref().and_then(filled),
        _ => None,
    };
    let reasons = outcome.changes.iter().filter_map(|change| match change {
        Change::Text(own) if own.field == Field::Reason => Some(own),
        _ => None,
    });
    let reasons: Vec<_> = reasons.collect();
    let bodies = reasons.iter().map(|own| (own.body.clone(), own.of));
    assert!(bodies.eq(given.filter(|_| changed).map(|text| (text, obj))));
    let reason = reasons.first().map(|own| own.id);
    let mut happened = Vec::new();
    for event in events {
        if starts && event.obj.kind == Kind::Run {
            let made = Event::new(EventKind::Created, event.obj);
            let to = Some(Value::State(State::Run(RunState::Running)));
            assert_eq!(*event, Event { to, ..made });
            continue;
        }
        if event.obj != obj {
            let values = (event.from.clone().unwrap(), event.to.clone().unwrap());
            let own = (event.obj, values.0, values.1);
            assert_eq!(event.kind, EventKind::Visibility);
            others.remove(others.iter().position(|other| *other == own).unwrap());
            continue;
        }
        let made = event.kind == EventKind::Created;
        let turned = event.kind == EventKind::Visibility;
        assert_eq!(event.version, now.version.now.filter(|_| !made));
        assert_eq!(event.reason, reason.filter(|_| !turned));
        let own = event.clone();
        happened.push((own.kind, own.field, own.from, own.to));
    }
    assert_eq!(others, []);
    assert_eq!(happened.len(), expected.len(), "{happened:?} {expected:?}");
    let all = expected.iter().all(|own| happened.contains(own));
    assert!(all, "{happened:?} {expected:?}");

    // WMH-25
    let proxies = outcome.changes.iter().filter_map(|change| match change {
        Change::Add(Fixed::Proxy(own)) => {
            Some((own.obj, own.version, own.decision, own.record, own.act))
        }
        _ => None,
    });
    let decision = match op {
        Op::TaskAdd(add) if !add.ready && !add.start => Decision::Register,
        Op::TaskAdd(_) | Op::TaskReady(_) => Decision::Ready,
        Op::TaskDepend(_) | Op::TaskWait(_) => Decision::Edit,
        Op::TaskEdit(edit) if writes(edit) || edit.assignee.is_none() => Decision::Edit,
        Op::TaskEdit(edit) if ties(edit, before.as_ref().unwrap()) => Decision::Edit,
        _ => Decision::Assign,
    };
    let noted =
        (changed && by.id != judge.id).then_some((obj, now.version.now, decision, None, act));
    assert!(proxies.eq(noted));

    // WMH-33：エージェントが書いた文章
    for change in &outcome.changes {
        let Change::Text(own) = change else { continue };
        assert_eq!(own.of, obj);
        let apart = [Field::Reference, Field::Reason, Field::Wait].contains(&own.field);
        let limited = own.audience.as_ref().map(bits);
        assert_eq!(limited.is_some(), apart && by.kind == ActorKind::Agent);
        let limited = limited.unwrap_or(bits(&new.now.held.audience));
        if by.kind == ActorKind::Agent {
            assert_eq!(both(limited, told), limited);
        }
    }
    for (name, happened) in [
        ("上に結ぶ", before.is_none() && above(world, on).len() > 1),
        (
            "担当を替える",
            becomes.is_some_and(|to| to.is_some())
                && before
                    .as_ref()
                    .is_some_and(|own| own.now.assignee.is_some()),
        ),
        (
            "作り手が直す",
            matches!(op, Op::TaskEdit(edit) if writes(edit))
                && !holds(old, judge.id, Right::Manage, on),
        ),
        ("管理者でない人", !is_admin(&judge)),
        ("自動処理が引き受ける", by.kind == ActorKind::Automation),
        (
            "元に合わせて厳しくする",
            value != first && before.is_some() && !origins.is_empty(),
        ),
    ] {
        seen.extend(happened.then(|| name.into()));
    }
}

// ---- 場面 ----

/// 管理者の人、もう一人の人、エージェント二人、自動処理。
pub fn team_of_five() -> (World, [ActorId; 5]) {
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
pub fn draft() -> TaskAdd {
    TaskAdd {
        title: "題".into(),
        ..TaskAdd::default()
    }
}

/// 目的と受入条件のある、`requester` の依頼。
pub fn whole(requester: ActorId) -> TaskAdd {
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
pub fn edit(task: TaskId) -> TaskEdit {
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
        derived_from: vec![],
        reason: None,
    }
}

pub fn redefine(task: TaskId, fields: TaskFields) -> Op {
    Op::TaskEdit(TaskEdit {
        fields,
        ..edit(task)
    })
}

pub fn assign(task: TaskId, to: Option<ActorId>) -> Op {
    Op::TaskEdit(TaskEdit {
        assignee: Some(to),
        ..edit(task)
    })
}

pub fn request_by(task: TaskId, requester: ActorId) -> Op {
    Op::TaskEdit(TaskEdit {
        requester: Some(requester),
        ..edit(task)
    })
}

pub fn ready(task: TaskId) -> Op {
    Op::TaskReady(TaskStep { task, expect: None })
}

pub fn take(task: TaskId) -> Op {
    Op::TaskTake(TaskStep { task, expect: None })
}

pub fn added(world: &mut World, request: &Request, add: TaskAdd) -> TaskId {
    let outcome = world.run(request, &Op::TaskAdd(add));
    TaskId(outcome.items[0].obj.id)
}

/// 断る理由と、示した対象。任せてもらう相手は、列の試験で確かめるので、除いておく。
pub fn why(decided: Decided) -> (Reason, Vec<Obj>) {
    let reject = refused(decided);
    let refs = reject.refs.into_iter().map(|own| own.0);
    let reason = match reject.reason {
        Reason::NotEntrusted(own) => Reason::NotEntrusted(Needed { root: None, ..own }),
        other => other,
    };
    (reason, refs.collect())
}

/// `on` の、`rights` のどれも任されていない。
pub fn no_right(on: Kind, rights: &'static [Right]) -> Reason {
    Reason::NotEntrusted(Needed {
        on,
        rights,
        to_pass: false,
        root: None,
    })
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
        (vec![Input::Conditions], &[Next::TaskEdit][..])
    );
    assert_eq!(reject.refs, [(own.into(), None)]);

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
                (decided, None) => {
                    let expected = (Reason::WrongState, vec![task.into()]);
                    assert_eq!(why(decided), expected, "{op:?}");
                }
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
        assert_eq!(why(got), (Reason::RequesterFixed, vec![task.into()]));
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
    let manage = no_right(Kind::Task, &[Right::Manage]);
    let no = (manage, vec![task.into()]);
    assert_eq!(why(world.decide(&by(agent), &ready(task))), no);
    assert_eq!(why(world.decide(&by(worker), &scope("別"))), no);
    world.run(&proxy(agent, user), &ready(task));
    for op in [scope("別"), Op::TaskEdit(edit(task))] {
        assert_eq!(why(world.decide(&by(agent), &op)), no);
    }
    let got = why(world.decide(&by(agent), &assign(task, None)));
    let plan = no_right(Kind::Task, &[Right::Plan]);
    assert_eq!(got, (plan, vec![task.into()]));
    // 依頼者のある依頼を、起票と一緒に依頼することもできない
    let at_once = Op::TaskAdd(TaskAdd {
        ready: true,
        ..whole(user)
    });
    assert_eq!(why(world.decide(&by(agent), &at_once)), (manage, vec![]));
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
        no_right(Kind::Task, &[Right::Manage])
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
    let task = unnamed.put_unrequested(other, None);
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
    let no = no_right(Kind::Task, &[Right::Plan]);
    assert_eq!(why(got), (no, vec![parent.into()]));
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
    set_state(
        world.objects.get_mut(&doc.into()).unwrap(),
        State::Doc(DocState::Current),
    );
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
    let refs = vec![(task.into(), None)];
    assert_eq!((reject.reason, reject.refs), (Reason::Withheld, refs));
}

/// 参照する資料が適用中でなければ、知らせる。新しい版があることとは別に示す。送れない資料のことは、示さない
/// （WMH-17）
#[test]
fn wmh_17_check_tells_which_inputs_are_not_in_use() {
    let (mut world, [user, ..]) = team_of_five();
    let doc = world.put_doc(user);
    let add = TaskAdd {
        fields: TaskFields {
            inputs: Some(vec![format_ref(doc.into())]),
            ..TaskFields::default()
        },
        assignee: Some(user),
        ..draft()
    };
    let task = added(&mut world, &by(user), add);
    let input = world.refs.iter().find(|own| own.1.1 == Role::Input);
    let input = *input.unwrap().0;
    let goal = world.put_goal(user, &[]);
    let other = world.put_fixed_task(user, None, TaskState::Ready);
    let question = world.put_question(user, user, &[]);
    let (_, report, artifact) = world.put_report(other, user, &[]);

    use {DocState as D, GoalState as G, QuestionState as Q, ReportState as R, TaskState as T};
    let cases: [(Obj, Vec<(State, bool)>); 6] = [
        (
            doc.into(),
            D::ALL
                .iter()
                .map(|own| (State::Doc(*own), *own == D::Current))
                .collect(),
        ),
        (
            artifact.into(),
            Availability::ALL
                .iter()
                .map(|own| (State::Artifact(*own), *own != Availability::Lost))
                .collect(),
        ),
        (
            question.into(),
            Q::ALL
                .iter()
                .map(|own| (State::Question(*own), *own == Q::Resolved))
                .collect(),
        ),
        (
            report.into(),
            R::ALL
                .iter()
                .map(|own| {
                    (
                        State::Report(*own),
                        [R::Accepted, R::Recorded].contains(own),
                    )
                })
                .collect(),
        ),
        (
            goal.into(),
            G::ALL
                .iter()
                .map(|own| (State::Goal(*own), [G::Active, G::Achieved].contains(own)))
                .collect(),
        ),
        (
            other.into(),
            T::ALL
                .iter()
                .map(|own| (State::Task(*own), ![T::Draft, T::Cancelled].contains(own)))
                .collect(),
        ),
    ];
    let claude = Reader::Ai(provider("claude"));
    let mut count = 0;
    for (obj, states) in cases {
        let used = (obj.kind != Kind::Report).then(|| Ver::new(1).unwrap());
        world.refs.get_mut(&input).unwrap().2 = Ref::Wmh(obj, used, None);
        for (state, current) in states {
            count += 1;
            let mut world = world.clone();
            let own = world.objects.get_mut(&obj).unwrap();
            set_state(own, state);
            if let Some(version) = version_mut(own) {
                version.now = Ver::new(1);
            }
            let notes = |world: &World| check_task(world, &claude, task).unwrap().notes;
            let mut expected = Vec::new();
            if !current {
                expected.push(TaskNote::InputNotCurrent);
            }
            assert_eq!(notes(&world), expected, "{state:?}");
            // 新しい版があることは、別に知らせる
            if let Some(version) = version_mut(world.objects.get_mut(&obj).unwrap()) {
                version.now = Ver::new(2);
                expected.insert(0, TaskNote::InputChanged);
                assert_eq!(notes(&world), expected, "{state:?}");
            }
            // 報告の値も、対象の値で決まる
            let own = world.objects.get_mut(&obj).unwrap();
            own.audience_mut().unwrap().ai = deny("claude");
            assert_eq!(notes(&world), [], "{state:?}");
        }
    }
    assert_eq!(count, 26);
}

fn set_state(own: &mut Object, state: State) {
    match (own, state) {
        (Object::Doc(own), State::Doc(state)) => own.now.state = state,
        (Object::Artifact(own), State::Artifact(state)) => own.now.availability = state,
        (Object::Question(own), State::Question(state)) => own.now.state = state,
        (Object::Report(own), State::Report(state)) => own.now.state = state,
        (Object::Goal(own), State::Goal(state)) => own.now.state = state,
        (Object::Task(own), State::Task(state)) => own.now.state = state,
        other => panic!("{other:?}"),
    }
}

fn version_mut(own: &mut Object) -> Option<&mut Version> {
    match own {
        Object::Doc(own) => Some(&mut own.now.version),
        Object::Artifact(own) => Some(&mut own.now.version),
        Object::Question(own) => Some(&mut own.now.version),
        Object::Goal(own) => Some(&mut own.now.version),
        Object::Task(own) => Some(&mut own.now.version),
        _ => None,
    }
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
        // 版がないことは、送れない相手には知らせない
        (
            Ref::Wmh(doc.into(), Ver::new(9), None),
            (Reason::Withheld, vec![doc.into()]),
        ),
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
    let to = Ref::parse("git:9f1c2d3@1111aaaa:docs/other.md").unwrap();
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

/// WMH-8：依頼者を初めて決めると、決定権者が替わる。できるのは、今の決定権者だけ。
#[test]
fn wmh_8_only_the_owner_names_the_requester() {
    let (mut world, [admin, other, maker, helper, _]) = team_of_five();
    let task = added(&mut world, &by(maker), draft());
    for (right, to) in [(Right::Manage, helper), (Right::Plan, helper)] {
        let give = GrantGive {
            on: Node::Task(task),
            expect: None,
            power: Power::Right(right),
            to,
            may_delegate: true,
            on_behalf_of: None,
        };
        world.run(&by(maker), &Op::GrantGive(give));
    }
    // `manage` を任されただけの相手は、内容は直せても、決定権者を替えられない
    let no = (Reason::NotOwner, vec![task.into()]);
    for to in [helper, maker, other] {
        assert_eq!(why(world.decide(&by(helper), &request_by(task, to))), no);
    }
    let mut own = world.clone();
    own.run(&by(maker), &request_by(task, other));
    assert_eq!(self::task(&own, task).now.held.owner, other);

    // 引き取られた後は、起票者にも取り戻せない。引き取った管理者が決める
    let take_over = GrantTakeOver {
        on: Node::Task(task),
        expect: None,
    };
    world.run(&by(admin), &Op::GrantTakeOver(take_over));
    for who in [maker, helper] {
        let got = refused(world.decide(&by(who), &request_by(task, maker)));
        assert_eq!(got.code(), Code::NotPermitted);
    }
    world.run(&by(maker), &assign(task, Some(maker)));
    world.run(&proxy(maker, admin), &request_by(task, other));
    let held = self::task(&world, task).now.held;
    assert_eq!((held.requester, held.owner), (Some(other), other));
}

fn with_inputs(task: TaskId, inputs: &[&str]) -> Op {
    let inputs = inputs.iter().map(|text| Ref::parse(text).unwrap());
    let fields = TaskFields {
        inputs: Some(inputs.collect()),
        ..TaskFields::default()
    };
    redefine(task, fields)
}

/// WMH-33：資料も定義の一部。書いたら、Taskに会話の値を合わせる。
#[test]
fn wmh_33_inputs_close_the_task() {
    let (mut world, [_, _, agent, ..]) = team_of_five();
    let task = world.put_fixed_task(agent, None, TaskState::Ready);
    let mut request = by(agent);
    request.given.reader_env = Some(Reader::Ai(provider("claude")));
    request.conversation = Conversation::Value(deny("codex"));
    let same = "git:9f1c2d3@1111aaaa:docs/list.md";
    for (inputs, value) in [
        (&[same][..], open()),
        (&[], open()),
        (&["git:9f1c2d3@1111aaaa:docs/secret.md"], deny("codex")),
    ] {
        let mut world = world.clone();
        world.run(&request, &with_inputs(task, inputs));
        assert_eq!(self::task(&world, task).now.held.audience.ai, value);
    }
}

/// WMH-17：前の資料の文章を送れない相手には、同じ内容かどうかを返事に表さない。
#[test]
fn wmh_17_a_withheld_path_is_not_compared() {
    let (mut world, [user, ..]) = team_of_five();
    let task = world.put_fixed_task(user, None, TaskState::Ready);
    let paths = world.texts.values_mut();
    for text in paths.filter(|text| text.field == Field::Reference) {
        text.audience = Some(Audience {
            ai: deny("codex"),
            external: External::None,
        });
    }
    let mut request = by(user);
    request.given.reader_arg = Some(Reader::Ai(provider("codex")));
    for inputs in [
        &["git:9f1c2d3@1111aaaa:docs/list.md"][..],
        &["git:9f1c2d3@1111aaaa:docs/other.md"],
        &[],
    ] {
        let op = with_inputs(task, inputs);
        let expected = (Reason::Withheld, vec![task.into()]);
        assert_eq!(why(world.decide(&request, &op)), expected);
        request.given.reader_arg = Some(Reader::Ai(provider("claude")));
        assert!(world.decide(&request, &op).is_ok());
        request.given.reader_arg = Some(Reader::Ai(provider("codex")));
    }
    // ほかの項目だけなら直せる
    let scope = TaskFields {
        scope: Some("範囲".into()),
        ..TaskFields::default()
    };
    assert!(world.decide(&request, &redefine(task, scope)).is_ok());
}

/// 約束の2章：資料に使えるのは、後から中身が変わらない形で、実際にある版だけ。
#[test]
fn only_existing_versions_are_cited() {
    let (mut world, [user, ..]) = team_of_five();
    let task = world.put_fixed_task(user, None, TaskState::Ready);
    let [goal, draft, doc] = [
        world.put_goal(user, &[]).into(),
        world.put_task(user, None, &[]).into(),
        Obj::from(world.put_doc(user)),
    ];
    let question = Obj::from(world.put_question(user, user, &[]));
    let (_, report, artifact) = world.put_report(task, user, &[]);
    // 番号が飛んだ後でも、使われなかった番号の版はない
    let Some(Object::Doc(own)) = world.objects.get_mut(&doc) else {
        panic!()
    };
    let now = Ver::new(10);
    own.now.version = Version { now, used: 10 };
    world.versions.extend(now.map(|now| (doc, now)));
    let name = |obj: Obj, version: &str| format!("{obj}{version}");
    for text in [
        name(doc, "@1"),
        name(doc, "@10"),
        name(question, "@1"),
        name(artifact.into(), "@1#line=3"),
        name(task.into(), "@1"),
        name(report.into(), ""),
        "git:9f1c2d3@1111aaaa".into(),
        "git:local-name@1111aaaa:docs/list.md".into(),
        format!("kbp:source/{ID}@1"),
        format!("kbp:entry/{ID}"),
        format!("acz:message/{ID}"),
        format!("acz:thread/{ID}#turn=1-2"),
        "wp:decision/12".into(),
    ] {
        let got = world.decide(&by(user), &with_inputs(task, &[&text]));
        assert!(got.is_ok(), "{text} {got:?}");
    }
    for (obj, version) in [
        (goal, 1),
        (draft, 1),
        (doc, 2),
        (doc, 9),
        (doc, 11),
        (question, 2),
    ] {
        let text = name(obj, &format!("@{version}"));
        let reject = refused(world.decide(&by(user), &with_inputs(task, &[&text])));
        let refs = vec![(obj, Ver::new(version))];
        assert_eq!(
            (reject.reason, reject.refs),
            (Reason::NotFound, refs),
            "{text}"
        );
    }
    for text in [
        name(doc, ""),
        name(doc, "@0"),
        name(report.into(), "@2"),
        name(user.into(), ""),
        "wmh:bad".into(),
        "git:9f1c2d3".into(),
        "git:9f1c2d3@main:docs/list.md".into(),
        "git:9f1c2d3@1111aaaa:".into(),
        format!("kbp:source/{ID}"),
        format!("kbp:source/{ID}@0"),
        format!("kbp:entry/{ID}@1"),
        format!("acz:thread/{ID}"),
        format!("acz:thread/{ID}#line=1"),
        format!("acz:message/{ID}@1"),
        format!("acz:profile/{ID}"),
        format!("acz:other/{ID}@1"),
    ] {
        let got = world.decide(&by(user), &with_inputs(task, &[&text]));
        assert_eq!(
            why(got),
            (Reason::Unfit(Input::Inputs), vec![task.into()]),
            "{text}"
        );
    }
}

const ID: &str = "01QAP30VM0P3WHJWZ8S2GTZJ0Y";
