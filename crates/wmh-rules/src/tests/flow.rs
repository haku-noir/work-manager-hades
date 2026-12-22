//! 無作為の操作の列。どの操作の後も、守る決まりが成り立つことを確かめる。
//!
//! 期待は、規則の関数を使わずに書く。

use std::{collections::BTreeSet, format};

use proptest::{
    collection::vec as many,
    prelude::*,
    strategy::ValueTree,
    test_runner::{Config, RngAlgorithm, TestRng, TestRunner},
};

use super::*;

/// 一つの操作の元になる数の列。小さいほど、ありふれた操作になる。
pub type Dice = Vec<u8>;

pub fn dice() -> impl Strategy<Value = Dice> {
    many(any::<u8>(), 32)
}

pub fn config(cases: u32) -> Config {
    Config {
        cases,
        failure_persistence: None,
        ..Config::default()
    }
}

/// いつも同じ数の列。
pub fn fixed<S: Strategy>(strategy: S, count: usize) -> Vec<S::Value> {
    let rng = TestRng::deterministic_rng(RngAlgorithm::ChaCha);
    let mut runner = TestRunner::new_with_rng(config(1), rng);
    let mut one = || strategy.new_tree(&mut runner).unwrap().current();
    (0..count).map(|_| one()).collect()
}

/// 今の世界に合わせて、操作を組み立てる。
pub fn read(dice: &[u8], world: &World) -> (Request, Op) {
    let mut dice = dice.iter().map(|die| usize::from(*die));
    let mut roll = |sides: usize| dice.next().unwrap_or(0) % sides;
    // 半分は最初の管理者。たまに、いないActorやProjectを指す
    let nobody = Ulid::from_bits(5);
    let actor = |roll: &mut dyn FnMut(usize) -> usize| match roll(16) {
        15 => ActorId(nobody),
        0..8 => world.actors[0],
        _ => world.actors[roll(world.actors.len())],
    };
    let project = |roll: &mut dyn FnMut(usize) -> usize| match roll(16) {
        15 => ProjectId(nobody),
        _ => world.projects[roll(world.projects.len())],
    };
    let own = actor(&mut roll);
    // エージェントの多くは、最初の管理者の判断を代わりに記録する
    let agent = world.actors.contains(&own) && world.actor(own).kind == ActorKind::Agent;
    let decided_by = match roll(4) {
        0 => Some(actor(&mut roll)),
        1 => None,
        _ => agent.then_some(world.actors[0]),
    };
    let own = Some(own);
    let (actor_env, actor_arg) = match roll(8) {
        0..5 => (None, own),
        5 => (own, None),
        6 => (own, Some(actor(&mut roll))),
        _ => (None, own.filter(|_| roll(4) > 0)),
    };
    let ai = |name| Some(Reader::Ai(Provider::new(name)));
    let readers = [
        None,
        ai("claude"),
        ai("codex"),
        Some(Reader::Human),
        Some(Reader::AnyAi),
        Some(Reader::Index),
    ];
    let [reader_env, reader_arg] = match roll(8) {
        0..4 => [None, readers[roll(4)].clone()],
        4..7 => [readers[roll(6)].clone(), None],
        _ => [readers[roll(6)].clone(), readers[roll(6)].clone()],
    };
    let source = Ref::parse("git:9f1c2d3@1111aaaa:docs/list.md#sec=a");

    let request = Request {
        given: Given {
            actor_env,
            actor_arg,
            reader_env,
            reader_arg,
        },
        decided_by,
        channel: Channel::Cli,
        source: source.filter(|_| roll(5) > 0),
        at: Time(1),
        op: OpId(Ulid::from_bits(7)),
        conversation: match roll(8) {
            0..2 => Conversation::NotGiven,
            2..4 => Conversation::Value(deny("codex")),
            4..6 => Conversation::Value(deny("claude")),
            6 => Conversation::Value(Ai::open()),
            _ => Conversation::Unreadable,
        },
    };
    let expect = (roll(3) > 1).then(|| Rev(roll(3) as u32 + 1));
    let text = |at: usize| ["a", "b", "c", ""].get(at).map(|text| String::from(*text));
    let state = [None, None, Some(Life::Active), Some(Life::Retired)][roll(4)];
    let closed = Ai::new(Permission::Deny, Default::default());
    let given = Audience {
        ai: deny("other"),
        external: External::Public,
    };
    let op = match roll(8) {
        0..3 => Op::ProjectEdit(ProjectEdit {
            project: project(&mut roll),
            expect,
            title: text(roll(3)).filter(|_| roll(2) > 0),
            summary: text(roll(6)),
            parent: [None, Some(None), Some(Some(project(&mut roll)))][roll(3)],
            state,
        }),
        3..5 => Op::ProjectAdd(ProjectAdd {
            title: text(roll(20).min(3) ^ 3).unwrap(),
            summary: text(roll(6)),
            parent: (roll(2) > 0).then(|| project(&mut roll)),
            ai: [
                None,
                None,
                Some(deny("codex")),
                Some(deny("other")),
                Some(closed.clone()),
            ][roll(5)]
            .clone(),
            external: [None, Some(External::Limited), Some(External::Public)][roll(3)],
            derived_from: (0..roll(3))
                .map(|_| {
                    let audience = (roll(3) == 0).then(|| given.clone());
                    Origin {
                        audience,
                        ..from(project(&mut roll))
                    }
                })
                .collect(),
        }),
        5 => {
            let kinds = [ActorKind::Agent, ActorKind::Person, ActorKind::Automation];
            let name = text(if roll(20) == 1 { 3 } else { 0 }).unwrap();
            Op::ActorAdd(ActorAdd {
                name,
                kind: kinds[roll(3)],
                admin: roll(4) == 1,
            })
        }
        _ => Op::ActorEdit(ActorEdit {
            actor: actor(&mut roll),
            expect,
            name: text(roll(8)),
            admin: [None, Some(true), Some(false)][roll(3)],
            state,
        }),
    };
    (request, op)
}

fn allows(value: &Audience, provider: &str) -> bool {
    let own = value
        .ai
        .exceptions()
        .find(|(name, _)| name.as_str() == provider);
    own.map_or(value.ai.all(), |(_, own)| own) == Permission::Allow
}

/// 読む相手に送れるか。
fn sends(value: &Audience, reader: &Reader) -> bool {
    let mut providers = ["claude", "codex", "other", "newcomer"].iter();
    match reader {
        Reader::Human => true,
        Reader::Index => providers.any(|to| allows(value, to)),
        Reader::AnyAi => providers.all(|to| allows(value, to)),
        Reader::Ai(provider) => allows(value, provider.as_str()),
    }
}

/// `a` を送れる相手には、`b` も送れる。
fn within(a: &Audience, b: &Audience) -> bool {
    let providers = ["claude", "codex", "other", "newcomer"];
    providers.iter().all(|to| !allows(a, to) || allows(b, to)) && a.external <= b.external
}

fn is_admin(actor: &Actor) -> bool {
    actor.kind == ActorKind::Person && actor.now.admin && actor.now.state == Life::Active
}

struct Before {
    actors: Vec<Actor>,
    projects: Vec<Project>,
}

impl Before {
    fn new(world: &World) -> Self {
        let actors = world.actors.iter().map(|id| world.actor(*id)).collect();
        let projects = world.projects.iter().map(|id| world.project(*id)).collect();
        Self { actors, projects }
    }

    fn has(&self, obj: Obj) -> bool {
        let actors = self.actors.iter().map(|own| Obj::from(own.id));
        actors
            .chain(self.projects.iter().map(|own| own.id.into()))
            .any(|own| own == obj)
    }

    fn children(&self, id: ProjectId) -> BTreeSet<ProjectId> {
        let below = self
            .projects
            .iter()
            .filter(|own| own.now.parent == Some(id));
        below.map(|own| own.id).collect()
    }

    fn actor(&self, id: ActorId) -> &Actor {
        self.actors.iter().find(|own| own.id == id).unwrap()
    }
}

/// 通った操作の前と後を比べる。
fn check(world: &World, before: &Before, request: &Request, op: &Op, outcome: &Outcome) {
    let after = Before::new(world);
    let act = outcome.act;
    let (by, judge) = (before.actor(act.by), before.actor(act.decided_by));

    // WMH-24：管理者は人だけで、活動中の人が一人以上いる
    assert!(after.actors.iter().any(is_admin));
    assert!(
        after
            .actors
            .iter()
            .all(|own| !own.now.admin || own.kind == ActorKind::Person)
    );
    // WMH-5：親をたどると、必ず終わる
    for project in &after.projects {
        let (mut at, mut steps) = (project.now.parent, 0);
        while let Some(parent) = at {
            assert!(
                steps < after.projects.len(),
                "循環: {}",
                Obj::from(project.id)
            );
            (at, steps) = (world.project(parent).now.parent, steps + 1);
        }
    }

    // WMH-40：渡された人のまま、活動中の人が行う
    assert_eq!(
        Some(act.by),
        request.given.actor_env.or(request.given.actor_arg)
    );
    assert!(request.given.actor_env.is_none() || by.kind != ActorKind::Person);
    assert_eq!(
        (by.now.state, judge.now.state),
        (Life::Active, Life::Active)
    );

    // WMH-8、23：人の登録、Actorの変更、Projectの登録と変更は、管理者の判断だけ
    let open = matches!(op, Op::ActorAdd(add) if add.kind != ActorKind::Person);
    assert!(open || is_admin(judge), "{op:?}");
    // WMH-11、17：読んだ後に変わったもの、読む相手に送れないものは、変えられない
    let reader = request.given.reader_arg.as_ref();
    let reader = reader
        .or(request.given.reader_env.as_ref())
        .unwrap_or(&Reader::AnyAi);
    let own_name = |own: &Actor| world.texts[&own.now.name].audience.clone();
    let shown = |own: &Actor| own_name(own).is_none_or(|value| sends(&value, reader));
    let mut used = Vec::new();
    let (target, expect) = match op {
        Op::ActorAdd(_) => (Obj::from(after.actors.last().unwrap().id), None),
        Op::ActorEdit(edit) => {
            assert!(shown(before.actor(edit.actor)));
            (edit.actor.into(), edit.expect)
        }
        Op::ProjectAdd(add) => {
            let made = after.projects.last().unwrap();
            for origin in &add.derived_from {
                let Ref::Wmh(obj, ..) = origin.to else {
                    unreachable!()
                };
                used.push(ProjectId(obj.id));
                // WMH-26：添えて渡された値も合わせる
                let given = origin.audience.as_ref();
                assert!(given.is_none_or(|value| within(&made.now.audience, value)));
            }
            used.extend(add.parent);
            (made.id.into(), None)
        }
        Op::ProjectEdit(edit) => {
            let old = before
                .projects
                .iter()
                .find(|own| own.id == edit.project)
                .unwrap();
            let moved = edit.parent.is_some_and(|parent| parent != old.now.parent);
            used.extend(old.now.parent.filter(|_| moved));
            used.extend(edit.parent.flatten());
            used.push(edit.project);
            (edit.project.into(), edit.expect)
        }
    };
    for old in before.projects.iter().filter(|own| used.contains(&own.id)) {
        assert!(sends(&old.now.audience, reader), "{reader:?} {old:?}");
    }

    // WMH-25：代理の記録には、発端と、確かめを待つ記録が一つずつ残る
    let proxies = outcome.changes.iter().filter_map(|change| match change {
        Change::Add(Fixed::Proxy(own)) => Some((own.obj, own.decision, own.act)),
        _ => None,
    });
    let proxies: Vec<_> = proxies.collect();
    if act.by == act.decided_by || outcome.changes.is_empty() {
        assert_eq!(proxies, []);
    } else {
        let decision = match op {
            Op::ActorAdd(_) | Op::ProjectAdd(_) => Decision::Register,
            Op::ActorEdit(_) | Op::ProjectEdit(_) => Decision::Edit,
        };
        assert_eq!((by.kind, judge.kind), (ActorKind::Agent, ActorKind::Person));
        assert_eq!(proxies, [(target, decision, act)]);
        let source = outcome.changes.iter().find_map(|change| match change {
            Change::Add(Fixed::Ref {
                id,
                role: Role::Source,
                from,
                ..
            }) => Some((*id, *from)),
            _ => None,
        });
        assert_eq!(source, act.source.map(|id| (id, target)));
    }

    // 前と後の行の違いから、履歴、更新番号、返す対象を求める
    let mut events = Vec::new();
    let mut numbers = Vec::new();
    for old in &before.actors {
        let new = world.actor(old.id);
        let mut event = |kind, field, from, to| events.push((kind, old.id.into(), field, from, to));
        // WMH-13：種別と、登録したときの記録は変わらない
        assert_eq!((new.kind, new.made), (old.kind, old.made));
        if new.now.admin != old.now.admin || (is_admin(&new) && !is_admin(old)) {
            // 管理の権利は、人が本人として動かす。戻るときも同じ
            assert_eq!((act.by, by.kind), (act.decided_by, ActorKind::Person));
        }
        if new.now.name != old.now.name {
            let (from, to) = (Value::Text(old.now.name), Value::Text(new.now.name));
            event(EventKind::Edited, Some(Field::Name), Some(from), Some(to));
        }
        if new.now.admin != old.now.admin {
            let (from, to) = (Value::Flag(old.now.admin), Value::Flag(new.now.admin));
            event(EventKind::Rights, None, Some(from), Some(to));
        }
        if new.now.state != old.now.state {
            let [from, to] =
                [old.now.state, new.now.state].map(|own| Value::State(State::Life(own)));
            event(EventKind::State, None, Some(from), Some(to));
        }
        let same = ActorNow {
            rev: old.now.rev,
            ..new.now.clone()
        } == old.now;
        numbers.push((
            Obj::from(old.id),
            old.now.rev,
            new.now.rev,
            !same,
            shown(&new),
        ));
    }
    for old in &before.projects {
        let new = world.project(old.id);
        let mut event = |kind, field, from, to| events.push((kind, old.id.into(), field, from, to));
        assert_eq!(new.made, old.made);
        // WMH-26：公開範囲は、これらの操作では緩まない
        assert!(within(&new.now.audience, &old.now.audience));
        let text = |id: TextId| Some(Value::Text(id));
        if new.now.title != old.now.title {
            let field = Some(Field::Title);
            event(
                EventKind::Edited,
                field,
                text(old.now.title),
                text(new.now.title),
            );
        }
        if new.now.summary != old.now.summary {
            let [from, to] = [old.now.summary, new.now.summary].map(|own| own.and_then(text));
            event(EventKind::Edited, Some(Field::Summary), from, to);
        }
        if new.now.parent != old.now.parent {
            let parents = [old.now.parent, new.now.parent];
            let [from, to] = parents.map(|own| own.map(|id| Value::Obj(id.into())));
            event(EventKind::Link, None, from, to);
        }
        if new.now.state != old.now.state {
            let [from, to] =
                [old.now.state, new.now.state].map(|own| Value::State(State::Life(own)));
            event(EventKind::State, None, Some(from), Some(to));
        }
        if new.now.audience != old.now.audience {
            let [from, to] = [&old.now, &new.now].map(|own| Value::Audience(own.audience.clone()));
            event(EventKind::Visibility, None, Some(from), Some(to));
        }
        let same = ProjectNow {
            rev: old.now.rev,
            ..new.now.clone()
        } == old.now;
        let children = before.children(old.id) != after.children(old.id);
        let shown = sends(&new.now.audience, reader);
        numbers.push((
            Obj::from(old.id),
            old.now.rev,
            new.now.rev,
            !same || children,
            shown,
        ));
    }
    let happened = outcome.changes.iter().filter_map(|change| match change {
        Change::Event(own) if own.kind == EventKind::Created => {
            assert_eq!((own.obj, before.has(own.obj)), (target, false));
            None
        }
        Change::Event(own) => Some((
            own.kind,
            own.obj,
            own.field,
            own.from.clone(),
            own.to.clone(),
        )),
        _ => None,
    });
    let happened: Vec<_> = happened.collect();
    assert_eq!(happened.len(), events.len(), "{happened:?} {events:?}");
    assert!(
        events.iter().all(|event| happened.contains(event)),
        "{happened:?} {events:?}"
    );

    let mut withheld = 0;
    for (obj, old, new, changed, shown) in numbers {
        assert!(expect.is_none_or(|rev| target != obj || rev == old));
        assert_eq!(new.0, old.0 + u32::from(changed), "{obj}");
        // WMH-17：変わったものか、操作の相手だけを、送れるときにだけ返す
        let item = outcome.items.iter().find(|item| item.obj == obj);
        assert_eq!(item.is_some(), shown && (changed || target == obj), "{obj}");
        assert!(item.is_none_or(|item| item.rev == new && !item.made));
        withheld += u32::from(changed && !shown);
    }
    assert_eq!(outcome.withheld, withheld);
    let made = outcome
        .items
        .iter()
        .filter(|item| item.made)
        .map(|item| item.obj);
    let new = (!before.has(target)).then_some(target);
    assert_eq!(made.collect::<Vec<_>>(), Vec::from_iter(new));

    // WMH-33：エージェントが書いた文章は、会話の値より緩くない
    for change in &outcome.changes {
        let Change::Text(text) = change else { continue };
        if by.kind != ActorKind::Agent {
            continue;
        }
        let value = match text.of.kind {
            Kind::Project if text.field != Field::Reference => {
                world.project(ProjectId(text.of.id)).now.audience
            }
            _ => text.audience.clone().unwrap(),
        };
        let limit = match &request.conversation {
            Conversation::NotGiven => continue,
            Conversation::Value(ai) => Audience {
                ai: ai.clone(),
                external: External::Public,
            },
            Conversation::Unreadable => panic!("読めないのに書いた"),
        };
        assert!(within(&value, &limit));
    }
}

/// 一つの列を最後まで行い、起きたことの名前を集める。
fn run(steps: &[Dice], seen: &mut BTreeSet<String>) {
    let mut world = World::team();
    let mut derived = Vec::new();
    for dice in steps {
        let (request, op) = read(dice, &world);
        let before = Before::new(&world);
        match world.decide(&request, &op) {
            Ok(outcome) => {
                world.apply(&outcome);
                check(&world, &before, &request, &op, &outcome);
                if let (Op::ProjectAdd(add), Some(id)) = (&op, world.projects.last()) {
                    let sources = add.derived_from.iter().map(|origin| origin.to.clone());
                    derived.extend(sources.map(|source| (*id, source)));
                }
                let name = format!("{op:?}");
                seen.insert(name.split('(').next().unwrap().into());
                seen.extend(outcome.warnings.first().map(|_| "Warning".into()));
                let spread = outcome.changes.iter().filter(|change| {
                    matches!(change, Change::Event(own) if own.kind == EventKind::Visibility)
                });
                let spread = spread.count() > 1;
                seen.extend(spread.then(|| "Spread".into()));
                seen.extend((outcome.withheld > 0).then(|| "NotReturned".into()));
            }
            Err(Stop::Reject(reject)) => {
                let name = format!("{:?}", reject.reason);
                seen.insert(name.split(' ').next().unwrap().into());
            }
            Err(stop) => panic!("{stop:?} {op:?}"),
        }
        // WMH-26、32：人が緩める操作はまだないので、元より緩いものはない
        for (user, source) in &derived {
            let Ref::Wmh(source, ..) = source else {
                unreachable!()
            };
            let source = world.project(ProjectId(source.id));
            assert!(within(
                &world.project(*user).now.audience,
                &source.now.audience
            ));
        }
    }
}

proptest! {
    #![proptest_config(config(4_000))]

    #[test]
    fn every_step_keeps_the_rules(steps in many(dice(), 1..40)) {
        run(&steps, &mut BTreeSet::new());
    }
}

/// 上の試験が空振りでないこと。どの操作も通り、どの断る理由も起きる。
#[test]
fn every_outcome_happens() {
    let mut seen = BTreeSet::new();
    fixed(many(dice(), 40), 400)
        .iter()
        .for_each(|steps| run(steps, &mut seen));
    let expected = [
        "ActorAdd",
        "ActorEdit",
        "ProjectAdd",
        "ProjectEdit",
        "Warning",
        "Spread",
        "NotReturned",
        "Missing(As)",
        "Missing(Source)",
        "Missing(Name)",
        "Missing(Title)",
        "PersonByEnvironment",
        "OtherActor",
        "OtherReader",
        "ReaderNotAllowed",
        "Retired",
        "ProxyNotAllowed",
        "ConversationUnreadable",
        "NotFound",
        "Withheld",
        "NeedsPerson",
        "AutomationCannotDecide",
        "NotAdmin",
        "Changed",
        "AdminNotPerson",
        "LastAdmin",
        "Cycle",
    ];
    assert_eq!(seen, expected.map(String::from).into());
}
