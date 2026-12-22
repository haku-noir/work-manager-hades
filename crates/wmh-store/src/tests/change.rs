//! 一つの変更の試験。判断は `wmh-rules` のものを使う。

use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::types::Value as Cell;
use serde_json::json;
use wmh_rules::change::{Change, EventKind, Outcome};
use wmh_rules::ids::*;
use wmh_rules::refs::{Kind, Obj, Ref};
use wmh_rules::reject::Code;
use wmh_rules::rows::{ActorKind, Channel, Edge, Object, Row};
use wmh_rules::{
    ActorAdd, Ai, Conversation, Given, Init, Op, Origin, Permission, ProjectAdd, ProjectEdit,
    Provider, Request, TextAudience, View, decide,
};

use super::*;
use crate::{DbView, Done, Key, Reply};

/// ほかのプロセスとも重ならないID
pub struct Fresh;

impl Ids for Fresh {
    fn next(&mut self) -> Ulid {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        let time = (now.as_millis() & 0xffff_ffff_ffff) << 80;
        let process = u128::from(std::process::id()) << 32;
        Ulid::from_bits(time | process | u128::from(COUNT.fetch_add(1, Ordering::Relaxed)))
    }
}

type Changed = Result<Done, ChangeError>;

pub fn init(store: &Store, generation: &str, op: OpId) -> Changed {
    let own = Init {
        admin_name: "架空の管理者".into(),
        channel: Channel::Cli,
        at: Time(1),
        op,
        conversation: Conversation::NotGiven,
    };
    let key = Key::new(op, &json!({"admin_name": own.admin_name}));
    store.init(Ulid::parse(generation).unwrap(), &key, |view| {
        wmh_rules::init(view, &mut Fresh, &own)
    })
}

fn view<T>(store: &Store, read: impl FnOnce(&DbView) -> T) -> T {
    store
        .read_until(Instant::now() + Duration::from_secs(60), |tx| {
            Ok(read(&DbView(tx)))
        })
        .unwrap()
}

fn admin(store: &Store) -> ActorId {
    view(store, |view| view.admins().unwrap()[0])
}

/// 発端に、パスと見出しのある参照を付ける
fn request(by: ActorId) -> Request {
    Request {
        given: Given {
            actor_arg: Some(by),
            ..Given::default()
        },
        decided_by: None,
        channel: Channel::Cli,
        source: Ref::parse("git:9f1c2d3@1111aaaa:docs/架空.md#sec=見出し"),
        at: Time(2),
        op: OpId(Fresh.next()),
        conversation: Conversation::NotGiven,
    }
}

fn key(request: &Request, op: &Op) -> Key {
    Key::new(request.op, &json!({"test": format!("{op:?}")}))
}

fn run(store: &Store, request: &Request, op: &Op) -> Changed {
    store.change(&key(request, op), |view| {
        decide(view, &mut Fresh, request, op)
    })
}

/// 規則の結果に手を加えてから、保存に渡す
fn run_with(store: &Store, request: &Request, op: &Op, edit: impl FnOnce(&mut Outcome)) -> Changed {
    store.change(&key(request, op), |view| {
        let mut outcome = decide(view, &mut Fresh, request, op)?;
        edit(&mut outcome);
        Ok(outcome)
    })
}

fn applied(changed: Changed) -> Reply {
    match changed {
        Ok(Done::Applied(reply)) => reply,
        other => panic!("{other:?}"),
    }
}

fn add_agent() -> Op {
    Op::ActorAdd(ActorAdd {
        name: "架空の担当".into(),
        kind: ActorKind::Agent,
        admin: false,
    })
}

fn add_project(title: &str) -> ProjectAdd {
    ProjectAdd {
        title: title.into(),
        summary: Some("要点".into()),
        ..ProjectAdd::default()
    }
}

fn edit_title(project: ProjectId, title: &str) -> ProjectEdit {
    ProjectEdit {
        project,
        expect: None,
        title: Some(title.into()),
        summary: None,
        parent: None,
        state: None,
    }
}

fn project_of(reply: &Reply) -> ProjectId {
    ProjectId(reply.items[0].obj.id)
}

/// DBがどんな形でも、変更を試みる
pub fn attempt(store: &Store) -> Result<(), StoreError> {
    let op = OpId(Fresh.next());
    let changed = store.change(&Key::new(op, &json!({})), |view| {
        let request = request(view.admins()?[0]);
        decide(view, &mut Fresh, &Request { op, ..request }, &add_agent())
    });
    match changed {
        Ok(_) => Ok(()),
        Err(ChangeError::Store(error)) => Err(error),
        Err(other) => panic!("{other:?}"),
    }
}

/// すべての表の、すべての行
fn dump(store: &Store) -> Vec<String> {
    view(store, |DbView(conn)| {
        let mut names = conn
            .prepare("SELECT name FROM sqlite_schema WHERE type = 'table' ORDER BY name")
            .unwrap();
        let names = names.query_map([], |row| row.get(0)).unwrap();
        let names: Vec<String> = names.map(Result::unwrap).collect();
        let mut all = Vec::new();
        for name in names {
            let mut rows = conn.prepare(&format!("SELECT * FROM {name}")).unwrap();
            let count = rows.column_count();
            let rows = rows.query_map([], |row| {
                let cells = (0..count).map(|at| {
                    Ok(match row.get(at)? {
                        // 長い文章は、長さとハッシュで比べる
                        Cell::Text(long) if long.len() > 1000 => {
                            let mut hasher = DefaultHasher::new();
                            long.hash(&mut hasher);
                            Cell::Text(format!("{} {:x}", long.len(), hasher.finish()))
                        }
                        cell => cell,
                    })
                });
                cells.collect::<rusqlite::Result<Vec<_>>>()
            });
            all.extend(
                rows.unwrap()
                    .map(|row| format!("{name} {:?}", row.unwrap())),
            );
        }
        all
    })
}

fn count(store: &Store, table: &str) -> i64 {
    view(store, |view| {
        let sql = format!("SELECT count(*) FROM {table}");
        view.0.query_row(&sql, [], |row| row.get(0)).unwrap()
    })
}

/// 途中の停止の試験でする、一つの変更。題は、SQLiteのキャッシュ（約2 MB）に収まらない
fn big_change(store: &Store) -> (Request, Op) {
    let request = Request {
        op: OpId(Ulid::parse("01QAP8QZ00NT9TMWC8GWBJWW7E").unwrap()),
        ..request(admin(store))
    };
    (request, Op::ProjectAdd(add_project(&"題".repeat(900_000))))
}

fn big_key(request: &Request) -> Key {
    Key::new(request.op, &json!({"test": "big"}))
}

/// 子のプロセスで行うこと
pub fn child(store: &Store, task: &str) {
    let report = |changed: Changed| match changed {
        Ok(Done::Applied(_)) => println!("result=applied"),
        Ok(Done::Replayed(reply)) => println!("result=replayed {}", reply.items[0].obj),
        Err(error) => println!("result={error:?}"),
    };
    match task {
        "big" => {
            let (request, op) = big_change(store);
            report(store.change(&big_key(&request), |view| {
                decide(view, &mut Fresh, &request, &op)
            }));
        }
        "same" => {
            let op = OpId(Ulid::parse("01QAP8QZ00SCRP5M53N7GNMYDK").unwrap());
            let request = Request {
                op,
                ..request(admin(store))
            };
            report(run(store, &request, &add_agent()));
        }
        project => {
            let project = ProjectId(Ulid::parse(project).unwrap());
            for _ in 0..EDITS {
                let title = Fresh.next().to_string();
                let op = Op::ProjectEdit(edit_title(project, &title));
                report(run(store, &request(admin(store)), &op));
            }
        }
    }
}

const EDITS: usize = 8;

/// 保存した対象は、規則が決めたとおりに読み戻せる
#[test]
fn saved_objects_are_read_back_as_decided() {
    let dir = TempDir::new("read-back");
    let store = patient(&made(&dir, "root"));
    let admin = admin(&store);
    let agent = applied(run(&store, &request(admin), &add_agent()));
    let agent = ActorId(agent.items[0].obj.id);
    let mut expected: Vec<Object> = Vec::new();
    let mut save = |request: &Request, op: &Op| {
        let mut made = Vec::new();
        let reply = applied(run_with(&store, request, op, |outcome| {
            for change in &outcome.changes {
                match change {
                    Change::Make(object) => made.push(object.clone()),
                    Change::Put(row) => {
                        let mut all = expected.iter_mut().chain(&mut made);
                        assert!(all.any(|object| object.set(row.clone())));
                    }
                    _ => {}
                }
            }
        }));
        expected.extend(made);
        reply
    };

    let deny = |name: &str| {
        let except = [(Provider::parse(name).unwrap(), Permission::Deny)].into();
        Ai::new(Permission::Allow, except)
    };
    let source = project_of(&save(&request(admin), &Op::ProjectAdd(add_project("元"))));
    let from = Ref::Wmh(source.into(), None, None);
    let user = ProjectAdd {
        parent: Some(source),
        ai: Some(deny("codex")),
        derived_from: [Origin {
            to: from,
            audience: None,
        }]
        .into(),
        ..add_project("先")
    };
    let user = project_of(&save(&request(admin), &Op::ProjectAdd(user)));
    // 発端に挙げただけでは、内容の元にならない
    let about = Request {
        source: Some(Ref::Wmh(source.into(), None, None)),
        ..request(admin)
    };
    applied(run(&store, &about, &add_agent()));
    // エージェントが書いたActorの名前は、文章だけの値を持つ
    let told = Request {
        conversation: Conversation::Value(deny("claude")),
        ..request(agent)
    };
    let mut named = None;
    applied(run_with(&store, &told, &add_agent(), |own| {
        named = own.changes.iter().find_map(|change| match change {
            Change::Text(text) => Some((text.id, text.audience.clone().unwrap())),
            _ => None,
        });
    }));
    let (name, own) = named.unwrap();
    assert_eq!(own.ai, deny("claude"));
    let read = view(&store, |view| view.text_audience(name));
    assert_eq!(read, Ok(TextAudience::Own(own)));
    // エージェントが人の判断を記録し、会話の値に合わせて厳しくなり、先の記録にも伝わる
    let proxy = Request {
        decided_by: Some(admin),
        conversation: Conversation::Value(deny("claude")),
        ..request(agent)
    };
    let edit = Op::ProjectEdit(edit_title(source, "新しい題"));
    let reply = save(&proxy, &edit);
    // 前から読めない対象が変わったことは、返事に示さない
    assert_eq!(reply.items.len(), 1);
    let resent = store.change(&key(&proxy, &edit), |_| panic!("もう一度判断した"));
    assert_eq!(resent, Ok(Done::Replayed(reply)));

    view(&store, |view| {
        for object in &expected {
            assert_eq!(view.object(object.obj()).unwrap().as_ref(), Some(object));
        }
        assert_eq!(expected.len(), 2);
        assert_eq!(view.derived(source.into()), Ok([user.into()].into()));
        assert_eq!(view.derived(user.into()), Ok([].into()));
        assert_eq!(view.admins(), Ok([admin].into()));
        assert_eq!(view.is_empty(), Ok(false));
        let Some(Object::Project(own)) = view.object(source.into()).unwrap() else {
            panic!("Projectではない")
        };
        assert_eq!(view.same_text(own.now.title, "新しい題"), Ok(true));
        assert_eq!(view.same_text(own.now.title, "元"), Ok(false));
        assert_eq!(view.same_text(TextId(source.0), "元"), Ok(false));
        assert_eq!(view.text_audience(own.now.title), Ok(TextAudience::Follows));
        assert_eq!(
            view.text_audience(TextId(source.0)),
            Ok(TextAudience::Missing)
        );
        let nobody = Obj {
            kind: Kind::Project,
            id: agent.0,
        };
        assert_eq!(view.object(nobody), Ok(None));
    });
    assert_eq!(count(&store, "proxy_reviews"), 1);
}

/// 参照の中の文章は `texts` にだけ置き、履歴には前と後の値を残す
#[test]
fn words_in_references_go_to_texts_only() {
    let dir = TempDir::new("refs");
    let store = patient(&made(&dir, "root"));
    let admin = admin(&store);
    for source in [
        "git:9f1c2d3@1111aaaa:docs/架空.md#sec=見出し",
        "acz:thread/01QAP30VM0P3WHJWZ8S2GTZJ0Y#turn=3-5",
        "kbp:source/01QAP30VM0P3WHJWZ8S2GTZJ0Y@2#t=509.5",
        "file:架空/メモ.txt",
    ] {
        let source = Ref::parse(source);
        let request = Request {
            source,
            ..request(admin)
        };
        applied(run(&store, &request, &add_agent()));
    }
    view(&store, |DbView(conn)| {
        let rows = |sql: &str| -> Vec<String> {
            let mut all = conn.prepare(sql).unwrap();
            let rows = all.query_map([], |row| row.get(0)).unwrap();
            rows.map(Result::unwrap).collect()
        };
        let refs = rows(
            "SELECT concat_ws('|', target, version, unit, range_from, range_to,
                              'path:' || p.body, 'spot:' || s.body, 'whole:' || w.body)
             FROM refs LEFT JOIN texts p ON p.id = path_text LEFT JOIN texts s ON s.id = spot_text
                       LEFT JOIN texts w ON w.id = whole_text
             ORDER BY refs.id",
        );
        assert_eq!(
            refs,
            [
                "git:9f1c2d3@1111aaaa|path:docs/架空.md|spot:sec=見出し",
                "acz:thread/01QAP30VM0P3WHJWZ8S2GTZJ0Y|turn|3|5",
                "kbp:source/01QAP30VM0P3WHJWZ8S2GTZJ0Y|2|t|509500|509500",
                "whole:file:架空/メモ.txt",
            ]
        );
        let events = rows("SELECT concat_ws('|', seq, kind, obj_kind, to_value) FROM events");
        assert_eq!(events[0], "1|created|actor|state:active");
        assert_eq!(events.len(), 5);
    });
    // 日本語は、`texts` の本文にだけある
    for row in dump(&store) {
        assert!(row.is_ascii() || row.starts_with("texts "), "{row}");
    }
}

/// WMH-10
#[test]
fn wmh_10_a_resend_gets_the_first_reply() {
    let dir = TempDir::new("resend");
    let root = dir.join("root");
    let store = patient(&root);
    let (first, other) = (OpId(Fresh.next()), OpId(Fresh.next()));
    let made = applied(init(&store, GENERATION, first));
    let again = init(&store, OTHER_GENERATION, first);
    assert_eq!(again, Ok(Done::Replayed(made)));
    let exists = Err(ChangeError::Store(StoreError::AlreadyExists));
    assert_eq!(init(&store, GENERATION, other), exists);

    let request = request(admin(&store));
    let add = Op::ProjectAdd(add_project("題"));
    let reply = applied(run(&store, &request, &add));
    // その後に対象が変わっても、最初の返事を返す
    let edit = Op::ProjectEdit(edit_title(project_of(&reply), "次の題"));
    let next = Request {
        op: OpId(Fresh.next()),
        ..request.clone()
    };
    applied(run(&store, &next, &edit));
    // 何も変えなかった操作も、返事を残す
    let same = Request {
        op: OpId(Fresh.next()),
        ..request.clone()
    };
    let kept = applied(run(&store, &same, &edit));
    assert_eq!(kept.items[0].rev, Rev(2));

    let before = dump(&store);
    // 発端は照合に含めない
    let resent = Request {
        source: None,
        ..request.clone()
    };
    let never = |key: &Key| store.change(key, |_| panic!("もう一度判断した"));
    assert_eq!(
        never(&key(&resent, &add)),
        Ok(Done::Replayed(reply.clone()))
    );
    assert_eq!(never(&key(&same, &edit)), Ok(Done::Replayed(kept)));
    let different = key(&request, &edit);
    assert_eq!(never(&different), Err(ChangeError::OpMismatch));
    assert_eq!(dump(&store), before);

    // 消去で照合値を消した後は、内容を問わず最初の返事を返す
    raw(&root)
        .execute("UPDATE requests SET digest = NULL", [])
        .unwrap();
    assert_eq!(never(&different), Ok(Done::Replayed(reply)));
}

#[test]
fn the_order_of_fields_does_not_change_the_key() {
    let op = OpId(Fresh.next());
    let parse = |text: &str| Key::new(op, &serde_json::from_str(text).unwrap());
    let own = parse(r#"{"a": {"b": 1, "c": [1, 2]}, "d": null}"#);
    assert_eq!(own, parse(r#"{"d": null, "a": {"c": [1, 2], "b": 1}}"#));
    assert_ne!(own, parse(r#"{"d": null, "a": {"c": [2, 1], "b": 1}}"#));
}

/// WMH-11、12。断られた操作は、操作IDも残さない
#[test]
fn wmh_11_a_refused_change_leaves_nothing() {
    let dir = TempDir::new("refused");
    let store = patient(&made(&dir, "root"));
    let request = request(admin(&store));
    let add = Op::ProjectAdd(add_project("題"));
    let project = project_of(&applied(run(&store, &request, &add)));
    let before = dump(&store);

    let request = Request {
        op: OpId(Fresh.next()),
        ..request
    };
    let mut edit = edit_title(project, "次の題");
    edit.expect = Some(Rev(2));
    match run(&store, &request, &Op::ProjectEdit(edit.clone())) {
        Err(ChangeError::Refused(reject)) => assert_eq!(reject.code(), Code::Conflict),
        other => panic!("{other:?}"),
    }
    assert_eq!(dump(&store), before);

    edit.expect = Some(Rev(1));
    applied(run(&store, &request, &Op::ProjectEdit(edit)));
}

/// WMH-12。当てられない結果は、途中まで当てていても、何も残さない
#[test]
fn wmh_12_an_outcome_that_does_not_fit_leaves_nothing() {
    let dir = TempDir::new("unfit");
    let store = patient(&made(&dir, "root"));
    let admin = admin(&store);
    let add = Op::ProjectAdd(add_project("題"));
    let project = project_of(&applied(run(&store, &request(admin), &add)));
    let edit = Op::ProjectEdit(edit_title(project, "次の題"));
    let nobody = Obj {
        kind: Kind::Project,
        id: Fresh.next(),
    };
    let goal = Obj {
        kind: Kind::Goal,
        id: project.0,
    };
    let before = dump(&store);

    fn text(outcome: &mut Outcome) -> &mut wmh_rules::change::NewText {
        let mut all = outcome.changes.iter_mut();
        all.find_map(|change| match change {
            Change::Text(text) => Some(text),
            _ => None,
        })
        .unwrap()
    }
    fn row(outcome: &mut Outcome) -> (&mut ProjectId, &mut wmh_rules::rows::ProjectNow) {
        let mut all = outcome.changes.iter_mut();
        all.find_map(|change| match change {
            Change::Put(Row::Project(id, now)) => Some((id, now)),
            _ => None,
        })
        .unwrap()
    }
    fn event(outcome: &mut Outcome) -> &mut wmh_rules::change::Event {
        let mut all = outcome.changes.iter_mut();
        all.find_map(|change| match change {
            Change::Event(event) if event.kind == EventKind::Edited => Some(event),
            _ => None,
        })
        .unwrap()
    }
    type Edit = Box<dyn FnOnce(&mut Outcome)>;
    let edits: Vec<(&str, Edit)> = vec![
        (
            "違う操作ID",
            Box::new(|own| own.act.op = OpId(Fresh.next())),
        ),
        (
            "ない発端",
            Box::new(|own| own.act.source = Some(RefId(Fresh.next()))),
        ),
        (
            "いない人",
            Box::new(|own| own.act.by = ActorId(Fresh.next())),
        ),
        (
            "大きすぎる時刻",
            Box::new(|own| own.act.at = Time(u64::MAX)),
        ),
        ("ない対象の文章", Box::new(move |own| text(own).of = nobody)),
        (
            "保存できない種類の文章",
            Box::new(move |own| text(own).of = goal),
        ),
        (
            "ない対象の履歴",
            Box::new(move |own| event(own).obj = nobody),
        ),
        (
            "ない理由",
            Box::new(|own| event(own).reason = Some(TextId(Fresh.next()))),
        ),
        (
            "ない題",
            Box::new(|own| row(own).1.title = TextId(Fresh.next())),
        ),
        (
            "ない親",
            Box::new(|own| row(own).1.parent = Some(ProjectId(Fresh.next()))),
        ),
        (
            "ない対象の置き換え",
            Box::new(|own| *row(own).0 = ProjectId(Fresh.next())),
        ),
        ("飛んだ更新番号", Box::new(|own| row(own).1.rev.0 += 1)),
        ("増えない更新番号", Box::new(|own| row(own).1.rev.0 -= 1)),
        (
            "同じIDの文章",
            Box::new(|own| {
                let same = text(own).clone();
                own.changes.push(Change::Text(same));
            }),
        ),
        (
            "まだ保存できない変更",
            Box::new(move |own| {
                own.changes
                    .push(Change::Link(Edge::Project { project, obj: goal }))
            }),
        ),
    ];
    for (name, change) in edits {
        let changed = run_with(&store, &request(admin), &edit, change);
        let internal = matches!(changed, Err(ChangeError::Store(StoreError::Internal(_))));
        assert!(internal, "{name}: {changed:?}");
        assert_eq!(dump(&store), before, "{name}");
    }
    let changed = run_with(&store, &request(admin), &add, |own| {
        for change in &mut own.changes {
            if let Change::Make(Object::Project(own)) = change {
                own.made.at = Time(9);
            }
        }
    });
    assert!(matches!(
        changed,
        Err(ChangeError::Store(StoreError::Internal(_)))
    ));
    assert_eq!(dump(&store), before);
}

/// WMH-12。途中で強制終了すると、確定の前なら何もなく、後ならすべてある。どちらも、送り直せる
#[test]
fn wmh_12_a_change_stopped_midway_leaves_all_or_nothing() {
    let dir = TempDir::new("change-stop");
    // 発端の文章2つと参照を書いた後（3）に題を書くと、WALに途中まで書き出される
    let points = [
        ("change:locked", false, false),
        ("change:begun", false, false),
        ("change:decided", false, false),
        ("change:part:1", false, false),
        ("change:part:4", true, false),
        ("change:applied", true, false),
        ("change:committed", true, true),
    ];
    std::thread::scope(|scope| {
        for (point, spilled, done) in points {
            let root = made(&dir, &point.replace(':', "-"));
            scope.spawn(move || stop_and_resend(&root, point, spilled, done));
        }
    });
}

fn stop_and_resend(root: &Path, point: &str, spilled: bool, done: bool) {
    let store = patient(root);
    let before = dump(&store);
    let mut child = Process::start(root, Some(point), "big");
    child.wait_for(REACHED);
    let written = fs::metadata(wal(root)).map_or(0, |wal| wal.len());
    assert_eq!(written > 500_000, spilled, "{point}: {written}");
    child.kill();

    let started = Instant::now();
    let left = dump(&store);
    assert_eq!(left == before, !done, "{point}");
    let (request, op) = big_change(&store);
    let changed = store.change(&big_key(&request), |view| {
        decide(view, &mut Fresh, &request, &op)
    });
    assert!(started.elapsed() < Duration::from_secs(30), "{point}");
    match (done, changed) {
        (true, Ok(Done::Replayed(reply))) => {
            assert_eq!(dump(&store), left);
            assert_eq!(reply.items.len(), 1);
        }
        (false, Ok(Done::Applied(_))) => {}
        (_, other) => panic!("{point}: {other:?}"),
    }
    let tables = ["requests", "acts", "projects", "refs", "events", "texts"];
    let counts = tables.map(|table| count(&store, table));
    assert_eq!(counts, [2, 2, 1, 1, 2, 5], "{point}");
    view(&store, |DbView(conn)| {
        let check = |name| conn.pragma_query_value(None, name, |r| r.get::<_, String>(0));
        assert_eq!(check("integrity_check").unwrap(), "ok", "{point}");
        assert!(check("foreign_key_check").is_err(), "{point}");
        let last = "SELECT max(seq) FROM events";
        let last: i64 = conn.query_row(last, [], |row| row.get(0)).unwrap();
        assert_eq!(last, 2, "{point}");
    });
}

/// 12章「同じ鍵」。鍵か、SQLiteの書き込みの権利を持つものがあれば、上限まで待って `busy` を返す
#[test]
fn a_change_waits_for_the_lock_and_the_write_right() {
    let dir = TempDir::new("change-busy");
    let root = made(&dir, "root");
    let limit = Duration::from_millis(200);
    let refused = |held: &str| {
        let started = Instant::now();
        let busy = attempt(&store(&root, limit));
        assert_eq!(busy, Err(StoreError::Busy), "{held}");
        assert!(started.elapsed() >= limit, "{held}");
        assert!(patient(&root).generation().is_ok(), "{held}");
    };
    let mut child = Process::start(&root, Some("change:locked"), "big");
    child.wait_for(REACHED);
    refused("鍵");
    child.kill();

    let conn = raw(&root);
    conn.execute_batch("BEGIN IMMEDIATE").unwrap();
    refused("書き込みの権利");
    conn.execute_batch("ROLLBACK").unwrap();
    assert_eq!(attempt(&patient(&root)), Ok(()));
}

/// WMH-10。同じ操作IDを同時に送っても、反映は一度だけ
#[test]
fn wmh_10_the_same_operation_sent_at_once_is_applied_once() {
    let dir = TempDir::new("same");
    let root = made(&dir, "root");
    let children: Vec<_> = (0..6)
        .map(|_| Process::start(&root, None, "same"))
        .collect();
    let mut results: Vec<_> = children.into_iter().flat_map(Process::results).collect();
    results.sort();
    assert_eq!(results[0], "applied");
    let store = patient(&root);
    assert_eq!((count(&store, "actors"), count(&store, "requests")), (2, 2));
    assert!(results[1].starts_with("replayed wmh:actor/"));
    assert!(results[1..].iter().all(|result| *result == results[1]));
}

/// WMH-31 の前提。複数のプロセスが同じ対象を変え続けても、どの変更も失われない
#[test]
fn changes_from_many_processes_are_all_kept() {
    let dir = TempDir::new("many");
    let root = made(&dir, "root");
    let store = patient(&root);
    let add = Op::ProjectAdd(add_project("題"));
    let project = project_of(&applied(run(&store, &request(admin(&store)), &add)));
    let children: Vec<_> = (0..5)
        .map(|_| Process::start(&root, None, &project.0.to_string()))
        .collect();
    let results: Vec<_> = children.into_iter().flat_map(Process::results).collect();
    assert_eq!(results, ["applied"; 5 * EDITS]);

    view(&store, |view| {
        let Some(Object::Project(own)) = view.object(project.into()).unwrap() else {
            panic!("Projectではない")
        };
        assert_eq!(own.now.rev.0 as usize, 1 + 5 * EDITS);
        // 通し番号は飛ばず、前の値は、一つ前の変更の後の値になる
        let mut events = view
            .0
            .prepare("SELECT seq, from_text, to_text FROM events ORDER BY seq")
            .unwrap();
        let events = events.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)));
        let events: Vec<(i64, Option<String>, Option<String>)> =
            events.unwrap().map(Result::unwrap).collect();
        assert_eq!(events.len(), 2 + 5 * EDITS);
        assert!(
            events
                .iter()
                .enumerate()
                .all(|(at, own)| own.0 == at as i64 + 1)
        );
        assert!(events[2..].windows(2).all(|pair| pair[0].2 == pair[1].1));
        assert_eq!(events.last().unwrap().2, Some(own.now.title.0.to_string()));
    });
}

/// WMH-13。残した行は、消すことも書き換えることもできない。消去だけが、決まった列を変えられる
#[test]
fn wmh_13_kept_rows_cannot_be_rewritten() {
    let dir = TempDir::new("kept");
    let root = made(&dir, "root");
    let store = patient(&root);
    let agent = applied(run(&store, &request(admin(&store)), &add_agent()));
    let proxy = Request {
        decided_by: Some(admin(&store)),
        ..request(ActorId(agent.items[0].obj.id))
    };
    applied(run(&store, &proxy, &Op::ProjectAdd(add_project("題"))));
    let before = dump(&store);
    let conn = raw(&root);
    for sql in [
        "DELETE FROM texts",
        "DELETE FROM requests",
        "DELETE FROM acts",
        "DELETE FROM refs",
        "DELETE FROM events",
        "DELETE FROM proxy_reviews",
        "DELETE FROM actors",
        "DELETE FROM projects",
        "UPDATE texts SET body = 'x'",
        "UPDATE texts SET field = 'x', erasures = erasures + 1",
        "UPDATE requests SET digest = zeroblob(32)",
        "UPDATE requests SET reply = '{}'",
        "UPDATE acts SET at = 0",
        "UPDATE refs SET role = 'x'",
        "UPDATE events SET kind = 'x'",
        "UPDATE proxy_reviews SET own_result = 1",
        "UPDATE actors SET kind = 'person'",
        "UPDATE projects SET made_op = updated_op",
        // 文章は、公開範囲の列にも書けない
        "UPDATE projects SET ai = '{\"all\":\"架空\"}'",
    ] {
        assert!(conn.execute(sql, []).is_err(), "{sql}");
    }
    assert_eq!(dump(&store), before);
    let erase = "UPDATE texts SET body = '［消去］', erasures = erasures + 1";
    assert!(conn.execute(erase, []).unwrap() > 0);
}
