//! 参照を逆に引く読み出し。どれを見せるかは、呼ぶ側が決める。

use rusqlite::Row;
use wmh_rules::ids::*;
use wmh_rules::refs::{Kind, Obj, Ref};
use wmh_rules::rows::Role;

use crate::codec::{broken, named, ulid};
use crate::view::target;
use crate::{DbView, StoreError};

/// 参照を使っている記録
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Use {
    pub by: Obj,
    pub used: Used,
    pub role: Role,
    pub to: Ref<TextId>,
}

/// どの版で使っているか。後のものほど新しい
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Used {
    /// 版のないときに使った。後で版ができても、その版で使ったことにはならない
    Unversioned,
    Version(Ver),
    /// 版ごとに決まらず、今も結んでいるか、まだ版になっていない今の定義で使っている
    Now,
}

/// 使っている版。まだ版になっていない定義で使っていれば0
const USED: &str = "CASE refs.role
  WHEN 'input' THEN (
    SELECT CASE min(version) WHEN 0 THEN 0 ELSE max(version) END FROM task_inputs
    WHERE ref = refs.id)
  WHEN 'target' THEN (
    SELECT max(version) FROM question_targets WHERE question = refs.from_id AND ref = refs.id)
  WHEN 'made_from' THEN (
    SELECT max(version) FROM artifact_made_from
    WHERE artifact = refs.from_id AND ref = refs.id)
  WHEN 'integrated_as' THEN (
    SELECT max(version) FROM integrations
    WHERE artifact = refs.from_id AND integrated = refs.id)
  WHEN 'evidence' THEN CASE refs.from_kind
    WHEN 'question' THEN coalesce(
      (SELECT version FROM answer_evidence used JOIN answers ON answers.id = answer
       WHERE used.ref = refs.id),
      (SELECT version FROM conclusion_evidence used JOIN conclusions ON conclusions.id = conclusion
       WHERE used.ref = refs.id))
    WHEN 'goal' THEN (
      SELECT CASE min(own.version) WHEN 0 THEN 0 ELSE max(own.version) END
      FROM assessment_evidence used JOIN assessments ON assessments.id = assessment
      JOIN goal_version_criteria own ON own.goal = refs.from_id
        AND own.criterion = assessments.criterion AND own.revision = assessments.revision
      WHERE used.ref = refs.id)
    END
  END";

/// 同じ条件への、後の評価がある根拠。もう使っていない
const OLD_EVIDENCE: &str = "EXISTS (
  SELECT 1 FROM assessment_evidence used JOIN assessments own ON own.id = used.assessment
  JOIN assessments later ON later.criterion = own.criterion AND later.revision = own.revision
    AND later.seq > own.seq
  WHERE used.ref = refs.id)";

fn found(row: &Row, kind: &str, id: &str, used: Used) -> Result<Use, StoreError> {
    Ok(Use {
        by: Obj {
            kind: named(row, kind, Kind::from_name)?,
            id: ulid(row, id)?,
        },
        used,
        role: named(row, "role", Role::from_name)?,
        to: target(row)?,
    })
}

impl DbView<'_> {
    /// `to` の対象を指す参照。箇所と版の違いは問わない。外したものは含まない。形の分からない参照と、
    /// Gitのパスは、文章を読まないと比べられないので、当たるかもしれないものをすべて返す
    pub fn uses(&self, to: &Ref) -> Result<Vec<Use>, StoreError> {
        let head = match to {
            Ref::Wmh(obj, ..) => Some(obj.to_string()),
            Ref::Foreign(kind, id, ..) => {
                Some(Ref::<String>::Foreign(*kind, *id, None, None).to_string())
            }
            Ref::Git { repo, commit, .. } => {
                Some(format!("git:{}@{}", repo.as_str(), commit.as_str()))
            }
            Ref::Unknown(_) => None,
        };
        let sql = format!(
            "SELECT refs.*, {USED} AS used FROM refs
             WHERE target IS ?1 AND role <> 'source' AND ended_op IS NULL AND NOT {OLD_EVIDENCE}
             ORDER BY id"
        );
        let mut all = self.all(&sql, [&head], |row| {
            let used: Option<u64> = row.get("used")?;
            let used = used.and_then(Ver::new).map_or(Used::Now, Used::Version);
            found(row, "from_kind", "from_id", used)
        })?;
        // 発端は、操作の相手だけでなく、その操作が変えたもののすべてが使っている。使った版は、履歴に残る
        let sql =
            "SELECT obj_kind, obj_id, role, max(events.version) AS used, target, refs.version,
                     unit, range_from, range_to, path_text, spot_text, whole_text
                   FROM refs JOIN events ON events.op_id = refs.op_id
                   WHERE target IS ?1 AND role = 'source' AND ended_op IS NULL
                   GROUP BY refs.id, obj_kind, obj_id ORDER BY refs.id, obj_kind, obj_id";
        all.extend(self.all(sql, [&head], |row| {
            let used: Option<u64> = row.get("used")?;
            let used = used.and_then(Ver::new);
            found(
                row,
                "obj_kind",
                "obj_id",
                used.map_or(Used::Unversioned, Used::Version),
            )
        })?);
        Ok(all)
    }

    /// `doc` に置き換えられた文書
    pub fn replaced_with(&self, doc: DocId) -> Result<Vec<DocId>, StoreError> {
        let sql = "SELECT id FROM documents WHERE replaced_by = ?1 ORDER BY id";
        let read = |row: &Row| Ok(DocId(ulid(row, "id")?));
        self.all(sql, [doc.0.to_string()], read)
    }

    /// 検索で調べる文章のうち、`hits` が真になるものを、一つずつ渡す。題、要点、そのほかの、今の定義の
    /// 文章を調べる。`each` に渡すのは、対象、項目の名前、文章のIDと中身。送れるかは確かめないので、呼ぶ側が
    /// 確かめる
    pub fn search(
        &self,
        kind: Kind,
        hits: impl Fn(&str) -> bool,
        mut each: impl FnMut(Obj, &str, TextId, &str),
    ) -> Result<(), StoreError> {
        // 実行と報告の題は、Taskの題なので、Taskで探す
        let (table, fields): (&str, &[&str]) = match kind {
            Kind::Question => (
                "questions",
                &[
                    "SELECT id, 'title', title FROM own",
                    "SELECT id, 'summary', summary FROM own",
                    "SELECT id, 'text', text FROM own JOIN question_versions now
                       ON now.question = own.id AND now.version = own.version",
                    "SELECT id, 'recommended_reason', recommended_reason
                     FROM own JOIN question_versions now
                       ON now.question = own.id AND now.version = own.version",
                    "SELECT id, 'options', label FROM own JOIN question_options now
                       ON now.question = own.id AND now.version = own.version",
                    "SELECT id, 'options', text FROM own JOIN question_options now
                       ON now.question = own.id AND now.version = own.version",
                    "SELECT own.id, 'answers', text FROM own JOIN answers now
                       ON now.question = own.id AND now.version = own.version",
                    "SELECT own.id, 'conclusion', text FROM own JOIN conclusions now
                       ON now.question = own.id AND now.version = own.version",
                    "SELECT own.id, 'conclusion', scope FROM own JOIN conclusions now
                       ON now.question = own.id AND now.version = own.version",
                ],
            ),
            Kind::Report => (
                "reports",
                &[
                    "SELECT id, 'summary', summary FROM own",
                    "SELECT id, 'body', body FROM own",
                    "SELECT id, 'checked', checked FROM own",
                    "SELECT id, 'unchecked', unchecked FROM own",
                    "SELECT own.id, 'checks', how FROM own JOIN report_checks now
                       ON now.report = own.id",
                ],
            ),
            Kind::Doc => (
                "documents",
                &[
                    "SELECT id, 'title', title FROM own",
                    "SELECT id, 'summary', summary FROM own",
                    "SELECT id, 'body', body FROM own JOIN document_versions now
                       ON now.doc = own.id AND now.version = own.version",
                ],
            ),
            Kind::Task => (
                "tasks",
                &[
                    "SELECT id, 'title', title FROM own",
                    "SELECT id, 'summary', summary FROM own",
                    "SELECT id, 'purpose', purpose FROM own JOIN task_versions now
                       ON now.task = own.id AND now.version = own.at",
                    "SELECT id, 'scope', scope FROM own JOIN task_versions now
                       ON now.task = own.id AND now.version = own.at",
                    "SELECT id, 'out_of_scope', out_of_scope FROM own JOIN task_versions now
                       ON now.task = own.id AND now.version = own.at",
                    "SELECT id, 'integrate_into', integrate_into FROM own JOIN task_versions now
                       ON now.task = own.id AND now.version = own.at",
                    "SELECT own.id, 'conditions', text FROM own JOIN acceptance_conditions now
                       ON now.task = own.id AND now.version = own.at",
                ],
            ),
            Kind::Goal => (
                "goals",
                &[
                    "SELECT id, 'title', title FROM own",
                    "SELECT id, 'summary', summary FROM own",
                    "SELECT id, 'outcome', outcome FROM own JOIN goal_versions now
                       ON now.goal = own.id AND now.version = own.at",
                    "SELECT id, 'scope', scope FROM own JOIN goal_versions now
                       ON now.goal = own.id AND now.version = own.at",
                    "SELECT id, 'out_of_scope', out_of_scope FROM own JOIN goal_versions now
                       ON now.goal = own.id AND now.version = own.at",
                    "SELECT own.id, 'criteria', text FROM own JOIN goal_version_criteria now
                       ON now.goal = own.id AND now.version = own.at
                     JOIN criteria ON criteria.id = criterion
                       AND criteria.revision = now.revision",
                ],
            ),
            Kind::Project | Kind::Actor | Kind::Run | Kind::Artifact => return Ok(()),
        };
        // 下書きのある定義では、下書きを今のものとする
        let own = match kind {
            Kind::Task => "SELECT *, (SELECT CASE min(version) WHEN 0 THEN 0 ELSE own.version END
                            FROM task_versions WHERE task = own.id) AS at FROM tasks own"
                .to_owned(),
            Kind::Goal => "SELECT *, (SELECT CASE min(version) WHEN 0 THEN 0 ELSE own.version END
                            FROM goal_versions WHERE goal = own.id) AS at FROM goals own"
                .to_owned(),
            _ => format!("SELECT * FROM {table}"),
        };
        for field in fields {
            let sql = format!(
                "WITH own AS ({own}), found(id, field, text) AS ({field})
                 SELECT found.id AS id, found.field AS field, text, body FROM found
                 JOIN texts ON texts.id = found.text"
            );
            let mut query = self.0.prepare(&sql)?;
            let mut rows = query.query([])?;
            while let Some(row) = rows.next()? {
                let body = row.get_ref("body")?.as_str().map_err(|_| broken())?;
                // ほとんどは当たらないので、ほかの列は、当たってから読む
                if !hits(body) {
                    continue;
                }
                let name = row.get_ref("field")?.as_str().map_err(|_| broken())?;
                let obj = Obj {
                    kind,
                    id: ulid(row, "id")?,
                };
                each(obj, name, TextId(ulid(row, "text")?), body);
            }
        }
        Ok(())
    }
}
