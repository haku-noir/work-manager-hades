//! 成果物とその版、取り込み、受入と、代理の記録を当てる。

use super::*;

/// この操作で書いた行と、履歴に残したもの。全部を当ててから、一つずつ照らす
#[derive(Default)]
pub(super) struct Results {
    versions: Vec<ArtifactVersion>,
    /// 履歴に残した、前の版と新しい版
    told_versions: Vec<(Obj, Option<Value>, Option<Value>)>,
    integrated: Vec<(Obj, Option<Ver>)>,
    told_integrated: Vec<(Obj, Option<Ver>)>,
    /// 成果物から足した、作った元と、取り込んだ後の版の参照。並びと記録が挙げたものと照らす
    refs: Vec<RefId>,
    named: Vec<RefId>,
    accepted: Vec<Acceptance>,
    /// 取り消した受入と、その報告、理由
    ended: Vec<(AcceptanceId, ReportId, Option<TextId>)>,
    /// 代理で記録した受入
    proxies: Vec<(Option<Ulid>, Obj, Option<Ver>)>,
    /// 認めないとした受入のうち、この操作の前まで有効だったものと、理由
    rejected: Vec<(AcceptanceId, Option<TextId>)>,
}

impl Results {
    pub(super) fn refer(&mut self, id: RefId, from: Obj, role: Role) {
        if from.kind == Kind::Artifact && matches!(role, Role::MadeFrom | Role::IntegratedAs) {
            self.refs.push(id);
        }
    }

    pub(super) fn tell(&mut self, event: &Event) {
        match event.kind {
            EventKind::Version if event.obj.kind == Kind::Artifact => {
                let (from, to) = (event.from.clone(), event.to.clone());
                self.told_versions.push((event.obj, from, to));
            }
            EventKind::Integration => self.told_integrated.push((event.obj, event.version)),
            _ => {}
        }
    }

    pub(super) fn propose(&mut self, own: &Proxy) {
        if own.decision == Decision::Accept {
            self.proxies.push((own.record, own.obj, own.version));
        }
    }
}

impl Writer<'_> {
    /// `made` は、作った操作と種類
    pub(super) fn artifact(
        &mut self,
        id: ArtifactId,
        made: Option<(&Act, TextId)>,
        now: &ArtifactNow,
    ) -> Result<(), StoreError> {
        let obj = Obj::from(id);
        let state = (now.availability.name(), now.version);
        let mut columns = self.held(obj, &now.held, (now.title, now.summary), state);
        if let Some((_, kind)) = made {
            self.uses(Some(kind), obj, Field::ArtifactKind);
            columns.push(("kind", kind.0.to_string().into()));
        }
        let made = made.map(|own| own.0);
        self.save(obj, "artifacts", made, now.held.rev, columns)
    }

    pub(super) fn artifact_version(&mut self, own: &ArtifactVersion) -> Result<(), StoreError> {
        self.same_act(&own.act)?;
        let (obj, artifact) = (Obj::from(own.artifact), own.artifact.0.to_string());
        self.remember(obj)?;
        self.versions.push((obj, own.version));
        self.uses(own.place, obj, Field::Place);
        self.uses(own.digest, obj, Field::Digest);
        for (no, id) in own.made_from.iter().enumerate() {
            self.write(
                "INSERT INTO artifact_made_from(artifact, version, no, ref)
                 VALUES (?1, ?2, ?3, ?4)",
                params![artifact, own.version.number(), no as i64, id.0.to_string()],
            )?;
        }
        self.results.named.extend(&own.made_from);
        self.results.versions.push(own.clone());
        self.write(
            "INSERT INTO artifact_versions(artifact, version, place, digest, availability, made_by,
                                           op_id)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                artifact,
                own.version.number(),
                text_id(own.place),
                text_id(own.digest),
                own.availability.name(),
                optional(own.made_by.map(|id| id.0)),
                self.op,
            ],
        )
    }

    pub(super) fn integration(
        &mut self,
        (artifact, version): (ArtifactId, Ver),
        into: TextId,
        integrated: RefId,
        act: &Act,
    ) -> Result<(), StoreError> {
        self.same_act(act)?;
        self.uses(Some(into), artifact.into(), Field::IntegrateInto);
        self.results.named.push(integrated);
        let own = (artifact.into(), Some(version));
        self.results.integrated.push(own);
        self.write(
            "INSERT INTO integrations(artifact, version, into_text, integrated, op_id)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                artifact.0.to_string(),
                version.number(),
                into.0.to_string(),
                integrated.0.to_string(),
                self.op,
            ],
        )
    }

    /// 受入。報告と同じ版で受け入れたかは、表の制約が守る（WMH-1）
    pub(super) fn acceptance(&mut self, own: &Acceptance) -> Result<(), StoreError> {
        self.same_act(&own.act)?;
        self.uses(own.note, own.report.into(), Field::Note);
        self.results.accepted.push(own.clone());
        self.write(
            "INSERT INTO acceptances(id, task, task_version, report, report_version, meets_current,
                                     own_result, by_entrusted, note, op_id)
             VALUES (?1, ?2, ?3, ?4, (SELECT task_version FROM reports WHERE id = ?4), ?5, ?6, ?7,
                     ?8, ?9)",
            params![
                own.id.0.to_string(),
                own.task.0.to_string(),
                own.task_version.number(),
                own.report.0.to_string(),
                own.meets_current,
                own.own_result,
                own.by_entrusted,
                text_id(own.note),
                self.op,
            ],
        )
    }

    pub(super) fn end_acceptance(
        &mut self,
        id: AcceptanceId,
        reason: Option<TextId>,
        act: &Act,
    ) -> Result<(), StoreError> {
        self.same_act(act)?;
        let own = id.0.to_string();
        self.write(
            "UPDATE acceptances SET ended_op = ?2, end_reason = ?3
             WHERE id = ?1 AND ended_op IS NULL",
            params![own, self.op, text_id(reason)],
        )?;
        let sql = "SELECT report FROM acceptances WHERE id = ?1";
        let report = DbView(self.tx).all(sql, [own], |row| Ok(ReportId(ulid(row, "report")?)))?;
        let ended = report.into_iter().map(|report| (id, report, reason));
        self.results.ended.extend(ended);
        Ok(())
    }

    /// 代理の記録を、判断した人が自分で確かめた結果（WMH-25）
    pub(super) fn review(
        &mut self,
        id: ProxyId,
        result: Reviewed,
        reason: Option<TextId>,
        act: &Act,
    ) -> Result<(), StoreError> {
        self.same_act(act)?;
        let own = id.0.to_string();
        self.write(
            "UPDATE proxy_reviews SET ended_op = ?2, result = ?3, end_reason = ?4
             WHERE id = ?1 AND ended_op IS NULL",
            params![own, self.op, result.name(), text_id(reason)],
        )?;
        // 受入なら、この操作の前に取り消されていたかも読む
        let found = DbView(self.tx).all(
            "SELECT decided_by, decision, obj_kind, obj_id, record, before.ended_op IS NULL AS live
             FROM proxy_reviews own JOIN acts USING (op_id)
             LEFT JOIN acceptances before ON before.id = record AND before.ended_op <> ?2
             WHERE own.id = ?1",
            [&own, self.op],
            |row| {
                let obj = Obj {
                    kind: named(row, "obj_kind", Kind::from_name)?,
                    id: ulid(row, "obj_id")?,
                };
                let decision = named(row, "decision", Decision::from_name)?;
                let record = optional_ulid(row, "record")?.map(AcceptanceId);
                let accepted = record.filter(|_| decision == Decision::Accept);
                let live: bool = row.get("live")?;
                let by = ActorId(ulid(row, "decided_by")?);
                Ok((by, obj, accepted.filter(|_| live)))
            },
        )?;
        let Some((by, obj, accepted)) = found.into_iter().next() else {
            return Err(internal("代理の記録の、元の操作がない"));
        };
        if (self.act.by, self.act.decided_by) != (by, by) {
            return Err(internal("代理の記録を、判断した人でない人が確かめた"));
        }
        match accepted {
            Some(id) if result == Reviewed::Rejected => self.results.rejected.push((id, reason)),
            _ => self.noted.extend(reason.map(|id| (id, obj))),
        }
        Ok(())
    }

    /// 報告の受入の履歴に付けた理由
    pub(super) fn accepting_reasons(&self, report: Obj) -> Vec<TextId> {
        let own = self.reasoned.iter();
        let own = own.filter(|(_, kind, on)| (*kind, *on) == (EventKind::Acceptance, report));
        own.map(|(id, ..)| *id).collect()
    }

    /// 成果物の版は、今の状態、作った実行の報告、作った元の参照、履歴と、取り込みの記録は、参照と
    /// 履歴と、一つずつ合う
    pub(super) fn check_artifacts(&mut self) -> Result<(), StoreError> {
        let view = DbView(self.tx);
        let mut reports = Vec::new();
        for (obj, before) in &self.before {
            if let (None, Some(Object::Report(own))) = (before, view.object(*obj)?) {
                reports.push(own);
            }
        }
        let own = &mut self.results;
        let mut told = Vec::new();
        for new in &own.versions {
            let obj = Obj::from(new.artifact);
            // 実行が作った版は、その実行の報告と一緒に登録する
            let listed = |run| {
                let mut reports = reports.iter().filter(|own| own.run == run);
                reports.any(|own| own.artifacts.contains(&(new.artifact, new.version)))
            };
            let state = view.object(obj)?.as_ref().and_then(state_of);
            let fits = state == Some(State::Artifact(new.availability));
            if !fits || !new.made_by.is_none_or(listed) {
                return Err(internal(
                    "成果物の版が、今の状態か、作った実行の報告に合わない",
                ));
            }
            // 同じ操作で足した版どうしや、自分自身を元にしない
            for id in &new.made_from {
                let fresh = match view.reference(*id)? {
                    Some((_, _, Ref::Wmh(to, at, _))) => own.versions.iter().any(|own| {
                        to == own.artifact.into() && at.is_none_or(|at| at == own.version)
                    }),
                    _ => false,
                };
                if fresh {
                    return Err(internal("成果物の版が、同じ操作で足した版を元にしている"));
                }
            }
            // 作ったときの版は `created` に含まれる
            if let Some(Some(before)) = self.before.get(&obj) {
                let [from, to] = [version_of(Some(before)).now, Some(new.version)];
                told.push((obj, from.map(Value::Version), to.map(Value::Version)));
            }
        }
        if told != own.told_versions {
            return Err(internal("成果物の版が、履歴に合わない"));
        }
        own.refs.sort();
        own.named.sort();
        own.integrated.sort();
        own.told_integrated.sort();
        let updated = |(obj, _): &(Obj, _)| self.written.contains_key(obj);
        if own.refs != own.named
            || own.integrated != own.told_integrated
            || !own.integrated.iter().all(updated)
        {
            return Err(internal("成果物の参照か取り込みが、記録か履歴に合わない"));
        }
        Ok(())
    }

    /// 受入の始まりと終わりは、報告の状態、履歴、代理の記録と、一つずつ合う。作業の状態とは
    /// [`Writer::check_tasks`] で照らす（WMH-3）
    pub(super) fn check_acceptances(&self) -> Result<(), StoreError> {
        let (view, own) = (DbView(self.tx), &self.results);
        let accepted = |object: Option<&Object>| {
            object.and_then(state_of) == Some(State::Report(ReportState::Accepted))
        };
        let (mut began, mut left) = (BTreeSet::new(), BTreeMap::new());
        for (obj, before) in &self.before {
            let now = view.object(*obj)?;
            match (accepted(before.as_ref()), accepted(now.as_ref())) {
                (false, true) => drop(began.insert(*obj)),
                (true, false) => drop(left.insert(*obj, now.as_ref().and_then(state_of))),
                _ => {}
            }
        }
        for new in &own.accepted {
            let obj = Obj::from(new.report);
            let listed = match view.object(obj)? {
                Some(Object::Report(own)) => own.artifacts == new.artifacts,
                _ => false,
            };
            if !began.remove(&obj) || !listed || !self.accepting_reasons(obj).is_empty() {
                return Err(internal("受入が、報告か履歴に合わない"));
            }
        }
        let mut rejected = own.rejected.clone();
        for (id, report, reason) in &own.ended {
            let obj = Obj::from(*report);
            let fits = match left.remove(&obj).flatten() {
                Some(State::Report(ReportState::Returned)) => {
                    let returned = self.returned.get(&obj);
                    returned.is_some_and(|own| Some(own.1) == *reason)
                }
                // 受入待ちに戻すのは、代理の受入を、判断した人が認めないときだけ
                Some(State::Report(ReportState::Pending)) => {
                    let at = rejected.iter().position(|own| *own == (*id, *reason));
                    at.map(|at| rejected.swap_remove(at)).is_some()
                }
                _ => false,
            };
            if !fits || self.accepting_reasons(obj) != Vec::from_iter(*reason) {
                return Err(internal(
                    "受入の取り消しが、報告、代理の記録、履歴に合わない",
                ));
            }
        }
        if !(began.is_empty() && left.is_empty() && rejected.is_empty()) {
            return Err(internal("受入か、その取り消しの記録がない"));
        }
        let proxies = own.accepted.iter().map(|own| {
            let (record, task) = (Some(own.id.0), Obj::from(own.task));
            (record, task, Some(own.task_version))
        });
        let mut proxies = proxies.collect::<Vec<_>>();
        proxies.retain(|_| self.act.by != self.act.decided_by);
        match own.proxies == proxies {
            true => Ok(()),
            false => Err(internal("代理の受入に、確かめを待つ記録が一つずつない")),
        }
    }
}
