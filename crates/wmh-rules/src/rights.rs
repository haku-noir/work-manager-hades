//! 誰が決められるか（WMH-8、9、21、22）。
//!
//! 任せた権利は、元の持ち主から前へ順にたどって着く間だけ効く。「任せた人が今持っているか」を
//! 後ろへたどると、互いに任せ合っただけの権利が残る。

use alloc::{collections::BTreeSet, vec::Vec};

use crate::{ids::*, refs::Obj, reject::Stop, rows::*, view::*};

/// 一つの対象の、一つの権利の広がり。
struct Spread {
    grants: Vec<Grant>,
    /// 元の持ち主と、そこから「さらに任せてよい」だけをたどって着く人。
    passers: BTreeSet<ActorId>,
}

impl Spread {
    fn new(root: ActorId, grants: Vec<Grant>) -> Self {
        let mut passers = BTreeSet::from([root]);
        while let Some(next) = grants.iter().find(|own| {
            own.may_delegate && passers.contains(&own.from()) && !passers.contains(&own.to)
        }) {
            passers.insert(next.to);
        }
        Self { grants, passers }
    }

    /// さらに任せてよいか。
    fn passes(&self, who: ActorId) -> bool {
        self.passers.contains(&who)
    }

    fn holds(&self, who: ActorId) -> bool {
        let given = |own: &Grant| own.to == who && self.passes(own.from());
        self.passes(who) || self.grants.iter().any(given)
    }
}

/// その対象にある権利か。
pub(crate) fn exists(right: Right, on: Node) -> bool {
    match right {
        Right::Manage => true,
        Right::Plan | Right::Answer => !matches!(on, Node::Doc(_)),
        Right::Accept => matches!(on, Node::Task(_)),
        Right::Achieve => matches!(on, Node::Goal(_)),
    }
}

/// `answer` では宛先（`asked`）から、ほかの権利では決定権者からたどる。対象にない権利なら `None`。
fn spread_of<V: View>(
    view: &V,
    on: Node,
    right: Right,
    asked: Option<ActorId>,
) -> Result<Option<Spread>, Stop<V::Error>> {
    let root = match right {
        _ if !exists(right, on) => None,
        Right::Answer => asked,
        _ => owner(view, on)?,
    };
    let Some(root) = root else { return Ok(None) };
    let mut grants = view.grants(on)?;
    grants.retain(|own| own.right == right && own.on_behalf_of == asked);
    Ok(Some(Spread::new(root, grants)))
}

pub(crate) fn owner<V: View>(view: &V, on: Node) -> Result<Option<ActorId>, Stop<V::Error>> {
    let object = find(view, on.into())?;
    Ok(object
        .as_ref()
        .and_then(Object::held)
        .map(|held| held.owner))
}

/// `who` が、`on` の権利を持つか（WMH-8、9）。`answer` は宛先ごとに違うので、いつも `false`。
pub(crate) fn may<V: View>(
    view: &V,
    who: ActorId,
    right: Right,
    on: Node,
) -> Result<bool, Stop<V::Error>> {
    Ok(spread_of(view, on, right, None)?.is_some_and(|own| own.holds(who)))
}

/// `on` の権利を持つ人。決定権者を先に、ほかをIDの順に返す。`answer` は宛先ごとに違うので、含まない。
pub fn holders<V: View>(view: &V, right: Right, on: Node) -> Result<Vec<ActorId>, Stop<V::Error>> {
    let (Some(own), Some(owner)) = (spread_of(view, on, right, None)?, owner(view, on)?) else {
        return Ok(Vec::new());
    };
    let given = own.grants.iter().map(|grant| grant.to);
    let others: BTreeSet<ActorId> = given.filter(|to| *to != owner && own.holds(*to)).collect();
    Ok([owner].into_iter().chain(others).collect())
}

/// `who` が、`on` の権利をさらに任せてよいか。`asked` は、`answer` の宛先。
pub(crate) fn may_pass<V: View>(
    view: &V,
    who: ActorId,
    right: Right,
    on: Node,
    asked: Option<ActorId>,
) -> Result<bool, Stop<V::Error>> {
    Ok(spread_of(view, on, right, asked)?.is_some_and(|own| own.passes(who)))
}

/// `asked` 宛ての問いについて、`who` まで `answer` が任されているか（WMH-21）。宛先は `true`。
///
/// 見るのは、任せた関係だけ。種別、活動の状態、代理か、「本人が答える」の印は見ないので、これだけで
/// 問いを確定してはいけない。
///
/// `linked` は問いを結んだ対象、`askers` は起票者と依頼者。上の対象で任された分も効く。宛先で
/// なければ、質問した側と、質問した側を通って任された相手には、任されていない。
pub(crate) fn answer_reaches<V: View>(
    view: &V,
    who: ActorId,
    asked: ActorId,
    linked: &[Node],
    askers: &[ActorId],
) -> Result<bool, Stop<V::Error>> {
    if who == asked {
        return Ok(true);
    }
    if askers.contains(&who) {
        return Ok(false);
    }
    for on in reach(linked, |on| view.above(on))? {
        let mut grants = view.grants(on)?;
        grants.retain(|own| {
            let answer = own.right == Right::Answer && own.on_behalf_of == Some(asked);
            answer && !askers.contains(&own.from())
        });
        if Spread::new(asked, grants).holds(who) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// `from` と、そこから `next` でたどれるもの。
pub(crate) fn reach<T: Copy + Ord, E>(
    from: &[T],
    mut next: impl FnMut(T) -> Result<Vec<T>, E>,
) -> Result<BTreeSet<T>, E> {
    let (mut seen, mut todo) = (BTreeSet::new(), Vec::from(from));
    while let Some(at) = todo.pop() {
        if seen.insert(at) {
            todo.extend(next(at)?);
        }
    }
    Ok(seen)
}

fn owners<V: View>(view: &V, nodes: BTreeSet<Node>) -> Result<BTreeSet<ActorId>, Stop<V::Error>> {
    let owners = nodes.into_iter().map(|on| owner(view, on));
    owners.filter_map(Result::transpose).collect()
}

/// `who` が一度でも任せた相手。その先も含む。記録がエージェントどうしだけなので、人は通らない。
pub(crate) fn entrusted<V: View>(
    view: &V,
    who: ActorId,
) -> Result<BTreeSet<ActorId>, Stop<V::Error>> {
    let first = view.entrusted(who)?;
    Ok(reach(&first, |at| view.entrusted(at))?)
}

/// `giver` が、`worker` に「自分の結果を受け入れてよい」と許せるか（WMH-22）。許すときと、
/// 受け入れるときの両方で確かめる。
pub(crate) fn may_permit<V: View>(
    view: &V,
    giver: &Actor,
    worker: ActorId,
    task: TaskId,
) -> Result<bool, Stop<V::Error>> {
    if giver.id == worker {
        return Ok(false);
    }
    if giver.is_admin() {
        return Ok(true);
    }
    let on = Node::Task(task);
    let above = owners(view, reach(&[on], |on| view.above(on))?)?.contains(&giver.id);
    if !above && !may_pass(view, giver.id, Right::Accept, on, None)? {
        return Ok(false);
    }
    Ok(giver.kind != ActorKind::Agent || !entrusted(view, worker)?.contains(&giver.id))
}

/// `who` が、対象の公開範囲を厳しくできるか。
pub(crate) fn may_narrow<V: View>(
    view: &V,
    who: &Actor,
    object: &Object,
) -> Result<bool, Stop<V::Error>> {
    let manages = |on| may(view, who.id, Right::Manage, on);
    // 担当と決定権者
    let of_task = |id: TaskId| match find(view, id.into())? {
        Some(Object::Task(own)) => {
            Ok(own.now.assignee == Some(who.id) || own.now.held.owner == who.id)
        }
        _ => Err(Stop::Broken("Taskがない")),
    };
    match object {
        Object::Project(_) => Ok(who.is_admin()),
        Object::Goal(own) => manages(Node::Goal(own.id)),
        Object::Task(own) => manages(Node::Task(own.id)),
        Object::Doc(own) => manages(Node::Doc(own.id)),
        Object::Question(own) => {
            let asker = own.now.held.requester.unwrap_or(own.made.by);
            Ok(who.id == asker || own.to == Some(who.id))
        }
        Object::Report(own) => Ok(own.made.by == who.id || of_task(own.task)?),
        Object::Artifact(own) => {
            let mut allowed = own.made.by == who.id;
            for task in view.tasks_of(own.id)? {
                allowed |= of_task(task)?;
            }
            Ok(allowed)
        }
        Object::Actor(_) | Object::Run(_) => Ok(false),
    }
}

/// IDの権利か許可が、今も効くか。取り消したものと、ないものは、効かない。
pub fn in_force<V: View>(view: &V, id: Ulid) -> Result<bool, Stop<V::Error>> {
    let Some((handed, true)) = view.handed(id)? else {
        return Ok(false);
    };
    if handed.id() != id {
        return Err(Stop::Broken("違う権利が返った"));
    }
    match &handed {
        Handed::Grant(own) => may_pass(view, own.from(), own.right, own.on, own.on_behalf_of),
        Handed::Permit(own) => match actor(view, own.act.decided_by)? {
            Some(giver) => may_permit(view, &giver, own.to, own.task),
            None => Err(Stop::Broken("許した人がいない")),
        },
    }
}

/// 任せた記録に残す組。エージェントどうしで、違う相手だけにする。
pub(crate) fn entrusting<V: View>(
    view: &V,
    from: &BTreeSet<ActorId>,
    to: &BTreeSet<ActorId>,
) -> Result<Vec<(ActorId, ActorId)>, Stop<V::Error>> {
    let agents = |set: &BTreeSet<ActorId>| {
        let mut agents = Vec::new();
        for id in set {
            let found = actor(view, *id)?;
            agents.extend(
                found
                    .filter(|own| own.kind == ActorKind::Agent)
                    .map(|own| own.id),
            );
        }
        Ok::<_, Stop<V::Error>>(agents)
    };
    let (from, to) = (agents(from)?, agents(to)?);
    let pairs = from
        .iter()
        .flat_map(|from| to.iter().map(move |to| (*from, *to)));
    Ok(pairs.filter(|(from, to)| from != to).collect())
}

/// `on` の担当を `worker` に決めるときの、任せた記録の組。`by` は決めた人。自分で引き受けた
/// ときも、Taskの決定権者からは任せたことになる。
pub(crate) fn assigning<V: View>(
    view: &V,
    on: Node,
    by: ActorId,
    worker: ActorId,
) -> Result<Vec<(ActorId, ActorId)>, Stop<V::Error>> {
    let mut from = BTreeSet::from([by]);
    if matches!(on, Node::Task(_)) {
        from.extend(owner(view, on)?);
    }
    entrusting(view, &from, &BTreeSet::from([worker]))
}

/// `upper` の下に置くときの、任せた記録の組。`lower` は、置くものとその下の決定権者。今ある
/// ものを置くなら [`owners_below`] で求め、新しく作るなら、その決定権者だけにする。
pub(crate) fn placing<V: View>(
    view: &V,
    upper: Node,
    lower: &BTreeSet<ActorId>,
) -> Result<Vec<(ActorId, ActorId)>, Stop<V::Error>> {
    let above = owners(view, reach(&[upper], |on| view.above(on))?)?;
    entrusting(view, &above, lower)
}

/// `on` と、その下のすべての決定権者。
pub(crate) fn owners_below<V: View>(
    view: &V,
    on: Node,
) -> Result<BTreeSet<ActorId>, Stop<V::Error>> {
    owners(view, reach(&[on], |on| view.below(on))?)
}

impl From<Node> for Obj {
    fn from(on: Node) -> Self {
        match on {
            Node::Goal(id) => id.into(),
            Node::Task(id) => id.into(),
            Node::Doc(id) => id.into(),
        }
    }
}
