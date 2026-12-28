//! 任せた権利と許可の一覧。

use serde_json::{Value, json};
use wmh_rules::ids::{ActorId, Ulid};
use wmh_rules::refs::{Kind, Obj, Ref};
use wmh_rules::rows::Handed;
use wmh_rules::{Audience, Power, View, caller, in_force, readable};

use super::list::Paging;
use super::page::{Page, actor_ref, broken};
use crate::call::Call;
use crate::refusal::Refusal;
use crate::reply::{Reply, reference};
use crate::stamp::rfc3339;

/// 権利か許可の中身。`grant list` と `history` で、名前と値を同じにする
pub(super) fn content(own: &Handed) -> Value {
    let (power, may_delegate, asked) = match own {
        Handed::Grant(own) => (Power::Right(own.right), own.may_delegate, own.on_behalf_of),
        Handed::Permit(_) => (Power::OwnResults, false, None),
    };
    json!({
        "id": own.id().to_string(), "right": power.name(), "to": actor_ref(own.to()),
        "may_delegate": may_delegate, "on_behalf_of": asked.map(actor_ref),
    })
}

/// 取り消していないものを、IDの順に返す。題も理由も含まない。送れない対象の分は、総数だけを
/// 示す（WMH-17）。`--to` を付けたときは、だれに任せたかが分かるので、0件でも数を示さない
pub fn grants(call: &Call) -> Result<Reply, Refusal> {
    let to = call.args.read("to", |own| match Ref::parse(own)? {
        Ref::Wmh(obj, None, None) if obj.kind == Kind::Actor => Some(ActorId(obj.id)),
        _ => None,
    })?;
    let paging = Paging::read(call)?;
    let (given, store) = (call.given()?, call.store()?);
    let mut reply = Reply::new(json!(null));
    reply.untold = to.is_some();
    store.read(|view| {
        let reader = caller(view, &given)?.reader;
        // 文章も参照も通さない
        let page = Page::new(view, &reader, &Audience::unrestricted());
        let sends = |own: &Handed| -> Result<bool, Refusal> {
            let object = view.object(own.on().into())?.ok_or_else(broken)?;
            Ok(readable(view, &object, &reader)?)
        };
        let mut all = Vec::new();
        for own in view.all_handed()? {
            if to.is_some_and(|to| own.to() != to) {
                continue;
            }
            match sends(&own)? {
                true => all.push(own),
                false => reply.withheld += 1,
            }
        }
        if let Some(after) = paging.after() {
            // 前に返した後に取り消したものも、位置として使える。送れないものの位置は、ないものと同じに断る
            let known = Ulid::parse(after).map(|id| view.handed(id)).transpose()?;
            let (known, _) = known.flatten().ok_or_else(Paging::unknown)?;
            if !sends(&known)? {
                return Err(Paging::unknown());
            }
            all.retain(|own| own.id() > known.id());
        }
        paging.cut(&mut all, |own| own.id().to_string(), &mut reply);
        let mut grants = Vec::new();
        for own in &all {
            let on = Obj::from(own.on());
            let act = match own {
                Handed::Grant(own) => own.act,
                Handed::Permit(own) => own.act,
            };
            let mut value = content(own);
            value["target"] = reference(on, None).into();
            value["from"] = actor_ref(own.from()).into();
            value["effective"] = in_force(view, own.id())?.into();
            value["at"] = rfc3339(act.at).into();
            value["proxy"] = json!(page.proxy(act, Some(on))?);
            grants.push(value);
        }
        reply.data = json!({"grants": grants});
        Ok::<_, Refusal>(())
    })?;
    Ok(reply)
}
