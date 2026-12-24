//! Goalを作る、直す、始める、必要な子を結ぶ（WMH-5、13、18）。

use alloc::collections::BTreeSet;

use super::{links::leads, parts::*, visibility::Basis, *};
use crate::{
    reject::GoalLack,
    rights::{may, owners_below, placing},
    view::goal_definition,
};

/// 定義。省いた項目は、変えない。文章が空なら消す。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GoalFields {
    pub outcome: Option<String>,
    pub scope: Option<String>,
    pub out_of_scope: Option<String>,
    /// 達成条件のすべて。挙げなかったものは外す。
    pub criteria: Option<Vec<CriterionInput>>,
}

/// 達成条件。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CriterionInput {
    /// 今ある条件を直すときの、そのID。省くと、同じ文面の条件があればそれを、なければ新しい条件とする。
    pub id: Option<CriterionId>,
    pub text: String,
    /// 必要な子のすべて。省くと、変えない。
    pub requires: Option<Vec<GoalId>>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GoalAdd {
    pub title: String,
    pub summary: Option<String>,
    pub fields: GoalFields,
    /// 省くと、人が作ったときは本人。エージェントなら、決まっていないままにする。
    pub requester: Option<ActorId>,
    /// 推進する担当。
    pub assignee: Option<ActorId>,
    pub projects: Vec<ProjectId>,
    pub ai: Option<Ai>,
    pub external: Option<External>,
    pub derived_from: Vec<Origin>,
}

/// 省いた項目は変えない。`expect` は、読んだときの更新番号。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GoalEdit {
    pub goal: GoalId,
    pub expect: Option<Rev>,
    pub title: Option<String>,
    /// 空なら、要点を消す。
    pub summary: Option<String>,
    pub fields: GoalFields,
    pub requester: Option<ActorId>,
    /// `Some(None)` は、担当を外す。取り組み中は外せない。
    pub assignee: Option<Option<ActorId>>,
    /// 結ぶProjectのすべて。挙げなかったものは外す。
    pub projects: Option<Vec<ProjectId>>,
    pub derived_from: Vec<Origin>,
    pub reason: Option<String>,
}

/// `goal start`
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GoalStep {
    pub goal: GoalId,
    pub expect: Option<Rev>,
}

/// 条件に、必要な子を結ぶか、外す。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GoalRequire {
    pub goal: GoalId,
    pub expect: Option<Rev>,
    pub criterion: CriterionId,
    pub child: GoalId,
    pub remove: bool,
}

impl GoalFields {
    pub(super) fn check<E>(&self) -> Result<(), Stop<E>> {
        let mut criteria = self.criteria.iter().flatten();
        criteria.try_for_each(|own| filled(Some(&own.text), Input::Criteria))
    }
}

/// 今の条件。
pub(super) struct Criterion {
    pub id: CriterionId,
    pub revision: u32,
    text: TextId,
    pub requires: Vec<GoalId>,
}

/// 直した後の条件。
struct Planned {
    /// 直す前の条件。なければ、新しい条件。
    old: Option<Criterion>,
    /// 書き直す文面。
    text: Option<String>,
    requires: Vec<GoalId>,
}

impl Planned {
    fn before(&self) -> BTreeSet<GoalId> {
        let old = self.old.iter().flat_map(|own| &own.requires);
        old.copied().collect()
    }

    /// 新しく結ぶ子。
    fn added(&self) -> impl Iterator<Item = GoalId> {
        let before = self.before();
        let all = self.requires.iter().copied();
        all.filter(move |id| !before.contains(id))
    }

    /// 必要な子が変わったか。並びは問わない。
    fn moves(&self) -> bool {
        self.before() != self.requires.iter().copied().collect()
    }
}

/// 条件の直し方。
#[derive(Default)]
struct Plan {
    criteria: Vec<Planned>,
    /// 読む相手に送れるかを確かめる子。結ぶもの、外すもの、挙げ直したもの。
    named: BTreeSet<GoalId>,
}

/// 定義の条件。
pub(super) fn criteria<V: View>(view: &V, def: &GoalDef) -> Result<Vec<Criterion>, Stop<V::Error>> {
    let mut all = Vec::new();
    for (id, revision) in def.criteria.iter().copied() {
        let own = view.criterion(id, revision)?;
        let (text, requires) = own.ok_or(Stop::Broken("達成条件がない"))?;
        all.push(Criterion {
            id,
            revision,
            text,
            requires,
        });
    }
    Ok(all)
}

/// 取り組むのに足りないもの。
fn lack(own: &GoalNow, def: &GoalDef) -> GoalLack {
    GoalLack {
        requester: own.held.requester.is_none(),
        assignee: own.assignee.is_none(),
        criteria: def.criteria.is_empty(),
    }
}

pub(super) fn turn_goal(own: &mut Goal, to: GoalState) -> Event {
    let from = core::mem::replace(&mut own.now.state, to);
    let [from, to] = [from, to].map(|own| Some(Value::State(State::Goal(own))));
    Event {
        from,
        to,
        ..Event::new(EventKind::State, own.id.into())
    }
}

impl<V: View> Desk<'_, V> {
    pub(super) fn add_goal(&mut self, add: &GoalAdd) -> Done<V> {
        let requester = add.requester.map(|id| self.other_actor(id)).transpose()?;
        let assignee = add.assignee.map(|id| self.other_actor(id)).transpose()?;
        let plan = self.plan(
            Vec::new(),
            add.fields.criteria.as_deref().unwrap_or_default(),
        )?;
        self.children_seen(&plan)?;
        let projects: BTreeSet<ProjectId> = add.projects.iter().copied().collect();
        let ties: Vec<Obj> = projects.iter().map(|id| (*id).into()).collect();
        let sources = self.sources(
            Kind::Goal,
            Basis {
                derived_from: &add.derived_from,
                ties: &ties,
                ..Basis::default()
            },
        )?;
        self.needs_judgement()?;
        self.can_require(None, &plan)?;
        requester.iter().try_for_each(can_request)?;
        assignee.iter().try_for_each(can_work)?;

        let id = GoalId(self.ids.next());
        let (obj, on) = (Obj::from(id), Node::Goal(id));
        self.open(obj)?;
        let audience = self.made_value(obj, (add.ai.clone(), add.external), &sources)?;
        self.derive(obj, &add.derived_from)?;
        let title = self.write(obj, Field::Title, &add.title, None)?;
        let summary = add.summary.as_deref().unwrap_or("");
        let summary = self.rewrite(obj, Field::Summary, None, summary)?;
        let empty = GoalDef {
            outcome: None,
            scope: None,
            out_of_scope: None,
            criteria: Vec::new(),
        };
        let ties_children = plan.criteria.iter().any(|own| !own.requires.is_empty());
        let def = self.define_goal(id, &empty, &add.fields, plan)?;
        // 誰の依頼かを、エージェントには必ず示させる。黙って自分の依頼にしない
        let own = (self.by.kind == ActorKind::Person).then_some(self.by.id);
        let requested = add.requester.or(own);
        let now = GoalNow {
            held: Held {
                requester: requested,
                owner: requested.unwrap_or(self.by.id),
                rev: Rev(1),
                audience,
            },
            title,
            summary,
            state: GoalState::Candidate,
            version: Version::default(),
            draft: Some(def),
            assignee: add.assignee,
        };
        let made = self.act;
        self.make(Object::Goal(Goal { id, made, now }))?;
        for project in projects {
            self.now
                .push(Change::Link(Edge::Project { project, obj }))?;
        }
        if ties_children {
            self.entrust_below(id)?;
        }
        if let Some(worker) = add.assignee {
            let event = self.assign(on, None, Some(worker))?;
            self.entrust_worker(on, self.judge.id, worker)?;
            self.event(event)?;
        }
        Ok(([obj].into(), Decision::Register))
    }

    pub(super) fn edit_goal(&mut self, edit: &GoalEdit) -> Done<V> {
        let old = self.goal(edit.goal)?;
        let (id, obj, state) = (old.id, Obj::from(old.id), old.now.state);
        let requester = edit.requester.map(|id| self.other_actor(id)).transpose()?;
        let assignee = edit.assignee.flatten();
        let assignee = assignee.map(|id| self.other_actor(id)).transpose()?;
        let def = goal_definition(&self.now, &old)?;
        let plan = match &edit.fields.criteria {
            Some(given) => self.plan(criteria(&self.now, &def)?, given)?,
            None => Plan::default(),
        };
        self.children_seen(&plan)?;
        let projects = Turned::new(self.now.projects(obj)?, edit.projects.as_ref());
        for project in edit.projects.iter().flatten().chain(&projects.removed) {
            self.seen((*project).into(), || [((*project).into(), None)].into())?;
        }
        let ties: Vec<Obj> = projects.added.iter().map(|id| (*id).into()).collect();
        let sources = self.sources(
            Kind::Goal,
            Basis {
                derived_from: &edit.derived_from,
                ties: &ties,
                ..Basis::default()
            },
        )?;
        self.needs_judgement()?;
        let writes = self.may_edit_goal(&old, edit)?;
        self.expect(edit.expect, Object::Goal(old.clone()).item(false))?;

        let requested = edit
            .requester
            .filter(|id| old.now.held.requester != Some(*id));
        if requested.is_some() && old.now.held.requester.is_some() {
            return Err(Reason::RequesterFixed.stop());
        }
        let assigned = edit.assignee.filter(|to| *to != old.now.assignee);
        let redefines = edit.fields != GoalFields::default();
        if (is_over(&Object::Goal(old.clone())) && (redefines || assigned.is_some()))
            || (requested.is_some() && state != GoalState::Candidate)
        {
            return Err(Reason::WrongState.stop());
        }
        self.can_require(Some(id), &plan)?;
        if requested.is_some() {
            requester.iter().try_for_each(can_request)?;
        }
        if assigned.is_some() {
            assignee.iter().try_for_each(can_work)?;
        }

        self.open(obj)?;
        let reason = self.write_reason(obj, edit.reason.as_ref())?;
        let (mut own, mut events) = (old.clone(), Vec::new());
        if let Some(title) = &edit.title {
            let title = self.rewrite(obj, Field::Title, Some(old.now.title), title)?;
            own.now.title = title.unwrap_or(old.now.title);
        }
        if let Some(summary) = &edit.summary {
            own.now.summary = self.rewrite(obj, Field::Summary, old.now.summary, summary)?;
        }
        let texts = |now: &GoalNow| {
            [
                (Field::Title, Some(now.title)),
                (Field::Summary, now.summary),
            ]
        };
        edited(obj, texts(&old.now), texts(&own.now), &mut events);
        if let Some(requester) = requested {
            let held = &mut own.now.held;
            held.requester = Some(requester);
            let from = core::mem::replace(&mut held.owner, requester);
            events.push(Event {
                from: Some(Value::Obj(from.into())),
                to: Some(Value::Obj(requester.into())),
                ..Event::new(EventKind::Rights, obj)
            });
        }
        if let Some(to) = assigned {
            events.push(self.assign(Node::Goal(id), old.now.assignee, to)?);
            own.now.assignee = to;
        }
        let ties_children = plan.criteria.iter().any(|own| own.added().next().is_some());
        let new = match redefines {
            true => self.define_goal(id, &def, &edit.fields, plan)?,
            false => def.clone(),
        };
        self.redefine_goal(&mut own, &def, new, &mut events)?;
        for (project, added) in projects.all() {
            let edge = Edge::Project { project, obj };
            events.push(self.retie(obj, edge, project.into(), added)?);
        }
        events.extend(self.derive(obj, &edit.derived_from)?);
        if own != old || !events.is_empty() {
            self.put(Object::Goal(own.clone()))?;
        }
        if requested.is_some() || ties_children {
            self.entrust_below(id)?;
        }
        if let Some(worker) = assigned.flatten() {
            self.entrust_worker(Node::Goal(id), self.judge.id, worker)?;
        }
        self.tell_at(own.now.version.now, events, reason)?;
        self.revalue(obj, old.now.held.audience, &sources)?;
        let decision = match writes {
            true => Decision::Edit,
            false => Decision::Assign,
        };
        Ok(([obj].into(), decision))
    }

    pub(super) fn start_goal(&mut self, step: &GoalStep) -> Done<V> {
        let mut own = self.goal(step.goal)?;
        let obj = Obj::from(own.id);
        self.may_manage_goal(&own)?;
        self.expect(step.expect, Object::Goal(own.clone()).item(false))?;
        if own.now.state != GoalState::Candidate {
            return Err(Reason::WrongState.stop());
        }
        let def = goal_definition(&self.now, &own)?;
        let lack = lack(&own.now, &def);
        if lack != GoalLack::default() {
            return Err(Reason::GoalNotReady(lack).stop());
        }

        self.open(obj)?;
        let events = [
            self.fix_goal(&mut own, def)?,
            turn_goal(&mut own, GoalState::Active),
        ];
        self.put(Object::Goal(own.clone()))?;
        self.tell_at(own.now.version.now, events.into(), None)?;
        Ok(([obj].into(), Decision::Ready))
    }

    pub(super) fn require_goal(&mut self, require: &GoalRequire) -> Done<V> {
        let old = self.goal(require.goal)?;
        let (id, obj, child) = (old.id, Obj::from(old.id), require.child);
        let refs = || Vec::from([(Obj::from(child), None)]);
        self.seen(child.into(), refs)?;
        self.needs_judgement()?;
        // 必要な子は定義の一部なので、候補の間は、起票者も結べる
        if !self.makes_goal(&old) {
            self.may_manage_goal(&old)?;
        }
        self.expect(require.expect, Object::Goal(old.clone()).item(false))?;
        if is_over(&Object::Goal(old.clone())) {
            return Err(Reason::WrongState.stop());
        }
        let def = goal_definition(&self.now, &old)?;
        let mut plan = Plan::default();
        for own in criteria(&self.now, &def)? {
            plan.criteria.push(Planned {
                requires: own.requires.clone(),
                text: None,
                old: Some(own),
            });
        }
        let mut all = plan.criteria.iter_mut();
        let own = all.find(|own| {
            own.old
                .as_ref()
                .is_some_and(|own| own.id == require.criterion)
        });
        let own = own.ok_or_else(|| Reason::Unfit(Input::Criterion).stop())?;
        match (require.remove, own.requires.contains(&child)) {
            (true, true) => own.requires.retain(|own| *own != child),
            (true, false) => return Err(Reason::NotTied.about(refs())),
            (false, true) => return Err(Reason::AlreadyTied.about(refs())),
            (false, false) => own.requires.push(child),
        }
        self.can_require(Some(id), &plan)?;

        self.open(obj)?;
        let (mut own, mut events) = (old, Vec::new());
        let new = self.define_goal(id, &def, &GoalFields::default(), plan)?;
        self.redefine_goal(&mut own, &def, new, &mut events)?;
        self.put(Object::Goal(own.clone()))?;
        if !require.remove {
            self.entrust_below(id)?;
        }
        self.tell_at(own.now.version.now, events, None)?;
        Ok(([obj].into(), Decision::Edit))
    }

    // ---- 部品 ----

    /// 操作の相手。
    pub(super) fn goal(&self, id: GoalId) -> Result<Goal, Stop<V::Error>> {
        match self.target(Node::Goal(id))? {
            Object::Goal(own) => Ok(own),
            _ => Err(Stop::Broken("違う対象が返った")),
        }
    }

    pub(super) fn may_manage_goal(&self, own: &Goal) -> Result<(), Stop<V::Error>> {
        self.needs_judgement()?;
        let on = Node::Goal(own.id);
        match may(&self.now, self.judge.id, Right::Manage, on)? {
            true => Ok(()),
            false => Err(self.lacks(on, &[Right::Manage])),
        }
    }

    /// 候補の間の、起票者か。
    pub(super) fn makes_goal(&self, own: &Goal) -> bool {
        own.now.state == GoalState::Candidate && own.made.by == self.judge.id
    }

    /// 直してよいか。担当のほかも直すなら `true`。候補の間は、起票者も、内容と担当を直せる。依頼者を
    /// 初めて決めるのは、今の決定権者だけ。
    fn may_edit_goal(&self, old: &Goal, edit: &GoalEdit) -> Result<bool, Stop<V::Error>> {
        let (who, on) = (self.judge.id, Node::Goal(old.id));
        let makes = self.makes_goal(old);
        let writes = edit.title.is_some()
            || edit.summary.is_some()
            || edit.requester.is_some()
            || edit.projects.is_some()
            || !edit.derived_from.is_empty()
            || edit.fields != GoalFields::default()
            || edit.assignee.is_none();
        for (needed, right) in [
            (writes, Right::Manage),
            (edit.assignee.is_some(), Right::Plan),
        ] {
            if needed && !makes && !may(&self.now, who, right, on)? {
                return Err(self.lacks(on, right.alone()));
            }
        }
        if edit.requester.is_some() {
            self.names_requester(&old.now.held)?;
        }
        Ok(writes)
    }

    /// 渡された条件を、今の条件に合わせる。IDのないものは、IDで挙げていない条件のうち、文面と、書かれた
    /// 必要な子が同じものとし、なければ、文面だけが同じものとする。
    fn plan(&self, old: Vec<Criterion>, given: &[CriterionInput]) -> Result<Plan, Stop<V::Error>> {
        let (mut left, mut claimed) = (old, Vec::new());
        for own in given {
            let at = own.id.map(|id| left.iter().position(|old| old.id == id));
            claimed.push(match at {
                Some(at) => {
                    let at = at.ok_or_else(|| Reason::Unfit(Input::Criteria).stop())?;
                    Some(left.remove(at))
                }
                None => None,
            });
        }
        for by_children in [true, false] {
            for (own, old) in given.iter().zip(&mut claimed) {
                let children = own.requires.as_ref().filter(|_| by_children);
                if old.is_some() || (by_children && children.is_none()) {
                    continue;
                }
                let children: Option<BTreeSet<GoalId>> =
                    children.map(|own| own.iter().copied().collect());
                for at in 0..left.len() {
                    let same = children
                        .as_ref()
                        .is_none_or(|own| *own == left[at].requires.iter().copied().collect());
                    if same && self.now.same_text(left[at].text, &own.text)? {
                        *old = Some(left.remove(at));
                        break;
                    }
                }
            }
        }
        let mut plan = Plan::default();
        for (own, old) in given.iter().zip(claimed) {
            let same = match &old {
                Some(old) => self.now.same_text(old.text, &own.text)?,
                None => false,
            };
            let before = old.iter().flat_map(|old| old.requires.iter().copied());
            let before: Vec<GoalId> = before.collect();
            let mut requires = Vec::new();
            for child in own.requires.as_ref().unwrap_or(&before) {
                if !requires.contains(child) {
                    requires.push(*child);
                }
            }
            if own.requires.is_some() {
                plan.named.extend(before.iter().chain(&requires));
            }
            plan.criteria.push(Planned {
                old,
                text: (!same).then(|| own.text.clone()),
                requires,
            });
        }
        plan.named
            .extend(left.into_iter().flat_map(|own| own.requires));
        Ok(plan)
    }

    /// 結ぶ子も、外す子も、あって、読む相手に送れるか（WMH-17）。
    fn children_seen(&self, plan: &Plan) -> Result<(), Stop<V::Error>> {
        plan.named.iter().try_for_each(|child| {
            self.seen((*child).into(), || [((*child).into(), None)].into())?;
            Ok(())
        })
    }

    /// 新しく結ぶ子が、中止していなくて、循環しないか（WMH-5）。
    fn can_require(&self, own: Option<GoalId>, plan: &Plan) -> Result<(), Stop<V::Error>> {
        for child in plan.criteria.iter().flat_map(Planned::added) {
            let about = || Vec::from([(child.into(), None)]);
            let Some(Object::Goal(found)) = find(&self.now, child.into())? else {
                return Err(Stop::Broken("違う対象が返った"));
            };
            if found.now.state == GoalState::Abandoned {
                return Err(Reason::WrongState.about(about()));
            }
            let below = |id| {
                let below = self.now.below(Node::Goal(id))?.into_iter();
                let goals = below.filter_map(|on| match on {
                    Node::Goal(id) => Some(id),
                    _ => None,
                });
                Ok::<Vec<GoalId>, V::Error>(goals.collect())
            };
            if let Some(own) = own
                && leads(child, own, below)?
            {
                return Err(Reason::Cycle.about(about()));
            }
        }
        Ok(())
    }

    /// `fields` と `plan` を当てた定義。文面も必要な子も変わらない条件は、同じ改訂のままにするので、
    /// 評価も次の版に引き継がれる。
    fn define_goal(
        &mut self,
        id: GoalId,
        old: &GoalDef,
        fields: &GoalFields,
        plan: Plan,
    ) -> Result<GoalDef, Stop<V::Error>> {
        let (obj, mut def) = (Obj::from(id), old.clone());
        for (own, field, text) in [
            (&mut def.outcome, Field::Outcome, &fields.outcome),
            (&mut def.scope, Field::Scope, &fields.scope),
            (
                &mut def.out_of_scope,
                Field::OutOfScope,
                &fields.out_of_scope,
            ),
        ] {
            if let Some(text) = text {
                *own = self.rewrite(obj, field, *own, text)?;
            }
        }
        if fields.criteria.is_none() && plan.criteria.is_empty() {
            return Ok(def);
        }
        def.criteria.clear();
        for own in plan.criteria {
            let changed = own.text.is_some() || own.moves();
            let (criterion, revision, text) = match (&own.old, &own.text) {
                (Some(old), _) if !changed => {
                    def.criteria.push((old.id, old.revision));
                    continue;
                }
                (Some(old), text) => {
                    let revision = old.revision.checked_add(1);
                    let revision = revision.ok_or(Stop::Broken("改訂番号が尽きた"))?;
                    let text = match text {
                        Some(text) => self.write(obj, Field::Criterion, text, None)?,
                        None => old.text,
                    };
                    (old.id, revision, text)
                }
                (None, text) => {
                    let id = CriterionId(self.ids.next());
                    let text = text.as_deref().unwrap_or_default();
                    (id, 1, self.write(obj, Field::Criterion, text, None)?)
                }
            };
            self.now.push(Change::Add(Fixed::Criterion {
                id: criterion,
                revision,
                goal: id,
                text,
                requires: own.requires,
            }))?;
            def.criteria.push((criterion, revision));
        }
        Ok(def)
    }

    /// 定義を変える。候補の間は、版にしない。取り組み中なら、次の版にする（WMH-13）。取り組み中に、要る
    /// ものをなくすことはできない。
    fn redefine_goal(
        &mut self,
        own: &mut Goal,
        old: &GoalDef,
        new: GoalDef,
        events: &mut Vec<Event>,
    ) -> Result<(), Stop<V::Error>> {
        if own.now.state == GoalState::Active {
            let lack = lack(&own.now, &new);
            if lack != GoalLack::default() {
                return Err(Reason::GoalNotReady(lack).stop());
            }
        }
        if new == *old {
            return Ok(());
        }
        if own.now.state != GoalState::Candidate {
            events.push(self.fix_goal(own, new)?);
            return Ok(());
        }
        let obj = own.id.into();
        let texts = |def: &GoalDef| {
            [
                (Field::Outcome, def.outcome),
                (Field::Scope, def.scope),
                (Field::OutOfScope, def.out_of_scope),
            ]
        };
        edited(obj, texts(old), texts(&new), events);
        events.extend((old.criteria != new.criteria).then(|| Event {
            field: Some(Field::Criterion),
            ..Event::new(EventKind::Edited, obj)
        }));
        own.now.draft = Some(new);
        Ok(())
    }

    /// 定義を、次の版として決める。
    fn fix_goal(&mut self, own: &mut Goal, def: GoalDef) -> Result<Event, Stop<V::Error>> {
        let (goal, act) = (own.id, self.act);
        let (version, event) = next_version(&mut own.now.version, goal.into())?;
        self.now.push(Change::Add(Fixed::GoalVersion {
            goal,
            version,
            def,
            act,
        }))?;
        own.now.draft = None;
        Ok(event)
    }

    /// 決定権者か必要な子が替わったGoalの、上の決定権者と下の決定権者の間を、任せた記録に残す（WMH-22）。
    fn entrust_below(&mut self, id: GoalId) -> Result<(), Stop<V::Error>> {
        let on = Node::Goal(id);
        let below = owners_below(&self.now, on)?;
        let pairs = placing(&self.now, on, &below)?;
        self.entrust(pairs, EntrustedBy::Below)
    }
}
