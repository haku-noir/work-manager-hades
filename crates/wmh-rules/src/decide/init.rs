//! 最初の管理者。

use super::*;

/// 領域の初めに渡す値。操作する人は、まだいない。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Init {
    pub admin_name: String,
    pub channel: Channel,
    pub at: Time,
    pub op: OpId,
    pub conversation: Conversation,
}

/// 最初の管理者を作る。対象が一つもないときだけできる（WMH-24）。
pub fn init<V: View>(view: &V, ids: &mut dyn Ids, init: &Init) -> Result<Outcome, Stop<V::Error>> {
    filled(Some(&init.admin_name), Input::AdminName)?;
    if !view.is_empty()? {
        return Err(Reason::NotEmpty.stop());
    }
    // 誰が書いたかは分からないので、会話の値が渡されていれば、必ず合わせる
    let audience = match &init.conversation {
        Conversation::NotGiven => None,
        told => Some(told),
    };
    let audience = audience
        .map(|told| {
            let value = written(&Audience::unspecified(), [], told);
            value.ok_or_else(|| Reason::ConversationUnreadable.stop())
        })
        .transpose()?;
    let id = ActorId(ids.next());
    let act = Act {
        by: id,
        decided_by: id,
        channel: init.channel,
        source: None,
        at: init.at,
        op: init.op,
    };
    let name = TextId(ids.next());
    let first = Object::Actor(Actor {
        id,
        kind: ActorKind::Person,
        made: act,
        now: ActorNow {
            name,
            admin: true,
            state: Life::Active,
            rev: Rev(1),
        },
    });
    let item = first.item(true);
    let created = Event {
        to: Some(Value::State(item.state)),
        ..Event::new(EventKind::Created, item.obj)
    };
    let name = NewText {
        id: name,
        of: item.obj,
        field: Field::Name,
        body: init.admin_name.clone(),
        audience,
    };
    Ok(Outcome {
        act,
        changes: [
            Change::Text(name),
            Change::Make(first),
            Change::Event(created),
        ]
        .into(),
        items: [item].into(),
        withheld: 0,
        grant: None,
        warnings: Vec::new(),
    })
}
