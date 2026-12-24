//! 控えの操作。控えは対象ではないので、変わった対象の一覧は返さない。

use serde_json::{Value, json};
use wmh_rules::caller;
use wmh_rules::ids::Ulid;
use wmh_rules::refs::{Kind, Obj};
use wmh_rules::reject::Stop;
use wmh_store::{Backup, Database, Input, Preview, Restored, Source, Store, StoreError};

use crate::call::{Call, troubles};
use crate::refusal::Refusal;
use crate::reply::{Reply, reference};
use crate::stamp::rfc3339;
use crate::unsupported::DryRun;

/// 控えを作る。`to` があれば、ほかの場所に、控えの後の記録と一緒に書く
pub fn create(call: &Call) -> Result<Reply, Refusal> {
    if call.args.has("dry-run") {
        return Err(DryRun::Backup.into());
    }
    let mut fields = call.fields()?;
    let content = json!({"fields": fields.value()});
    let to = fields.text("to")?;
    fields.finish()?;
    if to.as_ref().is_some_and(|own| own.trim().is_empty()) {
        return Err(Refusal::invalid("控えを書く場所が空"));
    }
    let (request, store) = (call.request()?, call.store()?);
    let (source, conversation) = (request.source.as_ref(), &request.conversation);
    if let Some(refusal) = call.secret(&content["fields"], source, conversation) {
        return Err(refusal);
    }
    let input = Input::new("backup create", &content);
    let (own, met) = store.back_up(&request, &input, to.as_deref())?;
    Ok(Reply {
        warnings: troubles(&met).collect(),
        ..Reply::new(json!({"backup": shown(&own)}))
    })
}

/// 控えから戻す。番号か、ほかの場所のファイルの、どちらか一つで示す
pub fn restore(call: &Call) -> Result<Reply, Refusal> {
    let mut fields = call.fields()?;
    let content = json!({"fields": fields.value()});
    let (id, place) = (fields.text("backup")?, fields.text("place")?);
    let accept_loss = fields.flag("accept_loss")?.unwrap_or(false);
    fields.finish()?;
    let from = match (&id, &place) {
        (Some(id), None) => Source::Id(number(id)?),
        (None, Some(place)) if !place.trim().is_empty() => Source::Place(place),
        _ => {
            return Err(Refusal::invalid(
                "戻す控えを、backup（番号）か place（場所）の、どちらか一つで示す",
            ));
        }
    };
    let (request, store) = (call.request()?, call.store()?);
    let (source, conversation) = (request.source.as_ref(), &request.conversation);
    if let Some(refusal) = call.secret(&content["fields"], source, conversation) {
        return Err(refusal);
    }
    let input = Input::new("backup restore", &content);
    if call.args.has("dry-run") {
        let own = store.preview_restore(&request, &input, from, accept_loss)?;
        return Ok(match own.ok_or_else(missing)? {
            Preview::Tried(own, now) => tried(&own, now),
            Preview::Done(own) => restored(&own),
        });
    }
    let own = store.restore(&request, &input, from, accept_loss)?;
    Ok(restored(&own.ok_or_else(missing)?))
}

/// 戻したときの返事と同じ形。戻すまで決まらない、位置と、戻す前の内容の控えの場所は `null`。ほかに、今のDBの
/// 様子（`database`）と、前の位置が使えなくなること（`resync`）を足す
fn tried(own: &Restored, now: Database) -> Reply {
    let mut reply = restored(own);
    for name in ["position", "previous_place"] {
        reply.data[name] = Value::Null;
    }
    reply.data["database"] = now.name().into();
    reply.data["resync"] = true.into();
    for warning in &mut reply.warnings {
        if warning["code"] == "restore_may_miss" {
            let message = "今のDBが読めない。控えの場所の記録に書けなかったことがあれば、戻しても当て直せない";
            warning["message"] = message.into();
        }
    }
    let (numbers, reapplied) = (own.skipped, (own.visibility, own.redacted));
    let notes = [
        "試しただけで、まだ戻していない。--dry-run を外すと戻す".to_owned(),
        format!(
            "  戻る先: {} の控え（対象は{}件）",
            rfc3339(own.backup.at),
            own.backup.objects
        ),
        format!(
            "  当て直すもの: 公開範囲 {}件、消した文章 {}件",
            reapplied.0, reapplied.1
        ),
        match numbers {
            true => "  番号: 引き継げない対象があり、先の番号まで飛ばす".into(),
            false => "  番号: 引き継ぐ".into(),
        },
        match own.complete {
            true => "  控えの後の記録: そろっている".into(),
            false => {
                "  控えの後の記録: そろっていない。当て直せず、緩むか、消した文章が戻ることがある"
                    .into()
            }
        },
        match now {
            Database::Readable => "  今のDB: 読める。戻す前に、今の内容の控えを作る".into(),
            Database::Broken => "  今のDB: 読めない。ファイルは、控えの場所に移して残す".into(),
            Database::Missing => "  今のDB: ない".into(),
        },
        "  変化の位置: 世代が替わる。changes の前の位置は使えなくなり、読み直しになる".into(),
    ];
    reply.notes = notes.into();
    reply
}

fn restored(own: &Restored) -> Reply {
    let numbers = if own.skipped { "skipped" } else { "carried" };
    let mut warnings: Vec<Value> = troubles(&own.troubles).collect();
    if own.may_miss {
        let message = "今のDBが読めないまま、控えから戻した。控えの場所の記録に書けなかったことがあれば、\
                       当て直せていない";
        warnings.push(json!({"code": "restore_may_miss", "message": message}));
    }
    let data = json!({
        "backup": shown(&own.backup), "position": own.position.to_string(), "numbers": numbers,
        "reapplied": {"visibility": own.visibility, "redacted": own.redacted},
        "previous_place": own.previous, "complete": own.complete,
    });
    Reply {
        warnings,
        ..Reply::new(data)
    }
}

fn number(text: &str) -> Result<Ulid, Refusal> {
    Ulid::parse(text).ok_or_else(|| Refusal::invalid("控えの番号の形が違う"))
}

fn missing() -> Refusal {
    Refusal::new("not_found", "その控えがない")
}

pub fn list(call: &Call) -> Result<Reply, Refusal> {
    let store = asked(call)?;
    let own = store.backups()?;
    let items = own.items.iter().map(|(own, whole)| {
        let mut item = shown(own);
        // この控えより後の記録がそろっていて、今のDBが読めなくても、当て直せるか
        item["reapplicable"] = (*whole).into();
        item
    });
    let mut data = json!({"backups": items.collect::<Vec<_>>()});
    if !own.troubles.is_empty() {
        let troubles = own.troubles.iter();
        let troubles = troubles.map(|(own, at)| json!({"code": own.name(), "at": rfc3339(*at)}));
        data["troubles"] = troubles.collect::<Vec<_>>().into();
    }
    Ok(Reply::new(data))
}

pub fn verify(call: &Call) -> Result<Reply, Refusal> {
    let store = asked(call)?;
    let id = number(call.args.refs().first().unwrap_or(&""))?;
    let (own, problems) = store.verify(id)?.ok_or_else(missing)?;
    Ok(Reply::new(json!({
        "backup": shown(&own), "good": problems.is_empty(), "problems": problems,
    })))
}

/// 読む相手の渡し方を確かめる（WMH-40）。今のDBが読めなくても、控えは見られるようにする
fn asked(call: &Call) -> Result<Store, Refusal> {
    let (given, store) = (call.given()?, call.store()?);
    match store.read(|view| Ok::<_, StoreError>(caller(view, &given).map(drop))) {
        Ok(Err(Stop::Reject(reject))) => Err(reject.into()),
        _ => Ok(store),
    }
}

fn shown(own: &Backup) -> Value {
    let by = own.by.map(|id| Obj {
        kind: Kind::Actor,
        id: id.0,
    });
    json!({
        "id": own.id.to_string(), "at": rfc3339(own.at),
        "by": by.map(|own| reference(own, None)), "place": own.place, "schema": own.schema,
        "position": own.position.to_string(), "objects": own.objects,
    })
}
