//! 対象の一覧。どれを、どの順で、どこまで返すかを決め、会話の値を厳しくするものを分ける。

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Value, json};
use wmh_rules::change::State;
use wmh_rules::ids::*;
use wmh_rules::refs::{Kind, Obj, Ref};
use wmh_rules::reject::Reason;
use wmh_rules::rows::Node;
use wmh_rules::{Audience, Conversation, External, Reader, View, caller, readable};
use wmh_store::{DbView, Listed};

use super::page::{Item, broken, merge, open};
use super::{MOST_PAGE, PAGE, deliver};
use crate::call::Call;
use crate::refusal::Refusal;
use crate::reply::{Reply, reference};
use crate::value_file::{ValueFile, ai_json};

/// Actorの一覧。`restricted` は、分けたものがあるときだけ付ける
pub fn actors(call: &Call) -> Result<Reply, Refusal> {
    let mut reply = listing(call, Kind::Actor, &Filter::default(), Order::Made)?;
    if reply.data["restricted"] == json!([]) {
        reply.data = json!({"items": reply.data["items"]});
    }
    Ok(reply)
}

pub fn projects(call: &Call) -> Result<Reply, Refusal> {
    listing(call, Kind::Project, &Filter::default(), Order::Made)
}

pub fn list(call: &Call) -> Result<Reply, Refusal> {
    let kind = call
        .args
        .refs()
        .first()
        .and_then(|own| Kind::from_name(own));
    let kind = kind.ok_or_else(|| Refusal::new("unsupported", "この版では扱えない種類"))?;
    listing(call, kind, &Filter::read(call, kind)?, Order::Updated)
}

/// 並べ方。`--goal` では、見つけた道の順、作った順に並べる
#[derive(Clone, Copy)]
enum Order {
    /// 作った順
    Made,
    /// 更新の新しい順。同じ時刻なら、後に作ったものが先
    Updated,
}

/// どこまでのTaskを、目標に関係するとみなすか
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Depth {
    /// 目標に直接結んだもの
    Direct,
    /// 加えて、その内訳
    Children,
    /// 加えて、必要な子の目標に関係するもの
    Subgoals,
}

/// 見つけた道。複数の道で見つかったら、先のものを示す
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Via {
    Direct,
    Child,
    Subgoal,
}

impl Via {
    fn name(self) -> &'static str {
        match self {
            Self::Direct => "direct",
            Self::Child => "child",
            Self::Subgoal => "subgoal",
        }
    }
}

/// 絞り込み。指定のないものは、絞らない
#[derive(Default)]
struct Filter {
    states: Option<Vec<State>>,
    project: Option<ProjectId>,
    goal: Option<(GoalId, Depth)>,
    assignee: Option<ActorId>,
}

impl Filter {
    fn read(call: &Call, kind: Kind) -> Result<Self, Refusal> {
        let args = &call.args;
        let of = |name, wanted: Kind| {
            args.read(name, |own| match Ref::parse(own)? {
                Ref::Wmh(obj, None, None) if obj.kind == wanted => Some(obj.id),
                _ => None,
            })
        };
        let depth = args.read("depth", |own| {
            Some(match own {
                "direct" => Depth::Direct,
                "children" => Depth::Children,
                "subgoals" => Depth::Subgoals,
                _ => return None,
            })
        })?;
        let goal = of("goal", Kind::Goal)?;
        let own = Self {
            states: args.read("state", |own| {
                let all = own.split(',').map(|own| State::from_name(kind, own));
                all.collect()
            })?,
            project: of("project", Kind::Project)?.map(ProjectId),
            goal: goal.map(|goal| (GoalId(goal), depth.unwrap_or(Depth::Direct))),
            assignee: of("assignee", Kind::Actor)?.map(ActorId),
        };
        let in_projects = matches!(
            kind,
            Kind::Goal | Kind::Question | Kind::Task | Kind::Artifact | Kind::Doc
        );
        let fits = (own.project.is_none() || in_projects)
            && (own.goal.is_none() || kind == Kind::Task)
            && (own.assignee.is_none() || matches!(kind, Kind::Goal | Kind::Task))
            && (depth.is_none() || own.goal.is_some());
        match fits {
            true => Ok(own),
            false => Err(Refusal::invalid("その種類の一覧では使えない絞り込みがある")),
        }
    }

    /// 絞り込みが一つでもあるか
    fn narrows(&self) -> bool {
        self.states.is_some()
            || self.project.is_some()
            || self.goal.is_some()
            || self.assignee.is_some()
    }

    /// 指定した相手があり、読めるか。担当の名前は返さないので、送れるかを確かめない
    fn check(&self, view: &DbView, reader: &Reader) -> Result<(), Refusal> {
        let project = self.project.map(Obj::from);
        let goal = self.goal.map(|own| own.0.into());
        for obj in [project, goal].into_iter().flatten() {
            let object = view.object(obj)?.ok_or(Reason::NotFound)?;
            if !readable(view, &object, reader)? {
                return Err(Reason::Withheld.into());
            }
        }
        if let Some(own) = self.assignee {
            view.object(own.into())?.ok_or(Reason::NotFound)?;
        }
        Ok(())
    }
}

/// 送れないものは、その種類の総数だけを示す（WMH-17）。頁ごとに数えると、並びのどこにあるかが分かるため、
/// 上限と続きの位置に依らない数にする。絞り込みを変えて数えれば、送れないものの状態、担当、Project、目標が
/// 分かるので、絞り込みがあれば、0件でも数を示さない
fn listing(call: &Call, kind: Kind, filter: &Filter, order: Order) -> Result<Reply, Refusal> {
    let paging = Paging::read(call)?;
    let (given, file, store) = (call.given()?, ValueFile::read(), call.store()?);
    let mut reply = Reply::new(Value::Null);
    let (reader, items) = store.read(|view| {
        let reader = caller(view, &given)?.reader;
        filter.check(view, &reader)?;
        reply.untold = filter.narrows();
        let mut all = view.overview(kind)?;
        let via = match filter.goal {
            Some((goal, depth)) => Some(related(view, &reader, goal, depth, &all)?),
            None => None,
        };
        let via = |own: &Listed| via.as_ref().map(|all| all.get(&own.obj.id).copied());
        all.retain(|own| via(own) != Some(None));
        let project = filter.project;
        let project = project.map(|own| view.overview_in(own, kind)).transpose()?;
        let project: Option<BTreeSet<Ulid>> = project.map(|own| own.into_iter().collect());
        let fits = |own: &Listed| {
            let states = filter.states.as_ref();
            states.is_none_or(|all| all.contains(&own.state))
                && project.as_ref().is_none_or(|all| all.contains(&own.obj.id))
                && (filter.assignee.is_none() || own.assignee == filter.assignee)
        };

        let (mut all, closed): (Vec<_>, Vec<_>) = all
            .into_iter()
            .partition(|own| own.audience.readable(&reader));
        reply.withheld = closed.len();
        // 読み出しは、作った順
        match order {
            _ if filter.goal.is_some() => all.sort_by_key(|own| via(own)),
            Order::Made => {}
            Order::Updated => all.sort_by_key(|own| Reverse((own.updated, own.obj.id))),
        }
        // 前に返した後に絞り込みから外れたものも、位置として使えるように、絞る前に見る
        let place = |own: &Listed| own.obj.id.to_string();
        paging.skip(&mut all, place)?;
        all.retain(fits);
        paging.cut(&mut all, place, &mut reply);

        let mut items = Vec::new();
        for own in &all {
            let asked = Ref::Wmh(own.obj, None, None);
            let mut item = open(view, &reader, &reference(own.obj, None), &asked, false)?;
            if item.values.is_empty() {
                return Err(broken());
            }
            if let Some(Some(via)) = via(own) {
                merge(&mut item.json, json!({"via": via.name()}));
            }
            items.push(item);
        }
        Ok::<_, Refusal>((reader, items))
    })?;
    Ok(paging.deliver(reply, items, &reader, &file))
}

/// どこから、何件返すか。一覧、検索、使っている所、任せた権利で使う
pub struct Paging {
    limit: usize,
    /// 前の返事の `next`
    after: Option<String>,
    /// 制限のあるものも、分けずに返すか
    shows_all: bool,
}

impl Paging {
    pub fn read(call: &Call) -> Result<Self, Refusal> {
        Ok(Self {
            limit: limit(call)?,
            after: call.args.value("after").map(Into::into),
            shows_all: call.args.value("show_restricted") == Some("yes"),
        })
    }

    pub fn after(&self) -> Option<&str> {
        self.after.as_deref()
    }

    /// 続きの位置に使えないもの。送れないものと、ないものを、同じ文で断る
    pub fn unknown() -> Refusal {
        Refusal::invalid("続きの位置が分からない。初めから読み直す")
    }

    /// 続きの位置までを除く。`all` には、送れるものだけを、返す順に渡す。送れないものの位置も、ないものと
    /// 同じに断るため（WMH-17）
    pub fn skip<T>(&self, all: &mut Vec<T>, place: impl Fn(&T) -> String) -> Result<(), Refusal> {
        if let Some(after) = &self.after {
            let at = all.iter().position(|own| place(own) == *after);
            all.drain(..=at.ok_or_else(Self::unknown)?);
        }
        Ok(())
    }

    /// 上限までに切り、残りの件数と、続きの位置を示す
    pub fn cut<T>(&self, all: &mut Vec<T>, place: impl Fn(&T) -> String, reply: &mut Reply) {
        reply.limited = all.len().saturating_sub(self.limit);
        all.truncate(self.limit);
        let last = all.last().filter(|_| reply.limited > 0);
        reply.next = last.map(place);
    }

    /// 会話の値を厳しくするものを分け、残りを渡す
    pub fn deliver(
        &self,
        mut reply: Reply,
        items: Vec<Item>,
        reader: &Reader,
        file: &ValueFile,
    ) -> Reply {
        let (items, apart) = match self.shows_all {
            true => (items, Vec::new()),
            false => set_apart(items, reader, &file.conversation),
        };
        let (items, warnings) = deliver(items, reader, file);
        reply.data = json!({"items": items, "restricted": apart});
        reply.warnings = warnings;
        reply
    }
}

/// 一度に返す件数
pub fn limit(call: &Call) -> Result<usize, Refusal> {
    let limit = call.args.read("limit", |own| {
        own.parse().ok().filter(|own| (1..=MOST_PAGE).contains(own))
    })?;
    Ok(limit.unwrap_or(PAGE))
}

/// 返すと、会話の今の値より厳しくなるものを、参照と値だけにして分ける（WMH-39）。値は、返す中身の
/// すべてを合わせたもの。渡すのは、読む相手に送れるものだけにする
fn set_apart(
    items: Vec<Item>,
    reader: &Reader,
    conversation: &Conversation,
) -> (Vec<Item>, Vec<Value>) {
    let mut apart = Vec::new();
    let mut kept = Vec::new();
    for item in items {
        let values = item.values.iter().map(|ai| Audience {
            ai: ai.clone(),
            external: External::Public,
        });
        match values.reduce(|a, b| a.strictest(&b)) {
            Some(own) if own.set_apart(reader, conversation) => {
                apart.push(json!({"ref": item.own, "ai": ai_json(&own.ai)}));
            }
            _ => kept.push(item),
        }
    }
    (kept, apart)
}

/// 目標に関係するTaskと、見つけた道。読む相手に送れない対象の先は、たどらない（WMH-17）
fn related(
    view: &DbView,
    reader: &Reader,
    goal: GoalId,
    depth: Depth,
    tasks: &[Listed],
) -> Result<BTreeMap<Ulid, Via>, Refusal> {
    let open = tasks.iter().filter(|own| own.audience.readable(reader));
    let open: BTreeSet<Ulid> = open.map(|own| own.obj.id).collect();
    let mut children: BTreeMap<Ulid, Vec<Ulid>> = BTreeMap::new();
    for own in tasks {
        if let Some(parent) = own.parent.filter(|own| open.contains(&own.0)) {
            children.entry(parent.0).or_default().push(own.obj.id);
        }
    }
    let mut found: BTreeMap<Ulid, Via> = BTreeMap::new();
    let mut add = |id: Ulid, via: Via| {
        let own = found.entry(id).or_insert(via);
        *own = via.min(*own);
    };
    let (mut goals, mut seen) = (vec![goal], BTreeSet::from([goal]));
    while let Some(at) = goals.pop() {
        let (direct, below) = match at == goal {
            true => (Via::Direct, Via::Child),
            false => (Via::Subgoal, Via::Subgoal),
        };
        let mut under = Vec::new();
        for node in view.below(Node::Goal(at))? {
            match node {
                Node::Task(id) => {
                    add(id.0, direct);
                    under.push(id.0);
                }
                Node::Goal(id) if depth == Depth::Subgoals && seen.insert(id) => {
                    let object = view.object(id.into())?.ok_or_else(broken)?;
                    if readable(view, &object, reader)? {
                        goals.push(id);
                    }
                }
                Node::Goal(_) | Node::Doc(_) => {}
            }
        }
        if depth == Depth::Direct {
            continue;
        }
        // 内訳の内訳も含む。Taskの親は、輪にならない
        while let Some(id) = under.pop() {
            for child in children.get(&id).into_iter().flatten() {
                add(*child, below);
                under.push(*child);
            }
        }
    }
    Ok(found)
}
