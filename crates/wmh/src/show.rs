//! 対象を開く操作と、Actorの一覧。

use serde_json::{Value, json};
use wmh_rules::ids::{ProjectId, RefId, TaskId, TextId, Ulid, Ver};
use wmh_rules::refs::{Kind, Obj, Ref};
use wmh_rules::rows::{Actor, Node, Object, Task, Version};
use wmh_rules::{
    Ai, Audience, Conversation, Permission, Reader, TaskNote, View, audience_of, caller,
    check_task, readable,
};
use wmh_store::{DbView, StoreError};

use crate::call::Call;
use crate::refusal::{Refusal, label, warning};
use crate::reply::{Reply, reference};
use crate::stamp::rfc3339;
use crate::unsupported::Part;
use crate::value_file::{ValueFile, ai_json};
use wmh_rules::change::WarningCode;

/// 一度に開ける参照の数
const MOST_REFS: usize = 50;
/// `show` が返す大きさの上限
const MOST_BYTES: usize = 4 * 1024 * 1024;
/// 一覧の件数。省いたときと、上限
const PAGE: usize = 50;
const MOST_PAGE: usize = 200;

/// 返す1件
struct Item {
    json: Value,
    /// 会話の値のファイルに書く参照。今の版を付ける
    own: String,
    /// 返す中身の値。対象のものと、文章だけの値を持つ文章のもの。中身を返さなければ空
    values: Vec<Ai>,
}

impl Item {
    fn closed(asked: &str, status: &str) -> Self {
        Self {
            json: json!({"ref": asked, "status": status}),
            own: String::new(),
            values: Vec::new(),
        }
    }

    fn is_limited(&self) -> bool {
        self.values.iter().any(is_limited)
    }
}

fn is_limited(ai: &Ai) -> bool {
    ai.all() == Permission::Deny || ai.exceptions().next().is_some()
}

pub fn show(call: &Call) -> Result<Reply, Refusal> {
    let asked = call.args.refs();
    if asked.len() > MOST_REFS {
        return Err(Refusal::invalid(format!("参照は{MOST_REFS}件まで")));
    }
    let refs = asked.iter().map(|own| parse(own));
    let refs: Vec<Ref> = refs.collect::<Result<_, _>>()?;
    let (given, file, store) = (call.given()?, ValueFile::read(), call.store()?);
    let (reader, mut items) = store.read(|view| {
        let reader = caller(view, &given)?.reader;
        // あるかも、送れるかも見ずに、種類だけで断る
        refs.iter().try_for_each(can_show)?;
        let items = asked.iter().zip(&refs);
        let items = items.map(|(asked, own)| open(view, &reader, asked, own, true));
        let items: Vec<Item> = items.collect::<Result<_, Refusal>>()?;
        Ok::<_, Refusal>((reader, items))
    })?;
    // 1件目は、大きくても返す
    let mut size = 0;
    let fits = items.iter().take_while(|own| {
        let first = size == 0;
        size += own.json.to_string().len();
        first || size <= MOST_BYTES
    });
    let kept = fits.count();
    let limited = items.len() - kept;
    items.truncate(kept);
    let (items, warnings) = deliver(items, &reader, &file);
    let withheld = items
        .iter()
        .filter(|own| own["status"] == "withheld")
        .count();
    Ok(Reply {
        warnings,
        limited,
        withheld,
        ..Reply::new(json!({"items": items}))
    })
}

/// Actorの一覧。`restricted` は、分けたものがあるときだけ付ける
pub fn actors(call: &Call) -> Result<Reply, Refusal> {
    let all = |view: &DbView| Ok(view.actors()?.into_iter().map(Obj::from).collect());
    let mut reply = listing(call, all)?;
    if reply.data["restricted"] == json!([]) {
        reply.data = json!({"items": reply.data["items"]});
    }
    Ok(reply)
}

pub fn projects(call: &Call) -> Result<Reply, Refusal> {
    let all = |view: &DbView| Ok(view.all_projects()?.into_iter().map(Obj::from).collect());
    listing(call, all)
}

/// IDの順に並んだ対象の一覧。送れないものは件数だけを示し、会話の値を厳しくするものは、題を出さずに
/// 分ける（WMH-39）
fn listing(
    call: &Call,
    all: impl FnOnce(&DbView) -> Result<Vec<Obj>, StoreError>,
) -> Result<Reply, Refusal> {
    let limit = call.args.read("limit", |own| {
        own.parse().ok().filter(|own| (1..=MOST_PAGE).contains(own))
    })?;
    let limit = limit.unwrap_or(PAGE);
    let after = call.args.read("after", Ulid::parse)?;
    let shows_all = call.args.value("show_restricted") == Some("yes");
    let (given, file, store) = (call.given()?, ValueFile::read(), call.store()?);
    let mut reply = Reply::new(Value::Null);
    let (mut items, mut apart, mut last) = (Vec::new(), Vec::new(), None);
    let reader = store.read(|view| {
        let reader = caller(view, &given)?.reader;
        for obj in all(view)? {
            if after.is_some_and(|after| obj.id <= after) {
                continue;
            }
            let object = view.object(obj)?.ok_or_else(broken)?;
            let value = audience_of(view, &object)?;
            let full = items.len() + apart.len() == limit;
            match value.readable(&reader) {
                true if full => reply.limited += 1,
                false if full => {}
                false => reply.withheld += 1,
                true => {
                    last = Some(obj.id.to_string());
                    let own = reference(obj, None);
                    if !shows_all && value.set_apart(&reader, &file.conversation) {
                        apart.push(json!({"ref": own, "ai": ai_json(&value.ai)}));
                    } else {
                        let asked = Ref::Wmh(obj, None, None);
                        items.push(open(view, &reader, &own, &asked, false)?);
                    }
                }
            }
        }
        Ok::<_, Refusal>(reader)
    })?;
    let (items, warnings) = deliver(items, &reader, &file);
    reply.data = json!({"items": items, "restricted": apart});
    reply.warnings = warnings;
    reply.next = last.filter(|_| reply.limited > 0);
    Ok(reply)
}

/// 依頼に足りないものと、気を付けること。規則が、送れないTaskを断り、送れない相手のことを省く（WMH-17）
pub fn check(call: &Call) -> Result<Reply, Refusal> {
    let asked = parse(call.args.refs().first().copied().unwrap_or_default())?;
    let (own, version) = match asked {
        Ref::Wmh(own, version, None) if own.kind == Kind::Task => (own, version),
        _ => return Err(Refusal::invalid("対象は wmh:task/<ID> の形で渡す")),
    };
    let (given, store) = (call.given()?, call.store()?);
    store.read(|view| {
        let reader = caller(view, &given)?.reader;
        let found = check_task(view, &reader, TaskId(own.id))?;
        let Some(Object::Task(task)) = view.object(own)? else {
            return Err(broken());
        };
        if version.is_some() && version != task.now.version.now {
            return Err(Refusal::invalid("確かめられるのは、今の版だけ"));
        }
        let missing = found.missing.iter();
        let missing = missing
            .map(|own| json!({"field": own.name(), "message": format!("{}がない", label(*own))}));
        let notes = found.notes.iter().map(|note| {
            let message = match note {
                TaskNote::NotForAllProviders => limits(&task.now.held.audience.ai),
                TaskNote::NoAssignee => "担当が決まっていない".into(),
                TaskNote::InputChanged => "参照する資料に、新しい版がある".into(),
                TaskNote::DependencyOpen => "先のTaskを待っている".into(),
                TaskNote::QuestionOpen => "問いの答えを待っている".into(),
            };
            json!({"code": note.name(), "message": message})
        });
        Ok(Reply::new(json!({
            "ref": reference(own, task.now.version.now), "can_ready": found.missing.is_empty(),
            "missing": missing.collect::<Vec<_>>(), "notes": notes.collect::<Vec<_>>(),
        })))
    })
}

/// 参照の形を確かめる。WMHのものなのに形が違うものと、版のない種類に版を付けたものを断る
fn parse(text: &str) -> Result<Ref, Refusal> {
    let bad = || Refusal::invalid("参照の形が正しくない");
    let own = Ref::parse(text).ok_or_else(bad)?;
    match &own {
        Ref::Unknown(_) if text.starts_with("wmh:") => Err(bad()),
        Ref::Wmh(obj, version, _) => match obj.kind {
            Kind::Actor | Kind::Project | Kind::Run if version.is_some() => Err(bad()),
            _ => Ok(own),
        },
        _ => Ok(own),
    }
}

fn can_show(own: &Ref) -> Result<(), Refusal> {
    match own {
        Ref::Wmh(obj, ..) if !matches!(obj.kind, Kind::Actor | Kind::Project | Kind::Task) => {
            Err(Part::ShowKind(obj.kind).into())
        }
        _ => Ok(()),
    }
}

/// AIに返す前に、会話の値のファイルへ書き足す。書けなければ、制限のあるものを返さない（WMH-34）。
/// `index` と `human` では書かない
fn deliver(mut items: Vec<Item>, reader: &Reader, file: &ValueFile) -> (Vec<Value>, Vec<Value>) {
    let mut warnings = Vec::new();
    let told = file.conversation != Conversation::NotGiven;
    if matches!(reader, Reader::AnyAi | Reader::Ai(_)) && told {
        let shown = items.iter();
        let shown = shown.flat_map(|own| own.values.iter().map(|ai| (own.own.as_str(), ai)));
        if shown.clone().next().is_some() && !file.append(shown) {
            let code = WarningCode::ValueFileFailed;
            warnings.push(json!({"code": code.name(), "message": warning(code)}));
            for own in items.iter_mut().filter(|own| own.is_limited()) {
                let asked = own.json["ref"].as_str().unwrap_or_default();
                *own = Item::closed(asked, "unavailable");
            }
        }
    } else if matches!(reader, Reader::AnyAi | Reader::Ai(_)) {
        for own in items.iter().filter(|own| own.is_limited()) {
            let limits = own.values.iter().filter(|ai| is_limited(ai)).map(limits);
            let message = format!(
                "{}。この内容を元に書くときは、derived_from に挙げてください",
                limits.collect::<Vec<_>>().join("。")
            );
            let code = WarningCode::CiteSource.name();
            warnings.push(json!({"code": code, "message": message, "ref": own.own}));
        }
    }
    (items.into_iter().map(|own| own.json).collect(), warnings)
}

/// どのプロバイダに送れないか
fn limits(ai: &Ai) -> String {
    let names: Vec<&str> = ai.exceptions().map(|(name, _)| name.as_str()).collect();
    match (ai.all(), names.join("、")) {
        (Permission::Allow, names) => format!("{names} には送れない"),
        (Permission::Deny, names) if names.is_empty() => "どのAIにも送れない".into(),
        (Permission::Deny, names) => format!("{names} のほかには送れない"),
    }
}

fn broken() -> Refusal {
    Refusal::new("internal", "保存の内容が壊れている")
}

/// 参照を開く。送れないものは、題も要点も返さない（WMH-17）
fn open(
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
    let Audience { ai, external } = match audience_of(view, &object)? {
        own if own.readable(reader) => own,
        _ => return Ok(Item::closed(asked, "withheld")),
    };
    let (title, summary, state, rev, versions) = match &object {
        Object::Actor(own) => {
            let now = &own.now;
            (
                now.name,
                None,
                now.state.name(),
                now.rev,
                Version::default(),
            )
        }
        Object::Project(own) => {
            let now = &own.now;
            (
                now.title,
                now.summary,
                now.state.name(),
                now.rev,
                Version::default(),
            )
        }
        Object::Task(own) => {
            let now = &own.now;
            (
                now.title,
                now.summary,
                now.state.name(),
                now.held.rev,
                now.version,
            )
        }
        _ => return Err(Part::ShowKind(obj.kind).into()),
    };
    let lost = match version.filter(|own| Some(*own) != versions.now) {
        Some(own) if own.number() > versions.used => {
            return Ok(Item::closed(asked, "not_found"));
        }
        // 使ったのに今はない番号は、控えから戻して失われた版
        Some(own) => !view.has_version(obj, own)?,
        None => false,
    };
    let mut page = Page {
        view,
        reader,
        values: vec![ai.clone()],
        hidden: Vec::new(),
    };
    let Some(title) = page.text("title", Some(title))? else {
        return Ok(Item::closed(asked, "withheld"));
    };
    let shown = version.or(versions.now);
    let number = |own: Option<Ver>| own.map(Ver::number);
    let mut json = json!({
        "ref": asked, "status": if lost { "lost" } else { "ok" },
        "title": title, "summary": page.text("summary", summary)?, "state": state,
        "version": number(shown), "current_version": number(versions.now),
        "changed": shown != versions.now, "rev": rev.0, "replaced_by": null,
        "updated_at": rfc3339(view.updated_at(obj)?.ok_or_else(broken)?),
        "ai": ai_json(&ai), "external": external.name(),
    });
    if let Object::Actor(own) = &object {
        json["actor_kind"] = own.kind.name().into();
    }
    if detail && !lost {
        json["detail"] = match &object {
            Object::Actor(own) => actor(own),
            Object::Project(own) => json!({"parent": page.link("parent", own.now.parent)?}),
            Object::Task(own) => page.task(own, version)?,
            _ => Value::Null,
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
struct Page<'a, 'b> {
    view: &'a DbView<'b>,
    reader: &'a Reader,
    values: Vec<Ai>,
    hidden: Vec<&'static str>,
}

impl Page<'_, '_> {
    fn hide(&mut self, name: &'static str) {
        if !self.hidden.contains(&name) {
            self.hidden.push(name);
        }
    }

    /// 文章。その文章だけが送れなければ、伏せて項目の名前を残す
    fn text(&mut self, name: &'static str, id: Option<TextId>) -> Result<Option<String>, Refusal> {
        let Some(id) = id else { return Ok(None) };
        let own = self.view.text(id)?.ok_or_else(broken)?;
        if let Some(value) = own.audience {
            if !value.readable(self.reader) {
                self.hide(name);
                return Ok(None);
            }
            if !self.values.contains(&value.ai) {
                self.values.push(value.ai);
            }
        }
        Ok(Some(own.body))
    }

    /// 結んだ対象への参照。相手を送れなければ、そのリンクだけを伏せる
    fn link<T: Into<Obj>>(
        &mut self,
        name: &'static str,
        to: Option<T>,
    ) -> Result<Option<String>, Refusal> {
        let Some(to) = to.map(Into::into) else {
            return Ok(None);
        };
        let object = self.view.object(to)?.ok_or_else(broken)?;
        if readable(self.view, &object, self.reader)? {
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

    /// 参照の全体。中の文字（パスや見出し）が送れなければ、伏せる
    fn reference(&mut self, name: &'static str, id: RefId) -> Result<Option<Ref>, Refusal> {
        let (.., to) = self.view.reference(id)?.ok_or_else(broken)?;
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

    fn task(&mut self, own: &Task, version: Option<Ver>) -> Result<Value, Refusal> {
        let (view, obj, now) = (self.view, Obj::from(own.id), &own.now);
        let waits = !view.waits(own.id)?.is_empty() || !view.dependencies(own.id)?.is_empty();
        if waits || !view.runs_of(own.id)?.is_empty() {
            return Err(Part::TaskWithRuns.into());
        }
        let def = match (version, &now.draft) {
            (None, Some(draft)) => draft.clone(),
            _ => {
                let at = version.or(now.version.now).ok_or_else(broken)?;
                view.task_definition(own.id, Some(at))?.ok_or_else(broken)?
            }
        };
        let source = match own.made.source {
            Some(id) => self.reference("source", id)?.map(|own| own.to_string()),
            None => None,
        };
        let mut conditions = Vec::new();
        for (id, text) in &def.conditions {
            if let Some(text) = self.text("conditions", Some(*text))? {
                conditions.push(json!({"id": id.0.to_string(), "text": text}));
            }
        }
        let mut inputs = Vec::new();
        for id in &def.inputs {
            inputs.extend(self.input(*id)?);
        }
        // 依頼できる状態にしたTaskで範囲を省くと、「目的のとおり」になる
        let whole = def.scope.is_none() && (version.is_some() || now.draft.is_none());
        let scope = match whole {
            true => Some("目的のとおり".into()),
            false => self.text("scope", def.scope)?,
        };
        let goals = view.above(Node::Task(own.id))?.into_iter();
        let goals = goals
            .filter(|on| matches!(on, Node::Goal(_)))
            .map(Obj::from);
        let children = view.below(Node::Task(own.id))?.into_iter().map(Obj::from);
        let projects = view
            .projects(obj)?
            .into_iter()
            .map(|id: ProjectId| id.into());
        let actor = |id| reference(Obj::from(id), None);
        Ok(json!({
            "requester": now.held.requester.map(actor), "owner": actor(now.held.owner),
            "created_by": actor(own.made.by), "created_at": rfc3339(own.made.at),
            "source": source,
            "purpose": self.text("purpose", def.purpose)?, "scope": scope,
            "out_of_scope": self.text("out_of_scope", def.out_of_scope)?,
            "conditions": conditions, "inputs": inputs,
            "integrate_into": self.text("integrate_into", def.integrate_into)?,
            "assignee": now.assignee.map(actor),
            "parent": self.link::<TaskId>("parent", now.parent)?,
            "children": self.links("children", children)?,
            "goals": self.links("goals", goals)?,
            "projects": self.links("projects", projects)?,
            // 上で断っているので、どれもない
            "depends_on": [], "waits": [], "runs": [],
            "report_in_review": null, "acceptance": null, "needs_review": [],
        }))
    }

    /// 参照する資料と、新しい版があるか。ほかの製品のものは、分からないので `null`
    fn input(&mut self, id: RefId) -> Result<Option<Value>, Refusal> {
        let Some(to) = self.reference("inputs", id)? else {
            return Ok(None);
        };
        let changed = match &to {
            Ref::Wmh(obj, used, _) => {
                if self.link("inputs", Some(*obj))?.is_none() {
                    return Ok(None);
                }
                let now = match self.view.object(*obj)? {
                    Some(Object::Goal(own)) => own.now.version.now,
                    Some(Object::Question(own)) => own.now.version.now,
                    Some(Object::Task(own)) => own.now.version.now,
                    Some(Object::Artifact(own)) => own.now.version.now,
                    Some(Object::Doc(own)) => own.now.version.now,
                    _ => None,
                };
                Some(now != *used)
            }
            _ => None,
        };
        Ok(Some(json!({"ref": to.to_string(), "changed": changed})))
    }
}
