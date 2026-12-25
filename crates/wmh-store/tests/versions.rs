//! 目標と作業の決まった版、条件、資料、担当、結び付き、待つ理由。
//! 規則が出さない形も断るかを見るので、試験の世界に置いた対象に、手で作った変更を当てる。

use wmh_rules::View;
use wmh_rules::change::{Change, Event, EventKind, Field, Value};
use wmh_rules::ids::*;
use wmh_rules::refs::{Obj, Ref};
use wmh_rules::rows::*;

mod both;

use both::desk::*;
use both::tied;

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
        let put = desk.move_task(&task);
        let texts = if number == 2 {
            std::mem::take(&mut changes)
        } else {
            Vec::new()
        };
        let made = |act| [texts, vec![task_version(id, number, def, act)], put].concat();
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
        let put = desk.move_goal(&goal);
        let made = |act| [extra, vec![goal_version(id, number, def, act)], put].concat();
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

/// WMH-11。結び付きは、結ぶ・外すがそのまま `above`、`below`、`linked` に出る。結んだ・外した対象の更新
/// 番号も増える
#[test]
fn wmh_11_links_can_be_made_and_removed() {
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
    let owners = [Obj::from(task), goal.into(), task.into(), task.into()];
    let puts = |desk: &Desk| [task.into(), goal.into()].map(|obj: Obj| desk.both.touched(obj));
    let untouched = "結び付きの対象の更新番号が、増えていない";
    for (link, event) in links.iter().zip(&events) {
        let own = [&text, link, event].map(Clone::clone);
        desk.refuse_because("更新しない対象を結ぶ", untouched, &own);
    }
    let put = puts(&desk);
    desk.hand(&[vec![text], links.to_vec(), events.clone(), put.to_vec()].concat());
    let (records, linked, above, below) = view(&desk);
    assert_eq!(records.len(), 2);
    assert!(records.contains(&task.into()) && records.contains(&goal.into()));
    assert_eq!((linked, above, below), (true, vec![Node::Goal(goal)], true));
    for edge in edges.clone() {
        let link = Change::Link(edge);
        let event = told(std::slice::from_ref(&link));
        let put = puts(&desk).to_vec();
        desk.refuse("二度結ぶ", |_| [vec![link], event, put].concat());
    }
    let other = Edge::Dependency {
        task,
        on,
        into: None,
    };
    let unlink = Change::Unlink(other);
    let event = told(std::slice::from_ref(&unlink));
    let put = puts(&desk).to_vec();
    desk.refuse("違う取り込み先で外す", |_| {
        [vec![unlink], event, put].concat()
    });

    // 結んだ・外した組と、履歴は、一つずつ合う
    let unlinks = edges.clone().map(Change::Unlink);
    events = told(&unlinks);
    let (untold, stray) = (
        "結び付きの変更が、履歴にない",
        "履歴の結び付きを、変えていない",
    );
    for at in 0..unlinks.len() {
        let put = desk.both.touched(owners[at]);
        let one = vec![unlinks[at].clone(), put.clone()];
        desk.refuse_because("履歴のない結び付き", untold, &one);
        let own = events[at].clone();
        let only = [one[0].clone(), own.clone()];
        desk.refuse_because("更新しない対象を外す", untouched, &only);
        let with = |more: &[Change]| [&one[..], more].concat();
        let other = events[(at + 1) % events.len()].clone();
        desk.refuse_because("違う組の履歴", untold, &with(&[other]));
        desk.refuse_because("外していない履歴", stray, &[own.clone(), put]);
        desk.refuse_because("二つある履歴", stray, &with(&[own.clone(), own.clone()]));
        let Change::Event(mut turned) = own else {
            panic!("{own:?}")
        };
        (turned.from, turned.to) = (turned.to, turned.from);
        let turned = Change::Event(turned);
        desk.refuse_because("結んだことにした履歴", untold, &with(&[turned]));
    }
    let put = puts(&desk).to_vec();
    desk.both
        .hand(|_| [unlinks.to_vec(), events, put].concat())
        .unwrap();
    assert_eq!(view(&desk), nothing);
    for edge in edges {
        let unlink = Change::Unlink(edge);
        let event = told(std::slice::from_ref(&unlink));
        let put = puts(&desk).to_vec();
        desk.refuse("ない結び付きを外す", |_| {
            [vec![unlink], event, put].concat()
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
        let put = desk.move_task(&task);
        let texts = if number == 1 {
            texts.clone()
        } else {
            Vec::new()
        };
        desk.both
            .hand(|act| [texts, vec![task_version(id, number, &def, act)], put].concat())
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

    // 上限には、使った版の番号も数える。更新番号より大きいことがある
    let limit = |desk: &Desk| -> i64 {
        let sql = "SELECT top FROM notes";
        let conn = desk.both.raw();
        conn.query_row(sql, [], |row| row.get(0)).unwrap()
    };
    assert_eq!(limit(&desk), 1000);
    let task = desk.put_task(|own| own.version = version(3, 1001));
    let put = Change::Put(Row::Task(id, task.now));
    desk.both.hand(|_| vec![put]).unwrap();
    assert_eq!(limit(&desk), 2000);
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

/// WMH-17。更新番号だけを進めてよいのは、子が増えたか減った親だけ。更新日時は、前の操作のまま
#[test]
fn wmh_17_only_a_parent_is_bumped_without_a_date() {
    let mut desk = Desk::new("bumped");
    let (task, parent) = (desk.task.id, desk.other_task());
    let updated = |desk: &Desk, id: TaskId| -> String {
        let sql = "SELECT updated_op FROM tasks WHERE id = ?1";
        let conn = desk.both.raw();
        let id = id.0.to_string();
        conn.query_row(sql, [id], |row| row.get(0)).unwrap()
    };
    let Object::Task(above) = desk.both.world.objects[&parent.into()].clone() else {
        panic!("作業ではない")
    };
    let next = Rev(above.now.held.rev.0 + 1);
    let bump = |rev| Change::Bump(parent.into(), rev);
    let mut dated = above.clone();
    dated.now.held.rev = next;
    let dated = Change::Put(Row::Task(parent, dated.now));

    let before = [task, parent].map(|id| updated(&desk, id));
    let moved = desk.put_task(|now| now.parent = Some(parent));
    let mut changes = desk.move_task(&moved);
    changes.push(Change::Event(Event {
        kind: EventKind::Link,
        obj: task.into(),
        version: None,
        field: None,
        from: None,
        to: Some(Value::Obj(parent.into())),
        reason: None,
    }));
    let with = |more: Vec<Change>| [changes.clone(), more].concat();

    let alone = "更新番号だけを進めた対象に、結び付きの変更がない";
    desk.refuse_because("子の変わらない対象", alone, &[bump(next)]);
    let own = desk.put_task(|_| ());
    let own = [desk.move_task(&own), vec![bump(next)]].concat();
    desk.refuse_because("ほかの作業だけが変わった", alone, &own);
    let twice = "更新番号だけを、二度進めている";
    desk.refuse_because("二度", twice, &with(vec![bump(next), bump(next)]));
    let after = with(vec![dated.clone(), bump(next)]);
    desk.refuse_because("内容を置き換えた後", twice, &after);
    desk.refuse_all("飛んだ番号", &with(vec![bump(Rev(next.0 + 1))]));
    desk.refuse_all("増えない番号", &with(vec![bump(above.now.held.rev)]));
    let mut more = dated.clone();
    if let Change::Put(Row::Task(_, now)) = &mut more {
        now.held.rev.0 += 1;
    }
    desk.refuse_all("続けて進めた番号", &with(vec![bump(next), more]));

    // 同じ操作で親自身も変わるなら、番号は1だけ増え、日時も進む
    let mut both = Desk::new("bumped-and-dated");
    both.hand(&with(vec![bump(next), dated]));
    let now = [task, parent].map(|id| updated(&both, id));
    assert_eq!(now[0], now[1]);

    desk.hand(&with(vec![bump(next)]));
    let now = [task, parent].map(|id| updated(&desk, id));
    assert_ne!(now[0], before[0]);
    assert_eq!(now[1], before[1]);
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

/// 待つ理由の履歴。足した文章を `to`、外した文章を `from` に入れる
fn waiting(task: TaskId, from: Option<TextId>, to: Option<TextId>) -> Change {
    Change::Event(Event {
        kind: EventKind::Link,
        obj: task.into(),
        version: None,
        field: Some(Field::Wait),
        from: from.map(Value::Text),
        to: to.map(Value::Text),
        reason: None,
    })
}

/// 待つ理由は、足したことも外したことも、履歴と、更新した作業に、一つずつ合う
#[test]
fn waits_are_told_one_by_one() {
    let mut desk = Desk::new("waits");
    let id = desk.task.id;
    let waits = [0, 1].map(|_| (WaitId(desk.both.id()), desk.text(id, Field::Wait)));
    let [(first, (one, _)), (second, (other, _))] = waits.clone();
    let act = desk.task.made;
    let mut changes = Vec::new();
    for (wait, (text, change)) in waits {
        let row = Change::Add(Fixed::Wait(wait_for(wait, id, text, act)));
        changes.extend([change, row, waiting(id, None, Some(text))]);
    }
    let task = desk.put_task(|_| ());
    changes.extend(desk.move_task(&task));
    let mut wrong = changes.clone();
    wrong[5] = waiting(id, Some(other), None);
    desk.refuse_all("足したのに、外した履歴", &wrong);
    wrong[5] = waiting(desk.other_task(), None, Some(other));
    desk.refuse_all("ほかの作業の履歴", &wrong);
    // 項目がなければ、結び付きの履歴になる
    wrong[5] = Change::Event(Event {
        field: None,
        ..told(EventKind::Link, id, None)
    });
    desk.refuse_all("項目のない履歴", &wrong);
    desk.hand_every_part("足す", &changes);
    desk.task = task;
    let read = desk.read(|view| view.waits(id));
    assert_eq!(
        read.iter().map(|own| own.id).collect::<Vec<_>>(),
        [first, second]
    );

    // 一つを外す。もう一つの理由の履歴では、代えられない
    let task = desk.put_task(|_| ());
    let end = Change::End(End::Wait { id: first, act });
    let put = desk.move_task(&task);
    let ending = |text| {
        [
            vec![end.clone(), waiting(id, Some(text), None)],
            put.clone(),
        ]
        .concat()
    };
    desk.refuse_all("残した理由の履歴", &ending(other));
    desk.hand_every_part("外す", &ending(one));
    let read = desk.read(|view| view.waits(id));
    assert_eq!(read.iter().map(|own| own.id).collect::<Vec<_>>(), [second]);
}

/// 結んだ参照の履歴。足した行を `to`、外した行を `from` に入れる
fn relating(obj: impl Into<Obj>, from: Option<RefId>, to: Option<RefId>) -> Change {
    Change::Event(Event {
        field: Some(Field::Reference),
        from: from.map(|id| Value::Record(id.0)),
        to: to.map(|id| Value::Record(id.0)),
        ..told(EventKind::Link, obj, None)
    })
}

/// 反映した場所と関係するものは、足したことも外したことも、履歴と、更新した対象に、一つずつ合う
#[test]
fn related_references_are_told_one_by_one() {
    let mut desk = Desk::new("related");
    let (id, act) = (desk.task.id, desk.task.made);
    // ほかの製品のものと、WMHのもの
    let (path, text) = desk.text(id, Field::Reference);
    let first = RefId(desk.both.id());
    let to = Ref::parse("git:9f1c2d3@1111aaaa:docs/list.md").unwrap();
    let (from, role) = (id.into(), Role::ReflectedIn);
    let outside = Change::Add(Fixed::Ref {
        id: first,
        from,
        role,
        to: to.map(|_| path),
    });
    let (second, inside) = desk.input(id, Role::Related);
    let task = desk.put_task(|_| ());
    let mut changes = vec![text, outside, relating(id, None, Some(first))];
    changes.extend([inside, relating(id, None, Some(second))]);
    changes.extend(desk.move_task(&task));
    let mut wrong = changes.clone();
    for (name, told) in [
        ("足したのに、外した履歴", relating(id, Some(second), None)),
        (
            "前と後の両方がある履歴",
            relating(id, Some(first), Some(second)),
        ),
        ("どちらもない履歴", relating(id, None, None)),
        (
            "ほかの作業の履歴",
            relating(desk.other_task(), None, Some(second)),
        ),
        // 項目がなければ、内容の元の履歴になる
        (
            "項目のない履歴",
            Change::Event(told(EventKind::Link, id, None)),
        ),
    ] {
        wrong[4] = told;
        desk.refuse_all(name, &wrong);
    }
    desk.hand_every_part("足す", &changes);
    desk.task = task;
    let read = |desk: &Desk| {
        let roles = [Role::ReflectedIn, Role::Related];
        roles.map(|role| desk.read(|view| view.related(id.into(), role)))
    };
    assert_eq!(read(&desk), [vec![first], vec![second]]);

    // 一つを外す。残した参照の履歴では、代えられない
    let task = desk.put_task(|_| ());
    let put = desk.move_task(&task);
    let ending = |own| {
        let end = Change::End(End::Ref { id: first, act });
        [vec![end, relating(id, Some(own), None)], put.clone()].concat()
    };
    desk.refuse_all("残した参照の履歴", &ending(second));
    desk.hand_every_part("外す", &ending(first));
    desk.task = task;
    assert_eq!(read(&desk), [vec![], vec![second]]);
    let again = desk.put_task(|_| ());
    let put = desk.move_task(&again);
    let end = Change::End(End::Ref { id: first, act });
    let twice = [vec![end, relating(id, Some(first), None)], put].concat();
    desk.refuse_because("二度外す", "外せる参照がない", &twice);

    // 内容の元は、結び付きではないので、外せない
    let (source, change) = desk.input(id, Role::DerivedFrom);
    let child = Some(Value::Obj(desk.child().into()));
    let linked = Change::Event(Event {
        to: child,
        ..told(EventKind::Link, id, None)
    });
    let task = desk.put_task(|_| ());
    let put = desk.move_task(&task);
    desk.hand(&[vec![change, linked], put].concat());
    desk.task = task;
    let put = desk.move_task(&desk.put_task(|_| ()));
    let end = Change::End(End::Ref { id: source, act });
    let wrong = [vec![end, relating(id, Some(source), None)], put].concat();
    desk.refuse_because("内容の元を外す", "外せる参照がない", &wrong);
    // 外したことは、DBでも、戻すことも書き換えることもできない
    let conn = desk.both.raw();
    for own in ["NULL", "op_id"] {
        let sql = format!("UPDATE refs SET ended_op = {own} WHERE id = ?1");
        assert!(conn.execute(&sql, [first.0.to_string()]).is_err(), "{own}");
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
        desk.move_task(&task)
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
            let own = vec![first, second, task_version(id, 1, &wrong, act)];
            [texts, own, put].concat()
        });
    }

    // 版の番号
    let put = ready(&desk, 1);
    desk.refuse("定義のない版", |_| put);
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
        .hand(|act| [own, vec![task_version(id, 1, &def, act)], put].concat())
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
    let puts = [desk.move_task(&task), desk.move_goal(&owner)].concat();
    let made = |act| {
        let own = vec![
            reason,
            task_version(id, 1, &def, act),
            goal_version(goal, 1, &goal_def, act),
            Change::Add(Fixed::Assignment { on, to, act }),
            Change::Add(Fixed::Wait(wait_for(wait, id, text, act))),
            waiting(id, None, Some(text)),
        ];
        [texts, own, puts].concat()
    };
    desk.both.hand(made).unwrap();
    desk.task = task;
    let task = desk.put_task(|_| ());
    let put = desk.move_task(&task);
    let end = |act| vec![Change::End(End::Wait { id: wait, act })];
    let told = [vec![waiting(id, Some(text), None)], put].concat();
    let ended = desk
        .both
        .hand(|act| [end(act), told.clone()].concat())
        .unwrap();
    desk.task = task;
    let task = desk.put_task(|_| ());
    let put = desk.move_task(&task);
    let told = [vec![waiting(id, Some(text), None)], put].concat();
    desk.refuse("二度外す", |act| [end(act), told].concat());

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
