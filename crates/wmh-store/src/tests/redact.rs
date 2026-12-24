//! 本文を消す試験（8章。WMH-27、37）。消えたことは、返事やSQLでなく、ファイルの中身を直に調べて確かめる。

use serde_json::json;
use wmh_rules::change::EventKind;
use wmh_rules::ids::{ActorId, OpId, ProjectId, TaskId, Time, Ulid};
use wmh_rules::refs::{Kind, Obj};
use wmh_rules::reject::Reason;
use wmh_rules::rows::{ActorKind, Object};
use wmh_rules::{
    ActorAdd, Ai, Op, Permission, ProjectAdd, Provider, Reader, Request, TaskAdd, View, Visibility,
};

use super::backup::{DAY, NOON, back_up, backups, by_person, change_at, items};
use super::change::{
    add_agent, add_project, admin, applied, dump, edit_title, project_of, request, run, view,
};
use super::*;
use crate::notes;
use crate::{ERASED, Input, OutsideKind, Position, Redacted, Source, What, Words};

/// 8文字ごとの切れ端も、ほかの所にはない文字。ページの境で分かれても見つけられる
const SECRET: &str = "Zq7-hX2kPv9_Lm4RtW8sYc3";

pub fn redact_as(
    store: &Store,
    request: &Request,
    words: &str,
    count: Option<u64>,
) -> Result<Redacted, ChangeError> {
    let words = &Words::new(words).unwrap();
    let input = Input::new("redact", &json!({"reason": "誤って書いた"}));
    let what = What::Words { words, count };
    store.redact(request, &input, &what, Some("誤って書いた"))
}

fn redact(store: &Store, words: &str, time: u64) -> Redacted {
    redact_as(store, &by_person(store, time), words, None).unwrap()
}

/// 子のプロセスで、親と同じ操作として消す
pub fn child(store: &Store, task: &str) {
    let all: Vec<&str> = task.split(' ').collect();
    let request = Request {
        op: OpId(Ulid::parse(all[0]).unwrap()),
        ..by_person(store, all[1].parse().unwrap())
    };
    let done = redact_as(store, &request, all[2], None).unwrap();
    println!("result={}", done.erased);
}

fn task_of(request: &Request, words: &str) -> String {
    format!("redact {} {} {words}", request.op.0, request.at.0)
}

fn stop_redacting(root: &Path, point: &str, request: &Request) {
    stop_redacting_words(root, point, request, SECRET);
}

pub fn stop_redacting_words(root: &Path, point: &str, request: &Request, words: &str) {
    let mut child = Process::start(root, Some(point), &task_of(request, words));
    child.wait_for(REACHED);
    child.kill();
}

/// 秘密を、いろいろな長さと書き方で書く。ページに収まらないもの、ページの境で分かれるもの、全角に続くもの
fn write_secrets(store: &Store, time: u64) -> Vec<ProjectId> {
    let long = "架空の文章。".repeat(900);
    let all = [
        format!("鍵は「{SECRET}」です"),
        format!("{long}{SECRET}{long}"),
        format!("{}{SECRET}{}", "a".repeat(466), "b".repeat(7726)),
        format!("{SECRET}と{SECRET}"),
    ];
    let all = all.into_iter().map(|summary| {
        let own = ProjectAdd {
            summary: Some(summary),
            ..add_project("架空の題")
        };
        project_of(&applied(run(
            store,
            &by_person(store, time),
            &Op::ProjectAdd(own),
        )))
    });
    all.collect()
}

fn summary(store: &Store, project: ProjectId) -> String {
    view(store, |view| {
        let Some(Object::Project(own)) = view.object(project.into()).unwrap() else {
            panic!()
        };
        view.text(own.now.summary.unwrap()).unwrap().unwrap().body
    })
}

/// 下のフォルダも含めた、すべてのファイル
pub fn files_in(folder: &Path) -> Vec<PathBuf> {
    let all = fs::read_dir(folder).unwrap().map(|own| own.unwrap().path());
    let all = all.flat_map(|own| match own.is_dir() {
        true => files_in(&own),
        false => vec![own],
    });
    all.collect()
}

/// 秘密か、その8文字の切れ端が残っているファイル
fn holding(root: &Path) -> Vec<String> {
    let mut all = files_in(&folder(root));
    let parts: Vec<&str> = (0..=SECRET.len() - 8)
        .map(|at| &SECRET[at..at + 8])
        .collect();
    all.retain(|path| {
        let bytes = fs::read(path).unwrap();
        let mut chunks = bytes.utf8_chunks();
        chunks.any(|own| parts.iter().any(|part| own.valid().contains(part)))
    });
    let name = |own: PathBuf| own.file_name().unwrap().to_str().unwrap().to_owned();
    all.into_iter().map(name).collect()
}

fn erasing(root: &Path) -> bool {
    raw(root)
        .prepare("SELECT 1 FROM erasing UNION ALL SELECT one FROM unpacked")
        .unwrap()
        .exists([])
        .unwrap()
}

/// DB、空き領域、WAL、控えのすべてから消え、ほかの文字は残る。履歴には、版、項目、理由が残る
#[test]
fn wmh_27_nothing_is_left_in_any_file() {
    let dir = TempDir::new("redact");
    let root = made(&dir, "root");
    let store = patient(&root);
    let first = back_up(&store, &by_person(&store, NOON), None).unwrap();
    let projects = write_secrets(&store, NOON);
    for no in 1..4 {
        back_up(&store, &by_person(&store, NOON + no), None).unwrap();
        applied(run(
            &store,
            &by_person(&store, NOON + no),
            &Op::ProjectEdit(edit_title(projects[0], "直した題")),
        ));
    }
    let to = dir.join("to");
    fs::create_dir(&to).unwrap();
    let copy = back_up(&store, &by_person(&store, NOON + 5), to.to_str()).unwrap();
    assert!(holding(&root).len() >= 4, "{:?}", holding(&root));
    let before = view(&store, |view| view.position().unwrap());

    let request = by_person(&store, NOON + 10);
    let words = &Words::new(&format!("{SECRET}\r\n")).unwrap();
    let what = What::Words { words, count: None };
    let looked = store.look_to_redact(&request, &what).unwrap();
    assert!(!looked.erased && !looked.pending && looked.outside.is_empty());
    assert_eq!(
        looked.found.iter().map(|own| own.count).collect::<Vec<_>>(),
        [1, 1, 1, 2]
    );
    assert!(!holding(&root).is_empty());

    let done = redact_as(&store, &request, SECRET, None).unwrap();
    assert_eq!(done.found, looked.found);
    assert!(done.erased && !done.pending && !done.unnoted && !done.elsewhere);
    assert_eq!(done.backups, 3);
    let [outside] = &done.outside[..] else {
        panic!("{:?}", done.outside)
    };
    assert_eq!(
        (outside.kind, outside.at),
        (OutsideKind::BackupCopy, Time(NOON + 5))
    );
    assert_eq!(Path::new(&outside.place), Path::new(&copy.place));
    assert_eq!(holding(&root), [""; 0]);
    assert!(!erasing(&root));
    assert_eq!(
        summary(&store, projects[0]),
        format!("鍵は「{ERASED}」です")
    );
    assert_eq!(summary(&store, projects[3]), format!("{ERASED}と{ERASED}"));
    for (own, _) in items(&store) {
        assert_eq!(store.verify(own.id).unwrap().unwrap().1, [""; 0]);
    }
    assert!(items(&store).iter().any(|own| own.0 == first));

    let changes = view(&store, |view| view.changes(before, None, 50).unwrap()).items;
    assert_eq!(changes.len(), 4);
    for own in &changes {
        assert_eq!(own.event.kind, EventKind::Redacted);
        let reason = own.event.reason.unwrap();
        let reason = view(&store, |view| view.text(reason).unwrap().unwrap());
        assert_eq!((reason.of, &*reason.body), (own.event.obj, "誤って書いた"));
    }
    // 書いた操作の、入力の照合値も消える
    let left = "SELECT count(*) FROM requests JOIN texts USING (op_id)
                WHERE erasures > 0 AND input IS NOT NULL";
    let left: i64 = raw(&root).query_row(left, [], |row| row.get(0)).unwrap();
    assert_eq!(left, 0);
}

/// どこで止まっても、送り直せば消し切り、消した分は戻らない。確定した後なら、送り直さなくても、次の操作が
/// 続きを行う。「前に終えた」とは、片付いてから答える
#[test]
fn wmh_27_37_a_stop_never_leaves_it_behind() {
    let points: Vec<&str> = stop::NOTE.into_iter().chain(stop::REDACT).collect();
    for how in ["resend", "next", "restore", "broken"] {
        std::thread::scope(|scope| {
            for point in &points {
                scope.spawn(move || stopped(point, how));
            }
        });
    }
}

fn stopped(point: &str, how: &str) {
    let dir = TempDir::new("redact-stop");
    let root = made(&dir, "root");
    let store = patient(&root);
    let empty = back_up(&store, &by_person(&store, NOON), None).unwrap();
    let projects = write_secrets(&store, NOON);
    let backup = back_up(&store, &by_person(&store, NOON + 1), None).unwrap();
    back_up(&store, &by_person(&store, NOON + 2), None).unwrap();
    let request = by_person(&store, NOON + 3);
    stop_redacting(&root, point, &request);
    let at = format!("{point} {how}");
    let committed =
        point.starts_with("redact:") && !["redact:noted", "redact:written"].contains(&point);
    assert_eq!(erasing(&root), committed, "{at}");
    let erased = |at: &str| {
        for own in &projects {
            assert!(summary(&store, *own).contains(ERASED), "{at}");
        }
    };
    match how {
        "resend" => {
            let done = redact_as(&store, &request, SECRET, None).unwrap();
            assert!(done.erased && !done.pending, "{at}");
            assert_eq!(done.found.len(), 4, "{at}");
            let again = redact_as(&store, &request, SECRET, None).unwrap();
            assert_eq!(again.found, done.found, "{at}");
        }
        "next" => change_at(&store, NOON + 4),
        _ => {
            if how == "broken" {
                let _ = fs::remove_file(wal(&root));
                fs::write(db(&root), "壊れた").unwrap();
            }
            // 消していない頃の控えから戻す。間に、文章のない控えも挟む
            for own in [&backup, &empty, &backup] {
                let request = again(&request, NOON + 6);
                let input = Input::new("backup restore", &json!(own.id.to_string()));
                let done = store.restore(&request, &input, Source::Id(own.id), false);
                assert!(done.unwrap().is_some(), "{at}");
            }
            // 記録に書いた後なら、確定する前に止まっても、戻したものからは消える
            if point != "note:opened" {
                erased(&at);
            }
        }
    }
    if !committed {
        redact(&store, SECRET, NOON + 7);
    }
    erased(&at);
    assert_eq!(holding(&root), [""; 0], "{at}");
    assert!(!erasing(&root), "{at}");
}

/// 同じ人の、次の操作
fn again(request: &Request, time: u64) -> Request {
    Request {
        op: OpId(Fresh.next()),
        at: Time(time),
        ..request.clone()
    }
}

/// ほかの接続が読んでいる間は、消し切れないと知らせる。読み終われば、次の操作が片付ける
#[test]
fn wmh_27_a_reader_leaves_it_pending() {
    let dir = TempDir::new("redact-reader");
    let root = made(&dir, "root");
    let store = store(&root, Duration::from_millis(300));
    write_secrets(&store, NOON);
    let reader = raw(&root);
    reader
        .execute_batch("BEGIN; SELECT count(*) FROM texts;")
        .unwrap();
    let request = by_person(&store, NOON + 1);
    let done = redact_as(&store, &request, SECRET, None).unwrap();
    assert!(done.erased && done.pending);
    assert!(!holding(&root).is_empty());
    // 送り直しても、別の操作で探しても、まだ残っていると言う
    let resent = redact_as(&store, &request, SECRET, None).unwrap();
    assert!(resent.pending && resent.found == done.found);
    let none = redact(&store, SECRET, NOON + 2);
    assert!(!none.erased && none.pending && none.found.is_empty());
    let words = &Words::new(SECRET).unwrap();
    let what = What::Words { words, count: None };
    assert!(store.look_to_redact(&request, &what).unwrap().pending);
    // 変更は、待たずに進む
    change_at(&store, NOON + 3);
    assert!(erasing(&root));
    reader.execute_batch("COMMIT").unwrap();
    change_at(&store, NOON + 4);
    assert_eq!(holding(&root), [""; 0]);
    assert!(!redact_as(&store, &request, SECRET, None).unwrap().pending);
}

/// 表にはなくても、WALに残っていれば、「ない」と答える前に消す
#[test]
fn wmh_27_none_is_said_only_after_looking_at_the_files() {
    let dir = TempDir::new("redact-none");
    let root = made(&dir, "root");
    let store = patient(&root);
    let projects = write_secrets(&store, NOON);
    let conn = raw(&root);
    let sql =
        "UPDATE texts SET body = '自分で直した', erasures = erasures + 1 WHERE instr(body, ?1)";
    assert_eq!(conn.execute(sql, [SECRET]).unwrap(), 4);
    drop(conn);
    assert!(!holding(&root).is_empty());
    let request = by_person(&store, NOON + 1);
    let words = &Words::new(SECRET).unwrap();
    let what = What::Words { words, count: None };
    let looked = store.look_to_redact(&request, &what).unwrap();
    assert!(looked.found.is_empty() && looked.pending);
    let before = dump(&store);
    let done = redact_as(&store, &request, SECRET, None).unwrap();
    assert!(done.found.is_empty() && !done.erased && !done.pending);
    assert_eq!(holding(&root), [""; 0]);
    // 変わるのは、操作の記録と、控えの後の記録で覚えている行だけ
    let after = dump(&store);
    let new: Vec<_> = after.iter().filter(|own| !before.contains(own)).collect();
    let names: Vec<_> = new.iter().map(|own| own.split(' ').next()).collect();
    assert_eq!(names, [Some("notes"), Some("requests")]);
    assert_eq!(summary(&store, projects[0]), "自分で直した");
}

/// 今のDBにはなく、控えにだけある文章からも消す。片付けた控えから戻しても、秘密でない部分は残る
#[test]
fn wmh_27_37_what_is_only_in_a_backup_is_erased() {
    let dir = TempDir::new("redact-backup");
    let root = made(&dir, "root");
    let store = patient(&root);
    let empty = back_up(&store, &by_person(&store, NOON), None).unwrap();
    let projects = write_secrets(&store, NOON);
    let backup = back_up(&store, &by_person(&store, NOON + 1), None).unwrap();
    let request = by_person(&store, NOON + 2);
    let restore = |own: &crate::Backup| {
        let input = Input::new("backup restore", &json!(own.id.to_string()));
        let done = store.restore(
            &again(&request, NOON + 2),
            &input,
            Source::Id(own.id),
            false,
        );
        done.unwrap().unwrap()
    };
    restore(&empty);
    let done = redact(&store, SECRET, NOON + 3);
    assert!(done.erased && !done.pending && done.found.len() == 4);
    assert!(done.backups >= 2);
    assert_eq!(holding(&root), [""; 0]);
    // 履歴を付ける対象はないので、変化は読めるまま
    view(&store, |view| {
        let start = Position {
            seq: 0,
            ..view.position().unwrap()
        };
        view.changes(start, None, 50).unwrap()
    });
    let own = restore(&backup);
    assert!(own.complete);
    assert_eq!(
        summary(&store, projects[0]),
        format!("鍵は「{ERASED}」です")
    );
    assert_eq!(holding(&root), [""; 0]);
}

/// 戻した後も、一部だけを消した文章の、残りは消えない
#[test]
fn wmh_27_37_a_restore_does_not_erase_the_rest() {
    let dir = TempDir::new("redact-rest");
    let root = made(&dir, "root");
    let store = patient(&root);
    let empty = back_up(&store, &by_person(&store, NOON), None).unwrap();
    let projects = write_secrets(&store, NOON);
    let backup = back_up(&store, &by_person(&store, NOON + 1), None).unwrap();
    let request = by_person(&store, NOON + 2);
    redact(&store, SECRET, NOON + 2);
    for broken in [false, true] {
        for own in [&empty, &backup] {
            if broken {
                let _ = fs::remove_file(wal(&root));
                fs::write(db(&root), "壊れた").unwrap();
            }
            let input = Input::new("backup restore", &json!(own.id.to_string()));
            let request = again(&request, NOON + 3);
            let done = store.restore(&request, &input, Source::Id(own.id), false);
            assert!(done.unwrap().unwrap().complete);
        }
        assert_eq!(summary(&store, projects[3]), format!("{ERASED}と{ERASED}"));
    }
    assert_eq!(holding(&root), [""; 0]);
}

/// 改行の書き方、終わりの改行、消した跡のつながり、参照の種類
#[test]
fn wmh_27_words_are_matched_however_lines_end() {
    let words = |own: &str| Words::new(own);
    let erase = |own: &str, text: &str| {
        let own = words(own).unwrap();
        own.is_in(text).then(|| own.erased(text))
    };
    let key = "一行目\n二行目\r\n三行目\r\n";
    for text in [
        "前一行目\n二行目\n三行目後",
        "前一行目\r\n二行目\r\n三行目後",
        "前一行目\r二行目\n三行目後",
    ] {
        assert_eq!(
            erase(key, text).unwrap(),
            format!("前{ERASED}後"),
            "{text:?}"
        );
    }
    assert_eq!(erase("ab\n", "aab\nb"), Some(format!("a{ERASED}\nb")));
    assert_eq!(erase("ab", "a b"), None);
    assert_eq!(erase("aa", "aaaa"), Some(format!("{ERASED}{ERASED}")));
    assert!(words("\r\n").is_none() && words("").is_none() && words("消去").is_none());
    assert!(words("\u{feff}鍵\n").unwrap().is_in("鍵"));
    // 消した跡とつながって、また同じ文字列になるもの
    let own = words(&format!("x{ERASED}y")).unwrap();
    assert!(!own.is_in(&own.erased(&format!("xx{ERASED}yy"))));
    for (own, short) in [
        ("abc", true),
        ("abcd", false),
        ("1234567", true),
        ("12345678", false),
        ("鍵鍵鍵", true),
    ] {
        assert_eq!(words(own).unwrap().is_short(), short, "{own}");
    }
}

/// 短い文字列は、一覧で見た件数がなければ、消さない
#[test]
fn wmh_27_short_words_need_the_count() {
    let dir = TempDir::new("redact-short");
    let root = made(&dir, "root");
    let store = patient(&root);
    let project = project_of(&applied(run(
        &store,
        &by_person(&store, NOON),
        &Op::ProjectAdd(ProjectAdd {
            summary: Some("1234と1234".into()),
            ..add_project("番号は1234")
        }),
    )));
    let before = dump(&store);
    let request = by_person(&store, NOON);
    for count in [None, Some(2), Some(4)] {
        let refused = redact_as(&store, &request, "1234", count);
        assert_eq!(refused, Err(ChangeError::Unconfirmed { count: 3 }));
    }
    assert_eq!(dump(&store), before);
    assert!(redact_as(&store, &request, "1234", Some(3)).unwrap().erased);
    assert_eq!(summary(&store, project), format!("{ERASED}と{ERASED}"));
    // 長い文字列でも、件数を渡せば確かめる
    let refused = redact_as(&store, &again(&request, NOON), "番号は", Some(2));
    assert_eq!(refused, Err(ChangeError::Unconfirmed { count: 1 }));
}

/// できるのは、管理者と、その文章を書いた人だけ。人が本人として行う（WMH-41）
#[test]
fn wmh_41_only_the_writer_or_an_administrator_erases() {
    let dir = TempDir::new("redact-who");
    let root = made(&dir, "root");
    let store = patient(&root);
    let boss = by_person(&store, NOON);
    let actor = |op| {
        ActorId(
            applied(run(&store, &again(&boss, NOON), &op)).items[0]
                .obj
                .id,
        )
    };
    let agent = actor(add_agent());
    let writer = actor(Op::ActorAdd(ActorAdd {
        name: "架空の人".into(),
        kind: ActorKind::Person,
        admin: false,
    }));
    let by = |id| {
        let mut own = request(id);
        own.at = Time(NOON);
        own.given.reader_arg = Some(Reader::Human);
        own
    };
    let reason = |done: Result<Redacted, ChangeError>| match done {
        Err(ChangeError::Refused(own)) => own.reason,
        other => panic!("{other:?}"),
    };
    let secret = |id, words: &str| {
        let title = format!("題 {words}");
        let own = TaskAdd {
            title,
            ..TaskAdd::default()
        };
        applied(run(&store, &by(id), &Op::TaskAdd(own)))
    };
    secret(writer, SECRET);
    secret(admin(&store), "Kx7-other-secret");
    let before = dump(&store);
    let by_agent = Request {
        at: Time(NOON),
        ..request(agent)
    };
    // 当たるものがなくても、人が本人として行っているかは先に見る
    for words in [SECRET, "どこにもない文字列"] {
        assert_eq!(
            reason(redact_as(&store, &by_agent, words, None)),
            Reason::NeedsPerson
        );
        let proxy = Request {
            decided_by: Some(admin(&store)),
            ..by_agent.clone()
        };
        assert_eq!(
            reason(redact_as(&store, &proxy, words, None)),
            Reason::NeedsPerson
        );
    }
    assert_eq!(
        reason(redact_as(&store, &by(writer), "Kx7-other-secret", None)),
        Reason::NotAdmin
    );
    assert_eq!(dump(&store), before);
    assert!(redact_as(&store, &by(writer), SECRET, None).unwrap().erased);
    assert!(
        redact_as(&store, &by(admin(&store)), "Kx7-other-secret", None)
            .unwrap()
            .erased
    );
}

/// 同じ操作IDで違う文字列を渡されても、消したとは答えない
#[test]
fn wmh_10_27_another_string_is_not_answered_as_done() {
    let dir = TempDir::new("redact-mismatch");
    let root = made(&dir, "root");
    let store = patient(&root);
    write_secrets(&store, NOON);
    let request = by_person(&store, NOON);
    let done = redact_as(&store, &request, SECRET, None).unwrap();
    assert_eq!(
        redact_as(&store, &request, "架空の文章", None),
        Err(ChangeError::OpMismatch)
    );
    let words = &Words::new(SECRET).unwrap();
    let what = What::Words { words, count: None };
    let other = Input::new("redact", &json!({"reason": "別の理由"}));
    let refused = store.redact(&request, &other, &what, Some("別の理由"));
    assert_eq!(refused, Err(ChangeError::OpMismatch));
    let again = redact_as(&store, &request, SECRET, None).unwrap();
    assert_eq!((again.found, again.backups), (done.found, done.backups));
}

/// 消したことを記録に書けなくても、消す。次の操作で足す（WMH-37）
#[test]
fn wmh_27_37_an_unwritable_record_does_not_stop_it() {
    let dir = TempDir::new("redact-unnoted");
    let root = made(&dir, "root");
    let store = patient(&root);
    let projects = write_secrets(&store, NOON);
    let record = backups(&root).join("notes.jsonl");
    super::backup::read_only(&record, true);
    let done = redact(&store, SECRET, NOON);
    super::backup::read_only(&record, false);
    assert!(done.erased && done.unnoted);
    let gone = || {
        let all = notes::read(&folder(&root)).unwrap().bodies();
        all.iter().filter(|own| own["kind"] == "gone").count()
    };
    assert_eq!(gone(), 0);
    change_at(&store, NOON);
    assert_eq!(gone(), projects.len());
}

/// 書き換えられない控えがあれば、残っていると知らせる。読めない控えと、移した壊れたDBは、場所を示す
#[test]
fn wmh_27_what_cannot_be_rewritten_is_told() {
    let dir = TempDir::new("redact-outside");
    let root = made(&dir, "root");
    let store = patient(&root);
    write_secrets(&store, NOON);
    let [one, two] = [1, 2].map(|no| back_up(&store, &by_person(&store, NOON + no), None).unwrap());
    let file = |own: &crate::Backup| folder(&root).join(&own.place);
    let mut bytes = fs::read(file(&one)).unwrap();
    bytes[..100].fill(7);
    fs::write(file(&one), bytes).unwrap();
    // 開いたままなら、入れ替えられない
    let held = Connection::open(file(&two)).unwrap();
    held.execute_batch("BEGIN; SELECT count(*) FROM texts;")
        .unwrap();
    let request = by_person(&store, NOON + 3);
    let done = redact_as(&store, &request, SECRET, None).unwrap();
    assert!(done.erased);
    assert_eq!(done.outside.len(), 1);
    let own = &done.outside[0];
    assert_eq!(
        (own.kind, &own.place, own.at),
        (OutsideKind::Broken, &one.place, one.at)
    );
    let left = holding(&root);
    if cfg!(windows) {
        assert!(done.pending && left.len() == 2, "{left:?}");
    }
    drop(held);
    let again = redact_as(&store, &request, SECRET, None).unwrap();
    assert!(!again.pending);
    assert_eq!(holding(&root).len(), 1);
    fs::remove_file(file(&one)).unwrap();

    // 読めないDBから戻すと、移した場所を示す
    write_secrets(&store, NOON + 4);
    back_up(&store, &by_person(&store, NOON + 5), None).unwrap();
    let request = by_person(&store, NOON + 6);
    let _ = fs::remove_file(wal(&root));
    let whole = fs::read(db(&root)).unwrap();
    fs::write(db(&root), &whole[..whole.len() / 2]).unwrap();
    let input = Input::new("backup restore", &json!("架空"));
    let own = items(&store)[0].0.id;
    store
        .restore(&request, &input, Source::Id(own), false)
        .unwrap()
        .unwrap();
    let done = redact(&store, SECRET, NOON + DAY);
    let place = &done
        .outside
        .iter()
        .find(|own| own.kind == OutsideKind::Broken)
        .unwrap()
        .place;
    assert!(place.starts_with("backups/broken-"), "{place}");
    assert!(!done.pending);
}

/// プロバイダの名前は、文章ではないので消せない。残っていることを知らせる
#[test]
fn wmh_27_a_provider_name_is_told_as_elsewhere() {
    let dir = TempDir::new("redact-provider");
    let root = made(&dir, "root");
    let store = patient(&root);
    let project = project_of(&applied(run(
        &store,
        &by_person(&store, NOON),
        &Op::ProjectAdd(add_project("題は k3y-name-9 と body と title")),
    )));
    let op = Op::Visibility(Visibility {
        targets: vec![(project.into(), None)],
        ai: Some(Ai::new(
            Permission::Allow,
            [(Provider::parse("k3y-name-9").unwrap(), Permission::Deny)].into(),
        )),
        external: None,
        linked: None,
        reason: None,
    });
    applied(run(&store, &by_person(&store, NOON), &op));
    let done = redact(&store, "k3y-name-9", NOON);
    assert!(done.erased && done.elsewhere && !done.pending);
    // 項目や表の名前と同じ語を消しても、壊れない
    for own in ["body", "title"] {
        let done = redact(&store, own, NOON);
        assert!(done.erased && !done.elsewhere && !done.pending, "{own}");
    }
    let own = view(&store, |view| view.object(project.into()).unwrap());
    assert!(own.is_some());
    change_at(&store, NOON);
}

/// 対象で消すのは、報告か、文書か成果物の版だけ。ないものは、ないと断る
#[test]
fn wmh_27_a_missing_target_is_not_found() {
    let dir = TempDir::new("redact-target");
    let root = made(&dir, "root");
    let store = patient(&root);
    let request = by_person(&store, NOON);
    let input = Input::new("redact", &json!({}));
    for kind in [Kind::Report, Kind::Doc, Kind::Artifact, Kind::Task] {
        let id = TaskId(Fresh.next()).0;
        let what = What::Target(Obj { kind, id }, None);
        let Err(ChangeError::Refused(own)) = store.redact(&request, &input, &what, None) else {
            panic!("{kind:?}")
        };
        assert_eq!(own.reason, Reason::NotFound);
    }
}

mod again;
pub use again::{lock, redact_held, write};
mod after;
mod chains;
pub use after::Expected;
