//! 約束の例（`contracts/wmh-io/world.py`）と同じIDと時刻の世界。コマンドでは選べないIDを、保存の部品で
//! 直に渡して作る。まだ扱えない操作で作るものは、入れない。

use serde_json::Value;
use wmh_rules::change::{self, Change, Event, EventKind, Outcome, State};
use wmh_rules::ids::*;
use wmh_rules::reject::Stop;
use wmh_rules::rows::*;
use wmh_rules::*;
use wmh_store::{CosmosFile, DataRoot, DbView, Done, Input, Settings, Store, StoreError};

use super::{Place, contract};

/// 2030-04-01 09:00（UTC）
const START: u64 = 1_901_264_400_000;

/// 決めたIDを順に返す。決めていない所と、なくなった後は、使っていないものを返す
struct Chosen(Vec<Option<Ulid>>, u128);

impl Ids for Chosen {
    fn next(&mut self) -> Ulid {
        self.1 += 1;
        let next = (!self.0.is_empty()).then(|| self.0.remove(0));
        next.flatten().unwrap_or(Ulid::from_bits(self.1))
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
        let mut ids = own.ids(&[Some(own.actors[0].0)]);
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
            own.step(by, minute, &[Some(own.actors[no + 1].0)], add);
        }
        own
    }

    fn ids(&mut self, chosen: &[Option<Ulid>]) -> Chosen {
        self.used += 1000;
        Chosen(chosen.into(), self.used)
    }

    /// `by` 番目のActorが、`minute` 分に行う
    pub fn step(
        &mut self,
        by: usize,
        minute: u64,
        chosen: &[Option<Ulid>],
        op: Op,
    ) -> wmh_store::Reply {
        let mut ids = self.ids(chosen);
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
        self.step(0, 5, &[Some(own.0)], Op::ProjectAdd(add));
        own
    }

    /// 例のTaskを、`TASKS` のとおりに作る。リードには、T1の `plan` を任せる
    pub fn tasks(&mut self) {
        for own in &TASKS {
            let task = own.id();
            // 後で直さないものは、初めから例の題にする
            let fixed = ["T11", "T12"].contains(&own.key);
            let add = TaskAdd {
                title: if fixed { own.title } else { "初めの題" }.into(),
                fields: TaskFields {
                    purpose: Some("初めの目的".into()),
                    conditions: own.condition.map(|own| vec![own.into()]),
                    integrate_into: (own.key == "T2").then(|| "写真整理アプリ main".into()),
                    ..TaskFields::default()
                },
                requester: Some(self.actors[own.owner]),
                assignee: own.assignee.map(|own| self.actors[own]),
                parent: own.parent.map(|key| task_of(key).id()),
                ai: own.no_codex.then(|| {
                    let codex = Provider::parse("codex").unwrap();
                    Ai::new(Permission::Allow, [(codex, Permission::Deny)].into())
                }),
                ..TaskAdd::default()
            };
            self.step(own.by, own.minute, &[Some(task.0)], Op::TaskAdd(add));
            let step = || TaskStep { task, expect: None };
            if own.version > 0 {
                self.step(own.owner, own.minute, &[], Op::TaskReady(step()));
            }
            if own.state == "in_progress" {
                let worker = own.assignee.unwrap();
                self.step(worker, own.minute, &[], Op::TaskTake(step()));
            }
            if own.version == 2 {
                self.step(
                    own.owner,
                    own.minute,
                    &[],
                    edit(task, None, Some("今の目的")),
                );
            }
            match own.key {
                "T1" => {
                    self.give_plan(0, "T1", 2);
                }
                "T3" => {
                    let wait = TaskWait {
                        task,
                        expect: None,
                        step: WaitStep::Add {
                            kind: WaitKind::External,
                            on: None,
                            text: Some("架空の都合".into()),
                            blocks: true,
                        },
                    };
                    let id = Ulid::parse(WAIT).unwrap();
                    self.step(2, own.minute, &[None, Some(id)], Op::TaskWait(wait));
                    let depend = TaskDepend {
                        task,
                        expect: None,
                        on: task_of("T2").id(),
                        kind: DependKind::Integrated,
                        remove: false,
                        reason: None,
                    };
                    self.step(2, own.minute, &[], Op::TaskDepend(depend));
                }
                _ => {}
            }
        }
        // 子を結ぶと親の番号も増えるので、すべて作ってから、題を直して例の番号に合わせる
        for own in &TASKS {
            let (task, cancels) = (own.id(), own.state == "cancelled");
            let last = own.rev - u32::from(cancels);
            let mut now = self.rev(task);
            while now < last {
                now += 1;
                let title = match now == last {
                    true => own.title.into(),
                    false => format!("仮の題 {now}"),
                };
                self.step(own.owner, own.updated, &[], edit(task, Some(title), None));
            }
            if cancels {
                let cancel = TaskCancel {
                    task,
                    expect: None,
                    reason: "後回しにする".into(),
                    keep: Vec::new(),
                    end_runs: false,
                };
                self.step(own.owner, own.updated, &[], Op::TaskCancel(cancel));
            }
            assert_eq!(self.rev(task), own.rev, "{}", own.key);
        }
    }

    pub fn give_plan(&mut self, from: usize, on: &str, to: usize) {
        let give = GrantGive {
            on: Node::Task(task_of(on).id()),
            expect: None,
            power: Power::Right(Right::Plan),
            to: self.actors[to],
            may_delegate: false,
            on_behalf_of: None,
        };
        self.step(from, 21, &[], Op::GrantGive(give));
    }

    fn rev(&self, task: TaskId) -> u32 {
        let own = self.store.read(|view| view.object(task.into())).unwrap();
        match own.unwrap() {
            Object::Task(own) => own.now.held.rev.0,
            other => panic!("{other:?}"),
        }
    }

    /// 例の、「取り込みの速さを測る」の動いている実行。始める操作がまだないので、手で作る
    pub fn running(&mut self) {
        let (id, task) = (RunId(Ulid::parse(RUN).unwrap()), task_of("T5").id());
        let worker = self.actors[3];
        self.hand(3, 80, |act| {
            let run = Object::Run(Run {
                id,
                task,
                task_version: Ver::new(1).unwrap(),
                executor: worker,
                made: act,
                now: RunNow {
                    state: RunState::Running,
                    ended_at: None,
                    rev: Rev(1),
                },
            });
            let event = Event {
                kind: EventKind::Created,
                obj: id.into(),
                version: None,
                field: None,
                from: None,
                to: Some(change::Value::State(State::Run(RunState::Running))),
                reason: None,
            };
            vec![Change::Make(run), Change::Event(event)]
        });
    }

    /// 規則を通さずに、変更を当てる
    fn hand(&mut self, by: usize, minute: u64, changes: impl FnOnce(Act) -> Vec<Change>) {
        self.used += 1000;
        let (by, op) = (self.actors[by], OpId(Ulid::from_bits(self.used)));
        let (channel, at) = (Channel::Cli, Time(START + minute * 60_000));
        let act = Act {
            by,
            decided_by: by,
            channel,
            source: None,
            at,
            op,
        };
        let request = Request {
            given: Given {
                actor_arg: Some(by),
                ..Given::default()
            },
            decided_by: None,
            channel,
            source: None,
            at,
            op,
            conversation: Conversation::NotGiven,
        };
        let outcome = Outcome {
            act,
            changes: changes(act),
            items: Vec::new(),
            grant: None,
            warnings: Vec::new(),
        };
        let input = Input::new("hand", &Value::Null);
        self.store
            .change(&request, &input, |_| Ok(outcome))
            .unwrap();
    }
}

fn edit(task: TaskId, title: Option<String>, purpose: Option<&str>) -> Op {
    Op::TaskEdit(TaskEdit {
        task,
        expect: None,
        title,
        summary: None,
        fields: TaskFields {
            purpose: purpose.map(Into::into),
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
}

/// 例のTask。人は `World::actors` の番号で指す
pub struct Example {
    pub key: &'static str,
    id: &'static str,
    minute: u64,
    title: &'static str,
    state: &'static str,
    version: u32,
    rev: u32,
    updated: u64,
    owner: usize,
    by: usize,
    assignee: Option<usize>,
    parent: Option<&'static str>,
    condition: Option<&'static str>,
    no_codex: bool,
}

impl Example {
    pub fn id(&self) -> TaskId {
        TaskId(Ulid::parse(self.id).unwrap())
    }
}

pub fn task_of(key: &str) -> &'static Example {
    TASKS.iter().find(|own| own.key == key).unwrap()
}

/// 例の、一覧のTaskが待つ理由
const WAIT: &str = "01QAP71160C32NJ3VJXVS95YAM";
const RUN: &str = "01QAP7KB4030T9KAQERAWWMDXX";

/// T2は、例では受入待ち。報告する操作がまだないので、作業中にする。T9の親（T8）は、置かない
pub const TASKS: [Example; 9] = [
    Example {
        key: "T1",
        id: "01QAP45FG03Y9P0FDN7FXDBJ93",
        minute: 20,
        title: "撮った日で並べ替える",
        state: "in_progress",
        version: 2,
        rev: 12,
        updated: 60,
        owner: 0,
        by: 1,
        assignee: Some(2),
        parent: None,
        condition: Some("新しい順と古い順を選べる"),
        no_codex: false,
    },
    Example {
        key: "T2",
        id: "01QAP4EMF01XGQQACED87M4S8Q",
        minute: 25,
        title: "撮影日を読み取る",
        state: "in_progress",
        version: 2,
        rev: 17,
        updated: 90,
        owner: 2,
        by: 2,
        assignee: Some(3),
        parent: Some("T1"),
        condition: Some("撮影日のある写真は、その日付を読み取る"),
        no_codex: false,
    },
    Example {
        key: "T3",
        id: "01QAP4GF20BQB7YZXSRMMWPA14",
        minute: 26,
        title: "一覧に並べ替えを付ける",
        state: "in_progress",
        version: 1,
        rev: 6,
        updated: 70,
        owner: 2,
        by: 2,
        assignee: Some(3),
        parent: Some("T1"),
        condition: Some("選んだ順が、開き直しても残る"),
        no_codex: false,
    },
    Example {
        key: "T4",
        id: "01QAP4J9N027Q5X6QKXV0DRPQT",
        minute: 27,
        title: "試した結果をまとめる",
        state: "draft",
        version: 0,
        rev: 2,
        updated: 28,
        owner: 2,
        by: 2,
        assignee: None,
        parent: Some("T1"),
        condition: None,
        no_codex: false,
    },
    Example {
        key: "T5",
        id: "01QAP4QSE0086G3SDS4SVT76BC",
        minute: 30,
        title: "取り込みの速さを測る",
        state: "in_progress",
        version: 1,
        rev: 6,
        updated: 80,
        owner: 0,
        by: 1,
        assignee: Some(3),
        parent: None,
        condition: Some("3回測った時間と、測った条件を報告する"),
        no_codex: false,
    },
    Example {
        key: "T9",
        id: "01QAP4Z3T0F2KRMKM2Q9TYKME5",
        minute: 34,
        title: "画面の文言を確かめる",
        state: "ready",
        version: 1,
        rev: 3,
        updated: 50,
        owner: 2,
        by: 2,
        assignee: None,
        parent: None,
        condition: Some("見つけた誤りの一覧がある"),
        no_codex: false,
    },
    Example {
        key: "T10",
        id: "01QAP50YD0YZQGVRVG66Y1A7R0",
        minute: 35,
        title: "地図で探す",
        state: "cancelled",
        version: 1,
        rev: 5,
        updated: 45,
        owner: 0,
        by: 1,
        assignee: None,
        parent: None,
        condition: Some("地図に写真の数が出る"),
        no_codex: false,
    },
    Example {
        key: "T11",
        id: "01QAP52S00D4C05T2MFT1RTWAY",
        minute: 36,
        title: "写真の向きをそろえる",
        state: "draft",
        version: 0,
        rev: 1,
        updated: 36,
        owner: 2,
        by: 2,
        assignee: Some(3),
        parent: None,
        condition: Some("横向きに撮った写真が正しい向きで出る"),
        no_codex: false,
    },
    Example {
        key: "T12",
        id: "01QAP54KK0HZABAVJDEZWYJXN4",
        minute: 37,
        title: "預かった写真で試す",
        state: "ready",
        version: 1,
        rev: 2,
        updated: 38,
        owner: 0,
        by: 1,
        assignee: None,
        parent: None,
        condition: Some("気付いた点の一覧がある"),
        no_codex: true,
    },
];
