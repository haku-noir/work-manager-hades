//! 規則の試験と同じ無作為の操作の列を、メモリの世界と実際のDBの両方に流し、答えと状態が同じに
//! なることを確かめる。公開している入口だけを使う。

use std::collections::BTreeSet;

use proptest::collection::vec as many;
use serde_json::json;
use wmh_rules::change::{Change, Event};
use wmh_rules::ids::{OpId, Ulid};
use wmh_rules::refs::Obj;
use wmh_rules::reject::Stop;
use wmh_rules::rows::ActorKind;
use wmh_rules::{Ids, Op, ProjectAdd, Reader, Request, View, decide, init};
use wmh_store::{ChangeError, DataRoot, Done, Key, Position, Settings, Store, StoreError, Who};

mod common;
#[path = "../../wmh-rules/src/tests/world.rs"]
mod world;

use common::TempDir;
use world::*;

struct Both {
    world: World,
    store: Store,
    ops: Counter,
    _dir: TempDir,
}

impl Both {
    /// `World::team` と同じ始まり
    fn team(name: &str) -> Self {
        let dir = TempDir::new(name);
        let root = DataRoot::new(dir.join("root")).unwrap();
        let mut own = Self {
            world: World::empty(),
            store: Store::new(&root, &Settings::default()),
            ops: Counter(1 << 64),
            _dir: dir,
        };
        own.init();
        let admin = by(own.world.actors[0]);
        for kind in [ActorKind::Person, ActorKind::Agent, ActorKind::Automation] {
            own.step(&admin, &add_actor(kind, false)).unwrap();
        }
        own.step(&admin, &Op::ProjectAdd(add_project())).unwrap();
        let derived_from = [from(own.world.projects[0])].into();
        let second = ProjectAdd {
            derived_from,
            ..add_project()
        };
        own.step(&admin, &Op::ProjectAdd(second)).unwrap();
        own
    }

    fn init(&mut self) {
        let first = first("名前");
        let mut ids = Counter(self.world.ids.0);
        let expected = init(&self.world, &mut ids, &first).unwrap();
        let who = Who {
            operation: "init",
            actor: None,
            decided_by: None,
            reader: Reader::Human,
        };
        let key = Key::new(first.op, &who, &json!({}));
        let mut own = Counter(self.world.ids.0);
        let done = self
            .store
            .init(self.ops.next(), &key, |view| init(view, &mut own, &first));
        assert!(matches!(done, Ok(Done::Applied(_))), "{done:?}");
        self.world.ids = ids;
        self.world.apply(&expected);
    }

    /// 両方に流して比べる。断られたら、その理由を返す
    fn step(&mut self, request: &Request, op: &Op) -> Result<(), String> {
        let request = Request {
            op: OpId(self.ops.next()),
            ..request.clone()
        };
        let who = Who::of("test", &request);
        let key = Key::new(request.op, &who, &json!(format!("{op:?}")));
        let mut ids = Counter(self.world.ids.0);
        let mut decided = None;
        let done = self.store.change(&key, |view| {
            let outcome = decide(view, &mut ids, &request, op)?;
            decided = Some(outcome.clone());
            Ok(outcome)
        });
        match (self.world.decide(&request, op), done) {
            (Ok(expected), Ok(Done::Applied(reply))) => {
                assert_eq!(decided.as_ref(), Some(&expected));
                assert_eq!(reply.items, expected.items);
                assert_eq!(reply.warnings, expected.warnings);
                self.world.apply(&expected);
                let again = self.store.change(&key, |_| panic!("もう一度判断した"));
                assert_eq!(again, Ok(Done::Replayed(reply)));
                Ok(())
            }
            (Err(Stop::Reject(expected)), Err(ChangeError::Refused(reject))) => {
                assert_eq!(reject, expected);
                let reason = format!("{:?}", reject.reason);
                Err(reason.split(' ').next().unwrap().into())
            }
            other => panic!("{other:?} {op:?}"),
        }
    }

    /// 対象、文章、参照、履歴のすべてが、同じか
    fn compare(&self) {
        let world = &self.world;
        let compared = self.store.read(|view| {
            assert!(!view.is_empty()?);
            for (obj, object) in &world.objects {
                assert_eq!(view.object(*obj)?.as_ref(), Some(object));
                let users = |all: Vec<Obj>| all.into_iter().collect::<BTreeSet<_>>();
                let expected = world.derived(*obj).unwrap();
                assert_eq!(users(view.derived(*obj)?), users(expected));
            }
            assert_eq!(view.admins()?, world.admins().unwrap());
            for (id, text) in &world.texts {
                assert_eq!(view.text(*id)?.as_ref(), Some(text));
                assert_eq!(view.text_audience(*id)?, text.into());
                assert!(view.same_text(*id, &text.body)?);
            }
            for (id, own) in &world.refs {
                assert_eq!(view.reference(*id)?.as_ref(), Some(own));
            }

            // 少しずつ読んでも、履歴のすべてが、当てた順に一度ずつ返る
            let now = view.position()?;
            let mut position = Position { seq: 0, ..now };
            let mut events: Vec<Event> = Vec::new();
            loop {
                let next = view.changes(position, None, 7)?;
                assert!(next.items.iter().all(|own| own.seq > position.seq));
                events.extend(next.items.into_iter().map(|own| own.event));
                position = next.position;
                if next.remaining == 0 {
                    break;
                }
            }
            assert_eq!(position, now);
            let expected = world.changes.iter().filter_map(|change| match change {
                Change::Event(event) => Some(event.clone()),
                _ => None,
            });
            assert_eq!(events, expected.collect::<Vec<_>>());
            Ok::<_, StoreError>(())
        });
        compared.unwrap();
    }
}

#[test]
fn the_database_answers_like_the_world_in_memory() {
    const THREADS: usize = 8;
    let all = fixed(many(dice(), 30), 6 * THREADS);
    let seen: Vec<BTreeSet<String>> = std::thread::scope(|scope| {
        let parts = all.chunks(6).enumerate().map(|(part, sequences)| {
            scope.spawn(move || {
                let mut seen = BTreeSet::new();
                for (at, steps) in sequences.iter().enumerate() {
                    let mut both = Both::team(&format!("same-{part}-{at}"));
                    for dice in steps {
                        let (request, op) = read(dice, &both.world);
                        let name = match both.step(&request, &op) {
                            Ok(()) => format!("{op:?}").split('(').next().unwrap().into(),
                            Err(reason) => reason,
                        };
                        seen.insert(name);
                    }
                    both.compare();
                }
                seen
            })
        });
        let parts: Vec<_> = parts.collect();
        parts.into_iter().map(|own| own.join().unwrap()).collect()
    });
    // 空振りでないこと。どの操作も通り、多くの理由で断られている
    let seen: BTreeSet<String> = seen.into_iter().flatten().collect();
    for op in ["ActorAdd", "ActorEdit", "ProjectAdd", "ProjectEdit"] {
        assert!(seen.contains(op), "{op}");
    }
    assert!(seen.len() >= 20, "{seen:?}");
}

#[test]
fn positions_are_written_and_read_back() {
    let text = "01QAP30VM0WSGZ9J9NX2JTGCT9:412";
    let position = Position::parse(text).unwrap();
    assert_eq!((position.seq, position.to_string()), (412, text.into()));
    assert_eq!(Some(position.generation), Ulid::parse(&text[..26]));
    for wrong in ["", "412", "01QAP30VM0WSGZ9J9NX2JTGCT9", "x:1"] {
        assert_eq!(Position::parse(wrong), None, "{wrong}");
    }
    for end in ["", "-1", "+1", " 1", "1:1", "99999999999999999999"] {
        let wrong = format!("{}:{end}", &text[..26]);
        assert_eq!(Position::parse(&wrong), None, "{wrong}");
    }
}
