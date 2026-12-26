//! 本文を消す操作。消したい文字列は、標準入力から受け取り、返事にも、記録にも、知らせの文にも出さない。

use std::io::Read;

use serde_json::{Value, json};
use wmh_rules::change::WarningCode;
use wmh_rules::refs::{Kind, Obj, Ref};
use wmh_store::{ERASED, Input, What, Words};

use crate::call::{Call, troubles};
use crate::refusal::{Refusal, warning};
use crate::reply::{Reply, reference};
use crate::stamp::rfc3339;

pub fn run(call: &Call) -> Result<Reply, Refusal> {
    let mut fields = call.fields()?;
    let given = call.args.value("match");
    let content = json!({"fields": fields.value(), "match": given.is_some()});
    let (reason, target) = (fields.text("reason")?, fields.text("target")?);
    fields.finish()?;
    let count = call.args.read("count", |own| own.parse().ok())?;
    let looks = call.args.has("dry-run");
    let reason = reason.filter(|own| !own.trim().is_empty());
    if reason.is_none() && !looks {
        let hint = "なぜ消すか。消す文字列は書かない";
        let own = Refusal::lacking("reason", "理由がない", hint);
        return Err(own.with_ways(call.args.operation, |_| false));
    }
    let words = match (given, &target) {
        (Some("-"), None) if call.args.value("input") == Some("-") => {
            let why = "標準入力は一つだけ。--input は、ファイルで渡す";
            return Err(Refusal::invalid(why));
        }
        (Some("-"), None) => Some(read_words()?),
        (None, Some(_)) => None,
        // 引数に書かれた文字列は、受け取らない。命令の履歴に残るため
        (Some(_), None) => {
            let why = "消す文字列は、引数に書かず、標準入力から渡す（--match -）";
            return Err(Refusal::invalid(why));
        }
        _ => {
            let why = "消すものを、--match - か --target の、どちらか一つで示す";
            return Err(Refusal::invalid(why));
        }
    };
    if words.is_none() && count.is_some() {
        return Err(Refusal::invalid("--count は、--match と一緒に使う"));
    }
    let what = match (&words, &target) {
        (Some(words), _) => What::Words { words, count },
        (None, target) => {
            let own = target.as_deref().and_then(version);
            let bad =
                "消す対象は、wmh:report/<ID>、wmh:doc/<ID>@<版>、wmh:artifact/<ID>@<版> のどれか";
            let (obj, version) = own.ok_or_else(|| Refusal::invalid(bad))?;
            What::Target(obj, version)
        }
    };
    let (request, store) = (call.request()?, call.store()?);
    let (source, conversation) = (request.source.as_ref(), &request.conversation);
    if let Some(refusal) = call.secret(&content["fields"], source, conversation) {
        return Err(refusal);
    }
    let own = match looks {
        true => store.look_to_redact(&request, &what)?,
        false => {
            let input = Input::new("redact", &content);
            store.redact(&request, &input, &what, reason.as_deref())?
        }
    };

    let found = own.found.iter().map(|own| {
        json!({"ref": reference(own.obj, own.version), "field": own.field, "count": own.count})
    });
    let outside = own
        .outside
        .iter()
        .map(|own| json!({"kind": own.kind.name(), "place": own.place, "at": rfc3339(own.at)}));
    let mut warnings: Vec<Value> = Vec::new();
    let mut warn = |code: &str, message: &str| {
        warnings.push(json!({"code": code, "message": message}));
    };
    if own.lost {
        let message = "この操作の最初の結果が失われている。空の項目は、なかったという意味ではない（0 と false も同じ）";
        warn("result_lost", message);
    }
    let sent = "AIに送った分は消えない。秘密そのものを無効にしてください";
    let named = "プロバイダの名前か、控えを写した場所の名前にも、同じ文字列がある。文章ではないので、消せない";
    let revoke = WarningCode::RevokeSecret.name();
    match (own.erased || own.lost, own.elsewhere) {
        (true, true) => warn(revoke, &format!("{named}。{sent}")),
        (true, false) => warn(revoke, sent),
        (false, true) => warn(revoke, named),
        (false, false) => {}
    }
    if own.unnoted {
        let code = WarningCode::BackupNoteFailed;
        warn(code.name(), warning(code));
    }
    warnings.extend(troubles(&own.troubles));
    Ok(Reply {
        warnings,
        ..Reply::new(json!({
            "found": found.collect::<Vec<_>>(), "erased": own.erased, "pending": own.pending,
            "backups_erased": own.backups, "outside": outside.collect::<Vec<_>>(),
        }))
    })
}

/// 本文を持つ対象と版
fn version(text: &str) -> Option<(Obj, Option<wmh_rules::ids::Ver>)> {
    match Ref::parse(text)? {
        Ref::Wmh(obj, version, None) => match (obj.kind, version) {
            (Kind::Report, None) | (Kind::Doc | Kind::Artifact, Some(_)) => Some((obj, version)),
            _ => None,
        },
        _ => None,
    }
}

fn read_words() -> Result<Words, Refusal> {
    let mut bytes = Vec::new();
    let read = std::io::stdin().read_to_end(&mut bytes);
    let text = read.ok().and_then(|_| String::from_utf8(bytes).ok());
    let text = text.ok_or_else(|| Refusal::invalid("標準入力を、UTF-8の文章として読めない"))?;
    Words::new(&text).ok_or_else(|| {
        Refusal::invalid(format!("消す文字列がないか、消した跡の「{ERASED}」の一部"))
    })
}
