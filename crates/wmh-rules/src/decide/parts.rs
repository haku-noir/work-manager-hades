//! TaskとGoalに共通の、定義、版、担当、結び付きの部品。

use alloc::collections::BTreeSet;

use super::*;
use crate::{rights::assigning, view::TextAudience};

/// 結んだ相手の、増えた分と減った分。
#[derive(Default)]
pub(super) struct Turned<T> {
    pub added: BTreeSet<T>,
    pub removed: BTreeSet<T>,
}

impl<T: Copy + Ord> Turned<T> {
    /// `given` がなければ、変えない。
    pub(super) fn new(now: impl IntoIterator<Item = T>, given: Option<&Vec<T>>) -> Self {
        let now: BTreeSet<T> = now.into_iter().collect();
        let given = given.map_or(now.clone(), |own| own.iter().copied().collect());
        Self {
            added: given.difference(&now).copied().collect(),
            removed: now.difference(&given).copied().collect(),
        }
    }

    /// 変わった分。結んだものなら `true`。
    pub(super) fn all(&self) -> impl Iterator<Item = (T, bool)> {
        let added = self.added.iter().map(|own| (*own, true));
        added.chain(self.removed.iter().map(|own| (*own, false)))
    }
}

pub(super) fn is_over(object: &Object) -> bool {
    match object {
        Object::Goal(own) => matches!(own.now.state, GoalState::Achieved | GoalState::Abandoned),
        Object::Task(own) => matches!(own.now.state, TaskState::Done | TaskState::Cancelled),
        _ => false,
    }
}

/// 次の版の番号にする。これまでに使った番号の次で、使い回さない（WMH-13）。
pub(super) fn next_version<E>(own: &mut Version, obj: Obj) -> Result<(Ver, Event), Stop<E>> {
    let used = own.used.checked_add(1);
    let version = used.and_then(Ver::new);
    let version = version.ok_or(Stop::Broken("版の番号が尽きた"))?;
    let from = own.now.replace(version);
    own.used = version.number();
    let event = Event {
        from: from.map(Value::Version),
        to: Some(Value::Version(version)),
        ..Event::new(EventKind::Version, obj)
    };
    Ok((version, event))
}

impl<V: View> Desk<'_, V> {
    /// 文章を書く。前と同じなら前のまま、空なら `None`。
    pub(super) fn rewrite(
        &mut self,
        of: Obj,
        field: Field,
        old: Option<TextId>,
        text: &str,
    ) -> Result<Option<TextId>, Stop<V::Error>> {
        if text.trim().is_empty() {
            return Ok(None);
        }
        match old {
            Some(old) if self.now.same_text(old, text)? => Ok(Some(old)),
            _ => self.write(of, field, text, None).map(Some),
        }
    }

    pub(super) fn reference(&self, id: RefId) -> Result<Ref<TextId>, Stop<V::Error>> {
        let to = self.now.reference(id)?;
        to.ok_or(Stop::Broken("参照がない"))
    }

    /// 同じ相手の、同じ所を指しているか。
    pub(super) fn is_same_ref(&self, old: RefId, new: &Ref) -> Result<bool, Stop<V::Error>> {
        let old = self.reference(old)?;
        let (mut ids, mut texts) = (Vec::new(), Vec::new());
        let shape = old.map(|id| ids.push(id));
        if shape != new.clone().map(|text| texts.push(text)) {
            return Ok(false);
        }
        for (id, text) in ids.into_iter().zip(&texts) {
            if !self.now.same_text(id, text)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// 前の参照の文章を、読む相手に送れるか。送れなければ、置き換える編集を断る。同じ内容かどうかが、
    /// 版と更新番号の違いに表れるため（WMH-17）。
    pub(super) fn reads(&self, of: Obj, refs: &[RefId]) -> Result<(), Stop<V::Error>> {
        for id in refs {
            if !self.sends_ref(*id)? {
                return Err(Reason::Withheld.about([(of, None)].into()));
            }
        }
        Ok(())
    }

    /// 参照の中の文章を、読む相手に送れるか。
    pub(super) fn sends_ref(&self, id: RefId) -> Result<bool, Stop<V::Error>> {
        let (to, mut texts) = (self.reference(id)?, Vec::new());
        let _ = to.map(|id| texts.push(id));
        for id in texts {
            if !self.sends_text(id)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// 前の文章を、読む相手に送れるか。
    pub(super) fn reads_text(&self, of: Obj, id: TextId) -> Result<(), Stop<V::Error>> {
        match self.sends_text(id)? {
            true => Ok(()),
            false => Err(Reason::Withheld.about([(of, None)].into())),
        }
    }

    fn sends_text(&self, id: TextId) -> Result<bool, Stop<V::Error>> {
        match self.now.text_audience(id)? {
            TextAudience::Missing => Err(Stop::Broken("参照の文章がない")),
            TextAudience::Follows => Ok(true),
            TextAudience::Own(value) => Ok(value.readable(&self.reader)),
        }
    }

    /// `given` を指す参照。前と同じものは、前のまま使う。
    pub(super) fn keep_refs(
        &mut self,
        of: Obj,
        role: Role,
        mut left: Vec<RefId>,
        given: &[Ref],
    ) -> Result<Vec<RefId>, Stop<V::Error>> {
        let mut all = Vec::new();
        for to in given {
            let mut same = None;
            for (at, own) in left.iter().enumerate() {
                if self.is_same_ref(*own, to)? {
                    same = Some(at);
                    break;
                }
            }
            all.push(match same {
                Some(at) => left.remove(at),
                None => {
                    self.wrote = true;
                    self.refer(of, role, to)?
                }
            });
        }
        Ok(all)
    }

    /// 結び付きを足すか外す。
    pub(super) fn retie(
        &mut self,
        obj: Obj,
        edge: Edge,
        other: Obj,
        added: bool,
    ) -> Result<Event, Stop<V::Error>> {
        self.now.push(match added {
            true => Change::Link(edge),
            false => Change::Unlink(edge),
        })?;
        let other = Some(Value::Obj(other));
        let (from, to) = if added { (None, other) } else { (other, None) };
        Ok(Event {
            from,
            to,
            ..Event::new(EventKind::Link, obj)
        })
    }

    /// 担当の記録を足す。
    pub(super) fn assign(
        &mut self,
        on: Node,
        from: Option<ActorId>,
        to: Option<ActorId>,
    ) -> Result<Event, Stop<V::Error>> {
        let act = self.act;
        self.now
            .push(Change::Add(Fixed::Assignment { on, to, act }))?;
        let [from, to] = [from, to].map(|own| own.map(|id| Value::Obj(id.into())));
        Ok(Event {
            from,
            to,
            ..Event::new(EventKind::Assignment, on.into())
        })
    }

    /// 担当になった相手を、決めた人と、Taskなら決定権者が、任せた相手として残す（WMH-22）。
    pub(super) fn entrust_worker(
        &mut self,
        on: Node,
        by: ActorId,
        worker: ActorId,
    ) -> Result<(), Stop<V::Error>> {
        let pairs = assigning(&self.now, on, by, worker)?;
        self.entrust(pairs, EntrustedBy::Assignment)
    }

    /// 内容の元を残す。
    pub(super) fn derive(
        &mut self,
        obj: Obj,
        origins: &[Origin],
    ) -> Result<Vec<Event>, Stop<V::Error>> {
        let mut events = Vec::new();
        for origin in origins {
            self.refer(obj, Role::DerivedFrom, &origin.to)?;
            let to = match origin.to {
                Ref::Wmh(to, ..) => Some(Value::Obj(to)),
                _ => None,
            };
            events.push(Event {
                field: Some(Field::DerivedFrom),
                to,
                ..Event::new(EventKind::Link, obj)
            });
        }
        Ok(events)
    }

    /// 履歴に、変えた後の版と理由を付けて残す。
    pub(super) fn tell_at(
        &mut self,
        version: Option<Ver>,
        events: Vec<Event>,
        reason: Option<TextId>,
    ) -> Result<(), Stop<V::Error>> {
        events.into_iter().try_for_each(|event| {
            self.event(Event {
                version,
                reason,
                ..event
            })
        })
    }

    /// 直した対象の値を、新しい元と結ぶ先に合わせる。文章を書いたなら、会話の値にも合わせる（WMH-33）。
    pub(super) fn revalue(
        &mut self,
        obj: Obj,
        before: Audience,
        sources: &[Audience],
    ) -> Result<(), Stop<V::Error>> {
        let after = match self.wrote {
            true => self.written(&before, sources)?,
            false => sources
                .iter()
                .fold(before.clone(), |now, source| now.strictest(source)),
        };
        self.tighten(obj, before, after)
    }
}

/// 変わった文章だけを、履歴に足す。
pub(super) fn edited<const N: usize>(
    obj: Obj,
    old: [(Field, Option<TextId>); N],
    new: [(Field, Option<TextId>); N],
    events: &mut Vec<Event>,
) {
    for ((field, from), (_, to)) in old.into_iter().zip(new) {
        events.extend((from != to).then(|| Event {
            field: Some(field),
            from: from.map(Value::Text),
            to: to.map(Value::Text),
            ..Event::new(EventKind::Edited, obj)
        }));
    }
}

/// 依頼者は決定権者になるので、判断できる、活動中のActorに限る。
pub(super) fn can_request<E>(who: &Actor) -> Result<(), Stop<E>> {
    can_decide(who, Input::Requester)
}

/// `input` に渡せるのは、判断できる、活動中のActor。
pub(super) fn can_decide<E>(who: &Actor, input: Input) -> Result<(), Stop<E>> {
    let about = [(who.id.into(), None)].into();
    match who.kind {
        ActorKind::Automation => Err(Reason::Unfit(input).about(about)),
        _ => can_work(who),
    }
}

pub(super) fn can_work<E>(who: &Actor) -> Result<(), Stop<E>> {
    match who.now.state {
        Life::Active => Ok(()),
        Life::Retired => Err(Reason::RetiredActor.about([(who.id.into(), None)].into())),
    }
}
