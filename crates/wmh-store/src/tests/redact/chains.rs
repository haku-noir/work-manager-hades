//! 控えごとの残り方と、続けて来る操作の試験。

use std::panic::{AssertUnwindSafe, catch_unwind};

use super::again::*;
use super::*;

fn copy_to(store: &Store, dir: &TempDir, name: &str, time: u64) -> String {
    let to = dir.join(name);
    fs::create_dir(&to).unwrap();
    back_up(store, &by_person(store, time), to.to_str())
        .unwrap()
        .place
}

fn break_db(root: &Path) {
    let _ = fs::remove_file(wal(root));
    fs::write(db(root), "壊れた").unwrap();
}

/// 今のDBでは全体が消えている文章が、同じ回数の控えには、別の秘密を残している
#[test]
fn wmh_27_37_a_word_left_in_a_backup_with_the_same_count_is_found() {
    for lost in [false, true] {
        let dir = TempDir::new("redact-q1");
        let root = made(&dir, "root");
        let store = patient(&root);
        let empty = back_up(&store, &by_person(&store, NOON), None).unwrap();
        write(&store, &format!("前 {SECRET} 中 {OTHER} 後"), NOON);
        let backup = back_up(&store, &by_person(&store, NOON + 1), None).unwrap();
        let copy = copy_to(&store, &dir, "to", NOON + 2);
        if !lost {
            restore(&store, Source::Id(empty.id), NOON + 3);
        }
        assert!(!redact(&store, SECRET, NOON + 4).pending);
        if lost {
            break_db(&root);
        }
        let by = Request {
            at: Time(NOON + 5),
            ..by_person_of(&store, &root, lost)
        };
        let input = Input::new("backup restore", &json!("copy"));
        store
            .restore(&by, &input, Source::Place(&copy), true)
            .unwrap()
            .unwrap();
        let done = redact(&store, OTHER, NOON + 6);
        let left = with(&root, OTHER);
        restore(&store, Source::Id(backup.id), NOON + 7);
        assert!(done.pending || left.is_empty(), "lost={lost}");
    }
}

/// DBが壊れていても使える、管理者の操作
fn by_person_of(store: &Store, root: &Path, lost: bool) -> Request {
    let by = match lost {
        false => admin(store),
        true => {
            let name = items(store)[0].0.place.clone();
            let conn = Connection::open(folder(root).join(name)).unwrap();
            let id: String = conn
                .query_row("SELECT id FROM actors WHERE admin = 1", [], |row| {
                    row.get(0)
                })
                .unwrap();
            ActorId(Ulid::parse(&id).unwrap())
        }
    };
    let mut own = request(by);
    own.given.reader_arg = Some(Reader::Human);
    own
}

/// 使用中で見られない控えがあれば、何も変えずに断り、どの控えかを示す。空けば、同じ操作IDで送り直せる
#[test]
fn wmh_27_a_backup_in_use_stops_it() {
    let dir = TempDir::new("redact-q2");
    let root = made(&dir, "root");
    let store = patient(&root);
    let empty = back_up(&store, &by_person(&store, NOON), None).unwrap();
    write(&store, &format!("控えだけ {SECRET}"), NOON);
    let only = back_up(&store, &by_person(&store, NOON + 1), None).unwrap();
    restore(&store, Source::Id(empty.id), NOON + 2);
    for (own, _) in items(&store) {
        if ![empty.id, only.id].contains(&own.id) {
            fs::remove_file(folder(&root).join(&own.place)).unwrap();
        }
    }
    write(&store, &format!("今もある {SECRET}"), NOON + 3);
    let held = lock(&root, &only);
    let request = by_person(&store, NOON + 4);
    let before = dump(&store);
    let refused = Err(ChangeError::BackupInUse(only.place.clone()));
    assert_eq!(redact_as(&store, &request, SECRET, None), refused);
    let words = &Words::new(SECRET).unwrap();
    let what = What::Words { words, count: None };
    assert_eq!(store.look_to_redact(&request, &what), refused);
    assert_eq!(dump(&store), before);
    drop(held);
    let done = redact_as(&store, &request, SECRET, None).unwrap();
    assert!(done.erased && !done.pending && done.found.len() == 2);
    assert_eq!(holding(&root), [""; 0]);
}

/// 中が壊れていて直せない控えにだけある文章も、残っていることを知らせる
#[test]
fn wmh_27_a_broken_backup_holding_it_alone_is_told() {
    broken_alone(false);
}

/// 消したことを記録に書けない間も、同じく知らせる
#[test]
fn wmh_27_37_a_broken_backup_is_told_without_the_record() {
    broken_alone(true);
}

fn broken_alone(unnoted: bool) {
    let dir = TempDir::new(&format!("redact-q3-{unnoted}"));
    let root = made(&dir, "root");
    let store = patient(&root);
    let empty = back_up(&store, &by_person(&store, NOON), None).unwrap();
    write(&store, &format!("鍵 {SECRET}"), NOON);
    let backup = back_up(&store, &by_person(&store, NOON + 1), None).unwrap();
    restore(&store, Source::Id(empty.id), NOON + 2);
    for (own, _) in items(&store) {
        if ![empty.id, backup.id].contains(&own.id) {
            fs::remove_file(folder(&root).join(&own.place)).unwrap();
        }
    }
    let file = folder(&root).join(&backup.place);
    let whole = fs::read(&file).unwrap();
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
    let request = by_person(&store, NOON + 3);
    let record = backups(&root).join("notes.jsonl");
    crate::tests::backup::read_only(&record, unnoted);
    let done = redact_as(&store, &request, SECRET, None).unwrap();
    assert!(done.erased && !done.pending && done.unnoted == unnoted);
    let told = |own: &Redacted| own.outside.iter().any(|own| own.place == backup.place);
    assert!(told(&done), "{done:?}");
    // 片付けの表は空になったが、送り直しでも示す
    let again = redact_as(&store, &request, SECRET, None);
    crate::tests::backup::read_only(&record, false);
    assert!(again.is_ok_and(|own| told(&own)));
}

/// 控えの写しだけが壊れたときは、直せないとはせずに、次の操作が続ける
#[test]
fn wmh_27_a_damaged_copy_of_a_sound_backup_is_tried_again() {
    let dir = TempDir::new("redact-damaged-copy");
    let root = made(&dir, "root");
    let store = patient(&root);
    write(&store, &format!("鍵 {SECRET}"), NOON);
    back_up(&store, &by_person(&store, NOON + 1), None).unwrap();
    let own = backups(&root);
    interrupt("redact:copied", move || {
        for entry in fs::read_dir(&own).unwrap() {
            let path = entry.unwrap().path();
            let name = path.file_name().unwrap().to_str().unwrap();
            if name.starts_with("making-") && name.ends_with(".sqlite3") {
                let conn = Connection::open(&path).unwrap();
                conn.execute("UPDATE backup_info SET objects = objects + 1", [])
                    .unwrap();
            }
        }
    });
    let done = redact(&store, SECRET, NOON + 2);
    assert!(
        done.erased && done.pending && done.outside.is_empty(),
        "{done:?}"
    );
    change_at(&store, NOON + 3);
    assert_eq!(holding(&root), [""; 0]);
}

/// 同じ操作IDで、控えの中だけにある違う文字列を渡されても、消したとは答えない
#[test]
fn wmh_10_27_another_string_only_in_a_backup_is_not_answered_as_done() {
    let dir = TempDir::new("redact-other-in-backup");
    let root = made(&dir, "root");
    let store = patient(&root);
    let empty = back_up(&store, &by_person(&store, NOON), None).unwrap();
    write(&store, &format!("鍵 {SECRET}"), NOON);
    write(&store, &format!("別の鍵 {OTHER}"), NOON);
    back_up(&store, &by_person(&store, NOON + 1), None).unwrap();
    restore(&store, Source::Id(empty.id), NOON + 2);
    let request = by_person(&store, NOON + 3);
    assert!(redact_as(&store, &request, SECRET, None).unwrap().erased);
    let refused = redact_as(&store, &request, OTHER, None);
    assert_eq!(refused, Err(ChangeError::OpMismatch));
    assert!(redact_as(&store, &request, SECRET, None).is_ok());
}

/// 確定する前に止まった消去を、ほかの操作の後に送り直しても、断らずに消す
#[test]
fn wmh_27_a_redaction_never_committed_can_be_resent_later() {
    let dir = TempDir::new("redact-q4");
    let root = made(&dir, "root");
    let store = patient(&root);
    let project = write(&store, &format!("鍵 {SECRET}"), NOON);
    let request = by_person(&store, NOON + 1);
    stop_redacting(&root, "redact:noted", &request);
    assert!(summary(&store, project).contains(SECRET));
    // 次の変更が、公開範囲を厳しくし、記録に行を足す
    let close = Op::Visibility(See {
        targets: vec![(project.into(), None)],
        ai: Some(Ai::new(Permission::Deny, [].into())),
        external: None,
        linked: None,
        reason: None,
    });
    applied(run(&store, &by_person(&store, NOON + 2), &close));
    let done = redact_as(&store, &request, SECRET, None);
    assert!(done.is_ok_and(|own| own.erased));
}

/// 何も変えなかった操作の、入力の照合値
#[test]
fn wmh_27_no_digest_is_left_by_an_edit_that_changed_nothing() {
    let dir = TempDir::new("redact-q5");
    let root = made(&dir, "root");
    let store = patient(&root);
    let project = write(&store, "要点", NOON);
    let title = "暗証 4821";
    applied(run(
        &store,
        &by_person(&store, NOON),
        &Op::ProjectEdit(edit_title(project, title)),
    ));
    let same = by_person(&store, NOON);
    applied(run(
        &store,
        &same,
        &Op::ProjectEdit(edit_title(project, title)),
    ));
    redact(&store, title, NOON + 1);
    let sql = "SELECT count(*) FROM requests WHERE op_id = ?1 AND input IS NOT NULL";
    let left: i64 = raw(&root)
        .query_row(sql, [same.op.0.to_string()], |row| row.get(0))
        .unwrap();
    assert_eq!(left, 0);
}

/// 項目の名前と本文の初めが、ファイルの中でつながって見えるだけの文字を、残りとは言わない
#[test]
fn wmh_27_a_field_name_next_to_a_body_is_not_a_leftover() {
    let dir = TempDir::new("redact-q6");
    let root = made(&dir, "root");
    let store = patient(&root);
    write(&store, "ize した文", NOON);
    let done = redact(&store, "summaryize", NOON + 1);
    assert!(!done.pending);
}

/// 種類から書いた参照を渡しても、文章でない所にあると知らせる
#[test]
fn wmh_27_a_whole_reference_is_told_as_elsewhere() {
    let dir = TempDir::new("redact-q7");
    let root = made(&dir, "root");
    let store = patient(&root);
    let words = "git:9f1c2d3@deadbeefcafe0123456789abcdef0123456789ab";
    let own = TaskAdd {
        title: "架空の題".into(),
        fields: TaskFields {
            inputs: Some(vec![Ref::parse(words).unwrap()]),
            ..TaskFields::default()
        },
        ..TaskAdd::default()
    };
    applied(run(&store, &by_person(&store, NOON), &Op::TaskAdd(own)));
    let done = redact(&store, words, NOON + 1);
    assert!(done.elsewhere && !done.pending);
}

/// 片付けた後に、消した後の本文を、DBにも新しい控えにも残さない。文章は、控えにだけあったもの
#[test]
fn wmh_27_the_table_leaves_nothing_behind() {
    let dir = TempDir::new("redact-q8");
    let root = made(&dir, "root");
    let store = patient(&root);
    let empty = back_up(&store, &by_person(&store, NOON), None).unwrap();
    let long = "架空の文章。".repeat(900);
    write(&store, &format!("{long}{SECRET}{long} {OTHER}"), NOON);
    let only = back_up(&store, &by_person(&store, NOON + 1), None).unwrap();
    restore(&store, Source::Id(empty.id), NOON + 2);
    for (own, _) in items(&store) {
        if ![empty.id, only.id].contains(&own.id) {
            fs::remove_file(folder(&root).join(&own.place)).unwrap();
        }
    }
    let held = Connection::open(folder(&root).join(&only.place)).unwrap();
    held.execute_batch("BEGIN; SELECT count(*) FROM texts;")
        .unwrap();
    assert!(redact(&store, SECRET, NOON + 3).pending);
    let to = dir.join("to");
    fs::create_dir(&to).unwrap();
    back_up(&store, &by_person(&store, NOON + 4), None).unwrap();
    back_up(&store, &by_person(&store, NOON + 4), to.to_str()).unwrap();
    let away = files_in(&to).into_iter().filter(|own| {
        let bytes = fs::read(own).unwrap();
        bytes
            .windows(OTHER.len())
            .any(|own| own == OTHER.as_bytes())
    });
    assert_eq!(away.count(), 0, "ほかの場所の控えに、表の本文が出た");
    drop(held);
    change_at(&store, NOON + 5);
    let name = only.place.trim_start_matches("backups/").to_owned();
    assert_eq!(with(&root, OTHER), [name]);
}

// ---- 続けて来る操作 ----

/// 決まった順の、使い回せる乱数
struct Roll(u64);

impl Roll {
    fn next(&mut self, below: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 20) as usize % below
    }
}

const THIRD: &str = "Yb9=uK2nZr7-Gp3Hs";
const WORDS: [&str; 3] = [SECRET, OTHER, THIRD];

/// 止まる、使用中、別の消去、送り直し、控え、写し、戻す、壊れるが、続けて来る。最後にもう一度ずつ消せば、
/// どの控えにもDBにも残らず、どれから戻しても現れない。壊れていなければ、ほかの文字は変わらない
#[test]
fn wmh_27_37_any_chain_leaves_nothing() {
    let count: u64 = std::env::var("CHAINS").map_or(24, |own| own.parse().unwrap());
    let from: u64 = std::env::var("FROM").map_or(1, |own| own.parse().unwrap());
    let bad: Vec<String> = std::thread::scope(|scope| {
        let parts = (0..8).map(|part| {
            scope.spawn(move || {
                let all = (from..from + count).filter(|no| no % 8 == part);
                all.filter_map(|no| {
                    let mut told = Vec::new();
                    let own = catch_unwind(AssertUnwindSafe(|| chain(no, &mut told)));
                    let why = match own {
                        Ok(why) => why?,
                        Err(own) => format!("止まった {:?}", own.downcast_ref::<String>()),
                    };
                    Some(format!("{no}: {told:?} → {why}"))
                })
                .collect::<Vec<_>>()
            })
        });
        let parts: Vec<_> = parts.collect();
        parts
            .into_iter()
            .flat_map(|own| own.join().unwrap())
            .collect()
    });
    let some = bad.iter().take(12).collect::<Vec<_>>();
    assert!(bad.is_empty(), "{} / {count} {some:#?}", bad.len());
}

fn chain(no: u64, told: &mut Vec<String>) -> Option<String> {
    let mut roll = Roll(no.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
    for _ in 0..8 {
        roll.next(2);
    }
    let dir = TempDir::new("chain");
    let root = made(&dir, "root");
    let store = store(&root, Duration::from_millis(400));
    let person = by_person(&store, NOON);
    let mut time = NOON;
    let mut tick = move || {
        time += 1;
        time
    };
    let text = |no: usize| format!("初め{no} {SECRET} あ {OTHER} い {THIRD} 終わり{no}");
    back_up(&store, &person, None).unwrap();
    let mut projects = vec![write(&store, &text(0), tick())];
    back_up(&store, &again(&person, tick()), None).unwrap();
    let mut copies: Vec<String> = Vec::new();
    let mut last: Option<(Request, &str)> = None;
    let mut used = [false; 3];
    let mut lost = false;
    let mut held: Vec<Connection> = Vec::new();
    let mut expected = Expected::default();
    let points = [
        "redact:noted",
        "redact:written",
        "redact:committed",
        "redact:copied",
        "redact:checked",
        "redact:placed",
        "redact:packed",
        "redact:truncated",
    ];
    for _ in 0..9 {
        let request = again(&person, tick());
        match roll.next(13) {
            0..=2 => {
                let at = roll.next(3);
                let own = redact_as(&store, &request, WORDS[at], None);
                if let Ok(own) = &own {
                    expected.add(request.op, own);
                }
                told.push(format!(
                    "消す{at}={:?}",
                    own.map(|own| (own.found.len(), own.pending))
                ));
                used[at] = true;
                last = Some((request, WORDS[at]));
            }
            3..=5 => {
                let (at, point) = (roll.next(3), points[roll.next(points.len())]);
                stop::interrupt(point, || std::panic::panic_any("止める"));
                let own = catch_unwind(AssertUnwindSafe(|| {
                    let _ = redact_as(&store, &request, WORDS[at], None);
                }));
                // 着かなかったら、頼みを外す
                stop::interrupt("read:files", || ());
                told.push(format!("止まる{at} {point} {}", own.is_err()));
                used[at] = true;
                // 確定する前に止まると、戻したときに全体が消える（12章に書いてある）
                lost |= ["redact:noted", "redact:written"].contains(&point);
                last = Some((request, WORDS[at]));
            }
            6 => {
                if let Some((request, words)) = &last {
                    let own = redact_as(&store, request, words, None);
                    told.push(format!(
                        "送り直し={:?}",
                        own.map(|own| (own.found.len(), own.pending))
                    ));
                }
            }
            7 => {
                // 消し始めた文字列は、もう書かない
                if !used.iter().any(|own| *own) {
                    projects.push(write(&store, &text(projects.len()), tick()));
                    told.push("書く".into());
                } else {
                    change_at(&store, tick());
                    told.push("変更".into());
                }
            }
            8 => {
                back_up(&store, &request, None).unwrap();
                told.push("控え".into());
            }
            9 => {
                let name = format!("to{}", copies.len());
                copies.push(copy_to(&store, &dir, &name, tick()));
                told.push("写し".into());
            }
            10 | 11 => {
                let broken = roll.next(4) == 0;
                if broken {
                    held.clear();
                    expected.lose_db(&root);
                    break_db(&root);
                    lost = true;
                }
                let input = Input::new("backup restore", &json!(request.at.0));
                let all = items(&store);
                let own = match !copies.is_empty() && roll.next(3) == 0 {
                    true => {
                        let at = roll.next(copies.len());
                        // 今のDBにない対象を、直していない写しから戻すと、全体が消える（12章の表）
                        lost |= !broken
                            && view(&store, |view| {
                                let mut all = projects.iter();
                                all.any(|own| view.object((*own).into()).unwrap().is_none())
                            });
                        told.push(format!("写し{at}から戻す 壊れた={broken}"));
                        store.restore(&request, &input, Source::Place(&copies[at]), true)
                    }
                    false => {
                        let at = roll.next(all.len());
                        told.push(format!("控え{at}から戻す 壊れた={broken}"));
                        store.restore(&request, &input, Source::Id(all[at].0.id), true)
                    }
                };
                if let Err(own) = own {
                    told.push(format!("戻せない {own:?}"));
                    if broken {
                        held.clear();
                        let id = items(&store)[0].0.id;
                        let request = again(&person, tick());
                        store
                            .restore(&request, &input, Source::Id(id), true)
                            .unwrap()
                            .unwrap();
                    }
                }
            }
            _ => {
                if held.is_empty() {
                    let all = items(&store);
                    let at = roll.next(all.len());
                    let conn = Connection::open(folder(&root).join(&all[at].0.place)).unwrap();
                    let how =
                        ["BEGIN EXCLUSIVE", "BEGIN; SELECT count(*) FROM texts;"][roll.next(2)];
                    conn.execute_batch(how).unwrap();
                    held.push(conn);
                    told.push(format!("使用中{at} {}", how.len()));
                } else {
                    held.clear();
                    told.push("放す".into());
                }
            }
        }
        if held.is_empty() {
            expected.learn(&store);
            if let Err(why) = expected.check(&store) {
                return Some(why);
            }
        }
    }
    held.clear();
    // ---- 終わりに、一つずつ消す
    for words in WORDS {
        let own = redact_as(&store, &again(&person, tick()), words, None);
        match own {
            Ok(own) if !own.pending => expected.learn(&store),
            own => return Some(format!("終わりの消去 {own:?}")),
        }
    }
    let left = || -> Vec<(usize, String)> {
        let each = WORDS.iter().enumerate().flat_map(|(no, words)| {
            let all = files_in(&folder(&root)).into_iter().filter(|own| {
                !own.components()
                    .any(|own| own.as_os_str().to_string_lossy().starts_with("broken-"))
            });
            let all = all.filter(|own| {
                let bytes = fs::read(own).unwrap();
                bytes
                    .windows(words.len())
                    .any(|own| own == words.as_bytes())
            });
            all.map(|own| (no, own.file_name().unwrap().to_string_lossy().into_owned()))
                .collect::<Vec<_>>()
        });
        each.collect()
    };
    if !left().is_empty() {
        return Some(format!("残り {:?}", left()));
    }
    if erasing(&root) {
        return Some("印が残る".into());
    }
    for (own, _) in items(&store) {
        restore_loose(&store, Source::Id(own.id), &again(&person, tick()));
        if !left().is_empty() {
            return Some(format!("戻すと残る {:?}", left()));
        }
        if let Err(why) = expected.check(&store) {
            return Some(format!("戻すと {why}"));
        }
        for (no, project) in projects.iter().enumerate() {
            let there = view(&store, |view| {
                view.object((*project).into()).unwrap().is_some()
            });
            if !there {
                continue;
            }
            let own = summary(&store, *project);
            let whole = own.contains(&format!("初め{no}")) && own.contains(&format!("終わり{no}"));
            if !whole && !lost {
                return Some(format!("消しすぎ {own}"));
            }
        }
    }
    None
}

fn restore_loose(store: &Store, from: Source, request: &Request) {
    let input = Input::new("backup restore", &json!(format!("{from:?}")));
    store.restore(request, &input, from, true).unwrap().unwrap();
}
