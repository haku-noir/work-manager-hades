//! 代理の記録を、判断した本人が確かめる（WMH-3、18、21、22、25）。

use alloc::collections::{BTreeMap, BTreeSet};

use super::{parts::is_over, runs::NOT_JUDGED, *};
use crate::{
    names::names,
    rights::reach,
    view::{Turned, question, task},
};

names! {
    ReviewAction {
        /// 自分の判断として認める。
        Confirm = "confirm",
        /// 認めない。まだ有効な判断なら、取り消す。
        Cancel = "cancel",
    }
}

/// 確かめる記録の一つ。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReviewItem {
    pub record: ProxyId,
    pub action: ReviewAction,
    /// まだ有効な判断を取り消すときは、必ず要る。
    pub reason: Option<String>,
}

/// `review`。一つでも通らなければ、全体を断る。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProxyReview {
    pub items: Vec<ReviewItem>,
}

/// まだ有効な判断と、取り消すもの。
enum Standing {
    /// 依頼。TaskかGoalを中止する。
    Request,
    /// 中止。TaskかGoalを元に戻す。
    Cancelled,
    Accepted(Acceptance),
    Achieved,
    Concluded(Conclusion),
    Handed(Handed),
}

/// 確かめた後に行うこと。
struct Planned<'a> {
    item: &'a ReviewItem,
    proxy: Proxy,
    /// 取り消すなら、まだ有効な判断。
    undo: Option<Standing>,
}

/// まだ確かめていない代理の記録。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Unreviewed {
    /// 残した順。`own_result` は、実行した本人、報告を記録した人、本人が任せた相手のどれかが、その結果の受入を
    /// 記録したこと。
    pub shown: Vec<Proxy>,
    /// 対象を、読む相手に送れないものの数。
    pub withheld: usize,
}

/// `judge` が確かめる番の、代理の記録。対象を送れないものは、数だけを示す（WMH-17、25）。
pub fn unreviewed<V: View>(
    view: &V,
    reader: &Reader,
    judge: ActorId,
) -> Result<Unreviewed, Stop<V::Error>> {
    let mut all = Unreviewed::default();
    for own in view.unreviewed(judge)? {
        let object = find(view, own.obj)?.ok_or(Stop::Broken("代理の記録の対象がない"))?;
        match readable(view, &object, reader)? {
            true => all.shown.push(own),
            false => all.withheld += 1,
        }
    }
    Ok(all)
}

/// 状態を変えずに「認めない」と印を付けた判断の、直し方。どの操作で直すかを示す。もう今の状態でないだけの
/// 判断には、ない。
pub fn remedy(own: &Proxy) -> Option<&'static str> {
    Some(match (own.decision, own.obj.kind) {
        (Decision::Audience, _) => "visibility",
        (Decision::Return | Decision::Correct, _) => "run report",
        (Decision::Assess, _) => "goal assess",
        (Decision::Answer, _) => "question answer",
        (Decision::Defer | Decision::Withdraw, _) => "question reopen",
        (Decision::Revoke, _) => "grant give",
        (Decision::Register | Decision::Reopen, Kind::Goal) => "goal abandon",
        (Decision::Register | Decision::Reopen, Kind::Question) => "question withdraw",
        (Decision::Register | Decision::Reopen, Kind::Task) => "task cancel",
        (Decision::Register | Decision::Edit | Decision::Assign, kind) => match kind {
            Kind::Project => "project edit",
            Kind::Actor => "actor edit",
            Kind::Goal => "goal edit",
            Kind::Question => "question edit",
            Kind::Task => "task edit",
            Kind::Doc => "doc revise",
            // 報告と成果物を代理で変えるのは、結び付きだけ
            Kind::Report | Kind::Artifact => "link remove",
            Kind::Run => return None,
        },
        _ => return None,
    })
}

impl ProxyReview {
    pub(super) fn check<E>(&self) -> Result<(), Stop<E>> {
        let records: BTreeSet<ProxyId> = self.items.iter().map(|own| own.record).collect();
        match (self.items.is_empty(), records.len() == self.items.len()) {
            (true, _) => Err(Reason::Missing(Input::Items).stop()),
            (_, false) => Err(Reason::Unfit(Input::Items).stop()),
            _ => Ok(()),
        }
    }
}

impl<V: View> Desk<'_, V> {
    pub(super) fn review(&mut self, review: &ProxyReview) -> Done<V> {
        let mut all = Vec::new();
        for item in &review.items {
            all.push(self.reviewable(item)?);
        }
        let mut targets: Vec<Obj> = Vec::new();
        for own in &all {
            if !targets.contains(&own.proxy.obj) {
                targets.push(own.proxy.obj);
            }
        }
        let first = targets.first().ok_or(Stop::Broken("確かめる記録がない"))?;
        self.open(*first)?;
        // 渡した順で結果が変わらないように、上のTaskから順に行う。取り消しは、下のTaskにだけ及ぶ
        let mut order = BTreeMap::new();
        for own in all {
            order.insert((self.depth(own.proxy.obj)?, own.proxy.id), own);
        }
        for own in order.into_values() {
            let about = |stop| match stop {
                // どの記録で断ったかを、先頭に示す
                Stop::Reject(mut reject) if review.items.len() > 1 => {
                    reject.refs.insert(0, (own.proxy.obj, None));
                    Stop::Reject(reject)
                }
                stop => stop,
            };
            self.close_review(&own).map_err(about)?;
        }
        // 同じ相手を二度知らせない
        let mut told: Vec<Warning> = Vec::new();
        for warning in core::mem::take(&mut self.warnings) {
            if !told.contains(&warning) {
                told.push(warning);
            }
        }
        self.warnings = told;
        Ok((targets, NOT_JUDGED))
    }

    /// 確かめてよい記録か。判断したとされた本人だけが、一度だけ確かめる（WMH-25）。
    fn reviewable<'i>(&self, item: &'i ReviewItem) -> Result<Planned<'i>, Stop<V::Error>> {
        let found = self.now.proxy(item.record)?;
        let (proxy, result) = found.ok_or_else(|| Reason::NotFound.stop())?;
        if proxy.id != item.record {
            return Err(Stop::Broken("違う代理の記録が返った"));
        }
        let about = || Vec::from([(proxy.obj, None)]);
        self.seen(proxy.obj, about)?;
        self.needs_person()?;
        if proxy.act.decided_by != self.judge.id {
            return Err(Reason::NotJudge.about(about()));
        }
        if result.is_some() {
            return Err(Reason::AlreadyReviewed.about(about()));
        }
        let undo = match item.action {
            ReviewAction::Confirm => None,
            ReviewAction::Cancel => self.standing(&proxy)?,
        };
        let says = item
            .reason
            .as_ref()
            .is_some_and(|text| !text.trim().is_empty());
        match undo.is_some() && !says {
            true => Err(Reason::Missing(Input::Reason).about(about())),
            false => Ok(Planned { item, proxy, undo }),
        }
    }

    /// その判断が、まだ有効か。有効なら、取り消すもの。ほかの種類の判断は、取り消さずに直してもらう。
    ///
    /// - 受入、達成、確定、権利、許可：その行が、今も生きている
    /// - 依頼：最後にTaskを依頼できる状態に、Goalを取り組み中にしたのがこの操作で、その後に中止しておらず、
    ///   まだ終わっていない
    /// - 中止：最後に中止したのがこの操作で、今も中止のまま
    fn standing(&self, proxy: &Proxy) -> Result<Option<Standing>, Stop<V::Error>> {
        let is = |id: Ulid| proxy.record == Some(id);
        Ok(match (proxy.decision, proxy.obj.kind) {
            (Decision::Accept, Kind::Task) => {
                let live = self.now.accepted(TaskId(proxy.obj.id))?;
                live.filter(|own| is(own.id.0)).map(Standing::Accepted)
            }
            (Decision::Achieve, Kind::Goal) => {
                let live = self.now.achievement(GoalId(proxy.obj.id))?;
                live.filter(|own| is(own.0)).map(|_| Standing::Achieved)
            }
            (Decision::Conclude, Kind::Question) => {
                let own = question(&self.now, QuestionId(proxy.obj.id))?;
                let own = own.filter(|own| own.now.state == QuestionState::Resolved);
                let live = match own.and_then(|own| Some((own.id, own.now.version.now?))) {
                    Some((id, version)) => self.now.conclusion(id, version)?,
                    None => None,
                };
                live.filter(|own| is(own.id.0)).map(Standing::Concluded)
            }
            (Decision::Grant | Decision::Permit, _) => {
                let handed = match proxy.record {
                    Some(id) => self.now.handed(id)?,
                    None => None,
                };
                let live = handed.filter(|(own, live)| *live && is(own.id()));
                live.map(|(own, _)| Standing::Handed(own))
            }
            (Decision::Ready | Decision::Cancel, Kind::Task | Kind::Goal) => {
                self.stands_since(proxy)?
            }
            _ => None,
        })
    }

    /// 依頼か中止が、履歴の上で、まだ有効か。
    fn stands_since(&self, proxy: &Proxy) -> Result<Option<Standing>, Stop<V::Error>> {
        let turns = self.now.turns(proxy.obj)?;
        let by = |at: Option<usize>| at.is_some_and(|at| turns[at].op == proxy.act.op);
        let ended = turns.iter().rposition(|own| is_cancelled(own.to));
        let asked = turns.iter().rposition(is_request);
        let object = find(&self.now, proxy.obj)?.ok_or(Stop::Broken("代理の記録の対象がない"))?;
        let now = object.item(false).state;
        let is_request = proxy.decision == Decision::Ready;
        Ok(match is_request {
            false => (is_cancelled(now) && by(ended)).then_some(Standing::Cancelled),
            true => {
                let begun = !matches!(
                    now,
                    State::Task(TaskState::Draft) | State::Goal(GoalState::Candidate)
                );
                let stands = begun && !is_over(&object) && by(asked) && ended < asked;
                stands.then_some(Standing::Request)
            }
        })
    }

    /// 確かめた結果を残す。取り消すなら、先に取り消し、同じ理由を付ける。
    fn close_review(&mut self, own: &Planned) -> Result<(), Stop<V::Error>> {
        let (obj, given) = (own.proxy.obj, own.item.reason.as_ref());
        let reason = match &own.undo {
            None => self.write_reason(obj, given)?,
            Some(standing) => {
                let reason = given.ok_or(Stop::Broken("取り消す理由がない"))?;
                self.undo(obj, standing, reason)?
            }
        };
        let result = match own.item.action {
            ReviewAction::Confirm => Reviewed::Confirmed,
            ReviewAction::Cancel => Reviewed::Rejected,
        };
        self.now.push(Change::End(End::Proxy {
            id: own.proxy.id,
            result,
            reason,
            act: self.act,
        }))?;
        self.bump(obj)
    }

    /// 判断を取り消し、書いた理由を返す。もとの操作と同じ条件に従うが、今の権利は問わない。
    fn undo(
        &mut self,
        obj: Obj,
        standing: &Standing,
        reason: &String,
    ) -> Result<Option<TextId>, Stop<V::Error>> {
        let object = find(&self.now, obj)?.ok_or(Stop::Broken("代理の記録の対象がない"))?;
        match (standing, object) {
            // 上のTaskと一緒に、もう中止した
            (Standing::Request, own) if is_over(&own) => self.write_reason(obj, Some(reason)),
            (Standing::Request, Object::Task(own)) => self.halt_task(own, &[], false, reason),
            (Standing::Request, Object::Goal(own)) => {
                let reason = self.write_reason(obj, Some(reason))?;
                self.move_goal(own, GoalState::Abandoned, reason)?;
                Ok(reason)
            }
            (Standing::Cancelled, Object::Task(own)) => {
                self.has_open_parent(&own)?;
                self.revive_task(own, reason)
            }
            (Standing::Cancelled | Standing::Achieved, Object::Goal(own)) => {
                self.revive_goal(own, reason)
            }
            (Standing::Accepted(accepted), Object::Task(own)) => {
                self.has_open_parent(&own)?;
                self.unaccept(own, accepted, reason)
            }
            (Standing::Concluded(ended), Object::Question(own)) => {
                self.unsettle(own, Some(ended), reason)
            }
            (Standing::Handed(handed), _) => self.end_handed(handed, Some(reason)),
            _ => Err(Stop::Broken("違う対象が返った")),
        }
    }

    /// 親が、読めて、終わっていないか。
    fn has_open_parent(&self, own: &Task) -> Result<(), Stop<V::Error>> {
        let Some(parent) = own.now.parent else {
            return Ok(());
        };
        let about = || Vec::from([(Obj::from(parent), None)]);
        match is_over(&self.seen(parent.into(), about)?) {
            true => Err(Reason::WrongState.about(about())),
            false => Ok(()),
        }
    }

    /// 上にあるTaskの数。
    fn depth(&self, obj: Obj) -> Result<usize, Stop<V::Error>> {
        if obj.kind != Kind::Task {
            return Ok(0);
        }
        let above = |id| {
            let own = task(&self.now, id)?.ok_or(Stop::Broken("上のTaskがない"))?;
            Ok::<_, Stop<V::Error>>(Vec::from_iter(own.now.parent))
        };
        Ok(reach(&[TaskId(obj.id)], above)?.len())
    }
}

fn is_cancelled(state: State) -> bool {
    matches!(
        state,
        State::Task(TaskState::Cancelled) | State::Goal(GoalState::Abandoned)
    )
}

/// 依頼による移り変わりか。担当を外して戻ったものと、再開は含まない。
fn is_request(own: &Turned) -> bool {
    matches!(
        (own.from, own.to),
        (
            Some(State::Task(TaskState::Draft)),
            State::Task(TaskState::Ready)
        ) | (
            Some(State::Goal(GoalState::Candidate)),
            State::Goal(GoalState::Active)
        )
    )
}
