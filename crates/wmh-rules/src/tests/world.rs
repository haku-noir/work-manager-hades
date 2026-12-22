//! メモリの上の世界と、無作為の操作の列。
//!
//! 公開している名前だけで書く。保存の側の試験も、このファイルをそのまま読み込み、同じ列を
//! 流して、答えと状態を比べる。

#![allow(dead_code, reason = "読み込む側ごとに、使うものが違う")]

use std::{collections::BTreeMap, convert::Infallible, string::String, vec::Vec};

use proptest::{
    collection::vec as many,
    prelude::*,
    strategy::ValueTree,
    test_runner::{Config, RngAlgorithm, TestRng, TestRunner},
};
use wmh_rules::{change::*, ids::*, refs::*, reject::*, rows::*, *};

/// 1から順に数えるID。
pub struct Counter(pub u128);

impl Ids for Counter {
    fn next(&mut self) -> Ulid {
        self.0 += 1;
        Ulid::from_bits(self.0)
    }
}

/// メモリの上の世界。変更を当てるだけで、判断しない。
pub struct World {
    pub objects: BTreeMap<Obj, Object>,
    pub texts: BTreeMap<TextId, NewText>,
    /// 外していない参照。
    pub refs: BTreeMap<RefId, (Obj, Role, Ref<TextId>)>,
    /// 当てた変更のすべて。
    pub changes: Vec<Change>,
    pub ids: Counter,
    /// 作った順の、ActorとProject。
    pub actors: Vec<ActorId>,
    pub projects: Vec<ProjectId>,
}

impl View for World {
    type Error = Infallible;

    fn is_empty(&self) -> Result<bool, Infallible> {
        Ok(self.objects.is_empty())
    }

    fn object(&self, obj: Obj) -> Result<Option<Object>, Infallible> {
        Ok(self.objects.get(&obj).cloned())
    }

    fn admins(&self) -> Result<Vec<ActorId>, Infallible> {
        let admins = self.objects.values().filter_map(|object| match object {
            Object::Actor(own) if own.now.admin => Some(own.id),
            _ => None,
        });
        Ok(admins.collect())
    }

    fn same_text(&self, id: TextId, body: &str) -> Result<bool, Infallible> {
        Ok(self.texts.get(&id).is_some_and(|text| text.body == body))
    }

    fn text_audience(&self, id: TextId) -> Result<TextAudience, Infallible> {
        let text = self.texts.get(&id);
        Ok(text.map_or(TextAudience::Missing, TextAudience::from))
    }

    /// 参照で挙げた分だけを返す。報告と成果物は、まだ作られない。
    fn derived(&self, of: Obj) -> Result<Vec<Obj>, Infallible> {
        let users = self.refs.values().filter(|(_, role, to)| {
            let source = matches!(role, Role::DerivedFrom | Role::MadeFrom);
            source && matches!(to, Ref::Wmh(to, ..) if *to == of)
        });
        Ok(users.map(|(from, ..)| *from).collect())
    }
}

pub type Decided = Result<Outcome, Stop<Infallible>>;

impl World {
    /// 何もない世界。IDは、小さい番号を空けて始める。
    pub fn empty() -> Self {
        Self {
            objects: BTreeMap::new(),
            texts: BTreeMap::new(),
            refs: BTreeMap::new(),
            changes: Vec::new(),
            ids: Counter(1000),
            actors: Vec::new(),
            projects: Vec::new(),
        }
    }

    /// 最初の管理者だけがいる。
    pub fn new() -> Self {
        let mut world = Self::empty();
        let mut ids = Counter(world.ids.0);
        let first = init(&world, &mut ids, &first("名前")).unwrap();
        world.ids = ids;
        world.apply(&first);
        world
    }

    /// 管理者、管理者でない人、エージェント、自動処理と、二つのProject。後のProjectは、前のものを
    /// 内容の元にする。
    pub fn team() -> Self {
        let mut world = Self::new();
        let admin = by(world.actors[0]);
        for kind in [ActorKind::Person, ActorKind::Agent, ActorKind::Automation] {
            world.run(&admin, &add_actor(kind, false));
        }
        world.run(&admin, &Op::ProjectAdd(add_project()));
        let derived_from = [from(world.projects[0])].into();
        world.run(
            &admin,
            &Op::ProjectAdd(ProjectAdd {
                derived_from,
                ..add_project()
            }),
        );
        world
    }

    pub fn decide(&mut self, request: &Request, op: &Op) -> Decided {
        let mut ids = Counter(self.ids.0);
        let decided = decide(self, &mut ids, request, op);
        self.ids = ids;
        decided
    }

    /// 変更を順に当てる。当てられないものがあれば、試験を落とす。
    pub fn apply(&mut self, outcome: &Outcome) {
        for change in &outcome.changes {
            match change.clone() {
                Change::Text(text) => assert!(self.texts.insert(text.id, text).is_none()),
                Change::Make(object) => {
                    match &object {
                        Object::Actor(own) => self.actors.push(own.id),
                        Object::Project(own) => self.projects.push(own.id),
                        _ => {}
                    }
                    assert!(self.objects.insert(object.obj(), object).is_none());
                }
                Change::Put(row) => assert!(self.objects.get_mut(&row.obj()).unwrap().set(row)),
                Change::Add(Fixed::Ref { id, from, role, to }) => {
                    assert!(self.refs.insert(id, (from, role, to)).is_none());
                }
                Change::End(End::Ref { id, .. }) => assert!(self.refs.remove(&id).is_some()),
                Change::Add(_) | Change::End(_) | Change::Link(_) | Change::Unlink(_) => {}
                Change::Event(_) => {}
            }
            self.changes.push(change.clone());
        }
    }

    pub fn run(&mut self, request: &Request, op: &Op) -> Outcome {
        let outcome = self.decide(request, op);
        let outcome = outcome.unwrap_or_else(|stop| panic!("{stop:?} {op:?}"));
        self.apply(&outcome);
        outcome
    }

    pub fn actor(&self, id: ActorId) -> Actor {
        match &self.objects[&id.into()] {
            Object::Actor(own) => own.clone(),
            other => panic!("{other:?}"),
        }
    }

    pub fn project(&self, id: ProjectId) -> Project {
        match &self.objects[&id.into()] {
            Object::Project(own) => own.clone(),
            other => panic!("{other:?}"),
        }
    }
}

pub fn provider(name: &str) -> Provider {
    Provider::parse(name).unwrap()
}

pub fn first(name: &str) -> Init {
    Init {
        admin_name: name.into(),
        channel: Channel::Cli,
        at: Time(0),
        op: OpId(Ulid::from_bits(6)),
        conversation: Conversation::NotGiven,
    }
}

/// 人が自分の操作として、画面のない端末から行う。
pub fn by(actor: ActorId) -> Request {
    Request {
        given: Given {
            actor_arg: Some(actor),
            ..Given::default()
        },
        decided_by: None,
        channel: Channel::Cli,
        source: None,
        at: Time(1),
        op: OpId(Ulid::from_bits(7)),
        conversation: Conversation::NotGiven,
    }
}

/// エージェントが、人の判断を代わりに記録する。
pub fn proxy(agent: ActorId, person: ActorId) -> Request {
    Request {
        decided_by: Some(person),
        source: Ref::parse("acz:thread/01QAP30VM0P3WHJWZ8S2GTZJ0Y#turn=3"),
        ..by(agent)
    }
}

pub fn add_actor(kind: ActorKind, admin: bool) -> Op {
    let name = String::from("名前");
    Op::ActorAdd(ActorAdd { name, kind, admin })
}

/// 何も変えない編集。
pub fn edit_actor(actor: ActorId) -> ActorEdit {
    let (expect, name, admin, state) = (None, None, None, None);
    ActorEdit {
        actor,
        expect,
        name,
        admin,
        state,
    }
}

/// 何も変えない編集。
pub fn edit_project(project: ProjectId) -> ProjectEdit {
    let (expect, title, summary, parent, state) = (None, None, None, None, None);
    ProjectEdit {
        project,
        expect,
        title,
        summary,
        parent,
        state,
    }
}

pub fn add_project() -> ProjectAdd {
    let title = "題".into();
    ProjectAdd {
        title,
        ..Default::default()
    }
}

/// 内容の元に挙げる。
pub fn from(project: ProjectId) -> Origin {
    let to = Ref::Wmh(project.into(), None, None);
    Origin { to, audience: None }
}

pub fn deny(name: &str) -> Ai {
    let own = [(provider(name), Permission::Deny)];
    Ai::new(Permission::Allow, own.into())
}

// ---- 無作為の操作の列 ----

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
    let ai = |name| Some(Reader::Ai(provider(name)));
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
            6 => Conversation::Value(Ai::new(Permission::Allow, BTreeMap::new())),
            _ => Conversation::Unreadable,
        },
    };
    let expect = (roll(3) > 1).then(|| Rev(roll(3) as u32 + 1));
    let text = |at: usize| ["a", "b", "c", ""].get(at).map(|text| String::from(*text));
    let state = [None, None, Some(Life::Active), Some(Life::Retired)][roll(4)];
    let closed = Ai::new(Permission::Deny, BTreeMap::new());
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
