//! 自分の番のもの。誰の番かは、操作を受け付けるかと同じ部品（規則の側）で決める。

use serde_json::{Value, json};
use wmh_rules::change::{EventKind, Field};
use wmh_rules::ids::*;
use wmh_rules::refs::{Kind, Obj};
use wmh_rules::reject::{Input, Reason};
use wmh_rules::rows::*;
use wmh_rules::{Reader, Turn, View, audience_of, caller, criteria_standing, turn_of, unreviewed};
use wmh_store::DbView;

use super::deliver;
use super::page::{Head, Item, Page, actor_ref, broken, head, merge, versions};
use crate::call::Call;
use crate::refusal::Refusal;
use crate::reply::{Reply, reference};
use crate::stamp::rfc3339;
use crate::value_file::ValueFile;

/// 種類の順。約束の表と同じ
const KINDS: [&str; 6] = [
    "question_decide",
    "question_answer",
    "question_judge",
    "task_review",
    "goal_judge",
    "proxy_review",
];

/// 番のもの1件
struct Waiting {
    kind: &'static str,
    since: Time,
    from: ActorId,
    /// 種類ごとの項目
    more: Value,
}

/// 種類の順に並べ、同じ種類では、長く待っているものを先にする。送れないものは、件数だけを示す（WMH-17）
pub fn inbox(call: &Call) -> Result<Reply, Refusal> {
    let (given, file, store) = (call.given()?, ValueFile::read(), call.store()?);
    let mut reply = Reply::new(Value::Null);
    let (reader, items) = store.read(|view| {
        let own = caller(view, &given)?;
        let who = own.actor.ok_or(Reason::Missing(Input::As))?;
        let (items, withheld) = collect(view, &own.reader, &who)?;
        reply.withheld = withheld;
        Ok::<_, Refusal>((own.reader, items))
    })?;
    let (mut items, warnings) = deliver(items, &reader, &file);
    // 会話の値のファイルに書けず、返せなかったもの
    items.retain(|own| own["status"] != "unavailable");
    reply.data = json!({"items": items});
    reply.warnings = warnings;
    Ok(reply)
}

fn collect(view: &DbView, reader: &Reader, who: &Actor) -> Result<(Vec<Item>, usize), Refusal> {
    let mut all = Vec::new();
    let mut withheld = 0;
    for obj in view.waiting_for(who.id)? {
        let answers = match obj.kind {
            Kind::Question => answers(view, QuestionId(obj.id))?,
            _ => Vec::new(),
        };
        let Some(turn) = turn_of(view, who, obj, !answers.is_empty())? else {
            continue;
        };
        let object = view.object(obj)?.ok_or_else(broken)?;
        let audience = audience_of(view, &object)?;
        let mut page = Page::new(view, reader, &audience);
        // 受け入れるには、報告も読めなければならない
        let report = match turn {
            Turn::Review { report, .. } => page.can_read(report.into())?,
            _ => true,
        };
        if audience.readable(reader) && report {
            let own = waiting(&mut page, obj, turn, answers.last())?;
            match item(page, obj, own)? {
                Some(own) => all.push(own),
                None => withheld += 1,
            }
        } else {
            withheld += 1;
        }
    }
    let proxies = unreviewed(view, reader, who.id)?;
    withheld += proxies.withheld;
    for own in &proxies.shown {
        let object = view.object(own.obj)?.ok_or_else(broken)?;
        let mut page = Page::new(view, reader, &audience_of(view, &object)?);
        let more = json!({
            "record": own.id.0.to_string(), "judgment": judgment(view, own)?,
            "own_result": own.own_result, "source": page.source(own.act)?,
            "op": own.act.op.0.to_string(),
        });
        let waiting = Waiting {
            kind: "proxy_review",
            since: own.act.at,
            from: own.act.by,
            more,
        };
        match item(page, own.obj, waiting)? {
            Some(own) => all.push(own),
            None => withheld += 1,
        }
    }
    let place = |own: &(usize, Time, Item)| (own.0, own.1, own.2.own.clone());
    all.sort_by_key(place);
    Ok((all.into_iter().map(|own| own.2).collect(), withheld))
}

/// 問いの今の版に届いた答え。質問返しは含まない
fn answers(view: &DbView, id: QuestionId) -> Result<Vec<Answer>, Refusal> {
    let object = view.object(id.into())?.ok_or_else(broken)?;
    let now = versions(&object).now;
    let mut all = view.answers(id)?;
    all.retain(|own| own.kind == AnswerKind::Answer && Some(own.version) == now);
    Ok(all)
}

fn waiting(
    page: &mut Page,
    obj: Obj,
    turn: Turn,
    answer: Option<&Answer>,
) -> Result<Waiting, Refusal> {
    let view = page.view;
    let turned = view.turned_at(obj)?.ok_or_else(broken)?;
    Ok(match (view.object(obj)?.ok_or_else(broken)?, turn) {
        (Object::Question(own), Turn::Judge) => {
            let act = answer.ok_or_else(broken)?.act;
            asked(page, &own, "question_judge", act.at, act.decided_by)?
        }
        (Object::Question(own), turn) => {
            let kind = match turn {
                Turn::Decide => "question_decide",
                _ => "question_answer",
            };
            let from = own.now.held.requester.unwrap_or(own.made.by);
            asked(page, &own, kind, turned, from)?
        }
        (
            Object::Task(_),
            Turn::Review {
                report,
                own_result,
                old_version,
            },
        ) => {
            let Some(Object::Report(report)) = view.object(report.into())? else {
                return Err(broken());
            };
            Waiting {
                kind: "task_review",
                since: turned,
                from: report.made.by,
                more: json!({"own_result": own_result, "old_version": old_version}),
            }
        }
        (Object::Goal(own), Turn::Achieve) => {
            let all = criteria_standing(view, own.id)?.into_iter();
            let acts = all.filter_map(|own| own.assessment.map(|own| own.act));
            let last = acts.max_by_key(|act| act.at).ok_or_else(broken)?;
            Waiting {
                kind: "goal_judge",
                since: last.at,
                from: last.decided_by,
                more: json!({}),
            }
        }
        _ => return Err(broken()),
    })
}

/// 問いの項目。確定する問いでは、「本人が答える」の印と、対象に新しい版が出ているかも示す。送れない対象の
/// ことは示さない
fn asked(
    page: &mut Page,
    own: &Question,
    kind: &'static str,
    since: Time,
    from: ActorId,
) -> Result<Waiting, Refusal> {
    let mut more = json!({});
    if let Some(group) = own.group {
        more["group"] = group.0.to_string().into();
    }
    if kind == "question_decide" {
        let version = own.now.version.now.ok_or_else(broken)?;
        let def = page.view.question_definition(own.id, version)?;
        let mut changed = false;
        for id in def.ok_or_else(broken)?.targets {
            // 参照の中の文字は返さないので、値には数えない
            let mut apart = page.apart();
            let target = apart.compared("targets", id)?;
            changed |= target.is_some_and(|own| own["changed"] == true);
        }
        more["person_only"] = own.now.person_only.into();
        more["target_changed"] = changed.into();
    }
    Ok(Waiting {
        kind,
        since,
        from,
        more,
    })
}

/// 並べるための、種類の順と時刻を付ける。題を送れなければ `None`
fn item(mut page: Page, obj: Obj, own: Waiting) -> Result<Option<(usize, Time, Item)>, Refusal> {
    let object = page.view.object(obj)?.ok_or_else(broken)?;
    let Some(title) = page.title(&object)? else {
        return Ok(None);
    };
    let Head { summary, rev, .. } = head(&object);
    let now = reference(obj, versions(&object).now);
    let mut json = json!({
        "kind": own.kind, "ref": now, "title": title, "summary": page.text("summary", summary)?,
        "rev": rev.0, "since": rfc3339(own.since), "from": actor_ref(own.from),
    });
    merge(&mut json, own.more);
    if !page.hidden.is_empty() {
        json["hidden"] = page.hidden.into();
    }
    let item = Item {
        json,
        own: now,
        values: page.values,
    };
    let place = KINDS.iter().position(|kind| *kind == own.kind);
    Ok(Some((place.ok_or_else(broken)?, own.since, item)))
}

/// 代理で記録した判断を、操作の名前で示す
fn judgment(view: &DbView, own: &Proxy) -> Result<String, Refusal> {
    let kind = own.obj.kind;
    let of = |what: &str| format!("{} {what}", kind.name());
    Ok(match own.decision {
        Decision::Audience => "visibility".into(),
        Decision::Grant | Decision::Permit => "grant give".into(),
        Decision::Revoke => "grant revoke".into(),
        Decision::Ready if kind == Kind::Goal => "goal start".into(),
        Decision::Cancel if kind == Kind::Goal => "goal abandon".into(),
        Decision::Register if kind == Kind::Question => "question ask".into(),
        Decision::Register => of("add"),
        Decision::Edit => {
            // 結び付きだけを変える操作は、残した履歴で見分ける
            let events = view.told(own.obj, own.act.op)?.into_iter();
            let mut links = events.filter(|own| own.kind == EventKind::Link);
            match links.find_map(|own| own.field.map(|field| (field, own.to.is_some()))) {
                Some((Field::Reference, true)) => "link add".into(),
                Some((Field::Reference, false)) => "link remove".into(),
                Some((Field::Dependency, _)) => "task depend".into(),
                Some((Field::Wait, _)) => "task wait".into(),
                _ if kind == Kind::Doc => "doc revise".into(),
                _ => of("edit"),
            }
        }
        Decision::Assign => of("edit"),
        // 残りは、操作の名前が、判断の名前と同じ
        Decision::Ready
        | Decision::Cancel
        | Decision::Reopen
        | Decision::Accept
        | Decision::Return
        | Decision::Correct
        | Decision::Assess
        | Decision::Achieve
        | Decision::Answer
        | Decision::Conclude
        | Decision::Defer
        | Decision::Withdraw => of(own.decision.name()),
    })
}
