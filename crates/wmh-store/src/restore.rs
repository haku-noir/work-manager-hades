//! 控えから戻す（docs/detail.md 12章）。控えの写しの中で、番号、公開範囲、消した文章を直してから、SQLiteの
//! 控えの機能で、今のDBへ一度に書き戻す。書き戻すまで、今のDBは、控えを一つ作るほかは変わらない。

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use rusqlite::backup::{Backup as Copy, StepResult};
use rusqlite::{Connection, Transaction, TransactionBehavior};
use serde_json::{Value, json};
use wmh_rules::change::{EventKind, Value as Told};
use wmh_rules::ids::{ActorId, OpId, Rev, TextId, Time, Ulid, Ver};
use wmh_rules::refs::{Kind, Obj, Ref};
use wmh_rules::{Audience, External, Request, Special, View, authorize};

use crate::apply::{facts, own_audience, version_of};
use crate::backup::{
    Backup, Local, Made, Making, RESTORING, TAIL, describe, finish_with, from_note, new_id,
    problems, to_note,
};
use crate::codec::{ai_text, broken, event_value, named, number, read_ai_value, ulid};
use crate::lock::Lock;
use crate::notes::{self, FOLDER};
use crate::request::{Key, Record};
use crate::{ChangeError, DbView, Input, Position, Store, StoreError};

/// 対象の種類と表、使った版の番号の列があるか
const TABLES: [(Kind, &str, bool); 9] = [
    (Kind::Actor, "actors", false),
    (Kind::Project, "projects", false),
    (Kind::Goal, "goals", true),
    (Kind::Task, "tasks", true),
    (Kind::Doc, "documents", true),
    (Kind::Run, "runs", false),
    (Kind::Report, "reports", false),
    (Kind::Artifact, "artifacts", true),
    (Kind::Question, "questions", true),
];
/// 全体を消した文章
const ERASED: &str = "［消去］";
/// 書き戻すときに、一度に写すページの数。鍵は、終わるまで放さない
const PAGES: i32 = 50;

/// 戻す控え
#[derive(Debug, Clone, Copy)]
pub enum Source<'a> {
    /// 決まった場所にある控えの番号
    Id(Ulid),
    /// ほかの場所に写した控えのファイル
    Place(&'a str),
}

/// 戻した結果
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Restored {
    pub backup: Backup,
    /// 新しい世代での、今の位置
    pub position: Position,
    /// 番号を引き継げず、上限の次まで飛ばした対象があるか
    pub skipped: bool,
    /// 当て直した公開範囲と、消した文章の数
    pub visibility: u64,
    pub redacted: u64,
    /// 戻す前の内容の控え
    pub previous: String,
}

/// 今のDBと、控えの後の記録から分かったこと
struct Known<'a> {
    now: DbView<'a>,
    /// 記録がDBより先に進んでいる分。DBが古い写しに替わったか、確定する前に止まった操作の残り
    ahead: Vec<Value>,
    /// 控えより後の記録
    after: Vec<Value>,
    /// `after` が、途切れずにそろっているか
    whole: bool,
    /// 使ったかもしれない番号の上限
    limit: u32,
}

/// 直した結果
#[derive(Default)]
struct Fixed {
    skipped: bool,
    visibility: u64,
    redacted: u64,
    /// 使った番号の、最も大きいもの
    top: u32,
}

impl Store {
    /// 控えから戻す。管理者が、本人として行う。その控えがなければ `None`。
    ///
    /// 同じ操作の再送には、最初の返事を返す。返事は、戻した内容と一緒に確定する
    pub fn restore(
        &self,
        request: &Request,
        input: &Input,
        from: Source,
        accept_loss: bool,
    ) -> Result<Option<Restored>, ChangeError> {
        let deadline = self.deadline();
        if !fs::exists(&self.folder).map_err(StoreError::from)? {
            return Err(StoreError::Missing.into());
        }
        let _lock = Lock::acquire(&self.folder.join("lock"), deadline)?;
        let mut conn = self.open_to_write(deadline)?;
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(StoreError::from)?;
        let key = Key::of(&DbView(&tx), request, input);
        if let Some(record) = Record::find(&tx, request.op)? {
            let own = serde_json::from_str(record.reply(&key?)?).ok();
            let own = own.and_then(|own: Value| read_reply(&own["restored"]));
            return Ok(Some(placed(own.ok_or_else(broken)?, from)));
        }
        let judge = |view: &DbView| {
            let own = authorize(view, &request.given, request.decided_by, Special::Restore)?;
            Ok::<_, ChangeError>(own.id)
        };
        let by = judge(&DbView(&tx))?;
        let key = key?;
        let Some((path, place)) = self.place_of(from)? else {
            return Ok(None);
        };

        // 控えを写して、壊れていないかを確かめる
        self.remove_unfinished_backups()?;
        let part = new_id(request.at)?;
        let part = self
            .folder
            .join(FOLDER)
            .join(format!("{RESTORING}{part}{TAIL}"));
        let mut made = Made::default();
        made.create(&part)?;
        let mut own = self.copy(&path, &part, deadline)?;
        let (backup, seen) = describe(&own, place)?;
        if !problems(&own, &backup)?.is_empty() {
            return Err(unavailable("控えが壊れている").into());
        }
        judge(&DbView(&own)).map_err(|_| StoreError::NotAdminThen)?;
        #[cfg(test)]
        crate::stop::at("restore:copied");

        // 今の内容の控えを作る。まだ記録に書けていない分も、ここで書く
        let ahead = notes::read(&self.folder).unwrap_or_default().ahead(&tx)?;
        let making = Making {
            tx: &tx,
            at: request.at,
            by: Some(by),
            deadline,
        };
        let previous = self.make_here(&making, &Local::of(&tx, request.at)?)?;
        tx.commit().map_err(StoreError::from)?;
        #[cfg(test)]
        crate::stop::at("restore:backed_up");

        let record = notes::read(&self.folder).unwrap_or_default();
        let after = seen.and_then(|seen| record.after(&seen));
        let whole = after.is_some();
        if !whole && matches!(from, Source::Place(_)) {
            let why = "今の記録とつながらない控えは、この版では戻せない";
            return Err(unavailable(why).into());
        }
        // つながらなければ、あるだけの行を当てる。緩むより、厳しすぎる方を選ぶ
        let mut lines = after.unwrap_or_else(|| record.bodies());
        lines.extend(notes::unsaid(&conn)?);
        let known = Known {
            now: DbView(&conn),
            ahead,
            after: lines,
            whole,
            limit: record.limit(&conn)?,
        };
        let tx = own
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(StoreError::from)?;
        let act = Acting {
            op: request.op,
            by,
            at: request.at,
        };
        act.write(&tx, request.channel.name())?;
        let fixed = known.fix(&tx, &act, accept_loss)?;
        carry(&conn, &tx, &new_id(request.at)?.to_string())?;
        #[cfg(test)]
        crate::stop::at("restore:fixed");
        // 上限の次から始める番号があれば、書き戻す前に、先の上限を書く
        notes::write(&tx, &self.folder, request.at, fixed.top, &[])?;
        let done = Restored {
            backup,
            position: DbView(&tx).position()?,
            skipped: fixed.skipped,
            visibility: fixed.visibility,
            redacted: fixed.redacted,
            previous: previous.place,
        };
        tx.execute(
            "INSERT INTO requests(op_id, who, input, reply) VALUES (?1, ?2, ?3, ?4)",
            (
                request.op.0.to_string(),
                key.who,
                key.input,
                json!({"restored": reply(&done)}).to_string(),
            ),
        )
        .map_err(StoreError::from)?;
        tx.commit().map_err(StoreError::from)?;
        finish_with(&own)?;
        #[cfg(test)]
        crate::stop::at("restore:noted");

        write_back(&own, &mut conn)?;
        #[cfg(test)]
        crate::stop::at("restore:written");
        drop((own, conn));
        drop(made);
        // もう書き戻したので、確かめられないだけの失敗も、途中で止まったのと同じに扱い、送り直してもらう
        match self.generation() {
            Ok(own) if own == done.position.generation.to_string() => Ok(Some(placed(done, from))),
            _ => Err(unavailable("戻したDBを確かめられない。もう戻っているかもしれない").into()),
        }
    }

    /// 控えのファイルと、返事に示す場所
    fn place_of(&self, from: Source) -> Result<Option<(PathBuf, String)>, StoreError> {
        match from {
            Source::Id(id) => {
                let lines = notes::read(&self.folder).unwrap_or_default().bodies();
                let mut all = self.found(&lines)?.into_iter();
                let own = all.find(|own| own.backup.id == id);
                Ok(own.map(|own| (own.path, own.backup.place)))
            }
            Source::Place(place) => {
                let path = std::path::absolute(Path::new(place))?;
                Ok(path.is_file().then(|| (path, place.to_owned())))
            }
        }
    }
}

impl Known<'_> {
    /// 控えの中の対象と文章を一つずつ見て、直す
    fn fix(&self, tx: &Transaction, act: &Acting, accept_loss: bool) -> Result<Fixed, StoreError> {
        let view = DbView(tx);
        let mut objects = Vec::new();
        for (kind, table, _) in TABLES {
            let sql = format!("SELECT id FROM {table} ORDER BY id");
            let ids = view.all(&sql, [], |row| ulid(row, "id"))?;
            objects.extend(ids.into_iter().map(|id| Obj { kind, id }));
        }
        let texts = self.texts(tx)?;
        let mut missing = BTreeSet::new();
        for obj in &objects {
            if self.now.object(*obj)?.is_none() {
                missing.insert(*obj);
            }
        }
        let lacking = missing.len() + texts.iter().filter(|own| own.now.is_none()).count();
        if lacking > 0 && !self.whole && !accept_loss {
            return Err(StoreError::CannotReapply);
        }
        let turned = self.audiences(&view, &objects, &missing)?;
        let mut fixed = Fixed::default();
        for obj in objects {
            self.number(tx, act, obj, turned.get(&obj), &mut fixed)?;
        }
        for own in texts {
            self.erase(tx, act, &own, &mut fixed)?;
        }
        Ok(fixed)
    }

    /// 対象ごとの、控えの値と、当て直した値。変わるものだけ
    fn audiences(
        &self,
        view: &DbView,
        objects: &[Obj],
        missing: &BTreeSet<Obj>,
    ) -> Result<BTreeMap<Obj, (Audience, Audience)>, StoreError> {
        let mut turned = BTreeMap::new();
        for obj in objects {
            let Some(old) = view.object(*obj)?.as_ref().and_then(own_audience).cloned() else {
                continue;
            };
            let now = self.now.object(*obj)?;
            // 今のDBにあれば、その値を信じる。人が緩めた分を、記録から厳しくしない
            let (now, lines) = match now.as_ref().and_then(own_audience) {
                Some(now) => (old.strictest(now), &self.ahead),
                None => (old.clone(), &self.after),
            };
            let new = shut_in(lines, *obj)?
                .iter()
                .fold(now, |now, own| now.strictest(own));
            if new != old {
                turned.insert(*obj, (old, new));
            }
        }
        // 今のDBにない記録は、元にした記録が、その後で厳しくなったことを知らない（WMH-26、32）
        let mut spread = Vec::new();
        for (obj, (old, new)) in &turned {
            spread.push((*obj, Audience::newly_closed(old, new)));
        }
        for (from, closed) in spread {
            let (mut todo, mut seen) = (vec![from], BTreeSet::new());
            while let Some(at) = todo.pop() {
                for user in view.derived(at)? {
                    if seen.insert(user) {
                        todo.push(user);
                    }
                }
            }
            for user in seen.intersection(missing) {
                let object = view.object(*user)?;
                let Some(old) = object.as_ref().and_then(own_audience) else {
                    continue;
                };
                let (old, new) = turned
                    .remove(user)
                    .unwrap_or_else(|| (old.clone(), old.clone()));
                let new = new.strictest(&closed);
                if new != old {
                    turned.insert(*user, (old, new));
                }
            }
        }
        Ok(turned)
    }

    /// 番号と公開範囲を書く。内容が今と違う対象の更新番号は、使ったことのない番号にする（WMH-36）
    fn number(
        &self,
        tx: &Transaction,
        act: &Acting,
        obj: Obj,
        turned: Option<&(Audience, Audience)>,
        fixed: &mut Fixed,
    ) -> Result<(), StoreError> {
        let read = |object: Option<&_>| {
            let rev = object.and_then(facts).map_or(0, |own| own.2.0);
            (rev, version_of(object).used)
        };
        let old = DbView(tx).object(obj)?.ok_or_else(broken)?;
        let ((_, version, _), (rev, used)) = (facts(&old).ok_or_else(broken)?, read(Some(&old)));
        let now = self.now.object(obj)?;
        let (now_rev, now_used) = read(now.as_ref());
        let known = now.is_some() && self.ahead.is_empty();
        // 上限までの番号は、どれも使ったかもしれない
        let least = if known { 0 } else { self.limit };
        let kept = known && now_rev == rev && turned.is_none();
        let next = rev.max(now_rev).max(least).checked_add(1);
        let next = next.ok_or_else(|| unavailable("更新番号が尽きた"))?;
        let rev = if kept { rev } else { next };
        let used = used.max(now_used).max(least);
        fixed.skipped |= !known;
        fixed.top = fixed.top.max(rev);

        let (_, table, versioned) = *TABLES
            .iter()
            .find(|own| own.0 == obj.kind)
            .ok_or_else(broken)?;
        let (id, op) = (obj.id.to_string(), act.op.0.to_string());
        if versioned {
            fixed.top = fixed.top.max(used);
            let sql = format!("UPDATE {table} SET used = ?2 WHERE id = ?1");
            tx.execute(&sql, (&id, used))?;
        }
        if kept {
            return Ok(());
        }
        let sql = format!("UPDATE {table} SET rev = ?2, updated_op = ?3 WHERE id = ?1");
        tx.execute(&sql, (&id, Rev(rev).0, &op))?;
        if let Some((old, new)) = turned {
            let sql = format!("UPDATE {table} SET ai = ?2, external = ?3 WHERE id = ?1");
            tx.execute(&sql, (&id, ai_text(&new.ai), new.external.name()))?;
            let values = [old, new].map(|own| Told::Audience(own.clone()));
            act.tell(tx, EventKind::Visibility, obj, version, None, Some(&values))?;
            fixed.visibility += 1;
        }
        Ok(())
    }

    /// 消した跡があるか、今のDBにない文章
    fn texts(&self, tx: &Transaction) -> Result<Vec<Text>, StoreError> {
        let read = |view: &DbView, id: Option<&str>| {
            let sql = "SELECT id, of_kind, of_id, field, erasures, op_id FROM texts
                       WHERE ?1 IS NULL OR id = ?1";
            view.all(sql, [id], |row| {
                Ok(Text {
                    id: TextId(ulid(row, "id")?),
                    of: Obj {
                        kind: named(row, "of_kind", Kind::from_name)?,
                        id: ulid(row, "of_id")?,
                    },
                    field: row.get("field")?,
                    op: row.get("op_id")?,
                    erasures: row.get("erasures")?,
                    now: None,
                })
            })
        };
        let mut all = read(&DbView(tx), None)?;
        let known: BTreeMap<_, _> = {
            let all = read(&self.now, None)?.into_iter();
            all.map(|own| (own.id, own.erasures)).collect()
        };
        for own in &mut all {
            own.now = known.get(&own.id).copied();
        }
        Ok(all)
    }

    /// 消した文章を、今の内容に替える。今のDBになければ、記録にある分の全体を消す。控えのファイルも直して
    /// あれば、もう一度は消さない。一部だけを消した文章の、残りまで消さないため
    fn erase(
        &self,
        tx: &Transaction,
        act: &Acting,
        own: &Text,
        fixed: &mut Fixed,
    ) -> Result<(), StoreError> {
        let id = own.id.0.to_string();
        let lines = if own.now.is_some() {
            &self.ahead
        } else {
            &self.after
        };
        // 行の `erasures` は、その消去で何回目になったか
        let had = own.erasures.max(own.now.unwrap_or_default());
        let mut gone = lines
            .iter()
            .filter(|line| line["kind"] == "gone" && line["text"] == *id);
        let body = if gone.any(|line| line["erasures"].as_i64() > Some(had)) {
            ERASED.to_owned()
        } else if own.now > Some(own.erasures) {
            let sql = "SELECT body FROM texts WHERE id = ?1";
            self.now.0.query_row(sql, [&id], |row| row.get(0))?
        } else {
            return Ok(());
        };
        let sql =
            "UPDATE texts SET body = ?2, erasures = erasures + 1 WHERE id = ?1 AND body <> ?2";
        if tx.execute(sql, (&id, body))? == 0 {
            return Ok(());
        }
        tx.execute(
            "UPDATE requests SET input = NULL WHERE op_id = ?1",
            [&own.op],
        )?;
        let version = version_with(tx, own)?;
        act.tell(
            tx,
            EventKind::Redacted,
            own.of,
            version,
            Some(&own.field),
            None,
        )?;
        fixed.redacted += 1;
        Ok(())
    }
}

struct Text {
    id: TextId,
    of: Obj,
    field: String,
    /// 書いた操作
    op: String,
    /// 消した回数。控えの中と、今のDBのもの
    erasures: i64,
    now: Option<i64>,
}

/// その文章を使っている、最も新しい版。版に入らない文章なら、対象の今の版
fn version_with(conn: &Connection, own: &Text) -> Result<Option<Ver>, StoreError> {
    let sql = "SELECT max(version) FROM (
         SELECT version FROM goal_versions WHERE ?1 IN (outcome, scope, out_of_scope)
         UNION ALL SELECT version FROM task_versions
             WHERE ?1 IN (purpose, scope, out_of_scope, integrate_into)
         UNION ALL SELECT version FROM acceptance_conditions WHERE text = ?1
         UNION ALL SELECT version FROM question_versions WHERE ?1 IN (text, recommended_reason)
         UNION ALL SELECT version FROM question_options WHERE ?1 IN (label, text)
         UNION ALL SELECT version FROM document_versions WHERE ?1 IN (body, note)
         UNION ALL SELECT version FROM artifact_versions WHERE ?1 IN (place, digest))";
    let found: Option<u32> = conn.query_row(sql, [own.id.0.to_string()], |row| row.get(0))?;
    let now = version_of(DbView(conn).object(own.of)?.as_ref()).now;
    Ok(found.and_then(Ver::new).or(now))
}

/// 記録の行のうち、その対象が新しく送れなくなった分
fn shut_in(lines: &[Value], obj: Obj) -> Result<Vec<Audience>, StoreError> {
    let own = Ref::<String>::Wmh(obj, None, None).to_string();
    let all = lines
        .iter()
        .filter(|line| line["kind"] == "shut" && line["obj"] == *own);
    all.map(|line| {
        let external = line["external"].as_str().and_then(External::from_name);
        let (ai, external) = read_ai_value(&line["ai"])
            .zip(external)
            .ok_or_else(broken)?;
        Ok(Audience { ai, external })
    })
    .collect()
}

/// 戻す操作
struct Acting {
    op: OpId,
    by: ActorId,
    at: Time,
}

impl Acting {
    fn write(&self, tx: &Transaction, channel: &str) -> Result<(), StoreError> {
        let (op, by) = (self.op.0.to_string(), self.by.0.to_string());
        tx.execute(
            "INSERT INTO acts(op_id, by_actor, decided_by, channel, at)
             VALUES (?1, ?2, ?2, ?3, ?4)",
            (op, by, channel, number(self.at.0)?),
        )?;
        Ok(())
    }

    /// 当て直したことを、続きの変化として残す
    fn tell(
        &self,
        tx: &Transaction,
        kind: EventKind,
        obj: Obj,
        version: Option<Ver>,
        field: Option<&str>,
        values: Option<&[Told; 2]>,
    ) -> Result<(), StoreError> {
        let [from, to] = [0, 1].map(|at| event_value(values.map(|own| &own[at])).0);
        tx.execute(
            "INSERT INTO events(kind, obj_kind, obj_id, version, field, from_value, to_value, op_id)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            (
                kind.name(),
                obj.kind.name(),
                obj.id.to_string(),
                version.map(|own| own.number()),
                field,
                from,
                to,
                self.op.0.to_string(),
            ),
        )?;
        Ok(())
    }
}

/// 控えの後の記録についてDBが覚えていることは、戻さずに引き継ぐ。世代は新しくする
fn carry(now: &Connection, tx: &Transaction, generation: &str) -> Result<(), StoreError> {
    tx.execute("DELETE FROM backup_info", [])?;
    for table in ["notes", "unsaid", "troubles"] {
        tx.execute(&format!("DELETE FROM {table}"), [])?;
        let mut rows = now.prepare(&format!("SELECT * FROM {table}"))?;
        let marks = vec!["?"; rows.column_count()].join(", ");
        let count = rows.column_count();
        let mut rows = rows.query([])?;
        while let Some(row) = rows.next()? {
            let cells = (0..count).map(|at| row.get::<_, rusqlite::types::Value>(at));
            let cells = cells.collect::<Result<Vec<_>, _>>()?;
            let sql = format!("INSERT INTO {table} VALUES ({marks})");
            tx.execute(&sql, rusqlite::params_from_iter(cells))?;
        }
    }
    tx.execute("UPDATE meta SET generation = ?1", [generation])?;
    Ok(())
}

/// 今のDBへ、一度に書き戻す。途中で止まれば、前の内容のまま
fn write_back(from: &Connection, to: &mut Connection) -> Result<(), StoreError> {
    let copy = Copy::new(from, to)?;
    loop {
        match copy.step(PAGES)? {
            StepResult::Done => return Ok(()),
            StepResult::More => {
                #[cfg(test)]
                crate::stop::at("restore:writing");
            }
            _ => return Err(StoreError::Busy),
        }
    }
}

fn unavailable(why: &str) -> StoreError {
    StoreError::Unavailable(why.into())
}

/// 頼まれた場所の書き方で、控えの場所を示す
fn placed(own: Restored, from: Source) -> Restored {
    let Source::Place(place) = from else {
        return own;
    };
    let backup = Backup {
        place: place.into(),
        ..own.backup
    };
    Restored { backup, ..own }
}

/// 操作IDの記録に残す返事。場所は、名前だけを残す
fn reply(own: &Restored) -> Value {
    json!({
        "backup": to_note(&own.backup), "position": own.position.to_string(),
        "skipped": own.skipped, "visibility": own.visibility, "redacted": own.redacted,
        "previous": own.previous,
    })
}

fn read_reply(own: &Value) -> Option<Restored> {
    Some(Restored {
        backup: from_note(&own["backup"])?,
        position: Position::parse(own["position"].as_str()?)?,
        skipped: own["skipped"].as_bool()?,
        visibility: own["visibility"].as_u64()?,
        redacted: own["redacted"].as_u64()?,
        previous: own["previous"].as_str()?.into(),
    })
}
