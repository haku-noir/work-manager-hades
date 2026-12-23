//! 約束の例（`contracts/wmh-io/world.py`）と同じIDと時刻の世界。コマンドでは選べないIDを、保存の部品で
//! 直に渡して作る。まだ扱えない操作で作るものは、入れない。

use serde_json::Value;
use wmh_rules::ids::*;
use wmh_rules::reject::Stop;
use wmh_rules::rows::{ActorKind, Channel, Node, Right};
use wmh_rules::*;
use wmh_store::{CosmosFile, DataRoot, DbView, Done, Input, Settings, Store, StoreError};

use super::{Place, contract};

/// 2030-04-01 09:00（UTC）
const START: u64 = 1_901_264_400_000;

/// 先に決めたIDを一つ返し、後は使っていないものを返す
struct Chosen(Option<Ulid>, u128);

impl Ids for Chosen {
    fn next(&mut self) -> Ulid {
        self.1 += 1;
        self.0.take().unwrap_or(Ulid::from_bits(self.1))
    }
}

pub struct World {
    pub store: Store,
    used: u128,
    /// 利用者、ディレクター、リード、実装担当、索引作り、ACZの自動処理
    pub actors: Vec<ActorId>,
}

fn id(reference: &Value) -> Ulid {
    Ulid::parse(reference.as_str().unwrap().split('/').nth(1).unwrap()).unwrap()
}

fn example(name: &str) -> Value {
    contract(&format!("wmh-io/examples/{name}.json"))
}

impl World {
    pub fn new(place: &Place) -> Self {
        let listed = example("actor-list.ok");
        let listed = listed["stdout"]["data"]["items"].as_array().unwrap();
        let root = DataRoot::new(place.root()).unwrap();
        let mut own = Self {
            store: Store::new(&root, &Settings::default()),
            used: 1 << 64,
            actors: listed.iter().map(|own| ActorId(id(&own["ref"]))).collect(),
        };
        let text = |value: &Value| value.as_str().unwrap().to_owned();
        let first = Init {
            admin_name: text(&listed[0]["title"]),
            channel: Channel::Cli,
            at: Time(START),
            op: OpId(Ulid::from_bits(1)),
            conversation: Conversation::NotGiven,
        };
        let input = Input::new("init", &Value::Null);
        let mut ids = own.ids(Some(own.actors[0].0));
        let work = |view: &DbView| init(view, &mut ids, &first);
        let generation = Ulid::from_bits(2);
        let made = own.store.init(
            generation,
            first.op,
            &Reader::Human,
            &input,
            CosmosFile::Same,
            work,
        );
        made.unwrap();
        // 実装担当だけは、リードが登録した
        for (no, (by, minute)) in [(0, 1), (0, 2), (2, 3), (0, 4), (0, 6)]
            .into_iter()
            .enumerate()
        {
            let item = &listed[no + 1];
            let add = Op::ActorAdd(ActorAdd {
                name: text(&item["title"]),
                kind: ActorKind::from_name(item["actor_kind"].as_str().unwrap()).unwrap(),
                admin: false,
            });
            own.step(by, minute, Some(own.actors[no + 1].0), add);
        }
        own
    }

    fn ids(&mut self, first: Option<Ulid>) -> Chosen {
        self.used += 1000;
        Chosen(first, self.used)
    }

    /// `by` 番目のActorが、`minute` 分に行う
    pub fn step(
        &mut self,
        by: usize,
        minute: u64,
        first: Option<Ulid>,
        op: Op,
    ) -> wmh_store::Reply {
        let mut ids = self.ids(first);
        let request = Request {
            given: Given {
                actor_arg: Some(self.actors[by]),
                reader_arg: (by == 0).then_some(Reader::Human),
                ..Given::default()
            },
            decided_by: None,
            channel: Channel::Cli,
            source: None,
            at: Time(START + minute * 60_000),
            op: OpId(Ulid::from_bits(self.used)),
            conversation: Conversation::NotGiven,
        };
        let work = |view: &DbView| -> Result<_, Stop<StoreError>> {
            decide(view, &mut ids, &request, &op)
        };
        let input = Input::new("test", &Value::Null);
        match self.store.change(&request, &input, work).unwrap() {
            Done::Applied(own) => own,
            Done::Replayed(_) => panic!("操作IDが重なった"),
        }
    }

    /// 例のProject（写真整理アプリ）
    pub fn project(&mut self) -> ProjectId {
        let shown = example("show.others");
        let item = &shown["stdout"]["data"]["items"][3];
        let own = ProjectId(id(&item["ref"]));
        let add = ProjectAdd {
            title: item["title"].as_str().unwrap().into(),
            summary: item["summary"].as_str().map(Into::into),
            ..ProjectAdd::default()
        };
        self.step(0, 5, Some(own.0), Op::ProjectAdd(add));
        own
    }

    /// 例の「撮った日で並べ替える」。第2版、更新番号12の作業中で、リードに `plan` を任せてある
    pub fn parent_task(&mut self) -> TaskId {
        let task = TaskId(id(&example("task-add.child")["input"]["parent"]));
        let lead = self.actors[2];
        let add = TaskAdd {
            title: "撮った日で並べ替える".into(),
            fields: TaskFields {
                purpose: Some("探せるようにする".into()),
                conditions: Some(vec!["順を選べる".into()]),
                ..TaskFields::default()
            },
            assignee: Some(lead),
            ready: true,
            ..TaskAdd::default()
        };
        self.step(0, 20, Some(task.0), Op::TaskAdd(add));
        let give = GrantGive {
            on: Node::Task(task),
            expect: None,
            power: Power::Right(Right::Plan),
            to: lead,
            may_delegate: false,
            on_behalf_of: None,
        };
        self.step(0, 21, None, Op::GrantGive(give));
        self.step(2, 22, None, Op::TaskTake(TaskStep { task, expect: None }));
        let edit = |title: String, purpose: Option<String>| {
            Op::TaskEdit(TaskEdit {
                task,
                expect: None,
                title: Some(title),
                summary: None,
                fields: TaskFields {
                    purpose,
                    ..TaskFields::default()
                },
                requester: None,
                assignee: None,
                parent: None,
                goals: None,
                projects: None,
                derived_from: Vec::new(),
                reason: None,
            })
        };
        let purpose = "撮った日から探せるようにする".to_string();
        let mut done = self.step(0, 23, None, edit("題 0".into(), Some(purpose)));
        for no in 1.. {
            if done.items[0].rev >= Rev(12) {
                break;
            }
            done = self.step(0, 23 + no, None, edit(format!("題 {no}"), None));
        }
        task
    }
}
