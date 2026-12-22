//! 一つの操作の結果を、DBに当てる。確定は、呼んだ側が行う。

use std::collections::BTreeSet;

use rusqlite::{Transaction, params};
use wmh_rules::change::{Change, Event, NewText, Outcome};
use wmh_rules::ids::{RefId, TextId, Ulid};
use wmh_rules::refs::{Kind, Obj, Ref, Spot};
use wmh_rules::rows::{Act, Fixed, Object, Proxy, Role, Row};

use crate::codec::{ai_text, event_value, number, reply_text};
use crate::{Key, Reply, StoreError};

/// 返事と、変更のすべてを書く。一つでも当てられなければ、呼んだ側が全部を取り消す
pub(crate) fn apply(tx: &Transaction, key: &Key, outcome: &Outcome) -> Result<Reply, StoreError> {
    let act = &outcome.act;
    if act.op != key.op {
        return Err(internal("違う操作IDの結果"));
    }
    let reply = Reply {
        items: outcome.items.clone(),
        withheld: outcome.withheld,
        grant: outcome.grant,
        warnings: outcome.warnings.clone(),
    };
    let op = act.op.0.to_string();
    tx.execute(
        "INSERT INTO requests(op_id, digest, reply) VALUES (?1, ?2, ?3)",
        params![op, key.digest, reply_text(&reply)],
    )?;
    if outcome.changes.is_empty() {
        return Ok(reply);
    }
    tx.execute(
        "INSERT INTO acts(op_id, by_actor, decided_by, channel, source, at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            op,
            act.by.0.to_string(),
            act.decided_by.0.to_string(),
            act.channel.name(),
            act.source.map(|id| id.0.to_string()),
            number(act.at.0)?,
        ],
    )?;
    let mut writer = Writer {
        tx,
        act,
        op,
        pointed: BTreeSet::new(),
    };
    for change in &outcome.changes {
        #[cfg(test)]
        crate::stop::each("change:part");
        writer.change(change)?;
    }
    for obj in &writer.pointed {
        if !exists(tx, *obj)? {
            return Err(internal("指す先の対象がない"));
        }
    }
    Ok(reply)
}

fn internal(why: &str) -> StoreError {
    StoreError::Internal(why.into())
}

fn exists(tx: &Transaction, obj: Obj) -> Result<bool, StoreError> {
    let sql = match obj.kind {
        Kind::Actor => "SELECT EXISTS (SELECT 1 FROM actors WHERE id = ?1)",
        Kind::Project => "SELECT EXISTS (SELECT 1 FROM projects WHERE id = ?1)",
        _ => return Ok(false),
    };
    Ok(tx.query_row(sql, [obj.id.to_string()], |row| row.get(0))?)
}

struct Writer<'a> {
    tx: &'a Transaction<'a>,
    act: &'a Act,
    op: String,
    /// 種類とIDで指した対象。全部を当ててから、あるかを確かめる
    pointed: BTreeSet<Obj>,
}

impl Writer<'_> {
    fn change(&mut self, change: &Change) -> Result<(), StoreError> {
        match change {
            Change::Text(text) => self.text(text),
            Change::Make(object) => self.make(object),
            Change::Put(row) => self.put(row),
            Change::Add(Fixed::Ref { id, from, role, to }) => self.refer(*id, *from, *role, to),
            Change::Add(Fixed::Proxy(proxy)) => self.proxy(proxy),
            Change::Event(event) => self.event(event),
            Change::Add(_) | Change::End(_) | Change::Link(_) | Change::Unlink(_) => {
                Err(internal("まだ保存できない変更"))
            }
        }
    }

    /// 1行を書く。書けた行が1行でなければ、続けない
    fn write(&self, sql: &str, parameters: impl rusqlite::Params) -> Result<(), StoreError> {
        match self.tx.prepare(sql)?.execute(parameters)? {
            1 => Ok(()),
            _ => Err(internal("置き換える行がないか、更新番号が続いていない")),
        }
    }

    /// 行が持つ `Act` は、操作のものと同じ。`acts` の1行を、操作IDで指す
    fn same_act(&self, act: &Act) -> Result<(), StoreError> {
        match act == self.act {
            true => Ok(()),
            false => Err(internal("一つの操作に、違う記録がある")),
        }
    }

    fn text(&mut self, text: &NewText) -> Result<(), StoreError> {
        self.pointed.insert(text.of);
        let own = text.audience.as_ref();
        self.write(
            "INSERT INTO texts(id, of_kind, of_id, field, body, ai, external, op_id)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                text.id.0.to_string(),
                text.of.kind.name(),
                text.of.id.to_string(),
                text.field.name(),
                text.body,
                own.map(|own| ai_text(&own.ai)).transpose()?,
                own.map(|own| own.external.name()),
                self.op,
            ],
        )
    }

    fn make(&mut self, object: &Object) -> Result<(), StoreError> {
        match object {
            Object::Actor(own) => {
                self.same_act(&own.made)?;
                let now = &own.now;
                self.write(
                    "INSERT INTO actors(id, kind, name, admin, state, rev, made_op, updated_op)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7)",
                    params![
                        own.id.0.to_string(),
                        own.kind.name(),
                        now.name.0.to_string(),
                        now.admin,
                        now.state.name(),
                        now.rev.0,
                        self.op,
                    ],
                )
            }
            Object::Project(own) => {
                self.same_act(&own.made)?;
                let now = &own.now;
                self.write(
                    "INSERT INTO projects(id, title, summary, parent, state, rev, ai, external,
                                          made_op, updated_op)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?9)",
                    params![
                        own.id.0.to_string(),
                        now.title.0.to_string(),
                        optional(now.summary.map(|id| id.0)),
                        optional(now.parent.map(|id| id.0)),
                        now.state.name(),
                        now.rev.0,
                        ai_text(&now.audience.ai)?,
                        now.audience.external.name(),
                        self.op,
                    ],
                )
            }
            _ => Err(internal("まだ保存できない対象")),
        }
    }

    /// 更新番号は、一つの操作で1だけ増える。同じ操作の中の二度目は、同じ番号になる（WMH-11）
    fn put(&mut self, row: &Row) -> Result<(), StoreError> {
        match row {
            Row::Actor(id, now) => self.write(
                "UPDATE actors SET name = ?2, admin = ?3, state = ?4, rev = ?5, updated_op = ?6
                 WHERE id = ?1 AND (rev = ?5 - 1 OR (rev = ?5 AND updated_op = ?6))",
                params![
                    id.0.to_string(),
                    now.name.0.to_string(),
                    now.admin,
                    now.state.name(),
                    now.rev.0,
                    self.op,
                ],
            ),
            Row::Project(id, now) => self.write(
                "UPDATE projects SET title = ?2, summary = ?3, parent = ?4, state = ?5, rev = ?6,
                                     ai = ?7, external = ?8, updated_op = ?9
                 WHERE id = ?1 AND (rev = ?6 - 1 OR (rev = ?6 AND updated_op = ?9))",
                params![
                    id.0.to_string(),
                    now.title.0.to_string(),
                    optional(now.summary.map(|id| id.0)),
                    optional(now.parent.map(|id| id.0)),
                    now.state.name(),
                    now.rev.0,
                    ai_text(&now.audience.ai)?,
                    now.audience.external.name(),
                    self.op,
                ],
            ),
            _ => Err(internal("まだ保存できない対象")),
        }
    }

    fn refer(
        &mut self,
        id: RefId,
        from: Obj,
        role: Role,
        to: &Ref<TextId>,
    ) -> Result<(), StoreError> {
        self.pointed.insert(from);
        let (mut path, mut whole) = (None, None);
        let (target, version, spot) = match to {
            Ref::Wmh(obj, version, spot) => (Some(obj.to_string()), *version, spot.as_ref()),
            Ref::Foreign(kind, id, version, spot) => {
                let target = format!("{}/{id}", kind.name());
                (Some(target), *version, spot.as_ref())
            }
            Ref::Git {
                repo,
                commit,
                path: own,
                spot,
            } => {
                path = *own;
                let target = format!("git:{}@{}", repo.as_str(), commit.as_str());
                (Some(target), None, spot.as_ref())
            }
            Ref::Unknown(own) => {
                whole = Some(*own);
                (None, None, None)
            }
        };
        let (range, words) = match spot {
            Some(Spot::Range(unit, from, to)) => {
                (Some((unit.name(), number(*from)?, number(*to)?)), None)
            }
            Some(Spot::Text(own)) => (None, Some(*own)),
            None => (None, None),
        };
        let text = |id: Option<TextId>| optional(id.map(|id| id.0));
        self.write(
            "INSERT INTO refs(id, from_kind, from_id, role, target, version, unit, range_from,
                              range_to, path_text, spot_text, whole_text, op_id)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
            params![
                id.0.to_string(),
                from.kind.name(),
                from.id.to_string(),
                role.name(),
                target,
                version.map(|own| own.number()),
                range.map(|own| own.0),
                range.map(|own| own.1),
                range.map(|own| own.2),
                text(path),
                text(words),
                text(whole),
                self.op,
            ],
        )
    }

    fn event(&mut self, event: &Event) -> Result<(), StoreError> {
        self.pointed.insert(event.obj);
        let (from_value, from_text) = event_value(event.from.as_ref())?;
        let (to_value, to_text) = event_value(event.to.as_ref())?;
        self.write(
            "INSERT INTO events(kind, obj_kind, obj_id, version, field, from_value, to_value,
                                from_text, to_text, reason, op_id)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            params![
                event.kind.name(),
                event.obj.kind.name(),
                event.obj.id.to_string(),
                event.version.map(|own| own.number()),
                event.field.map(|own| own.name()),
                from_value,
                to_value,
                from_text,
                to_text,
                optional(event.reason.map(|id| id.0)),
                self.op,
            ],
        )
    }

    fn proxy(&mut self, proxy: &Proxy) -> Result<(), StoreError> {
        self.same_act(&proxy.act)?;
        self.pointed.insert(proxy.obj);
        self.write(
            "INSERT INTO proxy_reviews(id, decision, obj_kind, obj_id, version, record,
                                       own_result, op_id)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                proxy.id.0.to_string(),
                proxy.decision.name(),
                proxy.obj.kind.name(),
                proxy.obj.id.to_string(),
                proxy.version.map(|own| own.number()),
                optional(proxy.record),
                proxy.own_result,
                self.op,
            ],
        )
    }
}

fn optional(id: Option<Ulid>) -> Option<String> {
    id.map(|id| id.to_string())
}
