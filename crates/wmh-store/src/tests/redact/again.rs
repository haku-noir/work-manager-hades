//! 片付けが残っている間に来る操作、見落としやすい置き場所、漏れの試験。

use wmh_rules::ids::{ArtifactId, DocId, Rev, Ver};
use wmh_rules::refs::Ref;
use wmh_rules::{
    ArtifactAdd, ArtifactContent, DocAdd, DocRevise, ProjectEdit, TaskFields, Visibility as See,
};

use super::*;

/// 文字列をバイトのまま含むファイル
fn with(root: &Path, words: &str) -> Vec<String> {
    let mut all = files_in(&folder(root));
    all.retain(|path| {
        let bytes = fs::read(path).unwrap();
        bytes
            .windows(words.len())
            .any(|own| own == words.as_bytes())
    });
    let name = |own: PathBuf| own.file_name().unwrap().to_str().unwrap().to_owned();
    all.into_iter().map(name).collect()
}

fn write(store: &Store, text: &str, time: u64) -> ProjectId {
    let own = ProjectAdd {
        summary: Some(text.into()),
        ..add_project("架空の題")
    };
    let own = run(store, &by_person(store, time), &Op::ProjectAdd(own));
    project_of(&applied(own))
}

fn restore(store: &Store, from: Source, time: u64) {
    let input = Input::new("backup restore", &json!(format!("{from:?}")));
    let request = by_person(store, time);
    store
        .restore(&request, &input, from, false)
        .unwrap()
        .unwrap();
}

fn target(
    store: &Store,
    request: &Request,
    obj: Obj,
    version: u32,
    reason: &str,
) -> Result<Redacted, ChangeError> {
    let input = Input::new(
        "redact",
        &json!({"target": obj.to_string(), "reason": reason}),
    );
    let what = What::Target(obj, Ver::new(version.into()));
    store.redact(request, &input, &what, Some(reason))
}

fn artifact(store: &Store, place: &str, time: u64) -> ArtifactId {
    let own = Op::ArtifactAdd(ArtifactAdd {
        title: "架空の成果物".into(),
        summary: None,
        kind: "図".into(),
        content: ArtifactContent {
            place: Some(place.into()),
            ..ArtifactContent::default()
        },
        ai: None,
        external: None,
        derived_from: vec![],
    });
    let own = applied(run(store, &by_person(store, time), &own));
    ArtifactId(own.items[0].obj.id)
}

/// 控えのファイルを、ほかの接続が排他で開いている
fn lock(root: &Path, own: &crate::Backup) -> Connection {
    let held = Connection::open(folder(root).join(&own.place)).unwrap();
    held.execute_batch("BEGIN EXCLUSIVE").unwrap();
    held
}

fn person(store: &Store) -> ActorId {
    let own = Op::ActorAdd(ActorAdd {
        name: "架空の人".into(),
        kind: ActorKind::Person,
        admin: false,
    });
    ActorId(
        applied(run(store, &by_person(store, NOON), &own)).items[0]
            .obj
            .id,
    )
}

// ---- 前の消去の片付けに、次の操作の文字列を使う ----

/// 断られた操作は、控えも変えない
#[test]
fn wmh_27_a_refused_redaction_changes_no_backup() {
    let dir = TempDir::new("redact-01a");
    let root = made(&dir, "root");
    let store = patient(&root);
    let agent = ActorId(
        applied(run(&store, &by_person(&store, NOON), &add_agent())).items[0]
            .obj
            .id,
    );
    write(&store, &format!("鍵 {SECRET}"), NOON);
    let kept = write(&store, "keep2468safe", NOON);
    let backup = back_up(&store, &by_person(&store, NOON), None).unwrap();
    stop_redacting(&root, "redact:committed", &by_person(&store, NOON + 1));
    let by = Request {
        at: Time(NOON + 2),
        ..request(agent)
    };
    let file = folder(&root).join(&backup.place);
    let before = fs::read(&file).unwrap();
    assert!(redact_as(&store, &by, "2468", None).is_err());
    assert!(fs::read(&file).unwrap() == before);
    restore(&store, Source::Id(backup.id), NOON + 3);
    assert_eq!(summary(&store, kept), "keep2468safe");
}

/// 前に消した文字列は、次に何を消そうとしても、控えに残らない
#[test]
fn wmh_27_37_the_next_redaction_leaves_nothing_of_the_last() {
    let dir = TempDir::new("redact-01b");
    let root = made(&dir, "root");
    let store = patient(&root);
    let empty = back_up(&store, &by_person(&store, NOON), None).unwrap();
    let project = write(&store, &format!("鍵 {SECRET} と keep2468safe"), NOON);
    let backup = back_up(&store, &by_person(&store, NOON + 1), None).unwrap();
    restore(&store, Source::Id(empty.id), NOON + 2);
    stop_redacting(&root, "redact:committed", &by_person(&store, NOON + 3));
    let refused = redact_as(&store, &by_person(&store, NOON + 4), "2468", None);
    assert_eq!(refused, Err(ChangeError::Unconfirmed { count: 1 }));
    restore(&store, Source::Id(backup.id), NOON + 5);
    let own = summary(&store, project);
    assert!(!own.contains(SECRET));
    assert_eq!(holding(&root), [""; 0]);
}

/// 送り直しは、消した後に書いた文章を、控えからも消さない
#[test]
fn wmh_10_27_a_resend_keeps_what_was_written_later() {
    let dir = TempDir::new("redact-01c");
    let root = made(&dir, "root");
    let store = store(&root, Duration::from_millis(300));
    write(&store, &format!("鍵 {SECRET}"), NOON);
    let reader = raw(&root);
    reader
        .execute_batch("BEGIN; SELECT count(*) FROM texts;")
        .unwrap();
    let request = by_person(&store, NOON + 1);
    assert!(redact_as(&store, &request, SECRET, None).unwrap().pending);
    let later = write(&store, &format!("後から書いた {SECRET}"), NOON + 2);
    let backup = back_up(&store, &by_person(&store, NOON + 3), None).unwrap();
    reader.execute_batch("COMMIT").unwrap();
    assert!(summary(&store, later).contains(SECRET));
    let conn = Connection::open(folder(&root).join(&backup.place)).unwrap();
    let sql = "SELECT count(*) FROM texts WHERE body = ?1";
    let own = format!("後から書いた {SECRET}");
    let left: i64 = conn.query_row(sql, [own], |row| row.get(0)).unwrap();
    assert_eq!(left, 1, "控えの、後から書いた文章が変わった");
}

// ---- 一時的に開けない控えを飛ばす ----

#[test]
fn wmh_27_a_locked_backup_is_pending() {
    let dir = TempDir::new("redact-02a");
    let root = made(&dir, "root");
    let store = patient(&root);
    write(&store, &format!("鍵 {SECRET}"), NOON);
    let backup = back_up(&store, &by_person(&store, NOON), None).unwrap();
    let held = lock(&root, &backup);
    let done = redact(&store, SECRET, NOON + 1);
    drop(held);
    change_at(&store, NOON + 2);
    assert_eq!(holding(&root), [""; 0], "次の操作でも片付かない");
    assert!(done.pending);
}

/// 飛ばした控えの文章が、次の別の消去で「もう消した」回数になり、秘密が残ったまま、戻すと読める
#[test]
fn wmh_27_37_a_skipped_backup_does_not_bring_it_back() {
    let dir = TempDir::new("redact-02b");
    let root = made(&dir, "root");
    let store = patient(&root);
    let empty = back_up(&store, &by_person(&store, NOON), None).unwrap();
    let project = write(&store, &format!("鍵 {SECRET} と other-secret-55"), NOON);
    let [one, two] = [1, 2].map(|no| back_up(&store, &by_person(&store, NOON + no), None).unwrap());
    restore(&store, Source::Id(empty.id), NOON + 3);
    let held = lock(&root, &two);
    redact(&store, SECRET, NOON + 4);
    drop(held);
    assert!(!redact(&store, "other-secret-55", NOON + 5).pending);
    let _ = one;
    restore(&store, Source::Id(two.id), NOON + 6);
    let own = summary(&store, project);
    assert!(!own.contains(SECRET));
}

/// 対象で消すときも、控えに残っていれば「ない」とは答えない
#[test]
fn wmh_27_a_target_left_in_a_backup_is_not_none() {
    let dir = TempDir::new("redact-02c");
    let root = made(&dir, "root");
    let store = patient(&root);
    let id = artifact(&store, SECRET, NOON);
    let backup = back_up(&store, &by_person(&store, NOON), None).unwrap();
    let held = lock(&root, &backup);
    let done = target(&store, &by_person(&store, NOON + 1), id.into(), 1, "誤り").unwrap();
    assert!(done.erased && done.pending);
    drop(held);
    let again = target(&store, &by_person(&store, NOON + 2), id.into(), 1, "誤り").unwrap();
    assert!(again.pending || holding(&root).is_empty());
}

/// 記録にない、読めない控えも、知らせずに飛ばさない
#[test]
fn wmh_27_an_unreadable_backup_without_a_note_is_told() {
    let dir = TempDir::new("redact-02d");
    let root = made(&dir, "root");
    let store = patient(&root);
    write(&store, &format!("鍵 {SECRET}"), NOON);
    let backup = back_up(&store, &by_person(&store, NOON), None).unwrap();
    let file = folder(&root).join(&backup.place);
    let mut bytes = fs::read(&file).unwrap();
    bytes[..100].fill(7);
    fs::write(&file, bytes).unwrap();
    fs::remove_file(backups(&root).join("notes.jsonl")).unwrap();
    let done = redact(&store, SECRET, NOON + 1);
    assert!(done.pending || !done.outside.is_empty());
}

// ---- 記録に書けていない消去の、片付けの続き ----

#[test]
fn wmh_27_37_an_unnoted_redaction_is_finished_in_backups() {
    let dir = TempDir::new("redact-03");
    let root = made(&dir, "root");
    let store = patient(&root);
    let empty = back_up(&store, &by_person(&store, NOON), None).unwrap();
    let project = write(&store, &format!("鍵 {SECRET}"), NOON);
    let backup = back_up(&store, &by_person(&store, NOON + 1), None).unwrap();
    restore(&store, Source::Id(empty.id), NOON + 2);
    let record = backups(&root).join("notes.jsonl");
    crate::tests::backup::read_only(&record, true);
    stop_redacting(&root, "redact:committed", &by_person(&store, NOON + 3));
    crate::tests::backup::read_only(&record, false);
    change_at(&store, NOON + 4);
    change_at(&store, NOON + 5);
    let left = holding(&root);
    restore(&store, Source::Id(backup.id), NOON + 6);
    assert_eq!(left, [""; 0]);
    // 消した後の本文を覚えているので、残りは消えない
    assert_eq!(summary(&store, project), format!("鍵 {ERASED}"));
}

// ---- 控えから戻した後の、同じ操作の送り直し ----

#[test]
fn wmh_10_27_a_resend_after_a_restore_erases_nothing_new() {
    let dir = TempDir::new("redact-04");
    let root = made(&dir, "root");
    let store = patient(&root);
    write(&store, &format!("鍵 {SECRET}"), NOON);
    let backup = back_up(&store, &by_person(&store, NOON + 1), None).unwrap();
    let request = by_person(&store, NOON + 2);
    redact_as(&store, &request, SECRET, None).unwrap();
    restore(&store, Source::Id(backup.id), NOON + 3);
    // 消す操作の記録は引き継ぐので、送り直しには、最初の返事を返す
    let again = redact_as(&store, &request, SECRET, None).unwrap();
    assert!(again.erased && again.found.len() == 1);
    let later = write(&store, &format!("消した後に書いた {SECRET}"), NOON + 4);
    let refused = redact_as(&store, &request, SECRET, None);
    assert_eq!(refused, Err(ChangeError::OpMismatch));
    assert!(
        summary(&store, later).contains(SECRET),
        "後から書いた文章が消えた"
    );
}

// ---- 漏れ ----

/// エージェントには、対象があるかも分からない
#[test]
fn wmh_17_an_agent_does_not_learn_of_a_target() {
    let dir = TempDir::new("redact-05a");
    let root = made(&dir, "root");
    let store = patient(&root);
    let agent = ActorId(
        applied(run(&store, &by_person(&store, NOON), &add_agent())).items[0]
            .obj
            .id,
    );
    let id = artifact(&store, "docs/a.md", NOON);
    let close = Op::Visibility(See {
        targets: vec![(id.into(), None)],
        ai: Some(Ai::new(Permission::Deny, [].into())),
        external: None,
        linked: None,
        reason: None,
    });
    applied(run(&store, &by_person(&store, NOON), &close));
    let by = Request {
        at: Time(NOON),
        ..request(agent)
    };
    let there = target(&store, &by, id.into(), 1, "誤り").unwrap_err();
    let none = target(&store, &by, ArtifactId(Fresh.next()).into(), 1, "誤り").unwrap_err();
    assert_eq!(there, none);
}

/// 読む相手に送れない対象の文章があることは、断る理由にも、一覧にも表れない
#[test]
fn wmh_17_hidden_words_are_not_told() {
    let dir = TempDir::new("redact-05b");
    let root = made(&dir, "root");
    let store = patient(&root);
    let other = person(&store);
    let project = write(&store, &format!("鍵 {SECRET}"), NOON);
    let close = Op::Visibility(See {
        targets: vec![(project.into(), None)],
        ai: Some(Ai::new(Permission::Deny, [].into())),
        external: None,
        linked: None,
        reason: None,
    });
    applied(run(&store, &by_person(&store, NOON), &close));
    let look = |by, words: &str| {
        let words = &Words::new(words).unwrap();
        let mut own = request(by);
        own.given.reader_arg = Some(Reader::AnyAi);
        store.look_to_redact(&own, &What::Words { words, count: None })
    };
    // 一文字ずつ延ばして試せば、送れない文章の中身まで分かる
    let [there, none] = [&SECRET[..5], "どこにもない"].map(|own| look(other, own));
    let own = look(admin(&store), SECRET);
    assert_eq!(there.is_err(), none.is_err());
    assert!(own.is_err() || own.unwrap().found.is_empty());
}

// ---- 参照の種類と、参照の相手の列 ----

/// 参照の種類の所に秘密があっても、残さない
#[test]
fn wmh_27_a_secret_scheme_is_erased() {
    let dir = TempDir::new("redact-06a");
    let root = made(&dir, "root");
    let store = patient(&root);
    let words = "hunterpassphrasezz";
    let own = TaskAdd {
        title: "架空の題".into(),
        fields: TaskFields {
            inputs: Some(vec![Ref::parse(&format!("{words}:memo")).unwrap()]),
            ..TaskFields::default()
        },
        ..TaskAdd::default()
    };
    applied(run(&store, &by_person(&store, NOON), &Op::TaskAdd(own)));
    let done = redact(&store, words, NOON + 1);
    assert!(done.pending || done.elsewhere || with(&root, words).is_empty());
}

/// コミットの番号に見える秘密は、文章でない列に入る。あるのに「ない」とは答えない
#[test]
fn wmh_27_a_secret_in_a_target_column_is_told() {
    let dir = TempDir::new("redact-06b");
    let root = made(&dir, "root");
    let store = patient(&root);
    let words = "deadbeefcafe0123456789abcdef0123456789ab";
    let own = TaskAdd {
        title: "架空の題".into(),
        fields: TaskFields {
            inputs: Some(vec![Ref::parse(&format!("git:9f1c2d3@{words}")).unwrap()]),
            ..TaskFields::default()
        },
        ..TaskAdd::default()
    };
    applied(run(&store, &by_person(&store, NOON), &Op::TaskAdd(own)));
    let done = redact(&store, words, NOON + 1);
    assert!(done.erased || done.pending || done.elsewhere);
}

// ---- 更新番号 ----

#[test]
fn wmh_11_27_a_redacted_object_gets_a_new_revision() {
    let dir = TempDir::new("redact-07");
    let root = made(&dir, "root");
    let store = patient(&root);
    let project = write(&store, &format!("鍵 {SECRET}"), NOON);
    let rev = || {
        view(&store, |view| match view.object(project.into()).unwrap() {
            Some(Object::Project(own)) => own.now.rev,
            other => panic!("{other:?}"),
        })
    };
    let before: Rev = rev();
    redact(&store, SECRET, NOON + 1);
    // 消す前に読んだ番号のまま、変えられる
    let edit = ProjectEdit {
        expect: Some(before),
        ..edit_title(project, "別の題")
    };
    let passed = run(&store, &by_person(&store, NOON + 2), &Op::ProjectEdit(edit)).is_ok();
    assert!(!passed);
}

// ---- 前の版の題 ----

#[test]
fn wmh_27_every_version_that_had_the_title_is_told() {
    let dir = TempDir::new("redact-08");
    let root = made(&dir, "root");
    let store = patient(&root);
    let add = DocAdd {
        title: format!("題 {SECRET}"),
        body: "一".into(),
        ..DocAdd::default()
    };
    let made = applied(run(&store, &by_person(&store, NOON), &Op::DocAdd(add)));
    let revise = DocRevise {
        doc: DocId(made.items[0].obj.id),
        expect: Some(made.items[0].rev),
        title: Some("直した題".into()),
        body: Some("二".into()),
        summary: None,
        projects: None,
        state: None,
        replaced_by: None,
        note: None,
        derived_from: vec![],
    };
    applied(run(
        &store,
        &by_person(&store, NOON),
        &Op::DocRevise(revise),
    ));
    let done = redact(&store, SECRET, NOON + 1);
    let versions: Vec<_> = done.found.iter().map(|own| own.version).collect();
    assert!(
        versions.contains(&Ver::new(1)),
        "題を使っていた第1版が出ない"
    );
}

// ---- 対象で消すときの理由 ----

#[test]
fn wmh_27_a_reason_does_not_keep_the_target() {
    let dir = TempDir::new("redact-09");
    let root = made(&dir, "root");
    let store = patient(&root);
    let id = artifact(&store, SECRET, NOON);
    let reason = format!("{SECRET} を誤って書いた");
    let done = target(&store, &by_person(&store, NOON + 1), id.into(), 1, &reason);
    assert!(done.is_err() || holding(&root).is_empty());
}

// ---- 時計の戻り ----

#[test]
fn wmh_10_27_a_resend_tells_the_same_places_after_the_clock_went_back() {
    let dir = TempDir::new("redact-11");
    let root = made(&dir, "root");
    let store = patient(&root);
    write(&store, &format!("鍵 {SECRET}"), NOON);
    let to = dir.join("to");
    fs::create_dir(&to).unwrap();
    back_up(&store, &by_person(&store, NOON + 1000), to.to_str()).unwrap();
    let request = by_person(&store, NOON);
    let done = redact_as(&store, &request, SECRET, None).unwrap();
    // 消した後に写したものには、消した文字列は入っていない。時計が戻っていても、分かる
    back_up(&store, &by_person(&store, NOON - 1000), to.to_str()).unwrap();
    let again = redact_as(&store, &request, SECRET, None).unwrap();
    assert_eq!(done.outside, again.outside);
}

// ---- 控えにだけある、プロバイダの名前 ----

#[test]
fn wmh_27_a_provider_only_in_a_backup_is_told() {
    let dir = TempDir::new("redact-12");
    let root = made(&dir, "root");
    let store = patient(&root);
    let empty = back_up(&store, &by_person(&store, NOON), None).unwrap();
    let project = write(&store, "要点", NOON);
    let words = "k3y-name-9-zz";
    let op = Op::Visibility(See {
        targets: vec![(project.into(), None)],
        ai: Some(Ai::new(
            Permission::Allow,
            [(Provider::parse(words).unwrap(), Permission::Deny)].into(),
        )),
        external: None,
        linked: None,
        reason: None,
    });
    applied(run(&store, &by_person(&store, NOON), &op));
    back_up(&store, &by_person(&store, NOON + 1), None).unwrap();
    restore(&store, Source::Id(empty.id), NOON + 2);
    let done = redact(&store, words, NOON + 3);
    assert!(done.elsewhere || done.pending || with(&root, words).is_empty());
}

// ---- 見つけにくい残り ----

/// 同じ長さの文章を書き、溢れたページの境が、本文の何バイト目に来るかを調べる
fn page_edge(root: &Path, store: &Store, long: usize) -> usize {
    let own: String = (0..long / 8).map(|no| format!("{no:07}.")).collect();
    write(store, &own, NOON);
    raw(root)
        .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))
        .unwrap();
    let bytes = fs::read(db(root)).unwrap();
    let parted = (100..long / 8).find(|no| {
        let own = format!("{no:07}.");
        !bytes.windows(8).any(|at| at == own.as_bytes())
    });
    parted.unwrap() * 8
}

/// ページをまたいだ残りも、「ない」と答える前に消す
#[test]
fn wmh_27_leftovers_across_pages_are_found() {
    let dir = TempDir::new("redact-14");
    let root = made(&dir, "root");
    let store = patient(&root);
    let long = 16_000;
    let edge = page_edge(&root, &store, long);
    let from = edge - 8;
    let own = format!(
        "{}{SECRET}{}",
        "a".repeat(from),
        "b".repeat(long - from - SECRET.len())
    );
    // 幾つか書く。一つだけだと、空いたページが、すぐに使い回される
    for _ in 0..8 {
        write(&store, &own, NOON);
    }
    {
        // 先に、ほかの道具で書き換えてある。隙間を上書きしない設定では、前の写しが残る
        let conn = raw(&root);
        conn.pragma_update(None, "secure_delete", 0).unwrap();
        let sql = "UPDATE texts SET body = '自分で直した', erasures = erasures + 1
                   WHERE instr(body, ?1)";
        assert_eq!(conn.execute(sql, [SECRET]).unwrap(), 8);
        conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))
            .unwrap();
    }
    assert!(
        with(&root, SECRET).is_empty() && !holding(&root).is_empty(),
        "場面が作れていない"
    );
    let request = by_person(&store, NOON + 1);
    let done = redact_as(&store, &request, SECRET, None).unwrap();
    assert!(done.pending || holding(&root).is_empty());
}

/// 濁点を分けた形で書いた同じ文字
#[test]
fn wmh_27_another_form_of_the_same_letters() {
    let dir = TempDir::new("redact-15");
    let root = made(&dir, "root");
    let store = patient(&root);
    let (one, other) = (
        "がぎぐげご合言葉",
        "か\u{3099}き\u{3099}く\u{3099}け\u{3099}こ\u{3099}合言葉",
    );
    write(&store, other, NOON);
    let done = redact(&store, one, NOON + 1);
    assert!(done.erased || done.pending);
}

// ---- 照合値と一時ファイル ----

/// 秘密を入力に含むほかの操作の、入力の照合値
#[test]
fn wmh_27_no_digest_of_the_words_is_left() {
    let dir = TempDir::new("redact-16");
    let root = made(&dir, "root");
    let store = patient(&root);
    let project = write(&store, "前の要点", NOON);
    let titled = |summary: &str| {
        Op::ProjectEdit(ProjectEdit {
            title: Some("暗証 4821".into()),
            summary: Some(summary.into()),
            ..edit_title(project, "")
        })
    };
    applied(run(&store, &by_person(&store, NOON), &titled("一")));
    // 題は前と同じなので、文章は足さない。入力の照合値には入る
    let second = by_person(&store, NOON);
    applied(run(&store, &second, &titled("二")));
    redact_as(&store, &by_person(&store, NOON + 1), "暗証 4821", None).unwrap();
    let sql = "SELECT input IS NULL FROM requests WHERE op_id = ?1";
    let gone: bool = raw(&root)
        .query_row(sql, [second.op.0.to_string()], |row| row.get(0))
        .unwrap();
    assert!(gone, "消した文字列を含む入力の照合値が残っている");
}

/// 確定した直後に止まり、控えから戻しても、途中で作る控えの隙間にも残らない
#[test]
fn wmh_27_backups_made_before_packing_hold_nothing() {
    let dir = TempDir::new("redact-24");
    let root = made(&dir, "root");
    let store = patient(&root);
    let empty = back_up(&store, &by_person(&store, NOON), None).unwrap();
    for no in 0..150 {
        write(
            &store,
            &format!(
                "{}{SECRET}{}",
                "a".repeat(no * 7),
                "b".repeat((no * 37) % 900)
            ),
            NOON,
        );
    }
    stop_redacting(&root, "redact:committed", &by_person(&store, NOON + 1));
    restore(&store, Source::Id(empty.id), NOON + 2);
    assert_eq!(holding(&root), [""; 0]);
}

/// 消している間に、一時ファイルへ本文を書かない
#[test]
fn wmh_27_nothing_spills_to_temporary_files() {
    let dir = TempDir::new("redact-13");
    let root = made(&dir, "root");
    let store = patient(&root);
    let long = "架空の文章。".repeat(20_000);
    for _ in 0..12 {
        write(&store, &format!("{long}{SECRET}{long}"), NOON);
    }
    back_up(&store, &by_person(&store, NOON), None).unwrap();
    // ほかのプロセスのものと混ざらないよう、子のプロセスだけの場所にする
    let temporary = dir.join("temporary");
    fs::create_dir(&temporary).unwrap();
    for point in [
        "redact:written",
        "redact:committed",
        "redact:copied",
        "redact:packed",
    ] {
        let request = by_person(&store, NOON + 1);
        let task = task_of(&request, SECRET);
        let mut child = Process::start_in(&root, Some(point), &task, Some(&temporary));
        child.wait_for(REACHED);
        assert_eq!(files_in(&temporary), [""; 0].map(PathBuf::from), "{point}");
        child.kill();
    }
}

// ---- 片付けが残っている間に来る操作 ----

/// 前の消去が片付かないうちに、次の操作が来る。前の秘密は、控えにだけあったものも含めて、どこにも残らず、
/// 戻しても現れない。ほかの文字は、一つも変わらない
#[test]
fn wmh_27_37_whatever_comes_next_does_not_mix() {
    let points = [
        "redact:committed",
        "redact:copied",
        "redact:checked",
        "redact:placed",
        "redact:packed",
    ];
    let nexts = [
        "erase", "refused", "change", "resend", "back up", "restore", "broken", "old",
    ];
    for point in points.into_iter().chain(["locked"]) {
        std::thread::scope(|scope| {
            for next in nexts {
                scope.spawn(move || mixed(point, next));
            }
        });
    }
}

const OTHER: &str = "Wd5+eN8jQa1-Tf6Gu";

fn mixed(point: &str, next: &str) {
    let at = format!("{point} {next}");
    let dir = TempDir::new("redact-mixed");
    let root = made(&dir, "root");
    let store = patient(&root);
    let empty = back_up(&store, &by_person(&store, NOON), None).unwrap();
    let both = format!("前 {SECRET} 中 {OTHER} 後 2468");
    let only = write(&store, &both, NOON);
    let one = back_up(&store, &by_person(&store, NOON + 1), None).unwrap();
    // `only` は、控えにだけ残る
    restore(&store, Source::Id(empty.id), NOON + 2);
    let live = write(&store, &both, NOON + 3);
    let old = fs::read(db(&root)).unwrap();
    let two = back_up(&store, &by_person(&store, NOON + 4), None).unwrap();

    let request = by_person(&store, NOON + 5);
    let held = (point == "locked").then(|| lock(&root, &two));
    match &held {
        Some(_) => assert!(
            redact_as(&store, &request, SECRET, None).unwrap().pending,
            "{at}"
        ),
        None => stop_redacting(&root, point, &request),
    }
    assert!(erasing(&root), "{at}");
    drop(held);

    let person = again(&request, NOON + 6);
    let mut other = OTHER;
    match next {
        "erase" => {
            let done = redact_as(&store, &person, OTHER, None).unwrap();
            assert!(done.erased && !done.pending, "{at}");
            other = ERASED;
        }
        "refused" => {
            let refused = redact_as(&store, &person, "2468", None);
            assert!(
                matches!(refused, Err(ChangeError::Unconfirmed { .. })),
                "{at} {refused:?}"
            );
        }
        "change" => change_at(&store, NOON + 6),
        "resend" => {
            let done = redact_as(&store, &request, SECRET, None).unwrap();
            assert!(done.erased && !done.pending, "{at}");
        }
        "back up" => drop(back_up(&store, &person, None).unwrap()),
        "restore" => restore(&store, Source::Id(one.id), NOON + 6),
        "broken" | "old" => {
            // 表も失う。記録から決めるので、控えにだけあった文章は、全体が消える
            let _ = fs::remove_file(wal(&root));
            let bytes = if next == "old" {
                old
            } else {
                b"broken".to_vec()
            };
            fs::write(db(&root), bytes).unwrap();
            let input = Input::new("backup restore", &json!("two"));
            let done = store.restore(&person, &input, Source::Id(two.id), false);
            assert!(done.unwrap().is_some(), "{at}");
        }
        other => panic!("{other}"),
    }
    assert_eq!(holding(&root), [""; 0], "{at}");
    assert!(!erasing(&root), "{at}");
    let lost = ["broken", "old"].contains(&next);
    let kept = format!("前 {ERASED} 中 {other} 後 2468");
    for (from, project) in [(&two, live), (&one, only)] {
        restore(&store, Source::Id(from.id), NOON + 7);
        let own = summary(&store, project);
        match lost {
            true => assert!(own == kept || own == ERASED, "{at} {own}"),
            false => assert_eq!(own, kept, "{at}"),
        }
    }
    assert_eq!(holding(&root), [""; 0], "{at}");
}

/// DBが読めずに記録を失った後でも、同じ操作の送り直しは、後から書いた文章を消さない
#[test]
fn wmh_10_27_a_resend_after_a_broken_database_erases_nothing_new() {
    let dir = TempDir::new("redact-04-broken");
    let root = made(&dir, "root");
    let store = patient(&root);
    write(&store, &format!("鍵 {SECRET}"), NOON);
    let backup = back_up(&store, &by_person(&store, NOON + 1), None).unwrap();
    let request = by_person(&store, NOON + 2);
    redact_as(&store, &request, SECRET, None).unwrap();
    let _ = fs::remove_file(wal(&root));
    fs::write(db(&root), "壊れた").unwrap();
    let input = Input::new("backup restore", &json!("架空"));
    let by = again(&request, NOON + 3);
    let done = store.restore(&by, &input, Source::Id(backup.id), false);
    assert!(done.unwrap().is_some());
    let later = write(&store, &format!("消した後に書いた {SECRET}"), NOON + 4);
    let refused = redact_as(&store, &request, SECRET, None);
    assert_eq!(refused, Err(ChangeError::OpMismatch));
    assert!(summary(&store, later).contains(SECRET));
}

/// 直せずに残っている控えから戻しても、消した所だけが消え、残りは変わらない
#[test]
fn wmh_27_37_a_backup_not_yet_rewritten_can_be_restored() {
    let dir = TempDir::new("redact-held");
    let root = made(&dir, "root");
    let store = patient(&root);
    let empty = back_up(&store, &by_person(&store, NOON), None).unwrap();
    let project = write(&store, &format!("鍵 {SECRET} 後"), NOON);
    let backup = back_up(&store, &by_person(&store, NOON + 1), None).unwrap();
    restore(&store, Source::Id(empty.id), NOON + 2);
    // 読んでいるだけでも、Windowsでは入れ替えられない
    let held = Connection::open(folder(&root).join(&backup.place)).unwrap();
    held.execute_batch("BEGIN; SELECT count(*) FROM texts;")
        .unwrap();
    let done = redact(&store, SECRET, NOON + 3);
    assert_eq!(done.pending, cfg!(windows));
    restore(&store, Source::Id(backup.id), NOON + 4);
    assert_eq!(summary(&store, project), format!("鍵 {ERASED} 後"));
    drop(held);
    change_at(&store, NOON + 5);
    assert_eq!(holding(&root), [""; 0]);
}

/// 開けるのに、中が壊れていて直せない控えは、場所を示す。残っているのに、済んだとだけは言わない
#[test]
fn wmh_27_a_backup_broken_inside_is_told() {
    let dir = TempDir::new("redact-inside");
    let root = made(&dir, "root");
    let store = patient(&root);
    write(&store, &format!("鍵 {SECRET}"), NOON);
    let backup = back_up(&store, &by_person(&store, NOON), None).unwrap();
    let file = folder(&root).join(&backup.place);
    let whole = fs::read(&file).unwrap();
    // 文章は読めるのに、検査には通らないページを探す
    let harmed = (1..whole.len() / 4096).find(|page| {
        let mut bytes = whole.clone();
        bytes[page * 4096..(page + 1) * 4096].fill(0);
        fs::write(&file, bytes).unwrap();
        let Ok(conn) = crate::backup::open(&file) else {
            return false;
        };
        let reads = crate::backup::describe(&conn, String::new()).is_ok() && {
            let sql = "SELECT count(*) FROM texts JOIN acts USING (op_id)
                       WHERE instr(body, ?1) AND of_id || by_actor || erasures <> ''";
            conn.query_row(sql, [SECRET], |row| row.get::<_, i64>(0)) == Ok(1)
        };
        reads && !crate::backup::look(&conn).is_ok_and(|own| own.is_empty())
    });
    assert!(harmed.is_some());
    let done = redact(&store, SECRET, NOON + 1);
    assert!(done.erased);
    let told = done.outside.iter().any(|own| own.place == backup.place);
    assert!(done.pending || told, "{done:?}");
    assert!(told, "{done:?}");
}

/// 使った更新番号が、控えの場所に書いた上限を超える前に、上限を伸ばす（WMH-36）
#[test]
fn wmh_27_36_the_limit_is_raised_before_the_revision() {
    let dir = TempDir::new("redact-limit");
    let root = made(&dir, "root");
    let store = patient(&root);
    let project = write(&store, &format!("鍵 {SECRET}"), NOON);
    let sql = "UPDATE projects SET rev = 1000 WHERE id = ?1";
    raw(&root).execute(sql, [project.0.to_string()]).unwrap();
    redact(&store, SECRET, NOON + 1);
    let all = notes::read(&folder(&root)).unwrap().bodies();
    let limits = all.iter().filter_map(|own| own["top"].as_u64());
    assert_eq!(limits.max(), Some(2000));
}

/// 記録に書けていない分にだけある、プロバイダの名前も見る
#[test]
fn wmh_27_a_provider_only_in_unsaid_is_told() {
    let dir = TempDir::new("redact-unsaid");
    let root = made(&dir, "root");
    let store = patient(&root);
    let words = "k3y-name-9-zz";
    let line = json!({"kind": "shut", "obj": "wmh:project/x", "external": "public", "at": 1,
                      "ai": {"all": "allow", "except": {words: "deny"}}});
    let sql = "INSERT INTO unsaid(body) VALUES (?1)";
    raw(&root).execute(sql, [line.to_string()]).unwrap();
    let request = by_person(&store, NOON);
    let own = &Words::new(words).unwrap();
    let what = What::Words {
        words: own,
        count: None,
    };
    assert!(store.look_to_redact(&request, &what).unwrap().elsewhere);
    // 次の操作で、控えの後の記録に書かれる
    change_at(&store, NOON);
    let done = redact(&store, words, NOON + 1);
    assert!(done.elsewhere && !done.erased);
}

/// 使用中で見られない控えがあれば、一覧が空でも「ない」とは答えない
#[test]
fn wmh_27_a_backup_that_cannot_be_seen_is_pending() {
    let dir = TempDir::new("redact-unseen");
    let root = made(&dir, "root");
    let store = patient(&root);
    let empty = back_up(&store, &by_person(&store, NOON), None).unwrap();
    write(&store, &format!("鍵 {SECRET}"), NOON);
    let backup = back_up(&store, &by_person(&store, NOON + 1), None).unwrap();
    restore(&store, Source::Id(empty.id), NOON + 2);
    // 戻す前の控えにも入っているので、置いておくのは一つだけにする
    for (own, _) in super::super::backup::items(&store) {
        if ![empty.id, backup.id].contains(&own.id) {
            fs::remove_file(folder(&root).join(&own.place)).unwrap();
        }
    }
    let held = lock(&root, &backup);
    let done = redact(&store, SECRET, NOON + 3);
    assert!(done.found.is_empty() && done.pending);
    let words = &Words::new(SECRET).unwrap();
    let what = What::Words { words, count: None };
    let looked = store.look_to_redact(&by_person(&store, NOON + 3), &what);
    assert!(looked.unwrap().pending);
    drop(held);
    // もう一度行えば、見つけて消す
    let done = redact(&store, SECRET, NOON + 4);
    assert!(done.erased && !done.pending);
    assert_eq!(holding(&root), [""; 0]);
}

/// 消した後に、前の控えのファイルが置き直されても、次に消す操作が直す。文字列でも、対象でも
#[test]
fn wmh_27_an_old_backup_put_back_is_rewritten() {
    for by_target in [false, true] {
        let dir = TempDir::new("redact-put-back");
        let root = made(&dir, "root");
        let store = patient(&root);
        let id = artifact(&store, SECRET, NOON);
        let backup = back_up(&store, &by_person(&store, NOON), None).unwrap();
        let file = folder(&root).join(&backup.place);
        let bytes = fs::read(&file).unwrap();
        assert!(!redact(&store, SECRET, NOON + 1).pending);
        fs::write(&file, bytes).unwrap();
        let request = by_person(&store, NOON + 2);
        let done = match by_target {
            true => target(&store, &request, id.into(), 1, "誤り"),
            false => redact_as(&store, &request, "どこにもない文字列", None),
        };
        assert!(!done.unwrap().pending);
        assert_eq!(holding(&root), [""; 0]);
    }
}

/// 控えにだけある、参照の相手の番号も見る
#[test]
fn wmh_27_a_target_only_in_a_backup_is_told() {
    let dir = TempDir::new("redact-backup-target");
    let root = made(&dir, "root");
    let store = patient(&root);
    let empty = back_up(&store, &by_person(&store, NOON), None).unwrap();
    let words = "deadbeefcafe0123456789abcdef0123456789ab";
    let own = TaskAdd {
        title: "架空の題".into(),
        fields: TaskFields {
            inputs: Some(vec![Ref::parse(&format!("git:9f1c2d3@{words}")).unwrap()]),
            ..TaskFields::default()
        },
        ..TaskAdd::default()
    };
    applied(run(&store, &by_person(&store, NOON), &Op::TaskAdd(own)));
    back_up(&store, &by_person(&store, NOON + 1), None).unwrap();
    restore(&store, Source::Id(empty.id), NOON + 2);
    assert!(redact(&store, words, NOON + 3).elsewhere);
}

/// 片付けが残っている間に作った控えに、直す文章の表を写さない。表の本文には、まだ消していない別の秘密がある
#[test]
fn wmh_27_a_backup_made_meanwhile_has_no_table() {
    let dir = TempDir::new("redact-table");
    let root = made(&dir, "root");
    let store = patient(&root);
    write(&store, &format!("前 {SECRET} 中 {OTHER}"), NOON);
    let one = back_up(&store, &by_person(&store, NOON), None).unwrap();
    let held = lock(&root, &one);
    assert!(redact(&store, SECRET, NOON + 1).pending);
    back_up(&store, &by_person(&store, NOON + 2), None).unwrap();
    drop(held);
    assert!(!redact(&store, OTHER, NOON + 3).pending);
    assert_eq!(with(&root, OTHER), [""; 0]);
    assert_eq!(holding(&root), [""; 0]);
}
