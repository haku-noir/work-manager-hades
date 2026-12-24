//! 公開範囲：作るときの値、結んだときの値、後から変える操作（WMH-17、26、32、33）。

use alloc::collections::{BTreeMap, BTreeSet};

use super::{questions::group_title, *};
use crate::{
    rights::{may_narrow, reach},
    view::{TextAudience, audience_of},
};

/// `visibility`。省いた `ai` と `external` は変えない。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Visibility {
    /// 変える対象と、読んだときの更新番号。
    pub targets: Vec<(Obj, Option<Rev>)>,
    pub ai: Option<Ai>,
    pub external: Option<External>,
    /// 結んだ記録にも当てはめるか。
    ///
    /// - 省くと、人が判断したときだけ、新しく送れなくなった分を当てはめる。緩めるのは、そのものだけ
    /// - `true` は、人の判断だけ。指定した値で送れない分は、もう送れなかった分も当てはめる。緩める分は、
    ///   結んだ記録と元にした記録の両方に当てはめる。まだ送れないほかの元がある対象は、指定したものも
    ///   含めて緩められない
    /// - `false` は、当てはめない
    ///
    /// 元にした記録には、これに関係なく、新しく送れなくなった分を伝える。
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

/// 結んだ記録への当てはめ方。
enum Along {
    /// 当てはめない。
    Nothing,
    /// 新しく送れなくなった分だけ。
    Closed,
    /// 指定した値で送れない分のすべてと、緩める分。緩める分は、元にした記録にも当てはめる。
    All { limit: Audience },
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

/// 値をたどれる元か（WMH-26、32）。形の分からない `wmh:` の参照を外のものとして通すと、元の対象の
/// 値を確かめられない。
fn traceable<E>(to: &Ref) -> Result<(), Stop<E>> {
    match to {
        Ref::Wmh(obj, version, _) if matches!(obj.kind, Kind::Actor | Kind::Run) => {
            Err(Reason::OriginNotAllowed.about([(*obj, *version)].into()))
        }
        Ref::Unknown(text) if text.starts_with("wmh:") => Err(Reason::MalformedOrigin.stop()),
        _ => Ok(()),
    }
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

    /// `kind` を作るときに合わせる値を集める。元の値をたどれることと、元と結ぶ先が、あって、読む相手に
    /// 送れることも確かめる。
    pub(super) fn sources(
        &self,
        kind: Kind,
        basis: Basis,
    ) -> Result<Vec<Audience>, Stop<V::Error>> {
        for origin in basis.derived_from {
            traceable(&origin.to)?;
            if origin.audience.is_none() && !matches!(origin.to, Ref::Wmh(..)) {
                return Err(Reason::Missing(Input::DerivedFrom).stop());
            }
        }
        basis.made_from.iter().try_for_each(traceable)?;
        let mut values = Vec::new();
        for origin in basis.derived_from {
            values.extend(origin.audience.clone());
            values.extend(self.contents(&origin.to)?);
        }
        for made_from in basis.made_from {
            values.extend(self.contents(made_from)?);
        }
        for tie in basis.ties {
            let value = self.source(&Ref::Wmh(*tie, None, None))?;
            values.extend(value.filter(|_| hands_down(tie.kind, kind)));
        }
        Ok(values)
    }

    /// 元に挙げたものの値と、それを読んだときに、一緒に読んだかもしれない文章の値。ほかの製品のものは、数えない。
    ///
    /// 会話の値があれば、読んだ文章の値は、そこに残っている。読んだはずのないものは引き継がない。値から、
    /// あることを推し量れるのも防ぐ（WMH-17）。
    fn contents(&self, to: &Ref) -> Result<Vec<Audience>, Stop<V::Error>> {
        let mut values = Vec::from_iter(self.source(to)?);
        let unknown = matches!(self.request.conversation, Conversation::NotGiven);
        if let Ref::Wmh(obj, ..) = *to
            && unknown
            && self.by.kind == ActorKind::Agent
        {
            let shown = self.shown_with(obj)?.into_iter();
            values.extend(shown.filter(|own| self.may_have_read(own)));
        }
        Ok(values)
    }

    /// 対象と一緒に示すことのある文章の、それぞれを示してよい相手の値。文章だけの値と、書いた対象の値の
    /// 両方を合わせる。
    ///
    /// - 対象に書いた文章と、対象の履歴が指す文章
    /// - 問い：組の題。組の問いを、すべて送れる相手にだけ示す
    /// - Task：有効な受入の注記。報告に書いてある
    /// - 報告：Taskの題。報告の題は、それから作る
    fn shown_with(&self, obj: Obj) -> Result<Vec<Audience>, Stop<V::Error>> {
        let now = &self.now;
        let object = find(now, obj)?.ok_or(Stop::Broken("元の対象がない"))?;
        let mut values = Vec::new();
        let mut title = None;
        match &object {
            Object::Question(own) => {
                if let Some(group) = own.group {
                    let (id, value) = group_title(now, group)?;
                    title = Some(id);
                    values.push(value);
                }
            }
            Object::Task(own) => {
                if let Some(accepted) = now.accepted(own.id)?
                    && let Some(note) = accepted.note
                {
                    let own = match now.text_audience(note)? {
                        TextAudience::Missing => return Err(Stop::Broken("受入の注記がない")),
                        TextAudience::Follows => None,
                        TextAudience::Own(own) => Some(own),
                    };
                    values.push(self.shown_to(accepted.report.into(), own.as_ref())?);
                }
            }
            Object::Report(own) => values.push(self.shown_to(own.task.into(), None)?),
            _ => {}
        }
        for beside in now.beside(obj)? {
            if title != Some(beside.text) {
                values.push(self.shown_to(beside.of, beside.audience.as_ref())?);
            }
        }
        Ok(values)
    }

    /// `of` に書いた文章を、示してよい相手の値。
    fn shown_to(&self, of: Obj, own: Option<&Audience>) -> Result<Audience, Stop<V::Error>> {
        let object = find(&self.now, of)?.ok_or(Stop::Broken("文章を書いた対象がない"))?;
        let value = audience_of(&self.now, &object)?;
        Ok(own.map_or(value.clone(), |own| own.strictest(&value)))
    }

    /// 書いた人が、その値の文章を読んだことがあり得るか。どのAIか分からなければ、どれかのAIに送れるものは、
    /// 名前を渡して読んだかもしれない。
    fn may_have_read(&self, own: &Audience) -> bool {
        match &self.reader {
            Reader::AnyAi => own.readable(&Reader::Index),
            reader => own.readable(reader),
        }
    }

    /// 元として挙げられる形で、あって、読む相手に送れるか。版があれば、その版も。
    pub(super) fn traced(&self, to: &Ref) -> Result<(), Stop<V::Error>> {
        traceable(to)?;
        self.source(to)?;
        self.cited(core::slice::from_ref(to))
    }

    fn source(&self, to: &Ref) -> Result<Option<Audience>, Stop<V::Error>> {
        let Ref::Wmh(obj, version, _) = *to else {
            return Ok(None);
        };
        let object = self.seen(obj, || [(obj, version)].into())?;
        Ok(object.audience().cloned())
    }

    /// 読む相手に送れる対象を読む。ないか、送れなければ、`refs` を示して断る（WMH-17）。
    pub(super) fn seen(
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
        let object = self.seen(obj, || [(obj, None)].into())?;
        let sources = self.sources(obj.kind, basis)?;
        let Some(before) = object.audience().cloned() else {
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
        let person = self.judge.kind == ActorKind::Person;
        let along = match change.linked {
            Some(true) if !person => return Err(Reason::NeedsPersonToLink.stop()),
            Some(true) => Along::All {
                limit: Audience {
                    ai: change.ai.clone().unwrap_or_else(Ai::open),
                    external: change.external.unwrap_or(External::Public),
                },
            },
            None if person => Along::Closed,
            _ => Along::Nothing,
        };
        // 相手そのものが変わらなくても、下を厳しくし得るなら、厳しくする権利が要る
        let closes = matches!(&along, Along::All { limit } if *limit != Audience::unrestricted());
        self.needs_judgement()?;
        for turn in &turns {
            if !self.may_turn(turn, closes || turn.closes())? {
                return Err(Reason::NotEntrusted.about(refs(turn.obj)));
            }
        }
        for (object, expect) in &objects {
            self.expect(*expect, object.item(false))?;
        }

        let told = self.conveyed(&turns, &along)?;
        if matches!(along, Along::All { .. }) {
            self.may_open_along(&turns, &told)?;
        }

        let targets: Vec<Obj> = turns.iter().map(|turn| turn.obj).collect();
        let main = targets[..].first().copied();
        let main = main.ok_or(Stop::Broken("操作の相手がない"))?;
        self.open(main)?;
        let reason = self.write_reason(main, change.reason.as_ref())?;
        // 理由は、直接変えた対象に残す。それが変わらなければ、伝わった対象に残す
        let direct = turns.iter().any(|turn| turn.before != turn.after);
        self.turn(turns, reason)?;
        self.turn(told, reason.filter(|_| !direct))?;
        Ok((targets, Decision::Audience))
    }

    /// 判断した人が変えてよいか。緩めるだけなら、管理者でもよい。
    fn may_turn(&self, turn: &Turn, closes: bool) -> Result<bool, Stop<V::Error>> {
        let object = find(&self.now, turn.obj)?.ok_or(Stop::Broken("操作の相手がない"))?;
        let narrow = may_narrow(&self.now, &self.judge, &object)?;
        Ok(narrow || (!closes && self.judge.is_admin()))
    }

    /// 結んだ記録と一緒に緩めてよいか。緩められない対象が一つでもあれば、断る（WMH-26）。
    fn may_open_along(&self, turns: &[Turn], told: &[Turn]) -> Result<(), Stop<V::Error>> {
        let about = |obj| Vec::from([(obj, None)]);
        // 値が変わるかを見る前に、届く対象のすべてを確かめる。変わる対象だけを断ると、読めない対象の
        // 値が、答えの違いに表れる（WMH-17）
        for turn in turns.iter().filter(|turn| turn.opens()) {
            let linked = reach(&[turn.obj], |of| self.now.linked(of))?;
            let linked = Vec::from_iter(linked);
            for obj in reach(&linked, |of| self.now.derived(of))? {
                self.seen(obj, || about(obj))?;
            }
        }
        for turn in turns.iter().chain(told).filter(|turn| turn.opens()) {
            if !self.may_turn(turn, turn.closes())? {
                return Err(Reason::NotEntrusted.about(about(turn.obj)));
            }
            if self.has_closed_source(turn, turns, told)? {
                return Err(Reason::SourceStillClosed.about(about(turn.obj)));
            }
        }
        Ok(())
    }

    /// `turn` で緩める分を、まだ送れないほかの元があるか（WMH-26）。一緒に緩める元は、緩めた後の値で
    /// 見る。読む相手に送れない元と、ほかの製品の元は、値を確かめられないので、送れないものとして扱う。
    fn has_closed_source(
        &self,
        turn: &Turn,
        turns: &[Turn],
        told: &[Turn],
    ) -> Result<bool, Stop<V::Error>> {
        let opened = Audience::newly_opened(&turn.before, &turn.after);
        for source in self.now.sources(turn.obj)? {
            let Source::Wmh(source) = source else {
                return Ok(true);
            };
            let Some(object) = find(&self.now, source)? else {
                return Ok(true);
            };
            if !readable(&self.now, &object, &self.reader)? {
                return Ok(true);
            }
            let after = turns.iter().chain(told).find(|own| own.obj == source);
            let after = after.map(|own| &own.after).or(object.audience());
            if after.is_none_or(|after| after.strictest(&opened) != opened) {
                return Ok(true);
            }
        }
        Ok(false)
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
        let told = self.conveyed(&turns, &Along::Nothing)?;
        self.turn(turns, None)?;
        self.turn(told, None)
    }

    /// `turns` から伝わって変わる、ほかの対象。
    ///
    /// 結び付きは、直接変えた対象からだけたどる。届いた記録ごとに、そこで新しく送れなくなった分だけを、
    /// それを元にした記録に伝える。元の関係をたどる間は、先に厳しくなっている記録を通り越す。
    fn conveyed(&self, turns: &[Turn], along: &Along) -> Result<Vec<Turn>, Stop<V::Error>> {
        let now = &self.now;
        let mut values: BTreeMap<Obj, Audience> = BTreeMap::new();
        for turn in turns {
            let closed = Audience::newly_closed(&turn.before, &turn.after);
            let limit = match along {
                Along::Nothing | Along::Closed => &closed,
                Along::All { limit } => limit,
            };
            let linked = match along {
                Along::Nothing => BTreeSet::from([turn.obj]),
                Along::Closed | Along::All { .. } => reach(&[turn.obj], |of| now.linked(of))?,
            };
            for obj in &linked {
                let Some(before) = self.value_of(*obj)? else {
                    continue;
                };
                let after = match *obj == turn.obj {
                    true => turn.after.clone(),
                    false => before.strictest(limit),
                };
                let closed = Audience::newly_closed(&before, &after);
                let starts = BTreeSet::from([*obj]);
                let told = self.told(&values, &starts, |own| own.strictest(&closed))?;
                values.extend(told);
            }
            if matches!(along, Along::All { .. }) {
                let opened = Audience::newly_opened(&turn.before, &turn.after);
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
