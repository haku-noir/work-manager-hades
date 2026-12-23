//! 目標と作業の決まった版、条件、資料、担当、結び付き、待つ理由。規則にまだ操作がないので、試験の
//! 世界に置いた対象に、手で作った変更を当てる。

use wmh_rules::View;
use wmh_rules::change::{Change, Event, EventKind, Field, NewText};
use wmh_rules::ids::*;
use wmh_rules::refs::{Obj, Ref};
use wmh_rules::rows::*;
use wmh_store::{ChangeError, StoreError};

mod both;

use both::{Both, tied};

struct Desk {
    both: Both,
    /// 今の状態。当てた変更に合わせて進める
    task: Task,
    goal: Goal,
}

impl Desk {
    fn new(name: &str) -> Self {
        let both = Both::with_nodes(name);
        let object = |at: usize| both.world.objects[&both.world.nodes[at].into()].clone();
        // 子のない作業と、子の目標を必要とする目標
        let (Object::Goal(goal), Object::Task(task)) = (object(1), object(4)) else {
            panic!("置いた順が違う")
        };
        Self { both, task, goal }
    }

    fn other_task(&self) -> TaskId {
        match self.both.world.nodes[3] {
            Node::Task(id) => id,
            other => panic!("{other:?}"),
        }
    }

    fn child(&self) -> GoalId {
        match self.both.world.nodes[0] {
            Node::Goal(id) => id,
            other => panic!("{other:?}"),
        }
    }

    fn text(&mut self, of: impl Into<Obj>, field: Field) -> (TextId, Change) {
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

    fn input(&mut self, from: impl Into<Obj>, role: Role) -> (RefId, Change) {
        let id = RefId(self.both.id());
        let to = Ref::Wmh(self.child().into(), None, None);
        let from = from.into();
        (id, Change::Add(Fixed::Ref { id, from, role, to }))
    }

    fn put_task(&self, edit: impl FnOnce(&mut TaskNow)) -> Task {
        let mut task = self.task.clone();
        task.now.held.rev.0 += 1;
        edit(&mut task.now);
        task
    }

    fn put_goal(&self, edit: impl FnOnce(&mut GoalNow)) -> Goal {
        let mut goal = self.goal.clone();
        goal.now.held.rev.0 += 1;
        edit(&mut goal.now);
        goal
    }

    /// 目的、条件、資料のある定義と、それが指す文章と参照
    fn task_def(&mut self, condition: ConditionId) -> (TaskDef, Vec<Change>) {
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

    fn criterion(&mut self, id: CriterionId, revision: u32, requires: &[GoalId]) -> Vec<Change> {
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

    fn refuse(&mut self, name: &str, changes: impl FnOnce(Act) -> Vec<Change>) {
        let before = self.both.dump();
        let done = self.both.hand(changes);
        let internal = matches!(done, Err(ChangeError::Store(StoreError::Internal(_))));
        assert!(internal, "{name}: {done:?}");
        assert!(self.both.dump() == before, "{name}: 残った");
    }

    fn read<T>(&self, read: impl FnOnce(&wmh_store::DbView) -> Result<T, StoreError>) -> T {
        self.both.store.read(read).unwrap()
    }
}

fn ver(number: u32) -> Ver {
    Ver::new(number).unwrap()
}

fn task_version(task: TaskId, number: u32, def: &TaskDef, act: Act) -> Change {
    Change::Add(Fixed::TaskVersion {
        task,
        version: ver(number),
        def: def.clone(),
        act,
    })
}

fn goal_version(goal: GoalId, number: u32, def: &GoalDef, act: Act) -> Change {
    Change::Add(Fixed::GoalVersion {
        goal,
        version: ver(number),
        def: def.clone(),
        act,
    })
}

fn make_ready(now: &mut TaskNow, number: u32) {
    (now.state, now.draft) = (TaskState::Ready, None);
    now.version = Version {
        now: Some(ver(number)),
        used: number,
    };
}

/// 下書きの定義も、決まった版も、並びの順のまま読み戻せる。新しい版は、前の版を変えない
#[test]
fn task_definitions_become_versions() {
    let mut desk = Desk::new("task-versions");
    let (id, condition) = (desk.task.id, ConditionId(desk.both.id()));
    let (draft, changes) = desk.task_def(condition);
    let task = desk.put_task(|now| now.draft = Some(draft.clone()));
    let put = Change::Put(Row::Task(id, task.now.clone()));
    desk.both.hand(|_| [changes, vec![put]].concat()).unwrap();
    desk.task = task;
    assert_eq!(
        desk.read(|view| view.object(id.into())),
        Some(Object::Task(desk.task.clone()))
    );
    assert_eq!(
        desk.read(|view| view.task_definition(id, None)),
        Some(draft.clone())
    );

    // 同じ条件のIDを、次の版でも使う
    let (next, mut changes) = desk.task_def(condition);
    for (number, def) in [(1, &draft), (2, &next)] {
        let task = desk.put_task(|now| make_ready(now, number));
        let put = Change::Put(Row::Task(id, task.now.clone()));
        let texts = if number == 2 {
            std::mem::take(&mut changes)
        } else {
            Vec::new()
        };
        let made = |act| [texts, vec![task_version(id, number, def, act), put]].concat();
        desk.both.hand(made).unwrap();
        desk.task = task;
        let now = desk.read(|view| view.object(id.into()));
        assert_eq!(now, Some(Object::Task(desk.task.clone())));
        assert_eq!(desk.read(|view| view.task_definition(id, None)), None);
    }
    let read = |number| desk.read(|view| view.task_definition(id, Some(ver(number))));
    assert_eq!((read(1), read(2), read(3)), (Some(draft), Some(next), None));
}

/// 目標の上下は、今の版の条件だけで決まる
#[test]
fn goals_are_above_only_by_their_present_version() {
    let mut desk = Desk::new("goal-versions");
    let (id, child) = (desk.goal.id, desk.child());
    let first = desk.goal.now.draft.clone().unwrap();
    let (criterion, _) = first.criteria[0];
    // 2版では、同じ条件の改訂で、必要な子を外す
    let revised = desk.criterion(criterion, 2, &[]);
    let (outcome, text) = desk.text(id, Field::Outcome);
    let second = GoalDef {
        outcome: Some(outcome),
        criteria: vec![(criterion, 2)],
        ..first.clone()
    };
    let steps = [
        (1, &first, Vec::new(), vec![Node::Goal(child)]),
        (2, &second, [revised, vec![text]].concat(), Vec::new()),
    ];
    for (number, def, extra, below) in steps {
        let goal = desk.put_goal(|now| {
            (now.state, now.draft) = (GoalState::Active, None);
            now.version = Version {
                now: Some(ver(number)),
                used: number,
            };
        });
        let put = Change::Put(Row::Goal(id, goal.now.clone()));
        let made = |act| [extra, vec![goal_version(id, number, def, act), put]].concat();
        desk.both.hand(made).unwrap();
        desk.goal = goal;
        let now = desk.read(|view| view.object(id.into()));
        assert_eq!(now, Some(Object::Goal(desk.goal.clone())));
        assert_eq!(desk.read(|view| view.below(Node::Goal(id))), below);
        let above = desk.read(|view| view.above(Node::Goal(child)));
        assert_eq!(above.contains(&Node::Goal(id)), !below.is_empty());
        let read = desk.read(|view| view.goal_definition(id, Some(ver(number))));
        assert_eq!(read.as_ref(), Some(def));
    }
    let read = desk.read(|view| view.goal_definition(id, Some(ver(1))));
    assert_eq!(read, Some(first));
}

/// 結び付きは、結ぶ・外すがそのまま `above`、`below`、`linked` に出る
#[test]
fn links_can_be_made_and_removed() {
    let mut desk = Desk::new("links");
    let (task, on, goal) = (desk.task.id, desk.other_task(), desk.child());
    let project = desk.both.world.projects[0];
    let (into, text) = desk.text(on, Field::IntegrateInto);
    let edges = [
        Edge::Project {
            project,
            obj: task.into(),
        },
        Edge::Project {
            project,
            obj: goal.into(),
        },
        Edge::TaskGoal { task, goal },
        Edge::Dependency {
            task,
            on,
            into: Some(into),
        },
    ];
    let view = |desk: &Desk| {
        desk.read(|view| {
            Ok((
                view.linked(project.into())?,
                view.linked(goal.into())?.contains(&task.into()),
                view.above(Node::Task(task))?,
                view.below(Node::Goal(goal))?.contains(&Node::Task(task)),
            ))
        })
    };
    let nothing = (vec![], false, vec![], false);
    assert_eq!(view(&desk), nothing);
    let links = edges.clone().map(Change::Link);
    let told = |changes: &[Change]| changes.iter().filter_map(tied).map(Change::Event).collect();
    let mut events: Vec<Change> = told(&links);
    desk.both
        .hand(|_| [vec![text], links.to_vec(), events.clone()].concat())
        .unwrap();
    let (records, linked, above, below) = view(&desk);
    assert_eq!(records.len(), 2);
    assert!(records.contains(&task.into()) && records.contains(&goal.into()));
    assert_eq!((linked, above, below), (true, vec![Node::Goal(goal)], true));
    for edge in edges.clone() {
        let link = Change::Link(edge);
        let event = told(std::slice::from_ref(&link));
        desk.refuse("二度結ぶ", |_| [vec![link], event].concat());
    }
    let other = Edge::Dependency {
        task,
        on,
        into: None,
    };
    let unlink = Change::Unlink(other);
    let event = told(std::slice::from_ref(&unlink));
    desk.refuse("違う取り込み先で外す", |_| {
        [vec![unlink], event].concat()
    });

    // 結んだ・外した組と、履歴は、一つずつ合う
    let unlinks = edges.clone().map(Change::Unlink);
    events = told(&unlinks);
    for at in 0..unlinks.len() {
        let one = vec![unlinks[at].clone()];
        desk.refuse("履歴のない結び付き", |_| one.clone());
        let other = events[(at + 1) % events.len()].clone();
        desk.refuse("違う組の履歴", |_| {
            [one.clone(), vec![other]].concat()
        });
        let own = events[at].clone();
        desk.refuse("外していない履歴", |_| vec![own.clone()]);
        desk.refuse("二つある履歴", |_| {
            [one.clone(), vec![own.clone(), own.clone()]].concat()
        });
        let Change::Event(mut turned) = own else {
            panic!("{own:?}")
        };
        (turned.from, turned.to) = (turned.to, turned.from);
        desk.refuse("結んだことにした履歴", |_| {
            [one, vec![Change::Event(turned)]].concat()
        });
    }
    desk.both
        .hand(|_| [unlinks.to_vec(), events].concat())
        .unwrap();
    assert_eq!(view(&desk), nothing);
    for edge in edges {
        let unlink = Change::Unlink(edge);
        let event = told(std::slice::from_ref(&unlink));
        desk.refuse("ない結び付きを外す", |_| {
            [vec![unlink], event].concat()
        });
    }
    // 子の作業も、下の対象になる
    let parent = desk.both.world.nodes[2];
    let children = desk.read(|view| view.linked(parent.into()));
    assert_eq!(children, [on.into()]);
}

/// WMH-13、36。使った番号の上限は減らず、新しい版は、それより大きい番号で、今の版になる
#[test]
fn wmh_36_version_numbers_are_never_used_again() {
    let mut desk = Desk::new("numbers");
    let (id, condition) = (desk.task.id, ConditionId(desk.both.id()));
    let (def, texts) = desk.task_def(condition);
    // 控えから戻した後は、番号が飛ぶ
    for number in [1, 3] {
        let task = desk.put_task(|now| make_ready(now, number));
        let put = Change::Put(Row::Task(id, task.now.clone()));
        let texts = if number == 1 {
            texts.clone()
        } else {
            Vec::new()
        };
        desk.both
            .hand(|act| [texts, vec![task_version(id, number, &def, act), put]].concat())
            .unwrap();
        desk.task = task;
    }
    let version = |now, used| Version {
        now: Some(ver(now)),
        used,
    };
    for (name, added, now) in [
        ("欠番の版", Some(2), version(2, 3)),
        ("欠番の版と、進めた上限", Some(2), version(2, 4)),
        ("今の版にならない版", Some(4), version(3, 4)),
        ("今の版と違う版", Some(4), version(5, 5)),
        ("減った上限", None, version(1, 1)),
        ("前の版に戻す", None, version(1, 3)),
        ("消えた今の版", None, Version { now: None, used: 3 }),
    ] {
        let task = desk.put_task(|own| own.version = now);
        desk.refuse(name, |act| {
            let added = added.map(|number| task_version(id, number, &def, act));
            let put = Change::Put(Row::Task(id, task.now));
            added.into_iter().chain([put]).collect()
        });
    }
    desk.refuse("更新しない対象の版", |act| {
        vec![task_version(id, 4, &def, act)]
    });

    // 版を足さずに、上限だけを進めることはできる
    let task = desk.put_task(|own| own.version = version(3, 9));
    let put = Change::Put(Row::Task(id, task.now.clone()));
    desk.both.hand(|_| vec![put]).unwrap();
    desk.task = task;
    let task = desk.put_task(|own| own.version = version(3, 8));
    desk.refuse("上限だけを減らす", |_| {
        vec![Change::Put(Row::Task(id, task.now))]
    });
    let task = desk.put_task(|own| own.version = version(7, 9));
    desk.refuse("飛ばした番号の版", |act| {
        vec![
            task_version(id, 7, &def, act),
            Change::Put(Row::Task(id, task.now)),
        ]
    });
}

/// 条件のIDは、下書きから消えた後も、ほかの作業では使えない。元の作業では、また使える
#[test]
fn a_condition_keeps_its_task_after_it_is_dropped() {
    let mut desk = Desk::new("dropped-condition");
    let (id, other) = (desk.task.id, desk.other_task());
    let condition = ConditionId(desk.both.id());
    let set = |desk: &mut Desk, used: bool| {
        let (text, change) = desk.text(id, Field::Condition);
        let task = desk.put_task(|now| {
            let own = used.then_some((condition, text));
            now.draft.as_mut().unwrap().conditions = own.into_iter().collect();
        });
        let put = Change::Put(Row::Task(id, task.now.clone()));
        desk.both.hand(|_| vec![change, put]).unwrap();
        desk.task = task;
    };
    set(&mut desk, true);
    set(&mut desk, false);
    let Object::Task(mut own) = desk.both.world.objects[&other.into()].clone() else {
        panic!("作業ではない")
    };
    let (text, change) = desk.text(other, Field::Condition);
    own.now.held.rev.0 += 1;
    own.now.draft.as_mut().unwrap().conditions = vec![(condition, text)];
    desk.refuse("ほかの作業で使っていた条件のID", |_| {
        vec![change, Change::Put(Row::Task(other, own.now))]
    });
    set(&mut desk, true);
}

/// 一つの操作で書いた理由は、その操作で変わったほかの対象の履歴からも指せる
#[test]
fn a_reason_is_shared_only_within_its_operation() {
    let mut desk = Desk::new("reasons");
    let (task, goal) = (desk.task.id, desk.goal.id);
    let told = |of: Obj, reason| {
        let own = Event {
            kind: EventKind::Visibility,
            obj: of,
            version: None,
            field: None,
            from: None,
            to: None,
            reason: Some(reason),
        };
        Change::Event(own)
    };
    let puts = |desk: &Desk| {
        let (task, goal) = (desk.put_task(|_| ()), desk.put_goal(|_| ()));
        let puts = [
            Row::Task(task.id, task.now.clone()),
            Row::Goal(goal.id, goal.now.clone()),
        ];
        (task, goal, puts.map(Change::Put))
    };
    let (_, _, [put_task, put_goal]) = puts(&desk);
    let (reason, text) = desk.text(task, Field::Reason);
    let own = vec![text.clone(), put_task.clone(), told(goal.into(), reason)];
    desk.refuse("変わっていない対象の理由", |_| own);
    let (note, other) = desk.text(task, Field::Note);
    let own = vec![
        other,
        put_task.clone(),
        put_goal.clone(),
        told(goal.into(), note),
    ];
    desk.refuse("理由でない文章", |_| own);

    let shared = vec![
        text,
        put_task,
        put_goal,
        told(task.into(), reason),
        told(goal.into(), reason),
    ];
    // 共有できるのは、公開範囲の履歴だけ
    let mut wrong = shared.clone();
    if let Some(Change::Event(own)) = wrong.last_mut() {
        own.kind = EventKind::State;
    }
    desk.refuse("公開範囲でない履歴の、ほかの対象の理由", |_| wrong);
    desk.both.hand(|_| shared).unwrap();
    (desk.task, desk.goal, _) = puts(&desk);
    let (_, _, puts) = puts(&desk);
    for of in [task.into(), goal.into()] {
        let own = [puts.to_vec(), vec![told(of, reason)]].concat();
        desk.refuse("前の操作の理由", |_| own);
    }
}

/// 担当の記録は、今の担当と合う。前の担当の記録は残る
#[test]
fn assignments_follow_the_present_assignee() {
    let mut desk = Desk::new("assignments");
    let (id, on) = (desk.task.id, Node::Task(desk.task.id));
    let [first, second] = [2, 4].map(|at| desk.both.world.actors[at]);
    for to in [Some(first), Some(second), None, Some(first)] {
        let task = desk.put_task(|now| now.assignee = to);
        let put = Change::Put(Row::Task(id, task.now.clone()));
        let assign = |act| Change::Add(Fixed::Assignment { on, to, act });
        let only = put.clone();
        desk.refuse("記録のない担当", |_| vec![only]);
        desk.refuse("担当のない記録", |act| vec![assign(act)]);
        desk.both.hand(|act| vec![assign(act), put]).unwrap();
        desk.task = task;
        let now = desk.read(|view| view.object(id.into()));
        assert_eq!(now, Some(Object::Task(desk.task.clone())));
    }
    let count: i64 = desk
        .both
        .raw()
        .query_row("SELECT count(*) FROM assignments", [], |row| row.get(0))
        .unwrap();
    assert_eq!(count, 4);
}

fn wait_for(id: WaitId, task: TaskId, text: TextId, act: Act) -> Wait {
    Wait {
        id,
        task,
        on: None,
        text: Some(text),
        blocks: true,
        act,
    }
}

/// WMH-5、12、13。形の合わない版、並び、結び付きは、何も残さない
#[test]
fn wmh_12_definitions_that_do_not_fit_leave_nothing() {
    let mut desk = Desk::new("unfit-definitions");
    let (id, goal, other) = (desk.task.id, desk.goal.id, desk.other_task());
    let condition = ConditionId(desk.both.id());
    let (def, texts) = desk.task_def(condition);
    let ready = |desk: &Desk, number| {
        let task = desk.put_task(|now| make_ready(now, number));
        Change::Put(Row::Task(desk.task.id, task.now))
    };

    // ほかの作業のもの
    type Swap = fn(&mut TaskDef, TextId, RefId);
    let swaps: [(&str, Field, Role, bool, Swap); 5] = [
        (
            "ほかの作業の文章",
            Field::Purpose,
            Role::Input,
            true,
            |def, text, _| {
                def.purpose = Some(text);
            },
        ),
        (
            "違う項目の条件",
            Field::Purpose,
            Role::Input,
            false,
            |def, text, _| {
                def.conditions[0].1 = text;
            },
        ),
        (
            "ほかの作業の資料",
            Field::Purpose,
            Role::Input,
            true,
            |def, _, input| {
                def.inputs[0] = input;
            },
        ),
        (
            "資料でない参照",
            Field::Purpose,
            Role::Related,
            false,
            |def, _, input| {
                def.inputs[0] = input;
            },
        ),
        (
            "同じ条件が二つ",
            Field::Purpose,
            Role::Input,
            false,
            |def, _, _| {
                def.conditions[0].0 = def.conditions[1].0;
            },
        ),
    ];
    for (name, field, role, elsewhere, swap) in swaps {
        let of = if elsewhere { other } else { id };
        let (text, first) = desk.text(of, field);
        let (input, second) = desk.input(of, role);
        let mut wrong = def.clone();
        swap(&mut wrong, text, input);
        let put = ready(&desk, 1);
        let texts = texts.clone();
        desk.refuse(name, |act| {
            let own = vec![first, second, task_version(id, 1, &wrong, act), put];
            [texts, own].concat()
        });
    }

    // 版の番号
    let put = ready(&desk, 1);
    desk.refuse("定義のない版", |_| vec![put]);
    let own = texts.clone();
    desk.refuse("使った番号にない版", |act| {
        [own, vec![task_version(id, 1, &def, act)]].concat()
    });

    // 条件のIDは、改訂をまたいで同じ目標のもの
    let child = desk.child();
    let (text, first) = desk.text(child, Field::Criterion);
    let (criterion, _) = desk.goal.now.draft.clone().unwrap().criteria[0];
    let revised = |goal, text, requires| {
        Change::Add(Fixed::Criterion {
            id: criterion,
            revision: 2,
            goal,
            text,
            requires,
        })
    };
    desk.refuse("ほかの目標の条件のID", |_| {
        vec![first, revised(child, text, vec![])]
    });
    let (text, first) = desk.text(goal, Field::Criterion);
    desk.refuse("自分を必要とする目標", |_| {
        vec![first, revised(goal, text, vec![goal])]
    });

    // 結び付き、担当、待つ理由
    let own = Edge::Dependency {
        task: id,
        on: id,
        into: None,
    };
    desk.refuse("自分への依存", |_| vec![Change::Link(own)]);
    let task = desk.put_task(|now| now.parent = Some(id));
    desk.refuse("自分の下", |_| {
        vec![Change::Put(Row::Task(id, task.now))]
    });
    let obj = TaskId(desk.both.id()).into();
    let project = desk.both.world.projects[0];
    desk.refuse("ない対象を結ぶ", |_| {
        vec![Change::Link(Edge::Project { project, obj })]
    });
    let (doc, to) = (desk.both.world.nodes[5], Some(desk.both.world.actors[2]));
    desk.refuse("文書の担当", |act| {
        vec![Change::Add(Fixed::Assignment { on: doc, to, act })]
    });
    let wait = WaitId(desk.both.id());
    let (text, first) = desk.text(other, Field::Wait);
    desk.refuse("ほかの作業の理由", |act| {
        vec![
            first,
            Change::Add(Fixed::Wait(wait_for(wait, id, text, act))),
        ]
    });
    desk.refuse("ない理由を外す", |act| {
        vec![Change::End(End::Wait { id: wait, act })]
    });

    // ほかの作業が使っている条件のID
    let put = ready(&desk, 1);
    let own = texts.clone();
    desk.both
        .hand(|act| [own, vec![task_version(id, 1, &def, act), put]].concat())
        .unwrap();
    let Object::Task(mut second) = desk.both.world.objects[&other.into()].clone() else {
        panic!("作業ではない")
    };
    let (text, first) = desk.text(other, Field::Condition);
    second.now.held.rev.0 += 1;
    second.now.draft.as_mut().unwrap().conditions = vec![(condition, text)];
    desk.refuse("ほかの作業の条件のID", |_| {
        vec![first, Change::Put(Row::Task(other, second.now))]
    });
}

/// WMH-13。決まった版、担当、待つ理由は、消すことも、書き換えることも、並びに足すこともできない
#[test]
fn wmh_13_versions_cannot_be_rewritten() {
    let mut desk = Desk::new("kept-versions");
    let (id, goal) = (desk.task.id, desk.goal.id);
    let condition = ConditionId(desk.both.id());
    let (def, texts) = desk.task_def(condition);
    let (wait, (text, reason)) = (WaitId(desk.both.id()), desk.text(id, Field::Wait));
    let to = Some(desk.both.world.actors[2]);
    let task = desk.put_task(|now| {
        make_ready(now, 1);
        now.assignee = to;
    });
    let owner = desk.put_goal(|now| {
        (now.state, now.draft) = (GoalState::Active, None);
        (now.version.now, now.version.used) = (Some(ver(1)), 1);
    });
    let goal_def = desk.goal.now.draft.clone().unwrap();
    let on = Node::Task(id);
    let made = |act| {
        let own = vec![
            reason,
            task_version(id, 1, &def, act),
            Change::Put(Row::Task(id, task.now)),
            goal_version(goal, 1, &goal_def, act),
            Change::Put(Row::Goal(goal, owner.now)),
            Change::Add(Fixed::Assignment { on, to, act }),
            Change::Add(Fixed::Wait(wait_for(wait, id, text, act))),
        ];
        [texts, own].concat()
    };
    desk.both.hand(made).unwrap();
    let ended = desk
        .both
        .hand(|act| vec![Change::End(End::Wait { id: wait, act })])
        .unwrap();
    desk.refuse("二度外す", |act| {
        vec![Change::End(End::Wait { id: wait, act })]
    });

    let conn = desk.both.raw();
    let waited: String = conn
        .query_row("SELECT ended_op FROM task_waits", [], |row| row.get(0))
        .unwrap();
    assert_eq!(waited, ended.op.0.to_string());
    conn.pragma_update(None, "recursive_triggers", 1).unwrap();
    conn.pragma_update(None, "foreign_keys", 0).unwrap();
    let before = desk.both.dump();
    for (table, kept) in [
        ("task_versions", "version = 1"),
        ("acceptance_conditions", "version = 1"),
        ("task_inputs", "version = 1"),
        ("goal_versions", "version = 1"),
        ("goal_version_criteria", "version = 1"),
        ("goal_requirements", "1"),
        ("assignments", "1"),
        ("task_waits", "1"),
    ] {
        for sql in [
            format!("DELETE FROM {table} WHERE {kept}"),
            format!("REPLACE INTO {table} SELECT * FROM {table} WHERE {kept} LIMIT 1"),
            format!("UPDATE {table} SET rowid = rowid + 100 WHERE {kept}"),
        ] {
            assert!(conn.execute(&sql, []).is_err(), "{sql}");
        }
    }
    // 決まった並びの後ろに、足すこともできない
    for (table, columns) in [
        (
            "acceptance_conditions(task, version, no, id, text)",
            "task, version, 9, 'NEW' || substr(id, 4), text FROM acceptance_conditions",
        ),
        (
            "goal_version_criteria(goal, version, no, criterion, revision)",
            "goal, version, 9, 'NEW' || substr(criterion, 4), revision FROM goal_version_criteria",
        ),
        (
            "task_inputs(task, version, no, ref)",
            "task, version, 9, 'NEW' || substr(ref, 4) FROM task_inputs",
        ),
        (
            "goal_requirements(goal, criterion, revision, no, child)",
            "goal, criterion, revision, 9, 'NEW' || substr(child, 4)
             FROM goal_requirements JOIN goal_version_criteria USING (goal, criterion, revision)",
        ),
    ] {
        let sql = format!("INSERT INTO {table} SELECT {columns} WHERE version = 1 LIMIT 1");
        let refused = conn.execute(&sql, []).unwrap_err().to_string();
        assert!(
            refused.contains("残した行は変えられない"),
            "{sql}: {refused}"
        );
    }
    for link in ["project_links", "task_goals", "task_dependencies"] {
        let sql = format!("UPDATE {link} SET op_id = 'x'");
        let rows: i64 = conn
            .query_row(&format!("SELECT count(*) FROM {link}"), [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(conn.execute(&sql, []).is_err(), rows > 0, "{sql}");
    }
    assert!(desk.both.dump() == before);

    // 条件の文章が、その対象の、条件の項目のものであることも、DBが守る
    for (table, sql) in [
        (
            "acceptance_conditions",
            "INSERT INTO acceptance_conditions(task, version, no, id, text)
             SELECT task, 0, 9, id, ?1 FROM acceptance_conditions LIMIT 1",
        ),
        (
            "criteria",
            "INSERT INTO criteria(id, revision, goal, text, op_id)
             SELECT id, 9, goal, ?1, op_id FROM criteria LIMIT 1",
        ),
    ] {
        for field in ["condition", "criterion", "title"] {
            conn.execute_batch("BEGIN").unwrap();
            let text: String = conn
                .query_row(
                    "SELECT id FROM texts WHERE field = ?1 ORDER BY id DESC LIMIT 1",
                    [field],
                    |row| row.get(0),
                )
                .unwrap();
            conn.execute(sql, [text]).unwrap();
            let broken: i64 = conn
                .query_row(
                    "SELECT count(*) FROM pragma_foreign_key_check(?1) WHERE parent = 'texts'",
                    [table],
                    |row| row.get(0),
                )
                .unwrap();
            conn.execute_batch("ROLLBACK").unwrap();
            let own = (table, field) == ("acceptance_conditions", "condition");
            // 目標の条件の文章は、選んだ1件が違う目標のものなので、どの項目でも合わない
            assert_eq!(broken == 0, own, "{table} {field}");
        }
    }
}
