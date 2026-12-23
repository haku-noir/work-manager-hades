//! 公開範囲を変える操作と、伝わり方の試験。
//!
//! 期待は、結び付きと元の関係の全体を行から先に求め、相手ごとの可否で計算する。規則の計算と
//! `View` の答えは使わない。

use std::{
    collections::{BTreeMap, BTreeSet},
    vec,
};

use super::{examples::*, flow::*, *};

// ---- 別の判定 ----

/// 送れるか。プロバイダの4つと、`external` の限られた相手、すべての相手。
type Bits = [bool; 6];

fn bits(value: &Audience) -> Bits {
    let [a, b, c, d] = ["claude", "codex", "other", "newcomer"].map(|to| allows(value, to));
    let limited = value.external != External::None;
    [a, b, c, d, limited, value.external == External::Public]
}

/// 行から求めた、上から下への組。
struct Pairs {
    linked: Vec<(Obj, Obj)>,
    derived: Vec<(Obj, Obj)>,
}

fn pairs(world: &World) -> Pairs {
    let (mut linked, mut derived) = (Vec::new(), Vec::new());
    linked.extend(
        world
            .project_links
            .iter()
            .map(|(up, low)| (Obj::from(*up), *low)),
    );
    linked.extend(
        world
            .task_goals
            .iter()
            .map(|(low, up)| (Obj::from(*up), Obj::from(*low))),
    );
    linked.extend(
        world
            .question_links
            .iter()
            .map(|(low, up)| (Obj::from(*up), Obj::from(*low))),
    );
    for (user, role, to) in world.refs.values() {
        if let (Role::DerivedFrom | Role::MadeFrom, Ref::Wmh(source, ..)) = (role, to) {
            derived.push((*source, *user));
        }
    }
    for object in world.objects.values() {
        match object {
            Object::Task(own) => {
                linked.extend(own.now.parent.map(|up| (Obj::from(up), Obj::from(own.id))));
            }
            Object::Report(own) => {
                derived.push((own.task.into(), own.id.into()));
                for made in &world.artifact_versions {
                    let listed = own.artifacts.contains(&(made.artifact, made.version));
                    if listed && made.made_by == Some(own.run) {
                        derived.push((own.id.into(), made.artifact.into()));
                    }
                }
            }
            _ => {}
        }
    }
    Pairs { linked, derived }
}

/// `from` から組をたどって着くもの。変わらなくなるまで、全部の組を見直す。
fn closure(from: &BTreeSet<Obj>, pairs: &[(Obj, Obj)]) -> BTreeSet<Obj> {
    let mut all = from.clone();
    loop {
        let next = pairs
            .iter()
            .filter(|(up, _)| all.contains(up))
            .map(|(_, low)| *low);
        let next: BTreeSet<_> = all.iter().copied().chain(next).collect();
        if next == all {
            return all;
        }
        all = next;
    }
}

fn audience(world: &World, obj: Obj) -> Option<&Audience> {
    world.objects[&obj].audience()
}

/// `turns` の対象を直接変えたとき、すべての対象があるはずの値になっているか。
///
/// `close` は、結んだ記録に新しい分を当てはめるか。`limit` は、結び付きを明記したときの、指定した値。
pub fn check_values(
    world: &World,
    old: &World,
    turns: &[(Obj, Audience)],
    close: bool,
    limit: Option<Bits>,
) {
    if turns.is_empty() {
        for obj in old.objects.keys() {
            assert_eq!(audience(world, *obj), audience(old, *obj));
        }
        return;
    }
    let pairs = pairs(old);
    let mut expected: BTreeMap<Obj, Bits> = BTreeMap::new();
    for obj in old.objects.keys() {
        expected.extend(audience(old, *obj).map(|own| (*obj, bits(own))));
    }
    for (root, after) in turns {
        let (before, after) = (bits(audience(old, *root).unwrap()), bits(after));
        let here = BTreeSet::from([*root]);
        let below = closure(&here, &pairs.linked);
        let closing = closure(if close { &below } else { &here }, &pairs.derived);
        let opening = closure(&below, &pairs.derived);
        for (obj, now) in &mut expected {
            for to in 0..6 {
                if before[to] && !after[to] && closing.contains(obj) {
                    now[to] = false;
                }
                if limit.is_some() && !before[to] && after[to] && opening.contains(obj) {
                    now[to] = true;
                }
            }
            // 限られた相手は、すべての相手に含まれる
            if after[4] || !before[4] {
                now[4] |= now[5];
            } else {
                now[5] &= now[4];
            }
        }
    }
    for (root, _) in turns {
        // 明記した結び付きには、もう送れなかった分も当てはめる
        let Some(limit) = limit else { break };
        for lower in closure(&BTreeSet::from([*root]), &pairs.linked) {
            let Some(own) = audience(old, lower).map(bits) else {
                continue;
            };
            let users = closure(&BTreeSet::from([lower]), &pairs.derived);
            for to in (0..6).filter(|to| !limit[*to] && lower != *root) {
                expected.get_mut(&lower).unwrap()[to] = false;
                for user in users.iter().filter(|_| own[to]) {
                    expected.get_mut(user).unwrap()[to] = false;
                }
            }
        }
    }
    for now in expected.values_mut() {
        now[5] &= now[4];
    }
    for (root, after) in turns {
        expected.insert(*root, bits(after));
    }
    for (obj, expected) in expected {
        assert_eq!(
            bits(audience(world, obj).unwrap()),
            expected,
            "{obj} {turns:?}"
        );
    }
}

/// 人が緩めた分。その相手に送れなくなるまで残る。
pub type Loosened = BTreeSet<(Obj, usize)>;

/// WMH-26：緩むのは人が `visibility` で緩めた分だけで、それを除けば、元より緩いものはない。
pub fn check_sources(world: &World, old: &World, op: &Op, loosened: &mut Loosened) {
    for obj in world.objects.keys() {
        let Some(now) = audience(world, *obj).map(bits) else {
            continue;
        };
        let before = old.objects.get(obj).and_then(Object::audience).map(bits);
        for to in 0..6 {
            if !now[to] {
                loosened.remove(&(*obj, to));
            } else if before.is_some_and(|before| !before[to]) {
                assert!(matches!(op, Op::Visibility(_)), "{obj} {op:?}");
                loosened.insert((*obj, to));
            }
        }
    }
    for (source, user) in pairs(world).derived {
        let [up, low] = [source, user].map(|obj| bits(audience(world, obj).unwrap()));
        for to in 0..6 {
            let looser = low[to] && !up[to];
            assert!(
                !looser || loosened.contains(&(user, to)),
                "{user} {source} {to}"
            );
        }
    }
}

/// 5章の表：公開範囲を厳しくできる人。
fn narrows(world: &World, who: ActorId, obj: Obj) -> bool {
    let of_task = |id: TaskId| match &world.objects[&id.into()] {
        Object::Task(own) => own.now.assignee == Some(who) || own.now.held.owner == who,
        other => panic!("{other:?}"),
    };
    let manages = |on| rights::holds(world, &world.handed, who, (on, Right::Manage, None), false);
    match &world.objects[&obj] {
        Object::Project(_) => is_admin(&world.actor(who)),
        Object::Goal(own) => manages(Node::Goal(own.id)),
        Object::Task(own) => manages(Node::Task(own.id)),
        Object::Doc(own) => manages(Node::Doc(own.id)),
        Object::Question(own) => own.now.held.requester == Some(who) || own.to == Some(who),
        Object::Report(own) => own.made.by == who || of_task(own.task),
        Object::Artifact(own) => {
            let made = world
                .artifact_versions
                .iter()
                .filter(|made| made.artifact == own.id);
            let runs = made.filter_map(|made| made.made_by);
            let mut tasks = runs.map(|run| match &world.objects[&run.into()] {
                Object::Run(own) => own.task,
                other => panic!("{other:?}"),
            });
            own.made.by == who || tasks.any(of_task)
        }
        other => panic!("{other:?}"),
    }
}

/// 通った `visibility` の、前と後を比べる。
pub fn check(
    world: &World,
    old: &World,
    request: &Request,
    change: &Visibility,
    outcome: &Outcome,
    seen: &mut BTreeSet<String>,
) {
    let act = outcome.act;
    let (by, judge) = (old.actor(act.by), old.actor(act.decided_by));
    assert_eq!(
        Some(act.by),
        request.given.actor_env.or(request.given.actor_arg)
    );
    assert_eq!(
        (by.now.state, judge.now.state),
        (Life::Active, Life::Active)
    );
    assert_ne!(judge.kind, ActorKind::Automation);
    let own = act.by == act.decided_by;
    let given = &request.given;
    let reader = given.reader_arg.as_ref().or(given.reader_env.as_ref());
    let reader = reader.unwrap_or(&Reader::AnyAi);

    let mut turns: Vec<(Obj, Audience)> = Vec::new();
    for (obj, expect) in &change.targets {
        // WMH-11、17
        assert!(expect.is_none_or(|rev| rev == old.objects[obj].rev()));
        let before = audience(old, *obj).unwrap();
        assert!(sends(before, reader));
        let ai = change.ai.clone().unwrap_or(before.ai.clone());
        let external = change.external.unwrap_or(before.external);
        if turns.iter().all(|(other, _)| other != obj) {
            turns.push((*obj, Audience { ai, external }));
        }
    }
    let person = judge.kind == ActorKind::Person;
    let close = change.linked.unwrap_or(person);
    let limit = (change.linked == Some(true)).then(|| {
        let value = Audience {
            ai: change.ai.clone().unwrap_or(open()),
            external: change.external.unwrap_or(External::Public),
        };
        bits(&value)
    });
    assert!(person || limit.is_none());
    check_values(world, old, &turns, close, limit);

    let targets: Vec<Obj> = turns.iter().map(|(obj, _)| *obj).collect();
    let untouched = targets
        .iter()
        .all(|obj| old.objects[obj] == world.objects[obj]);
    if limit.is_some_and(|limit| limit.contains(&false)) {
        // 下を厳しくし得るなら、相手を厳しくする権利が要る
        assert!(targets.iter().all(|obj| narrows(old, judge.id, *obj)));
    }
    let reason = outcome.changes.iter().find_map(|change| match change {
        Change::Text(text) if text.field == Field::Reason => Some(text),
        _ => None,
    });
    let mut events = Vec::new();
    let mut items = Vec::new();
    let (mut closed, mut opened, mut told) = (false, false, [false; 2]);
    for (obj, before) in &old.objects {
        let after = &world.objects[obj];
        let direct = targets.contains(obj);
        let (Some(from), Some(to)) = (before.audience(), after.audience()) else {
            assert_eq!(before, after);
            continue;
        };
        // WMH-13：変わるのは、公開範囲と更新番号だけ
        let mut expected = before.clone();
        *expected.audience_mut().unwrap() = to.clone();
        expected.rev_mut().0 += u32::from(from != to);
        assert_eq!(expected, *after);
        if (from != to || direct) && sends(from, reader) {
            items.push((*obj, after.rev()));
        }
        if from == to {
            continue;
        }
        let reason = reason.filter(|_| direct || untouched).map(|text| text.id);
        events.push((*obj, version_of(after), from.clone(), to.clone(), reason));
        let [closes, opens] = [within(from, to), within(to, from)].map(|same| !same);
        (closed, opened) = (closed || closes, opened || opens);
        told = [
            told[0] || (closes && !direct),
            told[1] || (opens && !direct),
        ];
        // 誰が変えてよいか。伝わって厳しくなる対象には、権利は要らない
        let narrow = narrows(old, judge.id, *obj);
        assert!(
            narrow || (!direct && !opens) || (!closes && is_admin(&judge)),
            "{obj}"
        );
        if opens {
            // WMH-26：人が本人として、読めるものだけを緩める
            assert!(own && person && sends(from, reader), "{obj}");
            // 一緒に緩めたものに、まだ送れないほかの元はない
            for (source, _) in pairs(old)
                .derived
                .iter()
                .filter(|(_, user)| user == obj && !direct)
            {
                let source = bits(audience(world, *source).unwrap());
                let news = (0..6).filter(|at| !bits(from)[*at] && bits(to)[*at]);
                assert!(news.into_iter().all(|at| source[at]), "{obj}");
            }
        }
    }
    let happened = outcome.changes.iter().filter_map(|change| match change {
        Change::Event(own) => {
            assert_eq!((own.kind, own.field), (EventKind::Visibility, None));
            let (Some(Value::Audience(from)), Some(Value::Audience(to))) = (&own.from, &own.to)
            else {
                panic!("{own:?}")
            };
            Some((own.obj, own.version, from.clone(), to.clone(), own.reason))
        }
        _ => None,
    });
    let mut happened: Vec<_> = happened.collect();
    happened.sort_by_key(|own| own.0);
    assert_eq!(happened, events);
    // 相手が先で、渡された順に並ぶ
    let returned: Vec<_> = outcome
        .items
        .iter()
        .map(|item| (item.obj, item.rev))
        .collect();
    assert!(
        returned
            .iter()
            .map(|own| own.0)
            .take(targets.len())
            .eq(targets.iter().copied())
    );
    assert!(outcome.items.iter().all(|item| !item.made));
    assert_eq!(
        returned.into_iter().collect::<BTreeSet<_>>(),
        items.into_iter().collect()
    );

    // WMH-25：代理なら、変わった相手ごとに、確かめを待つ記録が残る
    let proxies = outcome.changes.iter().filter_map(|change| match change {
        Change::Add(Fixed::Proxy(own)) => Some((own.obj, own.decision, own.record, own.act)),
        _ => None,
    });
    let noted = |obj: &&Obj| match untouched {
        true => **obj == targets[0] && !events.is_empty(),
        false => old.objects[*obj] != world.objects[*obj],
    };
    let changed = targets.iter().filter(noted);
    let expected = changed
        .filter(|_| !own)
        .map(|obj| (*obj, Decision::Audience, None, act));
    assert!(proxies.eq(expected));
    if let Some(text) = reason {
        assert_eq!(
            (Some(&text.body), text.of),
            (change.reason.as_ref(), targets[0])
        );
        let told = match &request.conversation {
            Conversation::Value(ai) if by.kind == ActorKind::Agent => Some(ai),
            _ => None,
        };
        // WMH-33
        let limits = |ai: &Ai| {
            let limit = Audience {
                ai: ai.clone(),
                external: External::Public,
            };
            within(text.audience.as_ref().unwrap(), &limit)
        };
        assert!(told.is_none_or(limits));
    }
    for (name, happened) in [
        ("閉じる", closed),
        ("開く", opened),
        ("混ざる", closed && opened),
        ("結び付きで閉じる", told[0] && close),
        ("結び付きで開く", told[1]),
        ("下だけを閉じる", closed && untouched),
        ("代理で閉じる", closed && !own),
    ] {
        seen.extend(happened.then(|| name.into()));
    }
}

// ---- 場面 ----

/// 管理者の人、もう一人の人、エージェント二人。
fn people() -> (World, [ActorId; 4]) {
    let mut world = World::new();
    let user = world.actors[0];
    for kind in [ActorKind::Person, ActorKind::Agent, ActorKind::Agent] {
        world.run(&by(user), &add_actor(kind, false));
    }
    let people = world.actors.clone().try_into().unwrap();
    (world, people)
}

fn change(obj: impl Into<Obj>, ai: Ai) -> Visibility {
    Visibility {
        targets: vec![(obj.into(), None)],
        ai: Some(ai),
        external: None,
        linked: None,
        reason: None,
    }
}

fn open() -> Ai {
    Ai::new(Permission::Allow, BTreeMap::new())
}

/// 人が、すべてを読める相手として行う。
fn sees_all(person: ActorId) -> Request {
    let mut request = by(person);
    request.given.reader_arg = Some(Reader::Human);
    request
}

fn is_denied(world: &World, obj: impl Into<Obj>, name: &str) -> bool {
    !allows(audience(world, obj.into()).unwrap(), name)
}

/// 上のTaskの下に、子のTask、問い、報告、成果物、報告を元にした文書がある。
struct Tree {
    goal: GoalId,
    task: TaskId,
    child: TaskId,
    question: QuestionId,
    report: ReportId,
    artifact: ArtifactId,
    old: ArtifactId,
    /// 報告を元にしたTaskと、その子。
    copy: TaskId,
    below_copy: TaskId,
}

fn tree(world: &mut World, owner: ActorId) -> Tree {
    let goal = world.put_goal(owner, &[]);
    let task = world.put_task(owner, None, &[goal]);
    let child = world.put_task(owner, Some(task), &[]);
    let question = world.put_question(owner, owner, &[Node::Task(child)]);
    let old = world.put_artifact(owner, &[], None);
    let (_, report, artifact) = world.put_report(child, owner, &[old]);
    let copy = world.put_task(owner, None, &[]);
    world.put_ref(copy.into(), Role::DerivedFrom, report.into());
    let below_copy = world.put_task(owner, Some(copy), &[]);
    Tree {
        goal,
        task,
        child,
        question,
        report,
        artifact,
        old,
        copy,
        below_copy,
    }
}

impl Tree {
    fn all(&self) -> [Obj; 9] {
        [
            self.goal.into(),
            self.task.into(),
            self.child.into(),
            self.question.into(),
            self.report.into(),
            self.artifact.into(),
            self.old.into(),
            self.copy.into(),
            self.below_copy.into(),
        ]
    }
}

/// WMH-32：人が厳しくすると、下のTask、問い、報告、成果物、元にした記録に伝わる。上のGoal、前から
/// あった成果物、元にした記録に結んだだけのものには、伝わらない。
#[test]
fn wmh_32_a_person_closes_what_is_below() {
    let expected = [false, true, true, true, true, true, false, true, false];
    for judged_by_proxy in [false, true] {
        let (mut world, [user, _, agent, _]) = people();
        let tree = tree(&mut world, user);
        let request = if judged_by_proxy {
            proxy(agent, user)
        } else {
            by(user)
        };
        world.run(&request, &Op::Visibility(change(tree.task, deny("codex"))));
        assert_eq!(
            tree.all().map(|obj| is_denied(&world, obj, "codex")),
            expected
        );
    }
}

/// WMH-32：`linked` を外した人と、エージェントの操作は、元にした記録にだけ伝わる。
#[test]
fn wmh_32_links_can_be_left_out() {
    let none = [false, true, false, false, false, false, false, false, false];
    let child = [false, false, true, false, true, true, false, true, false];
    for (by_agent, linked) in [(false, Some(false)), (true, None)] {
        let (mut world, [user, _, agent, _]) = people();
        let owner = if by_agent { agent } else { user };
        let tree = tree(&mut world, owner);
        for (task, expected) in [(tree.task, none), (tree.child, child)] {
            let mut world = world.clone();
            let op = Visibility {
                linked,
                ..change(task, deny("codex"))
            };
            world.run(&by(owner), &Op::Visibility(op));
            assert_eq!(
                tree.all().map(|obj| is_denied(&world, obj, "codex")),
                expected
            );
        }
    }
}

/// WMH-32：間の記録が先に送れなくなっていても、その先まで伝わる。人が緩めたほかの相手は変えない。
#[test]
fn wmh_32_a_closed_middle_does_not_stop_it() {
    let (mut world, [user, ..]) = people();
    let tree = tree(&mut world, user);
    let run = |world: &mut World, obj: Obj, ai| {
        let op = Visibility {
            linked: Some(false),
            ..change(obj, ai)
        };
        world.run(&sees_all(user), &Op::Visibility(op));
    };
    run(&mut world, tree.report.into(), deny("codex"));
    run(&mut world, tree.artifact.into(), deny("claude"));
    assert!(!is_denied(&world, tree.artifact, "codex"));
    run(&mut world, tree.child.into(), deny("codex"));
    assert!(
        is_denied(&world, tree.artifact, "codex") && is_denied(&world, tree.artifact, "claude")
    );
    // 同じ値をもう一度渡しても、人が緩めた分は戻らない
    run(&mut world, tree.artifact.into(), open());
    run(&mut world, tree.child.into(), deny("codex"));
    assert!(!is_denied(&world, tree.artifact, "codex"));
}

/// WMH-26：緩めるのは、初めはそのものだけ。`linked` を付けると、結んだ記録と元にした記録も緩める。
#[test]
fn wmh_26_a_person_opens_only_what_is_named() {
    let (mut world, [user, ..]) = people();
    let tree = tree(&mut world, user);
    world.run(&by(user), &Op::Visibility(change(tree.task, deny("codex"))));
    let only = [false, false, true, true, true, true, false, true, false];
    for (linked, expected) in [(None, only), (Some(false), only), (Some(true), [false; 9])] {
        let mut world = world.clone();
        let op = Visibility {
            linked,
            ..change(tree.task, open())
        };
        world.run(&sees_all(user), &Op::Visibility(op));
        assert_eq!(
            tree.all().map(|obj| is_denied(&world, obj, "codex")),
            expected
        );
    }
}

/// WMH-26：緩むプロバイダが一つでもあれば、権利を見る前に、本人の操作を求める。
#[test]
fn wmh_26_only_the_person_opens() {
    let (mut world, [user, other, agent, _]) = people();
    let task = world.put_task(agent, None, &[]);
    world.run(&by(agent), &Op::Visibility(change(task, deny("codex"))));
    let reads = |mut request: Request| {
        request.given.reader_env = Some(Reader::Ai(provider("claude")));
        request
    };
    for ai in [open(), deny("claude")] {
        for request in [reads(by(agent)), reads(proxy(agent, user))] {
            let reject = refused(world.decide(&request, &Op::Visibility(change(task, ai.clone()))));
            let expected = (Reason::NeedsPersonToLoosen, Code::NeedsPerson, Some(26));
            assert_eq!((reject.reason, reject.code(), reject.rule()), expected);
        }
    }
    // 二つの対象のうち、片方だけが緩むときも同じ
    let other_task = world.put_task(agent, None, &[]);
    let targets = vec![(other_task.into(), None), (task.into(), None)];
    let both = Op::Visibility(Visibility {
        targets,
        ..change(task, deny("claude"))
    });
    let reject = refused(world.decide(&reads(by(agent)), &both));
    assert_eq!(reject.reason, Reason::NeedsPersonToLoosen);
    // 管理者は緩められるが、権利がなければ、厳しくはできない
    for (person, ai, allowed) in [
        (user, open(), true),
        (user, deny("claude"), false),
        (other, open(), false),
    ] {
        let got = world.decide(&sees_all(person), &Op::Visibility(change(task, ai)));
        assert_eq!(got.is_ok(), allowed, "{got:?}");
        if !allowed {
            assert_eq!(refused(got).reason, Reason::NotEntrusted);
        }
    }
}

/// 厳しくなる分と緩む分が混ざれば、それぞれの規則で伝わる。
#[test]
fn a_mixed_change_is_split_by_provider() {
    let (mut world, [user, ..]) = people();
    let tree = tree(&mut world, user);
    world.run(&by(user), &Op::Visibility(change(tree.task, deny("codex"))));
    for (linked, codex, claude) in [
        (None, true, true),
        (Some(false), true, false),
        (Some(true), false, true),
    ] {
        let mut world = world.clone();
        let op = Visibility {
            linked,
            ..change(tree.task, deny("claude"))
        };
        world.run(&sees_all(user), &Op::Visibility(op));
        assert!(!is_denied(&world, tree.task, "codex") && is_denied(&world, tree.task, "claude"));
        let child = ["codex", "claude"].map(|name| is_denied(&world, tree.child, name));
        assert_eq!(child, [codex, claude], "{linked:?}");
    }
}

/// WMH-17、26：一緒に緩める対象に、緩められないものか、読めないものがあれば、全体を断る。
#[test]
fn wmh_26_one_that_cannot_open_stops_all() {
    let (mut world, [user, other, agent, _]) = people();
    let task = world.put_task(other, None, &[]);
    let child = world.put_task(agent, Some(task), &[]);
    let shut = Op::Visibility(change(task, deny("codex")));
    world.run(&by(other), &shut);
    let op = Op::Visibility(Visibility {
        linked: Some(true),
        ..change(task, open())
    });
    let reject = refused(world.decide(&sees_all(other), &op));
    assert_eq!(
        (reject.reason, reject.refs),
        (Reason::NotEntrusted, vec![(child.into(), None)])
    );
    assert!(world.decide(&sees_all(user), &op).is_ok());

    let shut = Ai::new(Permission::Deny, BTreeMap::new());
    let mut request = by(agent);
    request.given.reader_env = Some(Reader::Ai(provider("claude")));
    world.run(&request, &Op::Visibility(change(child, shut)));
    let mut request = by(user);
    request.given.reader_arg = Some(Reader::Ai(provider("claude")));
    let reject = refused(world.decide(&request, &op));
    assert_eq!(
        (reject.reason, reject.refs),
        (Reason::Withheld, vec![(child.into(), None)])
    );
}

/// 5章の表：対象の種類ごとに、厳しくできる人。
#[test]
fn who_may_close() {
    let (mut world, [user, other, agent, worker]) = people();
    let task = world.put_task(agent, None, &[]);
    let Some(Object::Task(own)) = world.objects.get_mut(&task.into()) else {
        panic!()
    };
    own.now.assignee = Some(other);
    let (_, report, artifact) = world.put_report(task, worker, &[]);
    let alone = world.put_artifact(worker, &[], None);
    let question = world.put_question(agent, other, &[]);
    let doc = world.put_doc(worker);
    world.run(&by(user), &Op::ProjectAdd(add_project()));
    let project = world.projects[0];
    let all = [user, other, agent, worker];
    for (obj, expected) in [
        (Obj::from(task), [false, false, true, false]),
        (report.into(), [false, true, true, true]),
        (artifact.into(), [false, true, true, true]),
        (alone.into(), [false, false, false, true]),
        (question.into(), [false, true, true, false]),
        (doc.into(), [false, false, false, true]),
        (project.into(), [true, false, false, false]),
    ] {
        let op = Op::Visibility(change(obj, deny("codex")));
        let got = all.map(|who| world.decide(&by(who), &op));
        assert_eq!(got.clone().map(|own| own.is_ok()), expected, "{obj}");
        for own in got.into_iter().filter(|own| own.is_err()) {
            assert_eq!(refused(own).reason, Reason::NotEntrusted);
        }
    }
    // 任された `manage` でも変えられる
    let manage = GrantGive {
        on: Node::Task(task),
        expect: None,
        power: Power::Right(Right::Manage),
        to: worker,
        may_delegate: false,
        on_behalf_of: None,
    };
    world.run(&by(agent), &Op::GrantGive(manage));
    let op = Op::Visibility(change(task, deny("codex")));
    assert!(world.decide(&by(worker), &op).is_ok());
}

/// WMH-17：送れない対象は、緩めるかや権利より先に断る。複数なら、どれかを示す。
#[test]
fn wmh_17_withheld_targets_come_first() {
    let (mut world, [user, _, agent, _]) = people();
    let [seen, secret] = [user; 2].map(|owner| world.put_task(owner, None, &[]));
    world.run(&by(user), &Op::Visibility(change(secret, deny("codex"))));
    let mut request = by(agent);
    request.given.reader_env = Some(Reader::Ai(provider("codex")));
    let one = Visibility {
        targets: vec![(secret.into(), Some(Rev(9)))],
        ..change(secret, open())
    };
    let two = Visibility {
        targets: vec![(seen.into(), None), (secret.into(), None)],
        ..one.clone()
    };
    for (op, refs) in [(one, vec![]), (two, vec![(secret.into(), None)])] {
        let reject = refused(world.decide(&request, &Op::Visibility(op)));
        assert_eq!((reject.reason, reject.refs), (Reason::Withheld, refs));
    }
}

/// 値を持たない対象、足りない項目を断る。変わらない指定は、何も残さない。
#[test]
fn unfit_changes_are_refused() {
    let (mut world, [user, ..]) = people();
    let task = world.put_task(user, None, &[]);
    let (run, ..) = world.put_report(task, user, &[]);
    let whole = change(task, open());
    for (op, reason) in [
        (change(run, open()), Reason::NoAudience),
        (change(user, open()), Reason::NoAudience),
        (
            Visibility {
                targets: vec![],
                ..whole.clone()
            },
            Reason::Missing(Input::Target),
        ),
        (
            Visibility {
                ai: None,
                ..whole.clone()
            },
            Reason::Missing(Input::Ai),
        ),
    ] {
        let reject = refused(world.decide(&by(user), &Op::Visibility(op)));
        assert_eq!((reject.reason, reject.code()), (reason, Code::InvalidInput));
    }
    let stale = Visibility {
        targets: vec![(task.into(), Some(Rev(7)))],
        ..change(task, deny("codex"))
    };
    let reject = refused(world.decide(&by(user), &Op::Visibility(stale)));
    assert_eq!(reject.reason, Reason::Changed { now: Rev(1) });
    let outcome = world.run(&by(user), &Op::Visibility(whole));
    assert_eq!((outcome.changes, outcome.items.len()), (vec![], 1));
}

/// WMH-33：理由の文章だけに、会話の値を合わせる。対象の値は、指定したとおりにする。
#[test]
fn wmh_33_a_reason_has_its_own_value() {
    let (mut world, [_, _, agent, _]) = people();
    let task = world.put_task(agent, None, &[]);
    let mut request = by(agent);
    request.conversation = Conversation::Value(deny("claude"));
    let op = Visibility {
        reason: Some("理由".into()),
        ..change(task, deny("codex"))
    };
    let outcome = world.run(&request, &Op::Visibility(op));
    let reason = outcome.changes.iter().find_map(|change| match change {
        Change::Text(text) => text.audience.clone(),
        _ => None,
    });
    assert_eq!(reason.unwrap().ai, deny("claude"));
    assert_eq!(audience(&world, task.into()).unwrap().ai, deny("codex"));
}

/// エージェントが自分の判断で変えるときは、結んだ記録に当てはめられない。人の判断の代理ならできる。
#[test]
fn only_a_person_reaches_the_links() {
    let (mut world, [user, _, agent, other]) = people();
    let tree = tree(&mut world, agent);
    let give = GrantGive {
        on: Node::Task(tree.task),
        expect: None,
        power: Power::Right(Right::Manage),
        to: user,
        may_delegate: false,
        on_behalf_of: None,
    };
    world.run(&by(agent), &Op::GrantGive(give));
    let op = |linked| {
        Op::Visibility(Visibility {
            linked: Some(linked),
            ..change(tree.task, deny("codex"))
        })
    };
    let reject = refused(world.decide(&by(agent), &op(true)));
    assert_eq!(reject.code(), Code::NeedsPerson);
    assert!(world.decide(&by(agent), &op(false)).is_ok());
    world.run(&proxy(other, user), &op(true));
    assert!(is_denied(&world, tree.child, "codex"));
}

/// 人が `linked` を明記すると、もう送れなかった分も、結んだ記録に当てはめる。省けば、新しい分だけ。
#[test]
fn an_explicit_link_reaches_what_was_already_closed() {
    let (mut world, [user, other, agent, _]) = people();
    let tree = tree(&mut world, user);
    // 下の対象を元にした記録は、下で新しく送れなくなった分だけを受け取る
    let copy = world.put_task(user, None, &[]);
    world.put_ref(copy.into(), Role::DerivedFrom, tree.child.into());
    let only = |obj: Obj| Visibility {
        linked: Some(false),
        ..change(obj, deny("codex"))
    };
    for obj in [Obj::from(tree.task), tree.question.into()] {
        world.run(&by(user), &Op::Visibility(only(obj)));
    }
    let quoted = world.put_task(user, None, &[]);
    world.put_ref(quoted.into(), Role::DerivedFrom, tree.question.into());
    let op = |linked| Visibility {
        linked,
        reason: Some("理由".into()),
        ..change(tree.task, deny("codex"))
    };
    let mut quiet = world.clone();
    let outcome = quiet.run(&sees_all(user), &Op::Visibility(op(None)));
    assert_eq!(outcome.changes, []);

    let mut request = proxy(agent, user);
    request.given.reader_env = Some(Reader::Ai(provider("claude")));
    let outcome = world.run(&request, &Op::Visibility(op(Some(true))));
    let closed = [
        tree.child.into(),
        tree.report.into(),
        tree.copy.into(),
        copy.into(),
    ];
    assert_eq!(
        closed.map(|obj: Obj| is_denied(&world, obj, "codex")),
        [true; 4]
    );
    assert!(!is_denied(&world, quoted, "codex"));
    // 相手そのものは変わらなくても、返し、代理の記録と理由を残す
    assert_eq!(
        (outcome.items[0].obj, outcome.items[0].rev),
        (tree.task.into(), Rev(2))
    );
    let (mut proxies, mut reasons) = (Vec::new(), 0);
    for change in &outcome.changes {
        match change {
            Change::Add(Fixed::Proxy(own)) => proxies.push(own.obj),
            Change::Event(own) => reasons += usize::from(own.reason.is_some()),
            _ => {}
        }
    }
    assert_eq!(proxies, [tree.task.into()]);
    assert!(reasons > 0);

    // 対象そのものが変わらなくても、下を厳しくするには、厳しくする権利が要る
    let theirs = world.put_task(other, None, &[]);
    world.put_task(other, Some(theirs), &[]);
    world.run(&by(other), &Op::Visibility(only(theirs.into())));
    let op = Visibility {
        linked: Some(true),
        ..change(theirs, deny("codex"))
    };
    let reject = refused(world.decide(&sees_all(user), &Op::Visibility(op.clone())));
    assert_eq!(reject.reason, Reason::NotEntrusted);
    assert!(world.decide(&sees_all(other), &Op::Visibility(op)).is_ok());
}

/// WMH-26：一緒に緩める記録に、まだ送れないほかの元があれば、全体を断る。そのものだけなら通す。
#[test]
fn wmh_26_another_closed_source_stops_the_opening() {
    let (mut world, [user, ..]) = people();
    let [root, secret, both] = [user; 3].map(|owner| world.put_task(owner, None, &[]));
    for source in [root, secret] {
        world.put_ref(both.into(), Role::DerivedFrom, source.into());
        world.run(
            &sees_all(user),
            &Op::Visibility(change(source, deny("codex"))),
        );
    }
    let open_all = |targets: &[TaskId]| {
        Op::Visibility(Visibility {
            targets: targets.iter().map(|id| ((*id).into(), None)).collect(),
            linked: Some(true),
            ..change(root, open())
        })
    };
    let reject = refused(world.decide(&sees_all(user), &open_all(&[root])));
    assert_eq!((reject.code(), reject.rule()), (Code::Blocked, Some(26)));
    assert_eq!(reject.refs, [(both.into(), None)]);
    // もう片方の元も一緒に緩めるか、そのものを指定すれば、通る
    for targets in [&[root, secret][..], &[both]] {
        let got = world.decide(&sees_all(user), &open_all(targets));
        assert!(got.is_ok(), "{got:?}");
    }
    // 元が送れるようになった後なら、通る
    let mut later = world.clone();
    later.run(&sees_all(user), &Op::Visibility(change(secret, open())));
    assert!(later.decide(&sees_all(user), &open_all(&[root])).is_ok());
    // ほかの製品の元は、今の値を確かめられない
    later.put_outside_ref(both.into(), "kbp:source/01QAP30VM0P3WHJWZ8S2GTZJ0Y@1");
    let reject = refused(later.decide(&sees_all(user), &open_all(&[root])));
    assert_eq!(reject.refs, [(both.into(), None)]);
}
