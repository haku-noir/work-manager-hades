//! メモリの上の世界と、無作為の操作の列。
//!
//! 公開している名前だけで書く。保存の側の試験も、このファイルをそのまま読み込み、同じ列を
//! 流して、答えと状態を比べる。

#![allow(dead_code, reason = "読み込む側ごとに、使うものが違う")]

use std::{
    collections::{BTreeMap, BTreeSet},
    convert::Infallible,
    string::{String, ToString},
    sync::OnceLock,
    vec::Vec,
};

use proptest::{
    collection::vec as many,
    prelude::*,
    strategy::ValueTree,
    test_runner::{Config, RngAlgorithm, TestRng, TestRunner},
};
use wmh_rules::{change::*, ids::*, refs::*, reject::*, rows::*, *};

/// まだ決めていない操作ID。
pub const UNNAMED: OpId = OpId(Ulid::from_bits(7));

/// 1から順に数えるID。
#[derive(Clone)]
pub struct Counter(pub u128);

impl Ids for Counter {
    fn next(&mut self) -> Ulid {
        self.0 += 1;
        Ulid::from_bits(self.0)
    }
}

/// メモリの上の世界。変更を当てるだけで、判断しない。
#[derive(Clone)]
pub struct World {
    pub objects: BTreeMap<Obj, Object>,
    pub texts: BTreeMap<TextId, NewText>,
    /// 外していない参照。
    pub refs: BTreeMap<RefId, (Obj, Role, Ref<TextId>)>,
    /// 外した参照。
    pub removed: BTreeMap<RefId, (Obj, Role, Ref<TextId>)>,
    /// 当てた変更のすべて。
    pub changes: Vec<Change>,
    pub ids: Counter,
    /// 渡した権利と許可と、まだ取り消していないか。
    pub handed: BTreeMap<Ulid, (Handed, bool)>,
    /// 一度でも任せた組。
    pub entrusted: Vec<(ActorId, ActorId)>,
    /// 達成条件の改訂ごとの、必要な子。
    pub criteria: BTreeMap<(CriterionId, u32), (TextId, Vec<GoalId>)>,
    pub goal_versions: BTreeMap<(GoalId, Ver), GoalDef>,
    pub question_versions: BTreeMap<(QuestionId, Ver), QuestionDef>,
    /// 組と、その題。
    pub groups: BTreeMap<GroupId, TextId>,
    pub answers: Vec<Answer>,
    pub conclusions: Vec<Conclusion>,
    /// TaskとGoalの結び付き。
    pub task_goals: Vec<(TaskId, GoalId)>,
    pub project_links: Vec<(ProjectId, Obj)>,
    pub question_links: Vec<(QuestionId, Node)>,
    pub artifact_versions: Vec<ArtifactVersion>,
    /// 文書の版ごとの、本文と注記。
    pub doc_versions: BTreeMap<(DocId, Ver), (TextId, Option<TextId>)>,
    pub task_versions: BTreeMap<(TaskId, Ver), TaskDef>,
    /// 待つ側、先のTask、登録した時の取り込み先。
    pub dependencies: Vec<(TaskId, TaskId, Option<TextId>)>,
    /// 待つ理由と、まだ外していないか。
    pub waits: BTreeMap<WaitId, (Wait, bool)>,
    /// 受入と、まだ取り消していないか。
    pub acceptances: BTreeMap<AcceptanceId, (Acceptance, bool)>,
    pub integrations: Vec<(ArtifactId, Ver, TextId, RefId)>,
    /// 条件の評価。後のものほど新しい。
    pub assessments: Vec<Assessment>,
    /// 達成と、まだ取り消していないか。
    pub achievements: BTreeMap<AchievementId, (GoalId, Ver, bool)>,
    /// 本文が消された報告と文書の版、実体が失われた成果物の版。
    pub lost: BTreeSet<(Obj, Option<Ver>)>,
    /// 消された文章。
    pub erased: BTreeSet<TextId>,
    /// 代理の記録と、判断した人が確かめた結果。
    pub proxies: BTreeMap<ProxyId, (Proxy, Option<Reviewed>)>,
    /// 対象ごとの、状態が移った履歴。直接置いた分の操作は [`UNNAMED`] とする。
    pub turned: BTreeMap<Obj, Vec<Turned>>,
    /// 対象ごとの、更新日時になる操作。直接置いた分は持たない。
    pub updated: BTreeMap<Obj, OpId>,
    /// Taskが作業中に入った時の版。履歴ではなく、Taskの状態の変わり方から求める。
    pub entered: BTreeMap<TaskId, Ver>,
    /// 対象と操作ごとの履歴。
    pub told: BTreeMap<(Obj, OpId), Vec<Event>>,
    /// すべての履歴と、残した操作、その発端。残した順。
    pub events: Vec<(OpId, Event, Option<RefId>)>,
    /// 対象の履歴が指す、理由と、操作の発端。
    pub reasons: BTreeSet<(Obj, TextId)>,
    pub origins: BTreeSet<(Obj, RefId)>,
    /// 当てている操作と、その発端。
    op: OpId,
    source: Option<RefId>,
    /// どの種類も合わせた、実際にある版。
    pub versions: Vec<(Obj, Ver)>,
    /// 作った順の、Actor、Project、権利を任せられる対象。
    pub actors: Vec<ActorId>,
    pub projects: Vec<ProjectId>,
    pub nodes: Vec<Node>,
    /// 作った順の、問い、実行、報告、成果物。
    pub records: Vec<Obj>,
}

impl View for World {
    type Error = Infallible;

    fn is_empty(&self) -> Result<bool, Infallible> {
        Ok(self.objects.is_empty())
    }

    fn object(&self, obj: Obj) -> Result<Option<Object>, Infallible> {
        Ok(self.objects.get(&obj).cloned())
    }

    fn admins(&self) -> Result<Vec<ActorId>, Infallible> {
        let admins = self.objects.values().filter_map(|object| match object {
            Object::Actor(own) if own.now.admin => Some(own.id),
            _ => None,
        });
        Ok(admins.collect())
    }

    fn same_text(&self, id: TextId, body: &str) -> Result<bool, Infallible> {
        Ok(self.texts.get(&id).is_some_and(|text| text.body == body))
    }

    fn text_audience(&self, id: TextId) -> Result<TextAudience, Infallible> {
        let text = self.texts.get(&id);
        Ok(text.map_or(TextAudience::Missing, value_of_text))
    }

    fn derived(&self, of: Obj) -> Result<Vec<Obj>, Infallible> {
        let users = self.refs.values().filter(|(_, role, to)| {
            let source = matches!(role, Role::DerivedFrom | Role::MadeFrom);
            source && matches!(to, Ref::Wmh(to, ..) if *to == of)
        });
        let mut users: Vec<_> = users.map(|(from, ..)| *from).collect();
        for object in self.objects.values() {
            let Object::Report(report) = object else {
                continue;
            };
            if of == report.task.into() || report.corrects.is_some_and(|old| of == old.into()) {
                users.push(report.id.into());
            }
            if of == report.id.into() {
                let made = self.artifact_versions.iter().filter(|own| {
                    let listed = report.artifacts.contains(&(own.artifact, own.version));
                    listed && own.made_by == Some(report.run) && own.act.op == report.made.op
                });
                users.extend(made.map(|own| Obj::from(own.artifact)));
            }
        }
        Ok(users)
    }

    fn sources(&self, of: Obj) -> Result<Vec<Source>, Infallible> {
        let outside = self.refs.values().filter_map(|(from, role, to)| {
            let foreign = *role == Role::DerivedFrom && !matches!(to, Ref::Wmh(..));
            (*from == of && foreign).then_some(Source::Outside)
        });
        let users = |source: &&Obj| self.derived(**source).unwrap().contains(&of);
        let inside = self.objects.keys().filter(users);
        Ok(inside
            .map(|source| Source::Wmh(*source))
            .chain(outside)
            .collect())
    }

    fn linked(&self, of: Obj) -> Result<Vec<Obj>, Infallible> {
        let records = self.project_links.iter().map(|(up, low)| (up.0, *low));
        let tasks = self
            .task_goals
            .iter()
            .map(|(low, up)| (up.0, (*low).into()));
        let questions = self
            .question_links
            .iter()
            .map(|(low, up)| (Obj::from(*up).id, (*low).into()));
        let children = self.objects.values().filter_map(|object| match object {
            Object::Task(own) => own.now.parent.map(|up| (up.0, own.id.into())),
            _ => None,
        });
        let pairs = records.chain(tasks).chain(questions).chain(children);
        Ok(pairs
            .filter(|(up, _)| *up == of.id)
            .map(|(_, low)| low)
            .collect())
    }

    fn projects(&self, of: Obj) -> Result<Vec<ProjectId>, Infallible> {
        let own = self.project_links.iter().filter(|(_, obj)| *obj == of);
        Ok(own.map(|(project, _)| *project).collect())
    }

    fn tasks_of(&self, artifact: ArtifactId) -> Result<Vec<TaskId>, Infallible> {
        let versions = self
            .artifact_versions
            .iter()
            .filter(|own| own.artifact == artifact);
        let runs = versions.filter_map(|own| self.objects.get(&own.made_by?.into()));
        let tasks = runs.map(|run| match run {
            Object::Run(run) => run.task,
            other => panic!("{other:?}"),
        });
        Ok(tasks.collect())
    }

    fn task_def(&self, task: TaskId, version: Ver) -> Result<Option<TaskDef>, Infallible> {
        Ok(self.task_versions.get(&(task, version)).cloned())
    }

    fn goal_def(&self, goal: GoalId, version: Ver) -> Result<Option<GoalDef>, Infallible> {
        Ok(self.goal_versions.get(&(goal, version)).cloned())
    }

    fn question_def(
        &self,
        question: QuestionId,
        version: Ver,
    ) -> Result<Option<QuestionDef>, Infallible> {
        Ok(self.question_versions.get(&(question, version)).cloned())
    }

    fn asked_on(&self, question: QuestionId) -> Result<Vec<Node>, Infallible> {
        let own = self.question_links.iter().filter(|own| own.0 == question);
        Ok(own.map(|own| own.1).collect())
    }

    fn conclusion(
        &self,
        question: QuestionId,
        version: Ver,
    ) -> Result<Option<Conclusion>, Infallible> {
        let mut own = self.conclusions.iter();
        Ok(own
            .find(|own| (own.question, own.version) == (question, version))
            .cloned())
    }

    fn group(&self, id: GroupId) -> Result<Option<(TextId, Vec<QuestionId>)>, Infallible> {
        let all = self.objects.values().filter_map(|own| match own {
            Object::Question(own) if own.group == Some(id) => Some(own.id),
            _ => None,
        });
        Ok(self.groups.get(&id).map(|title| (*title, all.collect())))
    }

    fn criterion(
        &self,
        id: CriterionId,
        revision: u32,
    ) -> Result<Option<(TextId, Vec<GoalId>)>, Infallible> {
        Ok(self.criteria.get(&(id, revision)).cloned())
    }

    fn assessment(
        &self,
        criterion: CriterionId,
        revision: u32,
    ) -> Result<Option<Assessment>, Infallible> {
        let mut all = self.assessments.iter().rev();
        let own = all.find(|own| (own.criterion, own.revision) == (criterion, revision));
        Ok(own.cloned())
    }

    fn achievement(&self, goal: GoalId) -> Result<Option<AchievementId>, Infallible> {
        let mut all = self.achievements.iter();
        let own = all.find(|(_, own)| own.0 == goal && own.2);
        Ok(own.map(|own| *own.0))
    }

    fn is_lost(&self, of: Obj, version: Option<Ver>) -> Result<bool, Infallible> {
        Ok(self.lost.contains(&(of, version)))
    }

    fn is_erased(&self, id: TextId) -> Result<bool, Infallible> {
        Ok(self.erased.contains(&id))
    }

    fn artifact_version(
        &self,
        artifact: ArtifactId,
        version: Ver,
    ) -> Result<Option<ArtifactVersion>, Infallible> {
        let mut all = self.artifact_versions.iter();
        Ok(all
            .find(|own| (own.artifact, own.version) == (artifact, version))
            .cloned())
    }

    fn is_accepted(&self, artifact: ArtifactId, version: Ver) -> Result<bool, Infallible> {
        let mut all = self.acceptances.values();
        Ok(all.any(|(own, live)| *live && own.artifacts.contains(&(artifact, version))))
    }

    fn doc_body(&self, doc: DocId, version: Ver) -> Result<Option<TextId>, Infallible> {
        Ok(self.doc_versions.get(&(doc, version)).map(|own| own.0))
    }

    fn citing(&self, doc: DocId) -> Result<Vec<(Obj, Option<Ver>)>, Infallible> {
        let cites = |id: &RefId| matches!(self.refs[id].2, Ref::Wmh(to, ..) if to == doc.into());
        let all = self.objects.values().filter_map(|own| match own {
            Object::Question(own) => {
                let waits = [QuestionState::Open, QuestionState::Deferred];
                let version = own.now.version.now;
                let def = &self.question_versions[&(own.id, version.unwrap())];
                let used = waits.contains(&own.now.state) && def.targets.iter().any(cites);
                used.then(|| (own.id.into(), version))
            }
            Object::Task(own) => {
                let over = [TaskState::Done, TaskState::Cancelled];
                let version = own.now.version.now;
                let fixed = version.and_then(|at| self.task_versions.get(&(own.id, at)));
                let def = own.now.draft.as_ref().or(fixed)?;
                let used = !over.contains(&own.now.state) && def.inputs.iter().any(cites);
                used.then(|| (own.id.into(), version))
            }
            Object::Goal(own) if own.now.state == GoalState::Active => {
                let rests = |row: (CriterionId, u32)| {
                    let last = self.assessment(row.0, row.1).unwrap();
                    let last = last.filter(|own| own.result == Assessed::Met);
                    last.is_some_and(|own| own.evidence.iter().any(|own| cites(&own.0)))
                };
                let used = self.goal_now(own).criteria.into_iter().any(rests);
                used.then(|| (own.id.into(), own.now.version.now))
            }
            _ => None,
        });
        Ok(all.collect())
    }

    fn related(&self, of: Obj, role: Role) -> Result<Vec<RefId>, Infallible> {
        let own = self.refs.iter();
        let own = own.filter(|(_, own)| (own.0, own.1) == (of, role));
        Ok(own.map(|own| *own.0).collect())
    }

    fn beside(&self, of: Obj) -> Result<Vec<TextId>, Infallible> {
        let written = self.texts.values().filter(|own| own.of == of);
        let mut all: BTreeSet<TextId> = written.map(|own| own.id).collect();
        all.extend(self.told_words(of));
        Ok(all.into_iter().collect())
    }

    fn written(&self, id: TextId) -> Result<Option<(Obj, Field)>, Infallible> {
        Ok(self.texts.get(&id).map(|own| (own.of, own.field)))
    }

    fn needed(&self, id: TextId, needs: Needs) -> Result<Vec<Obj>, Infallible> {
        let target = |own: &(Obj, Role, Ref<TextId>)| match own.2 {
            Ref::Wmh(obj, ..) if own.1 != Role::Source => Some(obj),
            _ => None,
        };
        Ok(match needs {
            Needs::Target => {
                let all = self.refs.values().chain(self.removed.values());
                let holds = |own: &&(Obj, Role, Ref<TextId>)| {
                    let mut texts = Vec::new();
                    let _ = own.2.clone().map(|id| texts.push(id));
                    texts.contains(&id)
                };
                all.filter(holds).filter_map(target).collect()
            }
            Needs::Question => {
                let own = self.waits.values().filter(|own| own.0.text == Some(id));
                own.filter_map(|own| own.0.on.map(Obj::from)).collect()
            }
            Needs::Integrated => {
                let own = self.integrations.iter().filter(|own| own.2 == id);
                own.filter_map(|own| target(&self.refs[&own.3])).collect()
            }
            other => panic!("{other:?}"),
        })
    }

    fn removed(&self, id: RefId) -> Result<Option<(Role, Ref<TextId>)>, Infallible> {
        let own = self.removed.get(&id);
        Ok(own.map(|(_, role, to)| (*role, to.clone())))
    }

    fn has_version(&self, of: Obj, version: Ver) -> Result<bool, Infallible> {
        Ok(self.versions.contains(&(of, version)))
    }

    fn reference(&self, id: RefId) -> Result<Option<Ref<TextId>>, Infallible> {
        Ok(self.refs.get(&id).map(|(_, _, to)| to.clone()))
    }

    fn dependencies(&self, task: TaskId) -> Result<Vec<(TaskId, Option<TextId>)>, Infallible> {
        let own = self.dependencies.iter().filter(|own| own.0 == task);
        // 断るときに示す順にもなるので、IDの順にそろえる
        let own: BTreeMap<_, _> = own.map(|(_, on, into)| (*on, *into)).collect();
        Ok(own.into_iter().collect())
    }

    fn waits(&self, task: TaskId) -> Result<Vec<Wait>, Infallible> {
        let own = self.waits.values();
        let own = own.filter(|(own, live)| *live && own.task == task);
        Ok(own.map(|(own, _)| own.clone()).collect())
    }

    fn accepted(&self, task: TaskId) -> Result<Option<Acceptance>, Infallible> {
        let mut own = self.acceptances.values();
        let own = own.find(|(own, live)| *live && own.task == task);
        Ok(own.map(|(own, _)| own.clone()))
    }

    fn integrated_into(&self, of: ArtifactId, version: Ver) -> Result<Vec<TextId>, Infallible> {
        let own = self.integrations.iter();
        let own = own.filter(|own| (own.0, own.1) == (of, version));
        Ok(own.map(|own| own.2).collect())
    }

    fn same_words(&self, one: TextId, other: TextId) -> Result<bool, Infallible> {
        let [one, other] = [one, other].map(|id| self.texts.get(&id).map(|own| &own.body));
        Ok(one.is_some() && one == other)
    }

    /// 当てた変更の順番で比べる。
    fn used_corrected(&self, task: TaskId, on: TaskId) -> Result<bool, Infallible> {
        let run = self.changes.iter().rposition(|own| match own {
            Change::Make(Object::Run(own)) => own.task == task,
            _ => false,
        });
        let ended = self.acceptances.iter();
        let mut ended = ended.filter(|(_, (own, live))| own.task == on && !live);
        let at = |is: &dyn Fn(&Change) -> bool| self.changes.iter().position(is).unwrap();
        Ok(run.is_some_and(|run| {
            ended.any(|(id, _)| {
                let made = at(&|own| match own {
                    Change::Add(Fixed::Acceptance(own)) => own.id == *id,
                    _ => false,
                });
                let ended = at(&|own| match own {
                    Change::End(End::Acceptance { id: own, .. }) => own == id,
                    _ => false,
                });
                made < run && run < ended
            })
        }))
    }

    /// 当てた変更の順番で比べる。
    fn users(&self, of: AcceptanceId) -> Result<Vec<(Obj, Option<Ver>)>, Infallible> {
        let Some((own, true)) = self.acceptances.get(&of) else {
            return Ok(Vec::new());
        };
        let made = self.changes.iter().position(|change| match change {
            Change::Add(Fixed::Acceptance(own)) => own.id == of,
            _ => false,
        });
        let after = &self.changes[made.unwrap()..];
        let begun = |task: TaskId| {
            after.iter().any(|change| match change {
                Change::Make(Object::Run(own)) => own.task == task,
                _ => false,
            })
        };
        let tasks = self.dependencies.iter().filter(|dep| dep.1 == own.task);
        let tasks = tasks.map(|dep| dep.0).filter(|task| begun(*task));
        let goals = self.objects.values().filter_map(|own| {
            let Object::Goal(own) = own else { return None };
            let def = self.goal_now(own).criteria;
            let rests = |criterion: &(CriterionId, u32)| {
                let mut all = self.assessments.iter().rev();
                let last = all.find(|own| (own.criterion, own.revision) == *criterion);
                let last = last.filter(|own| own.result == Assessed::Met);
                last.is_some_and(|own| own.evidence.iter().any(|own| own.1 == Some(of)))
            };
            let used = def.iter().any(rests);
            used.then(|| (own.id.into(), own.now.version.now))
        });
        Ok(tasks.map(|id| (id.into(), None)).chain(goals).collect())
    }

    fn running(&self, task: TaskId) -> Result<Option<RunId>, Infallible> {
        let mut runs = self.objects.values().filter_map(|object| match object {
            Object::Run(own) if own.task == task => Some(own),
            _ => None,
        });
        let running = runs.find(|own| own.now.state == RunState::Running);
        Ok(running.map(|own| own.id))
    }

    fn turns(&self, of: Obj) -> Result<Vec<Turned>, Infallible> {
        Ok(self.turned.get(&of).cloned().unwrap_or_default())
    }

    fn told(&self, of: Obj, op: OpId) -> Result<Vec<Event>, Infallible> {
        Ok(self.told.get(&(of, op)).cloned().unwrap_or_default())
    }

    fn since(&self, of: Obj, op: OpId) -> Result<Vec<Event>, Infallible> {
        let last = self.events.iter().rposition(|own| own.0 == op);
        let all = self
            .events
            .iter()
            .skip(last.map_or(usize::MAX, |at| at + 1));
        let all = all.filter(|own| own.1.obj == of);
        Ok(all.map(|own| own.1.clone()).collect())
    }

    fn answers(&self, question: QuestionId) -> Result<Vec<Answer>, Infallible> {
        let all = self.answers.iter().filter(|own| own.question == question);
        Ok(all.cloned().collect())
    }

    fn proxy(&self, id: ProxyId) -> Result<Option<(Proxy, Option<Reviewed>)>, Infallible> {
        Ok(self.proxies.get(&id).cloned())
    }

    /// 当てた変更の順に返す。
    fn unreviewed(&self, judge: ActorId) -> Result<Vec<Proxy>, Infallible> {
        let own = self.changes.iter().filter_map(|change| match change {
            Change::Add(Fixed::Proxy(own)) => Some(own),
            _ => None,
        });
        let waits = |own: &&Proxy| self.proxies[&own.id].1.is_none();
        let own = own.filter(|own| own.act.decided_by == judge).filter(waits);
        Ok(own.cloned().collect())
    }

    fn grants(&self, on: Node) -> Result<Vec<Grant>, Infallible> {
        let grants = self.live().filter_map(|own| match own {
            Handed::Grant(own) if own.on == on => Some(own.clone()),
            _ => None,
        });
        Ok(grants.collect())
    }

    fn permits(&self, task: TaskId) -> Result<Vec<Permit>, Infallible> {
        let permits = self.live().filter_map(|own| match own {
            Handed::Permit(own) if own.task == task => Some(own.clone()),
            _ => None,
        });
        Ok(permits.collect())
    }

    fn handed(&self, id: Ulid) -> Result<Option<(Handed, bool)>, Infallible> {
        Ok(self.handed.get(&id).cloned())
    }

    fn entrusted(&self, by: ActorId) -> Result<Vec<ActorId>, Infallible> {
        let pairs = self.entrusted.iter().filter(|(from, _)| *from == by);
        Ok(pairs.map(|(_, to)| *to).collect())
    }

    /// Goalの定義は、まだ版にならない分だけを見る。
    fn above(&self, of: Node) -> Result<Vec<Node>, Infallible> {
        Ok(match of {
            Node::Doc(_) => Vec::new(),
            Node::Task(id) => {
                // まだないTaskには、上もない
                let Some(Object::Task(own)) = self.objects.get(&id.into()) else {
                    return Ok(Vec::new());
                };
                let goals = self.task_goals.iter().filter(|(task, _)| *task == id);
                let goals = goals.map(|(_, goal)| Node::Goal(*goal));
                goals.chain(own.now.parent.map(Node::Task)).collect()
            }
            Node::Goal(id) => {
                let needs = |own: &&Node| match self.objects.get(&(**own).into()) {
                    Some(Object::Goal(own)) => {
                        let mut criteria = self.goal_now(own).criteria.into_iter();
                        criteria.any(|criterion| self.criteria[&criterion].1.contains(&id))
                    }
                    _ => false,
                };
                self.nodes.iter().filter(needs).copied().collect()
            }
        })
    }

    fn below(&self, of: Node) -> Result<Vec<Node>, Infallible> {
        let under = |own: &&Node| self.above(**own).unwrap().contains(&of);
        Ok(self.nodes.iter().filter(under).copied().collect())
    }
}

/// 足した版の、対象と番号。本体の部品は使わない。
fn version_made(own: &Fixed) -> Option<(Obj, Ver)> {
    Some(match own {
        Fixed::GoalVersion { goal, version, .. } => ((*goal).into(), *version),
        Fixed::QuestionVersion {
            question, version, ..
        } => ((*question).into(), *version),
        Fixed::TaskVersion { task, version, .. } => ((*task).into(), *version),
        Fixed::DocVersion { doc, version, .. } => ((*doc).into(), *version),
        Fixed::ArtifactVersion(own) => (own.artifact.into(), own.version),
        _ => return None,
    })
}

/// 文章だけの値。本体の変換は使わない。
pub fn value_of_text(text: &NewText) -> TextAudience {
    match &text.audience {
        Some(own) => TextAudience::Own(own.clone()),
        None => TextAudience::Follows,
    }
}

pub type Decided = Result<Outcome, Stop<Infallible>>;

/// 代理の記録の確かめを頼むもののほかの、知らせ。それが付くかは、[`World::decide`] がいつも確かめる。
pub fn others(outcome: &Outcome) -> &[Warning] {
    let mut all = outcome.warnings.iter();
    let end = all.position(|own| own.code == WarningCode::ProxyUnreviewed);
    &outcome.warnings[..end.unwrap_or(outcome.warnings.len())]
}

impl World {
    /// 今のGoalの定義。
    pub fn goal_now(&self, own: &Goal) -> GoalDef {
        let fixed = || self.goal_versions[&(own.id, own.now.version.now.unwrap())].clone();
        own.now.draft.clone().unwrap_or_else(fixed)
    }

    /// 何もない世界。IDは、小さい番号を空けて始める。
    pub fn empty() -> Self {
        Self {
            objects: BTreeMap::new(),
            texts: BTreeMap::new(),
            refs: BTreeMap::new(),
            removed: BTreeMap::new(),
            changes: Vec::new(),
            handed: BTreeMap::new(),
            entrusted: Vec::new(),
            criteria: BTreeMap::new(),
            goal_versions: BTreeMap::new(),
            question_versions: BTreeMap::new(),
            groups: BTreeMap::new(),
            answers: Vec::new(),
            conclusions: Vec::new(),
            task_goals: Vec::new(),
            project_links: Vec::new(),
            question_links: Vec::new(),
            artifact_versions: Vec::new(),
            doc_versions: BTreeMap::new(),
            task_versions: BTreeMap::new(),
            versions: Vec::new(),
            proxies: BTreeMap::new(),
            turned: BTreeMap::new(),
            updated: BTreeMap::new(),
            entered: BTreeMap::new(),
            told: BTreeMap::new(),
            events: Vec::new(),
            reasons: BTreeSet::new(),
            origins: BTreeSet::new(),
            op: UNNAMED,
            source: None,
            dependencies: Vec::new(),
            waits: BTreeMap::new(),
            acceptances: BTreeMap::new(),
            integrations: Vec::new(),
            assessments: Vec::new(),
            achievements: BTreeMap::new(),
            lost: BTreeSet::new(),
            erased: BTreeSet::new(),
            ids: Counter(1000),
            actors: Vec::new(),
            projects: Vec::new(),
            nodes: Vec::new(),
            records: Vec::new(),
        }
    }

    /// 最初の管理者だけがいる。
    pub fn new() -> Self {
        let mut world = Self::empty();
        let mut ids = Counter(world.ids.0);
        let first = init(&world, &mut ids, &first("名前")).unwrap();
        world.ids = ids;
        world.apply(&first);
        world
    }

    /// 管理者、管理者でない人、エージェント、自動処理と、二つのProject。後のProjectは、前のものを
    /// 内容の元にする。
    pub fn team() -> Self {
        static MADE: OnceLock<World> = OnceLock::new();
        MADE.get_or_init(|| {
            let mut world = Self::new();
            let admin = by(world.actors[0]);
            for kind in [ActorKind::Person, ActorKind::Agent, ActorKind::Automation] {
                world.run(&admin, &add_actor(kind, false));
            }
            world.run(&admin, &Op::ProjectAdd(add_project()));
            let derived_from = [from(world.projects[0])].into();
            world.run(
                &admin,
                &Op::ProjectAdd(ProjectAdd {
                    derived_from,
                    ..add_project()
                }),
            );
            world
        })
        .clone()
    }

    pub fn decide(&mut self, request: &Request, op: &Op) -> Decided {
        let mut ids = Counter(self.ids.0);
        // 操作IDを決めずに渡されたら、操作ごとに違うものにする。同じ操作で足した行かを見分けるため
        let mut request = request.clone();
        if request.op == UNNAMED {
            // 新しいIDを使わない操作もあるので、当てた変更の数から作る
            request.op = OpId(Ulid::from_bits((1 << 96) + self.changes.len() as u128));
        }
        let decided = decide(self, &mut ids, &request, op);
        self.ids = ids;
        if let Ok(outcome) = &decided {
            // WMH-25。確かめを待つ記録ごとに、その対象と版を、ほかの知らせの後に、残した順に知らせる
            let noted = outcome.changes.iter().filter_map(|own| match own {
                Change::Add(Fixed::Proxy(own)) => Some(Warning {
                    code: WarningCode::ProxyUnreviewed,
                    obj: Some((own.obj, own.version)),
                }),
                _ => None,
            });
            let told = &outcome.warnings[others(outcome).len()..];
            assert_eq!(told, noted.collect::<Vec<_>>());
        }
        decided
    }

    fn enter(&mut self, change: &Change) {
        let (id, now, before) = match change {
            Change::Make(Object::Task(own)) => (own.id, &own.now, None),
            Change::Put(Row::Task(id, now)) => {
                let Object::Task(own) = &self.objects[&(*id).into()] else {
                    panic!()
                };
                (*id, now, Some(own.now.state))
            }
            _ => return,
        };
        let working = Some(TaskState::InProgress);
        if Some(now.state) == working && before != working {
            self.entered.insert(id, now.version.now.unwrap());
        }
    }

    /// 変更を順に当てる。当てられないものがあれば、試験を落とす。
    pub fn apply(&mut self, outcome: &Outcome) {
        (self.op, self.source) = (outcome.act.op, outcome.act.source);
        self.apply_all(&outcome.changes);
        (self.op, self.source) = (UNNAMED, None);
    }

    fn apply_all(&mut self, changes: &[Change]) {
        for change in changes {
            if let Change::Add(own) = change {
                self.versions.extend(version_made(own));
            }
            self.enter(change);
            let written = match change {
                Change::Make(own) => Some(own.obj()),
                Change::Put(own) => Some(own.obj()),
                _ => None,
            };
            if let Some(obj) = written {
                match self.op {
                    UNNAMED => self.updated.remove(&obj),
                    op => self.updated.insert(obj, op),
                };
            }
            if let Change::Event(own) = change
                && let Some(Value::State(to)) = own.to
            {
                let from = match own.from {
                    Some(Value::State(from)) => Some(from),
                    _ => None,
                };
                let op = self.op;
                let turns = self.turned.entry(own.obj).or_default();
                let version = own.version;
                turns.push(Turned {
                    op,
                    from,
                    to,
                    version,
                });
            }
            if let Change::Event(own) = change {
                let told = self.told.entry((own.obj, self.op)).or_default();
                told.push(own.clone());
                self.events.push((self.op, own.clone(), self.source));
                self.reasons.extend(own.reason.map(|id| (own.obj, id)));
                self.origins.extend(self.source.map(|id| (own.obj, id)));
            }
            match change.clone() {
                Change::Text(text) => assert!(self.texts.insert(text.id, text).is_none()),
                Change::Make(object) => {
                    match &object {
                        Object::Actor(own) => self.actors.push(own.id),
                        Object::Project(own) => self.projects.push(own.id),
                        Object::Goal(own) => self.nodes.push(Node::Goal(own.id)),
                        Object::Task(own) => self.nodes.push(Node::Task(own.id)),
                        Object::Doc(own) => self.nodes.push(Node::Doc(own.id)),
                        _ => self.records.push(object.obj()),
                    }
                    assert!(self.objects.insert(object.obj(), object).is_none());
                }
                Change::Put(row) => assert!(self.objects.get_mut(&row.obj()).unwrap().set(row)),
                Change::Bump(obj, rev) => self.objects.get_mut(&obj).unwrap().renumber(rev),
                Change::Add(Fixed::Ref { id, from, role, to }) => {
                    assert!(self.refs.insert(id, (from, role, to)).is_none());
                }
                Change::Add(Fixed::Grant(own)) => {
                    let id = own.id.0;
                    assert!(self.handed.insert(id, (Handed::Grant(own), true)).is_none());
                }
                Change::Add(Fixed::Permit(own)) => {
                    let id = own.id.0;
                    assert!(
                        self.handed
                            .insert(id, (Handed::Permit(own), true))
                            .is_none()
                    );
                }
                Change::Add(Fixed::Entrustment { from, to, .. }) => self.entrusted.push((from, to)),
                Change::Add(Fixed::Criterion {
                    id,
                    revision,
                    text,
                    requires,
                    ..
                }) => {
                    let own = (text, requires);
                    assert!(self.criteria.insert((id, revision), own).is_none());
                }
                Change::End(End::Grant { id, .. }) => {
                    let (own, live) = self.handed.get_mut(&id.0).unwrap();
                    assert!(matches!(own, Handed::Grant(_)) && core::mem::replace(live, false));
                }
                Change::End(End::Permit { id, .. }) => {
                    let (own, live) = self.handed.get_mut(&id.0).unwrap();
                    assert!(matches!(own, Handed::Permit(_)) && core::mem::replace(live, false));
                }
                Change::Link(Edge::TaskGoal { task, goal }) => self.task_goals.push((task, goal)),
                Change::Unlink(Edge::TaskGoal { task, goal }) => {
                    let at = self.task_goals.iter().position(|own| *own == (task, goal));
                    self.task_goals.remove(at.unwrap());
                }
                Change::Unlink(Edge::Project { project, obj }) => {
                    let mut own = self.project_links.iter();
                    let at = own.position(|own| *own == (project, obj));
                    self.project_links.remove(at.unwrap());
                }
                Change::Link(Edge::Dependency { task, on, into }) => {
                    self.dependencies.push((task, on, into));
                }
                Change::Unlink(Edge::Dependency { task, on, into }) => {
                    let mut own = self.dependencies.iter();
                    let at = own.position(|own| *own == (task, on, into)).unwrap();
                    self.dependencies.remove(at);
                }
                Change::Add(Fixed::Wait(own)) => {
                    assert!(self.waits.insert(own.id, (own, true)).is_none());
                }
                Change::End(End::Wait { id, .. }) => {
                    assert!(std::mem::replace(
                        &mut self.waits.get_mut(&id).unwrap().1,
                        false
                    ));
                }
                Change::Add(Fixed::Acceptance(own)) => {
                    assert!(self.acceptances.insert(own.id, (own, true)).is_none());
                }
                Change::End(End::Acceptance { id, .. }) => {
                    let own = self.acceptances.get_mut(&id).unwrap();
                    assert!(std::mem::replace(&mut own.1, false));
                }
                Change::Add(Fixed::Integration {
                    artifact,
                    version,
                    into,
                    integrated,
                    ..
                }) => self
                    .integrations
                    .push((artifact, version, into, integrated)),
                Change::Add(Fixed::Assessment(own)) => self.assessments.push(own),
                Change::Add(Fixed::Achievement {
                    id, goal, version, ..
                }) => {
                    let own = (goal, version, true);
                    assert!(self.achievements.insert(id, own).is_none());
                }
                Change::End(End::Achievement { id, .. }) => {
                    let own = self.achievements.get_mut(&id).unwrap();
                    assert!(std::mem::replace(&mut own.2, false));
                }
                Change::Link(Edge::Project { project, obj }) => {
                    self.project_links.push((project, obj));
                }
                Change::Link(Edge::Question { question, on }) => {
                    self.question_links.push((question, on));
                }
                Change::Add(Fixed::ArtifactVersion(own)) => {
                    if own.availability == Availability::Lost {
                        self.lost.insert((own.artifact.into(), Some(own.version)));
                    }
                    self.artifact_versions.push(own);
                }
                Change::Add(Fixed::DocVersion {
                    doc,
                    version,
                    body,
                    note,
                    ..
                }) => {
                    // WMH-13：決まった版は、書き換えない
                    let old = self.doc_versions.insert((doc, version), (body, note));
                    assert_eq!(old, None);
                }
                Change::Add(Fixed::QuestionVersion {
                    question,
                    version,
                    def,
                    ..
                }) => {
                    // WMH-13：決まった版は、書き換えない
                    let old = self.question_versions.insert((question, version), def);
                    assert_eq!(old, None);
                }
                Change::Add(Fixed::Group { id, title, .. }) => {
                    assert_eq!(self.groups.insert(id, title), None);
                }
                Change::Add(Fixed::Answer(own)) => self.answers.push(own),
                Change::Add(Fixed::Conclusion(own)) => {
                    // 一つの版に、確定した答えは一つだけ
                    assert_eq!(self.conclusion(own.question, own.version), Ok(None));
                    self.conclusions.push(own);
                }
                Change::Unlink(Edge::Question { question, on }) => {
                    let mut own = self.question_links.iter();
                    let at = own.position(|own| *own == (question, on));
                    self.question_links.remove(at.unwrap());
                }
                Change::Add(Fixed::GoalVersion {
                    goal, version, def, ..
                }) => {
                    // WMH-13：決まった版は、書き換えない
                    let old = self.goal_versions.insert((goal, version), def);
                    assert_eq!(old, None);
                }
                Change::Add(Fixed::TaskVersion {
                    task, version, def, ..
                }) => {
                    // WMH-13：決まった版は、書き換えない
                    let old = self.task_versions.insert((task, version), def);
                    assert_eq!(old, None);
                }
                Change::Add(Fixed::Proxy(own)) => {
                    assert!(self.proxies.insert(own.id, (own, None)).is_none());
                }
                Change::End(End::Proxy { id, result, .. }) => {
                    // 確かめるのは、一度だけ
                    let own = self.proxies.get_mut(&id).unwrap();
                    assert_eq!(own.1.replace(result), None);
                }
                Change::End(End::Ref { id, .. }) => {
                    let own = self.refs.remove(&id).unwrap();
                    self.removed.insert(id, own);
                }
                Change::Add(_) | Change::End(_) => {}
                // 成果物の版が失われたかは、版を付けた最後の履歴で決まる
                Change::Event(own) if own.obj.kind == Kind::Artifact => match own.kind {
                    EventKind::Lost => drop(self.lost.insert((own.obj, own.version))),
                    EventKind::State => drop(self.lost.remove(&(own.obj, own.version))),
                    _ => {}
                },
                Change::Event(_) => {}
            }
            self.changes.push(change.clone());
        }
    }

    pub fn run(&mut self, request: &Request, op: &Op) -> Outcome {
        let outcome = self.decide(request, op);
        let outcome = outcome.unwrap_or_else(|stop| panic!("{stop:?} {op:?}"));
        self.apply(&outcome);
        outcome
    }

    /// 対象の履歴が指す文章。
    pub fn told_words(&self, of: Obj) -> Vec<TextId> {
        let reasons = self.reasons.iter().filter(|own| own.0 == of);
        let mut all: Vec<TextId> = reasons.map(|own| own.1).collect();
        for (_, id) in self.origins.iter().filter(|own| own.0 == of) {
            let _ = self.refs[id].2.clone().map(|text| all.push(text));
        }
        all
    }

    /// 取り消していない権利と許可。
    pub fn live(&self) -> impl Iterator<Item = &Handed> {
        let live = self.handed.values().filter(|(_, live)| *live);
        live.map(|(own, _)| own)
    }

    // ---- 作る操作のない対象を、直接置く。変更として `changes` にも残す

    /// 依頼者も決定権者も `owner` の下書きを置く。
    pub fn put_task(&mut self, owner: ActorId, parent: Option<TaskId>, goals: &[GoalId]) -> TaskId {
        self.put_draft(owner, Some(owner), parent, goals)
    }

    /// 依頼者の決まっていない、`maker` が起票した下書きを置く。
    pub fn put_unrequested(&mut self, maker: ActorId, parent: Option<TaskId>) -> TaskId {
        self.put_draft(maker, None, parent, &[])
    }

    fn put_draft(
        &mut self,
        owner: ActorId,
        requester: Option<ActorId>,
        parent: Option<TaskId>,
        goals: &[GoalId],
    ) -> TaskId {
        let id = TaskId(self.ids.next());
        let title = self.put_text(id.into(), Field::Title);
        let now = TaskNow {
            held: Held {
                requester,
                ..held(owner)
            },
            title,
            summary: None,
            state: TaskState::Draft,
            version: Version::default(),
            draft: Some(TaskDef {
                purpose: None,
                scope: None,
                out_of_scope: None,
                conditions: Vec::new(),
                inputs: Vec::new(),
                integrate_into: None,
            }),
            assignee: None,
            parent,
            in_review: None,
        };
        let made = self.act(owner);
        self.apply_all(&[Change::Make(Object::Task(Task { id, made, now }))]);
        for goal in goals {
            self.apply_all(&[Change::Link(Edge::TaskGoal {
                task: id,
                goal: *goal,
            })]);
        }
        id
    }

    /// 第1版が決まったTaskを、`state` の状態で置く。下書きなら、中止から再開したもの。受入待ちなら、
    /// 作業中で置いてから、担当（なければ決定権者）が別の操作で報告する。完了なら、さらに別の操作で
    /// 受け入れる。
    pub fn put_fixed_task(
        &mut self,
        owner: ActorId,
        assignee: Option<ActorId>,
        state: TaskState,
    ) -> TaskId {
        if state == TaskState::Done {
            let id = self.put_fixed_task(owner, assignee, TaskState::InReview);
            self.finish_task(id);
            return id;
        }
        if state == TaskState::InReview {
            let id = self.put_fixed_task(owner, assignee, TaskState::InProgress);
            self.hand_in_task(id, assignee.unwrap_or(owner));
            return id;
        }
        let id = TaskId(self.ids.next());
        let obj = Obj::from(id);
        let [title, purpose, condition, into] = [
            Field::Title,
            Field::Purpose,
            Field::Condition,
            Field::IntegrateInto,
        ]
        .map(|field| self.put_text(obj, field));
        let (condition, version) = ((ConditionId(self.ids.next()), condition), Ver::new(1));
        let act = self.act(owner);
        let now = TaskNow {
            held: held(owner),
            title,
            summary: None,
            state,
            version: Version {
                now: version,
                used: 1,
            },
            draft: None,
            assignee,
            parent: None,
            in_review: None,
        };
        let input = "git:9f1c2d3@1111aaaa:docs/list.md";
        let input = self.put_outside_ref(obj, Role::Input, input);
        let def = TaskDef {
            purpose: Some(purpose),
            scope: None,
            out_of_scope: None,
            conditions: [condition].into(),
            inputs: [input].into(),
            integrate_into: Some(into),
        };
        let (on, made) = (Node::Task(id), act);
        self.apply_all(&[
            Change::Add(Fixed::TaskVersion {
                task: id,
                version: version.unwrap(),
                def,
                act,
            }),
            Change::Make(Object::Task(Task { id, made, now })),
        ]);
        if state == TaskState::InProgress {
            self.apply_all(&[Change::Event(Event {
                kind: EventKind::Created,
                obj,
                version,
                field: None,
                from: None,
                to: Some(Value::State(State::Task(state))),
                reason: None,
            })]);
        }
        if assignee.is_some() {
            let to = assignee;
            self.apply_all(&[Change::Add(Fixed::Assignment { on, to, act })]);
        }
        id
    }

    /// `executor` が、作業中のTaskの成功を報告する。
    fn hand_in_task(&mut self, id: TaskId, executor: ActorId) {
        let Object::Task(mut task) = self.objects[&id.into()].clone() else {
            panic!()
        };
        let act = self.act(executor);
        let run = self.make_run((id, executor), act, RunState::Succeeded);
        let state = ReportState::Pending;
        task.now.in_review = Some(self.make_report((id, executor), run, act, state, Vec::new()));
        (task.now.state, task.now.held.rev.0) = (TaskState::InReview, task.now.held.rev.0 + 1);
        let states = [TaskState::InProgress, TaskState::InReview];
        let [from, to] = states.map(|own| Some(Value::State(State::Task(own))));
        self.apply_all(&[
            Change::Event(Event {
                kind: EventKind::State,
                obj: id.into(),
                version: None,
                field: None,
                from,
                to,
                reason: None,
            }),
            Change::Put(Row::Task(id, task.now)),
        ]);
    }

    /// 受入待ちのTaskを、決定権者が受け入れる。
    fn finish_task(&mut self, id: TaskId) {
        let Object::Task(mut task) = self.objects[&id.into()].clone() else {
            panic!()
        };
        let report = task.now.in_review.take().unwrap();
        let Object::Report(mut report) = self.objects[&report.into()].clone() else {
            panic!()
        };
        let act = self.act(task.now.held.owner);
        let accepted = AcceptanceId(self.ids.next());
        self.accept(accepted, (id, report.id), report.artifacts.clone(), act);
        (task.now.state, task.now.held.rev.0) = (TaskState::Done, task.now.held.rev.0 + 1);
        (report.now.state, report.now.rev.0) = (ReportState::Accepted, report.now.rev.0 + 1);
        let turn = |kind, obj, from, to| {
            let [from, to] = [from, to].map(|own| Some(Value::State(own)));
            Change::Event(Event {
                kind,
                obj,
                version: None,
                field: None,
                from,
                to,
                reason: None,
            })
        };
        self.apply_all(&[
            turn(
                EventKind::Acceptance,
                report.id.into(),
                State::Report(ReportState::Pending),
                State::Report(ReportState::Accepted),
            ),
            turn(
                EventKind::State,
                id.into(),
                State::Task(TaskState::InReview),
                State::Task(TaskState::Done),
            ),
            Change::Put(Row::Report(report.id, report.now)),
            Change::Put(Row::Task(id, task.now)),
        ]);
    }

    /// 動いている実行を置く。
    pub fn put_running(&mut self, task: TaskId, executor: ActorId) -> RunId {
        let act = self.act(executor);
        self.make_run((task, executor), act, RunState::Running)
    }

    /// 第1版のための実行。
    fn make_run(
        &mut self,
        (task, executor): (TaskId, ActorId),
        made: Act,
        state: RunState,
    ) -> RunId {
        let id = RunId(self.ids.next());
        let now = RunNow {
            state,
            ended_at: (state != RunState::Running).then_some(Time(1)),
            rev: Rev(1),
        };
        self.apply_all(&[Change::Make(Object::Run(Run {
            id,
            task,
            task_version: Ver::new(1).unwrap(),
            executor,
            made,
            now,
        }))]);
        id
    }

    /// 成功した実行の報告。
    fn make_report(
        &mut self,
        (task, executor): (TaskId, ActorId),
        run: RunId,
        made: Act,
        state: ReportState,
        artifacts: Vec<(ArtifactId, Ver)>,
    ) -> ReportId {
        let id = ReportId(self.ids.next());
        let report = Report {
            id,
            task,
            task_version: Ver::new(1).unwrap(),
            run,
            executor,
            result: RunState::Succeeded,
            summary: self.put_text(id.into(), Field::Summary),
            body: self.put_text(id.into(), Field::Body),
            checked: None,
            unchecked: None,
            checks: Vec::new(),
            artifacts,
            corrects: None,
            made,
            now: ReportNow {
                state,
                corrected_by: None,
                rev: Rev(1),
                audience: held(executor).audience,
            },
        };
        self.apply_all(&[Change::Make(Object::Report(report))]);
        id
    }

    fn accept(
        &mut self,
        id: AcceptanceId,
        (task, report): (TaskId, ReportId),
        artifacts: Vec<(ArtifactId, Ver)>,
        act: Act,
    ) {
        let Object::Report(own) = &self.objects[&report.into()] else {
            panic!()
        };
        let own_result = [own.executor, own.made.by].contains(&act.decided_by);
        self.apply_all(&[Change::Add(Fixed::Acceptance(Acceptance {
            id,
            task,
            task_version: Ver::new(1).unwrap(),
            report,
            artifacts,
            meets_current: false,
            own_result,
            by_entrusted: false,
            note: None,
            act,
        }))]);
    }

    /// `task` の報告を、第1版で受け入れた記録を置く。状態は変えない。
    pub fn put_accepted(
        &mut self,
        task: TaskId,
        report: ReportId,
        artifacts: &[ArtifactId],
    ) -> AcceptanceId {
        let (id, act) = (AcceptanceId(self.ids.next()), self.act(self.actors[0]));
        let artifacts = artifacts.iter().map(|id| (*id, Ver::new(1).unwrap()));
        self.accept(id, (task, report), artifacts.collect(), act);
        id
    }

    pub fn put_unaccepted(&mut self, id: AcceptanceId) {
        let (reason, act) = (None, self.act(self.actors[0]));
        self.apply_all(&[Change::End(End::Acceptance { id, reason, act })]);
    }

    /// 成果物の第1版を、`into` に取り込んだ記録を置く。
    pub fn put_integrated(&mut self, artifact: ArtifactId, into: &str) {
        let act = self.act(self.actors[0]);
        let commit =
            self.put_outside_ref(artifact.into(), Role::IntegratedAs, "git:9f1c2d3@1111aaaa");
        let text = self.put_words(artifact.into(), Field::IntegrateInto, into);
        self.apply_all(&[Change::Add(Fixed::Integration {
            artifact,
            version: Ver::new(1).unwrap(),
            into: text,
            integrated: commit,
            act,
        })]);
    }

    /// `task` が `on` を待つ。`integrated` なら、`on` の今の取り込み先を写す。
    pub fn put_dependency(&mut self, task: TaskId, on: TaskId, integrated: bool) {
        let Object::Task(own) = &self.objects[&on.into()] else {
            panic!()
        };
        let def = own.now.draft.clone();
        let def =
            def.unwrap_or_else(|| self.task_versions[&(on, own.now.version.now.unwrap())].clone());
        let into = def.integrate_into.filter(|_| integrated);
        self.apply_all(&[Change::Link(Edge::Dependency { task, on, into })]);
    }

    pub fn put_wait(&mut self, task: TaskId, on: Option<QuestionId>, blocks: bool) -> WaitId {
        let (id, act) = (WaitId(self.ids.next()), self.act(self.actors[0]));
        let text = Some(self.put_text(task.into(), Field::Wait));
        self.apply_all(&[Change::Add(Fixed::Wait(Wait {
            id,
            task,
            on,
            text,
            blocks,
            act,
        }))]);
        id
    }

    /// 子の親を、確かめずに付け替える。
    pub fn put_under(&mut self, child: TaskId, parent: TaskId) {
        let Object::Task(mut own) = self.objects[&child.into()].clone() else {
            panic!()
        };
        own.now.parent = Some(parent);
        own.now.held.rev.0 += 1;
        self.apply_all(&[Change::Put(Row::Task(child, own.now))]);
    }

    /// `children` を必要とする条件を一つ持つ、候補を置く。
    pub fn put_goal(&mut self, owner: ActorId, children: &[GoalId]) -> GoalId {
        let id = GoalId(self.ids.next());
        let title = self.put_text(id.into(), Field::Title);
        let criterion = CriterionId(self.ids.next());
        let text = self.put_text(id.into(), Field::Criterion);
        let now = GoalNow {
            held: held(owner),
            title,
            summary: None,
            state: GoalState::Candidate,
            version: Version::default(),
            draft: Some(GoalDef {
                outcome: None,
                scope: None,
                out_of_scope: None,
                criteria: [(criterion, 1)].into(),
            }),
            assignee: None,
        };
        let made = self.act(owner);
        self.apply_all(&[
            Change::Add(Fixed::Criterion {
                id: criterion,
                revision: 1,
                goal: id,
                text,
                requires: children.into(),
            }),
            Change::Make(Object::Goal(Goal { id, made, now })),
        ]);
        id
    }

    pub fn put_doc(&mut self, owner: ActorId) -> DocId {
        let id = DocId(self.ids.next());
        let title = self.put_text(id.into(), Field::Title);
        let now = DocNow {
            held: held(owner),
            title,
            summary: None,
            state: DocState::Draft,
            version: Version {
                now: Ver::new(1),
                used: 1,
            },
            replaced_by: None,
        };
        let (made, body) = (self.act(owner), self.put_text(id.into(), Field::Body));
        let first = Fixed::DocVersion {
            doc: id,
            version: Ver::new(1).unwrap(),
            body,
            note: None,
            act: made,
        };
        self.apply_all(&[
            Change::Add(first),
            Change::Make(Object::Doc(Doc { id, made, now })),
        ]);
        id
    }

    /// `asker` から `to` への、決める問いを置く。
    pub fn put_question(&mut self, asker: ActorId, to: ActorId, on: &[Node]) -> QuestionId {
        let id = QuestionId(self.ids.next());
        let title = self.put_text(id.into(), Field::Title);
        let (made, version) = (self.act(asker), Ver::new(1));
        let now = QuestionNow {
            held: held(asker),
            title,
            summary: None,
            state: QuestionState::Open,
            version: Version {
                now: version,
                used: 1,
            },
            person_only: false,
            deferred_until: None,
        };
        let def = QuestionDef {
            text: self.put_text(id.into(), Field::QuestionText),
            options: Vec::new(),
            recommended: None,
            recommended_reason: None,
            targets: Vec::new(),
        };
        let (question, act) = (id, made);
        let version = version.unwrap();
        self.apply_all(&[
            Change::Add(Fixed::QuestionVersion {
                question,
                version,
                def,
                act,
            }),
            Change::Make(Object::Question(Question {
                id,
                kind: QuestionKind::Decide,
                to: Some(to),
                group: None,
                made,
                now,
            })),
        ]);
        for on in on.iter().copied() {
            self.apply_all(&[Change::Link(Edge::Question { question, on })]);
        }
        id
    }

    /// 成果物の版を置く。`run` は作った実行。
    pub fn put_artifact(
        &mut self,
        owner: ActorId,
        made_from: &[Obj],
        run: Option<RunId>,
    ) -> ArtifactId {
        let made = self.act(owner);
        self.make_artifact(made, made_from, run)
    }

    fn make_artifact(&mut self, made: Act, made_from: &[Obj], run: Option<RunId>) -> ArtifactId {
        let id = ArtifactId(self.ids.next());
        let [title, kind] =
            [Field::Title, Field::ArtifactKind].map(|field| self.put_text(id.into(), field));
        let version = Ver::new(1);
        let now = ArtifactNow {
            held: held(made.by),
            title,
            summary: None,
            version: Version {
                now: version,
                used: 1,
            },
            availability: Availability::Available,
        };
        let made_from = made_from
            .iter()
            .map(|to| self.put_ref(id.into(), Role::MadeFrom, *to));
        let first = ArtifactVersion {
            artifact: id,
            version: version.unwrap(),
            place: None,
            digest: None,
            availability: Availability::Available,
            made_from: made_from.collect(),
            made_by: run,
            act: made,
        };
        self.apply_all(&[
            Change::Add(Fixed::ArtifactVersion(first)),
            Change::Make(Object::Artifact(Artifact {
                id,
                kind,
                made,
                now,
            })),
        ]);
        id
    }

    /// `worker` の成功した実行と、受入待ちでない報告を置く。返すのは、一緒に登録した成果物も。
    /// 報告には、前からある成果物 `listed` も挙げる。
    pub fn put_report(
        &mut self,
        task: TaskId,
        worker: ActorId,
        listed: &[ArtifactId],
    ) -> (RunId, ReportId, ArtifactId) {
        let made = self.act(worker);
        let run = self.make_run((task, worker), made, RunState::Succeeded);
        let artifact = self.make_artifact(made, &[], Some(run));
        let artifacts = listed.iter().chain([&artifact]);
        let artifacts = artifacts.map(|id| (*id, Ver::new(1).unwrap())).collect();
        let state = ReportState::Recorded;
        let id = self.make_report((task, worker), run, made, state, artifacts);
        (run, id, artifact)
    }

    /// `from` が `to` を、`role` として使う。
    pub fn put_ref(&mut self, from: Obj, role: Role, to: Obj) -> RefId {
        let (id, to) = (RefId(self.ids.next()), Ref::Wmh(to, None, None));
        self.apply_all(&[Change::Add(Fixed::Ref { id, from, role, to })]);
        id
    }

    /// `from` が、ほかの製品の `to` を指す。
    pub fn put_outside_ref(&mut self, from: Obj, role: Role, to: &str) -> RefId {
        let id = RefId(self.ids.next());
        let to = Ref::parse(to).unwrap();
        let to = to.map(|body| {
            let id = TextId(self.ids.next());
            let (of, field, audience) = (from, Field::Reference, None);
            self.apply_all(&[Change::Text(NewText {
                id,
                of,
                field,
                body,
                audience,
            })]);
            id
        });
        self.apply_all(&[Change::Add(Fixed::Ref { id, from, role, to })]);
        id
    }

    pub fn put_in_project(&mut self, project: ProjectId, obj: Obj) {
        self.apply_all(&[Change::Link(Edge::Project { project, obj })]);
    }

    /// 任せた記録を、直接残す。
    pub fn put_entrusted(&mut self, pairs: &[(ActorId, ActorId)], by: EntrustedBy) {
        for (from, to) in pairs.iter().copied() {
            let act = self.act(from);
            self.apply_all(&[Change::Add(Fixed::Entrustment { from, to, by, act })]);
        }
    }

    fn put_text(&mut self, of: Obj, field: Field) -> TextId {
        self.put_words(of, field, "題")
    }

    fn put_words(&mut self, of: Obj, field: Field, body: &str) -> TextId {
        let (id, body) = (TextId(self.ids.next()), body.into());
        self.apply_all(&[Change::Text(NewText {
            id,
            of,
            field,
            body,
            audience: None,
        })]);
        id
    }

    pub fn act(&mut self, by: ActorId) -> Act {
        Act {
            by,
            decided_by: by,
            channel: Channel::Cli,
            source: None,
            at: Time(1),
            op: OpId(self.ids.next()),
        }
    }

    /// `team` に、エージェント二人と、権利を任せられる対象を足す。
    ///
    /// 人のGoalの下に、エージェントのGoalとTask、その下に別のエージェントのTaskがある。文書は、
    /// 結び付きを持たない。
    pub fn with_nodes() -> Self {
        static MADE: OnceLock<World> = OnceLock::new();
        MADE.get_or_init(|| {
            let mut world = Self::team();
            let admin = by(world.actors[0]);
            for _ in 0..2 {
                world.run(&admin, &add_actor(ActorKind::Agent, false));
            }
            let [person, lead, worker] = [0, 2, 4].map(|at| world.actors[at]);
            let goal = world.put_goal(lead, &[]);
            world.put_goal(person, &[goal]);
            let task = world.put_task(lead, None, &[goal]);
            world.put_task(worker, Some(task), &[]);
            world.put_task(person, None, &[]);
            world.put_doc(lead);
            world
        })
        .clone()
    }

    /// `with_nodes` に、いろいろな状態のTaskを足す。
    pub fn with_tasks() -> Self {
        static MADE: OnceLock<World> = OnceLock::new();
        MADE.get_or_init(|| {
            let mut world = Self::with_nodes();
            let [person, lead, automation, worker] = [0, 2, 3, 4].map(|at| world.actors[at]);
            // 依頼者の決まっていない下書き。上と下に、違う決定権者がいる
            let Node::Task(upper) = world.nodes[2] else {
                panic!()
            };
            let task = world.put_unrequested(worker, Some(upper));
            world.put_task(lead, Some(task), &[]);
            // 依頼者の決まらないまま、管理者が引き取った下書き
            let on = Node::Task(world.put_unrequested(lead, None));
            let expect = None;
            world.run(
                &by(person),
                &Op::GrantTakeOver(GrantTakeOver { on, expect }),
            );
            for (owner, assignee, state) in [
                (lead, None, TaskState::Draft),
                (person, None, TaskState::Ready),
                (person, Some(automation), TaskState::Ready),
                (lead, Some(worker), TaskState::InProgress),
                (person, Some(worker), TaskState::InProgress),
                (lead, Some(worker), TaskState::InReview),
                (person, Some(worker), TaskState::Done),
                (lead, None, TaskState::Cancelled),
            ] {
                let task = world.put_fixed_task(owner, assignee, state);
                if (owner, state) == (person, TaskState::InProgress) {
                    // 前の実行の結果は、まだ届いていない
                    let act = world.act(worker);
                    world.make_run((task, worker), act, RunState::Unknown);
                    world.put_running(task, worker);
                }
            }
            // 前の担当の、結果の届いていない実行があるTaskと、取り込むもののないTaskを待つTask
            let working = TaskState::InProgress;
            let lost = world.put_fixed_task(person, Some(worker), working);
            let run = world.put_running(lost, lead);
            let settle = RunSettle {
                run,
                expect: None,
                to: Settled::Unknown,
                reason: "理由".into(),
            };
            world.run(&by(worker), &Op::RunSettle(settle));
            let stuck = world.put_fixed_task(person, Some(worker), working);
            // 人が担当で、まだ始めていない
            world.put_fixed_task(lead, Some(person), working);
            // 作業中に、版が変わった
            for (owner, worker) in [(person, worker), (lead, worker), (person, person)] {
                let task = world.put_fixed_task(owner, Some(worker), working);
                world.run(&by(owner), &rescope(task));
            }
            let on = world.put_fixed_task(person, Some(worker), TaskState::Done);
            world.put_dependency(stuck, on, true);
            world.put_artifact(person, &[], None);
            world.put_artifact(lead, &[], None);
            // 受け入れたTaskを使い始めたTaskと、許可のある自分の結果、古い版で行われた報告
            let used = world.put_fixed_task(person, Some(worker), working);
            world.put_dependency(used, on, false);
            world.put_running(used, worker);
            let own = world.put_fixed_task(lead, Some(lead), TaskState::InReview);
            let permit = GrantGive {
                on: Node::Task(own),
                expect: None,
                power: Power::OwnResults,
                to: lead,
                may_delegate: false,
                on_behalf_of: None,
            };
            world.run(&by(person), &Op::GrantGive(permit.clone()));
            // 実行した本人が受入を任せた相手と、上のGoalの決定権者が許せる、許可のない自分の結果
            let accept = GrantGive {
                power: Power::Right(Right::Accept),
                to: worker,
                ..permit
            };
            world.run(&by(lead), &Op::GrantGive(accept));
            let bare = world.put_fixed_task(lead, Some(lead), TaskState::InReview);
            let Node::Goal(goal) = world.nodes[1] else {
                panic!()
            };
            world.apply_all(&[Change::Link(Edge::TaskGoal { task: bare, goal })]);
            let old = world.put_fixed_task(person, Some(worker), TaskState::InReview);
            let fields = TaskFields {
                scope: Some("範囲".into()),
                ..TaskFields::default()
            };
            let edit = TaskEdit {
                task: old,
                expect: None,
                title: None,
                summary: None,
                fields,
                requester: None,
                assignee: None,
                parent: None,
                goals: None,
                projects: None,
                derived_from: Vec::new(),
                reason: None,
            };
            world.run(&by(person), &Op::TaskEdit(edit));
            // 終わった親と子、依存、待つ理由
            for state in [TaskState::Done, TaskState::Cancelled] {
                let [parent, child] =
                    [person, lead].map(|own| world.put_fixed_task(own, None, state));
                world.put_under(child, parent);
            }
            let [first, second, third] =
                [person, lead, lead].map(|own| world.put_fixed_task(own, None, TaskState::Ready));
            world.put_dependency(second, first, true);
            world.put_dependency(third, second, false);
            // 終わっていない下のTaskを持つ親。実行、受入待ち、孫がある
            let top = world.put_fixed_task(person, None, TaskState::InProgress);
            for (owner, state) in [
                (lead, TaskState::InProgress),
                (worker, TaskState::InReview),
                (lead, TaskState::Ready),
            ] {
                let child = world.put_fixed_task(owner, None, state);
                world.put_under(child, top);
                if state == TaskState::InProgress {
                    world.put_running(child, worker);
                    let low = world.put_task(worker, Some(child), &[]);
                    let hidden = world.put_task(lead, Some(low), &[]);
                    world.run(&by(lead), &close_only(hidden.into(), "codex"));
                }
                if state == TaskState::Ready {
                    // 上は読めて、これだけが読めない相手がいる
                    world.run(&by(owner), &close_only(child.into(), "codex"));
                }
            }
            // もう訂正してある報告
            let corrects = world.accepted(on).unwrap().map(|own| own.report);
            let again = RunReport {
                on: Reported::Task(on, None),
                expect: None,
                result: Ending::Succeeded,
                summary: "要点".into(),
                body: "本文".into(),
                checked: None,
                unchecked: None,
                checks: Vec::new(),
                artifacts: Vec::new(),
                corrects,
                executor: None,
                ai: None,
                external: None,
                derived_from: Vec::new(),
            };
            world.run(&by(worker), &Op::RunReport(again));
            let question = world.put_question(lead, person, &[]);
            world.put_wait(second, Some(question), true);
            world.put_wait(third, None, false);
            world
        })
        .clone()
    }

    /// `with_nodes` に、いろいろな状態のGoalを足す。
    pub fn with_goals() -> Self {
        static MADE: OnceLock<World> = OnceLock::new();
        MADE.get_or_init(|| {
            let mut world = Self::with_nodes();
            let [person, lead, worker] = [0, 2, 4].map(|at| world.actors[at]);
            let add = |world: &mut World, maker, requester, requires: &[GoalId]| {
                let texts = ["一", "二"].iter().enumerate();
                let criteria = texts.map(|(at, text)| CriterionInput {
                    id: None,
                    text: (*text).into(),
                    requires: (at == 0).then(|| requires.into()),
                });
                let add = GoalAdd {
                    title: "題".into(),
                    fields: GoalFields {
                        criteria: Some(criteria.collect()),
                        ..GoalFields::default()
                    },
                    requester,
                    assignee: requester.map(|_| worker),
                    ..GoalAdd::default()
                };
                GoalId(world.run(&by(maker), &Op::GoalAdd(add)).items[0].obj.id)
            };
            let start = |world: &mut World, owner, goal| {
                let step = GoalStep { goal, expect: None };
                world.run(&by(owner), &Op::GoalStart(step));
            };
            let low = add(&mut world, person, Some(person), &[]);
            let middle = add(&mut world, lead, Some(lead), &[low]);
            for (owner, goal) in [(person, low), (lead, middle)] {
                start(&mut world, owner, goal);
            }
            add(&mut world, lead, Some(person), &[middle]);
            // 文面が同じで、必要な子の違う条件
            let twin = |child| CriterionInput {
                id: None,
                text: "一".into(),
                requires: Some([child].into()),
            };
            let twins = GoalAdd {
                title: "題".into(),
                fields: GoalFields {
                    criteria: Some([twin(low), twin(middle)].into()),
                    ..GoalFields::default()
                },
                requester: Some(person),
                assignee: Some(worker),
                ..GoalAdd::default()
            };
            world.run(&by(person), &Op::GoalAdd(twins));
            add(&mut world, lead, None, &[]);
            // 依頼者の決まらないまま、管理者が引き取った候補
            let on = Node::Goal(add(&mut world, lead, None, &[]));
            let expect = None;
            let take_over = GrantTakeOver { on, expect };
            world.run(&by(person), &Op::GrantTakeOver(take_over));
            let hidden = add(&mut world, person, Some(person), &[]);
            start(&mut world, person, hidden);
            let top = add(&mut world, person, Some(person), &[hidden]);
            start(&mut world, person, top);
            world.run(&by(person), &close_only(hidden.into(), "codex"));
            // 受け入れた報告と、受入待ちの報告
            let done = world.put_fixed_task(person, Some(worker), TaskState::Done);
            world.put_fixed_task(person, Some(worker), TaskState::Done);
            world.put_fixed_task(person, Some(worker), TaskState::InReview);
            world.put_artifact(person, &[], None);
            // 達成したGoalと、それで「満たした」とした親、中止したGoal
            let report = world.accepted(done).unwrap().unwrap().report;
            let achieved = add(&mut world, person, Some(person), &[]);
            start(&mut world, person, achieved);
            let reads = Request {
                given: Given {
                    reader_arg: Some(Reader::Human),
                    ..by(person).given
                },
                ..by(person)
            };
            let assess = |world: &mut World, goal, evidence: &[Ref]| {
                let Object::Goal(own) = &world.objects[&Obj::from(goal)] else {
                    panic!()
                };
                for (criterion, _) in world.goal_now(own).criteria {
                    let own = GoalAssess {
                        goal,
                        expect: None,
                        criterion,
                        result: Assessed::Met,
                        evidence: evidence.into(),
                        note: None,
                    };
                    world.run(&reads, &Op::GoalAssess(own));
                }
            };
            assess(&mut world, achieved, &[Ref::Wmh(report.into(), None, None)]);
            let Object::Goal(own) = &world.objects[&achieved.into()] else {
                panic!()
            };
            let achieve = GoalAchieve {
                goal: achieved,
                expect: Some(own.now.held.rev),
                note: None,
            };
            world.run(&reads, &Op::GoalAchieve(achieve));
            let parent = add(&mut world, person, Some(person), &[achieved]);
            start(&mut world, person, parent);
            let outside = Ref::parse("git:9f1c2d3@1111aaaa:docs/list.md").unwrap();
            let accepted = Ref::Wmh(report.into(), None, None);
            assess(&mut world, parent, &[outside, accepted]);
            // 子の達成だけで満たせるGoal
            let only = GoalAdd {
                title: "題".into(),
                fields: GoalFields {
                    criteria: Some(
                        [CriterionInput {
                            id: None,
                            text: "一".into(),
                            requires: Some([achieved].into()),
                        }]
                        .into(),
                    ),
                    ..GoalFields::default()
                },
                requester: Some(person),
                assignee: Some(person),
                ..GoalAdd::default()
            };
            let outcome = world.run(&by(person), &Op::GoalAdd(only));
            let only = GoalId(outcome.items[0].obj.id);
            start(&mut world, person, only);
            assess(&mut world, only, &[]);
            for begun in [true, false] {
                let goal = add(&mut world, person, Some(person), &[]);
                if begun {
                    start(&mut world, person, goal);
                }
                let turn = GoalTurn {
                    goal,
                    expect: None,
                    reason: "理由".into(),
                };
                world.run(&by(person), &Op::GoalAbandon(turn));
            }
            world
        })
        .clone()
    }

    /// `with_nodes` に、問い、報告、成果物と、結び付き、元の関係を足す。
    ///
    /// 元の関係は、結び付きと交わり、輪も一つある。
    pub fn with_records() -> Self {
        static MADE: OnceLock<World> = OnceLock::new();
        MADE.get_or_init(|| {
            let mut world = Self::with_nodes();
            let [person, lead, worker] = [0, 2, 4].map(|at| world.actors[at]);
            let [goal, top, task, child, alone, doc] = [0, 1, 2, 3, 4, 5].map(|at| world.nodes[at]);
            let Node::Task(child_task) = child else {
                panic!()
            };
            let [first, second] = [world.projects[0], world.projects[1]];
            for on in [top, alone, doc] {
                world.put_in_project(first, on.into());
            }
            let about_goal = world.put_question(lead, person, &[goal]);
            world.put_question(worker, person, &[child, task]);
            world.put_in_project(second, about_goal.into());
            let old = world.put_artifact(person, &[], None);
            let (_, report, artifact) = world.put_report(child_task, worker, &[old]);
            world.put_artifact(lead, &[artifact.into()], None);
            let note = world.put_doc(worker);
            for (user, source) in [
                (note.into(), report.into()),
                (alone.into(), Obj::from(note)),
                (doc.into(), alone.into()),
                (note.into(), doc.into()),
            ] {
                world.put_ref(user, Role::DerivedFrom, source);
            }
            world
        })
        .clone()
    }

    /// `with_nodes` に、受け入れた成果物、Taskを送れない成果物、成果物を元にした成果物とTaskを足す。
    pub fn with_artifacts() -> Self {
        static MADE: OnceLock<World> = OnceLock::new();
        MADE.get_or_init(|| {
            let mut world = Self::with_nodes();
            let [person, lead, worker] = [0, 2, 4].map(|at| world.actors[at]);
            let content = |place: &str, from: Option<Obj>| ArtifactContent {
                place: Some(place.into()),
                made_from: from.map(|to| [Ref::Wmh(to, None, None)].into()),
                ..ArtifactContent::default()
            };
            let register = |world: &mut World, content| {
                let add = ArtifactAdd {
                    title: "題".into(),
                    summary: None,
                    kind: "code".into(),
                    content,
                    ai: None,
                    external: None,
                    derived_from: Vec::new(),
                };
                world.run(&by(worker), &Op::ArtifactAdd(add)).items[0].obj
            };
            let first = register(&mut world, content("a", None));
            register(&mut world, content("b", Some(first)));
            for (owner, accepts) in [(person, true), (person, false), (lead, false)] {
                let task = world.put_fixed_task(owner, Some(worker), TaskState::InProgress);
                world.put_running(task, worker);
                let report = RunReport {
                    on: Reported::Task(task, None),
                    expect: None,
                    result: Ending::Succeeded,
                    summary: "要点".into(),
                    body: "本文".into(),
                    checked: None,
                    unchecked: None,
                    checks: Vec::new(),
                    artifacts: [ReportedArtifact::New {
                        title: "題".into(),
                        kind: "code".into(),
                        content: content("a", None),
                    }]
                    .into(),
                    corrects: None,
                    executor: None,
                    ai: None,
                    external: None,
                    derived_from: Vec::new(),
                };
                let made = world.run(&by(worker), &Op::RunReport(report)).items[2].obj;
                let Object::Task(own) = &world.objects[&task.into()] else {
                    panic!()
                };
                if accepts {
                    let accept = TaskAccept {
                        task,
                        expect: Some(own.now.held.rev),
                        report: own.now.in_review.unwrap(),
                        meets_current: false,
                        note: None,
                    };
                    world.run(&by(owner), &Op::TaskAccept(accept));
                } else if owner == person {
                    // Taskは送れないが、成果物だけは送れるようにする
                    world.run(&by(person), &close_only(task.into(), "codex"));
                    let mut human = by(person);
                    human.given.reader_arg = Some(Reader::Human);
                    let open = Visibility {
                        targets: [(made, None)].into(),
                        ai: Some(Ai::new(Permission::Allow, BTreeMap::new())),
                        external: None,
                        linked: None,
                        reason: None,
                    };
                    world.run(&human, &Op::Visibility(open));
                }
            }
            for _ in 0..2 {
                let task = world.put_fixed_task(lead, Some(worker), TaskState::InProgress);
                world.put_ref(task.into(), Role::DerivedFrom, first);
                world.put_running(task, worker);
            }
            world
        })
        .clone()
    }

    /// `with_nodes` に、エージェントが人の判断を代わりに残した記録を、判断の種類ごとに足す。
    pub fn with_proxies() -> Self {
        static MADE: OnceLock<World> = OnceLock::new();
        MADE.get_or_init(|| {
            let mut world = Self::with_nodes();
            let [person, lead, worker] = [0, 2, 4].map(|at| world.actors[at]);
            let told = proxy(lead, person);
            let ready = |world: &mut World, parent| {
                let add = TaskAdd {
                    title: "題".into(),
                    fields: TaskFields {
                        purpose: Some("a".into()),
                        conditions: Some(["a".into()].into()),
                        ..TaskFields::default()
                    },
                    requester: Some(person),
                    assignee: Some(worker),
                    parent,
                    ready: true,
                    ..TaskAdd::default()
                };
                TaskId(world.run(&told, &Op::TaskAdd(add)).items[0].obj.id)
            };
            let step = |task| TaskStep { task, expect: None };
            let hand_in = |world: &mut World, task| {
                world.run(&by(worker), &Op::TaskTake(step(task)));
                let report = RunReport {
                    on: Reported::Task(task, None),
                    expect: None,
                    result: Ending::Succeeded,
                    summary: "要点".into(),
                    body: "本文".into(),
                    checked: None,
                    unchecked: None,
                    checks: Vec::new(),
                    artifacts: Vec::new(),
                    corrects: None,
                    executor: None,
                    ai: None,
                    external: None,
                    derived_from: Vec::new(),
                };
                world.run(&by(worker), &Op::RunReport(report));
            };
            let accept = |world: &mut World, task: TaskId| {
                let Object::Task(own) = &world.objects[&task.into()] else {
                    panic!()
                };
                let accept = TaskAccept {
                    task,
                    expect: Some(own.now.held.rev),
                    report: own.now.in_review.unwrap(),
                    meets_current: false,
                    note: None,
                };
                world.run(&told, &Op::TaskAccept(accept));
            };
            // 依頼した親と子、動いている実行のあるもの、受け入れた親と子
            let top = ready(&mut world, None);
            let low = ready(&mut world, Some(top));
            ready(&mut world, Some(low));
            let busy = ready(&mut world, None);
            world.run(&by(worker), &Op::TaskTake(step(busy)));
            world.run(&by(worker), &Op::RunStart(step(busy)));
            for _ in 0..2 {
                let parent = ready(&mut world, None);
                let child = ready(&mut world, Some(parent));
                for task in [child, parent] {
                    hand_in(&mut world, task);
                    accept(&mut world, task);
                }
                // 受け入れたものを使い始めたTask
                let user = ready(&mut world, None);
                world.put_dependency(user, child, false);
                world.run(&by(worker), &Op::TaskTake(step(user)));
                world.run(&by(worker), &Op::RunStart(step(user)));
            }
            let done = ready(&mut world, Some(top));
            hand_in(&mut world, done);
            accept(&mut world, done);
            let sent = ready(&mut world, None);
            hand_in(&mut world, sent);
            // 中止した親と子
            for _ in 0..2 {
                let parent = ready(&mut world, None);
                let child = ready(&mut world, Some(parent));
                for task in [child, parent] {
                    let cancel = TaskCancel {
                        task,
                        expect: None,
                        reason: "理由".into(),
                        keep: Vec::new(),
                        end_runs: false,
                    };
                    world.run(&told, &Op::TaskCancel(cancel));
                }
            }
            let goal = |world: &mut World, requires: &[GoalId], start: bool| {
                let add = GoalAdd {
                    title: "題".into(),
                    fields: GoalFields {
                        criteria: Some(
                            [CriterionInput {
                                id: None,
                                text: "一".into(),
                                requires: Some(requires.into()),
                            }]
                            .into(),
                        ),
                        ..GoalFields::default()
                    },
                    requester: Some(person),
                    assignee: Some(lead),
                    ..GoalAdd::default()
                };
                let goal = GoalId(world.run(&told, &Op::GoalAdd(add)).items[0].obj.id);
                if start {
                    let step = GoalStep { goal, expect: None };
                    world.run(&told, &Op::GoalStart(step));
                }
                goal
            };
            let achieve = |world: &mut World, goal: GoalId, evidence: &[Ref]| {
                let own = |world: &World| match &world.objects[&goal.into()] {
                    Object::Goal(own) => own.clone(),
                    other => panic!("{other:?}"),
                };
                let assess = GoalAssess {
                    goal,
                    expect: None,
                    criterion: world.goal_now(&own(world)).criteria[0].0,
                    result: Assessed::Met,
                    evidence: evidence.into(),
                    note: None,
                };
                world.run(&told, &Op::GoalAssess(assess));
                let achieve = GoalAchieve {
                    goal,
                    expect: Some(own(world).now.held.rev),
                    note: None,
                };
                world.run(&told, &Op::GoalAchieve(achieve));
            };
            goal(&mut world, &[], true);
            let first = goal(&mut world, &[], true);
            let outside = Ref::parse("git:9f1c2d3@1111aaaa:docs/list.md").unwrap();
            achieve(&mut world, first, &[outside]);
            let upper = goal(&mut world, &[first], true);
            achieve(&mut world, upper, &[]);
            for start in [true, false] {
                let turn = GoalTurn {
                    goal: goal(&mut world, &[], start),
                    expect: None,
                    reason: "理由".into(),
                };
                world.run(&told, &Op::GoalAbandon(turn));
            }
            // 確定した問い、渡した権利と許可、厳しくした対象
            for _ in 0..2 {
                let question = world.put_question(lead, person, &[]);
                let conclude = QuestionConclude {
                    items: [ConcludeItem {
                        question,
                        expect: Some(Rev(1)),
                        answer: ConclusionInput {
                            text: Some("答え".into()),
                            ..ConclusionInput::default()
                        },
                        for_old_target: false,
                    }]
                    .into(),
                };
                world.run(&told, &Op::QuestionConclude(conclude));
            }
            for power in [Power::Right(Right::Accept), Power::OwnResults] {
                let give = GrantGive {
                    on: Node::Task(sent),
                    expect: None,
                    power,
                    to: worker,
                    may_delegate: false,
                    on_behalf_of: None,
                };
                world.run(&told, &Op::GrantGive(give));
            }
            let close = Visibility {
                targets: [(first.into(), None), (sent.into(), None)].into(),
                ai: Some(deny("codex")),
                external: None,
                linked: Some(false),
                reason: None,
            };
            world.run(&told, &Op::Visibility(close));
            world
        })
        .clone()
    }

    /// `with_records` に、いろいろな状態の文書と、結び付きを足す。
    pub fn with_docs() -> Self {
        static MADE: OnceLock<World> = OnceLock::new();
        MADE.get_or_init(|| {
            let mut world = Self::with_records();
            let [person, lead, worker] = [0, 2, 4].map(|at| world.actors[at]);
            let add = |world: &mut World, who, state, projects: &[ProjectId]| {
                let add = DocAdd {
                    title: "題".into(),
                    summary: Some("a".into()),
                    body: "a".into(),
                    state: Some(state),
                    projects: projects.into(),
                    ..DocAdd::default()
                };
                DocId(world.run(&by(who), &Op::DocAdd(add)).items[0].obj.id)
            };
            let revise = |world: &mut World, who, doc: DocId, edit: &dyn Fn(&mut DocRevise)| {
                let Object::Doc(own) = &world.objects[&doc.into()] else {
                    panic!()
                };
                let mut own = DocRevise {
                    doc,
                    expect: Some(own.now.held.rev),
                    title: None,
                    body: None,
                    summary: None,
                    projects: None,
                    state: None,
                    replaced_by: None,
                    note: None,
                    derived_from: Vec::new(),
                };
                edit(&mut own);
                world.run(&by(who), &Op::DocRevise(own));
            };
            // 一の後が二、二の後が三
            let project = world.projects[0];
            let [first, second, third] = [
                (person, DocState::Draft),
                (lead, DocState::Current),
                (person, DocState::Current),
            ]
            .map(|(who, state)| add(&mut world, who, state, &[project]));
            revise(&mut world, person, first, &|own| {
                own.replaced_by = Some(second);
            });
            revise(&mut world, lead, second, &|own| {
                own.replaced_by = Some(third)
            });
            revise(&mut world, person, third, &|own| {
                own.body = Some("b".into())
            });
            // 送れない文書と、それに置き換えた文書
            let hidden = add(&mut world, person, DocState::Current, &[]);
            let before = add(&mut world, person, DocState::Current, &[]);
            revise(&mut world, person, before, &|own| {
                own.replaced_by = Some(hidden);
            });
            world.run(&by(person), &close_only(hidden.into(), "codex"));
            // 三の後の版を足すと知らせる相手。Taskの一つは送れない
            let cited = Ref::Wmh(third.into(), Ver::new(1), None);
            for name in [None, Some("codex")] {
                let add = TaskAdd {
                    title: "題".into(),
                    fields: TaskFields {
                        inputs: Some([cited.clone()].into()),
                        ..TaskFields::default()
                    },
                    ai: name.map(deny),
                    ..TaskAdd::default()
                };
                world.run(&by(person), &Op::TaskAdd(add));
            }
            let ask = QuestionDraft {
                kind: QuestionKind::Decide,
                to: Some(lead),
                title: "題".into(),
                summary: None,
                text: "一".into(),
                options: Vec::new(),
                recommended: None,
                recommended_reason: None,
                targets: [cited.clone()].into(),
                links: Vec::new(),
                person_only: false,
                requester: None,
                ai: None,
                external: None,
                derived_from: Vec::new(),
                conclusion: None,
            };
            let ask = QuestionAsk {
                group_title: None,
                questions: [ask].into(),
            };
            world.run(&by(person), &Op::QuestionAsk(ask));
            let aim = GoalAdd {
                title: "題".into(),
                fields: GoalFields {
                    criteria: Some(
                        [CriterionInput {
                            id: None,
                            text: "一".into(),
                            requires: None,
                        }]
                        .into(),
                    ),
                    ..GoalFields::default()
                },
                assignee: Some(person),
                ..GoalAdd::default()
            };
            let goal = world.run(&by(person), &Op::GoalAdd(aim)).items[0].obj;
            let goal = GoalId(goal.id);
            let step = GoalStep { goal, expect: None };
            world.run(&by(person), &Op::GoalStart(step));
            let Object::Goal(own) = &world.objects[&goal.into()] else {
                panic!()
            };
            let assess = GoalAssess {
                goal,
                expect: None,
                criterion: world.goal_now(own).criteria[0].0,
                result: Assessed::Met,
                evidence: [cited].into(),
                note: None,
            };
            world.run(&by(person), &Op::GoalAssess(assess));
            // ほかの人に任せた文書
            let shared = add(&mut world, person, DocState::Rejected, &[]);
            let give = GrantGive {
                on: Node::Doc(shared),
                expect: None,
                power: Power::Right(Right::Manage),
                to: worker,
                may_delegate: false,
                on_behalf_of: None,
            };
            world.run(&by(person), &Op::GrantGive(give));

            let link = |from: Obj, to: &str, role| {
                let to = Ref::parse(to).unwrap();
                Op::LinkAdd(LinkStep {
                    from,
                    expect: None,
                    to,
                    role,
                })
            };
            let path = "git:9f1c2d3@1111aaaa:docs/list.md";
            let ends = world.records.clone();
            for from in ends.into_iter().filter(|own| own.kind != Kind::Run) {
                let who = match &world.objects[&from] {
                    Object::Question(own) => own.made.by,
                    Object::Report(own) => own.made.by,
                    Object::Artifact(own) => own.made.by,
                    other => panic!("{other:?}"),
                };
                world.run(&by(who), &link(from, path, LinkRole::ReflectedIn));
            }
            let to = std::format!("{}@1", Obj::from(third));
            world.run(&by(person), &link(project.into(), &to, LinkRole::Related));
            // 文書は送れるが、結んだ先のパスだけが送れない
            let told = Request {
                conversation: Conversation::Value(deny("codex")),
                ..by(lead)
            };
            for role in LinkRole::ALL {
                world.run(&told, &link(second.into(), path, *role));
            }
            world
        })
        .clone()
    }

    /// `with_records` に、組、確かめる問い、「本人が答える」問い、保留と終結の問いを足す。
    pub fn with_questions() -> Self {
        static MADE: OnceLock<World> = OnceLock::new();
        MADE.get_or_init(|| {
            let mut world = Self::with_records();
            let [person, lead, worker] = [0, 2, 4].map(|at| world.actors[at]);
            let draft = |to: Option<ActorId>, name: Option<&str>| QuestionDraft {
                kind: match to {
                    Some(_) => QuestionKind::Decide,
                    None => QuestionKind::Fact,
                },
                to,
                title: "題".into(),
                summary: None,
                text: "一".into(),
                options: ["一", "二"]
                    .map(|label| OptionInput {
                        label: label.into(),
                        text: None,
                    })
                    .into(),
                recommended: Some(1),
                recommended_reason: None,
                targets: Vec::new(),
                links: Vec::new(),
                person_only: name.is_some(),
                requester: None,
                ai: name.map(deny),
                external: None,
                derived_from: Vec::new(),
                conclusion: None,
            };
            let group = QuestionAsk {
                group_title: Some("組の題".into()),
                questions: [draft(Some(person), None), draft(Some(lead), Some("codex"))].into(),
            };
            world.run(&by(worker), &Op::QuestionAsk(group));
            let one = |own| {
                Op::QuestionAsk(QuestionAsk {
                    group_title: None,
                    questions: [own].into(),
                })
            };
            // 対象の参照に、送れない相手のある文章を持つ問い
            let path = Ref::parse("git:9f1c2d3@1111aaaa:docs/list.md").unwrap();
            let request = Request {
                conversation: Conversation::Value(deny("codex")),
                ..by(lead)
            };
            let own = QuestionDraft {
                targets: [path].into(),
                ..draft(None, None)
            };
            let asked = world.run(&request, &one(own)).items[0].obj;
            let Some(Object::Question(own)) = world.objects.get_mut(&asked) else {
                panic!()
            };
            own.now.held.audience.ai = Ai::new(Permission::Allow, BTreeMap::new());
            world.run(&by(lead), &one(draft(Some(person), Some("other"))));
            // 宛先が認めた相手のいる問い。保留、本人が確定、認めた相手が確定、「本人が答える」
            let on = world.nodes[1];
            let answer = GrantGive {
                on,
                expect: None,
                power: Power::Right(Right::Answer),
                to: lead,
                may_delegate: true,
                on_behalf_of: None,
            };
            world.run(&by(person), &Op::GrantGive(answer));
            let tied = |name| QuestionDraft {
                links: [on].into(),
                ..draft(Some(person), name)
            };
            let say = |question| {
                Op::QuestionConclude(QuestionConclude {
                    items: [ConcludeItem {
                        question,
                        expect: Some(Rev(1)),
                        answer: ConclusionInput {
                            choice: Some(1),
                            ..ConclusionInput::default()
                        },
                        for_old_target: false,
                    }]
                    .into(),
                })
            };
            let ask = |world: &mut World, own| {
                QuestionId(world.run(&by(worker), &one(own)).items[0].obj.id)
            };
            let held = ask(&mut world, tied(None));
            let defer = QuestionDefer {
                question: held,
                expect: None,
                condition: "条件".into(),
                reason: None,
            };
            world.run(&by(lead), &Op::QuestionDefer(defer));
            for who in [person, lead] {
                let id = ask(&mut world, tied(None));
                world.run(&by(who), &say(id));
            }
            ask(&mut world, tied(None));
            ask(&mut world, tied(Some("other")));
            // 送れない文書と報告を対象にした、エージェント宛ての問い
            let doc = Obj::from(world.put_doc(person));
            let mut reports = world.records.iter().copied();
            let report = reports.rfind(|own| own.kind == Kind::Report);
            let about_doc = Ref::Wmh(doc, Ver::new(1), None);
            let about_report = Ref::Wmh(report.unwrap(), None, None);
            for (target, closer) in [(about_doc, person), (about_report, worker)] {
                let Ref::Wmh(obj, ..) = target else { panic!() };
                let own = QuestionDraft {
                    targets: [target].into(),
                    ..draft(Some(lead), None)
                };
                ask(&mut world, own);
                world.run(&by(closer), &close_only(obj, "codex"));
            }
            // 対象に新しい版が出た問いと、対象を送れない問い
            for hides in [false, true] {
                let about = ask(&mut world, tied(None));
                let target = Ref::Wmh(about.into(), Ver::new(1), None);
                let own = QuestionDraft {
                    targets: [target].into(),
                    ..tied(None)
                };
                ask(&mut world, own);
                let edit = QuestionEdit {
                    question: about,
                    expect: None,
                    title: None,
                    summary: None,
                    text: Some("二".into()),
                    options: None,
                    recommended: None,
                    recommended_reason: None,
                    targets: None,
                    links: None,
                    person_only: None,
                    derived_from: Vec::new(),
                };
                world.run(&by(worker), &Op::QuestionEdit(edit));
                if hides {
                    world.run(&by(worker), &close_only(about.into(), "codex"));
                }
            }
            world
        })
        .clone()
    }

    pub fn actor(&self, id: ActorId) -> Actor {
        match &self.objects[&id.into()] {
            Object::Actor(own) => own.clone(),
            other => panic!("{other:?}"),
        }
    }

    pub fn project(&self, id: ProjectId) -> Project {
        match &self.objects[&id.into()] {
            Object::Project(own) => own.clone(),
            other => panic!("{other:?}"),
        }
    }
}

fn held(owner: ActorId) -> Held {
    let (ai, external) = (Ai::new(Permission::Allow, BTreeMap::new()), External::None);
    Held {
        requester: Some(owner),
        owner,
        rev: Rev(1),
        audience: Audience { ai, external },
    }
}

pub fn provider(name: &str) -> Provider {
    Provider::parse(name).unwrap()
}

pub fn first(name: &str) -> Init {
    Init {
        admin_name: name.into(),
        channel: Channel::Cli,
        at: Time(0),
        op: OpId(Ulid::from_bits(6)),
        conversation: Conversation::NotGiven,
    }
}

/// 人が自分の操作として、画面のない端末から行う。
pub fn by(actor: ActorId) -> Request {
    Request {
        given: Given {
            actor_arg: Some(actor),
            ..Given::default()
        },
        decided_by: None,
        channel: Channel::Cli,
        source: None,
        at: Time(1),
        op: UNNAMED,
        conversation: Conversation::NotGiven,
    }
}

/// エージェントが、人の判断を代わりに記録する。
pub fn proxy(agent: ActorId, person: ActorId) -> Request {
    Request {
        decided_by: Some(person),
        source: Ref::parse("acz:thread/01QAP30VM0P3WHJWZ8S2GTZJ0Y#turn=3"),
        ..by(agent)
    }
}

pub fn add_actor(kind: ActorKind, admin: bool) -> Op {
    let name = String::from("名前");
    Op::ActorAdd(ActorAdd { name, kind, admin })
}

/// 何も変えない編集。
/// 範囲を書き換えて、新しい版にする。
pub fn rescope(task: TaskId) -> Op {
    Op::TaskEdit(TaskEdit {
        task,
        expect: None,
        title: None,
        summary: None,
        fields: TaskFields {
            scope: Some("別の範囲".into()),
            ..TaskFields::default()
        },
        requester: None,
        assignee: None,
        parent: None,
        goals: None,
        projects: None,
        derived_from: Vec::new(),
        reason: None,
    })
}

pub fn edit_actor(actor: ActorId) -> ActorEdit {
    let (expect, name, admin, state) = (None, None, None, None);
    ActorEdit {
        actor,
        expect,
        name,
        admin,
        state,
    }
}

/// 何も変えない編集。
pub fn edit_project(project: ProjectId) -> ProjectEdit {
    let (expect, title, summary, parent, state) = (None, None, None, None, None);
    ProjectEdit {
        project,
        expect,
        title,
        summary,
        parent,
        state,
    }
}

pub fn add_project() -> ProjectAdd {
    let title = "題".into();
    ProjectAdd {
        title,
        ..Default::default()
    }
}

/// 内容の元に挙げる。
pub fn from(project: ProjectId) -> Origin {
    let to = Ref::Wmh(project.into(), None, None);
    Origin { to, audience: None }
}

/// `obj` だけを、`name` に送れなくする。
pub fn close_only(obj: Obj, name: &str) -> Op {
    Op::Visibility(Visibility {
        targets: [(obj, None)].into(),
        ai: Some(deny(name)),
        external: None,
        linked: None,
        reason: None,
    })
}

pub fn deny(name: &str) -> Ai {
    let own = [(provider(name), Permission::Deny)];
    Ai::new(Permission::Allow, own.into())
}

// ---- 無作為の操作の列 ----

/// 一つの操作の元になる数の列。小さいほど、ありふれた操作になる。
pub type Dice = Vec<u8>;

pub fn dice() -> impl Strategy<Value = Dice> {
    many(any::<u8>(), 32)
}

pub fn config(cases: u32) -> Config {
    Config {
        cases,
        failure_persistence: None,
        ..Config::default()
    }
}

/// いつも同じ数の列。
pub fn fixed<S: Strategy>(strategy: S, count: usize) -> Vec<S::Value> {
    let rng = TestRng::deterministic_rng(RngAlgorithm::ChaCha);
    let mut runner = TestRunner::new_with_rng(config(1), rng);
    let mut one = || strategy.new_tree(&mut runner).unwrap().current();
    (0..count).map(|_| one()).collect()
}

/// 面の数を渡すと、目を返す。
type Roll<'a> = &'a mut dyn FnMut(usize) -> usize;

/// 権利の操作を組み立てる。`judge` は、判断する人。
fn read_rights(
    judge: Option<ActorId>,
    roll: Roll,
    actor: &dyn Fn(Roll) -> ActorId,
    world: &World,
) -> Op {
    let nobody = Ulid::from_bits(5);
    // 半分は、判断する人が決定権者のもの
    let owned = |on: &&Node| {
        let object = world.objects.get(&(**on).into());
        match object {
            Some(Object::Goal(own)) => Some(own.now.held.owner) == judge,
            Some(Object::Task(own)) => Some(own.now.held.owner) == judge,
            Some(Object::Doc(own)) => Some(own.now.held.owner) == judge,
            _ => false,
        }
    };
    let own: Vec<_> = world.nodes.iter().filter(owned).copied().collect();
    let on = match roll(16) {
        15 => Node::Task(TaskId(nobody)),
        0..8 if !own.is_empty() => own[roll(own.len())],
        _ => world.nodes[roll(world.nodes.len())],
    };
    let expect = (roll(8) == 1).then(|| Rev(roll(3) as u64 + 1));
    let given: Vec<_> = world
        .live()
        .filter(|own| Some(own.from()) == judge)
        .collect();
    match roll(8) {
        // 同じものを、もう一度任せる
        7 if !given.is_empty() && roll(2) > 0 => {
            let (power, may_delegate, on_behalf_of) = match given[roll(given.len())] {
                Handed::Grant(own) => (Power::Right(own.right), own.may_delegate, own.on_behalf_of),
                Handed::Permit(_) => (Power::OwnResults, false, None),
            };
            let same = |own: &&&Handed| match own {
                Handed::Grant(own) => power == Power::Right(own.right),
                Handed::Permit(_) => power == Power::OwnResults,
            };
            let own = given.iter().find(same).unwrap();
            let (on, to) = (own.on(), own.to());
            Op::GrantGive(GrantGive {
                on,
                expect,
                power,
                to,
                may_delegate,
                on_behalf_of,
            })
        }
        0 => Op::GrantTakeOver(GrantTakeOver { on, expect }),
        1 | 2 => {
            let ids: Vec<_> = world.handed.keys().copied().collect();
            let grant = ids.get(roll(ids.len() + 1)).copied().unwrap_or(nobody);
            let reason = (roll(2) > 0).then(|| "理由".into());
            Op::GrantRevoke(GrantRevoke {
                grant,
                expect,
                reason,
            })
        }
        _ => {
            // 多くは、その対象にある権利
            let powers = match on {
                Node::Goal(_) => [Right::Plan, Right::Achieve, Right::Answer],
                Node::Task(_) => [Right::Plan, Right::Accept, Right::Answer],
                Node::Doc(_) => [Right::Manage; 3],
            };
            let power = match roll(16) {
                0 => Power::Right(Right::ALL[roll(5)]),
                1..11 => Power::Right(powers[roll(3)]),
                _ => Power::OwnResults,
            };
            let behalf = roll(if power == Power::Right(Right::Answer) {
                2
            } else {
                16
            });
            Op::GrantGive(GrantGive {
                on,
                expect,
                power,
                to: actor(roll),
                may_delegate: roll(if power == Power::OwnResults { 16 } else { 2 }) == 1,
                on_behalf_of: (behalf == 1).then(|| actor(roll)),
            })
        }
    }
}

/// `visibility` を組み立てる。
fn read_visibility(roll: Roll, world: &World) -> Op {
    let nodes = world.nodes.iter().map(|on| Obj::from(*on));
    let projects = world.projects.iter().map(|id| Obj::from(*id));
    let objs: Vec<_> = nodes
        .chain(projects)
        .chain(world.records.iter().copied())
        .collect();
    let mut target = || {
        let expect = (roll(8) == 1).then(|| Rev(roll(3) as u64 + 1));
        let obj = match roll(32) {
            31 => TaskId(Ulid::from_bits(5)).into(),
            30 => world.actors[0].into(),
            _ => objs[roll(objs.len())],
        };
        (obj, expect)
    };
    let mut targets = [target()].to_vec();
    if roll(4) == 1 {
        let (obj, expect) = targets[0];
        targets.push(match roll(4) {
            0 => (obj, expect),
            _ => (objs[roll(objs.len())], None),
        });
    }
    // もう制限のある対象を、同じ値のまま、結んだ記録へ広げる
    if roll(6) == 1 {
        let value = |obj: &Obj| audience_of(world, &world.objects[obj]).unwrap().ai;
        let whole = Ai::new(Permission::Allow, BTreeMap::new());
        let limited: Vec<_> = objs.iter().filter(|obj| value(obj) != whole).collect();
        if !limited.is_empty() {
            let obj = *limited[roll(limited.len())];
            return Op::Visibility(Visibility {
                targets: [(obj, None)].into(),
                ai: Some(value(&obj)),
                external: None,
                linked: Some(true),
                reason: Some("理由".into()),
            });
        }
    }
    let shut = Ai::new(Permission::Deny, BTreeMap::new());
    let only = [(provider("claude"), Permission::Allow)].into();
    let values = [
        Some(deny("codex")),
        Some(Ai::new(Permission::Allow, BTreeMap::new())),
        Some(deny("claude")),
        Some(shut),
        Some(Ai::new(Permission::Deny, only)),
        None,
    ];
    let externals = [
        None,
        Some(External::None),
        Some(External::Limited),
        Some(External::Public),
    ];
    Op::Visibility(Visibility {
        targets,
        ai: values[roll(6)].clone(),
        external: externals[roll(8) % 5 % 4],
        linked: [None, None, Some(true), Some(false)][roll(4)],
        reason: (roll(3) == 1).then(|| "理由".into()),
    })
}

/// 今の世界に合わせて、公開範囲の操作だけを組み立てる。
pub fn read_only_visibility(dice: &[u8], world: &World) -> (Request, Op) {
    let (request, _) = read(dice, world);
    let mut dice = dice.iter().rev().map(|die| usize::from(*die));
    let mut roll = |sides: usize| dice.next().unwrap_or(0) % sides;
    (request, read_visibility(&mut roll, world))
}

/// 今の世界に合わせて、操作を組み立てる。権利を任せられる対象や、結び付いた記録があれば、半分は
/// 権利か公開範囲の操作にする。
pub fn read(dice: &[u8], world: &World) -> (Request, Op) {
    let mut dice = dice.iter().map(|die| usize::from(*die));
    let mut roll = |sides: usize| dice.next().unwrap_or(0) % sides;
    // 半分は最初の管理者。たまに、いないActorやProjectを指す
    let nobody = Ulid::from_bits(5);
    let actor = |roll: Roll| match roll(16) {
        15 => ActorId(nobody),
        0..8 => world.actors[0],
        _ => world.actors[roll(world.actors.len())],
    };
    let project = |roll: Roll| match roll(16) {
        15 => ProjectId(nobody),
        _ => world.projects[roll(world.projects.len())],
    };
    let own = actor(&mut roll);
    // エージェントの多くは、最初の管理者の判断を代わりに記録する
    let agent = world.actors.contains(&own) && world.actor(own).kind == ActorKind::Agent;
    let decided_by = match roll(4) {
        0 => Some(actor(&mut roll)),
        1 => None,
        _ => agent.then_some(world.actors[0]),
    };
    let own = Some(own);
    let (actor_env, actor_arg) = match roll(8) {
        0..5 => (None, own),
        5 => (own, None),
        6 => (own, Some(actor(&mut roll))),
        _ => (None, own.filter(|_| roll(4) > 0)),
    };
    let ai = |name| Some(Reader::Ai(provider(name)));
    let readers = [
        None,
        ai("claude"),
        ai("codex"),
        Some(Reader::Human),
        Some(Reader::AnyAi),
        Some(Reader::Index),
    ];
    let [reader_env, reader_arg] = match roll(8) {
        0..4 => [None, readers[roll(4)].clone()],
        4..7 => [readers[roll(6)].clone(), None],
        _ => [readers[roll(6)].clone(), readers[roll(6)].clone()],
    };
    let source = Ref::parse("git:9f1c2d3@1111aaaa:docs/list.md#sec=a");

    let request = Request {
        given: Given {
            actor_env,
            actor_arg,
            reader_env,
            reader_arg,
        },
        decided_by,
        channel: Channel::Cli,
        source: source.filter(|_| roll(5) > 0),
        at: Time(1),
        op: UNNAMED,
        conversation: match roll(8) {
            0..2 => Conversation::NotGiven,
            2..4 => Conversation::Value(deny("codex")),
            4..6 => Conversation::Value(deny("claude")),
            6 => Conversation::Value(Ai::new(Permission::Allow, BTreeMap::new())),
            _ => Conversation::Unreadable,
        },
    };
    let expect = (roll(3) > 1).then(|| Rev(roll(3) as u64 + 1));
    let text = |at: usize| ["a", "b", "c", ""].get(at).map(|text| String::from(*text));
    let state = [None, None, Some(Life::Active), Some(Life::Retired)][roll(4)];
    let closed = Ai::new(Permission::Deny, BTreeMap::new());
    let given = Audience {
        ai: deny("other"),
        external: External::Public,
    };
    let special = !world.nodes.is_empty() && roll(2) > 0;
    let shown = special && !world.records.is_empty() && roll(3) > 0;
    let op = match roll(8) {
        _ if shown => read_visibility(&mut roll, world),
        _ if special => read_rights(decided_by.or(own), &mut roll, &actor, world),
        0..3 => Op::ProjectEdit(ProjectEdit {
            project: project(&mut roll),
            expect,
            title: text(roll(3)).filter(|_| roll(2) > 0),
            summary: text(roll(6)),
            parent: [None, Some(None), Some(Some(project(&mut roll)))][roll(3)],
            state,
        }),
        3..5 => Op::ProjectAdd(ProjectAdd {
            title: text(roll(20).min(3) ^ 3).unwrap(),
            summary: text(roll(6)),
            parent: (roll(2) > 0).then(|| project(&mut roll)),
            ai: [
                None,
                None,
                Some(deny("codex")),
                Some(deny("other")),
                Some(closed.clone()),
            ][roll(5)]
            .clone(),
            external: [None, Some(External::Limited), Some(External::Public)][roll(3)],
            derived_from: (0..roll(3))
                .map(|_| {
                    let audience = (roll(3) == 0).then(|| given.clone());
                    Origin {
                        audience,
                        ..from(project(&mut roll))
                    }
                })
                .collect(),
        }),
        5 => {
            let kinds = [ActorKind::Agent, ActorKind::Person, ActorKind::Automation];
            let name = text(if roll(20) == 1 { 3 } else { 0 }).unwrap();
            Op::ActorAdd(ActorAdd {
                name,
                kind: kinds[roll(3)],
                admin: roll(4) == 1,
            })
        }
        _ => Op::ActorEdit(ActorEdit {
            actor: actor(&mut roll),
            expect,
            name: text(roll(8)),
            admin: [None, Some(true), Some(false)][roll(3)],
            state,
        }),
    };
    (request, op)
}

/// Taskの操作を組み立てる。通りやすいように、多くは、判断する人が扱えるTaskを選ぶ。
fn read_task(roll: Roll, world: &World, request: &mut Request) -> Op {
    let nobody = Ulid::from_bits(5);
    let own = request.given.actor_env.or(request.given.actor_arg);
    let judge = request.decided_by.or(own);
    let tasks = world.objects.values().filter_map(|object| match object {
        Object::Task(own) => Some(own.clone()),
        _ => None,
    });
    let tasks: Vec<_> = tasks.collect();
    let person = |roll: Roll| match roll(16) {
        15 => ActorId(nobody),
        _ => world.actors[roll(world.actors.len())],
    };
    let pick = |roll: Roll, fits: &dyn Fn(&Task) -> bool| {
        let own: Vec<_> = tasks.iter().filter(|own| fits(own)).collect();
        match roll(16) {
            15 => TaskId(nobody),
            0..12 if !own.is_empty() => own[roll(own.len())].id,
            _ if tasks.is_empty() => TaskId(nobody),
            _ => tasks[roll(tasks.len())].id,
        }
    };
    let text = |roll: Roll| match roll(8) {
        0..5 => None,
        5 => Some("題".into()),
        6 => Some("a".into()),
        _ => Some(String::from(["b", " "][roll(2)])),
    };
    let fields = |roll: Roll| {
        let conditions: [&[&str]; 8] = [
            &["題"],
            &["a"],
            &["a", "b"],
            &["b", "a", "a"],
            &["題", "a"],
            &[],
            &["b"],
            &["a", " "],
        ];
        let conditions = conditions[roll(8)].iter().map(|text| String::from(*text));
        let doc = world.nodes.iter().find(|on| matches!(on, Node::Doc(_)));
        let doc = doc.map(|on| Obj::from(*on).to_string());
        let mut inputs = Vec::new();
        for _ in 0..roll(3) {
            let doc = doc
                .clone()
                .unwrap_or("wmh:doc/00000000000000000000000005".into());
            let to = match roll(20) {
                0..4 => doc + "@1#sec=a",
                4 | 5 => doc + "@1",
                6 => doc,
                7 => "wmh:bad".into(),
                8 => "acz:thread/01QAP30VM0P3WHJWZ8S2GTZJ0Y#turn=2".into(),
                9 => doc + "@2",
                10 => "git:9f1c2d3".into(),
                11 => "kbp:source/01QAP30VM0P3WHJWZ8S2GTZJ0Y@0".into(),
                12 | 13 => "git:9f1c2d3@1111aaaa:docs/other.md".into(),
                _ => String::from("git:9f1c2d3@1111aaaa:docs/list.md"),
            };
            inputs.push(Ref::parse(&to).unwrap());
        }
        if roll(6) == 0 {
            return TaskFields {
                inputs: Some(inputs),
                ..TaskFields::default()
            };
        }
        TaskFields {
            purpose: text(roll),
            scope: text(roll),
            out_of_scope: text(roll),
            conditions: (roll(3) == 0).then(|| conditions.collect()),
            inputs: (roll(4) == 0).then_some(inputs),
            integrate_into: text(roll),
        }
    };
    let origins = |roll: Roll| {
        let mut origins = Vec::new();
        if roll(6) == 0 {
            let to = match roll(4) {
                0 => Ref::parse("kbp:source/01QAP30VM0P3WHJWZ8S2GTZJ0Y@1").unwrap(),
                _ => Ref::Wmh(read_origin(roll, world), None, None),
            };
            let audience = (roll(4) > 0).then(|| Audience {
                ai: deny(["codex", "other"][roll(2)]),
                external: External::Public,
            });
            origins.push(Origin { to, audience });
        }
        origins
    };
    let expect = (roll(8) == 1).then(|| Rev(roll(3) as u64 + 1));
    let owned = |own: &Task| Some(own.now.held.owner) == judge;
    let live = |own: &Task| !matches!(own.now.state, TaskState::Done | TaskState::Cancelled);
    let mine = |own: &Task| {
        let made = own.now.state == TaskState::Draft && Some(own.made.by) == judge;
        owned(own) || made || own.now.assignee == judge
    };
    match roll(28) {
        22.. => return read_judgement(roll, world, request, expect),
        17.. => {
            let origins = origins(roll);
            return read_run(roll, world, request, expect, origins);
        }
        12 | 13 => {
            // 半分は、下にTaskのあるもの
            let deep = roll(2) == 0;
            let has = |id| tasks.iter().any(|low| low.now.parent == Some(id));
            let task = pick(roll, &|own| {
                mine(own) && live(own) && (!deep || has(own.id))
            });
            let under = |own: &&Task| {
                let (mut at, mut found) = (own.now.parent, false);
                while let Some(id) = at {
                    found |= id == task;
                    at = tasks
                        .iter()
                        .find(|own| own.id == id)
                        .and_then(|own| own.now.parent);
                }
                found && live(own)
            };
            let below: Vec<_> = tasks.iter().filter(under).map(|own| own.id).collect();
            let mut keep: Vec<_> = below.into_iter().filter(|_| roll(3) == 0).collect();
            if roll(12) == 0 {
                keep.push(pick(roll, &|_| true));
            }
            return Op::TaskCancel(TaskCancel {
                task,
                expect,
                reason: if roll(16) == 0 { " " } else { "理由" }.into(),
                keep,
                end_runs: roll(3) > 0,
            });
        }
        14 | 15 => {
            let ended = |own: &Task| own.now.state == TaskState::Cancelled;
            let deep = roll(2) == 0;
            let fits = |own: &Task| !deep || own.now.parent.is_some();
            return Op::TaskReopen(TaskReopen {
                task: pick(roll, &|own| owned(own) && ended(own) && fits(own)),
                expect,
                reason: if roll(16) == 0 { " " } else { "理由" }.into(),
                detach: roll(2) > 0,
            });
        }
        16 => {
            // 半分は、もうGoalに結んであるもの
            let tied = roll(2) == 0;
            let task = pick(roll, &|own| {
                let has = world.task_goals.iter().any(|tie| tie.0 == own.id);
                owned(own) && (has || !tied)
            });
            let goals = world.nodes.iter().filter_map(|on| match on {
                Node::Goal(id) => Some(*id),
                _ => None,
            });
            let goals = goals.filter(|_| roll(3) > 0).collect();
            let kind = roll(4);
            let projects = world.projects.iter().copied();
            let projects = projects.filter(|_| roll(2) > 0).collect();
            return Op::TaskEdit(TaskEdit {
                task,
                expect,
                title: None,
                summary: None,
                fields: TaskFields::default(),
                requester: None,
                assignee: None,
                parent: None,
                goals: (kind != 0).then_some(goals),
                projects: (kind < 2).then_some(projects),
                derived_from: Vec::new(),
                reason: (roll(3) == 0).then(|| "理由".into()),
            });
        }
        8 => {
            let known: Vec<_> = world.dependencies.iter().collect();
            let remove = roll(3) == 0;
            let kinds = [DependKind::Done, DependKind::Integrated];
            let (task, on, kind) = match known.get(roll(known.len() + 1)) {
                Some((task, on, into)) if remove => {
                    let kind = usize::from(into.is_some());
                    (
                        *task,
                        *on,
                        kinds[if roll(8) == 0 { 1 - kind } else { kind }],
                    )
                }
                _ => {
                    let task = pick(roll, &|own| owned(own) && live(own));
                    (task, pick(roll, &|own| own.id != task), kinds[roll(2)])
                }
            };
            return Op::TaskDepend(TaskDepend {
                task,
                expect,
                on,
                kind,
                remove,
                reason: (roll(3) == 0).then(|| "理由".into()),
            });
        }
        9 => {
            let known: Vec<_> = world
                .waits
                .values()
                .map(|(own, _)| (own.task, own.id))
                .collect();
            let clears = match known.get(roll(known.len() + 1)) {
                Some(own) if roll(2) == 0 => Some(*own),
                _ => None,
            };
            if let Some((task, wait)) = clears {
                let step = WaitStep::Clear(wait);
                return Op::TaskWait(TaskWait { task, expect, step });
            }
            let questions = world
                .records
                .iter()
                .filter(|own| own.kind == Kind::Question);
            let questions: Vec<_> = questions.map(|own| QuestionId(own.id)).collect();
            let on = match questions.get(roll(questions.len() + 1)) {
                Some(own) => *own,
                None => QuestionId(nobody),
            };
            let kind = [WaitKind::External, WaitKind::Question][roll(2)];
            let fits = (kind == WaitKind::Question) != (roll(8) == 0);
            return Op::TaskWait(TaskWait {
                task: pick(roll, &|own| mine(own) && live(own)),
                expect,
                step: WaitStep::Add {
                    kind,
                    on: fits.then_some(on),
                    text: text(roll),
                    blocks: roll(2) > 0,
                },
            });
        }
        10 | 11 => {
            let task = pick(roll, &|own| {
                owned(own) && own.now.state != TaskState::Cancelled
            });
            let under = |own: &Task| own.id == task && own.now.parent.is_some();
            let leaves = tasks.iter().any(under) && roll(2) == 0;
            let parent = match leaves {
                true => None,
                false => Some(pick(roll, &|own| owned(own) && live(own) && own.id != task)),
            };
            return Op::TaskEdit(TaskEdit {
                task,
                expect,
                title: None,
                summary: None,
                fields: TaskFields::default(),
                requester: None,
                assignee: (roll(8) == 0).then(|| Some(person(roll))),
                parent: Some(parent),
                goals: None,
                projects: None,
                derived_from: Vec::new(),
                reason: (roll(6) > 0).then(|| "理由".into()),
            });
        }
        _ => {}
    }
    match roll(8) {
        0..2 => {
            let whole = roll(2) > 0;
            let mut fields = fields(roll);
            if whole {
                fields.purpose = Some("a".into());
                fields.conditions.get_or_insert(["a".into()].into());
            }
            let goals = world.nodes.iter().filter_map(|on| match on {
                Node::Goal(id) => Some(*id),
                _ => None,
            });
            let goals: Vec<_> = goals.collect();
            let some = !goals.is_empty() && roll(3) == 0;
            let goals = (0..if some { roll(3) } else { 0 }).map(|_| goals[roll(goals.len())]);
            let goals = goals.collect();
            let parent = (roll(4) == 0).then(|| pick(roll, &owned));
            let projects = (0..roll(6) / 4).map(|_| world.projects[roll(world.projects.len())]);
            let projects = projects.collect();
            Op::TaskAdd(TaskAdd {
                title: String::from(
                    ["題", "題", "a", " "][roll(16) / 4 % 4 * usize::from(roll(4) == 0)],
                ),
                summary: text(roll),
                fields,
                requester: match roll(4) {
                    0 | 1 => judge,
                    2 => Some(person(roll)),
                    _ => None,
                },
                assignee: (roll(3) == 0).then(|| person(roll)),
                parent,
                goals,
                projects,
                ready: roll(2) > 0,
                start: roll(4) == 0,
                ai: (roll(4) == 0).then(|| deny(["codex", "claude"][roll(2)])),
                external: (roll(4) == 0).then_some(External::Public),
                derived_from: origins(roll),
            })
        }
        2..5 => {
            // たまに、依頼者の決まっていないものを、起票者が自分の判断で直す
            let unnamed = roll(4) == 0;
            let task = match unnamed {
                true => pick(roll, &|own| own.now.held.requester.is_none()),
                false => pick(roll, &mine),
            };
            if unnamed && roll(2) > 0 {
                request.decided_by = None;
            }
            let kind = roll(4);
            Op::TaskEdit(TaskEdit {
                task,
                expect,
                title: text(roll).filter(|_| kind == 0),
                summary: text(roll).filter(|_| kind == 0),
                fields: match kind {
                    0 | 1 => fields(roll),
                    _ => TaskFields::default(),
                },
                requester: {
                    let open = |own: &&Task| own.id == task && own.now.held.requester.is_none();
                    let sides = if tasks.iter().any(|own| open(&own)) {
                        2
                    } else {
                        6
                    };
                    (roll(sides) == 0).then(|| person(roll))
                },
                assignee: match (kind, roll(3)) {
                    (2, 0) => Some(None),
                    (2, _) => Some(Some(person(roll))),
                    _ => None,
                },
                parent: None,
                goals: None,
                projects: None,
                derived_from: origins(roll),
                reason: (roll(3) == 0).then(|| "理由".into()),
            })
        }
        5 => {
            let task = pick(roll, &|own| owned(own) && own.now.state == TaskState::Draft);
            Op::TaskReady(TaskStep { task, expect })
        }
        _ => {
            if roll(8) > 0 {
                request.decided_by = None;
            }
            let task = pick(roll, &|task| {
                let free = task.now.assignee.is_none() || task.now.assignee == own;
                free && task.now.state == TaskState::Ready
            });
            Op::TaskTake(TaskStep { task, expect })
        }
    }
}

/// 実行の操作を組み立てる。通りやすいように、多くは、相手を選んでから、行える人が行う。
fn read_run(
    roll: Roll,
    world: &World,
    request: &mut Request,
    expect: Option<Rev>,
    derived_from: Vec<Origin>,
) -> Op {
    let nobody = Ulid::from_bits(5);
    if roll(4) == 0 {
        return read_correction(roll, world, request, expect, derived_from);
    }
    let (mut tasks, mut runs) = (Vec::new(), Vec::new());
    for own in world.objects.values() {
        match own {
            Object::Task(own) => tasks.push(own),
            Object::Run(own) => runs.push(own),
            _ => {}
        }
    }
    let kind = roll(5);
    let lost = kind == 4 && roll(2) > 0;
    let open = |own: &&&Run| match own.now.state {
        // 遅れた報告を、ほかの実行の間にも届ける
        RunState::Running => !lost && kind != 3,
        RunState::Unknown => kind < 4 || lost,
        _ => false,
    };
    let free = |own: &&&Task| own.now.state == TaskState::InProgress;
    let some = roll(12) > 0;
    let open: Vec<_> = runs.iter().filter(|own| !some || open(own)).collect();
    let free: Vec<_> = tasks.iter().filter(|own| !some || free(own)).collect();
    let run = (!open.is_empty() && kind > 1).then(|| *open[roll(open.len())]);
    let task = (!free.is_empty()).then(|| *free[roll(free.len())]);
    let on_task = match run {
        Some(run) => tasks.iter().find(|own| own.id == run.task).copied(),
        None => task,
    };
    let assignee = on_task.and_then(|own| own.now.assignee);
    let who = match roll(8) {
        0..3 => run.map(|own| own.executor).or(assignee),
        3..6 => assignee,
        6 => on_task.map(|own| own.now.held.owner),
        _ => None,
    };
    if who.is_some() {
        let given = &mut request.given;
        (given.actor_env, given.actor_arg) = (None, who);
        for reader in [&mut given.reader_env, &mut given.reader_arg] {
            if matches!(reader, Some(Reader::Human | Reader::Index)) {
                *reader = None;
            }
        }
        if roll(8) > 0 {
            request.decided_by = None;
        }
    }
    // たまに、エージェントが、ほかの人の分を記録する
    let ran = run.map(|own| own.executor).or(assignee);
    let executor = (roll(3) == 0).then(|| record_for(roll, world, request, ran));
    let id = task.map_or(TaskId(nobody), |own| own.id);
    // 多くは省くか、今の版を付ける。たまに、前の版か、ない版も付ける
    let version = match (task, roll(8)) {
        (None, _) | (_, 0..4) => None,
        (Some(own), 4..6) => own.now.version.now,
        (Some(own), _) => Ver::new(1 + roll(own.now.version.used as usize + 2) as u64),
    };
    let of = match (run, task) {
        (Some(run), _) => Some((run.task, run.task_version)),
        (None, Some(own)) => version.or(own.now.version.now).map(|at| (own.id, at)),
        _ => None,
    };
    let run = run.map(|own| own.id);
    let mut text = |sides: usize| if roll(sides) == 0 { " " } else { "a" }.into();
    let (summary, body, reason) = (text(16), text(16), text(16));
    let more = [text(3), text(3)].map(|own: String| (roll(2) > 0).then_some(own));
    let [checked, unchecked] = more;
    match kind {
        0 => Op::RunStart(TaskStep { task: id, expect }),
        1..4 => {
            let artifacts = listed_artifacts(roll, world);
            let checks = listed_checks(roll, world, of);
            Op::RunReport(RunReport {
                corrects: None,
                executor: executor.flatten(),
                on: run.map_or(Reported::Task(id, version), Reported::Run),
                artifacts,
                expect,
                result: [
                    Ending::Succeeded,
                    Ending::Succeeded,
                    Ending::Failed,
                    Ending::Interrupted,
                ][roll(4)],
                summary,
                body,
                checked,
                unchecked,
                checks,
                ai: (roll(4) == 0).then(|| deny(["codex", "claude"][roll(2)])),
                external: (roll(4) == 0).then_some(External::Public),
                derived_from,
            })
        }
        _ => {
            let to = [Settled::Failed, Settled::Interrupted, Settled::Unknown];
            Op::RunSettle(RunSettle {
                run: run.unwrap_or(RunId(nobody)),
                expect,
                to: match (lost, roll(8)) {
                    (_, 0) => to[roll(3)],
                    (true, own) => to[own % 2],
                    (false, _) => Settled::Unknown,
                },
                reason,
            })
        }
    }
}

/// 受入、差し戻し、受入の訂正。通りやすいように、多くは、決定権者か、任された人が行う。
fn read_judgement(roll: Roll, world: &World, request: &mut Request, expect: Option<Rev>) -> Op {
    let nobody = Ulid::from_bits(5);
    let corrects = roll(4) == 0;
    let some = roll(10) > 0;
    let tasks = world.objects.values().filter_map(|own| match own {
        Object::Task(own) => Some(own),
        _ => None,
    });
    let fits = |own: &&Task| match own.now.state {
        TaskState::InReview => !corrects,
        TaskState::Done => corrects,
        _ => false,
    };
    let tasks: Vec<_> = tasks.filter(|own| !some || fits(own)).collect();
    let own = (!tasks.is_empty()).then(|| tasks[roll(tasks.len())]);
    let task = own.map_or(TaskId(nobody), |own| own.id);
    if let Some(own) = own {
        let on = Node::Task(task);
        let accepts = world.live().filter_map(|own| match own {
            Handed::Grant(own) if (own.on, own.right) == (on, Right::Accept) => Some(own.to),
            _ => None,
        });
        let mut who = [own.now.held.owner; 3].to_vec();
        who.extend(own.now.assignee);
        who.extend(accepts);
        let judge = who[roll(who.len())];
        let agents = [2, 4].map(|at| world.actors[at % world.actors.len()]);
        let given = &mut request.given;
        given.actor_env = None;
        for reader in [&mut given.reader_env, &mut given.reader_arg] {
            if matches!(reader, Some(Reader::Human | Reader::Index)) {
                *reader = None;
            }
        }
        // 人の判断の半分は、エージェントが代わりに記録する
        let person = world.actor(judge).kind == ActorKind::Person;
        (given.actor_arg, request.decided_by) = match person && roll(2) == 0 {
            true => (Some(agents[roll(2)]), Some(judge)),
            false => (Some(judge), None),
        };
    }
    let now = own.map(|own| own.now.held.rev);
    let read = if roll(12) == 0 { expect } else { now };
    let reason = if roll(16) == 0 { " " } else { "理由" }.into();
    let (expect, task) = (read, task);
    if corrects {
        let expect = expect.filter(|_| roll(2) == 0);
        return Op::TaskCorrect(TaskCorrect {
            task,
            expect,
            reason,
        });
    }
    if roll(4) == 0 {
        return Op::TaskReturn(TaskReturn {
            task,
            expect,
            reason,
        });
    }
    let others = world.records.iter().rev();
    let other = others.into_iter().find(|own| own.kind == Kind::Report);
    let other = other.map(|own| ReportId(own.id));
    let pending = own.and_then(|own| own.now.in_review);
    let report = if roll(12) == 0 {
        other
    } else {
        pending.or(other)
    };
    Op::TaskAccept(TaskAccept {
        task,
        expect,
        report: report.unwrap_or(ReportId(nobody)),
        meets_current: roll(2) == 0,
        note: [None, Some("注記".into()), Some(" ".into())][roll(3)].clone(),
    })
}

/// 条件ごとの確かめ。多くは、報告する版の条件を挙げる。たまに、ない条件や、同じものを挙げる。
fn listed_checks(roll: Roll, world: &World, of: Option<(TaskId, Ver)>) -> Vec<CheckInput> {
    let Some(def) = of.and_then(|of| world.task_versions.get(&of)) else {
        return Vec::new();
    };
    let mut all: Vec<_> = def.conditions.iter().map(|own| own.0).collect();
    if roll(3) == 0 {
        return Vec::new();
    }
    match roll(16) {
        0 => all.push(ConditionId(Ulid::from_bits(5))),
        1 => all.extend(all.first().copied()),
        // 並びの順は、書いた順によらない
        2..6 => all.reverse(),
        6..8 => all.truncate(1),
        _ => {}
    }
    let one = |condition| CheckInput {
        condition,
        result: Assessed::ALL[roll(3)],
        how: [None, Some(" "), Some("a")][roll(3)].map(Into::into),
    };
    all.into_iter().map(one).collect()
}

/// 報告に挙げる成果物の版。たまに、ない版や、同じものを挙げる。
fn listed_artifacts(roll: Roll, world: &World) -> Vec<ReportedArtifact> {
    let all = world
        .records
        .iter()
        .filter(|own| own.kind == Kind::Artifact);
    let all: Vec<_> = all.map(|own| ArtifactId(own.id)).collect();
    let mut listed = Vec::new();
    for _ in 0..roll(3) {
        listed.push(match roll(4) {
            0 | 1 if !all.is_empty() => {
                let version = if roll(8) == 0 { 2 } else { 1 };
                let artifact = all[roll(all.len())];
                ReportedArtifact::Listed(artifact, Ver::new(version).unwrap())
            }
            2 if !all.is_empty() => {
                let artifact = all[roll(all.len())];
                let content = read_content(roll, world, Some(artifact));
                ReportedArtifact::Version { artifact, content }
            }
            _ => ReportedArtifact::New {
                title: if roll(24) == 0 { " " } else { "題" }.into(),
                kind: if roll(24) == 0 { " " } else { "code" }.into(),
                content: read_content(roll, world, None),
            },
        });
    }
    listed
}

/// 成果物の版の内容。`like` があれば、多くは、その今の版と同じ場所にする。
fn read_content(roll: Roll, world: &World, like: Option<ArtifactId>) -> ArtifactContent {
    let rows = world.artifact_versions.iter().rev();
    let mut rows = rows.filter(|own| Some(own.artifact) == like);
    let row = rows.next();
    let text = |id: Option<TextId>| id.map(|id| world.texts[&id].body.clone());
    let (place, digest) = row.map_or((None, None), |own| (text(own.place), text(own.digest)));
    let some = |own: Option<String>, roll: Roll| match roll(8) {
        0..4 if own.is_some() => own,
        6 => Some(" ".into()),
        7 => None,
        at => Some(["a", "b", "c"][at % 3].into()),
    };
    let mut sources = world.records.clone();
    sources.extend(world.actors.first().map(|id| Obj::from(*id)));
    let mut made_from = Vec::new();
    for _ in 0..roll(3) {
        made_from.push(match roll(10) {
            0 => Ref::parse("wmh:bad").unwrap(),
            1 => Ref::parse("kbp:source/01QAP30VM0P3WHJWZ8S2GTZJ0Y@1").unwrap(),
            2..5 => Ref::parse("git:9f1c2d3@1111aaaa:docs/list.md").unwrap(),
            5 | 6 if !world.versions.is_empty() => {
                let (obj, version) = world.versions[roll(world.versions.len())];
                Ref::Wmh(obj, Some(version), None)
            }
            _ => {
                let version = Ver::new(1).filter(|_| roll(4) == 0);
                Ref::Wmh(sources[roll(sources.len())], version, None)
            }
        });
    }
    ArtifactContent {
        place: some(place, roll),
        digest: (roll(3) == 0).then(|| some(digest, roll)).flatten(),
        made_from: (roll(3) == 0).then_some(made_from),
        availability: (roll(2) == 0).then(|| Availability::ALL[roll(3)]),
    }
}

/// 内容の元に挙げる対象。書いた文章のあるものを多くする。
fn read_origin(roll: Roll, world: &World) -> Obj {
    let nodes = world.nodes.iter().map(|on| Obj::from(*on));
    let records = world.records.iter().copied();
    let records = records.filter(|own| own.kind != Kind::Run);
    let all: Vec<Obj> = nodes.chain(records).collect();
    let words = world.texts.values().filter(|own| own.audience.is_some());
    let words: Vec<Obj> = words
        .map(|own| own.of)
        .filter(|own| all.contains(own))
        .collect();
    match roll(4) {
        0 | 1 if !words.is_empty() => words[roll(words.len())],
        2 if !all.is_empty() => all[roll(all.len())],
        _ => world.projects[roll(world.projects.len())].into(),
    }
}

/// 成果物を登録し、版を足し、取り込みを記録する。多くは、できる人が行う。
fn read_artifact(roll: Roll, world: &World, request: &mut Request) -> Op {
    let nobody = ArtifactId(Ulid::from_bits(5));
    let all = world.objects.values().filter_map(|own| match own {
        Object::Artifact(own) => Some(own),
        _ => None,
    });
    let all: Vec<&Artifact> = all.collect();
    let own = (!all.is_empty() && roll(16) > 0).then(|| all[roll(all.len())]);
    let artifact = own.map_or(nobody, |own| own.id);
    if roll(8) > 0 {
        let tasks = world.tasks_of(artifact).unwrap();
        let on = tasks.first().map(|id| &world.objects[&(*id).into()]);
        let who = match (on, own) {
            (Some(Object::Task(on)), _) => {
                let owner = on.now.held.owner;
                [on.now.assignee.unwrap_or(owner), owner][roll(2)]
            }
            (_, Some(own)) if roll(4) > 0 => own.made.by,
            _ => world.actors[roll(world.actors.len())],
        };
        (request.given.actor_env, request.given.actor_arg) = (None, Some(who));
        for reader in [&mut request.given.reader_env, &mut request.given.reader_arg] {
            if matches!(reader, Some(Reader::Human | Reader::Index)) {
                *reader = None;
            }
        }
        if roll(8) > 0 {
            request.decided_by = None;
        }
    }
    let expect = (roll(10) == 0).then(|| Rev(roll(3) as u64 + 1));
    let kind = roll(8);
    match kind {
        0 | 1 => Op::ArtifactAdd(ArtifactAdd {
            title: if roll(16) == 0 { " " } else { "題" }.into(),
            summary: [None, Some("a".into()), Some(" ".into())][roll(3)].clone(),
            kind: if roll(16) == 0 { " " } else { "code" }.into(),
            content: read_content(roll, world, None),
            ai: (roll(4) == 0).then(|| deny("codex")),
            external: (roll(4) == 0).then_some(External::Public),
            derived_from: match roll(3) {
                0 => {
                    let to = Ref::Wmh(read_origin(roll, world), None, None);
                    let audience = None;
                    [Origin { to, audience }].into()
                }
                _ => Vec::new(),
            },
        }),
        2..5 => Op::ArtifactVersion(ArtifactVersionAdd {
            artifact,
            expect,
            content: read_content(roll, world, Some(artifact)),
        }),
        _ => {
            let versions = world.versions.iter();
            let versions = versions.filter(|own| own.0 == artifact.into());
            let versions: Vec<Ver> = versions.map(|own| own.1).collect();
            let version = match versions.get(roll(versions.len() + 1)) {
                Some(version) => *version,
                None => Ver::new(if roll(3) == 0 { 9 } else { 1 }).unwrap(),
            };
            let made = read_content(roll, world, None).made_from;
            let made = made.and_then(|own| own.into_iter().next());
            let commit = Ref::parse("git:9f1c2d3@1111aaaa").unwrap();
            Op::ArtifactIntegrated(ArtifactIntegrated {
                artifact,
                version,
                expect,
                into: ["題", "a", "b", " "][roll(16) / 5].into(),
                integrated_as: made.unwrap_or(commit),
            })
        }
    }
}

/// 今の世界に合わせて、成果物の操作だけを組み立てる。
pub fn read_only_artifacts(dice: &[u8], world: &World) -> (Request, Op) {
    let mut dice = dice.to_vec();
    dice.extend([17]);
    read_all(&dice, world)
}

/// 文書を足し、直し、結び付きを足し、外す。多くは、できる人が行う。
fn read_doc(roll: Roll, world: &World, request: &mut Request) -> Op {
    let kind = roll(16);
    if kind >= 8 {
        return read_link(roll, world, request, kind);
    }
    let nobody = DocId(Ulid::from_bits(5));
    let docs = world.objects.values().filter_map(|own| match own {
        Object::Doc(own) => Some(own),
        _ => None,
    });
    let docs: Vec<&Doc> = docs.collect();
    let pick = |roll: Roll| match docs.is_empty() || roll(20) == 0 {
        true => None,
        false => Some(docs[roll(docs.len())]),
    };
    // たまに、前の版を挙げている相手のいるものを選ぶ
    let own = match roll(3) == 0 {
        true => {
            let cited = |own: &&&Doc| !world.citing(own.id).unwrap().is_empty();
            let cited: Vec<_> = docs.iter().filter(cited).copied().collect();
            cited.get(roll(cited.len().max(1))).copied()
        }
        false => pick(roll),
    };
    let given = own.into_iter().flat_map(|own| {
        let grants = world.grants(Node::Doc(own.id)).unwrap().into_iter();
        grants.map(|own| own.to).chain([own.now.held.owner; 2])
    });
    let given: Vec<ActorId> = given.collect();
    let who = match kind < 2 || given.is_empty() {
        true => world.actors[roll(world.actors.len())],
        false => given[roll(given.len())],
    };
    act_as(roll, world, request, who);
    let origins = |roll: Roll| {
        let origin = Origin {
            to: match roll(8) {
                0 => Ref::parse("wmh:bad").unwrap(),
                1 => Ref::parse("kbp:source/01QAP30VM0P3WHJWZ8S2GTZJ0Y@1").unwrap(),
                _ => Ref::Wmh(read_origin(roll, world), None, None),
            },
            audience: (roll(2) == 0).then(|| Audience {
                ai: deny(["codex", "other"][roll(2)]),
                external: External::Public,
            }),
        };
        Vec::from_iter((roll(5) == 0).then_some(origin))
    };
    let words = |roll: Roll| String::from(["a", "b", "c", "a", "b", " "][roll(24).min(5)]);
    let summary = [
        None,
        None,
        Some("a".into()),
        Some("b".into()),
        Some(" ".into()),
    ];
    let states = [
        None,
        None,
        None,
        Some(DocState::Draft),
        Some(DocState::Current),
        Some(DocState::Current),
        Some(DocState::Rejected),
        Some(DocState::Replaced),
    ];
    if kind < 2 {
        let projects = world.projects.iter().copied();
        return Op::DocAdd(DocAdd {
            title: if roll(24) == 0 { " " } else { "題" }.into(),
            summary: summary[roll(5)].clone(),
            body: match roll(24) {
                0 => " ".into(),
                at => ["a", "b"][at % 2].into(),
            },
            state: states[roll(8)],
            projects: projects.filter(|_| roll(3) == 0).collect(),
            ai: (roll(4) == 0).then(|| deny("codex")),
            external: (roll(4) == 0).then_some(External::Public),
            derived_from: origins(roll),
        });
    }
    let next = (roll(4) == 0).then(|| pick(roll).map_or(nobody, |own| own.id));
    let fits = next.is_some() && roll(8) > 0;
    let state = states[roll(8)];
    Op::DocRevise(DocRevise {
        doc: own.map_or(nobody, |own| own.id),
        expect: match roll(12) {
            0 => None,
            1 => Some(Rev(1)),
            _ => own.map(|own| own.now.held.rev),
        },
        title: match roll(12) {
            0 | 1 => Some("別の題".into()),
            2 => Some("題".into()),
            3 if roll(4) == 0 => Some(" ".into()),
            _ => None,
        },
        body: (roll(2) == 0).then(|| words(roll)),
        summary: summary[roll(5)].clone(),
        projects: (roll(4) == 0).then(|| {
            let all = world.projects.iter().copied();
            all.filter(|_| roll(2) == 0).collect()
        }),
        state: state.filter(|own| !fits || *own == DocState::Replaced),
        replaced_by: next,
        note: [None, Some("注記".into()), Some(" ".into())][roll(3)].clone(),
        derived_from: origins(roll),
    })
}

/// `who` が、AIにも送れる形で操作する。人なら、たまに、エージェントが代わりに記録する。
fn act_as(roll: Roll, world: &World, request: &mut Request, who: ActorId) {
    if roll(8) == 0 {
        return;
    }
    let person = world.actor(who).kind == ActorKind::Person;
    let agent = world.actors[2 % world.actors.len()];
    let given = &mut request.given;
    given.actor_env = None;
    for reader in [&mut given.reader_env, &mut given.reader_arg] {
        if matches!(reader, Some(Reader::Human | Reader::Index)) {
            *reader = None;
        }
    }
    (given.actor_arg, request.decided_by) = match person && roll(3) == 0 {
        true => (Some(agent), Some(who)),
        false => (Some(who), None),
    };
}

/// 結び付きを足すか、外す。
fn read_link(roll: Roll, world: &World, request: &mut Request, kind: usize) -> Op {
    let ties = world.refs.values().filter_map(|(from, role, to)| {
        let role = match role {
            Role::ReflectedIn => LinkRole::ReflectedIn,
            Role::Related => LinkRole::Related,
            _ => return None,
        };
        let to = to.clone().map(|id| world.texts[&id].body.clone());
        Some((*from, role, to))
    });
    let ties: Vec<(Obj, LinkRole, Ref)> = ties.collect();
    let mut all: Vec<Obj> = world.nodes.iter().map(|on| (*on).into()).collect();
    all.extend(world.projects.iter().map(|id| Obj::from(*id)));
    all.extend(&world.records);
    // 種類ごとの数が違うので、半分は、種類を先に選ぶ
    let kinds = [
        Kind::Project,
        Kind::Goal,
        Kind::Question,
        Kind::Task,
        Kind::Report,
        Kind::Artifact,
        Kind::Doc,
    ];
    let picked = kinds[roll(7)];
    let some: Vec<Obj> = all
        .iter()
        .filter(|own| own.kind == picked)
        .copied()
        .collect();
    let mut from = match roll(24) {
        0 => QuestionId(Ulid::from_bits(5)).into(),
        1 => world.actors[0].into(),
        2..12 if !some.is_empty() => some[roll(some.len())],
        _ => all[roll(all.len())],
    };
    let mut role = LinkRole::ALL[roll(2)];
    let mut to = match roll(12) {
        0..3 => Ref::parse("git:9f1c2d3@1111aaaa:docs/list.md").unwrap(),
        3 => Ref::parse("git:9f1c2d3@1111aaaa:docs/a.md#line=3-5").unwrap(),
        4 => Ref::parse("git:9f1c2d3").unwrap(),
        5 => Ref::parse("wmh:bad").unwrap(),
        6 => Ref::parse("acz:thread/01QAP30VM0P3WHJWZ8S2GTZJ0Y").unwrap(),
        7 | 8 if !world.versions.is_empty() => {
            let (obj, version) = world.versions[roll(world.versions.len())];
            Ref::Wmh(obj, Some(version), None)
        }
        9 => Ref::Wmh(all[roll(all.len())], Ver::new(9), None),
        _ => Ref::Wmh(all[roll(all.len())], None, None),
    };
    // 多くは、今ある結び付きを外す。足すときも、たまに、同じものを足す
    let known = roll(6) > if kind < 12 { 3 } else { 0 };
    if known && !ties.is_empty() {
        (from, role, to) = ties[roll(ties.len())].clone();
        if roll(6) == 0 {
            role = LinkRole::ALL[roll(2)];
        }
    }
    let task = |id: TaskId| match &world.objects[&id.into()] {
        Object::Task(own) => [own.now.assignee, Some(own.now.held.owner)],
        other => panic!("{other:?}"),
    };
    let who = match world.objects.get(&from) {
        Some(Object::Goal(own)) => vec_of([Some(own.now.held.owner)]),
        Some(Object::Doc(own)) => vec_of([Some(own.now.held.owner)]),
        Some(Object::Question(own)) => vec_of([own.now.held.requester, own.to]),
        Some(Object::Task(own)) => vec_of(task(own.id)),
        Some(Object::Report(own)) => {
            let [one, other] = task(own.task);
            vec_of([one, other, Some(own.made.by)])
        }
        Some(Object::Artifact(own)) => {
            let mut all = vec_of([Some(own.made.by)]);
            let tasks = world.tasks_of(own.id).unwrap().into_iter();
            all.extend(tasks.flat_map(task).flatten());
            all
        }
        _ => vec_of([Some(world.actors[0])]),
    };
    let who = match roll(5) {
        0 => world.actors[roll(world.actors.len())],
        _ => who[roll(who.len())],
    };
    act_as(roll, world, request, who);
    let expect = (roll(10) == 0).then(|| Rev(roll(3) as u64 + 1));
    let step = LinkStep {
        from,
        expect,
        to,
        role,
    };
    match kind < 12 {
        true => Op::LinkAdd(step),
        false => Op::LinkRemove(step),
    }
}

/// 代理の記録を確かめる。多くは、判断した本人が、まだ確かめていないものを扱う。
fn read_review(roll: Roll, world: &World, request: &mut Request) -> Op {
    let fresh = roll(12) > 0;
    let all = world.proxies.values();
    let all: Vec<&Proxy> = all
        .filter(|own| !fresh || own.1.is_none())
        .map(|own| &own.0)
        .collect();
    let judge = (!all.is_empty()).then(|| all[roll(all.len())].act.decided_by);
    let all: Vec<&Proxy> = all
        .into_iter()
        .filter(|own| Some(own.act.decided_by) == judge || roll(16) == 0)
        .collect();
    if let Some(judge) = judge.filter(|_| roll(12) > 0) {
        let given = &mut request.given;
        let reader = [
            None,
            Some(Reader::Human),
            Some(Reader::Ai(provider("claude"))),
        ];
        (given.actor_env, given.actor_arg) = (None, Some(judge));
        (given.reader_env, given.reader_arg) = (None, reader[roll(3)].clone());
        request.decided_by = None;
    }
    // 取り消すと状態が変わる判断を、多めに選ぶ
    let strong = |own: &&&Proxy| {
        let kinds = [
            Decision::Ready,
            Decision::Cancel,
            Decision::Accept,
            Decision::Achieve,
            Decision::Conclude,
            Decision::Grant,
            Decision::Permit,
        ];
        kinds.contains(&own.decision)
    };
    let strong: Vec<&Proxy> = all.iter().filter(strong).copied().collect();
    let count = [1, 1, 1, 2, 2, 3, 4, 0][roll(8)];
    let mut items = Vec::new();
    for _ in 0..count {
        let own = match (all.is_empty(), strong.is_empty() || roll(4) == 0) {
            (true, _) => None,
            (_, true) => Some(all[roll(all.len())]),
            _ => Some(strong[roll(strong.len())]),
        };
        let record = own.map_or(ProxyId(Ulid::from_bits(5)), |own| own.id);
        // 同じ記録を二度挙げるのは、まれにする
        if items.iter().any(|own: &ReviewItem| own.record == record) && roll(4) > 0 {
            continue;
        }
        items.push(ReviewItem {
            record,
            action: match roll(4) {
                0 => ReviewAction::Confirm,
                _ => ReviewAction::Cancel,
            },
            // 取り違えに気付けるように、記録ごとに変える
            reason: match roll(6) {
                4 => None,
                5 => Some(" ".into()),
                _ => Some(std::format!("理由{}", record.0)),
            },
        });
    }
    Op::Review(ProxyReview { items })
}

/// 今の世界に合わせて、代理の記録を確かめる操作だけを組み立てる。
pub fn read_only_reviews(dice: &[u8], world: &World) -> (Request, Op) {
    let mut dice = dice.to_vec();
    dice.extend([27]);
    read_all(&dice, world)
}

fn vec_of<const N: usize>(all: [Option<ActorId>; N]) -> Vec<ActorId> {
    all.into_iter().flatten().collect()
}

/// 今の世界に合わせて、文書と結び付きの操作だけを組み立てる。
pub fn read_only_docs(dice: &[u8], world: &World) -> (Request, Op) {
    let mut dice = dice.to_vec();
    dice.extend([7]);
    read_all(&dice, world)
}

/// `ran` の分を、最後のエージェントが記録することにして、実行した人として示す相手を返す。
fn record_for(
    roll: Roll,
    world: &World,
    request: &mut Request,
    ran: Option<ActorId>,
) -> Option<ActorId> {
    if roll(4) > 0 {
        let own = (None, Some(world.actors[4 % world.actors.len()]));
        (request.given.actor_env, request.given.actor_arg) = own;
        request.decided_by = None;
    }
    match roll(8) {
        0 => Some(world.actors[roll(world.actors.len())]),
        _ => ran,
    }
}

/// 前の報告を訂正する。
fn read_correction(
    roll: Roll,
    world: &World,
    request: &mut Request,
    expect: Option<Rev>,
    derived_from: Vec<Origin>,
) -> Op {
    let nobody = Ulid::from_bits(5);
    let reports = world.objects.values().filter_map(|own| match own {
        Object::Report(own) => Some(own),
        _ => None,
    });
    // 多くは、まだ訂正していないもの
    let fresh = roll(6) > 0;
    let reports: Vec<_> = reports
        .filter(|own| !fresh || own.now.corrected_by.is_none())
        .collect();
    let old = (!reports.is_empty()).then(|| reports[roll(reports.len())]);
    let mut executor = None;
    if let Some(old) = old {
        let Object::Task(on) = &world.objects[&old.task.into()] else {
            panic!()
        };
        let who = [
            Some(old.executor),
            Some(old.made.by),
            on.now.assignee,
            Some(on.now.held.owner),
        ][roll(4)];
        if let Some(who) = who.filter(|_| roll(8) > 0) {
            (request.given.actor_env, request.given.actor_arg) = (None, Some(who));
            (request.given.reader_env, request.decided_by) = (None, None);
        }
        if roll(3) == 0 {
            executor = record_for(roll, world, request, Some(old.executor));
        }
    }
    let result = match old.map(|own| own.result) {
        _ if roll(10) == 0 => Ending::ALL[roll(3)],
        Some(RunState::Failed) => Ending::Failed,
        Some(RunState::Interrupted) => Ending::Interrupted,
        _ => Ending::Succeeded,
    };
    let other = roll(10) == 0;
    Op::RunReport(RunReport {
        on: match (old, roll(2)) {
            (Some(_), _) if other => {
                let runs = world.records.iter().filter(|own| own.kind == Kind::Run);
                Reported::Run(RunId(runs.max().map_or(nobody, |own| own.id)))
            }
            (Some(old), 0) => Reported::Run(old.run),
            (Some(old), _) => {
                let version = Ver::new(old.task_version.number() + u64::from(roll(3) == 0));
                Reported::Task(old.task, version.filter(|_| roll(3) == 0))
            }
            (None, _) => Reported::Task(TaskId(nobody), None),
        },
        expect,
        result,
        summary: "訂正".into(),
        body: "a".into(),
        checked: None,
        unchecked: (roll(2) == 0).then(|| "a".into()),
        checks: listed_checks(roll, world, old.map(|own| (own.task, own.task_version))),
        artifacts: listed_artifacts(roll, world),
        corrects: Some(old.map_or(ReportId(nobody), |own| own.id)),
        executor,
        ai: (roll(4) == 0).then(|| deny(["codex", "claude"][roll(2)])),
        external: None,
        derived_from,
    })
}

/// Goalの操作を組み立てる。通りやすいように、多くは、相手を選んでから、行える人が行う。
fn read_goal(roll: Roll, world: &World, request: &mut Request) -> Op {
    if roll(2) == 0 {
        return read_goal_judgement(roll, world, request);
    }
    let nobody = Ulid::from_bits(5);
    let goals = world.objects.values().filter_map(|own| match own {
        Object::Goal(own) => Some(own.clone()),
        _ => None,
    });
    let goals: Vec<Goal> = goals.collect();
    let pick = |roll: Roll| match roll(24) {
        0 => GoalId(nobody),
        _ if goals.is_empty() => GoalId(nobody),
        _ => goals[roll(goals.len())].id,
    };
    let person = |roll: Roll| world.actors[roll(world.actors.len())];
    let kind = roll(10);
    let wanted = |own: &&Goal| match own.now.state {
        GoalState::Candidate => kind != 8 && kind != 9,
        GoalState::Active => kind != 7,
        _ => roll_is_rare(kind),
    };
    let fit: Vec<&Goal> = goals.iter().filter(wanted).collect();
    let own = (!fit.is_empty()).then(|| fit[roll(fit.len())]);
    let goal = own.map_or(GoalId(nobody), |own| own.id);
    if let Some(own) = own.filter(|_| roll(8) > 0) {
        let who = [own.now.held.owner, own.now.held.owner, own.made.by][roll(3)];
        if request.decided_by.is_none() || world.actor(who).kind != ActorKind::Person {
            (request.given.actor_env, request.given.actor_arg) = (None, Some(who));
            request.decided_by = None;
            for reader in [&mut request.given.reader_env, &mut request.given.reader_arg] {
                if matches!(reader, Some(Reader::Index)) {
                    *reader = None;
                }
            }
        }
    }
    let expect = (roll(10) == 0).then(|| Rev(roll(3) as u64 + 1));
    let rows = own
        .map(|own| world.goal_now(own).criteria)
        .unwrap_or_default();
    let text = |roll: Roll| ["一", "二", "三", "四"][roll(4)].into();
    let optional = |roll: Roll| match roll(8) {
        0..6 => None,
        6 => Some(String::from("a")),
        _ => Some(" ".into()),
    };
    let fields = |roll: Roll, named: bool| {
        let mut criteria = Vec::new();
        for (id, revision) in rows.iter().filter(|_| named) {
            if roll(5) == 0 {
                continue;
            }
            let same = world.texts[&world.criteria[&(*id, *revision)].0]
                .body
                .clone();
            criteria.push(CriterionInput {
                id: (roll(4) > 0).then_some(*id),
                text: if roll(3) == 0 { text(roll) } else { same },
                requires: match roll(6) {
                    0 | 1 => Some((0..roll(3)).map(|_| pick(roll)).collect()),
                    2 | 3 => Some(world.criteria[&(*id, *revision)].1.clone()),
                    _ => None,
                },
            });
        }
        if roll(3) == 0 {
            criteria.reverse();
        }
        if criteria.is_empty() || roll(4) == 0 {
            criteria.push(CriterionInput {
                id: (roll(12) == 0).then_some(CriterionId(nobody)),
                text: if roll(16) == 0 {
                    " ".into()
                } else {
                    text(roll)
                },
                requires: (roll(4) == 0).then(|| [pick(roll)].into()),
            });
        }
        GoalFields {
            outcome: optional(roll),
            scope: optional(roll),
            out_of_scope: optional(roll),
            criteria: (roll(4) > 0).then_some(if roll(16) == 0 { Vec::new() } else { criteria }),
        }
    };
    let projects = |roll: Roll| {
        let all = world.projects.iter().copied();
        all.filter(|_| roll(3) == 0).collect::<Vec<_>>()
    };
    let origins = |roll: Roll| {
        let origin = Origin {
            to: Ref::Wmh(read_origin(roll, world), None, None),
            audience: (roll(2) == 0).then(|| Audience {
                ai: deny("codex"),
                external: External::Public,
            }),
        };
        Vec::from_iter((roll(8) == 0).then_some(origin))
    };
    match kind {
        0 | 1 => Op::GoalAdd(GoalAdd {
            title: if roll(16) == 0 { " " } else { "題" }.into(),
            summary: optional(roll),
            fields: fields(roll, false),
            requester: (roll(2) == 0).then(|| person(roll)),
            assignee: (roll(2) == 0).then(|| person(roll)),
            projects: projects(roll),
            ai: (roll(4) == 0).then(|| deny("codex")),
            external: (roll(4) == 0).then_some(External::Public),
            derived_from: origins(roll),
        }),
        7 => Op::GoalStart(GoalStep { goal, expect }),
        4..7 => {
            let ties: Vec<_> = rows
                .iter()
                .flat_map(|own| world.criteria[own].1.iter().map(|child| (own.0, *child)))
                .collect();
            let (criterion, child, remove) = match ties.get(roll(ties.len() * 2 + 1)) {
                Some((criterion, child)) => (*criterion, *child, roll(6) > 0),
                None => {
                    let own = rows.get(roll(rows.len() + 1)).map(|own| own.0);
                    let own = own.or(rows.first().map(|own| own.0).filter(|_| roll(4) > 0));
                    (own.unwrap_or(CriterionId(nobody)), pick(roll), roll(8) == 0)
                }
            };
            Op::GoalRequire(GoalRequire {
                goal,
                expect,
                criterion,
                child,
                remove,
            })
        }
        _ => {
            let part = roll(6);
            Op::GoalEdit(GoalEdit {
                goal,
                expect,
                title: (part == 0).then(|| ["題", "別", " "][roll(8) / 3].into()),
                summary: optional(roll).filter(|_| part == 0),
                fields: match part {
                    0..4 => fields(roll, true),
                    _ => GoalFields::default(),
                },
                requester: {
                    let open = own.is_some_and(|own| own.now.held.requester.is_none());
                    (roll(if open { 2 } else { 12 }) == 0).then(|| person(roll))
                },
                assignee: match part {
                    4 | 5 => Some((roll(4) > 0).then(|| person(roll))),
                    _ => None,
                },
                projects: (roll(5) == 0).then(|| projects(roll)),
                derived_from: origins(roll),
                reason: (roll(3) == 0).then(|| "理由".into()),
            })
        }
    }
}

/// 評価、達成、中止、再開。通りやすいように、多くは、できる状態のGoalを選んでから、決定権者が行う。
fn read_goal_judgement(roll: Roll, world: &World, request: &mut Request) -> Op {
    let nobody = Ulid::from_bits(5);
    let kind = roll(12);
    let some = roll(10) > 0;
    let last = |row: &(CriterionId, u32)| world.assessment(row.0, row.1).unwrap();
    let all_met = |own: &Goal| {
        let mut rows = world.goal_now(own).criteria.into_iter();
        rows.all(|row| last(&row).is_some_and(|own| own.result == Assessed::Met))
    };
    let fits = |own: &&Goal| match kind {
        0..6 => own.now.state == GoalState::Active,
        6..8 => own.now.state == GoalState::Active && all_met(own),
        8 => matches!(own.now.state, GoalState::Candidate | GoalState::Active),
        9 => own.now.state == GoalState::Achieved,
        _ => matches!(own.now.state, GoalState::Achieved | GoalState::Abandoned),
    };
    let goals = world.objects.values().filter_map(|own| match own {
        Object::Goal(own) => Some(own),
        _ => None,
    });
    let goals: Vec<&Goal> = goals.filter(|own| !some || fits(own)).collect();
    let own = (!goals.is_empty()).then(|| goals[roll(goals.len())]);
    if let Some(own) = own.filter(|_| roll(10) > 0) {
        let who = [
            Some(own.now.held.owner),
            Some(own.now.held.owner),
            own.now.assignee,
            Some(own.made.by),
        ][roll(4)];
        let who = who.unwrap_or(own.now.held.owner);
        let person = world.actor(who).kind == ActorKind::Person;
        let agent = world.actors[2 % world.actors.len()];
        let given = &mut request.given;
        given.actor_env = None;
        for reader in [&mut given.reader_env, &mut given.reader_arg] {
            if matches!(reader, Some(Reader::Human | Reader::Index)) {
                *reader = None;
            }
        }
        (given.actor_arg, request.decided_by) = match person && roll(2) == 0 {
            true => (Some(agent), Some(who)),
            false => (Some(who), None),
        };
    }
    let goal = own.map_or(GoalId(nobody), |own| own.id);
    let now = own.map(|own| own.now.held.rev);
    let expect = match roll(12) {
        0 => Some(Rev(1)),
        1 => None,
        _ => now,
    };
    let note = [None, Some("注記".into()), Some(" ".into())][roll(3)].clone();
    match kind {
        0..6 => {
            let rows = own
                .map(|own| world.goal_now(own).criteria)
                .unwrap_or_default();
            // 半分は、まだ「満たした」になっていない条件
            let left: Vec<_> = rows.iter().filter(|row| last(row).is_none()).collect();
            let row = match left.is_empty() || roll(2) == 0 {
                true => rows.get(roll(rows.len() + 1)).or(rows.first()),
                false => Some(left[roll(left.len())]),
            };
            let accepted = world.acceptances.values().filter(|own| own.1);
            let accepted: Vec<Obj> = accepted.map(|own| own.0.report.into()).collect();
            let others = world.records.iter().filter(|own| own.kind != Kind::Run);
            let others: Vec<Obj> = others.copied().collect();
            let mut evidence = Vec::new();
            for _ in 0..[0, 1, 1, 2][roll(4)] {
                evidence.push(match roll(8) {
                    0..4 if !accepted.is_empty() => {
                        Ref::Wmh(accepted[roll(accepted.len())], None, None)
                    }
                    4 | 5 if !others.is_empty() => {
                        let obj = others[roll(others.len())];
                        let version = Ver::new(1).filter(|_| obj.kind != Kind::Report);
                        Ref::Wmh(obj, version, None)
                    }
                    6 => Ref::parse("git:9f1c2d3").unwrap(),
                    _ => Ref::parse("git:9f1c2d3@1111aaaa:docs/list.md").unwrap(),
                });
            }
            Op::GoalAssess(GoalAssess {
                goal,
                expect,
                criterion: row.map_or(CriterionId(nobody), |row| row.0),
                result: [
                    Assessed::Met,
                    Assessed::Met,
                    Assessed::Met,
                    Assessed::Unmet,
                    Assessed::Unknown,
                ][roll(5)],
                evidence,
                note,
            })
        }
        6..8 => Op::GoalAchieve(GoalAchieve { goal, expect, note }),
        _ => {
            let turn = GoalTurn {
                goal,
                expect,
                reason: if roll(16) == 0 { " " } else { "理由" }.into(),
            };
            match kind {
                8 => Op::GoalAbandon(turn),
                _ => Op::GoalReopen(turn),
            }
        }
    }
}

/// 今の世界に合わせて、Goalの操作だけを組み立てる。
pub fn read_only_goals(dice: &[u8], world: &World) -> (Request, Op) {
    let mut dice = dice.to_vec();
    dice.extend([9]);
    read_all(&dice, world)
}

/// 今の世界に合わせて、問いの操作だけを組み立てる。
pub fn read_only_questions(dice: &[u8], world: &World) -> (Request, Op) {
    let mut dice = dice.to_vec();
    dice.extend([8]);
    read_all(&dice, world)
}

/// まれに、終わったGoalも選ぶ種類か。
fn roll_is_rare(kind: usize) -> bool {
    kind == 2 || kind == 6
}

/// 問いを尋ね、直し、答え、確定し、保留し、取り下げ、再開する。通りやすいように、多くは、できる状態の問いを、できる人が扱う。
fn read_question(roll: Roll, world: &World, request: &mut Request) -> Op {
    let nobody = Ulid::from_bits(5);
    let kind = roll(22);
    let some = roll(10) > 0;
    let fits = |own: &&Question| {
        let ended = matches!(
            own.now.state,
            QuestionState::Resolved | QuestionState::Withdrawn
        );
        ended == (18..22).contains(&kind)
    };
    let all = world.objects.values().filter_map(|own| match own {
        Object::Question(own) => Some(own),
        _ => None,
    });
    let all: Vec<&Question> = all.filter(|own| !some || fits(own)).collect();
    // 保留の問いは少ないので、取り下げでは、先に選ぶことがある
    let deferred = all
        .iter()
        .find(|own| own.now.state == QuestionState::Deferred);
    let deferred = deferred.filter(|_| kind == 11 && roll(4) == 0);
    let own = match all.is_empty() {
        true => None,
        false => Some(*deferred.unwrap_or(&all[roll(all.len())])),
    };
    let unmarks = own.is_some_and(|own| own.now.person_only) && roll(3) == 0;
    if let Some(own) = own.filter(|_| roll(8) > 0) {
        let asker = own.now.held.owner;
        let asked = own.to.unwrap_or(asker);
        let who = match kind {
            8..=10 => [asked, asked, asker][roll(3)],
            11 => asker,
            // 宛先、宛先が認めた相手、質問した側
            12..22 if own.now.state != QuestionState::Withdrawn => {
                let given = world.live().filter_map(|own| match own {
                    Handed::Grant(own) if own.right == Right::Answer => Some(own.to),
                    _ => None,
                });
                let given: Vec<ActorId> = given.collect();
                match roll(6) {
                    0 => asker,
                    1 | 2 if !given.is_empty() => given[roll(given.len())],
                    _ if own.kind == QuestionKind::Fact => asker,
                    _ => asked,
                }
            }
            _ if unmarks => asked,
            _ => asker,
        };
        let person = world.actor(who).kind == ActorKind::Person;
        let agent = world.actors[2 % world.actors.len()];
        let given = &mut request.given;
        given.actor_env = None;
        for reader in [&mut given.reader_env, &mut given.reader_arg] {
            if matches!(reader, Some(Reader::Human | Reader::Index)) {
                *reader = None;
            }
        }
        (given.actor_arg, request.decided_by) = match person && roll(3) == 0 {
            true => (Some(agent), Some(who)),
            false => (Some(who), None),
        };
    }
    let question = own.map_or(QuestionId(nobody), |own| own.id);
    let expect = (roll(10) == 0).then(|| Rev(roll(3) as u64 + 1));
    let person = |roll: Roll| world.actors[roll(world.actors.len())];
    let words = |roll: Roll| ["一", "一", "二", "三", "四", "五", "六", " "][roll(8)].into();
    let optional = |roll: Roll| match roll(8) {
        0..6 => None,
        6 => Some(String::from("a")),
        _ => Some(" ".into()),
    };
    let options = |roll: Roll| {
        let count = [0, 1, 2, 2][roll(4)];
        let mut all = Vec::new();
        for at in 0..count {
            all.push(OptionInput {
                label: match roll(12) {
                    0 => " ".into(),
                    1..4 => "別".into(),
                    _ => ["一", "二"][at].into(),
                },
                text: optional(roll),
            });
        }
        all
    };
    let docs = world
        .versions
        .iter()
        .map(|own| own.0)
        .chain(world.records.iter().copied());
    let docs: Vec<Obj> = docs.filter(|own| own.kind != Kind::Run).collect();
    let refs = |roll: Roll| {
        let mut all = Vec::new();
        for _ in 0..[0, 1, 1, 2][roll(4)] {
            all.push(match roll(8) {
                0..5 if !docs.is_empty() => {
                    let obj = docs[roll(docs.len())];
                    let version = Ver::new(1).filter(|_| obj.kind != Kind::Report);
                    Ref::Wmh(obj, version, None)
                }
                5 => Ref::parse("git:9f1c2d3").unwrap(),
                6 => Ref::parse("git:9f1c2d3@1111aaaa:docs/a.md").unwrap(),
                _ => Ref::parse("git:9f1c2d3@1111aaaa:docs/list.md").unwrap(),
            });
        }
        all
    };
    let links = |roll: Roll| {
        let nodes = world.nodes.iter().filter(|on| match on {
            Node::Doc(_) => roll(24) == 0,
            _ => roll(5) == 0,
        });
        nodes.copied().collect::<Vec<_>>()
    };
    let origins = |roll: Roll| {
        let origin = Origin {
            to: Ref::Wmh(read_origin(roll, world), None, None),
            audience: (roll(2) == 0).then(|| Audience {
                ai: deny("codex"),
                external: External::Public,
            }),
        };
        Vec::from_iter((roll(8) == 0).then_some(origin))
    };
    let answer = |roll: Roll| ConclusionInput {
        choice: [None, Some(1), Some(1), Some(2), Some(0)][roll(5)],
        text: [
            None,
            Some("答え".into()),
            Some("答え".into()),
            Some(" ".into()),
        ][roll(4)]
        .clone(),
        scope: optional(roll),
        evidence: if roll(3) == 0 { refs(roll) } else { Vec::new() },
    };
    match kind {
        12..17 => {
            let count = [1, 1, 1, 1, 2, 2, 3, 0][roll(8)];
            let mut items = Vec::new();
            for at in 0..count {
                let own = match own {
                    Some(own) if at == 0 || roll(12) == 0 => Some(own),
                    _ => (!all.is_empty()).then(|| all[roll(all.len())]),
                };
                items.push(ConcludeItem {
                    question: own.map_or(QuestionId(nobody), |own| own.id),
                    expect: match roll(16) {
                        0 => None,
                        1 => Some(Rev(1)),
                        _ => own.map(|own| own.now.held.rev),
                    },
                    answer: answer(roll),
                    for_old_target: roll(4) == 0,
                });
            }
            Op::QuestionConclude(QuestionConclude { items })
        }
        17 => Op::QuestionDefer(QuestionDefer {
            question,
            expect,
            condition: if roll(12) == 0 { " " } else { "条件" }.into(),
            reason: optional(roll),
        }),
        18..22 => Op::QuestionReopen(QuestionTurn {
            question,
            expect,
            reason: if roll(16) == 0 { " " } else { "理由" }.into(),
        }),
        0..3 => {
            let count = [1, 1, 1, 2, 2, 2, 3, 0][roll(8)];
            let mut questions = Vec::new();
            for _ in 0..count {
                let kind = [QuestionKind::Decide, QuestionKind::Fact][usize::from(roll(4) == 0)];
                let options = options(roll);
                questions.push(QuestionDraft {
                    kind,
                    to: match kind {
                        QuestionKind::Fact => (roll(2) == 0).then(|| person(roll)),
                        QuestionKind::Decide => (roll(24) > 0).then(|| person(roll)),
                    },
                    title: if roll(24) == 0 { " " } else { "題" }.into(),
                    summary: optional(roll),
                    text: if roll(24) == 0 { " " } else { "一" }.into(),
                    recommended: match roll(8) {
                        0..4 if !options.is_empty() => Some(1),
                        4 => Some(roll(3) as u32),
                        _ => None,
                    },
                    options,
                    recommended_reason: optional(roll),
                    targets: refs(roll),
                    links: links(roll),
                    person_only: roll(4) == 0,
                    requester: (roll(3) == 0).then(|| person(roll)),
                    ai: (roll(4) == 0).then(|| deny("codex")),
                    external: (roll(4) == 0).then_some(External::Public),
                    derived_from: origins(roll),
                    conclusion: (roll(3) == 0).then(|| answer(roll)),
                });
                // 半分は、判断した人が確定できる問いにする
                let own = questions.last_mut().unwrap();
                if own.conclusion.is_some() && roll(2) == 0 {
                    let by = request.given.actor_env.or(request.given.actor_arg);
                    let judge = request.decided_by.or(by);
                    match own.kind {
                        QuestionKind::Decide => own.to = judge,
                        QuestionKind::Fact => own.requester = judge,
                    }
                }
            }
            let needed = count > 1 && roll(12) > 0;
            Op::QuestionAsk(QuestionAsk {
                group_title: (needed || roll(8) == 0).then(|| "組の題".into()),
                questions,
            })
        }
        3..8 if unmarks => {
            let mut only = QuestionEdit {
                question,
                expect,
                title: None,
                summary: None,
                text: None,
                options: None,
                recommended: None,
                recommended_reason: None,
                targets: None,
                links: None,
                person_only: Some(false),
                derived_from: Vec::new(),
            };
            only.text = (roll(8) == 0).then(|| words(roll));
            Op::QuestionEdit(only)
        }
        3..8 => {
            let part = roll(6);
            Op::QuestionEdit(QuestionEdit {
                question,
                expect,
                title: (part == 0).then(|| words(roll)),
                summary: optional(roll).filter(|_| part == 0),
                text: (part == 1 || part == 2).then(|| words(roll)),
                options: (part == 3).then(|| options(roll)),
                recommended: match roll(8) {
                    0..4 if part == 3 => Some(1),
                    4 => Some(roll(4) as u32),
                    _ => None,
                },
                recommended_reason: optional(roll).filter(|_| part == 3),
                targets: (part == 2 || part == 4).then(|| refs(roll)),
                links: (part == 5).then(|| links(roll)),
                person_only: match roll(8) {
                    0 | 1 => Some(true),
                    2 => Some(false),
                    _ => None,
                },
                derived_from: origins(roll),
            })
        }
        8..=10 => Op::QuestionAnswer(QuestionAnswer {
            question,
            expect,
            kind: [AnswerKind::Answer, AnswerKind::Answer, AnswerKind::Counter][roll(3)],
            text: words(roll),
            evidence: refs(roll),
        }),
        _ => Op::QuestionWithdraw(QuestionTurn {
            question,
            expect,
            reason: if roll(16) == 0 { " " } else { "理由" }.into(),
        }),
    }
}

/// 渡し方の決まりに合う指定に直す。操作する人は、いなければ、最初の管理者にする。
fn tidy(request: &mut Request, world: &World, turn: u8) {
    let live = |id: ActorId| match world.objects.get(&id.into()) {
        Some(Object::Actor(own)) if own.now.state == Life::Active => Some(own.kind),
        _ => None,
    };
    let given = &mut request.given;
    let by = given.actor_env.or(given.actor_arg);
    let by = by
        .filter(|id| live(*id).is_some())
        .unwrap_or(world.actors[0]);
    (given.actor_env, given.actor_arg) = (None, Some(by));
    let claude = Some(Reader::Ai(provider("claude")));
    given.reader_env = None;
    given.reader_arg = match live(by) {
        Some(ActorKind::Person) if turn.is_multiple_of(2) => Some(Reader::Human),
        Some(ActorKind::Automation) => Some(Reader::Index),
        _ if turn.is_multiple_of(3) => None,
        _ => claude,
    };
    let agent = live(by) == Some(ActorKind::Agent);
    let person = |id: &ActorId| live(*id) == Some(ActorKind::Person);
    request.decided_by = request.decided_by.filter(|id| agent && person(id));
    if request.source.is_none() {
        request.source = Ref::parse("git:9f1c2d3@1111aaaa:docs/list.md#sec=a");
    }
    if request.conversation == Conversation::Unreadable {
        request.conversation = Conversation::NotGiven;
    }
}

/// すべての操作を、長く続けても通りやすい割合で組み立てる。
pub fn read_whole(dice: &[u8], world: &World) -> (Request, Op) {
    // 最後の目を40で割った余りで、操作の種類が決まる。目そのものは、ほかの選び方にも使うので、ばらけさせる
    let kinds = [
        0, 0, 0, 3, 3, 3, 3, 3, 3, 3, 9, 9, 9, 9, 8, 8, 8, 17, 7, 7, 27,
    ];
    let mut dice = dice.to_vec();
    let last = dice.pop().unwrap_or(0);
    let turn = dice.iter().fold(0_u8, |sum, die| sum.wrapping_add(*die));
    dice.push(kinds[usize::from(last) % kinds.len()] + 40 * (turn % 6));
    let rare = turn.is_multiple_of(7);
    let (mut request, mut op) = read_all(&dice, world);
    if turn % 5 > 0 {
        tidy(&mut request, world, turn);
    }
    match &mut op {
        // 人もProjectも、活動を終えたままだと、後の操作が通らなくなる
        Op::ActorEdit(own) if !rare => own.state = own.state.map(|_| Life::Active),
        // 送れないものばかりになると、同じく通らなくなる
        Op::Visibility(own) if !rare && own.ai.is_some() => {
            own.ai = Some(Ai::new(Permission::Allow, BTreeMap::new()));
        }
        _ => {}
    }
    (request, op)
}

/// [`read`] に、Task、Goal、問い、成果物、文書、結び付き、代理の記録の操作を混ぜる。
pub fn read_all(dice: &[u8], world: &World) -> (Request, Op) {
    let (mut request, op) = read(dice, world);
    let last = dice.last().copied().unwrap_or(0);
    if last % 5 < 2 {
        return (request, op);
    }
    // 同じ目を、違う並びで使う
    let mut at = 0;
    let mut roll = |sides: usize| {
        at += 1;
        let die = usize::from(dice[at * 7 % dice.len()]) + 31 * (at / dice.len());
        (die ^ (at * 13)) % sides
    };
    let op = match last % 10 {
        7 if last % 20 == 17 => read_artifact(&mut roll, world, &mut request),
        7 if last % 40 == 27 => read_review(&mut roll, world, &mut request),
        7 if last % 40 == 7 => read_doc(&mut roll, world, &mut request),
        4 | 9 => read_goal(&mut roll, world, &mut request),
        8 => read_question(&mut roll, world, &mut request),
        _ => read_task(&mut roll, world, &mut request),
    };
    (request, op)
}
