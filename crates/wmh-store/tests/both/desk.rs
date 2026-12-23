use wmh_rules::change::{Change, Event, EventKind, Field, NewText, State, Value};
use wmh_rules::ids::*;
use wmh_rules::refs::{Obj, Ref};
use wmh_rules::rows::*;
use wmh_store::{ChangeError, DbView, StoreError};

use super::Both;

/// 手で作った変更を当てるための、対象と補助
pub struct Desk {
    pub both: Both,
    /// 今の状態。当てた変更に合わせて進める
    pub task: Task,
    pub goal: Goal,
}

impl Desk {
    pub fn new(name: &str) -> Self {
        let both = Both::with_nodes(name);
        let object = |at: usize| both.world.objects[&both.world.nodes[at].into()].clone();
        // 子のない作業と、子の目標を必要とする目標
        let (Object::Goal(goal), Object::Task(task)) = (object(1), object(4)) else {
            panic!("置いた順が違う")
        };
        Self { both, task, goal }
    }

    pub fn other_task(&self) -> TaskId {
        match self.both.world.nodes[3] {
            Node::Task(id) => id,
            other => panic!("{other:?}"),
        }
    }

    pub fn child(&self) -> GoalId {
        match self.both.world.nodes[0] {
            Node::Goal(id) => id,
            other => panic!("{other:?}"),
        }
    }

    pub fn text(&mut self, of: impl Into<Obj>, field: Field) -> (TextId, Change) {
        let id = TextId(self.both.id());
        let own = NewText {
            id,
            of: of.into(),
            field,
            body: format!("架空の{}", field.name()),
            audience: None,
        };
        (id, Change::Text(own))
    }

    pub fn input(&mut self, from: impl Into<Obj>, role: Role) -> (RefId, Change) {
        let id = RefId(self.both.id());
        let to = Ref::Wmh(self.child().into(), None, None);
        let from = from.into();
        (id, Change::Add(Fixed::Ref { id, from, role, to }))
    }

    pub fn put_task(&self, edit: impl FnOnce(&mut TaskNow)) -> Task {
        let mut task = self.task.clone();
        task.now.held.rev.0 += 1;
        edit(&mut task.now);
        task
    }

    pub fn put_goal(&self, edit: impl FnOnce(&mut GoalNow)) -> Goal {
        let mut goal = self.goal.clone();
        goal.now.held.rev.0 += 1;
        edit(&mut goal.now);
        goal
    }

    /// 目的、条件、資料のある定義と、それが指す文章と参照
    pub fn task_def(&mut self, condition: ConditionId) -> (TaskDef, Vec<Change>) {
        let id = self.task.id;
        let [purpose, scope, into, first] = [
            Field::Purpose,
            Field::Scope,
            Field::IntegrateInto,
            Field::Condition,
        ]
        .map(|field| self.text(id, field));
        let second = self.text(id, Field::Condition);
        let inputs = [0, 1].map(|_| self.input(id, Role::Input));
        let def = TaskDef {
            purpose: Some(purpose.0),
            scope: Some(scope.0),
            out_of_scope: None,
            conditions: vec![
                (ConditionId(self.both.id()), first.0),
                (condition, second.0),
            ],
            // 並びの順は、IDの順と違ってよい
            inputs: vec![inputs[1].0, inputs[0].0],
            integrate_into: Some(into.0),
        };
        let mut changes = vec![purpose.1, scope.1, into.1, first.1, second.1];
        changes.extend(inputs.map(|(_, change)| change));
        (def, changes)
    }

    pub fn criterion(
        &mut self,
        id: CriterionId,
        revision: u32,
        requires: &[GoalId],
    ) -> Vec<Change> {
        let goal = self.goal.id;
        let (text, change) = self.text(goal, Field::Criterion);
        let requires = requires.into();
        let own = Fixed::Criterion {
            id,
            revision,
            goal,
            text,
            requires,
        };
        vec![change, Change::Add(own)]
    }

    /// 今の作業を `to` に置き換える変更。状態が変わるなら、履歴も付ける
    pub fn move_task(&self, to: &Task) -> Vec<Change> {
        let (from, state) = (self.task.now.state, to.now.state);
        let put = Change::Put(Row::Task(to.id, to.now.clone()));
        let told = turned(
            EventKind::State,
            to.id,
            State::Task(from),
            State::Task(state),
        );
        if from == state {
            vec![put]
        } else {
            vec![put, told]
        }
    }

    /// 今の目標を置き換える変更。同じ
    pub fn move_goal(&self, to: &Goal) -> Vec<Change> {
        let (from, state) = (self.goal.now.state, to.now.state);
        let put = Change::Put(Row::Goal(to.id, to.now.clone()));
        let told = turned(
            EventKind::State,
            to.id,
            State::Goal(from),
            State::Goal(state),
        );
        if from == state {
            vec![put]
        } else {
            vec![put, told]
        }
    }

    pub fn refuse(&mut self, name: &str, changes: impl FnOnce(Act) -> Vec<Change>) {
        let before = self.both.dump();
        let done = self.both.hand(changes);
        let internal = matches!(done, Err(ChangeError::Store(StoreError::Internal(_))));
        assert!(internal, "{name}: {done:?}");
        assert!(self.both.dump() == before, "{name}: 残った");
    }

    pub fn read<T>(&self, read: impl FnOnce(&DbView) -> Result<T, StoreError>) -> T {
        self.both.store.read(read).unwrap()
    }
}

pub fn ver(number: u32) -> Ver {
    Ver::new(number).unwrap()
}

pub fn task_version(task: TaskId, number: u32, def: &TaskDef, act: Act) -> Change {
    Change::Add(Fixed::TaskVersion {
        task,
        version: ver(number),
        def: def.clone(),
        act,
    })
}

pub fn goal_version(goal: GoalId, number: u32, def: &GoalDef, act: Act) -> Change {
    Change::Add(Fixed::GoalVersion {
        goal,
        version: ver(number),
        def: def.clone(),
        act,
    })
}

/// 状態が移った履歴
pub fn turned(kind: EventKind, obj: impl Into<Obj>, from: State, to: State) -> Change {
    Change::Event(Event {
        kind,
        obj: obj.into(),
        version: None,
        field: None,
        from: Some(Value::State(from)),
        to: Some(Value::State(to)),
        reason: None,
    })
}

pub fn make_ready(now: &mut TaskNow, number: u32) {
    (now.state, now.draft) = (TaskState::Ready, None);
    now.version = Version {
        now: Some(ver(number)),
        used: number,
    };
}
