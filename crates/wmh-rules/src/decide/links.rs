//! Taskの依存と待つ理由、循環の確かめ（WMH-5、15、16）。

use super::{parts::is_over, tasks::definition, *};
use alloc::collections::BTreeSet;

use crate::{
    names::names,
    rights::{may, reach},
    view::{question, task},
};

names! {
    /// 依存が解けるとき。
    DependKind { Done = "done", Integrated = "integrated", }
    /// 待つ理由の種類。
    WaitKind { Question = "question", External = "external", }
}

/// 依存を登録するか、外す。`task` が `on` を待つ。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskDepend {
    pub task: TaskId,
    pub expect: Option<Rev>,
    pub on: TaskId,
    pub kind: DependKind,
    pub remove: bool,
    pub reason: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskWait {
    pub task: TaskId,
    pub expect: Option<Rev>,
    pub step: WaitStep,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WaitStep {
    Add {
        kind: WaitKind,
        /// 待つ問い。外部の都合では、指定できない。
        on: Option<QuestionId>,
        text: Option<String>,
        /// 実行の開始を止めるか。
        blocks: bool,
    },
    Clear(WaitId),
}

impl TaskWait {
    pub(super) fn check<E>(&self) -> Result<(), Stop<E>> {
        match self.step {
            WaitStep::Add {
                kind: WaitKind::Question,
                on: None,
                ..
            } => Err(Reason::Missing(Input::On).stop()),
            WaitStep::Add {
                kind: WaitKind::External,
                on: Some(_),
                ..
            } => Err(Reason::Unfit(Input::On).stop()),
            _ => Ok(()),
        }
    }
}

// ---- 循環 ----

/// `from` から `next` を順にたどって、`to` に着くか。同じものも着くとする。着くなら、`to` が `from` を
/// 待つ形に結ぶと循環する（WMH-5）。
fn leads<T: Copy + Ord, E>(
    from: T,
    to: T,
    next: impl FnMut(T) -> Result<Vec<T>, E>,
) -> Result<bool, E> {
    Ok(reach(&[from], next)?.contains(&to))
}

/// 子のTask。
pub(super) fn children<V: View>(view: &V, id: TaskId) -> Result<Vec<TaskId>, V::Error> {
    let below = view.below(Node::Task(id))?.into_iter();
    let tasks = below.filter_map(|on| match on {
        Node::Task(id) => Some(id),
        _ => None,
    });
    Ok(tasks.collect())
}

/// Taskが待つTask。親は子の完了を待ち、待つ側は先のTaskを待つ。
pub(super) fn waits_for<V: View>(view: &V, id: TaskId) -> Result<Vec<TaskId>, V::Error> {
    let mut all = children(view, id)?;
    all.extend(view.dependencies(id)?.into_iter().map(|(on, _)| on));
    Ok(all)
}

// ---- 始められるか ----

/// まだ解けていない、待つ相手。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Waiting {
    Dependency(TaskId),
    /// 受け入れた報告に成果物がないので、取り込みを待っても解けない。
    NothingToIntegrate(TaskId),
    Question(QuestionId),
    External(WaitId),
}

/// 待っている側の、見直しが必要なこと。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Review {
    DependencyCancelled(TaskId),
    /// 使い始めた後に、先のTaskの受入が訂正された。
    DependencyCorrected(TaskId),
    IntegrationPlanChanged(TaskId),
    QuestionWithdrawn(QuestionId),
}

/// 待つ相手の今の様子。`run start` は、これで決める（WMH-15）。読む相手に送れない相手も含むので、見せるときは
/// [`shown_standing`] を使う（WMH-17）。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Standing {
    /// 待つ相手と、実行の開始を止めるか。
    pub waiting: Vec<(Waiting, bool)>,
    /// 示すだけで、開始は止めない。
    pub review: Vec<Review>,
}

/// 依存が解けたか、「始めない」理由があるか、見直しが必要かを調べる。Taskの状態と、動いている実行は
/// 見ない。
pub fn standing<V: View>(view: &V, id: TaskId) -> Result<Standing, Stop<V::Error>> {
    let mut own = Standing::default();
    for (on, into) in view.dependencies(id)? {
        let other = task(view, on)?.ok_or(Stop::Broken("先のTaskがない"))?;
        let mut waiting = Waiting::Dependency(on);
        let met = match (into, view.accepted(on)?) {
            (None, _) => other.now.state == TaskState::Done,
            (Some(_), None) => false,
            (Some(_), Some(accepted)) if accepted.artifacts.is_empty() => {
                waiting = Waiting::NothingToIntegrate(on);
                false
            }
            (Some(into), Some(accepted)) => {
                let mut all = true;
                for (artifact, version) in accepted.artifacts {
                    let mut found = false;
                    for place in view.integrated_into(artifact, version)? {
                        found |= view.same_words(place, into)?;
                    }
                    all &= found;
                }
                all
            }
        };
        if !met {
            own.waiting.push((waiting, true));
        }
        if other.now.state == TaskState::Cancelled {
            own.review.push(Review::DependencyCancelled(on));
        }
        if view.used_corrected(id, on)? {
            own.review.push(Review::DependencyCorrected(on));
        }
        if let Some(into) = into {
            let same = match definition(view, &other)?.integrate_into {
                Some(now) => view.same_words(now, into)?,
                None => false,
            };
            if !same {
                own.review.push(Review::IntegrationPlanChanged(on));
            }
        }
    }
    for wait in view.waits(id)? {
        let Some(on) = wait.on else {
            own.waiting.push((Waiting::External(wait.id), wait.blocks));
            continue;
        };
        let state = question(view, on)?.ok_or(Stop::Broken("待っている問いがない"))?;
        if state.now.state != QuestionState::Resolved {
            own.waiting.push((Waiting::Question(on), wait.blocks));
        }
        if state.now.state == QuestionState::Withdrawn {
            own.review.push(Review::QuestionWithdrawn(on));
        }
    }
    Ok(own)
}

/// 待つ相手の様子のうち、読む相手に見せてよい分。Taskを見せる操作と `task check` は、どれもこれを使う
/// （WMH-17）。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ShownStanding {
    /// 送れる相手と、外部の都合の分だけ。
    pub waiting: Vec<(Waiting, bool)>,
    pub review: Vec<Review>,
    /// 送れない先のTaskがあるか。
    ///
    /// 終わったかどうかには依らない。残っている間だけ示すと、消えたことから、終わったことが分かるため。
    pub hidden_task: bool,
    /// 送れない問いを待つ理由があるか。答えが出たかには依らない。
    pub hidden_question: bool,
    /// 実行の開始を止める相手が、残っているか。`run start` でも分かるので、送れない相手も数える。
    pub blocked: bool,
}

impl ShownStanding {
    /// 送れない相手を待つ結び付きがあるか。
    pub fn hides(&self) -> bool {
        self.hidden_task || self.hidden_question
    }
}

/// [`standing`] のうち、`reader` に見せてよい分。
pub fn shown_standing<V: View>(
    view: &V,
    reader: &Reader,
    id: TaskId,
) -> Result<ShownStanding, Stop<V::Error>> {
    let Standing { waiting, review } = standing(view, id)?;
    let mut closed = BTreeSet::new();
    let tasks = view.dependencies(id)?.into_iter().map(|own| own.0.into());
    let questions = view.waits(id)?.into_iter().filter_map(|own| own.on);
    for on in tasks.chain(questions.map(Obj::from)) {
        let object = find(view, on)?.ok_or(Stop::Broken("待つ相手がない"))?;
        if !readable(view, &object, reader)? {
            closed.insert(on);
        }
    }
    let shows = |on: Obj| !closed.contains(&on);
    let mut own = ShownStanding {
        blocked: waiting.iter().any(|own| own.1),
        hidden_task: closed.iter().any(|on| on.kind == Kind::Task),
        hidden_question: closed.iter().any(|on| on.kind == Kind::Question),
        waiting,
        review,
    };
    own.waiting.retain(|(on, _)| match *on {
        Waiting::Dependency(on) | Waiting::NothingToIntegrate(on) => shows(on.into()),
        Waiting::Question(on) => shows(on.into()),
        Waiting::External(_) => true,
    });
    own.review.retain(|on| match *on {
        Review::DependencyCancelled(on)
        | Review::DependencyCorrected(on)
        | Review::IntegrationPlanChanged(on) => shows(on.into()),
        Review::QuestionWithdrawn(on) => shows(on.into()),
    });
    Ok(own)
}

impl<V: View> Desk<'_, V> {
    pub(super) fn depend_task(&mut self, depend: &TaskDepend) -> Done<V> {
        let own = self.task(depend.task)?;
        let (id, on) = (own.id, depend.on);
        let refs = || Vec::from([(Obj::from(on), None)]);
        self.seen(on.into(), refs)?;
        self.needs_judgement()?;
        if !may(&self.now, self.judge.id, Right::Plan, Node::Task(id))? {
            return Err(self.lacks(Node::Task(id), &[Right::Plan]));
        }
        self.expect_task(depend.expect, &own)?;
        if is_over(&Object::Task(own.clone())) {
            return Err(Reason::WrongState.stop());
        }
        let known = self.now.dependencies(id)?;
        let known = known.into_iter().find(|(other, _)| *other == on);
        let by_kind = |into: &Option<TextId>| match into {
            Some(_) => DependKind::Integrated,
            None => DependKind::Done,
        };
        let into = match (depend.remove, known) {
            (true, Some((_, into))) if by_kind(&into) == depend.kind => into,
            (true, _) => return Err(Reason::NotTied.about(refs())),
            (false, Some(_)) => return Err(Reason::AlreadyTied.about(refs())),
            (false, None) => self.can_depend(id, on, depend.kind)?,
        };

        self.open(id.into())?;
        let reason = self.write_reason(id.into(), depend.reason.as_ref())?;
        let edge = Edge::Dependency { task: id, on, into };
        // 親の変更と見分けられるように、項目を付ける
        let event = Event {
            field: Some(Field::Dependency),
            ..self.retie(id.into(), edge, on.into(), !depend.remove)?
        };
        self.put(Object::Task(own.clone()))?;
        self.tell(&own, [event].into(), reason)?;
        Ok(([id.into()].into(), Decision::Edit))
    }

    /// 依存を登録できるか。できれば、写す取り込み先（WMH-16）。
    fn can_depend(
        &self,
        id: TaskId,
        on: TaskId,
        kind: DependKind,
    ) -> Result<Option<TextId>, Stop<V::Error>> {
        let refs = || Vec::from([(Obj::from(on), None)]);
        let other = task(&self.now, on)?.ok_or(Stop::Broken("先のTaskがない"))?;
        let into = match kind {
            DependKind::Done => None,
            DependKind::Integrated => {
                let into = definition(&self.now, &other)?.integrate_into;
                Some(into.ok_or_else(|| Reason::Unmeetable.about(refs()))?)
            }
        };
        if other.now.state == TaskState::Cancelled {
            return Err(Reason::Unmeetable.about(refs()));
        }
        self.no_cycle(on, id, on)?;
        Ok(into)
    }

    /// `from` から待つ相手をたどって `to` に着くなら断る。
    pub(super) fn no_cycle(
        &self,
        from: TaskId,
        to: TaskId,
        given: TaskId,
    ) -> Result<(), Stop<V::Error>> {
        self.no_circle(from, to, given, |id| Ok(waits_for(&self.now, id)?))
    }

    /// `from` から `next` を順にたどって `to` に着くなら断る（WMH-5）。`from` と `to` は、読む相手に送れることを
    /// 確かめたもの。示すのは、渡された `given` だけ。
    ///
    /// 送れるものだけをたどって着くときのほかは、循環することも示さない。途中に送れないものがあると、分かるため
    /// （WMH-17）。
    pub(super) fn no_circle<T: Copy + Ord + Into<Obj>>(
        &self,
        from: T,
        to: T,
        given: T,
        next: impl Fn(T) -> Result<Vec<T>, Stop<V::Error>>,
    ) -> Result<(), Stop<V::Error>> {
        if !leads(from, to, &next)? {
            return Ok(());
        }
        let seen = leads(from, to, |at| {
            let mut shown = Vec::new();
            for id in next(at)? {
                shown.extend(self.shown(id.into())?.then_some(id));
            }
            Ok::<_, Stop<V::Error>>(shown)
        })?;
        Err(match seen {
            true => Reason::Cycle.about([(given.into(), None)].into()),
            false => Reason::HiddenBlocks.stop(),
        })
    }

    /// 待つ理由は、担当か、`plan` を持つ人が足し、外す。
    pub(super) fn wait_task(&mut self, wait: &TaskWait) -> Done<V> {
        let own = self.task(wait.task)?;
        let (id, obj, who) = (own.id, Obj::from(own.id), self.judge.id);
        if let WaitStep::Add { on: Some(on), .. } = &wait.step {
            self.seen((*on).into(), || [((*on).into(), None)].into())?;
        }
        self.needs_judgement()?;
        if own.now.assignee != Some(who) && !may(&self.now, who, Right::Plan, Node::Task(id))? {
            return Err(self.lacks(Node::Task(id), &[Right::Plan]));
        }
        self.expect_task(wait.expect, &own)?;
        if is_over(&Object::Task(own.clone())) {
            return Err(Reason::WrongState.stop());
        }
        let ended = match &wait.step {
            WaitStep::Add { .. } => None,
            WaitStep::Clear(wait) => {
                let mut known = self.now.waits(id)?.into_iter();
                let known = known.find(|own| own.id == *wait);
                Some(known.ok_or_else(|| Reason::NotTied.stop())?)
            }
        };

        self.open(obj)?;
        let act = self.act;
        // 履歴には、待つ問いを示す。外部の都合なら、書いた文章を示す
        let what = |own: &Wait| match own.on {
            Some(on) => Some(Value::Obj(on.into())),
            None => own.text.map(Value::Text),
        };
        let mut event = Event {
            field: Some(Field::Wait),
            ..Event::new(EventKind::Link, obj)
        };
        match (&wait.step, ended) {
            (_, Some(own)) => {
                event.from = what(&own);
                self.now.push(Change::End(End::Wait { id: own.id, act }))?;
            }
            (
                WaitStep::Add {
                    on, text, blocks, ..
                },
                None,
            ) => {
                let text = text.as_ref().filter(|text| !text.trim().is_empty());
                let audience = self.own_audience()?;
                let text = text
                    .map(|text| self.write(obj, Field::Wait, text, audience))
                    .transpose()?;
                let own = Wait {
                    id: WaitId(self.ids.next()),
                    task: id,
                    on: *on,
                    text,
                    blocks: *blocks,
                    act,
                };
                event.to = what(&own);
                self.now.push(Change::Add(Fixed::Wait(own)))?;
            }
            (WaitStep::Clear(_), None) => return Err(Stop::Broken("外す理由がない")),
        }
        self.put(Object::Task(own.clone()))?;
        self.tell(&own, [event].into(), None)?;
        Ok(([obj].into(), Decision::Edit))
    }
}
