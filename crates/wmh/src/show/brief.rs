//! GoalかTaskの「今の仕事」。項目ごとに分け、それぞれの大きさを付ける。

use serde_json::{Map, Value, json};
use wmh_rules::ids::*;
use wmh_rules::refs::{Kind, Obj, Ref};
use wmh_rules::reject::Reason;
use wmh_rules::rows::*;
use wmh_rules::{
    Reader, View, audience_of, caller, criteria_standing, holders, in_force, shown_standing,
};
use wmh_store::DbView;

use super::next::waiting;
use super::page::{Item, Page, actor_ref, broken, given, head, merge, versions};
use super::then::Trial;
use super::{one, parse};
use crate::call::Call;
use crate::refusal::Refusal;
use crate::reply::{Reply, reference};
use crate::value_file::{ValueFile, ai_json};

pub fn brief(call: &Call) -> Result<Reply, Refusal> {
    let asked = parse(call.args.refs().first().copied().unwrap_or_default())?;
    let (on, version) = match asked {
        Ref::Wmh(obj, version, None) => match obj.kind {
            Kind::Goal => (Node::Goal(GoalId(obj.id)), version),
            Kind::Task => (Node::Task(TaskId(obj.id)), version),
            _ => return Err(wrong()),
        },
        _ => return Err(wrong()),
    };
    let (given, file, store) = (call.given()?, ValueFile::read(), call.store()?);
    let (reader, item, notes) = store.read(|view| {
        let own = caller(view, &given)?;
        let who = own.actor.map(|own| own.id);
        let item = open(view, &own.reader, who, on, version)?;
        // 人向けの表示にだけ、今打てるものを足す
        let notes = match who.is_some() && !call.args.has("json") {
            true => {
                let mut trial = Trial::new(&given, &file.conversation)?;
                match view.object(on.into())?.ok_or_else(broken)? {
                    Object::Task(own) => trial.task(view, &own)?,
                    Object::Goal(goal) => {
                        let left = left(view, &own.reader, &goal)?;
                        trial.goal(view, &goal, left)?
                    }
                    _ => return Err(broken()),
                }
            }
            false => Vec::new(),
        };
        Ok::<_, Refusal>((own.reader, item, notes))
    })?;
    Ok(Reply {
        notes,
        ..one(item, &reader, &file)?
    })
}

/// 読む相手に見える、まだ満たしたと言えない条件の一つ。送れない根拠が崩れていることは、含めない（WMH-17）
pub fn left(view: &DbView, reader: &Reader, own: &Goal) -> Result<Option<CriterionId>, Refusal> {
    let mut page = Page::new(view, reader, &own.now.held.audience);
    let def = page.goal_shown(own, None)?;
    let all = criteria(&mut page, own, &def)?.into_iter();
    let mut all = all.filter(|own| own["result"] != "met" || own["needs_recheck"] == true);
    let id = all.next().and_then(|own| Ulid::parse(own["id"].as_str()?));
    Ok(id.map(CriterionId))
}

fn wrong() -> Refusal {
    Refusal::invalid("対象は、wmh:goal/<ID> か wmh:task/<ID> の形で渡す")
}

/// 項目の並び。渡したものの大きさは、文章ではUTF-8での、並びでは空白を入れないJSONでの大きさ
#[derive(Default)]
struct Sections(Map<String, Value>);

impl Sections {
    fn text(&mut self, name: &str, text: Option<String>) {
        let bytes = text.as_ref().map_or(0, String::len);
        self.0
            .insert(name.into(), json!({"bytes": bytes, "text": text}));
    }

    fn items(&mut self, name: &str, items: Vec<Value>) {
        let items = Value::from(items);
        let bytes = items.to_string().len();
        self.0
            .insert(name.into(), json!({"bytes": bytes, "items": items}));
    }
}

fn open(
    view: &DbView,
    reader: &Reader,
    who: Option<ActorId>,
    on: Node,
    version: Option<Ver>,
) -> Result<Item, Refusal> {
    let obj = Obj::from(on);
    let object = given(view, reader, obj)?;
    if let Some(version) = version
        && !view.has_version(obj, version)?
    {
        return Err(Refusal::on(Reason::NotFound, obj, Some(version)));
    }
    let audience = audience_of(view, &object)?;
    let mut page = Page::new(view, reader, &audience);
    page.add(&audience);
    let mut all = Sections::default();
    let title = page.title(&object)?.ok_or_else(broken)?;
    all.text("title", Some(title));
    let summary = page.text("summary", head(&object).summary)?;
    all.text("summary", summary);
    match &object {
        Object::Task(own) => task(&mut page, &mut all, own, version)?,
        Object::Goal(own) => goal(&mut page, &mut all, own, version)?,
        _ => return Err(broken()),
    }
    all.items("open_questions", questions(&mut page, obj)?);
    let rights = who.map(|who| rights(view, who, on)).transpose()?;
    all.items("my_rights", rights.unwrap_or_default());

    let now = versions(&object).now;
    let shown = version.or(now);
    let own = reference(obj, shown);
    let mut json = json!({
        "ref": own, "state": head(&object).state, "rev": head(&object).rev.0,
        "changed": shown != now, "ai": ai_json(&page.whole.ai),
        "external": page.whole.external.name(), "sections": all.0,
    });
    if !page.hidden.is_empty() {
        json["hidden"] = page.hidden.into();
    }
    Ok(Item {
        json,
        own,
        values: page.values,
    })
}

fn task(
    page: &mut Page,
    all: &mut Sections,
    own: &Task,
    version: Option<Ver>,
) -> Result<(), Refusal> {
    let view = page.view;
    let def = page.task_shown(own, version)?;
    let purpose = page.text("purpose", def.purpose)?;
    all.text("purpose", purpose);
    let scope = page.task_scope(own, version, &def)?;
    all.text("scope", scope);
    let out = page.text("out_of_scope", def.out_of_scope)?;
    all.text("out_of_scope", out);
    all.items("conditions", page.conditions(&def)?);
    let mut inputs = Vec::new();
    for id in &def.inputs {
        inputs.extend(page.input(*id)?);
    }
    all.items("inputs", inputs);
    let into = page.text("integrate_into", def.integrate_into)?;
    if into.is_some() {
        all.text("integrate_into", into);
    }
    all.items("assignee", people(page, "assignee", own.now.assignee)?);
    let acceptors = holders(view, Right::Accept, Node::Task(own.id))?;
    all.items("acceptors", people(page, "acceptors", acceptors)?);

    let mut waits = Vec::new();
    let standing = shown_standing(view, &page.reader, own.id)?;
    if standing.hides() {
        page.hide("waits");
    }
    for (on, blocks) in standing.waiting {
        if let Some(mut own) = waiting(page, "waits", own.id, on)? {
            if !blocks {
                merge(&mut own, json!({"blocks": false}));
            }
            waits.push(own);
        }
    }
    all.items("waits", waits);

    let mut related = Vec::new();
    let node = Node::Task(own.id);
    related.extend(beside(page, "parent", own.now.parent)?);
    let goals = view.above(node)?.into_iter();
    let goals = goals.filter(|on| matches!(on, Node::Goal(_)));
    related.extend(beside(page, "goal", goals)?);
    related.extend(from_others(page, "child", view.below(node)?)?);
    let on = view.dependencies(own.id)?.into_iter().map(|own| own.0);
    related.extend(beside(page, "depends_on", on)?);
    related.extend(settled(page, own.id.into())?);
    related.extend(linked(page, own.id.into())?);
    all.items("related", related);
    Ok(())
}

fn goal(
    page: &mut Page,
    all: &mut Sections,
    own: &Goal,
    version: Option<Ver>,
) -> Result<(), Refusal> {
    let view = page.view;
    let def = page.goal_shown(own, version)?;
    let outcome = page.text("outcome", def.outcome)?;
    all.text("outcome", outcome);
    let scope = page.text("scope", def.scope)?;
    all.text("scope", scope);
    let out = page.text("out_of_scope", def.out_of_scope)?;
    all.text("out_of_scope", out);

    let criteria = criteria(page, own, &def)?;
    all.items("criteria", criteria);
    all.items("assignee", people(page, "assignee", own.now.assignee)?);
    let deciders = holders(view, Right::Achieve, Node::Goal(own.id))?;
    all.items("deciders", people(page, "deciders", deciders)?);

    let node = Node::Goal(own.id);
    let mut related = from_others(page, "parent", view.above(node)?)?;
    let (goals, tasks) = view
        .below(node)?
        .into_iter()
        .partition::<Vec<_>, _>(|on| matches!(on, Node::Goal(_)));
    related.extend(beside(page, "child", goals)?);
    related.extend(from_others(page, "task", tasks)?);
    related.extend(settled(page, own.id.into())?);
    related.extend(linked(page, own.id.into())?);
    all.items("related", related);
    Ok(())
}

/// 達成条件と、読む相手に見える評価の様子
fn criteria(page: &mut Page, own: &Goal, def: &GoalDef) -> Result<Vec<Value>, Refusal> {
    let view = page.view;
    let standing = criteria_standing(view, own.id)?;
    let mut criteria = Vec::new();
    for (id, revision) in &def.criteria {
        let (text, _) = view.criterion(*id, *revision)?.ok_or_else(broken)?;
        let Some(text) = page.text("criteria", Some(text))? else {
            continue;
        };
        let last = view.assessment(*id, *revision)?;
        let result = last.as_ref().map_or(Assessed::Unknown, |own| own.result);
        // 数だけを返すので、根拠の文字は、返すものの値に入れない
        let (mut apart, mut evidence) = (page.apart(), 0);
        for (id, _) in last.iter().flat_map(|own| &own.evidence) {
            evidence += usize::from(apart.cited("evidence", *id)?.is_some());
        }
        let mut now = standing
            .iter()
            .filter(|own| (own.id, own.revision) == (*id, *revision));
        let fallen = match now.next() {
            Some(own) => !own.recheck_for(view, &page.reader)?.is_empty(),
            None => false,
        };
        criteria.push(json!({
            "id": id.0.to_string(), "text": text, "result": result.name(), "evidence": evidence,
            "needs_recheck": fallen,
        }));
    }
    Ok(criteria)
}

/// 参照、題、今の状態。相手を送れなければ、項目 `name` を伏せる
fn short(page: &mut Page, name: &'static str, on: Obj) -> Result<Option<Value>, Refusal> {
    let own = page.titled(name, on)?;
    Ok(own.map(|(object, title)| {
        let now = reference(on, versions(&object).now);
        json!({"ref": now, "title": title, "state": head(&object).state})
    }))
}

fn people(
    page: &mut Page,
    name: &'static str,
    all: impl IntoIterator<Item = ActorId>,
) -> Result<Vec<Value>, Refusal> {
    let mut own = Vec::new();
    for id in all {
        own.extend(short(page, name, id.into())?);
    }
    Ok(own)
}

/// 相手の側が、この対象に結んだもの。送れない相手は、あることも示さない（WMH-17）
fn from_others<T: Into<Obj>>(
    page: &mut Page,
    role: &'static str,
    all: impl IntoIterator<Item = T>,
) -> Result<Vec<Value>, Refusal> {
    let mut seen = Vec::new();
    for on in all {
        let on = on.into();
        if page.can_read(on)? {
            seen.push(on);
        }
    }
    beside(page, role, seen)
}

/// この対象の側から結んだもの。役割ごとに、IDの順に並べる。送れない相手があれば、項目を伏せたと示す
fn beside<T: Into<Obj>>(
    page: &mut Page,
    role: &'static str,
    all: impl IntoIterator<Item = T>,
) -> Result<Vec<Value>, Refusal> {
    let mut all: Vec<Obj> = all.into_iter().map(Into::into).collect();
    all.sort();
    let mut own = Vec::new();
    for on in all {
        if let Some(mut value) = short(page, "related", on)? {
            merge(&mut value, json!({"role": role}));
            own.push(value);
        }
    }
    Ok(own)
}

/// `link` で結んだもの。ほかの製品のものは、参照だけを示す
fn linked(page: &mut Page, of: Obj) -> Result<Vec<Value>, Refusal> {
    let mut all = Vec::new();
    for role in [Role::ReflectedIn, Role::Related] {
        for id in page.view.related(of, role)? {
            let Some(to) = page.cited("related", id)? else {
                continue;
            };
            let mut own = match &to {
                Ref::Wmh(obj, ..) => short(page, "related", *obj)?.ok_or_else(broken)?,
                _ => json!({}),
            };
            merge(
                &mut own,
                json!({"ref": to.to_string(), "role": role.name()}),
            );
            all.push(own);
        }
    }
    Ok(all)
}

/// 直接結んだ、まだ決まっていない問い
fn questions(page: &mut Page, on: Obj) -> Result<Vec<Value>, Refusal> {
    let mut open = Vec::new();
    for own in asked(page, on, &[QuestionState::Open, QuestionState::Deferred])? {
        let mut value = short(page, "open_questions", own.id.into())?.ok_or_else(broken)?;
        merge(&mut value, json!({"to": own.to.map(actor_ref)}));
        open.push(value);
    }
    Ok(open)
}

/// 直接結んだ、確定した問いと、その答え。引き継いだ担当が、何が決まったかをたどれるようにする
fn settled(page: &mut Page, on: Obj) -> Result<Vec<Value>, Refusal> {
    let mut all = Vec::new();
    for own in asked(page, on, &[QuestionState::Resolved])? {
        let mut item = short(page, "related", own.id.into())?.ok_or_else(broken)?;
        merge(&mut item, json!({"role": "question"}));
        concluded(page, &own, &mut item)?;
        all.push(item);
    }
    Ok(all)
}

/// 選んだ案と、答えの文と、あれば適用範囲を足す。文のどれかを送れなければ、どれも伏せる。選んだ案だけでも決めた
/// ことが分かり、範囲だけを伏せると、答えを取り違えるため（WMH-17）
fn concluded(page: &mut Page, own: &Question, item: &mut Value) -> Result<(), Refusal> {
    let at = own.now.version.now.ok_or_else(broken)?;
    let answer = page.view.conclusion(own.id, at)?.ok_or_else(broken)?;
    let mut apart = page.apart();
    let text = apart.text("answer", answer.text)?;
    let scope = apart.text("scope", answer.scope)?;
    let choice = match answer.choice {
        Some(no) => {
            let def = page.view.question_definition(own.id, at)?;
            let options = def.ok_or_else(broken)?.options;
            let own = options.get(no as usize - 1).ok_or_else(broken)?;
            let label = apart.text("choice", Some(own.label))?;
            label.map(|label| json!({"no": no, "label": label}))
        }
        None => None,
    };
    if !apart.hidden.is_empty() {
        const ALL: [&str; 3] = ["choice", "answer", "scope"];
        ALL.iter().for_each(|name| item[*name] = Value::Null);
        item["hidden"] = json!(ALL);
        return Ok(());
    }
    merge(item, json!({"choice": choice, "answer": text}));
    if let Some(scope) = scope {
        item["scope"] = scope.into();
    }
    page.absorb(apart, item);
    Ok(())
}

/// 直接結んだ、状態が `states` のどれかの問い。IDの順に並べる。送れない問いは、あることも示さない。問いの側の
/// 結び付きで、この対象を見ても分からないため（WMH-17）
pub fn asked(page: &Page, on: Obj, states: &[QuestionState]) -> Result<Vec<Question>, Refusal> {
    let mut all = page.view.linked(on)?;
    all.retain(|own| own.kind == Kind::Question);
    all.sort();
    let mut found = Vec::new();
    for id in all {
        let Some(Object::Question(own)) = page.view.object(id)? else {
            return Err(broken());
        };
        if states.contains(&own.now.state) && page.can_read(id)? {
            found.push(own);
        }
    }
    Ok(found)
}

/// この対象について、`who` が持つ権利。上の対象で任された `answer` は含まない
fn rights(view: &DbView, who: ActorId, on: Node) -> Result<Vec<Value>, Refusal> {
    let mut all = Vec::new();
    for right in Right::ALL {
        if holders(view, *right, on)?.contains(&who) {
            all.push(json!({"right": right.name()}));
        }
    }
    for own in view.grants(on)? {
        let mine = own.right == Right::Answer && own.to == who;
        if mine && in_force(view, own.id.0)? {
            let asked = own.on_behalf_of.map(actor_ref);
            all.push(json!({"right": own.right.name(), "on_behalf_of": asked}));
        }
    }
    if let Node::Task(id) = on {
        for own in view.permits(id)? {
            if own.to == who && in_force(view, own.id.0)? {
                all.push(json!({"right": wmh_rules::Power::OwnResults.name()}));
                break;
            }
        }
    }
    Ok(all)
}
