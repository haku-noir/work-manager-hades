//! 約束の例（`contracts/wmh-io/world.py`）と同じ、IDと時刻と文章の世界。
//!
//! 中身は、`world.py` から書き出した `tests/data/world.json` から読む。コマンドでは、IDと時刻を選べず、
//! まだ扱えない操作もあるので、規則と保存の部品に直に流す。規則を通さずに書くことはしない。

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use serde_json::Value;
use sha2::{Digest, Sha256};
use wmh_rules::change::{Change, Outcome};
use wmh_rules::ids::*;
use wmh_rules::refs::{Kind, Obj, Ref};
use wmh_rules::reject::Stop;
use wmh_rules::rows::*;
use wmh_rules::*;
use wmh_store::{CosmosFile, DataRoot, DbView, Done, Input, Settings, Store, StoreError};

use super::Place;

/// 2030-04-01 09:00（UTC）
const START: u64 = 1_901_264_400_000;
/// 例の `changes` の位置にある、DBの世代
pub const GENERATION: &str = "01QAP30VM0WSGZ9J9NX2JTGCT9";
/// Actorの短い名前。`World::actors` の順
const ACTORS: [&str; 6] = ["U", "D", "L", "K", "X", "Y"];

/// 例の世界の中身
static DATA: LazyLock<Value> = LazyLock::new(|| {
    let world = include_bytes!("../../../../contracts/wmh-io/world.py");
    let world: Vec<u8> = world.iter().copied().filter(|own| *own != b'\r').collect();
    let digest: String = Sha256::digest(&world)
        .iter()
        .map(|own| format!("{own:02x}"))
        .collect();
    let data: Value = serde_json::from_str(include_str!("../data/world.json")).unwrap();
    assert_eq!(
        data["made_from"], digest,
        "make_world.py で、world.json を書き出し直す"
    );
    data
});

/// 例の対象の中身
pub fn own(key: &str) -> &'static Value {
    let own = &DATA["objects"][key];
    assert!(own.is_object(), "{key}");
    own
}

/// 例の対象の参照。版は付けない
pub fn reference(key: &str) -> String {
    obj(key).to_string()
}

fn obj(key: &str) -> Obj {
    let own = own(key);
    Obj {
        kind: Kind::from_name(own["kind"].as_str().unwrap()).unwrap(),
        id: ulid(&own["id"]),
    }
}

fn ulid(text: &Value) -> Ulid {
    Ulid::parse(text.as_str().unwrap()).unwrap()
}

fn words(key: &str, field: &str) -> Option<String> {
    own(key)[field].as_str().map(Into::into)
}

/// 短い名前の並び
fn keys(value: &'static Value) -> Vec<&'static str> {
    let all = value.as_array().into_iter().flatten();
    all.map(|own| own.as_str().unwrap()).collect()
}

/// `[短い名前, 版]` の並びを、版の付いた参照にする
fn cited(value: &Value) -> Vec<Ref> {
    let all = value.as_array().into_iter().flatten();
    let cite = |own: &Value| {
        let version = own[1].as_u64().and_then(Ver::new);
        Ref::Wmh(obj(own[0].as_str().unwrap()), version, None)
    };
    all.map(cite).collect()
}

fn goal(key: &str) -> GoalId {
    GoalId(obj(key).id)
}

fn question(key: &str) -> QuestionId {
    QuestionId(obj(key).id)
}

fn task(key: &str) -> TaskId {
    TaskId(obj(key).id)
}

/// 新しいID。`wanted` にあるものだけを、決めたIDに替える
struct Chosen {
    next: u128,
    wanted: BTreeMap<Ulid, Ulid>,
}

impl Ids for Chosen {
    fn next(&mut self) -> Ulid {
        self.next += 1;
        let id = Ulid::from_bits(self.next);
        self.wanted.get(&id).copied().unwrap_or(id)
    }
}

/// 操作に添えるもの
#[derive(Clone, Copy, Default)]
struct With<'a> {
    source: Option<&'a str>,
    /// 例の操作IDの名前か、操作ID
    op: Option<&'a str>,
    /// 判断した人。操作した人なら省く
    decided_by: Option<&'a str>,
    /// 会話の値
    ai: Option<&'a Value>,
}

fn from(source: &Value) -> With<'_> {
    With {
        source: source.as_str(),
        ..With::default()
    }
}

/// 操作で新しくできる行の、例でのID
#[derive(Default)]
struct Wanted {
    /// 作る対象
    objects: Vec<Obj>,
    /// 達成条件か受入条件。並びの順。前からあるものは、そのまま
    conditions: Vec<Ulid>,
    /// 権利、待つ理由、問いの組、代理の記録
    rows: Vec<Ulid>,
}

impl Wanted {
    fn objects(all: &[&str]) -> Self {
        Self {
            objects: all.iter().map(|key| obj(key)).collect(),
            ..Self::default()
        }
    }

    /// 代理の記録があれば、そのID
    fn proxied(told: &Value) -> Self {
        Self {
            rows: told["record_id"]
                .as_str()
                .and_then(Ulid::parse)
                .into_iter()
                .collect(),
            ..Self::default()
        }
    }

    /// 仮のIDと、例のIDの組
    fn pairs(&self, outcome: &Outcome) -> BTreeMap<Ulid, Ulid> {
        let mut pairs = BTreeMap::new();
        let mut pair = |made: Ulid, wanted: Ulid| {
            if made != wanted {
                pairs.insert(made, wanted);
            }
        };
        // 同じ種類のものは、並びの順
        let mut wanted = self.objects.clone();
        for made in outcome.items.iter().filter(|own| own.made) {
            let at = wanted.iter().position(|own| own.kind == made.obj.kind);
            if let Some(at) = at {
                pair(made.obj.id, wanted.remove(at).id);
            }
        }
        for change in &outcome.changes {
            let conditions: Vec<Ulid> = match change {
                Change::Make(Object::Goal(own)) => {
                    let def = own.now.draft.iter().flat_map(|own| &own.criteria);
                    def.map(|own| own.0.0).collect()
                }
                Change::Make(Object::Task(own)) => {
                    let def = own.now.draft.iter().flat_map(|own| &own.conditions);
                    def.map(|own| own.0.0).collect()
                }
                Change::Add(Fixed::TaskVersion { def, .. }) => {
                    def.conditions.iter().map(|own| own.0.0).collect()
                }
                Change::Make(Object::Question(Question {
                    group: Some(group), ..
                })) => {
                    self.rows.iter().for_each(|row| pair(group.0, *row));
                    continue;
                }
                Change::Add(Fixed::Grant(own)) => {
                    self.rows.iter().for_each(|row| pair(own.id.0, *row));
                    continue;
                }
                Change::Add(Fixed::Proxy(own)) => {
                    self.rows.iter().for_each(|row| pair(own.id.0, *row));
                    continue;
                }
                Change::Add(Fixed::Wait(own)) => {
                    self.rows.iter().for_each(|row| pair(own.id.0, *row));
                    continue;
                }
                _ => continue,
            };
            for (made, wanted) in conditions.into_iter().zip(&self.conditions) {
                pair(made, *wanted);
            }
        }
        pairs
    }
}

pub struct World {
    pub store: Store,
    used: u128,
    /// 利用者、ディレクター、リード、実装担当、索引作り、ACZの自動処理
    pub actors: Vec<ActorId>,
}

impl World {
    /// Actorだけの世界
    pub fn new(place: &Place) -> Self {
        Self::at(&place.root())
    }

    fn at(root: &Path) -> Self {
        let mut own = Self::open(root);
        let first = Init {
            admin_name: words("U", "title").unwrap(),
            channel: Channel::Cli,
            at: Time(START),
            op: OpId(Ulid::from_bits(1)),
            conversation: Conversation::NotGiven,
        };
        let input = Input::new("init", &Value::Null);
        let wanted = BTreeMap::from([(Ulid::from_bits(11), obj("U").id)]);
        let mut ids = Chosen { next: 10, wanted };
        let work = |view: &DbView| init(view, &mut ids, &first);
        let (generation, reader) = (Ulid::parse(GENERATION).unwrap(), &Reader::Human);
        let settings = CosmosFile::Same;
        let made = own
            .store
            .init(generation, first.op, reader, &input, settings, work);
        made.unwrap();
        for key in &ACTORS[1..] {
            let kind = words(key, "actor_kind").unwrap();
            let add = Op::ActorAdd(ActorAdd {
                name: words(key, "title").unwrap(),
                kind: ActorKind::from_name(&kind).unwrap(),
                admin: false,
            });
            let by = words(key, "by").unwrap();
            own.add(&by, key, add);
        }
        own
    }

    fn open(root: &Path) -> Self {
        let root = DataRoot::new(root.into()).unwrap();
        Self {
            store: Store::new(&root, &Settings::default()),
            used: 1 << 64,
            actors: ACTORS.map(|key| ActorId(obj(key).id)).into(),
        }
    }

    /// 例の世界のすべて。1回だけ作り、写して使う
    pub fn full(place: &Place) -> Self {
        static MADE: LazyLock<Vec<(PathBuf, Vec<u8>)>> = LazyLock::new(|| {
            let place = Place::new();
            World::new(&place).fill();
            let mut files = Vec::new();
            read_all(&place.root(), Path::new(""), &mut files);
            files
        });
        for (name, bytes) in MADE.iter() {
            let to = place.root().join(name);
            fs::create_dir_all(to.parent().unwrap()).unwrap();
            fs::write(to, bytes).unwrap();
        }
        let mut own = Self::open(&place.root());
        // 作るときに使ったIDと重ねない
        own.used = 1 << 72;
        own
    }

    /// `by` 番目のActorが、`minute` 分に行う
    pub fn step(&mut self, by: usize, minute: u64, op: Op) -> wmh_store::Reply {
        self.act(ACTORS[by], minute, With::default(), &Wanted::default(), op)
    }

    /// `step` と同じで、操作IDを、例の名前のものにする
    pub fn step_named(&mut self, by: usize, minute: u64, name: &str, op: Op) -> wmh_store::Reply {
        let with = With {
            op: Some(name),
            ..With::default()
        };
        self.act(ACTORS[by], minute, with, &Wanted::default(), op)
    }

    /// 例の対象を1つ、例の時刻と発端で作る
    fn add(&mut self, by: &str, key: &str, op: Op) -> wmh_store::Reply {
        let wanted = Wanted::objects(&[key]);
        let own = own(key);
        let minute = own["created"].as_u64().unwrap();
        self.act(by, minute, from(&own["source"]), &wanted, op)
    }

    fn plain(&mut self, by: &str, minute: u64, op: Op) -> wmh_store::Reply {
        self.act(by, minute, With::default(), &Wanted::default(), op)
    }

    fn act(
        &mut self,
        by: &str,
        minute: u64,
        with: With,
        wanted: &Wanted,
        op: Op,
    ) -> wmh_store::Reply {
        self.used += 1000;
        let named = |name| Ulid::parse(name).unwrap_or_else(|| ulid(&DATA["ops"][name]));
        let request = Request {
            given: Given {
                actor_arg: Some(ActorId(obj(by).id)),
                reader_arg: Some(match by {
                    "U" => Reader::Human,
                    _ => Reader::Ai(Provider::parse("claude").unwrap()),
                }),
                ..Given::default()
            },
            decided_by: with.decided_by.map(|own| ActorId(obj(own).id)),
            channel: Channel::Cli,
            source: with.source.and_then(Ref::parse),
            at: Time(START + minute * 60_000),
            op: OpId(with.op.map_or(Ulid::from_bits(self.used), named)),
            conversation: match with.ai {
                Some(value) => Conversation::Value(no_codex(value)),
                None => Conversation::NotGiven,
            },
        };
        let next = self.used;
        let decided = |view: &DbView, wanted| -> Result<_, Stop<StoreError>> {
            decide(view, &mut Chosen { next, wanted }, &request, &op)
        };
        // 一度判断して、どのIDを例のものに替えるかを決める
        let work = |view: &DbView| {
            let first = decided(view, BTreeMap::new())?;
            decided(view, wanted.pairs(&first))
        };
        let input = Input::new("test", &Value::Null);
        let done = self.store.change(&request, &input, work);
        match done.unwrap_or_else(|stop| panic!("{by} {minute}: {op:?}\n{stop:?}")) {
            Done::Applied(own) => own,
            Done::Replayed(_) => panic!("操作IDが重なった"),
        }
    }

    // ---- 例の世界を作る ----

    pub fn project(&mut self) {
        let add = ProjectAdd {
            title: words("P", "title").unwrap(),
            summary: words("P", "summary"),
            ..ProjectAdd::default()
        };
        self.add("U", "P", Op::ProjectAdd(add));
    }

    fn fill(&mut self) {
        self.project();
        for key in ["N6", "N4", "N5", "N3", "N2", "N1"] {
            self.doc(key);
        }
        self.film();
        // 映像に結ぶ文書と、結ぶ版と箇所
        for (from, place) in [("N5", "2#t=500-520"), ("N4", "1#t=505-515")] {
            let link = LinkStep {
                from: obj(from),
                expect: None,
                to: Ref::parse(&format!("{}@{place}", obj("A3"))).unwrap(),
                role: LinkRole::Related,
            };
            let minute = own(from)["updated"].as_u64().unwrap();
            self.plain("L", minute, Op::LinkAdd(link));
        }
        for key in ["G1", "G2", "G3", "G4", "G5", "G6", "G7"] {
            self.goal(key);
        }
        for key in ["T1", "T2", "T3", "T4", "T5", "T6", "T7", "T8", "T9"] {
            self.task(key);
        }
        for key in ["T10", "T11", "T12", "T13", "T14"] {
            self.task(key);
        }
        for key in ["Q2", "Q3", "Q4", "Q5", "Q6", "Q8"] {
            self.questions(&[key]);
        }
        self.questions(&["Q7", "Q9"]);
        for key in ["G3", "G6"] {
            self.retitle(key, 0);
        }
        // 報告が受け入れられてから、目標を評価する
        self.retitle("G2", 1);
        self.assess(
            "G2",
            95,
            With {
                op: Some("h6"),
                ..With::default()
            },
        );
        for key in ["T1", "T3", "T4", "T7", "T8", "T9", "T13"] {
            self.retitle(key, 0);
        }
        for (key, own) in DATA["objects"].as_object().unwrap() {
            assert_eq!(self.rev(key), own["rev"].as_u64().unwrap(), "{key}");
        }
    }

    fn rev(&self, key: &str) -> u64 {
        let own = self.store.read(|view| view.object(obj(key))).unwrap();
        match own.unwrap() {
            Object::Project(own) => own.now.rev,
            Object::Actor(own) => own.now.rev,
            Object::Goal(own) => own.now.held.rev,
            Object::Question(own) => own.now.held.rev,
            Object::Task(own) => own.now.held.rev,
            Object::Run(own) => own.now.rev,
            Object::Report(own) => own.now.rev,
            Object::Artifact(own) => own.now.held.rev,
            Object::Doc(own) => own.now.held.rev,
        }
        .0
    }

    /// 題を直して、更新番号を、例の番号の `before` 手前にする。最後に、例の題にする
    fn retitle(&mut self, key: &str, before: u64) {
        let own = own(key);
        let last = own["rev"].as_u64().unwrap() - before;
        let minute = own["updated"].as_u64().unwrap();
        for now in self.rev(key) + 1..=last {
            let title = match now == last {
                true => words(key, "title").unwrap(),
                false => format!("仮の題 {now}"),
            };
            let op = match own["kind"] == "goal" {
                true => Op::GoalEdit(GoalEdit {
                    title: Some(title),
                    ..edit_goal(key)
                }),
                false => Op::TaskEdit(TaskEdit {
                    title: Some(title),
                    ..edit_task(key)
                }),
            };
            self.plain(&words(key, "owner").unwrap(), minute, op);
        }
    }

    /// 文書。版と更新番号は、本文と要点を直して合わせる。途中で失われた版は、作れない
    fn doc(&mut self, key: &str) {
        let (own, by) = (own(key), words(key, "by").unwrap());
        let (body, summary) = (words(key, "body").unwrap(), words(key, "summary"));
        let versions = own["version"].as_u64().unwrap();
        let revs = own["rev"].as_u64().unwrap();
        let state = |own: Option<String>| DocState::from_name(&own.unwrap());
        let replaced = own["replaced_by"].is_string();
        let add = DocAdd {
            title: words(key, "title").unwrap(),
            summary: summary.clone(),
            body: match (versions, key) {
                (1, _) => body.clone(),
                // 二つの版の違いを示す例に合わせる
                (_, "N1") => {
                    let (now, first) = (
                        "日付なしとする。ファイルの更新日は使わない。",
                        "ファイルの更新日を使う。",
                    );
                    assert!(body.contains(now));
                    body.replace(now, first)
                }
                _ => "初めの本文".into(),
            },
            state: match replaced {
                true => Some(DocState::Current),
                false => state(words(key, "state")),
            },
            projects: vec![ProjectId(obj("P").id)],
            ai: limits(key),
            external: None,
            derived_from: Vec::new(),
        };
        self.add(&by, key, Op::DocAdd(add));
        let revise = |body: Option<String>, summary: Option<String>| DocRevise {
            doc: DocId(obj(key).id),
            expect: None,
            title: None,
            body,
            summary,
            projects: None,
            state: None,
            replaced_by: None,
            note: None,
            derived_from: Vec::new(),
        };
        let updated = own["updated"].as_u64().unwrap();
        // 置き換えと、`N6` から `N1`、`N4` と `N5` から映像への結び付きは、相手を作ってから行う
        let bumps = match key {
            _ if replaced => 0,
            "N6" => revs - versions - 1,
            "N4" | "N5" => 0,
            _ => revs - versions,
        };
        for no in 1..=bumps {
            let text = if no == bumps {
                summary.clone()
            } else {
                Some(format!("仮の要点 {no}"))
            };
            // 最後の回に要点が変わるように、その前を仮のものにする
            let text = if bumps == 1 {
                Some("仮の要点".into())
            } else {
                text
            };
            self.revise(&by, updated, revise(None, text));
        }
        for version in 2..=versions {
            let last = version == versions;
            let text = if last {
                body.clone()
            } else {
                format!("第{version}版の本文")
            };
            let summary = summary.clone().filter(|_| last && bumps == 1);
            self.revise(&by, updated, revise(Some(text), summary));
        }
        if key == "N1" {
            let next = DocRevise {
                doc: DocId(obj("N2").id),
                replaced_by: Some(DocId(obj("N1").id)),
                ..revise(None, None)
            };
            self.revise("L", 42, next);
            let link = LinkStep {
                from: obj("N6"),
                expect: None,
                to: Ref::parse(&format!("{}@2#line=3-5", obj("N1"))).unwrap(),
                role: LinkRole::Related,
            };
            self.plain("L", 19, Op::LinkAdd(link));
        }
    }

    /// 今の更新番号を付けて直す
    fn revise(&mut self, by: &str, minute: u64, revise: DocRevise) {
        let own = self
            .store
            .read(|view| view.object(revise.doc.into()))
            .unwrap();
        let Some(Object::Doc(own)) = own else {
            panic!("文書がない")
        };
        let expect = Some(own.now.held.rev);
        self.plain(by, minute, Op::DocRevise(DocRevise { expect, ..revise }));
    }

    /// 試写の映像。実行のない成果物
    fn film(&mut self) {
        let content = |version: &str, availability| ArtifactContent {
            place: Some(own("A3")["places"][version].as_str().unwrap().into()),
            digest: None,
            made_from: None,
            availability,
        };
        let add = ArtifactAdd {
            title: words("A3", "title").unwrap(),
            summary: words("A3", "summary"),
            kind: words("A3", "akind").unwrap(),
            content: content("1", None),
            ai: None,
            external: None,
            derived_from: Vec::new(),
        };
        self.add("L", "A3", Op::ArtifactAdd(add));
        // 第2版は、確かめる前に足し、後で確かめる
        for availability in [Availability::Unverified, Availability::Available] {
            let next = ArtifactVersionAdd {
                artifact: ArtifactId(obj("A3").id),
                expect: None,
                content: content("2", Some(availability)),
            };
            self.plain("L", 24, Op::ArtifactVersion(next));
        }
    }

    fn goal(&mut self, key: &str) {
        let (own, owner) = (own(key), words(key, "owner").unwrap());
        let criteria = own["criteria"].as_array().unwrap();
        let input = |row: &Value| CriterionInput {
            id: None,
            text: row["text"].as_str().unwrap().into(),
            requires: match &DATA["requires"][row["key"].as_str().unwrap()] {
                Value::Array(all) => {
                    Some(all.iter().map(|own| goal(own.as_str().unwrap())).collect())
                }
                _ => None,
            },
        };
        let add = GoalAdd {
            title: words(key, "title").unwrap(),
            summary: words(key, "summary"),
            fields: GoalFields {
                outcome: words(key, "outcome"),
                scope: words(key, "scope"),
                out_of_scope: words(key, "out"),
                criteria: Some(criteria.iter().map(input).collect()),
            },
            requester: Some(ActorId(obj(&owner).id)),
            assignee: words(key, "assignee").map(|own| ActorId(obj(&own).id)),
            projects: vec![ProjectId(obj("P").id)],
            ..GoalAdd::default()
        };
        // 後で直して、例の番号に合わせるもの
        let add = match key {
            "G1" | "G5" | "G7" => add,
            _ => GoalAdd {
                title: "初めの題".into(),
                ..add
            },
        };
        let wanted = Wanted {
            conditions: criteria.iter().map(|own| ulid(&own["id"])).collect(),
            ..Wanted::objects(&[key])
        };
        let minute = own["created"].as_u64().unwrap();
        let by = words(key, "by").unwrap();
        self.act(&by, minute, from(&own["source"]), &wanted, Op::GoalAdd(add));
        if own["version"].is_null() {
            return;
        }
        let step = GoalStep {
            goal: goal(key),
            expect: None,
        };
        self.plain(&owner, minute, Op::GoalStart(step));
        self.grants(key);
        match key {
            "G4" => {
                self.retitle(key, 1);
                let turn = GoalTurn {
                    goal: goal(key),
                    expect: None,
                    reason: "今は行わない".into(),
                };
                self.plain(&owner, 40, Op::GoalAbandon(turn));
            }
            "G7" => {
                let more = &own["criteria"][0]["rest"][3];
                let with = With {
                    source: more["source"].as_str(),
                    op: more["op"].as_str(),
                    decided_by: Some("U"),
                    ai: None,
                };
                let assess = Op::GoalAssess(assessment(key));
                let (by, minute) = (
                    more["recorded"].as_str().unwrap(),
                    more["at"].as_u64().unwrap(),
                );
                self.act(by, minute, with, &Wanted::proxied(more), assess);
            }
            "G5" => {
                // 初めは分からないとし、後で、満たしたとする
                let mut first = assessment(key);
                (first.result, first.evidence) = (Assessed::Unknown, Vec::new());
                self.plain("L", 28, Op::GoalAssess(first));
                self.assess(key, 28, With::default());
                let achieve = GoalAchieve {
                    goal: goal(key),
                    expect: Some(Rev(self.rev(key))),
                    note: None,
                };
                let with = With {
                    op: Some("judged-U-29"),
                    ..With::default()
                };
                let none = Wanted::default();
                self.act(&owner, 29, with, &none, Op::GoalAchieve(achieve));
            }
            _ => {}
        }
    }

    fn assess(&mut self, key: &str, minute: u64, with: With) {
        let op = Op::GoalAssess(assessment(key));
        self.act("L", minute, with, &Wanted::default(), op);
    }

    /// `on` について任せた権利を、例のIDで任せる
    fn grants(&mut self, on: &str) {
        for own in DATA["grants"].as_array().unwrap() {
            if own["on"] != on {
                continue;
            }
            let [from, to] = ["from", "to"].map(|key| own[key].as_str().unwrap());
            let right = Right::from_name(own["right"].as_str().unwrap()).unwrap();
            let give = GrantGive {
                may_delegate: own["may_delegate"].as_bool().unwrap(),
                ..grant(on, right, to)
            };
            let wanted = Wanted {
                rows: vec![ulid(&own["id"])],
                ..Wanted::default()
            };
            let minute = own["minute"].as_u64().unwrap();
            // 例の履歴と、操作IDまで合わせる権利
            let with = With {
                op: (own["key"] == "g1").then_some("hg1"),
                ..With::default()
            };
            self.act(from, minute, with, &wanted, Op::GrantGive(give));
        }
    }

    fn task(&mut self, key: &str) {
        let (own, owner) = (own(key), words(key, "owner").unwrap());
        let (minute, version) = (own["created"].as_u64().unwrap(), own["version"].as_u64());
        let conditions = own["conditions"].as_array().unwrap();
        // 第2版のあるものは、初めは条件を1つにし、後で例のとおりにする
        let first = if version == Some(2) {
            &conditions[..1]
        } else {
            conditions
        };
        let definition = |conditions: &[Value], inputs: &Value| TaskFields {
            purpose: words(key, "purpose"),
            scope: words(key, "scope"),
            out_of_scope: words(key, "out"),
            conditions: Some(
                conditions
                    .iter()
                    .map(|own| own["text"].as_str().unwrap().into())
                    .collect(),
            ),
            inputs: Some(cited(inputs)),
            integrate_into: words(key, "into"),
        };
        // 参照する資料の新しい版は、第2版で挙げる
        let inputs = if version == Some(2) {
            &Value::Null
        } else {
            &own["inputs"]
        };
        // 題を直して番号を合わせるものは、初めの題を変えておく
        let fixed = ["T5", "T11", "T12", "T14"].contains(&key);
        let title = if fixed {
            words(key, "title")
        } else {
            Some("初めの題".into())
        };
        let actor = |field| words(key, field).map(|own| ActorId(obj(&own).id));
        let add = TaskAdd {
            title: title.unwrap(),
            summary: words(key, "summary"),
            fields: definition(first, inputs),
            requester: actor("owner"),
            assignee: actor("assignee"),
            parent: words(key, "parent").map(|own| task(&own)),
            goals: keys(&own["goals"]).into_iter().map(goal).collect(),
            projects: vec![ProjectId(obj("P").id)],
            ai: limits(key),
            ..TaskAdd::default()
        };
        let ids = |rows: &[Value]| rows.iter().map(|own| ulid(&own["id"])).collect();
        let wanted = |rows: &[Value]| Wanted {
            conditions: ids(rows),
            ..Wanted::objects(&[key])
        };
        // 例の履歴と、操作IDまで合わせるのは、T2だけ
        let named = |name, source| With {
            op: (key == "T2").then_some(name),
            source,
            ..With::default()
        };
        let with = named("h1", own["source"].as_str());
        let by = words(key, "by").unwrap();
        self.act(&by, minute, with, &wanted(first), Op::TaskAdd(add));
        // T1は、依頼して第1版になった後で任せる。ほかは、下書きのうちに任せる
        let entrusted_later = key == "T1";
        if !entrusted_later {
            self.grants(key);
        }
        if version.is_none() {
            return;
        }
        let step = || TaskStep {
            task: task(key),
            expect: None,
        };
        let [ready, take] = match key {
            "T2" => [43, 45],
            "T12" => [own["updated"].as_u64().unwrap(); 2],
            _ => [minute; 2],
        };
        let turn = "acz:thread/01QAP30VM0P3WHJWZ8S2GTZJ0Y#turn=8";
        let with = named("h2", (key == "T2").then_some(turn));
        self.act(
            &owner,
            ready,
            with,
            &Wanted::default(),
            Op::TaskReady(step()),
        );
        let state = own["state"].as_str().unwrap();
        if ["in_progress", "in_review", "done"].contains(&state) {
            let with = named(
                "h8",
                self::own("E1")["source"].as_str().filter(|_| key == "T2"),
            );
            let worker = words(key, "assignee").unwrap();
            self.act(
                &worker,
                take,
                with,
                &Wanted::default(),
                Op::TaskTake(step()),
            );
        }
        if entrusted_later {
            self.grants(key);
        }
        // 初めの版で行った実行
        let runs = keys(&own["runs"]);
        for run in runs.iter().filter(|run| self::own(run)["tver"] == 1) {
            if key == "T8" {
                continue;
            }
            self.run(run);
        }
        if version == Some(2) {
            let edit = TaskEdit {
                fields: definition(conditions, &own["inputs"]),
                ..edit_task(key)
            };
            let turn = "acz:thread/01QAP30VM0P3WHJWZ8S2GTZJ0Y#turn=12";
            let with = named("h4", (key == "T2").then_some(turn));
            let minute = if key == "T2" { 62 } else { 60 };
            self.act(
                &owner,
                minute,
                with,
                &wanted(conditions),
                Op::TaskEdit(edit),
            );
        }
        match key {
            "T2" => {
                self.retitle_at(key, 2, 62);
                self.run("E2");
            }
            "T3" => {
                self.questions(&["Q1"]);
                let wait = &own["waits"][0];
                let wanted = Wanted {
                    rows: vec![ulid(&wait["id"])],
                    ..Wanted::default()
                };
                let step = WaitStep::Add {
                    kind: WaitKind::Question,
                    on: Some(question("Q1")),
                    text: None,
                    blocks: true,
                };
                let wait = TaskWait {
                    task: task(key),
                    expect: None,
                    step,
                };
                self.act("L", 70, With::default(), &wanted, Op::TaskWait(wait));
                let depend = TaskDepend {
                    task: task(key),
                    expect: None,
                    on: task("T2"),
                    kind: DependKind::Integrated,
                    remove: false,
                    reason: None,
                };
                self.plain("L", 70, Op::TaskDepend(depend));
            }
            "T6" => {
                self.retitle_at(key, 1, 70);
                let accept = TaskAccept {
                    task: task(key),
                    expect: Some(Rev(self.rev(key))),
                    report: ReportId(obj("R4").id),
                    meets_current: false,
                    note: None,
                };
                let with = With {
                    source: Some("acz:thread/01QAP30VM0P3WHJWZ8S2GTZJ0Y#turn=15"),
                    op: Some("judged-L-75"),
                    ..With::default()
                };
                self.act("L", 75, with, &Wanted::default(), Op::TaskAccept(accept));
                self.integrated();
            }
            "T14" => {
                let accept = TaskAccept {
                    task: task(key),
                    expect: Some(Rev(self.rev(key))),
                    report: ReportId(obj("R8").id),
                    meets_current: false,
                    note: None,
                };
                self.plain("U", 57, Op::TaskAccept(accept));
                // 作業は codex に送れないまま、報告だけを緩める
                let loosen = Visibility {
                    targets: vec![(obj("R8"), None)],
                    ai: Some(Ai::new(Permission::Allow, BTreeMap::new())),
                    external: None,
                    linked: None,
                    reason: None,
                };
                let with = With {
                    op: Some("h-loosen-R8"),
                    ..With::default()
                };
                self.act("U", 60, with, &Wanted::default(), Op::Visibility(loosen));
            }
            // 下のT9を作った後で、実行する。番号は、題を直さなくても合う
            "T9" => self.run("E6"),
            "T10" => {
                self.retitle(key, 1);
                let cancel = TaskCancel {
                    task: task(key),
                    expect: None,
                    reason: "後回しにする".into(),
                    keep: Vec::new(),
                    end_runs: false,
                };
                self.plain("U", 45, Op::TaskCancel(cancel));
            }
            _ => {}
        }
    }

    /// 一度に尋ねた問いと、直したこと、届いた答え、確定した答え、反映した場所、取り下げ
    fn questions(&mut self, all: &[&str]) {
        let first = own(all[0]);
        let ask = QuestionAsk {
            group_title: first["group"][1].as_str().map(Into::into),
            questions: all.iter().map(|key| draft(key)).collect(),
        };
        let wanted = Wanted {
            rows: first["group_id"]
                .as_str()
                .and_then(Ulid::parse)
                .into_iter()
                .collect(),
            ..Wanted::objects(all)
        };
        let (by, minute) = (
            words(all[0], "by").unwrap(),
            first["created"].as_u64().unwrap(),
        );
        self.act(
            &by,
            minute,
            from(&first["source"]),
            &wanted,
            Op::QuestionAsk(ask),
        );
        for key in all {
            self.follow(key);
        }
    }

    fn follow(&mut self, key: &str) {
        let (own, by) = (own(key), words(key, "by").unwrap());
        let answers = own["answers"].as_array().unwrap();
        self.answers(key, answers.iter().filter(|own| own["row"][3] == 1));
        if let Some(minute) = own["edited"].as_u64() {
            let edit = QuestionEdit {
                question: question(key),
                expect: None,
                title: None,
                summary: None,
                text: words(key, "text"),
                options: None,
                recommended: None,
                recommended_reason: None,
                targets: None,
                links: None,
                person_only: None,
                derived_from: Vec::new(),
            };
            self.plain(&by, minute, Op::QuestionEdit(edit));
            self.answers(key, answers.iter().filter(|own| own["row"][3] == 2));
        }
        let told = &own["conclusion"];
        if !told.is_null() {
            let item = ConcludeItem {
                question: question(key),
                expect: Some(Rev(self.rev(key))),
                answer: ConclusionInput {
                    choice: told["choice"].as_u64().map(|own| own as u32),
                    text: told["text"].as_str().map(Into::into),
                    ..ConclusionInput::default()
                },
                for_old_target: false,
            };
            let with = With {
                source: told["source"].as_str(),
                op: told["op"].as_str(),
                decided_by: told["decided"].as_str(),
                ai: Some(&told["ai"]).filter(|own| own.is_object()),
            };
            let (by, minute) = (
                told["recorded"].as_str().unwrap(),
                told["at"].as_u64().unwrap(),
            );
            let conclude = Op::QuestionConclude(QuestionConclude { items: vec![item] });
            self.act(by, minute, with, &Wanted::proxied(told), conclude);
        }
        for to in keys(&own["reflected"]) {
            let link = LinkStep {
                from: obj(key),
                expect: None,
                to: Ref::parse(to).unwrap(),
                role: LinkRole::ReflectedIn,
            };
            self.plain(&by, own["updated"].as_u64().unwrap(), Op::LinkAdd(link));
        }
        let gone = &own["withdrawn"];
        if let Some(minute) = gone["at"].as_u64() {
            let turn = QuestionTurn {
                question: question(key),
                expect: None,
                reason: gone["reason"].as_str().unwrap().into(),
            };
            self.plain(&by, minute, Op::QuestionWithdraw(turn));
        }
    }

    fn answers(&mut self, key: &str, all: impl Iterator<Item = &'static Value>) {
        for own in all {
            let (row, more) = (&own["row"], &own["row"][5]);
            let evidence = keys(&more["evidence"]).into_iter();
            let answer = QuestionAnswer {
                question: question(key),
                expect: None,
                kind: AnswerKind::from_name(row[0].as_str().unwrap()).unwrap(),
                text: row[1].as_str().unwrap().into(),
                evidence: evidence.map(|own| Ref::parse(own).unwrap()).collect(),
            };
            let by = row[2].as_str().unwrap();
            let with = With {
                source: more["source"].as_str(),
                op: own["op"].as_str(),
                decided_by: Some(by),
                ai: None,
            };
            let recorder = more["recorded"].as_str().unwrap_or(by);
            let (minute, wanted) = (row[4].as_u64().unwrap(), Wanted::proxied(&own["more"]));
            self.act(recorder, minute, with, &wanted, Op::QuestionAnswer(answer));
        }
    }

    /// [`World::retitle`] と同じ。時刻を選ぶ
    fn retitle_at(&mut self, key: &str, before: u64, minute: u64) {
        let last = own(key)["rev"].as_u64().unwrap() - before;
        for now in self.rev(key) + 1..=last {
            let title = match now == last {
                true => words(key, "title").unwrap(),
                false => format!("仮の題 {now}"),
            };
            let edit = TaskEdit {
                title: Some(title),
                ..edit_task(key)
            };
            self.plain(&words(key, "owner").unwrap(), minute, Op::TaskEdit(edit));
        }
    }

    /// 実行と、あれば、その報告、差し戻し
    fn run(&mut self, key: &str) {
        let run = own(key);
        let (on, worker) = (words(key, "task").unwrap(), words(key, "executor").unwrap());
        let step = TaskStep {
            task: task(&on),
            expect: None,
        };
        self.add(&worker, key, Op::RunStart(step));
        let Some(report) = words(key, "report") else {
            return;
        };
        let own = own(&report);
        let listed = own["artifacts"].as_array().unwrap().iter();
        let listed = listed.map(|row| {
            let (key, version) = (row[0].as_str().unwrap(), row[1].as_u64().unwrap());
            let own = self::own(key);
            let content = ArtifactContent {
                place: own["places"][version.to_string()].as_str().map(Into::into),
                digest: None,
                made_from: None,
                availability: None,
            };
            match version {
                1 => ReportedArtifact::New {
                    title: own["title"].as_str().unwrap().into(),
                    kind: own["akind"].as_str().unwrap().into(),
                    content,
                },
                _ => ReportedArtifact::Version {
                    artifact: ArtifactId(obj(key).id),
                    content,
                },
            }
        });
        let checks = own["checks"].as_array().unwrap().iter().map(|row| {
            let name = row[0].as_str().unwrap();
            let on = self::own(&on);
            let mut listed = on["conditions"].as_array().unwrap().iter();
            let listed = listed.find(|own| own["key"] == name).unwrap();
            CheckInput {
                condition: ConditionId(Ulid::parse(listed["id"].as_str().unwrap()).unwrap()),
                result: Assessed::from_name(row[1].as_str().unwrap()).unwrap(),
                how: row[2].as_str().map(Into::into),
            }
        });
        let op = Op::RunReport(RunReport {
            on: Reported::Run(RunId(obj(key).id)),
            expect: None,
            result: Ending::from_name(run["state"].as_str().unwrap()).unwrap(),
            summary: words(&report, "summary").unwrap(),
            body: words(&report, "body").unwrap(),
            checks: checks.collect(),
            checked: words(&report, "checked"),
            unchecked: words(&report, "unchecked"),
            artifacts: listed.collect(),
            corrects: None,
            executor: None,
            ai: None,
            external: None,
            derived_from: Vec::new(),
        });
        let made = own["artifacts"][0][0].as_str();
        let wanted: Vec<&str> = [Some(report.as_str()), made]
            .into_iter()
            .flatten()
            .collect();
        let with = With {
            source: own["source"].as_str(),
            op: match key {
                "E1" => Some("h10"),
                "E2" => Some("h5"),
                _ => None,
            },
            ..With::default()
        };
        let minute = run["end"].as_u64().unwrap();
        self.act(&worker, minute, with, &Wanted::objects(&wanted), op);
        if own["returned"].is_object() {
            let told = &own["returned"];
            let back = TaskReturn {
                task: task(&on),
                expect: Some(Rev(self.rev(&on))),
                reason: told["reason"].as_str().unwrap().into(),
            };
            let with = With {
                source: told["source"].as_str(),
                op: told["op"].as_str(),
                ..With::default()
            };
            let minute = told["at"].as_u64().unwrap();
            let by = told["by"].as_str().unwrap();
            self.act(by, minute, with, &Wanted::default(), Op::TaskReturn(back));
        }
    }

    /// 取り込み中の表示を、取り込んだことを記録する
    fn integrated(&mut self) {
        let row = &own("A2")["integrated"][0];
        let op = ArtifactIntegrated {
            artifact: ArtifactId(obj("A2").id),
            version: Ver::new(1).unwrap(),
            expect: None,
            into: row[1].as_str().unwrap().into(),
            integrated_as: Ref::parse(row[2].as_str().unwrap()).unwrap(),
        };
        self.plain("L", row[3].as_u64().unwrap(), Op::ArtifactIntegrated(op));
    }
}

/// codex に送れない例なら、その値
fn limits(key: &str) -> Option<Ai> {
    let value = &own(key)["ai"];
    (value["except"]["codex"] == "deny").then(|| no_codex(value))
}

/// 例の問いの、尋ねたときの姿
fn draft(key: &str) -> QuestionDraft {
    let own = own(key);
    let options = keys(&own["options"]).into_iter();
    let options = options.map(|label| OptionInput {
        label: label.into(),
        text: None,
    });
    let text = own["texts"]["1"].as_str().or(own["text"].as_str());
    QuestionDraft {
        kind: QuestionKind::from_name(own["qkind"].as_str().unwrap()).unwrap(),
        to: words(key, "to").map(|own| ActorId(obj(&own).id)),
        title: words(key, "title").unwrap(),
        summary: words(key, "summary"),
        text: text.unwrap().into(),
        options: options.collect(),
        recommended: own["recommended"].as_u64().map(|own| own as u32),
        recommended_reason: words(key, "reason"),
        targets: cited(&own["targets"]),
        links: keys(&own["links"])
            .into_iter()
            .map(|on| Node::Task(task(on)))
            .collect(),
        person_only: own["person_only"].as_bool().unwrap(),
        requester: None,
        ai: None,
        external: None,
        derived_from: Vec::new(),
        conclusion: None,
    }
}

/// codex に送れない値
fn no_codex(value: &Value) -> Ai {
    assert_eq!(value["except"]["codex"], "deny");
    let codex = Provider::parse("codex").unwrap();
    Ai::new(Permission::Allow, [(codex, Permission::Deny)].into())
}

/// 例にある評価
fn assessment(key: &str) -> GoalAssess {
    let row = &own(key)["criteria"][0];
    GoalAssess {
        goal: goal(key),
        expect: None,
        criterion: CriterionId(ulid(&row["id"])),
        result: Assessed::from_name(row["rest"][0].as_str().unwrap()).unwrap(),
        evidence: cited(&row["rest"][1]),
        note: row["rest"][3]["note"].as_str().map(Into::into),
    }
}

fn grant(on: &str, right: Right, to: &str) -> GrantGive {
    GrantGive {
        on: match obj(on).kind {
            Kind::Goal => Node::Goal(goal(on)),
            _ => Node::Task(task(on)),
        },
        expect: None,
        power: Power::Right(right),
        to: ActorId(obj(to).id),
        may_delegate: false,
        on_behalf_of: None,
    }
}

/// 何も変えない直し
fn edit_goal(key: &str) -> GoalEdit {
    GoalEdit {
        goal: goal(key),
        expect: None,
        title: None,
        summary: None,
        fields: GoalFields::default(),
        requester: None,
        assignee: None,
        projects: None,
        derived_from: Vec::new(),
        reason: None,
    }
}

fn edit_task(key: &str) -> TaskEdit {
    TaskEdit {
        task: task(key),
        expect: None,
        title: None,
        summary: None,
        fields: TaskFields::default(),
        requester: None,
        assignee: None,
        parent: None,
        goals: None,
        projects: None,
        derived_from: Vec::new(),
        reason: None,
    }
}

/// フォルダの下の、すべてのファイルの名前と中身
fn read_all(root: &Path, below: &Path, files: &mut Vec<(PathBuf, Vec<u8>)>) {
    for entry in fs::read_dir(root.join(below)).unwrap() {
        let entry = entry.unwrap();
        let name = below.join(entry.file_name());
        match entry.file_type().unwrap().is_dir() {
            true => read_all(root, &name, files),
            false => files.push((name, fs::read(entry.path()).unwrap())),
        }
    }
}
