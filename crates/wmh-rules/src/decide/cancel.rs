//! Taskの中止と再開（WMH-2、18、20）。

use alloc::collections::{BTreeMap, BTreeSet};

use super::{links::children, parts::is_over, tasks::*, *};
use crate::{
    rights::may,
    view::{run, task},
};

/// 中止する。下の終わっていないTaskも、`keep` に挙げたもののほかは、一緒に中止する。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskCancel {
    pub task: TaskId,
    pub expect: Option<Rev>,
    pub reason: String,
    /// 残すTask。中止するTaskの子なら、親から外れる。残すTaskの子で、読む相手に送れないものも残る。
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

type Tasks = BTreeMap<TaskId, Task>;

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
            return Err(self.lacks(Node::Task(id), &[Right::Manage]));
        }
        self.expect_task(cancel.expect, &own)?;
        if is_over(&Object::Task(own.clone())) {
            return Err(Reason::WrongState.stop());
        }

        self.open(id.into())?;
        self.halt_task(own, &cancel.keep, cancel.end_runs, &cancel.reason)?;
        Ok(([id.into()].into(), Decision::Cancel))
    }

    /// 下の終わっていないTaskと一緒に中止し、書いた理由を返す。
    pub(super) fn halt_task(
        &mut self,
        own: Task,
        keep: &[TaskId],
        end_runs: bool,
        reason: &String,
    ) -> Result<Option<TextId>, Stop<V::Error>> {
        let id = own.id;
        let [below, kept] = self.divide(id, &keep.iter().copied().collect())?;
        if let Some(id) = keep.iter().find(|id| !kept.contains_key(id)) {
            let about = [((*id).into(), None)];
            return Err(Reason::Unfit(Input::Keep).about(about.into()));
        }
        let mut gone = Vec::from([own]);
        gone.extend(below.into_values());
        let mut runs = Vec::new();
        for own in &gone {
            runs.extend(self.now.running(own.id)?);
        }
        if !runs.is_empty() && !end_runs {
            // 読めないTaskの実行で止まるときは、どれかを示さない（WMH-17）
            let mut refs = Vec::new();
            for run in runs {
                refs.extend(self.shown(run.into())?.then(|| (run.into(), None)));
            }
            return Err(match refs.is_empty() {
                true => Reason::HiddenBlocks.stop(),
                false => Reason::RunsLeft.about(refs),
            });
        }

        // 理由は、指定したTaskにだけ残す。下のTaskは公開範囲が違うことがあるので、写さない
        let reason = self.write_reason(id.into(), Some(reason))?;
        let ended: BTreeSet<TaskId> = gone.iter().map(|own| own.id).collect();
        for mut own in gone {
            let event = turn(&mut own, TaskState::Cancelled);
            let report = own.now.in_review.take();
            self.put(Object::Task(own.clone()))?;
            self.tell(&own, [event].into(), reason.filter(|_| own.id == id))?;
            if let Some(id) = self.now.running(own.id)? {
                let mut own = run(&self.now, id)?.ok_or(Stop::Broken("実行がない"))?;
                self.turn_run(&mut own, RunState::Unknown, None)?;
            }
            if let Some(report) = report {
                self.turn_report(report, ReportState::Recorded, None)?;
            }
        }
        for mut own in kept.into_values() {
            if let Some(parent) = own.now.parent.filter(|parent| ended.contains(parent)) {
                self.leave(&mut own, parent)?;
            }
        }
        Ok(reason)
    }

    /// 下の終わっていないTaskを、中止するものと残すものに分ける。残すのは、`keep` に挙げたものと、残す
    /// Taskの子で、読む相手に送れないもの。挙げることも、中止したと知らせることもできないため。
    fn divide(&self, top: TaskId, keep: &BTreeSet<TaskId>) -> Result<[Tasks; 2], Stop<V::Error>> {
        let (mut gone, mut kept) = (Tasks::new(), Tasks::new());
        let (mut seen, mut todo) = (BTreeSet::from([top]), Vec::from([(top, false)]));
        while let Some((at, stays)) = todo.pop() {
            for id in children(&self.now, at)? {
                if !seen.insert(id) {
                    continue;
                }
                let own = task(&self.now, id)?.ok_or(Stop::Broken("下のTaskがない"))?;
                let stays = keep.contains(&id) || (stays && !self.shown(id.into())?);
                todo.push((id, stays));
                if !is_over(&Object::Task(own.clone())) {
                    let side = if stays { &mut kept } else { &mut gone };
                    side.insert(id, own);
                }
            }
        }
        Ok([gone, kept])
    }

    pub(super) fn reopen_task(&mut self, reopen: &TaskReopen) -> Done<V> {
        let own = self.task(reopen.task)?;
        let (id, who) = (own.id, self.judge.id);
        let parent = own.now.parent;
        // 戻せるかどうかに親の状態が表れるので、外さないときも、先に親を読めるか確かめる（WMH-17）
        if let Some(parent) = parent {
            self.seen(parent.into(), || [(parent.into(), None)].into())?;
        }
        let left = parent.filter(|_| reopen.detach);
        self.needs_judgement()?;
        if !may(&self.now, who, Right::Manage, Node::Task(id))? {
            return Err(self.lacks(Node::Task(id), &[Right::Manage]));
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
            return Err(self.lacks(Node::Task(left), &[Right::Plan]));
        }
        self.expect_task(reopen.expect, &own)?;
        if own.now.state != TaskState::Cancelled {
            return Err(Reason::WrongState.stop());
        }
        if reopen.detach && left.is_none() {
            return Err(Reason::NotTied.stop());
        }
        if let Some(parent) = parent.filter(|_| ended && left.is_none()) {
            return Err(Reason::WrongState.about([(parent.into(), None)].into()));
        }

        self.open(id.into())?;
        self.revive_task(own.clone(), &reopen.reason)?;
        if let Some(left) = left {
            self.leave(&mut own.clone(), left)?;
            self.bump(left.into())?;
        }
        Ok(([id.into()].into(), Decision::Reopen))
    }

    /// 中止したTaskを下書きに戻し、書いた理由を返す。定義と版は、中止した時のまま。変えずに `ready` に
    /// すれば、版は増えない。
    pub(super) fn revive_task(
        &mut self,
        mut own: Task,
        reason: &String,
    ) -> Result<Option<TextId>, Stop<V::Error>> {
        let reason = self.write_reason(own.id.into(), Some(reason))?;
        let event = turn(&mut own, TaskState::Draft);
        self.put(Object::Task(own.clone()))?;
        self.tell(&own, [event].into(), reason)?;
        Ok(reason)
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
}
