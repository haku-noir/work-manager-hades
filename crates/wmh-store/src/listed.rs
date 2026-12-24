//! 一覧のための読み出し。一覧に載せるかと、並びを決めるのに要るものだけを、一度に読む。題や要点は、
//! 載せると決めたものだけを、[`View::object`](wmh_rules::View) などで開く。

use rusqlite::{Params, Row};
use serde_json::json;
use wmh_rules::Audience;
use wmh_rules::change::State;
use wmh_rules::ids::*;
use wmh_rules::refs::{Kind, Obj};

use crate::codec::{audience, broken, optional_ulid, ulid};
use crate::{DbView, StoreError};

/// 対象の、一覧に要るもの
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listed {
    pub obj: Obj,
    pub state: State,
    /// 規則の側の `audience_of` と同じ値
    pub audience: Audience,
    pub updated: Time,
    /// GoalとTaskの担当
    pub assignee: Option<ActorId>,
    /// Taskの親
    pub parent: Option<TaskId>,
}

impl DbView<'_> {
    /// `kind` のすべての対象。IDの順に並べる
    pub fn overview(&self, kind: Kind) -> Result<Vec<Listed>, StoreError> {
        self.overview_where(kind, "", [])
    }

    /// [`DbView::overview`] と同じ。`ids` のものだけを返す
    pub fn overview_of(&self, kind: Kind, ids: &[Ulid]) -> Result<Vec<Listed>, StoreError> {
        let ids: Vec<String> = ids.iter().map(Ulid::to_string).collect();
        let only = "WHERE own.id IN (SELECT value FROM json_each(?1))";
        self.overview_where(kind, only, [json!(ids).to_string()])
    }

    fn overview_where(
        &self,
        kind: Kind,
        only: &str,
        given: impl Params,
    ) -> Result<Vec<Listed>, StoreError> {
        // 公開範囲は、Actorでは名前の文章が、実行ではTaskが持つ
        let (table, held, more) = match kind {
            Kind::Project => ("projects own", "own", "NULL AS assignee, NULL AS parent"),
            Kind::Goal => ("goals own", "own", "own.assignee, NULL AS parent"),
            Kind::Task => ("tasks own", "own", "own.assignee, own.parent"),
            Kind::Question => ("questions own", "own", "NULL AS assignee, NULL AS parent"),
            Kind::Report => ("reports own", "own", "NULL AS assignee, NULL AS parent"),
            Kind::Artifact => ("artifacts own", "own", "NULL AS assignee, NULL AS parent"),
            Kind::Doc => ("documents own", "own", "NULL AS assignee, NULL AS parent"),
            Kind::Actor => (
                "actors own LEFT JOIN texts ON texts.id = own.name",
                "texts",
                "NULL AS assignee, NULL AS parent",
            ),
            Kind::Run => (
                "runs own LEFT JOIN tasks ON tasks.id = own.task",
                "tasks",
                "NULL AS assignee, NULL AS parent",
            ),
        };
        let sql = format!(
            "SELECT own.id, own.state, {held}.ai, {held}.external, acts.at, {more}
             FROM {table} LEFT JOIN acts ON acts.op_id = own.updated_op {only} ORDER BY own.id"
        );
        self.all(&sql, given, |row| read(row, kind))
    }

    /// Projectに結んだ、`kind` の対象
    pub fn overview_in(&self, project: ProjectId, kind: Kind) -> Result<Vec<Ulid>, StoreError> {
        let sql = "SELECT obj_id FROM project_links WHERE project = ?1 AND obj_kind = ?2";
        let given = (project.0.to_string(), kind.name());
        self.all(sql, given, |row| ulid(row, "obj_id"))
    }
}

fn read(row: &Row, kind: Kind) -> Result<Listed, StoreError> {
    let state: String = row.get("state")?;
    let at: Option<i64> = row.get("at")?;
    let audience = match audience(row)? {
        Some(own) => own,
        None if kind == Kind::Actor => Audience::unspecified(),
        None => return Err(broken()),
    };
    Ok(Listed {
        obj: Obj {
            kind,
            id: ulid(row, "id")?,
        },
        state: State::from_name(kind, &state).ok_or_else(broken)?,
        audience,
        updated: at
            .and_then(|at| at.try_into().ok())
            .map(Time)
            .ok_or_else(broken)?,
        assignee: optional_ulid(row, "assignee")?.map(ActorId),
        parent: optional_ulid(row, "parent")?.map(TaskId),
    })
}
