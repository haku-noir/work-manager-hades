//! メモリの世界と実際のDBの両方に、同じ操作を流して比べる。公開している入口で読めない、終わりの欄
//! だけは、表を直に読む。

#![allow(dead_code, reason = "読み込む側ごとに、使うものが違う")]

use std::collections::{BTreeMap, BTreeSet};

use rusqlite::Connection;
use rusqlite::types::Value as Cell;
use serde_json::json;
use wmh_rules::change::{Change, Event, EventKind, Outcome, State, Value};
use wmh_rules::ids::{ActorId, OpId, RefId, Rev, TextId, Time, Ulid, Ver};
use wmh_rules::refs::{Kind, Obj, Ref};
use wmh_rules::reject::{Reason, Stop};
use wmh_rules::rows::{
    Act, ActorKind, Assessment, Channel, Edge, End, Fixed, Life, Node, Object, Role, Row, TaskDef,
};
use wmh_rules::{
    Audience, External, Ids, Op, ProjectAdd, Reader, Request, Source, TEXT_COLUMNS, View,
    audience_of, criteria_standing, decide, init, remedy, text_value, turn_of,
};
use wmh_store::{
    ChangeError, CosmosFile, DataRoot, DbView, Done, Input, Position, Settings, Store, StoreError,
    Used,
};

#[path = "../common/mod.rs"]
mod common;
pub mod desk;
#[path = "../../../wmh-rules/src/tests/scenes.rs"]
pub mod scenes;
#[path = "../../../wmh-rules/src/tests/world.rs"]
pub mod world;

use common::TempDir;
use world::*;

/// 結んだか外したことの履歴。下の対象に付け、結んだ相手を `to`、外した相手を `from` に入れる
pub fn tied(change: &Change) -> Option<Event> {
    let pair = |edge: &Edge| match edge {
        Edge::Project { project, obj } => (*obj, (*project).into()),
        Edge::TaskGoal { task, goal } => ((*task).into(), (*goal).into()),
        Edge::Dependency { task, on, .. } => ((*task).into(), (*on).into()),
        Edge::Question { question, on } => ((*question).into(), (*on).into()),
    };
    let (obj, from, to) = match change {
        Change::Link(edge) => (pair(edge).0, None, Some(pair(edge).1)),
        Change::Unlink(edge) => (pair(edge).0, Some(pair(edge).1), None),
        _ => return None,
    };
    let [from, to] = [from, to].map(|own: Option<Obj>| own.map(Value::Obj));
    Some(Event {
        kind: EventKind::Link,
        obj,
        version: None,
        field: None,
        from,
        to,
        reason: None,
    })
}

/// 返事のない、変更だけの結果
fn outcome(act: Act, changes: Vec<Change>) -> Outcome {
    Outcome {
        act,
        changes,
        items: Vec::new(),
        withheld: 0,
        grant: None,
        warnings: Vec::new(),
    }
}

/// ある時点のDBの写し
pub type Copied = (String, BTreeMap<Obj, Audience>);

pub struct Both {
    pub world: World,
    pub store: Store,
    ops: Counter,
    /// [`Both::hand`] で操作する人と、判断した人。なければ、最初の管理者
    pub acting: Option<(ActorId, ActorId)>,
    /// 当てた履歴と、その操作の記録
    events: Vec<(Event, Act)>,
    /// 終わりの欄を埋めた権利、許可、受入、代理の記録、待つ理由と、その操作、理由
    ended: BTreeMap<(&'static str, Ulid), (OpId, Option<TextId>)>,
    dir: TempDir,
}

impl scenes::Stage for Both {
    fn world(&self) -> &World {
        &self.world
    }

    fn act(&mut self, request: &Request, op: &Op) -> Result<(), String> {
        self.step(request, op)
    }
}

impl Both {
    /// `World::team` と同じ始まり
    pub fn team(name: &str) -> Self {
        let dir = TempDir::new(name);
        let root = DataRoot::new(dir.join("root")).unwrap();
        let mut own = Self {
            world: World::empty(),
            store: Store::new(&root, &Settings::default()),
            ops: Counter(1 << 64),
            acting: None,
            events: Vec::new(),
            ended: BTreeMap::new(),
            dir,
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

    /// `World::with_nodes` と同じ始まり
    pub fn with_nodes(name: &str) -> Self {
        let mut own = Self::team(name);
        let admin = by(own.world.actors[0]);
        for _ in 0..2 {
            own.step(&admin, &add_actor(ActorKind::Agent, false))
                .unwrap();
        }
        let [person, lead, worker] = [0, 2, 4].map(|at| own.world.actors[at]);
        let goal = own.place(|world| world.put_goal(lead, &[]));
        own.place(|world| world.put_goal(person, &[goal]));
        let task = own.place(|world| world.put_task(lead, None, &[goal]));
        own.place(|world| world.put_task(worker, Some(task), &[]));
        own.place(|world| world.put_task(person, None, &[]));
        own.place(|world| world.put_doc(lead));
        own.compare();
        own
    }

    /// 作る操作のない対象を世界に直接置き、同じ変更を、同じ順でDBにも当てる。世界が二つの操作で
    /// 置いたものは、DBにも二つの操作で当てる
    pub fn place<T>(&mut self, put: impl FnOnce(&mut World) -> T) -> T {
        let before = self.world.changes.len();
        let placed = put(&mut self.world);
        let mut steps: Vec<(Option<Act>, Vec<Change>)> = vec![(None, Vec::new())];
        let placing = self.world.changes[before..].iter().cloned();
        for change in placing {
            let act = match &change {
                Change::Make(Object::Goal(own)) => Some(own.made),
                Change::Make(Object::Task(own)) => Some(own.made),
                Change::Make(Object::Doc(own)) => Some(own.made),
                Change::Make(Object::Run(own)) => Some(own.made),
                Change::Make(Object::Question(own)) => Some(own.made),
                Change::Make(Object::Artifact(own)) => Some(own.made),
                Change::Add(Fixed::Acceptance(own)) => Some(own.act),
                _ => None,
            };
            let (now, changes) = steps.last_mut().unwrap();
            if now.is_some() && act.is_some() && *now != act {
                steps.push((act, vec![change]));
            } else {
                *now = now.or(act);
                changes.push(change);
            }
        }
        for (act, mut changes) in steps {
            // 今ある対象を結ぶだけなら、最初の管理者の操作とし、更新番号を増やして、履歴も付ける
            let act = act.unwrap_or_else(|| {
                let act = self.act();
                let events = changes.iter().filter_map(tied).collect::<Vec<_>>();
                let objs: BTreeSet<Obj> = events.iter().map(|own| own.obj).collect();
                let puts: Vec<_> = objs.into_iter().map(|obj| self.touched(obj)).collect();
                self.world.apply(&outcome(act, puts.clone()));
                changes.extend(puts);
                changes.extend(events.into_iter().map(Change::Event));
                act
            });
            self.told(act, &changes);
            self.put(act, changes).unwrap();
        }
        placed
    }

    /// 今の内容のまま、更新番号だけを増やす変更
    pub fn touched(&self, obj: impl Into<Obj>) -> Change {
        let next = |rev: Rev| Rev(rev.0 + 1);
        Change::Put(match self.world.objects[&obj.into()].clone() {
            Object::Goal(mut own) => {
                own.now.held.rev = next(own.now.held.rev);
                Row::Goal(own.id, own.now)
            }
            Object::Task(mut own) => {
                own.now.held.rev = next(own.now.held.rev);
                Row::Task(own.id, own.now)
            }
            Object::Question(mut own) => {
                own.now.held.rev = next(own.now.held.rev);
                Row::Question(own.id, own.now)
            }
            Object::Doc(mut own) => {
                own.now.held.rev = next(own.now.held.rev);
                Row::Doc(own.id, own.now)
            }
            other => panic!("{other:?}"),
        })
    }

    /// 当てた履歴を覚える
    fn told(&mut self, act: Act, changes: &[Change]) {
        let events = changes.iter().filter_map(|change| match change {
            Change::Event(event) => Some((event.clone(), act)),
            _ => None,
        });
        self.events.extend(events);
    }

    /// 手で作った変更を、DBに当て、通ればメモリの世界にも当てる。まだ規則に操作のないものを試す
    pub fn hand(&mut self, changes: impl FnOnce(Act) -> Vec<Change>) -> Result<Act, ChangeError> {
        let mut act = self.act();
        let mut source = None;
        if act.by != act.decided_by {
            // 代理の操作には、発端が要る
            let (id, turn) = (
                RefId(self.id()),
                "acz:thread/01QAP30VM0P3WHJWZ8S2GTZJ0Y#turn=3",
            );
            act.source = Some(id);
            source = Some(Change::Add(Fixed::Ref {
                id,
                from: self.world.nodes[4].into(),
                role: Role::Source,
                to: Ref::parse(turn).unwrap().map(|own| panic!("{own}")),
            }));
        }
        let mut changes = changes(act);
        changes.extend(source);
        self.put(act, changes.clone())?;
        self.apply(&outcome(act, changes));
        Ok(act)
    }

    fn act(&mut self) -> Act {
        let admin = self.world.actors[0];
        let (by, decided_by) = self.acting.unwrap_or((admin, admin));
        Act {
            by,
            decided_by,
            channel: Channel::Cli,
            source: None,
            at: Time(1),
            op: OpId(self.ops.next()),
        }
    }

    fn put(&self, act: Act, changes: Vec<Change>) -> Result<(), ChangeError> {
        let request = Request {
            op: act.op,
            ..by(act.by)
        };
        let input = Input::new("test", &json!("put"));
        let done = self
            .store
            .change(&request, &input, |_| Ok(outcome(act, changes)));
        done.map(|done| assert!(matches!(done, Done::Applied(_))))
    }

    /// 試験で新しく使うID
    pub fn id(&mut self) -> Ulid {
        self.ops.next()
    }

    /// 表の行のすべて
    pub fn dump(&self) -> Vec<String> {
        let conn = self.raw();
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
                let cells = (0..count).map(|at| row.get::<_, Cell>(at));
                cells.collect::<Result<Vec<_>, _>>()
            });
            all.extend(
                rows.unwrap()
                    .map(|row| format!("{name} {:?}", row.unwrap())),
            );
        }
        all
    }

    /// DBが覚えている、控えの後の記録の最後の行と、今の公開範囲
    pub fn copied(&self) -> Copied {
        let sum = "SELECT sum FROM notes";
        let sum = self.raw().query_row(sum, [], |row| row.get(0)).unwrap();
        let all = self.world.objects.iter();
        let all = all.filter(|(obj, _)| !matches!(obj.kind, Kind::Actor | Kind::Run));
        let own = all.map(|(obj, own)| (*obj, audience_of(&self.world, own).unwrap()));
        (sum, own.collect())
    }

    /// WMH-36、37。前の時点の写しに、その後の記録を当てると、今の値より緩くならず、番号は上限を超えない。
    /// 当てた記録の数を返す
    pub fn check_notes(&self, copies: &[Copied]) -> usize {
        let path = self.dir.join("root/main/underworld/backups/notes.jsonl");
        let text = std::fs::read_to_string(path).unwrap();
        let line = |own: &str| {
            let mut own = own.splitn(3, ' ');
            let (sum, _, body) = (own.next().unwrap(), own.next(), own.next().unwrap());
            let body: serde_json::Value = serde_json::from_str(body).unwrap();
            (sum.to_owned(), body)
        };
        let lines: Vec<_> = text.lines().map(line).collect();
        let names = ["codex", "claude", "other", "unnamed"];
        let now = self.copied().1;
        let mut shut = 0;
        for (seen, old) in copies {
            let at = lines.iter().position(|own| own.0 == *seen).unwrap();
            for (obj, old) in old {
                let after = lines[at + 1..].iter().map(|own| &own.1);
                let after: Vec<_> = after.filter(|own| own["obj"] == obj.to_string()).collect();
                shut += after.len();
                for name in names {
                    let reader = Reader::Ai(provider(name));
                    let denies = |own: &serde_json::Value| {
                        let own = &own["ai"];
                        own["except"].get(name).unwrap_or(&own["all"]) == "deny"
                    };
                    let open = old.readable(&reader) && !after.iter().any(|own| denies(own));
                    assert!(now[obj].readable(&reader) || !open, "{obj} {name}");
                }
                let noted = after.iter().map(|own| own["external"].as_str().unwrap());
                let noted = noted.map(|own| External::from_name(own).unwrap());
                assert!(noted.fold(old.external, Ord::min) <= now[obj].external);
            }
        }
        let top = lines.iter().filter_map(|own| own.1["top"].as_u64()).max();
        let revs = "SELECT max(rev) FROM (SELECT rev FROM tasks UNION SELECT rev FROM goals)";
        let used: u64 = self.raw().query_row(revs, [], |row| row.get(0)).unwrap();
        assert!(top.unwrap() >= used);
        shut
    }

    /// 参照を逆に引いた答えを、メモリの世界の参照を一つずつ見て決めたものと比べる
    fn check_uses(&self, view: &DbView) -> Result<(), StoreError> {
        let world = &self.world;
        let last = |all: &mut dyn Iterator<Item = Ver>| all.max();
        let used = |id: &RefId, from: Obj, role: Role| -> Option<Used> {
            let version: Option<Ver> = match (role, from.kind) {
                (Role::Input, _) => {
                    let Object::Task(own) = &world.objects[&from] else {
                        panic!("{from}");
                    };
                    let draft = own.now.draft.as_ref();
                    let holds = |def: &TaskDef| def.inputs.contains(id);
                    let all = world.task_versions.iter();
                    let mut all = all.filter(|(_, def)| holds(def)).map(|own| own.0.1);
                    match draft.is_some_and(holds) {
                        true => None,
                        false => last(&mut all),
                    }
                }
                (Role::Target, _) => {
                    let all = world.question_versions.iter();
                    last(
                        &mut all
                            .filter(|own| own.1.targets.contains(id))
                            .map(|own| own.0.1),
                    )
                }
                (Role::MadeFrom, _) => {
                    let all = world.artifact_versions.iter();
                    last(
                        &mut all
                            .filter(|own| own.made_from.contains(id))
                            .map(|own| own.version),
                    )
                }
                (Role::IntegratedAs, _) => {
                    let all = world.integrations.iter();
                    last(&mut all.filter(|own| own.3 == *id).map(|own| own.1))
                }
                (Role::Evidence, Kind::Question) => {
                    let answers = world.answers.iter();
                    let answers = answers.map(|own| (&own.evidence, own.version));
                    let all = world.conclusions.iter();
                    let all = answers.chain(all.map(|own| (&own.evidence, own.version)));
                    last(&mut all.filter(|own| own.0.contains(id)).map(|own| own.1))
                }
                (Role::Evidence, _) => {
                    let holds = |own: &&Assessment| own.evidence.iter().any(|own| own.0 == *id);
                    let own = world.assessments.iter().find(holds).unwrap();
                    let row = (own.criterion, own.revision);
                    // 評価し直していれば、もう使っていない
                    if world.assessment(row.0, row.1).unwrap().unwrap().id != own.id {
                        return None;
                    }
                    let Object::Goal(own) = &world.objects[&from] else {
                        panic!("{from}");
                    };
                    let draft = own.now.draft.as_ref();
                    let all = world.goal_versions.iter();
                    let mut all = all
                        .filter(|own| own.1.criteria.contains(&row))
                        .map(|own| own.0.1);
                    match draft.is_some_and(|def| def.criteria.contains(&row)) {
                        true => None,
                        false => last(&mut all),
                    }
                }
                _ => None,
            };
            Some(version.map_or(Used::Now, Used::Version))
        };
        let head = |to: &Ref<TextId>| match to {
            Ref::Wmh(obj, ..) => Some(Ref::Wmh(*obj, None, None)),
            Ref::Foreign(kind, id, ..) => Some(Ref::Foreign(*kind, *id, None, None)),
            Ref::Git { repo, commit, .. } => Some(Ref::Git {
                repo: repo.clone(),
                commit: commit.clone(),
                path: None,
                spot: None,
            }),
            Ref::Unknown(_) => None,
        };
        let mut expected: BTreeMap<Option<String>, Vec<_>> = BTreeMap::new();
        for obj in world.objects.keys() {
            expected.insert(Some(obj.to_string()), Vec::new());
        }
        for (id, (from, role, to)) in &world.refs {
            if *role == Role::Source {
                continue;
            }
            if let Some(version) = used(id, *from, *role) {
                let key = head(to).map(|own: Ref| own.to_string());
                let row = (*from, version, *role, to.clone());
                expected.entry(key).or_default().push(row);
            }
        }
        // 発端は、その操作の履歴を持つ対象と、履歴に付いた、最も新しい版
        for (id, (_, role, to)) in &world.refs {
            let mut all: BTreeMap<Obj, Option<Ver>> = BTreeMap::new();
            for (_, own, _) in world.events.iter().filter(|own| own.2 == Some(*id)) {
                let last = all.entry(own.obj).or_default();
                *last = own.version.max(*last);
            }
            let key = head(to).map(|own: Ref| own.to_string());
            let rows = all.into_iter().map(|(by, version)| {
                let used = version.map_or(Used::Unversioned, Used::Version);
                (by, used, *role, to.clone())
            });
            expected.entry(key).or_default().extend(rows);
        }
        for (key, mut expected) in expected {
            let to = key.map_or(Ref::Unknown(String::new()), |own| Ref::parse(&own).unwrap());
            let found = view.uses(&to)?.into_iter();
            let mut found: Vec<_> = found
                .map(|own| (own.by, own.used, own.role, own.to))
                .collect();
            let order = |own: &(Obj, Used, Role, Ref<TextId>)| {
                (own.0, own.1, own.2, format!("{:?}", own.3))
            };
            found.sort_by_key(order);
            expected.sort_by_key(order);
            assert_eq!(found, expected, "{to}");
        }
        Ok(())
    }

    /// DBを直に開く
    pub fn raw(&self) -> Connection {
        let folder = self.dir.join("root").join("main").join("underworld");
        Connection::open(folder.join("wmh.sqlite3")).unwrap()
    }

    fn init(&mut self) {
        let first = first("名前");
        let mut ids = Counter(self.world.ids.0);
        let expected = init(&self.world, &mut ids, &first).unwrap();
        let input = Input::new("init", &json!({}));
        let mut own = Counter(self.world.ids.0);
        let (generation, reader) = (self.ops.next(), &Reader::Human);
        let done = self.store.init(
            generation,
            first.op,
            reader,
            &input,
            CosmosFile::Same,
            |view| init(view, &mut own, &first),
        );
        assert!(matches!(done, Ok(Done::Applied(_))), "{done:?}");
        self.world.ids = ids;
        self.apply(&expected);
    }

    fn apply(&mut self, outcome: &Outcome) {
        self.world.apply(outcome);
        self.told(outcome.act, &outcome.changes);
        for change in &outcome.changes {
            let (table, id, reason, act) = match change {
                Change::End(End::Grant { id, reason, act }) => ("grants", id.0, reason, act),
                Change::End(End::Permit { id, reason, act }) => {
                    ("own_result_permits", id.0, reason, act)
                }
                Change::End(End::Acceptance { id, reason, act }) => {
                    ("acceptances", id.0, reason, act)
                }
                Change::End(End::Achievement { id, reason, act }) => {
                    ("achievements", id.0, reason, act)
                }
                Change::End(End::Wait { id, act }) => ("task_waits", id.0, &None, act),
                Change::End(End::Ref { id, act }) => ("refs", id.0, &None, act),
                Change::End(End::Proxy {
                    id, reason, act, ..
                }) => ("proxy_reviews", id.0, reason, act),
                _ => continue,
            };
            assert_eq!(self.ended.insert((table, id), (act.op, *reason)), None);
        }
    }

    /// 当てた履歴。並びの順が、通し番号になる
    pub fn events(&self) -> impl Iterator<Item = &Event> {
        self.events.iter().map(|own| &own.0)
    }

    /// 両方に流して比べる。断られたら、その理由を返す
    pub fn step(&mut self, request: &Request, op: &Op) -> Result<(), String> {
        // 時刻と経路も、操作ごとに変える
        let op_id = self.ops.next();
        let number = op_id.bits() as u64;
        let request = Request {
            op: OpId(op_id),
            at: Time(number),
            channel: Channel::ALL[number as usize % Channel::ALL.len()],
            ..request.clone()
        };
        let input = Input::new("test", &json!(format!("{op:?}")));
        let mut ids = Counter(self.world.ids.0);
        let mut decided = None;
        let done = self.store.change(&request, &input, |view| {
            let outcome = decide(view, &mut ids, &request, op)?;
            decided = Some(outcome.clone());
            Ok(outcome)
        });
        match (self.world.decide(&request, op), done) {
            (Ok(expected), Ok(Done::Applied(reply))) => {
                assert_eq!(decided.as_ref(), Some(&expected));
                assert_eq!(reply.items, expected.items);
                assert_eq!(reply.withheld, expected.withheld);
                assert_eq!(reply.grant, expected.grant);
                assert_eq!(reply.warnings, expected.warnings);
                self.apply(&expected);
                let again = self
                    .store
                    .change(&request, &input, |_| panic!("もう一度判断した"));
                // 自分の活動を終わらせた人には、再送でも、返事を渡さない
                let by = request.given.actor_env.or(request.given.actor_arg);
                match self.world.actor(by.unwrap()).now.state {
                    Life::Active => assert_eq!(again, Ok(Done::Replayed(reply))),
                    Life::Retired => {
                        let Err(ChangeError::Refused(got)) = again else {
                            panic!("{again:?}")
                        };
                        assert_eq!(got.reason, Reason::Retired);
                    }
                }
                Ok(())
            }
            (Err(Stop::Reject(expected)), Err(ChangeError::Refused(reject))) => {
                assert_eq!(reject, expected);
                let reason = format!("{:?}", reject.reason);
                let reason = reason.split(' ').next().unwrap();
                Err(reason.trim_end_matches("(Needed").into())
            }
            other => panic!("{other:?} {op:?}"),
        }
    }

    /// どの列が指す文章も、一覧の行のとおりの、種類の対象の、項目に書いてあるか（WMH-17）
    pub fn check_text_columns(&self) {
        let conn = self.raw();
        for own in TEXT_COLUMNS {
            let (table, column) = own.column.split_once('.').unwrap();
            let sql = format!(
                "SELECT DISTINCT of_kind, field FROM texts WHERE id IN (SELECT {column} FROM {table})"
            );
            let mut found = conn.prepare(&sql).unwrap();
            let found = found.query_map([], |row| Ok((row.get(0)?, row.get(1)?)));
            for (of, field) in found.unwrap().map(Result::<(String, String), _>::unwrap) {
                let fits = own.of.iter().any(|own| own.name() == of);
                let fits = fits && own.fields.iter().any(|own| own.name() == field);
                assert!(fits, "{}: {of} {field}", own.column);
            }
        }
    }

    /// 対象、文章、参照、履歴のすべてが、同じか
    /// 更新日時になる操作は、規則が出した変更のとおりに書いている（WMH-17）
    fn check_updated(&self) {
        let conn = self.raw();
        let tables = [
            (Kind::Project, "projects"),
            (Kind::Actor, "actors"),
            (Kind::Goal, "goals"),
            (Kind::Question, "questions"),
            (Kind::Task, "tasks"),
            (Kind::Run, "runs"),
            (Kind::Report, "reports"),
            (Kind::Artifact, "artifacts"),
            (Kind::Doc, "documents"),
        ];
        for (kind, table) in tables {
            let sql = format!("SELECT id, updated_op FROM {table}");
            let mut all = conn.prepare(&sql).unwrap();
            let read = |row: &rusqlite::Row| Ok((row.get(0)?, row.get(1)?));
            let all: BTreeMap<String, String> = all
                .query_map([], read)
                .unwrap()
                .map(Result::unwrap)
                .collect();
            for (obj, op) in self.world.updated.iter().filter(|own| own.0.kind == kind) {
                assert_eq!(all[&obj.id.to_string()], op.0.to_string(), "{obj}");
            }
        }
    }

    pub fn compare(&self) {
        let world = &self.world;
        self.check_updated();
        let compared = self.store.read(|view| {
            assert!(!view.is_empty()?);
            for (obj, object) in &world.objects {
                assert_eq!(view.object(*obj)?.as_ref(), Some(object));
                let users = |all: Vec<Obj>| all.into_iter().collect::<BTreeSet<_>>();
                let expected = world.derived(*obj).unwrap();
                assert_eq!(users(view.derived(*obj)?), users(expected));
                // 同じものを重ねて返さないことも比べる
                let sorted = |mut all: Vec<Obj>| {
                    all.sort();
                    all
                };
                let expected = world.linked(*obj).unwrap();
                assert_eq!(sorted(view.linked(*obj)?), sorted(expected));
                let sources = |all: Vec<Source>| {
                    let own = all.into_iter().map(|own| match own {
                        Source::Wmh(obj) => Some(obj),
                        Source::Outside => None,
                    });
                    let mut own: Vec<_> = own.collect();
                    own.sort();
                    own
                };
                assert_eq!(view.beside(*obj)?, world.beside(*obj).unwrap());
                for role in Role::ALL {
                    // 同じものを外すときの順にもなるので、並びも比べる
                    let expected = world.related(*obj, *role).unwrap();
                    assert_eq!(view.related(*obj, *role)?, expected);
                }
                let expected = world.sources(*obj).unwrap();
                assert_eq!(sources(view.sources(*obj)?), sources(expected));
                if let Object::Artifact(own) = object {
                    let mut expected = world.tasks_of(own.id).unwrap();
                    expected.sort();
                    expected.dedup();
                    assert_eq!(view.tasks_of(own.id)?, expected);
                }
            }
            for ((doc, version), (body, note)) in &world.doc_versions {
                assert_eq!(view.doc_body(*doc, *version)?, Some(*body));
                let own = view.doc_text(*doc, *version)?.unwrap();
                assert_eq!((own.body, own.note), (*body, *note));
            }
            self.check_uses(view)?;
            for kind in Kind::ALL {
                let own = view.overview(*kind)?;
                let some: Vec<Ulid> = own.iter().step_by(2).map(|own| own.obj.id).collect();
                let picked: Vec<_> = own.iter().step_by(2).cloned().collect();
                assert_eq!(view.overview_of(*kind, &some)?, picked);
                let all = world.objects.iter().filter(|(obj, _)| obj.kind == *kind);
                let all: Vec<_> = all.collect();
                assert_eq!(own.len(), all.len(), "{kind:?}");
                for (own, (obj, object)) in own.iter().zip(all) {
                    let (assignee, parent) = match object {
                        Object::Goal(own) => (own.now.assignee, None),
                        Object::Task(own) => (own.now.assignee, own.now.parent),
                        _ => (None, None),
                    };
                    assert_eq!(own.obj, *obj);
                    let state = match object {
                        Object::Actor(own) => State::Life(own.now.state),
                        Object::Project(own) => State::Life(own.now.state),
                        Object::Goal(own) => State::Goal(own.now.state),
                        Object::Question(own) => State::Question(own.now.state),
                        Object::Task(own) => State::Task(own.now.state),
                        Object::Run(own) => State::Run(own.now.state),
                        Object::Report(own) => State::Report(own.now.state),
                        Object::Artifact(own) => State::Artifact(own.now.availability),
                        Object::Doc(own) => State::Doc(own.now.state),
                    };
                    assert_eq!(own.state, state, "{obj}");
                    assert_eq!(Some(own.updated), view.updated_at(*obj)?, "{obj}");
                    assert_eq!((own.assignee, own.parent), (assignee, parent), "{obj}");
                    // 公開範囲は、規則の側の決め方と同じ（WMH-17）
                    assert_eq!(own.audience, audience_of(world, object).unwrap(), "{obj}");
                }
            }
            for obj in world.objects.keys() {
                // 直接置いた分の操作は、世界には残していない
                let (own, expected) = (view.turns(*obj)?, world.turns(*obj).unwrap());
                assert_eq!(own.len(), expected.len(), "{obj}");
                for (own, mut expected) in own.into_iter().zip(expected) {
                    if expected.op == UNNAMED {
                        expected.op = own.op;
                    }
                    assert_eq!(own, expected, "{obj}");
                }
            }
            for (id, own) in &world.proxies {
                assert_eq!(View::proxy(view, *id)?.as_ref(), Some(own));
                let (obj, op) = (own.0.obj, own.0.act.op);
                assert_eq!(view.told(obj, op)?, world.told(obj, op).unwrap());
                assert_eq!(view.since(obj, op)?, world.since(obj, op).unwrap());
                for reader in [Reader::Human, Reader::Ai(provider("claude"))] {
                    let fix = remedy(view, &reader, &own.0);
                    assert_eq!(fix, Ok(remedy(world, &reader, &own.0).unwrap()));
                }
            }
            for id in &world.actors {
                let expected = world.unreviewed(*id).unwrap();
                assert_eq!(View::unreviewed(view, *id)?, expected);
                // 番のものは、選び出しから落ちない
                let Some(Object::Actor(who)) = world.objects.get(&(*id).into()) else {
                    continue;
                };
                let waiting = view.waiting_for(*id)?;
                for obj in world.objects.keys() {
                    for answered in [false, true] {
                        let turn = turn_of(world, who, *obj, answered).unwrap();
                        assert_eq!(turn_of(view, who, *obj, answered), Ok(turn));
                        assert!(turn.is_none() || waiting.contains(obj), "{who:?} {obj}");
                    }
                }
            }
            for on in &world.nodes {
                let Node::Doc(id) = on else { continue };
                let sorted = |mut all: Vec<_>| {
                    all.sort();
                    all
                };
                let expected = sorted(world.citing(*id).unwrap());
                assert_eq!(sorted(view.citing(*id)?), expected);
            }
            for own in &world.artifact_versions {
                let (artifact, version) = (own.artifact, own.version);
                assert_eq!(
                    view.artifact_version(artifact, version)?.as_ref(),
                    Some(own)
                );
                assert!(view.has_version(artifact.into(), version)?);
                let expected = world.integrated_into(artifact, version).unwrap();
                assert_eq!(view.integrated_into(artifact, version)?, expected);
                let expected = world.is_accepted(artifact, version).unwrap();
                assert_eq!(view.is_accepted(artifact, version)?, expected);
                let expected = world.is_lost(artifact.into(), Some(version)).unwrap();
                assert_eq!(
                    View::is_lost(view, artifact.into(), Some(version))?,
                    expected
                );
            }
            for (id, (own, live)) in &world.acceptances {
                let sorted = |mut all: Vec<_>| {
                    all.sort();
                    all
                };
                let users = View::users(view, *id)?;
                assert_eq!(sorted(users.clone()), sorted(world.users(*id).unwrap()));
                // 取り消した受入を使っているものは、もうない
                assert!(*live || users.is_empty(), "{own:?}");
            }
            for ((id, revision), own) in &world.criteria {
                assert_eq!(view.criterion(*id, *revision)?.as_ref(), Some(own));
                let expected = world.assessment(*id, *revision).unwrap();
                assert_eq!(view.assessment(*id, *revision)?, expected);
            }
            for ((goal, version), def) in &world.goal_versions {
                assert_eq!(view.goal_def(*goal, *version)?.as_ref(), Some(def));
            }
            for on in &world.nodes {
                if let Node::Goal(goal) = on {
                    let achieved = View::achievement(view, *goal)?;
                    assert_eq!(achieved, world.achievement(*goal).unwrap());
                    let standing = criteria_standing(view, *goal);
                    assert_eq!(standing, Ok(criteria_standing(world, *goal).unwrap()));
                }
            }
            for ((question, version), def) in &world.question_versions {
                assert_eq!(view.question_def(*question, *version)?.as_ref(), Some(def));
                let expected = world.conclusion(*question, *version).unwrap();
                assert_eq!(View::conclusion(view, *question, *version)?, expected);
            }
            for object in world.objects.values() {
                let Object::Question(own) = object else {
                    continue;
                };
                let sorted = |mut all: Vec<Node>| {
                    all.sort();
                    all
                };
                let expected = world.asked_on(own.id).unwrap();
                assert_eq!(sorted(view.asked_on(own.id)?), sorted(expected));
                let mut expected = world.answers.clone();
                expected.retain(|last| last.question == own.id);
                assert_eq!(view.answers(own.id)?, expected);
            }
            for id in world.groups.keys() {
                assert_eq!(View::group(view, *id)?, world.group(*id).unwrap());
            }
            assert_eq!(view.admins()?, world.admins().unwrap());
            for (id, own) in &world.handed {
                assert_eq!(view.handed(*id)?.as_ref(), Some(own));
            }
            for id in &world.actors {
                assert_eq!(view.entrusted(*id)?, world.entrusted(*id).unwrap());
                // 権利ではないIDでは、何も返さない
                assert_eq!(view.handed(id.0)?, None);
            }
            for on in &world.nodes {
                assert_eq!(view.grants(*on)?, world.grants(*on).unwrap());
                if let Node::Task(task) = on {
                    // 規則が使う入口で比べる。同じ名前の、保存の側の関数もあるため
                    let running = View::running(view, *task)?;
                    assert_eq!(running, world.running(*task).unwrap());
                    assert_eq!(view.accepted(*task)?, world.accepted(*task).unwrap());
                    assert_eq!(view.waits(*task)?, world.waits(*task).unwrap());
                    for (on, _) in world.dependencies(*task).unwrap() {
                        let expected = world.used_corrected(*task, on).unwrap();
                        assert_eq!(view.used_corrected(*task, on)?, expected);
                    }
                    assert_eq!(view.permits(*task)?, world.permits(*task).unwrap());
                }
                let nodes = |mut all: Vec<Node>| {
                    all.sort();
                    all
                };
                assert_eq!(nodes(view.above(*on)?), nodes(world.above(*on).unwrap()));
                assert_eq!(nodes(view.below(*on)?), nodes(world.below(*on).unwrap()));
            }
            for (id, text) in &world.texts {
                assert_eq!(view.text(*id)?.as_ref(), Some(text));
                assert_eq!(view.text_audience(*id)?, value_of_text(text));
                assert!(view.same_text(*id, &text.body)?);
                assert_eq!(view.written(*id)?, Some((text.of, text.field)));
                assert_eq!(text_value(view, *id), Ok(text_value(world, *id).unwrap()));
            }
            for (id, own) in &world.refs {
                assert_eq!(view.reference(*id)?.as_ref(), Some(own));
            }
            // 外した資料は、ないものになる
            for change in &world.changes {
                if let Change::End(End::Ref { id, .. }) = change {
                    assert_eq!(View::reference(view, *id)?, None);
                    assert_eq!(View::removed(view, *id)?, world.removed(*id).unwrap());
                }
            }

            // 少しずつ読んでも、履歴のすべてが、当てた順に一度ずつ返る
            let now = view.position()?;
            let mut position = Position { seq: 0, ..now };
            let mut events = Vec::new();
            loop {
                let next = view.changes(position, None, 7)?;
                assert!(next.items.iter().all(|own| own.seq > position.seq));
                for own in next.items {
                    let made = match &world.objects[&own.event.obj] {
                        Object::Actor(own) => own.made,
                        Object::Project(own) => own.made,
                        Object::Goal(own) => own.made,
                        Object::Task(own) => own.made,
                        Object::Doc(own) => own.made,
                        Object::Run(own) => own.made,
                        Object::Report(own) => own.made,
                        Object::Artifact(own) => own.made,
                        Object::Question(own) => own.made,
                    };
                    let origin = made.source.map(|id| world.refs[&id].2.clone());
                    assert_eq!(own.origin, origin);
                    events.push((own.event, own.act));
                }
                position = next.position;
                if next.remaining == 0 {
                    break;
                }
            }
            assert_eq!(position, now);
            assert_eq!(events, self.events);
            Ok::<_, StoreError>(())
        });
        compared.unwrap();

        let conn = self.raw();
        let mut ended = conn
            .prepare(
                "SELECT 'grants' AS place, id, ended_op, end_reason FROM grants
                 WHERE ended_op IS NOT NULL
                 UNION ALL
                 SELECT 'own_result_permits' AS place, id, ended_op, end_reason FROM own_result_permits
                 WHERE ended_op IS NOT NULL
                 UNION ALL
                 SELECT 'acceptances' AS place, id, ended_op, end_reason FROM acceptances
                 WHERE ended_op IS NOT NULL
                 UNION ALL
                 SELECT 'achievements' AS place, id, ended_op, end_reason FROM achievements
                 WHERE ended_op IS NOT NULL
                 UNION ALL
                 SELECT 'proxy_reviews' AS place, id, ended_op, end_reason FROM proxy_reviews
                 WHERE ended_op IS NOT NULL
                 UNION ALL
                 SELECT 'task_waits' AS place, id, ended_op, NULL FROM task_waits
                 WHERE ended_op IS NOT NULL
                 UNION ALL
                 SELECT 'refs' AS place, id, ended_op, NULL FROM refs
                 WHERE ended_op IS NOT NULL
                 ORDER BY place, id",
            )
            .unwrap();
        type Ended = (String, String, String, Option<String>);
        let ended = ended.query_map([], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        });
        let ended: Vec<Ended> = ended.unwrap().map(Result::unwrap).collect();
        let expected = self.ended.iter().map(|((table, id), (op, reason))| {
            let reason = reason.map(|id| id.0.to_string());
            (table.to_string(), id.to_string(), op.0.to_string(), reason)
        });
        assert_eq!(ended, expected.collect::<Vec<_>>());
    }
}
