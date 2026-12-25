//! 実行の開始、報告、確定（WMH-2、13、15、18、19、33）。

use alloc::collections::BTreeSet;

use super::{
    artifacts::{Maker, Prepared, check_reported},
    links::{Waiting, standing},
    tasks::turn,
    visibility::Basis,
    *,
};
use crate::{
    names::names,
    rights::may,
    view::{run, task},
};

names! {
    /// 報告する結果。
    Ending {
        Succeeded = "succeeded",
        Failed = "failed",
        Interrupted = "interrupted",
    }
    /// 報告を待たずに決める、実行の状態。
    Settled {
        Unknown = "unknown",
        Failed = "failed",
        Interrupted = "interrupted",
    }
}

impl From<Ending> for RunState {
    fn from(own: Ending) -> Self {
        match own {
            Ending::Succeeded => Self::Succeeded,
            Ending::Failed => Self::Failed,
            Ending::Interrupted => Self::Interrupted,
        }
    }
}

impl From<Settled> for RunState {
    fn from(own: Settled) -> Self {
        match own {
            Settled::Unknown => Self::Unknown,
            Settled::Failed => Self::Failed,
            Settled::Interrupted => Self::Interrupted,
        }
    }
}

/// 報告する相手。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reported {
    Run(RunId),
    /// 動いている実行。なければ、始めてから報告する。
    ///
    /// 版は、どの版の報告か。実行が動いていなければ、省けるのは、作業中に入ってから版が変わっていない
    /// ときだけ。動いていれば、その実行の版と違うと断る（WMH-1）。
    Task(TaskId, Option<Ver>),
}

/// 実行の結果を決め、報告を足す。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunReport {
    pub on: Reported,
    /// `on` を読んだときの更新番号。
    pub expect: Option<Rev>,
    pub result: Ending,
    pub summary: String,
    pub body: String,
    pub checked: Option<String>,
    pub unchecked: Option<String>,
    /// 受入条件ごとの確かめ。報告する版の条件だけを、1回ずつ書ける。書かない条件があってもよい。
    pub checks: Vec<CheckInput>,
    /// 挙げる成果物。実行が作ったものは、一緒に登録する。
    pub artifacts: Vec<ReportedArtifact>,
    /// 訂正する、前の報告。`on` は、その報告の実行かTask。
    pub corrects: Option<ReportId>,
    /// 実行した人。省くと、記録する人か、実行を始めた人。ほかの人の分を記録できるのは、エージェントが、
    /// 発端を付けて、人の実行を記録するときだけ。
    pub executor: Option<ActorId>,
    pub ai: Option<Ai>,
    pub external: Option<External>,
    pub derived_from: Vec<Origin>,
}

/// 受入条件の一つを、確かめた結果。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CheckInput {
    pub condition: ConditionId,
    pub result: Assessed,
    /// どう確かめたか。
    pub how: Option<String>,
}

/// 報告の届かない実行を `unknown` にするか、`unknown` の結果を決める。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunSettle {
    pub run: RunId,
    pub expect: Option<Rev>,
    pub to: Settled,
    pub reason: String,
}

impl RunReport {
    pub(super) fn check<E>(&self) -> Result<(), Stop<E>> {
        filled(Some(&self.summary), Input::Summary)?;
        filled(Some(&self.body), Input::Body)?;
        let conditions: BTreeSet<_> = self.checks.iter().map(|own| own.condition).collect();
        if conditions.len() != self.checks.len() {
            return Err(Reason::Unfit(Input::Checks).stop());
        }
        check_reported(&self.artifacts)
    }
}

/// 報告の値を決める元と、挙げる成果物。
struct Content<'a> {
    sources: Vec<Audience>,
    artifacts: Vec<Prepared<'a>>,
}

/// 代理にならない操作の、判断の種類。代理の記録を作らないので、どこにも残らない。
pub(super) const NOT_JUDGED: Decision = Decision::Register;

impl<V: View> Desk<'_, V> {
    pub(super) fn start_run(&mut self, step: &TaskStep) -> Done<V> {
        let own = self.task(step.task)?;
        let by = self.works()?;
        if own.now.assignee != Some(by) {
            return Err(Reason::NotAssignee.stop());
        }
        self.expect_task(step.expect, &own)?;
        self.can_start(&own)?;

        let id = RunId(self.ids.next());
        self.open(id.into())?;
        self.begin_run(id, &own, own.now.version.now, by)?;
        self.put(Object::Task(own.clone()))?;
        Ok(([id.into(), own.id.into()].into(), NOT_JUDGED))
    }

    pub(super) fn report_run(&mut self, report: &RunReport) -> Done<V> {
        let given = report.executor.map(|id| self.other_actor(id)).transpose()?;
        if let Some(old) = report.corrects {
            return self.correct_report(report, old, given.as_ref());
        }
        let (known, mut own) = match report.on {
            Reported::Run(id) => {
                let (run, own) = self.run_and_task(id)?;
                (Some(run), own)
            }
            Reported::Task(id, _) => {
                let own = self.task(id)?;
                let known = self.now.running(id)?;
                let known = known.map(|id| self.run_and_task(id)).transpose()?;
                (known.map(|own| own.0), own)
            }
        };
        let named = self.named_version(report.on)?;
        let content = self.read_content(report, &own)?;
        let by = self.works()?;
        let executor = match &known {
            Some(run) => {
                let stands = run.executor == by || own.now.assignee == Some(by);
                self.may_record(given.as_ref(), run.executor, stands)?;
                run.executor
            }
            None => {
                let executor = given.as_ref().map_or(by, |own| own.id);
                if own.now.assignee != Some(executor) {
                    return Err(Reason::NotAssignee.stop());
                }
                self.may_record(given.as_ref(), executor, executor == by)?;
                executor
            }
        };
        match (report.on, &known) {
            (Reported::Run(_), Some(run)) => self.expect_run(report.expect, run)?,
            _ => self.expect_task(report.expect, &own)?,
        }
        match &known {
            Some(run) if matches!(run.now.state, RunState::Running | RunState::Unknown) => {}
            Some(_) => return Err(Reason::WrongState.stop()),
            None => self.can_start(&own)?,
        }
        let version = match &known {
            Some(run) => {
                let settled = (run.id.into(), run.task_version);
                self.is_settled(named, settled, own.id)?;
                Some(run.task_version)
            }
            None => self.version_read(named, &own)?,
        };
        let checks = self.read_checks(report, own.id, version)?;

        let id = ReportId(self.ids.next());
        self.open(id.into())?;
        let mut run = match known {
            Some(run) => run,
            None => {
                let id = RunId(self.ids.next());
                self.begin_run(id, &own, version, executor)?
            }
        };
        self.turn_run(&mut run, report.result.into(), None)?;
        // 遅れて届いた報告は、作業中で、ほかに動いている実行がないときだけ、受入の対象になる
        let others = self.now.running(own.id)?.is_some_and(|on| on != run.id);
        let reviewed =
            report.result == Ending::Succeeded && own.now.state == TaskState::InProgress && !others;
        let artifacts = self.file_report(id, report, (content, checks), (&run, &own), reviewed)?;
        own = self.reread(own.id)?;
        let event = reviewed.then(|| turn(&mut own, TaskState::InReview));
        if reviewed {
            own.now.in_review = Some(id);
        }
        self.put(Object::Task(own.clone()))?;
        self.tell(&own, Vec::from_iter(event), None)?;
        let mut targets = Vec::from([run.id.into(), id.into()]);
        targets.extend(artifacts);
        targets.push(own.id.into());
        Ok((targets, NOT_JUDGED))
    }

    /// 前の報告を書き換えずに、新しい報告で置き換える（WMH-13）。受入待ちなら、代わりに受入の対象に
    /// なる。そのほかでは、前の報告とTaskの状態は変わらない。
    fn correct_report(
        &mut self,
        report: &RunReport,
        old: ReportId,
        given: Option<&Actor>,
    ) -> Done<V> {
        let (item, mut own) = match report.on {
            Reported::Run(id) => {
                let (run, own) = self.run_and_task(id)?;
                (Object::Run(run).item(false), own)
            }
            Reported::Task(id, _) => {
                let own = self.task(id)?;
                (Object::Task(own.clone()).item(false), own)
            }
        };
        let refs = || Vec::from([(Obj::from(old), None)]);
        self.seen(old.into(), refs)?;
        let mut old =
            crate::view::report(&self.now, old)?.ok_or(Stop::Broken("訂正する報告がない"))?;
        let fits = match report.on {
            Reported::Run(id) => old.run == id,
            Reported::Task(id, _) => old.task == id,
        };
        if !fits {
            return Err(Reason::Unfit(Input::Corrects).about(refs()));
        }
        let named = self.named_version(report.on)?;
        let mut content = self.read_content(report, &own)?;
        content.sources.push(old.now.audience.clone());
        let by = self.works()?;
        let stands = [old.executor, old.made.by].contains(&by) || own.now.assignee == Some(by);
        self.may_record(given, old.executor, stands)?;
        self.expect(report.expect, item)?;
        self.is_settled(named, (old.id.into(), old.task_version), own.id)?;
        if old.result != report.result.into() {
            return Err(Reason::ResultFixed(old.now.state).about(refs()));
        }
        if let Some(by) = old.now.corrected_by {
            let shown = self.shown(by.into())?.then_some((by.into(), None));
            return Err(Reason::AlreadyCorrected.about(Vec::from_iter(shown)));
        }
        let checks = self.read_checks(report, own.id, Some(old.task_version))?;

        let id = ReportId(self.ids.next());
        self.open(id.into())?;
        let (run, _) = self.run_and_task(old.run)?;
        let pending = old.now.state == ReportState::Pending;
        let artifacts = self.file_report(id, report, (content, checks), (&run, &own), pending)?;
        own = self.reread(own.id)?;
        let again = crate::view::report(&self.now, old.id)?;
        old = again.ok_or(Stop::Broken("訂正する報告がない"))?;
        old.now.corrected_by = Some(id);
        let mut event = Event::new(EventKind::Replaced, old.id.into());
        if pending {
            let from = core::mem::replace(&mut old.now.state, ReportState::Corrected);
            let states = [from, ReportState::Corrected];
            [event.from, event.to] = states.map(|own| Some(Value::State(State::Report(own))));
            own.now.in_review = Some(id);
        }
        let mut targets = Vec::from([id.into()]);
        targets.extend(artifacts);
        targets.extend([Obj::from(old.id), own.id.into()]);
        self.put(Object::Report(old))?;
        self.event(event)?;
        // 受入待ちでなければ、Taskは変わらない。結んだのは報告の側なので、日時は進めない
        match pending {
            true => self.put(Object::Task(own))?,
            false => self.bump(own.id.into())?,
        }
        Ok((targets, NOT_JUDGED))
    }

    pub(super) fn settle_run(&mut self, settle: &RunSettle) -> Done<V> {
        let (mut run, own) = self.run_and_task(settle.run)?;
        let by = self.works()?;
        let stands = run.executor == by || own.now.assignee == Some(by);
        if !stands && !may(&self.now, by, Right::Plan, Node::Task(own.id))? {
            let refs = [(run.id.into(), None), (own.id.into(), None)];
            let needed = self.needed(Node::Task(own.id), &[Right::Plan])?;
            return Err(Reason::NotEntrusted(needed).about(refs.into()));
        }
        self.expect_run(settle.expect, &run)?;
        let from = match settle.to {
            Settled::Unknown => RunState::Running,
            Settled::Failed | Settled::Interrupted => RunState::Unknown,
        };
        if run.now.state != from {
            return Err(Reason::WrongState.stop());
        }

        let obj = Obj::from(run.id);
        self.open(obj)?;
        let reason = self.write_reason(obj, Some(&settle.reason))?;
        self.turn_run(&mut run, settle.to.into(), reason)?;
        self.put(Object::Task(own.clone()))?;
        Ok(([obj, own.id.into()].into(), NOT_JUDGED))
    }

    // ---- 部品 ----

    /// 作業に付けた版。ない版なら断る。
    fn named_version(&self, on: Reported) -> Result<Option<Ver>, Stop<V::Error>> {
        let Reported::Task(id, Some(version)) = on else {
            return Ok(None);
        };
        let obj = Obj::from(id);
        match self.now.has_version(obj, version)? {
            true => Ok(Some(version)),
            false => Err(Reason::NotFound.about([(obj, Some(version))].into())),
        }
    }

    /// 付けた版が、実行か、訂正する報告の、もう決まっている版と同じか（WMH-1）。
    fn is_settled(
        &self,
        named: Option<Ver>,
        (of, settled): (Obj, Ver),
        task: TaskId,
    ) -> Result<(), Stop<V::Error>> {
        match named.is_none_or(|own| own == settled) {
            true => Ok(()),
            false => {
                let refs = [(of, None), (task.into(), Some(settled))];
                Err(Reason::OtherVersion.about(refs.into()))
            }
        }
    }

    /// 始めずに報告するときの、報告する版。版を付けなければ、作業中に入った時の版を読んだものとみなす。その
    /// 後に版が変わっていれば、読んでいない版の報告にしないように断る（WMH-1）。
    fn version_read(&self, named: Option<Ver>, own: &Task) -> Result<Option<Ver>, Stop<V::Error>> {
        if named.is_some() {
            return Ok(named);
        }
        let (obj, now) = (Obj::from(own.id), own.now.version.now);
        let turns = self.now.turns(obj)?;
        let working = State::Task(TaskState::InProgress);
        let entered = turns.iter().rfind(|own| own.to == working);
        let entered = entered.ok_or(Stop::Broken("作業中に入った履歴がない"))?;
        match entered.version == now {
            true => Ok(now),
            false => Err(Reason::VersionMoved.about([(obj, now)].into())),
        }
    }

    /// 報告の元と、挙げた成果物の版を読む。どれも、あって、読む相手に送れるものだけ（WMH-17）。
    fn read_content<'r>(
        &self,
        report: &'r RunReport,
        own: &Task,
    ) -> Result<Content<'r>, Stop<V::Error>> {
        let sources = self.sources(
            Kind::Report,
            Basis {
                derived_from: &report.derived_from,
                ties: &[own.id.into()],
                ..Basis::default()
            },
        )?;
        let mut sources = sources;
        let artifacts = self.read_reported(&report.artifacts)?;
        let origins = report.derived_from.iter().filter_map(|own| match own.to {
            Ref::Wmh(obj, ..) => Some(obj),
            _ => None,
        });
        let mut named: Vec<Obj> = origins.collect();
        named.push(own.id.into());
        named.extend(report.corrects.map(Obj::from));
        sources.extend(self.entangled(&artifacts, &named)?);
        Ok(Content { sources, artifacts })
    }

    /// `executor` の実行を、操作した人が記録してよいか。`stands` は、自分として報告できるか。
    /// できなければ、エージェントが、発端を付けて、示した人の分を記録するときだけ許す（WMH-25）。
    fn may_record(
        &self,
        given: Option<&Actor>,
        executor: ActorId,
        stands: bool,
    ) -> Result<(), Stop<V::Error>> {
        let about = |own: &Actor| Vec::from([(own.id.into(), None)]);
        match given {
            Some(own) if own.id != executor => {
                Err(Reason::Unfit(Input::Executor).about(about(own)))
            }
            _ if stands => Ok(()),
            None => Err(Reason::NotExecutor.stop()),
            Some(own) if (self.by.kind, own.kind) != (ActorKind::Agent, ActorKind::Person) => {
                Err(Reason::ProxyNotAllowed.stop())
            }
            Some(own) if own.now.state == Life::Retired => Err(Reason::Retired.about(about(own))),
            Some(_) if self.request.source.is_none() => Err(Reason::Missing(Input::Source).stop()),
            Some(_) => Ok(()),
        }
    }

    /// 条件ごとの確かめを、報告する版の条件の並びの順にする。その版にない条件があれば断る。
    fn read_checks<'i>(
        &self,
        report: &'i RunReport,
        task: TaskId,
        version: Option<Ver>,
    ) -> Result<Vec<&'i CheckInput>, Stop<V::Error>> {
        if report.checks.is_empty() {
            return Ok(Vec::new());
        }
        let version = version.ok_or(Stop::Broken("報告する版がない"))?;
        let def = self.now.task_def(task, version)?;
        let def = def.ok_or(Stop::Broken("Taskの定義がない"))?;
        let find = |id| report.checks.iter().find(|own| own.condition == id);
        let all: Vec<_> = def
            .conditions
            .iter()
            .filter_map(|own| find(own.0))
            .collect();
        match all.len() == report.checks.len() {
            true => Ok(all),
            false => Err(Reason::Unfit(Input::Checks).stop()),
        }
    }

    /// 報告を足す。実行、版、実行した人、結果は、実行のものになる。一緒に登録した成果物を返す。
    fn file_report(
        &mut self,
        id: ReportId,
        report: &RunReport,
        (content, checks): (Content, Vec<&CheckInput>),
        (run, own): (&Run, &Task),
        reviewed: bool,
    ) -> Result<Vec<Obj>, Stop<V::Error>> {
        let obj = Obj::from(id);
        let given = (report.ai.clone(), report.external);
        let audience = self.made_value(obj, given, &content.sources)?;
        self.derive(obj, &report.derived_from)?;
        let summary = self.write(obj, Field::Summary, &report.summary, None)?;
        let body = self.write(obj, Field::Body, &report.body, None)?;
        let [checked, unchecked] = [
            (Field::Checked, &report.checked),
            (Field::Unchecked, &report.unchecked),
        ]
        .map(|(field, text)| {
            let text = text.as_ref().filter(|text| !text.trim().is_empty());
            text.map(|text| self.write(obj, field, text, None))
                .transpose()
        });
        let mut listed = Vec::new();
        for own in checks {
            let how = own.how.as_ref().filter(|text| !text.trim().is_empty());
            let how = how.map(|text| self.write(obj, Field::How, text, None));
            listed.push(ReportCheck {
                condition: own.condition,
                result: own.result,
                how: how.transpose()?,
            });
        }
        if own.now.version.now != Some(run.task_version) {
            self.warn(WarningCode::OlderVersion, obj);
        }
        let maker = Maker {
            run: run.id,
            requester: own.now.held.requester,
            owner: own.now.held.owner,
        };
        let filed = self.file_artifacts(content.artifacts, maker, &audience)?;
        self.make(Object::Report(Report {
            id,
            task: own.id,
            task_version: run.task_version,
            run: run.id,
            executor: run.executor,
            result: run.now.state,
            summary,
            body,
            checked: checked?,
            unchecked: unchecked?,
            checks: listed,
            artifacts: filed.listed,
            corrects: report.corrects,
            made: self.act,
            now: ReportNow {
                state: match reviewed {
                    true => ReportState::Pending,
                    false => ReportState::Recorded,
                },
                corrected_by: None,
                rev: Rev(1),
                audience,
            },
        }))?;
        Ok(filed.changed)
    }

    /// 実行と、そのTask。
    fn run_and_task(&self, id: RunId) -> Result<(Run, Task), Stop<V::Error>> {
        self.seen(id.into(), Vec::new)?;
        let own = run(&self.now, id)?.ok_or(Stop::Broken("実行がない"))?;
        let task = task(&self.now, own.task)?.ok_or(Stop::Broken("実行のTaskがない"))?;
        Ok((own, task))
    }

    /// 登録した成果物の値が、Taskにも伝わっていることがあるので、書く前に読み直す。
    fn reread(&self, id: TaskId) -> Result<Task, Stop<V::Error>> {
        task(&self.now, id)?.ok_or(Stop::Broken("実行のTaskがない"))
    }

    fn expect_run(&self, expect: Option<Rev>, own: &Run) -> Result<(), Stop<V::Error>> {
        self.expect(expect, Object::Run(own.clone()).item(false))
    }

    /// 引き受けと実行は、判断ではなく作業なので、操作した人について確かめ、代理では記録できない。
    pub(super) fn works(&self) -> Result<ActorId, Stop<V::Error>> {
        match self.by.id == self.judge.id {
            true => Ok(self.by.id),
            false => Err(Reason::ProxyNotAllowed.stop()),
        }
    }

    /// 実行を始められる状態か（WMH-15、18、19）。待つ相手は、読めるものだけを示す（WMH-17）。
    fn can_start(&self, own: &Task) -> Result<(), Stop<V::Error>> {
        if own.now.state != TaskState::InProgress {
            return Err(Reason::WrongState.stop());
        }
        if let Some(run) = self.now.running(own.id)? {
            return Err(Reason::AlreadyRunning.about([(run.into(), None)].into()));
        }
        let waiting = standing(&self.now, own.id)?.waiting;
        let mut blocks = waiting.into_iter().filter(|(_, blocks)| *blocks);
        let (mut waits, mut never, mut stops) = (Vec::new(), Vec::new(), false);
        blocks.try_for_each(|(on, _)| {
            stops = true;
            let (obj, refs) = match on {
                Waiting::Dependency(on) => (Obj::from(on), &mut waits),
                Waiting::NothingToIntegrate(on) => (on.into(), &mut never),
                Waiting::Question(on) => (on.into(), &mut waits),
                Waiting::External(_) => return Ok(()),
            };
            refs.extend(self.shown(obj)?.then_some((obj, None)));
            Ok::<_, Stop<V::Error>>(())
        })?;
        match stops {
            // 待っても解けないものがあれば、それを先に知らせる
            true if !never.is_empty() => Err(Reason::NothingToIntegrate.about(never)),
            true => Err(Reason::StillWaiting.about(waits)),
            false => Ok(()),
        }
    }

    /// `executor` の実行を、Taskの `version` で始める。
    pub(super) fn begin_run(
        &mut self,
        id: RunId,
        own: &Task,
        version: Option<Ver>,
        executor: ActorId,
    ) -> Result<Run, Stop<V::Error>> {
        let run = Run {
            id,
            task: own.id,
            task_version: version.ok_or(Stop::Broken("Taskの版がない"))?,
            executor,
            made: self.act,
            now: RunNow {
                state: RunState::Running,
                ended_at: None,
                rev: Rev(1),
            },
        };
        self.make(Object::Run(run.clone()))?;
        Ok(run)
    }

    /// 実行の状態を変える。`unknown` なら、終わった時刻も分からない。
    pub(super) fn turn_run(
        &mut self,
        own: &mut Run,
        to: RunState,
        reason: Option<TextId>,
    ) -> Result<(), Stop<V::Error>> {
        let from = core::mem::replace(&mut own.now.state, to);
        own.now.ended_at = (to != RunState::Unknown).then_some(self.act.at);
        self.put(Object::Run(own.clone()))?;
        let [from, to] = [from, to].map(|own| Some(Value::State(State::Run(own))));
        self.event(Event {
            from,
            to,
            reason,
            ..Event::new(EventKind::Run, own.id.into())
        })
    }
}
