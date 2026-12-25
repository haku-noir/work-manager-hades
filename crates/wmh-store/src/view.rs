//! DBの上の、今の状態の読み出し。

use std::collections::BTreeSet;

use rusqlite::{Connection, OptionalExtension, Row};
use wmh_rules::change::{Event, Field, NewText, Value};
use wmh_rules::ids::*;
use wmh_rules::refs::{Kind, Obj, Ref, Spot, Unit};
use wmh_rules::rows::*;
use wmh_rules::{Needs, Source, TextAudience, Turned, View};

use crate::StoreError;
use crate::changes::event;
use crate::codec::{audience, broken, named, optional_ulid, read_event_value, ulid};

/// 一つの時点の、DBの内容
///
/// 誰の操作かは `LEFT JOIN` で読む。`acts` の行がなければ、ないものとして飛ばさずに、[`act`] が
/// 壊れているものとして止める
pub struct DbView<'a>(pub(crate) &'a Connection);

impl DbView<'_> {
    /// 高々1行を読む
    fn one<T>(
        &self,
        sql: &str,
        id: String,
        read: impl FnOnce(&Row) -> Result<T, StoreError>,
    ) -> Result<Option<T>, StoreError> {
        let mut query = self.0.prepare_cached(sql)?;
        let mut rows = query.query([id])?;
        rows.next()?.map(read).transpose()
    }

    pub(crate) fn all<T>(
        &self,
        sql: &str,
        parameters: impl rusqlite::Params,
        read: impl FnMut(&Row) -> Result<T, StoreError>,
    ) -> Result<Vec<T>, StoreError> {
        let mut query = self.0.prepare_cached(sql)?;
        query.query_and_then(parameters, read)?.collect()
    }

    /// `texts` の1行
    pub fn text(&self, id: TextId) -> Result<Option<NewText>, StoreError> {
        let sql = "SELECT * FROM texts WHERE id = ?1";
        self.one(sql, id.0.to_string(), |row| {
            Ok(NewText {
                id,
                of: Obj {
                    kind: named(row, "of_kind", Kind::from_name)?,
                    id: ulid(row, "of_id")?,
                },
                field: named(row, "field", Field::from_name)?,
                body: row.get("body")?,
                audience: audience(row)?,
            })
        })
    }

    /// `refs` の1行。どの対象が、どの役割で、何を指すか。外した参照は、ないものとする。文章は [`DbView::text`] で読む
    pub fn reference(&self, id: RefId) -> Result<Option<(Obj, Role, Ref<TextId>)>, StoreError> {
        self.refer("SELECT * FROM refs WHERE id = ?1 AND ended_op IS NULL", id)
    }

    /// [`DbView::reference`] と同じ。外した参照も返す。履歴を見せるために使う
    pub fn ever_reference(
        &self,
        id: RefId,
    ) -> Result<Option<(Obj, Role, Ref<TextId>)>, StoreError> {
        self.refer("SELECT * FROM refs WHERE id = ?1", id)
    }

    fn refer(&self, sql: &str, id: RefId) -> Result<Option<(Obj, Role, Ref<TextId>)>, StoreError> {
        self.one(sql, id.0.to_string(), |row| {
            let from = Obj {
                kind: named(row, "from_kind", Kind::from_name)?,
                id: ulid(row, "from_id")?,
            };
            Ok((from, named(row, "role", Role::from_name)?, target(row)?))
        })
    }
}

/// 権利を任せられる対象と、その定義、結び付き
impl DbView<'_> {
    /// 目標の定義。`version` がなければ、まだ版になっていないもの
    pub fn goal_definition(
        &self,
        id: GoalId,
        version: Option<Ver>,
    ) -> Result<Option<GoalDef>, StoreError> {
        let (own, number) = (id.0.to_string(), version.map_or(0, Ver::number));
        let criteria = self.all(
            "SELECT criterion, revision FROM goal_version_criteria
             WHERE goal = ?1 AND version = ?2 ORDER BY no",
            (&own, number),
            |row| Ok((CriterionId(ulid(row, "criterion")?), row.get("revision")?)),
        )?;
        let sql = "SELECT * FROM goal_versions WHERE goal = ?1 AND version = ?2";
        let mut found = self.all(sql, (&own, number), |row| {
            Ok(GoalDef {
                outcome: text_id(row, "outcome")?,
                scope: text_id(row, "scope")?,
                out_of_scope: text_id(row, "out_of_scope")?,
                criteria: criteria.clone(),
            })
        })?;
        Ok(found.pop())
    }

    /// 作業の定義。`version` がなければ、まだ版になっていないもの
    pub fn task_definition(
        &self,
        id: TaskId,
        version: Option<Ver>,
    ) -> Result<Option<TaskDef>, StoreError> {
        let (own, number) = (id.0.to_string(), version.map_or(0, Ver::number));
        let conditions = self.all(
            "SELECT id, text FROM acceptance_conditions
             WHERE task = ?1 AND version = ?2 ORDER BY no",
            (&own, number),
            |row| Ok((ConditionId(ulid(row, "id")?), TextId(ulid(row, "text")?))),
        )?;
        let inputs = self.all(
            "SELECT ref FROM task_inputs WHERE task = ?1 AND version = ?2 ORDER BY no",
            (&own, number),
            |row| Ok(RefId(ulid(row, "ref")?)),
        )?;
        let sql = "SELECT * FROM task_versions WHERE task = ?1 AND version = ?2";
        let mut found = self.all(sql, (&own, number), |row| {
            Ok(TaskDef {
                purpose: text_id(row, "purpose")?,
                scope: text_id(row, "scope")?,
                out_of_scope: text_id(row, "out_of_scope")?,
                conditions: conditions.clone(),
                inputs: inputs.clone(),
                integrate_into: text_id(row, "integrate_into")?,
            })
        })?;
        Ok(found.pop())
    }

    /// 成果物を、同じ操作で一緒に登録した報告。後の報告で挙げただけなら、含まない
    fn registered_with(&self, artifact: ArtifactId) -> Result<Vec<Obj>, StoreError> {
        self.all(
            "SELECT id FROM artifact_versions JOIN run_artifacts USING (artifact, version)
             JOIN reports ON id = report AND run = made_by AND made_op = op_id
             WHERE artifact = ?1",
            [artifact.0.to_string()],
            |row| Ok(ReportId(ulid(row, "id")?).into()),
        )
    }

    /// 有効な達成
    pub fn achievement(&self, goal: GoalId) -> Result<Option<AchievementId>, StoreError> {
        Ok(self.achieved(goal)?.map(|own| own.id))
    }

    /// 根拠に挙げたものの、本文か実体が失われたか。
    ///
    /// - 報告と、文書のその版では、本文が消された
    /// - 成果物のその版では、実体が失われた。足したときの値と、版を付けた履歴の最後で決まる
    /// - ほかは、失われない
    pub fn is_lost(&self, of: Obj, version: Option<Ver>) -> Result<bool, StoreError> {
        let sql = match of.kind {
            Kind::Report => {
                "SELECT erasures > 0 AS lost FROM reports JOIN texts ON texts.id = reports.body
                 WHERE reports.id = ?1 AND ?2 IS NULL"
            }
            Kind::Doc => {
                "SELECT erasures > 0 AS lost FROM document_versions own
                 JOIN texts ON texts.id = own.body WHERE doc = ?1 AND own.version = ?2"
            }
            Kind::Artifact => {
                "SELECT coalesce((
                     SELECT to_value = 'state:lost' FROM events
                     WHERE obj_kind = 'artifact' AND obj_id = ?1 AND events.version = ?2
                       AND kind IN ('state', 'lost') ORDER BY seq DESC LIMIT 1
                 ), availability = 'lost') AS lost
                 FROM artifact_versions own WHERE artifact = ?1 AND own.version = ?2"
            }
            _ => return Ok(false),
        };
        let own = (of.id.to_string(), version.map(Ver::number));
        let found = self.all(sql, own, |row| Ok(row.get("lost")?))?;
        Ok(found.contains(&true))
    }

    /// 参照の中の文章が消されたか、指す先が失われたか
    pub(crate) fn is_reference_lost(&self, id: RefId) -> Result<bool, StoreError> {
        let sql = "SELECT EXISTS (
             SELECT 1 FROM refs JOIN texts ON texts.id IN (path_text, spot_text, whole_text)
             WHERE refs.id = ?1 AND erasures > 0)";
        let erased = self
            .0
            .query_row(sql, [id.0.to_string()], |row| row.get(0))?;
        Ok(erased
            || match self.reference(id)? {
                Some((_, _, Ref::Wmh(to, at, _))) => self.is_lost(to, at)?,
                _ => false,
            })
    }

    fn question(&self, id: QuestionId) -> Result<Option<Object>, StoreError> {
        let sql = "SELECT * FROM questions LEFT JOIN acts ON op_id = made_op WHERE id = ?1";
        self.one(sql, id.0.to_string(), |row| {
            Ok(Object::Question(Question {
                id,
                kind: named(row, "kind", QuestionKind::from_name)?,
                to: optional_ulid(row, "to_actor")?.map(ActorId),
                group: optional_ulid(row, "group_id")?.map(GroupId),
                made: act(row)?,
                now: QuestionNow {
                    held: held(row)?,
                    title: TextId(ulid(row, "title")?),
                    summary: text_id(row, "summary")?,
                    state: named(row, "state", QuestionState::from_name)?,
                    version: version(row)?,
                    person_only: row.get("person_only")?,
                    deferred_until: text_id(row, "deferred_until")?,
                },
            }))
        })
    }

    /// 問いの版の定義
    pub fn question_definition(
        &self,
        id: QuestionId,
        version: Ver,
    ) -> Result<Option<QuestionDef>, StoreError> {
        let own = || (id.0.to_string(), version.number());
        let sql = "SELECT label, text FROM question_options
             WHERE question = ?1 AND version = ?2 ORDER BY no";
        let options = self.all(sql, own(), |row| {
            let (label, text) = (TextId(ulid(row, "label")?), text_id(row, "text")?);
            Ok(Choice { label, text })
        })?;
        let sql = "SELECT ref FROM question_targets
             WHERE question = ?1 AND version = ?2 ORDER BY no";
        let targets = self.all(sql, own(), |row| Ok(RefId(ulid(row, "ref")?)))?;
        let sql = "SELECT * FROM question_versions WHERE question = ?1 AND version = ?2";
        let mut found = self.all(sql, own(), |row| {
            Ok(QuestionDef {
                text: TextId(ulid(row, "text")?),
                options: options.clone(),
                recommended: row.get("recommended")?,
                recommended_reason: text_id(row, "recommended_reason")?,
                targets: targets.clone(),
            })
        })?;
        Ok(found.pop())
    }

    /// 担当の記録の、最後の人。記録がないか、外したままなら `None`
    pub(crate) fn assigned(&self, on: Obj) -> Result<Option<ActorId>, StoreError> {
        let last = self.all(
            "SELECT to_actor FROM assignments WHERE on_kind = ?1 AND on_id = ?2
             ORDER BY seq DESC LIMIT 1",
            (on.kind.name(), on.id.to_string()),
            |row| Ok(optional_ulid(row, "to_actor")?.map(ActorId)),
        )?;
        Ok(last.into_iter().next().flatten())
    }

    fn goal(&self, id: GoalId) -> Result<Option<Object>, StoreError> {
        let (key, draft) = (id.0.to_string(), self.goal_definition(id, None)?);
        let sql = "SELECT * FROM goals LEFT JOIN acts ON op_id = made_op WHERE id = ?1";
        self.one(sql, key, |row| {
            Ok(Object::Goal(Goal {
                id,
                made: act(row)?,
                now: GoalNow {
                    held: held(row)?,
                    title: TextId(ulid(row, "title")?),
                    summary: text_id(row, "summary")?,
                    state: named(row, "state", GoalState::from_name)?,
                    version: version(row)?,
                    draft,
                    assignee: optional_ulid(row, "assignee")?.map(ActorId),
                },
            }))
        })
    }

    fn task(&self, id: TaskId) -> Result<Option<Object>, StoreError> {
        let (key, draft) = (id.0.to_string(), self.task_definition(id, None)?);
        let sql = "SELECT * FROM tasks LEFT JOIN acts ON op_id = made_op WHERE id = ?1";
        self.one(sql, key, |row| {
            Ok(Object::Task(Task {
                id,
                made: act(row)?,
                now: TaskNow {
                    held: held(row)?,
                    title: TextId(ulid(row, "title")?),
                    summary: text_id(row, "summary")?,
                    state: named(row, "state", TaskState::from_name)?,
                    version: version(row)?,
                    draft,
                    assignee: optional_ulid(row, "assignee")?.map(ActorId),
                    parent: optional_ulid(row, "parent")?.map(TaskId),
                    in_review: optional_ulid(row, "in_review")?.map(ReportId),
                },
            }))
        })
    }

    /// 受入待ちの報告のすべて
    pub(crate) fn pending(&self, task: TaskId) -> Result<Vec<ReportId>, StoreError> {
        let sql = "SELECT id FROM reports WHERE task = ?1 AND state = 'pending'";
        self.all(sql, [task.0.to_string()], |row| {
            Ok(ReportId(ulid(row, "id")?))
        })
    }

    /// 報告に挙げた、成果物の版
    fn listed(&self, report: ReportId) -> Result<Vec<(ArtifactId, Ver)>, StoreError> {
        self.all(
            "SELECT artifact, version FROM run_artifacts WHERE report = ?1 ORDER BY no",
            [report.0.to_string()],
            |row| Ok((ArtifactId(ulid(row, "artifact")?), number(row, "version")?)),
        )
    }

    /// 報告の、受入条件ごとの確かめ。作業の条件の並びの順にする
    fn checks(&self, report: ReportId) -> Result<Vec<ReportCheck>, StoreError> {
        self.all(
            "SELECT condition, result, how FROM report_checks own
             JOIN acceptance_conditions listed ON listed.task = own.task
               AND listed.version = own.version AND listed.id = own.condition
             WHERE report = ?1 ORDER BY no",
            [report.0.to_string()],
            |row| {
                Ok(ReportCheck {
                    condition: ConditionId(ulid(row, "condition")?),
                    result: named(row, "result", Assessed::from_name)?,
                    how: text_id(row, "how")?,
                })
            },
        )
    }

    fn artifact(&self, id: ArtifactId) -> Result<Option<Object>, StoreError> {
        let sql = "SELECT * FROM artifacts LEFT JOIN acts ON op_id = made_op WHERE id = ?1";
        self.one(sql, id.0.to_string(), |row| {
            Ok(Object::Artifact(Artifact {
                id,
                kind: TextId(ulid(row, "kind")?),
                made: act(row)?,
                now: ArtifactNow {
                    held: held(row)?,
                    title: TextId(ulid(row, "title")?),
                    summary: text_id(row, "summary")?,
                    version: version(row)?,
                    availability: named(row, "state", Availability::from_name)?,
                },
            }))
        })
    }

    /// 成果物の版
    pub fn artifact_version(
        &self,
        artifact: ArtifactId,
        version: Ver,
    ) -> Result<Option<ArtifactVersion>, StoreError> {
        let own = (artifact.0.to_string(), version.number());
        let made_from = self.all(
            "SELECT ref FROM artifact_made_from WHERE artifact = ?1 AND version = ?2 ORDER BY no",
            (&own.0, own.1),
            |row| Ok(RefId(ulid(row, "ref")?)),
        )?;
        let sql = "SELECT * FROM artifact_versions LEFT JOIN acts USING (op_id)
                   WHERE artifact = ?1 AND version = ?2";
        let mut found = self.all(sql, own, |row| {
            Ok(ArtifactVersion {
                artifact,
                version,
                place: text_id(row, "place")?,
                digest: text_id(row, "digest")?,
                availability: named(row, "availability", Availability::from_name)?,
                made_from: made_from.clone(),
                made_by: optional_ulid(row, "made_by")?.map(RunId),
                act: act(row)?,
            })
        })?;
        Ok(found.pop())
    }

    fn run(&self, id: RunId) -> Result<Option<Object>, StoreError> {
        let sql = "SELECT * FROM runs LEFT JOIN acts ON op_id = made_op WHERE id = ?1";
        self.one(sql, id.0.to_string(), |row| {
            let ended_at: Option<i64> = row.get("ended_at")?;
            let time = |at: i64| at.try_into().map(Time).map_err(|_| broken());
            Ok(Object::Run(Run {
                id,
                task: TaskId(ulid(row, "task")?),
                task_version: number(row, "task_version")?,
                executor: ActorId(ulid(row, "executor")?),
                made: act(row)?,
                now: RunNow {
                    state: named(row, "state", RunState::from_name)?,
                    ended_at: ended_at.map(time).transpose()?,
                    rev: Rev(row.get("rev")?),
                },
            }))
        })
    }

    fn report(&self, id: ReportId) -> Result<Option<Object>, StoreError> {
        let sql = "SELECT * FROM reports LEFT JOIN acts ON op_id = made_op WHERE id = ?1";
        self.one(sql, id.0.to_string(), |row| {
            Ok(Object::Report(Report {
                id,
                task: TaskId(ulid(row, "task")?),
                task_version: number(row, "task_version")?,
                run: RunId(ulid(row, "run")?),
                executor: ActorId(ulid(row, "executor")?),
                result: named(row, "result", RunState::from_name)?,
                summary: TextId(ulid(row, "summary")?),
                body: TextId(ulid(row, "body")?),
                checked: text_id(row, "checked")?,
                unchecked: text_id(row, "unchecked")?,
                checks: self.checks(id)?,
                artifacts: self.listed(id)?,
                corrects: optional_ulid(row, "corrects")?.map(ReportId),
                made: act(row)?,
                now: ReportNow {
                    state: named(row, "state", ReportState::from_name)?,
                    corrected_by: optional_ulid(row, "corrected_by")?.map(ReportId),
                    rev: Rev(row.get("rev")?),
                    audience: audience(row)?.ok_or_else(broken)?,
                },
            }))
        })
    }

    fn doc(&self, id: DocId) -> Result<Option<Object>, StoreError> {
        let sql = "SELECT * FROM documents LEFT JOIN acts ON op_id = made_op WHERE id = ?1";
        self.one(sql, id.0.to_string(), |row| {
            Ok(Object::Doc(Doc {
                id,
                made: act(row)?,
                now: DocNow {
                    held: held(row)?,
                    title: TextId(ulid(row, "title")?),
                    summary: text_id(row, "summary")?,
                    state: named(row, "state", DocState::from_name)?,
                    version: version(row)?,
                    replaced_by: optional_ulid(row, "replaced_by")?.map(DocId),
                },
            }))
        })
    }
}

fn text_id(row: &Row, column: &str) -> Result<Option<TextId>, StoreError> {
    Ok(optional_ulid(row, column)?.map(TextId))
}

fn held(row: &Row) -> Result<Held, StoreError> {
    Ok(Held {
        requester: optional_ulid(row, "requester")?.map(ActorId),
        owner: ActorId(ulid(row, "owner")?),
        rev: Rev(row.get("rev")?),
        audience: audience(row)?.ok_or_else(broken)?,
    })
}

/// 決まった版の番号の列
fn number(row: &Row, column: &str) -> Result<Ver, StoreError> {
    Ver::new(row.get(column)?).ok_or_else(broken)
}

fn version(row: &Row) -> Result<Version, StoreError> {
    let now: Option<u64> = row.get("version")?;
    Ok(Version {
        now: now.and_then(Ver::new),
        used: row.get("used")?,
    })
}

fn node(row: &Row, kind: &str, id: &str) -> Result<Node, StoreError> {
    let id = ulid(row, id)?;
    match named(row, kind, Kind::from_name)? {
        Kind::Goal => Ok(Node::Goal(GoalId(id))),
        Kind::Task => Ok(Node::Task(TaskId(id))),
        Kind::Doc => Ok(Node::Doc(DocId(id))),
        _ => Err(broken()),
    }
}

pub(crate) fn grant(row: &Row) -> Result<Grant, StoreError> {
    Ok(Grant {
        id: GrantId(ulid(row, "id")?),
        on: node(row, "on_kind", "on_id")?,
        right: named(row, "power", Right::from_name)?,
        to: ActorId(ulid(row, "to_actor")?),
        may_delegate: row.get("may_delegate")?,
        on_behalf_of: optional_ulid(row, "on_behalf_of")?.map(ActorId),
        act: act(row)?,
    })
}

pub(crate) fn permit(row: &Row) -> Result<Permit, StoreError> {
    Ok(Permit {
        id: PermitId(ulid(row, "id")?),
        task: TaskId(ulid(row, "task")?),
        to: ActorId(ulid(row, "to_actor")?),
        act: act(row)?,
    })
}

fn proxy(row: &Row) -> Result<Proxy, StoreError> {
    let version: Option<u64> = row.get("version")?;
    Ok(Proxy {
        id: ProxyId(ulid(row, "id")?),
        decision: named(row, "decision", Decision::from_name)?,
        obj: Obj {
            kind: named(row, "obj_kind", Kind::from_name)?,
            id: ulid(row, "obj_id")?,
        },
        version: version.and_then(Ver::new),
        record: optional_ulid(row, "record")?,
        own_result: row.get("own_result")?,
        act: act(row)?,
    })
}

/// 対象を作った操作の記録
pub(crate) fn made(object: &Object) -> Act {
    match object {
        Object::Project(own) => own.made,
        Object::Actor(own) => own.made,
        Object::Goal(own) => own.made,
        Object::Question(own) => own.made,
        Object::Task(own) => own.made,
        Object::Run(own) => own.made,
        Object::Report(own) => own.made,
        Object::Artifact(own) => own.made,
        Object::Doc(own) => own.made,
    }
}

pub(crate) fn target(row: &Row) -> Result<Ref<TextId>, StoreError> {
    let text = |column| Ok::<_, StoreError>(optional_ulid(row, column)?.map(TextId));
    if let Some(whole) = text("whole_text")? {
        return Ok(Ref::Unknown(whole));
    }
    let unit: Option<String> = row.get("unit")?;
    let spot = match unit {
        None => text("spot_text")?.map(Spot::Text),
        Some(unit) => {
            let end = |column| -> Result<u64, StoreError> {
                let value: i64 = row.get(column)?;
                value.try_into().map_err(|_| broken())
            };
            let unit = Unit::from_name(&unit).ok_or_else(broken)?;
            Some(Spot::Range(unit, end("range_from")?, end("range_to")?))
        }
    };
    let number: Option<u64> = row.get("version")?;
    let version = number.and_then(Ver::new);
    let own: String = row.get("target")?;
    match Ref::parse(&own) {
        Some(Ref::Wmh(obj, None, None)) => Ok(Ref::Wmh(obj, version, spot)),
        Some(Ref::Foreign(kind, id, None, None)) => Ok(Ref::Foreign(kind, id, version, spot)),
        Some(Ref::Git { repo, commit, .. }) => Ok(Ref::Git {
            repo,
            commit,
            path: text("path_text")?,
            spot,
        }),
        _ => Err(broken()),
    }
}

/// 使っている対象と、その版
fn used(row: &Row) -> Result<(Obj, Option<Ver>), StoreError> {
    let obj = Obj {
        kind: named(row, "kind", Kind::from_name)?,
        id: ulid(row, "id")?,
    };
    let version: Option<u64> = row.get("version")?;
    Ok((obj, version.and_then(Ver::new)))
}

impl View for DbView<'_> {
    type Error = StoreError;

    /// どの対象にも、作ったActorがいる
    fn is_empty(&self) -> Result<bool, StoreError> {
        let sql = "SELECT NOT EXISTS (SELECT 1 FROM actors)";
        Ok(self.0.query_row(sql, [], |row| row.get(0))?)
    }

    fn object(&self, obj: Obj) -> Result<Option<Object>, StoreError> {
        let id = obj.id.to_string();
        match obj.kind {
            Kind::Actor => self.one(
                "SELECT * FROM actors LEFT JOIN acts ON op_id = made_op WHERE id = ?1",
                id,
                |row| {
                    Ok(Object::Actor(Actor {
                        id: ActorId(obj.id),
                        kind: named(row, "kind", ActorKind::from_name)?,
                        made: act(row)?,
                        now: ActorNow {
                            name: TextId(ulid(row, "name")?),
                            admin: row.get("admin")?,
                            state: named(row, "state", Life::from_name)?,
                            rev: Rev(row.get("rev")?),
                        },
                    }))
                },
            ),
            Kind::Project => self.one(
                "SELECT * FROM projects LEFT JOIN acts ON op_id = made_op WHERE id = ?1",
                id,
                |row| {
                    Ok(Object::Project(Project {
                        id: ProjectId(obj.id),
                        made: act(row)?,
                        now: ProjectNow {
                            title: TextId(ulid(row, "title")?),
                            summary: optional_ulid(row, "summary")?.map(TextId),
                            parent: optional_ulid(row, "parent")?.map(ProjectId),
                            state: named(row, "state", Life::from_name)?,
                            rev: Rev(row.get("rev")?),
                            audience: audience(row)?.ok_or_else(broken)?,
                        },
                    }))
                },
            ),
            Kind::Goal => self.goal(GoalId(obj.id)),
            Kind::Task => self.task(TaskId(obj.id)),
            Kind::Doc => self.doc(DocId(obj.id)),
            Kind::Run => self.run(RunId(obj.id)),
            Kind::Report => self.report(ReportId(obj.id)),
            Kind::Artifact => self.artifact(ArtifactId(obj.id)),
            Kind::Question => self.question(QuestionId(obj.id)),
        }
    }

    fn admins(&self) -> Result<Vec<ActorId>, StoreError> {
        self.all(
            "SELECT id FROM actors WHERE admin = 1 ORDER BY id",
            [],
            |row| Ok(ActorId(ulid(row, "id")?)),
        )
    }

    fn same_text(&self, id: TextId, body: &str) -> Result<bool, StoreError> {
        let sql = "SELECT body = ?2 FROM texts WHERE id = ?1";
        let same = self
            .0
            .query_row(sql, (id.0.to_string(), body), |row| row.get(0));
        Ok(same.optional()?.unwrap_or(false))
    }

    fn text_audience(&self, id: TextId) -> Result<TextAudience, StoreError> {
        let sql = "SELECT ai, external FROM texts WHERE id = ?1";
        Ok(match self.one(sql, id.0.to_string(), audience)? {
            None => TextAudience::Missing,
            Some(None) => TextAudience::Follows,
            Some(Some(own)) => TextAudience::Own(own),
        })
    }

    fn derived(&self, of: Obj) -> Result<Vec<Obj>, StoreError> {
        self.all(
            "SELECT DISTINCT from_kind, from_id FROM refs
             WHERE target = ?1 AND role IN ('derived_from', 'made_from') AND ended_op IS NULL
             UNION
             SELECT 'report', id FROM reports WHERE ?2 = 'task' AND task = ?3
             UNION
             SELECT 'report', id FROM reports WHERE ?2 = 'report' AND corrects = ?3
             UNION
             SELECT 'artifact', artifact FROM reports JOIN run_artifacts ON report = id
             JOIN artifact_versions USING (artifact, version)
             WHERE ?2 = 'report' AND id = ?3 AND made_by = run AND made_op = op_id",
            (of.to_string(), of.kind.name(), of.id.to_string()),
            |row| {
                Ok(Obj {
                    kind: named(row, "from_kind", Kind::from_name)?,
                    id: ulid(row, "from_id")?,
                })
            },
        )
    }

    fn sources(&self, of: Obj) -> Result<Vec<Source>, StoreError> {
        let all = self.all(
            "SELECT * FROM refs WHERE from_kind = ?1 AND from_id = ?2
             AND role IN ('derived_from', 'made_from') AND ended_op IS NULL",
            (of.kind.name(), of.id.to_string()),
            |row| Ok((named(row, "role", Role::from_name)?, target(row)?)),
        )?;
        let outside = |(role, to): &&(Role, Ref<TextId>)| {
            *role == Role::DerivedFrom && !matches!(to, Ref::Wmh(..))
        };
        let outside = all.iter().filter(outside).map(|_| Source::Outside);
        let with = match self.object(of)? {
            Some(Object::Report(own)) => {
                let old = own.corrects.map(Obj::from);
                old.into_iter().chain([own.task.into()]).collect()
            }
            Some(Object::Artifact(own)) => self.registered_with(own.id)?,
            _ => Vec::new(),
        };
        // 同じ対象を何度挙げても、元としては一つ
        let inside: BTreeSet<Obj> = all
            .iter()
            .filter_map(|(_, to)| match to {
                Ref::Wmh(obj, ..) => Some(*obj),
                _ => None,
            })
            .chain(with)
            .collect();
        Ok(inside.into_iter().map(Source::Wmh).chain(outside).collect())
    }

    fn linked(&self, of: Obj) -> Result<Vec<Obj>, StoreError> {
        let sql = match of.kind {
            Kind::Project => {
                "SELECT obj_kind AS kind, obj_id AS id FROM project_links WHERE project = ?1"
            }
            Kind::Goal => {
                "SELECT 'task' AS kind, task AS id FROM task_goals WHERE goal = ?1
                 UNION ALL
                 SELECT 'question', question FROM question_links
                 WHERE on_kind = 'goal' AND on_id = ?1"
            }
            Kind::Task => {
                "SELECT 'task' AS kind, id FROM tasks WHERE parent = ?1
                 UNION ALL
                 SELECT 'question', question FROM question_links
                 WHERE on_kind = 'task' AND on_id = ?1"
            }
            _ => return Ok(Vec::new()),
        };
        self.all(sql, [of.id.to_string()], |row| {
            Ok(Obj {
                kind: named(row, "kind", Kind::from_name)?,
                id: ulid(row, "id")?,
            })
        })
    }

    fn projects(&self, of: Obj) -> Result<Vec<ProjectId>, StoreError> {
        self.all(
            "SELECT project FROM project_links WHERE obj_kind = ?1 AND obj_id = ?2 ORDER BY project",
            (of.kind.name(), of.id.to_string()),
            |row| Ok(ProjectId(ulid(row, "project")?)),
        )
    }

    fn tasks_of(&self, artifact: ArtifactId) -> Result<Vec<TaskId>, StoreError> {
        self.all(
            "SELECT DISTINCT task FROM artifact_versions JOIN runs ON id = made_by
             WHERE artifact = ?1 ORDER BY task",
            [artifact.0.to_string()],
            |row| Ok(TaskId(ulid(row, "task")?)),
        )
    }

    fn task_def(&self, task: TaskId, version: Ver) -> Result<Option<TaskDef>, StoreError> {
        self.task_definition(task, Some(version))
    }

    fn goal_def(&self, goal: GoalId, version: Ver) -> Result<Option<GoalDef>, StoreError> {
        self.goal_definition(goal, Some(version))
    }

    fn question_def(
        &self,
        question: QuestionId,
        version: Ver,
    ) -> Result<Option<QuestionDef>, StoreError> {
        self.question_definition(question, version)
    }

    fn asked_on(&self, question: QuestionId) -> Result<Vec<Node>, StoreError> {
        let all = self.linked_to(question)?.into_iter();
        let nodes = all.map(|on| match on.kind {
            Kind::Goal => Ok(Node::Goal(GoalId(on.id))),
            Kind::Task => Ok(Node::Task(TaskId(on.id))),
            _ => Err(broken()),
        });
        nodes.collect()
    }

    fn conclusion(
        &self,
        question: QuestionId,
        version: Ver,
    ) -> Result<Option<Conclusion>, StoreError> {
        DbView::conclusion(self, question, version)
    }

    fn group(&self, id: GroupId) -> Result<Option<(TextId, Vec<QuestionId>)>, StoreError> {
        DbView::group(self, id)
    }

    fn criterion(
        &self,
        id: CriterionId,
        revision: u32,
    ) -> Result<Option<(TextId, Vec<GoalId>)>, StoreError> {
        let own = || (id.0.to_string(), revision);
        let sql = "SELECT text FROM criteria WHERE id = ?1 AND revision = ?2";
        let text = self.all(sql, own(), |row| Ok(TextId(ulid(row, "text")?)))?;
        let sql = "SELECT child FROM goal_requirements
             WHERE criterion = ?1 AND revision = ?2 ORDER BY no";
        let children = self.all(sql, own(), |row| Ok(GoalId(ulid(row, "child")?)))?;
        Ok(text.into_iter().next().map(|text| (text, children)))
    }

    fn assessment(
        &self,
        criterion: CriterionId,
        revision: u32,
    ) -> Result<Option<Assessment>, StoreError> {
        DbView::assessment(self, criterion, revision)
    }

    fn achievement(&self, goal: GoalId) -> Result<Option<AchievementId>, StoreError> {
        DbView::achievement(self, goal)
    }

    fn is_lost(&self, of: Obj, version: Option<Ver>) -> Result<bool, StoreError> {
        DbView::is_lost(self, of, version)
    }

    fn is_erased(&self, id: TextId) -> Result<bool, StoreError> {
        let sql = "SELECT EXISTS (SELECT 1 FROM texts WHERE id = ?1 AND erasures > 0)";
        let own = [id.0.to_string()];
        Ok(self.0.query_row(sql, own, |row| row.get(0))?)
    }

    fn artifact_version(
        &self,
        artifact: ArtifactId,
        version: Ver,
    ) -> Result<Option<ArtifactVersion>, StoreError> {
        DbView::artifact_version(self, artifact, version)
    }

    fn is_accepted(&self, artifact: ArtifactId, version: Ver) -> Result<bool, StoreError> {
        let sql = "SELECT EXISTS (SELECT 1 FROM run_artifacts listed
                                  JOIN reports ON reports.id = listed.report
                                  JOIN acceptances own
                                    ON own.task = reports.task AND own.report = reports.id
                                  WHERE artifact = ?1 AND version = ?2 AND ended_op IS NULL)";
        let own = (artifact.0.to_string(), version.number());
        Ok(self.0.query_row(sql, own, |row| row.get(0))?)
    }

    fn doc_body(&self, doc: DocId, version: Ver) -> Result<Option<TextId>, StoreError> {
        let sql = "SELECT body FROM document_versions WHERE doc = ?1 AND version = ?2";
        let own = (doc.0.to_string(), version.number());
        let found = self.all(sql, own, |row| Ok(TextId(ulid(row, "body")?)))?;
        Ok(found.into_iter().next())
    }

    fn citing(&self, doc: DocId) -> Result<Vec<(Obj, Option<Ver>)>, StoreError> {
        let sql = "SELECT 'question' AS kind, own.id AS id, own.version AS version
             FROM refs JOIN question_targets used
               ON used.question = refs.from_id AND used.ref = refs.id
             JOIN questions own ON own.id = used.question AND own.version = used.version
             WHERE target = ?1 AND own.state IN ('open', 'deferred')
             UNION
             SELECT 'task', own.id, own.version
             FROM refs JOIN task_inputs used ON used.ref = refs.id
             JOIN tasks own ON own.id = used.task
             WHERE target = ?1 AND own.state NOT IN ('done', 'cancelled') AND used.version = (
                 SELECT CASE min(version) WHEN 0 THEN 0 ELSE own.version END
                 FROM task_versions WHERE task = own.id)
             UNION
             SELECT 'goal', own.id, own.version
             FROM refs JOIN assessment_evidence used ON used.ref = refs.id
             JOIN goals own ON own.id = used.goal
             JOIN goal_version_criteria now
               ON now.goal = own.id AND now.version = own.version
             WHERE target = ?1 AND own.state = 'active' AND used.assessment = (
                 SELECT CASE result WHEN 'met' THEN id END FROM assessments last
                 WHERE last.criterion = now.criterion AND last.revision = now.revision
                 ORDER BY seq DESC LIMIT 1)";
        self.all(sql, [Obj::from(doc).to_string()], used)
    }

    fn related(&self, of: Obj, role: Role) -> Result<Vec<RefId>, StoreError> {
        let sql = "SELECT id FROM refs WHERE from_kind = ?1 AND from_id = ?2 AND role = ?3
                   AND ended_op IS NULL ORDER BY id";
        let own = (of.kind.name(), of.id.to_string(), role.name());
        self.all(sql, own, |row| Ok(RefId(ulid(row, "id")?)))
    }

    fn beside(&self, of: Obj) -> Result<Vec<TextId>, StoreError> {
        let sql = "WITH told AS (
                     SELECT reason, source FROM events LEFT JOIN acts USING (op_id)
                     WHERE obj_kind = ?1 AND obj_id = ?2
                   ), origin AS (SELECT * FROM refs WHERE id IN (SELECT source FROM told))
                   SELECT id FROM texts WHERE id IN (
                     SELECT id FROM texts WHERE of_kind = ?1 AND of_id = ?2
                     UNION SELECT reason FROM told
                     UNION SELECT path_text FROM origin
                     UNION SELECT spot_text FROM origin
                     UNION SELECT whole_text FROM origin
                   ) ORDER BY id";
        self.all(sql, (of.kind.name(), of.id.to_string()), |row| {
            Ok(TextId(ulid(row, "id")?))
        })
    }

    fn written(&self, id: TextId) -> Result<Option<(Obj, Field)>, StoreError> {
        let sql = "SELECT of_kind, of_id, field FROM texts WHERE id = ?1";
        self.one(sql, id.0.to_string(), |row| {
            let of = Obj {
                kind: named(row, "of_kind", Kind::from_name)?,
                id: ulid(row, "of_id")?,
            };
            Ok((of, named(row, "field", Field::from_name)?))
        })
    }

    fn needed(&self, id: TextId, needs: Needs) -> Result<Vec<Obj>, StoreError> {
        // 文章を指す列には索引がないので、書いた対象から絞る
        let own = "(SELECT of_id FROM texts WHERE id = ?1)";
        let sql = match needs {
            Needs::Target => format!(
                "SELECT * FROM refs WHERE from_id = {own} AND role <> 'source'
                 AND from_kind = (SELECT of_kind FROM texts WHERE id = ?1)
                 AND ?1 IN (path_text, spot_text, whole_text)"
            ),
            Needs::Integrated => format!(
                "SELECT refs.* FROM integrations own JOIN refs ON refs.id = own.integrated
                 WHERE own.artifact = {own} AND own.into_text = ?1"
            ),
            Needs::Question => {
                let sql = format!(
                    "SELECT question FROM task_waits
                     WHERE task = {own} AND text = ?1 AND question IS NOT NULL"
                );
                let read = |row: &Row| Ok(QuestionId(ulid(row, "question")?).into());
                return self.all(&sql, [id.0.to_string()], read);
            }
            Needs::Nothing | Needs::Group => return Err(broken()),
        };
        let all = self.all(&sql, [id.0.to_string()], target)?;
        let objs = all.into_iter().filter_map(|to| match to {
            Ref::Wmh(obj, ..) => Some(obj),
            _ => None,
        });
        Ok(objs.collect())
    }

    fn removed(&self, id: RefId) -> Result<Option<(Role, Ref<TextId>)>, StoreError> {
        let sql = "SELECT * FROM refs WHERE id = ?1 AND ended_op IS NOT NULL";
        self.one(sql, id.0.to_string(), |row| {
            Ok((named(row, "role", Role::from_name)?, target(row)?))
        })
    }

    fn has_version(&self, of: Obj, version: Ver) -> Result<bool, StoreError> {
        let sql = match of.kind {
            Kind::Goal => {
                "SELECT EXISTS (SELECT 1 FROM goal_versions WHERE goal = ?1 AND version = ?2)"
            }
            Kind::Task => {
                "SELECT EXISTS (SELECT 1 FROM task_versions WHERE task = ?1 AND version = ?2)"
            }
            Kind::Doc => {
                "SELECT EXISTS (SELECT 1 FROM document_versions WHERE doc = ?1 AND version = ?2)"
            }
            Kind::Artifact => {
                "SELECT EXISTS (SELECT 1 FROM artifact_versions
                                WHERE artifact = ?1 AND version = ?2)"
            }
            Kind::Question => {
                "SELECT EXISTS (SELECT 1 FROM question_versions
                                WHERE question = ?1 AND version = ?2)"
            }
            Kind::Project | Kind::Actor | Kind::Run | Kind::Report => return Ok(false),
        };
        let own = (of.id.to_string(), version.number());
        Ok(self.0.query_row(sql, own, |row| row.get(0))?)
    }

    fn reference(&self, id: RefId) -> Result<Option<Ref<TextId>>, StoreError> {
        Ok(DbView::reference(self, id)?.map(|(_, _, to)| to))
    }

    fn dependencies(&self, task: TaskId) -> Result<Vec<(TaskId, Option<TextId>)>, StoreError> {
        self.all(
            "SELECT on_task, into_text FROM task_dependencies WHERE task = ?1 ORDER BY on_task",
            [task.0.to_string()],
            |row| Ok((TaskId(ulid(row, "on_task")?), text_id(row, "into_text")?)),
        )
    }

    fn waits(&self, task: TaskId) -> Result<Vec<Wait>, StoreError> {
        self.all(
            "SELECT * FROM task_waits LEFT JOIN acts USING (op_id)
             WHERE task = ?1 AND ended_op IS NULL ORDER BY id",
            [task.0.to_string()],
            |row| {
                Ok(Wait {
                    id: WaitId(ulid(row, "id")?),
                    task,
                    on: optional_ulid(row, "question")?.map(QuestionId),
                    text: text_id(row, "text")?,
                    blocks: row.get("blocks")?,
                    act: act(row)?,
                })
            },
        )
    }

    fn same_words(&self, one: TextId, other: TextId) -> Result<bool, StoreError> {
        let sql = "SELECT coalesce((SELECT body FROM texts WHERE id = ?1)
                                 = (SELECT body FROM texts WHERE id = ?2), 0)";
        let own = (one.0.to_string(), other.0.to_string());
        Ok(self.0.query_row(sql, own, |row| row.get(0))?)
    }

    fn accepted(&self, task: TaskId) -> Result<Option<Acceptance>, StoreError> {
        let sql = "SELECT * FROM acceptances LEFT JOIN acts USING (op_id)
                   WHERE task = ?1 AND ended_op IS NULL";
        self.one(sql, task.0.to_string(), |row| {
            let report = ReportId(ulid(row, "report")?);
            Ok(Acceptance {
                id: AcceptanceId(ulid(row, "id")?),
                task,
                task_version: number(row, "task_version")?,
                report,
                // 受け入れるのは、報告に挙げた版のすべて
                artifacts: self.listed(report)?,
                meets_current: row.get("meets_current")?,
                own_result: row.get("own_result")?,
                by_entrusted: row.get("by_entrusted")?,
                note: text_id(row, "note")?,
                act: act(row)?,
            })
        })
    }

    fn integrated_into(&self, of: ArtifactId, version: Ver) -> Result<Vec<TextId>, StoreError> {
        self.all(
            "SELECT into_text FROM integrations WHERE artifact = ?1 AND version = ?2 ORDER BY seq",
            (of.0.to_string(), version.number()),
            |row| Ok(TextId(ulid(row, "into_text")?)),
        )
    }

    /// 操作の順は、`acts` の番号で比べる
    fn used_corrected(&self, task: TaskId, on: TaskId) -> Result<bool, StoreError> {
        let sql = "SELECT EXISTS (
            SELECT 1 FROM acceptances own
            JOIN acts began ON began.op_id = own.op_id
            JOIN acts ended ON ended.op_id = own.ended_op
            JOIN (SELECT max(seq) AS seq FROM runs JOIN acts ON op_id = made_op
                  WHERE task = ?1) used
              ON began.seq < used.seq AND used.seq < ended.seq
            WHERE own.task = ?2)";
        let own = (task.0.to_string(), on.0.to_string());
        Ok(self.0.query_row(sql, own, |row| row.get(0))?)
    }

    fn users(&self, of: AcceptanceId) -> Result<Vec<(Obj, Option<Ver>)>, StoreError> {
        let sql = "SELECT 'task' AS kind, used.task AS id, NULL AS version
             FROM acceptances own JOIN acts USING (op_id)
             JOIN task_dependencies used ON on_task = own.task
             WHERE own.id = ?1 AND own.ended_op IS NULL AND EXISTS (
                 SELECT 1 FROM runs JOIN acts began ON began.op_id = made_op
                 WHERE runs.task = used.task AND began.seq > acts.seq)
             UNION
             SELECT 'goal', goals.id, goals.version
             FROM acceptances own JOIN assessment_evidence used ON used.acceptance = own.id
             JOIN goals ON goals.id = used.goal
             JOIN goal_version_criteria now
               ON now.goal = goals.id AND now.version = coalesce(goals.version, 0)
             WHERE own.id = ?1 AND own.ended_op IS NULL AND used.assessment = (
                 SELECT CASE result WHEN 'met' THEN id END FROM assessments last
                 WHERE last.criterion = now.criterion AND last.revision = now.revision
                 ORDER BY seq DESC LIMIT 1)
             ORDER BY kind DESC, id";
        self.all(sql, [of.0.to_string()], used)
    }

    fn running(&self, task: TaskId) -> Result<Option<RunId>, StoreError> {
        let sql = "SELECT id FROM runs WHERE task = ?1 AND state = 'running'";
        self.one(sql, task.0.to_string(), |row| Ok(RunId(ulid(row, "id")?)))
    }

    fn turns(&self, of: Obj) -> Result<Vec<Turned>, StoreError> {
        let sql = "SELECT * FROM events WHERE obj_kind = ?1 AND obj_id = ?2
                   AND to_value GLOB 'state:*' ORDER BY seq";
        let state = |row: &Row, value| match read_event_value(row, of.kind, value, "to_text")? {
            Some(Value::State(own)) => Ok(Some(own)),
            None => Ok(None),
            Some(_) => Err(broken()),
        };
        self.all(sql, (of.kind.name(), of.id.to_string()), |row| {
            let version: Option<u64> = row.get("version")?;
            Ok(Turned {
                op: OpId(ulid(row, "op_id")?),
                from: state(row, "from_value")?,
                to: state(row, "to_value")?.ok_or_else(broken)?,
                version: version.and_then(Ver::new),
            })
        })
    }

    fn told(&self, of: Obj, op: OpId) -> Result<Vec<Event>, StoreError> {
        let sql = "SELECT * FROM events WHERE obj_kind = ?1 AND obj_id = ?2 AND op_id = ?3
                   ORDER BY seq";
        let own = (of.kind.name(), of.id.to_string(), op.0.to_string());
        self.all(sql, own, event)
    }

    fn since(&self, of: Obj, op: OpId) -> Result<Vec<Event>, StoreError> {
        let sql = "SELECT * FROM events WHERE obj_kind = ?1 AND obj_id = ?2
                   AND seq > (SELECT max(seq) FROM events WHERE op_id = ?3) ORDER BY seq";
        let own = (of.kind.name(), of.id.to_string(), op.0.to_string());
        self.all(sql, own, event)
    }

    fn answers(&self, question: QuestionId) -> Result<Vec<Answer>, StoreError> {
        DbView::answers(self, question)
    }

    fn proxy(&self, id: ProxyId) -> Result<Option<(Proxy, Option<Reviewed>)>, StoreError> {
        let sql = "SELECT * FROM proxy_reviews LEFT JOIN acts USING (op_id) WHERE id = ?1";
        self.one(sql, id.0.to_string(), |row| {
            let result: Option<String> = row.get("result")?;
            let read = |own: String| Reviewed::from_name(&own).ok_or_else(broken);
            Ok((proxy(row)?, result.map(read).transpose()?))
        })
    }

    fn unreviewed(&self, judge: ActorId) -> Result<Vec<Proxy>, StoreError> {
        let sql = "SELECT * FROM proxy_reviews LEFT JOIN acts USING (op_id)
                   WHERE decided_by = ?1 AND ended_op IS NULL ORDER BY seq, id";
        self.all(sql, [judge.0.to_string()], proxy)
    }

    fn grants(&self, on: Node) -> Result<Vec<Grant>, StoreError> {
        let on = Obj::from(on);
        self.all(
            "SELECT * FROM grants LEFT JOIN acts USING (op_id)
             WHERE on_kind = ?1 AND on_id = ?2 AND ended_op IS NULL ORDER BY id",
            (on.kind.name(), on.id.to_string()),
            grant,
        )
    }

    fn permits(&self, task: TaskId) -> Result<Vec<Permit>, StoreError> {
        self.all(
            "SELECT * FROM own_result_permits LEFT JOIN acts USING (op_id)
             WHERE task = ?1 AND ended_op IS NULL ORDER BY id",
            [task.0.to_string()],
            permit,
        )
    }

    fn handed(&self, id: Ulid) -> Result<Option<(Handed, bool)>, StoreError> {
        let live =
            |row: &Row| Ok::<_, StoreError>(row.get::<_, Option<String>>("ended_op")?.is_none());
        let sql = "SELECT * FROM grants LEFT JOIN acts USING (op_id) WHERE id = ?1";
        let own = self.one(sql, id.to_string(), |row| {
            Ok((Handed::Grant(grant(row)?), live(row)?))
        })?;
        let sql = "SELECT * FROM own_result_permits LEFT JOIN acts USING (op_id) WHERE id = ?1";
        let other = self.one(sql, id.to_string(), |row| {
            Ok((Handed::Permit(permit(row)?), live(row)?))
        })?;
        match (own, other) {
            (Some(_), Some(_)) => Err(broken()),
            (own, other) => Ok(own.or(other)),
        }
    }

    fn entrusted(&self, by: ActorId) -> Result<Vec<ActorId>, StoreError> {
        self.all(
            "SELECT to_actor FROM entrustments WHERE from_actor = ?1 ORDER BY seq",
            [by.0.to_string()],
            |row| Ok(ActorId(ulid(row, "to_actor")?)),
        )
    }

    fn above(&self, of: Node) -> Result<Vec<Node>, StoreError> {
        let sql = match of {
            Node::Doc(_) => return Ok(Vec::new()),
            Node::Task(_) => {
                "SELECT 'goal' AS kind, goal AS id FROM task_goals WHERE task = ?1
                 UNION ALL
                 SELECT 'task', parent FROM tasks WHERE id = ?1 AND parent IS NOT NULL"
            }
            Node::Goal(_) => {
                "SELECT DISTINCT 'goal' AS kind, goals.id FROM goal_requirements needs
                 JOIN goals ON goals.id = needs.goal
                 JOIN goal_version_criteria own
                   ON own.goal = goals.id AND own.version = coalesce(goals.version, 0)
                   AND own.criterion = needs.criterion AND own.revision = needs.revision
                 WHERE child = ?1"
            }
        };
        self.all(sql, [Obj::from(of).id.to_string()], |row| {
            node(row, "kind", "id")
        })
    }

    fn below(&self, of: Node) -> Result<Vec<Node>, StoreError> {
        let sql = match of {
            Node::Doc(_) => return Ok(Vec::new()),
            Node::Task(_) => "SELECT 'task' AS kind, id FROM tasks WHERE parent = ?1",
            Node::Goal(_) => {
                "SELECT 'task' AS kind, task AS id FROM task_goals WHERE goal = ?1
                 UNION ALL
                 SELECT DISTINCT 'goal', child FROM goals
                 JOIN goal_version_criteria own
                   ON own.goal = goals.id AND own.version = coalesce(goals.version, 0)
                 JOIN goal_requirements USING (criterion, revision)
                 WHERE goals.id = ?1"
            }
        };
        self.all(sql, [Obj::from(of).id.to_string()], |row| {
            node(row, "kind", "id")
        })
    }
}

pub(crate) fn act(row: &Row) -> Result<Act, StoreError> {
    let at: i64 = row.get("at")?;
    Ok(Act {
        by: ActorId(ulid(row, "by_actor")?),
        decided_by: ActorId(ulid(row, "decided_by")?),
        channel: named(row, "channel", Channel::from_name)?,
        source: optional_ulid(row, "source")?.map(RefId),
        at: Time(at.try_into().map_err(|_| broken())?),
        op: OpId(ulid(row, "op_id")?),
    })
}
