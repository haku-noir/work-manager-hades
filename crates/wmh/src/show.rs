//! 対象を開く操作と、Actorの一覧。

use serde_json::{Value, json};
use wmh_rules::change::WarningCode;
use wmh_rules::ids::{TaskId, Ulid};
use wmh_rules::refs::{Kind, Obj, Ref};
use wmh_rules::rows::Object;
use wmh_rules::{
    Ai, Conversation, Given, Permission, ProxyReview, Reader, ReviewAction, TaskNote, View,
    audience_of, caller, check_task, readable, remedy,
};
use wmh_store::{DbView, Store, StoreError};

use crate::call::Call;
use crate::refusal::{Refusal, label, warning};
use crate::reply::{Reply, reference};
use crate::value_file::{ValueFile, ai_json};

mod events;
mod grants;
mod inbox;
mod page;

pub use events::{changes, history};
pub use grants::grants;
pub use inbox::inbox;
pub use page::versions;
use page::{Item, broken, is_limited, open};

/// 一度に開ける参照の数
const MOST_REFS: usize = 50;
/// `show` が返す大きさの上限
const MOST_BYTES: usize = 4 * 1024 * 1024;
/// 一覧の件数。省いたときと、上限
const PAGE: usize = 50;
const MOST_PAGE: usize = 200;

/// 中身を開かずに、題と今の状態を確かめる
pub fn resolve(call: &Call) -> Result<Reply, Refusal> {
    opened(call, false)
}

pub fn show(call: &Call) -> Result<Reply, Refusal> {
    opened(call, true)
}

fn opened(call: &Call, detail: bool) -> Result<Reply, Refusal> {
    let asked = call.args.refs();
    if asked.len() > MOST_REFS {
        return Err(Refusal::invalid(format!("参照は{MOST_REFS}件まで")));
    }
    let refs = asked.iter().map(|own| parse(own));
    let refs: Vec<Ref> = refs.collect::<Result<_, _>>()?;
    let (given, file, store) = (call.given()?, ValueFile::read(), call.store()?);
    let (reader, mut items) = store.read(|view| {
        let reader = caller(view, &given)?.reader;
        let items = asked.iter().zip(&refs);
        let items = items.map(|(asked, own)| open(view, &reader, asked, own, detail));
        let items: Vec<Item> = items.collect::<Result<_, Refusal>>()?;
        Ok::<_, Refusal>((reader, items))
    })?;
    // 1件目は、大きくても返す
    let mut size = 0;
    let fits = items.iter().take_while(|own| {
        let first = size == 0;
        size += own.json.to_string().len();
        first || size <= MOST_BYTES
    });
    let kept = fits.count();
    let limited = items.len() - kept;
    items.truncate(kept);
    let (items, warnings) = deliver(items, &reader, &file);
    let withheld = items
        .iter()
        .filter(|own| own["status"] == "withheld")
        .count();
    Ok(Reply {
        warnings,
        limited,
        withheld,
        ..Reply::new(json!({"items": items}))
    })
}

/// Actorの一覧。`restricted` は、分けたものがあるときだけ付ける
pub fn actors(call: &Call) -> Result<Reply, Refusal> {
    let all = |view: &DbView| Ok(view.actors()?.into_iter().map(Obj::from).collect());
    let mut reply = listing(call, all)?;
    if reply.data["restricted"] == json!([]) {
        reply.data = json!({"items": reply.data["items"]});
    }
    Ok(reply)
}

pub fn projects(call: &Call) -> Result<Reply, Refusal> {
    let all = |view: &DbView| Ok(view.all_projects()?.into_iter().map(Obj::from).collect());
    listing(call, all)
}

/// 一度に返す件数
fn limit(call: &Call) -> Result<usize, Refusal> {
    let limit = call.args.read("limit", |own| {
        own.parse().ok().filter(|own| (1..=MOST_PAGE).contains(own))
    })?;
    Ok(limit.unwrap_or(PAGE))
}

/// IDの順に並んだ対象の一覧。送れないものは件数だけを示し、会話の値を厳しくするものは、題を出さずに
/// 分ける（WMH-39）
fn listing(
    call: &Call,
    all: impl FnOnce(&DbView) -> Result<Vec<Obj>, StoreError>,
) -> Result<Reply, Refusal> {
    let limit = limit(call)?;
    let after = call.args.read("after", Ulid::parse)?;
    let shows_all = call.args.value("show_restricted") == Some("yes");
    let (given, file, store) = (call.given()?, ValueFile::read(), call.store()?);
    let mut reply = Reply::new(Value::Null);
    let (mut items, mut apart, mut last) = (Vec::new(), Vec::new(), None);
    let reader = store.read(|view| {
        let reader = caller(view, &given)?.reader;
        for obj in all(view)? {
            if after.is_some_and(|after| obj.id <= after) {
                continue;
            }
            let object = view.object(obj)?.ok_or_else(broken)?;
            let value = audience_of(view, &object)?;
            let full = items.len() + apart.len() == limit;
            match value.readable(&reader) {
                true if full => reply.limited += 1,
                false if full => {}
                false => reply.withheld += 1,
                true => {
                    last = Some(obj.id.to_string());
                    let own = reference(obj, None);
                    if !shows_all && value.set_apart(&reader, &file.conversation) {
                        apart.push(json!({"ref": own, "ai": ai_json(&value.ai)}));
                    } else {
                        let asked = Ref::Wmh(obj, None, None);
                        items.push(open(view, &reader, &own, &asked, false)?);
                    }
                }
            }
        }
        Ok::<_, Refusal>(reader)
    })?;
    let (items, warnings) = deliver(items, &reader, &file);
    reply.data = json!({"items": items, "restricted": apart});
    reply.warnings = warnings;
    reply.next = last.filter(|_| reply.limited > 0);
    Ok(reply)
}

/// 依頼に足りないものと、気を付けること。規則が、送れないTaskを断り、送れない相手のことを省く（WMH-17）
pub fn check(call: &Call) -> Result<Reply, Refusal> {
    let asked = parse(call.args.refs().first().copied().unwrap_or_default())?;
    let (own, version) = match asked {
        Ref::Wmh(own, version, None) if own.kind == Kind::Task => (own, version),
        _ => return Err(Refusal::invalid("対象は wmh:task/<ID> の形で渡す")),
    };
    let (given, store) = (call.given()?, call.store()?);
    store.read(|view| {
        let reader = caller(view, &given)?.reader;
        let found = check_task(view, &reader, TaskId(own.id))?;
        let Some(Object::Task(task)) = view.object(own)? else {
            return Err(broken());
        };
        if version.is_some() && version != task.now.version.now {
            return Err(Refusal::invalid("確かめられるのは、今の版だけ"));
        }
        let missing = found.missing.iter();
        let missing = missing
            .map(|own| json!({"field": own.name(), "message": format!("{}がない", label(*own))}));
        let notes = found.notes.iter().map(|note| {
            let message = match note {
                TaskNote::NotForAllProviders => limits(&task.now.held.audience.ai),
                TaskNote::NoAssignee => "担当が決まっていない".into(),
                TaskNote::InputChanged => "参照する資料に、新しい版がある".into(),
                TaskNote::DependencyOpen => "先のTaskを待っている".into(),
                TaskNote::QuestionOpen => "問いの答えを待っている".into(),
            };
            json!({"code": note.name(), "message": message})
        });
        Ok(Reply::new(json!({
            "ref": reference(own, task.now.version.now), "can_ready": found.missing.is_empty(),
            "missing": missing.collect::<Vec<_>>(), "notes": notes.collect::<Vec<_>>(),
        })))
    })
}

/// 参照の形を確かめる。WMHのものなのに形が違うものと、版のない種類に版を付けたものを断る
fn parse(text: &str) -> Result<Ref, Refusal> {
    let bad = || Refusal::invalid("参照の形が正しくない");
    let own = Ref::parse(text).ok_or_else(bad)?;
    match &own {
        Ref::Unknown(_) if text.starts_with("wmh:") => Err(bad()),
        Ref::Wmh(obj, version, _) => match obj.kind {
            Kind::Actor | Kind::Project | Kind::Run if version.is_some() => Err(bad()),
            _ => Ok(own),
        },
        _ => Ok(own),
    }
}

/// 「認めない」と印を付けただけで、まだ残っている判断と、それを直す操作（WMH-25）。
///
/// 今のものを読むので、送り直しで、もう直してあれば出ない。取り消しはもう確定しているので、読めなくても
/// 失敗にはしない
pub fn remedies(store: &Store, given: &Given, review: &ProxyReview) -> Vec<Value> {
    let rejected = review.items.iter();
    let rejected = rejected.filter(|own| own.action == ReviewAction::Cancel);
    let found = store.read(|view| {
        let reader = caller(view, given)?.reader;
        let mut all = Vec::new();
        for own in rejected {
            let (proxy, _) = view.proxy(own.record)?.ok_or_else(broken)?;
            let object = view.object(proxy.obj)?.ok_or_else(broken)?;
            if !readable(view, &object, &reader)? {
                continue;
            }
            if let Some(then) = remedy(view, &reader, &proxy)? {
                let message = format!(
                    "「認めない」と印を付けたが、この判断は取り消していない。直すには {then} を使う"
                );
                all.push(json!({
                    "code": "not_undone", "message": message, "next": [then],
                    "ref": reference(proxy.obj, None),
                }));
            }
        }
        Ok::<_, Refusal>(all)
    });
    found.unwrap_or_default()
}

/// AIに返す前に、会話の値のファイルへ書き足す。読めないか、書けなければ、制限のあるものを返さない（WMH-34）。
/// `index` と `human` では書かない
fn deliver(mut items: Vec<Item>, reader: &Reader, file: &ValueFile) -> (Vec<Value>, Vec<Value>) {
    let mut warnings = Vec::new();
    let told = file.conversation != Conversation::NotGiven;
    if is_ai(reader) && told {
        let shown = items.iter();
        let shown = shown.flat_map(|own| own.values.iter().map(|ai| (own.own.as_str(), ai)));
        if shown.clone().next().is_some() && !file.append(shown) {
            let code = WarningCode::ValueFileFailed;
            warnings.push(json!({"code": code.name(), "message": warning(code)}));
            for own in items.iter_mut().filter(|own| own.is_limited()) {
                let asked = own.json["ref"].as_str().unwrap_or_default();
                *own = Item::closed(asked, "unavailable");
            }
        }
    } else if is_ai(reader) {
        for own in items.iter().filter(|own| own.is_limited()) {
            let limits = own.values.iter().filter(|ai| is_limited(ai)).map(limits);
            let message = format!(
                "{}。この内容を元に書くときは、derived_from に挙げてください",
                limits.collect::<Vec<_>>().join("。")
            );
            let code = WarningCode::CiteSource.name();
            warnings.push(json!({"code": code, "message": message, "ref": own.own}));
        }
    }
    (items.into_iter().map(|own| own.json).collect(), warnings)
}

fn is_ai(reader: &Reader) -> bool {
    matches!(reader, Reader::AnyAi | Reader::Ai(_))
}

/// どのプロバイダに送れないか
fn limits(ai: &Ai) -> String {
    let names: Vec<&str> = ai.exceptions().map(|(name, _)| name.as_str()).collect();
    match (ai.all(), names.join("、")) {
        (Permission::Allow, names) => format!("{names} には送れない"),
        (Permission::Deny, names) if names.is_empty() => "どのAIにも送れない".into(),
        (Permission::Deny, names) => format!("{names} のほかには送れない"),
    }
}
