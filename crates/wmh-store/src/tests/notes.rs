//! 控えの後の記録と、使ってよい番号の上限の試験（WMH-36、37）。

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;
use wmh_rules::ids::{ProjectId, Rev, Ulid};
use wmh_rules::{
    Ai, Audience, External, Op, Permission, ProjectAdd, Provider, Request, View, Visibility,
};

use super::change::{
    add_agent, add_project, admin, applied, dump, edit_title, input, project_of, request, resend,
    run, view,
};
use super::*;
use crate::notes::{lines, newly_shut};
use crate::{Done, Reply};
use wmh_rules::change::WarningCode;
use wmh_rules::rows::Object;

const NAMES: [&str; 3] = ["codex", "claude", "other"];

fn file(root: &Path) -> PathBuf {
    folder(root).join("backups").join("notes.jsonl")
}

/// 行の、前の照合値、照合値、中身
type Own = (String, String, Value);

fn read(bytes: &[u8]) -> Vec<Own> {
    let own = |text: &str| text.to_owned();
    let all = lines(bytes, 0).into_iter();
    all.map(|line| {
        let body = serde_json::from_str(line.body).unwrap();
        (own(line.prev), own(line.sum), body)
    })
    .collect()
}

fn notes(root: &Path) -> Vec<Own> {
    read(&fs::read(file(root)).unwrap())
}

/// 種類と、上限か対象と禁じたプロバイダ
fn told(root: &Path) -> Vec<String> {
    let short = |(.., own): Own| match own["kind"].as_str().unwrap() {
        "limit" => format!("limit {}", own["top"]),
        "shut" => {
            let except = own["ai"]["except"].as_object().unwrap();
            let names = except.iter().map(|(name, own)| format!("{name}={own}"));
            let names = names.collect::<Vec<_>>().join(",").replace('"', "");
            let (all, external) = (&own["ai"]["all"], &own["external"]);
            format!("shut {all} {names} {external}").replace('"', "")
        }
        other => panic!("{other}"),
    };
    notes(root).into_iter().map(short).collect()
}

/// 前の行が、もうない。初めの行のほかにあれば、間の記録が失われている
fn breaks(all: &[Own]) -> usize {
    let mut seen = BTreeSet::new();
    let mut count = 0;
    for (prev, sum, _) in all {
        count += usize::from(!seen.contains(prev));
        seen.insert(sum.clone());
    }
    count
}

fn memory(root: &Path) -> (String, i64) {
    let read = "SELECT sum, top FROM notes";
    let conn = raw(root);
    conn.query_row(read, [], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
}

fn unsaid(root: &Path) -> i64 {
    let count = "SELECT count(*) FROM unsaid";
    raw(root).query_row(count, [], |row| row.get(0)).unwrap()
}

/// `denied` のほかには送ってよい値
fn ai(denied: &[&str]) -> Ai {
    let own = |name: &&str| (Provider::parse(name).unwrap(), Permission::Deny);
    Ai::new(Permission::Allow, denied.iter().map(own).collect())
}

fn turn(store: &Store, project: ProjectId, denied: &[&str]) -> Result<Reply, ChangeError> {
    let (request, op) = turning(store, project, denied);
    run(store, &request, &op).map(|done| applied(Ok(done)))
}

fn turning(store: &Store, project: ProjectId, denied: &[&str]) -> (Request, Op) {
    let op = Op::Visibility(Visibility {
        targets: vec![(project.into(), None)],
        ai: Some(ai(denied)),
        external: None,
        linked: Some(false),
        reason: None,
    });
    (by_person(store), op)
}

/// 送れない対象も扱えるように、人が読む
fn by_person(store: &Store) -> Request {
    let mut own = request(admin(store));
    own.given.reader_arg = Some(wmh_rules::Reader::Human);
    own
}

fn new_project(store: &Store) -> ProjectId {
    let add = Op::ProjectAdd(add_project("架空の題"));
    project_of(&applied(run(store, &request(admin(store)), &add)))
}

fn set_rev(root: &Path, project: ProjectId, rev: u32) {
    let sql = "UPDATE projects SET rev = ?1 WHERE id = ?2";
    let done = raw(root).execute(sql, (rev, project.0.to_string()));
    assert_eq!(done, Ok(1));
}

fn rename(store: &Store, project: ProjectId) -> Result<Done, ChangeError> {
    let title = Fresh.next().to_string();
    let edit = Op::ProjectEdit(edit_title(project, &title));
    run(store, &by_person(store), &edit)
}

fn audience(store: &Store, project: ProjectId) -> (Audience, Rev) {
    match view(store, |view| view.object(project.into())) {
        Ok(Some(Object::Project(own))) => (own.now.audience, own.now.rev),
        other => panic!("{other:?}"),
    }
}

/// 記録を書けなくする。同じ名前のフォルダを置く
fn block(root: &Path) -> PathBuf {
    let kept = folder(root).join("kept");
    fs::rename(file(root), &kept).unwrap();
    fs::create_dir(file(root)).unwrap();
    kept
}

fn unblock(root: &Path, kept: &Path) {
    fs::remove_dir(file(root)).unwrap();
    fs::rename(kept, file(root)).unwrap();
}

fn warned(reply: &Reply) -> bool {
    let mut all = reply.warnings.iter();
    all.any(|own| own.code == WarningCode::BackupNoteFailed && own.obj.is_none())
}

/// 子のプロセスで、番号の上限を超え、厳しくもする変更をする
pub fn child(store: &Store, project: &str) {
    let project = ProjectId(Ulid::parse(project).unwrap());
    println!("result={:?}", turn(store, project, &["codex"]).is_ok());
}

/// 書くのは、要るときだけで、文章は入れない。初めに、最初の上限を書く
#[test]
fn notes_are_written_only_when_needed() {
    let dir = TempDir::new("notes");
    let root = made(&dir, "root");
    let store = patient(&root);
    assert_eq!(told(&root), ["limit 1000"]);
    let project = new_project(&store);
    applied(rename(&store, project));
    applied(run(&store, &request(admin(&store)), &add_agent()));
    assert_eq!(told(&root).len(), 1);
    turn(&store, project, &["codex"]).unwrap();
    let text = fs::read(file(&root)).unwrap();
    assert!(text.is_ascii() && text.ends_with(b"\n"));
    let all = notes(&root);
    assert_eq!((all.len(), breaks(&all)), (2, 1));
    assert_eq!(all[1].2["obj"], format!("wmh:project/{}", project.0));
    // 断られた操作は、何も書かない
    let mut edit = edit_title(project, "次");
    edit.expect = Some(Rev(99));
    let refused = run(&store, &request(admin(&store)), &Op::ProjectEdit(edit));
    assert!(matches!(refused, Err(ChangeError::Refused(_))));
    assert_eq!(fs::read(file(&root)).unwrap(), text);
}

/// WMH-37。記録するのは、前からある対象が、新しく送れなくなった分だけ。緩めたことは書かない。元にした
/// 記録に伝わった分は、対象ごとに書く
#[test]
fn wmh_37_only_what_was_newly_shut_is_noted() {
    let dir = TempDir::new("shut");
    let root = made(&dir, "root");
    let store = patient(&root);
    let project = new_project(&store);
    // 作るときの値は書かない
    let made = ProjectAdd {
        ai: Some(ai(&["claude"])),
        ..add_project("架空の題")
    };
    applied(run(&store, &request(admin(&store)), &Op::ProjectAdd(made)));
    assert_eq!(told(&root).len(), 1);
    let user = ProjectAdd {
        derived_from: vec![wmh_rules::Origin {
            to: wmh_rules::refs::Ref::Wmh(project.into(), None, None),
            audience: None,
        }],
        ..add_project("架空の題")
    };
    applied(run(&store, &request(admin(&store)), &Op::ProjectAdd(user)));

    for denied in [&["codex"][..], &["codex", "claude"], &[], &["claude"]] {
        turn(&store, project, denied).unwrap();
    }
    let shut = |name| format!("shut allow {name}=deny public");
    let [codex, claude] = ["codex", "claude"].map(shut);
    // 元の対象と、伝わった対象。最後は、緩めなかった方では、前から送れない
    let expected = ["limit 1000", &codex, &codex, &claude, &claude, &claude];
    assert_eq!(told(&root), expected);
}

/// WMH-37。新しく送れなくなった分は、どの値の組でも、変わる前に送れて、変わった後に送れないもの
#[test]
fn wmh_37_newly_shut_is_exact_for_every_pair() {
    let mut all = Vec::new();
    for bits in 0..8 {
        let own = |at: usize| match bits >> at & 1 {
            0 => Permission::Allow,
            _ => Permission::Deny,
        };
        // 三つ目は、名前を挙げないプロバイダ
        let named = [0, 1].map(|at| (Provider::parse(NAMES[at]).unwrap(), own(at)));
        for external in External::ALL {
            let ai = Ai::new(own(2), named.clone().into());
            let external = *external;
            all.push(Audience { ai, external });
        }
    }
    let open = |own: &Audience| {
        NAMES.map(|name| own.readable(&wmh_rules::Reader::Ai(Provider::parse(name).unwrap())))
    };
    for before in &all {
        for after in &all {
            let own = newly_shut(before, after);
            let (was, is) = (open(before), open(after));
            let expected = [0, 1, 2].map(|at| !(was[at] && !is[at]));
            let external = match after.external < before.external {
                true => after.external,
                false => External::Public,
            };
            let nothing = expected == [true; 3] && external == External::Public;
            assert_eq!(own.is_none(), nothing, "{before:?} {after:?}");
            if let Some(own) = own {
                let found = (open(&own), own.external);
                assert_eq!(found, (expected, external), "{before:?} {after:?}");
            }
        }
    }
}

/// WMH-36。上限を超える番号を使う前に、1000ずつ先の上限を書く。書けなければ、使わずに断る
#[test]
fn wmh_36_the_limit_is_extended_before_it_is_passed() {
    let dir = TempDir::new("limit");
    let root = made(&dir, "root");
    let store = patient(&root);
    let project = new_project(&store);
    set_rev(&root, project, 999);
    applied(rename(&store, project));
    assert_eq!(told(&root), ["limit 1000"]);

    let before = dump(&store);
    let kept = block(&root);
    match rename(&store, project) {
        Err(ChangeError::Store(StoreError::Unavailable(why))) => assert!(why.contains("上限")),
        other => panic!("{other:?}"),
    }
    assert_eq!(dump(&store), before);
    // 上限までの番号なら使える
    applied(run(&store, &request(admin(&store)), &add_agent()));
    unblock(&root, &kept);
    applied(rename(&store, project));
    assert_eq!(audience(&store, project).1, Rev(1001));
    assert_eq!(told(&root), ["limit 1000", "limit 2000"]);
    set_rev(&root, project, 5000);
    applied(rename(&store, project));
    assert_eq!(told(&root)[2..], ["limit 6000"]);
    assert_eq!(memory(&root).1, 6000);
}

/// WMH-37。厳しくしたことを書けなくても、操作は止めずに知らせる。足りない分は、次の操作で足す
#[test]
fn wmh_37_an_unwritten_note_is_added_later() {
    let dir = TempDir::new("unsaid");
    let root = made(&dir, "root");
    let store = patient(&root);
    let [one, two] = [0; 2].map(|_| new_project(&store));
    let kept = block(&root);
    let (request, op) = turning(&store, one, &["codex"]);
    let first = applied(run(&store, &request, &op));
    assert!(warned(&first));
    assert_eq!(audience(&store, one).0.ai, ai(&["codex"]));
    // 送り直しにも、同じ知らせを返す
    let again = resend(&store, &request, &input(&op));
    assert_eq!(again, Ok(Done::Replayed(first)));
    assert!(warned(&turn(&store, two, &["claude"]).unwrap()));
    assert_eq!(unsaid(&root), 2);
    // 足りない分がある間は、ほかの操作でも知らせる
    assert!(warned(&applied(rename(&store, one))));
    assert_eq!(unsaid(&root), 2);

    unblock(&root, &kept);
    assert_eq!(told(&root).len(), 1);
    assert!(!warned(&applied(rename(&store, one))));
    let expected = ["codex", "claude"].map(|name| format!("shut allow {name}=deny public"));
    assert_eq!(told(&root)[1..], expected);
    assert_eq!((unsaid(&root), breaks(&notes(&root))), (0, 1));
    applied(rename(&store, one));
    assert_eq!(told(&root).len(), 3);
}

/// WMH-36、37。書く、届いたことを確かめる、確定する、の間のどこで止まっても、DBにある番号と不可は、
/// 記録にもある。やり直せて、前の行も失わない
#[test]
fn wmh_36_37_notes_are_on_disk_before_the_change() {
    let dir = TempDir::new("note-stop");
    let after = ["change:applied", "change:committed"];
    std::thread::scope(|scope| {
        for point in stop::NOTE.into_iter().chain(after) {
            let root = made(&dir, &point.replace(':', "-"));
            scope.spawn(move || stop_while_noting(&root, point));
        }
    });
}

fn stop_while_noting(root: &Path, point: &str) {
    let store = patient(root);
    let project = new_project(&store);
    set_rev(root, project, 1000);
    let before = dump(&store);
    let mut child = Process::start(root, Some(point), &format!("shut {}", project.0));
    child.wait_for(REACHED);
    child.kill();

    let done = point == "change:committed";
    assert_eq!(dump(&store) == before, !done, "{point}");
    let own = ["limit 1000", "limit 2000", "shut allow codex=deny public"];
    let count = if point == "note:opened" { 1 } else { 3 };
    assert_eq!(told(root), own[..count], "{point}");
    let (audience, rev) = audience(&store, project);
    assert_eq!((audience.ai == ai(&["codex"]), rev.0 > 1000), (done, done));

    // もう一度行う。書いて確定しなかった行は、残っていてよい
    let reply = turn(&store, project, &["codex", "claude"]).unwrap();
    assert!(!warned(&reply));
    let all = notes(root);
    assert_eq!(breaks(&all), 1, "{point}");
    assert_eq!(memory(root), (all.last().unwrap().1.clone(), 2000));
}

/// `init` の途中で止まっても、やり直せる。上限は、DBが見えるより前に書いてある
#[test]
fn wmh_36_init_notes_the_limit_before_the_database_is_seen() {
    for point in stop::NOTE {
        let dir = TempDir::new("note-init");
        let root = dir.join("root");
        let mut child = Process::init(&root, Some(point));
        child.wait_for(REACHED);
        child.kill();
        let store = patient(&root);
        assert_eq!(store.generation(), Err(StoreError::Missing), "{point}");
        assert_eq!(init(&store, GENERATION), Ok(()), "{point}");
        let all = notes(&root);
        assert_eq!(breaks(&all), 1, "{point}");
        assert_eq!(memory(&root), (all.last().unwrap().1.clone(), 1000));
    }
    // 書けなければ、DBも作らない
    let dir = TempDir::new("note-init-blocked");
    let root = dir.join("root");
    fs::create_dir_all(file(&root)).unwrap();
    assert!(init(&patient(&root), GENERATION).is_err_and(|own| unavailable(&own)));
    assert_eq!(patient(&root).generation(), Err(StoreError::Missing));
}

/// 最後の行がどこで切れていても、前の行はすべて読め、次の行は、切れた行の後に書く
#[test]
fn a_torn_line_hides_no_other_line() {
    let dir = TempDir::new("torn");
    let root = made(&dir, "root");
    let store = patient(&root);
    let project = new_project(&store);
    turn(&store, project, &["codex"]).unwrap();
    let (whole, database) = (fs::read(file(&root)).unwrap(), fs::read(db(&root)).unwrap());
    let kept = notes(&root);
    // 確定しなかった操作の行として、同じ形の行を足す
    turn(&store, project, &["codex", "claude"]).unwrap();
    let longer = fs::read(file(&root)).unwrap();
    for end in (whole.len()..longer.len())
        .step_by(7)
        .chain([longer.len() - 1])
    {
        fs::write(file(&root), &longer[..end]).unwrap();
        assert_eq!(notes(&root), kept, "{end}");
        fs::write(db(&root), &database).unwrap();
        turn(&store, project, &["codex", "other"]).unwrap();
        let all = notes(&root);
        assert_eq!(all[..2], kept, "{end}");
        assert_eq!(all.last().unwrap().2["ai"]["except"]["other"], "deny");
        assert_eq!(
            (breaks(&all), memory(&root).0),
            (1, all.last().unwrap().1.clone())
        );
    }
}

/// 途中の行が壊れても、ほかの行は読め、失われた行があることが分かる
#[test]
fn a_broken_line_is_noticed() {
    let dir = TempDir::new("broken-note");
    let root = made(&dir, "root");
    let store = patient(&root);
    let project = new_project(&store);
    for denied in [
        &["codex"][..],
        &["codex", "claude"],
        &["codex", "claude", "other"],
    ] {
        turn(&store, project, denied).unwrap();
    }
    let (whole, all) = (fs::read(file(&root)).unwrap(), notes(&root));
    let at = lines(&whole, 0)[2].at as usize;
    for (wrong, count) in [(at, 2), (at + 70, 2), (at + 140, 2)] {
        let mut bytes = whole.clone();
        bytes[wrong] ^= 1;
        let left = read(&bytes);
        assert_eq!(left, [&all[..2], &all[3..]].concat());
        assert_eq!(breaks(&left), count, "{wrong}");
    }
}

/// 記録が消えた、短くなった、別に進んだ写しに替わったら、気づいて、前の行のない行から始める。今ある行は
/// 消さず、上限も戻さない
#[test]
fn a_replaced_record_is_noticed() {
    let dir = TempDir::new("replaced");
    let root = made(&dir, "root");
    let store = patient(&root);
    let project = new_project(&store);
    set_rev(&root, project, 1000);
    turn(&store, project, &["codex"]).unwrap();
    let early = fs::read(file(&root)).unwrap();

    // DBと記録を写し、別々に使う
    let other = dir.join("other");
    fs::create_dir_all(folder(&other).join("backups")).unwrap();
    fs::copy(db(&root), db(&other)).unwrap();
    fs::copy(file(&root), file(&other)).unwrap();
    for (own, name) in [(&root, "claude"), (&other, "other")] {
        turn(&patient(own), project, &["codex", name]).unwrap();
    }
    let strange = fs::read(file(&other)).unwrap();
    for (name, bytes) in [
        ("消えた", None),
        ("空になった", Some(Vec::new())),
        ("短くなった", Some(early)),
        ("別に進んだ", Some(strange)),
        ("記録でない", Some(b"x".repeat(5000))),
    ] {
        match &bytes {
            Some(bytes) => fs::write(file(&root), bytes).unwrap(),
            None => fs::remove_file(file(&root)).unwrap(),
        }
        let before = bytes.unwrap_or_default();
        applied(rename(&store, project));
        let now = fs::read(file(&root)).unwrap();
        assert!(now.starts_with(&before), "{name}");
        let (old, all) = (read(&before), notes(&root));
        assert_eq!(all.len(), old.len() + 1, "{name}");
        let last = all.last().unwrap();
        assert_eq!((&*last.0, &last.2["top"]), (&*"0".repeat(64), &2000.into()));
        assert_eq!(memory(&root), (last.1.clone(), 2000), "{name}");
        // その後は、ふつうに続く
        applied(rename(&store, project));
        assert_eq!(notes(&root).len(), all.len(), "{name}");
    }
}

/// 失われた後に作り直した行は、時刻も上限も同じでも、前の行と同じにならない
#[test]
fn a_new_beginning_is_never_the_old_one() {
    let dir = TempDir::new("again");
    let (mut sums, mut places) = (BTreeSet::new(), BTreeSet::new());
    let root = made(&dir, "root");
    let store = patient(&root);
    for _ in 0..3 {
        fs::remove_file(file(&root)).unwrap();
        applied(run(&store, &request(admin(&store)), &add_agent()));
        let (_, sum, body) = notes(&root).remove(0);
        assert!(sums.insert(sum));
        places.insert(body["place"].to_string());
    }
    assert_eq!(places.len(), 1);
}

/// 場所が変わったら、番号を使う前に、今の場所の上限を書く。パスは残さない
#[test]
fn wmh_36_the_limit_names_its_place() {
    let dir = TempDir::new("moved");
    let root = made(&dir, "root");
    let project = new_project(&patient(&root));
    let moved = dir.join("moved");
    fs::rename(&root, &moved).unwrap();
    let store = patient(&moved);
    for _ in 0..2 {
        applied(rename(&store, project));
        let all = notes(&moved);
        assert_eq!(
            (told(&moved), breaks(&all)),
            (vec!["limit 1000".into(); 2], 1)
        );
        assert_ne!(all[0].2["place"], all[1].2["place"]);
    }
    let text = fs::read_to_string(file(&moved)).unwrap();
    assert!(!text.contains("moved") && !text.contains("underworld"));
}

/// DBだけがなくなって作り直しても、前の記録を消さずに続ける。前の控えから戻すときに要る
#[test]
fn a_new_database_goes_on_with_the_record() {
    let dir = TempDir::new("renewed");
    let root = made(&dir, "root");
    let store = patient(&root);
    let project = new_project(&store);
    turn(&store, project, &["codex"]).unwrap();
    let before = fs::read(file(&root)).unwrap();
    fs::remove_file(db(&root)).unwrap();
    init(&store, OTHER_GENERATION).unwrap();
    assert!(fs::read(file(&root)).unwrap().starts_with(&before));
    let all = notes(&root);
    assert_eq!((all.len(), breaks(&all)), (3, 1));
}

/// WMH-36、37。どの時点のDBの写しからでも、それが覚えている行より後の記録で、使った番号の上限と、
/// 今の不可を取り戻せる
#[test]
fn wmh_36_37_any_copy_can_be_brought_forward() {
    let dir = TempDir::new("forward");
    let root = made(&dir, "root");
    let store = patient(&root);
    let project = new_project(&store);
    let states = [
        &[][..],
        &["codex"],
        &["claude"],
        &["claude", "other"],
        &["other"],
    ];
    let mut copies: Vec<(String, Audience)> = Vec::new();
    for (at, denied) in states.into_iter().enumerate() {
        turn(&store, project, denied).unwrap();
        set_rev(&root, project, 700 * (at as u32 + 1));
        applied(rename(&store, project));
        copies.push((memory(&root).0, audience(&store, project).0));
    }
    let (now, rev) = audience(&store, project);
    let all = notes(&root);
    for (seen, old) in copies {
        let at = all.iter().position(|own| own.1 == seen).unwrap();
        let mut closed: BTreeMap<_, bool> = NAMES.map(|name| (name, shuts(&old, name))).into();
        for (.., own) in &all[at + 1..] {
            for (name, own) in own["ai"]["except"].as_object().into_iter().flatten() {
                *closed.get_mut(&**name).unwrap() |= own == "deny";
            }
        }
        for name in NAMES {
            assert!(!shuts(&now, name) || closed[name], "{name}");
        }
        let limits = all.iter().filter_map(|own| own.2["top"].as_u64());
        assert!(limits.max().unwrap() >= rev.0.into());
    }
}

fn shuts(own: &Audience, name: &str) -> bool {
    !own.readable(&wmh_rules::Reader::Ai(Provider::parse(name).unwrap()))
}
