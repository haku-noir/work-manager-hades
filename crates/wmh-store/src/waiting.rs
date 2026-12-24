//! 誰かの番かもしれない対象を、選び出す。番かどうかは、規則の側の `turn_of` が決める。ここでは、番のものを
//! 落とさない範囲で、数を減らすだけにする。

use rusqlite::Row;
use wmh_rules::ids::*;
use wmh_rules::refs::{Kind, Obj};

use crate::codec::{broken, ulid};
use crate::{DbView, StoreError};

impl DbView<'_> {
    /// `who` の番かもしれないもの。問い、Task、Goalの順に、それぞれIDの順で返す
    pub fn waiting_for(&self, who: ActorId) -> Result<Vec<Obj>, StoreError> {
        let given = |power: &str, kind: &str| {
            format!(
                "SELECT on_id FROM grants WHERE to_actor = ?1 AND power = '{power}'
                 AND on_kind = '{kind}' AND ended_op IS NULL"
            )
        };
        let mut all = Vec::new();
        for (kind, sql) in [
            // 先に答えることは、上の対象でも任せられる。どこに結んだ問いかは、規則の側で見る
            (
                Kind::Question,
                "SELECT id FROM questions WHERE state = 'open' AND (to_actor = ?1 OR requester = ?1
                 OR to_actor IN (SELECT on_behalf_of FROM grants WHERE to_actor = ?1
                                 AND power = 'answer' AND ended_op IS NULL)) ORDER BY id"
                    .to_owned(),
            ),
            (
                Kind::Task,
                format!(
                    "SELECT id FROM tasks WHERE state = 'in_review'
                     AND (owner = ?1 OR id IN ({})) ORDER BY id",
                    given("accept", "task")
                ),
            ),
            (
                Kind::Goal,
                format!(
                    "SELECT id FROM goals WHERE state = 'active'
                     AND (owner = ?1 OR id IN ({})) ORDER BY id",
                    given("achieve", "goal")
                ),
            ),
        ] {
            let read = |row: &Row| {
                let id = ulid(row, "id")?;
                Ok(Obj { kind, id })
            };
            all.extend(self.all(&sql, [who.0.to_string()], read)?);
        }
        Ok(all)
    }

    /// 差し戻されたままの報告。差し戻しか、受入の取り消しで作業中に戻ってから、受入待ちにも中止にもなって
    /// いない間だけある
    pub fn still_returned(&self, task: TaskId) -> Result<Option<ReportId>, StoreError> {
        let sql = "SELECT own.id FROM reports own WHERE own.task = ?1 AND NOT EXISTS (
                     SELECT 1 FROM events WHERE obj_kind = 'task' AND obj_id = ?1
                       AND to_value IN ('state:in_review', 'state:cancelled')
                       AND seq > (SELECT max(seq) FROM events WHERE op_id = own.returned_op))
                   AND own.returned_op IS NOT NULL";
        let mut found = self.all(sql, [task.0.to_string()], |row| ulid(row, "id"))?;
        Ok(found.pop().map(ReportId))
    }

    /// 対象が、今の状態になった時刻。作ってから移っていなければ、作った時刻
    pub fn turned_at(&self, obj: Obj) -> Result<Option<Time>, StoreError> {
        let sql = "SELECT at FROM events LEFT JOIN acts USING (op_id)
                   WHERE obj_kind = ?1 AND obj_id = ?2 AND to_value GLOB 'state:*'
                   ORDER BY events.seq DESC LIMIT 1";
        let mut found = self.all(sql, (obj.kind.name(), obj.id.to_string()), |row| {
            let at: i64 = row.get("at")?;
            at.try_into().map(Time).map_err(|_| broken())
        })?;
        Ok(found.pop())
    }
}
