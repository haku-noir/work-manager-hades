//! 問いとその版、組、回答と質問返し、確定を当てる。

use super::results::{Judged, Results};
use super::*;

impl Writer<'_> {
    pub(super) fn group(
        &mut self,
        id: GroupId,
        title: TextId,
        act: &Act,
    ) -> Result<(), StoreError> {
        self.same_act(act)?;
        self.results.groups.push((id, title));
        self.write(
            "INSERT INTO question_groups(id, title, op_id) VALUES (?1, ?2, ?3)",
            params![id.0.to_string(), title.0.to_string(), self.op],
        )
    }

    /// `made` があれば、作った問いの全体
    pub(super) fn question(
        &mut self,
        id: QuestionId,
        made: Option<&Question>,
        now: &QuestionNow,
    ) -> Result<(), StoreError> {
        let obj = Obj::from(id);
        let state = (now.state.name(), now.version);
        let mut columns = self.held(obj, &now.held, (now.title, now.summary), state);
        self.uses(now.deferred_until, obj, Field::DeferredUntil);
        columns.push(("person_only", now.person_only.into()));
        columns.push(("deferred_until", text_id(now.deferred_until).into()));
        if let Some(own) = made {
            columns.push(("kind", own.kind.name().to_owned().into()));
            columns.push(("to_actor", optional(own.to.map(|id| id.0)).into()));
            columns.push(("group_id", optional(own.group.map(|id| id.0)).into()));
        }
        let made = made.map(|own| &own.made);
        self.save(obj, "questions", made, now.held.rev, columns)
    }

    pub(super) fn question_version(
        &mut self,
        id: QuestionId,
        version: Ver,
        def: &QuestionDef,
        act: &Act,
    ) -> Result<(), StoreError> {
        self.same_act(act)?;
        let (obj, question, number) = (Obj::from(id), id.0.to_string(), version.number());
        self.remember(obj)?;
        self.versions.push((obj, version));
        for (at, own) in def.options.iter().enumerate() {
            self.uses(Some(own.label), obj, Field::OptionLabel);
            self.uses(own.text, obj, Field::OptionText);
            self.write(
                "INSERT INTO question_options(question, version, no, label, text)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    question,
                    number,
                    at as i64 + 1,
                    own.label.0.to_string(),
                    text_id(own.text),
                ],
            )?;
        }
        for (no, target) in def.targets.iter().enumerate() {
            self.write(
                "INSERT INTO question_targets(question, version, no, ref) VALUES (?1, ?2, ?3, ?4)",
                params![question, number, no as i64, target.0.to_string()],
            )?;
        }
        self.results.targets.extend(&def.targets);
        self.uses(Some(def.text), obj, Field::QuestionText);
        self.uses(def.recommended_reason, obj, Field::RecommendedReason);
        self.write(
            "INSERT INTO question_versions(question, version, text, recommended,
                                           recommended_reason, op_id)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                question,
                number,
                def.text.0.to_string(),
                def.recommended,
                text_id(def.recommended_reason),
                self.op,
            ],
        )
    }

    /// `of` の表の行に挙げた根拠を、順に並べる
    fn evidence(
        &mut self,
        of: &str,
        id: Ulid,
        question: QuestionId,
        evidence: &[RefId],
    ) -> Result<(), StoreError> {
        let sql =
            format!("INSERT INTO {of}_evidence({of}, question, no, ref) VALUES (?1, ?2, ?3, ?4)");
        for (no, own) in evidence.iter().enumerate() {
            let question = question.0.to_string();
            self.write(
                &sql,
                params![id.to_string(), question, no as i64, own.0.to_string()],
            )?;
        }
        self.results.name(evidence);
        Ok(())
    }

    pub(super) fn answer(&mut self, own: &Answer) -> Result<(), StoreError> {
        self.same_act(&own.act)?;
        self.uses(Some(own.text), own.question.into(), Field::Answer);
        self.evidence("answer", own.id.0, own.question, &own.evidence)?;
        self.results.answered.push(own.clone());
        self.write(
            "INSERT INTO answers(id, question, version, kind, text, op_id)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                own.id.0.to_string(),
                own.question.0.to_string(),
                own.version.number(),
                own.kind.name(),
                own.text.0.to_string(),
                self.op,
            ],
        )
    }

    /// 選んだ選択肢がその版にあることは、表の制約が守る
    pub(super) fn conclusion(&mut self, own: &Conclusion) -> Result<(), StoreError> {
        self.same_act(&own.act)?;
        let obj = own.question.into();
        self.uses(own.text, obj, Field::Conclusion);
        self.uses(own.scope, obj, Field::ConclusionScope);
        self.evidence("conclusion", own.id.0, own.question, &own.evidence)?;
        self.results.concluded.push(own.clone());
        self.write(
            "INSERT INTO conclusions(id, question, version, choice, text, scope, for_old_target,
                                     on_behalf_of, op_id)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                own.id.0.to_string(),
                own.question.0.to_string(),
                own.version.number(),
                own.choice,
                text_id(own.text),
                text_id(own.scope),
                own.for_old_target,
                optional(own.on_behalf_of.map(|id| id.0)),
                self.op,
            ],
        )
    }

    /// 組は、同じ操作で作った問いのためにあり、題は、その問いの一つに書く。対象の参照は、新しい版の
    /// 並びにある
    pub(super) fn check_questions(&self) -> Result<(), StoreError> {
        let (view, own) = (DbView(self.tx), &self.results);
        for (id, title) in &own.groups {
            let all = view.group(*id)?.map(|own| own.1).unwrap_or_default();
            let title = view.text(*title)?;
            let fits = title.is_some_and(|own| {
                let of = |id: &QuestionId| Obj::from(*id) == own.of;
                own.field == Field::GroupTitle && all.iter().any(of)
            });
            if !fits {
                return Err(internal("問いの組に、問いか題が合わない"));
            }
        }
        for id in &own.new_targets {
            if !own.targets.contains(id) || self.grounded(*id)?.is_none() {
                return Err(internal("問いの対象の参照が、版の並びに合わない"));
            }
        }
        Ok(())
    }

    /// 終結した問いと、今の版の確定は、一つずつ対になる。質問返し、保留、取り下げでは、確定は増えない
    /// （WMH-14）。回答も確定も、その版を付けた履歴と一つずつ合う
    pub(super) fn judge_questions(
        &self,
        own: &mut Results,
        judged: &mut Vec<Judged>,
    ) -> Result<(), StoreError> {
        let view = DbView(self.tx);
        // 書き換えた問いの、今の版への記録か
        let now = |id: QuestionId, version: Ver| -> Result<Option<Question>, StoreError> {
            let found = match view.object(id.into())? {
                Some(Object::Question(own)) if self.written.contains_key(&id.into()) => Some(own),
                _ => None,
            };
            Ok(found.filter(|own| own.now.version.now == Some(version)))
        };
        let grounded = |all: &[RefId]| {
            let mut all = all.iter().map(|id| self.grounded(*id));
            all.try_fold(true, |fits, own| {
                Ok::<_, StoreError>(fits && own?.is_some())
            })
        };
        for new in std::mem::take(&mut own.answered) {
            let (obj, version) = (Obj::from(new.question), Some(new.version));
            let told = own
                .told_answers
                .iter()
                .position(|own| *own == (obj, version));
            if told.map(|at| own.told_answers.swap_remove(at)).is_none()
                || now(new.question, new.version)?.is_none()
                || !grounded(&new.evidence)?
            {
                return Err(internal("回答が、問いの今の版、根拠、履歴に合わない"));
            }
            judged.push(Judged::new(Decision::Answer, new.id.0, obj));
        }
        for new in std::mem::take(&mut own.concluded) {
            let (obj, by) = (Obj::from(new.question), self.act.decided_by);
            let told = own
                .told_conclusions
                .iter()
                .position(|own| *own == (obj, Some(new.version)));
            let fits = now(new.question, new.version)?.is_some_and(|own| {
                // 決める問いを、宛先でない人が確定したら、誰に代わったかを残す
                let other = own
                    .to
                    .filter(|to| own.kind == QuestionKind::Decide && *to != by);
                new.on_behalf_of == other
            });
            if told
                .map(|at| own.told_conclusions.swap_remove(at))
                .is_none()
                || !fits
                || !grounded(&new.evidence)?
            {
                return Err(internal("確定が、問いの今の版、宛先、根拠、履歴に合わない"));
            }
            judged.push(Judged::new(Decision::Conclude, new.id.0, obj));
        }
        for (obj, before) in &self.before {
            let Some(Object::Question(now)) = view.object(*obj)? else {
                continue;
            };
            let concluded = |now: &QuestionNow| match now.version.now {
                Some(version) => view.conclusion(QuestionId(obj.id), version),
                None => Ok(None),
            };
            let resolved = now.now.state == QuestionState::Resolved;
            if concluded(&now.now)?.is_some() != resolved {
                return Err(internal("終結した問いと、今の版の確定が合わない"));
            }
            let old = match before {
                Some(Object::Question(old)) if !resolved => concluded(&old.now)?,
                _ => None,
            };
            let Some(old) = old else { continue };
            let open = now.now.state == QuestionState::Open;
            match own.reviewed.remove(&(Decision::Conclude, old.id.0)) {
                None => judged.push(Judged::new(Decision::Reopen, old.id.0, *obj)),
                // 確定が付いたままなら上で断ったので、必ず新しい版になっている
                Some((Reviewed::Rejected, reason)) if open && self.turned_for(*obj, reason) => {}
                Some(_) => {
                    return Err(internal(
                        "確定を認めない結果、理由、戻した状態が、履歴に合わない",
                    ));
                }
            }
        }
        Ok(())
    }
}
