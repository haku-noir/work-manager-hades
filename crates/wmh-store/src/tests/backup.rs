//! 控えの試験（12章「控え」。WMH-31、36、37、41、42）。

use std::collections::BTreeSet;

use rusqlite::backup::Backup as Copy;
use serde_json::{Value, json};
use wmh_rules::ids::{ActorId, OpId, ProjectId, Time, Ulid};
use wmh_rules::refs::Kind;
use wmh_rules::reject::Reason;
use wmh_rules::{Ai, Op, Permission, Provider, Reader, Request, Visibility};

use super::change::{
    add_agent, add_project, admin, applied, dump, edit_title, input, project_of, request, resend,
    run, view,
};
use super::*;
use crate::backup::{Kept, Local, expired};
use crate::notes::lines;
use crate::{Backup, Done, Input, Source, Trouble};

pub const DAY: u64 = 86_400_000;
/// 2030-04-15 12:00（UTC）。どの地域の時刻でも、同じ月になる
pub const NOON: u64 = 1_902_484_800_000;

pub fn backups(root: &Path) -> PathBuf {
    folder(root).join("backups")
}

/// 控えの場所にあるファイル
pub fn names(folder: &Path) -> Vec<String> {
    let all = fs::read_dir(folder).unwrap();
    let all = all.map(|own| own.unwrap().file_name().into_string().unwrap());
    let mut all: Vec<_> = all.filter(|own| own != "notes.jsonl").collect();
    all.sort();
    all
}

pub fn at(store: &Store, time: u64) -> Request {
    Request {
        at: Time(time),
        ..request(admin(store))
    }
}

/// 作り手を1人足す変更
pub fn change_at(store: &Store, time: u64) {
    applied(run(store, &at(store, time), &add_agent()));
}

pub fn items(store: &Store) -> Vec<(Backup, bool)> {
    store.backups().unwrap().items
}

fn troubles(store: &Store) -> Vec<Trouble> {
    let all = store.backups().unwrap().troubles;
    all.into_iter().map(|own| own.0).collect()
}

pub fn back_up(store: &Store, request: &Request, to: Option<&str>) -> Result<Backup, ChangeError> {
    let input = Input::new("backup create", &json!({"to": to}));
    Ok(store.back_up(request, &input, to)?.0)
}

/// どの控えも、壊れておらず、一つのファイルだけで読める
fn assert_sound(store: &Store, root: &Path) {
    for (own, _) in items(store) {
        let (again, problems) = store.verify(own.id).unwrap().unwrap();
        assert_eq!((&again, &problems), (&own, &vec![]));
    }
    let known: BTreeSet<_> = items(store).into_iter().map(|own| own.0.place).collect();
    let all = names(&backups(root)).into_iter();
    let all: BTreeSet<_> = all.map(|own| format!("backups/{own}")).collect();
    assert_eq!(all, known);
}

fn notes(path: &Path) -> Vec<Value> {
    let bytes = fs::read(path).unwrap();
    let all = lines(&bytes, 0).into_iter();
    all.map(|own| serde_json::from_str(own.body).unwrap())
        .collect()
}

fn actors(path: &Path) -> i64 {
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    let sql = "SELECT count(*) FROM actors";
    conn.query_row(sql, [], |row| row.get(0)).unwrap()
}

/// 子のプロセスで、控えを作る。`to` が空なら、変更の前の自動の控え
pub fn child(store: &Store, to: &str) {
    match to {
        "" => change_at(store, NOON),
        to => drop(back_up(store, &at(store, NOON), Some(to)).unwrap()),
    }
    println!("result=done");
}

/// 変更の前に、その日の控えがなければ作る。中身は、変更の前のもの。断られた操作、送り直し、何も変えない
/// 操作では作らない
#[test]
fn the_first_change_of_a_day_is_backed_up() {
    let dir = TempDir::new("daily");
    let root = made(&dir, "root");
    let store = patient(&root);
    let by = admin(&store);
    assert_eq!(items(&store), []);
    let mut refused = edit_title(ProjectId(by.0), "題");
    refused.expect = None;
    let refused = run(&store, &at(&store, NOON), &Op::ProjectEdit(refused));
    assert!(matches!(refused, Err(ChangeError::Refused(_))));
    assert_eq!(items(&store), []);

    let first = at(&store, NOON);
    let reply = applied(run(&store, &first, &add_agent()));
    let all = items(&store);
    let [(own, true)] = &all[..] else {
        panic!("{all:?}")
    };
    assert_eq!((own.by, own.at, own.objects), (None, Time(NOON), 1));
    assert_eq!(own.position.seq, 1);
    let path = folder(&root).join(&own.place);
    assert_eq!(actors(&path), 1);
    let stamp = view(&store, |view| Local::of(view.0, Time(NOON)).unwrap().stamp);
    assert_eq!(own.place, format!("backups/wmh-{stamp}.sqlite3"));

    change_at(&store, NOON + 60_000);
    let again = resend(&store, &first, &input(&add_agent()));
    assert_eq!(again, Ok(Done::Replayed(reply)));
    assert_eq!(items(&store), all);
    // 次の日に、何も変えない操作をしても作らない
    let add = Op::ProjectAdd(add_project("題"));
    let project = project_of(&applied(run(&store, &at(&store, NOON), &add)));
    let same = Op::ProjectEdit(edit_title(project, "題"));
    applied(run(&store, &at(&store, NOON + DAY), &same));
    assert_eq!(items(&store), all);
    change_at(&store, NOON + DAY);
    assert_eq!(items(&store).len(), 2);
    assert_sound(&store, &root);
    assert_eq!(troubles(&store), []);
}

fn kept(by: Option<ActorId>, day: i64, month: i64, at: u64) -> Kept {
    let at = Time(at);
    Kept { by, at, day, month }
}

/// WMH-42。30日の間のものと、作り手ごとの、各月の最初の1個を、今の月を含めて12か月分残す
#[test]
fn wmh_42_recent_and_first_backups_are_kept() {
    let ids = [
        None,
        Some(ActorId(Ulid::from_bits(1))),
        Some(ActorId(Ulid::from_bits(2))),
    ];
    // 1か月を30日とした、800日の間、毎日作る。作り手ごとに、月の初めの日を変える
    let mut all = Vec::new();
    for day in 0..800 {
        for (shift, by) in ids.into_iter().enumerate() {
            if day % 30 >= 7 * shift as i64 {
                all.push(kept(by, day, day / 30, day as u64 * 10 + shift as u64));
            }
        }
    }
    for today in [0, 29, 30, 31, 359, 360, 799] {
        let now = Local {
            day: today,
            month: today / 30,
            stamp: String::new(),
        };
        let have = all.iter().filter(|own| own.day <= today);
        let have: Vec<Kept> = have
            .map(|own| kept(own.by, own.day, own.month, own.at.0))
            .collect();
        let gone: BTreeSet<_> = expired(&have, &now, |_| true).into_iter().collect();
        for (no, own) in have.iter().enumerate() {
            let shift = ids.iter().position(|by| *by == own.by).unwrap() as i64;
            let first = own.day % 30 == 7 * shift && now.month - own.month <= 11;
            let recent = today - own.day <= 30;
            assert_eq!(
                gone.contains(&no),
                !(first || recent),
                "{today} {}",
                own.day
            );
        }
    }
}

/// WMH-42。同じ時刻に並んだものは、どれも残す。検査に通らないものは、最初の1個に数えず、消しもしない。
/// 時計が戻っても、先の日付のものを消さない。検査は、消すものがある月だけで行う
#[test]
fn wmh_42_what_cannot_be_decided_is_kept() {
    let now = Local {
        day: 100,
        month: 5,
        stamp: String::new(),
    };
    let all = [
        kept(None, 1, 0, 10),
        kept(None, 1, 0, 10),
        kept(None, 2, 0, 20),
        kept(None, 3, 0, 30),
        kept(None, 200, 9, 900),
        // 1個だけの月と、30日の間の1個がある月
        kept(None, 40, 1, 400),
        kept(None, 69, 2, 690),
        kept(None, 70, 2, 700),
    ];
    let mut checked = BTreeSet::new();
    let gone = expired(&all, &now, |no| checked.insert(no) || true);
    assert_eq!(gone, [2, 3]);
    assert_eq!(checked, [0].into());
    // 初めの三つが壊れていれば、四つ目が最初の1個になる
    assert_eq!(expired(&all, &now, |no| no > 0), [2, 3]);
    assert_eq!(expired(&all, &now, |no| no > 1), [3]);
    assert_eq!(expired(&all, &now, |no| no > 2), [0; 0]);
    assert_eq!(expired(&all, &now, |_| false), [0; 0]);
    let later = Local { month: 12, ..now };
    let gone = expired(&all, &later, |_| panic!("検査は要らない"));
    assert_eq!(gone, [0, 1, 2, 3]);
}

/// 日と月は、PCの時刻の暦で数える
#[test]
fn days_and_months_follow_the_local_calendar() {
    let conn = Connection::open_in_memory().unwrap();
    let local = |time: u64| Local::of(&conn, Time(time)).unwrap();
    let [one, two, later] = [NOON, NOON + DAY, NOON + 30 * DAY].map(local);
    assert_eq!((two.day - one.day, later.month - one.month), (1, 1));
    // 地域の時刻の0時に、日付が変わる
    let mut before = one.day;
    let mut turns = Vec::new();
    for hour in 1..=48 {
        let own = local(NOON + hour * 3_600_000);
        if own.day != before {
            turns.push(own.stamp[9..11].to_owned());
        }
        before = own.day;
    }
    assert_eq!(turns, ["00", "00"]);
}

/// 新しい控えを確かめた後にだけ、古いものを消す。作れなければ、変更は通し、起きたことを残して、次の変更で
/// また試す
#[test]
fn old_backups_go_only_after_a_new_one_is_checked() {
    let dir = TempDir::new("prune");
    let root = made(&dir, "root");
    let store = patient(&root);
    for day in [0, 1, 2] {
        change_at(&store, NOON + day * DAY);
    }
    let before = names(&backups(&root));
    assert_eq!(before.len(), 3);
    for (point, from) in [("backup:created", 0), ("backup:copied", 5000)] {
        let folder = backups(&root);
        interrupt(point, move || {
            let part = names(&folder)
                .into_iter()
                .find(|own| own.starts_with("making-"));
            let part = folder.join(part.unwrap());
            let mut bytes = fs::read(&part).unwrap();
            bytes.resize(bytes.len().max(from + 9000), 0);
            bytes[from..from + 9000].fill(7);
            fs::write(part, bytes).unwrap();
        });
        let count = view(&store, |view| view.overview(Kind::Actor).unwrap().len());
        change_at(&store, NOON + 40 * DAY);
        assert_eq!(
            view(&store, |view| view.overview(Kind::Actor).unwrap().len()),
            count + 1
        );
        assert_eq!(names(&backups(&root)), before, "{point}");
        assert_eq!(troubles(&store), [Trouble::BackupFailed], "{point}");
    }
    // 開けて印も読めるが、指す先のない行がある
    let folder = backups(&root);
    interrupt("backup:copied", move || {
        let part = names(&folder)
            .into_iter()
            .find(|own| own.starts_with("making-"));
        let conn = Connection::open(folder.join(part.unwrap())).unwrap();
        conn.pragma_update(None, "foreign_keys", 0).unwrap();
        let sql = "INSERT INTO task_goals(task, goal, op_id) VALUES ('x', 'x', 'x')";
        conn.execute(sql, []).unwrap();
    });
    change_at(&store, NOON + 40 * DAY);
    assert_eq!(names(&backups(&root)), before);
    assert_eq!(troubles(&store), [Trouble::BackupFailed]);

    change_at(&store, NOON + 40 * DAY);
    let left = names(&backups(&root));
    assert_eq!((left.len(), &left[0]), (2, &before[0]));
    assert_eq!(troubles(&store), []);
    assert_sound(&store, &root);
}

/// 控えの場所で起きたことは、起きた操作の結果にだけ付く。時刻が同じほかの操作にも、再送にも付かない
#[test]
fn trouble_is_returned_by_the_operation_it_happened_in() {
    let dir = TempDir::new("met");
    let root = made(&dir, "root");
    let store = patient(&root);
    let stuck = backups(&root).join(format!("making-{}.sqlite3", Ulid::from_bits(1)));
    let lose = || fs::remove_file(backups(&root).join("notes.jsonl")).unwrap();
    let add = |request: &Request| applied(run(&store, request, &add_agent())).troubles;

    fs::create_dir(&stuck).unwrap();
    let first = at(&store, NOON);
    assert_eq!(add(&first), [Trouble::BackupFailed]);
    lose();
    let both = [Trouble::BackupFailed, Trouble::NotesRestarted];
    assert_eq!(add(&at(&store, NOON)), both);
    fs::remove_dir(&stuck).unwrap();
    assert_eq!(add(&at(&store, NOON)), []);
    assert_eq!(troubles(&store), [Trouble::NotesRestarted]);
    let Ok(Done::Replayed(again)) = resend(&store, &first, &input(&add_agent())) else {
        panic!()
    };
    assert_eq!(again.troubles, []);

    // 頼んだ控えと、戻したとき
    lose();
    let create = at(&store, NOON);
    let asked = Input::new("backup create", &json!(null));
    let (own, met) = store.back_up(&create, &asked, None).unwrap();
    assert_eq!(met, [Trouble::NotesRestarted]);
    let again = store.back_up(&create, &asked, None).unwrap();
    assert_eq!(again, (own.clone(), vec![]));
    lose();
    let mut request = at(&store, NOON);
    request.given.reader_arg = Some(Reader::Human);
    let asked = Input::new("backup restore", &json!(null));
    let restore = || {
        store
            .restore(&request, &asked, Source::Id(own.id), true)
            .unwrap()
            .unwrap()
    };
    assert_eq!(restore().troubles, [Trouble::NotesRestarted]);
    assert_eq!(restore().troubles, []);
}

/// 12章「途中の停止」。どこで止まっても、DBは変わらず、決まった名前の控えはどれも壊れていない。次に
/// 作るときに、作りかけを片付ける
#[test]
fn a_backup_stopped_midway_can_be_made_again() {
    std::thread::scope(|scope| {
        for point in stop::BACKUP {
            scope.spawn(move || {
                let dir = TempDir::new("backup-stop");
                let root = made(&dir, "root");
                let store = patient(&root);
                let before = dump(&store);
                let mut child = Process::start(&root, Some(point), "back ");
                child.wait_for(REACHED);
                child.kill();

                assert!(dump(&store) == before, "{point}");
                let made = point == "backup:placed";
                let all = items(&store);
                assert_eq!(all.len(), usize::from(made), "{point}");
                assert!(all.iter().all(|own| own.1), "{point}");
                change_at(&store, NOON);
                assert_eq!(items(&store).len(), 1, "{point}");
                // 今日の分があれば、片付けるのは、次に作るとき
                change_at(&store, NOON + DAY);
                assert_sound(&store, &root);
                assert_eq!(items(&store).len(), 2, "{point}");
                assert_eq!(troubles(&store), [], "{point}");
            });
        }
    });
}

fn reason(done: Result<Backup, ChangeError>) -> Reason {
    match done {
        Err(ChangeError::Refused(reject)) => reject.reason,
        other => panic!("{other:?}"),
    }
}

/// WMH-10、41。登録済みなら誰でも作れる。作り手を残し、送り直しには最初の返事を返す。人のほかは、
/// ほかの場所に書けない
#[test]
fn wmh_10_41_backups_name_their_maker() {
    let dir = TempDir::new("maker");
    let root = made(&dir, "root");
    let store = patient(&root);
    let agent = applied(run(&store, &at(&store, NOON), &add_agent()));
    let agent = ActorId(agent.items[0].obj.id);
    let by_agent = Request {
        at: Time(NOON + 1),
        ..request(agent)
    };
    let own = back_up(&store, &by_agent, None).unwrap();
    assert_eq!((own.by, own.objects), (Some(agent), 2));
    // 同じ分に作った、自動の控えと分ける
    assert!(own.place.ends_with("-2.sqlite3"), "{}", own.place);
    let before = (dump(&store), names(&backups(&root)));
    assert_eq!(back_up(&store, &by_agent, None).as_ref(), Ok(&own));
    let to = dir.join("elsewhere");
    fs::create_dir(&to).unwrap();
    let to = to.to_str();
    assert_eq!(back_up(&store, &by_agent, to), Err(ChangeError::OpMismatch));
    let change = resend(&store, &by_agent, &input(&add_agent()));
    assert_eq!(change, Err(ChangeError::OpMismatch));
    let next = Request {
        op: OpId(Fresh.next()),
        ..by_agent.clone()
    };
    assert_eq!(
        reason(back_up(&store, &next, to)),
        Reason::NeedsPersonToCopy
    );
    let proxy = Request {
        decided_by: Some(admin(&store)),
        ..next
    };
    assert_eq!(
        reason(back_up(&store, &proxy, None)),
        Reason::ProxyNotAllowed
    );
    assert_eq!((dump(&store), names(&backups(&root))), before);
    assert_eq!(names(&dir.join("elsewhere")), Vec::<String>::new());
    // 作ってあれば、その日の自動の控えは作らない
    change_at(&store, NOON + 60_000);
    assert_eq!(items(&store).len(), 2);
    let wanted = [Some(agent), None];
    assert_eq!(
        items(&store).iter().map(|own| own.0.by).collect::<Vec<_>>(),
        wanted
    );
}

/// WMH-37、41。ほかの場所には、控えの後の記録と組にして書く。写したものだと分かり、今あるファイルには
/// 触れない
#[test]
fn wmh_37_a_copy_elsewhere_carries_the_record() {
    let dir = TempDir::new("elsewhere");
    let root = made(&dir, "root");
    let store = patient(&root);
    let to = dir.join("外付け");
    fs::create_dir(&to).unwrap();
    let asked = to.to_str().unwrap();
    let stamp = view(&store, |view| Local::of(view.0, Time(NOON)).unwrap().stamp);
    let taken = to.join(format!("wmh-{stamp}.notes.jsonl"));
    fs::write(&taken, "人のファイル").unwrap();

    let first = at(&store, NOON);
    let own = back_up(&store, &first, Some(asked)).unwrap();
    let name = format!("wmh-{stamp}-{}", own.id);
    assert_eq!(own.place, format!("{asked}/{name}.sqlite3"));
    assert_eq!(fs::read_to_string(&taken).unwrap(), "人のファイル");
    let expected = [
        format!("{name}.notes.jsonl"),
        format!("{name}.sqlite3"),
        format!("wmh-{stamp}.notes.jsonl"),
    ];
    assert_eq!(names(&to), expected);
    assert_eq!(back_up(&store, &first, Some(asked)), Ok(own.clone()));
    assert_eq!(items(&store), []);

    // 控えが覚えている行は、一緒に写した記録にある。最後に、写したことを示す行がある
    let record = to.join(&expected[0]);
    let bytes = fs::read(&record).unwrap();
    let all = lines(&bytes, 0);
    let conn = Connection::open(to.join(&expected[1])).unwrap();
    let sql = "SELECT sum FROM notes";
    let seen: String = conn.query_row(sql, [], |row| row.get(0)).unwrap();
    assert!(all.iter().any(|own| own.sum == seen));
    assert_eq!(notes(&record).last().unwrap()["kind"], "carried");
    let here = notes(&backups(&root).join("notes.jsonl"));
    let told: Vec<_> = here
        .iter()
        .map(|own| own["kind"].as_str().unwrap())
        .collect();
    assert_eq!(told, ["limit", "copy", "copied"]);
    assert_eq!(
        Path::new(here[1]["place"].as_str().unwrap()),
        to.join(&expected[1])
    );

    // 書けない場所
    let next = |time| at(&store, time);
    let before = names(&to);
    let unusable = |done| matches!(done, Err(ChangeError::Store(StoreError::Unavailable(_))));
    for wrong in [
        dir.join("ない場所"),
        taken.clone(),
        folder(&root),
        backups(&root),
    ] {
        let done = back_up(&store, &next(NOON), wrong.to_str());
        assert!(unusable(done), "{wrong:?}");
    }
    // 場所を記録できなければ、書き始めない
    let record = backups(&root).join("notes.jsonl");
    fs::rename(&record, dir.join("kept")).unwrap();
    fs::create_dir(&record).unwrap();
    interrupt("copy:created", || panic!("記録する前に作った"));
    assert!(unusable(back_up(&store, &next(NOON), Some(asked))));
    assert_eq!(names(&to), before);
}

/// 記録が失われたことに、ほかの場所へ書くときに初めて気づいても、写しの後をたどれる
#[test]
fn wmh_37_a_copy_remembers_the_new_record() {
    let dir = TempDir::new("elsewhere-lost");
    let root = made(&dir, "root");
    let store = patient(&root);
    fs::remove_file(backups(&root).join("notes.jsonl")).unwrap();
    let to = dir.join("to");
    fs::create_dir(&to).unwrap();
    back_up(&store, &at(&store, NOON), to.to_str()).unwrap();
    let [record, whole] = &names(&to)[..] else {
        panic!()
    };
    let conn = Connection::open(to.join(whole)).unwrap();
    let sql = "SELECT sum FROM notes";
    let seen: String = conn.query_row(sql, [], |row| row.get(0)).unwrap();
    let bytes = fs::read(to.join(record)).unwrap();
    assert!(lines(&bytes, 0).iter().any(|own| own.sum == seen));
}

/// ほかの場所に書く途中で止まったら、書きかけを次に片付ける。人のファイルと、そろった組には触れない
#[test]
fn a_copy_stopped_midway_is_cleaned_up_by_name() {
    std::thread::scope(|scope| {
        for point in stop::COPY {
            scope.spawn(move || {
                let dir = TempDir::new("copy-stop");
                let root = made(&dir, "root");
                let store = patient(&root);
                let to = dir.join("to");
                fs::create_dir(&to).unwrap();
                fs::write(to.join("wmh-memo.sqlite3.part"), "人のファイル").unwrap();
                let before = dump(&store);
                let task = format!("back {}", to.to_str().unwrap());
                let mut child = Process::start(&root, Some(point), &task);
                child.wait_for(REACHED);
                child.kill();
                assert!(dump(&store) == before, "{point}");
                let left = names(&to);

                let own = back_up(&store, &at(&store, NOON), None).unwrap();
                assert_eq!(own.by, Some(admin(&store)));
                let mut all = names(&to);
                all.retain(|own| own != "wmh-memo.sqlite3.part");
                let done = point == "copy:placed";
                assert_eq!(all.len(), if done { 2 } else { 0 }, "{point} {all:?}");
                if done {
                    assert_eq!(left.len(), 3);
                    let whole = to.join(&all[1]);
                    assert_eq!(actors(&whole), 1);
                    assert_eq!(notes(&to.join(&all[0])).last().unwrap()["kind"], "carried");
                }
            });
        }
    });
}

/// 記録が失われると、前の控えには、当て直す記録がそろわない。その後に作った控えにはそろう。どちらも、
/// 一覧で分かる
#[test]
fn wmh_37_the_list_tells_what_can_be_reapplied() {
    let dir = TempDir::new("reapply");
    let root = made(&dir, "root");
    let store = patient(&root);
    change_at(&store, NOON);
    fs::remove_file(backups(&root).join("notes.jsonl")).unwrap();
    assert!(!items(&store)[0].1);
    // 失われたことに、控えを作るときに初めて気づいても、その控えの後はたどれる
    change_at(&store, NOON + DAY);
    let whole: Vec<_> = items(&store).into_iter().map(|own| own.1).collect();
    assert_eq!(whole, [true, false]);
    assert_eq!(troubles(&store), [Trouble::NotesRestarted]);
    change_at(&store, NOON + 2 * DAY);
    assert_eq!(items(&store).len(), 3);
    assert_eq!(troubles(&store), [Trouble::NotesRestarted]);
    // DBが覚えている最後の行が壊れたら、次の変更が始め直すまでの控えは、どれもそろわない
    let path = backups(&root).join("notes.jsonl");
    let mut bytes = fs::read(&path).unwrap();
    let last = lines(&bytes, 0).last().unwrap().at as usize;
    bytes[last + 150] ^= 1;
    fs::write(&path, bytes).unwrap();
    for (day, last) in [(3, false), (4, true)] {
        change_at(&store, NOON + day * DAY);
        let whole: Vec<_> = items(&store).into_iter().map(|own| own.1).collect();
        assert_eq!((whole[0], whole[1..].contains(&true)), (last, false));
    }
}

/// 壊れた控えは、何の控えかを記録から補って、壊れていると示す
#[test]
fn a_broken_backup_is_told() {
    let dir = TempDir::new("verify");
    let root = made(&dir, "root");
    let store = patient(&root);
    change_at(&store, NOON);
    let own = items(&store)[0].0.clone();
    let path = folder(&root).join(&own.place);
    let whole = fs::read(&path).unwrap();
    assert_eq!(store.verify(own.id), Ok(Some((own.clone(), vec![]))));
    assert_eq!(store.verify(Fresh.next()), Ok(None));
    let half = whole[..whole.len() / 2].to_vec();
    let mut scratched = whole.clone();
    let middle = whole.len() / 2;
    scratched[middle..middle + 5000].fill(9);
    for bytes in [Vec::new(), b"x".repeat(300), half, scratched] {
        fs::write(&path, bytes).unwrap();
        let (again, problems) = store.verify(own.id).unwrap().unwrap();
        assert_eq!((again, problems.len()), (own.clone(), 1), "{problems:?}");
        assert_eq!(items(&store)[0].0, own);
    }
    // どのページが壊れても分かる
    for page in (1..whole.len() / 4096).step_by(5) {
        let mut bytes = whole.clone();
        bytes[page * 4096..(page + 1) * 4096].fill(0);
        fs::write(&path, bytes).unwrap();
        let (_, problems) = store.verify(own.id).unwrap().unwrap();
        assert_ne!(problems, Vec::<String>::new(), "{page}");
    }
    fs::write(&path, whole).unwrap();
    let conn = Connection::open(&path).unwrap();
    conn.execute("UPDATE backup_info SET objects = 7", [])
        .unwrap();
    let (_, problems) = store.verify(own.id).unwrap().unwrap();
    assert_eq!(problems, ["対象の数が、作ったときと違う"]);
}

/// 今のDBが壊れているか、なくても、控えは一覧と確かめに出る
#[test]
fn backups_are_listed_without_the_database() {
    let dir = TempDir::new("no-database");
    let root = made(&dir, "root");
    let store = patient(&root);
    change_at(&store, NOON);
    let all = items(&store);
    fs::write(db(&root), "壊れた".repeat(100)).unwrap();
    assert_eq!(items(&store), all);
    assert_eq!(store.verify(all[0].0.id).unwrap().unwrap().1, [""; 0]);
    fs::remove_file(db(&root)).unwrap();
    assert_eq!(items(&store), all);
    let empty = patient(&dir.join("empty"));
    assert_eq!(empty.backups(), Err(StoreError::Missing));
    let by = request(ActorId(Fresh.next()));
    let missing = Err(ChangeError::Store(StoreError::Missing));
    assert_eq!(back_up(&empty, &by, None), missing);
}

/// 控えの機能で今のDBに書き戻すと、WALを使うDBのまま、控えの内容になる
#[test]
fn a_backup_can_be_written_back() {
    let dir = TempDir::new("write-back");
    let root = made(&dir, "root");
    let store = patient(&root);
    change_at(&store, NOON);
    change_at(&store, NOON);
    let path = folder(&root).join(&items(&store)[0].0.place);
    let from = Connection::open(path).unwrap();
    let mut to = raw(&root);
    Copy::new(&from, &mut to).unwrap().step(-1).unwrap();
    drop(to);
    assert_eq!(
        view(&store, |view| view.overview(Kind::Actor).unwrap().len()),
        1
    );
    change_at(&store, NOON + DAY);
    assert_eq!(items(&store).len(), 2);
    assert_sound(&store, &root);
}

/// 記録のファイルを、読めるが書けないようにする
pub fn read_only(path: &Path, on: bool) {
    let mut own = fs::metadata(path).unwrap().permissions();
    own.set_readonly(on);
    fs::set_permissions(path, own).unwrap();
}

pub fn edit(store: &Store, project: ProjectId, time: u64) -> Result<Done, ChangeError> {
    let title = Fresh.next().to_string();
    run(
        store,
        &by_person(store, time),
        &Op::ProjectEdit(edit_title(project, &title)),
    )
}

pub fn by_person(store: &Store, time: u64) -> Request {
    let mut own = at(store, time);
    own.given.reader_arg = Some(wmh_rules::Reader::Human);
    own
}

/// `codex` に送れるかを変える
pub fn turn(store: &Store, project: ProjectId, own: Permission, time: u64) {
    let except = [(Provider::parse("codex").unwrap(), own)].into();
    let op = Op::Visibility(Visibility {
        targets: vec![(project.into(), None)],
        ai: Some(Ai::new(Permission::Allow, except)),
        external: None,
        linked: Some(false),
        reason: None,
    });
    applied(run(store, &by_person(store, time), &op));
}

pub fn new_project(store: &Store, time: u64) -> ProjectId {
    let add = Op::ProjectAdd(add_project("架空の題"));
    project_of(&applied(run(store, &at(store, time), &add)))
}

/// WMH-36。記録が古いか、場所が変わったと分かっているのに、上限を書き直せなければ、番号を使わない
#[test]
fn wmh_36_a_stale_record_is_renewed_before_numbers_are_used() {
    let dir = TempDir::new("stale");
    let root = made(&dir, "root");
    let store = patient(&root);
    let project = new_project(&store, NOON);
    let record = backups(&root).join("notes.jsonl");
    let early = fs::read(&record).unwrap();
    raw(&root)
        .execute("UPDATE projects SET rev = 1000", [])
        .unwrap();
    applied(edit(&store, project, NOON));
    fs::write(&record, early).unwrap();
    let refused = |store: &Store| {
        let before = dump(store);
        let done = edit(store, project, NOON);
        let unavailable = matches!(done, Err(ChangeError::Store(StoreError::Unavailable(_))));
        assert!(unavailable, "{done:?}");
        assert!(dump(store) == before);
    };
    read_only(&record, true);
    refused(&store);
    read_only(&record, false);
    applied(edit(&store, project, NOON));

    let moved = dir.join("moved");
    fs::rename(&root, &moved).unwrap();
    let store = patient(&moved);
    let record = backups(&moved).join("notes.jsonl");
    read_only(&record, true);
    refused(&store);
    read_only(&record, false);
    applied(edit(&store, project, NOON));
}

/// 別のDBが、同じ時刻に同じ場所へ書き、片方が途中で止まっても、互いの組を壊さない
#[test]
fn copies_of_two_databases_never_meet() {
    std::thread::scope(|scope| {
        for point in stop::COPY {
            scope.spawn(move || {
                let dir = TempDir::new("two-databases");
                let [one, two] = ["one", "two"].map(|name| made(&dir, name));
                let to = dir.join("to");
                fs::create_dir(&to).unwrap();
                let asked = to.to_str().unwrap();
                let mut child = Process::start(&one, Some(point), &format!("back {asked}"));
                child.wait_for(REACHED);
                let other = patient(&two);
                let other = back_up(&other, &at(&other, NOON), Some(asked)).unwrap();
                child.kill();
                let store = patient(&one);
                let own = back_up(&store, &at(&store, NOON), Some(asked)).unwrap();
                let pairs = if point == "copy:placed" { 3 } else { 2 };
                assert_eq!(names(&to).len(), pairs * 2, "{point}");
                for own in [own, other] {
                    let whole = PathBuf::from(&own.place);
                    let conn = Connection::open(&whole).unwrap();
                    let sql = "SELECT id, (SELECT sum FROM notes) FROM backup_info";
                    let read = |row: &rusqlite::Row| Ok((row.get(0)?, row.get(1)?));
                    let (id, seen): (String, String) = conn.query_row(sql, [], read).unwrap();
                    assert_eq!(id, own.id.to_string());
                    let record = own.place.replace(".sqlite3", ".notes.jsonl");
                    let bytes = fs::read(record).unwrap();
                    assert!(
                        lines(&bytes, 0).iter().any(|own| own.sum == seen),
                        "{point}"
                    );
                }
            });
        }
    });
}

/// WMH-37。記録の終わりが消えたことは、次の変更を待たずに、一覧で分かる
#[test]
fn wmh_37_a_lost_end_is_told_at_once() {
    let dir = TempDir::new("lost-end");
    let root = made(&dir, "root");
    let store = patient(&root);
    let project = new_project(&store, NOON);
    let record = backups(&root).join("notes.jsonl");
    let early = fs::read(&record).unwrap();
    turn(&store, project, Permission::Deny, NOON);
    assert!(items(&store)[0].1);
    // 読めるが、書けなかった分がある
    read_only(&record, true);
    turn(&store, project, Permission::Allow, NOON);
    turn(&store, project, Permission::Deny, NOON);
    assert!(!items(&store)[0].1);
    read_only(&record, false);
    applied(edit(&store, project, NOON));
    assert!(items(&store)[0].1);
    fs::write(&record, early).unwrap();
    assert!(!items(&store)[0].1);
}

/// WMH-37。前に書けなかった分は、控えより先に書く。人が緩めた後の控えに、前の不可を当て直さない。書けない
/// まま作った控えは、当て直しに欠けがあると分かる
#[test]
fn wmh_37_unsaid_notes_go_before_a_backup() {
    let dir = TempDir::new("unsaid-backup");
    for daily in [false, true] {
        let root = made(&dir, if daily { "daily" } else { "asked" });
        let store = patient(&root);
        let project = new_project(&store, NOON);
        let record = backups(&root).join("notes.jsonl");
        let kept = folder(&root).join("kept");
        fs::rename(&record, &kept).unwrap();
        fs::create_dir(&record).unwrap();
        turn(&store, project, Permission::Deny, NOON);
        assert!(!items(&store)[0].1);
        // 書けない間の控え
        let lacking = back_up(&store, &at(&store, NOON + 1), None).unwrap();
        turn(&store, project, Permission::Allow, NOON + 2);
        fs::remove_dir(&record).unwrap();
        fs::rename(&kept, &record).unwrap();

        let day = if daily { NOON + DAY } else { NOON + 3 };
        if !daily {
            back_up(&store, &at(&store, day), None).unwrap();
        }
        applied(edit(&store, project, day));
        let all = items(&store);
        assert_eq!(all[0].0.at, Time(day));
        let whole: Vec<_> = all.iter().map(|own| own.1).collect();
        assert_eq!((whole, all[1].0.id), (vec![true, false, true], lacking.id));
        let conn = Connection::open(folder(&root).join(&all[0].0.place)).unwrap();
        let sql = "SELECT sum FROM notes";
        let seen: String = conn.query_row(sql, [], |row| row.get(0)).unwrap();
        let bytes = fs::read(&record).unwrap();
        let mut after = lines(&bytes, 0)
            .into_iter()
            .skip_while(|own| own.sum != seen);
        assert!(after.all(|own| !own.body.contains("shut")));
        assert!(fs::read_to_string(&record).unwrap().contains("shut"));
    }
}

/// WMH-42。自動で消すのは、開けて、中の番号が自分の記録にある控えだけ。月の最初の1個は、検査に通るもの
#[test]
fn wmh_42_only_proven_backups_are_removed() {
    let dir = TempDir::new("proven");
    let [root, other] = ["root", "other"].map(|name| made(&dir, name));
    let store = patient(&root);
    for day in [0, 1, 2, 3] {
        change_at(&store, NOON + day * DAY);
    }
    let own = names(&backups(&root));
    // 初めのものは、開けるが、検査に通らない。二つ目の名前は、人のファイルになった
    let conn = Connection::open(backups(&root).join(&own[0])).unwrap();
    conn.execute("UPDATE backup_info SET objects = 7", [])
        .unwrap();
    drop(conn);
    fs::write(backups(&root).join(&own[1]), "人のファイル").unwrap();
    // ほかのDBの控えが、置かれている
    let theirs = patient(&other);
    change_at(&theirs, NOON + 4 * DAY);
    let strange = names(&backups(&other)).remove(0);
    let from = backups(&other).join(&strange);
    fs::copy(from, backups(&root).join(&strange)).unwrap();

    change_at(&store, NOON + 40 * DAY);
    let left = names(&backups(&root));
    assert_eq!(left.len(), 5);
    assert_eq!(
        left[..4],
        [&own[..3], std::slice::from_ref(&strange)].concat()
    );
    change_at(&store, NOON + 500 * DAY);
    let left = names(&backups(&root));
    assert_eq!(left.len(), 3, "{left:?}");
    assert!(left.contains(&own[1]) && left.contains(&strange));
}

/// その日の控えがあるかは、使えるものがあるかで決める。人のファイル、壊れた控え、ほかのDBの控えは数えない
#[test]
fn only_a_usable_backup_counts_for_the_day() {
    let dir = TempDir::new("usable");
    let [root, other] = ["root", "other"].map(|name| made(&dir, name));
    let theirs = patient(&other);
    raw(&other)
        .execute("UPDATE meta SET generation = ?1", [OTHER_GENERATION])
        .unwrap();
    change_at(&theirs, NOON);
    let name = names(&backups(&other)).remove(0);
    let store = patient(&root);
    let path = backups(&root).join(&name);
    fs::copy(backups(&other).join(&name), &path).unwrap();
    change_at(&store, NOON);
    assert_eq!(names(&backups(&root)).len(), 2);
    fs::write(&path, "人のファイル").unwrap();
    change_at(&store, NOON);
    let all = names(&backups(&root));
    assert_eq!(all.len(), 2);
    let own = all.into_iter().find(|own| *own != name).unwrap();
    fs::write(backups(&root).join(own), "壊れた").unwrap();
    change_at(&store, NOON);
    assert_eq!(names(&backups(&root)).len(), 3);
    assert_eq!(troubles(&store), []);
}
