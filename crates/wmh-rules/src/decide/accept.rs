//! 受入、差し戻し、受入の訂正（WMH-1、3、4、11、18、22）。

use super::{links::children, parts::is_over, tasks::turn, *};
use crate::{
    rights::{entrusted, may, may_permit, owner, reach},
    view::{report, task},
};

/// 受入待ちの報告を受け入れ、Taskを完了する。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskAccept {
    pub task: TaskId,
    /// 読んだときの更新番号。必ず要る。
    pub expect: Option<Rev>,
    pub report: ReportId,
    /// 古い版で行われた報告が、今の条件も満たすか。
    pub meets_current: bool,
    pub note: Option<String>,
}

/// 受入待ちの報告を差し戻し、Taskを作業中に戻す。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskReturn {
    pub task: TaskId,
    /// 読んだときの更新番号。必ず要る。
    pub expect: Option<Rev>,
    pub reason: String,
}

/// 受入を取り消し、Taskを作業中に戻す。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskCorrect {
    pub task: TaskId,
    pub expect: Option<Rev>,
    pub reason: String,
}

/// 更新番号が渡されたか。読まずに判断することを防ぐ（WMH-11）。
pub(super) fn expected<E>(expect: Option<Rev>) -> Result<(), Stop<E>> {
    match expect {
        Some(_) => Ok(()),
        None => Err(Reason::Missing(Input::Expect).stop()),
    }
}

impl TaskAccept {
    pub(super) fn check<E>(&self) -> Result<(), Stop<E>> {
        expected(self.expect)
    }
}

impl TaskReturn {
    pub(super) fn check<E>(&self) -> Result<(), Stop<E>> {
        filled(Some(&self.reason), Input::Reason)?;
        expected(self.expect)
    }
}

/// 受け入れるか、差し戻してよい人か。自分の結果かは見ない。
pub(super) fn accepts<V: View>(view: &V, who: &Actor, id: TaskId) -> Result<bool, Stop<V::Error>> {
    may(view, who.id, Right::Accept, Node::Task(id))
}

impl<V: View> Desk<'_, V> {
    pub(super) fn accept_task(&mut self, accept: &TaskAccept) -> Done<V> {
        let mut own = self.task(accept.task)?;
        let obj = Obj::from(own.id);
        let report = self.judged(accept.report)?;
        let about = || Vec::from([(report.id.into(), None)]);
        self.may_accept(&own)?;
        let who = self.judge.id;
        let mine = [report.executor, report.made.by].contains(&who);
        if mine && self.judge.kind == ActorKind::Agent && !self.is_permitted(own.id)? {
            let refs = self.permitters(own.id)?.into_iter();
            return Err(Reason::OwnResult.about(refs.map(|on| (on, None)).collect()));
        }
        self.expect_task(accept.expect, &own)?;
        if own.now.state != TaskState::InReview {
            return Err(Reason::WrongState.stop());
        }
        if own.now.in_review != Some(report.id) {
            return Err(Reason::OtherReport.about(about()));
        }
        let version = own.now.version.now;
        let version = version.ok_or(Stop::Broken("Taskの版がない"))?;
        let old = report.task_version != version;
        if old && !accept.meets_current {
            return Err(Reason::OldVersion.about(about()));
        }
        self.children_done(own.id)?;

        self.open(obj)?;
        let trusted = entrusted(&self.now, report.executor)?;
        let by = self.by.id;
        self.own_result = [report.executor, report.made.by].contains(&by) || trusted.contains(&by);
        let note = self.write_apart(report.id.into(), Field::Note, accept.note.as_ref())?;
        let id = AcceptanceId(self.ids.next());
        self.record = Some(id.0);
        self.now.push(Change::Add(Fixed::Acceptance(Acceptance {
            id,
            task: own.id,
            task_version: version,
            report: report.id,
            artifacts: report.artifacts.clone(),
            meets_current: old,
            own_result: mine,
            by_entrusted: who != report.executor && trusted.contains(&who),
            note,
            act: self.act,
        })))?;
        if old {
            self.warn(WarningCode::OlderVersion, report.id.into());
        }
        self.move_judged(&mut own, TaskState::Done, report.id, None)?;
        Ok(([obj].into(), Decision::Accept))
    }

    pub(super) fn return_task(&mut self, back: &TaskReturn) -> Done<V> {
        let mut own = self.task(back.task)?;
        let obj = Obj::from(own.id);
        let report = own.now.in_review;
        let report = report.map(|id| self.judged(id)).transpose()?;
        self.may_accept(&own)?;
        self.expect_task(back.expect, &own)?;
        if own.now.state != TaskState::InReview {
            return Err(Reason::WrongState.stop());
        }
        let report = report.ok_or(Stop::Broken("受入待ちの報告がない"))?.id;

        self.open(obj)?;
        self.record = Some(report.0);
        let reason = self.send_back(report, ReturnKind::Returned, &back.reason)?;
        self.move_judged(&mut own, TaskState::InProgress, report, Some(reason))?;
        Ok(([obj].into(), Decision::Return))
    }

    /// 受入を取り消す。使い始めた相手は、止めずに知らせる。
    pub(super) fn correct_task(&mut self, correct: &TaskCorrect) -> Done<V> {
        let mut own = self.task(correct.task)?;
        let obj = Obj::from(own.id);
        // 取り消せるかどうかに親の状態が表れるので、先に親を読めるか確かめる（WMH-17）
        let parent = own.now.parent;
        let parent = parent
            .map(|id| self.seen(id.into(), || [(id.into(), None)].into()))
            .transpose()?;
        let accepted = self.now.accepted(own.id)?;
        if let Some(own) = &accepted {
            self.judged(own.report)?;
        }
        self.may_accept(&own)?;
        self.expect_task(correct.expect, &own)?;
        if own.now.state != TaskState::Done {
            return Err(Reason::WrongState.stop());
        }
        if let Some(parent) = parent.filter(is_over) {
            return Err(Reason::WrongState.about([(parent.obj(), None)].into()));
        }
        let accepted = accepted.ok_or(Stop::Broken("完了したTaskに受入がない"))?;

        self.open(obj)?;
        self.record = Some(accepted.id.0);
        let reason = self.send_back(accepted.report, ReturnKind::Withdrawn, &correct.reason)?;
        self.end_acceptance(&accepted, Some(reason))?;
        self.move_judged(
            &mut own,
            TaskState::InProgress,
            accepted.report,
            Some(reason),
        )?;
        Ok(([obj].into(), Decision::Correct))
    }

    // ---- 部品 ----

    /// 代理の受入を取り消し、受入待ちに戻す。書いた理由を返す。
    pub(super) fn unaccept(
        &mut self,
        mut own: Task,
        accepted: &Acceptance,
        reason: &String,
    ) -> Result<Option<TextId>, Stop<V::Error>> {
        let report = self.judged(accepted.report)?.id;
        let reason = self.write_reason(report.into(), Some(reason))?;
        self.end_acceptance(accepted, reason)?;
        self.move_judged(&mut own, TaskState::InReview, report, reason)?;
        Ok(reason)
    }

    /// 判断する報告。
    fn judged(&self, id: ReportId) -> Result<Report, Stop<V::Error>> {
        self.seen(id.into(), || [(id.into(), None)].into())?;
        report(&self.now, id)?.ok_or(Stop::Broken("判断する報告がない"))
    }

    fn may_accept(&self, own: &Task) -> Result<(), Stop<V::Error>> {
        self.needs_judgement()?;
        match accepts(&self.now, &self.judge, own.id)? {
            true => Ok(()),
            false => Err(self.lacks(Node::Task(own.id), &[Right::Accept])),
        }
    }

    /// 判断した人に、自分の結果を受け入れてよいという、今も効く許可があるか（WMH-22）。
    fn is_permitted(&self, id: TaskId) -> Result<bool, Stop<V::Error>> {
        for permit in self.now.permits(id)? {
            if permit.to != self.judge.id || permit.task != id {
                continue;
            }
            let giver = actor(&self.now, permit.act.decided_by)?;
            let giver = giver.ok_or(Stop::Broken("許した人がいない"))?;
            if may_permit(&self.now, &giver, permit.to, id)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// 決定権者が、判断した人の自己受入を許せる対象。読む相手に送れるものだけ。
    fn permitters(&self, id: TaskId) -> Result<Vec<Obj>, Stop<V::Error>> {
        let mut refs = Vec::new();
        for on in reach(&[Node::Task(id)], |on| self.now.above(on))? {
            let Some(owner) = owner(&self.now, on)? else {
                continue;
            };
            let owner = actor(&self.now, owner)?.ok_or(Stop::Broken("決定権者がいない"))?;
            if may_permit(&self.now, &owner, self.judge.id, id)? && self.shown(on.into())? {
                refs.push(on.into());
            }
        }
        Ok(refs)
    }

    /// 子が、すべて完了しているか（WMH-4）。中止した子も、外すまでは残る。読めない子は示さない（WMH-17）。
    fn children_done(&self, id: TaskId) -> Result<(), Stop<V::Error>> {
        let (mut open, mut refs) = (false, Vec::new());
        for id in children(&self.now, id)? {
            let own = task(&self.now, id)?.ok_or(Stop::Broken("下のTaskがない"))?;
            if own.now.state != TaskState::Done {
                open = true;
                refs.extend(self.shown(id.into())?.then_some((id.into(), None)));
            }
        }
        match open {
            true if refs.is_empty() => Err(Reason::HiddenBlocks.stop()),
            true => Err(Reason::ChildrenOpen.about(refs)),
            false => Ok(()),
        }
    }

    /// 差し戻しか、受入の取り消しの理由を、報告に残す。
    fn send_back(
        &mut self,
        id: ReportId,
        kind: ReturnKind,
        reason: &String,
    ) -> Result<TextId, Stop<V::Error>> {
        let reason = self.write_reason(id.into(), Some(reason))?;
        let reason = reason.ok_or(Stop::Broken("理由がない"))?;
        let act = self.act;
        self.now.push(Change::End(End::Report {
            id,
            kind,
            reason,
            act,
        }))?;
        Ok(reason)
    }

    /// 受入を終わらせ、使っている相手を知らせる。報告とTaskの行き先は、呼ぶ側が決める。
    fn end_acceptance(
        &mut self,
        own: &Acceptance,
        reason: Option<TextId>,
    ) -> Result<(), Stop<V::Error>> {
        for used in self.now.users(own.id)? {
            self.warnings.push(Warning {
                code: WarningCode::UsedBy,
                obj: Some(used),
            });
        }
        let (id, act) = (own.id, self.act);
        self.now
            .push(Change::End(End::Acceptance { id, reason, act }))
    }

    /// 判断に合わせて、Taskを `to` に、報告を、それに合う状態に移す。`reason` は、報告の履歴に付ける。
    fn move_judged(
        &mut self,
        own: &mut Task,
        to: TaskState,
        report: ReportId,
        reason: Option<TextId>,
    ) -> Result<(), Stop<V::Error>> {
        let (state, in_review) = match to {
            TaskState::Done => (ReportState::Accepted, None),
            TaskState::InReview => (ReportState::Pending, Some(report)),
            _ => (ReportState::Returned, None),
        };
        own.now.in_review = in_review;
        let event = turn(own, to);
        self.put(Object::Task(own.clone()))?;
        self.tell(own, [event].into(), None)?;
        self.turn_report(report, state, reason)
    }

    /// 報告を、受入の対象に入れるか外す。
    pub(super) fn turn_report(
        &mut self,
        id: ReportId,
        to: ReportState,
        reason: Option<TextId>,
    ) -> Result<(), Stop<V::Error>> {
        let mut own = report(&self.now, id)?.ok_or(Stop::Broken("受入待ちの報告がない"))?;
        let from = core::mem::replace(&mut own.now.state, to);
        self.put(Object::Report(own))?;
        let [from, to] = [from, to].map(|own| Some(Value::State(State::Report(own))));
        self.event(Event {
            from,
            to,
            reason,
            ..Event::new(EventKind::Acceptance, id.into())
        })
    }
}
