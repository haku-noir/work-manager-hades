//! 一つの操作の結果を、DBに当てる。確定は、呼んだ側が行う。

use std::collections::{BTreeMap, BTreeSet};

use rusqlite::types::Value as Cell;
use rusqlite::{Transaction, params};
use wmh_rules::change::{
    Change, Event, EventKind, Field, Item, NewText, Outcome, State, Value, Warning, WarningCode,
};
use wmh_rules::ids::*;
use wmh_rules::refs::{Kind, Obj, Ref, Spot};
use wmh_rules::rows::*;
use wmh_rules::{Audience, View};

use crate::codec::{
    ai_text, event_value, named, number, optional_ulid, read_reply, read_tagged, reply_text, ulid,
};
use crate::notes::Effect;
use crate::request::Key;
use crate::{CosmosFile, DbView, Reply, StoreError};

mod goals;
mod questions;
mod results;

use results::Results;

/// 返事と、変更のすべてを書く。一つでも当てられなければ、呼んだ側が全部を取り消す。
///
/// `note` は、当て終わった後に呼び、使った番号と厳しくしたことを、控えの場所に書く。書けずに後で足す
/// ものがあれば真を返す
pub(crate) fn apply(
    tx: &Transaction,
    key: &Key,
    outcome: &Outcome,
    settings: Option<CosmosFile>,
    note: impl FnOnce(&Effect) -> Result<bool, StoreError>,
) -> Result<Reply, StoreError> {
    let act = &outcome.act;
    if act.op != key.op {
        return Err(internal("違う操作IDの結果"));
    }
    let mut reply = Reply {
        items: outcome.items.clone(),
        withheld: outcome.withheld,
        grant: outcome.grant,
        warnings: outcome.warnings.clone(),
        troubles: Vec::new(),
        settings,
    };
    let op = act.op.0.to_string();
    let done = match &outcome.changes[..] {
        [] => Applied::default(),
        changes => write_all(tx, act, &op, changes)?,
    };
    if done.given != Vec::from_iter(reply.grant) {
        return Err(internal("返事の権利が、渡したものと違う"));
    }
    for item in &reply.items {
        let made = done.written.get(&item.obj).is_some_and(|own| own.made);
        if made != item.made || !same_as_saved(tx, item)? {
            return Err(internal("返事が、保存した内容と違う"));
        }
    }
    if note(&done.effect)? {
        reply.warnings.push(Warning {
            code: WarningCode::BackupNoteFailed,
            obj: None,
        });
    }
    let text = reply_text(&reply);
    if read_reply(&text).as_ref() != Some(&reply) {
        return Err(internal("読み戻せない返事"));
    }
    tx.execute(
        "INSERT INTO requests(op_id, who, input, reply) VALUES (?1, ?2, ?3, ?4)",
        params![op, key.who, key.input, text],
    )?;
    Ok(reply)
}

/// 変更を当てた結果
#[derive(Default)]
struct Applied {
    written: BTreeMap<Obj, Written>,
    /// 渡した権利と許可のID
    given: Vec<Ulid>,
    effect: Effect,
}

fn write_all(
    tx: &Transaction,
    act: &Act,
    op: &str,
    changes: &[Change],
) -> Result<Applied, StoreError> {
    tx.execute(
        "INSERT INTO acts(op_id, by_actor, decided_by, channel, source, at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            op,
            act.by.0.to_string(),
            act.decided_by.0.to_string(),
            act.channel.name(),
            act.source.map(|id| id.0.to_string()),
            number(act.at.0)?,
        ],
    )?;
    let mut writer = Writer {
        tx,
        act,
        op,
        written: BTreeMap::new(),
        bumped: BTreeMap::new(),
        parents: BTreeSet::new(),
        pointed: BTreeSet::new(),
        used: Vec::new(),
        reasons: BTreeMap::new(),
        reasoned: Vec::new(),
        noted: Vec::new(),
        handed: Vec::new(),
        told: Vec::new(),
        before: BTreeMap::new(),
        first: BTreeMap::new(),
        versions: Vec::new(),
        told_versions: Vec::new(),
        turns: Vec::new(),
        dropped: BTreeSet::new(),
        edited_inputs: BTreeSet::new(),
        replaced: Vec::new(),
        successors: Vec::new(),
        criteria: BTreeSet::new(),
        ties: Vec::new(),
        told_ties: Vec::new(),
        related: Vec::new(),
        told_related: Vec::new(),
        waits: Vec::new(),
        told_waits: Vec::new(),
        about: BTreeSet::new(),
        about_now: Vec::new(),
        results: Results::default(),
    };
    for change in changes {
        #[cfg(test)]
        crate::stop::each("change:part");
        writer.change(change)?;
    }
    writer.check()?;
    let given = writer.handed.iter().filter(|own| own.given);
    let given = given.map(|own| own.id).collect();
    let effect = writer.effect()?;
    Ok(Applied {
        written: writer.written,
        given,
        effect,
    })
}

/// 返事に出す対象が、当てた後のDBと同じか
fn same_as_saved(tx: &Transaction, item: &Item) -> Result<bool, StoreError> {
    let saved = DbView(tx).object(item.obj)?;
    let saved = saved.as_ref().and_then(facts);
    Ok(saved == Some((item.state, item.version, item.rev)))
}

fn state_of(object: &Object) -> Option<State> {
    facts(object).map(|own| own.0)
}

/// 履歴が示す、状態の移り変わり。状態を持てる履歴の種類は、対象の種類ごとに決まる。前の状態が
/// ないのは、作ったときだけ
fn turn_of(event: &Event) -> Result<Option<(Obj, Option<State>, State)>, StoreError> {
    let state = |value: &Option<Value>| match value {
        Some(Value::State(own)) => Some(*own),
        _ => None,
    };
    // 成果物が失われたことは `lost`、文書が置き換えられたことは `replaced` で残す
    let lost = state(&event.to) == Some(State::Artifact(Availability::Lost));
    let gone = state(&event.to) == Some(State::Doc(DocState::Replaced));
    let fits = match event.kind {
        EventKind::Created => event.from.is_none(),
        EventKind::State => !matches!(event.obj.kind, Kind::Run | Kind::Report) && !lost && !gone,
        EventKind::Lost => lost,
        EventKind::Run => event.obj.kind == Kind::Run,
        EventKind::Acceptance => event.obj.kind == Kind::Report,
        EventKind::Replaced => event.obj.kind == Kind::Report || gone,
        _ => false,
    };
    match (state(&event.from), state(&event.to)) {
        // この種類の履歴は、必ず状態の移り変わりを示す
        (None, None)
            if !matches!(
                event.kind,
                EventKind::State | EventKind::Lost | EventKind::Run | EventKind::Acceptance
            ) =>
        {
            Ok(None)
        }
        (from, Some(to)) if fits && (from.is_some() || event.kind == EventKind::Created) => {
            Ok(Some((event.obj, from, to)))
        }
        _ => Err(internal("状態を持てない履歴か、前後のそろわない履歴")),
    }
}

/// 対象の状態、今の版、更新番号
pub(crate) fn facts(object: &Object) -> Option<(State, Option<Ver>, Rev)> {
    Some(match object {
        Object::Actor(own) => (State::Life(own.now.state), None, own.now.rev),
        Object::Project(own) => (State::Life(own.now.state), None, own.now.rev),
        Object::Goal(own) => {
            let now = &own.now;
            (State::Goal(now.state), now.version.now, now.held.rev)
        }
        Object::Task(own) => {
            let now = &own.now;
            (State::Task(now.state), now.version.now, now.held.rev)
        }
        Object::Doc(own) => {
            let now = &own.now;
            (State::Doc(now.state), now.version.now, now.held.rev)
        }
        Object::Run(own) => (State::Run(own.now.state), None, own.now.rev),
        Object::Report(own) => (State::Report(own.now.state), None, own.now.rev),
        Object::Artifact(own) => {
            let now = &own.now;
            let state = State::Artifact(now.availability);
            (state, now.version.now, now.held.rev)
        }
        Object::Question(own) => {
            let now = &own.now;
            (State::Question(now.state), now.version.now, now.held.rev)
        }
    })
}

/// `link` で結ぶ参照の役割か
fn is_related(role: Role) -> bool {
    matches!(role, Role::Related | Role::ReflectedIn)
}

/// 対象が持つ公開範囲。Actorは名前の文章が、実行は作業が持つ
pub(crate) fn own_audience(object: &Object) -> Option<&Audience> {
    Some(match object {
        Object::Actor(_) | Object::Run(_) => return None,
        Object::Project(own) => &own.now.audience,
        Object::Goal(own) => &own.now.held.audience,
        Object::Task(own) => &own.now.held.audience,
        Object::Doc(own) => &own.now.held.audience,
        Object::Report(own) => &own.now.audience,
        Object::Artifact(own) => &own.now.held.audience,
        Object::Question(own) => &own.now.held.audience,
    })
}

fn internal(why: &str) -> StoreError {
    StoreError::Internal(why.into())
}

/// この操作で書いた対象
struct Written {
    rev: Rev,
    made: bool,
}

/// 渡したか取り消した、権利か許可。表に書いたものと、履歴に残したものを、一つずつ照らす
#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct RightsChange {
    id: Ulid,
    on: Obj,
    given: bool,
    reason: Option<TextId>,
}

/// 結んだか外したこと。表に書いたものと、履歴に残したものを、一つずつ照らす。
///
/// `other` は、結んだ相手。ほかの製品のものを元にしたときは `None`
#[derive(PartialEq, Eq)]
struct Tie {
    obj: Obj,
    other: Option<Obj>,
    added: bool,
}

struct Writer<'a> {
    tx: &'a Transaction<'a>,
    act: &'a Act,
    op: &'a str,
    written: BTreeMap<Obj, Written>,
    /// 更新番号だけを進めた対象と、その番号
    bumped: BTreeMap<Obj, Rev>,
    /// 子が増えたか減った親
    parents: BTreeSet<Obj>,
    /// 種類とIDで指した対象。全部を当ててから、あるかを確かめる
    pointed: BTreeSet<Obj>,
    /// 使った文章と、その文章があるはずの対象と項目。同じく、後で確かめる
    used: Vec<(TextId, Obj, Field)>,
    /// この操作で書いた理由と、それを指す履歴の種類と対象
    reasons: BTreeMap<TextId, Obj>,
    reasoned: Vec<(TextId, EventKind, Obj)>,
    /// 履歴のない記録に付けた理由と、その対象
    noted: Vec<(TextId, Obj)>,
    /// 渡したか取り消した行と、履歴に残したもの
    handed: Vec<RightsChange>,
    told: Vec<RightsChange>,
    /// 書いた対象の、操作の前の内容。新しい対象なら `None`
    before: BTreeMap<Obj, Option<Object>>,
    /// 作った対象の、初めの状態
    first: BTreeMap<Obj, State>,
    /// 決まった版の番号
    versions: Vec<(Obj, Ver)>,
    /// 履歴に残した、前の版と新しい版
    told_versions: Vec<(Obj, Option<Value>, Option<Value>)>,
    /// 履歴に残した、状態の移り変わりと、その理由
    turns: Vec<(Obj, Option<State>, State, Option<TextId>)>,
    /// 外した資料と、その履歴
    dropped: BTreeSet<(RefId, Obj)>,
    edited_inputs: BTreeSet<Obj>,
    /// 訂正の履歴を残した報告
    replaced: Vec<Obj>,
    /// 履歴に残した、文書の前の置き換え先と新しい置き換え先
    successors: Vec<(Obj, Option<Value>, Option<Value>)>,
    /// 足した達成条件の改訂
    criteria: BTreeSet<(CriterionId, u32)>,
    /// 結んだか外した組と、履歴に残したもの
    ties: Vec<Tie>,
    told_ties: Vec<Tie>,
    /// `link` で足したか外した参照と、履歴に残したもの。足したなら `true`
    related: Vec<(Obj, RefId, bool)>,
    told_related: Vec<(Obj, RefId, bool)>,
    /// 足したか外した待つ理由と、履歴に残したもの。外した理由、足した理由の順
    waits: Vec<(Obj, Option<Value>, Option<Value>)>,
    told_waits: Vec<(Obj, Option<Value>, Option<Value>)>,
    /// 履歴に付けた、対象の版
    about: BTreeSet<(Obj, Ver)>,
    /// 成果物の状態の履歴に付けた版
    about_now: Vec<(Obj, Option<Ver>)>,
    /// 成果物、取り込みと、受入や達成などの判断、代理の記録
    results: Results,
}

impl Writer<'_> {
    fn change(&mut self, change: &Change) -> Result<(), StoreError> {
        match change {
            Change::Text(text) => self.text(text),
            Change::Make(object) => self.make(object),
            Change::Put(row) => self.put(row),
            Change::Bump(obj, rev) => self.bump(*obj, *rev),
            Change::Add(Fixed::Ref { id, from, role, to }) => self.refer(*id, *from, *role, to),
            Change::Add(Fixed::Proxy(proxy)) => self.proxy(proxy),
            Change::Event(event) => self.event(event),
            Change::Add(Fixed::Grant(grant)) => self.grant(grant),
            Change::Add(Fixed::Permit(permit)) => self.permit(permit),
            Change::Add(Fixed::Entrustment { from, to, by, act }) => {
                self.same_act(act)?;
                self.write(
                    "INSERT INTO entrustments(from_actor, to_actor, reason, op_id)
                     VALUES (?1, ?2, ?3, ?4)",
                    params![from.0.to_string(), to.0.to_string(), by.name(), self.op],
                )
            }
            Change::Add(Fixed::Criterion {
                id,
                revision,
                goal,
                text,
                requires,
            }) => self.criterion((*id, *revision), *goal, *text, requires),
            Change::Add(Fixed::DocVersion {
                doc,
                version,
                body,
                note,
                act,
            }) => {
                self.same_act(act)?;
                self.remember((*doc).into())?;
                self.versions.push(((*doc).into(), *version));
                self.uses(Some(*body), (*doc).into(), Field::Body);
                self.uses(*note, (*doc).into(), Field::Note);
                self.write(
                    "INSERT INTO document_versions(doc, version, body, note, op_id)
                     VALUES (?1, ?2, ?3, ?4, ?5)",
                    params![
                        doc.0.to_string(),
                        version.number(),
                        body.0.to_string(),
                        text_id(*note),
                        self.op
                    ],
                )
            }
            Change::Add(Fixed::GoalVersion {
                goal,
                version,
                def,
                act,
            }) => {
                self.same_act(act)?;
                self.remember((*goal).into())?;
                self.versions.push(((*goal).into(), *version));
                self.goal_def(*goal, version.number(), def)
            }
            Change::Add(Fixed::TaskVersion {
                task,
                version,
                def,
                act,
            }) => {
                self.same_act(act)?;
                self.remember((*task).into())?;
                self.versions.push(((*task).into(), *version));
                self.task_def(*task, version.number(), def)
            }
            Change::Add(Fixed::Assignment { on, to, act }) => {
                self.same_act(act)?;
                let on = Obj::from(*on);
                self.pointed.insert(on);
                self.write(
                    "INSERT INTO assignments(on_kind, on_id, to_actor, op_id)
                     VALUES (?1, ?2, ?3, ?4)",
                    params![
                        on.kind.name(),
                        on.id.to_string(),
                        optional(to.map(|id| id.0)),
                        self.op
                    ],
                )
            }
            Change::Add(Fixed::Wait(wait)) => self.wait(wait),
            Change::End(End::Wait { id, act }) => self.end_wait(*id, act),
            Change::End(End::Ref { id, act }) => self.end_ref(*id, act),
            Change::End(End::Report {
                id,
                kind,
                reason,
                act,
            }) => self.returned(*id, *kind, *reason, act),
            Change::Add(Fixed::ArtifactVersion(own)) => self.artifact_version(own),
            Change::Add(Fixed::Integration {
                artifact,
                version,
                into,
                integrated,
                act,
            }) => self.integration((*artifact, *version), *into, *integrated, act),
            Change::Add(Fixed::Acceptance(own)) => self.acceptance(own),
            Change::End(End::Acceptance { id, reason, act }) => {
                self.end_acceptance(*id, *reason, act)
            }
            Change::End(End::Proxy {
                id,
                result,
                reason,
                act,
            }) => self.review(*id, *result, *reason, act),
            Change::Add(Fixed::Assessment(own)) => self.assessment(own),
            Change::Add(Fixed::Achievement {
                id,
                goal,
                version,
                note,
                act,
            }) => self.achievement(*id, (*goal, *version), *note, act),
            Change::End(End::Achievement { id, reason, act }) => {
                self.end_achievement(*id, *reason, act)
            }
            Change::Link(edge) => self.link(edge),
            Change::Unlink(edge) => self.unlink(edge),
            Change::End(End::Grant { id, reason, act }) => self.end("grants", id.0, *reason, act),
            Change::End(End::Permit { id, reason, act }) => {
                self.end("own_result_permits", id.0, *reason, act)
            }
            Change::Add(Fixed::Group { id, title, act }) => self.group(*id, *title, act),
            Change::Add(Fixed::QuestionVersion {
                question,
                version,
                def,
                act,
            }) => self.question_version(*question, *version, def, act),
            Change::Add(Fixed::Answer(own)) => self.answer(own),
            Change::Add(Fixed::Conclusion(own)) => self.conclusion(own),
        }
    }

    /// 1行を書く。書けた行が1行でなければ、続けない
    fn write(&self, sql: &str, parameters: impl rusqlite::Params) -> Result<(), StoreError> {
        match self.tx.prepare(sql)?.execute(parameters)? {
            1 => Ok(()),
            _ => Err(internal("置き換える行がない")),
        }
    }

    /// 行が持つ `Act` は、操作のものと同じ。`acts` の1行を、操作IDで指す
    fn same_act(&self, act: &Act) -> Result<(), StoreError> {
        match act == self.act {
            true => Ok(()),
            false => Err(internal("一つの操作に、違う記録がある")),
        }
    }

    /// 全部を当てた後に、行どうしが合うかを確かめる
    fn check(&mut self) -> Result<(), StoreError> {
        let view = DbView(self.tx);
        for obj in &self.pointed {
            if view.object(*obj)?.is_none() {
                return Err(internal("指す先の対象がない"));
            }
        }
        for (id, of, field) in &self.used {
            let text = view.text(*id)?;
            if text.is_none_or(|text| (text.of, text.field) != (*of, *field)) {
                return Err(internal("文章が、指す側の対象か項目に合わない"));
            }
        }
        // 理由は、履歴の対象に書いたもの。公開範囲の履歴だけは、その操作で変わったほかの対象の
        // 理由も指せる
        let fits = |(id, kind, on): &(TextId, EventKind, Obj)| {
            let shared = *kind == EventKind::Visibility && self.written.contains_key(on);
            self.reasons.get(id).is_some_and(|of| of == on || shared)
        };
        let noted = |(id, on): &(TextId, Obj)| self.reasons.get(id) == Some(on);
        if !self.reasoned.iter().all(fits) || !self.noted.iter().all(noted) {
            return Err(internal("理由が、履歴の対象に、この操作で書いたものでない"));
        }
        self.handed.sort();
        self.told.sort();
        let updated = |own: &RightsChange| self.written.contains_key(&own.on);
        if self.handed != self.told || !self.handed.iter().all(updated) {
            return Err(internal("権利の変更が、履歴か更新した対象に合わない"));
        }
        self.check_versions()?;
        self.check_told_versions()?;
        self.check_ties()?;
        self.check_bumped()?;
        self.check_related()?;
        self.check_waits()?;
        self.check_turns()?;
        self.check_dropped()?;
        self.replaced.sort();
        self.check_reports()?;
        self.check_docs()?;
        self.check_artifacts()?;
        self.check_questions()?;
        self.check_judgements()?;
        self.check_tasks()?;
        for obj in self.written.keys().chain(&self.pointed) {
            let assignee = match view.object(*obj)? {
                Some(Object::Goal(own)) => own.now.assignee,
                Some(Object::Task(own)) => own.now.assignee,
                _ => continue,
            };
            if view.assigned(*obj)? != assignee {
                return Err(internal("今の担当が、担当の記録と違う"));
            }
        }
        Ok(())
    }

    /// 使った番号と、厳しくした前からの対象。文章だけの値は、後から変わらない
    fn effect(&self) -> Result<Effect, StoreError> {
        let mut effect = Effect::default();
        for (obj, before) in &self.before {
            let now = DbView(self.tx).object(*obj)?;
            let rev = now.as_ref().and_then(facts).map_or(0, |own| own.2.0);
            let used = version_of(now.as_ref()).used;
            effect.top = effect.top.max(rev).max(used);
            let [old, now] = [before, &now].map(|own| own.as_ref().and_then(own_audience));
            if let (Some(old), Some(now)) = (old, now) {
                let shut = Audience::newly_closed(old, now);
                if old.strictest(&shut) != *old {
                    effect.shut.push((*obj, shut));
                }
            }
        }
        Ok(effect)
    }

    /// 版の番号は使い回さない（WMH-13、36）。使った番号の上限は減らず、新しい版は、操作の前の上限より
    /// 大きい番号で、足した順に増え、最後が今の版になる。版を足さなければ、今の版は変わらない。履歴とも
    /// 一つずつ合う。作ったときの最初の版だけは、`created` に含まれるので、履歴がなくてよい
    fn check_versions(&self) -> Result<(), StoreError> {
        let view = DbView(self.tx);
        for (obj, before) in &self.before {
            let before = version_of(before.as_ref());
            let after = version_of(view.object(*obj)?.as_ref());
            let added = self.versions.iter().filter(|(own, _)| own == obj);
            let added: Vec<Ver> = added.map(|(_, version)| *version).collect();
            let fresh = added.iter().all(|own| own.number() > before.used) && added.is_sorted();
            let now = added.last().copied().or(before.now);
            // 今の版が使った番号に入っていることは、表の制約が守る
            if !fresh || after.used < before.used || after.now != now {
                return Err(internal("版の番号が、使った番号か今の版に合わない"));
            }
            let mut last = before.now;
            let expected = added.iter().map(|own| {
                let from = last.replace(*own).map(Value::Version);
                (from, Some(Value::Version(*own)))
            });
            let expected: Vec<_> = expected.collect();
            let told = self.told_versions.iter().filter(|(own, ..)| own == obj);
            let told: Vec<_> = told
                .map(|(_, from, to)| (from.clone(), to.clone()))
                .collect();
            let made = self.before[obj].is_none();
            if told != expected && !(made && Some(&told[..]) == expected.get(1..)) {
                return Err(internal("版が、履歴に合わない"));
            }
        }
        let known = |(obj, ..): &(Obj, _, _)| self.before.contains_key(obj);
        match self.told_versions.iter().all(known) {
            true => Ok(()),
            false => Err(internal("履歴の版を、足していない")),
        }
    }

    /// 履歴に付ける版は、その対象に実際にある版。版を持たない対象の履歴には付けない
    fn check_told_versions(&self) -> Result<(), StoreError> {
        let view = DbView(self.tx);
        for (obj, version) in &self.about {
            if !view.has_version(*obj, *version)? {
                return Err(internal("履歴の版が、対象にない"));
            }
        }
        // 成果物の状態は、今の版のもの。版ごとに失われたかを、後から履歴で読む
        for (obj, version) in &self.about_now {
            if version.is_none() || version_of(view.object(*obj)?.as_ref()).now != *version {
                return Err(internal("成果物の状態の履歴に、今の版がない"));
            }
        }
        Ok(())
    }

    /// 結んだか外した対象の更新番号も増える（WMH-11）。作ったときの結び付きは `created` に含まれるので、
    /// 履歴がなくてよい
    fn check_ties(&mut self) -> Result<(), StoreError> {
        for tie in &self.ties {
            let Some(own) = self.written.get(&tie.obj) else {
                return Err(internal("結び付きの対象の更新番号が、増えていない"));
            };
            match self.told_ties.iter().position(|told| told == tie) {
                Some(at) => drop(self.told_ties.swap_remove(at)),
                None if own.made => {}
                None => return Err(internal("結び付きの変更が、履歴にない")),
            }
        }
        match self.told_ties.is_empty() {
            true => Ok(()),
            false => Err(internal("履歴の結び付きを、変えていない")),
        }
    }

    /// 反映した場所と、関係するものの参照は、足したことも外したことも、履歴と、更新した対象に、一つずつ合う
    fn check_related(&mut self) -> Result<(), StoreError> {
        self.related.sort();
        self.told_related.sort();
        let updated = |own: &(Obj, _, _)| self.written.contains_key(&own.0);
        match self.related == self.told_related && self.related.iter().all(updated) {
            true => Ok(()),
            false => Err(internal("結んだ参照の変更が、履歴か更新した対象に合わない")),
        }
    }

    /// 待つ理由は、足したことも外したことも、履歴と、更新した作業に、一つずつ合う
    fn check_waits(&mut self) -> Result<(), StoreError> {
        let mut fits = self.waits.len() == self.told_waits.len();
        for own in &self.waits {
            let at = self.told_waits.iter().position(|told| told == own);
            let told = at.map(|at| self.told_waits.swap_remove(at));
            fits &= told.is_some() && self.written.contains_key(&own.0);
        }
        match fits {
            true => Ok(()),
            false => Err(internal("待つ理由の変更が、履歴か更新した作業に合わない")),
        }
    }

    /// 状態は、履歴のとおりにだけ移る（WMH-18の記録の分）。前の状態か、作ったときの状態から、今の
    /// 状態まで、履歴がつながる。一つの操作の途中で書いた状態とは照らさない。行き来して元に戻る
    /// 履歴を出さないことは、規則の側が守る
    fn check_turns(&self) -> Result<(), StoreError> {
        let view = DbView(self.tx);
        for (obj, before) in &self.before {
            let mut at = match before {
                Some(before) => state_of(before),
                None => self.first.get(obj).copied(),
            };
            let turns = self.turns.iter().filter(|(own, ..)| own == obj);
            for (no, (_, from, to, _)) in turns.enumerate() {
                // 前のない履歴は、作った対象の最初の一つだけ。初めの状態を残す
                let made = before.is_none() && no == 0;
                if at != from.or(made.then_some(*to)) {
                    return Err(internal("状態の履歴が、つながらない"));
                }
                at = Some(*to);
            }
            if at != view.object(*obj)?.as_ref().and_then(state_of) {
                return Err(internal("状態の変更が、履歴にない"));
            }
        }
        let known = |(obj, ..): &(Obj, _, _, _)| self.before.contains_key(obj);
        match self.turns.iter().all(known) {
            true => Ok(()),
            false => Err(internal("履歴の状態を、変えていない")),
        }
    }

    /// 外した資料は、下書きから消えて、どの定義にも残らない資料と、一つずつ合う。資料を変えた履歴も要る
    fn check_dropped(&self) -> Result<(), StoreError> {
        let mut gone = BTreeSet::new();
        let sql = "SELECT EXISTS (SELECT 1 FROM task_inputs WHERE ref = ?1)";
        let mut used = self.tx.prepare(sql)?;
        for (obj, before) in &self.before {
            let Some(Object::Task(own)) = before else {
                continue;
            };
            for id in own.now.draft.iter().flat_map(|def| &def.inputs) {
                if !used.query_row([id.0.to_string()], |row| row.get(0))? {
                    gone.insert((*id, *obj));
                }
            }
        }
        let told = gone.iter().all(|(_, obj)| self.edited_inputs.contains(obj));
        match told && gone == self.dropped {
            true => Ok(()),
            false => Err(internal(
                "外した資料が、下書きから消えたものか履歴に合わない",
            )),
        }
    }

    /// 報告は、この操作で決めた実行の結果と、訂正に、一つずつ合う。受入と差し戻しは
    /// [`Writer::check_judgements`] で照らす
    fn check_reports(&self) -> Result<(), StoreError> {
        let view = DbView(self.tx);
        let (mut moved, mut reported) = (BTreeMap::new(), BTreeSet::new());
        let (mut corrects, mut marked) = (BTreeSet::new(), BTreeSet::new());
        for (obj, before) in &self.before {
            let own = match (view.object(*obj)?, before) {
                (Some(Object::Run(own)), before) => {
                    let state = State::Run(own.now.state);
                    if before.as_ref().and_then(state_of) != Some(state) {
                        moved.insert(own.id, own.now.state);
                    }
                    continue;
                }
                (Some(Object::Report(own)), _) => own,
                _ => continue,
            };
            let old = match before {
                Some(Object::Report(old)) => &old.now,
                _ => {
                    match own.corrects {
                        Some(old) => corrects.insert((Obj::from(old), own.id)),
                        None => reported.insert(own.run),
                    };
                    // 訂正と、受入や差し戻しは、前からある報告にだけ付く
                    let first = [ReportState::Pending, ReportState::Recorded];
                    if own.now.corrected_by.is_some() || !first.contains(&own.now.state) {
                        return Err(internal(
                            "新しい報告が、訂正か受入か差し戻しの後になっている",
                        ));
                    }
                    &own.now
                }
            };
            if let Some(by) = own.now.corrected_by
                && old.corrected_by.is_none()
            {
                marked.insert((*obj, by));
                // 受入待ちなら、訂正が代わりに受入待ちになる。ほかは、元の状態のまま
                let fits = match old.state {
                    ReportState::Pending => (ReportState::Corrected, ReportState::Pending),
                    kept => (kept, ReportState::Recorded),
                };
                let new = view.object(by.into())?;
                let new = new.as_ref().and_then(state_of);
                if (own.now.state, new) != (fits.0, Some(State::Report(fits.1))) {
                    return Err(internal("訂正の前後の状態が合わない"));
                }
            }
        }
        if corrects != marked || !marked.iter().map(|(old, _)| old).eq(&self.replaced) {
            return Err(internal("訂正の印、訂正した報告、履歴が合わない"));
        }
        let succeeded = |(id, state): (&RunId, &RunState)| {
            *state != RunState::Succeeded || reported.contains(id)
        };
        // 結果のない `running` や `unknown` に付けた報告は、表の制約が断る
        match reported.iter().all(|id| moved.contains_key(id)) && moved.iter().all(succeeded) {
            true => Ok(()),
            false => Err(internal("報告が、この操作で決めた実行の結果に合わない")),
        }
    }

    /// 動いている実行があるのは、作業中の作業だけ（WMH-2）。受入待ちの報告は、受入待ちの作業が指す
    /// 一つだけ。完了した作業には、今の版への有効な受入が一つあり、ほかの作業にはない（WMH-1、3）
    fn check_tasks(&self) -> Result<(), StoreError> {
        let view = DbView(self.tx);
        let mut tasks = BTreeSet::new();
        for obj in self.written.keys() {
            match view.object(*obj)? {
                Some(Object::Task(own)) => tasks.insert(own.id),
                Some(Object::Run(own)) => tasks.insert(own.task),
                Some(Object::Report(own)) => tasks.insert(own.task),
                _ => false,
            };
        }
        for id in tasks {
            let Some(Object::Task(own)) = view.object(id.into())? else {
                return Err(internal("実行か報告の作業がない"));
            };
            if view.running(id)?.is_some() && own.now.state != TaskState::InProgress {
                return Err(internal("作業中でない作業に、動いている実行がある"));
            }
            if view.pending(id)? != Vec::from_iter(own.now.in_review) {
                return Err(internal("受入待ちの報告が、作業の指すものと違う"));
            }
            // 有効な受入が一つまでなのは、表の制約が守る。受入の行は、報告の移り変わりと必ず組になるので、
            // その作業は、ここで必ず照らされる
            let live = view.accepted(id)?;
            let version = live.map(|own| own.task_version);
            let fits = match own.now.state {
                TaskState::Done => version.is_some() && version == own.now.version.now,
                _ => version.is_none(),
            };
            if !fits {
                return Err(internal("有効な受入が、作業の状態か版に合わない"));
            }
        }
        Ok(())
    }

    /// 操作の前の内容を覚える。対象か版を初めて書く前に呼ぶ
    fn remember(&mut self, obj: Obj) -> Result<(), StoreError> {
        if !self.before.contains_key(&obj) {
            self.before.insert(obj, DbView(self.tx).object(obj)?);
        }
        Ok(())
    }

    fn tie(&mut self, obj: impl Into<Obj>, other: impl Into<Obj>, added: bool) {
        self.ties.push(Tie {
            obj: obj.into(),
            other: Some(other.into()),
            added,
        });
    }

    /// 親を変えたら、外した親と結んだ親を覚える。書く前に呼ぶ
    fn new_parent(&mut self, obj: Obj, new: Option<Obj>) -> Result<(), StoreError> {
        let old = match DbView(self.tx).object(obj)? {
            Some(Object::Project(own)) => own.now.parent.map(Obj::from),
            Some(Object::Task(own)) => own.now.parent.map(Obj::from),
            _ => None,
        };
        if old != new {
            for (parent, added) in [(old, false), (new, true)] {
                if let Some(parent) = parent {
                    self.parents.insert(parent);
                    self.tie(obj, parent, added);
                }
            }
        }
        Ok(())
    }

    /// 判断による移り変わりは、履歴に一つだけで、理由も、判断の行のものと同じ
    fn turned_for(&self, obj: Obj, reason: Option<TextId>) -> bool {
        let own = self.turns.iter().filter(|own| own.0 == obj);
        own.map(|own| own.3).eq([reason])
    }

    /// 判断の行の終わりの欄を埋め、`of` の列の対象のIDを返す
    fn end_judgement(
        &self,
        table: &str,
        of: &str,
        id: Ulid,
        reason: Option<TextId>,
        act: &Act,
    ) -> Result<Ulid, StoreError> {
        self.same_act(act)?;
        let own = id.to_string();
        let sql = format!(
            "UPDATE {table} SET ended_op = ?2, end_reason = ?3 WHERE id = ?1 AND ended_op IS NULL"
        );
        self.write(&sql, params![own, self.op, text_id(reason)])?;
        let sql = format!("SELECT {of} AS id FROM {table} WHERE id = ?1");
        let found = DbView(self.tx).all(&sql, [own], |row| ulid(row, "id"))?;
        found
            .into_iter()
            .next()
            .ok_or_else(|| internal("終わらせた行がない"))
    }

    fn uses(&mut self, id: Option<TextId>, of: Obj, field: Field) {
        self.used.extend(id.map(|id| (id, of, field)));
    }

    /// 新しい対象の更新番号は1（WMH-11）
    fn first_rev(&mut self, obj: Obj, rev: Rev) -> Result<(), StoreError> {
        if rev != Rev(1) {
            return Err(internal("新しい対象の更新番号が1でない"));
        }
        self.written.insert(obj, Written { rev, made: true });
        Ok(())
    }

    /// 置き換える前の更新番号。一つの操作で増えるのは1だけで、同じ操作の中の二度目からは
    /// 増えない（WMH-11）
    fn old_rev(&mut self, obj: Obj, new: Rev) -> Result<u64, StoreError> {
        let before = self.written.get(&obj).map(|own| own.rev);
        let old = match before.or(self.bumped.get(&obj).copied()) {
            Some(rev) => Some(rev.0).filter(|rev| *rev == new.0),
            None => new.0.checked_sub(1),
        };
        let made = self.written.get(&obj).is_some_and(|own| own.made);
        self.written.insert(obj, Written { rev: new, made });
        old.ok_or_else(|| internal("更新番号が続いていない"))
    }

    /// 更新番号だけを進める。内容と更新日時は変えない
    fn bump(&mut self, obj: Obj, rev: Rev) -> Result<(), StoreError> {
        if self.written.contains_key(&obj) || self.bumped.insert(obj, rev).is_some() {
            return Err(internal("更新番号だけを、二度進めている"));
        }
        self.remember(obj)?;
        let old = rev.0.checked_sub(1);
        let old = old.ok_or_else(|| internal("更新番号が続いていない"))?;
        let table = crate::restore::table_of(obj.kind)?;
        self.write(
            &format!("UPDATE {table} SET rev = ?2 WHERE id = ?1 AND rev = ?3"),
            params![obj.id.to_string(), count(rev.0), count(old)],
        )
    }

    /// 更新番号だけを進めたのは、この操作で、子が増えたか減った親か、報告が訂正されたTaskだけ。自分の記録が変わった
    /// 対象は、更新日時も進める（WMH-17）
    fn check_bumped(&self) -> Result<(), StoreError> {
        let view = DbView(self.tx);
        let mut tied = self.parents.clone();
        for obj in &self.replaced {
            if let Some(Object::Report(own)) = view.object(*obj)? {
                tied.insert(own.task.into());
            }
        }
        match self.bumped.keys().all(|obj| tied.contains(obj)) {
            true => Ok(()),
            false => Err(internal("更新番号だけを進めた対象に、結び付きの変更がない")),
        }
    }

    fn text(&mut self, text: &NewText) -> Result<(), StoreError> {
        self.pointed.insert(text.of);
        if text.field == Field::Reason {
            self.reasons.insert(text.id, text.of);
        }
        let own = text.audience.as_ref();
        self.write(
            "INSERT INTO texts(id, of_kind, of_id, field, body, ai, external, op_id)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                text.id.0.to_string(),
                text.of.kind.name(),
                text.of.id.to_string(),
                text.field.name(),
                text.body,
                own.map(|own| ai_text(&own.ai)),
                own.map(|own| own.external.name()),
                self.op,
            ],
        )
    }

    fn make(&mut self, object: &Object) -> Result<(), StoreError> {
        self.first
            .extend(state_of(object).map(|state| (object.obj(), state)));
        match object {
            Object::Actor(own) => {
                let mut columns = self.actor(own.id, &own.now);
                columns.push(("kind", own.kind.name().to_owned().into()));
                self.save(
                    own.id.into(),
                    "actors",
                    Some(&own.made),
                    own.now.rev,
                    columns,
                )
            }
            Object::Project(own) => {
                self.new_parent(own.id.into(), own.now.parent.map(Obj::from))?;
                let columns = self.project(own.id, &own.now);
                self.save(
                    own.id.into(),
                    "projects",
                    Some(&own.made),
                    own.now.rev,
                    columns,
                )
            }
            Object::Goal(own) => self.goal(own.id, Some(&own.made), &own.now),
            Object::Task(own) => self.task(own.id, Some(&own.made), &own.now),
            Object::Doc(own) => self.doc(own.id, Some(&own.made), &own.now),
            Object::Run(own) => {
                let mut columns = run_columns(&own.now)?;
                columns.extend([
                    ("task", own.task.0.to_string().into()),
                    ("task_version", count(own.task_version.number()).into()),
                    ("executor", own.executor.0.to_string().into()),
                ]);
                self.save(own.id.into(), "runs", Some(&own.made), own.now.rev, columns)
            }
            Object::Report(own) => self.report(own),
            Object::Artifact(own) => self.artifact(own.id, Some((&own.made, own.kind)), &own.now),
            Object::Question(own) => self.question(own.id, Some(own), &own.now),
        }
    }

    fn put(&mut self, row: &Row) -> Result<(), StoreError> {
        match row {
            Row::Actor(id, now) => {
                let columns = self.actor(*id, now);
                self.save((*id).into(), "actors", None, now.rev, columns)
            }
            Row::Project(id, now) => {
                self.new_parent((*id).into(), now.parent.map(Obj::from))?;
                let columns = self.project(*id, now);
                self.save((*id).into(), "projects", None, now.rev, columns)
            }
            Row::Goal(id, now) => self.goal(*id, None, now),
            Row::Task(id, now) => self.task(*id, None, now),
            Row::Doc(id, now) => self.doc(*id, None, now),
            Row::Run(id, now) => self.save((*id).into(), "runs", None, now.rev, run_columns(now)?),
            Row::Report(id, now) => {
                self.save((*id).into(), "reports", None, now.rev, report_columns(now))
            }
            Row::Artifact(id, now) => self.artifact(*id, None, now),
            Row::Question(id, now) => self.question(*id, None, now),
        }
    }

    /// 対象の1行を書く。`made` があれば新しい行を足し、なければ今の行の `columns` を置き換える
    fn save(
        &mut self,
        obj: Obj,
        table: &str,
        made: Option<&Act>,
        rev: Rev,
        mut columns: Columns,
    ) -> Result<(), StoreError> {
        self.remember(obj)?;
        columns.push(("rev", count(rev.0).into()));
        columns.push(("updated_op", self.op.to_owned().into()));
        let sql = match made {
            Some(act) => {
                self.same_act(act)?;
                self.first_rev(obj, rev)?;
                columns.push(("id", obj.id.to_string().into()));
                columns.push(("made_op", self.op.to_owned().into()));
                let names: Vec<_> = columns.iter().map(|(name, _)| *name).collect();
                let marks = vec!["?"; names.len()].join(", ");
                format!("INSERT INTO {table}({}) VALUES ({marks})", names.join(", "))
            }
            None => {
                let old = self.old_rev(obj, rev)?;
                let names: Vec<_> = columns
                    .iter()
                    .map(|(name, _)| format!("{name} = ?"))
                    .collect();
                columns.push(("id", obj.id.to_string().into()));
                columns.push(("rev", count(old).into()));
                format!(
                    "UPDATE {table} SET {} WHERE id = ? AND rev = ?",
                    names.join(", ")
                )
            }
        };
        let values = columns.into_iter().map(|(_, value)| value);
        self.write(&sql, rusqlite::params_from_iter(values))
    }

    fn actor(&mut self, id: ActorId, now: &ActorNow) -> Columns {
        self.uses(Some(now.name), id.into(), Field::Name);
        vec![
            ("name", now.name.0.to_string().into()),
            ("admin", now.admin.into()),
            ("state", now.state.name().to_owned().into()),
        ]
    }

    fn project(&mut self, id: ProjectId, now: &ProjectNow) -> Columns {
        self.uses(Some(now.title), id.into(), Field::Title);
        self.uses(now.summary, id.into(), Field::Summary);
        vec![
            ("title", now.title.0.to_string().into()),
            ("summary", text_id(now.summary).into()),
            ("parent", optional(now.parent.map(|id| id.0)).into()),
            ("state", now.state.name().to_owned().into()),
            ("ai", ai_text(&now.audience.ai).into()),
            ("external", now.audience.external.name().to_owned().into()),
        ]
    }

    /// 依頼者と決定権者を持つ対象に共通の列
    fn held(
        &mut self,
        obj: Obj,
        held: &Held,
        (title, summary): (TextId, Option<TextId>),
        (state, version): (&str, Version),
    ) -> Columns {
        self.uses(Some(title), obj, Field::Title);
        self.uses(summary, obj, Field::Summary);
        vec![
            ("title", title.0.to_string().into()),
            ("summary", text_id(summary).into()),
            ("state", state.to_owned().into()),
            ("version", version.now.map(|own| count(own.number())).into()),
            ("used", count(version.used).into()),
            ("requester", optional(held.requester.map(|id| id.0)).into()),
            ("owner", held.owner.0.to_string().into()),
            ("ai", ai_text(&held.audience.ai).into()),
            ("external", held.audience.external.name().to_owned().into()),
        ]
    }

    fn goal(&mut self, id: GoalId, made: Option<&Act>, now: &GoalNow) -> Result<(), StoreError> {
        let (obj, texts) = (Obj::from(id), (now.title, now.summary));
        let state = (now.state.name(), now.version);
        let mut columns = self.held(obj, &now.held, texts, state);
        columns.push(("assignee", optional(now.assignee.map(|id| id.0)).into()));
        self.save(obj, "goals", made, now.held.rev, columns)?;

        let goal = id.0.to_string();
        for table in ["goal_version_criteria", "goal_versions"] {
            let sql = format!("DELETE FROM {table} WHERE goal = ?1 AND version = 0");
            self.tx.execute(&sql, [&goal])?;
        }
        match &now.draft {
            Some(def) => self.goal_def(id, 0, def),
            None => Ok(()),
        }
    }

    /// 定義を書く。`version` の0は、まだ版になっていないもの。並びを先に、版の行を最後に書く
    fn goal_def(&mut self, id: GoalId, version: u64, def: &GoalDef) -> Result<(), StoreError> {
        let (obj, goal) = (Obj::from(id), id.0.to_string());
        for (no, (criterion, revision)) in def.criteria.iter().enumerate() {
            self.write(
                "INSERT INTO goal_version_criteria(goal, version, no, criterion, revision)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![goal, version, no as i64, criterion.0.to_string(), revision],
            )?;
        }
        self.uses(def.outcome, obj, Field::Outcome);
        self.uses(def.scope, obj, Field::Scope);
        self.uses(def.out_of_scope, obj, Field::OutOfScope);
        self.write(
            "INSERT INTO goal_versions(goal, version, outcome, scope, out_of_scope, op_id)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                goal,
                version,
                text_id(def.outcome),
                text_id(def.scope),
                text_id(def.out_of_scope),
                self.op
            ],
        )
    }

    fn task(&mut self, id: TaskId, made: Option<&Act>, now: &TaskNow) -> Result<(), StoreError> {
        let (obj, texts) = (Obj::from(id), (now.title, now.summary));
        let state = (now.state.name(), now.version);
        let mut columns = self.held(obj, &now.held, texts, state);
        columns.push(("assignee", optional(now.assignee.map(|id| id.0)).into()));
        columns.push(("parent", optional(now.parent.map(|id| id.0)).into()));
        columns.push(("in_review", optional(now.in_review.map(|id| id.0)).into()));
        self.new_parent(obj, now.parent.map(Obj::from))?;
        self.save(obj, "tasks", made, now.held.rev, columns)?;

        let task = id.0.to_string();
        for table in ["acceptance_conditions", "task_inputs", "task_versions"] {
            let sql = format!("DELETE FROM {table} WHERE task = ?1 AND version = 0");
            self.tx.execute(&sql, [&task])?;
        }
        match &now.draft {
            Some(def) => self.task_def(id, 0, def),
            None => Ok(()),
        }
    }

    /// `goal_def` と同じ
    fn task_def(&mut self, id: TaskId, version: u64, def: &TaskDef) -> Result<(), StoreError> {
        let (obj, task) = (Obj::from(id), id.0.to_string());
        for (no, (condition, text)) in def.conditions.iter().enumerate() {
            self.uses(Some(*text), obj, Field::Condition);
            // 初めて使った作業を残す。下書きから消えた後も、ほかの作業では使えない
            self.tx.execute(
                "INSERT OR IGNORE INTO conditions(id, task) VALUES (?1, ?2)",
                params![condition.0.to_string(), task],
            )?;
            self.write(
                "INSERT INTO acceptance_conditions(task, version, no, id, text)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    task,
                    version,
                    no as i64,
                    condition.0.to_string(),
                    text.0.to_string()
                ],
            )?;
        }
        for (no, input) in def.inputs.iter().enumerate() {
            self.write(
                "INSERT INTO task_inputs(task, version, no, ref) VALUES (?1, ?2, ?3, ?4)",
                params![task, version, no as i64, input.0.to_string()],
            )?;
        }
        self.uses(def.purpose, obj, Field::Purpose);
        self.uses(def.scope, obj, Field::Scope);
        self.uses(def.out_of_scope, obj, Field::OutOfScope);
        self.uses(def.integrate_into, obj, Field::IntegrateInto);
        self.write(
            "INSERT INTO task_versions(task, version, purpose, scope, out_of_scope,
                                       integrate_into, op_id)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                task,
                version,
                text_id(def.purpose),
                text_id(def.scope),
                text_id(def.out_of_scope),
                text_id(def.integrate_into),
                self.op
            ],
        )
    }

    fn wait(&mut self, wait: &Wait) -> Result<(), StoreError> {
        self.same_act(&wait.act)?;
        self.uses(wait.text, wait.task.into(), Field::Wait);
        let told = awaited(wait.on, wait.text);
        self.waits.push((wait.task.into(), None, told));
        self.write(
            "INSERT INTO task_waits(id, task, question, text, blocks, op_id)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                wait.id.0.to_string(),
                wait.task.0.to_string(),
                optional(wait.on.map(|id| id.0)),
                text_id(wait.text),
                wait.blocks,
                self.op
            ],
        )
    }

    fn end_wait(&mut self, id: WaitId, act: &Act) -> Result<(), StoreError> {
        self.same_act(act)?;
        let own = id.0.to_string();
        self.write(
            "UPDATE task_waits SET ended_op = ?2 WHERE id = ?1 AND ended_op IS NULL",
            params![own, self.op],
        )?;
        let sql = "SELECT task, question, text FROM task_waits WHERE id = ?1";
        let ended = DbView(self.tx).all(sql, [own], |row| {
            let on = optional_ulid(row, "question")?.map(QuestionId);
            let told = awaited(on, optional_ulid(row, "text")?.map(TextId));
            Ok((TaskId(ulid(row, "task")?).into(), told, None))
        })?;
        self.waits.extend(ended);
        Ok(())
    }

    fn link(&mut self, edge: &Edge) -> Result<(), StoreError> {
        self.tie_edge(edge, true);
        match edge {
            Edge::Project { project, obj } => {
                self.pointed.insert(*obj);
                self.write(
                    "INSERT INTO project_links(project, obj_kind, obj_id, op_id)
                     VALUES (?1, ?2, ?3, ?4)",
                    params![
                        project.0.to_string(),
                        obj.kind.name(),
                        obj.id.to_string(),
                        self.op
                    ],
                )
            }
            Edge::TaskGoal { task, goal } => self.write(
                "INSERT INTO task_goals(task, goal, op_id) VALUES (?1, ?2, ?3)",
                params![task.0.to_string(), goal.0.to_string(), self.op],
            ),
            Edge::Dependency { task, on, into } => {
                self.uses(*into, (*on).into(), Field::IntegrateInto);
                self.write(
                    "INSERT INTO task_dependencies(task, on_task, into_text, op_id)
                     VALUES (?1, ?2, ?3, ?4)",
                    params![
                        task.0.to_string(),
                        on.0.to_string(),
                        text_id(*into),
                        self.op
                    ],
                )
            }
            Edge::Question { question, on } => {
                let on = Obj::from(*on);
                self.pointed.insert(on);
                self.write(
                    "INSERT INTO question_links(question, on_kind, on_id, op_id)
                     VALUES (?1, ?2, ?3, ?4)",
                    params![
                        question.0.to_string(),
                        on.kind.name(),
                        on.id.to_string(),
                        self.op
                    ],
                )
            }
        }
    }

    /// 履歴は、下の対象に付ける
    fn tie_edge(&mut self, edge: &Edge, added: bool) {
        match edge {
            Edge::Project { project, obj } => self.tie(*obj, *project, added),
            Edge::Question { question, on } => self.tie(*question, *on, added),
            Edge::TaskGoal { task, goal } => self.tie(*task, *goal, added),
            Edge::Dependency { task, on, .. } => self.tie(*task, *on, added),
        }
    }

    /// 結び付きを外す。同じ内容の行がなければ、続けない
    fn unlink(&mut self, edge: &Edge) -> Result<(), StoreError> {
        self.tie_edge(edge, false);
        match edge {
            Edge::Project { project, obj } => self.write(
                "DELETE FROM project_links WHERE project = ?1 AND obj_kind = ?2 AND obj_id = ?3",
                params![project.0.to_string(), obj.kind.name(), obj.id.to_string()],
            ),
            Edge::TaskGoal { task, goal } => self.write(
                "DELETE FROM task_goals WHERE task = ?1 AND goal = ?2",
                params![task.0.to_string(), goal.0.to_string()],
            ),
            Edge::Dependency { task, on, into } => self.write(
                "DELETE FROM task_dependencies
                 WHERE task = ?1 AND on_task = ?2 AND into_text IS ?3",
                params![task.0.to_string(), on.0.to_string(), text_id(*into)],
            ),
            Edge::Question { question, on } => {
                let on = Obj::from(*on);
                self.write(
                    "DELETE FROM question_links
                     WHERE question = ?1 AND on_kind = ?2 AND on_id = ?3",
                    params![question.0.to_string(), on.kind.name(), on.id.to_string()],
                )
            }
        }
    }

    fn doc(&mut self, id: DocId, made: Option<&Act>, now: &DocNow) -> Result<(), StoreError> {
        let (obj, texts) = (Obj::from(id), (now.title, now.summary));
        let state = (now.state.name(), now.version);
        let mut columns = self.held(obj, &now.held, texts, state);
        columns.push((
            "replaced_by",
            optional(now.replaced_by.map(|id| id.0)).into(),
        ));
        self.save(obj, "documents", made, now.held.rev, columns)
    }

    fn report(&mut self, own: &Report) -> Result<(), StoreError> {
        let obj = Obj::from(own.id);
        for (no, (artifact, version)) in own.artifacts.iter().enumerate() {
            self.write(
                "INSERT INTO run_artifacts(report, no, artifact, version) VALUES (?1, ?2, ?3, ?4)",
                params![
                    own.id.0.to_string(),
                    no as i64,
                    artifact.0.to_string(),
                    version.number()
                ],
            )?;
        }
        for one in &own.checks {
            self.uses(one.how, obj, Field::How);
            self.write(
                "INSERT INTO report_checks(report, task, version, condition, result, how)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    own.id.0.to_string(),
                    own.task.0.to_string(),
                    own.task_version.number(),
                    one.condition.0.to_string(),
                    one.result.name(),
                    text_id(one.how)
                ],
            )?;
        }
        self.uses(Some(own.summary), obj, Field::Summary);
        self.uses(Some(own.body), obj, Field::Body);
        self.uses(own.checked, obj, Field::Checked);
        self.uses(own.unchecked, obj, Field::Unchecked);
        let mut columns = report_columns(&own.now);
        columns.extend([
            ("task", own.task.0.to_string().into()),
            ("task_version", count(own.task_version.number()).into()),
            ("run", own.run.0.to_string().into()),
            ("executor", own.executor.0.to_string().into()),
            ("result", own.result.name().to_owned().into()),
            ("summary", own.summary.0.to_string().into()),
            ("body", own.body.0.to_string().into()),
            ("checked", text_id(own.checked).into()),
            ("unchecked", text_id(own.unchecked).into()),
            ("corrects", optional(own.corrects.map(|id| id.0)).into()),
        ]);
        self.save(obj, "reports", Some(&own.made), own.now.rev, columns)
    }

    /// 差し戻しか、受入の取り消しの記録
    fn returned(
        &mut self,
        id: ReportId,
        kind: ReturnKind,
        reason: TextId,
        act: &Act,
    ) -> Result<(), StoreError> {
        self.same_act(act)?;
        self.uses(Some(reason), id.into(), Field::Reason);
        self.remember(id.into())?;
        self.results.returned.insert(id.into(), (kind, reason));
        self.write(
            "UPDATE reports SET returned_op = ?2, return_kind = ?3, return_reason = ?4
             WHERE id = ?1",
            params![id.0.to_string(), self.op, kind.name(), reason.0.to_string()],
        )
    }

    /// 下書きから外した資料か、外した結び付き。ほかの役割の参照は外せない
    fn end_ref(&mut self, id: RefId, act: &Act) -> Result<(), StoreError> {
        self.same_act(act)?;
        let found = DbView(self.tx).reference(id)?;
        match found {
            Some((from, Role::Input, _)) => drop(self.dropped.insert((id, from))),
            Some((from, role, _)) if is_related(role) => self.related.push((from, id, false)),
            _ => return Err(internal("外せる参照がない")),
        }
        self.write(
            "UPDATE refs SET ended_op = ?2 WHERE id = ?1 AND ended_op IS NULL",
            params![id.0.to_string(), self.op],
        )
    }

    fn criterion(
        &mut self,
        (id, revision): (CriterionId, u32),
        goal: GoalId,
        text: TextId,
        requires: &[GoalId],
    ) -> Result<(), StoreError> {
        self.uses(Some(text), goal.into(), Field::Criterion);
        self.criteria.insert((id, revision));
        let (id, goal) = (id.0.to_string(), goal.0.to_string());
        for (no, child) in requires.iter().enumerate() {
            self.write(
                "INSERT INTO goal_requirements(goal, criterion, revision, no, child)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![goal, id, revision, no as i64, child.0.to_string()],
            )?;
        }
        self.write(
            "INSERT INTO criteria(id, revision, goal, text, op_id) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![id, revision, goal, text.0.to_string(), self.op],
        )
    }

    fn grant(&mut self, grant: &Grant) -> Result<(), StoreError> {
        self.same_act(&grant.act)?;
        let on = Obj::from(grant.on);
        self.pointed.insert(on);
        self.handed.push(RightsChange {
            id: grant.id.0,
            on,
            given: true,
            reason: None,
        });
        self.write(
            "INSERT INTO grants(id, on_kind, on_id, power, to_actor, may_delegate, on_behalf_of,
                                op_id)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                grant.id.0.to_string(),
                on.kind.name(),
                on.id.to_string(),
                grant.right.name(),
                grant.to.0.to_string(),
                grant.may_delegate,
                optional(grant.on_behalf_of.map(|id| id.0)),
                self.op,
            ],
        )
    }

    fn permit(&mut self, permit: &Permit) -> Result<(), StoreError> {
        self.same_act(&permit.act)?;
        self.handed.push(RightsChange {
            id: permit.id.0,
            on: permit.task.into(),
            given: true,
            reason: None,
        });
        self.write(
            "INSERT INTO own_result_permits(id, task, to_actor, op_id) VALUES (?1, ?2, ?3, ?4)",
            params![
                permit.id.0.to_string(),
                permit.task.0.to_string(),
                permit.to.0.to_string(),
                self.op
            ],
        )
    }

    /// 終わりの欄を埋める。もう埋まっていれば、続けない
    fn end(
        &mut self,
        table: &str,
        id: Ulid,
        reason: Option<TextId>,
        act: &Act,
    ) -> Result<(), StoreError> {
        self.same_act(act)?;
        let (own, _) = DbView(self.tx)
            .handed(id)?
            .ok_or_else(|| internal("取り消す権利がない"))?;
        self.handed.push(RightsChange {
            id,
            on: own.on().into(),
            given: false,
            reason,
        });
        self.write(
            &format!(
                "UPDATE {table} SET ended_op = ?2, end_reason = ?3
                 WHERE id = ?1 AND ended_op IS NULL"
            ),
            params![id.to_string(), self.op, text_id(reason)],
        )
    }

    fn refer(
        &mut self,
        id: RefId,
        from: Obj,
        role: Role,
        to: &Ref<TextId>,
    ) -> Result<(), StoreError> {
        self.pointed.insert(from);
        self.results.refer(id, from, role);
        if role == Role::DerivedFrom {
            let other = match to {
                Ref::Wmh(obj, ..) => Some(*obj),
                _ => None,
            };
            self.ties.push(Tie {
                obj: from,
                other,
                added: true,
            });
        }
        if is_related(role) {
            self.related.push((from, id, true));
        }
        let (mut path, mut whole) = (None, None);
        let (target, version, spot) = match to {
            Ref::Wmh(obj, version, spot) => (Some(obj.to_string()), *version, spot.as_ref()),
            Ref::Foreign(kind, id, version, spot) => {
                let target = format!("{}/{id}", kind.name());
                (Some(target), *version, spot.as_ref())
            }
            Ref::Git {
                repo,
                commit,
                path: own,
                spot,
            } => {
                path = *own;
                let target = format!("git:{}@{}", repo.as_str(), commit.as_str());
                (Some(target), None, spot.as_ref())
            }
            Ref::Unknown(own) => {
                whole = Some(*own);
                (None, None, None)
            }
        };
        let (range, words) = match spot {
            Some(Spot::Range(unit, from, to)) => {
                (Some((unit.name(), number(*from)?, number(*to)?)), None)
            }
            Some(Spot::Text(own)) => (None, Some(*own)),
            None => (None, None),
        };
        for own in [path, words, whole] {
            self.uses(own, from, Field::Reference);
        }
        self.write(
            "INSERT INTO refs(id, from_kind, from_id, role, target, version, unit, range_from,
                              range_to, path_text, spot_text, whole_text, op_id)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
            params![
                id.0.to_string(),
                from.kind.name(),
                from.id.to_string(),
                role.name(),
                target,
                version.map(|own| own.number()),
                range.map(|own| own.0),
                range.map(|own| own.1),
                range.map(|own| own.2),
                text_id(path),
                text_id(words),
                text_id(whole),
                self.op,
            ],
        )
    }

    /// 結び付きの履歴。外した相手を `from`、結んだ相手を `to` に持つ。どちらもなければ、ほかの製品の
    /// ものを元にした
    fn tell_ties(&mut self, event: &Event) -> Result<(), StoreError> {
        let mut told = Vec::new();
        for (value, added) in [(&event.from, false), (&event.to, true)] {
            match value {
                Some(Value::Obj(other)) => told.push((Some(*other), added)),
                None => {}
                Some(_) => return Err(internal("結び付きの履歴に、対象でない値がある")),
            }
        }
        if told.is_empty() {
            told.push((None, true));
        }
        let obj = event.obj;
        let ties = told
            .into_iter()
            .map(|(other, added)| Tie { obj, other, added });
        self.told_ties.extend(ties);
        Ok(())
    }

    /// `link` の履歴。足した参照の行を `to`、外した参照の行を `from` に持つ
    fn tell_related(&mut self, event: &Event) -> Result<(), StoreError> {
        let (id, added) = match (&event.from, &event.to) {
            (None, Some(Value::Record(id))) => (id, true),
            (Some(Value::Record(id)), None) => (id, false),
            _ => return Err(internal("結び付きの履歴が、参照の行を指していない")),
        };
        self.told_related.push((event.obj, RefId(*id), added));
        Ok(())
    }

    /// 報告では、訂正された。状態が移ったなら、その組も持つ。文書では、置き換えられた状態の組か、前と
    /// 新しい置き換え先の組
    fn tell_replaced(&mut self, event: &Event) -> Result<(), StoreError> {
        let (from, to) = (&event.from, &event.to);
        match (event.obj.kind, from, to) {
            (Kind::Report, None, None)
            | (Kind::Report, Some(Value::State(_)), Some(Value::State(_))) => {
                self.replaced.push(event.obj);
            }
            (Kind::Doc, Some(Value::State(_)), Some(Value::State(_))) => {}
            (Kind::Doc, Some(Value::Obj(_)), None | Some(Value::Obj(_)))
            | (Kind::Doc, None, Some(Value::Obj(_))) => {
                self.successors.push((event.obj, from.clone(), to.clone()));
            }
            _ => return Err(internal("置き換えの履歴が、対象に合わない")),
        }
        Ok(())
    }

    fn event(&mut self, event: &Event) -> Result<(), StoreError> {
        self.pointed.insert(event.obj);
        self.about.extend(event.version.map(|own| (event.obj, own)));
        self.reasoned
            .extend(event.reason.map(|id| (id, event.kind, event.obj)));
        match event.kind {
            EventKind::Link if event.field == Some(Field::Wait) => {
                let (from, to) = (event.from.clone(), event.to.clone());
                self.told_waits.push((event.obj, from, to));
            }
            EventKind::Link if event.field == Some(Field::Reference) => {
                self.tell_related(event)?;
            }
            EventKind::Link => self.tell_ties(event)?,
            EventKind::Edited if event.field == Some(Field::Reference) => {
                self.edited_inputs.insert(event.obj);
            }
            EventKind::Replaced => self.tell_replaced(event)?,
            EventKind::State | EventKind::Lost if event.obj.kind == Kind::Artifact => {
                self.about_now.push((event.obj, event.version));
            }
            EventKind::Version => {
                let (from, to) = (event.from.clone(), event.to.clone());
                self.told_versions.push((event.obj, from, to));
            }
            _ => {}
        }
        let turn = turn_of(event)?;
        self.turns
            .extend(turn.map(|(obj, from, to)| (obj, from, to, event.reason)));
        self.results.tell(event);
        if event.kind == EventKind::Rights {
            for (value, given) in [(&event.from, false), (&event.to, true)] {
                if let Some(Value::Record(id)) = value {
                    self.told.push(RightsChange {
                        id: *id,
                        on: event.obj,
                        given,
                        reason: event.reason,
                    });
                }
            }
        }
        for value in [&event.from, &event.to] {
            if let Some(Value::Text(id)) = value {
                let field = event
                    .field
                    .ok_or_else(|| internal("項目のない文章の履歴"))?;
                self.uses(Some(*id), event.obj, field);
            }
        }
        for value in [&event.from, &event.to].into_iter().flatten() {
            let (own, text) = event_value(Some(value));
            let read = own.map(|own| read_tagged(event.obj.kind, &own));
            if text.is_none() && read.flatten().as_ref() != Some(value) {
                return Err(internal("読み戻せない履歴"));
            }
        }
        let (from_value, from_text) = event_value(event.from.as_ref());
        let (to_value, to_text) = event_value(event.to.as_ref());
        self.write(
            "INSERT INTO events(kind, obj_kind, obj_id, version, field, from_value, to_value,
                                from_text, to_text, reason, op_id)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            params![
                event.kind.name(),
                event.obj.kind.name(),
                event.obj.id.to_string(),
                event.version.map(|own| own.number()),
                event.field.map(|own| own.name()),
                from_value,
                to_value,
                from_text,
                to_text,
                optional(event.reason.map(|id| id.0)),
                self.op,
            ],
        )
    }

    fn proxy(&mut self, proxy: &Proxy) -> Result<(), StoreError> {
        self.same_act(&proxy.act)?;
        self.pointed.insert(proxy.obj);
        self.results.propose(proxy);
        self.write(
            "INSERT INTO proxy_reviews(id, decision, obj_kind, obj_id, version, record,
                                       own_result, op_id)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                proxy.id.0.to_string(),
                proxy.decision.name(),
                proxy.obj.kind.name(),
                proxy.obj.id.to_string(),
                proxy.version.map(|own| own.number()),
                optional(proxy.record),
                proxy.own_result,
                self.op,
            ],
        )
    }
}

fn run_columns(now: &RunNow) -> Result<Columns, StoreError> {
    let ended_at = now.ended_at.map(|at| number(at.0)).transpose()?;
    Ok(vec![
        ("state", now.state.name().to_owned().into()),
        ("ended_at", ended_at.into()),
    ])
}

fn report_columns(now: &ReportNow) -> Columns {
    vec![
        ("state", now.state.name().to_owned().into()),
        (
            "corrected_by",
            optional(now.corrected_by.map(|id| id.0)).into(),
        ),
        ("ai", ai_text(&now.audience.ai).into()),
        ("external", now.audience.external.name().to_owned().into()),
    ]
}

/// 待つ理由の履歴に示すもの。問いを待つなら問い、外部の都合なら書いた文章
fn awaited(on: Option<QuestionId>, text: Option<TextId>) -> Option<Value> {
    let on = on.map(|id| Value::Obj(id.into()));
    on.or(text.map(Value::Text))
}

/// 対象の版。版を持たないか、対象がなければ、何もない
pub(crate) fn version_of(object: Option<&Object>) -> Version {
    match object {
        Some(Object::Goal(own)) => own.now.version,
        Some(Object::Task(own)) => own.now.version,
        Some(Object::Doc(own)) => own.now.version,
        Some(Object::Artifact(own)) => own.now.version,
        Some(Object::Question(own)) => own.now.version,
        _ => Version::default(),
    }
}

/// 表の列の名前と値
type Columns = Vec<(&'static str, Cell)>;

/// 版と更新番号。規則は、保存できる数しか作らない。それでも収まらなければ、表の決まりが断る値にする
fn count(number: u64) -> i64 {
    i64::try_from(number).unwrap_or(-1)
}

fn text_id(id: Option<TextId>) -> Option<String> {
    optional(id.map(|id| id.0))
}

fn optional(id: Option<Ulid>) -> Option<String> {
    id.map(|id| id.to_string())
}
