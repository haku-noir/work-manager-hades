//! 一つの操作の結果を、DBに当てる。確定は、呼んだ側が行う。

use std::collections::{BTreeMap, BTreeSet};

use rusqlite::types::Value as Cell;
use rusqlite::{Transaction, params};
use wmh_rules::View;
use wmh_rules::change::{Change, Event, EventKind, Field, Item, NewText, Outcome, State, Value};
use wmh_rules::ids::*;
use wmh_rules::refs::{Obj, Ref, Spot};
use wmh_rules::rows::*;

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
    let (mut written, mut given) = (BTreeMap::new(), Vec::new());
    if !outcome.changes.is_empty() {
        (written, given) = write_all(tx, act, &op, &outcome.changes)?;
    }
    if given != Vec::from_iter(reply.grant) {
        return Err(internal("返事の権利が、渡したものと違う"));
    }
    for item in &reply.items {
        let made = written.get(&item.obj).is_some_and(|own| own.made);
        if made != item.made || !same_as_saved(tx, item)? {
            return Err(internal("返事が、保存した内容と違う"));
        }
    }
    Ok(reply)
}

/// 変更のすべてを書き、書いた対象と、渡した権利と許可のIDを返す
fn write_all(
    tx: &Transaction,
    act: &Act,
    op: &str,
    changes: &[Change],
) -> Result<(BTreeMap<Obj, Written>, Vec<Ulid>), StoreError> {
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
        reasons: BTreeMap::new(),
        reasoned: Vec::new(),
        handed: Vec::new(),
        told: Vec::new(),
        versions: Vec::new(),
    };
    for change in changes {
        #[cfg(test)]
        crate::stop::each("change:part");
        writer.change(change)?;
    }
    writer.check()?;
    let given = writer.handed.iter().filter(|own| own.given);
    let given = given.map(|own| own.id).collect();
    Ok((writer.written, given))
}

/// 返事に出す対象が、当てた後のDBと同じか
fn same_as_saved(tx: &Transaction, item: &Item) -> Result<bool, StoreError> {
    let (state, version, rev) = match DbView(tx).object(item.obj)? {
        Some(Object::Actor(own)) => (State::Life(own.now.state), None, own.now.rev),
        Some(Object::Project(own)) => (State::Life(own.now.state), None, own.now.rev),
        Some(Object::Goal(own)) => {
            let now = own.now;
            (State::Goal(now.state), now.version.now, now.held.rev)
        }
        Some(Object::Task(own)) => {
            let now = own.now;
            (State::Task(now.state), now.version.now, now.held.rev)
        }
        Some(Object::Doc(own)) => {
            let now = own.now;
            (State::Doc(now.state), now.version.now, now.held.rev)
        }
        _ => return Ok(false),
    };
    Ok((item.state, item.version, item.rev) == (state, version, rev))
}

fn internal(why: &str) -> StoreError {
    StoreError::Internal(why.into())
}

/// この操作で書いた対象
struct Written {
    rev: Rev,
    made: bool,
}

/// 渡したか取り消した、権利か許可。表に書いたものと、履歴に残したものを、一つずつ照らす
#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct RightsChange {
    id: Ulid,
    on: Obj,
    given: bool,
    reason: Option<TextId>,
}

struct Writer<'a> {
    tx: &'a Transaction<'a>,
    act: &'a Act,
    op: &'a str,
    written: BTreeMap<Obj, Written>,
    /// 種類とIDで指した対象。全部を当ててから、あるかを確かめる
    pointed: BTreeSet<Obj>,
    /// 使った文章と、その文章があるはずの対象と項目。同じく、後で確かめる
    used: Vec<(TextId, Obj, Field)>,
    /// この操作で書いた理由と、それを指す履歴の対象
    reasons: BTreeMap<TextId, Obj>,
    reasoned: Vec<(TextId, Obj)>,
    /// 渡したか取り消した行と、履歴に残したもの
    handed: Vec<RightsChange>,
    told: Vec<RightsChange>,
    /// 決まった版の番号
    versions: Vec<(Obj, Ver)>,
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
            Change::Add(Fixed::Grant(grant)) => self.grant(grant),
            Change::Add(Fixed::Permit(permit)) => self.permit(permit),
            Change::Add(Fixed::Entrustment { from, to, by, act }) => {
                self.same_act(act)?;
                self.write(
                    "INSERT INTO entrustments(from_actor, to_actor, reason, op_id)
                     VALUES (?1, ?2, ?3, ?4)",
                    params![from.0.to_string(), to.0.to_string(), by.name(), self.op],
                )
            }
            Change::Add(Fixed::Criterion {
                id,
                revision,
                goal,
                text,
                requires,
            }) => self.criterion((*id, *revision), *goal, *text, requires),
            Change::Add(Fixed::DocVersion {
                doc,
                version,
                body,
                note,
                act,
            }) => {
                self.same_act(act)?;
                self.versions.push(((*doc).into(), *version));
                self.uses(Some(*body), (*doc).into(), Field::Body);
                self.uses(*note, (*doc).into(), Field::Note);
                self.write(
                    "INSERT INTO document_versions(doc, version, body, note, op_id)
                     VALUES (?1, ?2, ?3, ?4, ?5)",
                    params![
                        doc.0.to_string(),
                        version.number(),
                        body.0.to_string(),
                        text_id(*note),
                        self.op
                    ],
                )
            }
            Change::Add(Fixed::GoalVersion {
                goal,
                version,
                def,
                act,
            }) => {
                self.same_act(act)?;
                self.versions.push(((*goal).into(), *version));
                self.goal_def(*goal, version.number(), def)
            }
            Change::Add(Fixed::TaskVersion {
                task,
                version,
                def,
                act,
            }) => {
                self.same_act(act)?;
                self.versions.push(((*task).into(), *version));
                self.task_def(*task, version.number(), def)
            }
            Change::Add(Fixed::Assignment { on, to, act }) => {
                self.same_act(act)?;
                let on = Obj::from(*on);
                self.pointed.insert(on);
                self.write(
                    "INSERT INTO assignments(on_kind, on_id, to_actor, op_id)
                     VALUES (?1, ?2, ?3, ?4)",
                    params![
                        on.kind.name(),
                        on.id.to_string(),
                        optional(to.map(|id| id.0)),
                        self.op
                    ],
                )
            }
            Change::Add(Fixed::Wait(wait)) => self.wait(wait),
            Change::End(End::Wait { id, act }) => {
                self.same_act(act)?;
                self.write(
                    "UPDATE task_waits SET ended_op = ?2 WHERE id = ?1 AND ended_op IS NULL",
                    params![id.0.to_string(), self.op],
                )
            }
            Change::Link(edge) => self.link(edge),
            Change::Unlink(edge) => self.unlink(edge),
            Change::End(End::Grant { id, reason, act }) => self.end("grants", id.0, *reason, act),
            Change::End(End::Permit { id, reason, act }) => {
                self.end("own_result_permits", id.0, *reason, act)
            }
            Change::Add(_) | Change::End(_) => Err(internal("まだ保存できない変更")),
        }
    }

    /// 1行を書く。書けた行が1行でなければ、続けない
    fn write(&self, sql: &str, parameters: impl rusqlite::Params) -> Result<(), StoreError> {
        match self.tx.prepare(sql)?.execute(parameters)? {
            1 => Ok(()),
            _ => Err(internal("置き換える行がない")),
        }
    }

    /// 行が持つ `Act` は、操作のものと同じ。`acts` の1行を、操作IDで指す
    fn same_act(&self, act: &Act) -> Result<(), StoreError> {
        match act == self.act {
            true => Ok(()),
            false => Err(internal("一つの操作に、違う記録がある")),
        }
    }

    /// 全部を当てた後に、行どうしが合うかを確かめる
    fn check(&mut self) -> Result<(), StoreError> {
        let view = DbView(self.tx);
        for obj in &self.pointed {
            if view.object(*obj)?.is_none() {
                return Err(internal("指す先の対象がない"));
            }
        }
        for (id, of, field) in &self.used {
            let text = view.text(*id)?;
            if text.is_none_or(|text| (text.of, text.field) != (*of, *field)) {
                return Err(internal("文章が、指す側の対象か項目に合わない"));
            }
        }
        // 一つの理由は、その操作で変わったどの対象の履歴からも指せる
        let shared = |(id, on): &(TextId, Obj)| {
            let of = self.reasons.get(id);
            of.is_some_and(|of| of == on || self.written.contains_key(on))
        };
        if !self.reasoned.iter().all(shared) {
            return Err(internal(
                "理由が、この操作で書いたものでないか、対象が変わっていない",
            ));
        }
        self.handed.sort();
        self.told.sort();
        let updated = |own: &RightsChange| self.written.contains_key(&own.on);
        if self.handed != self.told || !self.handed.iter().all(updated) {
            return Err(internal("権利の変更が、履歴か更新した対象に合わない"));
        }
        for (obj, version) in &self.versions {
            let used = match view.object(*obj)? {
                Some(Object::Goal(own)) => own.now.version.used,
                Some(Object::Task(own)) => own.now.version.used,
                Some(Object::Doc(own)) => own.now.version.used,
                _ => 0,
            };
            // 使った番号に数えないと、後で同じ番号を使ってしまう
            if version.number() > used {
                return Err(internal("版の番号が、使った番号に入っていない"));
            }
        }
        for obj in self.written.keys().chain(&self.pointed) {
            let assignee = match view.object(*obj)? {
                Some(Object::Goal(own)) => own.now.assignee,
                Some(Object::Task(own)) => own.now.assignee,
                _ => continue,
            };
            if view.assigned(*obj)? != assignee {
                return Err(internal("今の担当が、担当の記録と違う"));
            }
        }
        Ok(())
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
        if text.field == Field::Reason {
            self.reasons.insert(text.id, text.of);
        }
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
                let mut columns = self.actor(own.id, &own.now);
                columns.push(("kind", own.kind.name().to_owned().into()));
                self.save(
                    own.id.into(),
                    "actors",
                    Some(&own.made),
                    own.now.rev,
                    columns,
                )
            }
            Object::Project(own) => {
                let columns = self.project(own.id, &own.now);
                self.save(
                    own.id.into(),
                    "projects",
                    Some(&own.made),
                    own.now.rev,
                    columns,
                )
            }
            Object::Goal(own) => self.goal(own.id, Some(&own.made), &own.now),
            Object::Task(own) => self.task(own.id, Some(&own.made), &own.now),
            Object::Doc(own) => self.doc(own.id, Some(&own.made), &own.now),
            _ => Err(internal("まだ保存できない対象")),
        }
    }

    fn put(&mut self, row: &Row) -> Result<(), StoreError> {
        match row {
            Row::Actor(id, now) => {
                let columns = self.actor(*id, now);
                self.save((*id).into(), "actors", None, now.rev, columns)
            }
            Row::Project(id, now) => {
                let columns = self.project(*id, now);
                self.save((*id).into(), "projects", None, now.rev, columns)
            }
            Row::Goal(id, now) => self.goal(*id, None, now),
            Row::Task(id, now) => self.task(*id, None, now),
            Row::Doc(id, now) => self.doc(*id, None, now),
            _ => Err(internal("まだ保存できない対象")),
        }
    }

    /// 対象の1行を書く。`made` があれば新しい行を足し、なければ今の行の `columns` を置き換える
    fn save(
        &mut self,
        obj: Obj,
        table: &str,
        made: Option<&Act>,
        rev: Rev,
        mut columns: Columns,
    ) -> Result<(), StoreError> {
        columns.push(("rev", rev.0.into()));
        columns.push(("updated_op", self.op.to_owned().into()));
        let sql = match made {
            Some(act) => {
                self.same_act(act)?;
                self.first_rev(obj, rev)?;
                columns.push(("id", obj.id.to_string().into()));
                columns.push(("made_op", self.op.to_owned().into()));
                let names: Vec<_> = columns.iter().map(|(name, _)| *name).collect();
                let marks = vec!["?"; names.len()].join(", ");
                format!("INSERT INTO {table}({}) VALUES ({marks})", names.join(", "))
            }
            None => {
                let old = self.old_rev(obj, rev)?;
                let names: Vec<_> = columns
                    .iter()
                    .map(|(name, _)| format!("{name} = ?"))
                    .collect();
                columns.push(("id", obj.id.to_string().into()));
                columns.push(("rev", old.into()));
                format!(
                    "UPDATE {table} SET {} WHERE id = ? AND rev = ?",
                    names.join(", ")
                )
            }
        };
        let values = columns.into_iter().map(|(_, value)| value);
        self.write(&sql, rusqlite::params_from_iter(values))
    }

    fn actor(&mut self, id: ActorId, now: &ActorNow) -> Columns {
        self.uses(Some(now.name), id.into(), Field::Name);
        vec![
            ("name", now.name.0.to_string().into()),
            ("admin", now.admin.into()),
            ("state", now.state.name().to_owned().into()),
        ]
    }

    fn project(&mut self, id: ProjectId, now: &ProjectNow) -> Columns {
        self.uses(Some(now.title), id.into(), Field::Title);
        self.uses(now.summary, id.into(), Field::Summary);
        vec![
            ("title", now.title.0.to_string().into()),
            ("summary", text_id(now.summary).into()),
            ("parent", optional(now.parent.map(|id| id.0)).into()),
            ("state", now.state.name().to_owned().into()),
            ("ai", ai_text(&now.audience.ai).into()),
            ("external", now.audience.external.name().to_owned().into()),
        ]
    }

    /// 依頼者と決定権者を持つ対象に共通の列
    fn held(
        &mut self,
        obj: Obj,
        held: &Held,
        (title, summary): (TextId, Option<TextId>),
        (state, version): (&str, Version),
    ) -> Columns {
        self.uses(Some(title), obj, Field::Title);
        self.uses(summary, obj, Field::Summary);
        vec![
            ("title", title.0.to_string().into()),
            ("summary", text_id(summary).into()),
            ("state", state.to_owned().into()),
            ("version", version.now.map(|own| own.number()).into()),
            ("used", version.used.into()),
            ("requester", optional(held.requester.map(|id| id.0)).into()),
            ("owner", held.owner.0.to_string().into()),
            ("ai", ai_text(&held.audience.ai).into()),
            ("external", held.audience.external.name().to_owned().into()),
        ]
    }

    fn goal(&mut self, id: GoalId, made: Option<&Act>, now: &GoalNow) -> Result<(), StoreError> {
        let (obj, texts) = (Obj::from(id), (now.title, now.summary));
        let state = (now.state.name(), now.version);
        let mut columns = self.held(obj, &now.held, texts, state);
        columns.push(("assignee", optional(now.assignee.map(|id| id.0)).into()));
        self.save(obj, "goals", made, now.held.rev, columns)?;

        let goal = id.0.to_string();
        for table in ["goal_version_criteria", "goal_versions"] {
            let sql = format!("DELETE FROM {table} WHERE goal = ?1 AND version = 0");
            self.tx.execute(&sql, [&goal])?;
        }
        match &now.draft {
            Some(def) => self.goal_def(id, 0, def),
            None => Ok(()),
        }
    }

    /// 定義を書く。`version` の0は、まだ版になっていないもの。並びを先に、版の行を最後に書く
    fn goal_def(&mut self, id: GoalId, version: u32, def: &GoalDef) -> Result<(), StoreError> {
        let (obj, goal) = (Obj::from(id), id.0.to_string());
        for (no, (criterion, revision)) in def.criteria.iter().enumerate() {
            self.write(
                "INSERT INTO goal_version_criteria(goal, version, no, criterion, revision)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![goal, version, no as i64, criterion.0.to_string(), revision],
            )?;
        }
        self.uses(def.outcome, obj, Field::Outcome);
        self.uses(def.scope, obj, Field::Scope);
        self.uses(def.out_of_scope, obj, Field::OutOfScope);
        self.write(
            "INSERT INTO goal_versions(goal, version, outcome, scope, out_of_scope, op_id)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                goal,
                version,
                text_id(def.outcome),
                text_id(def.scope),
                text_id(def.out_of_scope),
                self.op
            ],
        )
    }

    fn task(&mut self, id: TaskId, made: Option<&Act>, now: &TaskNow) -> Result<(), StoreError> {
        if now.in_review.is_some() {
            return Err(internal("まだ保存できない報告"));
        }
        let (obj, texts) = (Obj::from(id), (now.title, now.summary));
        let state = (now.state.name(), now.version);
        let mut columns = self.held(obj, &now.held, texts, state);
        columns.push(("assignee", optional(now.assignee.map(|id| id.0)).into()));
        columns.push(("parent", optional(now.parent.map(|id| id.0)).into()));
        self.save(obj, "tasks", made, now.held.rev, columns)?;

        let task = id.0.to_string();
        for table in ["acceptance_conditions", "task_inputs", "task_versions"] {
            let sql = format!("DELETE FROM {table} WHERE task = ?1 AND version = 0");
            self.tx.execute(&sql, [&task])?;
        }
        match &now.draft {
            Some(def) => self.task_def(id, 0, def),
            None => Ok(()),
        }
    }

    /// `goal_def` と同じ
    fn task_def(&mut self, id: TaskId, version: u32, def: &TaskDef) -> Result<(), StoreError> {
        let (obj, task) = (Obj::from(id), id.0.to_string());
        for (no, (condition, text)) in def.conditions.iter().enumerate() {
            self.uses(Some(*text), obj, Field::Condition);
            self.write(
                "INSERT INTO acceptance_conditions(task, version, no, id, text)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    task,
                    version,
                    no as i64,
                    condition.0.to_string(),
                    text.0.to_string()
                ],
            )?;
        }
        for (no, input) in def.inputs.iter().enumerate() {
            self.write(
                "INSERT INTO task_inputs(task, version, no, ref) VALUES (?1, ?2, ?3, ?4)",
                params![task, version, no as i64, input.0.to_string()],
            )?;
        }
        self.uses(def.purpose, obj, Field::Purpose);
        self.uses(def.scope, obj, Field::Scope);
        self.uses(def.out_of_scope, obj, Field::OutOfScope);
        self.uses(def.integrate_into, obj, Field::IntegrateInto);
        self.write(
            "INSERT INTO task_versions(task, version, purpose, scope, out_of_scope,
                                       integrate_into, op_id)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                task,
                version,
                text_id(def.purpose),
                text_id(def.scope),
                text_id(def.out_of_scope),
                text_id(def.integrate_into),
                self.op
            ],
        )
    }

    fn wait(&mut self, wait: &Wait) -> Result<(), StoreError> {
        self.same_act(&wait.act)?;
        if wait.on.is_some() {
            return Err(internal("まだ保存できない問い"));
        }
        self.uses(wait.text, wait.task.into(), Field::Wait);
        self.write(
            "INSERT INTO task_waits(id, task, text, blocks, op_id) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                wait.id.0.to_string(),
                wait.task.0.to_string(),
                text_id(wait.text),
                wait.blocks,
                self.op
            ],
        )
    }

    fn link(&mut self, edge: &Edge) -> Result<(), StoreError> {
        match edge {
            Edge::Project { project, obj } => {
                self.pointed.insert(*obj);
                self.write(
                    "INSERT INTO project_links(project, obj_kind, obj_id, op_id)
                     VALUES (?1, ?2, ?3, ?4)",
                    params![
                        project.0.to_string(),
                        obj.kind.name(),
                        obj.id.to_string(),
                        self.op
                    ],
                )
            }
            Edge::TaskGoal { task, goal } => self.write(
                "INSERT INTO task_goals(task, goal, op_id) VALUES (?1, ?2, ?3)",
                params![task.0.to_string(), goal.0.to_string(), self.op],
            ),
            Edge::Dependency { task, on, into } => {
                self.uses(*into, (*on).into(), Field::IntegrateInto);
                self.write(
                    "INSERT INTO task_dependencies(task, on_task, into_text, op_id)
                     VALUES (?1, ?2, ?3, ?4)",
                    params![
                        task.0.to_string(),
                        on.0.to_string(),
                        text_id(*into),
                        self.op
                    ],
                )
            }
            Edge::Question { .. } => Err(internal("まだ保存できない問い")),
        }
    }

    /// 結び付きを外す。同じ内容の行がなければ、続けない
    fn unlink(&mut self, edge: &Edge) -> Result<(), StoreError> {
        match edge {
            Edge::Project { project, obj } => self.write(
                "DELETE FROM project_links WHERE project = ?1 AND obj_kind = ?2 AND obj_id = ?3",
                params![project.0.to_string(), obj.kind.name(), obj.id.to_string()],
            ),
            Edge::TaskGoal { task, goal } => self.write(
                "DELETE FROM task_goals WHERE task = ?1 AND goal = ?2",
                params![task.0.to_string(), goal.0.to_string()],
            ),
            Edge::Dependency { task, on, into } => self.write(
                "DELETE FROM task_dependencies
                 WHERE task = ?1 AND on_task = ?2 AND into_text IS ?3",
                params![task.0.to_string(), on.0.to_string(), text_id(*into)],
            ),
            Edge::Question { .. } => Err(internal("まだ保存できない問い")),
        }
    }

    fn doc(&mut self, id: DocId, made: Option<&Act>, now: &DocNow) -> Result<(), StoreError> {
        let (obj, texts) = (Obj::from(id), (now.title, now.summary));
        let state = (now.state.name(), now.version);
        let mut columns = self.held(obj, &now.held, texts, state);
        columns.push((
            "replaced_by",
            optional(now.replaced_by.map(|id| id.0)).into(),
        ));
        self.save(obj, "documents", made, now.held.rev, columns)
    }

    fn criterion(
        &mut self,
        (id, revision): (CriterionId, u32),
        goal: GoalId,
        text: TextId,
        requires: &[GoalId],
    ) -> Result<(), StoreError> {
        self.uses(Some(text), goal.into(), Field::Criterion);
        let (id, goal) = (id.0.to_string(), goal.0.to_string());
        for (no, child) in requires.iter().enumerate() {
            self.write(
                "INSERT INTO goal_requirements(goal, criterion, revision, no, child)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![goal, id, revision, no as i64, child.0.to_string()],
            )?;
        }
        self.write(
            "INSERT INTO criteria(id, revision, goal, text, op_id) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![id, revision, goal, text.0.to_string(), self.op],
        )
    }

    fn grant(&mut self, grant: &Grant) -> Result<(), StoreError> {
        self.same_act(&grant.act)?;
        let on = Obj::from(grant.on);
        self.pointed.insert(on);
        self.handed.push(RightsChange {
            id: grant.id.0,
            on,
            given: true,
            reason: None,
        });
        self.write(
            "INSERT INTO grants(id, on_kind, on_id, power, to_actor, may_delegate, on_behalf_of,
                                op_id)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                grant.id.0.to_string(),
                on.kind.name(),
                on.id.to_string(),
                grant.right.name(),
                grant.to.0.to_string(),
                grant.may_delegate,
                optional(grant.on_behalf_of.map(|id| id.0)),
                self.op,
            ],
        )
    }

    fn permit(&mut self, permit: &Permit) -> Result<(), StoreError> {
        self.same_act(&permit.act)?;
        self.handed.push(RightsChange {
            id: permit.id.0,
            on: permit.task.into(),
            given: true,
            reason: None,
        });
        self.write(
            "INSERT INTO own_result_permits(id, task, to_actor, op_id) VALUES (?1, ?2, ?3, ?4)",
            params![
                permit.id.0.to_string(),
                permit.task.0.to_string(),
                permit.to.0.to_string(),
                self.op
            ],
        )
    }

    /// 終わりの欄を埋める。もう埋まっていれば、続けない
    fn end(
        &mut self,
        table: &str,
        id: Ulid,
        reason: Option<TextId>,
        act: &Act,
    ) -> Result<(), StoreError> {
        self.same_act(act)?;
        let (own, _) = DbView(self.tx)
            .handed(id)?
            .ok_or_else(|| internal("取り消す権利がない"))?;
        self.handed.push(RightsChange {
            id,
            on: own.on().into(),
            given: false,
            reason,
        });
        self.write(
            &format!(
                "UPDATE {table} SET ended_op = ?2, end_reason = ?3
                 WHERE id = ?1 AND ended_op IS NULL"
            ),
            params![id.to_string(), self.op, text_id(reason)],
        )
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
                text_id(path),
                text_id(words),
                text_id(whole),
                self.op,
            ],
        )
    }

    fn event(&mut self, event: &Event) -> Result<(), StoreError> {
        self.pointed.insert(event.obj);
        self.reasoned.extend(event.reason.map(|id| (id, event.obj)));
        if event.kind == EventKind::Rights {
            for (value, given) in [(&event.from, false), (&event.to, true)] {
                if let Some(Value::Record(id)) = value {
                    self.told.push(RightsChange {
                        id: *id,
                        on: event.obj,
                        given,
                        reason: event.reason,
                    });
                }
            }
        }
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

/// 表の列の名前と値
type Columns = Vec<(&'static str, Cell)>;

fn text_id(id: Option<TextId>) -> Option<String> {
    optional(id.map(|id| id.0))
}

fn optional(id: Option<Ulid>) -> Option<String> {
    id.map(|id| id.to_string())
}
