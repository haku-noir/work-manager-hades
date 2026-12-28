//! 変化（`changes`）と、一つの対象の履歴（`history`）。

use std::thread::sleep;
use std::time::{Duration, Instant};

use serde_json::{Value as Json, json};
use wmh_rules::change::{EventKind, Field, Value};
use wmh_rules::ids::RefId;
use wmh_rules::refs::{Kind, Obj, Ref};
use wmh_rules::{Audience, Given, Reader, View, audience_of, caller};
use wmh_store::{DbView, Position, Recorded, Shown};

use super::grants::content;
use super::page::{self, Item, Page, actor_ref, broken, is_limited, versions};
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

/// 位置の後の変化。`--after` がなければ、今の位置だけを返す。種類で絞ったときは、送れないものの件数を示さない
/// （WMH-17）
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
        return Ok(Reply {
            untold: asked.kinds.is_some(),
            ..Reply::new(json!({"position": now.to_string(), "items": []}))
        });
    };
    let wait = Duration::from_secs(wait.unwrap_or(0));
    let interval = settings.changes_interval;
    let look = |after| store.read(|view| read(view, after, &asked));
    let found = watch(after, wait, interval, Instant::now, sleep, look)?;
    let position = found.position.to_string();
    Ok(Reply {
        limited: found.limited,
        withheld: found.withheld,
        untold: asked.kinds.is_some(),
        next: (found.limited > 0).then(|| position.clone()),
        ..Reply::new(json!({"position": position, "items": found.items}))
    })
}

/// 返せる変化があるか、`wait` を過ぎるまで、間を置いて `read` で見る。
///
/// 見るたびに読み終えるので、待っている間は、鍵も読みの取引も持たない。合わなかった分は、次から調べない
fn watch(
    mut after: Position,
    wait: Duration,
    interval: Duration,
    now: impl Fn() -> Instant,
    sleep: impl Fn(Duration),
    mut read: impl FnMut(Position) -> Result<Found, Refusal>,
) -> Result<Found, Refusal> {
    let deadline = now() + wait;
    let mut withheld = 0;
    loop {
        let found = read(after);
        let left = deadline.saturating_duration_since(now());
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

/// 種類で絞ったときは、送れるものだけで、上限と残りを数える。送れない変化があったことを、残りと位置から
/// 分からなくするため（WMH-17）。絞らなければ、送れないものの件数を示し、上限にも数える
fn read(view: &DbView, after: Position, asked: &Asked) -> Result<Found, Refusal> {
    let reader = caller(view, &asked.given)?.reader;
    let shows = |kind, obj| shows(view, &reader, kind, obj);
    let own = match &asked.kinds {
        Some(kinds) => view.changes_shown(after, kinds, asked.limit, shows)?,
        None => view.changes(after, None, asked.limit)?,
    };
    let mut found = Found {
        items: Vec::new(),
        withheld: 0,
        limited: own.remaining as usize,
        position: own.position,
    };
    for own in own.items {
        if shows(own.event.kind, own.event.obj)?.includes(own.act.op) {
            found.items.push(change(view, &reader, own)?);
        } else {
            found.withheld += 1;
        }
    }
    Ok(found)
}

/// 対象の、ある種類の変化のうち、示してよいもの。今の公開範囲で決める。
///
/// 公開範囲と消去の変化は、受けた側が写しを片付ける合図なので、送れない相手にも、参照だけを示す。
/// 状態、回答、受入の変化は、待っている人に判断があったと知らせる合図なので、索引を読む製品には、どこにも送れない
/// 対象でも、参照だけを示す。対象を作った操作のものは、作っただけで参照が出ないように、示さない（WMH-17）
fn shows(view: &DbView, reader: &Reader, kind: EventKind, obj: Obj) -> Result<Shown, Refusal> {
    let judged = *reader == Reader::Index
        && matches!(
            kind,
            EventKind::State | EventKind::Answer | EventKind::Acceptance
        );
    Ok(match (kind, view.object(obj)?) {
        // 控えから戻して、対象が失われていることもある
        (EventKind::Redacted, _) | (EventKind::Visibility, Some(_)) => Shown::All,
        (_, Some(object)) if audience_of(view, &object)?.readable(reader) => Shown::All,
        (_, Some(object)) if judged => Shown::Except(object.made().op),
        (_, Some(_)) => Shown::Nothing,
        (_, None) if judged => Shown::All,
        (_, None) => return Err(broken()),
    })
}

/// 1件の変化。題も要点も含まない。
///
/// 発端には、パスや見出しのような、人の書いた文字が入ることがある。AIには、制限のあるものを出さない。
/// 変化を見ただけで、会話の値が厳しくならないようにするため（WMH-39）
fn change(view: &DbView, reader: &Reader, own: Recorded) -> Result<Json, Refusal> {
    // 受け取る側は、対象を開き直した値で絞る。失われた対象は開けないので、すべてに送れるものだけにする
    let object = view.object(own.event.obj)?;
    let audience = object.map(|own| audience_of(view, &own)).transpose()?;
    let audience = audience.unwrap_or_else(Audience::unrestricted);
    let mut page = Page::new(view, reader, &audience);
    let mut source = match own.origin {
        Some(origin) => page.origin(origin)?,
        None => None,
    };
    if is_ai(reader) && page.values.iter().any(is_limited) {
        source = None;
        page.hidden = vec!["source"];
    }
    let mut value = json!({
        "ref": reference(own.event.obj, own.event.version), "type": own.event.kind.name(),
        "source": source.map(|own| own.to_string()), "actor": actor_ref(own.act.by),
        "op": own.act.op.0.to_string(), "at": rfc3339(own.act.at),
    });
    if !page.hidden.is_empty() {
        value["hidden"] = page.hidden.into();
    }
    Ok(value)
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
        let object = page::given(view, &reader, obj)?;
        let audience = audience_of(view, &object)?;
        let now = versions(&object).now;
        if version.is_some() && version != now {
            return Err(Refusal::invalid("履歴は、版ごとには分けられない"));
        }
        let own = view.history(obj, after, limit)?;
        reply.limited = own.remaining as usize;
        reply.next = (own.remaining > 0).then(|| own.position.to_string());
        let (mut events, mut values) = (Vec::new(), vec![audience.ai.clone()]);
        for own in own.items {
            let mut page = Page::new(view, &reader, &audience);
            events.push(event(view, &mut page, own)?);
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
            ..Refusal::new(
                "unavailable",
                "会話の値のファイルを読めないか、書き足せない",
            )
        });
    }
    reply.warnings = warnings;
    Ok(reply)
}

/// 履歴の1件。`source` は、その操作の発端
fn event(view: &DbView, page: &mut Page, own: Recorded) -> Result<Json, Refusal> {
    let (event, act) = (own.event, own.act);
    // 権利か許可を任せた変化と、終わらせた変化は、`from` か `to` が、その番号
    let handed = match (event.kind, &event.from, &event.to) {
        (EventKind::Rights, Some(Value::Record(id)), _)
        | (EventKind::Rights, _, Some(Value::Record(id))) => Some(*id),
        _ => None,
    };
    // `link` で結んだものは、参照の行を指す
    let links = event.kind == EventKind::Link && event.field == Some(Field::Reference);
    let mut value = json!({
        "at": rfc3339(act.at), "type": event.kind.name(), "ref": reference(event.obj, event.version),
        "actor": actor_ref(act.by), "decided_by": actor_ref(act.decided_by),
        "op": act.op.0.to_string(), "source": page.source(act)?,
        "from": end(page, "from", event.from, links)?, "to": end(page, "to", event.to, links)?,
        "reason": page.text("reason", event.reason)?,
    });
    if let Some(field) = event.field {
        value["field"] = field.name().into();
    }
    // 控えから戻して、行が失われていることもある。中身が分からなければ、付けない
    if let Some(id) = handed
        && let Some((own, _)) = view.handed(id)?
    {
        value["grant"] = content(&own);
    }
    if let Some(proxy) = page.proxy(act, Some(event.obj))? {
        value["proxy"] = proxy.into();
    }
    if !page.hidden.is_empty() {
        value["hidden"] = std::mem::take(&mut page.hidden).into();
    }
    Ok(value)
}

/// 前か後の値を、文字にする。`links` は、記録の番号が参照の行のものか
fn end(
    page: &mut Page,
    name: &'static str,
    own: Option<Value>,
    links: bool,
) -> Result<Option<String>, Refusal> {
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
        Some(Value::Record(id)) if links => {
            let to = page.ever_cited(name, RefId(id))?;
            return Ok(to.map(|own| own.to_string()));
        }
        Some(Value::Record(id)) => id.to_string(),
    }))
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};

    use wmh_rules::ids::Ulid;

    use super::*;

    const START: Position = Position {
        generation: Ulid::from_bits(1),
        seq: 0,
    };

    fn found(items: usize, withheld: usize, seq: u64) -> Result<Found, Refusal> {
        Ok(Found {
            items: vec![Json::Null; items],
            withheld,
            limited: 0,
            position: Position { seq, ..START },
        })
    }

    fn busy() -> Result<Found, Refusal> {
        Err(Refusal::new("busy", "混雑"))
    }

    /// 1回ごとに `answers` を順に返し、10秒待つ間、3秒おきに見る。返ったものと、見た位置、寝た秒数
    fn run(answers: Vec<Result<Found, Refusal>>) -> (Result<Found, Refusal>, Vec<u64>, Vec<u64>) {
        let (begun, passed) = (Instant::now(), Cell::new(Duration::ZERO));
        let (mut answers, mut asked) = (answers.into_iter(), Vec::new());
        let slept = RefCell::new(Vec::new());
        let sleep = |long: Duration| {
            slept.borrow_mut().push(long.as_secs());
            passed.set(passed.get() + long);
        };
        let [wait, interval] = [10, 3].map(Duration::from_secs);
        let now = || begun + passed.get();
        let own = watch(START, wait, interval, now, sleep, |after| {
            asked.push(after.seq);
            answers.next().unwrap()
        });
        (own, asked, slept.into_inner())
    }

    /// 混んでいた回は飛ばし、送れなかった分の件数を足し、調べ終えた所から続ける
    #[test]
    fn waiting_goes_on_through_busy_and_unmatched_looks() {
        let (own, asked, slept) = run(vec![found(0, 2, 5), busy(), found(0, 1, 7), found(1, 0, 8)]);
        let own = own.unwrap();
        assert_eq!((own.items.len(), own.withheld, own.position.seq), (1, 3, 8));
        assert_eq!((asked, slept), (vec![0, 5, 5, 7], vec![3, 3, 3]));
    }

    #[test]
    fn waiting_ends_at_the_deadline() {
        let (own, asked, slept) = run((0..5).map(|_| found(0, 0, 4)).collect());
        assert_eq!(own.unwrap().position.seq, 4);
        assert_eq!((asked.len(), slept), (5, vec![3, 3, 3, 1]));
        // 期限になっても混んでいれば、変化がないとは言わない
        let (own, ..) = run((0..5).map(|_| busy()).collect());
        assert_eq!(own.err().unwrap().code, "busy");
    }

    #[test]
    fn other_refusals_end_the_wait() {
        let resync = Err(Refusal::new("resync", "読み直し"));
        let (own, asked, slept) = run(vec![found(0, 0, 1), resync]);
        assert_eq!(own.err().unwrap().code, "resync");
        assert_eq!((asked.len(), slept.len()), (2, 1));
    }
}
