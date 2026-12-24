//! 書き出しの試験（WMH-41）。形は `docs/export.md`。

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Value, json};
use sha2::Digest;
use wmh_rules::ids::{ActorId, Time, Ulid};
use wmh_rules::reject::Reason;
use wmh_rules::{Provider, Reader, Request};

use super::backup::{NOON, back_up, backups, by_person, change_at, names, read_only};
use super::change::{add_agent, applied, dump, request, run};
use super::redact::{redact_as, write};
use super::*;
use crate::export::{How, KINDS, items, part_of};
use crate::schema::schema;
use crate::{Exported, Input, OutsideKind};

const SECRET: &str = "Zq7-hX2kPv9_Lm4RtW8sYc3";

fn export(store: &Store, request: &Request, to: &Path) -> Result<Exported, ChangeError> {
    let to = to.to_str().unwrap();
    let input = Input::new("export", &json!({"to": to}));
    store.export(request, &input, to).map(|(own, _)| own)
}

/// 子のプロセスで、親と同じ操作として書き出す
pub fn child(store: &Store, task: &str) {
    let all: Vec<&str> = task.splitn(3, ' ').collect();
    let request = Request {
        op: OpId(Ulid::parse(all[0]).unwrap()),
        ..by_person(store, all[1].parse().unwrap())
    };
    println!("result={:?}", export(store, &request, Path::new(all[2])));
}

fn stop_exporting(root: &Path, point: &str, request: &Request, to: &Path) {
    let task = format!("export {} {} {}", request.op.0, request.at.0, to.display());
    let mut child = Process::start(root, Some(point), &task);
    child.wait_for(REACHED);
    child.kill();
}

fn lines(path: &Path) -> Vec<Value> {
    let all = fs::read_to_string(path).unwrap();
    let all = all.lines().map(|own| serde_json::from_str(own).unwrap());
    all.collect()
}

fn told(root: &Path, kind: &str) -> usize {
    let all = crate::notes::read(&folder(root)).unwrap().bodies();
    all.iter().filter(|own| own["kind"] == kind).count()
}

/// 書き出さない表。操作の記録の照合値と返事、控えと消去の片付けのもの、見出しに書くもの
const LEFT: [&str; 8] = [
    "backup_info",
    "erasing",
    "meta",
    "notes",
    "requests",
    "troubles",
    "unpacked",
    "unsaid",
];

fn empty() -> Connection {
    let conn = Connection::open_in_memory().unwrap();
    conn.execute_batch(&schema()).unwrap();
    conn
}

fn column(conn: &Connection, sql: &str, table: &str) -> BTreeSet<String> {
    let mut all = conn.prepare(sql).unwrap();
    let all = all.query_map([table], |row| row.get(0)).unwrap();
    all.map(Result::unwrap).collect()
}

/// どの表も、どの列も、書き出すか、書き出さないと決めてある。新しい列を足したら、[`KINDS`] と
/// `docs/export.md` に載せる
#[test]
fn every_column_is_exported() {
    let conn = empty();
    let sql = "SELECT name FROM sqlite_schema WHERE type = 'table' AND name <> ?1";
    let listed = KINDS.iter().map(|(_, table, _)| *table).chain(LEFT);
    let listed: Vec<String> = listed.map(Into::into).collect();
    assert_eq!(BTreeSet::from_iter(listed.clone()), column(&conn, sql, ""));
    let names: BTreeSet<_> = KINDS.iter().map(|(name, ..)| name).collect();
    assert_eq!((names.len(), listed.len()), (KINDS.len(), KINDS.len() + 8));
    for (name, table, all) in KINDS {
        let mut taken = Vec::new();
        for own in items(all) {
            taken.push(own.column);
            match own.how {
                How::Of(kind) => taken.push(kind),
                How::Moved(text) => taken.push(text),
                _ => {}
            }
        }
        let count = taken.len();
        let taken: BTreeSet<String> = taken.into_iter().map(Into::into).collect();
        assert_eq!(taken.len(), count, "{name}");
        let sql = "SELECT name FROM pragma_table_info(?1)";
        assert_eq!(taken, column(&conn, sql, table), "{name}");
    }
}

/// `docs/export.md` の表に、種類と項目が、順に載っている。`*` は、文章のIDの項目
#[test]
fn the_document_lists_every_item() {
    let text = include_str!("../../../../docs/export.md");
    let rows = text.lines().filter_map(|own| {
        let own: Vec<&str> = own.split(" | ").collect();
        let [kind, _, all] = own[..] else { return None };
        let kind = kind.strip_prefix("| `")?.strip_suffix('`')?;
        let all = all.strip_suffix(" |")?.split(' ').map(|own| {
            let bare = own.trim_end_matches("\\*");
            (bare.trim_matches('`').to_owned(), bare != own)
        });
        Some((kind.to_owned(), all.collect::<Vec<_>>()))
    });
    let mut listed: BTreeMap<_, _> = rows.collect();
    // 初めと終わりの行の表は、別の形
    for own in ["export", "end"] {
        listed.remove(own);
    }
    let conn = empty();
    let mut wanted = BTreeMap::new();
    for (name, table, all) in KINDS {
        let sql = "SELECT \"from\" FROM pragma_foreign_key_list(?1)
                   WHERE \"table\" = 'texts' AND coalesce(\"to\", 'id') = 'id'";
        let texts = column(&conn, sql, table);
        let all = items(all).into_iter();
        let all = all.filter(|own| !matches!(own.how, How::Left | How::Moved(_)));
        let mut all: Vec<_> = all
            .map(|own| (own.name.to_owned(), texts.contains(own.column)))
            .collect();
        if *name == "event" {
            all.splice(5..5, ["from", "to"].map(|own| (own.into(), false)));
        }
        wanted.insert((*name).to_owned(), all);
    }
    assert_eq!(listed, wanted);
}

/// 見出しと終わりの行、返事、ファイルの中身が合う。送り直しには、最初の返事を返す
#[test]
fn wmh_10_41_an_export_is_whole_and_answered_once() {
    let dir = TempDir::new("export-whole");
    let root = made(&dir, "root");
    let store = patient(&root);
    change_at(&store, NOON);
    let (to, request) = (dir.join("all.jsonl"), by_person(&store, NOON + 1));
    let before = dump(&store);
    let own = export(&store, &request, &to).unwrap();
    let all = lines(&to);
    let (head, end) = (&all[0], all.last().unwrap());
    assert_eq!(
        (&head["type"], &head["format"]),
        (&json!("export"), &json!(1))
    );
    assert_eq!(head["at"], "2030-04-15T12:00:00.001Z");
    assert_eq!(own.at, head["at"].as_str().unwrap());
    assert_eq!(head["op"], request.op.0.to_string());
    assert_eq!(
        (&end["type"], &end["lines"]),
        (&json!("end"), &json!(all.len()))
    );
    // 管理者と、足したエージェント
    assert_eq!((own.objects, &head["objects"]), (2, &json!(2)));
    assert_eq!(own.bytes, fs::metadata(&to).unwrap().len());
    let sum = sha2::Sha256::digest(fs::read(&to).unwrap());
    assert_eq!(own.sha256, format!("{:x}", sum));
    assert_eq!((told(&root, "export"), told(&root, "exported")), (1, 1));
    // 変わるのは、操作の記録と、控えの後の記録で覚えている行だけ
    let after = dump(&store);
    let new = after.iter().filter(|own| !before.contains(own)).count();
    assert!(new <= 2, "{new}");

    fs::remove_file(&to).unwrap();
    assert_eq!(export(&store, &request, &to), Ok(own));
    assert!(!to.exists());
    let other = export(&store, &request, &dir.join("other.jsonl"));
    assert_eq!(other, Err(ChangeError::OpMismatch));
}

/// エージェントと、別の人の代わりには書き出せない。何も残さない
#[test]
fn wmh_41_only_a_person_exports() {
    let dir = TempDir::new("export-agent");
    let root = made(&dir, "root");
    let store = patient(&root);
    let agent = applied(run(&store, &by_person(&store, NOON), &add_agent()));
    let mut by_agent = request(ActorId(agent.items[0].obj.id));
    by_agent.given.reader_arg = Some(Reader::Ai(Provider::parse("claude").unwrap()));
    let mut for_agent = by_person(&store, NOON);
    for_agent.decided_by = Some(ActorId(agent.items[0].obj.id));
    let (to, before) = (dir.join("all.jsonl"), dump(&store));
    for request in [by_agent, for_agent] {
        let Err(ChangeError::Refused(own)) = export(&store, &request, &to) else {
            panic!("書き出せた");
        };
        assert_eq!(own.reason, Reason::NeedsPersonForAll);
    }
    assert!(!to.exists() && dump(&store) == before);
    assert_eq!(told(&root, "export"), 0);
}

/// 今あるファイルとフォルダ、ないフォルダの中、DBのフォルダの中には書かない
#[test]
fn an_export_never_overwrites() {
    let dir = TempDir::new("export-exists");
    let root = made(&dir, "root");
    let store = patient(&root);
    change_at(&store, NOON);
    let (file, place) = (dir.join("memo.jsonl"), dir.join("place"));
    fs::write(&file, "人のファイル").unwrap();
    fs::create_dir(&place).unwrap();
    let before = dump(&store);
    let try_at = |to: &Path| export(&store, &by_person(&store, NOON + 1), to);
    assert_eq!(try_at(&file), Err(ChangeError::FileExists));
    assert_eq!(try_at(&place), Err(ChangeError::FileExists));
    let inside = [folder(&root), backups(&root)].map(|own| own.join("all.jsonl"));
    for to in [&dir.join("none/all.jsonl"), &inside[0], &inside[1]] {
        let refused = try_at(to);
        let bad = matches!(refused, Err(ChangeError::Store(StoreError::Unavailable(_))));
        assert!(bad && !to.exists(), "{refused:?}");
    }
    // 書いている間に、ほかの道具が同じ名前で作った
    let (to, own) = (dir.join("all.jsonl"), dir.join("all.jsonl"));
    interrupt("export:written", move || {
        fs::write(own, "人のファイル").unwrap()
    });
    assert_eq!(try_at(&to), Err(ChangeError::FileExists));
    for own in [&file, &to] {
        assert_eq!(fs::read_to_string(own).unwrap(), "人のファイル");
    }
    assert_eq!(
        names(&dir.join("")),
        ["all.jsonl", "memo.jsonl", "place", "root"]
    );
    assert_eq!(names(&place), [""; 0]);
    assert!(dump(&store) == before);

    // 前の書き出しにも、書かない
    let own = dir.join("own.jsonl");
    try_at(&own).unwrap();
    let whole = fs::read(&own).unwrap();
    assert_eq!(try_at(&own), Err(ChangeError::FileExists));
    assert!(fs::read(&own).unwrap() == whole);
}

/// 書いたものを読み直して、壊れていれば、頼まれた名前にはしない
#[test]
fn a_damaged_export_is_not_placed() {
    let dir = TempDir::new("export-damaged");
    let root = made(&dir, "root");
    let store = patient(&root);
    change_at(&store, NOON);
    let own = dir.join("");
    interrupt("export:written", move || {
        let part = names(&own).into_iter().find(|own| own.ends_with(".part"));
        let part = own.join(part.unwrap());
        let long = fs::metadata(&part).unwrap().len();
        let part = fs::File::options().write(true).open(part).unwrap();
        part.set_len(long / 2).unwrap();
    });
    let to = dir.join("all.jsonl");
    let refused = export(&store, &by_person(&store, NOON + 1), &to);
    let bad = matches!(refused, Err(ChangeError::Store(StoreError::Unavailable(_))));
    assert!(bad, "{refused:?}");
    assert_eq!(names(&dir.join("")), ["root"]);
}

/// 書き始める前に止まった後に、人が同じ名前で置いたファイルは、空でも消さない
#[test]
fn an_empty_file_of_a_person_is_kept() {
    let dir = TempDir::new("export-empty");
    let root = made(&dir, "root");
    let store = patient(&root);
    change_at(&store, NOON);
    let (to, request) = (dir.join("all.jsonl"), by_person(&store, NOON + 1));
    stop_exporting(&root, "export:told", &request, &to);
    fs::write(&to, "").unwrap();
    back_up(&store, &by_person(&store, NOON + 2), None).unwrap();
    assert_eq!(fs::metadata(&to).unwrap().len(), 0);
    assert_eq!(export(&store, &request, &to), Err(ChangeError::FileExists));
}

/// 場所を記録できなければ、書き始めない
#[test]
fn an_export_is_recorded_before_it_is_written() {
    let dir = TempDir::new("export-unnoted");
    let root = made(&dir, "root");
    let store = patient(&root);
    change_at(&store, NOON);
    let (to, record) = (dir.join("all.jsonl"), backups(&root).join("notes.jsonl"));
    let request = by_person(&store, NOON + 1);
    read_only(&record, true);
    let refused = export(&store, &request, &to);
    read_only(&record, false);
    let bad = matches!(refused, Err(ChangeError::Store(StoreError::Unavailable(_))));
    assert!(bad, "{refused:?}");
    assert_eq!(names(&dir.join("")), ["root"]);
    assert!(export(&store, &request, &to).is_ok());
}

/// どこで止まっても、送り直せば、そろったファイルが一つだけできる。送り直さなくても、次の控えか書き出しが、
/// 書きかけを片付ける。人のファイルには触れない
#[test]
fn an_export_stopped_midway_is_finished_or_cleaned_up() {
    std::thread::scope(|scope| {
        for point in stop::EXPORT {
            for resent in [true, false] {
                scope.spawn(move || {
                    let dir = TempDir::new(&format!("export-stop-{resent}"));
                    let root = made(&dir, "root");
                    let store = patient(&root);
                    change_at(&store, NOON);
                    let place = dir.join("to");
                    fs::create_dir(&place).unwrap();
                    let to = place.join("all.jsonl");
                    let memo = part_of(&to, "memo");
                    fs::write(&memo, "人のファイル").unwrap();
                    let request = by_person(&store, NOON + 1);
                    stop_exporting(&root, point, &request, &to);
                    let done = point == "export:placed";
                    let kept = done.then(|| fs::read(&to).unwrap());
                    if resent {
                        let later = Request {
                            at: Time(NOON + 2),
                            ..request.clone()
                        };
                        let own = export(&store, &later, &to).unwrap();
                        assert_eq!(own.bytes, fs::metadata(&to).unwrap().len(), "{point}");
                        assert_eq!(lines(&to).last().unwrap()["type"], "end");
                    } else {
                        back_up(&store, &by_person(&store, NOON + 2), None).unwrap();
                    }
                    assert_eq!(to.exists(), done || resent, "{point} {resent}");
                    if let Some(kept) = kept {
                        assert!(fs::read(&to).unwrap() == kept, "{point}");
                    }
                    assert_eq!(fs::read_to_string(&memo).unwrap(), "人のファイル");
                    let count = 1 + usize::from(done || resent);
                    assert_eq!(names(&place).len(), count, "{point} {resent}");
                });
            }
        }
    });
}

/// 同じ操作が書いたものでも、途中で切れていれば、書き終えたとは答えない
#[test]
fn a_shortened_export_is_not_taken_for_whole() {
    let dir = TempDir::new("export-short");
    let root = made(&dir, "root");
    let store = patient(&root);
    change_at(&store, NOON);
    let (to, request) = (dir.join("all.jsonl"), by_person(&store, NOON + 1));
    stop_exporting(&root, "export:placed", &request, &to);
    let whole = fs::read_to_string(&to).unwrap();
    let all: Vec<&str> = whole.split_inclusive('\n').collect();
    let long = all.len();
    let bad = [
        all[..long - 1].concat(),
        [&all[..2], &all[3..]].concat().concat(),
        whole[..whole.len() - 1].to_owned(),
        String::new(),
    ];
    for own in bad {
        fs::write(&to, &own).unwrap();
        let refused = export(&store, &request, &to);
        assert_eq!(refused, Err(ChangeError::FileExists));
        assert_eq!(fs::read_to_string(&to).unwrap(), own);
    }
    fs::write(&to, whole).unwrap();
    assert!(export(&store, &request, &to).is_ok());
}

/// 消した本文は、後の書き出しに入らない。前に書き出したファイルは、消えない所として、場所と日時を示す
#[test]
fn wmh_27_exports_are_told_when_erasing() {
    let dir = TempDir::new("export-outside");
    let root = made(&dir, "root");
    let store = patient(&root);
    write(&store, &format!("鍵 {SECRET}"), NOON);
    let [first, second] = ["first", "second"].map(|own| dir.join(format!("{own}.jsonl")));
    export(&store, &by_person(&store, NOON + 1), &first).unwrap();
    let done = redact_as(&store, &by_person(&store, NOON + 2), SECRET, None).unwrap();
    let outside: Vec<_> = done.outside.iter().collect();
    let [own] = outside[..] else {
        panic!("{outside:?}");
    };
    assert_eq!((own.kind, own.at), (OutsideKind::Export, Time(NOON + 1)));
    assert_eq!(Path::new(&own.place), first);
    export(&store, &by_person(&store, NOON + 3), &second).unwrap();
    let has = |path: &Path| fs::read_to_string(path).unwrap().contains(SECRET);
    assert!(has(&first) && !has(&second));
    // 消した記録も入る
    let all = lines(&second);
    let erased = |own: &&Value| own["type"] == "event" && own["kind"] == "redacted";
    assert_eq!(all.iter().filter(erased).count(), 1);
    let texts = all.iter().filter(|own| own["type"] == "text");
    assert_eq!(texts.filter(|own| own["erasures"] == 1).count(), 1);
}

/// 書き出した場所の名前にある文字は、消せないので、知らせる
#[test]
fn wmh_27_an_export_named_with_the_word_is_told() {
    let dir = TempDir::new("export-named");
    let root = made(&dir, "root");
    let store = patient(&root);
    write(&store, &format!("鍵 {SECRET}"), NOON);
    let to = dir.join(format!("{SECRET}.jsonl"));
    export(&store, &by_person(&store, NOON + 1), &to).unwrap();
    let done = redact_as(&store, &by_person(&store, NOON + 2), SECRET, None).unwrap();
    assert!(done.elsewhere && !done.outside[0].place.contains(SECRET));
}
