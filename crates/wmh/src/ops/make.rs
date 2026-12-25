//! 入力から、規則に渡す操作を作る。形だけを確かめ、できるかは規則に任せる。

use wmh_rules::ids::*;
use wmh_rules::refs::{Kind, Obj, Ref};
use wmh_rules::reject::Input;
use wmh_rules::rows::{
    ActorKind, AnswerKind, Assessed, Availability, DocState, Life, Node, QuestionKind,
};
use wmh_rules::*;

use super::Target;
use crate::input::{Fields, SUMMARY, TITLE};
use crate::refusal::Refusal;

type Made = Result<Op, Refusal>;

/// 操作の対象。版は、呼ぶ側が今の版と比べるので、ここでは見ない
fn object(text: &str) -> Option<Obj> {
    let Some(Ref::Wmh(obj, version, None)) = Ref::parse(text) else {
        return None;
    };
    let versioned = !matches!(obj.kind, Kind::Actor | Kind::Project | Kind::Run);
    (versioned || version.is_none()).then_some(obj)
}

fn on(text: &str, kind: Kind) -> Result<Ulid, Refusal> {
    let own = object(text).filter(|own| own.kind == kind);
    let kind = kind.name();
    let bad = || Refusal::invalid(format!("対象は、wmh:{kind}/<ID> の形で渡す"));
    Ok(own.ok_or_else(bad)?.id)
}

fn task(text: &str) -> Result<TaskId, Refusal> {
    on(text, Kind::Task).map(TaskId)
}

fn ids<T>(all: Vec<Obj>, id: fn(Ulid) -> T) -> Vec<T> {
    all.into_iter().map(|own| id(own.id)).collect()
}

/// 対象を省いたとき
pub fn no_target(hint: &str) -> Refusal {
    Refusal::lacking(Input::Target.name(), "対象がない", hint)
}

/// 必ず要る項目
fn needed<T>(own: Option<T>, field: &'static str, what: &str, hint: &str) -> Result<T, Refusal> {
    own.ok_or_else(|| Refusal::lacking(field, &format!("{what}がない"), hint))
}

pub fn actor_add(fields: &mut Fields, _: &str, _: Option<Rev>) -> Made {
    let kind = fields.named("kind", ActorKind::from_name)?;
    let hint = "person、agent、automation のどれかが要る";
    Ok(Op::ActorAdd(ActorAdd {
        name: fields.line("name", TITLE)?.unwrap_or_default(),
        kind: needed(kind, "kind", "種別", hint)?,
        admin: fields.flag("admin")?.unwrap_or(false),
    }))
}

pub fn actor_edit(fields: &mut Fields, own: &str, expect: Option<Rev>) -> Made {
    Ok(Op::ActorEdit(ActorEdit {
        actor: ActorId(on(own, Kind::Actor)?),
        expect,
        name: fields.line("name", TITLE)?,
        admin: fields.flag("admin")?,
        state: fields.named("state", Life::from_name)?,
    }))
}

pub fn project_add(fields: &mut Fields, _: &str, _: Option<Rev>) -> Made {
    let parent = fields.object("parent", Kind::Project)?;
    Ok(Op::ProjectAdd(ProjectAdd {
        title: fields.line("title", TITLE)?.unwrap_or_default(),
        summary: fields.line("summary", SUMMARY)?,
        parent: parent.map(|own| ProjectId(own.id)),
        ai: fields.ai()?,
        external: fields.external()?,
        derived_from: fields.derived_from()?,
    }))
}

pub fn project_edit(fields: &mut Fields, own: &str, expect: Option<Rev>) -> Made {
    let parent = fields.unset_or_object("parent", Kind::Project)?;
    Ok(Op::ProjectEdit(ProjectEdit {
        project: ProjectId(on(own, Kind::Project)?),
        expect,
        title: fields.line("title", TITLE)?,
        summary: fields.line("summary", SUMMARY)?,
        parent: parent.map(|own| own.map(|own| ProjectId(own.id))),
        state: fields.named("state", Life::from_name)?,
    }))
}

fn goal(text: &str) -> Result<GoalId, Refusal> {
    on(text, Kind::Goal).map(GoalId)
}

fn goal_definition(fields: &mut Fields) -> Result<GoalFields, Refusal> {
    Ok(GoalFields {
        outcome: fields.text("outcome")?,
        scope: fields.text("scope")?,
        out_of_scope: fields.text("out_of_scope")?,
        criteria: fields.criteria()?,
    })
}

pub fn goal_add(fields: &mut Fields, _: &str, _: Option<Rev>) -> Made {
    let requester = fields.object("requester", Kind::Actor)?;
    let assignee = fields.unset_or_object("assignee", Kind::Actor)?.flatten();
    let projects = fields.objects("projects", Kind::Project)?;
    Ok(Op::GoalAdd(GoalAdd {
        title: fields.line("title", TITLE)?.unwrap_or_default(),
        summary: fields.line("summary", SUMMARY)?,
        fields: goal_definition(fields)?,
        requester: requester.map(|own| ActorId(own.id)),
        assignee: assignee.map(|own| ActorId(own.id)),
        projects: ids(projects.unwrap_or_default(), ProjectId),
        ai: fields.ai()?,
        external: fields.external()?,
        derived_from: fields.derived_from()?,
    }))
}

pub fn goal_edit(fields: &mut Fields, own: &str, expect: Option<Rev>) -> Made {
    let requester = fields.object("requester", Kind::Actor)?;
    let assignee = fields.unset_or_object("assignee", Kind::Actor)?;
    let projects = fields.objects("projects", Kind::Project)?;
    Ok(Op::GoalEdit(GoalEdit {
        goal: goal(own)?,
        expect,
        title: fields.line("title", TITLE)?,
        summary: fields.line("summary", SUMMARY)?,
        fields: goal_definition(fields)?,
        requester: requester.map(|own| ActorId(own.id)),
        assignee: assignee.map(|own| own.map(|own| ActorId(own.id))),
        projects: projects.map(|own| ids(own, ProjectId)),
        derived_from: fields.derived_from()?,
        reason: fields.text("reason")?,
    }))
}

pub fn goal_start(_: &mut Fields, own: &str, expect: Option<Rev>) -> Made {
    let goal = goal(own)?;
    Ok(Op::GoalStart(GoalStep { goal, expect }))
}

/// 条件のID。どの条件かは、目標を開くと分かる
fn criterion_id(fields: &mut Fields) -> Result<CriterionId, Refusal> {
    let own = fields.named("criterion", Ulid::parse)?;
    let own = needed(own, "criterion", "条件のID", "条件のIDは必ず要る")?;
    Ok(CriterionId(own))
}

pub fn goal_require(fields: &mut Fields, own: &str, expect: Option<Rev>) -> Made {
    let child = fields.object("child", Kind::Goal)?;
    Ok(Op::GoalRequire(GoalRequire {
        goal: goal(own)?,
        expect,
        criterion: criterion_id(fields)?,
        child: GoalId(needed(child, "child", "子の目標", "子の目標は必ず要る")?.id),
        remove: fields.flag("remove")?.unwrap_or(false),
    }))
}

pub fn goal_assess(fields: &mut Fields, own: &str, expect: Option<Rev>) -> Made {
    let result = fields.named("result", Assessed::from_name)?;
    let hint = "met、unmet、unknown のどれかが要る";
    Ok(Op::GoalAssess(GoalAssess {
        goal: goal(own)?,
        expect,
        criterion: criterion_id(fields)?,
        result: needed(result, "result", "評価の結果", hint)?,
        evidence: fields.refs("evidence")?.unwrap_or_default(),
        note: fields.text("note")?,
    }))
}

/// 要る更新番号は、規則が、なければ断る（WMH-11）
pub fn goal_achieve(fields: &mut Fields, own: &str, expect: Option<Rev>) -> Made {
    Ok(Op::GoalAchieve(GoalAchieve {
        goal: goal(own)?,
        expect,
        note: fields.text("note")?,
    }))
}

fn goal_turn(fields: &mut Fields, own: &str, expect: Option<Rev>) -> Result<GoalTurn, Refusal> {
    Ok(GoalTurn {
        goal: goal(own)?,
        expect,
        reason: fields.text("reason")?.unwrap_or_default(),
    })
}

pub fn goal_abandon(fields: &mut Fields, own: &str, expect: Option<Rev>) -> Made {
    goal_turn(fields, own, expect).map(Op::GoalAbandon)
}

pub fn goal_reopen(fields: &mut Fields, own: &str, expect: Option<Rev>) -> Made {
    goal_turn(fields, own, expect).map(Op::GoalReopen)
}

fn definition(fields: &mut Fields) -> Result<TaskFields, Refusal> {
    Ok(TaskFields {
        purpose: fields.text("purpose")?,
        scope: fields.text("scope")?,
        out_of_scope: fields.text("out_of_scope")?,
        conditions: fields.texts("conditions")?,
        inputs: fields.refs("inputs")?,
        integrate_into: fields.unset_or_text("integrate_into")?,
    })
}

pub fn task_add(fields: &mut Fields, _: &str, _: Option<Rev>) -> Made {
    let requester = fields.object("requester", Kind::Actor)?;
    let assignee = fields.unset_or_object("assignee", Kind::Actor)?.flatten();
    let parent = fields.unset_or_object("parent", Kind::Task)?.flatten();
    let goals = fields.objects("goals", Kind::Goal)?;
    let projects = fields.objects("projects", Kind::Project)?;
    Ok(Op::TaskAdd(TaskAdd {
        title: fields.line("title", TITLE)?.unwrap_or_default(),
        summary: fields.line("summary", SUMMARY)?,
        fields: definition(fields)?,
        requester: requester.map(|own| ActorId(own.id)),
        assignee: assignee.map(|own| ActorId(own.id)),
        parent: parent.map(|own| TaskId(own.id)),
        goals: ids(goals.unwrap_or_default(), GoalId),
        projects: ids(projects.unwrap_or_default(), ProjectId),
        ready: fields.flag("ready")?.unwrap_or(false),
        start: fields.flag("start")?.unwrap_or(false),
        ai: fields.ai()?,
        external: fields.external()?,
        derived_from: fields.derived_from()?,
    }))
}

pub fn task_edit(fields: &mut Fields, own: &str, expect: Option<Rev>) -> Made {
    let requester = fields.object("requester", Kind::Actor)?;
    let assignee = fields.unset_or_object("assignee", Kind::Actor)?;
    let parent = fields.unset_or_object("parent", Kind::Task)?;
    let goals = fields.objects("goals", Kind::Goal)?;
    let projects = fields.objects("projects", Kind::Project)?;
    Ok(Op::TaskEdit(TaskEdit {
        task: task(own)?,
        expect,
        title: fields.line("title", TITLE)?,
        summary: fields.line("summary", SUMMARY)?,
        fields: definition(fields)?,
        requester: requester.map(|own| ActorId(own.id)),
        assignee: assignee.map(|own| own.map(|own| ActorId(own.id))),
        parent: parent.map(|own| own.map(|own| TaskId(own.id))),
        goals: goals.map(|own| ids(own, GoalId)),
        projects: projects.map(|own| ids(own, ProjectId)),
        derived_from: fields.derived_from()?,
        reason: fields.text("reason")?,
    }))
}

pub fn task_ready(_: &mut Fields, own: &str, expect: Option<Rev>) -> Made {
    let task = task(own)?;
    Ok(Op::TaskReady(TaskStep { task, expect }))
}

pub fn task_take(_: &mut Fields, own: &str, expect: Option<Rev>) -> Made {
    let task = task(own)?;
    Ok(Op::TaskTake(TaskStep { task, expect }))
}

/// 外すときは `clear` だけを渡す。ほかの項目は、残るので、知らない項目として断られる
pub fn task_wait(fields: &mut Fields, own: &str, expect: Option<Rev>) -> Made {
    let step = if fields.has("clear") {
        let clear = fields.named("clear", Ulid::parse)?;
        WaitStep::Clear(WaitId(needed(clear, "clear", "待つ理由のID", "必ず要る")?))
    } else {
        let kind = fields.named("kind", WaitKind::from_name)?;
        let blocks = fields.flag("blocks")?;
        let hint = "解けるまで、実行を始めさせないか";
        WaitStep::Add {
            kind: needed(
                kind,
                "kind",
                "待つ理由の種類",
                "question か external が要る",
            )?,
            on: fields
                .object("on", Kind::Question)?
                .map(|own| QuestionId(own.id)),
            text: fields.text("text")?,
            blocks: needed(blocks, "blocks", "開始を止めるかの指定", hint)?,
        }
    };
    let task = task(own)?;
    Ok(Op::TaskWait(TaskWait { task, expect, step }))
}

pub fn task_depend(fields: &mut Fields, own: &str, expect: Option<Rev>) -> Made {
    let to = fields.object("on", Kind::Task)?;
    let kind = fields.named("kind", DependKind::from_name)?;
    Ok(Op::TaskDepend(TaskDepend {
        task: task(own)?,
        expect,
        on: TaskId(needed(to, "on", "先のTask", "先のTaskは必ず要る")?.id),
        kind: needed(kind, "kind", "依存の種類", "done か integrated が要る")?,
        remove: fields.flag("remove")?.unwrap_or(false),
        reason: fields.text("reason")?,
    }))
}

pub fn task_cancel(fields: &mut Fields, own: &str, expect: Option<Rev>) -> Made {
    let keep = fields.objects("keep", Kind::Task)?;
    Ok(Op::TaskCancel(TaskCancel {
        task: task(own)?,
        expect,
        reason: fields.text("reason")?.unwrap_or_default(),
        keep: ids(keep.unwrap_or_default(), TaskId),
        end_runs: fields.flag("end_runs")?.unwrap_or(false),
    }))
}

pub fn task_reopen(fields: &mut Fields, own: &str, expect: Option<Rev>) -> Made {
    Ok(Op::TaskReopen(TaskReopen {
        task: task(own)?,
        expect,
        reason: fields.text("reason")?.unwrap_or_default(),
        detach: fields.flag("detach")?.unwrap_or(false),
    }))
}

/// 受入と差し戻しに要る更新番号は、規則が、なければ断る（WMH-11）
pub fn task_accept(fields: &mut Fields, own: &str, expect: Option<Rev>) -> Made {
    let report = fields.object("report", Kind::Report)?;
    let report = needed(report, "report", "受け入れる報告", "報告の参照は必ず要る")?;
    Ok(Op::TaskAccept(TaskAccept {
        task: task(own)?,
        expect,
        report: ReportId(report.id),
        meets_current: fields.flag("meets_current")?.unwrap_or(false),
        note: fields.text("note")?,
    }))
}

pub fn task_return(fields: &mut Fields, own: &str, expect: Option<Rev>) -> Made {
    Ok(Op::TaskReturn(TaskReturn {
        task: task(own)?,
        expect,
        reason: fields.text("reason")?.unwrap_or_default(),
    }))
}

pub fn task_correct(fields: &mut Fields, own: &str, expect: Option<Rev>) -> Made {
    Ok(Op::TaskCorrect(TaskCorrect {
        task: task(own)?,
        expect,
        reason: fields.text("reason")?.unwrap_or_default(),
    }))
}

pub fn run_start(_: &mut Fields, own: &str, expect: Option<Rev>) -> Made {
    let task = task(own)?;
    Ok(Op::RunStart(TaskStep { task, expect }))
}

/// 成果物の版の内容
fn content(fields: &mut Fields) -> Result<ArtifactContent, Refusal> {
    Ok(ArtifactContent {
        place: fields.text("place")?,
        digest: fields.text("digest")?,
        made_from: fields.refs("made_from")?,
        availability: fields.named("availability", Availability::from_name)?,
    })
}

/// 報告に挙げる成果物。前からある版か、実行が作った新しい版か、新しい成果物
fn listed(mut own: Fields) -> Result<ReportedArtifact, Refusal> {
    let listed = if own.has("ref") {
        match own.reference("ref")? {
            // 版の全体を挙げるので、箇所は受け取らない
            Some(Ref::Wmh(obj, Some(version), None)) if obj.kind == Kind::Artifact => {
                ReportedArtifact::Listed(ArtifactId(obj.id), version)
            }
            _ => {
                return Err(Refusal::invalid(
                    "artifacts の ref は、wmh:artifact/<ID>@<版> の形で渡す",
                ));
            }
        }
    } else if let Some(obj) = own.object("artifact", Kind::Artifact)? {
        if own.has("kind") {
            return Err(Refusal::invalid(
                "前からある成果物の種類は、変えられない。kind を外してください",
            ));
        }
        ReportedArtifact::Version {
            artifact: ArtifactId(obj.id),
            content: content(&mut own)?,
        }
    } else {
        ReportedArtifact::New {
            title: own.line("title", TITLE)?.unwrap_or_default(),
            kind: own.text("kind")?.unwrap_or_default(),
            content: content(&mut own)?,
        }
    };
    own.finish()?;
    Ok(listed)
}

/// 受入条件の一つを、確かめた結果
fn checked(mut own: Fields) -> Result<CheckInput, Refusal> {
    let bad = || Refusal::invalid("項目の形が違う: checks。書き方は --help で分かる");
    let condition = own.named("condition", Ulid::parse)?;
    let result = own.named("result", Assessed::from_name)?;
    let how = own.text("how")?;
    own.finish()?;
    Ok(CheckInput {
        condition: ConditionId(condition.ok_or_else(bad)?),
        result: result.ok_or_else(bad)?,
        how,
    })
}

/// 実行か、Taskへの報告。Taskに付けた版は、どの版の報告かを示す。今の版でなくてよい
pub fn run_report(fields: &mut Fields, own: &str, expect: Option<Rev>) -> Made {
    let on = match (on(own, Kind::Run), Ref::parse(own)) {
        (Ok(id), _) => Reported::Run(RunId(id)),
        (_, Some(Ref::Wmh(obj, version, None))) if obj.kind == Kind::Task => {
            Reported::Task(TaskId(obj.id), version)
        }
        _ => {
            return Err(Refusal::invalid(
                "対象は、wmh:run/<ID> か wmh:task/<ID> の形で渡す",
            ));
        }
    };
    let result = fields.named("result", Ending::from_name)?;
    let hint = "succeeded、failed、interrupted のどれかが要る";
    let artifacts = fields.inners("artifacts")?.unwrap_or_default();
    let artifacts = artifacts.into_iter().map(listed);
    let checks = fields.inners("checks")?.unwrap_or_default();
    let checks = checks.into_iter().map(checked);
    let corrects = fields.object("corrects", Kind::Report)?;
    let executor = fields.object("executor", Kind::Actor)?;
    Ok(Op::RunReport(RunReport {
        on,
        expect,
        result: needed(result, "result", "結果", hint)?,
        summary: fields.line("summary", SUMMARY)?.unwrap_or_default(),
        body: fields.text("body")?.unwrap_or_default(),
        checked: fields.text("checked")?,
        unchecked: fields.text("unchecked")?,
        checks: checks.collect::<Result<_, _>>()?,
        artifacts: artifacts.collect::<Result<_, _>>()?,
        corrects: corrects.map(|own| ReportId(own.id)),
        executor: executor.map(|own| ActorId(own.id)),
        ai: fields.ai()?,
        external: fields.external()?,
        derived_from: fields.derived_from()?,
    }))
}

pub fn run_settle(fields: &mut Fields, own: &str, expect: Option<Rev>) -> Made {
    let to = fields.named("to", Settled::from_name)?;
    let hint = "unknown、failed、interrupted のどれかが要る";
    Ok(Op::RunSettle(RunSettle {
        run: RunId(on(own, Kind::Run)?),
        expect,
        to: needed(to, "to", "決める状態", hint)?,
        reason: fields.text("reason")?.unwrap_or_default(),
    }))
}

pub fn artifact_add(fields: &mut Fields, _: &str, _: Option<Rev>) -> Made {
    Ok(Op::ArtifactAdd(ArtifactAdd {
        title: fields.line("title", TITLE)?.unwrap_or_default(),
        summary: fields.line("summary", SUMMARY)?,
        kind: fields.text("kind")?.unwrap_or_default(),
        content: content(fields)?,
        ai: fields.ai()?,
        external: fields.external()?,
        derived_from: fields.derived_from()?,
    }))
}

pub fn artifact_version(fields: &mut Fields, own: &str, expect: Option<Rev>) -> Made {
    Ok(Op::ArtifactVersion(ArtifactVersionAdd {
        artifact: ArtifactId(on(own, Kind::Artifact)?),
        expect,
        content: content(fields)?,
    }))
}

/// どの版を取り込んだかを、対象の版で示す。今の版でなくてよい
pub fn artifact_integrated(fields: &mut Fields, own: &str, expect: Option<Rev>) -> Made {
    let Some(Ref::Wmh(obj, Some(version), None)) = Ref::parse(own) else {
        return Err(Refusal::invalid(
            "対象は、取り込んだ版を付けて、wmh:artifact/<ID>@<版> の形で渡す",
        ));
    };
    let integrated_as = fields.reference("as")?;
    let hint = "取り込んだ後の版の参照は、必ず要る";
    Ok(Op::ArtifactIntegrated(ArtifactIntegrated {
        artifact: ArtifactId(on(&obj.to_string(), Kind::Artifact)?),
        version,
        expect,
        into: fields.text("into")?.unwrap_or_default(),
        integrated_as: needed(integrated_as, "as", "取り込んだ後の版", hint)?,
    }))
}

pub fn doc_add(fields: &mut Fields, _: &str, _: Option<Rev>) -> Made {
    let projects = fields.objects("projects", Kind::Project)?;
    Ok(Op::DocAdd(DocAdd {
        title: fields.line("title", TITLE)?.unwrap_or_default(),
        summary: fields.line("summary", SUMMARY)?,
        body: fields.text("body")?.unwrap_or_default(),
        state: fields.named("state", DocState::from_name)?,
        projects: ids(projects.unwrap_or_default(), ProjectId),
        ai: fields.ai()?,
        external: fields.external()?,
        derived_from: fields.derived_from()?,
    }))
}

pub fn doc_revise(fields: &mut Fields, own: &str, expect: Option<Rev>) -> Made {
    let projects = fields.objects("projects", Kind::Project)?;
    let replaced_by = fields.object("replaced_by", Kind::Doc)?;
    Ok(Op::DocRevise(DocRevise {
        doc: DocId(on(own, Kind::Doc)?),
        expect,
        title: fields.line("title", TITLE)?,
        body: fields.text("body")?,
        summary: fields.line("summary", SUMMARY)?,
        projects: projects.map(|own| ids(own, ProjectId)),
        state: fields.named("state", DocState::from_name)?,
        replaced_by: replaced_by.map(|own| DocId(own.id)),
        note: fields.text("note")?,
        derived_from: fields.derived_from()?,
    }))
}

fn link(fields: &mut Fields, own: &str, expect: Option<Rev>) -> Result<LinkStep, Refusal> {
    let to = fields.reference("to")?;
    let role = fields.named("role", LinkRole::from_name)?;
    let bad = || Refusal::invalid("対象は、wmh:<種類>/<ID> の形で渡す");
    Ok(LinkStep {
        from: object(own).ok_or_else(bad)?,
        expect,
        to: needed(to, "to", "結ぶ相手", "結ぶ相手の参照は必ず要る")?,
        role: needed(role, "role", "結び方", "reflected_in か related が要る")?,
    })
}

pub fn link_add(fields: &mut Fields, own: &str, expect: Option<Rev>) -> Made {
    link(fields, own, expect).map(Op::LinkAdd)
}

pub fn link_remove(fields: &mut Fields, own: &str, expect: Option<Rev>) -> Made {
    link(fields, own, expect).map(Op::LinkRemove)
}

pub fn review(fields: &mut Fields, _: &str, _: Option<Rev>) -> Made {
    let all = fields.inners("items")?.unwrap_or_default().into_iter();
    let items = all.map(|mut own| {
        let record = own.named("record", Ulid::parse)?;
        let action = own.named("action", ReviewAction::from_name)?;
        let item = ReviewItem {
            record: ProxyId(needed(record, "record", "代理の記録のID", "必ず要る")?),
            action: needed(action, "action", "認めるか", "confirm か cancel が要る")?,
            reason: own.text("reason")?,
        };
        own.finish()?;
        Ok(item)
    });
    Ok(Op::Review(ProxyReview {
        items: items.collect::<Result<_, Refusal>>()?,
    }))
}

pub fn visibility(fields: &mut Fields, all: &[Target]) -> Made {
    let targets = all.iter().map(|(text, expect)| {
        let bad = || Refusal::invalid("対象は、wmh:<種類>/<ID> の形で渡す");
        Ok((object(text).ok_or_else(bad)?, *expect))
    });
    Ok(Op::Visibility(Visibility {
        targets: targets.collect::<Result<_, Refusal>>()?,
        ai: fields.ai()?,
        external: fields.external()?,
        linked: fields.flag("linked")?,
        reason: fields.text("reason")?,
    }))
}

fn question(text: &str) -> Result<QuestionId, Refusal> {
    on(text, Kind::Question).map(QuestionId)
}

fn options(fields: &mut Fields) -> Result<Option<Vec<OptionInput>>, Refusal> {
    let all = fields.inners("options")?.map(|all| {
        let each = all.into_iter().map(|mut own| {
            let label = own.text("label")?.unwrap_or_default();
            let text = own.text("text")?;
            own.finish()?;
            Ok(OptionInput { label, text })
        });
        each.collect::<Result<_, Refusal>>()
    });
    all.transpose()
}

/// 問いを結ぶGoalとTask
fn links(fields: &mut Fields) -> Result<Option<Vec<Node>>, Refusal> {
    let all = fields.objects_of("links", &[Kind::Goal, Kind::Task])?;
    let node = |own: Obj| match own.kind {
        Kind::Goal => Node::Goal(GoalId(own.id)),
        _ => Node::Task(TaskId(own.id)),
    };
    Ok(all.map(|all| all.into_iter().map(node).collect()))
}

fn conclusion(fields: &mut Fields) -> Result<ConclusionInput, Refusal> {
    Ok(ConclusionInput {
        choice: fields.number("choice")?,
        text: fields.text("text")?,
        scope: fields.text("scope")?,
        evidence: fields.refs("evidence")?.unwrap_or_default(),
    })
}

fn draft(fields: &mut Fields) -> Result<QuestionDraft, Refusal> {
    let kind = fields.named("kind", QuestionKind::from_name)?;
    let to = fields.object("to", Kind::Actor)?;
    let requester = fields.object("requester", Kind::Actor)?;
    let decided = fields.inner("conclusion")?.map(|mut own| {
        let answer = conclusion(&mut own)?;
        own.finish()?;
        Ok::<_, Refusal>(answer)
    });
    Ok(QuestionDraft {
        kind: needed(kind, "kind", "問いの種類", "decide か fact が要る")?,
        to: to.map(|own| ActorId(own.id)),
        title: fields.line("title", TITLE)?.unwrap_or_default(),
        summary: fields.line("summary", SUMMARY)?,
        text: fields.text("text")?.unwrap_or_default(),
        options: options(fields)?.unwrap_or_default(),
        recommended: fields.number("recommended")?,
        recommended_reason: fields.text("recommended_reason")?,
        targets: fields.refs("targets")?.unwrap_or_default(),
        links: links(fields)?.unwrap_or_default(),
        person_only: fields.flag("person_only")?.unwrap_or(false),
        requester: requester.map(|own| ActorId(own.id)),
        ai: fields.ai()?,
        external: fields.external()?,
        derived_from: fields.derived_from()?,
        conclusion: decided.transpose()?,
    })
}

/// `questions` があれば、組にして尋ねる。なければ、一つだけを尋ね、組の題は、知らない項目として断られる
pub fn question_ask(fields: &mut Fields, _: &str, _: Option<Rev>) -> Made {
    let (group_title, questions) = match fields.inners("questions")? {
        None => (None, vec![draft(fields)?]),
        Some(all) => {
            let each = all.into_iter().map(|mut own| {
                let draft = draft(&mut own)?;
                own.finish()?;
                Ok(draft)
            });
            let all = each.collect::<Result<_, Refusal>>()?;
            (fields.line("group_title", TITLE)?, all)
        }
    };
    Ok(Op::QuestionAsk(QuestionAsk {
        group_title,
        questions,
    }))
}

pub fn question_edit(fields: &mut Fields, own: &str, expect: Option<Rev>) -> Made {
    Ok(Op::QuestionEdit(QuestionEdit {
        question: question(own)?,
        expect,
        title: fields.line("title", TITLE)?,
        summary: fields.line("summary", SUMMARY)?,
        text: fields.text("text")?,
        options: options(fields)?,
        recommended: fields.number("recommended")?,
        recommended_reason: fields.text("recommended_reason")?,
        targets: fields.refs("targets")?,
        links: links(fields)?,
        person_only: fields.flag("person_only")?,
        derived_from: fields.derived_from()?,
    }))
}

pub fn question_answer(fields: &mut Fields, own: &str, expect: Option<Rev>) -> Made {
    let kind = fields.named("kind", AnswerKind::from_name)?;
    let text = fields.text("text")?;
    let text = text.filter(|own| !own.trim().is_empty());
    Ok(Op::QuestionAnswer(QuestionAnswer {
        question: question(own)?,
        expect,
        kind: needed(kind, "kind", "答えの種類", "answer か counter が要る")?,
        text: needed(text, "text", "本文", "本文は必ず要る")?,
        evidence: fields.refs("evidence")?.unwrap_or_default(),
    }))
}

/// `items` があれば、`targets` と同じ並びの答えを、まとめて確定する
pub fn question_conclude(fields: &mut Fields, targets: &[Target]) -> Made {
    let answer = |fields: &mut Fields, (own, expect): &Target| {
        Ok::<_, Refusal>(ConcludeItem {
            question: question(own)?,
            expect: *expect,
            answer: conclusion(fields)?,
            for_old_target: fields.flag("for_old_target")?.unwrap_or(false),
        })
    };
    let items = match (fields.inners("items")?, targets) {
        (Some(all), targets) => {
            let each = all.into_iter().zip(targets).map(|(mut own, target)| {
                // 対象と更新番号は、`targets` にある
                own.text("question")?;
                own.rev("expect")?;
                let item = answer(&mut own, target)?;
                own.finish()?;
                Ok(item)
            });
            each.collect::<Result<_, Refusal>>()?
        }
        (None, [target]) => vec![answer(fields, target)?],
        (None, _) => return Err(no_target("引数か items で示す")),
    };
    Ok(Op::QuestionConclude(QuestionConclude { items }))
}

pub fn question_defer(fields: &mut Fields, own: &str, expect: Option<Rev>) -> Made {
    Ok(Op::QuestionDefer(QuestionDefer {
        question: question(own)?,
        expect,
        condition: fields.text("condition")?.unwrap_or_default(),
        reason: fields.text("reason")?,
    }))
}

fn question_turn(
    fields: &mut Fields,
    own: &str,
    expect: Option<Rev>,
) -> Result<QuestionTurn, Refusal> {
    Ok(QuestionTurn {
        question: question(own)?,
        expect,
        reason: fields.text("reason")?.unwrap_or_default(),
    })
}

pub fn question_withdraw(fields: &mut Fields, own: &str, expect: Option<Rev>) -> Made {
    question_turn(fields, own, expect).map(Op::QuestionWithdraw)
}

pub fn question_reopen(fields: &mut Fields, own: &str, expect: Option<Rev>) -> Made {
    question_turn(fields, own, expect).map(Op::QuestionReopen)
}

/// 権利を任せられる対象
fn node(text: &str) -> Result<Node, Refusal> {
    let own = object(text);
    let own = own.and_then(|own| match own.kind {
        Kind::Goal => Some(Node::Goal(GoalId(own.id))),
        Kind::Task => Some(Node::Task(TaskId(own.id))),
        Kind::Doc => Some(Node::Doc(DocId(own.id))),
        _ => None,
    });
    own.ok_or_else(|| Refusal::invalid("対象は、wmh:goal、wmh:task、wmh:doc のどれかで渡す"))
}

pub fn grant_give(fields: &mut Fields, own: &str, expect: Option<Rev>) -> Made {
    let right = fields.named("right", Power::from_name)?;
    let to = fields.object("to", Kind::Actor)?;
    let asked = fields.object("on_behalf_of", Kind::Actor)?;
    let hint = "manage、plan、accept、achieve、answer、own-results のどれかが要る";
    Ok(Op::GrantGive(GrantGive {
        on: node(own)?,
        expect,
        power: needed(right, "right", "任せる権利", hint)?,
        to: ActorId(needed(to, "to", "任せる相手", "任せる相手は必ず要る")?.id),
        may_delegate: fields.flag("may_delegate")?.unwrap_or(false),
        on_behalf_of: asked.map(|own| ActorId(own.id)),
    }))
}

pub fn grant_revoke(fields: &mut Fields, _: &str, expect: Option<Rev>) -> Made {
    let grant = fields.named("grant", Ulid::parse)?;
    Ok(Op::GrantRevoke(GrantRevoke {
        grant: needed(grant, "grant", "取り消す権利のID", "必ず要る")?,
        expect,
        reason: fields.text("reason")?,
    }))
}

pub fn grant_take_over(_: &mut Fields, own: &str, expect: Option<Rev>) -> Made {
    let on = node(own)?;
    Ok(Op::GrantTakeOver(GrantTakeOver { on, expect }))
}
