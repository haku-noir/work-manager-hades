//! 成果物とその版、取り込み、受入と、代理の記録を当てる。

use super::*;

/// この操作で書いた行と、履歴に残したもの。全部を当ててから、一つずつ照らす
#[derive(Default)]
pub(super) struct Results {
    versions: Vec<ArtifactVersion>,
    integrated: Vec<(Obj, Option<Ver>)>,
    told_integrated: Vec<(Obj, Option<Ver>)>,
    /// 成果物から足した、作った元と取り込んだ後の版の参照と、目標と問いから足した根拠。並びと記録が
    /// 挙げたものと照らす
    refs: Vec<RefId>,
    named: Vec<RefId>,
    /// 報告ごとの、足した受入
    accepted: BTreeMap<Obj, Acceptance>,
    /// 報告ごとの、取り消した受入と理由
    ended: BTreeMap<Obj, (AcceptanceId, Option<TextId>)>,
    /// 報告ごとの、差し戻しか取り消しの記録
    pub(super) returned: BTreeMap<Obj, (ReturnKind, TextId)>,
    /// 足した評価と、その履歴
    pub(super) assessed: Vec<Assessment>,
    pub(super) told_assessed: Vec<(Obj, Option<Ver>)>,
    /// 目標ごとの、足した達成とその版
    pub(super) achieved: BTreeMap<Obj, (AchievementId, Ver)>,
    /// 目標ごとの、取り消した達成と理由
    pub(super) reopened: BTreeMap<Obj, (AchievementId, Option<TextId>)>,
    /// 足した問いの組と、その題
    pub(super) groups: Vec<(GroupId, TextId)>,
    /// 問いから足した対象の参照と、足した版に並べた参照
    pub(super) new_targets: Vec<RefId>,
    pub(super) targets: BTreeSet<RefId>,
    /// 足した回答と、その履歴
    pub(super) answered: Vec<Answer>,
    pub(super) told_answers: Vec<(Obj, Option<Ver>)>,
    /// 足した確定と、終結した履歴
    pub(super) concluded: Vec<Conclusion>,
    pub(super) told_conclusions: Vec<(Obj, Option<Ver>)>,
    /// 公開範囲の履歴のある対象と、ほかの履歴のある対象
    spread: BTreeSet<Obj>,
    moved: BTreeSet<Obj>,
    /// 代理の記録
    proxies: Vec<Proxy>,
    /// この操作の前まで有効だった代理の判断の行を、判断した人が確かめた結果と理由。IDは、判断の種類が
    /// 違えば重なりうる
    pub(super) reviewed: BTreeMap<(Decision, Ulid), (Reviewed, Option<TextId>)>,
}

/// 保存の側で見分けられる判断と、代理なら付ける記録
pub(super) struct Judged {
    decision: Decision,
    /// 判断の記録のある行
    record: Ulid,
    obj: Obj,
    /// 受入なら、受け入れた報告を、実行した人と記録した人
    makers: Option<[ActorId; 2]>,
}

impl Judged {
    pub(super) fn new(decision: Decision, record: Ulid, obj: Obj) -> Self {
        let makers = None;
        Self {
            decision,
            record,
            obj,
            makers,
        }
    }
}

impl Results {
    pub(super) fn refer(&mut self, id: RefId, from: Obj, role: Role) {
        if matches!(
            (from.kind, role),
            (Kind::Artifact, Role::MadeFrom | Role::IntegratedAs)
                | (Kind::Goal | Kind::Question, Role::Evidence)
        ) {
            self.refs.push(id);
        }
        if (from.kind, role) == (Kind::Question, Role::Target) {
            self.new_targets.push(id);
        }
    }

    pub(super) fn tell(&mut self, event: &Event) {
        let resolved = Some(Value::State(State::Question(QuestionState::Resolved)));
        let own = (event.obj, event.version);
        match event.kind {
            EventKind::Answer => self.told_answers.push(own),
            EventKind::Assessment => self.told_assessed.push(own),
            EventKind::Integration => self.told_integrated.push(own),
            EventKind::State if event.to == resolved && event.from != resolved => {
                self.told_conclusions.push(own);
            }
            _ => {}
        }
        match event.kind {
            EventKind::Visibility => self.spread.insert(event.obj),
            _ => self.moved.insert(event.obj),
        };
    }

    /// 記録に挙げた根拠
    pub(super) fn name(&mut self, evidence: &[RefId]) {
        self.named.extend(evidence);
    }

    pub(super) fn assess(&mut self, own: &Assessment) {
        self.named.extend(own.evidence.iter().map(|own| own.0));
        self.assessed.push(own.clone());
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
        let report = self.end_judgement("acceptances", "report", id.0, reason, act)?;
        let report = ReportId(report).into();
        self.results.ended.insert(report, (id, reason));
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
        let found = DbView(self.tx).all(
            "SELECT decided_by, decision, obj_kind, obj_id, record
             FROM proxy_reviews JOIN acts USING (op_id) WHERE id = ?1",
            [&own],
            |row| {
                let obj = Obj {
                    kind: named(row, "obj_kind", Kind::from_name)?,
                    id: ulid(row, "obj_id")?,
                };
                let decision = named(row, "decision", Decision::from_name)?;
                let record = optional_ulid(row, "record")?;
                Ok((ActorId(ulid(row, "decided_by")?), obj, decision, record))
            },
        )?;
        let Some((by, obj, decision, record)) = found.into_iter().next() else {
            return Err(internal("代理の記録の、元の操作がない"));
        };
        if (self.act.by, self.act.decided_by) != (by, by) {
            return Err(internal("代理の記録を、判断した人でない人が確かめた"));
        }
        // 終わらせられる判断の行が、この操作の前まで有効だったか
        let table = match decision {
            Decision::Accept => Some("acceptances"),
            Decision::Achieve => Some("achievements"),
            _ => None,
        };
        let mut live = None;
        if let (Decision::Conclude, Some(id)) = (decision, record) {
            // 確定は、問いがその版のまま終結している間、有効
            self.remember(obj)?;
            let version = version_of(self.before[&obj].as_ref()).now;
            let sql = "SELECT version FROM conclusions WHERE id = ?1 AND question = ?2";
            let own = [id.to_string(), obj.id.to_string()];
            let of = DbView(self.tx).all(sql, own, |row| Ok(Ver::new(row.get("version")?)))?;
            live = (of == [version]).then_some(id);
        }
        if let (Some(table), Some(id)) = (table, record) {
            let sql = format!("SELECT ended_op FROM {table} WHERE id = ?1 AND ended_op <> ?2");
            let ended = DbView(self.tx).all(&sql, [&id.to_string(), self.op], |_| Ok(()))?;
            live = ended.is_empty().then_some(id);
        }
        if live.is_some() && result == Reviewed::Rejected && reason.is_none() {
            return Err(internal("有効な判断を認めないのに、理由がない"));
        }
        self.results
            .reviewed
            .extend(live.map(|id| ((decision, id), (result, reason))));
        if live.is_none() || result == Reviewed::Confirmed {
            self.noted.extend(reason.map(|id| (id, obj)));
        }
        Ok(())
    }

    /// 成果物の版は、今の状態、作った実行の報告、作った元の参照と、取り込みの記録は、参照と履歴と、
    /// 一つずつ合う
    pub(super) fn check_artifacts(&mut self) -> Result<(), StoreError> {
        let view = DbView(self.tx);
        let mut reports = Vec::new();
        for (obj, before) in &self.before {
            if let (None, Some(Object::Report(own))) = (before, view.object(*obj)?) {
                reports.push(own);
            }
        }
        for new in &self.results.versions {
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
                if to.kind == Kind::Artifact && !self.kept(to, at)? {
                    return Err(internal("成果物の版が、操作の前にない版を元にしている"));
                }
            }
        }
        let own = &mut self.results;
        own.refs.sort();
        own.named.sort();
        own.integrated.sort();
        own.told_integrated.sort();
        let updated = |(obj, _): &(Obj, _)| self.written.contains_key(obj);
        if own.refs != own.named
            || own.integrated != own.told_integrated
            || !own.integrated.iter().all(updated)
        {
            return Err(internal(
                "成果物か目標の参照か、取り込みが、記録か履歴に合わない",
            ));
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
                ) if reason == Some(told)
                    && !own.reviewed.contains_key(&(Decision::Accept, id.0)) =>
                {
                    let judgement = Some((Decision::Correct, id.0));
                    (judgement, reason, TaskState::InProgress)
                }
                // 受入待ちに戻すのは、代理の受入を、判断した人が認めないときだけ
                ((Accepted, Pending), (None, Some((id, reason)), None))
                    if own.reviewed.remove(&(Decision::Accept, id.0))
                        == Some((Reviewed::Rejected, reason)) =>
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
            let task = view.object(now.task.into())?;
            if !self.turned_for(*obj, reason)
                || task.as_ref().and_then(state_of) != Some(State::Task(to))
            {
                return Err(internal(
                    "受入か差し戻しが、履歴の理由か作業の状態に合わない",
                ));
            }
            judged.extend(judgement.map(|(decision, record)| Judged {
                makers: (decision == Decision::Accept).then_some([now.executor, now.made.by]),
                ..Judged::new(decision, record, now.task.into())
            }));
        }
        self.judge_goals(&mut own, &mut judged)?;
        self.judge_questions(&mut own, &mut judged)?;
        own.reviewed.retain(|_, own| own.0 == Reviewed::Rejected);
        let left = [
            own.accepted.len(),
            own.ended.len(),
            own.returned.len(),
            own.told_assessed.len(),
            own.achieved.len(),
            own.reopened.len(),
            own.told_answers.len(),
            own.told_conclusions.len(),
            own.reviewed.len(),
        ];
        if left != [0; 9] {
            return Err(internal("判断の記録に、対象の移り変わりがない"));
        }
        self.check_proxies(&own, &judged)
    }

    /// 受入は、報告に挙げた成果物のすべてと、判断した人が実行したか記録したものかに合う（WMH-1、22）
    fn accepts(&self, new: &Acceptance, report: &Report) -> bool {
        let mine = [report.executor, report.made.by].contains(&self.act.decided_by);
        new.artifacts == report.artifacts && new.own_result == mine
    }

    /// 代理の操作には、確かめを待つ記録がある。代理でない操作にはない（WMH-25）。記録は、操作で変えた対象の
    /// 今の版に付け、一つの対象に一つまで。二つ以上あるのは、公開範囲と、まとめて扱う問いだけ。
    /// 保存の側で見分けられる判断なら、判断の行とも一つずつ合う
    fn check_proxies(&self, own: &Results, judged: &[Judged]) -> Result<(), StoreError> {
        use Decision::{Accept, Achieve, Answer, Assess, Audience, Conclude, Correct, Return};
        let known = [Accept, Return, Correct, Assess, Achieve, Answer, Conclude];
        let (view, all) = (DbView(self.tx), &own.proxies[..]);
        if (self.act.by == self.act.decided_by) != all.is_empty() {
            return Err(internal("代理の操作と、確かめを待つ記録の有無が合わない"));
        }
        if all.is_empty() {
            return Ok(());
        }
        let objs: BTreeSet<Obj> = all.iter().map(|own| own.obj).collect();
        if objs.len() != all.len() {
            return Err(internal("同じ対象に、代理の記録が二つある"));
        }
        for proxy in all {
            // 結んだ相手だけの公開範囲が変わったときは、変わらなかった最初の対象に付ける
            let spread = all.len() == 1 && proxy.decision == Audience && !own.spread.is_empty();
            if !self.written.contains_key(&proxy.obj) && !spread {
                return Err(internal("代理の記録の対象を、変えていない"));
            }
            let now = view.object(proxy.obj)?.as_ref().and_then(facts);
            if now.is_none_or(|now| now.1 != proxy.version) {
                return Err(internal("代理の記録の版が、対象の今の版でない"));
            }
        }
        // 公開範囲が伝わっただけの問いには、付けない
        let mut asked = self.written.keys().filter(|obj| {
            let passed = own.spread.contains(obj) && !own.moved.contains(obj);
            obj.kind == Kind::Question && !passed
        });
        if !asked.all(|obj| objs.contains(obj)) {
            return Err(internal("代理で変えた問いと、代理の記録の対象が合わない"));
        }
        let fits = |judged: &Judged, own: &Proxy| {
            // 実行した本人か、報告を記録した人が受入を記録したら、必ず印を付ける。本人が任せた相手かは、規則が決める
            let marked = match judged.makers {
                Some(makers) => own.own_result || !makers.contains(&self.act.by),
                None => !own.own_result,
            };
            let row = (own.decision, own.record, own.obj);
            row == (judged.decision, Some(judged.record), judged.obj) && marked
        };
        let paired = |judged| all.iter().any(|own| fits(judged, own));
        let noted = |own: &Proxy| {
            judged.iter().any(|judged| fits(judged, own))
                || !own.own_result && !known.contains(&own.decision)
        };
        let several = all.iter().all(|own| own.decision == Audience)
            || objs.iter().all(|obj| obj.kind == Kind::Question);
        match judged.iter().all(paired) && all.iter().all(noted) && (all.len() == 1 || several) {
            true => Ok(()),
            false => Err(internal("代理の判断に、確かめを待つ記録が一つずつない")),
        }
    }
}
