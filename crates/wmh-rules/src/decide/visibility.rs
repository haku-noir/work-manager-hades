//! 公開範囲：作るときの値、結んだときの値、後から変える操作（WMH-17、26、32、33）。

use alloc::collections::{BTreeMap, BTreeSet};

use super::*;
use crate::rights::{may_narrow, reach};

/// `visibility`。省いた `ai` と `external` は変えない。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Visibility {
    /// 変える対象と、読んだときの更新番号。
    pub targets: Vec<(Obj, Option<Rev>)>,
    pub ai: Option<Ai>,
    pub external: Option<External>,
    /// 結んだ記録にも当てはめるか。省くと、厳しくする分は人が判断したときだけ当てはめ、緩める分は
    /// 当てはめない。元にした記録には、これに関係なく、厳しくした分を伝える。
    pub linked: Option<bool>,
    pub reason: Option<String>,
}

impl Visibility {
    pub(super) fn check<E>(&self) -> Result<(), Stop<E>> {
        if self.targets.is_empty() {
            return Err(Reason::Missing(Input::Target).stop());
        }
        if self.ai.is_none() && self.external.is_none() {
            return Err(Reason::Missing(Input::Ai).stop());
        }
        let follows = |obj: &Obj| matches!(obj.kind, Kind::Actor | Kind::Run);
        match self.targets.iter().find(|(obj, _)| follows(obj)) {
            Some((obj, _)) => Err(Reason::NoAudience.about([(*obj, None)].into())),
            None => Ok(()),
        }
    }
}

/// 一つの対象の、前と後の値。
struct Turn {
    obj: Obj,
    before: Audience,
    after: Audience,
}

impl Turn {
    fn closes(&self) -> bool {
        self.before.strictest(&self.after) != self.before
    }

    fn opens(&self) -> bool {
        self.after.strictest(&self.before) != self.after
    }
}

/// 結んだ記録に、どの向きの変化を当てはめるか。緩める分は、元にした記録にも同じに当てはめる。
#[derive(Clone, Copy, Default)]
struct Along {
    close: bool,
    open: bool,
}

/// 作るものの値を決める、元と結ぶ先。
#[derive(Clone, Copy, Default)]
pub(super) struct Basis<'a> {
    pub derived_from: &'a [Origin],
    /// 成果物の元。ほかの製品のものは、値を持たないので数えない。
    pub made_from: &'a [Ref],
    /// 結ぶ先のすべて。値を引き継ぐかは、種類で決まる。
    pub ties: &'a [Obj],
}

/// `from` に結んだ `to` が、`from` の値を引き継ぐか。
fn hands_down(from: Kind, to: Kind) -> bool {
    match from {
        Kind::Project => matches!(
            to,
            Kind::Goal | Kind::Question | Kind::Task | Kind::Artifact | Kind::Doc
        ),
        Kind::Goal => matches!(to, Kind::Task | Kind::Question),
        // 成果物は、報告と一緒に登録したとき
        Kind::Task => matches!(
            to,
            Kind::Task | Kind::Question | Kind::Report | Kind::Artifact
        ),
        _ => false,
    }
}

impl<V: View> Desk<'_, V> {
    // ---- 作るとき、結ぶとき ----

    /// `kind` を作るときに合わせる値を集める。元と結ぶ先が、あって、読む相手に送れることも確かめる。
    pub(super) fn sources(
        &self,
        kind: Kind,
        basis: Basis,
    ) -> Result<Vec<Audience>, Stop<V::Error>> {
        let mut values = Vec::new();
        for origin in basis.derived_from {
            values.extend(origin.audience.clone());
            values.extend(self.source(&origin.to)?);
        }
        for made_from in basis.made_from {
            values.extend(self.source(made_from)?);
        }
        for tie in basis.ties {
            let value = self.source(&Ref::Wmh(*tie, None, None))?;
            values.extend(value.filter(|_| hands_down(tie.kind, kind)));
        }
        Ok(values)
    }

    fn source(&self, to: &Ref) -> Result<Option<Audience>, Stop<V::Error>> {
        let Ref::Wmh(obj, version, _) = *to else {
            return Ok(None);
        };
        let object = self.seen(obj, || [(obj, version)].into())?;
        Ok(object.audience().cloned())
    }

    /// 読む相手に送れる対象を読む。ないか、送れなければ、`refs` を示して断る（WMH-17）。
    fn seen(
        &self,
        obj: Obj,
        refs: impl Fn() -> Vec<(Obj, Option<Ver>)>,
    ) -> Result<Object, Stop<V::Error>> {
        let object = find(&self.now, obj)?.ok_or_else(|| Reason::NotFound.about(refs()))?;
        match readable(&self.now, &object, &self.reader)? {
            true => Ok(object),
            false => Err(Reason::Withheld.about(refs())),
        }
    }

    /// 作るものの値。指定した値、集めた値、会話の値の、最も厳しいもの。指定より厳しくなれば知らせる。
    pub(super) fn made_value(
        &mut self,
        obj: Obj,
        (ai, external): (Option<Ai>, Option<External>),
        sources: &[Audience],
    ) -> Result<Audience, Stop<V::Error>> {
        let unspecified = Audience::unspecified();
        let own = Audience {
            ai: ai.unwrap_or(unspecified.ai),
            external: external.unwrap_or(unspecified.external),
        };
        let value = self.written(&own, sources)?;
        if value != own {
            self.warn(WarningCode::StricterApplied, obj);
        }
        Ok(value)
    }

    /// 今ある `obj` を `ties` に結んだとき、厳しい方に変える。外したときは呼ばない（緩めない）。
    #[cfg_attr(not(test), expect(dead_code, reason = "使う操作がまだない"))]
    pub(super) fn tie(&mut self, obj: Obj, ties: &[Obj]) -> Result<(), Stop<V::Error>> {
        let basis = Basis {
            ties,
            ..Basis::default()
        };
        let sources = self.sources(obj.kind, basis)?;
        let Some(before) = self.value_of(obj)? else {
            return Ok(());
        };
        let after = sources
            .iter()
            .fold(before.clone(), |now, source| now.strictest(source));
        self.tighten(obj, before, after)
    }

    // ---- 後から変える ----

    pub(super) fn change_visibility(&mut self, change: &Visibility) -> Done<V> {
        let alone = change.targets.len() == 1;
        let refs = |obj| match alone {
            true => Vec::new(),
            false => [(obj, None)].into(),
        };
        let mut turns: Vec<Turn> = Vec::new();
        let mut objects = Vec::new();
        for (obj, expect) in &change.targets {
            let object = self.seen(*obj, || refs(*obj))?;
            let before = object.audience().cloned();
            let before = before.ok_or(Stop::Broken("公開範囲がない"))?;
            let after = Audience {
                ai: change.ai.clone().unwrap_or(before.ai.clone()),
                external: change.external.unwrap_or(before.external),
            };
            objects.push((object, *expect));
            if turns.iter().all(|own| own.obj != *obj) {
                let obj = *obj;
                turns.push(Turn { obj, before, after });
            }
        }
        let own = self.by.kind == ActorKind::Person && self.act.by == self.act.decided_by;
        if turns.iter().any(Turn::opens) && !own {
            return Err(Reason::NeedsPersonToLoosen.stop());
        }
        self.needs_judgement()?;
        for turn in &turns {
            if !self.may_turn(turn)? {
                return Err(Reason::NotEntrusted.about(refs(turn.obj)));
            }
        }
        for (object, expect) in &objects {
            self.expect(*expect, object.item(false))?;
        }

        let along = Along {
            close: change
                .linked
                .unwrap_or(self.judge.kind == ActorKind::Person),
            open: change.linked == Some(true),
        };
        let told = self.conveyed(&turns, along)?;
        for turn in told.iter().filter(|turn| turn.opens()) {
            let about = || [(turn.obj, None)].into();
            self.seen(turn.obj, about)?;
            if !self.may_turn(turn)? {
                return Err(Reason::NotEntrusted.about(about()));
            }
        }

        let targets: Vec<Obj> = turns.iter().map(|turn| turn.obj).collect();
        let main = targets[..].first().copied();
        let main = main.ok_or(Stop::Broken("操作の相手がない"))?;
        self.open(main)?;
        let reason = self.write_reason(main, change.reason.as_ref())?;
        self.turn(turns, reason)?;
        self.turn(told, None)?;
        Ok((targets, Decision::Audience))
    }

    /// 判断した人が、その向きに変えてよいか。緩めるのは、厳しくできる人か、管理者。
    fn may_turn(&self, turn: &Turn) -> Result<bool, Stop<V::Error>> {
        let object = find(&self.now, turn.obj)?.ok_or(Stop::Broken("操作の相手がない"))?;
        let narrow = may_narrow(&self.now, &self.judge, &object)?;
        Ok(narrow || (!turn.closes() && self.judge.is_admin()))
    }

    /// 書いた文章や結び付きに合わせて、対象を厳しくする。元にした記録にだけ伝える（WMH-32）。
    pub(super) fn tighten(
        &mut self,
        obj: Obj,
        before: Audience,
        after: Audience,
    ) -> Result<(), Stop<V::Error>> {
        if after == before {
            return Ok(());
        }
        self.warn(WarningCode::StricterApplied, obj);
        let turns = Vec::from([Turn { obj, before, after }]);
        let told = self.conveyed(&turns, Along::default())?;
        self.turn(turns, None)?;
        self.turn(told, None)
    }

    /// `turns` から伝わって変わる、ほかの対象。
    ///
    /// 結び付きは、直接変えた対象からだけたどる。元にした記録へは、そこで届いたすべてからたどる。
    fn conveyed(&self, turns: &[Turn], along: Along) -> Result<Vec<Turn>, Stop<V::Error>> {
        let now = &self.now;
        let mut values: BTreeMap<Obj, Audience> = BTreeMap::new();
        for turn in turns {
            let linked = reach(&[turn.obj], |of| now.linked(of))?;
            let here = BTreeSet::from([turn.obj]);
            let closed = Audience::newly_closed(&turn.before, &turn.after);
            let opened = Audience::newly_opened(&turn.before, &turn.after);
            let starts = if along.close { &linked } else { &here };
            let close = |own: &Audience| own.strictest(&closed);
            let told = self.told(&values, starts, close)?;
            values.extend(told);
            if along.open {
                let told = self.told(&values, &linked, |own| own.loosest(&opened))?;
                values.extend(told);
            }
        }
        let mut told = Vec::new();
        for (obj, after) in values {
            let direct = turns.iter().any(|turn| turn.obj == obj);
            let before = self.value_of(obj)?.filter(|before| *before != after);
            told.extend(
                before
                    .filter(|_| !direct)
                    .map(|before| Turn { obj, before, after }),
            );
        }
        Ok(told)
    }

    /// `starts` と、それを元にした記録に `shift` を当てる。`values` は、途中までの値。
    fn told(
        &self,
        values: &BTreeMap<Obj, Audience>,
        starts: &BTreeSet<Obj>,
        shift: impl Fn(&Audience) -> Audience,
    ) -> Result<BTreeMap<Obj, Audience>, Stop<V::Error>> {
        spread(
            starts.iter().copied(),
            shift,
            |of| Ok(self.now.derived(*of)?),
            |of| match values.get(of) {
                Some(own) => Ok(Some(own.clone())),
                None => self.value_of(*of),
            },
        )
    }

    fn value_of(&self, obj: Obj) -> Result<Option<Audience>, Stop<V::Error>> {
        let object = find(&self.now, obj)?;
        Ok(object.as_ref().and_then(Object::audience).cloned())
    }

    /// 値を置き換え、1件ずつ履歴に残す。
    fn turn(&mut self, turns: Vec<Turn>, reason: Option<TextId>) -> Result<(), Stop<V::Error>> {
        for Turn { obj, before, after } in turns {
            if before == after {
                continue;
            }
            let mut object = find(&self.now, obj)?.ok_or(Stop::Broken("操作の相手がない"))?;
            let own = object.audience_mut();
            *own.ok_or(Stop::Broken("公開範囲がない"))? = after.clone();
            let version = object.item(false).version;
            self.put(object)?;
            self.event(Event {
                version,
                from: Some(Value::Audience(before)),
                to: Some(Value::Audience(after)),
                reason,
                ..Event::new(EventKind::Visibility, obj)
            })?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
