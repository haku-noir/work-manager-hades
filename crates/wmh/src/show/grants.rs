//! 任せた権利と許可の一覧。

use serde_json::json;
use wmh_rules::ids::{ActorId, Ulid};
use wmh_rules::refs::{Kind, Obj, Ref};
use wmh_rules::rows::Handed;
use wmh_rules::{Power, View, caller, in_force, readable};

use super::limit;
use super::page::{Page, actor_ref, broken};
use crate::call::Call;
use crate::refusal::Refusal;
use crate::reply::{Reply, reference};
use crate::stamp::rfc3339;

/// 取り消していないものを、IDの順に返す。題も理由も含まない。送れない対象の分は、件数だけを示す（WMH-17）
pub fn grants(call: &Call) -> Result<Reply, Refusal> {
    let to = call.args.read("to", |own| match Ref::parse(own)? {
        Ref::Wmh(obj, None, None) if obj.kind == Kind::Actor => Some(ActorId(obj.id)),
        _ => None,
    })?;
    let after = call.args.read("after", Ulid::parse)?;
    let (limit, given, store) = (limit(call)?, call.given()?, call.store()?);
    let mut reply = Reply::new(json!(null));
    store.read(|view| {
        let reader = caller(view, &given)?.reader;
        let page = Page::new(view, &reader);
        let (mut grants, mut last) = (Vec::new(), None);
        for own in view.all_handed()? {
            if to.is_some_and(|to| own.to() != to) || after.is_some_and(|after| own.id() <= after) {
                continue;
            }
            let on = Obj::from(own.on());
            let object = view.object(on)?.ok_or_else(broken)?;
            let full = grants.len() == limit;
            match readable(view, &object, &reader)? {
                true if full => reply.limited += 1,
                false if full => {}
                false => reply.withheld += 1,
                true => {
                    let (power, may_delegate, asked, act) = match &own {
                        Handed::Grant(own) => {
                            let power = Power::Right(own.right);
                            (power, own.may_delegate, own.on_behalf_of, own.act)
                        }
                        Handed::Permit(own) => (Power::OwnResults, false, None, own.act),
                    };
                    last = Some(own.id().to_string());
                    grants.push(json!({
                        "id": last, "target": reference(on, None), "right": power.name(),
                        "from": actor_ref(own.from()), "to": actor_ref(own.to()),
                        "may_delegate": may_delegate, "on_behalf_of": asked.map(actor_ref),
                        "effective": in_force(view, own.id())?, "at": rfc3339(act.at),
                        "proxy": page.proxy(act, Some(on))?,
                    }));
                }
            }
        }
        reply.next = last.filter(|_| reply.limited > 0);
        reply.data = json!({"grants": grants});
        Ok::<_, Refusal>(())
    })?;
    Ok(reply)
}
