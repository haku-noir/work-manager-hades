//! 1件を読んで、返事の形にする。送れないものと、結んだ先の送れないものは、ここで伏せる（WMH-17）。

use serde_json::{Value, json};
use wmh_rules::ids::*;
use wmh_rules::refs::{Obj, Ref};
use wmh_rules::reject::Reason;
use wmh_rules::rows::*;
use wmh_rules::{
    Ai, Audience, CriterionStanding, DependKind, Permission, Reader, Recheck, Review,
    ShownStanding, View, WaitKind, Waiting, audience_of, criteria_standing, readable,
    shown_standing, text_value,
};
use wmh_store::DbView;

use crate::input::TITLE;
use crate::refusal::Refusal;
use crate::reply::reference;
use crate::stamp::rfc3339;
use crate::value_file::ai_json;

/// 返す1件
pub struct Item {
    pub json: Value,
    /// 会話の値のファイルに書く参照。今の版を付ける
    pub own: String,
    /// 返す中身の値。対象のものと、文章だけの値を持つ文章のもの。中身を返さなければ空
    pub values: Vec<Ai>,
}

impl Item {
    pub fn closed(asked: &str, status: &str) -> Self {
        Self {
            json: json!({"ref": asked, "status": status}),
            own: String::new(),
            values: Vec::new(),
        }
    }

    pub fn is_limited(&self) -> bool {
        self.values.iter().any(is_limited)
    }
}

pub fn is_limited(ai: &Ai) -> bool {
    ai.all() == Permission::Deny || ai.exceptions().next().is_some()
}

pub fn broken() -> Refusal {
    Refusal::new("internal", "保存の内容が壊れている")
}

/// 今の版と、使った番号の上限。版のない種類では、どちらもない
pub fn versions(object: &Object) -> Version {
    match object {
        Object::Goal(own) => own.now.version,
        Object::Question(own) => own.now.version,
        Object::Task(own) => own.now.version,
        Object::Artifact(own) => own.now.version,
        Object::Doc(own) => own.now.version,
        Object::Actor(_) | Object::Project(_) | Object::Run(_) | Object::Report(_) => {
            Version::default()
        }
    }
}

/// 渡された対象。ないか、読む相手に送れなければ、断る
pub fn given(view: &DbView, reader: &Reader, obj: Obj) -> Result<Object, Refusal> {
    let object = view.object(obj)?;
    let object = object.ok_or_else(|| Refusal::on(Reason::NotFound, obj, None))?;
    match readable(view, &object, reader)? {
        true => Ok(object),
        false => Err(Refusal::on(Reason::Withheld, obj, None)),
    }
}

pub fn actor_ref(id: ActorId) -> String {
    reference(id.into(), None)
}

/// 見直しが必要なこと。送れない相手に何かが起きたことは、伏せた印も付けずに省いてある
pub fn needs_review(standing: &ShownStanding) -> Vec<Value> {
    let all = standing.review.iter().map(|own| {
        let (code, on) = match *own {
            Review::DependencyCancelled(on) => ("dependency_cancelled", Obj::from(on)),
            Review::DependencyCorrected(on) => ("dependency_corrected", on.into()),
            Review::IntegrationPlanChanged(on) => ("integration_plan_changed", on.into()),
            Review::QuestionWithdrawn(on) => ("question_withdrawn", on.into()),
        };
        json!({"code": code, "ref": reference(on, None)})
    });
    all.collect()
}

/// `more` の項目を足す
pub fn merge(value: &mut Value, more: Value) {
    if let (Value::Object(own), Value::Object(more)) = (value, more) {
        own.extend(more);
    }
}

/// 題のほかの、見出しに出すもの
pub struct Head {
    pub summary: Option<TextId>,
    pub state: &'static str,
    pub rev: Rev,
}

pub fn head(object: &Object) -> Head {
    let (summary, state, rev) = match object {
        Object::Actor(own) => (None, own.now.state.name(), own.now.rev),
        Object::Project(own) => (own.now.summary, own.now.state.name(), own.now.rev),
        Object::Goal(own) => (own.now.summary, own.now.state.name(), own.now.held.rev),
        Object::Question(own) => (own.now.summary, own.now.state.name(), own.now.held.rev),
        Object::Task(own) => (own.now.summary, own.now.state.name(), own.now.held.rev),
        Object::Run(own) => (None, own.now.state.name(), own.now.rev),
        Object::Report(own) => (Some(own.summary), own.now.state.name(), own.now.rev),
        Object::Artifact(own) => {
            let now = &own.now;
            (now.summary, now.availability.name(), now.held.rev)
        }
        Object::Doc(own) => (own.now.summary, own.now.state.name(), own.now.held.rev),
    };
    Head {
        summary,
        state,
        rev,
    }
}

/// 参照を開く。送れないものは、題も要点も返さない
pub fn open(
    view: &DbView,
    reader: &Reader,
    asked: &str,
    to: &Ref,
    detail: bool,
) -> Result<Item, Refusal> {
    let Ref::Wmh(obj, version, _) = *to else {
        return Ok(Item::closed(asked, "foreign"));
    };
    let Some(object) = view.object(obj)? else {
        return Ok(Item::closed(asked, "not_found"));
    };
    let value = audience_of(view, &object)?;
    if !value.readable(reader) {
        return Ok(Item::closed(asked, "withheld"));
    }
    let versions = versions(&object);
    let lost = match version.filter(|own| Some(*own) != versions.now) {
        Some(own) if own.number() > versions.used => {
            return Ok(Item::closed(asked, "not_found"));
        }
        // 使ったのに今はない番号は、控えから戻して失われた版
        Some(own) => !view.has_version(obj, own)?,
        None => false,
    };
    // 本文をまとめて消した版も、同じに示す。一部だけを消したものは、残りを返す
    let lost = lost || view.is_emptied(obj, version.or(versions.now))?;
    let mut page = Page::new(view, reader, &value);
    page.add(&value);
    let title = page.title(&object)?;
    let Some(title) = title else {
        return Ok(Item::closed(asked, "withheld"));
    };
    let replaced_by = match &object {
        Object::Doc(own) => page.link("replaced_by", own.now.replaced_by)?,
        _ => None,
    };
    let Head {
        summary,
        state,
        rev,
    } = head(&object);
    let shown = version.or(versions.now);
    let number = |own: Option<Ver>| own.map(Ver::number);
    let mut json = json!({
        "ref": asked, "status": if lost { "lost" } else { "ok" },
        "title": title, "summary": page.text("summary", summary)?, "state": state,
        "version": number(shown), "current_version": number(versions.now),
        "changed": shown != versions.now, "rev": rev.0, "replaced_by": replaced_by,
        "updated_at": rfc3339(view.updated_at(obj)?.ok_or_else(broken)?),
        "ai": ai_json(&value.ai), "external": value.external.name(),
    });
    if let Object::Actor(own) = &object {
        json["actor_kind"] = own.kind.name().into();
    }
    if detail && !lost {
        json["detail"] = match &object {
            Object::Actor(own) => actor(own),
            Object::Project(own) => json!({"parent": page.link("parent", own.now.parent)?}),
            Object::Task(own) => page.task(own, version)?,
            Object::Run(own) => page.run(own)?,
            Object::Report(own) => page.report(own)?,
            Object::Artifact(own) => page.artifact(own, version)?,
            Object::Goal(own) => page.goal(own, version)?,
            Object::Question(own) => page.question(own, version)?,
            Object::Doc(own) => page.doc(own, version)?,
        };
    }
    if !page.hidden.is_empty() {
        json["hidden"] = page.hidden.into();
    }
    Ok(Item {
        json,
        own: reference(obj, shown),
        values: page.values,
    })
}

fn actor(own: &Actor) -> Value {
    // 最初の管理者は、自分で登録した形で保存してある
    let by = Some(own.made.by).filter(|by| *by != own.id);
    json!({
        "kind": own.kind.name(), "admin": own.now.admin,
        "registered_by": by.map(|by| reference(by.into(), None)),
    })
}

/// 1件を書き出す間の、返す文章の値と、伏せた項目
pub struct Page<'a, 'b> {
    pub view: &'a DbView<'b>,
    /// 索引に返すときは、1件の値の内側だけを読む相手
    pub reader: Reader,
    pub values: Vec<Ai>,
    /// 返す中身のすべてを合わせた値。まだ何も返していなければ、制限しない
    pub whole: Audience,
    pub hidden: Vec<&'static str>,
}

impl<'a, 'b> Page<'a, 'b> {
    /// `item` は、1件に付けて返す値。値を付けない操作では、参照する対象の値。索引を作る製品は、その値だけを見て
    /// 後から絞るので、それより厳しいものは、送れないものと同じに扱う（WMH-17）
    pub fn new(view: &'a DbView<'b>, reader: &Reader, item: &Audience) -> Self {
        Self {
            view,
            reader: reader.within(item),
            values: Vec::new(),
            whole: Audience::unrestricted(),
            hidden: Vec::new(),
        }
    }

    /// 題。実行と報告では、Taskの題から作る
    pub fn title(&mut self, object: &Object) -> Result<Option<String>, Refusal> {
        Ok(match object {
            Object::Actor(own) => self.text("title", Some(own.now.name))?,
            Object::Project(own) => self.text("title", Some(own.now.title))?,
            Object::Goal(own) => self.text("title", Some(own.now.title))?,
            Object::Question(own) => self.text("title", Some(own.now.title))?,
            Object::Task(own) => self.text("title", Some(own.now.title))?,
            Object::Artifact(own) => self.text("title", Some(own.now.title))?,
            Object::Doc(own) => self.text("title", Some(own.now.title))?,
            Object::Run(own) => self.title_of(own.task, own.id)?,
            // 報告だけが送れるときは、Taskの題の代わりに、種類だけを示す
            Object::Report(own) => Some(match self.title_of(own.task, own.run)? {
                Some(title) => title,
                None => "報告".into(),
            }),
        })
    }

    /// 結んだ対象と、その題。相手を送れなければ、伏せる
    pub fn titled<T: Into<Obj>>(
        &mut self,
        name: &'static str,
        to: T,
    ) -> Result<Option<(Object, String)>, Refusal> {
        let to = to.into();
        if !self.can_read(to)? {
            self.hide(name);
            return Ok(None);
        }
        let object = self.view.object(to)?.ok_or_else(broken)?;
        // 題は、対象の値に従うので、対象を送れれば送れる
        let title = self.title(&object)?.ok_or_else(broken)?;
        Ok(Some((object, title)))
    }

    pub fn hide(&mut self, name: &'static str) {
        if !self.hidden.contains(&name) {
            self.hidden.push(name);
        }
    }

    /// 返す中身の値を加える
    pub fn add(&mut self, value: &Audience) {
        self.whole = self.whole.strictest(value);
        if !self.values.contains(&value.ai) {
            self.values.push(value.ai.clone());
        }
    }

    pub fn can_read(&self, obj: Obj) -> Result<bool, Refusal> {
        let object = self.view.object(obj)?.ok_or_else(broken)?;
        Ok(readable(self.view, &object, &self.reader)?)
    }

    /// 文章。送れなければ、伏せて項目の名前を残す。
    ///
    /// 文章の中身を読むのは、ここだけにする。送れるかは、元にして書くものの値と同じに、規則の側の
    /// [`text_value`] で決める（WMH-17）
    pub fn text(
        &mut self,
        name: &'static str,
        id: Option<TextId>,
    ) -> Result<Option<String>, Refusal> {
        let Some(id) = id else { return Ok(None) };
        let value = text_value(self.view, id)?;
        if !value.readable(&self.reader) {
            self.hide(name);
            return Ok(None);
        }
        self.add(&value);
        let own = self.view.text(id)?.ok_or_else(broken)?;
        Ok(Some(own.body))
    }

    /// 結んだ対象への参照。相手を送れなければ、そのリンクだけを伏せる
    pub fn link<T: Into<Obj>>(
        &mut self,
        name: &'static str,
        to: Option<T>,
    ) -> Result<Option<String>, Refusal> {
        let Some(to) = to.map(Into::into) else {
            return Ok(None);
        };
        if self.can_read(to)? {
            return Ok(Some(reference(to, None)));
        }
        self.hide(name);
        Ok(None)
    }

    fn links(
        &mut self,
        name: &'static str,
        all: impl IntoIterator<Item = Obj>,
    ) -> Result<Vec<String>, Refusal> {
        let all = all.into_iter().map(|to| self.link(name, Some(to)));
        Ok(all
            .collect::<Result<Vec<_>, _>>()?
            .into_iter()
            .flatten()
            .collect())
    }

    /// 相手の側が結んだものへの参照。送れない相手は、あることも示さないように、伏せた印も付けずに省く（WMH-17）
    fn tied_by_others(&self, all: impl IntoIterator<Item = Obj>) -> Result<Vec<String>, Refusal> {
        let mut own = Vec::new();
        for obj in all {
            own.extend(self.can_read(obj)?.then(|| reference(obj, None)));
        }
        Ok(own)
    }

    /// 参照の全体。中の文字（パスや見出し）が送れなければ、伏せる
    fn reference(&mut self, name: &'static str, id: RefId) -> Result<Option<Ref>, Refusal> {
        let (.., to) = self.view.reference(id)?.ok_or_else(broken)?;
        self.words(name, to)
    }

    /// 参照の中の文字を読む
    pub fn words(&mut self, name: &'static str, to: Ref<TextId>) -> Result<Option<Ref>, Refusal> {
        let mut texts = Vec::new();
        let _ = to.clone().map(|id| texts.push(id));
        let mut read = Vec::new();
        for id in texts {
            match self.text(name, Some(id))? {
                Some(own) => read.push(own),
                None => return Ok(None),
            }
        }
        let mut read = read.into_iter();
        Ok(Some(to.map(|_| read.next().unwrap_or_default())))
    }

    /// 示す定義。`version` がなければ今のもので、下書きがあれば下書き
    pub fn goal_shown(&self, own: &Goal, version: Option<Ver>) -> Result<GoalDef, Refusal> {
        if let (None, Some(draft)) = (version, &own.now.draft) {
            return Ok(draft.clone());
        }
        let at = version.or(own.now.version.now).ok_or_else(broken)?;
        let def = self.view.goal_definition(own.id, Some(at))?;
        def.ok_or_else(broken)
    }

    /// [`Page::goal_shown`] と同じ
    pub fn task_shown(&self, own: &Task, version: Option<Ver>) -> Result<TaskDef, Refusal> {
        if let (None, Some(draft)) = (version, &own.now.draft) {
            return Ok(draft.clone());
        }
        let at = version.or(own.now.version.now).ok_or_else(broken)?;
        let def = self.view.task_definition(own.id, Some(at))?;
        def.ok_or_else(broken)
    }

    /// 範囲。依頼できる状態にしたTaskで省くと、「目的のとおり」になる
    pub fn task_scope(
        &mut self,
        own: &Task,
        version: Option<Ver>,
        def: &TaskDef,
    ) -> Result<Option<String>, Refusal> {
        let ready = version.is_some() || own.now.draft.is_none();
        match def.scope.is_none() && ready {
            true => Ok(Some("目的のとおり".into())),
            false => self.text("scope", def.scope),
        }
    }

    /// 受入条件の、IDと文
    pub fn conditions(&mut self, def: &TaskDef) -> Result<Vec<Value>, Refusal> {
        let mut all = Vec::new();
        for (id, text) in &def.conditions {
            if let Some(text) = self.text("conditions", Some(*text))? {
                all.push(json!({"id": id.0.to_string(), "text": text}));
            }
        }
        Ok(all)
    }

    /// 目標の全体。`version` があれば、その版の定義と、その条件への最後の評価
    fn goal(&mut self, own: &Goal, version: Option<Ver>) -> Result<Value, Refusal> {
        let (view, obj, now) = (self.view, Obj::from(own.id), &own.now);
        let def = self.goal_shown(own, version)?;
        let criteria = self.criteria(own.id, &def.criteria)?;
        let parents = view.above(Node::Goal(own.id))?.into_iter().map(Obj::from);
        let parents = self.tied_by_others(parents)?;
        let projects = view.projects(obj)?.into_iter().map(Obj::from);
        let achievement = match view.achieved(own.id)? {
            None => Value::Null,
            Some(own) => {
                let mut value = self.judgment(own.act, None)?;
                let note = self.text("achievement", own.note)?;
                merge(
                    &mut value,
                    json!({"goal_version": own.version.number(), "note": note}),
                );
                value
            }
        };
        Ok(json!({
            "requester": now.held.requester.map(actor_ref), "owner": actor_ref(now.held.owner),
            "created_by": actor_ref(own.made.by), "created_at": rfc3339(own.made.at),
            "source": self.source(own.made)?,
            "outcome": self.text("outcome", def.outcome)?, "scope": self.text("scope", def.scope)?,
            "out_of_scope": self.text("out_of_scope", def.out_of_scope)?,
            "assignee": now.assignee.map(actor_ref), "criteria": criteria,
            "parents": parents,
            "projects": self.links("projects", projects)?, "achievement": achievement,
        }))
    }

    /// 達成条件と、その改訂への最後の評価。崩れた根拠は、今の条件にだけ示す
    fn criteria(&mut self, id: GoalId, all: &[(CriterionId, u32)]) -> Result<Vec<Value>, Refusal> {
        let view = self.view;
        let standing = criteria_standing(view, id)?;
        let mut shown = Vec::new();
        for (criterion, revision) in all {
            let (text, children) = view.criterion(*criterion, *revision)?.ok_or_else(broken)?;
            let Some(text) = self.text("criteria", Some(text))? else {
                continue;
            };
            let mut value = json!({
                "id": criterion.0.to_string(), "text": text,
                "requires": self.links("requires", children.into_iter().map(Obj::from))?,
                "result": Assessed::Unknown.name(), "evidence": [], "note": null,
                "assessed_by": null, "needs_recheck": [],
            });
            if let Some(last) = view.assessment(*criterion, *revision)? {
                let evidence: Vec<RefId> = last.evidence.iter().map(|own| own.0).collect();
                let more = json!({
                    "result": last.result.name(), "evidence": self.evidence("evidence", &evidence)?,
                    "note": self.text("note", last.note)?,
                    "assessed_by": actor_ref(last.act.decided_by),
                });
                merge(&mut value, more);
                self.recorded(&mut value, last.act, id.into())?;
            }
            let same = |own: &&CriterionStanding| (own.id, own.revision) == (*criterion, *revision);
            if let Some(own) = standing.iter().find(same) {
                value["needs_recheck"] = self.needs_recheck(id, own)?.into();
            }
            shown.push(value);
        }
        Ok(shown)
    }

    /// 問いの全体。`version` があれば、その版の定義と、その版への答え
    fn question(&mut self, own: &Question, version: Option<Ver>) -> Result<Value, Refusal> {
        let (view, obj, now) = (self.view, Obj::from(own.id), &own.now);
        let at = version.or(now.version.now).ok_or_else(broken)?;
        let def = view.question_definition(own.id, at)?.ok_or_else(broken)?;
        let mut options = Vec::new();
        for (choice, no) in def.options.iter().zip(1..) {
            let Some(label) = self.text("options", Some(choice.label))? else {
                continue;
            };
            let mut value = json!({"no": no, "label": label});
            if let Some(text) = self.text("options", choice.text)? {
                value["text"] = text.into();
            }
            options.push(value);
        }
        let mut targets = Vec::new();
        for id in &def.targets {
            targets.extend(self.compared("targets", *id)?);
        }
        let mut reflected = Vec::new();
        for id in view.related(obj, Role::ReflectedIn)? {
            let to = self.cited("reflected_in", id)?;
            reflected.extend(to.map(|own| own.to_string()));
        }
        let links = view.linked_to(own.id)?;
        let mut value = json!({
            "requester": now.held.requester.map(actor_ref), "owner": actor_ref(now.held.owner),
            "created_by": actor_ref(own.made.by), "created_at": rfc3339(own.made.at),
            "source": self.source(own.made)?,
            "kind": own.kind.name(), "text": self.text("text", Some(def.text))?,
            "to": own.to.map(actor_ref), "person_only": now.person_only, "options": options,
            "recommended": def.recommended,
            "recommended_reason": self.text("recommended_reason", def.recommended_reason)?,
            "links": self.links("links", links)?,
            "group": own.group.map(|own| own.0.to_string()), "answers": self.answers(own.id, version)?,
            "deferred_until": self.text("deferred_until", now.deferred_until)?,
            "conclusion": self.conclusion(own.id, at, &targets)?,
            "targets": targets, "reflected_in": reflected,
        });
        if let Some(group) = own.group {
            let (title, _) = view.group(group)?.ok_or_else(broken)?;
            value["group_title"] = self.text("group_title", Some(title))?.into();
        }
        Ok(value)
    }

    /// 届いた答えと質問返し。`version` があれば、その版に届いたもの。本文は約束で省けないので、送れなければ、
    /// その答えを伏せる
    fn answers(&mut self, id: QuestionId, version: Option<Ver>) -> Result<Vec<Value>, Refusal> {
        let mut all = Vec::new();
        for own in self.view.answers(id)? {
            if version.is_some_and(|version| version != own.version) {
                continue;
            }
            let Some(text) = self.text("answers", Some(own.text))? else {
                continue;
            };
            let act = own.act;
            let mut value = json!({
                "kind": own.kind.name(), "text": text, "by": actor_ref(act.decided_by),
                "question_version": own.version.number(), "at": rfc3339(act.at),
                "op": act.op.0.to_string(),
            });
            // 約束の形にない項目なので、あるときだけ付ける
            let evidence = self.evidence("answers", &own.evidence)?;
            if !evidence.is_empty() {
                value["evidence"] = evidence.into();
            }
            self.recorded(&mut value, act, id.into())?;
            all.push(value);
        }
        Ok(all)
    }

    /// 代理の判断なら、記録した人と、本人が確かめたかを付ける（WMH-25）
    fn recorded(&self, value: &mut Value, act: Act, obj: Obj) -> Result<(), Refusal> {
        if let Some(proxy) = self.proxy(act, Some(obj))? {
            let (op, by) = (act.op.0.to_string(), actor_ref(act.by));
            merge(value, json!({"op": op, "proxy": proxy, "recorded_by": by}));
        }
        Ok(())
    }

    /// その版への、確定した答え。`targets` は、その版で尋ねた対象
    fn conclusion(&mut self, id: QuestionId, at: Ver, targets: &[Value]) -> Result<Value, Refusal> {
        let Some(own) = self.view.conclusion(id, at)? else {
            return Ok(Value::Null);
        };
        let mut value = self.judgment(own.act, Some(id.into()))?;
        let targets: Vec<&Value> = targets.iter().map(|own| &own["ref"]).collect();
        let text = self.text("conclusion", own.text)?;
        // 本文を伏せるときは、番号だけでも決めたことが分かるので、番号も示さない
        let choice = own.choice.filter(|_| own.text.is_none() || text.is_some());
        let more = json!({
            "question_version": own.version.number(), "choice": choice, "text": text,
            "scope": self.text("conclusion", own.scope)?,
            "evidence": self.evidence("conclusion", &own.evidence)?, "targets": targets,
            "for_old_target": own.for_old_target,
            "on_behalf_of": own.on_behalf_of.map(actor_ref),
        });
        merge(&mut value, more);
        Ok(value)
    }

    /// 根拠の参照
    fn evidence(&mut self, name: &'static str, all: &[RefId]) -> Result<Vec<String>, Refusal> {
        let mut own = Vec::new();
        for id in all {
            own.extend(self.cited(name, *id)?.map(|own| own.to_string()));
        }
        Ok(own)
    }

    /// 送れない相手に何かが起きたことは、伏せた印も付けずに省く
    fn needs_recheck(&self, goal: GoalId, own: &CriterionStanding) -> Result<Vec<Value>, Refusal> {
        let all = own.recheck_for(self.view, &self.reader)?.into_iter();
        let all = all.map(|own| {
            let (code, on, version) = match own {
                Recheck::ChildReopened(id) => ("child_reopened", id.into(), None),
                Recheck::ReportNotAccepted(id) => ("report_not_accepted", id.into(), None),
                Recheck::EvidenceLost(obj, version) => ("evidence_lost", obj, version),
                // どこを指していたかを示せないので、参照を持つ目標を示す
                Recheck::ReferenceErased(_) => ("evidence_lost", goal.into(), None),
            };
            json!({"code": code, "ref": reference(on, version)})
        });
        Ok(all.collect())
    }

    fn task(&mut self, own: &Task, version: Option<Ver>) -> Result<Value, Refusal> {
        let (view, obj, now) = (self.view, Obj::from(own.id), &own.now);
        let def = self.task_shown(own, version)?;
        let conditions = self.conditions(&def)?;
        let mut inputs = Vec::new();
        for id in &def.inputs {
            inputs.extend(self.input(*id)?);
        }
        let scope = self.task_scope(own, version, &def)?;
        let goals = view.above(Node::Task(own.id))?.into_iter();
        let goals = goals
            .filter(|on| matches!(on, Node::Goal(_)))
            .map(Obj::from);
        let children = view.below(Node::Task(own.id))?.into_iter().map(Obj::from);
        let children = self.tied_by_others(children)?;
        let projects = view.projects(obj)?.into_iter().map(Obj::from);
        let runs = view.runs_of(own.id)?.into_iter().map(Obj::from);
        let standing = shown_standing(view, &self.reader, own.id)?;
        Ok(json!({
            "requester": now.held.requester.map(actor_ref), "owner": actor_ref(now.held.owner),
            "created_by": actor_ref(own.made.by), "created_at": rfc3339(own.made.at),
            "source": self.source(own.made)?,
            "purpose": self.text("purpose", def.purpose)?, "scope": scope,
            "out_of_scope": self.text("out_of_scope", def.out_of_scope)?,
            "conditions": conditions, "inputs": inputs,
            "integrate_into": self.text("integrate_into", def.integrate_into)?,
            "assignee": now.assignee.map(actor_ref),
            "parent": self.link("parent", now.parent)?,
            "children": children,
            "goals": self.links("goals", goals)?,
            "projects": self.links("projects", projects)?,
            "depends_on": self.depends_on(own.id, &standing)?,
            "waits": self.waits(own.id, &standing)?,
            "runs": self.links("runs", runs)?,
            "report_in_review": self.link("report_in_review", now.in_review)?,
            "acceptance": self.acceptance(own.id)?,
            "needs_review": needs_review(&standing),
        }))
    }

    fn depends_on(&mut self, id: TaskId, standing: &ShownStanding) -> Result<Vec<Value>, Refusal> {
        if standing.hidden_task {
            self.hide("depends_on");
        }
        let mut all = Vec::new();
        for (on, into) in self.view.dependencies(id)? {
            if !self.can_read(on.into())? {
                continue;
            }
            let own = reference(on.into(), None);
            let open = standing.waiting.iter().any(|(waiting, _)| match waiting {
                Waiting::Dependency(id) | Waiting::NothingToIntegrate(id) => *id == on,
                _ => false,
            });
            let kind = match into {
                Some(_) => DependKind::Integrated,
                None => DependKind::Done,
            };
            all.push(json!({"on": own, "kind": kind.name(), "met": !open}));
        }
        Ok(all)
    }

    /// 外していない、待つ理由。問いの答えが出ていれば、`cleared` を真にする。問いを送れなければ、
    /// 答えが出たかも示さないように、全体を伏せる
    fn waits(&mut self, id: TaskId, standing: &ShownStanding) -> Result<Vec<Value>, Refusal> {
        if standing.hidden_question {
            self.hide("waits");
        }
        let mut all = Vec::new();
        for wait in self.view.waits(id)? {
            if let Some(on) = wait.on
                && !self.can_read(on.into())?
            {
                continue;
            }
            let on = wait.on.map(|on| reference(on.into(), None));
            let kind = match on {
                Some(_) => WaitKind::Question,
                None => WaitKind::External,
            };
            let open = standing.waiting.iter().any(|(waiting, _)| match waiting {
                Waiting::Question(id) => Some(*id) == wait.on,
                Waiting::External(id) => *id == wait.id,
                _ => false,
            });
            all.push(json!({
                "id": wait.id.0.to_string(), "kind": kind.name(), "on": on,
                "text": self.text("waits", wait.text)?, "blocks": wait.blocks, "cleared": !open,
            }));
        }
        Ok(all)
    }

    /// 有効な受入。報告を送れなければ、全体を伏せる
    fn acceptance(&mut self, id: TaskId) -> Result<Value, Refusal> {
        let Some(own) = self.view.accepted(id)? else {
            return Ok(Value::Null);
        };
        let Some(report) = self.link("acceptance", Some(own.report))? else {
            return Ok(Value::Null);
        };
        let mut value = self.judgment(own.act, None)?;
        let more = json!({
            "task_version": own.task_version.number(), "report": report,
            "artifacts": self.artifacts(&own.artifacts)?, "meets_current": own.meets_current,
            "own_result": own.own_result, "by_entrusted": own.by_entrusted,
            "note": self.text("acceptance", own.note)?,
        });
        merge(&mut value, more);
        Ok(value)
    }

    /// 誰の判断か。代理なら、本人が確かめたかも示す。一つの操作でいくつも判断したときは、`obj` への判断
    fn judgment(&mut self, act: Act, obj: Option<Obj>) -> Result<Value, Refusal> {
        let proxy = self.proxy(act, obj)?;
        Ok(json!({
            "op": act.op.0.to_string(), "decided_by": actor_ref(act.decided_by),
            "recorded_by": actor_ref(act.by), "channel": act.channel.name(),
            "source": self.source(act)?, "at": rfc3339(act.at), "proxy": proxy,
        }))
    }

    /// 代理の判断を、本人が確かめたか。代理でなければ `None`（WMH-25）
    pub fn proxy(&self, act: Act, obj: Option<Obj>) -> Result<Option<&'static str>, Refusal> {
        let proxy = self.view.reviewed(act.op, obj)?;
        Ok(proxy.map(|own| own.map_or("unreviewed", Reviewed::name)))
    }

    /// 版の付いた成果物の参照
    fn artifacts(&mut self, all: &[(ArtifactId, Ver)]) -> Result<Vec<String>, Refusal> {
        let mut own = Vec::new();
        for (id, version) in all {
            let link = self.link("artifacts", Some(*id))?;
            own.extend(link.map(|_| reference((*id).into(), Some(*version))));
        }
        Ok(own)
    }

    fn run(&mut self, own: &Run) -> Result<Value, Refusal> {
        let report = self.view.report_of(own.id)?.map(Obj::from);
        let report = self.tied_by_others(report)?;
        Ok(json!({
            "task": reference(own.task.into(), Some(own.task_version)),
            "executor": actor_ref(own.executor), "started_at": rfc3339(own.made.at),
            "ended_at": own.now.ended_at.map(rfc3339),
            "report": report.first(), "source": self.source(own.made)?,
        }))
    }

    /// 依頼者と決定権者は、Taskのもの。Taskを送れなければ伏せる
    fn report(&mut self, own: &Report) -> Result<Value, Refusal> {
        let Some(Object::Task(task)) = self.view.object(own.task.into())? else {
            return Err(broken());
        };
        let (mut requester, mut owner) = (task.now.held.requester, Some(task.now.held.owner));
        if !self.can_read(own.task.into())? {
            (requester, owner) = (None, None);
            self.hide("requester");
            self.hide("owner");
        }
        Ok(json!({
            "requester": requester.map(actor_ref), "owner": owner.map(actor_ref),
            "created_by": actor_ref(own.made.by), "created_at": rfc3339(own.made.at),
            "source": self.source(own.made)?,
            "task": reference(own.task.into(), Some(own.task_version)),
            "run": reference(own.run.into(), None), "result": own.result.name(),
            "executor": actor_ref(own.executor), "recorded_by": actor_ref(own.made.by),
            "body": self.text("body", Some(own.body))?,
            "checked": self.text("checked", own.checked)?,
            "unchecked": self.text("unchecked", own.unchecked)?,
            "checks": self.checks(own)?,
            "artifacts": self.artifacts(&own.artifacts)?,
            "corrects": self.link("corrects", own.corrects)?,
            "corrected_by": self.link("corrected_by", own.now.corrected_by)?,
            "returned": self.returned(own.id)?,
        }))
    }

    /// 受入条件ごとの確かめ。条件の文は、Taskの側のもの
    fn checks(&mut self, own: &Report) -> Result<Vec<Value>, Refusal> {
        let (task, version) = (own.task, Some(own.task_version));
        let def = self.view.task_definition(task, version)?;
        let conditions = def.ok_or_else(broken)?.conditions;
        let mut all = Vec::new();
        for one in &own.checks {
            let mut listed = conditions.iter().filter(|own| own.0 == one.condition);
            let text = listed.next().ok_or_else(broken)?.1;
            let mut apart = self.apart();
            let mut item = json!({
                "condition": one.condition.0.to_string(), "text": apart.text("text", Some(text))?,
                "result": one.result.name(), "how": apart.text("how", one.how)?,
            });
            self.absorb(apart, &mut item);
            all.push(item);
        }
        Ok(all)
    }

    /// 差し戻しか、受入の取り消し。理由は約束で省けないので、送れなければ全体を伏せる
    fn returned(&mut self, id: ReportId) -> Result<Value, Refusal> {
        let Some((kind, reason, act)) = self.view.returned(id)? else {
            return Ok(Value::Null);
        };
        let Some(reason) = self.text("returned", Some(reason))? else {
            return Ok(Value::Null);
        };
        let mut value = self.judgment(act, None)?;
        merge(&mut value, json!({"kind": kind.name(), "reason": reason}));
        // 約束の形にない項目なので、代理のときだけ付ける（WMH-25）
        if value["proxy"].is_null() {
            value.as_object_mut().map(|own| own.remove("proxy"));
        }
        Ok(value)
    }

    fn artifact(&mut self, own: &Artifact, version: Option<Ver>) -> Result<Value, Refusal> {
        let at = version.or(own.now.version.now).ok_or_else(broken)?;
        let row = self.view.artifact_version(own.id, at)?.ok_or_else(broken)?;
        let mut made_from = Vec::new();
        for id in row.made_from {
            made_from.extend(self.cited("made_from", id)?.map(|own| own.to_string()));
        }
        let mut integrations = Vec::new();
        for one in self.view.integrations(own.id)? {
            let into = self.text("integrations", Some(one.into))?;
            let to = self.cited("integrations", one.to)?;
            if let (Some(into), Some(to)) = (into, to) {
                integrations.push(json!({
                    "version": one.version.number(), "into": into, "as": to.to_string(),
                    "accepted": one.accepted, "at": rfc3339(one.at),
                }));
            }
        }
        let held = &own.now.held;
        Ok(json!({
            "requester": held.requester.map(actor_ref), "owner": actor_ref(held.owner),
            "created_by": actor_ref(own.made.by), "created_at": rfc3339(own.made.at),
            "source": self.source(own.made)?,
            // 種類は、対象の値に従う文章なので、いつも送れる
            "kind": self.text("kind", Some(own.kind))?,
            "place": self.text("place", row.place)?, "digest": self.text("digest", row.digest)?,
            "made_from": made_from, "made_by": self.link("made_by", row.made_by)?,
            "integrations": integrations,
        }))
    }

    /// 文書の、その版の本文と注記
    fn doc(&mut self, own: &Doc, version: Option<Ver>) -> Result<Value, Refusal> {
        let at = version.or(own.now.version.now).ok_or_else(broken)?;
        let row = self.view.doc_text(own.id, at)?.ok_or_else(broken)?;
        let projects = self.view.projects(own.id.into())?.into_iter();
        let held = &own.now.held;
        Ok(json!({
            "requester": held.requester.map(actor_ref), "owner": actor_ref(held.owner),
            "created_by": actor_ref(own.made.by), "created_at": rfc3339(own.made.at),
            "source": self.source(own.made)?, "body": self.text("body", Some(row.body))?,
            "projects": self.links("projects", projects.map(Obj::from))?,
            "note": self.text("note", row.note)?,
        }))
    }

    /// 参照。WMHの対象なら、その対象も送れるときだけ返す
    pub fn cited(&mut self, name: &'static str, id: RefId) -> Result<Option<Ref>, Refusal> {
        let to = self.reference(name, id)?;
        self.reached(name, to)
    }

    /// [`Page::cited`] と同じ。後で外した参照も返す
    pub fn ever_cited(&mut self, name: &'static str, id: RefId) -> Result<Option<Ref>, Refusal> {
        let (.., to) = self.view.ever_reference(id)?.ok_or_else(broken)?;
        let to = self.words(name, to)?;
        self.reached(name, to)
    }

    pub fn reached(&mut self, name: &'static str, to: Option<Ref>) -> Result<Option<Ref>, Refusal> {
        if let Some(Ref::Wmh(obj, ..)) = &to
            && self.link(name, Some(*obj))?.is_none()
        {
            return Ok(None);
        }
        Ok(to)
    }

    /// 操作の発端
    pub fn source(&mut self, act: Act) -> Result<Option<String>, Refusal> {
        let Some(id) = act.source else {
            return Ok(None);
        };
        let (.., to) = self.view.reference(id)?.ok_or_else(broken)?;
        Ok(self.origin(to)?.map(|own| own.to_string()))
    }

    /// 発端の参照。根拠と同じに、WMHの対象なら、その対象も送れるときだけ返す（WMH-17）。
    ///
    /// 発端の指す先は、保存するときに確かめないので、ないことがある。AIと `index` には、送れないときと同じに伏せる。
    /// 人には隠すものがなく、消えた対象の番号もたどる手がかりになるので、そのまま返す
    pub fn origin(&mut self, to: Ref<TextId>) -> Result<Option<Ref>, Refusal> {
        if let Ref::Wmh(obj, ..) = to
            && self.view.object(obj)?.is_none()
        {
            if self.reader == Reader::Human {
                return self.words("source", to);
            }
            self.hide("source");
            return Ok(None);
        }
        let to = self.words("source", to)?;
        self.reached("source", to)
    }

    /// 実行か報告の題。Taskの題に、何回目の実行かを付ける。Taskを送れなければ伏せる
    fn title_of(&mut self, id: TaskId, run: RunId) -> Result<Option<String>, Refusal> {
        let Some(Object::Task(task)) = self.view.object(id.into())? else {
            return Err(broken());
        };
        let Some(title) = self.text("title", Some(task.now.title))? else {
            return Ok(None);
        };
        let runs = self.view.runs_of(id)?;
        let at = runs.iter().position(|own| *own == run).ok_or_else(broken)?;
        let end = format!("（{}回目）", at + 1);
        // 題の長さの上限を超えるときは、Taskの題の終わりを省く
        let room = TITLE - end.chars().count();
        Ok(Some(match title.chars().count() > room {
            true => {
                title
                    .chars()
                    .take(room - 1)
                    .chain(['…'])
                    .collect::<String>()
                    + &end
            }
            false => title + &end,
        }))
    }

    /// 1件だけを書き出す頁。伏せた項目を、全体でなく、その1件に示すときに使う。終わったら [`Page::absorb`] に渡す
    pub fn apart(&self) -> Self {
        Self {
            view: self.view,
            reader: self.reader.clone(),
            values: Vec::new(),
            whole: Audience::unrestricted(),
            hidden: Vec::new(),
        }
    }

    /// 1件だけの頁に出したものの値を合わせ、伏せた項目があれば、その1件の直下に示す
    pub fn absorb(&mut self, apart: Self, item: &mut Value) {
        self.whole = self.whole.strictest(&apart.whole);
        for ai in apart.values {
            if !self.values.contains(&ai) {
                self.values.push(ai);
            }
        }
        if !apart.hidden.is_empty() {
            item["hidden"] = apart.hidden.into();
        }
    }

    /// Taskの資料。[`Page::compared`] に、今の題と状態を足す。何の資料かと、適用中の指示か、もう使わないものかを、
    /// 見分けられるようにする。ほかの製品のものは、分からないので `null`
    pub fn input(&mut self, id: RefId) -> Result<Option<Value>, Refusal> {
        let Some(mut own) = self.compared("inputs", id)? else {
            return Ok(None);
        };
        let mut apart = self.apart();
        (own["title"], own["state"]) = match self.view.reference(id)? {
            Some((.., Ref::Wmh(obj, ..))) => {
                let now = self.view.object(obj)?.ok_or_else(broken)?;
                (apart.title(&now)?.into(), head(&now).state.into())
            }
            _ => (Value::Null, Value::Null),
        };
        self.absorb(apart, &mut own);
        Ok(Some(own))
    }

    /// 参照と、挙げた後に新しい版ができたか。ほかの製品のものは、分からないので `null`
    pub fn compared(&mut self, name: &'static str, id: RefId) -> Result<Option<Value>, Refusal> {
        let Some(to) = self.cited(name, id)? else {
            return Ok(None);
        };
        let changed = match &to {
            Ref::Wmh(obj, used, _) => {
                let now = self.view.object(*obj)?.ok_or_else(broken)?;
                Some(versions(&now).now != *used)
            }
            _ => None,
        };
        Ok(Some(json!({"ref": to.to_string(), "changed": changed})))
    }
}
