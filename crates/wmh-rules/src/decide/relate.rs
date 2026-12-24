//! 決定を反映した場所や、関係するものを結ぶ、外す（WMH-8、11、17、33）。

use super::*;
use crate::{names::names, rights::may_narrow};

names! {
    /// 結び方。
    LinkRole {
        /// 決定を反映した場所と版。
        ReflectedIn = "reflected_in",
        Related = "related",
    }
}

/// `link add` と `link remove`。相手の値は引き継がない。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkStep {
    /// 結ぶ側。履歴と更新番号は、こちらに付く。
    pub from: Obj,
    pub expect: Option<Rev>,
    pub to: Ref,
    pub role: LinkRole,
}

impl LinkRole {
    fn role(self) -> Role {
        match self {
            Self::ReflectedIn => Role::ReflectedIn,
            Self::Related => Role::Related,
        }
    }
}

impl LinkStep {
    pub(super) fn check<E>(&self) -> Result<(), Stop<E>> {
        if matches!(self.from.kind, Kind::Actor | Kind::Run) {
            return Err(Reason::Unfit(Input::Target).stop());
        }
        // 反映した場所は、版まで決まる形に限る。形の分からない `wmh:` の参照は、相手を確かめられない
        let fits = match (&self.role, &self.to) {
            (LinkRole::ReflectedIn, to) => to.is_pinned(),
            (LinkRole::Related, Ref::Unknown(text)) => !text.starts_with("wmh:"),
            _ => true,
        };
        match fits {
            true => Ok(()),
            false => Err(Reason::Unfit(Input::To).stop()),
        }
    }
}

impl<V: View> Desk<'_, V> {
    pub(super) fn relate(&mut self, step: &LinkStep, added: bool) -> Done<V> {
        let (from, role) = (step.from, step.role.role());
        let object = self.seen(from, Vec::new)?;
        self.cited(core::slice::from_ref(&step.to))?;
        self.needs_judgement()?;
        if !self.may_relate(&object)? {
            return Err(self.not_in_charge(&object));
        }
        let item = object.item(false);
        self.expect(step.expect, item)?;
        let (same, hidden) = self.related(step)?;
        match (added, same.is_empty()) {
            (true, false) => return Err(Reason::AlreadyTied.stop()),
            // 送れない結び付きがあれば、挙げたものがないとは言い切れない
            (false, true) if hidden => return Err(Reason::Withheld.about([(from, None)].into())),
            (false, true) => return Err(Reason::NotTied.stop()),
            _ => {}
        }

        self.open(from)?;
        let mut events = Vec::new();
        // 履歴は、足したか外した参照の行を指す。ほかの製品のものを外したことも、分かるように
        let told = |from: Option<RefId>, to: Option<RefId>| Event {
            field: Some(Field::Reference),
            from: from.map(|id| Value::Record(id.0)),
            to: to.map(|id| Value::Record(id.0)),
            ..Event::new(EventKind::Link, step.from)
        };
        if added {
            let id = self.refer(from, role, &step.to)?;
            events.push(told(None, Some(id)));
        }
        let act = self.act;
        for id in same {
            self.now.push(Change::End(End::Ref { id, act }))?;
            events.push(told(Some(id), None));
        }
        self.put(object)?;
        self.tell_at(item.version, events, None)?;
        Ok(([from].into(), Decision::Edit))
    }

    /// 同じ相手の同じ所に、同じ結び方で結んだ参照と、読む相手に送れない文章のある参照があるか。送れない
    /// ものは、同じかどうかを答えに出さない（WMH-17）。
    fn related(&self, step: &LinkStep) -> Result<(Vec<RefId>, bool), Stop<V::Error>> {
        let (mut same, mut hidden) = (Vec::new(), false);
        for id in self.now.related(step.from, step.role.role())? {
            if !self.sends_ref(id)? {
                hidden = true;
            } else if self.is_same_ref(id, &step.to)? {
                same.push(id);
            }
        }
        Ok((same, hidden))
    }

    /// 結べる人か。問いでは、質問した側と、確定できる人。ほかは、公開範囲を厳しくできる人と同じ。
    fn may_relate(&self, object: &Object) -> Result<bool, Stop<V::Error>> {
        let Object::Question(own) = object else {
            return may_narrow(&self.now, &self.judge, object);
        };
        if self.is_asker(own).is_ok() {
            return Ok(true);
        }
        match self.may_conclude(own) {
            Ok(()) => Ok(true),
            Err(Stop::Reject(_)) => Ok(false),
            Err(stop) => Err(stop),
        }
    }
}
