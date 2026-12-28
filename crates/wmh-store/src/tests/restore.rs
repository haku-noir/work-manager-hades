//! 控えから戻す試験（12章。WMH-26、31、32、36、37、41）。

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use serde_json::json;
use wmh_rules::change::{EventKind, Value};
use wmh_rules::ids::{ActorId, OpId, ProjectId, TaskId, TextId, Time, Ulid, Ver};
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
use crate::backup::Met;
use crate::notes;
use crate::{Backup, DbView, Input, Position, Restored, Source};

mod preview;

mod lost;

type Done = Result<Option<Restored>, ChangeError>;

/// 先に試して、何も変えずに、戻したときと同じに答えることを確かめてから、戻す
fn restore_by(store: &Store, request: &Request, from: Source, accept: bool) -> Done {
    let tried = preview::unchanged(store, || preview::try_by(store, request, from, accept));
    let done = restore_only(store, request, from, accept);
    preview::same(&tried, &done);
    done
}

/// 試さずに戻す。戻す途中で止めるときと、書けないようにして断らせるときに使う
fn restore_only(store: &Store, request: &Request, from: Source, accept: bool) -> Done {
    let input = Input::new("backup restore", &json!(format!("{from:?} {accept}")));
    store.restore(request, &input, from, accept)
}

fn restore(store: &Store, id: Ulid, time: u64) -> Restored {
    let done = restore_by(store, &by_person(store, time), Source::Id(id), false);
    done.unwrap().unwrap()
}

/// 子のプロセスで、同じ操作として戻す。操作する人は、DBから読めないことがあるので渡す
pub fn rescue(store: &Store, task: &str) {
    let all: Vec<&str> = task.split(' ').collect();
    let id = |at: usize| Ulid::parse(all[at]).unwrap();
    let mut request = Request {
        at: Time(all[3].parse().unwrap()),
        op: OpId(id(2)),
        ..request(ActorId(id(1)))
    };
    request.given.reader_arg = Some(Reader::Human);
    let done = restore_by(store, &request, Source::Id(id(0)), all[4] == "true").unwrap();
    println!("result={}", done.unwrap().position);
}

/// `request` で戻す子のプロセスを、`point` で強制終了する
fn stop_restoring(root: &Path, point: &str, id: Ulid, request: &Request, accept: bool) {
    let by = request.given.actor_arg.unwrap().0;
    let task = format!(
        "rescue {id} {by} {} {} {accept}",
        request.op.0, request.at.0
    );
    let mut child = Process::start(root, Some(point), &task);
    child.wait_for(REACHED);
    child.kill();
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

fn rev(store: &Store, obj: impl Into<Obj>) -> u64 {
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

/// 使った番号が分からないときの、どの控えにも共通の上限。2026年からの経過秒の10倍で、切り上げる
fn common(time: u64) -> u64 {
    let past = time - 1_767_225_600_000;
    past.div_ceil(100)
}

fn limits(root: &Path) -> Vec<u64> {
    let all = notes::read(&folder(root)).unwrap().bodies();
    all.iter().filter_map(|own| own["top"].as_u64()).collect()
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
    assert!(!done.may_miss);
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
        .find(|own| Some(&own.0.place) == done.previous.as_ref());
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

/// WMH-17、36。控えの後に子が増えたか減っただけの親は、戻しても、更新番号だけが新しくなる。更新日時は変わらず、
/// 消えた子があったと分からない
#[test]
fn wmh_17_36_a_restore_dates_only_what_itself_changed() {
    let dir = TempDir::new("restore-parent");
    let store = patient(&made(&dir, "root"));
    let [quiet, edited] = [0; 2].map(|_| new_project(&store, NOON));
    let updated = |id: ProjectId| view(&store, |view| view.updated_at(id.into()).unwrap().unwrap());
    let backup = now(&store, NOON);
    for (parent, time) in [(quiet, NOON + 1), (edited, NOON + 2)] {
        let add = Op::ProjectAdd(ProjectAdd {
            parent: Some(parent),
            ..add_project("架空の子")
        });
        applied(run(&store, &at(&store, time), &add));
    }
    applied(edit(&store, edited, NOON + 3));
    assert_eq!([quiet, edited].map(updated), [NOON, NOON + 3].map(Time));
    let used = [quiet, edited].map(|id| rev(&store, id));
    restore(&store, backup.id, NOON + 4);
    assert_eq!([quiet, edited].map(updated), [NOON, NOON + 4].map(Time));
    let now = [quiet, edited].map(|id| rev(&store, id));
    assert_eq!(now, used.map(|rev| rev + 1));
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
    let refused = restore_only(&store, &request, Source::Id(backup.id), true);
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
    // 戻した後の片付けが、控えのファイルも直す。直す前のものを、置き直して使う
    let file = folder(&root).join(&backup.place);
    let before = fs::read(&file).unwrap();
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
    assert!(notes::write(&tx, &folder(&root), Time(NOON), 0, &[line], &Met::default()).unwrap());
    tx.commit().unwrap();
    drop(conn);
    restore(&store, empty.id, NOON);
    fs::write(&file, &before).unwrap();
    let done = restore(&store, backup.id, NOON);
    assert_eq!(
        (done.redacted, body(&store, project)),
        (1, ("［消去］".into(), 1))
    );

    restore(&store, empty.id, NOON);
    fs::write(&file, &before).unwrap();
    erase(&file, &part.0);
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
                assert!(limits(&root).into_iter().max().unwrap() >= rev(&store, project));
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
    let expected = ChangeError::Store(StoreError::NotAdminThen(vec![admin(&store)]));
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

    // ほかのDBの控え。今の記録につながらないので、承知した印が要り、番号を飛ばす
    let from = Source::Place(&strange.place);
    let by_them = Request {
        at: Time(NOON + 2 * DAY),
        ..by_person(&theirs, NOON)
    };
    let refused = restore_by(&store, &by_them, from, true);
    assert!(refused.is_err(), "今のDBの管理者ではない");
    assert!(object(&store, project).is_some());
}

/// 一つのProjectを閉じる前の控えと、閉じた後の、書き込み途中のファイルの残ったDB
struct Broken {
    dir: TempDir,
    root: PathBuf,
    store: Store,
    project: ProjectId,
    backup: Backup,
    /// 壊す前に作った、戻す操作
    request: Request,
}

/// DBの壊し方
#[derive(Clone, Copy, Debug)]
enum Harm {
    Head,
    Short,
    Middle,
    /// 本体がなく、書き込み途中のファイルだけがある
    OnlyWal,
    Nothing,
}

const HARMS: [Harm; 5] = [
    Harm::Head,
    Harm::Short,
    Harm::Middle,
    Harm::OnlyWal,
    Harm::Nothing,
];

impl Broken {
    fn new(name: &str) -> Self {
        let dir = TempDir::new(name);
        let root = made(&dir, "root");
        let store = patient(&root);
        let project = new_project(&store, NOON);
        let backup = now(&store, NOON);
        turn(&store, project, Permission::Deny, NOON);
        let request = by_person(&store, NOON + 1);
        // 確定した後に落ちて、書き込み途中のファイルが残る
        let mut child = Process::start(&root, Some("change:committed"), "same");
        child.wait_for(REACHED);
        child.kill();
        assert!(fs::metadata(wal(&root)).unwrap().len() > 0);
        Self {
            dir,
            root,
            store,
            project,
            backup,
            request,
        }
    }

    fn harm(&self, how: Harm) {
        let mut bytes = fs::read(db(&self.root)).unwrap();
        match how {
            Harm::Head => bytes[..200].fill(7),
            Harm::Short => bytes.truncate(5000),
            Harm::Middle => {
                // 先頭は読めるが、中が壊れている
                fs::remove_file(wal(&self.root)).unwrap();
                let half = bytes.len() / 8192 * 4096;
                bytes[half..half + 4096 * 12].fill(0);
            }
            Harm::OnlyWal => return fs::remove_file(db(&self.root)).unwrap(),
            Harm::Nothing => {
                fs::remove_file(db(&self.root)).unwrap();
                fs::remove_file(wal(&self.root)).unwrap();
                let shm = folder(&self.root).join("wmh.sqlite3-shm");
                return fs::remove_file(shm).unwrap();
            }
        }
        fs::write(db(&self.root), bytes).unwrap();
    }

    fn restore(&self, accept: bool) -> Done {
        restore_by(
            &self.store,
            &self.request,
            Source::Id(self.backup.id),
            accept,
        )
    }

    /// 移したフォルダにある、DBのファイル
    fn aside(&self, name: &str) -> Vec<(String, Vec<u8>)> {
        let folder = folder(&self.root).join(name);
        let all = names(&folder).into_iter();
        all.map(|own| (own.clone(), fs::read(folder.join(own)).unwrap()))
            .filter(|own| !own.0.ends_with("-shm") && !own.1.is_empty())
            .collect()
    }
}

/// WMH-31、36、37。今のDBが読めなければ、控えの中の管理者が戻す。番号は上限の次から、公開範囲は記録から
/// 決める。読めないファイルは、組のまま移して残す
#[test]
fn wmh_36_37_a_broken_database_is_replaced() {
    for how in HARMS {
        let own = Broken::new("broken-database");
        own.harm(how);
        let kept: Vec<_> = ["wmh.sqlite3", "wmh.sqlite3-wal"]
            .into_iter()
            .filter_map(|name| {
                Some((
                    name.to_owned(),
                    fs::read(folder(&own.root).join(name)).ok()?,
                ))
            })
            .collect();
        assert!(
            run(&own.store, &own.request, &add_agent()).is_err(),
            "{how:?}"
        );
        let done = own.restore(false).unwrap().unwrap();
        assert!(done.skipped && done.complete, "{how:?}");
        assert_eq!((done.visibility, &done.backup), (1, &own.backup));
        assert!(!open(&own.store, own.project), "{how:?}");
        assert_eq!(rev(&own.store, own.project), 1001);
        assert_eq!(limits(&own.root).into_iter().max(), Some(2000));
        match (&done.previous, how) {
            (None, Harm::Nothing) => {}
            (Some(name), _) => {
                assert!(name.starts_with("backups/broken-"), "{name}");
                assert!(own.aside(name) == kept, "{how:?}");
            }
            other => panic!("{other:?}"),
        }
        // 返事は、送り直しでも返る
        assert_eq!(own.restore(false), Ok(Some(done.clone())));
        assert_eq!(
            view(&own.store, |view| view.position().unwrap()),
            done.position
        );
        applied(edit(&own.store, own.project, NOON + DAY));
        assert_eq!(super::contents(&own.root).len(), 2, "{how:?}");
        assert_eq!(
            names(&backups(&own.root))
                .iter()
                .filter(|own| own.contains("restoring"))
                .count(),
            0
        );
        for (item, _) in items(&own.store) {
            assert_eq!(own.store.verify(item.id).unwrap().unwrap().1, [""; 0]);
        }
    }
}

/// 移して作り直す途中のどこで止まっても、空のDBも、二つの内容が混ざったDBもできない。もう一度戻せて、番号を
/// 使い回さず、緩まない。移したファイルの組も残る
#[test]
fn a_replacement_stopped_midway_can_be_done_again() {
    let placing = ["init:ready", "init:checked", "init:placed"];
    let points = ["restore:copied", "restore:fixed", "restore:noted"];
    std::thread::scope(|scope| {
        for point in points.into_iter().chain(stop::REBUILD).chain(placing) {
            scope.spawn(move || {
                let own = Broken::new("rebuild-stop");
                own.harm(Harm::Head);
                let main = fs::read(db(&own.root)).unwrap();
                let left = fs::read(wal(&own.root)).unwrap();
                let by = own.request.given.actor_arg.unwrap().0;
                let (op, at) = (own.request.op.0, own.request.at.0);
                let task = format!("rescue {} {by} {op} {at} false", own.backup.id);
                let mut child = Process::start(&own.root, Some(point), &task);
                child.wait_for(REACHED);
                let short = super::store(&own.root, Duration::ZERO);
                let busy = restore_only(&short, &own.request, Source::Id(own.backup.id), false);
                assert_eq!(busy, Err(ChangeError::Store(StoreError::Busy)), "{point}");
                child.kill();

                let done = point == "init:placed";
                // 書き込み途中のファイルを失った本体は、どの時点にもない
                let old = fs::read(db(&own.root)).is_ok_and(|own| own == main);
                let beside = fs::read(wal(&own.root)).is_ok_and(|own| own == left);
                assert!(!old || beside, "{point}");
                assert_eq!(own.store.generation().is_ok(), done, "{point}");
                let again = init(&own.store, OTHER_GENERATION);
                assert!(again.is_err(), "{point}");
                assert_eq!(own.store.generation().is_ok(), done, "{point}");
                let used = if done {
                    rev(&own.store, own.project)
                } else {
                    1000
                };
                let restored = own.restore(false).unwrap().unwrap();
                assert!(
                    restored.complete && !open(&own.store, own.project),
                    "{point}"
                );
                // 済んでいれば、送り直しは返事を返すだけ
                let now = rev(&own.store, own.project);
                assert_eq!((now > used, now >= used), (!done, true), "{point}");
                assert!(
                    limits(&own.root).into_iter().max().unwrap() >= rev(&own.store, own.project)
                );
                let kept = names(&backups(&own.root)).into_iter();
                let kept = kept.filter(|name| name.starts_with("broken-"));
                let whole = kept.filter(|name| {
                    let all = own.aside(&format!("backups/{name}"));
                    all.len() == 2 && all[0].1 == main && all[1].1 == left
                });
                assert_eq!(whole.count(), 1, "{point}");
                applied(edit(&own.store, own.project, NOON + DAY));
                assert_eq!(super::contents(&own.root).len(), 2, "{point}");
            });
        }
    });
}

/// WMH-37、41。記録がなければ、承知した印が要る。控えにいない人は断り、控えの中の管理者を示す。断ったら、
/// 読めないDBにも触れない
#[test]
fn wmh_37_41_a_broken_database_needs_its_record_and_administrator() {
    let own = Broken::new("needs");
    let agent = applied(run(&own.store, &at(&own.store, NOON), &add_agent()));
    let agent = ActorId(agent.items[0].obj.id);
    own.harm(Harm::Head);
    fs::remove_file(backups(&own.root).join("notes.jsonl")).unwrap();
    let before = (super::contents(&own.root), names(&backups(&own.root)));
    let from = Source::Id(own.backup.id);
    assert_eq!(
        own.restore(false),
        Err(ChangeError::Store(StoreError::CannotReapply))
    );
    let known = own.request.given.actor_arg.unwrap();
    let strange = Request {
        at: Time(NOON),
        ..request(agent)
    };
    let refused = restore_by(&own.store, &strange, from, true);
    let expected = StoreError::NotAdminThen(vec![known]);
    assert_eq!(refused, Err(ChangeError::Store(expected)));
    assert!((super::contents(&own.root), names(&backups(&own.root))) == before);

    let late = Request {
        at: Time(NOON + 3 * DAY),
        ..own.request.clone()
    };
    let done = restore_by(&own.store, &late, from, true).unwrap().unwrap();
    assert!(done.skipped && !done.complete);
    assert!(open(&own.store, own.project));
    let least = common(NOON + 3 * DAY);
    assert_eq!(rev(&own.store, own.project), least + 1);
    assert_eq!(limits(&own.root), [least + 1000]);
    assert!(done.may_miss);
}

/// WMH-36。記録が失われて始め直した後は、前の控えが覚えている行がない。使った番号が分からないので、飛ばす
#[test]
fn wmh_36_an_old_backup_does_not_trust_a_new_record() {
    let own = Broken::new("new-record");
    fs::remove_file(backups(&own.root).join("notes.jsonl")).unwrap();
    applied(edit(&own.store, own.project, NOON));
    own.harm(Harm::Head);
    let _ = fs::remove_file(wal(&own.root));
    let done = own.restore(true).unwrap().unwrap();
    assert!(done.skipped && !done.complete);
    assert_eq!(rev(&own.store, own.project), common(NOON + 1) + 1);
}

/// WMH-36、37。PCごと失った後に、ほかの場所の控えだけから戻す。写した後のことは分からないので、承知した印が
/// 要り、番号を飛ばす
#[test]
fn wmh_36_37_a_copy_alone_can_start_again() {
    let own = Broken::new("alone");
    let to = own.dir.join("to");
    fs::create_dir(&to).unwrap();
    let copy = back_up(&own.store, &by_person(&own.store, NOON), to.to_str()).unwrap();
    // 写した後に緩めても、写しの後の記録にはない
    turn(&own.store, own.project, Permission::Allow, NOON);
    let fresh = own.dir.join("fresh");
    let store = patient(&fresh);
    let from = Source::Place(&copy.place);
    let refused = restore_by(&store, &own.request, from, false);
    assert_eq!(refused, Err(ChangeError::Store(StoreError::CannotReapply)));
    assert_eq!(store.generation(), Err(StoreError::Missing));
    let late = Request {
        at: Time(NOON + DAY),
        ..own.request.clone()
    };
    let done = restore_by(&store, &late, from, true).unwrap().unwrap();
    assert_eq!(
        (done.previous, done.complete, done.skipped),
        (None, false, true)
    );
    assert!(!open(&store, own.project));
    let least = common(NOON + DAY);
    assert_eq!(rev(&store, own.project), least + 1);
    applied(edit(&store, own.project, NOON + DAY));
    assert_eq!(limits(&fresh), [least + 1000]);
    // 戻した後の控えと記録は、この場所のもの
    let next = now(&store, NOON + DAY);
    turn(&store, own.project, Permission::Allow, NOON + DAY);
    turn(&store, own.project, Permission::Deny, NOON + DAY);
    fs::write(db(&fresh), "壊れた").unwrap();
    // 控えの中にある操作のIDは、もう使えない
    let from = Source::Id(next.id);
    let used = restore_by(&store, &late, from, false);
    assert_eq!(used, Err(ChangeError::OpMismatch));
    let late = Request {
        op: OpId(Fresh.next()),
        ..late
    };
    let done = restore_by(&store, &late, from, false);
    assert!(done.unwrap().unwrap().complete);
    assert!(!open(&store, own.project));
}

/// WMH-36、37。写した記録を置いただけか、最後の行が壊れていれば、そろっているとは見ない
#[test]
fn wmh_36_37_a_record_that_may_lack_its_end_is_not_trusted() {
    for how in ["carried", "last", "moved"] {
        let own = Broken::new("not-trusted");
        let record = backups(&own.root).join("notes.jsonl");
        let mut bytes = fs::read(&record).unwrap();
        if how == "carried" {
            let to = own.dir.join("to");
            fs::create_dir(&to).unwrap();
            back_up(&own.store, &by_person(&own.store, NOON), to.to_str()).unwrap();
            let name = names(&to).into_iter().find(|own| own.ends_with(".jsonl"));
            bytes = fs::read(to.join(name.unwrap())).unwrap();
        }
        if how == "last" {
            // 後から作った控えの行を除いて、厳しくした行を最後にする
            let last = notes::lines(&bytes, 0).pop().unwrap().at as usize;
            bytes.truncate(last);
            bytes[last - 5] ^= 1;
        }
        fs::write(&record, bytes).unwrap();
        own.harm(Harm::Head);
        let root = own.dir.join("elsewhere");
        let store = match how {
            "moved" => {
                fs::rename(&own.root, &root).unwrap();
                patient(&root)
            }
            _ => own.store.clone(),
        };
        let from = Source::Id(own.backup.id);
        let refused = restore_by(&store, &own.request, from, false);
        assert_eq!(
            refused,
            Err(ChangeError::Store(StoreError::CannotReapply)),
            "{how}"
        );
        let done = restore_by(&store, &own.request, from, true);
        assert!(!done.unwrap().unwrap().complete, "{how}");
        assert_eq!(rev(&store, own.project), common(NOON + 1) + 1, "{how}");
        assert_eq!(open(&store, own.project), how == "last", "{how}");
    }
}

/// 厳しくしたことを記録に書けないまま、その行のほかが壊れたDB
struct Unsaid {
    _dir: TempDir,
    root: PathBuf,
    store: Store,
    project: ProjectId,
    backup: Backup,
    request: Request,
}

impl Unsaid {
    fn new(name: &str) -> Self {
        let dir = TempDir::new(name);
        let root = made(&dir, "root");
        let store = patient(&root);
        let project = new_project(&store, NOON);
        let backup = now(&store, NOON);
        let record = backups(&root).join("notes.jsonl");
        super::backup::read_only(&record, true);
        turn(&store, project, Permission::Deny, NOON);
        super::backup::read_only(&record, false);
        let request = by_person(&store, NOON);
        let whole = fs::read(db(&root)).unwrap();
        let harmed = (1..whole.len() / 4096).find(|page| {
            let mut bytes = whole.clone();
            bytes[page * 4096..(page + 1) * 4096].fill(0);
            fs::write(db(&root), bytes).unwrap();
            let read = |conn: &Connection| {
                let own = notes::unsaid(conn).is_ok_and(|own| own.len() == 1);
                own && !crate::backup::look(conn).is_ok_and(|own| own.is_empty())
            };
            let found = store.read_until(Instant::now(), |tx| Ok(read(tx)));
            found.unwrap_or(false)
        });
        assert!(harmed.is_some());
        Self {
            _dir: dir,
            root,
            store,
            project,
            backup,
            request,
        }
    }
}

/// WMH-37。まだ記録に書けていない分は、中が壊れたDBからも拾い、移す前に記録する。書けなければ、移さない
#[test]
fn wmh_37_unsaid_notes_are_saved_from_a_broken_database() {
    let own = Unsaid::new("saved-unsaid");
    let from = Source::Id(own.backup.id);
    let record = backups(&own.root).join("notes.jsonl");
    let before = super::contents(&own.root);
    super::backup::read_only(&record, true);
    let refused = restore_only(&own.store, &own.request, from, false);
    super::backup::read_only(&record, false);
    assert!(refused.is_err());
    assert!(super::contents(&own.root) == before);
    let done = restore_by(&own.store, &own.request, from, false);
    assert!(done.unwrap().unwrap().previous.unwrap().contains("broken"));
    assert!(!open(&own.store, own.project));
    applied(edit(&own.store, own.project, NOON));
    let all = notes::read(&folder(&own.root)).unwrap().bodies();
    assert_eq!(all.iter().filter(|own| own["kind"] == "shut").count(), 1);
}

/// 待てば済むものと、新しい形のDBは、壊れているとは見ない。移したDBは、30日を過ぎたら、WMHのファイルだけ消す
#[test]
fn only_a_broken_database_is_moved_and_it_goes_after_a_month() {
    let own = Broken::new("moved-aside");
    applied(edit(&own.store, own.project, NOON));
    let sound = fs::read(db(&own.root)).unwrap();
    set_newer(&raw(&own.root));
    let newer = own.restore(true);
    let newer = matches!(
        newer,
        Err(ChangeError::Store(StoreError::NewerSchema { .. }))
    );
    assert!(newer);
    fs::write(db(&own.root), sound).unwrap();
    let _ = fs::remove_file(wal(&own.root));

    own.harm(Harm::Short);
    let first = own.restore(false).unwrap().unwrap().previous.unwrap();
    fs::write(db(&own.root), "壊れた").unwrap();
    let again = Request {
        op: OpId(Fresh.next()),
        ..own.request.clone()
    };
    let from = Source::Id(own.backup.id);
    let second = restore_by(&own.store, &again, from, false)
        .unwrap()
        .unwrap();
    let second = second.previous.unwrap();
    assert_ne!(first, second);
    let [first, second] = [first, second].map(|own_name| folder(&own.root).join(own_name));
    fs::write(second.join("メモ.txt"), "人のファイル").unwrap();
    change_at(&own.store, NOON + 30 * DAY);
    assert!(first.join("wmh.sqlite3").exists());
    change_at(&own.store, NOON + 31 * DAY);
    assert!(!first.exists());
    assert_eq!(names(&second), ["メモ.txt"]);
}

fn next(request: &Request, time: u64) -> Request {
    Request {
        op: OpId(Fresh.next()),
        at: Time(time),
        ..request.clone()
    }
}

/// WMH-36、37。記録がDBより先に進んでいることは、戻す前の控えを作った所で止まっても、忘れない。その控えから
/// 戻しても、当てていなかった分を見落とさない
#[test]
fn wmh_36_37_a_record_ahead_is_not_forgotten_by_a_stop() {
    let dir = TempDir::new("ahead-stop");
    let root = made(&dir, "root");
    let store = patient(&root);
    let project = new_project(&store, NOON);
    let backup = now(&store, NOON);
    let old = fs::read(db(&root)).unwrap();
    turn(&store, project, Permission::Deny, NOON);
    applied(edit(&store, project, NOON));
    fs::write(db(&root), old).unwrap();
    let request = by_person(&store, NOON + 1);
    stop_restoring(&root, "restore:backed_up", backup.id, &request, false);
    let first = items(&store)[0].0.clone();
    let done = restore_by(&store, &request, Source::Id(backup.id), false);
    assert!(done.unwrap().unwrap().skipped);
    assert!(!open(&store, project) && rev(&store, project) > 1000);
    let mut all = items(&store).into_iter();
    let empty = all.find(|own| own.0.objects == 1).unwrap().0;
    restore(&store, empty.id, NOON + 2);
    assert_eq!(object(&store, project), None);
    restore(&store, first.id, NOON + 3);
    assert!(!open(&store, project));
}

/// WMH-36、37。復元が途中で止まった後に、どの控えを作っても、まだ当てていない行を処理済みにしない
#[test]
fn wmh_36_37_a_backup_between_does_not_settle_the_record() {
    for how in ["here", "elsewhere", "daily"] {
        let dir = TempDir::new("between");
        let root = made(&dir, "root");
        let store = patient(&root);
        let [project, other] = [0; 2].map(|_| new_project(&store, NOON));
        let backup = now(&store, NOON);
        let old = fs::read(db(&root)).unwrap();
        turn(&store, project, Permission::Deny, NOON);
        applied(edit(&store, project, NOON));
        let used = rev(&store, project);
        fs::write(db(&root), old).unwrap();
        let request = by_person(&store, NOON + 1);
        stop_restoring(&root, "restore:backed_up", backup.id, &request, false);
        match how {
            "here" => drop(now(&store, NOON + 2)),
            "elsewhere" => {
                let to = dir.join("to");
                fs::create_dir(&to).unwrap();
                back_up(&store, &by_person(&store, NOON + 2), to.to_str()).unwrap();
            }
            _ => {
                let before = items(&store).len();
                applied(edit(&store, other, NOON + DAY));
                assert_eq!(items(&store).len(), before + 1);
            }
        }
        // その間に作った控えも、当てていない行を覚えている
        let between = items(&store)[0].0.id;
        let done = restore_by(&store, &request, Source::Id(backup.id), false);
        assert!(done.unwrap().unwrap().skipped, "{how}");
        assert!(!open(&store, project), "{how}");
        assert!(rev(&store, project) > used, "{how}");
        fs::write(db(&root), "壊れた").unwrap();
        let request = next(&request, NOON + 2 * DAY);
        let done = restore_by(&store, &request, Source::Id(between), false);
        assert!(done.unwrap().is_some(), "{how}");
        assert!(!open(&store, project), "{how}");
    }
}

/// WMH-37。読めないDBから拾った、まだ書けていない分は、DBを移す前に記録する。移した後に止まっても失わない
#[test]
fn wmh_37_saved_unsaid_notes_survive_a_stop() {
    let own = Unsaid::new("unsaid-stop");
    stop_restoring(
        &own.root,
        "rebuild:cleared",
        own.backup.id,
        &own.request,
        false,
    );
    let done = restore_by(&own.store, &own.request, Source::Id(own.backup.id), false);
    assert!(done.unwrap().unwrap().complete);
    assert!(!open(&own.store, own.project));
}

fn new_task(store: &Store, time: u64, from: &[Obj]) -> TaskId {
    let add = Op::TaskAdd(TaskAdd {
        title: "架空の題".into(),
        fields: TaskFields {
            purpose: Some("目的".into()),
            conditions: Some(vec!["条件".into()]),
            ..TaskFields::default()
        },
        ready: true,
        derived_from: from.iter().map(|own| origin(*own)).collect(),
        ..TaskAdd::default()
    });
    TaskId(
        applied(run(store, &by_person(store, time), &add)).items[0]
            .obj
            .id,
    )
}

fn origin(own: impl Into<Obj>) -> Origin {
    Origin {
        to: Ref::Wmh(own.into(), None, None),
        audience: None,
    }
}

/// 目的と、内容の元を変える
fn edit_task(task: TaskId, purpose: &str, from: &[Obj]) -> Op {
    Op::TaskEdit(TaskEdit {
        task,
        expect: None,
        title: None,
        summary: None,
        fields: TaskFields {
            purpose: Some(purpose.into()),
            ..TaskFields::default()
        },
        requester: None,
        assignee: None,
        parent: None,
        goals: None,
        projects: None,
        derived_from: from.iter().map(|own| origin(*own)).collect(),
        reason: None,
    })
}

fn open_task(store: &Store, task: TaskId) -> bool {
    match object(store, task) {
        Some(Object::Task(own)) => codex(&own.now.held.audience),
        other => panic!("{other:?}"),
    }
}

/// WMH-26、32。対象はずっとあり、元の関係だけがなかった間に、元の記録が厳しくなっても、戻した関係に伝える
#[test]
fn wmh_32_a_restored_relation_follows_its_source() {
    let dir = TempDir::new("relation");
    let root = made(&dir, "root");
    let store = patient(&root);
    let project = new_project(&store, NOON);
    let task = new_task(&store, NOON, &[]);
    let apart = now(&store, NOON);
    let own = edit_task(task, "目的", &[project.into()]);
    applied(run(&store, &by_person(&store, NOON), &own));
    let tied = now(&store, NOON);
    restore(&store, apart.id, NOON);
    turn(&store, project, Permission::Deny, NOON);
    assert!(open_task(&store, task));
    // 伝えた分を記録できなければ、戻さない
    let record = backups(&root).join("notes.jsonl");
    let before = view(&store, |view| view.position().unwrap());
    super::backup::read_only(&record, true);
    let refused = restore_only(&store, &by_person(&store, NOON), Source::Id(tied.id), false);
    super::backup::read_only(&record, false);
    assert!(refused.is_err());
    assert_eq!(view(&store, |view| view.position().unwrap()), before);
    let done = restore(&store, tied.id, NOON);
    assert!(done.complete && !open_task(&store, task));
    // 関係がずっとあったものを、人が緩めていれば、そのままにする
    turn_task(&store, task, Permission::Allow, NOON);
    restore(&store, tied.id, NOON);
    assert!(open_task(&store, task));
}

/// WMH-32、37。DBの本体だけが古い写しに替わっていれば、そこにある元の関係は、元が厳しくなった時のものと限らない
#[test]
fn wmh_32_an_old_relation_is_not_believed() {
    let dir = TempDir::new("old-relation");
    let root = made(&dir, "root");
    let store = patient(&root);
    let [source, user] = [0; 2].map(|_| new_task(&store, NOON, &[]));
    let apart = now(&store, NOON);
    let op = edit_task(user, "元を足す", &[source.into()]);
    applied(run(&store, &by_person(&store, NOON), &op));
    let joined = now(&store, NOON);
    let old = fs::read(db(&root)).unwrap();
    // 関係がない間に、元だけを厳しくする
    restore(&store, apart.id, NOON);
    turn_task(&store, source, Permission::Deny, NOON);
    assert!(open_task(&store, user));
    let _ = fs::remove_file(wal(&root));
    fs::write(db(&root), old).unwrap();
    assert!(open_task(&store, source) && open_task(&store, user));
    restore(&store, joined.id, NOON);
    assert_eq!([source, user].map(|own| open_task(&store, own)), [false; 2]);
}

fn turn_task(store: &Store, task: TaskId, own: Permission, time: u64) {
    let op = turning(task, own);
    applied(run(store, &by_person(store, time), &op));
}

fn turning(task: TaskId, own: Permission) -> Op {
    let except = [(Provider::parse("codex").unwrap(), own)].into();
    Op::Visibility(Visibility {
        targets: vec![(task.into(), None)],
        ai: Some(Ai::new(Permission::Allow, except)),
        external: None,
        linked: Some(false),
        reason: None,
    })
}

/// WMH-37。戻すときに伝えて厳しくした分も記録する。元だけを緩めた後に、もう一度戻しても残る
#[test]
fn wmh_37_what_a_restore_shut_is_noted() {
    let dir = TempDir::new("noted-spread");
    let root = made(&dir, "root");
    let store = patient(&root);
    let source = new_project(&store, NOON);
    let early = now(&store, NOON);
    let task = new_task(&store, NOON, &[source.into()]);
    let late = now(&store, NOON);
    restore(&store, early.id, NOON);
    turn(&store, source, Permission::Deny, NOON);
    restore(&store, late.id, NOON);
    assert!(!open_task(&store, task));
    turn(&store, source, Permission::Allow, NOON);
    assert!(!open_task(&store, task) && open(&store, source));
    restore(&store, early.id, NOON);
    restore(&store, late.id, NOON);
    assert!(!open_task(&store, task) && open(&store, source));
}

/// 要点を書き換え、消去の行も書く。消去の操作の代わり
fn erase_text(root: &Path, text: &str, body: &str, time: u64) {
    let mut conn = raw(root);
    let tx = conn.transaction().unwrap();
    let sql = "UPDATE texts SET body = ?2, erasures = erasures + 1 WHERE id = ?1";
    assert_eq!(tx.execute(sql, [text, body]).unwrap(), 1);
    let sql = "SELECT erasures FROM texts WHERE id = ?1";
    let count: i64 = tx.query_row(sql, [text], |row| row.get(0)).unwrap();
    let line = json!({"kind": "gone", "text": text, "erasures": count}).to_string();
    assert!(notes::write(&tx, &folder(root), Time(time), 0, &[line], &Met::default()).unwrap());
    tx.commit().unwrap();
}

/// WMH-27、37。二度消した文章は、消した回数も引き継ぐ。戻すのを重ねても、消した部分は復活しない
#[test]
fn wmh_27_37_text_erased_twice_stays_erased() {
    let dir = TempDir::new("erased-twice");
    let root = made(&dir, "root");
    let store = patient(&root);
    let empty = now(&store, NOON);
    let project = new_project(&store, NOON);
    let first = now(&store, NOON);
    let Some(Object::Project(own)) = object(&store, project) else {
        panic!()
    };
    let text = own.now.summary.unwrap().0.to_string();
    erase_text(&root, &text, "［消去］点", NOON);
    let second = now(&store, NOON);
    erase_text(&root, &text, "［消去］［消去］", NOON);
    let files = [&first, &second].map(|own| folder(&root).join(&own.place));
    let before = files.each_ref().map(|own| fs::read(own).unwrap());
    // 片付けが直した控えを、直す前のものに戻す
    let put_back = || {
        for (file, bytes) in files.iter().zip(&before) {
            fs::write(file, bytes).unwrap();
        }
    };
    let twice = ("［消去］［消去］".to_owned(), 2);
    for id in [first.id, second.id, first.id] {
        put_back();
        restore(&store, id, NOON);
        assert_eq!(body(&store, project), twice);
    }
    // 今のDBになければ、記録の回数にする
    for id in [first.id, second.id] {
        restore(&store, empty.id, NOON);
        put_back();
        restore(&store, id, NOON);
        assert_eq!(body(&store, project), ("［消去］".into(), 2));
    }
}

/// WMH-36。記録の途中の行が欠けていれば、上限の行も失われたかもしれないので、番号を飛ばす
#[test]
fn wmh_36_a_lost_limit_is_not_ignored() {
    let dir = TempDir::new("lost-limit");
    let root = made(&dir, "root");
    let store = patient(&root);
    let empty = now(&store, NOON);
    let task = new_task(&store, NOON, &[]);
    let backup = now(&store, NOON);
    restore(&store, empty.id, NOON);
    restore(&store, backup.id, NOON);
    applied(run(
        &store,
        &by_person(&store, NOON),
        &edit_task(task, "二つ目", &[]),
    ));
    let used = version_of(object(&store, task).as_ref()).used;
    let before = (rev(&store, task), used);
    assert!(before.0 > 1000 && before.1 > 1000);
    now(&store, NOON);
    let record = backups(&root).join("notes.jsonl");
    let text = fs::read_to_string(&record).unwrap();
    let kept = text.lines().filter(|own| !own.contains("\"top\":2000"));
    let kept: String = kept.map(|own| format!("{own}\n")).collect();
    assert_ne!(kept, text);
    fs::write(&record, kept).unwrap();
    let request = by_person(&store, NOON);
    fs::write(db(&root), "壊れた").unwrap();
    let from = Source::Id(backup.id);
    let refused = restore_by(&store, &request, from, false);
    assert_eq!(refused, Err(ChangeError::Store(StoreError::CannotReapply)));
    restore_by(&store, &request, from, true).unwrap().unwrap();
    applied(run(
        &store,
        &by_person(&store, NOON),
        &edit_task(task, "三つ目", &[]),
    ));
    let used = version_of(object(&store, task).as_ref()).used;
    assert!(rev(&store, task) > before.0 && used > before.1);
}

/// WMH-36。同じ控えだけから、二度立て直しても、番号が重ならない
#[test]
fn wmh_36_two_disasters_from_one_copy_do_not_meet() {
    let dir = TempDir::new("two-disasters");
    let root = made(&dir, "root");
    let store = patient(&root);
    let task = new_task(&store, NOON, &[]);
    let to = dir.join("to");
    fs::create_dir(&to).unwrap();
    let request = by_person(&store, NOON);
    let copy = back_up(&store, &request, to.to_str()).unwrap();
    let from = Source::Place(&copy.place);
    let mut seen: Vec<(u64, u64)> = Vec::new();
    for (name, late) in [("one", 100), ("two", 900), ("three", 60_000), ("four", DAY)] {
        let store = patient(&dir.join(name));
        let own = next(&request, NOON + late);
        restore_by(&store, &own, from, true).unwrap().unwrap();
        let least = rev(&store, task);
        let time = by_person(&store, NOON + late);
        applied(run(&store, &time, &edit_task(task, name, &[])));
        let used = version_of(object(&store, task).as_ref()).used;
        assert!(
            seen.iter().all(|own| least > own.0 && used > own.1),
            "{name}"
        );
        seen.push((rev(&store, task), used));
    }
    // 新しい控えから立て直した後に、残っている古い控えから立て直しても、重ならない
    let root = dir.join("one");
    let store = patient(&root);
    let late = now(&store, NOON + DAY);
    let lose = || {
        fs::write(db(&root), "壊れた").unwrap();
        fs::remove_file(backups(&root).join("notes.jsonl")).unwrap();
    };
    lose();
    let from_late = Source::Id(late.id);
    let own = next(&request, NOON + DAY + 60_000);
    restore_by(&store, &own, from_late, true).unwrap().unwrap();
    let used = rev(&store, task);
    now(&store, NOON + DAY + 61_000);
    lose();
    let own = next(&request, NOON + DAY + 120_000);
    restore_by(&store, &own, from, true).unwrap().unwrap();
    assert!(rev(&store, task) > used);
}

/// WMH-36。古い控えからの復旧が途中で止まり、やり直しても、上限は時刻の分を追い越さない。すぐ後に、写しだけから
/// 戻しても、番号が重ならない
#[test]
fn wmh_36_a_retried_restore_does_not_outrun_the_clock() {
    let dir = TempDir::new("retried");
    let root = made(&dir, "root");
    let store = patient(&root);
    let task = new_task(&store, NOON, &[]);
    let to = dir.join("to");
    fs::create_dir(&to).unwrap();
    let request = by_person(&store, NOON);
    let copy = back_up(&store, &request, to.to_str()).unwrap().place;
    let old = now(&store, NOON);
    fs::write(db(&root), "壊れた").unwrap();
    fs::remove_file(backups(&root).join("notes.jsonl")).unwrap();
    let late = NOON + 20 * DAY;
    let own = next(&request, late);
    stop_restoring(&root, "restore:noted", old.id, &own, true);
    let done = restore_by(&store, &own, Source::Id(old.id), true);
    assert!(done.unwrap().unwrap().skipped);
    let used = rev(&store, task);
    let other = patient(&dir.join("other"));
    let own = next(&request, late + 600_000);
    let done = restore_by(&other, &own, Source::Place(&copy), true);
    assert!(done.unwrap().unwrap().skipped);
    let least = rev(&other, task);
    assert!(least > used, "{least} {used}");
}

/// WMH-36。新しい上限は、引き継いだ上限と、共通の基準の、大きい方。時計が控えか2026年より前のときと、番号に
/// 収まらないときは、断る
#[test]
fn wmh_36_the_clock_or_the_known_limit_decides_the_skip() {
    let dir = TempDir::new("clock-or-limit");
    let store = patient(&made(&dir, "root"));
    let task = new_task(&store, NOON, &[]);
    let request = by_person(&store, NOON);
    let copy = |store: &Store, name: &str, time: u64| {
        let to = dir.join(name);
        fs::create_dir(&to).unwrap();
        let copy = back_up(store, &next(&request, time), to.to_str());
        copy.unwrap().place
    };
    let first = copy(&store, "first", NOON);
    let again = patient(&dir.join("again"));
    let own = next(&request, NOON + DAY);
    let done = restore_by(&again, &own, Source::Place(&first), true);
    assert!(done.unwrap().unwrap().skipped);
    let second = copy(&again, "second", NOON + DAY);
    let limit = common(NOON + DAY) + 1000;
    for (name, late) in [("soon", 60_000), ("later", 101_000)] {
        let store = patient(&dir.join(name));
        let own = next(&request, NOON + DAY + late);
        let done = restore_by(&store, &own, Source::Place(&second), true);
        assert!(done.unwrap().unwrap().skipped);
        let least = match name {
            "soon" => limit,
            _ => common(NOON + DAY + late),
        };
        assert_eq!(rev(&store, task), least + 1, "{name}");
    }

    // 2040年。番号は、32ビットに収まらなくなっている
    let late = 2_208_988_800_000;
    let far = patient(&dir.join("far"));
    let done = restore_by(&far, &next(&request, late), Source::Place(&first), true);
    assert!(done.unwrap().unwrap().skipped);
    assert!(common(late) > u64::from(u32::MAX));
    assert_eq!(rev(&far, task), common(late) + 1);
    let copied = copy(&far, "copied", late + 1000);
    let farther = patient(&dir.join("farther"));
    let own = next(&request, late + 200_000);
    restore_by(&farther, &own, Source::Place(&copied), true)
        .unwrap()
        .unwrap();
    assert_eq!(rev(&farther, task), common(late + 200_000) + 1);

    // 2025年
    let early = copy(&store, "early", 1_750_000_000_000);
    for (from, time, why) in [
        (&first, NOON - 1, "控えを作ったとき"),
        (&early, 1_767_225_599_999, "2026年"),
    ] {
        let store = patient(&dir.join("refused"));
        let refused = restore_by(&store, &next(&request, time), Source::Place(from), true);
        let Err(ChangeError::Store(StoreError::Unavailable(own))) = refused else {
            panic!("{refused:?}")
        };
        assert!(own.contains(why), "{own}");
        assert_eq!(store.generation(), Err(StoreError::Missing));
    }
}

/// WMH-36。作った時刻の違う写しから、どの順に立て直しても、間に使った番号と重ならない
#[test]
fn wmh_36_copies_of_different_times_do_not_meet() {
    let dir = TempDir::new("different-times");
    let root = made(&dir, "root");
    let store = patient(&root);
    let task = new_task(&store, NOON, &[]);
    let to = dir.join("to");
    fs::create_dir(&to).unwrap();
    let copy = |time| {
        let copy = back_up(&store, &by_person(&store, time), to.to_str());
        copy.unwrap().place
    };
    let (old, new) = (copy(NOON), copy(NOON + 30 * DAY));
    let request = by_person(&store, NOON);
    let mut last = (0, 0);
    for (name, from, late) in [
        ("one", &old, 0),
        ("two", &new, 3_600_000),
        ("three", &old, 3_660_000),
        ("four", &new, 3_720_000),
    ] {
        let store = patient(&dir.join(name));
        let own = next(&request, NOON + 31 * DAY + late);
        let done = restore_by(&store, &own, Source::Place(from), true);
        assert!(done.unwrap().unwrap().skipped);
        let least = rev(&store, task);
        let by = next(&request, NOON + 31 * DAY + late);
        applied(run(&store, &by, &edit_task(task, name, &[])));
        let used = version_of(object(&store, task).as_ref()).used;
        assert!(least > last.0 && used > last.1, "{name} {least} {last:?}");
        last = (rev(&store, task), used);
    }
}

/// WMH-10。戻す操作の返事は、別の控えに戻しても残る。送り直しで、もう一度戻さない
#[test]
fn wmh_10_a_restore_is_remembered_by_later_restores() {
    let dir = TempDir::new("remembered");
    let root = made(&dir, "root");
    let store = patient(&root);
    let project = new_project(&store, NOON);
    let one = now(&store, NOON);
    applied(edit(&store, project, NOON));
    let two = now(&store, NOON);
    let request = by_person(&store, NOON);
    let from = Source::Id(one.id);
    let first = restore_by(&store, &request, from, false).unwrap();
    restore(&store, two.id, NOON);
    restore(&store, two.id, NOON);
    applied(edit(&store, project, NOON));
    let before = dump(&store);
    assert_eq!(restore_by(&store, &request, from, false), Ok(first));
    let other = restore_by(&store, &request, from, true);
    assert_eq!(other, Err(ChangeError::OpMismatch));
    assert_eq!(dump(&store), before);
}

/// 入れ替えの途中で止まった後は、次の戻す操作が断られても、`init` は断り続ける。返事には、元のDBを移した場所が
/// 残る
#[test]
fn wmh_12_a_replacement_is_marked_until_it_is_done() {
    for point in ["rebuild:marked", "rebuild:moved", "rebuild:cleared"] {
        let own = Broken::new("marked");
        own.harm(Harm::Head);
        let main = fs::read(db(&own.root)).unwrap();
        stop_restoring(&own.root, point, own.backup.id, &own.request, false);
        let strange = Request {
            at: Time(NOON),
            ..request(ActorId(Fresh.next()))
        };
        let from = Source::Id(own.backup.id);
        assert!(restore_by(&own.store, &strange, from, false).is_err());
        assert!(init(&own.store, OTHER_GENERATION).is_err(), "{point}");
        assert!(own.store.generation().is_err(), "{point}");
        let done = own.restore(false).unwrap().unwrap();
        let previous = done.previous.unwrap();
        let aside = own.aside(&previous);
        assert_eq!(aside[0].0, "wmh.sqlite3", "{point}");
        assert!(aside[0].1 == main && aside.len() == 2, "{point}");
        // 済めば、印は残らない。次に壊れたら、別の場所に移す
        fs::write(db(&own.root), "壊れた").unwrap();
        let again = restore_by(&own.store, &next(&own.request, NOON + 2), from, false);
        let again = again.unwrap().unwrap().previous.unwrap();
        assert_ne!(again, previous);
        assert!(own.aside(&previous)[0].1 == main, "{point}");
        let left = names(&backups(&own.root));
        assert!(
            !left.iter().any(|own| own.contains("replacing")),
            "{left:?}"
        );
    }
    // 消す前に止まった印は、次に開くときに消える。開く前に新しいDBが壊れたら、前に移した本体の上には移さない
    let own = Broken::new("marked-late");
    own.harm(Harm::Head);
    let main = fs::read(db(&own.root)).unwrap();
    stop_restoring(&own.root, "init:placed", own.backup.id, &own.request, false);
    let first = names(&backups(&own.root));
    let first = first.iter().find(|own| own.starts_with("broken-")).unwrap();
    fs::write(db(&own.root), "壊れた").unwrap();
    let request = next(&own.request, NOON + 2);
    stop_restoring(&own.root, "init:placed", own.backup.id, &request, false);
    assert!(own.aside(&format!("backups/{first}"))[0].1 == main);
    let marked = |own: &Broken| {
        let all = names(&backups(&own.root));
        all.iter().any(|own| own.contains("replacing"))
    };
    assert!(marked(&own));
    applied(edit(&own.store, own.project, NOON));
    assert!(!marked(&own));
}

/// WMH-42。戻す控えが期限を過ぎていても、戻し終わるまでは消さない
#[test]
fn wmh_42_the_backup_being_restored_is_kept_until_the_end() {
    let dir = TempDir::new("source-kept");
    let root = made(&dir, "root");
    let store = patient(&root);
    let project = new_project(&store, NOON);
    now(&store, NOON);
    applied(edit(&store, project, NOON));
    let own = now(&store, NOON + DAY);
    let request = by_person(&store, NOON + 40 * DAY);
    for point in ["restore:backed_up", "restore:noted"] {
        stop_restoring(&root, point, own.id, &request, false);
        assert!(folder(&root).join(&own.place).exists(), "{point}");
    }
    let done = restore_by(&store, &request, Source::Id(own.id), false);
    assert_eq!(done.unwrap().unwrap().backup, own);
    assert!(!folder(&root).join(&own.place).exists());
}

/// 片付けた場所には、二度は触れない
#[test]
fn a_cleared_place_is_not_cleared_again() {
    let own = Broken::new("cleared-twice");
    own.harm(Harm::Head);
    let moved = own.restore(false).unwrap().unwrap().previous.unwrap();
    let moved = folder(&own.root).join(moved);
    change_at(&own.store, NOON + 32 * DAY);
    assert!(!moved.exists());
    fs::create_dir(&moved).unwrap();
    fs::write(moved.join("wmh.sqlite3"), "人のファイル").unwrap();
    change_at(&own.store, NOON + 33 * DAY);
    assert!(moved.join("wmh.sqlite3").exists());
}

/// 片付けることを記録できなければ、消さない。消せなければ、次にまた消す
#[test]
fn a_place_is_cleared_only_after_it_is_noted() {
    let own = Broken::new("noted-first");
    own.harm(Harm::Head);
    let moved = own.restore(false).unwrap().unwrap().previous.unwrap();
    let moved = folder(&own.root).join(moved);
    let record = backups(&own.root).join("notes.jsonl");
    super::backup::read_only(&record, true);
    change_at(&own.store, NOON + 32 * DAY);
    super::backup::read_only(&record, false);
    assert!(moved.join("wmh.sqlite3").exists());
    // ファイルとしては消せないもの
    let left = moved.join("wmh.sqlite3-journal");
    fs::create_dir(&left).unwrap();
    change_at(&own.store, NOON + 33 * DAY);
    fs::remove_dir(&left).unwrap();
    fs::write(&left, "残り").unwrap();
    change_at(&own.store, NOON + 34 * DAY);
    assert!(!moved.exists());
    fs::create_dir(&moved).unwrap();
    fs::write(moved.join("wmh.sqlite3"), "人のファイル").unwrap();
    change_at(&own.store, NOON + 35 * DAY);
    assert!(moved.join("wmh.sqlite3").exists());
}

/// WMH-12。入れ替えの途中の印の中身が読めなくても、`init` は断り、戻すことはできる。DBが開ければ、印を消す
#[test]
fn wmh_12_an_unreadable_mark_does_not_block() {
    for bytes in [&[0xff, 0xfe][..], b"{", b"{}", b""] {
        for point in ["rebuild:cleared", "init:placed"] {
            let own = Broken::new("bad-mark");
            own.harm(Harm::Head);
            let id = own.backup.id;
            stop_restoring(&own.root, point, id, &own.request, false);
            let mark = backups(&own.root).join("replacing.json");
            fs::write(&mark, bytes).unwrap();
            assert!(init(&own.store, OTHER_GENERATION).is_err(), "{point}");
            assert!(mark.exists());
            assert!(own.restore(false).unwrap().unwrap().complete, "{point}");
            assert!(!open(&own.store, own.project));
            applied(edit(&own.store, own.project, NOON + 1));
            assert!(!mark.exists(), "{point}");
        }
    }
}

/// 返事の記録には、フォルダの名前を残さない。区切りは、OSの決まりで読む
#[test]
fn a_reply_keeps_only_the_file_name() {
    let dir = TempDir::new("file-name");
    let root = made(&dir, "root");
    let store = patient(&root);
    let to = dir.join("personal-folder");
    fs::create_dir(&to).unwrap();
    let copy = back_up(&store, &by_person(&store, NOON), to.to_str()).unwrap();
    let place: PathBuf = Path::new(&copy.place).components().collect();
    let place = place.to_str().unwrap();
    let request = by_person(&store, NOON);
    let from = Source::Place(place);
    let done = restore_by(&store, &request, from, false).unwrap().unwrap();
    assert_eq!(done.backup.place, place);
    assert_eq!(restore_by(&store, &request, from, false), Ok(Some(done)));
    let sql = "SELECT count(*) FROM requests WHERE reply LIKE '%personal-folder%'";
    let count: i64 = raw(&root).query_row(sql, [], |row| row.get(0)).unwrap();
    assert_eq!(count, 0);
}

/// プロバイダの名前が、記録の行の種類と同じでも、取り違えない
#[test]
fn a_provider_named_like_a_line_is_no_line() {
    let dir = TempDir::new("carried-provider");
    let root = made(&dir, "root");
    let store = patient(&root);
    let empty = now(&store, NOON);
    let project = new_project(&store, NOON);
    let backup = now(&store, NOON);
    let deny = |name| (Provider::parse(name).unwrap(), Permission::Deny);
    let op = Op::Visibility(Visibility {
        targets: vec![(project.into(), None)],
        ai: Some(Ai::new(
            Permission::Allow,
            [deny("carried"), deny("gone")].into(),
        )),
        external: None,
        linked: Some(false),
        reason: None,
    });
    applied(run(&store, &by_person(&store, NOON), &op));
    restore(&store, empty.id, NOON);
    assert!(restore(&store, backup.id, NOON).complete);
}

/// WMH-36、37。今のDBが古い写しに替わり、記録も欠けている。DBが覚えている行そのものがなくても、その先があったと
/// 分かれば、番号も値も今のDBのものを信じず、承知した印を求める
#[test]
fn wmh_36_37_an_old_database_with_a_torn_record_needs_consent() {
    let all = [
        "seen",
        "middle",
        "ends",
        "seen and after",
        "after",
        "all",
        "anew",
        "taken out",
    ];
    std::thread::scope(|scope| {
        for how in all {
            for refused_first in [true, false] {
                scope.spawn(move || old_and_torn(how, refused_first));
            }
        }
    });
}

fn old_and_torn(how: &str, refused_first: bool) {
    let dir = TempDir::new("old-and-torn");
    let root = made(&dir, "root");
    let store = patient(&root);
    let project = new_project(&store, NOON);
    let backup = now(&store, NOON);
    for _ in 0..6 {
        now(&store, NOON);
    }
    let old = fs::read(db(&root)).unwrap();
    let seen = notes::read(&folder(&root)).unwrap().bodies().len() - 1;
    let record = backups(&root).join("notes.jsonl");
    if how == "anew" {
        fs::remove_file(&record).unwrap();
    }
    // 行が抜けて、後の行が前へずれ、時刻も同じなら、途切れだけで見分ける
    let time = NOON + u64::from(how != "taken out");
    for own in [Permission::Deny, Permission::Allow, Permission::Deny] {
        turn(&store, project, own, time);
    }
    applied(edit(&store, project, time));
    let used = rev(&store, project);
    let _ = fs::remove_file(wal(&root));
    fs::write(db(&root), old).unwrap();
    // 行の初めの一文字だけを変える
    let mut bytes = fs::read(&record).unwrap();
    let starts = bytes
        .split_inclusive(|own| *own == b'\n')
        .scan(0, |at, own| {
            *at += own.len();
            Some(*at - own.len())
        });
    let starts: Vec<usize> = starts.collect();
    let last = starts.len() - 1;
    let gone: Vec<usize> = match how {
        "seen" => vec![seen],
        "middle" => vec![seen + 1],
        "ends" => vec![last],
        "seen and after" => vec![seen, seen + 1],
        "after" => (seen + 1..=last).collect(),
        "all" => (seen..=last).collect(),
        _ => Vec::new(),
    };
    assert!(how == "anew" || last > seen + 1, "{how}");
    for at in gone {
        bytes[starts[at]] = b'x';
    }
    if how == "taken out" {
        bytes.drain(starts[1]..starts[seen + 1]);
    }
    fs::write(&record, bytes).unwrap();
    let request = by_person(&store, NOON + 2);
    let from = Source::Id(backup.id);
    // 断られると、記録に一行増える。初めから承知して戻す場合も見る
    if refused_first {
        let refused = restore_by(&store, &request, from, false);
        let expected = Err(ChangeError::Store(StoreError::CannotReapply));
        assert_eq!(refused, expected, "{how}");
    }
    let done = restore_by(&store, &request, from, true).unwrap().unwrap();
    assert!(done.skipped && !done.complete, "{how}");
    assert!(rev(&store, project) > used, "{how}");
    let lost = how == "after" || how == "all";
    assert_eq!(open(&store, project), lost, "{how}");
}

/// 記録があるのに読めないときは、「ない」とみなさずに断る。読めるようになれば、同じ操作のまま戻せる
#[test]
fn wmh_36_37_an_unreadable_record_is_not_taken_as_missing() {
    let dir = TempDir::new("unreadable-record");
    let root = made(&dir, "root");
    let store = patient(&root);
    let project = new_project(&store, NOON);
    let backup = now(&store, NOON);
    let old = fs::read(db(&root)).unwrap();
    turn(&store, project, Permission::Deny, NOON + 1000);
    fs::write(db(&root), old).unwrap();
    let record = backups(&root).join("notes.jsonl");
    let kept = record.with_extension("kept");
    fs::rename(&record, &kept).unwrap();
    // 同じ名前のフォルダは、どのOSでも、ファイルとしては読めない
    fs::create_dir(&record).unwrap();
    let request = by_person(&store, NOON + 2000);
    for accept_loss in [false, true] {
        let done = restore_by(&store, &request, Source::Id(backup.id), accept_loss);
        let why = "控えの後の記録を読めない".to_owned();
        assert_eq!(done, Err(ChangeError::Store(StoreError::Unavailable(why))));
    }
    fs::remove_dir(&record).unwrap();
    fs::rename(&kept, &record).unwrap();
    let done = restore_by(&store, &request, Source::Id(backup.id), true);
    assert!(done.unwrap().unwrap().skipped);
    assert!(!open(&store, project));
}

/// WMH-36、37。記録がないか空なら、今のDBを信じる。行が一つでもあり、DBが覚えている行がその中になければ、記録の
/// 方が進んでいるとみなす。時計が戻っていても、DBの方が新しくても同じ
#[test]
fn wmh_36_37_a_record_without_the_remembered_line_is_ahead() {
    for how in ["none", "empty", "cut", "broken", "torn", "clock back"] {
        let dir = TempDir::new("remembered-line");
        let root = made(&dir, "root");
        let store = patient(&root);
        let project = new_project(&store, NOON);
        let backup = now(&store, NOON);
        for _ in 0..4 {
            now(&store, NOON);
        }
        let record = backups(&root).join("notes.jsonl");
        applied(edit(&store, project, NOON + 5000));
        if how == "clock back" {
            let old = fs::read(db(&root)).unwrap();
            fs::remove_file(&record).unwrap();
            turn(&store, project, Permission::Deny, NOON + 4000);
            fs::write(db(&root), old).unwrap();
        } else {
            let mut bytes = fs::read(&record).unwrap();
            let last = notes::lines(&bytes, 0).pop().unwrap().at as usize;
            match how {
                "cut" => bytes.truncate(last),
                "broken" => bytes[last] = b'x',
                "torn" => bytes = b"x".to_vec(),
                _ => bytes.clear(),
            }
            fs::write(&record, bytes).unwrap();
            if how == "none" {
                fs::remove_file(&record).unwrap();
            }
        }
        let used = rev(&store, project);
        let request = by_person(&store, NOON + 6000);
        let done = restore_by(&store, &request, Source::Id(backup.id), false);
        if how == "none" || how == "empty" {
            let done = done.unwrap().unwrap();
            assert!(done.complete && !done.skipped, "{how}");
            assert_eq!(rev(&store, project), used + 1);
            continue;
        }
        let expected = Err(ChangeError::Store(StoreError::CannotReapply));
        assert_eq!(done, expected, "{how}");
        let done = restore_by(&store, &request, Source::Id(backup.id), true);
        assert!(done.unwrap().unwrap().skipped, "{how}");
        assert!(rev(&store, project) > 1000, "{how}");
        assert_eq!(open(&store, project), how != "clock back", "{how}");
    }
}

/// WMH-26、32、37。記録に書けなかった不可がDBにだけ残り、記録も失われたとき、控えから戻ってくる対象と、戻って
/// くる元の関係にも、その不可が伝わる
#[test]
fn wmh_32_37_an_unsaid_closing_reaches_what_comes_back() {
    for (how, broken) in [
        ("kept", false),
        ("lost", false),
        ("lost", true),
        ("lost and old", false),
    ] {
        let dir = TempDir::new("unsaid-reaches");
        let root = made(&dir, "root");
        let store = patient(&root);
        let [source, joined] = [0; 2].map(|_| new_task(&store, NOON, &[]));
        let before = now(&store, NOON);
        let op = edit_task(joined, "元を足す", &[source.into()]);
        applied(run(&store, &by_person(&store, NOON), &op));
        let away = new_task(&store, NOON, &[source.into()]);
        let backup = now(&store, NOON);
        restore(&store, before.id, NOON);
        let record = backups(&root).join("notes.jsonl");
        super::backup::read_only(&record, true);
        turn_task(&store, source, Permission::Deny, NOON);
        super::backup::read_only(&record, false);
        assert!(open_task(&store, joined));
        let unsaid = view(&store, |view| notes::unsaid(view.0).unwrap());
        assert_eq!(unsaid.len(), 1, "{how}");
        let request = by_person(&store, NOON + 1);
        if how != "kept" {
            fs::remove_file(&record).unwrap();
        }
        if how == "lost and old" {
            // DBの知らない所で、記録が始め直されている
            let other = made(&dir, "other");
            now(&patient(&other), NOON);
            fs::copy(backups(&other).join("notes.jsonl"), &record).unwrap();
        }
        if broken {
            // `unsaid` は読めるまま、ほかの所だけを壊す
            let conn = raw(&root);
            conn.execute_batch("PRAGMA foreign_keys = OFF; DROP TABLE texts;")
                .unwrap();
        }
        let done = restore_by(&store, &request, Source::Id(backup.id), true);
        let done = done.unwrap().unwrap();
        assert_eq!(done.complete, how == "kept", "{how}");
        assert_eq!(
            [source, joined, away].map(|own| open_task(&store, own)),
            [false; 3],
            "{how} {broken}"
        );
    }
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

/// 今ある版と、その定義
fn definitions(view: &DbView, task: TaskId) -> Vec<(u64, TaskDef)> {
    let sql = "SELECT version FROM task_versions WHERE task = ?1 AND version > 0";
    let mut all = view.0.prepare(sql).unwrap();
    let all = all.query_map([task.0.to_string()], |row| row.get(0));
    let all: Vec<u64> = all.unwrap().map(Result::unwrap).collect();
    let read = |own| view.task_definition(task, Ver::new(own)).unwrap().unwrap();
    all.into_iter().map(|own| (own, read(own))).collect()
}

/// 控えごとに、控えの後の判断も重ねた、最低限の不可（モデル `WmhReapply` の `truth`）
type Truth = BTreeMap<TaskId, bool>;

/// WMH-26、27、32、36、37。無作為の列。どの更新番号と版も、いつ見ても同じ内容を指し、使った版は、ないものに
/// ならない。閉じたもの、消したものは、何度戻しても、途中で止めても、そのまま。人が緩めていない記録は、元に
/// した記録より緩くならない
#[test]
fn wmh_36_37_numbers_and_closings_survive_any_order() {
    let all = walks(0, false);
    let most = [
        "restored", "stopped", "broken", "aged", "erased", "wiped", "left", "resent", "told",
    ];
    assert!(most.iter().all(|own| all.contains_key(own)), "{all:?}");
}

/// WMH-36。記録が欠けても、PCごと失って、作った時刻の違う写しのどれかから戻しても、番号は重ならない。閉じたことと
/// 消したことは守れないので、番号だけを見る
#[test]
fn wmh_36_numbers_survive_a_lossy_record() {
    let all = walks(100, true);
    let most = ["restored", "stopped", "broken", "lost", "elsewhere"];
    assert!(most.iter().all(|own| all.contains_key(own)), "{all:?}");
}

/// `first` からの種の列を並べて流し、起きたことを数える
fn walks(first: u64, lossy: bool) -> BTreeMap<&'static str, usize> {
    let mut all = BTreeMap::new();
    std::thread::scope(|scope| {
        let seeds = first..first + WALKS;
        let each = seeds.map(|seed| scope.spawn(move || Walk::new(seed, lossy).run()));
        for own in each.collect::<Vec<_>>() {
            for (name, count) in own.join().unwrap() {
                *all.entry(name).or_default() += count;
            }
        }
    });
    all
}

/// 無作為の列の数
const WALKS: u64 = 12;
/// 公開範囲を緩めてよい、元の側の作業の数。残りは、これらを元にし、人が緩めることはない
const ROOTS: usize = 2;
/// 閉じていない、元にした側の作業の数と、作業の全部の数。閉じたものは開かないので、足りなくなれば足す
const USERS: usize = 2;
const TASKS: usize = 16;

/// 場面の中の一手。作業は並びの番号、控えは場面の中の番号で指す
#[derive(Clone, Copy)]
enum Act {
    Judge(usize, bool),
    Edit(usize, Option<usize>),
    Erase(usize),
    Backup(usize),
    Snapshot,
    Lose,
    /// 控えと、今のDBに起きること（[`Walk::restore`]）
    Restore(usize, usize),
    /// 最後に戻す前の内容の控えから戻す
    Undo(usize),
}

struct Walk {
    _dir: TempDir,
    root: PathBuf,
    store: Store,
    by: Request,
    seed: u64,
    /// 記録を欠けさせるか
    lossy: bool,
    dice: Dice,
    time: u64,
    tasks: Vec<TaskId>,
    truth: Truth,
    backups: BTreeMap<Ulid, Truth>,
    /// 控えを作った順と、その中で閉じていない作業
    inside: BTreeMap<Ulid, (usize, BTreeSet<TaskId>)>,
    /// 見終わった控えのファイル
    names: Vec<String>,
    /// 場面の残りの手と、場面で作った控え
    plan: VecDeque<Act>,
    marks: [Option<Ulid>; 2],
    /// 最後に戻す前の内容の控え
    previous: Option<Ulid>,
    revs: BTreeMap<(TaskId, u64), String>,
    versions: BTreeMap<(TaskId, u64), TaskDef>,
    /// 消した部分。文章のIDと、その中の印
    erased: BTreeSet<(String, String)>,
    /// 消す操作で、控えの中からも消した部分
    wiped: BTreeSet<String>,
    /// 最後に戻した控え
    last: Option<Ulid>,
    /// 前のDBの本体の写しと、その時からの `truth`、写した時刻
    old: Option<(Vec<u8>, Truth, u64)>,
    /// ほかの場所へ写した控え
    away: Vec<Backup>,
    /// 次の復旧まで、空ける時刻
    quiet: u64,
    /// 済んだ戻す操作と、その返事
    done: Vec<(Request, Ulid, Restored)>,
    /// 記録に書けていない分が、DBに残っているかもしれない
    unsaid: bool,
    /// 済んだ消去の、出るはずの変化
    expected: super::redact::Expected,
    counts: BTreeMap<&'static str, usize>,
}

impl Walk {
    fn new(seed: u64, lossy: bool) -> Self {
        let dir = TempDir::new("random");
        let root = made(&dir, "root");
        let store = patient(&root);
        let by = by_person(&store, NOON);
        Self {
            _dir: dir,
            root,
            store,
            by,
            seed,
            lossy,
            dice: Dice(seed * 7919 + 1),
            time: NOON,
            tasks: Vec::new(),
            truth: BTreeMap::new(),
            backups: BTreeMap::new(),
            inside: BTreeMap::new(),
            names: Vec::new(),
            plan: VecDeque::new(),
            marks: [None; 2],
            previous: None,
            revs: BTreeMap::new(),
            versions: BTreeMap::new(),
            erased: BTreeSet::new(),
            wiped: BTreeSet::new(),
            last: None,
            old: None,
            away: Vec::new(),
            quiet: 0,
            done: Vec::new(),
            unsaid: false,
            expected: super::redact::Expected::default(),
            counts: BTreeMap::new(),
        }
    }

    fn run(mut self) -> BTreeMap<&'static str, usize> {
        for step in 0..70 {
            // 数秒のことも、何日もたつこともある
            self.time += [5_000, 60_000, 3_600_000, 2 * DAY][self.dice.roll(4)];
            let before = self.truth.clone();
            let opened = self.opened();
            let users = self.tasks.iter().skip(ROOTS);
            let few = users.filter(|own| opened.contains(own)).count() < USERS;
            let quiet = self.plan.is_empty();
            match self.dice.roll(16) {
                _ if step < 3 => self.add(),
                own if !quiet && own < 13 => {
                    let act = self.plan.pop_front().unwrap();
                    self.act(act);
                }
                0..=9 if quiet => self.plan(),
                0..=8 if few && self.tasks.len() < TASKS => self.add(),
                0..=8 => self.edit_any(),
                9 => self.judge_any(),
                10 => {
                    if let Some(at) = self.pick(0..self.tasks.len()) {
                        self.erase(at, false);
                    }
                }
                11 => drop(self.back_up()),
                12 => self.snapshot(),
                13 => self.resend(),
                _ => self.restore(None, None),
            }
            self.learn(&before, &opened);
            self.check(step);
        }
        if !self.lossy {
            // 途中で止まった片付けは、次の変更が終わらせる。消したものは、読めずに移したDBのほかには、どの
            // ファイルにもない
            super::backup::change_at(&self.store, self.time);
            for path in super::redact::files_in(&folder(&self.root)) {
                let moved = path.components().any(|own| {
                    let own = own.as_os_str().to_string_lossy();
                    own.starts_with("broken-")
                });
                let bytes = fs::read(&path).unwrap();
                let mut all = bytes.utf8_chunks().filter(|_| !moved);
                let left = all.any(|own| self.wiped.iter().any(|part| own.valid().contains(part)));
                assert!(!left, "{} {path:?} {:?}", self.seed, self.counts);
            }
        }
        self.counts
    }

    /// 起きにくい組み合わせの、短い場面を始める。間に、無作為の手が入ることがある
    fn plan(&mut self) {
        let root = self.dice.roll(ROOTS);
        let harm = self.dice.roll(4);
        let scene = if self.lossy { 2 } else { self.dice.roll(4) };
        self.plan = match scene {
            // 元の関係のない控えへ戻した間に元を閉じ、関係のある控えへ戻す。元だけを緩めて、また戻す
            0 | 1 if self.tasks.len() < TASKS => {
                self.add();
                let user = self.tasks.len() - 1;
                let all = [
                    Act::Judge(root, false),
                    Act::Backup(0),
                    Act::Edit(user, Some(root)),
                    Act::Backup(1),
                    Act::Snapshot,
                    Act::Restore(0, 3),
                    Act::Judge(root, true),
                    Act::Restore(1, harm),
                    Act::Judge(root, false),
                    Act::Restore(1, 0),
                ];
                all.into()
            }
            // 記録が欠けたまま今のDBが古い写しに替わるか、上限を失った後に、また同じ控えから戻す
            2 if self.lossy && self.dice.roll(2) == 0 => {
                let task = self.dice.roll(self.tasks.len());
                let all = [
                    Act::Backup(0),
                    Act::Snapshot,
                    Act::Edit(task, None),
                    Act::Edit(task, None),
                    Act::Judge(root, true),
                    Act::Judge(root, false),
                    Act::Lose,
                    Act::Restore(0, 1),
                    Act::Edit(task, None),
                ];
                all.into()
            }
            2 if self.lossy => {
                let task = self.dice.roll(self.tasks.len());
                let all = [
                    Act::Backup(0),
                    Act::Restore(0, 0),
                    Act::Edit(task, None),
                    Act::Lose,
                    Act::Restore(0, 0),
                    Act::Edit(task, None),
                ];
                all.into()
            }
            // 今のDBが、閉じる前の古い写しに替わったまま戻し、その時の今の内容の控えへ、また戻す
            3 => {
                let all = [
                    Act::Judge(root, false),
                    Act::Backup(0),
                    Act::Snapshot,
                    Act::Judge(root, true),
                    Act::Restore(0, 1),
                    Act::Undo(0),
                ];
                all.into()
            }
            // 同じ文章を二度消し、その前と間の控えへ戻す
            _ => {
                let task = self.dice.roll(self.tasks.len());
                let all = [
                    Act::Edit(task, None),
                    Act::Backup(0),
                    Act::Erase(task),
                    Act::Backup(1),
                    Act::Erase(task),
                    Act::Restore(0, harm),
                    Act::Restore(1, 3),
                ];
                all.into()
            }
        };
        self.count("scene");
    }

    fn act(&mut self, act: Act) {
        let live = |at: usize| self.truth.contains_key(&self.tasks[at]);
        match act {
            Act::Judge(at, shut) if live(at) => self.judge(at, shut),
            Act::Edit(at, from) if live(at) && from.is_none_or(live) => self.edit(at, from),
            Act::Erase(at) if live(at) => self.erase(at, true),
            Act::Backup(slot) => {
                let own = self.back_up();
                self.marks[slot] = Some(own);
            }
            Act::Snapshot => self.snapshot(),
            Act::Lose => {
                let how = 1 + self.dice.roll(3);
                self.lose(how);
            }
            Act::Restore(slot, harm) => self.restore(self.marks[slot], Some(harm)),
            Act::Undo(harm) => self.restore(self.previous, Some(harm)),
            _ => {}
        }
    }

    fn back_up(&mut self) -> Ulid {
        let (truth, opened) = (self.truth.clone(), self.opened());
        let request = next(&self.by, self.time);
        let to = self.root.with_file_name("away");
        let to = (self.lossy && self.dice.roll(2) == 0).then(|| {
            fs::create_dir_all(&to).unwrap();
            to.to_str().unwrap().to_owned()
        });
        let backup = back_up(&self.store, &request, to.as_deref()).unwrap();
        self.unsaid = false;
        let id = backup.id;
        if to.is_some() {
            self.learn_one(id, &truth, &opened);
            self.away.push(backup);
        }
        id
    }

    /// 今のDBの本体を写しておく。記録に書けていない分があれば、写さない
    fn snapshot(&mut self) {
        if !self.unsaid {
            let bytes = fs::read(db(&self.root)).unwrap();
            self.old = Some((bytes, self.truth.clone(), self.time));
        }
    }

    /// 新しくできた控えの中身は、その時の `truth` と、閉じていない作業のもの
    fn learn(&mut self, truth: &Truth, opened: &BTreeSet<TaskId>) {
        let mut names = names(&backups(&self.root));
        names.retain(|own| own.ends_with(".sqlite3"));
        if self.names == names {
            return;
        }
        self.names = names;
        for (own, _) in items(&self.store) {
            self.learn_one(own.id, truth, opened);
        }
    }

    fn learn_one(&mut self, id: Ulid, truth: &Truth, opened: &BTreeSet<TaskId>) {
        self.backups.entry(id).or_insert_with(|| truth.clone());
        let order = self.inside.len();
        let own = self.inside.entry(id);
        own.or_insert_with(|| (order, opened.clone()));
    }

    /// 今のDBで閉じていない作業
    fn opened(&self) -> BTreeSet<TaskId> {
        view(&self.store, |view| {
            let live = self.truth.keys().copied();
            let open = live.filter(|own| match view.object((*own).into()).unwrap() {
                Some(Object::Task(own)) => codex(&own.now.held.audience),
                _ => false,
            });
            open.collect()
        })
    }

    fn count(&mut self, name: &'static str) {
        *self.counts.entry(name).or_default() += 1;
    }

    /// `from` のうち、今ある作業の、並びの番号。閉じていないものがあれば、多くは、そこから選ぶ
    fn pick(&mut self, from: std::ops::Range<usize>) -> Option<usize> {
        let opened = self.opened();
        let live = from.filter(|own| self.truth.contains_key(&self.tasks[*own]));
        let (open, shut): (Vec<usize>, Vec<usize>) =
            live.partition(|own| opened.contains(&self.tasks[*own]));
        let from = match shut.is_empty() || (!open.is_empty() && self.dice.roll(4) > 0) {
            true => open,
            false => shut,
        };
        (!from.is_empty()).then(|| from[self.dice.roll(from.len())])
    }

    /// 並びの番号の範囲。多くは、元の側か、元にした側の、`more` の方
    fn side(&mut self, more: bool) -> std::ops::Range<usize> {
        let roots = ROOTS.min(self.tasks.len());
        match more == (self.dice.roll(5) > 0) {
            true => 0..roots,
            false => roots..self.tasks.len(),
        }
    }

    fn add(&mut self) {
        let task = new_task(&self.store, self.time, &[]);
        self.tasks.push(task);
        self.truth.insert(task, false);
    }

    fn edit_any(&mut self) {
        let side = self.side(false);
        let Some(at) = self.pick(side) else { return };
        let side = self.side(true);
        let from = self.pick(side).filter(|from| at >= ROOTS && *from < at);
        self.edit(at, from);
    }

    /// 目的を変え、`from` があれば、内容の元に足す
    fn edit(&mut self, at: usize, from: Option<usize>) {
        let task = self.tasks[at];
        let from: Vec<Obj> = from.iter().map(|own| self.tasks[*own].into()).collect();
        let op = edit_task(task, &format!("甲{0}乙{0}", Fresh.next()), &from);
        applied(run(&self.store, &next(&self.by, self.time), &op));
        self.unsaid = false;
        if !open_task(&self.store, task) {
            self.truth.insert(task, true);
        }
    }

    fn judge_any(&mut self) {
        let side = self.side(true);
        let Some(at) = self.pick(side) else { return };
        let open = open_task(&self.store, self.tasks[at]);
        let shut = at >= ROOTS || open || self.dice.roll(4) == 0;
        self.judge(at, shut);
    }

    /// 公開範囲を変え、その時に実際に変わったものを、どの控えの `truth` にも重ねる。前から閉じていたものを、
    /// もう一度閉じても、記録には残らない（12章）。緩めるのは、元の側だけ。記録に書けないこともある
    fn judge(&mut self, at: usize, shut: bool) {
        let task = self.tasks[at];
        let own = if shut {
            Permission::Deny
        } else {
            Permission::Allow
        };
        let was = self.opened();
        let record = backups(&self.root).join("notes.jsonl");
        let mute = record.is_file() && self.dice.roll(5) == 0;
        if mute {
            super::backup::read_only(&record, true);
        }
        let done = run(&self.store, &next(&self.by, self.time), &turning(task, own));
        if mute {
            super::backup::read_only(&record, false);
        }
        self.unsaid = mute;
        self.learn(&self.truth.clone(), &was);
        // 上限を書けずに断ることもある
        if done.is_err() {
            assert!(mute, "{done:?}");
            return;
        }
        let opened = self.opened();
        for own in was.symmetric_difference(&opened) {
            let shut = !opened.contains(own);
            let old = self.old.iter_mut().map(|own| &mut own.1);
            for all in self
                .backups
                .values_mut()
                .chain(old)
                .chain([&mut self.truth])
            {
                all.entry(*own).and_modify(|own| *own = shut);
            }
        }
    }

    /// 目的の、まだ消していない部分を一つ消す。今の版か、どれかの版のもの
    fn erase(&mut self, at: usize, now: bool) {
        let all = view(&self.store, |view| definitions(view, self.tasks[at]));
        let which = if now {
            all.len() - 1
        } else {
            self.dice.roll(all.len())
        };
        let text = all[which].1.purpose.unwrap().0;
        let body = view(&self.store, |view| {
            view.text(TextId(text)).unwrap().unwrap().body
        });
        // 本文は「甲<番号>乙<番号>」
        let at = ["甲", "乙"].into_iter().find_map(|own| body.find(own));
        let Some(at) = at else { return };
        let part = body[at..at + "甲".len() + 26].to_owned();
        if self.dice.roll(3) == 0 {
            // 控えの片付けをしない。戻すときの当て直しだけに頼る
            let new = body.replace(&part, "［消去］");
            erase_text(&self.root, &text.to_string(), &new, self.time);
        } else {
            self.redact(&part);
            self.unsaid = false;
            self.wiped.insert(part.clone());
            self.count("wiped");
        }
        self.erased.insert((text.to_string(), part));
        self.count("erased");
    }

    /// 消す操作。途中で止まるか、控えの一つが使用中で、片付けが残ることがある。続きは、次の手の操作が行う
    fn redact(&mut self, part: &str) {
        let request = next(&self.by, self.time);
        let all = items(&self.store);
        match self.dice.roll(4) {
            0 => {
                // 控えごとの所には、直す控えがなければ着かない
                let points = ["redact:committed", "redact:packed", "redact:truncated"];
                let point = points[self.dice.roll(points.len())];
                super::redact::stop_redacting_words(&self.root, point, &request, part);
                self.count("left");
            }
            1 if !all.is_empty() => {
                let own = &all[self.dice.roll(all.len().min(4))].0;
                let done = if self.dice.roll(2) == 0 {
                    // 初めから使用中なら、何も変えずに断る。空いてから送り直す
                    let held = super::redact::lock(&self.root, own);
                    let refused = super::redact::redact_as(&self.store, &request, part, None);
                    let expected = ChangeError::BackupInUse(own.place.clone());
                    assert_eq!(refused, Err(expected), "{}", self.seed);
                    drop(held);
                    super::redact::redact_as(&self.store, &request, part, None).unwrap()
                } else {
                    super::redact::redact_held(&self.store, &self.root, own, &request, part).0
                };
                assert!(done.erased, "{}", self.seed);
                self.count("left");
            }
            _ => {
                let done = super::redact::redact_as(&self.store, &request, part, None).unwrap();
                assert!(done.erased && !done.pending, "{}", self.seed);
            }
        }
    }

    /// 済んだ戻す操作を送り直しても、返事が返るだけ
    fn resend(&mut self) {
        if self.done.is_empty() {
            return;
        }
        let at = self.dice.roll(self.done.len());
        let (request, id, mut reply) = self.done[at].clone();
        // 控えの場所で起きたことは、初めの呼び出しにだけ付く
        reply.troubles.clear();
        let before = view(&self.store, |view| view.position().unwrap());
        let again = restore_by(&self.store, &request, Source::Id(id), self.lossy);
        assert_eq!(again, Ok(Some(reply)), "{}", self.seed);
        let after = view(&self.store, |view| view.position().unwrap());
        assert_eq!(after, before, "{}", self.seed);
        self.count("resent");
    }

    /// 近ごろの控えか、前と同じ控えから戻す。その前に、今のDBが壊れるか、古い写しに替わることも、記録が欠ける
    /// ことも、途中で止まることもある
    fn restore(&mut self, wanted: Option<Ulid>, harm: Option<usize>) {
        if self.lossy {
            self.time = self.time.max(self.quiet);
            if wanted.is_none() && !self.away.is_empty() && self.dice.roll(3) == 0 {
                return self.restore_elsewhere();
            }
        }
        // 記録に書けない間に作った控えは、当て直せないと示され、戻すのに承知が要る
        let all = items(&self.store).into_iter();
        let all = all.filter(|own| self.lossy || own.1).map(|own| own.0);
        let mut all: Vec<Backup> = all.collect();
        match wanted {
            Some(id) => all.retain(|own| own.id == id),
            None => all.truncate(5),
        }
        let all: Vec<Ulid> = all.into_iter().map(|own| own.id).collect();
        if all.is_empty() {
            return;
        }
        let again = self
            .last
            .filter(|own| all.contains(own) && self.dice.roll(3) == 0);
        let id = again.unwrap_or_else(|| all[self.dice.roll(all.len())]);
        let lost = self.lossy && wanted.is_none() && self.dice.roll(2) == 0;
        if lost {
            let how = self.dice.roll(4);
            self.lose(how);
        }
        let request = next(&self.by, self.time);
        // 書けていない分は、DBが読めなくなると失われてよい。ここでは確かめない
        let harm = match self.unsaid {
            true => 3,
            // 記録が欠けても、今のDBが読めれば、番号は分かる
            false if lost && self.dice.roll(3) > 0 => 0,
            false => harm.unwrap_or_else(|| self.dice.roll(4)),
        };
        let mut before = self.truth.clone();
        let mut opened = self.opened();
        let mut aged = false;
        self.expected.learn(&self.store);
        match harm {
            0 => {
                self.expected.lose_db(&self.root);
                let _ = fs::remove_file(wal(&self.root));
                fs::write(db(&self.root), "壊れた").unwrap();
                self.done.clear();
                self.count("broken");
            }
            1 => {
                // 記録が進んでいなければ、古いことに気づけない（12章）
                let last = |bytes: &[u8]| {
                    let path = self.root.join("old.sqlite3");
                    fs::write(&path, bytes).unwrap();
                    let conn = Connection::open(&path).unwrap();
                    let sum = "SELECT sum FROM notes";
                    let sum: String = conn.query_row(sum, [], |row| row.get(0)).unwrap();
                    sum
                };
                let record = notes::read(&folder(&self.root)).unwrap_or_default();
                let old = self.old.as_ref().map_or(0, |own| own.2);
                let late = record.bodies().into_iter().any(|own| {
                    (own["kind"] == "limit" || own["kind"] == "shut")
                        && own["at"].as_u64().is_some_and(|own| own > old)
                });
                let grown = |bytes: &[u8]| {
                    let after = record.after(&last(bytes));
                    late || after.is_some_and(|own| !own.is_empty())
                };
                if let Some((bytes, truth, _)) = self.old.as_ref().filter(|own| grown(&own.0)) {
                    self.expected.lose_db(&self.root);
                    let _ = fs::remove_file(wal(&self.root));
                    fs::write(db(&self.root), bytes).unwrap();
                    before = truth.clone();
                    opened = before.keys().copied().collect();
                    opened.retain(|own| open_task(&self.store, *own));
                    aged = true;
                    self.done.clear();
                    self.count("aged");
                }
            }
            _ => {}
        }
        if self.dice.roll(3) < 1 + usize::from(aged) {
            let points: Vec<&str> = match harm {
                _ if aged => stop::RESTORE.to_vec(),
                0 => [&["restore:fixed", "restore:noted"], &stop::REBUILD[..]].concat(),
                _ => [&stop::BACKUP[..], &stop::RESTORE].concat(),
            };
            let point = points[self.dice.roll(points.len())];
            stop_restoring(&self.root, point, id, &request, self.lossy);
            if harm == 0 {
                assert!(init(&self.store, OTHER_GENERATION).is_err(), "{point}");
            } else if aged && self.dice.roll(2) == 0 {
                back_up(&self.store, &next(&self.by, self.time), None).unwrap();
            }
            self.count("stopped");
        }
        let done = restore_by(&self.store, &request, Source::Id(id), self.lossy);
        let done = done.unwrap_or_else(|own| panic!("{} {own:?}", self.seed));
        let done = done.unwrap_or_else(|| panic!("{} 控えがない", self.seed));
        assert!(self.lossy || done.complete);
        self.learn(&before, &opened);
        self.rest();
        self.truth = self.backups[&id].clone();
        if !self.lossy && !aged {
            self.follow(id, (harm > 0).then_some(&opened));
        }
        self.last = Some(id);
        let mut all = items(&self.store).into_iter();
        let previous = all.find(|own| Some(&own.0.place) == done.previous.as_ref());
        self.previous = previous.map(|own| own.0.id);
        self.unsaid = false;
        self.done.push((request, id, done));
        self.count("restored");
    }

    /// 控えの中でも、戻す前の今のDBでも閉じていなかったのに、戻すと閉じたもの。元にした記録か、前の記録の行から
    /// 閉じたので、その控えと、それより前の控えでは、人が緩めるまで、いつも閉じている
    fn follow(&mut self, id: Ulid, now: Option<&BTreeSet<TaskId>>) {
        let (order, inside) = self.inside[&id].clone();
        let opened = self.opened();
        for own in inside.difference(&opened) {
            let there = self.truth.contains_key(own);
            // 今のDBで閉じていたものは、記録に残っていないことがある
            if !there || now.is_some_and(|now| !now.contains(own)) {
                continue;
            }
            self.truth.insert(*own, true);
            for (id, truth) in &mut self.backups {
                if self.inside[id].0 <= order {
                    truth.entry(*own).and_modify(|own| *own = true);
                }
            }
        }
    }

    /// PCごと失い、写しのどれか一つだけから戻す
    fn restore_elsewhere(&mut self) {
        let copy = self.away[self.dice.roll(self.away.len())].clone();
        fs::remove_dir_all(folder(&self.root)).unwrap();
        let request = next(&self.by, self.time);
        let done = restore_by(&self.store, &request, Source::Place(&copy.place), true);
        assert!(done.unwrap().unwrap().skipped, "{}", self.seed);
        self.truth = self.backups[&copy.id].clone();
        self.last = None;
        self.unsaid = false;
        self.done.clear();
        self.rest();
        self.count("elsewhere");
    }

    /// 手元で上限まで飛ぶ分も、平均で1秒に10より多く進まないよう、間を空ける。1回で1000まで飛び、止まって
    /// やり直すと、もう一度飛ぶ
    fn rest(&mut self) {
        self.quiet = self.time + 300_000;
    }

    /// 記録の全体か、最後の上限の行か、どれかの行を失う
    fn lose(&mut self, how: usize) {
        let record = backups(&self.root).join("notes.jsonl");
        let text = fs::read_to_string(&record).unwrap_or_default();
        let limits = text.lines().rev().filter(|own| own.contains("\"limit\""));
        let last = limits.clone().next().unwrap_or_default().to_owned();
        let any = self.dice.roll(text.lines().count().max(1));
        let any = text.lines().nth(any).unwrap_or_default().to_owned();
        let gone = match how {
            0 => return drop(fs::remove_file(record)),
            1 | 2 => last,
            _ => any,
        };
        let kept = text.lines().filter(|own| *own != gone);
        let kept: String = kept.map(|own| format!("{own}\n")).collect();
        fs::write(&record, kept).unwrap();
        self.count("lost");
    }

    fn check(&mut self, step: u64) {
        let at = format!("{} {step} {:?}", self.seed, self.counts);
        if !self.lossy {
            // 戻した後の変化を最後まで読めば、消した版のすべてを知れる
            self.expected.learn(&self.store);
            let own = self.expected.check(&self.store);
            assert_eq!(own, Ok(()), "{at}");
            if self.expected.len() > 0 && self.last.is_some() {
                self.count("told");
            }
        }
        let opened = self.opened();
        let found = view(&self.store, |view| {
            let read = |task: &TaskId| {
                let object = view.object((*task).into()).unwrap();
                let users = view.derived((*task).into()).unwrap();
                (*task, object, definitions(view, *task), users)
            };
            self.tasks.iter().map(read).collect::<Vec<_>>()
        });
        for (task, found, definitions, users) in found {
            assert_eq!(found.is_some(), self.truth.contains_key(&task), "{at}");
            let Some(Object::Task(own)) = found else {
                continue;
            };
            let now = &own.now;
            let rev = now.held.rev.0;
            let content = (now.title, now.version.now, now.state, &now.held.audience);
            let content = format!("{content:?}");
            let known = self.revs.entry((task, rev)).or_insert(content.clone());
            assert_eq!(*known, content, "{at}");
            for (number, def) in definitions {
                let known = self.versions.entry((task, number)).or_insert(def.clone());
                assert_eq!(*known, def, "{at}");
            }
            let mut most = self.versions.range((task, 0)..=(task, u64::MAX));
            let most = most.next_back().unwrap().0.1;
            assert!(most <= now.version.used, "{at}");
            if self.lossy {
                continue;
            }
            let shut = !codex(&now.held.audience);
            assert!(!self.truth[&task] || shut, "{at}");
            // 元にした側は、人が緩めることがないので、元が閉じていれば、いつも閉じている
            let open = users.iter().any(|own| opened.contains(&TaskId(own.id)));
            assert!(!shut || !open, "{at}");
        }
        if self.lossy {
            return;
        }
        let top = limits(&self.root).into_iter().max().unwrap();
        let most = self.revs.keys().map(|own| own.1).max().unwrap_or(0);
        assert!(most <= top, "{at}");
        for (text, part) in &self.erased {
            let body = view(&self.store, |view| {
                let id = TextId(Ulid::parse(text).unwrap());
                view.text(id).unwrap().map(|own| own.body)
            });
            assert!(!body.is_some_and(|own| own.contains(part)), "{at}");
        }
    }
}
