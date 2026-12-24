//! 控えから戻す試験（12章。WMH-26、31、32、36、37、41）。

use std::collections::BTreeMap;

use serde_json::json;
use wmh_rules::change::{EventKind, Value};
use wmh_rules::ids::{ActorId, ProjectId, TaskId, Time, Ulid, Ver};
use wmh_rules::refs::{Obj, Ref};
use wmh_rules::reject::Reason;
use wmh_rules::rows::{ActorKind, Object, TaskDef};
use wmh_rules::{
    ActorAdd, Ai, Audience, Op, Origin, Permission, ProjectAdd, Provider, Reader, Request, TaskAdd,
    TaskEdit, TaskFields, View, Visibility,
};

use super::backup::{
    DAY, NOON, at, back_up, backups, by_person, change_at, edit, items, names, new_project, turn,
};
use super::change::{add_agent, add_project, admin, applied, dump, project_of, request, run, view};
use super::*;
use crate::apply::{facts, version_of};
use crate::notes;
use crate::{Backup, Input, Position, Restored, Source};

type Done = Result<Option<Restored>, ChangeError>;

fn restore_by(store: &Store, request: &Request, from: Source, accept: bool) -> Done {
    let input = Input::new("backup restore", &json!(format!("{from:?} {accept}")));
    store.restore(request, &input, from, accept)
}

fn restore(store: &Store, id: Ulid, time: u64) -> Restored {
    let done = restore_by(store, &by_person(store, time), Source::Id(id), false);
    done.unwrap().unwrap()
}

/// 子のプロセスで、控えから戻す
pub fn child(store: &Store, id: &str) {
    let done = restore(store, Ulid::parse(id).unwrap(), NOON + 1);
    println!("result={}", done.position);
}

/// 今作った控え
fn now(store: &Store, time: u64) -> Backup {
    back_up(store, &at(store, time), None).unwrap()
}

fn object(store: &Store, obj: impl Into<Obj>) -> Option<Object> {
    let obj = obj.into();
    view(store, |view| view.object(obj).unwrap())
}

fn rev(store: &Store, obj: impl Into<Obj>) -> u32 {
    facts(&object(store, obj).unwrap()).unwrap().2.0
}

fn codex(own: &Audience) -> bool {
    own.readable(&Reader::Ai(Provider::parse("codex").unwrap()))
}

/// `codex` に送れるか
fn open(store: &Store, project: ProjectId) -> bool {
    match object(store, project) {
        Some(Object::Project(own)) => codex(&own.now.audience),
        other => panic!("{other:?}"),
    }
}

fn title(store: &Store, project: ProjectId) -> String {
    let Some(Object::Project(own)) = object(store, project) else {
        panic!()
    };
    view(store, |view| {
        view.text(own.now.title).unwrap().unwrap().body
    })
}

fn limits(root: &Path) -> Vec<i64> {
    let all = notes::read(&folder(root)).unwrap().bodies();
    all.iter().filter_map(|own| own["top"].as_i64()).collect()
}

/// WMH-36。内容は控えのものになり、番号は引き継ぐ。内容の変わった対象は、使ったことのない更新番号になる。
/// 世代が変わり、前の位置は読み直しになる。戻す前の内容の控えが残る
#[test]
fn wmh_36_a_restore_brings_back_content_with_new_numbers() {
    let dir = TempDir::new("restore");
    let root = made(&dir, "root");
    let store = patient(&root);
    let [project, kept] = [0; 2].map(|_| new_project(&store, NOON));
    let backup = now(&store, NOON);
    let old = title(&store, project);
    for _ in 0..3 {
        applied(edit(&store, project, NOON));
    }
    let late = new_project(&store, NOON);
    let (used, same) = (rev(&store, project), rev(&store, kept));
    let before = view(&store, |view| view.position().unwrap());

    let request = by_person(&store, NOON + 5);
    let from = Source::Id(backup.id);
    let done = restore_by(&store, &request, from, false).unwrap().unwrap();
    assert_eq!((&done.backup, done.skipped), (&backup, false));
    assert_eq!((done.visibility, done.redacted), (0, 0));
    assert_eq!(title(&store, project), old);
    assert_eq!((rev(&store, project), rev(&store, kept)), (used + 1, same));
    assert_eq!(object(&store, late), None);
    let info = "SELECT count(*) FROM backup_info";
    let info: i64 = raw(&root).query_row(info, [], |row| row.get(0)).unwrap();
    assert_eq!(info, 0);
    assert_ne!(done.position.generation, before.generation);
    assert_eq!(done.position.seq, backup.position.seq);
    let stale = view(&store, |view| view.changes(before, None, 10));
    assert_eq!(stale, Err(StoreError::Resync));

    // 戻す前の内容の控え
    let previous = items(&store)
        .into_iter()
        .find(|own| own.0.place == done.previous);
    let (previous, whole) = previous.unwrap();
    assert!(whole);
    assert_eq!(
        (previous.by, previous.at),
        (Some(admin(&store)), Time(NOON + 5))
    );
    assert_eq!(previous.position, before);
    assert_eq!(store.verify(previous.id).unwrap().unwrap().1, [""; 0]);

    // 送り直しには、最初の返事を返す
    let all = dump(&store);
    assert_eq!(restore_by(&store, &request, from, false), Ok(Some(done)));
    assert_eq!(dump(&store), all);
    applied(edit(&store, project, NOON + 5));
    assert_eq!(rev(&store, project), used + 2);
    // 続けて二度戻し、戻す前の内容にも戻す
    let again = restore(&store, backup.id, NOON + 6);
    assert!(!again.skipped);
    assert_eq!(
        (title(&store, project), rev(&store, project)),
        (old, used + 3)
    );
    let forward = restore(&store, previous.id, NOON + 7);
    assert!(forward.skipped && object(&store, late).is_some());
    assert_eq!(
        names(&backups(&root))
            .iter()
            .filter(|own| own.contains("restoring"))
            .count(),
        0
    );
}

/// WMH-36、37。今のDBにない対象は、上限の次の番号から始め、記録にある不可を当て直す。先の上限は、書き戻す
/// 前に書く
#[test]
fn wmh_36_37_what_is_gone_comes_back_from_the_record() {
    let dir = TempDir::new("comes-back");
    let root = made(&dir, "root");
    let store = patient(&root);
    let empty = now(&store, NOON);
    let project = new_project(&store, NOON);
    let backup = now(&store, NOON);
    turn(&store, project, Permission::Deny, NOON);
    let done = restore(&store, empty.id, NOON);
    assert_eq!((object(&store, project), done.skipped), (None, false));
    assert_eq!(limits(&root), [1000]);

    let done = restore(&store, backup.id, NOON);
    assert_eq!((done.skipped, done.visibility), (true, 1));
    assert!(!open(&store, project));
    assert_eq!(rev(&store, project), 1001);
    assert_eq!(limits(&root), [1000, 2000]);
    // 当て直したことは、続きの変化として出る
    let position = Position {
        seq: backup.position.seq,
        ..done.position
    };
    let changes = view(&store, |view| view.changes(position, None, 10).unwrap());
    let [own] = &changes.items[..] else {
        panic!("{changes:?}")
    };
    assert_eq!(
        (own.event.kind, own.event.obj),
        (EventKind::Visibility, project.into())
    );
    let [from, to] = [&own.event.from, &own.event.to].map(|own| match own {
        Some(Value::Audience(own)) => codex(own),
        other => panic!("{other:?}"),
    });
    assert_eq!((from, to, changes.position), (true, false, done.position));

    // 上限を書けなければ、戻さない
    restore(&store, empty.id, NOON);
    let before = dump(&store);
    let record = backups(&root).join("notes.jsonl");
    super::backup::read_only(&record, true);
    let request = by_person(&store, NOON);
    let refused = restore_by(&store, &request, Source::Id(backup.id), true);
    super::backup::read_only(&record, false);
    let unavailable = matches!(refused, Err(ChangeError::Store(StoreError::Unavailable(_))));
    assert!(unavailable, "{refused:?}");
    let moved = |own: &Vec<String>| {
        let own = own.iter();
        let own = own.filter(|own| own.starts_with("projects ") || own.starts_with("meta "));
        own.cloned().collect::<Vec<_>>()
    };
    assert_eq!(moved(&dump(&store)), moved(&before));
}

/// WMH-37。今のDBにある対象は、今の値を信じる。控えの後に閉じて、人が緩めたものは、閉じない
#[test]
fn wmh_37_what_people_loosened_stays_loose() {
    let dir = TempDir::new("loosened");
    let root = made(&dir, "root");
    let store = patient(&root);
    let [one, two] = [0; 2].map(|_| new_project(&store, NOON));
    let backup = now(&store, NOON);
    for project in [one, two] {
        turn(&store, project, Permission::Deny, NOON);
    }
    turn(&store, one, Permission::Allow, NOON);
    let done = restore(&store, backup.id, NOON);
    assert_eq!((open(&store, one), open(&store, two)), (true, false));
    assert_eq!(done.visibility, 1);
    // DBが覚えている記録の行も引き継ぐので、二度目も、前の不可を持ち込まない
    let again = restore(&store, backup.id, NOON);
    assert!(!again.skipped && open(&store, one) && !open(&store, two));
    // 控えの方が厳しければ、控えの値になる
    let shut = now(&store, NOON);
    turn(&store, two, Permission::Allow, NOON);
    assert_eq!(restore(&store, shut.id, NOON).visibility, 0);
    assert!(!open(&store, two));

    // 更新番号が同じでも、今の値の方が厳しければ、当てて、番号も新しくする
    let own = now(&store, NOON);
    let deny = r#"{"all":"deny","except":{}}"#;
    let sql = "UPDATE projects SET ai = ?1 WHERE id = ?2";
    raw(&root).execute(sql, [deny, &one.0.to_string()]).unwrap();
    let before = rev(&store, one);
    restore(&store, own.id, NOON);
    assert_eq!((open(&store, one), rev(&store, one)), (false, before + 1));
}

/// WMH-26、32。今のDBになかった間に、元にした記録が厳しくなっていれば、戻した記録も厳しくする
#[test]
fn wmh_32_what_was_away_follows_its_source() {
    let dir = TempDir::new("follows");
    let root = made(&dir, "root");
    let store = patient(&root);
    let source = new_project(&store, NOON);
    let early = now(&store, NOON);
    let derive = |from: ProjectId| {
        let to = Ref::Wmh(from.into(), None, None);
        let add = Op::ProjectAdd(ProjectAdd {
            derived_from: vec![Origin { to, audience: None }],
            ..add_project("架空の題")
        });
        project_of(&applied(run(&store, &at(&store, NOON), &add)))
    };
    let middle = derive(source);
    let last = derive(middle);
    let late = now(&store, NOON);
    restore(&store, early.id, NOON);
    turn(&store, source, Permission::Deny, NOON);
    let done = restore(&store, late.id, NOON);
    assert_eq!(done.visibility, 3);
    assert_eq!(
        [source, middle, last].map(|own| open(&store, own)),
        [false; 3]
    );
}

/// WMH-37。記録がそろわず、今のDBにないものを戻すなら、承知した印が要る。今のDBにあるものだけなら要らない
#[test]
fn wmh_37_a_lacking_record_needs_consent() {
    let dir = TempDir::new("consent");
    let root = made(&dir, "root");
    let store = patient(&root);
    let empty = now(&store, NOON);
    let project = new_project(&store, NOON);
    let backup = now(&store, NOON);
    turn(&store, project, Permission::Deny, NOON);
    fs::remove_file(backups(&root).join("notes.jsonl")).unwrap();
    assert!(!restore(&store, backup.id, NOON).skipped);
    assert!(!open(&store, project));

    restore(&store, empty.id, NOON);
    let before = view(&store, |view| view.position().unwrap());
    let request = by_person(&store, NOON);
    let from = Source::Id(backup.id);
    let refused = restore_by(&store, &request, from, false);
    assert_eq!(refused, Err(ChangeError::Store(StoreError::CannotReapply)));
    assert_eq!(view(&store, |view| view.position().unwrap()), before);
    let done = restore_by(&store, &by_person(&store, NOON), from, true);
    assert!(done.unwrap().unwrap().skipped);
    assert!(open(&store, project));
}

fn body(store: &Store, project: ProjectId) -> (String, i64) {
    let Some(Object::Project(own)) = object(store, project) else {
        panic!()
    };
    let sql = "SELECT body, erasures FROM texts WHERE id = ?1";
    let id = own.now.summary.unwrap().0.to_string();
    view(store, |view| {
        view.0
            .query_row(sql, [id], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap()
    })
}

/// 要点を、`body` に書き換える
fn erase(path: &Path, body: &str) {
    let conn = Connection::open(path).unwrap();
    let sql = "UPDATE texts SET body = ?1, erasures = erasures + 1 WHERE field = 'summary'";
    assert_eq!(conn.execute(sql, [body]).unwrap(), 1);
}

/// WMH-27、37。消した文章は、今のDBにあれば今の内容に替える。なければ、記録にある文章の全体を消す。控えの
/// ファイルも直してあれば、残りまでは消さない
#[test]
fn wmh_27_37_erased_text_stays_erased() {
    let dir = TempDir::new("erased");
    let root = made(&dir, "root");
    let store = patient(&root);
    let empty = now(&store, NOON);
    let project = new_project(&store, NOON);
    let backup = now(&store, NOON);
    let part = ("［消去］点".to_owned(), 1);
    erase(&db(&root), &part.0);
    let done = restore(&store, backup.id, NOON);
    assert_eq!((done.redacted, body(&store, project)), (1, part.clone()));
    let left = "SELECT count(*) FROM requests WHERE input IS NULL";
    let left: i64 = raw(&root).query_row(left, [], |row| row.get(0)).unwrap();
    assert_eq!(left, 1);
    let position = Position {
        seq: backup.position.seq,
        ..done.position
    };
    let changes = view(&store, |view| view.changes(position, None, 10).unwrap());
    let own = &changes.items[0].event;
    assert_eq!((own.kind, own.obj), (EventKind::Redacted, project.into()));
    assert_eq!(own.field, Some(wmh_rules::change::Field::Summary));

    // 消去の行を、手で書く
    let Some(Object::Project(own)) = object(&store, project) else {
        panic!()
    };
    let text = own.now.summary.unwrap().0.to_string();
    let line = json!({"kind": "gone", "text": text, "erasures": 1}).to_string();
    let mut conn = raw(&root);
    let tx = conn.transaction().unwrap();
    assert!(notes::write(&tx, &folder(&root), Time(NOON), 0, &[line]).unwrap());
    tx.commit().unwrap();
    drop(conn);
    restore(&store, empty.id, NOON);
    let done = restore(&store, backup.id, NOON);
    assert_eq!(
        (done.redacted, body(&store, project)),
        (1, ("［消去］".into(), 1))
    );

    restore(&store, empty.id, NOON);
    erase(&folder(&root).join(&backup.place), &part.0);
    let done = restore(&store, backup.id, NOON);
    assert_eq!((done.redacted, body(&store, project)), (0, part));
}

/// DBの本体だけが、古い写しに替わっていても、記録が先に進んでいれば、その分を当て、番号は上限の次から始める
#[test]
fn wmh_36_37_a_record_ahead_of_the_database_is_applied() {
    let dir = TempDir::new("ahead");
    let root = made(&dir, "root");
    let store = patient(&root);
    let project = new_project(&store, NOON);
    let backup = now(&store, NOON);
    let old = fs::read(db(&root)).unwrap();
    turn(&store, project, Permission::Deny, NOON);
    applied(edit(&store, project, NOON));
    fs::write(db(&root), old).unwrap();
    assert!(open(&store, project));
    let done = restore(&store, backup.id, NOON);
    assert!(done.skipped && !open(&store, project));
    assert_eq!(rev(&store, project), 1001);
}

/// 12章「途中の停止」。どこで止まっても、今の内容のままか、戻し終わっているか。もう一度戻せる
#[test]
fn a_restore_stopped_midway_can_be_done_again() {
    std::thread::scope(|scope| {
        for point in stop::RESTORE.into_iter().chain(stop::BACKUP) {
            scope.spawn(move || {
                let dir = TempDir::new("restore-stop");
                let root = made(&dir, "root");
                let store = patient(&root);
                let empty = now(&store, NOON);
                let project = new_project(&store, NOON);
                let backup = now(&store, NOON);
                turn(&store, project, Permission::Deny, NOON);
                restore(&store, empty.id, NOON);
                let before = view(&store, |view| view.position().unwrap());
                let mut child =
                    Process::start(&root, Some(point), &format!("restore {}", backup.id));
                child.wait_for(REACHED);
                // 戻している間は、ほかの変更を待たせる
                let by = request(admin(&store));
                let busy = run(&super::store(&root, Duration::ZERO), &by, &add_agent());
                assert_eq!(busy, Err(ChangeError::Store(StoreError::Busy)), "{point}");
                child.kill();

                let done = point == "restore:written";
                let now = view(&store, |view| view.position().unwrap());
                assert_eq!(now != before, done, "{point}");
                assert_eq!(object(&store, project).is_some(), done, "{point}");
                if done {
                    assert!(!open(&store, project));
                }
                let own = restore(&store, backup.id, NOON + 2);
                assert!(!open(&store, project), "{point}");
                assert!(rev(&store, project) > 1000, "{point}");
                assert_eq!(own.backup, backup);
                assert!(limits(&root).into_iter().max().unwrap() >= rev(&store, project).into());
                change_at(&store, NOON + DAY);
                let left = names(&backups(&root)).into_iter();
                assert_eq!(
                    left.filter(|own| !own.starts_with("wmh-")).count(),
                    0,
                    "{point}"
                );
                for (own, _) in items(&store) {
                    assert_eq!(store.verify(own.id).unwrap().unwrap().1, [""; 0], "{point}");
                }
            });
        }
    });
}

fn reason(done: Done) -> Reason {
    match done {
        Err(ChangeError::Refused(reject)) => reject.reason,
        other => panic!("{other:?}"),
    }
}

/// WMH-41。戻せるのは、管理者が本人として行うときだけ。控えの中でも管理者でなければ、戻した後に操作を
/// 残せないので断る。どれも、何も変えない
#[test]
fn wmh_41_only_an_administrator_restores() {
    let dir = TempDir::new("who");
    let root = made(&dir, "root");
    let store = patient(&root);
    let agent = applied(run(&store, &at(&store, NOON), &add_agent()));
    let agent = ActorId(agent.items[0].obj.id);
    let person = |admin| {
        Op::ActorAdd(ActorAdd {
            name: "架空の人".into(),
            kind: ActorKind::Person,
            admin,
        })
    };
    let own = applied(run(&store, &at(&store, NOON), &person(false)));
    let own = ActorId(own.items[0].obj.id);
    let backup = now(&store, NOON);
    let late = applied(run(&store, &at(&store, NOON), &person(true)));
    let late = ActorId(late.items[0].obj.id);
    let before = (dump(&store), names(&backups(&root)));
    let from = Source::Id(backup.id);
    let by = |id| Request {
        at: Time(NOON),
        ..request(id)
    };
    let proxy = Request {
        decided_by: Some(admin(&store)),
        ..by(agent)
    };
    for (request, expected) in [
        (by(agent), Reason::NeedsPersonForAll),
        (proxy, Reason::NeedsPersonForAll),
        (by(own), Reason::NotAdmin),
    ] {
        assert_eq!(reason(restore_by(&store, &request, from, true)), expected);
    }
    let refused = restore_by(&store, &by(late), from, true);
    let expected = ChangeError::Store(StoreError::NotAdminThen);
    assert_eq!(refused, Err(expected));
    let request = by_person(&store, NOON);
    assert_eq!(
        restore_by(&store, &request, Source::Id(Fresh.next()), true),
        Ok(None)
    );
    let nowhere = dir.join("ない");
    let nowhere = Source::Place(nowhere.to_str().unwrap());
    assert_eq!(restore_by(&store, &request, nowhere, true), Ok(None));
    assert_eq!((dump(&store), names(&backups(&root))), before);
    // 壊れた控え
    let path = folder(&root).join(&backup.place);
    let conn = Connection::open(path).unwrap();
    conn.execute("UPDATE backup_info SET objects = 7", [])
        .unwrap();
    let refused = restore_by(&store, &request, from, true);
    assert!(matches!(
        refused,
        Err(ChangeError::Store(StoreError::Unavailable(_)))
    ));
    assert_eq!((dump(&store), names(&backups(&root))), before);
}

/// ほかの場所に写した控えからも、今の記録とつながれば戻せる
#[test]
fn a_copy_elsewhere_can_be_restored() {
    let dir = TempDir::new("from-elsewhere");
    let [root, other] = ["root", "other"].map(|name| made(&dir, name));
    let to = dir.join("to");
    fs::create_dir(&to).unwrap();
    let (store, theirs) = (patient(&root), patient(&other));
    let project = new_project(&store, NOON);
    let [own, strange] =
        [&store, &theirs].map(|own| back_up(own, &by_person(own, NOON), to.to_str()).unwrap());
    let old = title(&store, project);
    applied(edit(&store, project, NOON));
    let request = by_person(&store, NOON);
    let done = restore_by(&store, &request, Source::Place(&own.place), false);
    let done = done.unwrap().unwrap();
    assert_eq!((done.backup, title(&store, project)), (own, old));
    let request = by_person(&store, NOON);
    let refused = restore_by(&store, &request, Source::Place(&strange.place), false);
    assert!(refused.is_err());
    assert!(object(&store, project).is_some());
}

/// 無作為の数
struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) as usize % sides
    }
}

/// 控えごとに、控えの後の判断も重ねた、最低限の不可（モデル `WmhReapply` の `truth`）
type Truth = BTreeMap<TaskId, bool>;

/// WMH-36、37。無作為の列。どの更新番号と版も、いつ見ても同じ内容を指し、使った版は、ないものにならない。
/// 控えの後に閉じたものは、何度戻しても閉じている
#[test]
fn wmh_36_37_numbers_and_closings_survive_any_order() {
    std::thread::scope(|scope| {
        for seed in 0..10 {
            scope.spawn(move || random(seed));
        }
    });
}

/// 今ある版と、その定義
fn definitions(store: &Store, task: TaskId) -> Vec<(u32, TaskDef)> {
    let sql = "SELECT version FROM task_versions WHERE task = ?1 AND version > 0";
    view(store, |view| {
        let mut all = view.0.prepare(sql).unwrap();
        let all = all.query_map([task.0.to_string()], |row| row.get(0));
        let all: Vec<u32> = all.unwrap().map(Result::unwrap).collect();
        let read = |own| view.task_definition(task, Ver::new(own)).unwrap().unwrap();
        all.into_iter().map(|own| (own, read(own))).collect()
    })
}

fn random(seed: u64) {
    let dir = TempDir::new("random");
    let root = made(&dir, "root");
    let store = patient(&root);
    let mut dice = Dice(seed * 7919 + 1);
    let (mut revs, mut versions) = (BTreeMap::new(), BTreeMap::new());
    let (mut truth, mut all): (Truth, BTreeMap<Ulid, Truth>) = Default::default();
    let mut tasks: Vec<TaskId> = Vec::new();
    let mut restored = 0;
    for step in 0..40 {
        let time = NOON + step * DAY / 4;
        let live: Vec<TaskId> = truth.keys().copied().collect();
        let before = truth.clone();
        let request = by_person(&store, time);
        let mut judged = None;
        let mut back = None;
        match dice.roll(10) {
            0 | 1 => {
                let conditions = Some(vec!["条件".into()]);
                let add = Op::TaskAdd(TaskAdd {
                    title: "架空の題".into(),
                    fields: TaskFields {
                        purpose: Some("目的".into()),
                        conditions,
                        ..TaskFields::default()
                    },
                    ready: true,
                    ..TaskAdd::default()
                });
                let own = applied(run(&store, &request, &add));
                tasks.push(TaskId(own.items[0].obj.id));
                truth.insert(*tasks.last().unwrap(), false);
            }
            2..=4 if !live.is_empty() => {
                let task = live[dice.roll(live.len())];
                let own = Op::TaskEdit(TaskEdit {
                    task,
                    expect: None,
                    title: Some(Fresh.next().to_string()),
                    summary: None,
                    fields: TaskFields {
                        purpose: Some(Fresh.next().to_string()),
                        ..TaskFields::default()
                    },
                    requester: None,
                    assignee: None,
                    parent: None,
                    goals: None,
                    projects: None,
                    derived_from: Vec::new(),
                    reason: None,
                });
                applied(run(&store, &request, &own));
            }
            5 | 6 if !live.is_empty() => {
                let (task, shut) = (live[dice.roll(live.len())], dice.roll(3) > 0);
                let own = if shut {
                    Permission::Deny
                } else {
                    Permission::Allow
                };
                let except = [(Provider::parse("codex").unwrap(), own)].into();
                let own = Op::Visibility(Visibility {
                    targets: vec![(task.into(), None)],
                    ai: Some(Ai::new(Permission::Allow, except)),
                    external: None,
                    linked: Some(false),
                    reason: None,
                });
                applied(run(&store, &request, &own));
                judged = Some((task, shut));
            }
            7 => drop(back_up(&store, &request, None).unwrap()),
            _ => {
                let own: Vec<Ulid> = items(&store).into_iter().map(|own| own.0.id).collect();
                if !own.is_empty() {
                    let id = own[dice.roll(own.len())];
                    restore(&store, id, time);
                    back = Some(id);
                    restored += 1;
                }
            }
        }
        for (own, _) in items(&store) {
            all.entry(own.id).or_insert_with(|| before.clone());
        }
        if let Some((task, shut)) = judged {
            for own in all.values_mut().chain([&mut truth]) {
                own.entry(task).and_modify(|own| *own = shut);
            }
        }
        if let Some(id) = back {
            truth = all[&id].clone();
        }

        for task in &tasks {
            let found = object(&store, *task);
            assert_eq!(found.is_some(), truth.contains_key(task), "{seed} {step}");
            let Some(Object::Task(own)) = found else {
                continue;
            };
            assert!(
                !truth[task] || !codex(&own.now.held.audience),
                "{seed} {step}"
            );
            let (rev, now) = (own.now.held.rev, &own.now);
            let content = format!(
                "{:?}",
                (now.title, now.version.now, now.state, &now.held.audience)
            );
            let known = revs.entry((*task, rev)).or_insert_with(|| content.clone());
            assert_eq!(*known, content, "{seed} {step}");
            let used = version_of(Some(&Object::Task(own.clone()))).used;
            for (number, def) in definitions(&store, *task) {
                let known = versions
                    .entry((*task, number))
                    .or_insert_with(|| def.clone());
                assert_eq!(*known, def, "{seed} {step}");
            }
            let most = versions.range((*task, 0)..=(*task, u32::MAX)).next_back();
            assert!(most.unwrap().0.1 <= used, "{seed} {step}");
        }
        let most = limits(&root).into_iter().max().unwrap();
        assert!(revs.keys().all(|(_, own)| i64::from(own.0) <= most));
    }
    assert!(restored > 3, "{seed}: {restored}");
}
