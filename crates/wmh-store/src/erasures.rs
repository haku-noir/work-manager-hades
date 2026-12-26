//! 済んだ消去の記録（docs/detail.md 8章、12章）。操作IDの記録（`requests`）に残し、控えの後の記録にも、同じ
//! 内容の行を足す。送り直しへの返事と、控えから戻した後の「消した」という変化は、ここから作る。
//!
//! 消した文字列、理由、入力の照合値は入れない。

use std::collections::{BTreeMap, BTreeSet};

use rusqlite::Connection;
use serde_json::{Value, json};
use wmh_rules::change::EventKind;
use wmh_rules::ids::{ActorId, OpId, Ulid, Ver};
use wmh_rules::refs::{Kind, Obj};
use wmh_rules::{Request, View};

use crate::codec::{broken, number, ulid};
use crate::{DbView, StoreError};

/// 消したという変化の、対象、版、項目
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Mark {
    pub obj: Obj,
    pub version: Option<Ver>,
    pub field: String,
}

impl Mark {
    pub fn json(&self) -> Value {
        json!({"kind": self.obj.kind.name(), "id": self.obj.id.to_string(),
               "version": self.version.map(Ver::number), "field": self.field})
    }

    pub fn read(own: &Value) -> Option<Self> {
        Some(Self {
            obj: Obj {
                kind: Kind::from_name(own["kind"].as_str()?)?,
                id: Ulid::parse(own["id"].as_str()?)?,
            },
            version: match &own["version"] {
                Value::Null => None,
                own => Some(Ver::new(own.as_u64()?)?),
            },
            field: own["field"].as_str()?.into(),
        })
    }
}

/// 消したか、消したことを当て直した操作の記録
pub(crate) struct Erasure {
    pub op: String,
    /// 誰が、誰に見せるために、何をしたかの照合値
    who: Vec<u8>,
    /// `requests` の返事。消去なら `erased`、戻す操作なら `restored` と、当て直した所（`told`）、その元の操作
    /// （`covers`）
    pub reply: Value,
}

/// 誰が、いつ行ったか。返事と一緒に残す
pub(crate) fn act(request: &Request, by: Option<ActorId>) -> Result<Value, StoreError> {
    Ok(
        json!({"by": by.map(|own| own.0.to_string()), "at": number(request.at.0)?,
              "channel": request.channel.name()}),
    )
}

/// 控えの後の記録に足す行。確定した後にだけ書く
pub(crate) fn line(op: OpId, who: &[u8], reply: &Value) -> String {
    let who: String = who.iter().map(|own| format!("{own:02x}")).collect();
    json!({"kind": "erased", "op": op.0.to_string(), "who": who, "reply": reply}).to_string()
}

impl Erasure {
    fn read_line(own: &Value) -> Option<Self> {
        let who = own["who"].as_str().filter(|_| own["kind"] == "erased")?;
        let who = (0..who.len()).step_by(2).map(|at| {
            let own = who.get(at..at + 2)?;
            u8::from_str_radix(own, 16).ok()
        });
        Some(Self {
            op: own["op"].as_str()?.into(),
            who: who.collect::<Option<_>>()?,
            reply: own["reply"].clone(),
        })
    }

    pub fn is_redaction(&self) -> bool {
        !self.reply["erased"].is_null()
    }

    pub fn who(&self) -> Result<[u8; 32], StoreError> {
        self.who[..].try_into().map_err(|_| broken())
    }

    /// 済んだ記録を失った消去のうち、この操作が代わりに知らせたもの
    pub fn covers(&self) -> impl Iterator<Item = &str> {
        let all = self.reply["covers"].as_array().into_iter().flatten();
        all.filter_map(Value::as_str)
    }

    /// 消した所
    pub fn marks(&self) -> Result<Vec<Mark>, StoreError> {
        let all = match self.is_redaction() {
            true => &self.reply["erased"]["found"],
            false => &self.reply["told"],
        };
        let all = all.as_array().into_iter().flatten();
        all.map(|own| Mark::read(own).ok_or_else(broken)).collect()
    }
}

/// 今のDBと、控えの後の記録の行にある、済んだ消去のすべて。古い順。同じ操作は一つにする
pub(crate) fn known(now: Option<&Connection>, lines: &[Value]) -> Result<Vec<Erasure>, StoreError> {
    let mut all: BTreeMap<String, Erasure> = BTreeMap::new();
    for own in lines.iter().filter_map(Erasure::read_line) {
        all.insert(own.op.clone(), own);
    }
    if let Some(conn) = now {
        let sql = "SELECT op_id, who, reply FROM requests
                   WHERE coalesce(json_extract(reply, '$.erased'), json_extract(reply, '$.told'))
                         IS NOT NULL";
        let own = DbView(conn).all(sql, [], |row| {
            let reply: String = row.get("reply")?;
            Ok(Erasure {
                op: row.get("op_id")?,
                who: row.get("who")?,
                reply: serde_json::from_str(&reply).map_err(|_| broken())?,
            })
        })?;
        all.extend(own.into_iter().map(|own| (own.op.clone(), own)));
    }
    let mut all: Vec<_> = all.into_values().collect();
    all.sort_by_key(|own| own.reply["act"]["at"].as_i64());
    Ok(all)
}

/// 戻す内容（`tx`）に、まだない「消した」という変化を、元の操作のまま足す。足した所を返す。
///
/// 操作と、対象、版、項目で見分けるので、何度戻しても重ならない。戻した内容にない対象のものも、参照だけの
/// 変化として足す。消した人が戻した内容にいなければ、戻す人の名にする
pub(crate) fn tell(
    tx: &Connection,
    now: Option<&Connection>,
    all: &[Erasure],
    (restoring, restorer): (OpId, ActorId),
) -> Result<BTreeSet<Mark>, StoreError> {
    let mut told = BTreeSet::new();
    for own in all {
        let sql = "SELECT obj_kind AS kind, obj_id AS id, version, field FROM events
                   WHERE op_id = ?1 AND kind = ?2";
        let seen = DbView(tx).all(sql, (&own.op, EventKind::Redacted.name()), |row| {
            let version: Option<u64> = row.get("version")?;
            let kind = row.get::<_, String>("kind")?;
            Ok(Mark {
                obj: Obj {
                    kind: Kind::from_name(&kind).ok_or_else(broken)?,
                    id: ulid(row, "id")?,
                },
                version: version.and_then(Ver::new),
                field: row.get("field")?,
            })
        })?;
        let mut marks = own.marks()?;
        marks.retain(|own| !seen.contains(own));
        if marks.is_empty() {
            continue;
        }
        // 同じ操作の送り直しなら、操作の行は、この後に書く
        if own.op != restoring.0.to_string() {
            write_act(tx, own, restorer)?;
        }
        for mark in marks {
            let reason = reason(tx, now, own, mark.obj)?;
            crate::redact::tell(tx, &own.op, mark.obj, mark.version, &mark.field, &reason)?;
            told.insert(mark);
        }
    }
    Ok(told)
}

fn write_act(tx: &Connection, own: &Erasure, restorer: ActorId) -> Result<(), StoreError> {
    let act = &own.reply["act"];
    let id = act["by"]
        .as_str()
        .and_then(Ulid::parse)
        .ok_or_else(broken)?;
    let id = Obj {
        kind: Kind::Actor,
        id,
    };
    let by = match DbView(tx).object(id)? {
        Some(_) => id.id,
        None => restorer.0,
    };
    let (at, channel) = act["at"]
        .as_i64()
        .zip(act["channel"].as_str())
        .ok_or_else(broken)?;
    tx.execute(
        "INSERT OR IGNORE INTO acts(op_id, by_actor, decided_by, channel, at)
         VALUES (?1, ?2, ?2, ?3, ?4)",
        (&own.op, by.to_string(), channel, at),
    )?;
    Ok(())
}

/// 消した理由。今のDBにあれば、戻す内容へ、同じIDのまま写す。対象がなければ、置く所がない
fn reason(
    tx: &Connection,
    now: Option<&Connection>,
    own: &Erasure,
    of: Obj,
) -> Result<Option<String>, StoreError> {
    let Some(now) = now.filter(|_| own.is_redaction()) else {
        return Ok(None);
    };
    if DbView(tx).object(of)?.is_none() {
        return Ok(None);
    }
    type Text = (String, String, Option<String>, Option<String>, i64);
    let sql = "SELECT id, body, ai, external, erasures FROM texts
               WHERE op_id = ?1 AND of_kind = ?2 AND of_id = ?3 AND field = 'reason'";
    let (kind, id) = (of.kind.name(), of.id.to_string());
    let found = DbView(now).all(sql, (&own.op, kind, &id), |row| {
        let own: Text = (
            row.get("id")?,
            row.get("body")?,
            row.get("ai")?,
            row.get("external")?,
            row.get("erasures")?,
        );
        Ok(own)
    })?;
    let Some((text, body, ai, external, erasures)) = found.into_iter().next() else {
        return Ok(None);
    };
    tx.execute(
        "INSERT OR IGNORE INTO
             texts(id, of_kind, of_id, field, body, ai, external, erasures, op_id)
         VALUES (?1, ?2, ?3, 'reason', ?4, ?5, ?6, ?7, ?8)",
        (&text, kind, &id, body, ai, external, erasures, &own.op),
    )?;
    Ok(Some(text))
}

/// 操作IDの記録を、まだなければ足す。`except` は、これから自分で書く操作
pub(crate) fn remember(tx: &Connection, all: &[Erasure], except: OpId) -> Result<(), StoreError> {
    let except = except.0.to_string();
    for own in all.iter().filter(|own| own.op != except) {
        tx.execute(
            "INSERT OR IGNORE INTO requests(op_id, who, reply) VALUES (?1, ?2, ?3)",
            (&own.op, &own.who, own.reply.to_string()),
        )?;
    }
    Ok(())
}
