//! 一つの操作の結果を、DBに当てる。確定は、呼んだ側が行う。

use std::collections::{BTreeMap, BTreeSet};

use rusqlite::{Transaction, params};
use wmh_rules::View;
use wmh_rules::change::{Change, Event, Field, Item, NewText, Outcome, State, Value};
use wmh_rules::ids::{RefId, Rev, TextId, Ulid};
use wmh_rules::refs::{Obj, Ref, Spot};
use wmh_rules::rows::{Act, Fixed, Object, Proxy, Role, Row};

use crate::codec::{ai_text, event_value, number, read_reply, read_tagged, reply_text};
use crate::request::Key;
use crate::{DbView, Reply, StoreError};

/// 返事と、変更のすべてを書く。一つでも当てられなければ、呼んだ側が全部を取り消す
pub(crate) fn apply(tx: &Transaction, key: &Key, outcome: &Outcome) -> Result<Reply, StoreError> {
    let act = &outcome.act;
    if act.op != key.op {
        return Err(internal("違う操作IDの結果"));
    }
    let reply = Reply {
        items: outcome.items.clone(),
        grant: outcome.grant,
        warnings: outcome.warnings.clone(),
    };
    let (op, text) = (act.op.0.to_string(), reply_text(&reply));
    if read_reply(&text).as_ref() != Some(&reply) {
        return Err(internal("読み戻せない返事"));
    }
    tx.execute(
        "INSERT INTO requests(op_id, who, input, reply) VALUES (?1, ?2, ?3, ?4)",
        params![op, key.who, key.input, text],
    )?;
    let mut written = BTreeMap::new();
    if !outcome.changes.is_empty() {
        written = write_all(tx, act, op, &outcome.changes)?;
    }
    for item in &reply.items {
        let made = written.get(&item.obj).is_some_and(|own| own.made);
        if made != item.made || !same_as_saved(tx, item)? {
            return Err(internal("返事が、保存した内容と違う"));
        }
    }
    Ok(reply)
}

/// 変更のすべてを書き、書いた対象を返す
fn write_all(
    tx: &Transaction,
    act: &Act,
    op: String,
    changes: &[Change],
) -> Result<BTreeMap<Obj, Written>, StoreError> {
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
        written: BTreeMap::new(),
        pointed: BTreeSet::new(),
        used: Vec::new(),
    };
    for change in changes {
        #[cfg(test)]
        crate::stop::each("change:part");
        writer.change(change)?;
    }
    for obj in &writer.pointed {
        if DbView(tx).object(*obj)?.is_none() {
            return Err(internal("指す先の対象がない"));
        }
    }
    for (id, of, field) in &writer.used {
        let sql = "SELECT EXISTS (SELECT 1 FROM texts
                   WHERE id = ?1 AND of_kind = ?2 AND of_id = ?3 AND field = ?4)";
        let of = (
            id.0.to_string(),
            of.kind.name(),
            of.id.to_string(),
            field.name(),
        );
        if !tx.query_row(sql, of, |row| row.get(0))? {
            return Err(internal("文章が、指す側の対象か項目に合わない"));
        }
    }
    Ok(writer.written)
}

/// 返事に出す対象が、当てた後のDBと同じか
fn same_as_saved(tx: &Transaction, item: &Item) -> Result<bool, StoreError> {
    let (state, rev) = match DbView(tx).object(item.obj)? {
        Some(Object::Actor(own)) => (State::Life(own.now.state), own.now.rev),
        Some(Object::Project(own)) => (State::Life(own.now.state), own.now.rev),
        _ => return Ok(false),
    };
    // どちらの種類も、版を持たない
    Ok((item.state, item.version, item.rev) == (state, None, rev))
}

fn internal(why: &str) -> StoreError {
    StoreError::Internal(why.into())
}

/// この操作で書いた対象
struct Written {
    rev: Rev,
    made: bool,
}

struct Writer<'a> {
    tx: &'a Transaction<'a>,
    act: &'a Act,
    op: String,
    written: BTreeMap<Obj, Written>,
    /// 種類とIDで指した対象。全部を当ててから、あるかを確かめる
    pointed: BTreeSet<Obj>,
    /// 使った文章と、その文章があるはずの対象と項目。同じく、後で確かめる
    used: Vec<(TextId, Obj, Field)>,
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

    fn uses(&mut self, id: Option<TextId>, of: Obj, field: Field) {
        self.used.extend(id.map(|id| (id, of, field)));
    }

    /// 新しい対象の更新番号は1（WMH-11）
    fn first_rev(&mut self, obj: Obj, rev: Rev) -> Result<(), StoreError> {
        if rev != Rev(1) {
            return Err(internal("新しい対象の更新番号が1でない"));
        }
        self.written.insert(obj, Written { rev, made: true });
        Ok(())
    }

    /// 置き換える前の更新番号。一つの操作で増えるのは1だけで、同じ操作の中の二度目からは
    /// 増えない（WMH-11）
    fn old_rev(&mut self, obj: Obj, new: Rev) -> Result<u32, StoreError> {
        let old = match self.written.get(&obj) {
            Some(own) => Some(own.rev.0).filter(|rev| *rev == new.0),
            None => new.0.checked_sub(1),
        };
        let made = self.written.get(&obj).is_some_and(|own| own.made);
        self.written.insert(obj, Written { rev: new, made });
        old.ok_or_else(|| internal("更新番号が続いていない"))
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
                own.map(|own| ai_text(&own.ai)),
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
                self.first_rev(own.id.into(), now.rev)?;
                self.uses(Some(now.name), own.id.into(), Field::Name);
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
                self.first_rev(own.id.into(), now.rev)?;
                self.uses(Some(now.title), own.id.into(), Field::Title);
                self.uses(now.summary, own.id.into(), Field::Summary);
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
                        ai_text(&now.audience.ai),
                        now.audience.external.name(),
                        self.op,
                    ],
                )
            }
            _ => Err(internal("まだ保存できない対象")),
        }
    }

    fn put(&mut self, row: &Row) -> Result<(), StoreError> {
        match row {
            Row::Actor(id, now) => {
                let old = self.old_rev((*id).into(), now.rev)?;
                self.uses(Some(now.name), (*id).into(), Field::Name);
                self.write(
                    "UPDATE actors SET name = ?3, admin = ?4, state = ?5, rev = ?6, updated_op = ?7
                     WHERE id = ?1 AND rev = ?2",
                    params![
                        id.0.to_string(),
                        old,
                        now.name.0.to_string(),
                        now.admin,
                        now.state.name(),
                        now.rev.0,
                        self.op,
                    ],
                )
            }
            Row::Project(id, now) => {
                let old = self.old_rev((*id).into(), now.rev)?;
                self.uses(Some(now.title), (*id).into(), Field::Title);
                self.uses(now.summary, (*id).into(), Field::Summary);
                self.write(
                    "UPDATE projects SET title = ?3, summary = ?4, parent = ?5, state = ?6,
                                         rev = ?7, ai = ?8, external = ?9, updated_op = ?10
                     WHERE id = ?1 AND rev = ?2",
                    params![
                        id.0.to_string(),
                        old,
                        now.title.0.to_string(),
                        optional(now.summary.map(|id| id.0)),
                        optional(now.parent.map(|id| id.0)),
                        now.state.name(),
                        now.rev.0,
                        ai_text(&now.audience.ai),
                        now.audience.external.name(),
                        self.op,
                    ],
                )
            }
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
        for own in [path, words, whole] {
            self.uses(own, from, Field::Reference);
        }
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
        self.uses(event.reason, event.obj, Field::Reason);
        for value in [&event.from, &event.to] {
            if let Some(Value::Text(id)) = value {
                let field = event
                    .field
                    .ok_or_else(|| internal("項目のない文章の履歴"))?;
                self.uses(Some(*id), event.obj, field);
            }
        }
        for value in [&event.from, &event.to].into_iter().flatten() {
            let (own, text) = event_value(Some(value));
            let read = own.map(|own| read_tagged(event.obj.kind, &own));
            if text.is_none() && read.flatten().as_ref() != Some(value) {
                return Err(internal("読み戻せない履歴"));
            }
        }
        let (from_value, from_text) = event_value(event.from.as_ref());
        let (to_value, to_text) = event_value(event.to.as_ref());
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
