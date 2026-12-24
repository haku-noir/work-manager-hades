//! 問いを確定する、保留する、再開する（WMH-1、14、18、21、25）。

use alloc::collections::BTreeSet;

use super::{parts::*, questions::*, *};
use crate::{rights::answer_reaches, view::question_definition};

/// 確定する答え。選択肢の番号か、本文が要る。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ConclusionInput {
    /// 選択肢の番号。1から始まる。
    pub choice: Option<u32>,
    pub text: Option<String>,
    /// 答えの効く範囲。
    pub scope: Option<String>,
    pub evidence: Vec<Ref>,
}

/// 確定する問いの一つ。`expect` は、必ず渡す。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConcludeItem {
    pub question: QuestionId,
    pub expect: Option<Rev>,
    pub answer: ConclusionInput,
    /// 対象に新しい版が出ていても、尋ねた版への答えとして確定するか。
    pub for_old_target: bool,
}

/// 確定する。二つ以上でもよい。一つでも通らなければ、全体を断る。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuestionConclude {
    pub items: Vec<ConcludeItem>,
}

/// 保留にする。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuestionDefer {
    pub question: QuestionId,
    pub expect: Option<Rev>,
    /// 再検討の条件。
    pub condition: String,
    pub reason: Option<String>,
}

impl ConclusionInput {
    pub(super) fn check<E>(&self) -> Result<(), Stop<E>> {
        let says = self
            .text
            .as_ref()
            .is_some_and(|text| !text.trim().is_empty());
        if self.choice.is_none() && !says {
            return Err(Reason::Missing(Input::Choice).stop());
        }
        citable(&self.evidence, Input::Evidence)
    }

    /// 選んだ番号が、`options` 個の選択肢にあるか。
    pub(super) fn suits<E>(&self, options: usize) -> Result<(), Stop<E>> {
        match self.choice {
            Some(no) if no == 0 || no as usize > options => {
                Err(Reason::Unfit(Input::Choice).stop())
            }
            _ => Ok(()),
        }
    }
}

impl QuestionConclude {
    pub(super) fn check<E>(&self) -> Result<(), Stop<E>> {
        if self.items.is_empty() {
            return Err(Reason::Missing(Input::Items).stop());
        }
        let all: BTreeSet<QuestionId> = self.items.iter().map(|own| own.question).collect();
        if all.len() < self.items.len() {
            return Err(Reason::Unfit(Input::Items).stop());
        }
        self.items.iter().try_for_each(|own| {
            let fits = match own.expect {
                None => Err(Reason::Missing(Input::Expect).stop()),
                Some(_) => own.answer.check(),
            };
            fits.map_err(|stop| self.at(own, stop))
        })
    }

    /// まとめて確定するときは、どの問いで断ったかを、先頭に示す。
    fn at<E>(&self, item: &ConcludeItem, stop: Stop<E>) -> Stop<E> {
        match stop {
            Stop::Reject(mut reject) if self.items.len() > 1 => {
                reject.refs.insert(0, (item.question.into(), None));
                Stop::Reject(reject)
            }
            stop => stop,
        }
    }
}

/// 質問した側か。
pub(super) fn asks<E>(who: &Actor, own: &Question) -> Result<(), Stop<E>> {
    match own.now.held.requester == Some(who.id) {
        true => Ok(()),
        false => Err(Reason::NotAsker.stop()),
    }
}

/// 確定できる人か。決める問いでは、宛先と、宛先が認めた相手。確かめる問いでは、質問した側（WMH-21）。
pub(super) fn concludes<V: View>(
    view: &V,
    who: &Actor,
    own: &Question,
) -> Result<(), Stop<V::Error>> {
    if own.kind == QuestionKind::Fact {
        return asks(who, own);
    }
    let made = own.made;
    let to = own.to.ok_or(Stop::Broken("決める問いに宛先がない"))?;
    if who.id == to {
        return Ok(());
    }
    if own.now.held.requester == Some(who.id) {
        return Err(Reason::AskerCannotConclude.stop());
    }
    if own.now.person_only {
        return Err(Reason::NotAsked.stop());
    }
    let mut askers = Vec::from([made.by, made.decided_by]);
    askers.extend(own.now.held.requester);
    let linked = view.asked_on(own.id)?;
    match answer_reaches(view, who.id, to, &linked, &askers)? {
        true => Ok(()),
        false => Err(Reason::NotConcluder.stop()),
    }
}

impl<V: View> Desk<'_, V> {
    pub(super) fn conclude(&mut self, conclude: &QuestionConclude) -> Done<V> {
        let mut all = Vec::new();
        for item in &conclude.items {
            let own = self.concludable(item);
            all.push(own.map_err(|stop| conclude.at(item, stop))?);
        }
        let targets: Vec<Obj> = all.iter().map(|own| own.id.into()).collect();
        let first = targets.first().ok_or(Stop::Broken("確定する問いがない"))?;
        self.open(*first)?;
        for (own, item) in all.into_iter().zip(&conclude.items) {
            self.settle(own, &item.answer, item.for_old_target)?;
        }
        Ok((targets, Decision::Conclude))
    }

    /// 確定してよい問いか。
    fn concludable(&self, item: &ConcludeItem) -> Result<Question, Stop<V::Error>> {
        let own = self.question(item.question)?;
        self.cited(&item.answer.evidence)?;
        self.answers_in_person(own.now.person_only)?;
        self.needs_judgement()?;
        self.may_conclude(&own)?;
        self.expect(item.expect, Object::Question(own.clone()).item(false))?;
        if !is_unsettled(&own) {
            return Err(Reason::WrongState.stop());
        }
        let def = question_definition(&self.now, &own)?;
        if !item.for_old_target {
            let targets = def.targets.iter().map(|id| self.reference(*id));
            let targets = targets.collect::<Result<Vec<_>, _>>()?;
            self.targets_unchanged(&targets)?;
        }
        item.answer.suits(def.options.len())?;
        Ok(own)
    }

    /// 起票と一度に確定してよいか。起票した相手は、宛先でなければ、認められていても確定できない。
    pub(super) fn may_ask_concluded(&self, own: &QuestionDraft) -> Result<(), Stop<V::Error>> {
        if own.conclusion.is_none() {
            return Ok(());
        }
        let judge = self.judge.id;
        let asks = own.requester.unwrap_or(self.by.id) == judge;
        match own.kind {
            QuestionKind::Fact if !asks => return Err(Reason::NotAsker.stop()),
            QuestionKind::Decide if own.to != Some(judge) => {
                return Err(match asks {
                    true => Reason::AskerCannotConclude,
                    false => Reason::NotConcluder,
                }
                .stop());
            }
            _ => {}
        }
        self.targets_unchanged(&own.targets)
    }

    /// 「本人が答える」問いの答えは、代理では記録できない（WMH-25）。
    pub(super) fn answers_in_person(&self, person_only: bool) -> Result<(), Stop<V::Error>> {
        match person_only && self.act.by != self.act.decided_by {
            true => Err(Reason::AskedOnly.stop()),
            false => Ok(()),
        }
    }

    /// 尋ねた後に、対象に新しい版が出ていないか（WMH-1）。読む相手に送れない対象があれば、版の違いを
    /// 示さずに断る（WMH-17）。
    fn targets_unchanged<T>(&self, targets: &[Ref<T>]) -> Result<(), Stop<V::Error>> {
        let mut changed = Vec::new();
        for to in targets {
            let Ref::Wmh(obj, asked, _) = to else {
                continue;
            };
            let object = self.seen(*obj, || [(*obj, *asked)].into())?;
            // 報告には版がない
            let now = object.item(false).version;
            changed.extend((asked.is_some() && now > *asked).then_some((*obj, now)));
        }
        match changed.is_empty() {
            true => Ok(()),
            false => Err(Reason::TargetChanged.about(changed)),
        }
    }

    /// [`concludes`] を、判断した人について確かめる。
    pub(super) fn may_conclude(&self, own: &Question) -> Result<(), Stop<V::Error>> {
        concludes(&self.now, &self.judge, own)
    }

    /// 今の版への答えを残し、終結にする。
    pub(super) fn settle(
        &mut self,
        mut own: Question,
        answer: &ConclusionInput,
        for_old_target: bool,
    ) -> Result<(), Stop<V::Error>> {
        let (obj, judge) = (Obj::from(own.id), self.judge.id);
        let version = own.now.version.now;
        let id = ConclusionId(self.ids.next());
        let text = self.write_apart(obj, Field::Conclusion, answer.text.as_ref())?;
        let scope = self.write_apart(obj, Field::ConclusionScope, answer.scope.as_ref())?;
        let evidence = self.grounds(obj, &answer.evidence)?;
        let decides = own.kind == QuestionKind::Decide;
        self.now.push(Change::Add(Fixed::Conclusion(Conclusion {
            id,
            question: own.id,
            version: version.ok_or(Stop::Broken("問いの版がない"))?,
            choice: answer.choice,
            text,
            scope,
            evidence,
            for_old_target,
            on_behalf_of: own.to.filter(|to| decides && *to != judge),
            act: self.act,
        })))?;
        self.concluded.push((obj, id.0));
        let event = turn_question(&mut own, QuestionState::Resolved);
        self.put(Object::Question(own))?;
        self.tell_at(version, [event].into(), None)
    }

    pub(super) fn defer_question(&mut self, defer: &QuestionDefer) -> Done<V> {
        let mut own = self.question(defer.question)?;
        let obj = Obj::from(own.id);
        self.needs_judgement()?;
        self.may_conclude(&own)?;
        self.expect(defer.expect, Object::Question(own.clone()).item(false))?;
        if own.now.state != QuestionState::Open {
            return Err(Reason::WrongState.stop());
        }

        self.open(obj)?;
        let reason = self.write_reason(obj, defer.reason.as_ref())?;
        let until = self.write_apart(obj, Field::DeferredUntil, Some(&defer.condition))?;
        let event = turn_question(&mut own, QuestionState::Deferred);
        own.now.deferred_until = until;
        let version = own.now.version.now;
        self.put(Object::Question(own))?;
        self.tell_at(version, [event].into(), reason)?;
        Ok(([obj].into(), Decision::Defer))
    }

    /// 終結からの再開は、同じ内容の次の版になる。前の版の答えは、そのまま残る。
    pub(super) fn reopen_question(&mut self, turn: &QuestionTurn) -> Done<V> {
        let own = self.question(turn.question)?;
        let obj = Obj::from(own.id);
        self.needs_judgement()?;
        let ended = self.may_reopen(&own)?;
        self.expect(turn.expect, Object::Question(own.clone()).item(false))?;
        if own.now.state == QuestionState::Open {
            return Err(Reason::WrongState.stop());
        }

        self.open(obj)?;
        self.unsettle(own, ended.as_ref(), &turn.reason)?;
        Ok(([obj].into(), Decision::Reopen))
    }

    /// 未解決に戻し、書いた理由を返す。`ended` は、取り消す答え。
    pub(super) fn unsettle(
        &mut self,
        mut own: Question,
        ended: Option<&Conclusion>,
        reason: &String,
    ) -> Result<Option<TextId>, Stop<V::Error>> {
        let obj = Obj::from(own.id);
        let reason = self.write_reason(obj, Some(reason))?;
        let mut events = Vec::new();
        if let Some(ended) = ended {
            let def = question_definition(&self.now, &own)?;
            let (_, event) = next_version(&mut own.now.version, obj)?;
            self.fix_question(own.id, own.now.version, def)?;
            events.push(event);
            self.record = Some(ended.id.0);
        }
        events.push(turn_question(&mut own, QuestionState::Open));
        let version = own.now.version.now;
        self.put(Object::Question(own))?;
        self.tell_at(version, events, reason)?;
        Ok(reason)
    }

    /// 再開できる人か。終結していれば、取り消す答えを返す。宛先本人が確定した答えは、認められた相手には
    /// 取り消せない。
    fn may_reopen(&self, own: &Question) -> Result<Option<Conclusion>, Stop<V::Error>> {
        match own.now.state {
            QuestionState::Withdrawn => self.is_asker(own)?,
            QuestionState::Open | QuestionState::Deferred => {
                if self.is_asker(own).is_err() {
                    self.may_conclude(own)?;
                }
            }
            QuestionState::Resolved => {
                self.may_conclude(own)?;
                let ended = match own.now.version.now {
                    Some(version) => self.now.conclusion(own.id, version)?,
                    None => None,
                };
                let ended = ended.ok_or(Stop::Broken("終結した問いに答えがない"))?;
                let by_asked = own.kind == QuestionKind::Decide
                    && own.to == Some(ended.act.decided_by)
                    && own.to != Some(self.judge.id);
                return match by_asked {
                    true => Err(Reason::ConcludedByAsked.stop()),
                    false => Ok(Some(ended)),
                };
            }
        }
        Ok(None)
    }
}
