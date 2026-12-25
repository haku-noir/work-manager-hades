use wmh_rules::View;
use wmh_rules::change::{Change, Event, EventKind, Field, NewText, State, Value};
use wmh_rules::ids::*;
use wmh_rules::refs::{Obj, Ref};
use wmh_rules::rows::*;
use wmh_store::{ChangeError, DbView, StoreError};

use super::Both;

/// 手で作った変更を当てるための、対象と補助
pub struct Desk {
    pub both: Both,
    /// 今の状態。当てた変更に合わせて進める
    pub task: Task,
    pub goal: Goal,
}

impl Desk {
    pub fn new(name: &str) -> Self {
        let both = Both::with_nodes(name);
        let object = |at: usize| both.world.objects[&both.world.nodes[at].into()].clone();
        // 子のない作業と、子の目標を必要とする目標
        let (Object::Goal(goal), Object::Task(task)) = (object(1), object(4)) else {
            panic!("置いた順が違う")
        };
        Self { both, task, goal }
    }

    /// 今ある作業を扱う。最初の版が決まっているもの
    pub fn on(both: Both, task: TaskId) -> Self {
        let object = |obj: Obj| both.world.objects[&obj].clone();
        let (Object::Goal(goal), Object::Task(task)) =
            (object(both.world.nodes[1].into()), object(task.into()))
        else {
            panic!("作業ではない")
        };
        Self { both, task, goal }
    }

    /// 操作する人と、判断した人
    pub fn acting(&self) -> (ActorId, ActorId) {
        let admin = self.both.world.actors[0];
        self.both.acting.unwrap_or((admin, admin))
    }

    pub fn other_task(&self) -> TaskId {
        match self.both.world.nodes[3] {
            Node::Task(id) => id,
            other => panic!("{other:?}"),
        }
    }

    pub fn child(&self) -> GoalId {
        match self.both.world.nodes[0] {
            Node::Goal(id) => id,
            other => panic!("{other:?}"),
        }
    }

    pub fn text(&mut self, of: impl Into<Obj>, field: Field) -> (TextId, Change) {
        let id = TextId(self.both.id());
        let own = NewText {
            id,
            of: of.into(),
            field,
            body: format!("架空の{}", field.name()),
            audience: None,
        };
        (id, Change::Text(own))
    }

    pub fn input(&mut self, from: impl Into<Obj>, role: Role) -> (RefId, Change) {
        let id = RefId(self.both.id());
        let to = Ref::Wmh(self.child().into(), None, None);
        let from = from.into();
        (id, Change::Add(Fixed::Ref { id, from, role, to }))
    }

    pub fn put_task(&self, edit: impl FnOnce(&mut TaskNow)) -> Task {
        let mut task = self.task.clone();
        task.now.held.rev.0 += 1;
        edit(&mut task.now);
        task
    }

    pub fn put_goal(&self, edit: impl FnOnce(&mut GoalNow)) -> Goal {
        let mut goal = self.goal.clone();
        goal.now.held.rev.0 += 1;
        edit(&mut goal.now);
        goal
    }

    /// 目的、条件、資料のある定義と、それが指す文章と参照
    pub fn task_def(&mut self, condition: ConditionId) -> (TaskDef, Vec<Change>) {
        let id = self.task.id;
        let [purpose, scope, into, first] = [
            Field::Purpose,
            Field::Scope,
            Field::IntegrateInto,
            Field::Condition,
        ]
        .map(|field| self.text(id, field));
        let second = self.text(id, Field::Condition);
        let inputs = [0, 1].map(|_| self.input(id, Role::Input));
        let def = TaskDef {
            purpose: Some(purpose.0),
            scope: Some(scope.0),
            out_of_scope: None,
            conditions: vec![
                (ConditionId(self.both.id()), first.0),
                (condition, second.0),
            ],
            // 並びの順は、IDの順と違ってよい
            inputs: vec![inputs[1].0, inputs[0].0],
            integrate_into: Some(into.0),
        };
        let mut changes = vec![purpose.1, scope.1, into.1, first.1, second.1];
        changes.extend(inputs.map(|(_, change)| change));
        (def, changes)
    }

    pub fn criterion(
        &mut self,
        id: CriterionId,
        revision: u32,
        requires: &[GoalId],
    ) -> Vec<Change> {
        let goal = self.goal.id;
        let (text, change) = self.text(goal, Field::Criterion);
        let requires = requires.into();
        let own = Fixed::Criterion {
            id,
            revision,
            goal,
            text,
            requires,
        };
        vec![change, Change::Add(own)]
    }

    /// 今の作業を `to` に置き換える変更。状態か版が変わるなら、履歴も付ける
    pub fn move_task(&self, to: &Task) -> Vec<Change> {
        let (from, state) = (self.task.now.state, to.now.state);
        let put = Change::Put(Row::Task(to.id, to.now.clone()));
        let told = turned(
            EventKind::State,
            to.id,
            State::Task(from),
            State::Task(state),
        );
        let told = (from != state).then_some(told);
        let version = new_version(to.id, self.task.now.version.now, to.now.version.now);
        [Some(put), told, version].into_iter().flatten().collect()
    }

    /// 今の目標を置き換える変更。同じ
    pub fn move_goal(&self, to: &Goal) -> Vec<Change> {
        let (from, state) = (self.goal.now.state, to.now.state);
        let put = Change::Put(Row::Goal(to.id, to.now.clone()));
        let told = turned(
            EventKind::State,
            to.id,
            State::Goal(from),
            State::Goal(state),
        );
        let told = (from != state).then_some(told);
        let version = new_version(to.id, self.goal.now.version.now, to.now.version.now);
        [Some(put), told, version].into_iter().flatten().collect()
    }

    pub fn refuse(&mut self, name: &str, changes: impl FnOnce(Act) -> Vec<Change>) {
        let before = self.both.dump();
        let done = self.both.hand(changes);
        let internal = matches!(done, Err(ChangeError::Store(StoreError::Internal(_))));
        assert!(internal, "{name}: {done:?}");
        assert!(self.both.dump() == before, "{name}: 残った");
    }

    /// `changes` を、この操作の記録に直して当てる
    pub fn hand(&mut self, changes: &[Change]) {
        let done = self.both.hand(|act| stamp(changes, act));
        done.unwrap_or_else(|stop| panic!("{stop:?}"));
        self.both.compare();
    }

    pub fn refuse_all(&mut self, name: &str, changes: &[Change]) {
        self.refuse(name, |act| stamp(changes, act));
    }

    /// 断られた理由が、狙いどおりかも確かめる
    pub fn refuse_because(&mut self, name: &str, why: &str, changes: &[Change]) {
        let before = self.both.dump();
        let done = self.both.hand(|act| stamp(changes, act));
        let expected = StoreError::Internal(why.into());
        assert_eq!(done, Err(ChangeError::Store(expected)), "{name}");
        assert!(self.both.dump() == before, "{name}: 残った");
    }

    /// 正しい変更から、一つを抜いても、一つを重ねても断る。最後に、正しい変更を当てる
    pub fn hand_every_part(&mut self, name: &str, changes: &[Change]) {
        for at in 0..changes.len() {
            let mut fewer = changes.to_vec();
            let part = fewer.remove(at);
            self.refuse_all(&format!("{name}：抜く {part:?}"), &fewer);
            // 今の状態は、同じ操作の中で二度書いてよい
            if !matches!(part, Change::Put(_)) {
                let mut more = changes.to_vec();
                more.push(part.clone());
                self.refuse_all(&format!("{name}：重ねる {part:?}"), &more);
            }
        }
        self.hand(changes);
    }

    /// 表の行は、`moving` の列のほかは書き換えられず、消すことも置き換えることもできない（WMH-13）
    pub fn assert_kept(&self, tables: &[&str], moving: &[&str]) {
        let before = self.both.dump();
        let conn = self.both.raw();
        conn.pragma_update(None, "recursive_triggers", 1).unwrap();
        conn.pragma_update(None, "foreign_keys", 0).unwrap();
        for table in tables {
            let sql = "SELECT name FROM pragma_table_info(?1)";
            let mut all = conn.prepare(sql).unwrap();
            let rows = all.query_map([table], |row| row.get::<_, String>(0));
            let mut fixed: Vec<_> = rows.unwrap().map(Result::unwrap).collect();
            fixed.retain(|name| !moving.contains(&&**name));
            assert!(fixed.len() >= 3, "{table}: {fixed:?}");
            let updates = fixed
                .iter()
                .map(|name| format!("UPDATE {table} SET {name} = {name}"));
            let others = [
                format!("DELETE FROM {table}"),
                format!("REPLACE INTO {table} SELECT * FROM {table} LIMIT 1"),
            ];
            for sql in updates.chain(others) {
                assert!(conn.execute(&sql, []).is_err(), "{sql}");
            }
        }
        assert!(self.both.dump() == before);
    }

    pub fn read<T>(&self, read: impl FnOnce(&DbView) -> Result<T, StoreError>) -> T {
        self.both.store.read(read).unwrap()
    }
}

/// 対象と報告の、今の状態の列と、差し戻しの記録
pub const MOVING: [&str; 10] = [
    "state",
    "rev",
    "updated_op",
    "ended_at",
    "corrected_by",
    "ai",
    "external",
    "returned_op",
    "return_kind",
    "return_reason",
];

pub fn ver(number: u64) -> Ver {
    Ver::new(number).unwrap()
}

pub fn task_version(task: TaskId, number: u64, def: &TaskDef, act: Act) -> Change {
    Change::Add(Fixed::TaskVersion {
        task,
        version: ver(number),
        def: def.clone(),
        act,
    })
}

pub fn goal_version(goal: GoalId, number: u64, def: &GoalDef, act: Act) -> Change {
    Change::Add(Fixed::GoalVersion {
        goal,
        version: ver(number),
        def: def.clone(),
        act,
    })
}

/// 版が変わったなら、その履歴
pub fn new_version(obj: impl Into<Obj>, from: Option<Ver>, to: Option<Ver>) -> Option<Change> {
    (from != to).then(|| {
        Change::Event(Event {
            from: from.map(Value::Version),
            to: to.map(Value::Version),
            ..told(EventKind::Version, obj, None)
        })
    })
}

/// 状態が移った履歴
pub fn turned(kind: EventKind, obj: impl Into<Obj>, from: State, to: State) -> Change {
    Change::Event(Event {
        kind,
        obj: obj.into(),
        version: None,
        field: None,
        from: Some(Value::State(from)),
        to: Some(Value::State(to)),
        reason: None,
    })
}

/// 成果物の状態が移った履歴。今の版を付ける
pub fn turned_at(version: u64, id: ArtifactId, from: Availability, to: Availability) -> Change {
    let kind = match to {
        Availability::Lost => EventKind::Lost,
        _ => EventKind::State,
    };
    match turned(kind, id, State::Artifact(from), State::Artifact(to)) {
        Change::Event(own) => Change::Event(Event {
            version: Some(ver(version)),
            ..own
        }),
        other => other,
    }
}

pub fn make_ready(now: &mut TaskNow, number: u64) {
    (now.state, now.draft) = (TaskState::Ready, None);
    now.version = Version {
        now: Some(ver(number)),
        used: number,
    };
}

// ---- 実行と報告 ----

/// 第1版が決まった、作業中の作業にする。返すのは、最初の版の定義
pub fn begin(desk: &mut Desk) -> TaskDef {
    let condition = ConditionId(desk.both.id());
    let (def, texts) = desk.task_def(condition);
    let id = desk.task.id;
    let task = desk.put_task(|now| {
        make_ready(now, 1);
        now.state = TaskState::InProgress;
    });
    let put = Change::Put(Row::Task(id, task.now.clone()));
    // 一つの操作で二度移った状態も、履歴がつながればよい
    let [draft, ready, working] = [TaskState::Draft, TaskState::Ready, TaskState::InProgress];
    let turns = [(draft, ready), (ready, working)]
        .map(|(from, to)| turned(EventKind::State, id, State::Task(from), State::Task(to)));
    desk.both
        .hand(|act| {
            [
                texts,
                vec![task_version(id, 1, &def, act), put],
                turns.to_vec(),
                Vec::from_iter(new_version(id, None, Some(ver(1)))),
            ]
            .concat()
        })
        .unwrap();
    desk.task = task;
    def
}

pub fn run(desk: &mut Desk) -> Run {
    let id = RunId(desk.both.id());
    let admin = desk.both.world.actors[0];
    let executor = desk.task.now.assignee.unwrap_or(admin);
    Run {
        id,
        task: desk.task.id,
        task_version: ver(1),
        executor,
        made: desk.goal.made,
        now: RunNow {
            state: RunState::Running,
            ended_at: None,
            rev: Rev(1),
        },
    }
}

pub fn make_run(run: &mut Run, act: Act) -> Change {
    run.made = act;
    Change::Make(Object::Run(run.clone()))
}

/// 実行を始める
pub fn start(desk: &mut Desk) -> Run {
    let mut own = run(desk);
    desk.both.hand(|act| vec![make_run(&mut own, act)]).unwrap();
    own
}

/// 実行の結果を決める変更
pub fn settle(run: &mut Run, to: RunState) -> Vec<Change> {
    let from = run.now.state;
    run.now = RunNow {
        state: to,
        ended_at: Some(Time(9)),
        rev: Rev(run.now.rev.0 + 1),
    };
    vec![
        Change::Put(Row::Run(run.id, run.now.clone())),
        turned(EventKind::Run, run.id, State::Run(from), State::Run(to)),
    ]
}

pub fn report(desk: &mut Desk, run: &Run, result: RunState) -> (Report, Vec<Change>) {
    let id = ReportId(desk.both.id());
    let [summary, body, checked] =
        [Field::Summary, Field::Body, Field::Checked].map(|field| desk.text(id, field));
    let state = match result {
        RunState::Succeeded => ReportState::Pending,
        _ => ReportState::Recorded,
    };
    let own = Report {
        id,
        task: run.task,
        task_version: run.task_version,
        run: run.id,
        executor: run.executor,
        result,
        summary: summary.0,
        body: body.0,
        checked: Some(checked.0),
        unchecked: None,
        checks: Vec::new(),
        artifacts: Vec::new(),
        corrects: None,
        made: run.made,
        now: ReportNow {
            state,
            corrected_by: None,
            rev: Rev(1),
            audience: desk.task.now.held.audience.clone(),
        },
    };
    (own, vec![summary.1, body.1, checked.1])
}

pub fn make_report(report: &mut Report, act: Act) -> Change {
    report.made = act;
    Change::Make(Object::Report(report.clone()))
}

pub fn move_report(report: &Report, to: ReportState) -> (Report, Vec<Change>) {
    let mut own = report.clone();
    (own.now.state, own.now.rev.0) = (to, own.now.rev.0 + 1);
    let from = State::Report(report.now.state);
    let told = turned(EventKind::Acceptance, own.id, from, State::Report(to));
    let put = Change::Put(Row::Report(own.id, own.now.clone()));
    (own, vec![put, told])
}

/// 最後の履歴に、理由を付ける
pub fn because(changes: &mut [Change], reason: Option<TextId>) {
    let Some(Change::Event(told)) = changes.last_mut() else {
        panic!("履歴ではない")
    };
    told.reason = reason;
}

/// 受入待ちにする変更
pub fn to_review(desk: &Desk, report: ReportId) -> (Task, Vec<Change>) {
    let task = desk.put_task(|now| {
        (now.state, now.in_review) = (TaskState::InReview, Some(report));
    });
    let changes = desk.move_task(&task);
    (task, changes)
}

/// 成功した実行と、受入待ちの報告を置く
pub fn hand_in(desk: &mut Desk) -> (Run, Report) {
    let mut run = start(desk);
    let (mut own, texts) = report(desk, &run, RunState::Succeeded);
    let ended = settle(&mut run, RunState::Succeeded);
    let (task, review) = to_review(desk, own.id);
    desk.both
        .hand(|act| [texts, ended, vec![make_report(&mut own, act)], review].concat())
        .unwrap();
    desk.task = task;
    (run, own)
}

pub fn replaced(report: ReportId) -> Change {
    Change::Event(Event {
        kind: EventKind::Replaced,
        obj: report.into(),
        version: None,
        field: None,
        from: None,
        to: None,
        reason: None,
    })
}

/// `of` を訂正する、受入待ちの報告
pub fn new_pending(desk: &mut Desk, run: &Run, of: ReportId) -> (Report, Vec<Change>) {
    let (mut own, texts) = report(desk, run, RunState::Succeeded);
    own.corrects = Some(of);
    (own, texts)
}

pub fn object(desk: &Desk, obj: impl Into<Obj>) -> Option<Object> {
    let obj = obj.into();
    desk.read(|view| view.object(obj))
}

// ---- 成果物と受入 ----

/// 履歴。理由は、後から付ける
pub fn told(kind: EventKind, obj: impl Into<Obj>, version: Option<Ver>) -> Event {
    Event {
        kind,
        obj: obj.into(),
        version,
        field: None,
        from: None,
        to: None,
        reason: None,
    }
}

/// 新しい成果物と、その第1版。後の変更は、文章、作る、第1版の順
pub fn new_artifact(desk: &mut Desk, made_by: Option<RunId>) -> (Artifact, Vec<Change>) {
    let id = ArtifactId(desk.both.id());
    let [title, kind, place] =
        [Field::Title, Field::ArtifactKind, Field::Place].map(|field| desk.text(id, field));
    let made = desk.goal.made;
    let own = Artifact {
        id,
        kind: kind.0,
        made,
        now: ArtifactNow {
            held: Held {
                rev: Rev(1),
                ..desk.goal.now.held.clone()
            },
            title: title.0,
            summary: None,
            version: Version {
                now: Some(ver(1)),
                used: 1,
            },
            availability: Availability::Available,
        },
    };
    let first = ArtifactVersion {
        artifact: id,
        version: ver(1),
        place: Some(place.0),
        digest: None,
        availability: Availability::Available,
        made_from: Vec::new(),
        made_by,
        act: made,
    };
    let make = Change::Make(Object::Artifact(own.clone()));
    let first = Change::Add(Fixed::ArtifactVersion(first));
    (own, vec![title.1, kind.1, place.1, make, first])
}

/// 成功した実行の報告と、一緒に登録した成果物の第1版を、受入待ちに置く。`listed` は、報告に挙げる
/// 前からの版
pub fn hand_in_with(
    desk: &mut Desk,
    listed: &[(ArtifactId, Ver)],
) -> (Report, Artifact, Vec<Change>) {
    let mut run = start(desk);
    let (mut own, texts) = report(desk, &run, RunState::Succeeded);
    let (artifact, made) = new_artifact(desk, Some(run.id));
    own.artifacts = [listed, &[(artifact.id, ver(1))]].concat();
    let ended = settle(&mut run, RunState::Succeeded);
    let (_, review) = to_review(desk, own.id);
    let own_row = vec![Change::Make(Object::Report(own.clone()))];
    (
        own,
        artifact,
        [texts, made, ended, own_row, review].concat(),
    )
}

pub fn hand_in_result(desk: &mut Desk, listed: &[(ArtifactId, Ver)]) -> (Report, Artifact) {
    let (own, artifact, changes) = hand_in_with(desk, listed);
    desk.hand(&changes);
    desk.task = to_review(desk, own.id).0;
    match object(desk, own.id) {
        Some(Object::Report(own)) => (own, artifact),
        other => panic!("{other:?}"),
    }
}

/// 受け入れる変更と、受け入れた後の報告と作業
pub struct Accepting {
    pub row: Acceptance,
    pub proxy: ProxyId,
    pub report: Report,
    pub task: Task,
    /// 記録、報告、作業の順
    pub changes: Vec<Change>,
}

/// `own` を受け入れる。`both.acting` が代理なら、確かめを待つ記録も付ける
pub fn accepting(desk: &mut Desk, own: &Report) -> Accepting {
    let (report, moved) = move_report(own, ReportState::Accepted);
    let task = desk.put_task(|now| (now.state, now.in_review) = (TaskState::Done, None));
    let (by, decided_by) = desk.acting();
    let (id, proxy) = (AcceptanceId(desk.both.id()), ProxyId(desk.both.id()));
    let version = task.now.version.now.unwrap();
    let row = Acceptance {
        id,
        task: task.id,
        task_version: version,
        report: own.id,
        artifacts: own.artifacts.clone(),
        meets_current: own.task_version != version,
        own_result: [own.executor, own.made.by].contains(&decided_by),
        by_entrusted: false,
        note: None,
        act: own.made,
    };
    let mut changes = vec![Change::Add(Fixed::Acceptance(row.clone()))];
    changes.extend(moved);
    changes.extend(desk.move_task(&task));
    if by != decided_by {
        let mut row = proxied(&task, Decision::Accept, id.0, own.made);
        (row.id, row.own_result) = (proxy, [own.executor, own.made.by].contains(&by));
        changes.push(Change::Add(Fixed::Proxy(row)));
    }
    Accepting {
        row,
        proxy,
        report,
        task,
        changes,
    }
}

/// 受け入れて、今の作業を進める
pub fn accept(desk: &mut Desk, own: &Report) -> Accepting {
    let own = accepting(desk, own);
    desk.hand(&own.changes);
    desk.task = own.task.clone();
    own
}

/// `task` についての代理の判断に付ける、確かめを待つ記録
pub fn proxied(task: &Task, decision: Decision, record: Ulid, act: Act) -> Proxy {
    Proxy {
        id: ProxyId(record),
        decision,
        obj: task.id.into(),
        version: task.now.version.now,
        record: Some(record),
        own_result: false,
        act,
    }
}

/// 差し戻す変更と、その後の作業
pub fn returning(desk: &mut Desk, own: &Report) -> (Task, Vec<Change>) {
    let (reason, text) = desk.text(own.id, Field::Reason);
    let (_, mut changes) = move_report(own, ReportState::Returned);
    because(&mut changes, Some(reason));
    let task = desk.put_task(|now| (now.state, now.in_review) = (TaskState::InProgress, None));
    changes.extend(desk.move_task(&task));
    let (id, kind, act) = (own.id, ReturnKind::Returned, own.made);
    let end = End::Report {
        id,
        kind,
        reason,
        act,
    };
    changes.extend([text, Change::End(end)]);
    let (by, decided_by) = desk.acting();
    if by != decided_by {
        let row = proxied(&task, Decision::Return, id.0, act);
        changes.push(Change::Add(Fixed::Proxy(row)));
    }
    (task, changes)
}

/// 受入を取り消す変更と、その後の報告と作業。`rejected` なら、代理の受入を認めずに受入待ちへ、
/// そうでなければ、やり直しに戻す
pub fn undoing(desk: &mut Desk, own: &Accepting, rejected: bool) -> (Report, Task, Vec<Change>) {
    let act = own.row.act;
    let (id, own_reason) = (own.report.id, Field::Reason);
    let (reason, text) = desk.text(id, own_reason);
    let to = match rejected {
        true => ReportState::Pending,
        false => ReportState::Returned,
    };
    let (report, mut changes) = move_report(&own.report, to);
    because(&mut changes, Some(reason));
    let (task, moved) = match rejected {
        true => to_review(desk, id),
        false => {
            let task = desk.put_task(|now| now.state = TaskState::InProgress);
            let moved = desk.move_task(&task);
            (task, moved)
        }
    };
    let end = match rejected {
        true => End::Proxy {
            id: own.proxy,
            result: Reviewed::Rejected,
            reason: Some(reason),
            act,
        },
        false => End::Report {
            id,
            kind: ReturnKind::Withdrawn,
            reason,
            act,
        },
    };
    let ended = End::Acceptance {
        id: own.row.id,
        reason: Some(reason),
        act,
    };
    changes.extend(moved);
    changes.extend([text, Change::End(end), Change::End(ended)]);
    let (by, decided_by) = desk.acting();
    if by != decided_by && !rejected {
        let row = proxied(&task, Decision::Correct, own.row.id.0, act);
        changes.push(Change::Add(Fixed::Proxy(row)));
    }
    (report, task, changes)
}

/// 作った操作の欄を、`act` にそろえる
fn stamp(changes: &[Change], act: Act) -> Vec<Change> {
    let mut all = changes.to_vec();
    for change in &mut all {
        let own = match change {
            Change::Make(Object::Run(own)) => &mut own.made,
            Change::Make(Object::Report(own)) => &mut own.made,
            Change::Make(Object::Artifact(own)) => &mut own.made,
            Change::Make(Object::Doc(own)) => &mut own.made,
            Change::Make(Object::Question(own)) => &mut own.made,
            Change::Add(Fixed::Answer(own)) => &mut own.act,
            Change::Add(Fixed::Conclusion(own)) => &mut own.act,
            Change::Add(Fixed::ArtifactVersion(own)) => &mut own.act,
            Change::Add(Fixed::Integration { act: own, .. }) => own,
            Change::Add(Fixed::Acceptance(own)) => &mut own.act,
            Change::Add(Fixed::Proxy(own)) => &mut own.act,
            Change::Add(Fixed::Wait(own)) => &mut own.act,
            Change::Add(Fixed::Assessment(own)) => &mut own.act,
            Change::Add(
                Fixed::Achievement { act: own, .. }
                | Fixed::GoalVersion { act: own, .. }
                | Fixed::DocVersion { act: own, .. }
                | Fixed::Group { act: own, .. }
                | Fixed::QuestionVersion { act: own, .. },
            ) => own,
            Change::End(End::Achievement { act: own, .. }) => own,
            Change::End(End::Wait { act: own, .. } | End::Ref { act: own, .. }) => own,
            Change::End(
                End::Acceptance { act: own, .. }
                | End::Report { act: own, .. }
                | End::Proxy { act: own, .. },
            ) => own,
            _ => continue,
        };
        *own = act;
    }
    all
}
