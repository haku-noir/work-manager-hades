//! 履歴を位置から読む試験。

use wmh_rules::change::{EventKind, Value};
use wmh_rules::ids::{ActorId, Ulid};
use wmh_rules::refs::Ref;
use wmh_rules::{Op, ProjectAdd, Request};

use super::change::*;
use super::*;
use crate::{Changes, Position};

fn position(store: &Store) -> Position {
    store.read(|view| view.position()).unwrap()
}

fn changes(
    store: &Store,
    after: Position,
    kinds: Option<&[EventKind]>,
    limit: u32,
) -> Result<Changes, StoreError> {
    store.read(|view| view.changes(after, kinds, limit))
}

fn numbers(changes: &Changes) -> Vec<u64> {
    changes.items.iter().map(|item| item.seq).collect()
}

/// 発端の、文章を読み戻した書き方
fn written(store: &Store, source: &Ref<wmh_rules::ids::TextId>) -> String {
    let texts = |id| store.read(|view| view.text(id)).unwrap().unwrap().body;
    source.clone().map(texts).to_string()
}

/// 管理者（1）、親（2）、子（3。親の更新番号も増える）、題の変更（4）、担当（5）
fn five(root: &Path) -> Store {
    let store = patient(root);
    let admin = admin(&store);
    let from = |text: &str| Request {
        source: Ref::parse(text),
        ..request(admin)
    };
    let add = Op::ProjectAdd(add_project("親"));
    let first = from("acz:thread/01QAP30VM0P3WHJWZ8S2GTZJ0Y#turn=4");
    let parent = project_of(&applied(run(&store, &first, &add)));
    let child = ProjectAdd {
        parent: Some(parent),
        ..add_project("子")
    };
    applied(run(&store, &from("file:メモ.txt"), &Op::ProjectAdd(child)));
    let edit = Op::ProjectEdit(edit_title(parent, "次の題"));
    let second = from("acz:thread/01QAP30VM0P3WHJWZ8S2GTZJ0Y#turn=18");
    applied(run(&store, &second, &edit));
    let none = Request {
        source: None,
        ..request(admin)
    };
    applied(run(&store, &none, &add_agent()));
    store
}

#[test]
fn changes_are_read_in_parts_and_by_kind() {
    let dir = TempDir::new("changes");
    let store = five(&made(&dir, "root"));
    let now = position(&store);
    assert_eq!(now.seq, 5);
    let at = |seq| Position { seq, ..now };
    let read = |after, kinds: Option<&[EventKind]>, limit| {
        let own = changes(&store, at(after), kinds, limit).unwrap();
        assert_eq!(own.position.generation, now.generation);
        (numbers(&own), own.position.seq, own.remaining)
    };
    assert_eq!(read(0, None, 50), (vec![1, 2, 3, 4, 5], 5, 0));
    // 位置は、返した所まで
    assert_eq!(read(1, None, 2), (vec![2, 3], 3, 2));
    assert_eq!(read(3, None, 2), (vec![4, 5], 5, 0));
    assert_eq!(read(5, None, 2), (vec![], 5, 0));
    assert_eq!(read(1, None, 0), (vec![], 1, 4));
    // 種類で絞ると、残りがなければ、調べ終えた所まで進む
    let edited = [EventKind::Edited];
    assert_eq!(read(0, Some(&edited), 50), (vec![4], 5, 0));
    let both = [EventKind::Created, EventKind::Edited];
    assert_eq!(read(1, Some(&both), 2), (vec![2, 3], 3, 2));
    assert_eq!(read(0, Some(&[]), 50), (vec![], 5, 0));
}

/// 今のDBのものでない位置には、空ではなく `resync` を返す。空では、変化を見落とす
#[test]
fn a_position_from_elsewhere_is_told_to_resync() {
    let dir = TempDir::new("resync");
    let root = made(&dir, "root");
    let store = five(&root);
    let now = position(&store);
    let ahead = Position { seq: 6, ..now };
    let far = Position {
        seq: u64::MAX,
        ..now
    };
    let other = Position {
        generation: Ulid::parse(OTHER_GENERATION).unwrap(),
        seq: 1,
    };
    for wrong in [ahead, far, other] {
        let read = changes(&store, wrong, None, 50);
        assert_eq!(read, Err(StoreError::Resync), "{wrong}");
    }
    // 控えから戻すと、世代だけが変わり、通し番号は続く
    raw(&root)
        .execute("UPDATE meta SET generation = ?1", [OTHER_GENERATION])
        .unwrap();
    assert_eq!(changes(&store, now, None, 50), Err(StoreError::Resync));
    assert_eq!(position(&store), Position { seq: 5, ..other });
}

/// 誰の操作か分からない履歴は、飛ばすと変化を見落とすので、壊れているものとして止める
#[test]
fn an_event_without_its_act_is_not_skipped() {
    let dir = TempDir::new("orphan");
    let root = made(&dir, "root");
    let store = five(&root);
    let now = position(&store);
    let conn = raw(&root);
    conn.pragma_update(None, "foreign_keys", 0).unwrap();
    let add = "INSERT INTO events(kind, obj_kind, obj_id, op_id)
               SELECT kind, obj_kind, obj_id, ?1 FROM events WHERE seq = 1";
    conn.execute(add, [OTHER_GENERATION]).unwrap();
    applied(run(&store, &request(admin(&store)), &add_agent()));
    for limit in [1, 50] {
        let read = changes(&store, now, None, limit);
        assert!(matches!(read, Err(StoreError::Internal(_))), "{read:?}");
    }
    // 上限の外にあるときも、残りの件数に数える
    let start = Position { seq: 4, ..now };
    let read = changes(&store, start, None, 1).unwrap();
    assert_eq!((numbers(&read), read.remaining), (vec![5], 2));
}

/// 約束の `changes` は対象の発端を、`history` は操作の発端を返す。両方を渡す
#[test]
fn a_change_has_the_origin_of_its_object_and_of_its_operation() {
    let dir = TempDir::new("origin");
    let store = five(&made(&dir, "root"));
    let start = Position {
        seq: 0,
        ..position(&store)
    };
    let own = changes(&store, start, None, 50).unwrap();
    let origin = |at: usize| own.items[at].origin.as_ref();
    let origin = |at| origin(at).map(|source| written(&store, source));
    let first = "acz:thread/01QAP30VM0P3WHJWZ8S2GTZJ0Y#turn=4".to_owned();
    assert_eq!(origin(0), None);
    assert_eq!(origin(1), Some(first.clone()));
    assert_eq!(origin(2), Some("file:メモ.txt".into()));
    assert_eq!(origin(3), Some(first));
    assert_eq!(origin(4), None);

    let edited = &own.items[3];
    let source = edited.act.source.unwrap();
    let (from, _, to) = store.read(|view| view.reference(source)).unwrap().unwrap();
    assert_eq!(from, edited.event.obj);
    let second = "acz:thread/01QAP30VM0P3WHJWZ8S2GTZJ0Y#turn=18";
    assert_eq!(written(&store, &to), second);
    assert_eq!(edited.act.by, admin(&store));
    let Some(Value::Text(title)) = edited.event.to else {
        panic!("{:?}", edited.event)
    };
    let title = store.read(|view| view.text(title)).unwrap().unwrap();
    assert_eq!((title.of, &*title.body), (from, "次の題"));
}

/// ほかのプロセスが書いている間に読み続けても、飛ばさず、二度返さない
#[test]
fn nothing_is_missed_while_others_are_writing() {
    let dir = TempDir::new("follow");
    let root = made(&dir, "root");
    let store = patient(&root);
    let add = Op::ProjectAdd(add_project("題"));
    let project = project_of(&applied(run(&store, &request(admin(&store)), &add)));
    let mut position = position(&store);
    let last = position.seq + 3 * EDITS as u64;
    let writers: Vec<_> = (0..3)
        .map(|_| Process::start(&root, None, &project.0.to_string()))
        .collect();
    let (mut seen, mut reads) = (Vec::new(), 0);
    let started = Instant::now();
    while position.seq < last {
        assert!(started.elapsed() < Duration::from_secs(60));
        let next = changes(&store, position, None, 5).unwrap();
        reads += usize::from(!next.items.is_empty());
        seen.extend(numbers(&next));
        position = next.position;
    }
    assert_eq!(seen, (3..=last).collect::<Vec<_>>());
    assert!(reads > 1);
    for writer in writers {
        assert_eq!(writer.results(), ["applied"; EDITS]);
    }
}

/// 読むだけの操作は、DBの本体とWALを変えない
#[test]
fn reading_changes_nothing() {
    let dir = TempDir::new("read-only");
    let root = made(&dir, "root");
    let store = five(&root);
    // 落ちた後のように、WALを残す
    raw(&root)
        .execute("UPDATE requests SET input = NULL", [])
        .unwrap();
    let before = contents(&root);
    assert!(before.iter().any(|(name, _)| name.ends_with("-wal")));
    let start = Position {
        seq: 0,
        ..position(&store)
    };
    changes(&store, start, None, 50).unwrap();
    let kept: Result<ActorId, StoreError> = store.read(|_| Err(StoreError::Resync));
    assert_eq!(kept, Err(StoreError::Resync));
    assert!(contents(&root) == before);
}
