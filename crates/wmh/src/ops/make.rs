//! 入力から、規則に渡す操作を作る。形だけを確かめ、できるかは規則に任せる。

use wmh_rules::ids::*;
use wmh_rules::refs::{Kind, Obj};
use wmh_rules::rows::{ActorKind, Life};
use wmh_rules::*;

use crate::call::target;
use crate::input::{Fields, SUMMARY, TITLE};
use crate::refusal::Refusal;
use crate::unsupported::Part;

type Made = Result<Op, Refusal>;

/// 操作の対象。版を付けた参照は断る。操作は今の状態に行い、見ていた状態は `--expect` で示すため
fn on(text: &str, kind: Kind) -> Result<Ulid, Refusal> {
    let own = target(text, kind);
    let bad = || {
        Refusal::invalid(format!(
            "対象は、版を付けずに wmh:{}/<ID> で渡す",
            kind.name()
        ))
    };
    Ok(own.ok_or_else(bad)?.id)
}

fn task(text: &str) -> Result<TaskId, Refusal> {
    on(text, Kind::Task).map(TaskId)
}

fn ids<T>(all: Vec<Obj>, id: fn(Ulid) -> T) -> Vec<T> {
    all.into_iter().map(|own| id(own.id)).collect()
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
    if fields.flag("start")? == Some(true) {
        return Err(Part::TaskStart.into());
    }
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
        start: false,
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
        let hint = "実行の開始を止めるか（真か偽）は必ず要る";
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
