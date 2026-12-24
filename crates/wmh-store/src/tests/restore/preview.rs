//! 戻す操作を試す（`--dry-run`）。12章「控えから戻す」の終わり。

use super::*;
use crate::lock::Lock;
use crate::{Database, Preview};

type Tried = Result<Option<Preview>, ChangeError>;

pub fn try_by(store: &Store, request: &Request, from: Source, accept: bool) -> Tried {
    let input = Input::new("backup restore", &json!(format!("{from:?} {accept}")));
    store.preview_restore(request, &input, from, accept)
}

/// 領域のフォルダの、ファイルとフォルダの名前と中身。共有メモリのファイルと、空のWALは、読むだけでもできる
fn files(store: &Store) -> BTreeMap<PathBuf, Option<Vec<u8>>> {
    let mut all = BTreeMap::new();
    let mut todo = vec![store.folder.clone()];
    while let Some(folder) = todo.pop() {
        let Ok(inside) = fs::read_dir(&folder) else {
            continue;
        };
        all.insert(folder, None);
        for own in inside {
            let path = own.unwrap().path();
            if path.is_dir() {
                todo.push(path);
                continue;
            }
            let name = path.to_str().unwrap().to_owned();
            if name.ends_with("-shm") {
                continue;
            }
            let bytes = fs::read(&path).unwrap();
            if !(name.ends_with("-wal") && bytes.is_empty()) {
                all.insert(path, Some(bytes));
            }
        }
    }
    all
}

/// `run` が、領域のファイルを何も変えないことを確かめる
pub fn unchanged<T>(store: &Store, run: impl FnOnce() -> T) -> T {
    let before = files(store);
    let done = run();
    assert!(before == files(store), "試すだけで、ファイルが変わった");
    done
}

/// 試した答えが、戻したときと同じか。戻すまで決まらないのは、位置、戻す前の内容の場所、起きたこと
pub fn same(tried: &Tried, done: &Done) {
    let (tried, done) = match (tried, done) {
        (Ok(Some(Preview::Tried(tried, _))), Ok(Some(done))) => (tried, done),
        (Ok(Some(Preview::Done(tried))), Ok(Some(done))) => {
            assert_eq!(tried, done);
            return;
        }
        (Ok(None), Ok(None)) => return,
        (Err(tried), Err(done)) => {
            assert_eq!(tried, done);
            return;
        }
        other => panic!("{other:?}"),
    };
    assert_eq!((&tried.previous, &tried.troubles[..]), (&None, &[][..]));
    assert_eq!(tried.position.seq, done.position.seq);
    let even = |own: &Restored| Restored {
        position: done.position,
        previous: None,
        troubles: Vec::new(),
        ..own.clone()
    };
    assert_eq!(even(tried), even(done));
}

fn tried(own: Tried) -> (Restored, Database) {
    match own {
        Ok(Some(Preview::Tried(own, now))) => (own, now),
        other => panic!("{other:?}"),
    }
}

/// 鍵を持っているほかの操作があっても、待たずに答える。鍵を取らないので、相手も待たせない
#[test]
fn trying_neither_waits_nor_makes_others_wait() {
    let dir = TempDir::new("try-lock");
    let root = made(&dir, "root");
    let store = patient(&root);
    let backup = now(&store, NOON);
    let request = by_person(&store, NOON);
    let from = Source::Id(backup.id);
    let _lock = Lock::acquire(&folder(&root).join("lock"), Instant::now()).unwrap();
    let begun = Instant::now();
    let (own, now) = tried(try_by(&store, &request, from, false));
    assert!(begun.elapsed() < Duration::from_secs(30));
    assert_eq!((own.backup, now), (backup, Database::Readable));
    // 戻すときは、待つ
    let hasty = super::super::store(&root, Duration::ZERO);
    let refused = restore_only(&hasty, &request, from, false);
    assert_eq!(refused, Err(ChangeError::Store(StoreError::Busy)));
}

/// 何度試しても、操作IDは使われない。戻した後は、試しても最初の返事になる
#[test]
fn trying_uses_no_operation_id() {
    let dir = TempDir::new("try-id");
    let root = made(&dir, "root");
    let store = patient(&root);
    let project = new_project(&store, NOON);
    let backup = now(&store, NOON);
    turn(&store, project, Permission::Deny, NOON);
    let (request, from) = (by_person(&store, NOON), Source::Id(backup.id));
    for _ in 0..2 {
        let (own, _) = tried(try_by(&store, &request, from, false));
        assert_eq!(
            (own.visibility, own.skipped, own.complete),
            (1, false, true)
        );
    }
    let done = restore_only(&store, &request, from, false);
    let again = unchanged(&store, || try_by(&store, &request, from, false));
    assert_eq!(again, Ok(Some(Preview::Done(done.unwrap().unwrap()))));
}

/// 今のDBが読めないことと、ないことを分けて示す。ないフォルダも作らない
#[test]
fn the_state_of_the_database_is_told() {
    let dir = TempDir::new("try-broken");
    let root = made(&dir, "root");
    let store = patient(&root);
    let project = new_project(&store, NOON);
    let shelf = dir.join("外");
    fs::create_dir(&shelf).unwrap();
    let to = shelf.to_str().unwrap().to_owned();
    let copy = back_up(&store, &at(&store, NOON), Some(&to)).unwrap();
    let backup = now(&store, NOON);
    let request = by_person(&store, NOON);
    let from = Source::Id(backup.id);
    fs::write(db(&root), "壊れた").unwrap();
    let own = unchanged(&store, || try_by(&store, &request, from, false));
    let (own, state) = tried(own);
    assert_eq!(
        (state, own.may_miss, own.skipped),
        (Database::Broken, true, true)
    );
    for end in ["", "-wal", "-shm"] {
        let _ = fs::remove_file(folder(&root).join(format!("wmh.sqlite3{end}")));
    }
    let (_, state) = tried(try_by(&store, &request, from, false));
    assert_eq!(state, Database::Missing);

    // 何もない場所で、写した控えから試す
    let empty = dir.join("empty");
    let other = patient(&empty);
    let from = Source::Place(&copy.place);
    let refused = try_by(&other, &request, from, false);
    assert_eq!(refused, Err(ChangeError::Store(StoreError::CannotReapply)));
    let (own, state) = tried(try_by(&other, &request, from, true));
    assert_eq!((state, own.complete), (Database::Missing, false));
    assert!(!empty.exists());
    let done = restore_only(&other, &request, from, true);
    same(&Ok(Some(Preview::Tried(own, state))), &done);
    assert!(object(&other, project).is_some());
}

/// ほかの変更が、記録を書いてから確定するまでの間に試しても、記録が先に進んだDBとは取り違えない
#[test]
fn a_change_midway_is_not_taken_for_a_stale_database() {
    let dir = TempDir::new("try-midway");
    let root = made(&dir, "root");
    let store = patient(&root);
    let project = new_project(&store, NOON);
    let backup = now(&store, NOON);
    let (request, from) = (by_person(&store, NOON), Source::Id(backup.id));
    let mut conn = raw(&root);
    let tx = conn.transaction().unwrap();
    let line = json!({"kind": "shut", "obj": Obj::from(project).to_string()}).to_string();
    assert!(notes::write(&tx, &folder(&root), Time(NOON), 0, &[line], &Met::default()).unwrap());
    std::thread::scope(|scope| {
        let own = scope.spawn(|| try_by(&store, &request, from, false));
        std::thread::sleep(Duration::from_millis(250));
        tx.commit().unwrap();
        let (own, _) = tried(own.join().unwrap());
        assert_eq!((own.skipped, own.visibility), (false, 0));
    });
}
