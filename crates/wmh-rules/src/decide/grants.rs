//! 権利を任せる、取り消す、引き取る（WMH-8、9、22）。

use alloc::collections::BTreeSet;

use super::*;
use crate::rights::*;

/// 任せるもの。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Power {
    Right(Right),
    /// 「自分の結果を受け入れてよい」という許可。
    OwnResults,
}

impl Power {
    pub fn name(self) -> &'static str {
        match self {
            Self::Right(right) => right.name(),
            Self::OwnResults => "own-results",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "own-results" => Some(Self::OwnResults),
            _ => Right::from_name(name).map(Self::Right),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GrantGive {
    pub on: Node,
    pub expect: Option<Rev>,
    pub power: Power,
    pub to: ActorId,
    pub may_delegate: bool,
    /// `answer` で、誰宛ての問いか。省くと、任せる本人宛て。
    pub on_behalf_of: Option<ActorId>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GrantRevoke {
    /// 権利か許可のID。
    pub grant: Ulid,
    /// 対象の更新番号。
    pub expect: Option<Rev>,
    pub reason: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GrantTakeOver {
    pub on: Node,
    pub expect: Option<Rev>,
}

/// 形を確かめた、任せるもの。
enum Fit {
    Right(Right),
    OwnResults(TaskId),
}

impl GrantGive {
    pub(super) fn check<E>(&self) -> Result<(), Stop<E>> {
        self.fit().map(|_| ())
    }

    /// 対象にない権利、権利に合わない指定を断る。
    fn fit<E>(&self) -> Result<Fit, Stop<E>> {
        let fit = match (self.power, self.on) {
            (Power::OwnResults, Node::Task(task)) => Fit::OwnResults(task),
            (Power::Right(right), on) if exists(right, on) => Fit::Right(right),
            _ => return Err(Reason::Unfit(Input::Right).stop()),
        };
        if self.may_delegate && matches!(fit, Fit::OwnResults(_)) {
            return Err(Reason::Unfit(Input::MayDelegate).stop());
        }
        if self.on_behalf_of.is_some() && !matches!(fit, Fit::Right(Right::Answer)) {
            return Err(Reason::Unfit(Input::OnBehalfOf).stop());
        }
        Ok(fit)
    }
}

impl<V: View> Desk<'_, V> {
    pub(super) fn give(&mut self, give: &GrantGive) -> Done<V> {
        let fit = give.fit()?;
        let object = self.target(give.on)?;
        let to = self.other_actor(give.to)?;
        // 省いた宛先も、明記したときと同じに確かめる
        let asked = match fit {
            Fit::Right(Right::Answer) => Some(give.on_behalf_of.unwrap_or(self.judge.id)),
            _ => None,
        };
        if let Some(asked) = asked {
            self.other_actor(asked)?;
        }
        self.needs_judgement()?;
        match fit {
            Fit::Right(right) => self.give_right(give, (right, asked), &object, &to),
            Fit::OwnResults(task) => self.give_permit(give, task, &object, &to),
        }
    }

    fn give_right(
        &mut self,
        give: &GrantGive,
        (right, asked): (Right, Option<ActorId>),
        object: &Object,
        to: &Actor,
    ) -> Done<V> {
        let (on, from) = (give.on, self.judge.id);
        let root = match asked {
            Some(asked) => Some(asked),
            None => owner(&self.now, on)?,
        };
        if !may_pass(&self.now, from, right, on, asked)? {
            let needed = Needed {
                on: object.obj().kind,
                rights: right.alone(),
                to_pass: true,
                root: self.sent_actor(root)?,
            };
            return Err(Reason::NotEntrusted(needed).about([(on.into(), None)].into()));
        }
        self.can_receive(give, object, to)?;
        if to.id == from || Some(to.id) == root {
            return Err(Reason::AlreadyHolds.about([(to.id.into(), None)].into()));
        }
        let same = |own: &Grant| {
            let people = (own.from(), own.to) == (from, to.id);
            people && own.right == right && own.on_behalf_of == asked
        };
        if self.now.grants(on)?.iter().any(same) {
            return Err(Reason::AlreadyGiven.about([(to.id.into(), None)].into()));
        }

        self.open(on.into())?;
        let id = GrantId(self.ids.next());
        self.now.push(Change::Add(Fixed::Grant(Grant {
            id,
            on,
            right,
            to: to.id,
            may_delegate: give.may_delegate,
            on_behalf_of: asked,
            act: self.act,
        })))?;
        let pairs = entrusting(&self.now, &BTreeSet::from([from]), &BTreeSet::from([to.id]))?;
        self.entrust(pairs, EntrustedBy::Grant)?;
        (self.grant, self.record) = (Some(id.0), Some(id.0));
        self.rights_changed(on, None, Some(Value::Record(id.0)), None)?;
        Ok(([on.into()].into(), Decision::Grant))
    }

    /// 自分の結果を受け入れてよいと許す（WMH-22）。
    fn give_permit(
        &mut self,
        give: &GrantGive,
        task: TaskId,
        object: &Object,
        to: &Actor,
    ) -> Done<V> {
        let (by, giver) = (self.by.id, self.judge.clone());
        // 確かめを省かれる側が、人の許しとして書くことはできない
        if by != giver.id && (by == to.id || entrusted(&self.now, to.id)?.contains(&by)) {
            return Err(Reason::PermitRecorder.stop());
        }
        if !may_permit(&self.now, &giver, to.id, task)? {
            return Err(Reason::PermitNotAllowed.stop());
        }
        self.can_receive(give, object, to)?;
        if to.kind != ActorKind::Agent {
            return Err(Reason::PermitNotNeeded.about([(to.id.into(), None)].into()));
        }
        let same = |own: &Permit| (own.act.decided_by, own.to) == (giver.id, to.id);
        if self.now.permits(task)?.iter().any(same) {
            return Err(Reason::AlreadyGiven.about([(to.id.into(), None)].into()));
        }

        self.open(give.on.into())?;
        let (id, act) = (PermitId(self.ids.next()), self.act);
        let permit = Permit {
            id,
            task,
            to: to.id,
            act,
        };
        self.now.push(Change::Add(Fixed::Permit(permit)))?;
        (self.grant, self.record) = (Some(id.0), Some(id.0));
        self.rights_changed(give.on, None, Some(Value::Record(id.0)), None)?;
        Ok(([give.on.into()].into(), Decision::Permit))
    }

    /// 任せた人と、元の持ち主（決定権者。`answer` では宛先）が取り消せる。受け取った人は返せる。
    pub(super) fn revoke(&mut self, revoke: &GrantRevoke) -> Done<V> {
        let found = self.now.handed(revoke.grant)?;
        let (handed, live) = found.ok_or_else(|| Reason::NotFound.stop())?;
        if handed.id() != revoke.grant {
            return Err(Stop::Broken("違う権利が返った"));
        }
        let on = handed.on();
        let object = self.target(on)?;
        self.needs_judgement()?;
        let root = match &handed {
            Handed::Grant(own) if own.right == Right::Answer => own.on_behalf_of,
            _ => owner(&self.now, on)?,
        };
        let who = self.judge.id;
        if who != handed.from() && who != handed.to() && Some(who) != root {
            let needed = Needed {
                on: object.obj().kind,
                rights: &[],
                to_pass: false,
                root: self.sent_actor(root)?,
            };
            return Err(Reason::NotEntrusted(needed).about([(on.into(), None)].into()));
        }
        self.expect(revoke.expect, object.item(false))?;
        if !live {
            return Err(Reason::AlreadyEnded.about([(on.into(), None)].into()));
        }

        self.open(on.into())?;
        self.end_handed(&handed, revoke.reason.as_ref())?;
        Ok(([on.into()].into(), Decision::Revoke))
    }

    /// 権利か許可を終わらせ、書いた理由を返す。
    pub(super) fn end_handed(
        &mut self,
        handed: &Handed,
        reason: Option<&String>,
    ) -> Result<Option<TextId>, Stop<V::Error>> {
        let (id, on) = (handed.id(), handed.on());
        self.record = Some(id);
        let reason = self.write_reason(on.into(), reason)?;
        let act = self.act;
        self.now.push(Change::End(match handed {
            Handed::Grant(own) => End::Grant {
                id: own.id,
                reason,
                act,
            },
            Handed::Permit(own) => End::Permit {
                id: own.id,
                reason,
                act,
            },
        }))?;
        self.rights_changed(on, Some(Value::Record(id)), None, reason)?;
        Ok(reason)
    }

    /// 管理者が、本人として決定権者になる。前の決定権者が任せた分は、たどれなくなって止まる。
    pub(super) fn take_over(&mut self, take: &GrantTakeOver) -> Done<V> {
        let mut object = self.target(take.on)?;
        self.needs_person(InPerson::Act)?;
        self.needs_admin()?;
        self.expect(take.expect, object.item(false))?;
        let (obj, new) = (Obj::from(take.on), self.judge.id);
        let held = object.held_mut().ok_or(Stop::Broken("決定権者がない"))?;
        let old = core::mem::replace(&mut held.owner, new);
        if old != new {
            self.open(obj)?;
            self.put(object)?;
            let [from, to] = [old, new].map(|id| Some(Value::Obj(id.into())));
            self.rights_changed(take.on, from, to, None)?;
        }
        Ok(([obj].into(), Decision::Grant))
    }

    // ---- 部品 ----

    pub(super) fn target(&self, on: Node) -> Result<Object, Stop<V::Error>> {
        let object = find(&self.now, on.into())?;
        let object = object.ok_or_else(|| Reason::NotFound.stop())?;
        match readable(&self.now, &object, &self.reader)? {
            true => Ok(object),
            false => Err(Reason::Withheld.stop()),
        }
    }

    /// 相手として渡されたActor。
    pub(super) fn other_actor(&self, id: ActorId) -> Result<Actor, Stop<V::Error>> {
        let refs = || [(id.into(), None)].into();
        let found = actor(&self.now, id)?.ok_or_else(|| Reason::NotFound.about(refs()))?;
        match readable(&self.now, &Object::Actor(found.clone()), &self.reader)? {
            true => Ok(found),
            false => Err(Reason::Withheld.about(refs())),
        }
    }

    fn can_receive(
        &self,
        give: &GrantGive,
        object: &Object,
        to: &Actor,
    ) -> Result<(), Stop<V::Error>> {
        self.expect(give.expect, object.item(false))?;
        match to.now.state {
            Life::Active => Ok(()),
            Life::Retired => Err(Reason::RetiredActor.about([(to.id.into(), None)].into())),
        }
    }

    /// 任せた記録を残す。もうある組は、重ねて残さない。
    pub(super) fn entrust(
        &mut self,
        pairs: Vec<(ActorId, ActorId)>,
        by: EntrustedBy,
    ) -> Result<(), Stop<V::Error>> {
        for (from, to) in pairs {
            if !self.now.entrusted(from)?.contains(&to) {
                let act = self.act;
                self.now
                    .push(Change::Add(Fixed::Entrustment { from, to, by, act }))?;
            }
        }
        Ok(())
    }

    /// 権利が変わったことを履歴に残し、対象の更新番号を増やす。
    fn rights_changed(
        &mut self,
        on: Node,
        from: Option<Value>,
        to: Option<Value>,
        reason: Option<TextId>,
    ) -> Result<(), Stop<V::Error>> {
        let obj = Obj::from(on);
        let object = find(&self.now, obj)?.ok_or(Stop::Broken("操作の相手がない"))?;
        let version = object.item(false).version;
        self.event(Event {
            version,
            from,
            to,
            reason,
            ..Event::new(EventKind::Rights, obj)
        })?;
        self.put(object)
    }
}
