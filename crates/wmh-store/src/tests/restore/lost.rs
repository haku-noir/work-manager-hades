//! 控えの後に作って厳しくした対象が、戻して失われたときの、公開範囲の変化の試験（WMH-17、37）。

use wmh_rules::External;

use super::*;

/// 初めから終わりまでの、公開範囲の変化。操作、対象、時刻
fn told(store: &Store) -> Vec<(OpId, Obj, Time)> {
    let all = view(store, |view| {
        let from = Position {
            seq: 0,
            ..view.position().unwrap()
        };
        view.changes(from, Some(&[EventKind::Visibility]), 1000)
            .unwrap()
            .items
    });
    let all = all.into_iter();
    all.map(|own| (own.act.op, own.event.obj, own.act.at))
        .collect()
}

fn told_of(store: &Store, obj: impl Into<Obj>) -> usize {
    let obj = obj.into();
    told(store).iter().filter(|own| own.1 == obj).count()
}

fn break_db(root: &Path) {
    let _ = fs::remove_file(wal(root));
    fs::write(db(root), "壊れた").unwrap();
}

/// 戻す人は、DBが読めないこともあるので渡す
fn restore_with(store: &Store, by: &Request, id: Ulid, time: u64, accept: bool) -> Request {
    let request = next(by, time);
    let done = restore_by(store, &request, Source::Id(id), accept);
    assert!(done.unwrap().is_some());
    request
}

/// 失われた対象でも、厳しくしたことを、戻す操作の名で、参照だけで1つ出す。版も、前後の値も付けず、当て直した数にも
/// 入れない。戻すたびに出し、戻した後の控えに戻したときは重ねない
#[test]
fn wmh_17_37_a_closing_of_a_lost_object_is_told() {
    let dir = TempDir::new("lost-shut");
    let root = made(&dir, "root");
    let store = patient(&root);
    let before = now(&store, NOON);
    let task = new_task(&store, NOON, &[]);
    // 何度厳しくしても、出すのは1つ
    for (own, time) in [
        (Permission::Deny, 1),
        (Permission::Allow, 2),
        (Permission::Deny, 3),
    ] {
        turn_task(&store, task, own, NOON + time);
    }
    let by = by_person(&store, NOON);
    let first = next(&by, NOON + 4);
    let done = restore_by(&store, &first, Source::Id(before.id), false);
    let done = done.unwrap().unwrap();
    assert_eq!((done.visibility, done.skipped), (0, false));
    assert!(object(&store, task).is_none());
    assert_eq!(told(&store), [(first.op, task.into(), Time(NOON + 4))]);
    let event = view(&store, |view| view.history(task.into(), None, 10));
    let event = event.unwrap().items.remove(0).event;
    assert_eq!((event.version, event.from, event.to), (None, None, None));

    let second = restore_with(&store, &by, before.id, NOON + 5, false);
    assert_eq!(told(&store), [(second.op, task.into(), Time(NOON + 5))]);
    let after = now(&store, NOON + 6);
    for time in 7..9 {
        restore_with(&store, &by, after.id, NOON + time, false);
        assert_eq!(told(&store), [(second.op, task.into(), Time(NOON + 5))]);
    }
    // 控えの検査も通る
    assert_eq!(store.verify(after.id).unwrap().unwrap().1, [""; 0]);
}

/// 今のDBを信じられて、後から人がすべて緩めていれば、出さない。1つでも残っていれば出す
#[test]
fn wmh_37_a_closing_people_undid_is_not_told() {
    let ai = |own: &[&str]| {
        let own = own.iter();
        let own = own.map(|own| (Provider::parse(own).unwrap(), Permission::Deny));
        Some(Ai::new(Permission::Allow, own.collect()))
    };
    let all: [(&str, &[&str], External, usize); 5] = [
        ("すべて緩めた", &[], External::Public, 0),
        ("一つは残した", &["codex"], External::Public, 1),
        (
            "初めから送れないものだけが残る",
            &["gemini"],
            External::Public,
            0,
        ),
        ("外には、一部だけ緩めた", &[], External::Limited, 1),
        ("外には緩めない", &[], External::None, 1),
    ];
    for (how, left, external, wanted) in all {
        for broken in [false, true] {
            let dir = TempDir::new("lost-loosened");
            let root = made(&dir, "root");
            let store = patient(&root);
            let before = now(&store, NOON);
            let by = by_person(&store, NOON);
            // `gemini` に送れるかは、作ったときから変えないので、行には入らない
            let first: &[&str] = if left == ["gemini"] { &["gemini"] } else { &[] };
            let add = Op::TaskAdd(TaskAdd {
                title: "架空の題".into(),
                ai: ai(first),
                external: Some(External::Public),
                ..TaskAdd::default()
            });
            let made = applied(run(&store, &next(&by, NOON), &add));
            let task = TaskId(made.items[0].obj.id);
            let turn = |ai, external, time| {
                let op = Op::Visibility(Visibility {
                    targets: vec![(task.into(), None)],
                    ai,
                    external: Some(external),
                    linked: Some(false),
                    reason: None,
                });
                applied(run(&store, &next(&by, time), &op));
            };
            let closed = [&["claude", "codex"], first].concat();
            turn(ai(&closed), External::None, NOON + 2);
            turn(ai(left), external, NOON + 3);
            if broken {
                break_db(&root);
            }
            restore_with(&store, &by, before.id, NOON + 5, false);
            // 読めなければ、緩めたかが分からないので、厳しい側に倒す
            let wanted = if broken { 1 } else { wanted };
            assert_eq!(told_of(&store, task), wanted, "{how} {broken}");
        }
    }
}

/// 二度に分けて閉じ、片方だけを緩めたなら、まだ残っているので出す
#[test]
fn wmh_37_half_undone_closings_are_told() {
    let dir = TempDir::new("lost-half");
    let root = made(&dir, "root");
    let store = patient(&root);
    let before = now(&store, NOON);
    let task = new_task(&store, NOON, &[]);
    let by = by_person(&store, NOON);
    let turn = |closed: &[&str], time: u64| {
        let own = closed.iter();
        let own = own.map(|own| (Provider::parse(own).unwrap(), Permission::Deny));
        let ai = Ai::new(Permission::Allow, own.collect());
        let op = match turning(task, Permission::Deny) {
            Op::Visibility(own) => Op::Visibility(Visibility {
                ai: Some(ai),
                ..own
            }),
            _ => unreachable!(),
        };
        applied(run(&store, &next(&by, NOON + time), &op));
    };
    turn(&["claude"], 1);
    turn(&["claude", "codex"], 2);
    turn(&["claude"], 3);
    restore_with(&store, &by, before.id, NOON + 4, false);
    assert_eq!(told_of(&store, task), 1);
}

/// 控えの前からある対象は、当て直して、変化も1つ。伝わりで厳しくなった、失われた対象も出す。作ったときから
/// 送れない対象と、文章だけの値は出さない
#[test]
fn wmh_26_37_only_closed_objects_are_told() {
    let dir = TempDir::new("lost-spread");
    let root = made(&dir, "root");
    let store = patient(&root);
    let source = new_task(&store, NOON, &[]);
    let before = now(&store, NOON);
    let user = new_task(&store, NOON, &[source.into()]);
    let by = by_person(&store, NOON);
    let op = Op::Visibility(Visibility {
        reason: Some("架空の理由".into()),
        ..match turning(source, Permission::Deny) {
            Op::Visibility(own) => own,
            _ => unreachable!(),
        }
    });
    applied(run(&store, &next(&by, NOON + 1), &op));
    assert!(!open_task(&store, user));
    // 閉じた元から作ったので、初めから送れない
    let late = new_task(&store, NOON + 2, &[source.into()]);
    assert!(!open_task(&store, late));
    let request = next(&by, NOON + 3);
    let done = restore_by(&store, &request, Source::Id(before.id), false);
    assert_eq!(done.unwrap().unwrap().visibility, 1);
    assert!(!open_task(&store, source));
    let each = [source, user, late].map(|own| told_of(&store, own));
    assert_eq!(each, [1, 1, 0]);
    assert_eq!(told(&store).len(), 2);
}

/// 今のDBが古い写しに替わっていれば、その値を信じない。記録の途中が欠けて、読める行をすべて当てるときも、戻した
/// 内容にもうある変化とは重ねない
#[test]
fn wmh_37_a_closing_is_told_from_what_can_be_read() {
    let dir = TempDir::new("lost-aged");
    let root = made(&dir, "root");
    let store = patient(&root);
    let before = now(&store, NOON);
    let task = new_task(&store, NOON, &[]);
    let by = by_person(&store, NOON);
    let old = fs::read(db(&root)).unwrap();
    turn_task(&store, task, Permission::Deny, NOON + 1);
    let _ = fs::remove_file(wal(&root));
    fs::write(db(&root), old).unwrap();
    assert!(open_task(&store, task));
    restore_with(&store, &by, before.id, NOON + 2, false);
    let all = told(&store);
    assert_eq!((all.len(), all[0].1), (1, task.into()));

    let [later, dropped, _] = [3, 4, 5].map(|time| {
        let made = back_up(&store, &next(&by, NOON + time), None);
        made.unwrap()
    });
    let record = backups(&root).join("notes.jsonl");
    let text = fs::read_to_string(&record).unwrap();
    let id = dropped.id.to_string();
    let kept = text.split_inclusive('\n').filter(|own| !own.contains(&id));
    fs::write(&record, kept.collect::<String>()).unwrap();
    restore_with(&store, &by, later.id, NOON + 6, true);
    assert_eq!(told(&store), all, "欠けた記録");
}

/// 戻す前の控えで対象が帰ってきて、また厳しくしてから、変化がもうある控えに戻しても、新しい分を出す
#[test]
fn wmh_37_a_new_closing_is_told_again() {
    let dir = TempDir::new("lost-again");
    let root = made(&dir, "root");
    let store = patient(&root);
    let before = now(&store, NOON);
    let task = new_task(&store, NOON, &[]);
    let whole = now(&store, NOON);
    let by = by_person(&store, NOON);
    turn_task(&store, task, Permission::Deny, NOON + 1);
    let first = restore_with(&store, &by, before.id, NOON + 2, false);
    let told_once = now(&store, NOON + 3);
    restore_with(&store, &by, whole.id, NOON + 4, false);
    turn_task(&store, task, Permission::Allow, NOON + 5);
    turn_task(&store, task, Permission::Deny, NOON + 6);
    let last = restore_with(&store, &by, told_once.id, NOON + 7, false);
    let ops: Vec<OpId> = told(&store).iter().map(|own| own.0).collect();
    assert_eq!(ops, [first.op, last.op]);
}
