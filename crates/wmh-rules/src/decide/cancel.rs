//! Taskの中止と再開（WMH-2、18、20）。

use alloc::collections::BTreeSet;

use super::{links::children, tasks::*, *};
use crate::{
    rights::{may, reach},
    view::task,
};

/// 中止する。下の終わっていないTaskも、`keep` に挙げたもののほかは、一緒に中止する。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskCancel {
    pub task: TaskId,
    pub expect: Option<Rev>,
    pub reason: String,
    /// 残すTask。中止するTaskの子なら、親から外れる。
    pub keep: Vec<TaskId>,
    /// 動いている実行を `unknown` にするか。
    pub end_runs: bool,
}

/// 中止したTaskを、下書きに戻す。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskReopen {
    pub task: TaskId,
    pub expect: Option<Rev>,
    pub reason: String,
    /// 親から外すか。親が終わっていれば、外さないと戻せない。
    pub detach: bool,
}

impl<V: View> Desk<'_, V> {
    /// 確かめる権利は、指定したTaskの分だけ。下のTaskには、親の中止として及ぶ（5章）。
    pub(super) fn cancel_task(&mut self, cancel: &TaskCancel) -> Done<V> {
        let own = self.task(cancel.task)?;
        let (id, who) = (own.id, self.judge.id);
        let about = |id: TaskId| Vec::from([(Obj::from(id), None)]);
        for kept in &cancel.keep {
            self.seen((*kept).into(), || about(*kept))?;
        }
        self.needs_judgement()?;
        // 下書きの間は、起票者も中止できる
        let makes = own.now.state == TaskState::Draft && own.made.by == who;
        if !makes && !may(&self.now, who, Right::Manage, Node::Task(id))? {
            return Err(Reason::NotEntrusted.stop());
        }
        self.expect_task(cancel.expect, &own)?;
        if is_over(&Object::Task(own.clone())) {
            return Err(Reason::WrongState.stop());
        }

        let keep: BTreeSet<TaskId> = cancel.keep.iter().copied().collect();
        let mut below = reach(&[id], |at| children(&self.now, at))?;
        below.remove(&id);
        let (mut gone, mut kept) = (Vec::from([own]), Vec::new());
        for id in below {
            let own = task(&self.now, id)?.ok_or(Stop::Broken("下のTaskがない"))?;
            match keep.contains(&id) {
                _ if is_over(&Object::Task(own.clone())) => {}
                true => kept.push(own),
                false => gone.push(own),
            }
        }
        if let Some(id) = keep.iter().find(|id| kept.iter().all(|own| own.id != **id)) {
            return Err(Reason::Unfit(Input::Keep).about(about(*id)));
        }
        let mut runs = Vec::new();
        for own in &gone {
            runs.extend(self.now.running(own.id)?);
        }
        if !runs.is_empty() && !cancel.end_runs {
            // 読めないTaskの実行で止まるときは、どれかを示さない（WMH-17）
            let mut refs = Vec::new();
            for run in runs {
                refs.extend(self.shown(run.into())?.then(|| (run.into(), None)));
            }
            return Err(Reason::RunsLeft.about(refs));
        }

        self.open(id.into())?;
        // 理由は、指定したTaskにだけ残す。下のTaskは公開範囲が違うことがあるので、写さない
        let reason = self.write_reason(id.into(), Some(&cancel.reason))?;
        let ended: BTreeSet<TaskId> = gone.iter().map(|own| own.id).collect();
        for mut own in gone {
            let event = turn(&mut own, TaskState::Cancelled);
            let report = own.now.in_review.take();
            self.put(Object::Task(own.clone()))?;
            self.tell(&own, [event].into(), reason.filter(|_| own.id == id))?;
            if let Some(run) = self.now.running(own.id)? {
                self.lose_run(run)?;
            }
            if let Some(report) = report {
                self.shelve(report)?;
            }
        }
        for mut own in kept {
            if let Some(parent) = own.now.parent.filter(|parent| ended.contains(parent)) {
                self.leave(&mut own, parent)?;
            }
        }
        Ok(([id.into()].into(), Decision::Cancel))
    }

    pub(super) fn reopen_task(&mut self, reopen: &TaskReopen) -> Done<V> {
        let mut own = self.task(reopen.task)?;
        let (id, who) = (own.id, self.judge.id);
        let parent = own.now.parent;
        let left = parent.filter(|_| reopen.detach);
        if let Some(left) = left {
            self.seen(left.into(), || [(left.into(), None)].into())?;
        }
        self.needs_judgement()?;
        if !may(&self.now, who, Right::Manage, Node::Task(id))? {
            return Err(Reason::NotEntrusted.stop());
        }
        let above = match parent {
            Some(parent) => find(&self.now, parent.into())?,
            None => None,
        };
        let ended = above.as_ref().is_some_and(is_over);
        // 終わっていない親から外すのは、子を外すことなので、親の `plan` が要る
        if let Some(left) = left.filter(|_| !ended)
            && !may(&self.now, who, Right::Plan, Node::Task(left))?
        {
            return Err(Reason::NotEntrusted.about([(left.into(), None)].into()));
        }
        self.expect_task(reopen.expect, &own)?;
        if own.now.state != TaskState::Cancelled {
            return Err(Reason::WrongState.stop());
        }
        if let Some(parent) = parent.filter(|_| ended && left.is_none()) {
            let shown = self.shown(parent.into())?;
            let refs = shown.then(|| (parent.into(), None));
            return Err(Reason::WrongState.about(Vec::from_iter(refs)));
        }

        self.open(id.into())?;
        let reason = self.write_reason(id.into(), Some(&reopen.reason))?;
        // 定義と版は、中止した時のまま。変えずに `ready` にすれば、版は増えない
        let event = turn(&mut own, TaskState::Draft);
        self.put(Object::Task(own.clone()))?;
        self.tell(&own, [event].into(), reason)?;
        if let Some(left) = left {
            self.leave(&mut own, left)?;
            self.bump(left.into())?;
        }
        Ok(([id.into()].into(), Decision::Reopen))
    }

    /// 親から外す。
    fn leave(&mut self, own: &mut Task, parent: TaskId) -> Result<(), Stop<V::Error>> {
        if let Some(now) = task(&self.now, own.id)? {
            *own = now;
        }
        own.now.parent = None;
        self.put(Object::Task(own.clone()))?;
        let event = Event {
            from: Some(Value::Obj(parent.into())),
            ..Event::new(EventKind::Link, own.id.into())
        };
        self.tell(own, [event].into(), None)
    }

    /// 動いている実行を、終わったか分からないものとする。終わった時刻も分からない。
    fn lose_run(&mut self, id: RunId) -> Result<(), Stop<V::Error>> {
        let Some(Object::Run(mut own)) = find(&self.now, id.into())? else {
            return Err(Stop::Broken("実行がない"));
        };
        let from = core::mem::replace(&mut own.now.state, RunState::Unknown);
        self.put(Object::Run(own))?;
        let [from, to] = [from, RunState::Unknown].map(|own| Some(Value::State(State::Run(own))));
        self.event(Event {
            from,
            to,
            ..Event::new(EventKind::Run, id.into())
        })
    }

    /// 受入待ちの報告を、受入の対象から外す。
    fn shelve(&mut self, id: ReportId) -> Result<(), Stop<V::Error>> {
        let Some(Object::Report(mut own)) = find(&self.now, id.into())? else {
            return Err(Stop::Broken("受入待ちの報告がない"));
        };
        let from = core::mem::replace(&mut own.now.state, ReportState::Recorded);
        self.put(Object::Report(own))?;
        let states = [from, ReportState::Recorded];
        let [from, to] = states.map(|own| Some(Value::State(State::Report(own))));
        self.event(Event {
            from,
            to,
            ..Event::new(EventKind::Acceptance, id.into())
        })
    }
}
