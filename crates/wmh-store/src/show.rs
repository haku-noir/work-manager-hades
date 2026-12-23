//! 対象を見せるときだけに要る、小さな読み出し。

use rusqlite::Row;
use wmh_rules::ids::{ActorId, ProjectId, RunId, TaskId, Time};
use wmh_rules::refs::{Kind, Obj};

use crate::codec::{broken, ulid};
use crate::{DbView, StoreError};

impl DbView<'_> {
    /// 対象を最後に作ったか置き換えた操作の時刻。対象がなければ `None`
    pub fn updated_at(&self, obj: Obj) -> Result<Option<Time>, StoreError> {
        let table = match obj.kind {
            Kind::Project => "projects",
            Kind::Actor => "actors",
            Kind::Goal => "goals",
            Kind::Task => "tasks",
            Kind::Run => "runs",
            Kind::Report => "reports",
            Kind::Artifact => "artifacts",
            Kind::Doc => "documents",
            // 問いは、まだ保存できない
            Kind::Question => return Ok(None),
        };
        // `acts` の行がなければ、時刻が読めないので、壊れているものとして止まる
        let sql = format!(
            "SELECT acts.at AS at FROM {table} LEFT JOIN acts ON op_id = updated_op WHERE id = ?1"
        );
        let found = self.all(&sql, [obj.id.to_string()], |row| {
            let at: Option<i64> = row.get("at")?;
            let at = at.and_then(|at| at.try_into().ok());
            at.map(Time).ok_or_else(broken)
        })?;
        Ok(found.into_iter().next())
    }

    /// 対象を結んだProject
    pub fn projects_of(&self, obj: Obj) -> Result<Vec<ProjectId>, StoreError> {
        self.all(
            "SELECT project AS id FROM project_links WHERE obj_kind = ?1 AND obj_id = ?2
             ORDER BY project",
            (obj.kind.name(), obj.id.to_string()),
            |row| Ok(ProjectId(ulid(row, "id")?)),
        )
    }

    /// Taskの、すべての実行
    pub fn runs_of(&self, task: TaskId) -> Result<Vec<RunId>, StoreError> {
        self.all(
            "SELECT id FROM runs WHERE task = ?1 ORDER BY id",
            [task.0.to_string()],
            |row| Ok(RunId(ulid(row, "id")?)),
        )
    }

    /// すべてのActor。IDの順に並べる
    pub fn actors(&self) -> Result<Vec<ActorId>, StoreError> {
        let read = |row: &Row| Ok(ActorId(ulid(row, "id")?));
        self.all("SELECT id FROM actors ORDER BY id", [], read)
    }
}
