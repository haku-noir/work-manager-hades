//! 何も当たらなかった消去の送り直しと、控えから戻した後の、消したことの知らせの試験。

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;
use wmh_rules::ids::Ver;

use super::again::*;
use super::*;

/// 消したという変化。操作、対象、版、項目
type Told = (OpId, Obj, Option<Ver>, String);

/// 初めから終わりまでの変化のうち、消したもの
fn told(store: &Store) -> Vec<Told> {
    let all = view(store, |view| {
        let from = Position {
            seq: 0,
            ..view.position().unwrap()
        };
        let kinds = [EventKind::Redacted];
        view.changes(from, Some(&kinds), 100_000).unwrap().items
    });
    let all = all.into_iter().map(|own| {
        let field = own.event.field.unwrap().name().to_owned();
        (own.act.op, own.event.obj, own.event.version, field)
    });
    all.collect()
}

/// 返事の一覧から、出るはずの変化
fn wanted(op: OpId, own: &Redacted) -> Vec<Told> {
    let all = own.found.iter();
    all.map(|own| (op, own.obj, own.version, own.field.clone()))
        .collect()
}

fn same(mut got: Vec<Told>, mut wanted: Vec<Told>, what: &str) {
    got.sort();
    wanted.sort();
    assert_eq!(got, wanted, "{what}");
}

fn break_db(root: &Path) {
    let _ = fs::remove_file(wal(root));
    fs::write(db(root), "壊れた").unwrap();
}

/// 人が読む履歴。操作、した人、時刻、理由
fn reasons(store: &Store, obj: impl Into<Obj>) -> Vec<(OpId, ActorId, Time, Option<String>)> {
    view(store, |view| {
        let all = view.history(obj.into(), None, 1000).unwrap().items;
        let all = all
            .into_iter()
            .filter(|own| own.event.kind == EventKind::Redacted);
        let all = all.map(|own| {
            let reason = own.event.reason;
            let reason = reason.map(|id| view.text(id).unwrap().unwrap().body);
            (own.act.op, own.act.by, own.act.at, reason)
        });
        all.collect()
    })
}

/// 済んだ消去ごとの、出るはずの変化。無作為の列で、いつも確かめる
#[derive(Default)]
pub struct Expected(BTreeMap<OpId, Vec<Told>>);

impl Expected {
    pub fn add(&mut self, op: OpId, own: &Redacted) {
        self.0.insert(op, wanted(op, own));
    }

    /// 途中で止まって返事を受け取れなかった消去も、DBの記録から足す
    pub fn learn(&mut self, store: &Store) {
        let all = view(store, |view| {
            crate::erasures::known(Some(view.0), &[]).unwrap()
        });
        for own in all.into_iter().filter(|own| own.is_redaction()) {
            let op = OpId(Ulid::parse(&own.op).unwrap());
            let marks = own.marks().unwrap().into_iter();
            let all = marks.map(|own| (op, own.obj, own.version, own.field));
            self.0.insert(op, all.collect());
        }
    }

    /// 今のDBを失う。控えの後の記録にまだ書けていなかった分は、分からなくなってよい（12章）
    pub fn lose_db(&mut self, root: &Path) {
        let lines = notes::whole(&folder(root)).unwrap().bodies();
        let noted = |op: &OpId| {
            let is = |own: &&Value| own["kind"] == "erased" && own["op"] == op.0.to_string();
            lines.iter().any(|own| is(&own))
        };
        self.0.retain(|op, _| noted(op));
    }

    /// 変化を最後まで読めば、消した版のすべてを、一つずつ知れる
    pub fn check(&self, store: &Store) -> Result<(), String> {
        let all = told(store);
        let each: BTreeSet<&Told> = all.iter().collect();
        if each.len() != all.len() {
            return Err(format!("重なった変化 {all:?}"));
        }
        let mut wanted = self.0.values().flatten();
        match wanted.find(|own| !each.contains(own)) {
            Some(own) => Err(format!("出ない変化 {own:?}")),
            None => Ok(()),
        }
    }

    pub fn len(&self) -> usize {
        self.0.values().map(Vec::len).sum()
    }
}

// ---- 何も当たらなかった消去 ----

/// 0件の消去も、操作IDを覚える。送り直しで、後から書いた文章を消さない。`restored` が真なら、間に控えから
/// 戻し、`broken` が真なら、その前にDBが読めなくなる
fn none_is_remembered(restored: bool, broken: bool) {
    let dir = TempDir::new("redact-none");
    let root = made(&dir, "root");
    let store = patient(&root);
    let backup = back_up(&store, &by_person(&store, NOON), None).unwrap();
    let request = by_person(&store, NOON + 1);
    let first = redact_as(&store, &request, SECRET, None).unwrap();
    assert!(!first.erased && first.found.is_empty() && !first.pending);
    let person = by_person(&store, NOON);
    if broken {
        break_db(&root);
    }
    if restored {
        let input = Input::new("backup restore", &json!("架空"));
        let by = again(&person, NOON + 2);
        let done = store.restore(&by, &input, Source::Id(backup.id), false);
        assert!(done.unwrap().is_some());
    }
    // どこにもなければ、違う文字列でも、最初の返事
    for words in [SECRET, OTHER] {
        assert_eq!(
            redact_as(&store, &request, words, None),
            Ok(first.clone()),
            "{restored} {broken}"
        );
    }
    let later = write(&store, &format!("後から書いた {SECRET}"), NOON + 3);
    let refused = redact_as(&store, &request, SECRET, None);
    assert_eq!(refused, Err(ChangeError::OpMismatch), "{restored} {broken}");
    assert!(summary(&store, later).contains(SECRET));
    // 新しい操作でなら消せる
    let done = redact_as(&store, &by_person(&store, NOON + 4), SECRET, None);
    assert!(done.unwrap().erased);
}

#[test]
fn wmh_10_27_a_redaction_that_found_nothing_is_remembered() {
    none_is_remembered(false, false);
}

#[test]
fn wmh_10_27_none_is_remembered_after_a_restore() {
    none_is_remembered(true, false);
}

#[test]
fn wmh_10_27_none_is_remembered_after_a_broken_database() {
    none_is_remembered(true, true);
}

/// 当たった消去も、DBが読めずに記録を失った後に、同じ決まりで答える
#[test]
fn wmh_10_27_a_redaction_is_answered_after_a_broken_database() {
    let dir = TempDir::new("redact-answered");
    let root = made(&dir, "root");
    let store = patient(&root);
    write(&store, &format!("鍵 {SECRET}"), NOON);
    let backup = back_up(&store, &by_person(&store, NOON + 1), None).unwrap();
    let request = by_person(&store, NOON + 2);
    let first = redact_as(&store, &request, SECRET, None).unwrap();
    break_db(&root);
    let input = Input::new("backup restore", &json!("架空"));
    let by = again(&request, NOON + 3);
    let done = store.restore(&by, &input, Source::Id(backup.id), false);
    assert!(done.unwrap().is_some());
    let again = redact_as(&store, &request, SECRET, None).unwrap();
    assert_eq!((again.erased, &again.found), (true, &first.found));
    // 同じ操作IDで、ほかの操作はできない
    let input = Input::new("backup restore", &json!("架空"));
    break_db(&root);
    let by = Request {
        op: request.op,
        ..by
    };
    let refused = store.restore(&by, &input, Source::Id(backup.id), false);
    assert_eq!(refused, Err(ChangeError::OpMismatch));
}

/// 一覧を見るだけなら、操作IDを覚えない
#[test]
fn wmh_10_27_looking_is_not_remembered() {
    let dir = TempDir::new("redact-look-op");
    let root = made(&dir, "root");
    let store = patient(&root);
    let request = by_person(&store, NOON);
    let words = &Words::new(SECRET).unwrap();
    let look = store.look_to_redact(&request, &What::Words { words, count: None });
    assert!(look.unwrap().found.is_empty());
    write(&store, &format!("鍵 {SECRET}"), NOON + 1);
    assert!(redact_as(&store, &request, SECRET, None).unwrap().erased);
}

// ---- 控えから戻した後の知らせ ----

/// 控えの後に消したことは、控えのファイルが直してあっても、元の操作のまま、続きに一つずつ出る。何度戻しても
/// 重ならない
#[test]
fn wmh_27_37_a_restore_tells_what_was_erased_after_it() {
    let dir = TempDir::new("told-again");
    let root = made(&dir, "root");
    let store = patient(&root);
    let project = write(&store, &format!("前 {SECRET} 中 {OTHER} 後"), NOON);
    let old = by_person(&store, NOON + 1);
    let before = redact_as(&store, &old, OTHER, None).unwrap();
    let backup = back_up(&store, &by_person(&store, NOON + 2), None).unwrap();
    let request = by_person(&store, NOON + 3);
    let done = redact_as(&store, &request, SECRET, None).unwrap();
    let all = [wanted(old.op, &before), wanted(request.op, &done)].concat();
    assert_eq!(all.len(), 2);
    let known = reasons(&store, project);
    same(told(&store), all.clone(), "消した後");
    for time in 4..7 {
        restore(&store, Source::Id(backup.id), NOON + time);
        same(told(&store), all.clone(), "戻した後");
        assert_eq!(reasons(&store, project), known);
        assert_eq!(told(&store)[1].0, request.op, "続きに出る");
    }
    // 戻した後の控えには、もう入っている
    let later = back_up(&store, &by_person(&store, NOON + 7), None).unwrap();
    restore(&store, Source::Id(later.id), NOON + 8);
    same(told(&store), all.clone(), "戻した後の控えから");
    restore(&store, Source::Id(backup.id), NOON + 9);
    same(told(&store), all, "初めの控えから、もう一度");
}

/// 今のDBが読めなければ、控えの後の記録から出す。理由のほかは同じ
#[test]
fn wmh_27_37_a_broken_database_still_tells_what_was_erased() {
    let dir = TempDir::new("told-broken");
    let root = made(&dir, "root");
    let store = patient(&root);
    let project = write(&store, &format!("鍵 {SECRET}"), NOON);
    let backup = back_up(&store, &by_person(&store, NOON + 1), None).unwrap();
    let request = by_person(&store, NOON + 2);
    let done = redact_as(&store, &request, SECRET, None).unwrap();
    let all = wanted(request.op, &done);
    let admin = admin(&store);
    for time in 3..6 {
        break_db(&root);
        let input = Input::new("backup restore", &json!(time));
        let by = again(&request, NOON + time);
        let done = store.restore(&by, &input, Source::Id(backup.id), false);
        assert!(done.unwrap().is_some());
        same(told(&store), all.clone(), "読めない所から");
        let known = (request.op, admin, Time(NOON + 2), None);
        assert_eq!(reasons(&store, project), [known]);
    }
    restore(&store, Source::Id(backup.id), NOON + 7);
    same(told(&store), all, "読めるようになった後");
}

/// 戻した内容に対象がなくても、参照だけの変化として出す。写しを持つ製品が、消せるようにする。対象のある
/// 控えに戻しても、重ならない
#[test]
fn wmh_27_37_a_lost_object_is_told_too() {
    for broken in [false, true] {
        let dir = TempDir::new("told-lost");
        let root = made(&dir, "root");
        let store = patient(&root);
        let empty = back_up(&store, &by_person(&store, NOON), None).unwrap();
        let project = write(&store, &format!("鍵 {SECRET}"), NOON);
        let whole = back_up(&store, &by_person(&store, NOON + 1), None).unwrap();
        let request = by_person(&store, NOON + 2);
        let done = redact_as(&store, &request, SECRET, None).unwrap();
        let all = wanted(request.op, &done);
        for (time, backup) in [&empty, &whole, &empty, &whole].into_iter().enumerate() {
            if broken {
                break_db(&root);
            }
            let input = Input::new("backup restore", &json!(time));
            let by = again(&request, NOON + 3 + time as u64);
            let done = store.restore(&by, &input, Source::Id(backup.id), false);
            assert!(done.unwrap().is_some());
            let there = view(&store, |view| view.object(project.into()).unwrap());
            assert_eq!(there.is_some(), backup.id == whole.id);
            same(told(&store), all.clone(), &format!("{broken} {time}"));
        }
    }
}

/// 今のDBにない対象を、控えの中から消したときも、変化に出す
#[test]
fn wmh_27_what_is_only_in_a_backup_is_told() {
    let dir = TempDir::new("told-only");
    let root = made(&dir, "root");
    let store = patient(&root);
    let empty = back_up(&store, &by_person(&store, NOON), None).unwrap();
    write(&store, &format!("鍵 {SECRET}"), NOON);
    let whole = back_up(&store, &by_person(&store, NOON + 1), None).unwrap();
    restore(&store, Source::Id(empty.id), NOON + 2);
    let request = by_person(&store, NOON + 3);
    let done = redact_as(&store, &request, SECRET, None).unwrap();
    let all = wanted(request.op, &done);
    assert_eq!(all.len(), 1);
    same(told(&store), all.clone(), "消した後");
    restore(&store, Source::Id(whole.id), NOON + 4);
    same(told(&store), all, "対象のある控えに戻した後");
}

/// 消した人が、戻した内容にいなければ、戻した人の名で残す。操作と時刻は変えない
#[test]
fn wmh_27_37_an_eraser_missing_from_the_backup() {
    let dir = TempDir::new("told-stranger");
    let root = made(&dir, "root");
    let store = patient(&root);
    let project = write(&store, &format!("鍵 {SECRET}"), NOON);
    let backup = back_up(&store, &by_person(&store, NOON + 1), None).unwrap();
    let add = Op::ActorAdd(ActorAdd {
        name: "架空の管理者".into(),
        kind: ActorKind::Person,
        admin: true,
    });
    let made = applied(run(&store, &by_person(&store, NOON + 1), &add));
    let new = ActorId(made.items[0].obj.id);
    let mut request = by_person(&store, NOON + 2);
    let first = request.given.actor_arg.replace(new).unwrap();
    let done = redact_as(&store, &request, SECRET, None).unwrap();
    assert_eq!(reasons(&store, project)[0].1, new);
    let by = Request {
        given: wmh_rules::Given {
            actor_arg: Some(first),
            ..request.given.clone()
        },
        ..again(&request, NOON + 3)
    };
    let input = Input::new("backup restore", &json!("架空"));
    let restored = store.restore(&by, &input, Source::Id(backup.id), false);
    assert!(restored.unwrap().is_some());
    same(told(&store), wanted(request.op, &done), "戻した後");
    let own = &reasons(&store, project)[0];
    assert_eq!((own.0, own.1, own.2), (request.op, first, Time(NOON + 2)));
}

/// 確定する前に止まった消去は、戻すときに当て直した操作の名で出す。次に戻しても、読めなくなっても、同じ一つ
#[test]
fn wmh_27_37_what_a_restore_erased_is_told_once() {
    let dir = TempDir::new("told-stopped");
    let root = made(&dir, "root");
    let store = patient(&root);
    let empty = back_up(&store, &by_person(&store, NOON), None).unwrap();
    let project = write(&store, &format!("鍵 {SECRET}"), NOON);
    let backup = back_up(&store, &by_person(&store, NOON + 1), None).unwrap();
    let request = by_person(&store, NOON + 2);
    stop_redacting(&root, "redact:noted", &request);
    restore(&store, Source::Id(backup.id), NOON + 3);
    assert_eq!(summary(&store, project), ERASED);
    let all = told(&store);
    assert!(all.len() == 1 && all[0].0 != request.op);
    for (time, broken) in [(4, false), (5, true), (6, false), (7, true)] {
        if broken {
            break_db(&root);
        }
        let from = [&backup, &empty][usize::from(time == 6)];
        let input = Input::new("backup restore", &json!(time));
        let by = again(&request, NOON + time);
        let done = store.restore(&by, &input, Source::Id(from.id), false);
        assert!(done.unwrap().is_some());
        same(told(&store), all.clone(), &format!("{time} {broken}"));
    }
}

/// 当て直して消した戻す操作を、DBがまた読めなくなった後に、同じ操作IDで行っても、知らせは一つのまま
#[test]
fn wmh_10_27_37_the_same_restore_done_again_is_told_once() {
    let dir = TempDir::new("told-same-op");
    let root = made(&dir, "root");
    let store = patient(&root);
    write(&store, &format!("鍵 {SECRET}"), NOON);
    let other = write(&store, &format!("鍵 {OTHER}"), NOON);
    let backup = back_up(&store, &by_person(&store, NOON + 1), None).unwrap();
    stop_redacting(&root, "redact:noted", &by_person(&store, NOON + 2));
    let request = by_person(&store, NOON + 3);
    let input = Input::new("backup restore", &json!("架空"));
    let again = || store.restore(&request, &input, Source::Id(backup.id), false);
    let first = again().unwrap().unwrap();
    let all = told(&store);
    assert!(all.len() == 1 && all[0].0 == request.op);
    assert_eq!(again().unwrap().unwrap().position, first.position);
    for _ in 0..2 {
        break_db(&root);
        assert!(again().unwrap().is_some());
        same(told(&store), all.clone(), "同じ操作でもう一度");
    }
    // 次の回に、ほかの消去も当て直した
    let stopped = by_person(&store, NOON + 6);
    stop_redacting_words(&root, "redact:noted", &stopped, OTHER);
    for _ in 0..3 {
        break_db(&root);
        assert!(again().unwrap().is_some());
        let own = told(&store);
        assert_eq!(own.len(), 2, "{own:?}");
        assert!(own.contains(&all[0]) && own.iter().any(|own| own.1 == other.into()));
    }
}

/// 直していない写しから戻して、内容を当て直したときも、元の操作の知らせだけを出す
#[test]
fn wmh_27_37_a_copy_not_rewritten_is_told_once() {
    let dir = TempDir::new("told-copy");
    let root = made(&dir, "root");
    let store = patient(&root);
    let project = write(&store, &format!("鍵 {SECRET}"), NOON);
    let to = dir.join("to");
    fs::create_dir(&to).unwrap();
    let copy = back_up(&store, &by_person(&store, NOON + 1), to.to_str()).unwrap();
    let request = by_person(&store, NOON + 2);
    let done = redact_as(&store, &request, SECRET, None).unwrap();
    for time in 3..5 {
        restore(&store, Source::Place(&copy.place), NOON + time);
        assert_eq!(summary(&store, project), format!("鍵 {ERASED}"));
        same(told(&store), wanted(request.op, &done), "写しから");
    }
}

/// DBの本体だけが古い写しに替わって、操作の記録がなくなっても、控えの後の記録で分かる
#[test]
fn wmh_10_27_a_redaction_is_known_from_the_record_alone() {
    let dir = TempDir::new("redact-old-db");
    let root = made(&dir, "root");
    let store = patient(&root);
    change_at(&store, NOON);
    let old = fs::read(db(&root)).unwrap();
    let request = by_person(&store, NOON + 1);
    let first = redact_as(&store, &request, SECRET, None).unwrap();
    let _ = fs::remove_file(wal(&root));
    fs::write(db(&root), old).unwrap();
    let later = write(&store, &format!("後から書いた {SECRET}"), NOON + 2);
    let refused = redact_as(&store, &request, SECRET, None);
    assert_eq!(refused, Err(ChangeError::OpMismatch));
    assert!(summary(&store, later).contains(SECRET));
    assert_eq!(redact_as(&store, &request, OTHER, None), Ok(first));
}

/// 記録の行には、消した文字列も、理由も、入力の照合値も入れない
#[test]
fn wmh_27_the_record_of_an_erasure_holds_no_words() {
    let dir = TempDir::new("told-record");
    let root = made(&dir, "root");
    let store = patient(&root);
    write(&store, &format!("鍵 {SECRET}"), NOON);
    let request = by_person(&store, NOON + 1);
    redact_as(&store, &request, SECRET, None).unwrap();
    let conn = raw(&root);
    let sql = "SELECT hex(input) FROM requests WHERE op_id = ?1";
    let input: String = conn
        .query_row(sql, [request.op.0.to_string()], |row| row.get(0))
        .unwrap();
    let text = fs::read_to_string(backups(&root).join("notes.jsonl")).unwrap();
    assert!(!text.contains("誤って書いた") && !text.contains(&input.to_lowercase()));
    let all = notes::read(&folder(&root)).unwrap().bodies();
    let own = all.iter().find(|own| own["kind"] == "erased").unwrap();
    let names: Vec<&String> = own.as_object().unwrap().keys().collect();
    assert_eq!(names, ["kind", "op", "reply", "who"]);
    let names: Vec<&String> = own["reply"].as_object().unwrap().keys().collect();
    assert_eq!(names, ["act", "erased"]);
}

// ---- 最初の結果が失われた消去 ----

/// 消去が確定した直後に止まり、そのDBも読めなくなって、`backup` から戻した所。返すのは、止まった消去
fn lose_result(root: &Path, store: &Store, backup: &crate::Backup, words: &str) -> Request {
    let request = by_person(store, NOON + 10);
    stop_redacting_words(root, "redact:committed", &request, words);
    break_db(root);
    restore_after(store, &request, backup, NOON + 11);
    request
}

fn restore_after(store: &Store, person: &Request, backup: &crate::Backup, time: u64) {
    let input = Input::new("backup restore", &json!(time));
    let by = again(person, time);
    let done = store.restore(&by, &input, Source::Id(backup.id), false);
    assert!(done.unwrap().is_some());
}

/// 当て直しで消えた文章の消去を送り直すと、結果が失われたことを示し、分からないものを埋めない。何度送り直しても、
/// また戻しても同じ
#[test]
fn wmh_10_27_37_a_lost_result_is_told() {
    let dir = TempDir::new("lost-result");
    let root = made(&dir, "root");
    let store = patient(&root);
    let project = write(&store, &format!("鍵 {SECRET}"), NOON);
    let to = dir.join("to");
    fs::create_dir(&to).unwrap();
    let copy = back_up(&store, &by_person(&store, NOON), to.to_str()).unwrap();
    let backup = back_up(&store, &by_person(&store, NOON + 1), None).unwrap();
    let request = lose_result(&root, &store, &backup, SECRET);
    assert_eq!(summary(&store, project), ERASED);
    // 控えの後の記録から分かる場所は、読めずに移したDBも含めて、すべて返す
    let answer = |broken: usize| {
        let mut own = redact_as(&store, &request, SECRET, None).unwrap();
        let outside = std::mem::take(&mut own.outside);
        let kinds = outside.iter().filter(|own| own.kind == OutsideKind::Broken);
        assert_eq!(kinds.count(), broken);
        let away = |own: &crate::Outside| Path::new(&own.place) == Path::new(&copy.place);
        assert!(outside.iter().any(away));
        own
    };
    let first = answer(1);
    assert!(first.lost && first.erased && first.found.is_empty());
    assert_eq!(answer(1), first);
    restore_after(&store, &request, &backup, NOON + 12);
    assert_eq!(answer(1), first);
    break_db(&root);
    restore_after(&store, &request, &backup, NOON + 13);
    assert_eq!(answer(2), first);
    // 新しい操作では、知らせは付かない
    let new = redact_as(&store, &by_person(&store, NOON + 14), SECRET, None).unwrap();
    assert!(!new.lost && !new.erased);
}

/// 対象ごと失われた文章でも同じ。その文章を消したことを、変化にも一つだけ出す
#[test]
fn wmh_27_37_a_lost_result_of_a_lost_object_is_told() {
    let dir = TempDir::new("lost-object-result");
    let root = made(&dir, "root");
    let store = patient(&root);
    let empty = back_up(&store, &by_person(&store, NOON), None).unwrap();
    let project = write(&store, &format!("鍵 {SECRET}"), NOON);
    let request = lose_result(&root, &store, &empty, SECRET);
    let all = told(&store);
    let marks: Vec<_> = all.iter().map(|own| (own.1, &*own.3)).collect();
    assert_eq!(marks, [(project.into(), "summary")]);
    let done = redact_as(&store, &request, SECRET, None).unwrap();
    // 消し終えたかは分からない
    assert!(done.lost && !done.erased && done.found.is_empty());
    for (time, broken) in [(12, false), (13, true), (14, false)] {
        if broken {
            break_db(&root);
        }
        restore_after(&store, &request, &empty, NOON + time);
        same(told(&store), all.clone(), &format!("{time}"));
    }
}

/// 記録の途中が欠けて、読める行をすべて当てるときも、戻した内容にもうある知らせを重ねない
#[test]
fn wmh_27_37_a_lost_result_is_told_once_from_a_gapped_record() {
    let dir = TempDir::new("lost-gapped");
    let root = made(&dir, "root");
    let store = patient(&root);
    let empty = back_up(&store, &by_person(&store, NOON), None).unwrap();
    write(&store, &format!("鍵 {SECRET}"), NOON);
    let request = lose_result(&root, &store, &empty, SECRET);
    let all = told(&store);
    assert_eq!(all.len(), 1);
    let [later, dropped, _] =
        [12, 13, 14].map(|time| back_up(&store, &again(&request, NOON + time), None).unwrap());
    let record = backups(&root).join("notes.jsonl");
    let text = fs::read_to_string(&record).unwrap();
    let id = dropped.id.to_string();
    let kept = text.split_inclusive('\n').filter(|own| !own.contains(&id));
    fs::write(&record, kept.collect::<String>()).unwrap();
    let input = Input::new("backup restore", &json!("架空"));
    let by = again(&request, NOON + 15);
    let done = store.restore(&by, &input, Source::Id(later.id), true);
    assert!(done.unwrap().is_some());
    same(told(&store), all, "欠けた記録");
}

/// 確定する前に止まっただけなら、送り直しで、いつもどおり消す
#[test]
fn wmh_10_27_an_unfinished_redaction_is_not_taken_for_lost() {
    let dir = TempDir::new("lost-unfinished");
    let root = made(&dir, "root");
    let store = patient(&root);
    let project = write(&store, &format!("鍵 {SECRET}"), NOON);
    let request = by_person(&store, NOON + 1);
    stop_redacting(&root, "redact:noted", &request);
    let done = redact_as(&store, &request, SECRET, None).unwrap();
    assert!(!done.lost && done.erased && done.found.len() == 1);
    assert_eq!(summary(&store, project), format!("鍵 {ERASED}"));
    // どこにもない文字列に替えて送り直しても、まだ消していないものを、消したとは言わない
    let request = by_person(&store, NOON + 2);
    write(&store, &format!("鍵 {OTHER}"), NOON + 2);
    stop_redacting_words(&root, "redact:noted", &request, OTHER);
    let done = redact_as(&store, &request, SECRET, None).unwrap();
    assert!(!done.lost && !done.erased);
}

/// 結果が失われた後に、同じ文字列を新しく書いていれば、送り直しで消さない
#[test]
fn wmh_10_27_a_lost_redaction_erases_nothing_new() {
    let dir = TempDir::new("lost-later");
    let root = made(&dir, "root");
    let store = patient(&root);
    write(&store, &format!("鍵 {SECRET}"), NOON);
    let backup = back_up(&store, &by_person(&store, NOON + 1), None).unwrap();
    let request = lose_result(&root, &store, &backup, SECRET);
    let later = write(&store, &format!("後から書いた {SECRET}"), NOON + 12);
    let refused = redact_as(&store, &request, SECRET, None);
    assert_eq!(refused, Err(ChangeError::OpMismatch));
    assert!(summary(&store, later).contains(SECRET));
}

/// 控えの中だけを直してから、DBが読めなくなっても、消したことを変化に出す
#[test]
fn wmh_27_37_an_erasure_only_backups_know_is_told() {
    let dir = TempDir::new("lost-cleaned");
    let root = made(&dir, "root");
    let store = patient(&root);
    let project = write(&store, &format!("鍵 {SECRET}"), NOON);
    let backup = back_up(&store, &by_person(&store, NOON + 1), None).unwrap();
    let request = by_person(&store, NOON + 10);
    stop_redacting(&root, "redact:committed", &request);
    // 断られる操作でも、片付けの続きは行う
    let missing = Source::Id(Ulid::parse(GENERATION).unwrap());
    let input = Input::new("backup restore", &json!("架空"));
    let by = again(&request, NOON + 10);
    assert_eq!(store.restore(&by, &input, missing, false), Ok(None));
    assert_eq!(with(&root, SECRET), [""; 0]);
    break_db(&root);
    restore_after(&store, &request, &backup, NOON + 11);
    let all = told(&store);
    assert_eq!((all.len(), all[0].1), (1, project.into()));
    assert!(redact_as(&store, &request, SECRET, None).unwrap().lost);
}

/// 0件の消去が確定した直後に止まり、DBも読めなくなっても、操作IDを覚えている
#[test]
fn wmh_10_27_none_is_remembered_even_if_stopped() {
    let dir = TempDir::new("lost-none");
    let root = made(&dir, "root");
    let store = patient(&root);
    let backup = back_up(&store, &by_person(&store, NOON), None).unwrap();
    let request = lose_result(&root, &store, &backup, SECRET);
    let later = write(&store, &format!("後から書いた {SECRET}"), NOON + 12);
    let refused = redact_as(&store, &request, SECRET, None);
    assert_eq!(refused, Err(ChangeError::OpMismatch));
    assert!(summary(&store, later).contains(SECRET));
    let done = redact_as(&store, &request, OTHER, None).unwrap();
    assert!(!done.lost && !done.erased);
}
