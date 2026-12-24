//! 対象を見せるときだけに要る、小さな読み出し。

use rusqlite::Row;
use wmh_rules::ids::*;
use wmh_rules::refs::{Kind, Obj};
use wmh_rules::rows::{
    Act, Answer, AnswerKind, Assessed, Assessment, Conclusion, Handed, ReturnKind, Reviewed,
};

use crate::codec::{broken, named, optional_ulid, ulid};
use crate::redact::ERASED;
use crate::view::{act, grant, permit};
use crate::{DbView, StoreError};

/// 成果物の版を取り込んだ記録
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Integrated {
    pub version: Ver,
    /// 取り込み先
    pub into: TextId,
    /// 取り込んだ後の版
    pub to: RefId,
    /// その版を挙げた報告が、今も受け入れられているか
    pub accepted: bool,
    pub at: Time,
}

/// Goalの達成の記録
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Achieved {
    pub id: AchievementId,
    pub version: Ver,
    pub note: Option<TextId>,
    pub act: Act,
}

/// 文書の版
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocText {
    pub body: TextId,
    pub note: Option<TextId>,
    pub act: Act,
}

impl DbView<'_> {
    /// 取り消していない達成
    pub fn achieved(&self, goal: GoalId) -> Result<Option<Achieved>, StoreError> {
        let sql = "SELECT * FROM achievements LEFT JOIN acts USING (op_id)
             WHERE goal = ?1 AND ended_op IS NULL";
        let found = self.all(sql, [goal.0.to_string()], |row| {
            Ok(Achieved {
                id: AchievementId(ulid(row, "id")?),
                version: Ver::new(row.get("version")?).ok_or_else(broken)?,
                note: optional_ulid(row, "note")?.map(TextId),
                act: act(row)?,
            })
        });
        Ok(found?.pop())
    }

    /// 達成条件の、その改訂への最後の評価
    pub fn assessment(
        &self,
        criterion: CriterionId,
        revision: u32,
    ) -> Result<Option<Assessment>, StoreError> {
        let sql = "SELECT * FROM (SELECT * FROM assessments WHERE criterion = ?1 AND revision = ?2
                                  ORDER BY seq DESC LIMIT 1) LEFT JOIN acts USING (op_id)";
        let found = self.all(sql, (criterion.0.to_string(), revision), |row| {
            let id = ulid(row, "id")?;
            let evidence = self.all(
                "SELECT ref, acceptance FROM assessment_evidence WHERE assessment = ?1 ORDER BY no",
                [id.to_string()],
                |row| {
                    let accepted = optional_ulid(row, "acceptance")?.map(AcceptanceId);
                    Ok((RefId(ulid(row, "ref")?), accepted))
                },
            )?;
            let sql = "SELECT child, achievement FROM assessment_children
                 WHERE assessment = ?1 ORDER BY no";
            let children = self.all(sql, [id.to_string()], |row| {
                let achieved = AchievementId(ulid(row, "achievement")?);
                Ok((GoalId(ulid(row, "child")?), achieved))
            })?;
            Ok(Assessment {
                id: AssessmentId(id),
                goal: GoalId(ulid(row, "goal")?),
                criterion,
                revision,
                result: named(row, "result", Assessed::from_name)?,
                evidence,
                children,
                note: optional_ulid(row, "note")?.map(TextId),
                act: act(row)?,
            })
        });
        Ok(found?.pop())
    }

    /// 問いのその版の、確定した答え
    pub fn conclusion(
        &self,
        question: QuestionId,
        version: Ver,
    ) -> Result<Option<Conclusion>, StoreError> {
        let sql = "SELECT * FROM conclusions LEFT JOIN acts USING (op_id)
             WHERE question = ?1 AND version = ?2";
        let found = self.all(sql, (question.0.to_string(), version.number()), |row| {
            let id = ulid(row, "id")?;
            let text = |column| Ok::<_, StoreError>(optional_ulid(row, column)?.map(TextId));
            Ok(Conclusion {
                id: ConclusionId(id),
                question,
                version,
                choice: row.get("choice")?,
                text: text("text")?,
                scope: text("scope")?,
                evidence: self.evidence("conclusion", id)?,
                for_old_target: row.get("for_old_target")?,
                on_behalf_of: optional_ulid(row, "on_behalf_of")?.map(ActorId),
                act: act(row)?,
            })
        });
        Ok(found?.pop())
    }

    /// 問いに届いた回答と質問返しを、届いた順に並べる
    pub fn answers(&self, question: QuestionId) -> Result<Vec<Answer>, StoreError> {
        let sql = "SELECT answers.seq AS place, * FROM answers LEFT JOIN acts USING (op_id)
             WHERE question = ?1 ORDER BY place";
        self.all(sql, [question.0.to_string()], |row| {
            let id = ulid(row, "id")?;
            Ok(Answer {
                id: AnswerId(id),
                question,
                version: Ver::new(row.get("version")?).ok_or_else(broken)?,
                kind: named(row, "kind", AnswerKind::from_name)?,
                text: TextId(ulid(row, "text")?),
                evidence: self.evidence("answer", id)?,
                act: act(row)?,
            })
        })
    }

    /// `of` の表の行に挙げた根拠
    fn evidence(&self, of: &str, id: Ulid) -> Result<Vec<RefId>, StoreError> {
        let sql = format!("SELECT ref FROM {of}_evidence WHERE {of} = ?1 ORDER BY no");
        self.all(&sql, [id.to_string()], |row| Ok(RefId(ulid(row, "ref")?)))
    }

    /// 問いを結んだGoalとTask
    pub fn linked_to(&self, question: QuestionId) -> Result<Vec<Obj>, StoreError> {
        let sql = "SELECT on_kind, on_id FROM question_links WHERE question = ?1
             ORDER BY on_kind, on_id";
        self.all(sql, [question.0.to_string()], |row| {
            Ok(Obj {
                kind: named(row, "on_kind", Kind::from_name)?,
                id: ulid(row, "on_id")?,
            })
        })
    }

    /// 一緒に尋ねた問いの組の、題と、IDの順の問い
    pub fn group(&self, id: GroupId) -> Result<Option<(TextId, Vec<QuestionId>)>, StoreError> {
        let own = || [id.0.to_string()];
        let sql = "SELECT title FROM question_groups WHERE id = ?1";
        let title = self.all(sql, own(), |row| Ok(TextId(ulid(row, "title")?)))?;
        let sql = "SELECT id FROM questions WHERE group_id = ?1 ORDER BY id";
        let all = self.all(sql, own(), |row| Ok(QuestionId(ulid(row, "id")?)))?;
        Ok(title.into_iter().next().map(|title| (title, all)))
    }

    /// 文書の版の、本文と注記
    pub fn doc_text(&self, doc: DocId, version: Ver) -> Result<Option<DocText>, StoreError> {
        let sql = "SELECT * FROM document_versions LEFT JOIN acts USING (op_id)
             WHERE doc = ?1 AND version = ?2";
        let found = self.all(sql, (doc.0.to_string(), version.number()), |row| {
            Ok(DocText {
                body: TextId(ulid(row, "body")?),
                note: optional_ulid(row, "note")?.map(TextId),
                act: act(row)?,
            })
        });
        Ok(found?.pop())
    }

    /// 報告か、文書か成果物のその版の、本文の全体が消してあるか。成果物では、置き場所を見る
    pub fn is_emptied(&self, of: Obj, version: Option<Ver>) -> Result<bool, StoreError> {
        let from = match of.kind {
            Kind::Report => "own.body FROM reports own WHERE own.id = ?1 AND ?2 IS NULL",
            Kind::Doc => {
                "own.body FROM document_versions own WHERE own.doc = ?1 AND own.version = ?2"
            }
            Kind::Artifact => {
                "own.place FROM artifact_versions own WHERE own.artifact = ?1 AND own.version = ?2"
            }
            _ => return Ok(false),
        };
        let sql = format!(
            "SELECT 1 FROM texts WHERE erasures > 0 AND body = ?3
             AND id IN (SELECT {from})"
        );
        let version = version.map(Ver::number);
        let found = self.all(&sql, (of.id.to_string(), version, ERASED), |_| Ok(()))?;
        Ok(!found.is_empty())
    }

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
            Kind::Question => "questions",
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

    /// Taskの、すべての実行。始めた順に並べる
    pub fn runs_of(&self, task: TaskId) -> Result<Vec<RunId>, StoreError> {
        self.all(
            "SELECT id FROM runs LEFT JOIN acts ON op_id = made_op WHERE task = ?1 ORDER BY seq",
            [task.0.to_string()],
            |row| Ok(RunId(ulid(row, "id")?)),
        )
    }

    /// 実行の報告。訂正の報告は含まない
    pub fn report_of(&self, run: RunId) -> Result<Option<ReportId>, StoreError> {
        let sql = "SELECT id FROM reports WHERE run = ?1 AND corrects IS NULL";
        let read = |row: &Row| Ok(ReportId(ulid(row, "id")?));
        Ok(self.all(sql, [run.0.to_string()], read)?.pop())
    }

    /// 報告の、差し戻しか受入の取り消しの記録。種類、理由、誰の操作か
    pub fn returned(
        &self,
        report: ReportId,
    ) -> Result<Option<(ReturnKind, TextId, Act)>, StoreError> {
        let found = self.all(
            "SELECT * FROM reports LEFT JOIN acts ON op_id = returned_op
             WHERE id = ?1 AND returned_op IS NOT NULL",
            [report.0.to_string()],
            |row| {
                let kind = named(row, "return_kind", ReturnKind::from_name)?;
                Ok((kind, TextId(ulid(row, "return_reason")?), act(row)?))
            },
        );
        Ok(found?.pop())
    }

    /// 代理の判断なら、判断した人が確かめた結果。まだなら `Some(None)`、代理でなければ `None`。
    /// 記録が対象ごとにあるときは、`obj` のものを選ぶ
    pub fn reviewed(
        &self,
        op: OpId,
        obj: Option<Obj>,
    ) -> Result<Option<Option<Reviewed>>, StoreError> {
        let found = self.all(
            "SELECT result FROM proxy_reviews WHERE op_id = ?1 ORDER BY obj_id IS ?2",
            (op.0.to_string(), obj.map(|obj| obj.id.to_string())),
            |row| {
                let result: Option<String> = row.get("result")?;
                let read = |own: String| Reviewed::from_name(&own).ok_or_else(broken);
                result.map(read).transpose()
            },
        );
        Ok(found?.pop())
    }

    /// 成果物の取り込みを、記録した順に並べる
    pub fn integrations(&self, artifact: ArtifactId) -> Result<Vec<Integrated>, StoreError> {
        self.all(
            "SELECT version, into_text, integrated, at, EXISTS (
                 SELECT 1 FROM run_artifacts listed JOIN acceptances USING (report)
                 WHERE listed.artifact = own.artifact AND listed.version = own.version
                   AND ended_op IS NULL) AS accepted
             FROM integrations own LEFT JOIN acts USING (op_id)
             WHERE artifact = ?1 ORDER BY own.seq",
            [artifact.0.to_string()],
            |row| {
                let at: i64 = row.get("at")?;
                Ok(Integrated {
                    version: Ver::new(row.get("version")?).ok_or_else(broken)?,
                    into: TextId(ulid(row, "into_text")?),
                    to: RefId(ulid(row, "integrated")?),
                    accepted: row.get("accepted")?,
                    at: Time(at.try_into().map_err(|_| broken())?),
                })
            },
        )
    }

    /// 取り消していない権利と許可のすべて。IDの順に並べる
    pub fn all_handed(&self) -> Result<Vec<Handed>, StoreError> {
        let grants = self.all(
            "SELECT * FROM grants LEFT JOIN acts USING (op_id) WHERE ended_op IS NULL",
            [],
            |row| Ok(Handed::Grant(grant(row)?)),
        )?;
        let permits = self.all(
            "SELECT * FROM own_result_permits LEFT JOIN acts USING (op_id) WHERE ended_op IS NULL",
            [],
            |row| Ok(Handed::Permit(permit(row)?)),
        )?;
        let mut all = [grants, permits].concat();
        all.sort_by_key(Handed::id);
        Ok(all)
    }

    /// すべてのProject。IDの順に並べる
    pub fn all_projects(&self) -> Result<Vec<ProjectId>, StoreError> {
        let read = |row: &Row| Ok(ProjectId(ulid(row, "id")?));
        self.all("SELECT id FROM projects ORDER BY id", [], read)
    }

    /// すべてのActor。IDの順に並べる
    pub fn actors(&self) -> Result<Vec<ActorId>, StoreError> {
        let read = |row: &Row| Ok(ActorId(ulid(row, "id")?));
        self.all("SELECT id FROM actors ORDER BY id", [], read)
    }
}
