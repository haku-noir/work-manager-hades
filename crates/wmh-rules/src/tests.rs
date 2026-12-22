//! 操作を、メモリの上の世界に当てて確かめる。

use std::{collections::BTreeMap, convert::Infallible, string::String, vec::Vec};

use crate::{change::*, ids::*, refs::*, reject::*, rows::*, view::Overlay, *};

mod broken;
mod examples;
mod flow;
mod leaks;

/// 何もない状態。
pub struct Empty;

impl View for Empty {
    type Error = Infallible;

    fn object(&self, _: Obj) -> Result<Option<Object>, Infallible> {
        Ok(None)
    }

    fn is_empty(&self) -> Result<bool, Infallible> {
        Ok(true)
    }

    fn text_audience(&self, _: TextId) -> Result<Option<Audience>, Infallible> {
        Ok(None)
    }

    fn admins(&self) -> Result<Vec<ActorId>, Infallible> {
        Ok(Vec::new())
    }

    fn same_text(&self, _: TextId, _: &str) -> Result<bool, Infallible> {
        Ok(false)
    }

    fn derived(&self, _: Obj) -> Result<Vec<Obj>, Infallible> {
        Ok(Vec::new())
    }
}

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
    pub now: Overlay<'static, Empty>,
    pub ids: Counter,
    pub actors: Vec<ActorId>,
    pub projects: Vec<ProjectId>,
    pub texts: BTreeMap<TextId, NewText>,
}

pub type Decided = Result<Outcome, Stop<Infallible>>;

impl World {
    /// 最初の管理者だけがいる。
    pub fn new() -> Self {
        let mut world = Self {
            now: Overlay::new(&Empty),
            ids: Counter(1000),
            actors: Vec::new(),
            projects: Vec::new(),
            texts: BTreeMap::new(),
        };
        let first = init(&world.now, &mut world.ids, &first("名前")).unwrap();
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
        decide(&self.now, &mut self.ids, request, op)
    }

    pub fn apply(&mut self, outcome: &Outcome) {
        for change in &outcome.changes {
            match change {
                Change::Text(text) => drop(self.texts.insert(text.id, text.clone())),
                Change::Make(Object::Actor(own)) => self.actors.push(own.id),
                Change::Make(Object::Project(own)) => self.projects.push(own.id),
                _ => {}
            }
            self.now.push(change.clone()).unwrap();
        }
    }

    pub fn run(&mut self, request: &Request, op: &Op) -> Outcome {
        let outcome = self
            .decide(request, op)
            .unwrap_or_else(|stop| panic!("{stop:?} {op:?}"));
        self.apply(&outcome);
        outcome
    }

    pub fn actor(&self, id: ActorId) -> Actor {
        match self.now.object(id.into()).unwrap() {
            Some(Object::Actor(own)) => own,
            other => panic!("{other:?}"),
        }
    }

    pub fn project(&self, id: ProjectId) -> Project {
        match self.now.object(id.into()).unwrap() {
            Some(Object::Project(own)) => own,
            other => panic!("{other:?}"),
        }
    }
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

pub fn deny(provider: &str) -> Ai {
    let own = [(Provider::new(provider), Permission::Deny)];
    Ai::new(Permission::Allow, own.into())
}
