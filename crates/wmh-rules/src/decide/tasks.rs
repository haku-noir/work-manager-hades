//! Taskの起票、依頼、引き受け、定義と担当（WMH-13、18）。

use alloc::collections::BTreeSet;

use super::{
    links::{Waiting, standing},
    visibility::Basis,
    *,
};
use crate::{
    names::names,
    reject::Lack,
    rights::*,
    view::{TextAudience, task},
};

/// 定義。省いた項目は、変えない。文章が空なら消す。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TaskFields {
    pub purpose: Option<String>,
    pub scope: Option<String>,
    pub out_of_scope: Option<String>,
    pub conditions: Option<Vec<String>>,
    /// 参照する資料。版のある対象では、版が要る。
    pub inputs: Option<Vec<Ref>>,
    pub integrate_into: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TaskAdd {
    pub title: String,
    pub summary: Option<String>,
    pub fields: TaskFields,
    /// 省くと、人が起票したときは本人。エージェントなら、決まっていないままにする。
    pub requester: Option<ActorId>,
    pub assignee: Option<ActorId>,
    pub parent: Option<TaskId>,
    pub goals: Vec<GoalId>,
    pub projects: Vec<ProjectId>,
    /// すぐ依頼できる状態にするか。
    pub ready: bool,
    /// 依頼し、引き受け、実行を始めるところまで行うか。担当を省けば、操作した人が引き受ける。
    pub start: bool,
    pub ai: Option<Ai>,
    pub external: Option<External>,
    pub derived_from: Vec<Origin>,
}

/// 省いた項目は変えない。`expect` は、読んだときの更新番号。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskEdit {
    pub task: TaskId,
    pub expect: Option<Rev>,
    pub title: Option<String>,
    /// 空なら、要点を消す。
    pub summary: Option<String>,
    pub fields: TaskFields,
    pub requester: Option<ActorId>,
    /// `Some(None)` は、担当を外す。
    pub assignee: Option<Option<ActorId>>,
    /// `Some(None)` は、親から外す。外すときは、`reason` が要る。
    pub parent: Option<Option<TaskId>>,
    /// 結ぶGoalとProjectのすべて。挙げなかったものは外す。
    pub goals: Option<Vec<GoalId>>,
    pub projects: Option<Vec<ProjectId>>,
    pub derived_from: Vec<Origin>,
    pub reason: Option<String>,
}

/// `task ready`、`task take`、`run start`。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskStep {
    pub task: TaskId,
    pub expect: Option<Rev>,
}

names! {
    /// 依頼はできるが、気を付けること。
    TaskNote {
        NotForAllProviders = "not_for_all_providers",
        NoAssignee = "no_assignee",
        InputChanged = "input_changed",
        DependencyOpen = "dependency_open",
        QuestionOpen = "question_open",
    }
}

/// `task check` の答え。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskCheck {
    /// 依頼に足りない項目。空なら、依頼できる。
    pub missing: Vec<Input>,
    pub notes: Vec<TaskNote>,
}

impl TaskFields {
    pub(super) fn check<E>(&self) -> Result<(), Stop<E>> {
        let conditions = self.conditions.iter().flatten();
        if conditions.into_iter().any(|text| text.trim().is_empty()) {
            return Err(Reason::Missing(Input::Conditions).stop());
        }
        citable(self.inputs.as_deref().unwrap_or_default(), Input::Inputs)
    }
}

impl TaskEdit {
    pub(super) fn check<E>(&self) -> Result<(), Stop<E>> {
        self.fields.check()?;
        match self.parent {
            Some(None) => filled(
                Some(self.reason.as_ref().unwrap_or(&String::new())),
                Input::Reason,
            ),
            _ => Ok(()),
        }
    }
}

/// 結んだ相手の、増えた分と減った分。
#[derive(Default)]
struct Turned<T> {
    added: BTreeSet<T>,
    removed: BTreeSet<T>,
}

impl<T: Copy + Ord> Turned<T> {
    /// `given` がなければ、変えない。
    fn new(now: impl IntoIterator<Item = T>, given: Option<&Vec<T>>) -> Self {
        let now: BTreeSet<T> = now.into_iter().collect();
        let given = given.map_or(now.clone(), |own| own.iter().copied().collect());
        Self {
            added: given.difference(&now).copied().collect(),
            removed: now.difference(&given).copied().collect(),
        }
    }

    /// 変わった分。結んだものなら `true`。
    fn all(&self) -> impl Iterator<Item = (T, bool)> {
        let added = self.added.iter().map(|own| (*own, true));
        added.chain(self.removed.iter().map(|own| (*own, false)))
    }
}

/// 依頼に足りないもの。`task check` と `task ready` は、同じこれを使う。
fn lack(requester: Option<ActorId>, def: &TaskDef) -> Lack {
    Lack {
        requester: requester.is_none(),
        purpose: def.purpose.is_none(),
        conditions: def.conditions.is_empty(),
    }
}

/// 今の定義。まだ版になっていないものがあれば、それ。
pub(super) fn definition<V: View>(view: &V, task: &Task) -> Result<TaskDef, Stop<V::Error>> {
    if let Some(def) = &task.now.draft {
        return Ok(def.clone());
    }
    let def = match task.now.version.now {
        Some(version) => view.task_def(task.id, version)?,
        None => None,
    };
    def.ok_or(Stop::Broken("Taskの定義がない"))
}

/// 依頼に足りないものと、気を付けることを示す。読むだけで、何も変えない。
pub fn check_task<V: View>(
    view: &V,
    reader: &Reader,
    id: TaskId,
) -> Result<TaskCheck, Stop<V::Error>> {
    let own = task(view, id)?.ok_or_else(|| Reason::NotFound.stop())?;
    let audience = &own.now.held.audience;
    if !audience.readable(reader) {
        return Err(Reason::Withheld.stop());
    }
    let def = definition(view, &own)?;
    let mut notes = Vec::new();
    if !audience.readable(&Reader::AnyAi) {
        notes.push(TaskNote::NotForAllProviders);
    }
    if own.now.assignee.is_none() {
        notes.push(TaskNote::NoAssignee);
    }
    for input in &def.inputs {
        let to = view.reference(*input)?.ok_or(Stop::Broken("参照がない"))?;
        let Ref::Wmh(obj, Some(used), _) = to else {
            continue;
        };
        // 送れない資料に新しい版があることは、示さない（WMH-17）
        if let Some(object) = find(view, obj)?
            && object.item(false).version > Some(used)
            && readable(view, &object, reader)?
        {
            notes.push(TaskNote::InputChanged);
            break;
        }
    }
    // 送れない相手が終わったかどうかは、示さない
    let mut waits = BTreeSet::new();
    for (own, _) in standing(view, id)?.waiting {
        let (on, note) = match own {
            Waiting::Dependency(on) | Waiting::NothingToIntegrate(on) => {
                (Obj::from(on), TaskNote::DependencyOpen)
            }
            Waiting::Question(on) => (on.into(), TaskNote::QuestionOpen),
            Waiting::External(_) => continue,
        };
        if let Some(object) = find(view, on)?
            && readable(view, &object, reader)?
        {
            waits.insert(note);
        }
    }
    notes.extend(waits);
    Ok(TaskCheck {
        missing: lack(own.now.held.requester, &def).inputs(),
        notes,
    })
}

pub(super) fn is_over(object: &Object) -> bool {
    match object {
        Object::Goal(own) => matches!(own.now.state, GoalState::Achieved | GoalState::Abandoned),
        Object::Task(own) => matches!(own.now.state, TaskState::Done | TaskState::Cancelled),
        _ => false,
    }
}

impl<V: View> Desk<'_, V> {
    pub(super) fn add_task(&mut self, add: &TaskAdd) -> Done<V> {
        let requester = add.requester.map(|id| self.other_actor(id)).transpose()?;
        let assignee = add.assignee.map(|id| self.other_actor(id)).transpose()?;
        let goals: BTreeSet<GoalId> = add.goals.iter().copied().collect();
        let projects: BTreeSet<ProjectId> = add.projects.iter().copied().collect();
        let uppers = add.parent.into_iter().map(Node::Task);
        let uppers: Vec<Node> = uppers
            .chain(goals.iter().copied().map(Node::Goal))
            .collect();
        let ties = uppers.iter().map(|on| Obj::from(*on));
        let ties: Vec<Obj> = ties.chain(projects.iter().map(|id| (*id).into())).collect();
        let sources = self.sources(
            Kind::Task,
            Basis {
                derived_from: &add.derived_from,
                ties: &ties,
                ..Basis::default()
            },
        )?;
        self.cited(add.fields.inputs.as_deref().unwrap_or_default())?;
        self.needs_judgement()?;
        for on in &uppers {
            if !may(&self.now, self.judge.id, Right::Plan, *on)? {
                return Err(Reason::NotEntrusted.about([((*on).into(), None)].into()));
            }
        }
        // 誰の依頼かを、エージェントには必ず示させる。黙って自分の依頼にしない
        let own = (self.by.kind == ActorKind::Person).then_some(self.by.id);
        let requested = add.requester.or(own);
        let owner = requested.unwrap_or(self.by.id);
        let ready = add.ready || add.start;
        if ready && requested.is_some() && owner != self.judge.id {
            return Err(Reason::NotEntrusted.stop());
        }
        // 判断は判断した人、引き受けと実行は操作した人について確かめる
        let worker = add.assignee.or(add.start.then_some(self.by.id));
        if add.start && worker != Some(self.by.id) {
            return Err(Reason::NotAssignee.stop());
        }
        for on in &uppers {
            let object = find(&self.now, (*on).into())?;
            if object.as_ref().is_none_or(is_over) {
                return Err(Reason::WrongState.about([((*on).into(), None)].into()));
            }
        }
        requester.iter().try_for_each(can_request)?;
        assignee.iter().try_for_each(can_work)?;

        let id = TaskId(self.ids.next());
        let obj = Obj::from(id);
        self.open(obj)?;
        let audience = self.made_value(obj, (add.ai.clone(), add.external), &sources)?;
        self.derive(obj, &add.derived_from)?;
        let title = self.write(obj, Field::Title, &add.title, None)?;
        let summary = add.summary.as_deref().unwrap_or("");
        let summary = self.rewrite(obj, Field::Summary, None, summary)?;
        let empty = TaskDef {
            purpose: None,
            scope: None,
            out_of_scope: None,
            conditions: Vec::new(),
            inputs: Vec::new(),
            integrate_into: None,
        };
        let def = self.define(obj, &empty, &add.fields)?;
        let now = TaskNow {
            held: Held {
                requester: requested,
                owner,
                rev: Rev(1),
                audience,
            },
            title,
            summary,
            state: TaskState::Draft,
            version: Version::default(),
            draft: Some(def),
            assignee: worker,
            parent: add.parent,
            in_review: None,
        };
        let made = self.act;
        let mut own = Task { id, made, now };
        self.make(Object::Task(own.clone()))?;
        for goal in goals {
            self.now
                .push(Change::Link(Edge::TaskGoal { task: id, goal }))?;
        }
        for project in projects {
            self.now
                .push(Change::Link(Edge::Project { project, obj }))?;
        }
        for on in uppers {
            let pairs = placing(&self.now, on, &BTreeSet::from([owner]))?;
            self.entrust(pairs, EntrustedBy::Below)?;
        }
        if let Some(parent) = add.parent {
            self.bump(parent.into())?;
        }
        let mut events = Vec::new();
        if let Some(worker) = worker {
            events.push(self.assign(id, None, Some(worker))?);
            self.entrust_worker(id, self.judge.id, worker)?;
        }
        if ready {
            events.extend(self.make_ready(&mut own)?);
            events.extend(add.start.then(|| turn(&mut own, TaskState::InProgress)));
            self.put(Object::Task(own.clone()))?;
        }
        self.tell(&own, events, None)?;
        if add.start {
            let id = RunId(self.ids.next());
            self.begin_run(id, &own, self.by.id)?;
        }
        let decision = match ready {
            true => Decision::Ready,
            false => Decision::Register,
        };
        Ok(([obj].into(), decision))
    }

    pub(super) fn ready_task(&mut self, step: &TaskStep) -> Done<V> {
        let mut own = self.task(step.task)?;
        self.needs_judgement()?;
        if !may(&self.now, self.judge.id, Right::Manage, Node::Task(own.id))? {
            return Err(Reason::NotEntrusted.stop());
        }
        self.expect_task(step.expect, &own)?;
        if own.now.state != TaskState::Draft {
            return Err(Reason::WrongState.stop());
        }
        let obj = Obj::from(own.id);
        self.open(obj)?;
        let events = self.make_ready(&mut own)?;
        self.put(Object::Task(own.clone()))?;
        self.tell(&own, events, None)?;
        Ok(([obj].into(), Decision::Ready))
    }

    /// 引き受ける。
    pub(super) fn take_task(&mut self, step: &TaskStep) -> Done<V> {
        let mut own = self.task(step.task)?;
        let by = self.works()?;
        match own.now.assignee {
            Some(worker) if worker != by => return Err(Reason::NotAssignee.stop()),
            // 担当に決められていないTaskを選んで引き受けるのは、判断に当たる（WMH-23）
            None => self.needs_judgement()?,
            Some(_) => {}
        }
        self.expect_task(step.expect, &own)?;
        if own.now.state != TaskState::Ready {
            return Err(Reason::WrongState.stop());
        }
        let obj = Obj::from(own.id);
        self.open(obj)?;
        let mut events = Vec::new();
        if own.now.assignee.is_none() {
            events.push(self.assign(own.id, None, Some(by))?);
            own.now.assignee = Some(by);
        }
        events.push(turn(&mut own, TaskState::InProgress));
        self.put(Object::Task(own.clone()))?;
        self.entrust_worker(own.id, by, by)?;
        self.tell(&own, events, None)?;
        Ok(([obj].into(), Decision::Assign))
    }

    pub(super) fn edit_task(&mut self, edit: &TaskEdit) -> Done<V> {
        let old = self.task(edit.task)?;
        let requester = edit.requester.map(|id| self.other_actor(id)).transpose()?;
        let assignee = edit.assignee.flatten();
        let assignee = assignee.map(|id| self.other_actor(id)).transpose()?;
        // 前の親も、渡された親も、読む相手に送れるかを確かめる。同じ親を渡されたときも、先に確かめる
        let moved = edit.parent.filter(|to| *to != old.now.parent);
        let left = old.now.parent.filter(|_| moved.is_some());
        for parent in edit.parent.flatten().into_iter().chain(left) {
            self.seen(parent.into(), || [(parent.into(), None)].into())?;
        }
        // 外すことになる相手も確かめる。読めないまま外したり、あることを伏せて残したりしない
        let goals = self.now.above(Node::Task(old.id))?.into_iter();
        let goals = goals.filter_map(|on| match on {
            Node::Goal(id) => Some(id),
            _ => None,
        });
        let goals = Turned::new(goals, edit.goals.as_ref());
        let projects = Turned::new(self.now.projects(old.id.into())?, edit.projects.as_ref());
        let given = edit.goals.iter().flatten().chain(&goals.removed);
        let given = given.map(|id| Obj::from(*id));
        let others = edit.projects.iter().flatten().chain(&projects.removed);
        for tie in given.chain(others.map(|id| (*id).into())) {
            self.seen(tie, || [(tie, None)].into())?;
        }
        let ties = moved.flatten().map(Obj::from).into_iter();
        let ties = ties.chain(goals.added.iter().map(|id| (*id).into()));
        let ties: Vec<Obj> = ties
            .chain(projects.added.iter().map(|id| (*id).into()))
            .collect();
        let sources = self.sources(
            Kind::Task,
            Basis {
                derived_from: &edit.derived_from,
                ties: &ties,
                ..Basis::default()
            },
        )?;
        if let Some(inputs) = &edit.fields.inputs {
            self.cited(inputs)?;
            self.reads_inputs(&old)?;
        }
        self.needs_judgement()?;
        let writes = self.may_edit(&old, edit, &goals)?;
        self.expect_task(edit.expect, &old)?;

        let (id, obj, state) = (old.id, Obj::from(old.id), old.now.state);
        let over = is_over(&Object::Task(old.clone()));
        let redefines = edit.fields != TaskFields::default();
        let requested = edit
            .requester
            .filter(|id| old.now.held.requester != Some(*id));
        if requested.is_some() && old.now.held.requester.is_some() {
            return Err(Reason::RequesterFixed.stop());
        }
        let assigned = edit.assignee.filter(|to| *to != old.now.assignee);
        let drops = assigned == Some(None);
        if (over && (redefines || assigned.is_some()))
            || (requested.is_some() && state != TaskState::Draft)
            || (drops && state == TaskState::InReview)
        {
            return Err(Reason::WrongState.stop());
        }
        if let Some(to) = moved {
            self.can_move(&old, to)?;
        }
        for (goal, _) in goals.all() {
            let object = find(&self.now, goal.into())?;
            if object.as_ref().is_none_or(is_over) {
                return Err(Reason::WrongState.about([(goal.into(), None)].into()));
            }
        }
        if drops && let Some(run) = self.now.running(id)? {
            return Err(Reason::RunActive.about([(run.into(), None)].into()));
        }
        if requested.is_some() {
            requester.iter().try_for_each(can_request)?;
        }
        if assigned.is_some() {
            assignee.iter().try_for_each(can_work)?;
        }

        self.open(obj)?;
        let reason = self.write_reason(obj, edit.reason.as_ref())?;
        let (mut own, mut events) = (old.clone(), Vec::new());
        if let Some(title) = &edit.title {
            let title = self.rewrite(obj, Field::Title, Some(old.now.title), title)?;
            own.now.title = title.unwrap_or(old.now.title);
        }
        if let Some(summary) = &edit.summary {
            own.now.summary = self.rewrite(obj, Field::Summary, old.now.summary, summary)?;
        }
        let texts = |now: &TaskNow| {
            [
                (Field::Title, Some(now.title)),
                (Field::Summary, now.summary),
            ]
        };
        edited(obj, texts(&old.now), texts(&own.now), &mut events);
        if redefines {
            self.redefine(&mut own, &edit.fields, &mut events)?;
        }
        if let Some(requester) = requested {
            let held = &mut own.now.held;
            held.requester = Some(requester);
            let from = core::mem::replace(&mut held.owner, requester);
            events.push(Event {
                from: Some(Value::Obj(from.into())),
                to: Some(Value::Obj(requester.into())),
                ..Event::new(EventKind::Rights, obj)
            });
        }
        if let Some(to) = assigned {
            events.push(self.assign(id, old.now.assignee, to)?);
            own.now.assignee = to;
            if to.is_none() && state == TaskState::InProgress {
                events.push(turn(&mut own, TaskState::Ready));
            }
        }
        if let Some(to) = moved {
            own.now.parent = to;
            let [from, to] = [left, to].map(|own| own.map(|id| Value::Obj(id.into())));
            events.push(Event {
                from,
                to,
                ..Event::new(EventKind::Link, obj)
            });
        }
        let goals_now = goals.all().map(|(goal, added)| {
            let edge = Edge::TaskGoal { task: id, goal };
            (edge, Obj::from(goal), added)
        });
        let projects_now = projects.all().map(|(project, added)| {
            let edge = Edge::Project { project, obj };
            (edge, Obj::from(project), added)
        });
        for (edge, other, added) in goals_now.chain(projects_now) {
            events.push(self.retie(obj, edge, other, added)?);
        }
        events.extend(self.derive(obj, &edit.derived_from)?);
        if own != old || !events.is_empty() {
            self.put(Object::Task(own.clone()))?;
        }
        for parent in left.into_iter().chain(moved.flatten()) {
            self.bump(parent.into())?;
        }
        if requested.is_some() || moved.flatten().is_some() || !goals.added.is_empty() {
            // 決定権者か、上の対象が替わったので、上の決定権者と、下の決定権者の間を残す
            let below = owners_below(&self.now, Node::Task(id))?;
            let pairs = placing(&self.now, Node::Task(id), &below)?;
            self.entrust(pairs, EntrustedBy::Below)?;
        }
        if let Some(worker) = own.now.assignee
            && (requested.is_some() || assigned.is_some())
        {
            let by = match assigned {
                Some(_) => self.judge.id,
                None => own.now.held.owner,
            };
            self.entrust_worker(id, by, worker)?;
        }
        self.tell(&own, events, reason)?;
        let before = old.now.held.audience;
        let after = match self.wrote {
            true => self.written(&before, &sources)?,
            false => sources
                .iter()
                .fold(before.clone(), |now, source| now.strictest(source)),
        };
        self.tighten(obj, before, after)?;
        let decision = match writes {
            true => Decision::Edit,
            false => Decision::Assign,
        };
        Ok(([obj].into(), decision))
    }

    /// 直してよいか。担当のほかも直すなら `true`。
    ///
    /// 下書きの間は、起票者も、内容と担当を直せる。担当は、自分から外れられる。依頼者を初めて決めるのは、
    /// 今の決定権者だけ。親に結ぶには、そのTaskの `manage` と、親の `plan` が、外すには、親の `plan` が要る。
    /// Goalを結ぶ、外すには、両方の `plan` が要る。Projectは、内容と同じに扱う。
    fn may_edit(
        &self,
        old: &Task,
        edit: &TaskEdit,
        goals: &Turned<GoalId>,
    ) -> Result<bool, Stop<V::Error>> {
        let (who, on) = (self.judge.id, Node::Task(old.id));
        let makes = old.now.state == TaskState::Draft && old.made.by == who;
        let texts = edit.title.is_some() || edit.summary.is_some();
        let others = edit.requester.is_some() || !edit.derived_from.is_empty();
        let others = others || edit.projects.is_some();
        let writes = texts || others || edit.fields != TaskFields::default();
        let manages = may(&self.now, who, Right::Manage, on)?;
        let (joins, left) = (edit.parent.flatten(), old.now.parent);
        let moves = joins.is_some() || (edit.parent.is_some() && left.is_some());
        let ties = moves || edit.goals.is_some();
        if (joins.is_some() && !manages)
            || ((writes || (edit.assignee.is_none() && !ties)) && !makes && !manages)
        {
            return Err(Reason::NotEntrusted.stop());
        }
        if edit.goals.is_some() && !may(&self.now, who, Right::Plan, on)? {
            return Err(Reason::NotEntrusted.stop());
        }
        for (goal, _) in goals.all() {
            if !may(&self.now, who, Right::Plan, Node::Goal(goal))? {
                return Err(Reason::NotEntrusted.about([(goal.into(), None)].into()));
            }
        }
        if moves {
            let left = left.filter(|_| joins != left);
            for parent in joins.into_iter().chain(left) {
                if !may(&self.now, who, Right::Plan, Node::Task(parent))? {
                    return Err(Reason::NotEntrusted.about([(parent.into(), None)].into()));
                }
            }
        }
        if edit.requester.is_some() {
            self.names_requester(&old.now.held)?;
        }
        if let Some(to) = edit.assignee {
            let leaves = to.is_none() && old.now.assignee == Some(who);
            if !makes && !leaves && !may(&self.now, who, Right::Plan, on)? {
                return Err(Reason::NotEntrusted.stop());
            }
        }
        Ok(writes || ties || edit.assignee.is_none())
    }

    /// 親を `to` にできる状態か（WMH-4、5、20）。
    fn can_move(&self, old: &Task, to: Option<TaskId>) -> Result<(), Stop<V::Error>> {
        if let Some(left) = old.now.parent {
            let parent = task(&self.now, left)?;
            if parent.is_some_and(|own| own.now.state == TaskState::Done) {
                return Err(Reason::WrongState.about([(left.into(), None)].into()));
            }
        }
        let Some(to) = to else { return Ok(()) };
        if old.now.state == TaskState::Cancelled {
            return Err(Reason::WrongState.stop());
        }
        let parent = find(&self.now, to.into())?;
        if parent.as_ref().is_none_or(is_over) {
            return Err(Reason::WrongState.about([(to.into(), None)].into()));
        }
        self.no_cycle(old.id, to, to)
    }

    // ---- 部品 ----

    /// 操作の相手。
    pub(super) fn task(&self, id: TaskId) -> Result<Task, Stop<V::Error>> {
        match self.target(Node::Task(id))? {
            Object::Task(own) => Ok(own),
            _ => Err(Stop::Broken("違う対象が返った")),
        }
    }

    pub(super) fn expect_task(
        &self,
        expect: Option<Rev>,
        own: &Task,
    ) -> Result<(), Stop<V::Error>> {
        self.expect(expect, Object::Task(own.clone()).item(false))
    }

    /// 今の資料の文章を、読む相手に送れるか。送れなければ、置き換える編集を断る。同じ内容かどうかが、
    /// 版と更新番号の違いに表れるため（WMH-17）。
    fn reads_inputs(&self, own: &Task) -> Result<(), Stop<V::Error>> {
        for input in definition(&self.now, own)?.inputs {
            let (to, mut texts) = (self.reference(input)?, Vec::new());
            let _ = to.map(|id| texts.push(id));
            for id in texts {
                let withheld = match self.now.text_audience(id)? {
                    TextAudience::Missing => return Err(Stop::Broken("参照の文章がない")),
                    TextAudience::Follows => false,
                    TextAudience::Own(value) => !value.readable(&self.reader),
                };
                if withheld {
                    return Err(Reason::Withheld.about([(own.id.into(), None)].into()));
                }
            }
        }
        Ok(())
    }

    fn reference(&self, id: RefId) -> Result<Ref<TextId>, Stop<V::Error>> {
        let to = self.now.reference(id)?;
        to.ok_or(Stop::Broken("参照がない"))
    }

    /// 文章を書く。前と同じなら前のまま、空なら `None`。
    fn rewrite(
        &mut self,
        of: Obj,
        field: Field,
        old: Option<TextId>,
        text: &str,
    ) -> Result<Option<TextId>, Stop<V::Error>> {
        if text.trim().is_empty() {
            return Ok(None);
        }
        match old {
            Some(old) if self.now.same_text(old, text)? => Ok(Some(old)),
            _ => self.write(of, field, text, None).map(Some),
        }
    }

    /// `fields` を当てた定義。前と同じ内容の条件と資料は、前の行を使い続ける。
    fn define(
        &mut self,
        obj: Obj,
        old: &TaskDef,
        fields: &TaskFields,
    ) -> Result<TaskDef, Stop<V::Error>> {
        let mut def = old.clone();
        for (own, field, text) in [
            (&mut def.purpose, Field::Purpose, &fields.purpose),
            (&mut def.scope, Field::Scope, &fields.scope),
            (
                &mut def.out_of_scope,
                Field::OutOfScope,
                &fields.out_of_scope,
            ),
            (
                &mut def.integrate_into,
                Field::IntegrateInto,
                &fields.integrate_into,
            ),
        ] {
            if let Some(text) = text {
                *own = self.rewrite(obj, field, *own, text)?;
            }
        }
        if let Some(conditions) = &fields.conditions {
            let mut left = core::mem::take(&mut def.conditions);
            for text in conditions {
                let mut same = None;
                for (at, (_, own)) in left.iter().enumerate() {
                    if self.now.same_text(*own, text)? {
                        same = Some(at);
                        break;
                    }
                }
                def.conditions.push(match same {
                    Some(at) => left.remove(at),
                    None => {
                        let id = ConditionId(self.ids.next());
                        (id, self.write(obj, Field::Condition, text, None)?)
                    }
                });
            }
        }
        if let Some(inputs) = &fields.inputs {
            let mut left = core::mem::take(&mut def.inputs);
            for to in inputs {
                let mut same = None;
                for (at, own) in left.iter().enumerate() {
                    if self.is_same_ref(*own, to)? {
                        same = Some(at);
                        break;
                    }
                }
                def.inputs.push(match same {
                    Some(at) => left.remove(at),
                    None => {
                        self.wrote = true;
                        self.refer(obj, Role::Input, to)?
                    }
                });
            }
        }
        Ok(def)
    }

    fn is_same_ref(&self, old: RefId, new: &Ref) -> Result<bool, Stop<V::Error>> {
        let old = self.reference(old)?;
        let (mut ids, mut texts) = (Vec::new(), Vec::new());
        let shape = old.map(|id| ids.push(id));
        if shape != new.clone().map(|text| texts.push(text)) {
            return Ok(false);
        }
        for (id, text) in ids.into_iter().zip(&texts) {
            if !self.now.same_text(id, text)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// 定義を変える。下書きの間は、版にしない。依頼した後なら、次の版にする（WMH-13）。
    fn redefine(
        &mut self,
        own: &mut Task,
        fields: &TaskFields,
        events: &mut Vec<Event>,
    ) -> Result<(), Stop<V::Error>> {
        let obj = Obj::from(own.id);
        let old = definition(&self.now, own)?;
        let new = self.define(obj, &old, fields)?;
        if new == old {
            return Ok(());
        }
        if own.now.state != TaskState::Draft {
            let lack = lack(own.now.held.requester, &new);
            if lack != Lack::default() {
                return Err(Reason::NotReady(lack).stop());
            }
            events.push(self.fix(own, new)?);
            return Ok(());
        }
        // 版になっていない定義にだけあった参照は、もうどこからも使われない
        let fixed = match own.now.version.now {
            Some(version) => self.now.task_def(own.id, version)?,
            None => None,
        };
        let kept = |id: &RefId| fixed.as_ref().is_some_and(|def| def.inputs.contains(id));
        for id in &old.inputs {
            if !new.inputs.contains(id) && !kept(id) {
                let (id, act) = (*id, self.act);
                self.now.push(Change::End(End::Ref { id, act }))?;
            }
        }
        let texts = |def: &TaskDef| {
            [
                (Field::Purpose, def.purpose),
                (Field::Scope, def.scope),
                (Field::OutOfScope, def.out_of_scope),
                (Field::IntegrateInto, def.integrate_into),
            ]
        };
        edited(obj, texts(&old), texts(&new), events);
        for (field, changed) in [
            (Field::Condition, old.conditions != new.conditions),
            (Field::Reference, old.inputs != new.inputs),
        ] {
            events.extend(changed.then(|| Event {
                field: Some(field),
                ..Event::new(EventKind::Edited, obj)
            }));
        }
        own.now.draft = Some(new);
        Ok(())
    }

    /// 定義を、次の版として決める。番号は、これまでに使った番号の次にする。
    fn fix(&mut self, own: &mut Task, def: TaskDef) -> Result<Event, Stop<V::Error>> {
        let number = own.now.version.used.checked_add(1);
        let number = number.ok_or(Stop::Broken("版の番号が尽きた"))?;
        let version = Ver::new(number).ok_or(Stop::Broken("版の番号が尽きた"))?;
        let (task, act) = (own.id, self.act);
        self.now.push(Change::Add(Fixed::TaskVersion {
            task,
            version,
            def,
            act,
        }))?;
        let old = core::mem::replace(
            &mut own.now.version,
            Version {
                now: Some(version),
                used: number,
            },
        );
        own.now.draft = None;
        Ok(Event {
            from: old.now.map(Value::Version),
            to: Some(Value::Version(version)),
            ..Event::new(EventKind::Version, task.into())
        })
    }

    /// 足りないものがなければ、依頼できる状態にする（WMH-18）。前の版から変わっていなければ、版は
    /// 増やさない。
    fn make_ready(&mut self, own: &mut Task) -> Result<Vec<Event>, Stop<V::Error>> {
        let lack = lack(own.now.held.requester, &definition(&self.now, own)?);
        if lack != Lack::default() {
            return Err(Reason::NotReady(lack).stop());
        }
        let mut events = Vec::new();
        if let Some(def) = own.now.draft.take() {
            events.push(self.fix(own, def)?);
        }
        events.push(turn(own, TaskState::Ready));
        Ok(events)
    }

    /// 結び付きを足すか外す。
    pub(super) fn retie(
        &mut self,
        obj: Obj,
        edge: Edge,
        other: Obj,
        added: bool,
    ) -> Result<Event, Stop<V::Error>> {
        self.now.push(match added {
            true => Change::Link(edge),
            false => Change::Unlink(edge),
        })?;
        let other = Some(Value::Obj(other));
        let (from, to) = if added { (None, other) } else { (other, None) };
        Ok(Event {
            from,
            to,
            ..Event::new(EventKind::Link, obj)
        })
    }

    /// 担当の記録を足す。
    fn assign(
        &mut self,
        id: TaskId,
        from: Option<ActorId>,
        to: Option<ActorId>,
    ) -> Result<Event, Stop<V::Error>> {
        let (on, act) = (Node::Task(id), self.act);
        self.now
            .push(Change::Add(Fixed::Assignment { on, to, act }))?;
        let [from, to] = [from, to].map(|own| own.map(|id| Value::Obj(id.into())));
        Ok(Event {
            from,
            to,
            ..Event::new(EventKind::Assignment, id.into())
        })
    }

    /// 担当になった相手を、決めた人と決定権者が任せた相手として残す（WMH-22）。
    fn entrust_worker(
        &mut self,
        id: TaskId,
        by: ActorId,
        worker: ActorId,
    ) -> Result<(), Stop<V::Error>> {
        let pairs = assigning(&self.now, Node::Task(id), by, worker)?;
        self.entrust(pairs, EntrustedBy::Assignment)
    }

    /// 内容の元を残す。
    pub(super) fn derive(
        &mut self,
        obj: Obj,
        origins: &[Origin],
    ) -> Result<Vec<Event>, Stop<V::Error>> {
        let mut events = Vec::new();
        for origin in origins {
            self.refer(obj, Role::DerivedFrom, &origin.to)?;
            let to = match origin.to {
                Ref::Wmh(to, ..) => Some(Value::Obj(to)),
                _ => None,
            };
            events.push(Event {
                to,
                ..Event::new(EventKind::Link, obj)
            });
        }
        Ok(events)
    }

    /// 履歴に、変えた後の版と理由を付けて残す。
    pub(super) fn tell(
        &mut self,
        own: &Task,
        events: Vec<Event>,
        reason: Option<TextId>,
    ) -> Result<(), Stop<V::Error>> {
        let version = own.now.version.now;
        events.into_iter().try_for_each(|event| {
            self.event(Event {
                version,
                reason,
                ..event
            })
        })
    }
}

pub(super) fn turn(own: &mut Task, to: TaskState) -> Event {
    let from = core::mem::replace(&mut own.now.state, to);
    let [from, to] = [from, to].map(|own| Some(Value::State(State::Task(own))));
    Event {
        from,
        to,
        ..Event::new(EventKind::State, own.id.into())
    }
}

/// 変わった文章だけを、履歴に足す。
fn edited<const N: usize>(
    obj: Obj,
    old: [(Field, Option<TextId>); N],
    new: [(Field, Option<TextId>); N],
    events: &mut Vec<Event>,
) {
    for ((field, from), (_, to)) in old.into_iter().zip(new) {
        events.extend((from != to).then(|| Event {
            field: Some(field),
            from: from.map(Value::Text),
            to: to.map(Value::Text),
            ..Event::new(EventKind::Edited, obj)
        }));
    }
}

/// 依頼者は決定権者になるので、判断できる、活動中のActorに限る。
fn can_request<E>(who: &Actor) -> Result<(), Stop<E>> {
    let about = [(who.id.into(), None)].into();
    match who.kind {
        ActorKind::Automation => Err(Reason::Unfit(Input::Requester).about(about)),
        _ => can_work(who),
    }
}

fn can_work<E>(who: &Actor) -> Result<(), Stop<E>> {
    match who.now.state {
        Life::Active => Ok(()),
        Life::Retired => Err(Reason::RetiredActor.about([(who.id.into(), None)].into())),
    }
}
