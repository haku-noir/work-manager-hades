//! 問いを尋ねる、直す、答える、取り下げる（WMH-13、14、18、21）。

use alloc::collections::BTreeSet;

use super::{conclude::ConclusionInput, parts::*, visibility::Basis, *};
use crate::view::{TextAudience, question, question_definition};

/// 選択肢。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OptionInput {
    pub label: String,
    pub text: Option<String>,
}

/// 尋ねる問い。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuestionDraft {
    pub kind: QuestionKind,
    /// 宛先。決める問いには要る。後から変えられない。
    pub to: Option<ActorId>,
    pub title: String,
    pub summary: Option<String>,
    pub text: String,
    pub options: Vec<OptionInput>,
    /// 選択肢の番号。1から始まる。
    pub recommended: Option<u32>,
    pub recommended_reason: Option<String>,
    /// 尋ねる対象の版。
    pub targets: Vec<Ref>,
    /// 結ぶGoalとTask。
    pub links: Vec<Node>,
    /// 宛先が、代理の記録を使わずに答えるか。
    pub person_only: bool,
    /// 質問した側。省くと、操作した人。
    pub requester: Option<ActorId>,
    pub ai: Option<Ai>,
    pub external: Option<External>,
    pub derived_from: Vec<Origin>,
    /// もう決まっている答え。起票と確定を一度に行う。
    pub conclusion: Option<ConclusionInput>,
}

/// 問いを尋ねる。二つ以上なら、題を付けた一つの組にする。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuestionAsk {
    pub group_title: Option<String>,
    pub questions: Vec<QuestionDraft>,
}

/// 省いた項目は変えない。`expect` は、読んだときの更新番号。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuestionEdit {
    pub question: QuestionId,
    pub expect: Option<Rev>,
    pub title: Option<String>,
    /// 空なら、要点を消す。
    pub summary: Option<String>,
    pub text: Option<String>,
    /// 選択肢のすべて。番号の指すものが変わるので、推奨のある問いで変えるときは、推奨も渡す。
    pub options: Option<Vec<OptionInput>>,
    pub recommended: Option<u32>,
    /// 空なら、理由を消す。
    pub recommended_reason: Option<String>,
    pub targets: Option<Vec<Ref>>,
    /// 結ぶGoalとTaskのすべて。挙げなかったものは外す。
    pub links: Option<Vec<Node>>,
    pub person_only: Option<bool>,
    pub derived_from: Vec<Origin>,
}

/// 回答か、質問返し。問いは未解決のまま残る。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuestionAnswer {
    pub question: QuestionId,
    pub expect: Option<Rev>,
    pub kind: AnswerKind,
    pub text: String,
    pub evidence: Vec<Ref>,
}

/// 取り下げるか、再開する。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuestionTurn {
    pub question: QuestionId,
    pub expect: Option<Rev>,
    pub reason: String,
}

fn check_options<E>(options: &[OptionInput]) -> Result<(), Stop<E>> {
    let mut labels = options.iter().map(|own| &own.label);
    labels.try_for_each(|label| filled(Some(label), Input::Options))
}

/// 結べるのは、GoalとTaskだけ。
fn check_links<E>(links: &[Node]) -> Result<(), Stop<E>> {
    match links.iter().any(|on| matches!(on, Node::Doc(_))) {
        true => Err(Reason::Unfit(Input::Links).stop()),
        false => Ok(()),
    }
}

/// 推奨は、ある選択肢の番号か。
fn check_recommended<E>(recommended: Option<u32>, options: usize) -> Result<(), Stop<E>> {
    match recommended {
        Some(no) if no == 0 || no as usize > options => {
            Err(Reason::Unfit(Input::Recommended).stop())
        }
        _ => Ok(()),
    }
}

impl QuestionAsk {
    pub(super) fn check<E>(&self) -> Result<(), Stop<E>> {
        filled(self.group_title.as_ref(), Input::GroupTitle)?;
        if self.questions.is_empty() {
            return Err(Reason::Missing(Input::Questions).stop());
        }
        if self.questions.len() > 1 && self.group_title.is_none() {
            return Err(Reason::Missing(Input::GroupTitle).stop());
        }
        self.questions.iter().try_for_each(|own| {
            filled(Some(&own.title), Input::Title)?;
            filled(Some(&own.text), Input::Text)?;
            // 「本人が答える」のは宛先なので、確かめる問いでも、宛先が要る
            let needs_to = own.kind == QuestionKind::Decide || own.person_only;
            if needs_to && own.to.is_none() {
                return Err(Reason::Missing(Input::To).stop());
            }
            check_options(&own.options)?;
            check_recommended(own.recommended, own.options.len())?;
            check_links(&own.links)?;
            if let Some(conclusion) = &own.conclusion {
                conclusion.check()?;
                conclusion.suits(own.options.len())?;
            }
            citable(&own.targets, Input::Targets)
        })
    }
}

impl QuestionEdit {
    /// 何も変えない編集。
    fn nothing(question: QuestionId) -> Self {
        Self {
            question,
            expect: None,
            title: None,
            summary: None,
            text: None,
            options: None,
            recommended: None,
            recommended_reason: None,
            targets: None,
            links: None,
            person_only: None,
            derived_from: Vec::new(),
        }
    }

    pub(super) fn check<E>(&self) -> Result<(), Stop<E>> {
        filled(self.title.as_ref(), Input::Title)?;
        filled(self.text.as_ref(), Input::Text)?;
        check_options(self.options.as_deref().unwrap_or_default())?;
        check_links(self.links.as_deref().unwrap_or_default())?;
        citable(self.targets.as_deref().unwrap_or_default(), Input::Targets)
    }

    /// 定義を直すか。題、要点、結び付き、印は、版に入らない。
    fn redefines(&self) -> bool {
        self.text.is_some()
            || self.options.is_some()
            || self.recommended.is_some()
            || self.recommended_reason.is_some()
            || self.targets.is_some()
    }
}

impl QuestionAnswer {
    pub(super) fn check<E>(&self) -> Result<(), Stop<E>> {
        filled(Some(&self.text), Input::Text)?;
        citable(&self.evidence, Input::Evidence)
    }
}

/// 未解決か、保留か。直し、答え、取り下げられるのは、その間だけ。
pub(super) fn is_unsettled(own: &Question) -> bool {
    matches!(own.now.state, QuestionState::Open | QuestionState::Deferred)
}

/// 状態を移す。再検討の条件は、保留の間だけ持つ。
pub(super) fn turn_question(own: &mut Question, to: QuestionState) -> Event {
    let from = core::mem::replace(&mut own.now.state, to);
    own.now.deferred_until = None;
    let [from, to] = [from, to].map(|own| Some(Value::State(State::Question(own))));
    Event {
        from,
        to,
        ..Event::new(EventKind::State, own.id.into())
    }
}

/// 組の題を、`reader` に見せてよいか。題は、組の問いをすべて送れる相手にだけ見せる（WMH-17）。
pub fn shows_group_title<V: View>(
    view: &V,
    reader: &Reader,
    group: GroupId,
) -> Result<bool, Stop<V::Error>> {
    Ok(group_title(view, group)?.1.readable(reader))
}

/// 組の題と、それを見せてよい相手の値。組の問いのすべてと、題だけの値を合わせる。
pub(super) fn group_title<V: View>(
    view: &V,
    group: GroupId,
) -> Result<(TextId, Audience), Stop<V::Error>> {
    let (title, all) = view.group(group)?.ok_or(Stop::Broken("組がない"))?;
    let mut value = match view.text_audience(title)? {
        TextAudience::Missing => return Err(Stop::Broken("組の題がない")),
        TextAudience::Follows => Audience::unrestricted(),
        TextAudience::Own(own) => own,
    };
    for id in all {
        let own = question(view, id)?.ok_or(Stop::Broken("組の問いがない"))?;
        value = value.strictest(&own.now.held.audience);
    }
    Ok((title, value))
}

/// 尋ねる前に確かめたこと。
struct Prepared<'a> {
    draft: &'a QuestionDraft,
    links: BTreeSet<Node>,
    sources: Vec<Audience>,
}

impl<V: View> Desk<'_, V> {
    pub(super) fn ask(&mut self, ask: &QuestionAsk) -> Done<V> {
        let (mut prepared, mut people) = (Vec::new(), Vec::new());
        for draft in &ask.questions {
            for (who, input) in [(draft.to, Input::To), (draft.requester, Input::Requester)] {
                if let Some(who) = who {
                    people.push((self.other_actor(who)?, input));
                }
            }
            let links: BTreeSet<Node> = draft.links.iter().copied().collect();
            let ties: Vec<Obj> = links.iter().map(|on| (*on).into()).collect();
            let sources = self.sources(
                Kind::Question,
                Basis {
                    derived_from: &draft.derived_from,
                    ties: &ties,
                    ..Basis::default()
                },
            )?;
            self.cited(&draft.targets)?;
            if let Some(conclusion) = &draft.conclusion {
                self.cited(&conclusion.evidence)?;
            }
            prepared.push(Prepared {
                draft,
                links,
                sources,
            });
        }
        for draft in ask.questions.iter().filter(|own| own.conclusion.is_some()) {
            self.answers_in_person(draft.person_only)?;
        }
        self.needs_judgement()?;
        for draft in &ask.questions {
            self.may_ask_concluded(draft)?;
        }
        for (who, input) in &people {
            can_decide(who, *input)?;
        }

        let made: Vec<(QuestionId, Prepared)> = prepared
            .into_iter()
            .map(|own| (QuestionId(self.ids.next()), own))
            .collect();
        let Some((first, _)) = made.first() else {
            return Err(Stop::Broken("尋ねる問いがない"));
        };
        let first = Obj::from(*first);
        self.open(first)?;
        let mut values = Vec::new();
        for (id, own) in &made {
            let given = (own.draft.ai.clone(), own.draft.external);
            values.push(self.made_value((*id).into(), given, &own.sources)?);
        }
        let group = match &ask.group_title {
            Some(title) => Some(self.group(first, title, &values)?),
            None => None,
        };
        let mut targets = Vec::new();
        for ((id, own), audience) in made.into_iter().zip(values) {
            let conclusion = own.draft.conclusion.as_ref();
            let made = self.make_question(id, own, group, audience)?;
            if let Some(conclusion) = conclusion {
                self.settle(made, conclusion, false)?;
            }
            targets.push(id.into());
        }
        Ok((targets, Decision::Register))
    }

    /// 組を作る。題は最初の問いに書き、組のどの問いも送れる相手にだけ送れるようにする。
    fn group(
        &mut self,
        first: Obj,
        title: &str,
        values: &[Audience],
    ) -> Result<GroupId, Stop<V::Error>> {
        let id = GroupId(self.ids.next());
        let strictest = values
            .iter()
            .cloned()
            .reduce(|now, own| now.strictest(&own));
        let title = self.write(first, Field::GroupTitle, title, strictest)?;
        let act = self.act;
        self.now
            .push(Change::Add(Fixed::Group { id, title, act }))?;
        Ok(id)
    }

    fn make_question(
        &mut self,
        id: QuestionId,
        own: Prepared,
        group: Option<GroupId>,
        audience: Audience,
    ) -> Result<Question, Stop<V::Error>> {
        let (obj, draft) = (Obj::from(id), own.draft);
        self.derive(obj, &draft.derived_from)?;
        let title = self.write(obj, Field::Title, &draft.title, None)?;
        let summary = draft.summary.as_deref().unwrap_or("");
        let summary = self.rewrite(obj, Field::Summary, None, summary)?;
        let reason = draft.recommended_reason.as_deref().unwrap_or("");
        let def = QuestionDef {
            text: self.write(obj, Field::QuestionText, &draft.text, None)?,
            options: self.choices(obj, &[], &draft.options)?,
            recommended: draft.recommended,
            recommended_reason: self.rewrite(obj, Field::RecommendedReason, None, reason)?,
            targets: self.keep_refs(obj, Role::Target, Vec::new(), &draft.targets)?,
        };
        let requester = draft.requester.unwrap_or(self.by.id);
        let mut version = Version::default();
        next_version(&mut version, obj)?;
        let act = self.act;
        let made = Question {
            id,
            kind: draft.kind,
            to: draft.to,
            group,
            made: act,
            now: QuestionNow {
                held: Held {
                    requester: Some(requester),
                    owner: requester,
                    rev: Rev(1),
                    audience,
                },
                title,
                summary,
                state: QuestionState::Open,
                version,
                person_only: draft.person_only,
                deferred_until: None,
            },
        };
        self.make(Object::Question(made.clone()))?;
        self.fix_question(id, version, def)?;
        for on in own.links {
            let question = id;
            self.now
                .push(Change::Link(Edge::Question { question, on }))?;
        }
        Ok(made)
    }

    pub(super) fn edit_question(&mut self, edit: &QuestionEdit) -> Done<V> {
        let old = self.question(edit.question)?;
        let (id, obj) = (old.id, Obj::from(old.id));
        let links = Turned::new(self.now.asked_on(id)?, edit.links.as_ref());
        for on in edit.links.iter().flatten().chain(&links.removed) {
            self.seen((*on).into(), || [((*on).into(), None)].into())?;
        }
        let ties: Vec<Obj> = links.added.iter().map(|on| (*on).into()).collect();
        let sources = self.sources(
            Kind::Question,
            Basis {
                derived_from: &edit.derived_from,
                ties: &ties,
                ..Basis::default()
            },
        )?;
        let def = question_definition(&self.now, &old)?;
        if let Some(targets) = &edit.targets {
            self.cited(targets)?;
            self.reads(obj, &def.targets)?;
        }
        self.needs_judgement()?;
        self.may_edit_question(&old, edit)?;
        self.expect(edit.expect, Object::Question(old.clone()).item(false))?;
        if (edit.redefines() || edit.person_only.is_some()) && !is_unsettled(&old) {
            return Err(Reason::WrongState.stop());
        }
        if edit.person_only == Some(true) && old.to.is_none() {
            return Err(Reason::Unfit(Input::PersonOnly).stop());
        }

        self.open(obj)?;
        let (mut own, mut events) = (old.clone(), Vec::new());
        if let Some(title) = &edit.title {
            let title = self.rewrite(obj, Field::Title, Some(old.now.title), title)?;
            own.now.title = title.unwrap_or(old.now.title);
        }
        if let Some(summary) = &edit.summary {
            own.now.summary = self.rewrite(obj, Field::Summary, old.now.summary, summary)?;
        }
        own.now.person_only = edit.person_only.unwrap_or(old.now.person_only);
        let texts = |now: &QuestionNow| {
            [
                (Field::Title, Some(now.title)),
                (Field::Summary, now.summary),
            ]
        };
        edited(obj, texts(&old.now), texts(&own.now), &mut events);
        let new = self.redefine_question(obj, &def, edit)?;
        if new != def {
            let (_, event) = next_version(&mut own.now.version, obj)?;
            self.fix_question(id, own.now.version, new)?;
            events.push(event);
        }
        for (on, added) in links.all() {
            let edge = Edge::Question { question: id, on };
            events.push(self.retie(obj, edge, on.into(), added)?);
        }
        events.extend(self.derive(obj, &edit.derived_from)?);
        if own.now.person_only != old.now.person_only {
            let [from, to] = [&old, &own].map(|own| Some(Value::Flag(own.now.person_only)));
            events.push(Event {
                from,
                to,
                ..Event::new(EventKind::Edited, obj)
            });
        }
        if own != old || !events.is_empty() {
            self.put(Object::Question(own.clone()))?;
        }
        self.tell_at(own.now.version.now, events, None)?;
        self.revalue(obj, old.now.held.audience, &sources)?;
        Ok(([obj].into(), Decision::Edit))
    }

    pub(super) fn answer_question(&mut self, answer: &QuestionAnswer) -> Done<V> {
        let own = self.question(answer.question)?;
        let obj = Obj::from(own.id);
        self.cited(&answer.evidence)?;
        // 質問返しは、答えではない
        if own.now.person_only && answer.kind == AnswerKind::Answer {
            self.is_asked_person(&own)?;
        }
        self.needs_judgement()?;
        self.expect(answer.expect, Object::Question(own.clone()).item(false))?;
        if !is_unsettled(&own) {
            return Err(Reason::WrongState.stop());
        }
        let version = own.now.version.now;
        let version = version.ok_or(Stop::Broken("問いの版がない"))?;

        self.open(obj)?;
        let id = AnswerId(self.ids.next());
        let text = self.write_apart(obj, Field::Answer, Some(&answer.text))?;
        let text = text.ok_or(Stop::Broken("答えの文がない"))?;
        let evidence = self.grounds(obj, &answer.evidence)?;
        self.now.push(Change::Add(Fixed::Answer(Answer {
            id,
            question: own.id,
            version,
            kind: answer.kind,
            text,
            evidence,
            act: self.act,
        })))?;
        self.record = Some(id.0);
        self.put(Object::Question(own))?;
        self.tell_at(
            Some(version),
            [Event::new(EventKind::Answer, obj)].into(),
            None,
        )?;
        Ok(([obj].into(), Decision::Answer))
    }

    pub(super) fn withdraw_question(&mut self, turn: &QuestionTurn) -> Done<V> {
        let mut own = self.question(turn.question)?;
        let obj = Obj::from(own.id);
        self.needs_judgement()?;
        self.is_asker(&own)?;
        self.expect(turn.expect, Object::Question(own.clone()).item(false))?;
        if !is_unsettled(&own) {
            return Err(Reason::WrongState.stop());
        }

        self.open(obj)?;
        let reason = self.write_reason(obj, Some(&turn.reason))?;
        let event = turn_question(&mut own, QuestionState::Withdrawn);
        let version = own.now.version.now;
        self.put(Object::Question(own))?;
        self.tell_at(version, [event].into(), reason)?;
        Ok(([obj].into(), Decision::Withdraw))
    }

    // ---- 部品 ----

    /// 操作の相手。
    pub(super) fn question(&self, id: QuestionId) -> Result<Question, Stop<V::Error>> {
        let object = question(&self.now, id)?;
        let own = object.ok_or_else(|| Reason::NotFound.stop())?;
        match readable(&self.now, &Object::Question(own.clone()), &self.reader)? {
            true => Ok(own),
            false => Err(Reason::Withheld.stop()),
        }
    }

    /// 根拠を挙げる。
    pub(super) fn grounds(
        &mut self,
        obj: Obj,
        evidence: &[Ref],
    ) -> Result<Vec<RefId>, Stop<V::Error>> {
        let all = evidence.iter();
        all.map(|to| self.refer(obj, Role::Evidence, to)).collect()
    }

    /// 質問した側か。
    pub(super) fn is_asker(&self, own: &Question) -> Result<(), Stop<V::Error>> {
        match own.now.held.requester == Some(self.judge.id) {
            true => Ok(()),
            false => Err(Reason::NotAsker.stop()),
        }
    }

    /// 宛先が、代理の記録を使わずに行っているか（WMH-21、25）。
    fn is_asked_person(&self, own: &Question) -> Result<(), Stop<V::Error>> {
        self.answers_in_person(true)?;
        match own.to == Some(self.judge.id) {
            true => Ok(()),
            false => Err(Reason::NotAsked.stop()),
        }
    }

    /// 直せるのは、質問した側。「本人が答える」の印を外すのだけは、宛先。
    fn may_edit_question(&self, own: &Question, edit: &QuestionEdit) -> Result<(), Stop<V::Error>> {
        let others = QuestionEdit {
            expect: None,
            person_only: edit.person_only.filter(|on| *on),
            ..edit.clone()
        };
        let unmarks = edit.person_only == Some(false);
        // 付いていない印を外しても何も変わらないので、質問した側にも断らない
        if unmarks && (own.now.person_only || self.is_asker(own).is_err()) {
            self.is_asked_person(own)?;
        }
        match unmarks && others == QuestionEdit::nothing(own.id) {
            true => Ok(()),
            false => self.is_asker(own),
        }
    }

    /// 定義を、その版として決める。
    pub(super) fn fix_question(
        &mut self,
        question: QuestionId,
        version: Version,
        def: QuestionDef,
    ) -> Result<(), Stop<V::Error>> {
        let act = self.act;
        let version = version.now.ok_or(Stop::Broken("問いの版がない"))?;
        self.now.push(Change::Add(Fixed::QuestionVersion {
            question,
            version,
            def,
            act,
        }))
    }

    /// 選択肢を書く。同じ番号の、同じ文章は、書き直さない。
    fn choices(
        &mut self,
        obj: Obj,
        old: &[Choice],
        given: &[OptionInput],
    ) -> Result<Vec<Choice>, Stop<V::Error>> {
        let mut all = Vec::new();
        for (at, own) in given.iter().enumerate() {
            let old = old.get(at);
            let label = old.map(|old| old.label);
            let label = self.rewrite(obj, Field::OptionLabel, label, &own.label)?;
            let text = own.text.as_deref().unwrap_or("");
            let before = old.and_then(|old| old.text);
            all.push(Choice {
                label: label.ok_or(Stop::Broken("選択肢の名前がない"))?,
                text: self.rewrite(obj, Field::OptionText, before, text)?,
            });
        }
        Ok(all)
    }

    /// `edit` を当てた定義。
    fn redefine_question(
        &mut self,
        obj: Obj,
        old: &QuestionDef,
        edit: &QuestionEdit,
    ) -> Result<QuestionDef, Stop<V::Error>> {
        let mut def = old.clone();
        if let Some(text) = &edit.text {
            let text = self.rewrite(obj, Field::QuestionText, Some(old.text), text)?;
            def.text = text.unwrap_or(old.text);
        }
        if let Some(options) = &edit.options {
            def.options = self.choices(obj, &old.options, options)?;
            if def.options.is_empty() {
                (def.recommended, def.recommended_reason) = (None, None);
            } else if def.options != old.options
                && old.recommended.is_some()
                && edit.recommended.is_none()
            {
                // 番号の指すものが変わったかもしれない。黙って別の選択肢を推さない
                return Err(Reason::Missing(Input::Recommended).stop());
            }
        }
        if edit.recommended.is_some() {
            check_recommended(edit.recommended, def.options.len())?;
            def.recommended = edit.recommended;
        }
        if let Some(reason) = &edit.recommended_reason {
            let field = Field::RecommendedReason;
            def.recommended_reason = self.rewrite(obj, field, old.recommended_reason, reason)?;
        }
        if let Some(targets) = &edit.targets {
            let before = core::mem::take(&mut def.targets);
            def.targets = self.keep_refs(obj, Role::Target, before, targets)?;
        }
        Ok(def)
    }
}
