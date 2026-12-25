//! 次に打つものの案内。人向けの表示にだけ出す。
//!
//! できるかは、同じ操作を規則に判断させて決め、権利や状態の決まりをここに書き写さない。断られることは、打てば
//! 分かるので、新しく分かることは増えない（WMH-17）。

use wmh_rules::ids::*;
use wmh_rules::refs::{Kind, Obj};
use wmh_rules::reject::{Reason, Stop};
use wmh_rules::rows::*;
use wmh_rules::{
    Conversation, Ending, Given, GoalAchieve, GoalAssess, GoalStep, Ids, Op, QuestionAsk, Reported,
    Request, RunReport, TaskAccept, TaskReturn, TaskStep, View, WaitKind, WaitStep, decide,
};
use wmh_store::{DbView, StoreError};

use super::page::head;
use crate::refusal::Refusal;
use crate::reply::reference;
use crate::stamp::{NewIds, now};

/// 操作できるかを、保存せずに試す人
pub struct Trial {
    request: Request,
    ids: NewIds,
}

impl Trial {
    pub fn new(given: &Given, conversation: &Conversation) -> Result<Self, Refusal> {
        let at = now();
        let mut ids = NewIds::new(at)?;
        let request = Request {
            given: given.clone(),
            decided_by: None,
            channel: Channel::Cli,
            source: None,
            at,
            op: OpId(ids.next()),
            conversation: conversation.clone(),
        };
        Ok(Self { request, ids })
    }

    fn can(&mut self, view: &DbView, op: &Op) -> Result<bool, Refusal> {
        match decide(view, &mut self.ids, &self.request, op) {
            Ok(_) => Ok(true),
            // 送れないものだけが妨げなら、読む相手に見えるもので決める。案内が消えて分かるのを防ぐ（WMH-17）
            Err(Stop::Reject(own)) => Ok(own.reason == Reason::HiddenBlocks),
            Err(stop) => Err(Stop::<StoreError>::into(stop)),
        }
    }

    /// 作業について、今打てるもの
    pub fn task(&mut self, view: &DbView, own: &Task) -> Result<Vec<String>, Refusal> {
        let (task, on) = (own.id, reference(own.id.into(), None));
        let step = TaskStep { task, expect: None };
        let mut all = Vec::new();
        for (op, name, what) in [
            (Op::TaskReady(step.clone()), "task ready", "依頼する"),
            (Op::TaskTake(step.clone()), "task take", "引き受ける"),
            (Op::RunStart(step), "run start", "実行を始める"),
        ] {
            if self.can(view, &op)? {
                all.push((format!("{name} {on}"), what.into()));
            }
        }
        let report = Op::RunReport(RunReport {
            on: Reported::Task(task, None),
            expect: None,
            result: Ending::Succeeded,
            summary: "-".into(),
            body: "-".into(),
            checked: None,
            unchecked: None,
            checks: Vec::new(),
            artifacts: Vec::new(),
            corrects: None,
            executor: None,
            ai: None,
            external: None,
            derived_from: Vec::new(),
        });
        // 始めずに報告もできるが、先に始めるよう案内する
        if view.running(task)?.is_some() && self.can(view, &report)? {
            all.push((
                format!("run report {on}"),
                "終わったら、結果を報告する。checks に、受入条件ごとの確かめも書ける".into(),
            ));
        }
        if !all.is_empty() {
            let what = format!("分からないことを問う。links に {on} を入れる");
            all.push(("question ask --input <ファイル>".into(), what));
        }
        if let Some(report) = own.now.in_review {
            let rev = head(&Object::Task(own.clone())).rev;
            let accept = |meets_current| {
                Op::TaskAccept(TaskAccept {
                    task,
                    expect: Some(rev),
                    report,
                    meets_current,
                    note: None,
                })
            };
            let line = format!(
                "task accept {on} --report {} --expect {}",
                reference(report.into(), None),
                rev.0
            );
            if self.can(view, &accept(false))? {
                all.push((line, "受け入れる".into()));
            } else if self.can(view, &accept(true))? {
                let what = "古い版での報告が、今の条件も満たすなら、受け入れる";
                all.push((format!("{line} --meets-current"), what.into()));
            }
            let back = Op::TaskReturn(TaskReturn {
                task,
                expect: Some(rev),
                reason: "-".into(),
            });
            if self.can(view, &back)? {
                let line = format!("task return {on} --expect {} --reason <理由>", rev.0);
                all.push((line, "差し戻す".into()));
            }
        }
        Ok(lines(all))
    }

    /// 目標について、今打てるもの。`left` は、読む相手に見える、まだ満たしたと言えない条件
    pub fn goal(
        &mut self,
        view: &DbView,
        own: &Goal,
        left: Option<CriterionId>,
    ) -> Result<Vec<String>, Refusal> {
        let (goal, on) = (own.id, reference(own.id.into(), None));
        let mut all = Vec::new();
        if self.can(view, &Op::GoalStart(GoalStep { goal, expect: None }))? {
            all.push((format!("goal start {on}"), "取り組む".into()));
        }
        if let Some(criterion) = left
            && self.can_assess(view, goal, criterion)?
        {
            let line = format!("goal assess {on} --criterion <条件のID> --result <met か unmet>");
            all.push((line, "条件を評価する".into()));
        }
        let rev = head(&Object::Goal(own.clone())).rev;
        let achieve = Op::GoalAchieve(GoalAchieve {
            goal,
            expect: Some(rev),
            note: None,
        });
        if self.can(view, &achieve)? {
            let line = format!("goal achieve {on} --expect {}", rev.0);
            all.push((line, "達成を確定する".into()));
        }
        Ok(lines(all))
    }

    pub fn can_assess(
        &mut self,
        view: &DbView,
        goal: GoalId,
        criterion: CriterionId,
    ) -> Result<bool, Refusal> {
        let assess = GoalAssess {
            goal,
            expect: None,
            criterion,
            result: Assessed::Unknown,
            evidence: Vec::new(),
            note: None,
        };
        self.can(view, &Op::GoalAssess(assess))
    }
}

fn lines(all: Vec<(String, String)>) -> Vec<String> {
    let mut own = Vec::new();
    if !all.is_empty() {
        own.push("次に打てるもの:".to_owned());
    }
    let all = all.into_iter();
    own.extend(all.map(|(line, what)| format!("  wmh {line}  {what}")));
    own
}

/// 変えた後に、次に打つもの。`changed` は、変わった対象
pub fn after(op: &Op, changed: &[Obj]) -> Vec<String> {
    let task = changed.iter().find(|own| own.kind == Kind::Task);
    let task = task.map(|own| reference(*own, None)).unwrap_or_default();
    let own = match op {
        Op::TaskTake(_) => format!("次は: wmh run start {task} で始める"),
        Op::RunStart(_) => format!("終わったら: wmh run report {task} で報告する"),
        Op::TaskAdd(own) if own.start => {
            format!("終わったら: wmh run report {task} で報告する")
        }
        Op::TaskWait(own) => match own.step {
            WaitStep::Add {
                kind: WaitKind::Question,
                ..
            } => "答えが確定すると、自動で外れる".into(),
            WaitStep::Add { .. } => "済んだら、--clear で外す。IDは show の waits にある".into(),
            WaitStep::Clear(_) => return Vec::new(),
        },
        Op::QuestionAsk(own) => return waits(own, changed),
        _ => return Vec::new(),
    };
    vec![own]
}

/// 尋ねた問いの答えを、結んだ作業に待たせる書き方。待つ理由は、問いごとに要る
fn waits(ask: &QuestionAsk, changed: &[Obj]) -> Vec<String> {
    let asked = changed.iter().filter(|own| own.kind == Kind::Question);
    let mut all = Vec::new();
    // 返す順は、尋ねた順と同じ。答えと一緒に残した問いは、待たなくてよい
    let asked = asked.zip(&ask.questions);
    for (question, own) in asked.filter(|(_, own)| own.conclusion.is_none()) {
        for task in own.links.iter().filter(|own| matches!(own, Node::Task(_))) {
            all.push(format!(
                "  wmh task wait {} --kind question --on {} --blocks yes",
                reference((*task).into(), None),
                reference(*question, None)
            ));
        }
    }
    if !all.is_empty() {
        all.insert(0, "答えが出るまで作業を始めさせないなら:".into());
    }
    all
}
