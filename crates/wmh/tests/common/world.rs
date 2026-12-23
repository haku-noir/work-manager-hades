//! 約束の例（`contracts/wmh-io/world.py`）と同じIDと時刻の世界。コマンドでは選べないIDを、保存の部品で
//! 直に渡して作る。まだ扱えない操作で作るものは、入れない。

use serde_json::Value;
use wmh_rules::change::{self, Change, Event, EventKind, Field, NewText, Outcome, State};
use wmh_rules::ids::*;
use wmh_rules::refs::{Obj, Ref};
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
        let generation = Ulid::parse(GENERATION).unwrap();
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
        self.step_from(by, minute, None, chosen, op)
    }

    /// 発端を付けて行う
    fn step_from(
        &mut self,
        by: usize,
        minute: u64,
        source: Option<&str>,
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
            source: source.and_then(Ref::parse),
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
            let fixed = ["T5", "T11", "T12"].contains(&own.key);
            let add = TaskAdd {
                title: if fixed { own.title } else { "初めの題" }.into(),
                fields: TaskFields {
                    purpose: Some("初めの目的".into()),
                    conditions: own.condition.map(|own| vec![own.into()]),
                    integrate_into: ["T2", "T6"]
                        .contains(&own.key)
                        .then(|| "写真整理アプリ main".into()),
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
            if ["in_progress", "in_review", "done"].contains(&own.state) {
                let worker = own.assignee.unwrap();
                self.step(worker, own.minute, &[], Op::TaskTake(step()));
            }
            match own.key {
                "T2" => self.first_result(task),
                "T5" => self.measured(task),
                "T6" => self.accepted_result(task),
                "T7" | "T8" => self.handed_in(own),
                _ => {}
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
                "T2" => self.second_result(own),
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
        for own in TASKS
            .iter()
            .filter(|own| !["T2", "T6", "T7", "T8"].contains(&own.key))
        {
            let (task, cancels) = (own.id(), own.state == "cancelled");
            let last = own.rev - u32::from(cancels);
            self.retitle(own, last, own.updated);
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
        self.give(from, on, Right::Plan, to);
    }

    pub fn give(&mut self, from: usize, on: &str, right: Right, to: usize) {
        let give = GrantGive {
            on: Node::Task(task_of(on).id()),
            expect: None,
            power: Power::Right(right),
            to: self.actors[to],
            may_delegate: false,
            on_behalf_of: None,
        };
        let id = (on == "T1").then(|| ulid(GRANT));
        self.step(from, 21, &[id], Op::GrantGive(give));
    }

    fn rev(&self, task: TaskId) -> u32 {
        let own = self.store.read(|view| view.object(task.into())).unwrap();
        match own.unwrap() {
            Object::Task(own) => own.now.held.rev.0,
            other => panic!("{other:?}"),
        }
    }

    /// 題を直して、更新番号を `last` にする。最後に、例の題にする
    fn retitle(&mut self, own: &Example, last: u32, minute: u64) {
        let mut now = self.rev(own.id());
        while now < last {
            now += 1;
            let title = match now == last {
                true => own.title.into(),
                false => format!("仮の題 {now}"),
            };
            self.step(own.owner, minute, &[], edit(own.id(), Some(title), None));
        }
    }

    fn start(&mut self, task: TaskId, run: &str, minute: u64, turn: u32) {
        let step = TaskStep { task, expect: None };
        let source = worker_turn(turn);
        self.step_from(
            3,
            minute,
            Some(&source),
            &[Some(ulid(run))],
            Op::RunStart(step),
        );
    }

    /// 例の報告を、例の文章のまま届ける
    fn report(&mut self, name: &str, minute: u64, turn: u32) {
        let shown = example(name)["stdout"]["data"]["items"][0].take();
        let detail = &shown["detail"];
        let text = |value: &Value| value.as_str().map(str::to_owned);
        let listed = detail["artifacts"].as_array().unwrap().iter();
        let report = RunReport {
            on: Reported::Run(RunId(id(&detail["run"]))),
            expect: None,
            result: Ending::from_name(detail["result"].as_str().unwrap()).unwrap(),
            summary: text(&shown["summary"]).unwrap(),
            body: text(&detail["body"]).unwrap(),
            checked: text(&detail["checked"]),
            unchecked: text(&detail["unchecked"]),
            artifacts: listed
                .map(|own| match Ref::parse(own.as_str().unwrap()) {
                    Some(Ref::Wmh(obj, Some(version), None)) => (ArtifactId(obj.id), version),
                    other => panic!("{other:?}"),
                })
                .collect(),
            corrects: None,
            executor: None,
            ai: None,
            external: None,
            derived_from: Vec::new(),
        };
        let own = Some(id(&shown["ref"]));
        self.step_from(
            3,
            minute,
            Some(&worker_turn(turn)),
            &[own],
            Op::RunReport(report),
        );
    }

    /// 「撮影日を読み取る」の1回目。差し戻される
    fn first_result(&mut self, task: TaskId) {
        self.start(task, "01QAP5K8B048J9N9GZT9CMWM4H", 45, 9);
        self.make_artifact(PHOTO_DATE, "撮影日の読み取り", 55);
        self.report("show.report-returned", 55, 9);
        let Some(Object::Report(mut report)) = self.object(ReportId(ulid(RETURNED))) else {
            panic!("報告がない")
        };
        let Some(Object::Task(mut own)) = self.object(task) else {
            panic!("Taskがない")
        };
        let shown = example("show.report-returned");
        let told = &shown["stdout"]["data"]["items"][0]["detail"]["returned"];
        let (reason, op) = (TextId(self.unused()), told["op"].as_str().unwrap());
        let (id, body) = (report.id, told["reason"].as_str().unwrap().to_owned());
        let source = told["source"].as_str().unwrap().to_owned();
        self.hand(2, 58, Some(op), Some((id.into(), &source)), |act| {
            (report.now.state, report.now.rev) = (ReportState::Returned, Rev(2));
            (own.now.state, own.now.in_review) = (TaskState::InProgress, None);
            own.now.held.rev.0 += 1;
            let text = NewText {
                id: reason,
                of: id.into(),
                field: Field::Reason,
                body,
                audience: None,
            };
            let mut returned = turned(
                EventKind::Acceptance,
                id,
                State::Report(ReportState::Pending),
                State::Report(ReportState::Returned),
            );
            returned.reason = Some(reason);
            let mut back = turned(
                EventKind::State,
                task,
                State::Task(TaskState::InReview),
                State::Task(TaskState::InProgress),
            );
            back.version = own.now.version.now;
            vec![
                Change::Text(text),
                Change::Put(Row::Report(id, report.now)),
                Change::Event(returned),
                Change::Put(Row::Task(task, own.now)),
                Change::Event(back),
                Change::End(End::Report {
                    id,
                    kind: ReturnKind::Returned,
                    reason,
                    act,
                }),
            ]
        });
    }

    /// 同じく2回目。受入待ちになる
    fn second_result(&mut self, own: &Example) {
        self.retitle(own, own.rev - 2, 60);
        self.start(own.id(), "01QAP6QW70E4X5QCPHE346GJ9Q", 65, 13);
        let Some(Object::Artifact(mut artifact)) = self.object(ArtifactId(ulid(PHOTO_DATE))) else {
            panic!("成果物がない")
        };
        let (id, place) = (artifact.id, TextId(self.unused()));
        self.hand(3, 90, None, None, |act| {
            let two = Ver::new(2);
            artifact.now.version = Version { now: two, used: 2 };
            artifact.now.held.rev = Rev(2);
            let event = Event {
                from: Ver::new(1).map(change::Value::Version),
                to: two.map(change::Value::Version),
                ..told(EventKind::Version, id)
            };
            vec![
                written(place, id, Field::Place, &format!("git:{REPO}@{SECOND}")),
                version_row(id, 2, place, act),
                Change::Put(Row::Artifact(id, artifact.now)),
                Change::Event(event),
            ]
        });
        self.report("show.report", 90, 13);
    }

    /// 「取り込みの速さを測る」。1回目は中断し、2回目が動いている
    fn measured(&mut self, task: TaskId) {
        self.start(task, "01QAP5A3C009G6YFPF584F895T", 40, 8);
        self.report("show.report-interrupted", 44, 8);
        self.start(task, "01QAP7KB4030T9KAQERAWWMDXX", 80, 16);
    }

    /// 受入待ちにする。報告の中身は、例と違う。T8では、ディレクターに、さらに任せてよいとして受入を任せる
    fn handed_in(&mut self, own: &Example) {
        let (lead, task) = (2, own.id());
        let report = RunReport {
            on: Reported::Task(task),
            expect: None,
            result: Ending::Succeeded,
            summary: "架空の要点".into(),
            body: "架空の本文".into(),
            checked: None,
            unchecked: None,
            artifacts: Vec::new(),
            corrects: None,
            executor: None,
            ai: None,
            external: None,
            derived_from: Vec::new(),
        };
        self.step(lead, own.updated, &[], Op::RunReport(report));
        if own.key == "T8" {
            let give = GrantGive {
                on: Node::Task(task),
                expect: None,
                power: Power::Right(Right::Accept),
                to: self.actors[1],
                may_delegate: true,
                on_behalf_of: None,
            };
            self.step(0, 40, &[], Op::GrantGive(give));
        }
        self.retitle(own, own.rev, own.updated);
    }

    /// 「取り込み中の表示を付ける」。受け入れられる
    fn accepted_result(&mut self, task: TaskId) {
        self.start(task, "01QAP5WDA0VSWKQ8CK6320WJCS", 50, 10);
        self.make_artifact("01QAP71160S0V1Z6T6HSMCGVD0", "取り込み中の表示", 70);
        self.report("show.report-for-index", 70, 10);
        let own = task_of("T6");
        self.retitle(own, own.rev - 1, 70);
        let Some(Object::Report(mut report)) = self.object(ReportId(ulid(ACCEPTED))) else {
            panic!("報告がない")
        };
        let Some(Object::Task(mut own)) = self.object(task) else {
            panic!("Taskがない")
        };
        let (id, row) = (report.id, AcceptanceId(self.unused()));
        let source = "acz:thread/01QAP30VM0P3WHJWZ8S2GTZJ0Y#turn=15";
        let op = "01QAP7A650WM8XCM4TJPH6KBTD";
        self.hand(2, 75, Some(op), Some((task.into(), source)), |act| {
            (report.now.state, report.now.rev) = (ReportState::Accepted, Rev(2));
            (own.now.state, own.now.in_review) = (TaskState::Done, None);
            own.now.held.rev.0 += 1;
            let row = Acceptance {
                id: row,
                task,
                task_version: report.task_version,
                report: id,
                artifacts: report.artifacts.clone(),
                meets_current: false,
                own_result: false,
                by_entrusted: false,
                note: None,
                act,
            };
            let accepted = turned(
                EventKind::Acceptance,
                id,
                State::Report(ReportState::Pending),
                State::Report(ReportState::Accepted),
            );
            let mut done = turned(
                EventKind::State,
                task,
                State::Task(TaskState::InReview),
                State::Task(TaskState::Done),
            );
            done.version = own.now.version.now;
            vec![
                Change::Add(Fixed::Acceptance(row)),
                Change::Put(Row::Report(id, report.now)),
                Change::Event(accepted),
                Change::Put(Row::Task(task, own.now)),
                Change::Event(done),
            ]
        });
    }

    /// 成果物と、その第1版。登録する操作がまだないので、手で作る
    fn make_artifact(&mut self, artifact: &str, name: &str, minute: u64) {
        let (id, [title, kind, place]) = (
            ArtifactId(ulid(artifact)),
            [(); 3].map(|()| TextId(self.unused())),
        );
        let (requester, name) = (self.actors[2], name.to_owned());
        self.hand(3, minute, None, None, |act| {
            let one = Ver::new(1);
            let own = Artifact {
                id,
                kind,
                made: act,
                now: ArtifactNow {
                    held: Held {
                        requester: Some(requester),
                        owner: requester,
                        rev: Rev(1),
                        audience: Audience {
                            ai: Ai::new(Permission::Allow, Default::default()),
                            external: External::None,
                        },
                    },
                    title,
                    summary: None,
                    version: Version { now: one, used: 1 },
                    availability: Availability::Available,
                },
            };
            let created = Event {
                version: one,
                to: Some(change::Value::State(State::Artifact(
                    Availability::Available,
                ))),
                ..told(EventKind::Created, id)
            };
            vec![
                written(title, id, Field::Title, &name),
                written(kind, id, Field::ArtifactKind, "code"),
                written(place, id, Field::Place, &format!("git:{REPO}@{FIRST}")),
                Change::Make(Object::Artifact(own)),
                version_row(id, 1, place, act),
                Change::Event(created),
            ]
        });
    }

    fn object(&self, obj: impl Into<Obj>) -> Option<Object> {
        let obj = obj.into();
        self.store.read(|view| view.object(obj)).unwrap()
    }

    fn unused(&mut self) -> Ulid {
        self.ids(&[]).next()
    }

    /// 規則を通さずに、変更を当てる。`source` は、発端を結ぶ対象と、その参照
    fn hand(
        &mut self,
        by: usize,
        minute: u64,
        op: Option<&str>,
        source: Option<(Obj, &str)>,
        changes: impl FnOnce(Act) -> Vec<Change>,
    ) {
        let op = OpId(op.map_or_else(|| self.unused(), ulid));
        let (by, refer) = (self.actors[by], RefId(self.unused()));
        let (channel, at) = (Channel::Cli, Time(START + minute * 60_000));
        let act = Act {
            by,
            decided_by: by,
            channel,
            source: source.map(|_| refer),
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
        let mut all = changes(act);
        all.extend(source.map(|(from, to)| {
            Change::Add(Fixed::Ref {
                id: refer,
                from,
                role: Role::Source,
                to: Ref::parse(to).unwrap().map(|own| panic!("{own}")),
            })
        }));
        let outcome = Outcome {
            act,
            changes: all,
            items: Vec::new(),
            grant: None,
            warnings: Vec::new(),
        };
        let input = Input::new("hand", &Value::Null);
        let done = self.store.change(&request, &input, |_| Ok(outcome));
        done.unwrap();
    }
}

fn ulid(text: &str) -> Ulid {
    Ulid::parse(text).unwrap()
}

/// 実装担当の会話の、発端
fn worker_turn(turn: u32) -> String {
    format!("acz:thread/01QAP30VM0NM418HTA2QJPQM4A#turn={turn}")
}

fn told(kind: EventKind, obj: impl Into<Obj>) -> Event {
    Event {
        kind,
        obj: obj.into(),
        version: None,
        field: None,
        from: None,
        to: None,
        reason: None,
    }
}

fn turned(kind: EventKind, obj: impl Into<Obj>, from: State, to: State) -> Event {
    let [from, to] = [from, to].map(|own| Some(change::Value::State(own)));
    Event {
        from,
        to,
        ..told(kind, obj)
    }
}

fn written(id: TextId, of: impl Into<Obj>, field: Field, body: &str) -> Change {
    Change::Text(NewText {
        id,
        of: of.into(),
        field,
        body: body.into(),
        audience: None,
    })
}

fn version_row(artifact: ArtifactId, version: u32, place: TextId, act: Act) -> Change {
    Change::Add(Fixed::ArtifactVersion(ArtifactVersion {
        artifact,
        version: Ver::new(version).unwrap(),
        place: Some(place),
        digest: None,
        availability: Availability::Available,
        made_from: Vec::new(),
        made_by: None,
        act,
    }))
}

/// 例の、リードに任せた `plan`
const GRANT: &str = "01QAP47A30E4A31XGP9T9R0FCK";
const PHOTO_DATE: &str = "01QAP65J902THPX1QPZVAX8SFZ";
const RETURNED: &str = "01QAP65J90MY8KCVVFC80JAKPW";
const ACCEPTED: &str = "01QAP71160XHZ012TZ9M2W8EJK";
/// 例のリポジトリと、二つのコミット
const REPO: &str = "9f1c2d3e4b5a69788796a5b4c3d2e1f00f1e2d3c";
const FIRST: &str = "1111aaaa2222bbbb3333cccc4444dddd5555eeee";
const SECOND: &str = "2222bbbb3333cccc4444dddd5555eeee6666ffff";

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

/// 例の `changes` の位置にある、DBの世代
pub const GENERATION: &str = "01QAP30VM0WSGZ9J9NX2JTGCT9";
/// 例の、一覧のTaskが待つ理由
const WAIT: &str = "01QAP71160C32NJ3VJXVS95YAM";

/// T9は、例ではT8の下にある。リードにT8の `plan` がなく、作れないので、親を付けない
pub const TASKS: [Example; 12] = [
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
        state: "in_review",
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
        key: "T6",
        id: "01QAP4SM10DPYTZ4XD3Z1QX67F",
        minute: 31,
        title: "取り込み中の表示を付ける",
        state: "done",
        version: 1,
        rev: 11,
        updated: 75,
        owner: 2,
        by: 2,
        assignee: Some(3),
        parent: None,
        condition: Some("取り込みの途中でも、読み終わった写真が出る"),
        no_codex: false,
    },
    Example {
        key: "T7",
        id: "01QAP4VEM0Y02YJFFF17VJWVGP",
        minute: 32,
        title: "使い方の文書を直す",
        state: "in_review",
        version: 1,
        rev: 7,
        updated: 85,
        owner: 2,
        by: 2,
        assignee: Some(2),
        parent: None,
        condition: Some("並べ替えの手順が書かれている"),
        no_codex: false,
    },
    Example {
        key: "T8",
        id: "01QAP4X970C1FW3NNF782FNKMQ",
        minute: 33,
        title: "公開前の確かめ",
        state: "in_review",
        version: 1,
        rev: 9,
        updated: 88,
        owner: 0,
        by: 1,
        assignee: Some(2),
        parent: None,
        condition: Some("確かめた項目と結果の一覧がある"),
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
