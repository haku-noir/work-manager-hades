//! すべての内容を、ファイルに書き出す操作。

use serde_json::json;
use wmh_store::Input;

use crate::call::{Call, troubles};
use crate::refusal::Refusal;
use crate::reply::Reply;
use crate::unsupported::DryRun;

pub fn run(call: &Call) -> Result<Reply, Refusal> {
    if call.args.has("dry-run") {
        return Err(DryRun::Export.into());
    }
    let mut fields = call.fields()?;
    let content = json!({"fields": fields.value()});
    let to = fields.text("to")?;
    fields.finish()?;
    let to = to.filter(|own| !own.trim().is_empty());
    let to = to.ok_or_else(|| {
        let own = Refusal::lacking("to", "書き出すファイルがない", "まだないファイル");
        own.with_ways(call.args.operation, |_| false)
    })?;
    let (request, store) = (call.request()?, call.store()?);
    let (source, conversation) = (request.source.as_ref(), &request.conversation);
    if let Some(refusal) = call.secret(&content["fields"], source, conversation) {
        return Err(refusal);
    }
    let (own, met) = store.export(&request, &Input::new("export", &content), &to)?;
    Ok(Reply {
        warnings: troubles(&met).collect(),
        ..Reply::new(json!({
            "place": to, "at": own.at, "schema": own.schema, "objects": own.objects,
            "bytes": own.bytes, "sha256": own.sha256,
        }))
    })
}
