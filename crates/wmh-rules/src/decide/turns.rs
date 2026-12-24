//! 誰の番か。操作を受け付けるかの判定と、同じ部品で決める（WMH-6、8、21、22、23）。

use super::{accept::accepts, achieve::achieves, conclude::concludes, *};
use crate::view::{goal, question, report, task};

/// ある人の番であること。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Turn {
    /// 決める問いの答えを確定する。
    Decide,
    /// 確かめる問いに答える。
    Answer,
    /// 確かめる問いに届いた答えで、足りるかを決める。
    Judge,
    /// 報告を受け入れるか、差し戻す。
    Review {
        report: ReportId,
        /// 自分の結果か、自分が記録した報告なので、許可がなければ受け入れられない。人にはない。
        own_result: bool,
        /// 報告が、今より古い版で行われた。
        old_version: bool,
    },
    /// 条件のそろった目標の、達成を確定する。
    Achieve,
}

/// 対象が、`who` の番か。問い、Task、Goalのほかには、番がない。`answered` は、問いの今の版に、答えが届いて
/// いるか。
///
/// 保留の問いは、再開するまで誰の番でもない。代理で行えるかと、読む相手に送れるかは見ない。
pub fn turn_of<V: View>(
    view: &V,
    who: &Actor,
    obj: Obj,
    answered: bool,
) -> Result<Option<Turn>, Stop<V::Error>> {
    let gone = || Stop::Broken("番を調べる対象がない");
    // 自動処理は判断できない
    if who.kind == ActorKind::Automation {
        return Ok(None);
    }
    let allowed = |own: Result<(), Stop<V::Error>>| match own {
        Ok(()) => Ok(true),
        Err(Stop::Reject(_)) => Ok(false),
        Err(stop) => Err(stop),
    };
    match obj.kind {
        Kind::Question => {
            let own = question(view, QuestionId(obj.id))?.ok_or_else(gone)?;
            if own.now.state != QuestionState::Open {
                return Ok(None);
            }
            let turn = match (own.kind, answered) {
                (QuestionKind::Decide, _) => Turn::Decide,
                (QuestionKind::Fact, true) => Turn::Judge,
                (QuestionKind::Fact, false) => {
                    return Ok((own.to == Some(who.id)).then_some(Turn::Answer));
                }
            };
            Ok(allowed(concludes(view, who, &own))?.then_some(turn))
        }
        Kind::Task => {
            let own = task(view, TaskId(obj.id))?.ok_or_else(gone)?;
            let (TaskState::InReview, Some(id)) = (own.now.state, own.now.in_review) else {
                return Ok(None);
            };
            if !allowed(accepts(view, who, own.id))? {
                return Ok(None);
            }
            let report = report(view, id)?.ok_or(Stop::Broken("受入待ちの報告がない"))?;
            let mine = [report.executor, report.made.by].contains(&who.id);
            Ok(Some(Turn::Review {
                report: id,
                own_result: mine && who.kind == ActorKind::Agent,
                old_version: Some(report.task_version) != own.now.version.now,
            }))
        }
        Kind::Goal => {
            let own = goal(view, GoalId(obj.id))?.ok_or_else(gone)?;
            if own.now.state != GoalState::Active || !allowed(achieves(view, who, own.id))? {
                return Ok(None);
            }
            let all = criteria_standing(view, own.id)?;
            let met = !all.is_empty() && all.iter().all(CriterionStanding::is_met);
            Ok(met.then_some(Turn::Achieve))
        }
        _ => Ok(None),
    }
}
