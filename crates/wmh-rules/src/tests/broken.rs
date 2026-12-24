//! 壊れた保存の内容、読み出しの失敗、重なるIDを渡しても、止まるだけで落ちない。

use std::{
    cell::Cell,
    collections::{BTreeMap, BTreeSet},
};

use proptest::{collection::vec as many, prelude::*};

use super::*;

/// 正しい世界の写しに、手を加えたもの。
struct Broken {
    objects: BTreeMap<Obj, Object>,
    admins: Vec<ActorId>,
    derived: Vec<(Obj, Obj)>,
    handed: BTreeMap<Ulid, (Handed, bool)>,
    entrusted: Vec<(ActorId, ActorId)>,
    /// 下と上の組。
    above: Vec<(Node, Node)>,
    /// 上と、結んだ下の組。
    linked: Vec<(Obj, Obj)>,
    tasks: Vec<TaskId>,
    projects: Vec<ProjectId>,
    versions: BTreeMap<(TaskId, Ver), TaskDef>,
    goal_versions: BTreeMap<(GoalId, Ver), GoalDef>,
    question_versions: BTreeMap<(QuestionId, Ver), QuestionDef>,
    asked: Vec<(QuestionId, Node)>,
    conclusions: Vec<Conclusion>,
    artifact_versions: Vec<ArtifactVersion>,
    doc_versions: BTreeMap<(DocId, Ver), (TextId, Option<TextId>)>,
    turned: BTreeMap<Obj, Vec<Turned>>,
    told: BTreeMap<(Obj, OpId), Vec<Event>>,
    /// 代理の操作ごとの、その後の履歴。
    after: BTreeMap<(Obj, OpId), Vec<Event>>,
    answered: Vec<Answer>,
    proxies: BTreeMap<ProxyId, (Proxy, Option<Reviewed>)>,
    /// 結んだ参照の行、結ぶ側、役割。
    related: Vec<(RefId, Obj, Role)>,
    groups: BTreeMap<GroupId, (TextId, Vec<QuestionId>)>,
    criteria: BTreeMap<(CriterionId, u32), (TextId, Vec<GoalId>)>,
    refs: BTreeMap<RefId, (Obj, Role, Ref<TextId>)>,
    removed: BTreeMap<RefId, (Obj, Role, Ref<TextId>)>,
    texts: BTreeMap<TextId, (Obj, Field)>,
    assessments: Vec<Assessment>,
    achieved: BTreeMap<GoalId, AchievementId>,
    running: Option<RunId>,
    dependencies: Vec<(TaskId, TaskId, Option<TextId>)>,
    waits: Vec<Wait>,
    accepted: Option<Acceptance>,
    /// 文章の行が、すべて失われたか。
    lost: bool,
    /// あと何回で読み出しに失敗するか。
    left: Cell<usize>,
}

impl Broken {
    fn read<T>(&self, value: T) -> Result<T, &'static str> {
        self.left.set(self.left.get().wrapping_sub(1));
        match self.left.get() {
            0 => Err("読めない"),
            _ => Ok(value),
        }
    }
}

impl View for Broken {
    type Error = &'static str;

    fn object(&self, obj: Obj) -> Result<Option<Object>, Self::Error> {
        self.read(self.objects.get(&obj).cloned())
    }

    fn is_empty(&self) -> Result<bool, Self::Error> {
        self.read(self.objects.is_empty())
    }

    fn text_audience(&self, id: TextId) -> Result<TextAudience, Self::Error> {
        self.read(match id.0.bits() % 16 {
            _ if self.lost => TextAudience::Missing,
            0 => TextAudience::Missing,
            1 => TextAudience::Own(closed()),
            _ => TextAudience::Follows,
        })
    }

    fn admins(&self) -> Result<Vec<ActorId>, Self::Error> {
        self.read(self.admins.clone())
    }

    fn same_text(&self, id: TextId, _: &str) -> Result<bool, Self::Error> {
        self.read(id.0.bits().is_multiple_of(2))
    }

    fn derived(&self, of: Obj) -> Result<Vec<Obj>, Self::Error> {
        let users = self.derived.iter().filter(|(source, _)| *source == of);
        self.read(users.map(|(_, user)| *user).collect())
    }

    fn sources(&self, of: Obj) -> Result<Vec<Source>, Self::Error> {
        let pairs = self.derived.iter().filter(|(_, user)| *user == of);
        self.read(pairs.map(|(source, _)| Source::Wmh(*source)).collect())
    }

    fn linked(&self, of: Obj) -> Result<Vec<Obj>, Self::Error> {
        let pairs = self.linked.iter().filter(|(upper, _)| *upper == of);
        self.read(pairs.map(|(_, lower)| *lower).collect())
    }

    fn projects(&self, _: Obj) -> Result<Vec<ProjectId>, Self::Error> {
        self.read(self.projects.clone())
    }

    fn tasks_of(&self, _: ArtifactId) -> Result<Vec<TaskId>, Self::Error> {
        self.read(self.tasks.clone())
    }

    fn task_def(&self, task: TaskId, version: Ver) -> Result<Option<TaskDef>, Self::Error> {
        self.read(self.versions.get(&(task, version)).cloned())
    }

    fn goal_def(&self, goal: GoalId, version: Ver) -> Result<Option<GoalDef>, Self::Error> {
        self.read(self.goal_versions.get(&(goal, version)).cloned())
    }

    fn question_def(
        &self,
        question: QuestionId,
        version: Ver,
    ) -> Result<Option<QuestionDef>, Self::Error> {
        self.read(self.question_versions.get(&(question, version)).cloned())
    }

    fn artifact_version(
        &self,
        artifact: ArtifactId,
        version: Ver,
    ) -> Result<Option<ArtifactVersion>, Self::Error> {
        let mut all = self.artifact_versions.iter();
        self.read(
            all.find(|own| (own.artifact, own.version) == (artifact, version))
                .cloned(),
        )
    }

    fn is_accepted(&self, artifact: ArtifactId, _: Ver) -> Result<bool, Self::Error> {
        self.read(artifact.0.bits().is_multiple_of(2))
    }

    fn doc_body(&self, doc: DocId, version: Ver) -> Result<Option<TextId>, Self::Error> {
        self.read(self.doc_versions.get(&(doc, version)).map(|own| own.0))
    }

    fn citing(&self, doc: DocId) -> Result<Vec<(Obj, Option<Ver>)>, Self::Error> {
        self.read([(TaskId(doc.0).into(), None)].into())
    }

    fn related(&self, of: Obj, role: Role) -> Result<Vec<RefId>, Self::Error> {
        let own = self.related.iter();
        let own = own.filter(|own| (own.1, own.2) == (of, role));
        self.read(own.map(|own| own.0).collect())
    }

    fn beside(&self, of: Obj) -> Result<Vec<TextId>, Self::Error> {
        let own = self.texts.iter().filter(|own| own.1.0 == of);
        self.read(own.map(|own| *own.0).take(4).collect())
    }

    fn written(&self, id: TextId) -> Result<Option<(Obj, Field)>, Self::Error> {
        // たまに、一覧にない項目の文章とする
        let field = |field| [field, Field::Dependency][usize::from(id.0.bits() % 7 == 1)];
        let own = self.texts.get(&id).filter(|_| id.0.bits() % 11 != 1);
        self.read(own.map(|own| (own.0, field(own.1))))
    }

    fn needed(&self, id: TextId, _: Needs) -> Result<Vec<Obj>, Self::Error> {
        // 半分は、ない対象とする
        let gone = TaskId(Ulid::from_bits(9)).into();
        let known = self.texts.values().next().map_or(gone, |own| own.0);
        self.read([[known, gone][usize::from(id.0.bits() % 2 == 1)]].into())
    }

    fn removed(&self, id: RefId) -> Result<Option<(Role, Ref<TextId>)>, Self::Error> {
        let own = self.removed.get(&id);
        self.read(own.map(|own| (own.1, own.2.clone())))
    }

    fn asked_on(&self, question: QuestionId) -> Result<Vec<Node>, Self::Error> {
        let own = self.asked.iter().filter(|own| own.0 == question);
        self.read(own.map(|own| own.1).collect())
    }

    fn conclusion(
        &self,
        question: QuestionId,
        version: Ver,
    ) -> Result<Option<Conclusion>, Self::Error> {
        let mut own = self.conclusions.iter();
        self.read(
            own.find(|own| (own.question, own.version) == (question, version))
                .cloned(),
        )
    }

    fn group(&self, id: GroupId) -> Result<Option<(TextId, Vec<QuestionId>)>, Self::Error> {
        self.read(self.groups.get(&id).cloned())
    }

    fn criterion(
        &self,
        id: CriterionId,
        revision: u32,
    ) -> Result<Option<(TextId, Vec<GoalId>)>, Self::Error> {
        self.read(self.criteria.get(&(id, revision)).cloned())
    }

    fn assessment(
        &self,
        criterion: CriterionId,
        revision: u32,
    ) -> Result<Option<Assessment>, Self::Error> {
        let mut all = self.assessments.iter().rev();
        let own = all.find(|own| (own.criterion, own.revision) == (criterion, revision));
        self.read(own.cloned())
    }

    fn achievement(&self, goal: GoalId) -> Result<Option<AchievementId>, Self::Error> {
        self.read(self.achieved.get(&goal).copied())
    }

    fn is_lost(&self, of: Obj, _: Option<Ver>) -> Result<bool, Self::Error> {
        self.read(self.lost && of.id.bits().is_multiple_of(2))
    }

    fn is_erased(&self, _: TextId) -> Result<bool, Self::Error> {
        self.read(false)
    }

    fn has_version(&self, of: Obj, _: Ver) -> Result<bool, Self::Error> {
        self.read(of.id.bits().is_multiple_of(2))
    }

    fn reference(&self, id: RefId) -> Result<Option<Ref<TextId>>, Self::Error> {
        self.read(self.refs.get(&id).map(|(_, _, to)| to.clone()))
    }

    fn dependencies(&self, task: TaskId) -> Result<Vec<(TaskId, Option<TextId>)>, Self::Error> {
        let own = self.dependencies.iter().filter(|own| own.0 == task);
        self.read(own.map(|own| (own.1, own.2)).collect())
    }

    fn waits(&self, task: TaskId) -> Result<Vec<Wait>, Self::Error> {
        let own = self.waits.iter().filter(|own| own.task == task);
        self.read(own.cloned().collect())
    }

    fn accepted(&self, _: TaskId) -> Result<Option<Acceptance>, Self::Error> {
        self.read(self.accepted.clone())
    }

    fn integrated_into(&self, _: ArtifactId, _: Ver) -> Result<Vec<TextId>, Self::Error> {
        self.read([TextId(Ulid::from_bits(2))].into())
    }

    fn same_words(&self, one: TextId, _: TextId) -> Result<bool, Self::Error> {
        self.read(one.0.bits().is_multiple_of(2))
    }

    fn used_corrected(&self, task: TaskId, _: TaskId) -> Result<bool, Self::Error> {
        self.read(task.0.bits().is_multiple_of(2))
    }

    fn users(&self, of: AcceptanceId) -> Result<Vec<(Obj, Option<Ver>)>, Self::Error> {
        self.read([(TaskId(of.0).into(), None)].into())
    }

    fn running(&self, task: TaskId) -> Result<Option<RunId>, Self::Error> {
        self.read(self.running.filter(|_| task.0.bits().is_multiple_of(2)))
    }

    fn turns(&self, of: Obj) -> Result<Vec<Turned>, Self::Error> {
        self.read(self.turned.get(&of).cloned().unwrap_or_default())
    }

    fn told(&self, of: Obj, op: OpId) -> Result<Vec<Event>, Self::Error> {
        self.read(self.told.get(&(of, op)).cloned().unwrap_or_default())
    }

    fn since(&self, of: Obj, op: OpId) -> Result<Vec<Event>, Self::Error> {
        self.read(self.after.get(&(of, op)).cloned().unwrap_or_default())
    }

    fn answers(&self, question: QuestionId) -> Result<Vec<Answer>, Self::Error> {
        let all = self.answered.iter().filter(|own| own.question == question);
        self.read(all.cloned().collect())
    }

    fn proxy(&self, id: ProxyId) -> Result<Option<(Proxy, Option<Reviewed>)>, Self::Error> {
        self.read(self.proxies.get(&id).cloned())
    }

    fn unreviewed(&self, judge: ActorId) -> Result<Vec<Proxy>, Self::Error> {
        let own = self.proxies.values();
        let own = own.filter(|own| own.0.act.decided_by == judge && own.1.is_none());
        self.read(own.map(|own| own.0.clone()).collect())
    }

    fn grants(&self, on: Node) -> Result<Vec<Grant>, Self::Error> {
        let grants = self.handed.values().filter_map(|(own, _)| match own {
            Handed::Grant(own) if own.on == on => Some(own.clone()),
            _ => None,
        });
        self.read(grants.collect())
    }

    fn permits(&self, task: TaskId) -> Result<Vec<Permit>, Self::Error> {
        let permits = self.handed.values().filter_map(|(own, _)| match own {
            Handed::Permit(own) if own.task == task => Some(own.clone()),
            _ => None,
        });
        self.read(permits.collect())
    }

    fn handed(&self, id: Ulid) -> Result<Option<(Handed, bool)>, Self::Error> {
        self.read(self.handed.get(&id).cloned())
    }

    fn entrusted(&self, by: ActorId) -> Result<Vec<ActorId>, Self::Error> {
        let pairs = self.entrusted.iter().filter(|(from, _)| *from == by);
        self.read(pairs.map(|(_, to)| *to).collect())
    }

    fn above(&self, of: Node) -> Result<Vec<Node>, Self::Error> {
        let pairs = self.above.iter().filter(|(lower, _)| *lower == of);
        self.read(pairs.map(|(_, upper)| *upper).collect())
    }

    fn below(&self, of: Node) -> Result<Vec<Node>, Self::Error> {
        let pairs = self.above.iter().filter(|(_, upper)| *upper == of);
        self.read(pairs.map(|(lower, _)| *lower).collect())
    }
}

/// どこにも送れない値。
fn closed() -> Audience {
    let (ai, external) = (Ai::new(Permission::Deny, BTreeMap::new()), External::None);
    Audience { ai, external }
}

/// 同じIDを何度も返す。
struct Repeating(Vec<Ulid>, usize);

impl Ids for Repeating {
    fn next(&mut self) -> Ulid {
        self.1 += 1;
        self.0[self.1 % self.0.len()]
    }
}

fn damage(world: &World, faults: &[Dice]) -> Broken {
    let actors = world.actors.iter().map(|id| Obj::from(*id));
    let objs: Vec<_> = actors
        .chain(world.projects.iter().map(|id| Obj::from(*id)))
        .chain(world.nodes.iter().map(|on| Obj::from(*on)))
        .chain(world.records.iter().copied())
        .collect();
    let object = |obj| world.objects[&obj].clone();
    let above = world.nodes.iter().flat_map(|low| {
        let above = world.above(*low).unwrap().into_iter();
        above.map(|on| (*low, on))
    });
    let achieved = world.achievements.iter().filter(|(_, own)| own.2);
    let achieved = achieved.map(|(id, own)| (own.0, *id));
    let related = world.refs.iter();
    let related = related.map(|(id, (from, role, _))| (*id, *from, *role));
    let mut broken = Broken {
        objects: objs.iter().map(|obj| (*obj, object(*obj))).collect(),
        admins: world.admins().unwrap(),
        derived: Vec::new(),
        handed: world.handed.clone(),
        entrusted: world.entrusted.clone(),
        above: above.collect(),
        linked: Vec::new(),
        tasks: Vec::new(),
        projects: Vec::new(),
        versions: world.task_versions.clone(),
        goal_versions: world.goal_versions.clone(),
        question_versions: world.question_versions.clone(),
        asked: world.question_links.clone(),
        conclusions: world.conclusions.clone(),
        artifact_versions: world.artifact_versions.clone(),
        doc_versions: world.doc_versions.clone(),
        turned: world.turned.clone(),
        removed: world.removed.clone(),
        texts: world
            .texts
            .values()
            .map(|own| (own.id, (own.of, own.field)))
            .collect(),
        told: world.told.clone(),
        after: {
            let all = world.proxies.values().map(|own| (own.0.obj, own.0.act.op));
            all.map(|own| (own, world.since(own.0, own.1).unwrap()))
                .collect()
        },
        answered: world.answers.clone(),
        proxies: world.proxies.clone(),
        related: related.collect(),
        groups: world
            .groups
            .keys()
            .map(|id| (*id, world.group(*id).unwrap().unwrap()))
            .collect(),
        criteria: world.criteria.clone(),
        refs: world.refs.clone(),
        assessments: world.assessments.clone(),
        achieved: achieved.collect(),
        running: None,
        dependencies: world.dependencies.clone(),
        waits: world.waits.values().map(|own| own.0.clone()).collect(),
        accepted: world.acceptances.values().next().map(|own| own.0.clone()),
        lost: false,
        left: Cell::new(0),
    };
    for fault in faults {
        let at = |die: usize| objs[usize::from(fault[die]) % objs.len()];
        let (one, other) = (at(1), at(2));
        let node = |die: usize| world.nodes[usize::from(fault[die]) % world.nodes.len()];
        let person = |die: usize| world.actors[usize::from(fault[die]) % world.actors.len()];
        let project = |die: usize| world.projects[usize::from(fault[die]) % world.projects.len()];
        match fault[0] % 42 {
            28 if fault[1].is_multiple_of(2) => broken.criteria.clear(),
            28 => broken.achieved.clear(),
            29 => broken.goal_versions.clear(),
            31 => broken.question_versions.clear(),
            32 => broken.conclusions.clear(),
            33 => broken.groups.clear(),
            36 => broken.artifact_versions.clear(),
            37 => broken.doc_versions.clear(),
            // 違う代理の記録が返るか、記録の対象がない
            39 => {
                for own in broken.proxies.values_mut() {
                    match fault[1].is_multiple_of(2) {
                        true => own.0.id = ProxyId(Ulid::from_bits(5)),
                        false => own.0.obj = TaskId(Ulid::from_bits(5)).into(),
                    }
                }
            }
            40 => broken.turned.clear(),
            41 => {
                for own in broken.objects.values_mut() {
                    if let Object::Task(own) = own {
                        own.now.parent = Some(TaskId(Ulid::from_bits(5)));
                    }
                }
            }
            // 後の文書が、ないか、自分に戻る
            38 => {
                for own in broken.objects.values_mut() {
                    if let Object::Doc(own) = own {
                        own.now.replaced_by = Some(match fault[1].is_multiple_of(2) {
                            true => own.id,
                            false => DocId(Ulid::from_bits(5)),
                        });
                    }
                }
            }
            // 組に、ない問いがある。題の文章がない
            34 => {
                for (title, all) in broken.groups.values_mut() {
                    match fault[1].is_multiple_of(2) {
                        true => all.push(QuestionId(Ulid::from_bits(5))),
                        false => title.0 = Ulid::from_bits(16),
                    }
                }
            }
            35 => {
                for own in broken.objects.values_mut() {
                    if let Object::Question(own) = own {
                        own.to = None;
                    }
                }
            }
            30 => {
                // 改訂番号を、使い切ったものにする
                let last =
                    |def: &mut GoalDef| def.criteria.iter_mut().for_each(|own| own.1 = u32::MAX);
                broken.goal_versions.values_mut().for_each(last);
                for own in broken.objects.values_mut() {
                    if let Object::Goal(own) = own {
                        own.now.draft.iter_mut().for_each(last);
                    }
                }
                let rows = broken.criteria.clone().into_iter();
                let rows = rows.map(|((id, _), own)| ((id, u32::MAX), own));
                broken.criteria.extend(rows);
            }
            14 | 25 => {
                if let Some(Object::Project(own)) = broken.objects.get_mut(&project(1).into()) {
                    own.now.parent = Some(project(2));
                }
            }
            19 => broken.lost = true,
            11 => broken.accepted = None,
            // 指す先の、実行、報告、最初の人、下のTaskがない
            26 | 27 => broken.objects.retain(|_, own| match fault[1] % 5 {
                0 => !matches!(own, Object::Run(_)),
                1 => !matches!(own, Object::Report(_)),
                2 => own.obj() != world.actors[0].into(),
                3 => !matches!(own, Object::Task(_)),
                _ => !matches!(own, Object::Task(own) if own.now.parent.is_some()),
            }),
            // どこを待つ相手も、ないものか、自分へ戻るものにする
            23 | 24 => {
                let ends = [TaskId(other.id), TaskId(one.id)];
                for (at, own) in broken.dependencies.iter_mut().enumerate() {
                    own.1 = ends[at % 2];
                }
                let id = QuestionId(other.id);
                broken.waits.iter_mut().for_each(|own| own.on = Some(id));
            }
            15 => broken.versions.clear(),
            16 => broken.refs.clear(),
            17 => broken.running = Some(RunId(other.id)),
            18 | 20..23 => {
                for own in broken.objects.values_mut() {
                    let version = match own {
                        Object::Task(own) => &mut own.now.version,
                        Object::Question(own) => &mut own.now.version,
                        Object::Doc(own) => &mut own.now.version,
                        _ => continue,
                    };
                    version.used = MAX_NUMBER;
                    if fault[0].is_multiple_of(2) {
                        version.now = None;
                    }
                }
            }
            12 => broken.linked.extend([(one, other), (other, one)]),
            13 => {
                broken.tasks.push(TaskId(other.id));
                broken.projects.push(ProjectId(other.id));
            }
            0 => drop(broken.objects.remove(&one)),
            1 => drop(broken.objects.insert(one, object(other))),
            2 => broken.admins.push(ActorId(other.id)),
            3 => broken.admins.clear(),
            4 => broken.derived.push((one, other)),
            5 => broken.left.set(usize::from(fault[1]) % 12 + 1),
            6 => broken
                .above
                .extend([(node(1), node(2)), (node(2), node(1))]),
            7 => broken
                .entrusted
                .extend([(person(1), person(2)), (person(2), person(1))]),
            8 => {
                for (own, live) in broken.handed.values_mut() {
                    if let Handed::Grant(own) = own {
                        (own.to, own.on_behalf_of) = (person(1), Some(person(2)));
                    }
                    *live = false;
                }
            }
            kind => match broken.objects.get_mut(&one) {
                Some(own) if kind == 9 => *own.rev_mut() = Rev(MAX_NUMBER),
                Some(Object::Project(own)) => {
                    own.now.parent =
                        Some(world.projects[usize::from(fault[2]) % world.projects.len()])
                }
                Some(Object::Actor(own)) => own.now.admin = !own.now.admin,
                _ => {}
            },
        }
    }
    broken
}

/// 管理者が、Projectの親か、記録の公開範囲を変える。壊れた親子と、記録の先のTaskをたどる。
fn turn_known(dice: &[u8], world: &World) -> (Request, Op) {
    let at = |die: usize, sides: usize| usize::from(dice[die]) % sides;
    let mut request = by(world.actors[0]);
    request.given.reader_arg = Some(Reader::Human);
    let [project, parent] = [5, 6].map(|die| world.projects[at(die, 2)]);
    let edit = ProjectEdit {
        parent: Some(Some(parent)),
        ..edit_project(project)
    };
    let reports = world.records.iter().filter(|own| own.kind == Kind::Report);
    let reports = Vec::from_iter(reports);
    let op = match reports.get(at(7, (reports.len() * 2).max(1))) {
        Some(report) => Op::Visibility(Visibility {
            targets: [(**report, None)].into(),
            ai: Some(deny("codex")),
            external: None,
            linked: None,
            reason: None,
        }),
        None => Op::ProjectEdit(edit),
    };
    (request, op)
}

/// 決定権者が、下のTaskのあるTaskを、実行も含めて中止する。
fn cancel_known(dice: &[u8], world: &World) -> (Request, Op) {
    let tasks = world.objects.values().filter_map(|own| match own {
        Object::Task(own) => Some((own.id, own.now.held.owner, own.now.parent)),
        _ => None,
    });
    let tasks = Vec::from_iter(tasks);
    let is_upper = |own: &&(TaskId, _, _)| tasks.iter().any(|low| low.2 == Some(own.0));
    let mut uppers: Vec<_> = tasks.iter().filter(is_upper).collect();
    if uppers.is_empty() {
        uppers.extend(&tasks);
    }
    let (task, owner, _) = *uppers[usize::from(dice[5]) % uppers.len()];
    let op = Op::TaskCancel(TaskCancel {
        task,
        expect: None,
        reason: "理由".into(),
        keep: Vec::new(),
        end_runs: true,
    });
    (by(owner), op)
}

/// 担当が、作業中のTaskの実行を始める。
fn start_known(dice: &[u8], world: &World) -> (Request, Op) {
    let tasks = world.objects.values().filter_map(|own| match own {
        Object::Task(own) if own.now.state == TaskState::InProgress => {
            own.now.assignee.map(|worker| (own.id, worker))
        }
        _ => None,
    });
    let tasks = Vec::from_iter(tasks);
    match tasks.get(usize::from(dice[5]) % tasks.len().max(1)) {
        Some((task, worker)) => (by(*worker), runs::start(*task)),
        None => read_all(dice, world),
    }
}

/// 実行した本人が、実行を不明にする。
fn settle_known(dice: &[u8], world: &World) -> (Request, Op) {
    let runs = world.objects.values().filter_map(|own| match own {
        Object::Run(own) => Some((own.id, own.executor)),
        _ => None,
    });
    let runs = Vec::from_iter(runs);
    let Some((run, executor)) = runs.get(usize::from(dice[5]) % runs.len().max(1)) else {
        return read_all(dice, world);
    };
    let settle = RunSettle {
        run: *run,
        expect: None,
        to: Settled::Unknown,
        reason: "理由".into(),
    };
    (by(*executor), Op::RunSettle(settle))
}

/// 決定権者が、受入待ちか完了のTaskを判断する。
fn judge_known(dice: &[u8], world: &World) -> (Request, Op) {
    let tasks = world.objects.values().filter_map(|own| match own {
        Object::Task(own) if [TaskState::InReview, TaskState::Done].contains(&own.now.state) => {
            Some(own)
        }
        _ => None,
    });
    // 半分は、決定権者が自分で実行した結果
    let own_result = |own: &&Task| own.now.assignee == Some(own.now.held.owner);
    let tasks: Vec<_> = tasks
        .filter(|own| dice[7].is_multiple_of(2) || own_result(own))
        .collect();
    let Some(own) = tasks.get(usize::from(dice[5]) % tasks.len().max(1)) else {
        return read_all(dice, world);
    };
    let (task, expect, reason) = (own.id, Some(own.now.held.rev), "理由".into());
    let op = match own.now.state {
        TaskState::Done => Op::TaskCorrect(TaskCorrect {
            task,
            expect,
            reason,
        }),
        _ if dice[6].is_multiple_of(3) => Op::TaskReturn(TaskReturn {
            task,
            expect,
            reason,
        }),
        _ => Op::TaskAccept(TaskAccept {
            meets_current: true,
            ..accept::accept(world, task)
        }),
    };
    (by(own.now.held.owner), op)
}

/// 決定権者が、達成したGoalを再開するか、評価のあるGoalを達成する。
fn judge_goal_known(dice: &[u8], world: &World) -> (Request, Op) {
    let goals = world.objects.values().filter_map(|own| match own {
        Object::Goal(own) => Some(own),
        _ => None,
    });
    let assessed = |own: &Goal| world.assessments.iter().any(|last| last.goal == own.id);
    let goals = goals.filter(|own| match own.now.state {
        GoalState::Achieved => true,
        GoalState::Active => assessed(own),
        _ => false,
    });
    let goals = Vec::from_iter(goals);
    let Some(own) = goals.get(usize::from(dice[5]) % goals.len().max(1)) else {
        return read_only_goals(dice, world);
    };
    let (goal, expect) = (own.id, Some(own.now.held.rev));
    let op = match own.now.state {
        GoalState::Active => Op::GoalAchieve(GoalAchieve {
            goal,
            expect,
            note: None,
        }),
        _ => Op::GoalReopen(GoalTurn {
            goal,
            expect,
            reason: "理由".into(),
        }),
    };
    (by(own.now.held.owner), op)
}

/// 起きたことの名前を返す。
fn run(steps: &[Dice], faults: &[Dice], last: &Dice, repeat: bool) -> Vec<&'static str> {
    let mut world = match last[2] % 7 {
        5 => World::with_docs(),
        6 => World::with_proxies(),
        3 => World::with_artifacts(),
        0 => World::with_tasks(),
        1 => World::with_records(),
        2 => World::with_questions(),
        _ => World::with_goals(),
    };
    for dice in steps {
        let (request, op) = read_all(dice, &world);
        if let Ok(outcome) = world.decide(&request, &op) {
            world.apply(&outcome);
        }
    }
    let (request, op) = match last[4] % 20 {
        0 | 1 => leaks::replace_inputs(last, &world),
        2 => turn_known(last, &world),
        3 | 5 => cancel_known(last, &world),
        4 => start_known(last, &world),
        6 => judge_known(last, &world),
        8 => read_only_goals(last, &world),
        10 | 12 => read_only_questions(last, &world),
        11 => settle_known(last, &world),
        13 => read_only_artifacts(last, &world),
        15 | 16 => read_only_docs(last, &world),
        17..20 => read_only_reviews(last, &world),
        7 | 9 => judge_goal_known(last, &world),
        _ => read_all(last, &world),
    };
    let broken = damage(&world, faults);
    // 今ある対象のIDか、二つだけの新しいID
    let used = match last[1] % 2 {
        0 => world.actors.iter().map(|id| id.0).collect(),
        _ => [1, 2].map(Ulid::from_bits).into(),
    };
    let result = match repeat {
        true => decide(&broken, &mut Repeating(used, last[0].into()), &request, &op),
        false => decide(&broken, &mut world.ids, &request, &op),
    };
    // 読むだけの確かめも、同じように止まる
    let tasks = world.nodes.iter().filter_map(|on| match on {
        Node::Task(id) => Some(check_task(&broken, &Reader::AnyAi, *id)),
        _ => None,
    });
    let stops = tasks.filter_map(|got| match got {
        Err(Stop::Read(error) | Stop::Broken(error)) => Some(error),
        _ => None,
    });
    let mut seen: Vec<_> = stops.collect();
    let reader = Reader::Ai(provider("claude"));
    for title in world.groups.values() {
        let got = text_value(&broken, *title);
        seen.extend(match got {
            Err(Stop::Read(error) | Stop::Broken(error)) => Some(error),
            _ => None,
        });
    }
    for judge in &world.actors {
        let got = unreviewed(&broken, &reader, *judge);
        seen.extend(match got {
            Err(Stop::Read(error) | Stop::Broken(error)) => Some(error),
            _ => None,
        });
    }
    for (own, _) in world.proxies.values() {
        seen.extend(match remedy(&broken, &reader, own) {
            Err(Stop::Read(error) | Stop::Broken(error)) => Some(error),
            _ => None,
        });
    }
    seen.push(match result {
        Ok(outcome) => {
            // 取り違えた行の対象では、通らない
            for item in &outcome.items {
                let old = broken.objects.get(&item.obj);
                assert!(old.is_none_or(|own| own.obj() == item.obj), "{op:?}");
            }
            "通った"
        }
        Err(Stop::Reject(_)) => "断った",
        Err(Stop::Read(error) | Stop::Broken(error)) => error,
    });
    seen
}

proptest! {
    #![proptest_config(config(10_000))]

    #[test]
    fn nothing_given_or_stored_makes_it_panic(
        steps in many(dice(), 0..12),
        faults in many(dice(), 0..8),
        last in dice(),
        repeat: bool,
    ) {
        run(&steps, &faults, &last, repeat);
    }
}

/// 上の試験が空振りでないこと。届き得る止まり方が、すべて起きる。
#[test]
fn every_way_to_stop_happens() {
    let cases = (many(dice(), 12), many(dice(), 3), dice(), any::<bool>());
    let cases = fixed(cases, 48_000);
    // 互いに関わらないので、分けて並べて流す
    let seen: Vec<BTreeSet<_>> = std::thread::scope(|scope| {
        let parts = cases.chunks(6_000).map(|part| {
            let run = |(steps, faults, last, repeat): &(Vec<_>, Vec<_>, _, _)| {
                run(steps, faults, last, *repeat)
            };
            scope.spawn(move || part.iter().flat_map(run).collect())
        });
        let parts: Vec<_> = parts.collect();
        parts.into_iter().map(|own| own.join().unwrap()).collect()
    });
    let seen: BTreeSet<_> = seen.into_iter().flatten().collect();
    let expected = [
        "通った",
        "報告のTaskがない",
        "文章と一緒に読む対象がない",
        "組の題に、組がない",
        "一覧にない種類の文章",
        "示す文章がない",
        "断った",
        "読めない",
        "名前の文章がない",
        "違う対象が返った",
        "Projectの親子が循環している",
        "更新番号が尽きた",
        "同じIDの文章がある",
        "同じIDの対象がある",
        "Taskがない",
        "下のTaskがない",
        "実行がない",
        "実行のTaskがない",
        "Taskの版がない",
        "受入待ちの報告がない",
        "完了したTaskに受入がない",
        "決定権者がいない",
        "許した人がいない",
        "Taskの定義がない",
        "Goalの定義がない",
        "問いの定義がない",
        "定義がない",
        "問いの版がない",
        "成果物の版がない",
        "文書の版がない",
        "後の文書がない",
        "違う代理の記録が返った",
        "代理の記録の対象がない",
        "上のTaskがない",
        "決める問いに宛先がない",
        "終結した問いに答えがない",
        "組がない",
        "達成条件がない",
        "達成したGoalに達成の記録がない",
        "根拠の報告がない",
        "改訂番号が尽きた",
        "先のTaskがない",
        "待っている問いがない",
        "参照がない",
        "参照の文章がない",
        "版の番号が尽きた",
    ];
    assert_eq!(seen, expected.into());
}
