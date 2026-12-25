//! 担当の、次にすること。

use std::cmp::Reverse;

use serde_json::{Value, json};
use wmh_rules::change::State;
use wmh_rules::ids::*;
use wmh_rules::refs::{Kind, Ref};
use wmh_rules::reject::{Input, Reason};
use wmh_rules::rows::*;
use wmh_rules::{
    Reader, ShownStanding, Turn, View, Waiting, audience_of, caller, shown_standing, turn_of,
};
use wmh_store::DbView;

use super::brief::{asked, left};
use super::deliver;
use super::page::{Item, Page, broken, head, needs_review, versions};
use super::then::Trial;
use crate::call::Call;
use crate::refusal::Refusal;
use crate::reply::{Aside, Reply, reference};
use crate::value_file::ValueFile;

/// 担当のTaskと、結んだTaskがないか、すべて終わったのに、取り組み中のままのGoal。送れないものは、件数だけを
/// 示す（WMH-17）
pub fn next(call: &Call) -> Result<Reply, Refusal> {
    let (given, file, store) = (call.given()?, ValueFile::read(), call.store()?);
    let mut reply = Reply::new(Value::Null);
    let mut trial = Trial::new(&given, &file.conversation)?;
    let (reader, tasks, goals) = store.read(|view| {
        let own = caller(view, &given)?;
        let who = own.actor.ok_or(Reason::Missing(Input::As))?;
        let (tasks, closed) = tasks(view, &own.reader, who.id)?;
        reply.withheld = closed;
        if !call.args.has("json") {
            for item in &tasks {
                let aside = aside(view, &own.reader, who.id, &item.own)?;
                reply.asides.insert(item.own.clone(), aside);
            }
        }
        let (goals, closed) = goals(view, &own.reader, &who, &mut trial)?;
        reply.withheld += closed;
        Ok::<_, Refusal>((own.reader, tasks, goals))
    })?;
    let count = tasks.len();
    let all = tasks.into_iter().chain(goals).collect();
    let (mut tasks, warnings) = deliver(all, &reader, &file);
    let mut goals = tasks.split_off(count);
    // 会話の値のファイルに書けず、返せなかったもの
    for all in [&mut tasks, &mut goals] {
        all.retain(|own| own["status"] != "unavailable");
    }
    reply.data = json!({"tasks": tasks, "goals": goals});
    reply.warnings = warnings;
    Ok(reply)
}

/// 始められるものを先に、ほかは、作業中、引き受け待ち、受入待ち、下書きの順。同じなら、その状態になったのが
/// 新しいものを先にする
fn tasks(view: &DbView, reader: &Reader, who: ActorId) -> Result<(Vec<Item>, usize), Refusal> {
    let mut all = Vec::new();
    let mut withheld = 0;
    for own in view.overview(Kind::Task)? {
        let State::Task(state) = own.state else {
            return Err(broken());
        };
        let place = match state {
            TaskState::InProgress => 1,
            TaskState::Ready => 2,
            TaskState::InReview => 3,
            TaskState::Draft => 4,
            TaskState::Done | TaskState::Cancelled => continue,
        };
        if own.assignee != Some(who) {
            continue;
        }
        if !own.audience.readable(reader) {
            withheld += 1;
            continue;
        }
        let id = TaskId(own.obj.id);
        let mut page = Page::new(view, reader, &own.audience);
        let (object, title) = page.titled("title", id)?.ok_or_else(broken)?;
        page.add(&own.audience);
        let standing = shown_standing(view, &page.reader, id)?;
        let (reasons, can_start) = reasons(&mut page, id, state, &standing)?;
        let now = reference(own.obj, versions(&object).now);
        let mut json = json!({
            "ref": now, "title": title, "state": state.name(), "rev": head(&object).rev.0,
            "can_start": can_start, "reasons": reasons,
            "needs_review": needs_review(&standing),
        });
        if let Some(own) = page.link("returned", view.still_returned(id)?)? {
            json["returned"] = own.into();
        }
        if !page.hidden.is_empty() {
            json["hidden"] = page.hidden.into();
        }
        let since = view.turned_at(own.obj)?.ok_or_else(broken)?;
        let place = if can_start { 0 } else { place };
        let item = Item {
            json,
            own: now,
            values: page.values,
        };
        all.push((place, Reverse((since, own.obj.id)), item));
    }
    all.sort_by_key(|own| (own.0, own.1));
    Ok((all.into_iter().map(|own| own.2).collect(), withheld))
}

/// 人向けの表示にだけ足す、担当の作業の様子。問いは参照だけを示し、送れない問いは、あることも示さない
fn aside(view: &DbView, reader: &Reader, who: ActorId, own: &str) -> Result<Aside, Refusal> {
    let Some(Ref::Wmh(obj, ..)) = Ref::parse(own) else {
        return Err(broken());
    };
    let running = view.running(TaskId(obj.id))?;
    let running = running.map(|id| view.object(id.into())).transpose()?;
    let working = matches!(running.flatten(), Some(Object::Run(own)) if own.executor == who);
    let object = view.object(obj)?.ok_or_else(broken)?;
    let page = Page::new(view, reader, &audience_of(view, &object)?);
    let asked = asked(&page, obj, &[QuestionState::Open])?.into_iter();
    Ok(Aside {
        working,
        questions: asked.map(|own| reference(own.id.into(), None)).collect(),
    })
}

/// 今すぐ `run start` ができるかと、できない理由。送れない相手を待つ結び付きがあれば、終わったかどうかに
/// 関わらず、伏せた理由があると示す。できないことは、`run start` でも分かるので示す
fn reasons(
    page: &mut Page,
    id: TaskId,
    state: TaskState,
    standing: &ShownStanding,
) -> Result<(Vec<Value>, bool), Refusal> {
    let why = |code: &str, message: &str| json!({"code": code, "message": message});
    let mut all = Vec::new();
    match state {
        TaskState::Draft => all.push(why("draft", "まだ下書きで、依頼されていない")),
        TaskState::InReview => all.push(why("in_review", "受入を待っている")),
        TaskState::Ready => all.push(why("not_taken", "まだ引き受けていない")),
        TaskState::InProgress => {
            if let Some(run) = page.view.running(id)? {
                let mut own = why("running", "動いている実行がある");
                own["ref"] = reference(run.into(), None).into();
                all.push(own);
            }
        }
        TaskState::Done | TaskState::Cancelled => return Err(broken()),
    }
    if standing.hides() {
        page.hide("reasons");
    }
    let blocks = standing.waiting.iter().filter(|own| own.1);
    let blocks: Vec<Waiting> = blocks.map(|own| own.0).collect();
    let can_start = all.is_empty() && !standing.blocked;
    // 引き受ける前でも、待つ相手は決まっている
    let waits = state == TaskState::Ready || state == TaskState::InProgress && all.is_empty();
    if waits {
        for own in blocks {
            let mut own = waiting(page, "reasons", id, own)?;
            if let Some(Value::Object(own)) = &mut own {
                own.remove("kind");
            }
            all.extend(own);
        }
    }
    Ok((all, can_start))
}

/// 待つ相手と、何を待っているかの文。相手を送れなければ、項目 `name` を伏せる
pub fn waiting(
    page: &mut Page,
    name: &'static str,
    id: TaskId,
    own: Waiting,
) -> Result<Option<Value>, Refusal> {
    let view = page.view;
    Ok(match own {
        Waiting::Dependency(on) | Waiting::NothingToIntegrate(on) => {
            let Some((_, title)) = page.titled(name, on)? else {
                return Ok(None);
            };
            let all = view.dependencies(id)?.into_iter();
            let mut into = all.filter(|own| own.0 == on);
            let into = into.next().ok_or_else(broken)?.1;
            let never = own == Waiting::NothingToIntegrate(on);
            let message = match into {
                None => format!("「{title}」が終わるのを待っている"),
                Some(_) if never => {
                    format!("「{title}」の受け入れた報告に、取り込む成果物がない")
                }
                Some(into) => match page.text(name, Some(into))? {
                    Some(into) => format!("「{title}」が、{into} に入るのを待っている"),
                    None => format!("「{title}」が、取り込まれるのを待っている"),
                },
            };
            let kind = if into.is_some() { "integrated" } else { "done" };
            Some(json!({
                "code": "dependency", "kind": kind, "message": message,
                "ref": reference(on.into(), None),
            }))
        }
        Waiting::Question(on) => page.titled(name, on)?.map(|(_, title)| {
            json!({
                "code": "question", "message": format!("「{title}」の答えを待っている"),
                "ref": reference(on.into(), None),
            })
        }),
        Waiting::External(on) => {
            let mut all = view.waits(id)?.into_iter();
            let own = all.find(|own| own.id == on).ok_or_else(broken)?;
            let message = match page.text(name, own.text)? {
                Some(text) => format!("外部の都合を待っている：{text}"),
                None => "外部の都合を待っている".into(),
            };
            Some(json!({"code": "external", "message": message}))
        }
    })
}

/// 推進する担当の、取り組み中のGoalで、結んだTaskがないか、すべて終わったもの。送れないTaskのことは、あっても
/// なくても、同じに答える
fn goals(
    view: &DbView,
    reader: &Reader,
    who: &Actor,
    trial: &mut Trial,
) -> Result<(Vec<Item>, usize), Refusal> {
    let mut all = Vec::new();
    let mut withheld = 0;
    for own in view.overview(Kind::Goal)? {
        if own.state != State::Goal(GoalState::Active) || own.assignee != Some(who.id) {
            continue;
        }
        let mut tasks: Vec<Ulid> = Vec::new();
        for on in view.below(Node::Goal(GoalId(own.obj.id)))? {
            tasks.extend(match on {
                Node::Task(id) => Some(id.0),
                Node::Goal(_) | Node::Doc(_) => None,
            });
        }
        let mut tasks = view.overview_of(Kind::Task, &tasks)?;
        let open = own.audience.readable(reader);
        if open {
            let inside = reader.within(&own.audience);
            tasks.retain(|own| own.audience.readable(&inside));
        }
        let over = [TaskState::Done, TaskState::Cancelled].map(State::Task);
        if !tasks.iter().all(|own| over.contains(&own.state)) {
            continue;
        }
        if !open {
            withheld += 1;
            continue;
        }
        let mut page = Page::new(view, reader, &own.audience);
        let (object, title) = page
            .titled("title", GoalId(own.obj.id))?
            .ok_or_else(broken)?;
        page.add(&own.audience);
        let now = reference(own.obj, versions(&object).now);
        let first = match tasks.is_empty() {
            true => "まだTaskがない",
            false => "結んだTaskは、すべて終わっている",
        };
        // 確定できる人にだけ示す。ほかの人には、送れない根拠が崩れたことが、文の変わり方から分かる（WMH-17）
        let goal = match &object {
            Object::Goal(goal) => goal,
            _ => return Err(broken()),
        };
        let then = match turn_of(view, who, own.obj, false)? {
            Some(Turn::Achieve) => "条件は、すべて満たした。達成を確定できる",
            // 作業がなければ、評価するより先に、作業を足す
            _ if tasks.is_empty() => "次の手を決める",
            _ => match left(view, reader, goal)? {
                Some(id) if trial.can_assess(view, goal.id, id)? => {
                    "まだ満たしたと言えない条件がある。goal assess で評価するか、次の手を決める"
                }
                _ => "次の手を決める",
            },
        };
        let json = json!({
            "ref": now, "title": title, "rev": head(&object).rev.0,
            "message": format!("{first}。{then}"),
        });
        // 次の手を待ち始めた時
        let last = match tasks.iter().map(|own| own.updated).max() {
            Some(last) => last,
            None => view.turned_at(own.obj)?.ok_or_else(broken)?,
        };
        let item = Item {
            json,
            own: now,
            values: page.values,
        };
        all.push((Reverse((last, own.obj.id)), item));
    }
    all.sort_by_key(|own| own.0);
    Ok((all.into_iter().map(|own| own.1).collect(), withheld))
}
