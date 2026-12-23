//! 変化（`changes`）と、一つの対象の履歴（`history`）。

use std::thread::sleep;
use std::time::{Duration, Instant};

use serde_json::{Value as Json, json};
use wmh_rules::change::{EventKind, Value};
use wmh_rules::ids::Ver;
use wmh_rules::refs::{Kind, Obj, Ref};
use wmh_rules::reject::Reason;
use wmh_rules::{Given, Reader, View, audience_of, caller};
use wmh_store::{DbView, Position, Recorded, Store};

use super::page::{Item, Page, actor_ref, broken, is_limited, versions};
use super::{deliver, is_ai, limit, parse};
use crate::call::Call;
use crate::refusal::Refusal;
use crate::reply::{Reply, reference};
use crate::stamp::rfc3339;
use crate::value_file::{ValueFile, ai_json};

/// `--wait` の上限の秒数
const MOST_WAIT: u64 = 3600;

/// 絞り込みと、読む相手
struct Asked {
    given: Given,
    kinds: Option<Vec<EventKind>>,
    limit: u32,
}

/// 一度に読んだ変化
struct Found {
    items: Vec<Json>,
    withheld: usize,
    limited: usize,
    position: Position,
}

/// 位置の後の変化。`--after` がなければ、今の位置だけを返す
pub fn changes(call: &Call) -> Result<Reply, Refusal> {
    let after = call.args.read("after", Position::parse)?;
    let kinds = call.args.read("type", |own| {
        own.split(',').map(EventKind::from_name).collect()
    })?;
    let wait = call.args.read("wait", |own| {
        own.parse().ok().filter(|own| *own <= MOST_WAIT)
    })?;
    let asked = Asked {
        given: call.given()?,
        kinds,
        limit: limit(call)? as u32,
    };
    let (store, settings) = call.store_and_settings()?;
    let Some(after) = after else {
        if wait.is_some() {
            return Err(Refusal::invalid("--wait には、--after が要る"));
        }
        let now = store.read(|view| {
            caller(view, &asked.given)?;
            Ok::<_, Refusal>(view.position()?)
        })?;
        return Ok(Reply::new(
            json!({"position": now.to_string(), "items": []}),
        ));
    };
    let wait = Duration::from_secs(wait.unwrap_or(0));
    let found = watch(&store, after, &asked, wait, settings.changes_interval)?;
    let position = found.position.to_string();
    Ok(Reply {
        limited: found.limited,
        withheld: found.withheld,
        next: (found.limited > 0).then(|| position.clone()),
        ..Reply::new(json!({"position": position, "items": found.items}))
    })
}

/// 返せる変化があるか、`wait` を過ぎるまで、間を置いて見る。
///
/// 見るたびに読み終えるので、待っている間は、鍵も読みの取引も持たない。合わなかった分は、次から調べない
fn watch(
    store: &Store,
    mut after: Position,
    asked: &Asked,
    wait: Duration,
    interval: Duration,
) -> Result<Found, Refusal> {
    let deadline = Instant::now() + wait;
    let mut withheld = 0;
    loop {
        let found = store.read(|view| read(view, after, asked));
        let left = deadline.saturating_duration_since(Instant::now());
        match found {
            Ok(mut found) => {
                withheld += found.withheld;
                if !found.items.is_empty() || found.limited > 0 || left.is_zero() {
                    found.withheld = withheld;
                    return Ok(found);
                }
                after = found.position;
            }
            // ほかの書き込みと重なっただけなら、次に見る
            Err(busy) if busy.code == "busy" && !left.is_zero() => {}
            Err(other) => return Err(other),
        }
        sleep(left.min(interval));
    }
}

fn read(view: &DbView, after: Position, asked: &Asked) -> Result<Found, Refusal> {
    let reader = caller(view, &asked.given)?.reader;
    let own = view.changes(after, asked.kinds.as_deref(), asked.limit)?;
    let mut found = Found {
        items: Vec::new(),
        withheld: 0,
        limited: own.remaining as usize,
        position: own.position,
    };
    for own in own.items {
        let object = view.object(own.event.obj)?.ok_or_else(broken)?;
        // 公開範囲と消去の変化は、受けた側が写しを片付ける合図なので、送れない相手にも、参照だけを示す
        let always = matches!(own.event.kind, EventKind::Visibility | EventKind::Redacted);
        if always || audience_of(view, &object)?.readable(&reader) {
            found.items.push(change(view, &reader, own)?);
        } else {
            found.withheld += 1;
        }
    }
    Ok(found)
}

/// 1件の変化。題も要点も含まない。
///
/// 発端には、パスや見出しのような、人の書いた文字が入ることがある。AIには、制限のあるものを出さない。
/// 変化を見ただけで、会話の値が厳しくならないようにするため（WMH-39）
fn change(view: &DbView, reader: &Reader, own: Recorded) -> Result<Json, Refusal> {
    let mut page = Page::new(view, reader);
    let mut source = match own.origin {
        Some(origin) => page.words("source", origin)?,
        None => None,
    };
    if is_ai(reader) && page.values.iter().any(is_limited) {
        source = None;
        page.hidden = vec!["source"];
    }
    let mut value = json!({
        "ref": named(own.event.obj, own.event.version), "type": own.event.kind.name(),
        "source": source.map(|own| own.to_string()), "actor": actor_ref(own.act.by),
        "op": own.act.op.0.to_string(), "at": rfc3339(own.act.at),
    });
    if !page.hidden.is_empty() {
        value["hidden"] = page.hidden.into();
    }
    Ok(value)
}

/// 変わった対象の参照。実行と報告の履歴にはTaskの版が付くが、参照には版がない
fn named(obj: Obj, version: Option<Ver>) -> String {
    let versioned = !matches!(
        obj.kind,
        Kind::Actor | Kind::Project | Kind::Run | Kind::Report
    );
    reference(obj, version.filter(|_| versioned))
}

/// 対象を開くのと同じに扱う。題の移り変わりや理由を返すので、値を会話の値のファイルに書き足す（WMH-34）
pub fn history(call: &Call) -> Result<Reply, Refusal> {
    let asked = call.args.refs().first().copied().unwrap_or_default();
    let (obj, version) = match parse(asked)? {
        Ref::Wmh(obj, version, None) => (obj, version),
        _ => return Err(Refusal::invalid("対象は、wmh:<種類>/<ID> の形で渡す")),
    };
    let after = call.args.read("after", Position::parse)?;
    let limit = limit(call)? as u32;
    let (given, file, store) = (call.given()?, ValueFile::read(), call.store()?);
    let mut reply = Reply::new(Json::Null);
    let (reader, item) = store.read(|view| {
        let reader = caller(view, &given)?.reader;
        let object = view.object(obj)?.ok_or(Reason::NotFound)?;
        let audience = audience_of(view, &object)?;
        if !audience.readable(&reader) {
            return Err(Reason::Withheld.into());
        }
        let now = versions(&object).now;
        if version.is_some() && version != now {
            return Err(Refusal::invalid("履歴は、版ごとには分けられない"));
        }
        let own = view.history(obj, after, limit)?;
        reply.limited = own.remaining as usize;
        reply.next = (own.remaining > 0).then(|| own.position.to_string());
        let (mut events, mut values) = (Vec::new(), vec![audience.ai]);
        for own in own.items {
            let mut page = Page::new(view, &reader);
            events.push(event(&mut page, own)?);
            for value in page.values {
                if !values.contains(&value) {
                    values.push(value);
                }
            }
        }
        let item = Item {
            json: json!({"ref": asked, "events": events}),
            own: reference(obj, now),
            values,
        };
        Ok::<_, Refusal>((reader, item))
    })?;
    let limited = item.is_limited();
    let (mut items, warnings) = deliver(vec![item], &reader, &file);
    reply.data = items.pop().ok_or_else(broken)?;
    if limited && reply.data["status"] == "unavailable" {
        return Err(Refusal {
            rule: Some(34),
            ..Refusal::new("unavailable", "会話の値のファイルに書き足せない")
        });
    }
    reply.warnings = warnings;
    Ok(reply)
}

/// 履歴の1件。`source` は、その操作の発端
fn event(page: &mut Page, own: Recorded) -> Result<Json, Refusal> {
    let (event, act) = (own.event, own.act);
    let mut value = json!({
        "at": rfc3339(act.at), "type": event.kind.name(), "ref": named(event.obj, event.version),
        "actor": actor_ref(act.by), "decided_by": actor_ref(act.decided_by),
        "op": act.op.0.to_string(), "source": page.source(act)?,
        "from": end(page, "from", event.from)?, "to": end(page, "to", event.to)?,
        "reason": page.text("reason", event.reason)?,
    });
    if let Some(field) = event.field {
        value["field"] = field.name().into();
    }
    if let Some(proxy) = page.proxy(act, Some(event.obj))? {
        value["proxy"] = proxy.into();
    }
    if !page.hidden.is_empty() {
        value["hidden"] = std::mem::take(&mut page.hidden).into();
    }
    Ok(value)
}

/// 前か後の値を、文字にする
fn end(page: &mut Page, name: &'static str, own: Option<Value>) -> Result<Option<String>, Refusal> {
    Ok(Some(match own {
        None => return Ok(None),
        Some(Value::Text(id)) => return page.text(name, Some(id)),
        // Actorは、担当などと同じに、参照だけなら示す
        Some(Value::Obj(obj)) if obj.kind == Kind::Actor => reference(obj, None),
        Some(Value::Obj(obj)) => return page.link(name, Some(obj)),
        Some(Value::State(state)) => state.name().into(),
        Some(Value::Version(version)) => version.number().to_string(),
        Some(Value::Audience(own)) => {
            json!({"ai": ai_json(&own.ai), "external": own.external.name()}).to_string()
        }
        Some(Value::Flag(own)) => own.to_string(),
        Some(Value::Record(id)) => id.to_string(),
    }))
}
