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
            ai: [None, Some(deny("codex")), Some(deny("other"))][roll(3)].clone(),
            external: [None, Some(External::Limited), Some(External::Public)][roll(3)],
            derived_from: (0..roll(3)).map(|_| from(project(&mut roll))).collect(),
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
    // WMH-25：代理の記録には、発端と、確かめを待つ記録が一つずつ残る
    let proxies = outcome.changes.iter().filter_map(|change| match change {
        Change::Add(Fixed::Proxy(own)) => Some(own.act),
        _ => None,
    });
    let proxies: Vec<_> = proxies.collect();
    if act.by == act.decided_by || outcome.changes.is_empty() {
        assert_eq!(proxies, []);
    } else {
        assert_eq!((by.kind, judge.kind), (ActorKind::Agent, ActorKind::Person));
        assert_eq!(proxies, [act]);
        let source = |change: &Change| matches!(change, Change::Add(Fixed::Ref { id, role: Role::Source, .. }) if Some(*id) == act.source);
        assert!(outcome.changes.iter().any(source));
    }

    // WMH-11：渡された更新番号が今と違えば、通らない
    let (target, expect) = match op {
        Op::ActorEdit(edit) => (Some(edit.actor.into()), edit.expect),
        Op::ProjectEdit(edit) => (Some(edit.project.into()), edit.expect),
        _ => (None, None),
    };
    // WMH-13：変わるのは今の状態だけ。更新番号は、変わった対象だけが1増える
    let mut numbers = Vec::new();
    for old in &before.actors {
        let new = world.actor(old.id);
        assert_eq!((new.kind, new.made), (old.kind, old.made));
        if new.now.admin != old.now.admin {
            // 管理者の指名は、人が本人として行う
            assert_eq!((act.by, by.kind), (act.decided_by, ActorKind::Person));
        }
        numbers.push((Obj::from(old.id), old.now.rev, new.now.rev, new == *old));
    }
    for old in &before.projects {
        let new = world.project(old.id);
        assert_eq!(new.made, old.made);
        // WMH-26：公開範囲は、これらの操作では緩まない
        assert!(within(&new.now.audience, &old.now.audience));
        numbers.push((Obj::from(old.id), old.now.rev, new.now.rev, new == *old));
    }
    for (obj, old, new, same) in numbers {
        assert!(expect.is_none_or(|rev| target != Some(obj) || rev == old));
        assert_eq!(new.0, old.0 + u32::from(!same), "{obj}");
        let item = outcome.items.iter().find(|item| item.obj == obj);
        assert_eq!(item.is_some(), !same || target == Some(obj), "{obj}");
        assert!(item.is_none_or(|item| item.rev == new && !item.made));
    }

    // WMH-17：送れないProjectを、相手にも、親にも、内容の元にも使えない
    let reader = request
        .given
        .reader_arg
        .clone()
        .or(request.given.reader_env.clone());
    let used: Vec<_> = match op {
        Op::ProjectEdit(edit) => [edit.project]
            .into_iter()
            .chain(edit.parent.flatten())
            .collect(),
        Op::ProjectAdd(add) => {
            let origins = add.derived_from.iter().map(|origin| match origin.to {
                Ref::Wmh(obj, ..) => ProjectId(obj.id),
                _ => unreachable!(),
            });
            origins.chain(add.parent).collect()
        }
        _ => Vec::new(),
    };
    for old in before.projects.iter().filter(|own| used.contains(&own.id)) {
        let value = &old.now.audience;
        let readable = match &reader {
            Some(Reader::Human | Reader::Index) => true,
            Some(Reader::Ai(provider)) => allows(value, provider.as_str()),
            _ => ["claude", "codex", "other"]
                .iter()
                .all(|to| allows(value, to)),
        };
        assert!(readable, "{reader:?} {value:?}");
    }

    // WMH-33：エージェントが書いた題、要点、名前は、会話の値より緩くない
    for change in &outcome.changes {
        let Change::Text(text) = change else { continue };
        if by.kind != ActorKind::Agent || text.field == Field::Reference {
            continue;
        }
        let value = match text.of.kind {
            Kind::Project => world.project(ProjectId(text.of.id)).now.audience,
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
