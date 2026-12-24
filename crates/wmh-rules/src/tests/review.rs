//! 代理の記録を確かめる試験。別の判定は、前の世界と入力から、あるはずの行を作って比べる。

use std::{
    collections::{BTreeMap, BTreeSet},
    string::ToString,
    vec,
};

use super::{examples::refused, flow::version_of, questions::question, tasks::*, *};

// ---- 別の判定 ----

/// 状態の履歴を古い順にたどり、今も続いている依頼か中止と、それを行った操作を求める。
fn lasting(world: &World, obj: Obj) -> Option<(Decision, OpId)> {
    let mut last = None;
    for own in world.turned.get(&obj).into_iter().flatten() {
        let from = own.from.map(State::name);
        last = match (from, own.to.name()) {
            (Some("draft"), "ready") | (Some("candidate"), "active") => {
                Some((Decision::Ready, own.op))
            }
            (_, "cancelled" | "abandoned") => Some((Decision::Cancel, own.op)),
            // 中止から戻しても、前の依頼は戻らない
            (Some("cancelled" | "abandoned"), _) => None,
            _ => last,
        };
    }
    let over = match &world.objects[&obj] {
        Object::Task(own) => own.now.state == TaskState::Done,
        Object::Goal(own) => own.now.state == GoalState::Achieved,
        other => panic!("{other:?}"),
    };
    last.filter(|own| !(over && own.0 == Decision::Ready))
}

/// 6章の表：取り消すと状態が変わる、まだ有効な判断か。
fn stands(world: &World, own: &Proxy) -> bool {
    let record = own.record;
    match (own.decision, own.obj.kind) {
        (Decision::Accept, _) => {
            let id = AcceptanceId(record.unwrap());
            world.acceptances[&id].1
        }
        (Decision::Achieve, _) => world.achievements[&AchievementId(record.unwrap())].2,
        (Decision::Conclude, _) => {
            let mut all = world.conclusions.iter();
            let row = all.find(|row| Some(row.id.0) == record).unwrap();
            let now = question(world, QuestionId(own.obj.id)).now;
            now.state == QuestionState::Resolved && now.version.now == Some(row.version)
        }
        (Decision::Grant | Decision::Permit, _) => world.handed[&record.unwrap()].1,
        (Decision::Ready | Decision::Cancel, Kind::Task | Kind::Goal) => {
            lasting(world, own.obj) == Some((own.decision, own.act.op))
        }
        _ => false,
    }
}

/// 対象、種類、前、後、理由。
type Told = (Obj, EventKind, Option<Value>, Option<Value>, Option<String>);

/// 確かめた後の、あるはずの対象と履歴。
struct After {
    objects: BTreeMap<Obj, Object>,
    told: Vec<Told>,
    /// 取り消した受入、達成、権利の行。
    ended: BTreeSet<Ulid>,
    /// 未解決に戻した問い。
    asked: BTreeSet<QuestionId>,
    changed: BTreeSet<Obj>,
}

impl After {
    fn task(&mut self, id: TaskId) -> &mut TaskNow {
        self.changed.insert(id.into());
        match self.objects.get_mut(&id.into()) {
            Some(Object::Task(own)) => &mut own.now,
            other => panic!("{other:?}"),
        }
    }

    fn turn_task(&mut self, id: TaskId, to: TaskState, reason: Option<String>) {
        let from = std::mem::replace(&mut self.task(id).state, to);
        let [from, to] = [from, to].map(|own| Some(Value::State(State::Task(own))));
        self.told
            .push((id.into(), EventKind::State, from, to, reason));
    }

    fn turn_report(&mut self, id: ReportId, to: ReportState, reason: Option<String>) {
        self.changed.insert(id.into());
        let Some(Object::Report(own)) = self.objects.get_mut(&id.into()) else {
            panic!()
        };
        let from = std::mem::replace(&mut own.now.state, to);
        let [from, to] = [from, to].map(|own| Some(Value::State(State::Report(own))));
        self.told
            .push((id.into(), EventKind::Acceptance, from, to, reason));
    }

    fn turn_goal(&mut self, id: GoalId, to: GoalState, reason: Option<String>) {
        self.changed.insert(id.into());
        let Some(Object::Goal(own)) = self.objects.get_mut(&id.into()) else {
            panic!()
        };
        let from = std::mem::replace(&mut own.now.state, to);
        let [from, to] = [from, to].map(|own| Some(Value::State(State::Goal(own))));
        self.told
            .push((id.into(), EventKind::State, from, to, reason));
    }

    fn is_over(&self, id: TaskId) -> bool {
        match &self.objects[&id.into()] {
            Object::Task(own) => [TaskState::Done, TaskState::Cancelled].contains(&own.now.state),
            other => panic!("{other:?}"),
        }
    }
}

fn parents(world: &World, id: TaskId) -> Vec<TaskId> {
    let mut all = vec![];
    let mut at = task(world, id).now.parent;
    while let Some(id) = at {
        all.push(id);
        at = task(world, id).now.parent;
    }
    all
}

/// 取り消しをすべて行った後。3章の条件に合わないものが一つでもあれば `None`。
fn after(world: &World, reader: &Reader, undone: &[(&Proxy, String)]) -> Option<After> {
    let mut now = After {
        objects: world.objects.clone(),
        told: vec![],
        ended: BTreeSet::new(),
        asked: BTreeSet::new(),
        changed: BTreeSet::new(),
    };
    let tasks = world.objects.keys().filter(|own| own.kind == Kind::Task);
    let tasks: Vec<TaskId> = tasks.map(|own| TaskId(own.id)).collect();
    // 依頼を取り消すTaskと、その下の終わっていないTaskを、中止する
    let of = |decision| {
        let own = undone.iter().filter(move |own| own.0.decision == decision);
        own.filter(|own| own.0.obj.kind == Kind::Task)
            .map(|own| (TaskId(own.0.obj.id), own.1.clone()))
            .collect::<BTreeMap<_, _>>()
    };
    let requests = of(Decision::Ready);
    for id in &tasks {
        let above = parents(world, *id);
        let direct = requests.get(id);
        let under = above.iter().any(|up| requests.contains_key(up));
        if now.is_over(*id) || (direct.is_none() && !under) {
            continue;
        }
        if world.running(*id).unwrap().is_some() {
            return None;
        }
        // 上と一緒に中止したものの履歴には、理由が付かない
        let reason = direct.filter(|_| !under).cloned();
        now.turn_task(*id, TaskState::Cancelled, reason);
        if let Some(report) = now.task(*id).in_review.take() {
            now.turn_report(report, ReportState::Recorded, None);
        }
    }
    // 中止と受入の取り消しは、すべて行った後の親が、終わっていないときだけ
    let (cancels, accepts) = (of(Decision::Cancel), of(Decision::Accept));
    for (id, reason) in &cancels {
        now.turn_task(*id, TaskState::Draft, Some(reason.clone()));
    }
    for (id, reason) in &accepts {
        let mut all = world.acceptances.values();
        let row = all
            .find(|own| own.1 && own.0.task == *id)
            .unwrap()
            .0
            .clone();
        if !shown(world, row.report.into(), reader) {
            return None;
        }
        now.ended.insert(row.id.0);
        now.turn_task(*id, TaskState::InReview, None);
        now.task(*id).in_review = Some(row.report);
        now.turn_report(row.report, ReportState::Pending, Some(reason.clone()));
    }
    for id in cancels.keys().chain(accepts.keys()) {
        if let Some(parent) = task(world, *id).now.parent
            && (!shown(world, parent.into(), reader) || now.is_over(parent))
        {
            return None;
        }
    }
    for (own, reason) in undone {
        let (obj, record) = (own.obj, own.record);
        let goal = GoalId(obj.id);
        match (own.decision, obj.kind) {
            (Decision::Ready, Kind::Goal) => {
                now.turn_goal(goal, GoalState::Abandoned, Some(reason.clone()));
            }
            (Decision::Cancel, Kind::Goal) => {
                let to = match version_of(&world.objects[&obj]) {
                    Some(_) => GoalState::Active,
                    None => GoalState::Candidate,
                };
                now.turn_goal(goal, to, Some(reason.clone()));
            }
            (Decision::Achieve, _) => {
                now.ended.extend(record);
                now.turn_goal(goal, GoalState::Active, Some(reason.clone()));
            }
            (Decision::Grant | Decision::Permit, _) => {
                now.ended.extend(record);
                now.changed.insert(obj);
                let from = record.map(Value::Record);
                let told = (obj, EventKind::Rights, from, None, Some(reason.clone()));
                now.told.push(told);
            }
            (Decision::Conclude, _) => {
                now.asked.insert(QuestionId(obj.id));
                now.changed.insert(obj);
                let Some(Object::Question(own)) = now.objects.get_mut(&obj) else {
                    panic!()
                };
                let next = Ver::new(own.now.version.used + 1).unwrap();
                let old = own.now.version.now.replace(next);
                own.now.version.used = next.number();
                own.now.state = QuestionState::Open;
                let reason = Some(reason.clone());
                let [from, to] = [old, Some(next)].map(|own| own.map(Value::Version));
                now.told
                    .push((obj, EventKind::Version, from, to, reason.clone()));
                let states = [QuestionState::Resolved, QuestionState::Open];
                let [from, to] = states.map(|own| Some(Value::State(State::Question(own))));
                now.told.push((obj, EventKind::State, from, to, reason));
            }
            _ => {}
        }
    }
    Some(now)
}

fn says(item: &ReviewItem) -> Option<String> {
    item.reason.as_deref().and_then(filled)
}

/// 取り消す、まだ有効な判断と、その理由。
fn undone<'w>(world: &'w World, review: &ProxyReview) -> Vec<(&'w Proxy, String)> {
    let all = review.items.iter().filter_map(|item| {
        let own = &world.proxies[&item.record].0;
        let undoes = item.action == ReviewAction::Cancel && stands(world, own);
        undoes.then(|| (own, says(item).unwrap_or_default()))
    });
    all.collect()
}

pub fn allowed(world: &World, request: &Request, review: &ProxyReview, by: &Actor) -> bool {
    let reader = reader_of(request);
    let records: BTreeSet<ProxyId> = review.items.iter().map(|own| own.record).collect();
    by.kind == ActorKind::Person
        && !review.items.is_empty()
        && records.len() == review.items.len()
        && records.iter().all(|id| {
            world.proxies.get(id).is_some_and(|(own, result)| {
                own.act.decided_by == by.id && result.is_none() && shown(world, own.obj, reader)
            })
        })
        && {
            let undone = undone(world, review);
            undone.iter().all(|own| !own.1.is_empty()) && after(world, reader, &undone).is_some()
        }
}

/// 取り消した受入か達成を、今も使っている相手。
fn users(world: &World, own: &Proxy) -> Vec<(Obj, Option<Ver>)> {
    match own.decision {
        Decision::Accept => world.users(AcceptanceId(own.record.unwrap())).unwrap(),
        Decision::Achieve => {
            let id = AchievementId(own.record.unwrap());
            let goals = world.objects.values().filter_map(|own| match own {
                Object::Goal(own) => Some(own),
                _ => None,
            });
            let uses = |own: &&Goal| {
                let rows = world.goal_now(own).criteria.into_iter();
                let mut last = rows.filter_map(|row| world.assessment(row.0, row.1).unwrap());
                last.any(|own| own.children.iter().any(|child| child.1 == id))
            };
            goals
                .filter(uses)
                .map(|own| (own.id.into(), own.now.version.now))
                .collect()
        }
        _ => vec![],
    }
}

/// 通った確かめの、前と後を比べる。
pub fn check(
    world: &World,
    old: &World,
    request: &Request,
    review: &ProxyReview,
    outcome: &Outcome,
    seen: &mut BTreeSet<String>,
) {
    let reader = reader_of(request);
    let undone = undone(old, review);
    let mut now = after(old, reader, &undone).unwrap();
    let obj_of = |item: &ReviewItem| old.proxies[&item.record].0.obj;
    now.changed.extend(review.items.iter().map(obj_of));
    for obj in &now.changed {
        now.objects.get_mut(obj).unwrap().rev_mut().0 += 1;
    }
    assert_eq!(world.objects, now.objects, "{review:?}");

    // 決まった行は変わらず、終わりの欄だけが埋まる（WMH-13）
    let ended = |world: &World| {
        let mut all: BTreeSet<Ulid> = BTreeSet::new();
        let live = world.acceptances.iter().filter(|own| !own.1.1);
        all.extend(live.map(|own| own.0.0));
        all.extend(
            world
                .achievements
                .iter()
                .filter(|own| !own.1.2)
                .map(|own| own.0.0),
        );
        all.extend(world.handed.iter().filter(|own| !own.1.1).map(|own| *own.0));
        all
    };
    let before = ended(old);
    let new: BTreeSet<Ulid> = ended(world).difference(&before).copied().collect();
    assert_eq!(new, now.ended);
    let mut versions = old.question_versions.clone();
    for id in &now.asked {
        let was = question(old, *id).now.version;
        let next = Ver::new(was.used + 1).unwrap();
        versions.insert(
            (*id, next),
            old.question_versions[&(*id, was.now.unwrap())].clone(),
        );
    }
    assert_eq!(world.question_versions, versions);
    assert_eq!(world.conclusions, old.conclusions);
    assert_eq!(world.task_versions, old.task_versions);
    assert_eq!(world.goal_versions, old.goal_versions);

    // 結果と、その理由。終わりの欄の理由も、同じ文章にする
    let mut proxies = old.proxies.clone();
    for item in &review.items {
        proxies.get_mut(&item.record).unwrap().1 = Some(match item.action {
            ReviewAction::Confirm => Reviewed::Confirmed,
            ReviewAction::Cancel => Reviewed::Rejected,
        });
    }
    assert_eq!(world.proxies, proxies);
    let (mut reasons, mut others) = (BTreeMap::new(), BTreeMap::new());
    let (mut texts, mut told) = (vec![], vec![]);
    for change in &outcome.changes {
        match change {
            Change::End(End::Proxy {
                id, reason, act, ..
            }) => {
                assert_eq!(*act, outcome.act);
                assert_eq!(reasons.insert(*id, *reason), None);
            }
            Change::End(End::Acceptance { id, reason, .. }) => {
                others.insert(id.0, *reason);
            }
            Change::End(End::Achievement { id, reason, .. }) => {
                others.insert(id.0, *reason);
            }
            Change::End(End::Grant { id, reason, .. }) => {
                others.insert(id.0, *reason);
            }
            Change::End(End::Permit { id, reason, .. }) => {
                others.insert(id.0, *reason);
            }
            Change::Text(own) if own.field == Field::Reference => {}
            Change::Text(own) => {
                assert_eq!((own.field, &own.audience), (Field::Reason, &None));
                texts.push((own.of, own.body.clone()));
            }
            Change::Event(own) => {
                assert_eq!(own.version, version_of(&world.objects[&own.obj]));
                let reason = own.reason.map(|id| body(world, id));
                told.push((own.obj, own.kind, own.from.clone(), own.to.clone(), reason));
            }
            Change::Add(Fixed::Proxy(own)) => panic!("{own:?}"),
            _ => {}
        }
    }
    let mut expected = vec![];
    for item in &review.items {
        let own = &old.proxies[&item.record].0;
        let id = reasons.remove(&item.record).unwrap();
        assert_eq!(id.map(|id| body(world, id)), says(item));
        let undoes = undone.iter().any(|last| last.0.id == own.id);
        if let Some(row) = own.record.filter(|row| undoes && now.ended.contains(row)) {
            assert_eq!(others.remove(&row).unwrap(), id);
        }
        // 受入の理由は、報告に書く
        let of = match own.decision {
            Decision::Accept if undoes => {
                let row = &old.acceptances[&AcceptanceId(own.record.unwrap())].0;
                row.report.into()
            }
            _ => own.obj,
        };
        expected.extend(says(item).map(|text| (of, text)));
    }
    assert!(reasons.is_empty() && others.is_empty());
    texts.sort();
    expected.sort();
    assert_eq!(texts, expected);
    let sorted = |mut all: Vec<Told>| {
        all.sort_by_key(|own| (own.0, std::format!("{own:?}")));
        all
    };
    assert_eq!(sorted(told), sorted(now.told), "{review:?}");

    // 渡した順に対象を返し、その後に、一緒に変わった、読めるものを返す
    let mut items: Vec<Obj> = vec![];
    for obj in review.items.iter().map(obj_of) {
        if !items.contains(&obj) {
            items.push(obj);
        }
    }
    let got: Vec<Obj> = outcome.items.iter().map(|own| own.obj).collect();
    assert_eq!(got[..items.len()], items[..]);
    let shows = now.changed.iter().filter(|obj| shown(old, **obj, reader));
    let got: BTreeSet<Obj> = got.into_iter().collect();
    assert_eq!(got, shows.copied().collect());
    assert_eq!(outcome.items.len(), got.len());

    let users = undone.iter().flat_map(|own| users(old, own.0));
    let users: BTreeSet<_> = users.filter(|own| shown(old, own.0, reader)).collect();
    let warned: BTreeSet<_> = outcome
        .warnings
        .iter()
        .map(|own| own.obj.unwrap())
        .collect();
    assert_eq!((&warned, outcome.warnings.len()), (&users, users.len()));
    let code = |own: &Warning| own.code == WarningCode::UsedBy;
    assert!(outcome.warnings.iter().all(code));

    for item in &review.items {
        let own = &old.proxies[&item.record].0;
        let name = match (item.action, undone.iter().any(|last| last.0.id == own.id)) {
            (ReviewAction::Confirm, _) => "代理の記録を認める".into(),
            (_, false) => "代理の記録に認めない印だけを付ける".into(),
            (_, true) => std::format!("{}の{}を取り消す", own.obj.kind.name(), own.decision.name()),
        };
        seen.insert(name);
    }
    seen.extend((!users.is_empty()).then(|| "取り消した判断を使っている相手がいる".into()));
    let below = now.objects.iter().filter(|(obj, own)| {
        let direct = undone.iter().any(|last| last.0.obj == **obj);
        !direct && obj.kind == Kind::Task && **own != old.objects[*obj]
    });
    seen.extend((below.count() > 0).then(|| "依頼と一緒に下も中止する".into()));
}

/// 判断した人と違う人が残した記録は、一つの操作に一つ以上あり、確かめた結果は、その本人だけが残す（WMH-25）。
pub fn check_kept(world: &World, old: &World, outcome: &Outcome) {
    let act = outcome.act;
    let added = world
        .proxies
        .iter()
        .filter(|own| !old.proxies.contains_key(own.0));
    let added: Vec<_> = added.map(|own| own.1).collect();
    assert!(added.iter().all(|own| own.0.act == act && own.1.is_none()));
    let proxied = act.by != act.decided_by && !outcome.changes.is_empty();
    assert_eq!(!added.is_empty(), proxied, "{outcome:?}");
    assert!(!proxied || act.source.is_some());
    for (id, (own, result)) in &old.proxies {
        let (now, new) = &world.proxies[id];
        assert_eq!(now, own);
        if new != result {
            assert_eq!(*result, None);
            assert_eq!(
                (act.by, act.decided_by),
                (own.act.decided_by, own.act.decided_by)
            );
        }
    }
}

// ---- 場面 ----

fn cancel(record: ProxyId) -> ReviewItem {
    ReviewItem {
        record,
        action: ReviewAction::Cancel,
        reason: Some("まだ決めていない".into()),
    }
}

fn confirm(record: ProxyId) -> ReviewItem {
    ReviewItem {
        record,
        action: ReviewAction::Confirm,
        reason: None,
    }
}

fn reviewing(items: &[ReviewItem]) -> Op {
    Op::Review(ProxyReview {
        items: items.into(),
    })
}

/// 最後に残した代理の記録。
fn last(world: &World) -> ProxyId {
    *world.proxies.last_key_value().unwrap().0
}

/// 代理で操作し、その記録を返す。
fn told(world: &mut World, op: &Op) -> ProxyId {
    let [person, lead] = [0, 2].map(|at| world.actors[at]);
    world.run(&proxy(lead, person), op);
    last(world)
}

fn ask_ready(parent: Option<TaskId>, person: ActorId) -> TaskAdd {
    TaskAdd {
        title: "題".into(),
        fields: TaskFields {
            purpose: Some("a".into()),
            conditions: Some(vec!["a".into()]),
            ..TaskFields::default()
        },
        requester: Some(person),
        parent,
        ready: true,
        ..TaskAdd::default()
    }
}

fn state_of(world: &World, id: TaskId) -> TaskState {
    task(world, id).now.state
}

/// 例の `review.confirm`、`review.cancel` の返す形。
#[test]
fn answers_look_like_the_examples() {
    let (world, [person, _, lead, ..]) = {
        let world = World::with_nodes();
        let who = [0, 1, 2, 3, 4].map(|at| world.actors[at]);
        (world, who)
    };
    let mut world = world;
    let question = world.put_question(lead, person, &[]);
    let conclude = QuestionConclude {
        items: vec![ConcludeItem {
            question,
            expect: Some(Rev(1)),
            answer: ConclusionInput {
                text: Some("答え".into()),
                ..ConclusionInput::default()
            },
            for_old_target: false,
        }],
    };
    let record = told(&mut world, &Op::QuestionConclude(conclude));
    for (item, expected) in [
        (confirm(record), ("resolved", 1, 3)),
        (cancel(record), ("open", 2, 3)),
    ] {
        let mut world = world.clone();
        let outcome = world.run(&by(person), &reviewing(&[item]));
        let [own] = outcome.items[..] else { panic!() };
        let version = own.version.unwrap().number();
        assert_eq!((own.state.name(), version, own.rev.0), expected);
        assert_eq!((own.obj, own.made), (question.into(), false));
        assert_eq!(outcome.warnings, []);
        // 一度だけ確かめられる
        for item in [confirm(record), cancel(record)] {
            let got = refused(world.decide(&by(person), &reviewing(&[item])));
            assert_eq!(
                (got.reason, got.rule()),
                (Reason::AlreadyReviewed, Some(25))
            );
        }
    }
}

/// WMH-25：確かめられるのは、判断したとされた本人だけ。代理でも、管理者でも、記録した人でもできない。
#[test]
fn wmh_25_only_the_person_reviews() {
    let mut world = World::with_nodes();
    let [admin, other, lead, automation, worker] = [0, 1, 2, 3, 4].map(|at| world.actors[at]);
    let id = world.put_doc(other);
    let give = rights::give(Node::Doc(id), Power::Right(Right::Manage), worker);
    world.run(&proxy(lead, other), &Op::GrantGive(give));
    let op = reviewing(&[confirm(last(&world))]);
    assert!(world.decide(&by(other), &op).is_ok());
    let got = refused(world.decide(&by(admin), &op));
    assert_eq!(
        (got.reason, got.code()),
        (Reason::NotJudge, Code::NotPermitted)
    );
    for request in [by(lead), by(automation), by(worker), proxy(lead, other)] {
        let got = refused(world.decide(&request, &op));
        assert_eq!(
            (got.reason, got.code()),
            (Reason::NeedsPerson, Code::NeedsPerson)
        );
    }
    // 今の権利は問わない。引き取られた後でも、認めないとできる
    let take = GrantTakeOver {
        on: Node::Doc(id),
        expect: None,
    };
    world.run(&by(admin), &Op::GrantTakeOver(take));
    world.run(&by(other), &reviewing(&[cancel(last(&world))]));
    assert_eq!(world.grants(Node::Doc(id)).unwrap(), []);
}

/// WMH-17：対象を送れない相手には、送れないことだけを返す。一覧には、数だけを示す。
#[test]
fn wmh_17_a_withheld_target_is_not_reviewed() {
    let mut world = World::with_proxies();
    let person = world.actors[0];
    let codex = Reader::Ai(provider("codex"));
    let mut request = by(person);
    request.given.reader_arg = Some(codex.clone());
    let all: Vec<Proxy> = world.proxies.values().map(|own| own.0.clone()).collect();
    let hidden = |own: &&Proxy| !shown(&world, own.obj, &codex);
    let hidden: Vec<Proxy> = all.iter().filter(hidden).cloned().collect();
    assert!(!hidden.is_empty() && hidden.len() < all.len());
    for own in &hidden {
        let got = refused(world.decide(&request, &reviewing(&[confirm(own.id)])));
        assert_eq!(
            (got.reason, got.refs),
            (Reason::Withheld, vec![(own.obj, None)])
        );
    }
    let got = unreviewed(&world, &codex, person).unwrap();
    assert_eq!(
        (got.shown.len(), got.withheld),
        (all.len() - hidden.len(), hidden.len())
    );
    assert!(got.shown.iter().all(|own| !hidden.contains(own)));
    let human = unreviewed(&world, &Reader::Human, person).unwrap();
    assert_eq!((human.shown, human.withheld), (all.clone(), 0));
    // 確かめた記録と、ほかの人の分は、出ない
    let first = all[0].id;
    world.run(&by(person), &reviewing(&[confirm(first)]));
    let left = unreviewed(&world, &Reader::Human, person).unwrap().shown;
    assert_eq!(left, all[1..]);
    let other = unreviewed(&world, &Reader::Human, world.actors[1]).unwrap();
    assert_eq!(other, Unreviewed::default());
}

/// 6章の表：依頼と中止。依頼を取り消すと中止し、中止を取り消すと元に戻る。もう今の状態でなければ、印だけを付ける。
#[test]
fn a_request_and_a_cancellation_are_undone() {
    let mut world = World::with_nodes();
    let person = world.actors[0];
    let record = told(&mut world, &Op::TaskAdd(ask_ready(None, person)));
    let Some(Node::Task(id)) = world.nodes.last().copied() else {
        panic!()
    };
    let turn = |reason: &str| TaskCancel {
        task: id,
        expect: None,
        reason: reason.into(),
        keep: vec![],
        end_runs: false,
    };
    let reopen = Op::TaskReopen(TaskReopen {
        task: id,
        expect: None,
        reason: "理由".into(),
        detach: false,
    });
    let ready = Op::TaskReady(TaskStep {
        task: id,
        expect: None,
    });
    let mut undo = world.clone();
    undo.run(&by(person), &reviewing(&[cancel(record)]));
    assert_eq!(state_of(&undo, id), TaskState::Cancelled);

    // 中止した後は、前の依頼は、もう今の状態でない。理由も省ける
    let cancelled = told(&mut world, &Op::TaskCancel(turn("理由")));
    let bare = ReviewItem {
        reason: None,
        ..cancel(record)
    };
    let mut marked = world.clone();
    let outcome = marked.run(&by(person), &reviewing(core::slice::from_ref(&bare)));
    assert_eq!(state_of(&marked, id), TaskState::Cancelled);
    assert_eq!(outcome.items[0].rev, Rev(3));
    let mut undo = world.clone();
    undo.run(&by(person), &reviewing(&[cancel(cancelled)]));
    assert_eq!(state_of(&undo, id), TaskState::Draft);

    // 本人が依頼し直した後は、前の依頼も中止も、状態を変えない
    world.run(&by(person), &reopen);
    world.run(&by(person), &ready);
    let outcome = world.run(&by(person), &reviewing(&[bare, cancel(cancelled)]));
    assert_eq!(state_of(&world, id), TaskState::Ready);
    assert_eq!(outcome.items.len(), 1);

    // Goalも同じ。中止から戻した後は、前の開始は戻らない
    let add = goals::candidate(person);
    world.run(&by(person), &Op::GoalAdd(add));
    let Some(Node::Goal(goal)) = world.nodes.last().copied() else {
        panic!()
    };
    let started = told(&mut world, &goals::start_goal(goal));
    let turn = |reason: &str| GoalTurn {
        goal,
        expect: None,
        reason: reason.into(),
    };
    let state = |world: &World| goals::goal(world, goal).now.state;
    let mut undo = world.clone();
    undo.run(&by(person), &reviewing(&[cancel(started)]));
    assert_eq!(state(&undo), GoalState::Abandoned);
    let abandoned = told(&mut world, &Op::GoalAbandon(turn("理由")));
    let mut undo = world.clone();
    undo.run(&by(person), &reviewing(&[cancel(abandoned)]));
    assert_eq!(state(&undo), GoalState::Active);
    world.run(&by(person), &Op::GoalReopen(turn("理由")));
    world.run(
        &by(person),
        &reviewing(&[cancel(started), cancel(abandoned)]),
    );
    assert_eq!(state(&world), GoalState::Active);
}

/// WMH-18：まだ有効な判断を取り消すときは、理由が要る。
#[test]
fn an_undone_judgement_needs_a_reason() {
    let mut world = World::with_proxies();
    let person = world.actors[0];
    let mut request = by(person);
    request.given.reader_arg = Some(Reader::Human);
    let mut counts = [0; 2];
    for (id, (own, _)) in world.proxies.clone() {
        for reason in [None, Some(" ".to_string())] {
            let item = ReviewItem {
                reason,
                ..cancel(id)
            };
            let got = world.decide(&request, &reviewing(&[item]));
            let live = stands(&world, &own);
            counts[usize::from(live)] += 1;
            match (live, got) {
                (true, Err(Stop::Reject(got))) => {
                    let expected = (Reason::Missing(Input::Reason), Code::InvalidInput);
                    assert_eq!((got.reason, got.code()), expected, "{own:?}");
                }
                // もう今の状態でない判断と、直してもらう判断は、省ける
                (false, Ok(outcome)) => assert_eq!(outcome.warnings, []),
                (_, other) => panic!("{own:?} {other:?}"),
            }
        }
    }
    assert!(counts.iter().all(|count| *count > 10), "{counts:?}");
}

/// 6章：まとめて取り消しても、渡した順で結果が変わらない。
#[test]
fn the_order_of_items_changes_nothing() {
    let world = World::with_proxies();
    let person = world.actors[0];
    let mut request = by(person);
    request.given.reader_arg = Some(Reader::Human);
    let live = world.proxies.values().filter(|own| stands(&world, &own.0));
    let live: Vec<ProxyId> = live.map(|own| own.0.id).collect();
    let mut passed = 0;
    for a in &live {
        for b in live.iter().filter(|b| *b != a) {
            let got = [[*a, *b], [*b, *a]].map(|pair| {
                let mut world = world.clone();
                let op = reviewing(&pair.map(cancel));
                match world.decide(&request, &op) {
                    Ok(outcome) => {
                        world.apply(&outcome);
                        Ok(world.objects)
                    }
                    Err(Stop::Reject(own)) => Err(own),
                    Err(stop) => panic!("{stop:?}"),
                }
            });
            passed += usize::from(got[0].is_ok());
            assert_eq!(got[0], got[1], "{a:?} {b:?}");
        }
    }
    assert!(passed > 100, "{passed}");
}

/// WMH-3、4：受入の取り消しは、受入待ちに戻す。親が完了のままなら断り、親と一緒なら通す。使い始めた相手を知らせる。
#[test]
fn wmh_3_4_a_proxied_acceptance_goes_back_to_review() {
    let mut world = World::with_proxies();
    let person = world.actors[0];
    let accepts = world.proxies.values().map(|own| own.0.clone());
    let mut accepts = accepts.filter(|own| own.decision == Decision::Accept);
    let [low, top] = [0; 2].map(|_| accepts.next().unwrap());
    let [child, parent] = [&low, &top].map(|own| TaskId(own.obj.id));
    assert_eq!(task(&world, child).now.parent, Some(parent));
    let got = refused(world.decide(&by(person), &reviewing(&[cancel(low.id)])));
    assert_eq!(
        (got.reason, got.refs),
        (Reason::WrongState, vec![(parent.into(), None)])
    );
    let both = [cancel(low.id), cancel(top.id)];
    let outcome = world.run(&by(person), &reviewing(&both));
    assert_eq!(
        [child, parent].map(|id| state_of(&world, id)),
        [TaskState::InReview; 2]
    );
    let used: Vec<_> = outcome.warnings.iter().map(|own| own.code).collect();
    assert_eq!(used, [WarningCode::UsedBy]);
    // 今度は本人が、同じ報告を受け入れられる
    for id in [child, parent] {
        let accept = accept::accept(&world, id);
        world.run(&by(person), &Op::TaskAccept(accept));
    }
}

/// 前の代理の判断を認めなくても、その後に本人が行った判断は、そのまま残る。
#[test]
fn a_later_judgement_is_not_undone() {
    let world = World::with_proxies();
    let [person, _, _, _, worker] = [0, 1, 2, 3, 4].map(|at| world.actors[at]);
    let of = |decision, kind, at: usize| {
        let all = world.proxies.values().map(|own| own.0.clone());
        let mut all = all.filter(|own| own.decision == decision && own.obj.kind == kind);
        all.nth(at).unwrap()
    };
    let mut request = by(person);
    request.given.reader_arg = Some(Reader::Human);
    // 本人がやり直した後に、前の代理の記録を取り消しても、変わるのは更新番号だけ
    let stays = |mut world: World, own: &Proxy| {
        let mut expected = world.objects.clone();
        expected.get_mut(&own.obj).unwrap().rev_mut().0 += 1;
        world.run(&request, &reviewing(&[cancel(own.id)]));
        assert_eq!(world.objects, expected, "{own:?}");
    };
    let rev = |world: &World, obj: Obj| Some(world.objects[&obj].rev());

    // 受入：訂正し、もう一度報告し、本人が受け入れる
    let own = of(Decision::Accept, Kind::Task, 1);
    let mut world_of = world.clone();
    let id = TaskId(own.obj.id);
    let correct = TaskCorrect {
        task: id,
        expect: None,
        reason: "理由".into(),
    };
    world_of.run(&request, &Op::TaskCorrect(correct));
    let report = runs::told(Reported::Task(id, None), Ending::Succeeded);
    world_of.run(&by(worker), &Op::RunReport(report));
    let accept = accept::accept(&world_of, id);
    world_of.run(&request, &Op::TaskAccept(accept));
    assert_eq!(state_of(&world_of, id), TaskState::Done);
    stays(world_of, &own);

    // 達成
    let own = of(Decision::Achieve, Kind::Goal, 1);
    let mut world_of = world.clone();
    let turn = |reason: &str| GoalTurn {
        goal: GoalId(own.obj.id),
        expect: None,
        reason: reason.into(),
    };
    world_of.run(&request, &Op::GoalReopen(turn("理由")));
    let achieve = GoalAchieve {
        goal: GoalId(own.obj.id),
        expect: rev(&world_of, own.obj),
        note: None,
    };
    world_of.run(&request, &Op::GoalAchieve(achieve));
    stays(world_of, &own);

    // 確定：再開し、本人が確定し直す
    let own = of(Decision::Conclude, Kind::Question, 0);
    let mut world_of = world.clone();
    let reopen = QuestionTurn {
        question: QuestionId(own.obj.id),
        expect: None,
        reason: "理由".into(),
    };
    world_of.run(&request, &Op::QuestionReopen(reopen));
    let conclude = QuestionConclude {
        items: vec![ConcludeItem {
            question: QuestionId(own.obj.id),
            expect: rev(&world_of, own.obj),
            answer: ConclusionInput {
                text: Some("本人の答え".into()),
                ..ConclusionInput::default()
            },
            for_old_target: false,
        }],
    };
    world_of.run(&request, &Op::QuestionConclude(conclude));
    stays(world_of, &own);

    // 中止：戻してから、本人が中止し直す
    let own = of(Decision::Cancel, Kind::Task, 1);
    let mut world_of = world.clone();
    let id = TaskId(own.obj.id);
    let reopen = TaskReopen {
        task: id,
        expect: None,
        reason: "理由".into(),
        detach: false,
    };
    world_of.run(&request, &Op::TaskReopen(reopen));
    let again = TaskCancel {
        task: id,
        expect: None,
        reason: "理由".into(),
        keep: vec![],
        end_runs: false,
    };
    world_of.run(&request, &Op::TaskCancel(again));
    stays(world_of, &own);

    // 権利：もう取り消してある
    let own = of(Decision::Grant, Kind::Task, 0);
    let mut world_of = world.clone();
    let revoke = GrantRevoke {
        grant: own.record.unwrap(),
        expect: None,
        reason: None,
    };
    world_of.run(&request, &Op::GrantRevoke(revoke));
    stays(world_of, &own);

    // 担当を外して依頼待ちに戻っても、依頼した操作は変わらない
    let own = of(Decision::Ready, Kind::Task, 2);
    let mut world_of = world.clone();
    let id = TaskId(own.obj.id);
    let take = TaskStep {
        task: id,
        expect: None,
    };
    world_of.run(&by(worker), &Op::TaskTake(take));
    let edit = TaskEdit {
        assignee: Some(None),
        ..edit(id)
    };
    world_of.run(&request, &Op::TaskEdit(edit));
    assert_eq!(state_of(&world_of, id), TaskState::Ready);
    world_of.run(&request, &reviewing(&[cancel(own.id)]));
    assert_eq!(state_of(&world_of, id), TaskState::Cancelled);
}

/// WMH-17：受け入れた報告だけが送れないときは、受入の取り消しを断る。同じ相手が二つの受入を使っていても、
/// 知らせるのは一度だけ。
#[test]
fn wmh_17_an_unseen_report_keeps_its_acceptance() {
    let mut world = World::with_proxies();
    let [person, worker] = [0, 4].map(|at| world.actors[at]);
    let accepts = world.proxies.values().map(|own| own.0.clone());
    let accepts = accepts.filter(|own| own.decision == Decision::Accept);
    let own: Vec<Proxy> = accepts.collect();
    let [one, other] = [&own[1], &own[3]];
    let row = world.acceptances[&AcceptanceId(one.record.unwrap())]
        .0
        .clone();
    let mut hidden = world.clone();
    let object = hidden.objects.get_mut(&row.report.into()).unwrap();
    object.audience_mut().unwrap().ai = deny("codex");
    let mut codex = by(person);
    codex.given.reader_arg = Some(Reader::Ai(provider("codex")));
    let op = reviewing(&[cancel(one.id)]);
    assert!(world.decide(&codex, &op).is_ok());
    let got = refused(hidden.decide(&codex, &op));
    let about = vec![(row.report.into(), None)];
    assert_eq!((got.reason, got.refs), (Reason::Withheld, about));

    let user = world.put_fixed_task(person, Some(worker), TaskState::InProgress);
    for own in [one, other] {
        world.put_dependency(user, TaskId(own.obj.id), false);
    }
    world.put_running(user, worker);
    let both = reviewing(&[cancel(one.id), cancel(other.id)]);
    let outcome = world.run(&by(person), &both);
    let warned: Vec<_> = outcome.warnings.iter().map(|own| own.obj).collect();
    assert_eq!(warned, [Some((user.into(), None))]);
}

/// WMH-2：動いている実行があれば、依頼の取り消しは断る。先に終わらせる。
#[test]
fn wmh_2_a_request_with_a_running_run_is_kept() {
    let mut world = World::with_proxies();
    let person = world.actors[0];
    let proxies: Vec<Proxy> = world.proxies.values().map(|own| own.0.clone()).collect();
    let busy = proxies.iter().filter(|own| {
        let id = TaskId(own.obj.id);
        own.decision == Decision::Ready && own.obj.kind == Kind::Task && {
            world.running(id).unwrap().is_some()
        }
    });
    let busy: Vec<_> = busy.collect();
    assert!(!busy.is_empty());
    for own in busy {
        let got = refused(world.decide(&by(person), &reviewing(&[cancel(own.id)])));
        assert_eq!(got.reason, Reason::RunsLeft);
        assert!(
            world
                .decide(&by(person), &reviewing(&[confirm(own.id)]))
                .is_ok()
        );
    }
}

/// 形の合わない指定と、ない記録。まとめたときは、断った記録の対象を先頭に示す。
#[test]
fn unfit_reviews_are_refused() {
    let mut world = World::with_proxies();
    let person = world.actors[0];
    let first = *world.proxies.first_key_value().unwrap().0;
    let nothing = ProxyId(Ulid::from_bits(5));
    for (items, reason) in [
        (vec![], Reason::Missing(Input::Items)),
        (
            vec![confirm(first), cancel(first)],
            Reason::Unfit(Input::Items),
        ),
        (vec![confirm(first), confirm(nothing)], Reason::NotFound),
    ] {
        let got = refused(world.decide(&by(person), &reviewing(&items)));
        assert_eq!(got.reason, reason);
    }
    assert_eq!(world.proxies[&first].1, None);
}

/// 6章：認めない印だけを付けた結び付きは、案内した操作で戻せる。
#[test]
fn remedies_restore_links() {
    scenes::links_are_restored(&mut World::team());
}

/// 6章：依存と待つ理由は、案内した操作で戻せる。
#[test]
fn remedies_restore_waiting() {
    scenes::waiting_is_restored(&mut World::team());
}

/// 6章：直した内容、担当、公開範囲、権利は、案内した操作で戻せる。
#[test]
fn remedies_restore_edits() {
    scenes::edits_are_restored(&mut World::team());
}

/// 6章：状態を移した判断は、案内した操作で直せる。
#[test]
fn remedies_restore_turns() {
    scenes::turns_are_restored(&mut World::team());
}

/// WMH-17：どの記録で断るかから、送れないTaskが上にいくつあるかは分からない。
#[test]
fn wmh_17_unseen_parents_do_not_change_the_order() {
    scenes::unseen_parents_do_not_change_the_order(&mut World::team());
}

/// 誤りが二つ以上あっても、渡した順をどう変えても、断る理由、記号、参照は同じ。
#[test]
fn any_order_is_refused_alike() {
    scenes::any_order_is_refused_alike(&mut World::team());
}

/// WMH-25：まとめて確かめても、結果と理由は、記録ごとのものが残る。
#[test]
fn wmh_25_each_record_keeps_its_own_reason() {
    let world = World::with_proxies();
    let mut request = by(world.actors[0]);
    request.given.reader_arg = Some(Reader::Human);
    let items = |keep: &dyn Fn(&Proxy) -> bool| {
        let own = world.proxies.values().map(|own| &own.0);
        let own = own.enumerate().map(|(at, own)| ReviewItem {
            record: own.id,
            action: match keep(own) {
                true => ReviewAction::Cancel,
                false => ReviewAction::Confirm,
            },
            reason: Some(std::format!("理由{at}")),
        });
        own.collect::<Vec<_>>()
    };
    // 上の依頼を取り消すと、下の受入は取り消せないので、依頼は認める
    let all = [
        items(&|own| own.decision != Decision::Ready),
        items(&|own| own.decision == Decision::Accept),
    ];
    for all in all {
        for reversed in [false, true] {
            let mut all = all.clone();
            if reversed {
                all.reverse();
            }
            let outcome = world.clone().run(&request, &reviewing(&all));
            scenes::check_reasons(&world, &all, &outcome);
        }
    }
}

/// 壊れた保存で、親子が循環していても、止まるだけで終わる。
#[test]
fn a_circle_of_parents_stops_the_review() {
    let mut world = World::with_nodes();
    let person = world.actors[0];
    let records = [0, 1].map(|_| told(&mut world, &Op::TaskAdd(ask_ready(None, person))));
    let [one, other] = records.map(|id| world.proxies[&id].0.obj);
    for (obj, parent) in [(one, other), (other, one)] {
        let Some(Object::Task(own)) = world.objects.get_mut(&obj) else {
            panic!()
        };
        own.now.parent = Some(TaskId(parent.id));
    }
    let got = world.decide(&by(person), &reviewing(&records.map(confirm)));
    assert_eq!(got, Err(Stop::Broken("上のTaskが循環している")));
}

/// 6章：もう戻してある結び付きと権利には、直す操作を案内しない。
#[test]
fn remedies_stop_when_restored() {
    scenes::remedies_stop_when_restored(&mut World::team());
}

/// 6章：後の判断で置き換わった判断には、直す操作を案内しない。
#[test]
fn remedies_stop_when_replaced() {
    scenes::remedies_stop_when_replaced(&mut World::team());
}

/// WMH-17：送れない相手の結び付きが戻してあるかは、直し方に表れない。
#[test]
fn wmh_17_remedies_tell_nothing_unseen() {
    scenes::remedies_tell_nothing_unseen(&mut World::team());
}
