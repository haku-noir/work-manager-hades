//! 条件の評価、達成、中止、再開（WMH-6、7、18）。

use super::{
    goals::{Criterion, criteria, turn_goal},
    *,
};
use crate::{
    rights::may,
    view::{goal, goal_definition, report},
};

/// 条件を評価する。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GoalAssess {
    pub goal: GoalId,
    pub expect: Option<Rev>,
    pub criterion: CriterionId,
    pub result: Assessed,
    /// 根拠。「満たした」には要る。必要な子がある条件では、省ける。
    pub evidence: Vec<Ref>,
    pub note: Option<String>,
}

/// 達成を確定する。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GoalAchieve {
    pub goal: GoalId,
    /// 読んだときの更新番号。必ず要る。
    pub expect: Option<Rev>,
    pub note: Option<String>,
}

/// `goal abandon` と `goal reopen`。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GoalTurn {
    pub goal: GoalId,
    pub expect: Option<Rev>,
    pub reason: String,
}

impl GoalAchieve {
    pub(super) fn check<E>(&self) -> Result<(), Stop<E>> {
        match self.expect {
            Some(_) => Ok(()),
            None => Err(Reason::Missing(Input::Expect).stop()),
        }
    }
}

// ---- 満たしているか ----

/// 「満たした」の根拠が崩れたこと。評価し直すまで消えない。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Recheck {
    /// 必要な子の、評価したときの達成が取り消された。達成し直していても同じ。
    ChildReopened(GoalId),
    /// 根拠の報告の、評価したときの受入が取り消された。受け入れ直していても同じ。
    ReportNotAccepted(ReportId),
    /// 根拠に挙げた版の、本文か実体が失われた。次の版があっても同じ。
    EvidenceLost(Obj, Option<Ver>),
    /// 根拠の参照の中の、パスや見出しなどが消された。どこを指していたかを確かめられない。
    ReferenceErased(RefId),
}

/// 今の条件の様子。`goal achieve` と、見せるときは、同じこれを使う（WMH-6）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CriterionStanding {
    pub id: CriterionId,
    pub revision: u32,
    /// 今の改訂への、最後の評価。
    pub assessment: Option<Assessment>,
    /// 「満たした」のときだけ調べる。読む相手に送れない相手のことも含むので、見せるときは
    /// [`CriterionStanding::recheck_for`] を使う。
    pub recheck: Vec<Recheck>,
}

impl CriterionStanding {
    /// 「満たした」と評価され、根拠が崩れていないか。
    pub fn is_met(&self) -> bool {
        let result = self.assessment.as_ref().map(|own| own.result);
        result == Some(Assessed::Met) && self.recheck.is_empty()
    }

    /// 崩れた根拠のうち、読む相手に見せてよいもの。送れない子や根拠のことは含めない（WMH-17）。
    pub fn recheck_for<V: View>(
        &self,
        view: &V,
        reader: &Reader,
    ) -> Result<Vec<Recheck>, Stop<V::Error>> {
        let mut shown = Vec::new();
        for own in &self.recheck {
            let obj = match *own {
                Recheck::ChildReopened(id) => Some(id.into()),
                Recheck::ReportNotAccepted(id) => Some(id.into()),
                Recheck::EvidenceLost(obj, _) => Some(obj),
                // 参照は、Goalのもの
                Recheck::ReferenceErased(_) => None,
            };
            let readable = match obj {
                Some(obj) => match find(view, obj)? {
                    Some(object) => readable(view, &object, reader)?,
                    None => false,
                },
                None => true,
            };
            shown.extend(readable.then_some(*own));
        }
        Ok(shown)
    }
}

/// 今の条件の、評価と、崩れた根拠。読むだけで、何も変えない。
pub fn criteria_standing<V: View>(
    view: &V,
    id: GoalId,
) -> Result<Vec<CriterionStanding>, Stop<V::Error>> {
    let own = goal(view, id)?.ok_or_else(|| Reason::NotFound.stop())?;
    let mut all = Vec::new();
    for own in criteria(view, &goal_definition(view, &own)?)? {
        let assessment = view.assessment(own.id, own.revision)?;
        let recheck = match &assessment {
            Some(last) if last.result == Assessed::Met => fallen(view, &own, last)?,
            _ => Vec::new(),
        };
        all.push(CriterionStanding {
            id: own.id,
            revision: own.revision,
            assessment,
            recheck,
        });
    }
    Ok(all)
}

/// 「満たした」と評価した時の達成と受入が、今もそのまま有効か。失われた根拠はないか。
fn fallen<V: View>(
    view: &V,
    own: &Criterion,
    last: &Assessment,
) -> Result<Vec<Recheck>, Stop<V::Error>> {
    let mut all = Vec::new();
    for child in &own.requires {
        let mut seen = last.children.iter().filter(|own| own.0 == *child);
        let seen = seen.next().map(|own| own.1);
        if seen.is_none() || view.achievement(*child)? != seen {
            all.push(Recheck::ChildReopened(*child));
        }
    }
    for (id, accepted) in &last.evidence {
        let to = view.reference(*id)?.ok_or(Stop::Broken("参照がない"))?;
        let mut texts = Vec::new();
        let _ = to.clone().map(|text| texts.push(text));
        for text in texts {
            if view.is_erased(text)? {
                all.push(Recheck::ReferenceErased(*id));
                break;
            }
        }
        let Ref::Wmh(obj, version, _) = to else {
            continue;
        };
        if obj.kind == Kind::Report {
            let id = ReportId(obj.id);
            if accepted.is_none() || live_acceptance(view, id)? != *accepted {
                all.push(Recheck::ReportNotAccepted(id));
            }
        }
        if view.is_lost(obj, version)? {
            all.push(Recheck::EvidenceLost(obj, version));
        }
    }
    Ok(all)
}

/// 報告の、有効な受入。
fn live_acceptance<V: View>(
    view: &V,
    id: ReportId,
) -> Result<Option<AcceptanceId>, Stop<V::Error>> {
    let own = report(view, id)?.ok_or(Stop::Broken("根拠の報告がない"))?;
    let live = view.accepted(own.task)?.filter(|own| own.report == id);
    Ok(live.map(|own| own.id))
}

/// 達成を確定してよい人か。
pub(super) fn achieves<V: View>(view: &V, who: &Actor, id: GoalId) -> Result<bool, Stop<V::Error>> {
    may(view, who.id, Right::Achieve, Node::Goal(id))
}

impl<V: View> Desk<'_, V> {
    pub(super) fn assess_goal(&mut self, assess: &GoalAssess) -> Done<V> {
        let own = self.goal(assess.goal)?;
        let (id, obj, who) = (own.id, Obj::from(own.id), self.judge.id);
        self.cited(&assess.evidence)?;
        self.needs_judgement()?;
        let on = Node::Goal(id);
        if own.now.assignee != Some(who)
            && !may(&self.now, who, Right::Plan, on)?
            && !may(&self.now, who, Right::Achieve, on)?
        {
            return Err(self.lacks(on, &[Right::Plan, Right::Achieve]));
        }
        self.expect(assess.expect, Object::Goal(own.clone()).item(false))?;
        if own.now.state != GoalState::Active {
            return Err(Reason::WrongState.stop());
        }
        let all = criteria(&self.now, &goal_definition(&self.now, &own)?)?;
        let criterion = all.into_iter().find(|own| own.id == assess.criterion);
        let criterion = criterion.ok_or_else(|| Reason::Unfit(Input::Criterion).stop())?;
        let met = assess.result == Assessed::Met;
        let children = match met {
            true => self.achieved_children(&criterion)?,
            false => Vec::new(),
        };
        if met && children.is_empty() && assess.evidence.is_empty() {
            return Err(Reason::Missing(Input::Evidence).stop());
        }
        let mut grounds = Vec::new();
        for to in &assess.evidence {
            grounds.push(self.ground(to, met)?);
        }

        self.open(obj)?;
        let mut evidence = Vec::new();
        for (to, accepted) in assess.evidence.iter().zip(grounds) {
            evidence.push((self.refer(obj, Role::Evidence, to)?, accepted));
        }
        let note = self.write_apart(obj, Field::Note, assess.note.as_ref())?;
        let row = AssessmentId(self.ids.next());
        self.record = Some(row.0);
        self.now.push(Change::Add(Fixed::Assessment(Assessment {
            id: row,
            goal: id,
            criterion: criterion.id,
            revision: criterion.revision,
            result: assess.result,
            evidence,
            children,
            note,
            act: self.act,
        })))?;
        let version = own.now.version.now;
        self.put(Object::Goal(own))?;
        let event = Event::new(EventKind::Assessment, obj);
        self.tell_at(version, [event].into(), None)?;
        Ok(([obj].into(), Decision::Assess))
    }

    pub(super) fn achieve_goal(&mut self, achieve: &GoalAchieve) -> Done<V> {
        let own = self.goal(achieve.goal)?;
        let obj = Obj::from(own.id);
        self.may_achieve(&own)?;
        self.expect(achieve.expect, Object::Goal(own.clone()).item(false))?;
        if own.now.state != GoalState::Active {
            return Err(Reason::WrongState.stop());
        }
        let left = criteria_standing(&self.now, own.id)?.into_iter();
        let left = left.filter(|own| !own.is_met()).map(|own| own.id);
        let left: Vec<CriterionId> = left.collect();
        if !left.is_empty() {
            return Err(Reason::CriteriaUnmet.of(left));
        }
        let version = own.now.version.now;
        let version = version.ok_or(Stop::Broken("Goalの版がない"))?;

        self.open(obj)?;
        let note = self.write_apart(obj, Field::Note, achieve.note.as_ref())?;
        let id = AchievementId(self.ids.next());
        self.record = Some(id.0);
        self.now.push(Change::Add(Fixed::Achievement {
            id,
            goal: own.id,
            version,
            note,
            act: self.act,
        }))?;
        self.move_goal(own, GoalState::Achieved, None)?;
        Ok(([obj].into(), Decision::Achieve))
    }

    /// 結んだTaskと、ほかのGoalは変えない（WMH-7）。
    pub(super) fn abandon_goal(&mut self, turn: &GoalTurn) -> Done<V> {
        let own = self.goal(turn.goal)?;
        let obj = Obj::from(own.id);
        self.needs_judgement()?;
        // 候補の間は、起票者も中止できる
        if !self.makes_goal(&own) {
            self.may_manage_goal(&own)?;
        }
        self.expect(turn.expect, Object::Goal(own.clone()).item(false))?;
        if !matches!(own.now.state, GoalState::Candidate | GoalState::Active) {
            return Err(Reason::WrongState.stop());
        }

        self.open(obj)?;
        let reason = self.write_reason(obj, Some(&turn.reason))?;
        self.move_goal(own, GoalState::Abandoned, reason)?;
        Ok(([obj].into(), Decision::Cancel))
    }

    /// 達成を取り消すか、中止から戻す。定義と版は変わらない。
    pub(super) fn reopen_goal(&mut self, turn: &GoalTurn) -> Done<V> {
        let own = self.goal(turn.goal)?;
        let obj = Obj::from(own.id);
        match own.now.state {
            GoalState::Achieved => self.may_achieve(&own)?,
            _ => self.may_manage_goal(&own)?,
        }
        self.expect(turn.expect, Object::Goal(own.clone()).item(false))?;
        self.open(obj)?;
        self.revive_goal(own, &turn.reason)?;
        Ok(([obj].into(), Decision::Reopen))
    }

    // ---- 部品 ----

    /// 達成か中止の前に戻し、書いた理由を返す。
    pub(super) fn revive_goal(
        &mut self,
        own: Goal,
        reason: &String,
    ) -> Result<Option<TextId>, Stop<V::Error>> {
        let to = match (own.now.state, own.now.version.now) {
            (GoalState::Achieved, _) | (GoalState::Abandoned, Some(_)) => GoalState::Active,
            (GoalState::Abandoned, None) => GoalState::Candidate,
            _ => return Err(Reason::WrongState.stop()),
        };
        let reason = self.write_reason(own.id.into(), Some(reason))?;
        if own.now.state == GoalState::Achieved {
            let id = self.now.achievement(own.id)?;
            let id = id.ok_or(Stop::Broken("達成したGoalに達成の記録がない"))?;
            self.record = Some(id.0);
            self.end_achievement(own.id, id, reason)?;
        }
        self.move_goal(own, to, reason)?;
        Ok(reason)
    }

    fn may_achieve(&self, own: &Goal) -> Result<(), Stop<V::Error>> {
        self.needs_judgement()?;
        match achieves(&self.now, &self.judge, own.id)? {
            true => Ok(()),
            false => Err(self.lacks(Node::Goal(own.id), &[Right::Achieve])),
        }
    }

    /// 条件に必要な子の、今の達成。達成していない子があれば断る。読めない子は示さない（WMH-17）。
    fn achieved_children(
        &self,
        own: &Criterion,
    ) -> Result<Vec<(GoalId, AchievementId)>, Stop<V::Error>> {
        let (mut all, mut open, mut refs) = (Vec::new(), false, Vec::new());
        for child in &own.requires {
            match self.now.achievement(*child)? {
                Some(id) => all.push((*child, id)),
                None => {
                    open = true;
                    let obj = Obj::from(*child);
                    refs.extend(self.shown(obj)?.then_some((obj, None)));
                }
            }
        }
        match open {
            true => Err(Reason::ChildNotAchieved.about(refs)),
            false => Ok(all),
        }
    }

    /// 根拠が報告なら、今も有効な受入。「満たした」の根拠には、受け入れた報告と、失われていないものだけを
    /// 使える（WMH-6）。
    fn ground(&self, to: &Ref, met: bool) -> Result<Option<AcceptanceId>, Stop<V::Error>> {
        let Ref::Wmh(obj, version, _) = *to else {
            return Ok(None);
        };
        let about = || Vec::from([(obj, version)]);
        let mut live = None;
        if obj.kind == Kind::Report {
            live = live_acceptance(&self.now, ReportId(obj.id))?;
            if met && live.is_none() {
                return Err(Reason::EvidenceNotAccepted.about(about()));
            }
        }
        if met && self.now.is_lost(obj, version)? {
            return Err(Reason::EvidenceLost.about(about()));
        }
        Ok(live)
    }

    /// 達成を終わらせ、それを使って「満たした」とした親を知らせる。Goalの行き先は、呼ぶ側が決める。
    fn end_achievement(
        &mut self,
        goal_id: GoalId,
        id: AchievementId,
        reason: Option<TextId>,
    ) -> Result<(), Stop<V::Error>> {
        for on in self.now.above(Node::Goal(goal_id))? {
            let Node::Goal(parent) = on else { continue };
            let Some(Object::Goal(own)) = find(&self.now, parent.into())? else {
                return Err(Stop::Broken("違う対象が返った"));
            };
            let all = criteria_standing(&self.now, parent)?;
            // 子の達成を挙げるのは、「満たした」の評価だけ
            let uses = |own: &CriterionStanding| {
                let mut last = own.assessment.iter().flat_map(|own| &own.children);
                last.any(|own| own.1 == id)
            };
            if all.iter().any(uses) {
                self.warnings.push(Warning {
                    code: WarningCode::UsedBy,
                    obj: Some((parent.into(), own.now.version.now)),
                });
            }
        }
        let act = self.act;
        self.now
            .push(Change::End(End::Achievement { id, reason, act }))
    }

    pub(super) fn move_goal(
        &mut self,
        mut own: Goal,
        to: GoalState,
        reason: Option<TextId>,
    ) -> Result<(), Stop<V::Error>> {
        let event = turn_goal(&mut own, to);
        let version = own.now.version.now;
        self.put(Object::Goal(own))?;
        self.tell_at(version, [event].into(), reason)
    }
}
