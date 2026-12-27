//! 代理の記録を、判断した本人が確かめる（WMH-3、18、21、22、25）。

use alloc::collections::{BTreeMap, BTreeSet};

use super::{parts::is_over, runs::NOT_JUDGED, tasks::definition, *};
use crate::{
    names::names,
    rights::reach,
    shown::text_value,
    view::{Turned, goal_definition, question, task},
};

names! {
    ReviewAction {
        /// 自分の判断として認める。
        Confirm = "confirm",
        /// 認めない。まだ有効な判断なら、取り消す。
        Cancel = "cancel",
    }
}

/// 確かめる記録の一つ。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReviewItem {
    pub record: ProxyId,
    pub action: ReviewAction,
    /// まだ有効な判断を取り消すときは、必ず要る。
    pub reason: Option<String>,
}

/// `review`。一つでも通らなければ、全体を断る。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProxyReview {
    pub items: Vec<ReviewItem>,
}

/// まだ有効な判断と、取り消すもの。
enum Standing {
    /// 依頼。TaskかGoalを中止する。
    Request,
    /// 中止。TaskかGoalを元に戻す。
    Cancelled,
    Accepted(Acceptance),
    Achieved,
    Concluded(Conclusion),
    Handed(Handed),
}

/// 確かめた後に行うこと。
struct Planned<'a> {
    item: &'a ReviewItem,
    proxy: Proxy,
    /// 取り消すなら、まだ有効な判断。
    undo: Option<Standing>,
}

/// まだ確かめていない代理の記録。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Unreviewed {
    /// 残した順。`own_result` は、実行した本人、報告を記録した人、本人が任せた相手のどれかが、その結果の受入を
    /// 記録したこと。
    pub shown: Vec<Proxy>,
    /// 対象を、読む相手に送れないものの数。
    pub withheld: usize,
}

/// `judge` が確かめる番の、代理の記録。対象を送れないものは、数だけを示す（WMH-17、25）。
pub fn unreviewed<V: View>(
    view: &V,
    reader: &Reader,
    judge: ActorId,
) -> Result<Unreviewed, Stop<V::Error>> {
    let mut all = Unreviewed::default();
    for own in view.unreviewed(judge)? {
        let object = find(view, own.obj)?.ok_or(Stop::Broken("代理の記録の対象がない"))?;
        match readable(view, &object, reader)? {
            true => all.shown.push(own),
            false => all.withheld += 1,
        }
    }
    Ok(all)
}

/// 状態を変えずに「認めない」と印を付けた判断を、直す操作。もう今の状態でないだけの判断、後の判断で
/// 置き換わった判断、直す操作のない変更（依頼者を決めた、内容の元を足した）には、ない。
///
/// 終わった対象では、先に元へ戻す操作を示す。`reader` に送れない結び付きは、今あるかを見ずに示す。送れない
/// 相手のことが、答えに表れるのを防ぐ（WMH-17）。
pub fn remedy<V: View>(
    view: &V,
    reader: &Reader,
    own: &Proxy,
) -> Result<Option<&'static str>, Stop<V::Error>> {
    let object = find(view, own.obj)?.ok_or(Stop::Broken("代理の記録の対象がない"))?;
    let reopen = reopening(&object);
    let unless_over = |then| Some(reopen.unwrap_or(then));
    let later = view.since(own.obj, own.act.op)?;
    // 後で、その状態に移ったか
    let turned = |wanted: &dyn Fn(State) -> bool| {
        let states = later.iter().filter_map(|own| match own.to {
            Some(Value::State(state)) => Some(state),
            _ => None,
        });
        states.into_iter().any(wanted)
    };
    Ok(match (own.decision, &object) {
        (Decision::Audience, _) => {
            let events = view.told(own.obj, own.act.op)?;
            let mut shut = events
                .iter()
                .filter(|own| own.kind == EventKind::Visibility);
            // 結んだ相手だけが変わったなら、履歴はその相手に残る
            let stays = shut.clone().next().is_none() || shut.any(|own| !is_loosened(own, &later));
            stays.then_some("visibility")
        }
        (Decision::Return | Decision::Correct, Object::Task(own)) => {
            // 報告し直した後のことは、後の判断による
            let over =
                turned(&|to| matches!(to, State::Task(TaskState::InReview | TaskState::Done)));
            (own.now.state == TaskState::InProgress && !over).then_some("run report")
        }
        (Decision::Assess, Object::Goal(goal)) => {
            let mut now = criteria_standing(view, goal.id)?.into_iter();
            // 評価し直したか、条件が変わったか、なくなっていれば、もう使っていない
            let used = now.any(|now| now.assessment.map(|now| now.id.0) == own.record);
            used.then(|| reopen.unwrap_or("goal assess"))
        }
        (Decision::Answer, Object::Question(question)) => {
            let all = view.answers(question.id)?;
            let at = all.iter().position(|one| Some(one.id.0) == own.record);
            let at = at.ok_or(Stop::Broken("代理の答えがない"))?;
            let old = &all[at];
            // 同じ人が答え直したか、問いが次の版になっていれば、もう使っていない
            let again = |one: &Answer| {
                let same = (one.version, one.act.decided_by) == (old.version, old.act.decided_by);
                same && (one.kind == old.kind || old.kind == AnswerKind::Counter)
            };
            let used = question.now.version.now == Some(old.version);
            let used = used && !all[at + 1..].iter().any(again);
            used.then(|| reopen.unwrap_or("question answer"))
        }
        (Decision::Defer, Object::Question(own)) => {
            let used = own.now.state == QuestionState::Deferred && !turned(&|_| true);
            used.then_some("question reopen")
        }
        (Decision::Withdraw, Object::Question(own)) => {
            let used = own.now.state == QuestionState::Withdrawn && !turned(&|_| true);
            used.then_some("question reopen")
        }
        (Decision::Revoke, _) => (!is_given_again(view, own)?).then_some("grant give"),
        // 戻した後に、また終わったか保留になったなら、戻したことは残っていない
        (Decision::Reopen, _) if turned(&is_settled) => None,
        // 終わった後に、戻したのなら、後の判断で続いている
        (Decision::Register, _) if later.iter().any(is_reopened) => None,
        (Decision::Register | Decision::Reopen, object) => match object {
            Object::Goal(own) if own.now.state == GoalState::Abandoned => None,
            Object::Task(own) if own.now.state == TaskState::Cancelled => None,
            Object::Question(own) if own.now.state == QuestionState::Withdrawn => None,
            Object::Goal(_) => unless_over("goal abandon"),
            Object::Task(_) => unless_over("task cancel"),
            Object::Question(_) => unless_over("question withdraw"),
            _ => editing(own.obj.kind),
        },
        (Decision::Edit | Decision::Assign, _) => {
            let events = view.told(own.obj, own.act.op)?;
            match retied(view, reader, own.obj, &events)? {
                Some((_, false)) => None,
                Some((then @ ("link add" | "link remove"), _)) => Some(then),
                Some((then, true)) => unless_over(then),
                None => reworked(view, reader, &object, &events, &later, reopen)?,
            }
        }
        _ => None,
    })
}

/// 終わったか、保留の状態。
fn is_settled(state: State) -> bool {
    matches!(
        state,
        State::Goal(GoalState::Achieved | GoalState::Abandoned)
            | State::Task(TaskState::Done | TaskState::Cancelled)
            | State::Question(
                QuestionState::Resolved | QuestionState::Withdrawn | QuestionState::Deferred
            )
    )
}

/// 終わったか保留の対象を、戻した履歴か。
fn is_reopened(own: &Event) -> bool {
    match (&own.from, &own.to) {
        (Some(Value::State(from)), Some(Value::State(to))) => is_settled(*from) && !is_settled(*to),
        _ => false,
    }
}

/// 終わった対象を、元へ戻す操作。終わっていなければ、ない。
fn reopening(object: &Object) -> Option<&'static str> {
    match object {
        Object::Task(own) => match own.now.state {
            TaskState::Done => Some("task correct"),
            TaskState::Cancelled => Some("task reopen"),
            _ => None,
        },
        Object::Question(own) => {
            let over = matches!(
                own.now.state,
                QuestionState::Resolved | QuestionState::Withdrawn
            );
            over.then_some("question reopen")
        }
        own => is_over(own).then_some("goal reopen"),
    }
}

/// 対象そのものを直す操作。
fn editing(kind: Kind) -> Option<&'static str> {
    Some(match kind {
        Kind::Project => "project edit",
        Kind::Actor => "actor edit",
        Kind::Goal => "goal edit",
        Kind::Question => "question edit",
        Kind::Task => "task edit",
        Kind::Doc => "doc revise",
        Kind::Run | Kind::Report | Kind::Artifact => return None,
    })
}

/// 足すか外す専用の操作が残した履歴なら、逆にする操作と、まだ逆にする必要があるか。もう逆にしてあれば、ない。
fn retied<V: View>(
    view: &V,
    reader: &Reader,
    obj: Obj,
    events: &[Event],
) -> Result<Option<(&'static str, bool)>, Stop<V::Error>> {
    let mut links = events.iter().filter(|own| own.kind == EventKind::Link);
    let own = links.find_map(|own| match own.field {
        Some(field @ (Field::Reference | Field::Dependency | Field::Wait)) => Some((field, own)),
        _ => None,
    });
    let Some((field, own)) = own else {
        return Ok(None);
    };
    // 足したなら `to`、外したなら `from` に、相手がある
    let added = own.to.is_some();
    let Some(what) = own.to.as_ref().or(own.from.as_ref()) else {
        // 相手も文章もない待つ理由は、どれのことか分からない
        return Ok(Some(("task wait", true)));
    };
    let task = TaskId(obj.id);
    let (then, is_now) = match (field, what) {
        (Field::Reference, Value::Record(id)) => {
            let then = if added { "link remove" } else { "link add" };
            (then, is_tied(view, reader, obj, RefId(*id))?)
        }
        (Field::Dependency, Value::Obj(on)) => {
            let known = view.dependencies(task)?;
            let is = known.iter().any(|(own, _)| Obj::from(*own) == *on);
            ("task depend", sees(view, reader, *on)?.then_some(is))
        }
        (Field::Wait, Value::Obj(on)) => {
            let known = view.waits(task)?;
            let is = known.iter().any(|own| own.on.map(Obj::from) == Some(*on));
            ("task wait", sees(view, reader, *on)?.then_some(is))
        }
        (Field::Wait, Value::Text(id)) => ("task wait", is_waiting(view, reader, task, *id)?),
        _ => return Err(Stop::Broken("結び付きの履歴が、相手に合わない")),
    };
    Ok(Some((then, is_now.is_none_or(|is| is == added))))
}

fn sees<V: View>(view: &V, reader: &Reader, obj: Obj) -> Result<bool, Stop<V::Error>> {
    let object = find(view, obj)?.ok_or(Stop::Broken("結び付きの相手がない"))?;
    readable(view, &object, reader)
}

/// 参照の中の文字を、すべて送れるなら、それを順に返す。
fn words<V: View>(
    view: &V,
    reader: &Reader,
    to: &Ref<TextId>,
) -> Result<Option<Vec<TextId>>, Stop<V::Error>> {
    let mut texts = Vec::new();
    let _ = to.clone().map(|id| texts.push(id));
    for id in &texts {
        if !text_value(view, *id)?.readable(reader) {
            return Ok(None);
        }
    }
    Ok(Some(texts))
}

/// その参照と、同じ相手の同じ所に、同じ結び方で結んだものが、今あるか。送れないものを含めば `None`。
fn is_tied<V: View>(
    view: &V,
    reader: &Reader,
    obj: Obj,
    id: RefId,
) -> Result<Option<bool>, Stop<V::Error>> {
    // 足した参照そのものが残っていれば、中身を比べるまでもない
    let Some((role, old)) = view.removed(id)? else {
        return Ok(Some(true));
    };
    if let Ref::Wmh(to, ..) = old
        && !sees(view, reader, to)?
    {
        return Ok(None);
    }
    let Some(texts) = words(view, reader, &old)? else {
        return Ok(None);
    };
    let shape = |own: &Ref<TextId>| own.clone().map(|_| ());
    for id in view.related(obj, role)? {
        let to = view.reference(id)?.ok_or(Stop::Broken("参照がない"))?;
        // 送れないものとは比べない。`link add` も、あることを問わずに足せる
        if shape(&to) != shape(&old) {
            continue;
        }
        let Some(own) = words(view, reader, &to)? else {
            continue;
        };
        let mut same = own.len() == texts.len();
        for (one, other) in own.iter().zip(&texts) {
            same = same && view.same_words(*one, *other)?;
        }
        if same {
            return Ok(Some(true));
        }
    }
    Ok(Some(false))
}

/// 同じ文章の、外部の都合を、今も待っているか。送れない文章なら `None`。
fn is_waiting<V: View>(
    view: &V,
    reader: &Reader,
    task: TaskId,
    id: TextId,
) -> Result<Option<bool>, Stop<V::Error>> {
    if !text_value(view, id)?.readable(reader) {
        return Ok(None);
    }
    for own in view.waits(task)? {
        if let (None, Some(text)) = (own.on, own.text)
            && text_value(view, text)?.readable(reader)
            && view.same_words(text, id)?
        {
            return Ok(Some(true));
        }
    }
    Ok(Some(false))
}

/// 取り消した権利か許可と同じものを、もう渡し直してあるか。
fn is_given_again<V: View>(view: &V, own: &Proxy) -> Result<bool, Stop<V::Error>> {
    let handed = match own.record {
        Some(id) => view.handed(id)?,
        None => None,
    };
    let (handed, _) = handed.ok_or(Stop::Broken("取り消した権利がない"))?;
    Ok(match handed {
        Handed::Grant(old) => view.grants(old.on)?.iter().any(|now| {
            let same = (now.right, now.to) == (old.right, old.to);
            same && now.on_behalf_of == old.on_behalf_of
        }),
        Handed::Permit(old) => view.permits(old.task)?.iter().any(|now| now.to == old.to),
    })
}

// ---- 後の判断で置き換わったか ----

/// 公開範囲を変えた分を、後の操作が、すべて変え直したか。変えたのがほかのプロバイダなら、数えない。
fn is_loosened(own: &Event, later: &[Event]) -> bool {
    let pair = |own: &Event| match (&own.from, &own.to) {
        (Some(Value::Audience(from)), Some(Value::Audience(to))) => {
            Some((from.clone(), to.clone()))
        }
        _ => None,
    };
    let Some((from, to)) = pair(own) else {
        return false;
    };
    let mut left = from.changed(&to);
    for own in later.iter().filter_map(pair) {
        let again = own.0.changed(&own.1);
        left.retain(|part| !again.contains(part));
    }
    left.is_empty()
}

/// 定義の項目の、一つずつの中身。比べるのは、文章や参照のIDで、書き直せば変わる。
struct Part {
    field: Field,
    rows: Vec<(Ulid, Ulid)>,
    /// 中身が参照か。送れない相手を含むことがある。
    refs: bool,
}

/// 定義の、すべての項目。`version` がなければ、今のもの。文書では本文だけ。
fn parts<V: View>(
    view: &V,
    object: &Object,
    version: Option<Ver>,
) -> Result<Vec<Part>, Stop<V::Error>> {
    const NONE: Ulid = Ulid::from_bits(0);
    let part = |field, rows| Part {
        field,
        rows,
        refs: false,
    };
    let text =
        |field, id: Option<TextId>| part(field, id.map(|id| (id.0, NONE)).into_iter().collect());
    let refs = |ids: &[RefId]| Part {
        field: Field::Reference,
        rows: ids.iter().map(|id| (id.0, NONE)).collect(),
        refs: true,
    };
    let lost = || Stop::Broken("定義がない");
    Ok(match object {
        Object::Task(own) => {
            let def = match version {
                Some(version) => view.task_def(own.id, version)?.ok_or_else(lost)?,
                None => definition(view, own)?,
            };
            let rows = def.conditions.iter().map(|own| (own.0.0, own.1.0));
            Vec::from([
                text(Field::Purpose, def.purpose),
                text(Field::Scope, def.scope),
                text(Field::OutOfScope, def.out_of_scope),
                text(Field::IntegrateInto, def.integrate_into),
                part(Field::Condition, rows.collect()),
                refs(&def.inputs),
            ])
        }
        Object::Goal(own) => {
            let def = match version {
                Some(version) => view.goal_def(own.id, version)?.ok_or_else(lost)?,
                None => goal_definition(view, own)?,
            };
            let rows = def.criteria.iter();
            let rows = rows.map(|own| (own.0.0, Ulid::from_bits(own.1.into())));
            Vec::from([
                text(Field::Outcome, def.outcome),
                text(Field::Scope, def.scope),
                text(Field::OutOfScope, def.out_of_scope),
                part(Field::Criterion, rows.collect()),
            ])
        }
        Object::Question(own) => {
            let at = version.or(own.now.version.now).ok_or_else(lost)?;
            let def = view.question_def(own.id, at)?.ok_or_else(lost)?;
            let rows = def.options.iter();
            let rows = rows.map(|own| (own.label.0, own.text.map_or(NONE, |text| text.0)));
            let chosen = def.recommended.map(|no| (Ulid::from_bits(no.into()), NONE));
            Vec::from([
                text(Field::QuestionText, Some(def.text)),
                part(Field::OptionLabel, rows.collect()),
                part(Field::RecommendedReason, chosen.into_iter().collect()),
                text(Field::RecommendedReason, def.recommended_reason),
                refs(&def.targets),
            ])
        }
        Object::Doc(own) => {
            let at = version.or(own.now.version.now).ok_or_else(lost)?;
            Vec::from([text(Field::Body, view.doc_body(own.id, at)?)])
        }
        _ => Vec::new(),
    })
}

/// 直した対象の履歴の一つが、後の操作で置き換わったか。
fn is_replaced<V: View>(
    view: &V,
    reader: &Reader,
    object: &Object,
    own: &Event,
    later: &[Event],
) -> Result<bool, Stop<V::Error>> {
    let version = |own: &Option<Value>| match own {
        Some(Value::Version(version)) => Some(*version),
        _ => None,
    };
    let again = |kinds: &[EventKind]| later.iter().any(|now| kinds.contains(&now.kind));
    Ok(match own.kind {
        // 版になる前の定義と、題、要点は、項目ごとに残る
        EventKind::Edited => {
            let same = |now: &Event| (now.kind, now.field) == (own.kind, own.field);
            if later.iter().any(same) {
                return Ok(true);
            }
            // 版になってからは、版どうしを比べる
            let mut fixed = later.iter().filter(|now| now.kind == EventKind::Version);
            let Some(fixed) = fixed.find_map(|now| version(&now.to)) else {
                return Ok(false);
            };
            let was = parts(view, object, Some(fixed))?;
            let now = parts(view, object, None)?;
            let mut pairs = was
                .iter()
                .zip(&now)
                .filter(|(was, _)| Some(was.field) == own.field);
            let Some((was, now)) = pairs.next() else {
                return Ok(false);
            };
            was.rows != now.rows && all_seen(view, reader, &[was, now])?
        }
        EventKind::Version => {
            let Some(to) = version(&own.to) else {
                return Ok(false);
            };
            let was = match version(&own.from) {
                Some(from) => parts(view, object, Some(from))?,
                None => return Ok(false),
            };
            let (set, now) = (parts(view, object, Some(to))?, parts(view, object, None)?);
            for ((was, set), now) in was.iter().zip(&set).zip(&now) {
                if was.rows == set.rows {
                    continue;
                }
                let mut added = set
                    .rows
                    .iter()
                    .filter(|own| !was.rows.contains(own))
                    .peekable();
                // 足したものが一つでも残っているか。外しただけなら、後で変わっていないか
                let stays = match added.peek() {
                    Some(_) => added.any(|own| now.rows.contains(own)),
                    None => set.rows == now.rows,
                };
                if stays || !all_seen(view, reader, &[was, set, now])? {
                    return Ok(false);
                }
            }
            true
        }
        EventKind::Assignment | EventKind::Rights => again(&[own.kind]),
        EventKind::State | EventKind::Replaced => again(&[EventKind::State, EventKind::Replaced]),
        // 親、目標、Project、問いを結ぶ対象。足したものを外したか、外したものを足したか
        EventKind::Link => {
            let (added, what) = match (&own.from, &own.to) {
                (_, Some(Value::Obj(to))) => (true, *to),
                (Some(Value::Obj(from)), None) => (false, *from),
                _ => return Ok(false),
            };
            let back = later.iter().filter(|own| own.kind == EventKind::Link);
            let mut back = back.map(|own| if added { &own.from } else { &own.to });
            back.any(|own| *own == Some(Value::Obj(what))) && sees(view, reader, what)?
        }
        EventKind::Visibility => is_loosened(own, later),
        _ => false,
    })
}

/// 項目が参照なら、そのすべてを送れるか。送れないものがあれば、置き換わったかを答えに表さない（WMH-17）。
fn all_seen<V: View>(view: &V, reader: &Reader, all: &[&Part]) -> Result<bool, Stop<V::Error>> {
    for (id, _) in all.iter().filter(|own| own.refs).flat_map(|own| &own.rows) {
        let to = view.reference(RefId(*id))?;
        let to = to.ok_or(Stop::Broken("参照がない"))?;
        if words(view, reader, &to)?.is_none() {
            return Ok(false);
        }
        if let Ref::Wmh(obj, ..) = to
            && !sees(view, reader, obj)?
        {
            return Ok(false);
        }
    }
    Ok(true)
}

/// 対象を直した操作を、直し返す操作。後の操作で置き換わった項目は、もう直さなくてよい。
fn reworked<V: View>(
    view: &V,
    reader: &Reader,
    object: &Object,
    events: &[Event],
    later: &[Event],
    reopen: Option<&'static str>,
) -> Result<Option<&'static str>, Stop<V::Error>> {
    let kind = object.obj().kind;
    if events.is_empty() {
        return Ok(editing(kind));
    }
    // 依頼者は一度だけ決まり、内容の元は外せない。それに伴って厳しくなった値だけは、緩められる
    let stays = |own: &Event| match own.kind {
        EventKind::Visibility => true,
        EventKind::Rights => matches!(own.to, Some(Value::Obj(_))),
        EventKind::Link => own.field == Some(Field::DerivedFrom),
        _ => false,
    };
    let (mut narrowed, mut left) = (false, Vec::new());
    for own in events {
        if is_replaced(view, reader, object, own, later)? {
            continue;
        }
        match stays(own) {
            true => narrowed |= own.kind == EventKind::Visibility,
            false => left.push(own),
        }
    }
    if left.is_empty() {
        return Ok(narrowed.then_some("visibility"));
    }
    // 終わった後も直せるのは、題、要点、結び付きだけ
    let settled = |own: &&Event| match own.kind {
        EventKind::Version | EventKind::Assignment => true,
        EventKind::Edited => !matches!(own.field, Some(Field::Title | Field::Summary)),
        _ => false,
    };
    Ok(match reopen.filter(|_| left.iter().any(settled)) {
        Some(reopen) => Some(reopen),
        None => editing(kind),
    })
}

impl ProxyReview {
    pub(super) fn check<E>(&self) -> Result<(), Stop<E>> {
        let records: BTreeSet<ProxyId> = self.items.iter().map(|own| own.record).collect();
        match (self.items.is_empty(), records.len() == self.items.len()) {
            (true, _) => Err(Reason::Missing(Input::Items).stop()),
            (_, false) => Err(Reason::Unfit(Input::Items).stop()),
            _ => Ok(()),
        }
    }
}

impl<V: View> Desk<'_, V> {
    pub(super) fn review(&mut self, review: &ProxyReview) -> Done<V> {
        // 渡した順で結果も断る理由も変わらないように、記録IDの順に見る
        let items: BTreeMap<ProxyId, &ReviewItem> =
            review.items.iter().map(|own| (own.record, own)).collect();
        let mut all = BTreeMap::new();
        for (id, item) in items {
            all.insert(id, self.reviewable(item)?);
        }
        // 対象は、渡した順に返す
        let mut targets: Vec<Obj> = Vec::new();
        for own in review.items.iter().filter_map(|own| all.get(&own.record)) {
            if !targets.contains(&own.proxy.obj) {
                targets.push(own.proxy.obj);
            }
        }
        let first = all.first_key_value();
        let (_, first) = first.ok_or(Stop::Broken("確かめる記録がない"))?;
        self.open(first.proxy.obj)?;
        for own in self.top_first(all)? {
            let about = |stop| match stop {
                // どの記録で断ったかを、先頭に示す
                Stop::Reject(mut reject) if review.items.len() > 1 => {
                    reject.refs.insert(0, (own.proxy.obj, None));
                    Stop::Reject(reject)
                }
                stop => stop,
            };
            self.close_review(&own).map_err(about)?;
        }
        // 同じ相手を二度知らせない
        let mut told: Vec<Warning> = Vec::new();
        for warning in core::mem::take(&mut self.warnings) {
            if !told.contains(&warning) {
                told.push(warning);
            }
        }
        self.warnings = told;
        Ok((targets, NOT_JUDGED))
    }

    /// 確かめてよい記録か。判断したとされた本人だけが、一度だけ確かめる（WMH-25）。
    fn reviewable<'i>(&self, item: &'i ReviewItem) -> Result<Planned<'i>, Stop<V::Error>> {
        let found = self.now.proxy(item.record)?;
        let (proxy, result) = found.ok_or_else(|| Reason::NotFound.stop())?;
        if proxy.id != item.record {
            return Err(Stop::Broken("違う代理の記録が返った"));
        }
        let about = || Vec::from([(proxy.obj, None)]);
        self.seen(proxy.obj, about)?;
        self.needs_person(InPerson::Act)?;
        if proxy.act.decided_by != self.judge.id {
            return Err(Reason::NotJudge.about(about()));
        }
        if result.is_some() {
            return Err(Reason::AlreadyReviewed.about(about()));
        }
        let undo = match item.action {
            ReviewAction::Confirm => None,
            ReviewAction::Cancel => self.standing(&proxy)?,
        };
        let says = item
            .reason
            .as_ref()
            .is_some_and(|text| !text.trim().is_empty());
        match undo.is_some() && !says {
            true => Err(Reason::Missing(Input::Reason).about(about())),
            false => Ok(Planned { item, proxy, undo }),
        }
    }

    /// その判断が、まだ有効か。有効なら、取り消すもの。ほかの種類の判断は、取り消さずに直してもらう。
    ///
    /// - 受入、達成、確定、権利、許可：その行が、今も生きている
    /// - 依頼：最後にTaskを依頼できる状態に、Goalを取り組み中にしたのがこの操作で、その後に中止しておらず、
    ///   まだ終わっていない
    /// - 中止：最後に中止したのがこの操作で、今も中止のまま
    fn standing(&self, proxy: &Proxy) -> Result<Option<Standing>, Stop<V::Error>> {
        let is = |id: Ulid| proxy.record == Some(id);
        Ok(match (proxy.decision, proxy.obj.kind) {
            (Decision::Accept, Kind::Task) => {
                let live = self.now.accepted(TaskId(proxy.obj.id))?;
                live.filter(|own| is(own.id.0)).map(Standing::Accepted)
            }
            (Decision::Achieve, Kind::Goal) => {
                let live = self.now.achievement(GoalId(proxy.obj.id))?;
                live.filter(|own| is(own.0)).map(|_| Standing::Achieved)
            }
            (Decision::Conclude, Kind::Question) => {
                let own = question(&self.now, QuestionId(proxy.obj.id))?;
                let own = own.filter(|own| own.now.state == QuestionState::Resolved);
                let live = match own.and_then(|own| Some((own.id, own.now.version.now?))) {
                    Some((id, version)) => self.now.conclusion(id, version)?,
                    None => None,
                };
                live.filter(|own| is(own.id.0)).map(Standing::Concluded)
            }
            (Decision::Grant | Decision::Permit, _) => {
                let handed = match proxy.record {
                    Some(id) => self.now.handed(id)?,
                    None => None,
                };
                let live = handed.filter(|(own, live)| *live && is(own.id()));
                live.map(|(own, _)| Standing::Handed(own))
            }
            (Decision::Ready | Decision::Cancel, Kind::Task | Kind::Goal) => {
                self.stands_since(proxy)?
            }
            _ => None,
        })
    }

    /// 依頼か中止が、履歴の上で、まだ有効か。
    fn stands_since(&self, proxy: &Proxy) -> Result<Option<Standing>, Stop<V::Error>> {
        let turns = self.now.turns(proxy.obj)?;
        let by = |at: Option<usize>| at.is_some_and(|at| turns[at].op == proxy.act.op);
        let ended = turns.iter().rposition(|own| is_cancelled(own.to));
        let asked = turns.iter().rposition(is_request);
        let object = find(&self.now, proxy.obj)?.ok_or(Stop::Broken("代理の記録の対象がない"))?;
        let now = object.item(false).state;
        let is_request = proxy.decision == Decision::Ready;
        Ok(match is_request {
            false => (is_cancelled(now) && by(ended)).then_some(Standing::Cancelled),
            true => {
                let begun = !matches!(
                    now,
                    State::Task(TaskState::Draft) | State::Goal(GoalState::Candidate)
                );
                let stands = begun && !is_over(&object) && by(asked) && ended < asked;
                stands.then_some(Standing::Request)
            }
        })
    }

    /// 確かめた結果を残す。取り消すなら、先に取り消し、同じ理由を付ける。
    fn close_review(&mut self, own: &Planned) -> Result<(), Stop<V::Error>> {
        let (obj, given) = (own.proxy.obj, own.item.reason.as_ref());
        let reason = match &own.undo {
            None => self.write_reason(obj, given)?,
            Some(standing) => {
                let reason = given.ok_or(Stop::Broken("取り消す理由がない"))?;
                self.undo(obj, standing, reason)?
            }
        };
        let result = match own.item.action {
            ReviewAction::Confirm => Reviewed::Confirmed,
            ReviewAction::Cancel => Reviewed::Rejected,
        };
        self.now.push(Change::End(End::Proxy {
            id: own.proxy.id,
            result,
            reason,
            act: self.act,
        }))?;
        self.touch(obj)
    }

    /// 判断を取り消し、書いた理由を返す。もとの操作と同じ条件に従うが、今の権利は問わない。
    fn undo(
        &mut self,
        obj: Obj,
        standing: &Standing,
        reason: &String,
    ) -> Result<Option<TextId>, Stop<V::Error>> {
        let object = find(&self.now, obj)?.ok_or(Stop::Broken("代理の記録の対象がない"))?;
        match (standing, object) {
            // 上のTaskと一緒に、もう中止した
            (Standing::Request, own) if is_over(&own) => self.write_reason(obj, Some(reason)),
            (Standing::Request, Object::Task(own)) => self.halt_task(own, &[], false, reason),
            (Standing::Request, Object::Goal(own)) => {
                let reason = self.write_reason(obj, Some(reason))?;
                self.move_goal(own, GoalState::Abandoned, reason)?;
                Ok(reason)
            }
            (Standing::Cancelled, Object::Task(own)) => {
                self.has_open_parent(&own)?;
                self.revive_task(own, reason)
            }
            (Standing::Cancelled | Standing::Achieved, Object::Goal(own)) => {
                self.revive_goal(own, reason)
            }
            (Standing::Accepted(accepted), Object::Task(own)) => {
                self.has_open_parent(&own)?;
                self.unaccept(own, accepted, reason)
            }
            (Standing::Concluded(ended), Object::Question(own)) => {
                self.unsettle(own, Some(ended), reason)
            }
            (Standing::Handed(handed), _) => self.end_handed(handed, Some(reason)),
            _ => Err(Stop::Broken("違う対象が返った")),
        }
    }

    /// 親が、読めて、終わっていないか。
    fn has_open_parent(&self, own: &Task) -> Result<(), Stop<V::Error>> {
        let Some(parent) = own.now.parent else {
            return Ok(());
        };
        let about = || Vec::from([(Obj::from(parent), None)]);
        match is_over(&self.seen(parent.into(), about)?) {
            true => Err(Reason::WrongState.about(about())),
            false => Ok(()),
        }
    }

    /// 上のTaskを先にし、ほかは記録IDの順にする。取り消しは、下のTaskにだけ及ぶ。
    ///
    /// 見るのは、一緒に確かめる対象どうしの上下だけ。間や上に送れないTaskがいくつあるかが、どの記録で
    /// 断るかに表れてはならない（WMH-17）。
    fn top_first<'i>(
        &self,
        mut all: BTreeMap<ProxyId, Planned<'i>>,
    ) -> Result<Vec<Planned<'i>>, Stop<V::Error>> {
        let mut above = BTreeMap::new();
        for (id, own) in &all {
            above.insert(*id, self.tasks_above(own.proxy.obj)?);
        }
        let mut order = Vec::new();
        while !all.is_empty() {
            let left: BTreeSet<Obj> = all.values().map(|own| own.proxy.obj).collect();
            let next = all.keys().find(|id| above[*id].is_disjoint(&left));
            let next = *next.ok_or(Stop::Broken("上のTaskが循環している"))?;
            order.extend(all.remove(&next));
        }
        Ok(order)
    }

    /// 上にあるTask。自分は含まない。
    fn tasks_above(&self, obj: Obj) -> Result<BTreeSet<Obj>, Stop<V::Error>> {
        let above = |id| {
            let own = task(&self.now, id)?.ok_or(Stop::Broken("上のTaskがない"))?;
            Ok::<_, Stop<V::Error>>(Vec::from_iter(own.now.parent))
        };
        let mut all = BTreeSet::new();
        if obj.kind == Kind::Task {
            for id in above(TaskId(obj.id))? {
                let found = reach(&[id], above)?;
                all.extend(found.into_iter().map(Obj::from));
            }
        }
        Ok(all)
    }
}

fn is_cancelled(state: State) -> bool {
    matches!(
        state,
        State::Task(TaskState::Cancelled) | State::Goal(GoalState::Abandoned)
    )
}

/// 依頼による移り変わりか。担当を外して戻ったものと、再開は含まない。
fn is_request(own: &Turned) -> bool {
    matches!(
        (own.from, own.to),
        (
            Some(State::Task(TaskState::Draft)),
            State::Task(TaskState::Ready)
        ) | (
            Some(State::Goal(GoalState::Candidate)),
            State::Goal(GoalState::Active)
        )
    )
}
