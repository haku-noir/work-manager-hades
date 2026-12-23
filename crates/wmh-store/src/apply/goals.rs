//! 条件の評価、目標の達成とその取り消し、文書の置き換えを当てる。

use super::results::{Judged, Results};
use super::*;

impl Writer<'_> {
    pub(super) fn assessment(&mut self, own: &Assessment) -> Result<(), StoreError> {
        self.same_act(&own.act)?;
        self.uses(own.note, own.goal.into(), Field::Note);
        let (id, goal) = (own.id.0.to_string(), own.goal.0.to_string());
        let criterion = own.criterion.0.to_string();
        for (no, (evidence, accepted)) in own.evidence.iter().enumerate() {
            self.write(
                "INSERT INTO assessment_evidence(assessment, goal, no, ref, acceptance)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    id,
                    goal,
                    no as i64,
                    evidence.0.to_string(),
                    optional(accepted.map(|id| id.0)),
                ],
            )?;
        }
        for (no, (child, achieved)) in own.children.iter().enumerate() {
            self.write(
                "INSERT INTO assessment_children(assessment, criterion, revision, no, child,
                                                 achievement)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    id,
                    criterion,
                    own.revision,
                    no as i64,
                    child.0.to_string(),
                    achieved.0.to_string(),
                ],
            )?;
        }
        self.results.assess(own);
        self.write(
            "INSERT INTO assessments(id, goal, criterion, revision, result, note, op_id)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                id,
                goal,
                criterion,
                own.revision,
                own.result.name(),
                text_id(own.note),
                self.op,
            ],
        )
    }

    pub(super) fn achievement(
        &mut self,
        id: AchievementId,
        (goal, version): (GoalId, Ver),
        note: Option<TextId>,
        act: &Act,
    ) -> Result<(), StoreError> {
        self.same_act(act)?;
        self.uses(note, goal.into(), Field::Note);
        self.results.achieved.insert(goal.into(), (id, version));
        self.write(
            "INSERT INTO achievements(id, goal, version, note, op_id) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                id.0.to_string(),
                goal.0.to_string(),
                version.number(),
                text_id(note),
                self.op,
            ],
        )
    }

    pub(super) fn end_achievement(
        &mut self,
        id: AchievementId,
        reason: Option<TextId>,
        act: &Act,
    ) -> Result<(), StoreError> {
        let goal = self.end_judgement("achievements", "goal", id.0, reason, act)?;
        self.results.reopened.insert(
            Obj {
                kind: Kind::Goal,
                id: goal,
            },
            (id, reason),
        );
        Ok(())
    }

    /// 操作の前からある対象か。版を挙げたら、その版も前からある
    pub(super) fn kept(&self, to: Obj, at: Option<Ver>) -> Result<bool, StoreError> {
        let view = DbView(self.tx);
        let made = self.written.get(&to).is_some_and(|own| own.made);
        let fresh = |own: &(Obj, Ver)| own.0 == to && at.is_none_or(|at| at == own.1);
        Ok(!made
            && !self.versions.iter().any(fresh)
            && match at {
                Some(at) => view.has_version(to, at)?,
                None => view.object(to)?.is_some(),
            })
    }

    /// 評価は、取り組み中の目標の、今の版の条件に付ける。根拠と必要な子は、その時に有効なもの。
    /// 「満たした」には、受け入れた報告かほかの根拠か、すべてが達成した必要な子が要る（WMH-6）
    fn assesses(&self, new: &Assessment) -> Result<bool, StoreError> {
        let view = DbView(self.tx);
        let obj = Obj::from(new.goal);
        let before = self.before.get(&obj).and_then(Option::as_ref);
        let Some(now @ Object::Goal(own)) = &view.object(obj)? else {
            return Ok(false);
        };
        let active = Some(State::Goal(GoalState::Active));
        let def = view.goal_definition(own.id, own.now.version.now)?;
        let listed = def.is_some_and(|def| def.criteria.contains(&(new.criterion, new.revision)));
        if !listed || [before.and_then(state_of), state_of(now)] != [active; 2] {
            return Ok(false);
        }
        let met = new.result == Assessed::Met;
        for (id, accepted) in &new.evidence {
            // 役割と、この目標の参照であることは、表の制約が守る
            let Some(to) = self.grounded(*id)? else {
                return Ok(false);
            };
            let mut live = None;
            if let Ref::Wmh(to, ..) = to {
                let sql = "SELECT id FROM acceptances
                     WHERE report = ?1 AND ended_op IS NULL AND op_id <> ?2";
                if to.kind == Kind::Report {
                    let own = (to.id.to_string(), self.op);
                    let found = view.all(sql, own, |row| Ok(AcceptanceId(ulid(row, "id")?)))?;
                    live = found.into_iter().next();
                    if met && live.is_none() {
                        return Ok(false);
                    }
                }
            }
            if *accepted != live {
                return Ok(false);
            }
        }
        for (child, achieved) in &new.children {
            let live = view.achieved(*child)?;
            let live = live.filter(|own| own.act.op != self.act.op);
            if live.map(|own| own.id) != Some(*achieved) {
                return Ok(false);
            }
        }
        // 挙げた子が必要な子であることは、表の制約が守る
        let sql = "SELECT child FROM goal_requirements WHERE criterion = ?1 AND revision = ?2";
        let own = (new.criterion.0.to_string(), new.revision);
        let needed = view.all(sql, own, |row| ulid(row, "child"))?.len();
        let based = needed > 0 || !new.evidence.is_empty();
        Ok(!met || new.children.len() == needed && based && self.stands(new)?)
    }

    /// 根拠か対象に使える参照の指す先。後から変わらない形で、WMHの対象なら、操作の前からあるもの
    pub(super) fn grounded(&self, id: RefId) -> Result<Option<Ref<TextId>>, StoreError> {
        let Some((_, _, to)) = DbView(self.tx).reference(id)? else {
            return Ok(None);
        };
        let kept = match to {
            Ref::Wmh(to, at, _) => self.kept(to, at)?,
            _ => true,
        };
        Ok((kept && self.pinned(&to)?).then_some(to))
    }

    /// 指す内容が、後から変わらない形の参照か
    fn pinned(&self, to: &Ref<TextId>) -> Result<bool, StoreError> {
        let mut texts = BTreeMap::new();
        to.clone().map(|id| texts.insert(id, String::new()));
        for (id, body) in &mut texts {
            let text = DbView(self.tx).text(*id)?;
            *body = text.map(|text| text.body).unwrap_or_default();
        }
        Ok(to.clone().map(|id| texts[&id].clone()).is_pinned())
    }

    /// 評価が崩れていないか。根拠は、受入の取り消しか、参照か本文か実体が失われたことで崩れ、必要な子
    /// は、達成の取り消しで崩れる
    fn stands(&self, own: &Assessment) -> Result<bool, StoreError> {
        let view = DbView(self.tx);
        for (id, accepted) in &own.evidence {
            let sql = "SELECT id FROM acceptances WHERE id = ?1 AND ended_op IS NOT NULL";
            let ended = match accepted {
                Some(id) => !view.all(sql, [id.0.to_string()], |_| Ok(()))?.is_empty(),
                None => false,
            };
            if ended || view.is_reference_lost(*id)? {
                return Ok(false);
            }
        }
        for (child, achieved) in &own.children {
            if view.achievement(*child)? != Some(*achieved) {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// 達成する版のすべての条件が、最後に「満たした」と評価され、崩れていないか（WMH-6）
    fn justified(&self, goal: GoalId, version: Ver) -> Result<bool, StoreError> {
        let view = DbView(self.tx);
        let def = view.goal_definition(goal, Some(version))?;
        for (id, revision) in def.into_iter().flat_map(|def| def.criteria) {
            let last = view.assessment(id, revision)?;
            let met = last.filter(|own| own.result == Assessed::Met);
            if !met.map_or(Ok(false), |own| self.stands(&own))? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// 取り組み中と達成の目標には、条件のある版があり、下書きはない。版の条件は、前の定義と同じ改訂か、
    /// この操作で足した改訂。前の改訂に戻すと、その改訂への古い評価が、また効いてしまう
    fn defined(&self, now: &Goal, before: Option<&GoalNow>) -> Result<bool, StoreError> {
        let view = DbView(self.tx);
        let read = |version| view.goal_definition(now.id, Some(version));
        let mut last = match before {
            Some(own) => match (&own.draft, own.version.now) {
                (Some(def), _) => Some(def.clone()),
                (None, Some(version)) => read(version)?,
                (None, None) => None,
            },
            None => None,
        };
        for (_, version) in self.versions.iter().filter(|own| own.0 == now.id.into()) {
            let next = read(*version)?;
            let kept = |own| last.iter().any(|def| def.criteria.contains(own));
            let mut all = next.iter().flat_map(|def| &def.criteria);
            if !all.all(|own| kept(own) || self.criteria.contains(own)) {
                return Ok(false);
            }
            last = next;
        }
        let working = [GoalState::Active, GoalState::Achieved].contains(&now.now.state);
        Ok(!working
            || now.now.draft.is_none()
                && now.now.version.now.is_some()
                && last.is_some_and(|def| !def.criteria.is_empty()))
    }

    /// 評価は履歴と、達成とその取り消しは目標の移り変わりごとに、記録と履歴の理由に、一つずつ合う
    /// （WMH-18）
    pub(super) fn judge_goals(
        &self,
        own: &mut Results,
        judged: &mut Vec<Judged>,
    ) -> Result<(), StoreError> {
        use GoalState::{Achieved, Active};
        let view = DbView(self.tx);
        for new in std::mem::take(&mut own.assessed) {
            let obj = Obj::from(new.goal);
            let version = version_of(view.object(obj)?.as_ref()).now;
            let told = own
                .told_assessed
                .iter()
                .position(|told| *told == (obj, version));
            if told.map(|at| own.told_assessed.swap_remove(at)).is_none() || !self.assesses(&new)? {
                return Err(internal(
                    "評価が、目標の条件、根拠、必要な子、履歴に合わない",
                ));
            }
            judged.push(Judged::new(Decision::Assess, new.id.0, obj, version));
        }
        for (obj, before) in &self.before {
            let Some(Object::Goal(now)) = view.object(*obj)? else {
                continue;
            };
            let old = match before {
                Some(Object::Goal(old)) => Some(&old.now),
                _ => None,
            };
            if !self.defined(&now, old)? {
                return Err(internal("目標の状態、版、下書き、条件の組が合わない"));
            }
            let version = now.now.version.now;
            let rows = (own.achieved.remove(obj), own.reopened.remove(obj));
            let judge = |decision, id| Judged::new(decision, id, *obj, version);
            let (judgement, reason) = match ((old.map(|own| own.state), now.now.state), rows) {
                ((Some(Active), Achieved), (Some((id, at)), None))
                    if Some(at) == version && self.justified(now.id, at)? =>
                {
                    (Some(judge(Decision::Achieve, id.0)), None)
                }
                ((Some(Achieved), Active), (None, Some((id, reason)))) => {
                    match own.reviewed.remove(&(Decision::Achieve, id.0)) {
                        None => (Some(judge(Decision::Reopen, id.0)), reason),
                        Some(own) if own == (Reviewed::Rejected, reason) => (None, reason),
                        Some(_) => return Err(internal("認めながら、達成を取り消した")),
                    }
                }
                // 達成した目標の版は変わらない
                ((Some(Achieved), Achieved), (None, None))
                    if old.is_some_and(|own| own.version.now == version) =>
                {
                    continue;
                }
                ((old, now), (None, None)) if old != Some(Achieved) && now != Achieved => continue,
                _ => return Err(internal("目標の移り変わりが、達成の記録か評価に合わない")),
            };
            if !self.turned_for(*obj, reason) {
                return Err(internal("達成かその取り消しの理由が、履歴に合わない"));
            }
            judged.extend(judgement);
        }
        Ok(())
    }

    /// 文書の置き換え先が変わったことは、前と新しい置き換え先を挙げた履歴と、一つずつ合う。後の文書は、
    /// 操作の前からあり、たどっても元に戻らない
    pub(super) fn check_docs(&mut self) -> Result<(), StoreError> {
        let view = DbView(self.tx);
        let mut changed = Vec::new();
        for (obj, before) in &self.before {
            let Some(Object::Doc(own)) = view.object(*obj)? else {
                continue;
            };
            let old = match before {
                Some(Object::Doc(old)) => old.now.replaced_by,
                _ => None,
            };
            let new = own.now.replaced_by;
            if new == old {
                continue;
            }
            let [from, to] = [old, new].map(|own| own.map(|id| Value::Obj(id.into())));
            changed.push((*obj, from, to));
            let Some(next) = new else { continue };
            if before.is_none() || !self.kept(next.into(), None)? {
                return Err(internal("文書を、操作の前にない文書で置き換えた"));
            }
            let (mut at, mut seen) = (Some(next), BTreeSet::from([own.id]));
            while let Some(next) = at {
                if !seen.insert(next) {
                    return Err(internal("置き換えた文書をたどると、元に戻る"));
                }
                at = match view.object(next.into())? {
                    Some(Object::Doc(own)) => own.now.replaced_by,
                    _ => None,
                };
            }
        }
        self.successors.sort_by_key(|own| own.0);
        match self.successors == changed {
            true => Ok(()),
            false => Err(internal("文書の置き換えが、履歴に合わない")),
        }
    }
}
