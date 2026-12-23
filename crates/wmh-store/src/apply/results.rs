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
    /// 報告ごとの、足した受入
    accepted: BTreeMap<Obj, Acceptance>,
    /// 報告ごとの、取り消した受入と理由
    ended: BTreeMap<Obj, (AcceptanceId, Option<TextId>)>,
    /// 報告ごとの、差し戻しか取り消しの記録
    pub(super) returned: BTreeMap<Obj, (ReturnKind, TextId)>,
    /// 代理の記録
    proxies: Vec<Proxy>,
    /// この操作の前まで有効だった代理の受入を、判断した人が確かめた結果と理由
    reviewed: BTreeMap<AcceptanceId, (Reviewed, Option<TextId>)>,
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
        self.proxies.push(own.clone());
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
        self.results.accepted.insert(own.report.into(), own.clone());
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
        let ended = report.into_iter().map(|own| (own.into(), (id, reason)));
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
        if let Some(id) = accepted {
            self.results.reviewed.insert(id, (result, reason));
        }
        if accepted.is_none() || result == Reviewed::Confirmed {
            self.noted.extend(reason.map(|id| (id, obj)));
        }
        Ok(())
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
        let mut told: Vec<(Obj, Option<Value>, Option<Value>)> = Vec::new();
        for new in &own.versions {
            let obj = Obj::from(new.artifact);
            // 実行が作った版は、その実行の報告と一緒に登録する。報告に挙げる新しい版は、どれもそう
            let listed = (new.artifact, new.version);
            let runs = reports.iter().filter(|own| own.artifacts.contains(&listed));
            let runs: BTreeSet<RunId> = runs.map(|own| own.run).collect();
            let now = view.object(obj)?.as_ref().and_then(facts);
            let state = State::Artifact(new.availability);
            if now.is_none_or(|own| own.1 == Some(new.version) && own.0 != state)
                || runs != new.made_by.into_iter().collect()
            {
                return Err(internal(
                    "成果物の版が、今の状態か、作った実行の報告に合わない",
                ));
            }
            // 作った元にする成果物の版は、操作の前からあるもの
            for id in &new.made_from {
                let Some((_, _, Ref::Wmh(to, at, _))) = view.reference(*id)? else {
                    continue;
                };
                if to.kind != Kind::Artifact {
                    continue;
                }
                let found = match at {
                    Some(at) => view.has_version(to, at)?,
                    None => view.object(to)?.is_some(),
                };
                let fresh = own
                    .versions
                    .iter()
                    .any(|own| to == own.artifact.into() && at.is_none_or(|at| at == own.version));
                if !found || fresh {
                    return Err(internal("成果物の版が、操作の前にない版を元にしている"));
                }
            }
            // 作ったときの版は `created` に含まれる
            if let Some(Some(before)) = self.before.get(&obj) {
                let last = told.iter().rev().find(|(own, ..)| *own == obj);
                let from = match last {
                    Some((_, _, to)) => to.clone(),
                    None => version_of(Some(before)).now.map(Value::Version),
                };
                told.push((obj, from, Some(Value::Version(new.version))));
            }
        }
        // 順序は、一つの成果物の中だけで比べる
        told.sort_by_key(|own| own.0);
        own.told_versions.sort_by_key(|own| own.0);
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

    /// 受入、差し戻し、取り消しは、報告の移り変わりごとに、対になる行、履歴の理由、作業の行き先と、
    /// 一つずつ合う（WMH-3、18）。余った行も断る。作業の元の状態は、報告の元の状態で決まっている
    pub(super) fn check_judgements(&mut self) -> Result<(), StoreError> {
        use ReportState::{Accepted, Corrected, Pending, Recorded, Returned};
        let view = DbView(self.tx);
        let mut own = std::mem::take(&mut self.results);
        let mut judged = Vec::new();
        for (obj, before) in &self.before {
            let (Some(Object::Report(old)), Some(Object::Report(now))) =
                (before, view.object(*obj)?)
            else {
                continue;
            };
            let rows = (
                own.accepted.remove(obj),
                own.ended.remove(obj),
                own.returned.remove(obj),
            );
            // 判断とその記録のある行、理由、作業の行き先
            let (judgement, reason, to) = match ((old.now.state, now.now.state), rows) {
                ((Pending, Accepted), (Some(new), None, None)) if self.accepts(&new, &now) => {
                    (Some((Decision::Accept, new.id.0)), None, TaskState::Done)
                }
                ((Pending, Returned), (None, None, Some((ReturnKind::Returned, reason)))) => {
                    let judgement = Some((Decision::Return, now.id.0));
                    (judgement, Some(reason), TaskState::InProgress)
                }
                // 認めたばかりの受入は、同じ操作では取り消せない
                (
                    (Accepted, Returned),
                    (None, Some((id, reason)), Some((ReturnKind::Withdrawn, told))),
                ) if reason == Some(told) && !own.reviewed.contains_key(&id) => {
                    let judgement = Some((Decision::Correct, id.0));
                    (judgement, reason, TaskState::InProgress)
                }
                // 受入待ちに戻すのは、代理の受入を、判断した人が認めないときだけ
                ((Accepted, Pending), (None, Some((id, reason)), None))
                    if own.reviewed.remove(&id) == Some((Reviewed::Rejected, reason)) =>
                {
                    (None, reason, TaskState::InReview)
                }
                ((Pending, Corrected | Recorded), (None, None, None)) => continue,
                ((old, now), (None, None, None)) if old == now => continue,
                _ => {
                    return Err(internal(
                        "報告の移り変わりが、受入か差し戻しの記録に合わない",
                    ));
                }
            };
            let told = self.reasoned.iter();
            let told = told.filter(|(_, kind, on)| (*kind, *on) == (EventKind::Acceptance, *obj));
            let task = view.object(now.task.into())?;
            if !told.map(|(id, ..)| *id).eq(reason)
                || task.as_ref().and_then(state_of) != Some(State::Task(to))
            {
                return Err(internal(
                    "受入か差し戻しが、履歴の理由か作業の状態に合わない",
                ));
            }
            judged.extend(judgement.map(|own| (own, now, version_of(task.as_ref()).now)));
        }
        own.reviewed.retain(|_, own| own.0 == Reviewed::Rejected);
        let left = (own.accepted.len(), own.ended.len(), own.returned.len());
        if (left, own.reviewed.len()) != ((0, 0, 0), 0) {
            return Err(internal("受入か差し戻しの記録に、報告の移り変わりがない"));
        }
        self.check_proxies(&own.proxies, &judged)
    }

    /// 受入は、報告に挙げた成果物のすべてと、判断した人が実行したか記録したものかに合う（WMH-1、22）
    fn accepts(&self, new: &Acceptance, report: &Report) -> bool {
        let mine = [report.executor, report.made.by].contains(&self.act.decided_by);
        new.artifacts == report.artifacts && new.own_result == mine
    }

    /// 代理の操作には、確かめを待つ記録が、判断ごとに一つある。代理でない操作にはない（WMH-25）。
    /// 報告の判断のほかは、保存の側では見分けられないので、数だけを照らす。対象ごとに判断するのは、
    /// 公開範囲だけ
    fn check_proxies(
        &self,
        proxies: &[Proxy],
        judged: &[((Decision, Ulid), Report, Option<Ver>)],
    ) -> Result<(), StoreError> {
        let of_report = [Decision::Accept, Decision::Return, Decision::Correct];
        let fits = match (judged, proxies) {
            (_, []) => self.act.by == self.act.decided_by,
            _ if self.act.by == self.act.decided_by => false,
            ([((decision, record), report, version)], [own]) => {
                let (accept, task) = (*decision == Decision::Accept, report.task.into());
                // 実行した本人が受入を記録したら、必ず印を付ける。本人が任せた相手かは、規則が決める
                let marked = own.own_result || self.act.by != report.executor;
                (own.decision, own.record) == (*decision, Some(*record))
                    && (own.obj, own.version) == (task, *version)
                    && if accept { marked } else { !own.own_result }
            }
            ([], all) => {
                let objs: BTreeSet<Obj> = all.iter().map(|own| own.obj).collect();
                let each = all.iter().all(|own| own.decision == Decision::Audience);
                (all.len() == 1 || each && objs.len() == all.len())
                    && !all
                        .iter()
                        .any(|own| own.own_result || of_report.contains(&own.decision))
            }
            _ => false,
        };
        match fits {
            true => Ok(()),
            false => Err(internal("代理の判断に、確かめを待つ記録が一つずつない")),
        }
    }
}
