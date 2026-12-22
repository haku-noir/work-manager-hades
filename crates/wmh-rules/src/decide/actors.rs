//! Actorの登録と変更（WMH-23、24）。

use super::*;

type Done<V> = Result<(Obj, Decision), Stop<<V as View>::Error>>;

impl<V: View> Desk<'_, V> {
    /// 人の登録は管理者、管理者の指名は管理者が本人として行う。ほかの登録は、誰でもできる。
    pub(super) fn add_actor(&mut self, add: &ActorAdd) -> Done<V> {
        let (kind, admin) = (add.kind, add.admin);
        if admin {
            self.needs_person()?;
        }
        if admin || kind == ActorKind::Person {
            self.needs_admin()?;
        }
        if admin && kind != ActorKind::Person {
            return Err(Reason::AdminNotPerson.stop());
        }
        let id = ActorId(self.ids.next());
        self.open(id.into())?;
        let name = self.write_name(id, &add.name)?;
        let now = ActorNow {
            name,
            admin,
            state: Life::Active,
            rev: Rev(1),
        };
        self.make(Object::Actor(Actor {
            id,
            kind,
            made: self.act,
            now,
        }))?;
        Ok((id.into(), Decision::Register))
    }

    pub(super) fn edit_actor(&mut self, edit: &ActorEdit) -> Done<V> {
        let id = edit.actor;
        let old = actor(&self.now, id)?.ok_or_else(|| Reason::NotFound.stop())?;
        if !readable(&self.now, &Object::Actor(old.clone()), &self.reader)? {
            return Err(Reason::Withheld.stop());
        }
        let mut new = old.clone();
        new.now.admin = edit.admin.unwrap_or(old.now.admin);
        new.now.state = edit.state.unwrap_or(old.now.state);
        // 活動の再開で管理の権利が戻るときも、管理者の指名と同じに扱う
        if new.now.admin != old.now.admin || (is_admin(&new) && !is_admin(&old)) {
            self.needs_person()?;
        }
        self.needs_admin()?;
        self.expect(edit.expect, Object::Actor(old.clone()).item(false))?;
        if new.now.admin && !old.now.admin && old.kind != ActorKind::Person {
            return Err(Reason::AdminNotPerson.about([(id.into(), None)].into()));
        }
        if is_admin(&old) && !is_admin(&new) && !self.has_other_admin(id)? {
            return Err(Reason::LastAdmin.about([(id.into(), None)].into()));
        }

        self.open(id.into())?;
        let event = |kind| Event::new(kind, id.into());
        if let Some(name) = &edit.name
            && !self.now.same_text(old.now.name, name)?
        {
            new.now.name = self.write_name(id, name)?;
            self.event(Event {
                field: Some(Field::Name),
                from: Some(Value::Text(old.now.name)),
                to: Some(Value::Text(new.now.name)),
                ..event(EventKind::Edited)
            })?;
        }
        if new.now.admin != old.now.admin {
            self.event(Event {
                from: Some(Value::Flag(old.now.admin)),
                to: Some(Value::Flag(new.now.admin)),
                ..event(EventKind::Rights)
            })?;
        }
        if new.now.state != old.now.state {
            self.event(Event {
                from: Some(Value::State(State::Life(old.now.state))),
                to: Some(Value::State(State::Life(new.now.state))),
                ..event(EventKind::State)
            })?;
        }
        if new != old {
            self.put(Object::Actor(new))?;
        }
        Ok((id.into(), Decision::Edit))
    }

    /// 名前を書く。Actorは公開範囲を持たないので、エージェントが書いた名前は、文章ごとに値を持つ。
    fn write_name(&mut self, id: ActorId, name: &str) -> Result<TextId, Stop<V::Error>> {
        let audience = self.own_audience()?;
        self.write(id.into(), Field::Name, name, audience)
    }

    fn has_other_admin(&self, id: ActorId) -> Result<bool, Stop<V::Error>> {
        for other in self.now.admins()? {
            if other != id && actor(&self.now, other)?.is_some_and(|other| is_admin(&other)) {
                return Ok(true);
            }
        }
        Ok(false)
    }
}

/// 管理者として数えるか。活動を終えた人は数えない。
fn is_admin(actor: &Actor) -> bool {
    actor.kind == ActorKind::Person && actor.now.admin && actor.now.state == Life::Active
}
