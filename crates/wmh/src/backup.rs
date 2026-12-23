//! 控えの操作。控えは対象ではないので、変わった対象の一覧は返さない。

use serde_json::{Value, json};
use wmh_rules::caller;
use wmh_rules::ids::Ulid;
use wmh_rules::refs::{Kind, Obj};
use wmh_rules::reject::Stop;
use wmh_store::{Backup, Input, Store, StoreError};

use crate::call::Call;
use crate::refusal::Refusal;
use crate::reply::{Reply, reference};
use crate::stamp::rfc3339;
use crate::unsupported::Part;

/// 控えを作る。`to` があれば、ほかの場所に、控えの後の記録と一緒に書く
pub fn create(call: &Call) -> Result<Reply, Refusal> {
    if call.args.has("dry-run") {
        return Err(Part::BackupDryRun.into());
    }
    let mut fields = call.fields()?;
    let content = json!({"fields": fields.value()});
    let to = fields.text("to")?;
    fields.finish()?;
    if to.as_ref().is_some_and(|own| own.trim().is_empty()) {
        return Err(Refusal::invalid("控えを書く場所が空"));
    }
    let (request, store) = (call.request()?, call.store()?);
    let input = Input::new("backup create", &content);
    let own = store.back_up(&request, &input, to.as_deref())?;
    Ok(Reply::new(json!({"backup": shown(&own)})))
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
    let id = call.args.refs().first().and_then(|own| Ulid::parse(own));
    let id = id.ok_or_else(|| Refusal::invalid("控えの番号の形が違う"))?;
    let (own, problems) = store
        .verify(id)?
        .ok_or_else(|| Refusal::new("not_found", "その番号の控えがない"))?;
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
