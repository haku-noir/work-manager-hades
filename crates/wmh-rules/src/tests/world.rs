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
#[derive(Clone)]
pub struct Counter(pub u128);

impl Ids for Counter {
    fn next(&mut self) -> Ulid {
        self.0 += 1;
        Ulid::from_bits(self.0)
    }
}

/// メモリの上の世界。変更を当てるだけで、判断しない。
#[derive(Clone)]
pub struct World {
    pub objects: BTreeMap<Obj, Object>,
    pub texts: BTreeMap<TextId, NewText>,
    /// 外していない参照。
    pub refs: BTreeMap<RefId, (Obj, Role, Ref<TextId>)>,
    /// 当てた変更のすべて。
    pub changes: Vec<Change>,
    pub ids: Counter,
    /// 渡した権利と許可と、まだ取り消していないか。
    pub handed: BTreeMap<Ulid, (Handed, bool)>,
    /// 一度でも任せた組。
    pub entrusted: Vec<(ActorId, ActorId)>,
    /// 達成条件の改訂ごとの、必要な子。
    pub criteria: BTreeMap<(CriterionId, u32), Vec<GoalId>>,
    /// TaskとGoalの結び付き。
    pub task_goals: Vec<(TaskId, GoalId)>,
    /// 作った順の、Actor、Project、権利を任せられる対象。
    pub actors: Vec<ActorId>,
    pub projects: Vec<ProjectId>,
    pub nodes: Vec<Node>,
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

    fn grants(&self, on: Node) -> Result<Vec<Grant>, Infallible> {
        let grants = self.live().filter_map(|own| match own {
            Handed::Grant(own) if own.on == on => Some(own.clone()),
            _ => None,
        });
        Ok(grants.collect())
    }

    fn permits(&self, task: TaskId) -> Result<Vec<Permit>, Infallible> {
        let permits = self.live().filter_map(|own| match own {
            Handed::Permit(own) if own.task == task => Some(own.clone()),
            _ => None,
        });
        Ok(permits.collect())
    }

    fn handed(&self, id: Ulid) -> Result<Option<(Handed, bool)>, Infallible> {
        Ok(self.handed.get(&id).cloned())
    }

    fn entrusted(&self, by: ActorId) -> Result<Vec<ActorId>, Infallible> {
        let pairs = self.entrusted.iter().filter(|(from, _)| *from == by);
        Ok(pairs.map(|(_, to)| *to).collect())
    }

    /// Goalの定義は、まだ版にならない分だけを見る。
    fn above(&self, of: Node) -> Result<Vec<Node>, Infallible> {
        Ok(match of {
            Node::Doc(_) => Vec::new(),
            Node::Task(id) => {
                let Object::Task(own) = &self.objects[&id.into()] else {
                    panic!("{of:?}")
                };
                let goals = self.task_goals.iter().filter(|(task, _)| *task == id);
                let goals = goals.map(|(_, goal)| Node::Goal(*goal));
                goals.chain(own.now.parent.map(Node::Task)).collect()
            }
            Node::Goal(id) => {
                let needs = |own: &&Node| match self.objects.get(&(**own).into()) {
                    Some(Object::Goal(own)) => own.now.draft.as_ref().is_some_and(|def| {
                        let mut criteria = def.criteria.iter();
                        criteria.any(|criterion| self.criteria[criterion].contains(&id))
                    }),
                    _ => false,
                };
                self.nodes.iter().filter(needs).copied().collect()
            }
        })
    }

    fn below(&self, of: Node) -> Result<Vec<Node>, Infallible> {
        let under = |own: &&Node| self.above(**own).unwrap().contains(&of);
        Ok(self.nodes.iter().filter(under).copied().collect())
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
            handed: BTreeMap::new(),
            entrusted: Vec::new(),
            criteria: BTreeMap::new(),
            task_goals: Vec::new(),
            ids: Counter(1000),
            actors: Vec::new(),
            projects: Vec::new(),
            nodes: Vec::new(),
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
        self.apply_all(&outcome.changes);
    }

    fn apply_all(&mut self, changes: &[Change]) {
        for change in changes {
            match change.clone() {
                Change::Text(text) => assert!(self.texts.insert(text.id, text).is_none()),
                Change::Make(object) => {
                    match &object {
                        Object::Actor(own) => self.actors.push(own.id),
                        Object::Project(own) => self.projects.push(own.id),
                        Object::Goal(own) => self.nodes.push(Node::Goal(own.id)),
                        Object::Task(own) => self.nodes.push(Node::Task(own.id)),
                        Object::Doc(own) => self.nodes.push(Node::Doc(own.id)),
                        _ => {}
                    }
                    assert!(self.objects.insert(object.obj(), object).is_none());
                }
                Change::Put(row) => assert!(self.objects.get_mut(&row.obj()).unwrap().set(row)),
                Change::Add(Fixed::Ref { id, from, role, to }) => {
                    assert!(self.refs.insert(id, (from, role, to)).is_none());
                }
                Change::Add(Fixed::Grant(own)) => {
                    let id = own.id.0;
                    assert!(self.handed.insert(id, (Handed::Grant(own), true)).is_none());
                }
                Change::Add(Fixed::Permit(own)) => {
                    let id = own.id.0;
                    assert!(
                        self.handed
                            .insert(id, (Handed::Permit(own), true))
                            .is_none()
                    );
                }
                Change::Add(Fixed::Entrustment { from, to, .. }) => self.entrusted.push((from, to)),
                Change::Add(Fixed::Criterion {
                    id,
                    revision,
                    requires,
                    ..
                }) => {
                    assert!(self.criteria.insert((id, revision), requires).is_none());
                }
                Change::End(End::Grant { id, .. }) => {
                    let (own, live) = self.handed.get_mut(&id.0).unwrap();
                    assert!(matches!(own, Handed::Grant(_)) && core::mem::replace(live, false));
                }
                Change::End(End::Permit { id, .. }) => {
                    let (own, live) = self.handed.get_mut(&id.0).unwrap();
                    assert!(matches!(own, Handed::Permit(_)) && core::mem::replace(live, false));
                }
                Change::Link(Edge::TaskGoal { task, goal }) => self.task_goals.push((task, goal)),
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

    /// 取り消していない権利と許可。
    pub fn live(&self) -> impl Iterator<Item = &Handed> {
        let live = self.handed.values().filter(|(_, live)| *live);
        live.map(|(own, _)| own)
    }

    // ---- 作る操作のない対象を、直接置く。変更として `changes` にも残す

    /// 決定権者が `owner` の下書きを置く。
    pub fn put_task(&mut self, owner: ActorId, parent: Option<TaskId>, goals: &[GoalId]) -> TaskId {
        let id = TaskId(self.ids.next());
        let title = self.put_text(id.into(), Field::Title);
        let now = TaskNow {
            held: held(owner),
            title,
            summary: None,
            state: TaskState::Draft,
            version: Version::default(),
            draft: Some(TaskDef {
                purpose: None,
                scope: None,
                out_of_scope: None,
                conditions: Vec::new(),
                inputs: Vec::new(),
                integrate_into: None,
            }),
            assignee: None,
            parent,
            in_review: None,
        };
        let made = self.act(owner);
        self.apply_all(&[Change::Make(Object::Task(Task { id, made, now }))]);
        for goal in goals {
            self.apply_all(&[Change::Link(Edge::TaskGoal {
                task: id,
                goal: *goal,
            })]);
        }
        id
    }

    /// `children` を必要とする条件を一つ持つ、候補を置く。
    pub fn put_goal(&mut self, owner: ActorId, children: &[GoalId]) -> GoalId {
        let id = GoalId(self.ids.next());
        let title = self.put_text(id.into(), Field::Title);
        let criterion = CriterionId(self.ids.next());
        let text = self.put_text(id.into(), Field::Criterion);
        let now = GoalNow {
            held: held(owner),
            title,
            summary: None,
            state: GoalState::Candidate,
            version: Version::default(),
            draft: Some(GoalDef {
                outcome: None,
                scope: None,
                out_of_scope: None,
                criteria: [(criterion, 1)].into(),
            }),
            assignee: None,
        };
        let made = self.act(owner);
        self.apply_all(&[
            Change::Add(Fixed::Criterion {
                id: criterion,
                revision: 1,
                goal: id,
                text,
                requires: children.into(),
            }),
            Change::Make(Object::Goal(Goal { id, made, now })),
        ]);
        id
    }

    pub fn put_doc(&mut self, owner: ActorId) -> DocId {
        let id = DocId(self.ids.next());
        let title = self.put_text(id.into(), Field::Title);
        let now = DocNow {
            held: held(owner),
            title,
            summary: None,
            state: DocState::Draft,
            version: Version {
                now: Ver::new(1),
                used: 1,
            },
            replaced_by: None,
        };
        let (made, body) = (self.act(owner), self.put_text(id.into(), Field::Body));
        let first = Fixed::DocVersion {
            doc: id,
            version: Ver::new(1).unwrap(),
            body,
            note: None,
            act: made,
        };
        self.apply_all(&[
            Change::Add(first),
            Change::Make(Object::Doc(Doc { id, made, now })),
        ]);
        id
    }

    /// 任せた記録を、直接残す。
    pub fn put_entrusted(&mut self, pairs: &[(ActorId, ActorId)], by: EntrustedBy) {
        for (from, to) in pairs.iter().copied() {
            let act = self.act(from);
            self.apply_all(&[Change::Add(Fixed::Entrustment { from, to, by, act })]);
        }
    }

    fn put_text(&mut self, of: Obj, field: Field) -> TextId {
        let id = TextId(self.ids.next());
        let body = String::from("題");
        self.apply_all(&[Change::Text(NewText {
            id,
            of,
            field,
            body,
            audience: None,
        })]);
        id
    }

    fn act(&mut self, by: ActorId) -> Act {
        Act {
            by,
            decided_by: by,
            channel: Channel::Cli,
            source: None,
            at: Time(1),
            op: OpId(self.ids.next()),
        }
    }

    /// `team` に、エージェント二人と、権利を任せられる対象を足す。
    ///
    /// 人のGoalの下に、エージェントのGoalとTask、その下に別のエージェントのTaskがある。文書は、
    /// 結び付きを持たない。
    pub fn with_nodes() -> Self {
        let mut world = Self::team();
        let admin = by(world.actors[0]);
        for _ in 0..2 {
            world.run(&admin, &add_actor(ActorKind::Agent, false));
        }
        let [person, lead, worker] = [0, 2, 4].map(|at| world.actors[at]);
        let goal = world.put_goal(lead, &[]);
        world.put_goal(person, &[goal]);
        let task = world.put_task(lead, None, &[goal]);
        world.put_task(worker, Some(task), &[]);
        world.put_task(person, None, &[]);
        world.put_doc(lead);
        world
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

fn held(owner: ActorId) -> Held {
    let (ai, external) = (Ai::new(Permission::Allow, BTreeMap::new()), External::None);
    Held {
        requester: Some(owner),
        owner,
        rev: Rev(1),
        audience: Audience { ai, external },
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

/// 面の数を渡すと、目を返す。
type Roll<'a> = &'a mut dyn FnMut(usize) -> usize;

/// 権利の操作を組み立てる。`judge` は、判断する人。
fn read_rights(
    judge: Option<ActorId>,
    roll: Roll,
    actor: &dyn Fn(Roll) -> ActorId,
    world: &World,
) -> Op {
    let nobody = Ulid::from_bits(5);
    // 半分は、判断する人が決定権者のもの
    let owned = |on: &&Node| {
        let object = world.objects.get(&(**on).into());
        match object {
            Some(Object::Goal(own)) => Some(own.now.held.owner) == judge,
            Some(Object::Task(own)) => Some(own.now.held.owner) == judge,
            Some(Object::Doc(own)) => Some(own.now.held.owner) == judge,
            _ => false,
        }
    };
    let own: Vec<_> = world.nodes.iter().filter(owned).copied().collect();
    let on = match roll(16) {
        15 => Node::Task(TaskId(nobody)),
        0..8 if !own.is_empty() => own[roll(own.len())],
        _ => world.nodes[roll(world.nodes.len())],
    };
    let expect = (roll(8) == 1).then(|| Rev(roll(3) as u32 + 1));
    match roll(8) {
        0 => Op::GrantTakeOver(GrantTakeOver { on, expect }),
        1 | 2 => {
            let ids: Vec<_> = world.handed.keys().copied().collect();
            let grant = ids.get(roll(ids.len() + 1)).copied().unwrap_or(nobody);
            let reason = (roll(2) > 0).then(|| "理由".into());
            Op::GrantRevoke(GrantRevoke {
                grant,
                expect,
                reason,
            })
        }
        _ => {
            // 多くは、その対象にある権利
            let powers = match on {
                Node::Goal(_) => [Right::Plan, Right::Achieve, Right::Answer],
                Node::Task(_) => [Right::Plan, Right::Accept, Right::Answer],
                Node::Doc(_) => [Right::Manage; 3],
            };
            let power = match roll(16) {
                0 => Power::Right(Right::ALL[roll(5)]),
                1..11 => Power::Right(powers[roll(3)]),
                _ => Power::OwnResults,
            };
            let behalf = roll(if power == Power::Right(Right::Answer) {
                2
            } else {
                16
            });
            Op::GrantGive(GrantGive {
                on,
                expect,
                power,
                to: actor(roll),
                may_delegate: roll(if power == Power::OwnResults { 16 } else { 2 }) == 1,
                on_behalf_of: (behalf == 1).then(|| actor(roll)),
            })
        }
    }
}

/// 今の世界に合わせて、操作を組み立てる。権利を任せられる対象があれば、半分は権利の操作にする。
pub fn read(dice: &[u8], world: &World) -> (Request, Op) {
    let mut dice = dice.iter().map(|die| usize::from(*die));
    let mut roll = |sides: usize| dice.next().unwrap_or(0) % sides;
    // 半分は最初の管理者。たまに、いないActorやProjectを指す
    let nobody = Ulid::from_bits(5);
    let actor = |roll: Roll| match roll(16) {
        15 => ActorId(nobody),
        0..8 => world.actors[0],
        _ => world.actors[roll(world.actors.len())],
    };
    let project = |roll: Roll| match roll(16) {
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
    let rights = !world.nodes.is_empty() && roll(2) > 0;
    let op = match roll(8) {
        _ if rights => read_rights(decided_by.or(own), &mut roll, &actor, world),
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
