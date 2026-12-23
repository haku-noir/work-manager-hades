//! DBの上の、今の状態の読み出し。

use rusqlite::{Connection, OptionalExtension, Row};
use wmh_rules::change::{Field, NewText};
use wmh_rules::ids::*;
use wmh_rules::refs::{Kind, Obj, Ref, Spot, Unit};
use wmh_rules::rows::*;
use wmh_rules::{TextAudience, View};

use crate::StoreError;
use crate::codec::{audience, broken, named, optional_ulid, ulid};

/// 一つの時点の、DBの内容。表のまだない種類の対象は、ないものとして返す
pub struct DbView<'a>(pub(crate) &'a Connection);

impl DbView<'_> {
    /// 高々1行を読む
    fn one<T>(
        &self,
        sql: &str,
        id: String,
        read: impl FnOnce(&Row) -> Result<T, StoreError>,
    ) -> Result<Option<T>, StoreError> {
        let mut query = self.0.prepare(sql)?;
        let mut rows = query.query([id])?;
        rows.next()?.map(read).transpose()
    }

    pub(crate) fn all<T>(
        &self,
        sql: &str,
        parameters: impl rusqlite::Params,
        read: impl FnMut(&Row) -> Result<T, StoreError>,
    ) -> Result<Vec<T>, StoreError> {
        let mut query = self.0.prepare(sql)?;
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

    /// `refs` の1行。どの対象が、どの役割で、何を指すか。文章は [`DbView::text`] で読む
    pub fn reference(&self, id: RefId) -> Result<Option<(Obj, Role, Ref<TextId>)>, StoreError> {
        let sql = "SELECT * FROM refs WHERE id = ?1";
        self.one(sql, id.0.to_string(), |row| {
            let from = Obj {
                kind: named(row, "from_kind", Kind::from_name)?,
                id: ulid(row, "from_id")?,
            };
            Ok((from, named(row, "role", Role::from_name)?, target(row)?))
        })
    }
}

fn target(row: &Row) -> Result<Ref<TextId>, StoreError> {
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
    let number: Option<u32> = row.get("version")?;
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

impl View for DbView<'_> {
    type Error = StoreError;

    fn is_empty(&self) -> Result<bool, StoreError> {
        let sql =
            "SELECT NOT EXISTS (SELECT 1 FROM actors) AND NOT EXISTS (SELECT 1 FROM projects)";
        Ok(self.0.query_row(sql, [], |row| row.get(0))?)
    }

    fn object(&self, obj: Obj) -> Result<Option<Object>, StoreError> {
        let id = obj.id.to_string();
        match obj.kind {
            Kind::Actor => self.one(
                "SELECT * FROM actors JOIN acts ON op_id = made_op WHERE id = ?1",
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
                "SELECT * FROM projects JOIN acts ON op_id = made_op WHERE id = ?1",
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
            _ => Ok(None),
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
             WHERE target = ?1 AND role IN ('derived_from', 'made_from')",
            [of.to_string()],
            |row| {
                Ok(Obj {
                    kind: named(row, "from_kind", Kind::from_name)?,
                    id: ulid(row, "from_id")?,
                })
            },
        )
    }

    // 権利と、権利を任せられる対象は、まだ保存できない。どれも一つもない

    fn grants(&self, _: Node) -> Result<Vec<Grant>, StoreError> {
        Ok(Vec::new())
    }

    fn permits(&self, _: TaskId) -> Result<Vec<Permit>, StoreError> {
        Ok(Vec::new())
    }

    fn handed(&self, _: Ulid) -> Result<Option<(Handed, bool)>, StoreError> {
        Ok(None)
    }

    fn entrusted(&self, _: ActorId) -> Result<Vec<ActorId>, StoreError> {
        Ok(Vec::new())
    }

    fn above(&self, _: Node) -> Result<Vec<Node>, StoreError> {
        Ok(Vec::new())
    }

    fn below(&self, _: Node) -> Result<Vec<Node>, StoreError> {
        Ok(Vec::new())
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
