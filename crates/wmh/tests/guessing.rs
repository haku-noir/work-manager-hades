//! 照会の返事から、読む相手に送れない内容を推し量れないことを確かめる（WMH-17）。
//!
//! 読めるもののID・時刻・中身が一字も違わず、送れないものだけが違う世界を作り、同じ相手から同じ指定で
//! 呼んで比べる。コマンドではIDと時刻を選べないので、規則と保存の部品に直に流して作る。分かってしまうと
//! `docs/detail.md` の7章に書いたことは、それだけが違うことを確かめる。

mod common;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use common::Place;
use common::world::World;
use serde_json::{Value, json};
use wmh_rules::ids::*;
use wmh_rules::refs::{Kind, Obj, Ref};
use wmh_rules::reject::Stop;
use wmh_rules::rows::*;
use wmh_rules::*;
use wmh_store::{DbView, Done, Input, StoreError};

const START: u64 = 1_901_264_400_000;
/// 読む相手は、引数で挙げる。人が変える操作も試すので、環境変数では渡さない（WMH-40）
const CODEX: [&str; 2] = ["--for", "ai:codex"];
const THREAD: &str = "acz:thread/01QAP30VM0NM418HTA2QJPQM4A";
const GIT: &str = "git:abcdef0@abcdef1:docs/a.md";
const MISSING: &str = "01QAP8QZ00YYPN7BZNJT28ZW04";
const U: usize = 0;
const D: usize = 1;
const L: usize = 2;
const K: usize = 3;

struct Slots(u128);

impl Ids for Slots {
    fn next(&mut self) -> Ulid {
        self.0 += 1;
        Ulid::from_bits(self.0)
    }
}

fn codex_no() -> Ai {
    let deny = (Provider::parse("codex").unwrap(), Permission::Deny);
    Ai::new(Permission::Allow, [deny].into_iter().collect())
}

fn everyone() -> Ai {
    Ai::new(Permission::Allow, Default::default())
}

/// 名前を付けた対象のある世界
struct Twin {
    place: Place,
    world: World,
    names: BTreeMap<&'static str, Obj>,
    seen: u128,
    hidden: u128,
    minute: u64,
    flags: Vec<&'static str>,
    source: Option<String>,
    /// `source` を指定しない操作に、付ける発端
    origin: Option<String>,
    judge: Option<usize>,
    talk: Conversation,
}

impl Twin {
    fn new(flags: &[&'static str]) -> Self {
        let place = Place::new();
        let world = World::new(&place);
        Self {
            place,
            world,
            names: BTreeMap::new(),
            seen: 0,
            hidden: 1 << 20,
            minute: 200,
            flags: flags.to_vec(),
            source: None,
            origin: None,
            judge: None,
            talk: Conversation::NotGiven,
        }
    }

    fn has(&self, flag: &str) -> bool {
        self.flags.contains(&flag)
    }

    fn actor(&self, at: usize) -> ActorId {
        self.world.actors[at]
    }

    fn try_act(&mut self, by: usize, hidden: bool, op: Op) -> Result<wmh_store::Reply, String> {
        let slot = if hidden {
            &mut self.hidden
        } else {
            &mut self.seen
        };
        *slot += 1;
        let at = START + self.minute * 60_000;
        let base = u128::from(at) << 80 | *slot << 32;
        let request = Request {
            given: Given {
                actor_arg: Some(self.actor(by)),
                reader_arg: Some(match by {
                    U => Reader::Human,
                    _ => Reader::Ai(Provider::parse("claude").unwrap()),
                }),
                ..Given::default()
            },
            decided_by: self.judge.take().map(|own| self.actor(own)),
            channel: Channel::Cli,
            source: self
                .source
                .take()
                .or_else(|| self.origin.clone())
                .and_then(|own| Ref::parse(&own)),
            at: Time(at),
            op: OpId(Ulid::from_bits(base | 0xffff_ffff)),
            conversation: std::mem::replace(&mut self.talk, Conversation::NotGiven),
        };
        let work = |view: &DbView| -> Result<_, Stop<StoreError>> {
            decide(view, &mut Slots(base), &request, &op)
        };
        let input = Input::new("test", &Value::Null);
        match self.world.store.change(&request, &input, work) {
            Ok(Done::Applied(own)) => Ok(own),
            Ok(_) => panic!(),
            Err(own) => Err(format!("{own:?} {op:?}")),
        }
    }

    fn act(&mut self, by: usize, hidden: bool, op: Op) -> wmh_store::Reply {
        self.try_act(by, hidden, op)
            .unwrap_or_else(|own| panic!("{own}"))
    }

    fn make(&mut self, name: &'static str, by: usize, hidden: bool, op: Op) -> Obj {
        let done = self.act(by, hidden, op);
        let made = done.items.iter().find(|own| own.made).unwrap().obj;
        self.names.insert(name, made);
        made
    }

    fn obj(&self, name: &str) -> Obj {
        self.names[name]
    }

    fn task(&self, name: &str) -> TaskId {
        TaskId(self.obj(name).id)
    }

    fn goal(&self, name: &str) -> GoalId {
        GoalId(self.obj(name).id)
    }

    fn at(&self, name: &str, version: u64) -> Ref {
        Ref::Wmh(self.obj(name), Ver::new(version), None)
    }

    fn text(&self, name: &str) -> String {
        self.obj(name).to_string()
    }

    fn rev(&self, name: &str) -> Rev {
        let obj = self.obj(name);
        let rev = self.world.store.read(|view| {
            Ok::<_, StoreError>(match view.object(obj)?.unwrap() {
                Object::Goal(own) => own.now.held.rev,
                Object::Task(own) => own.now.held.rev,
                Object::Question(own) => own.now.held.rev,
                Object::Doc(own) => own.now.held.rev,
                other => panic!("{other:?}"),
            })
        });
        rev.unwrap()
    }

    // ---- 作る ----

    fn add_task(&mut self, name: &'static str, own: TaskAdd, hidden: bool) -> TaskId {
        let add = TaskAdd {
            title: if hidden {
                format!("秘密の作業 {name}")
            } else {
                format!("見える作業 {name}")
            },
            fields: TaskFields {
                purpose: Some("目的".into()),
                conditions: Some(vec!["条件".into()]),
                ..own.fields
            },
            requester: Some(self.actor(U)),
            ready: true,
            ai: Some(if hidden { codex_no() } else { everyone() }),
            ..own
        };
        TaskId(self.make(name, U, hidden, Op::TaskAdd(add)).id)
    }

    fn take(&mut self, name: &str, by: usize, hidden: bool) {
        let task = self.task(name);
        self.act(by, hidden, Op::TaskTake(TaskStep { task, expect: None }));
    }

    fn start(&mut self, name: &str, by: usize, hidden: bool) {
        let task = self.task(name);
        self.act(by, hidden, Op::RunStart(TaskStep { task, expect: None }));
    }

    fn report(&mut self, name: &'static str, task: &str, by: usize, result: Ending, hidden: bool) {
        let op = Op::RunReport(RunReport {
            on: Reported::Task(self.task(task), None),
            expect: None,
            result,
            summary: format!("要点 {name}"),
            body: if hidden {
                "本文 秘密語 共通語".into()
            } else {
                "本文 共通語".into()
            },
            checked: None,
            unchecked: None,
            checks: Vec::new(),
            artifacts: vec![],
            corrects: None,
            executor: None,
            ai: None,
            external: None,
            derived_from: vec![],
        });
        let done = self.act(by, hidden, op);
        let made = done.items.iter().find(|own| own.obj.kind == Kind::Report);
        self.names.insert(name, made.unwrap().obj);
    }

    fn accept(&mut self, task: &str, report: &str, hidden: bool) {
        let op = Op::TaskAccept(TaskAccept {
            task: self.task(task),
            expect: Some(self.rev(task)),
            report: ReportId(self.obj(report).id),
            meets_current: false,
            note: None,
        });
        self.act(U, hidden, op);
    }

    fn add_goal(
        &mut self,
        name: &'static str,
        criteria: Vec<(&str, Vec<GoalId>)>,
        hidden: bool,
        projects: Vec<ProjectId>,
    ) {
        let criteria = criteria.into_iter().map(|(text, all)| CriterionInput {
            id: None,
            text: text.into(),
            requires: Some(all),
        });
        let op = Op::GoalAdd(GoalAdd {
            title: if hidden {
                format!("秘密の目標 {name}")
            } else {
                format!("見える目標 {name}")
            },
            summary: None,
            fields: GoalFields {
                outcome: Some("成果 共通語".into()),
                criteria: Some(criteria.collect()),
                ..GoalFields::default()
            },
            requester: Some(self.actor(U)),
            assignee: Some(self.actor(L)),
            projects,
            ai: Some(if hidden { codex_no() } else { everyone() }),
            external: None,
            derived_from: vec![],
        });
        let goal = GoalId(self.make(name, U, hidden, op).id);
        self.act(U, hidden, Op::GoalStart(GoalStep { goal, expect: None }));
    }

    fn assess(&mut self, name: &str, at: usize, evidence: Vec<Ref>, hidden: bool) {
        let goal = self.goal(name);
        let criterion = self.world.store.read(|view| {
            let def = view.goal_definition(goal, Ver::new(1))?.unwrap();
            Ok::<_, StoreError>(def.criteria[at].0)
        });
        let op = Op::GoalAssess(GoalAssess {
            goal,
            expect: None,
            criterion: criterion.unwrap(),
            result: Assessed::Met,
            evidence,
            note: None,
        });
        self.act(U, hidden, op);
    }

    fn add_doc(&mut self, name: &'static str, body: &str, hidden: bool, projects: Vec<ProjectId>) {
        let op = Op::DocAdd(DocAdd {
            title: if hidden {
                format!("秘密の文書 {name} 共通語")
            } else {
                format!("見える文書 {name}")
            },
            summary: None,
            body: body.into(),
            state: Some(DocState::Current),
            projects,
            ai: Some(if hidden { codex_no() } else { everyone() }),
            external: None,
            derived_from: vec![],
        });
        self.make(name, U, hidden, op);
    }

    fn revise(&mut self, name: &str, body: Option<&str>, replaced_by: Option<DocId>, hidden: bool) {
        let op = Op::DocRevise(DocRevise {
            doc: DocId(self.obj(name).id),
            expect: Some(self.rev(name)),
            title: None,
            body: body.map(Into::into),
            summary: None,
            projects: None,
            state: None,
            replaced_by,
            note: None,
            derived_from: vec![],
        });
        self.act(U, hidden, op);
    }

    fn link(&mut self, from: &str, to: &str, hidden: bool) {
        let op = Op::LinkAdd(LinkStep {
            from: self.obj(from),
            expect: None,
            to: Ref::parse(to).unwrap(),
            role: LinkRole::Related,
        });
        self.act(U, hidden, op);
    }

    fn draft(
        &self,
        title: &str,
        kind: QuestionKind,
        to: usize,
        targets: Vec<Ref>,
        links: Vec<Node>,
        hidden: bool,
    ) -> QuestionDraft {
        QuestionDraft {
            kind,
            to: Some(self.actor(to)),
            title: if hidden {
                format!("秘密の問い {title} 共通語")
            } else {
                format!("見える問い {title}")
            },
            summary: None,
            text: "どうするか".into(),
            options: vec![],
            recommended: None,
            recommended_reason: None,
            targets,
            links,
            person_only: false,
            requester: Some(self.actor(L)),
            ai: Some(if hidden { codex_no() } else { everyone() }),
            external: None,
            derived_from: vec![],
            conclusion: None,
        }
    }

    fn ask(&mut self, name: &'static str, hidden: bool, draft: QuestionDraft) {
        let op = Op::QuestionAsk(QuestionAsk {
            group_title: None,
            questions: vec![draft],
        });
        self.make(name, L, hidden, op);
    }

    fn conclude(&mut self, name: &str, hidden: bool) {
        let op = Op::QuestionConclude(QuestionConclude {
            items: vec![ConcludeItem {
                question: QuestionId(self.obj(name).id),
                expect: Some(self.rev(name)),
                answer: ConclusionInput {
                    text: Some("答え 共通語".into()),
                    ..ConclusionInput::default()
                },
                for_old_target: false,
            }],
        });
        self.act(U, hidden, op);
    }

    fn cancel(&mut self, name: &str, hidden: bool) {
        let op = Op::TaskCancel(TaskCancel {
            task: self.task(name),
            expect: None,
            reason: "理由".into(),
            keep: vec![],
            end_runs: true,
        });
        self.act(U, hidden, op);
    }

    fn turn(&self, name: &str) -> QuestionTurn {
        QuestionTurn {
            question: QuestionId(self.obj(name).id),
            expect: None,
            reason: "理由".into(),
        }
    }

    /// 並びの途中に入る、送れないもの
    fn middle(&mut self) {
        let (p, g) = (ProjectId(self.obj("P").id), self.goal("G"));
        let base = |own: &Self, assignee: usize| TaskAdd {
            assignee: Some(own.actor(assignee)),
            goals: vec![g],
            projects: vec![p],
            fields: TaskFields {
                scope: Some("秘密語 共通語".into()),
                inputs: Some(vec![own.at("N", 2)]),
                ..TaskFields::default()
            },
            ..TaskAdd::default()
        };
        if self.has("mid_L") {
            let own = base(self, L);
            self.add_task("X1", own, true);
        }
        if [
            "mid_ready",
            "mid_run",
            "mid_review",
            "mid_done",
            "mid_cancel",
        ]
        .iter()
        .any(|own| self.has(own))
        {
            let own = base(self, K);
            self.add_task("X1", own, true);
        }
        if ["mid_run", "mid_review", "mid_done"]
            .iter()
            .any(|own| self.has(own))
        {
            self.take("X1", K, true);
            self.start("X1", K, true);
        }
        if self.has("mid_review") || self.has("mid_done") {
            self.report("XR", "X1", K, Ending::Succeeded, true);
        }
        if self.has("mid_done") {
            self.accept("X1", "XR", true);
        }
        if self.has("mid_cancel") {
            self.cancel("X1", true);
        }
        if self.has("mid_low") {
            // 送れない目標と、読める子の目標の下、読めないTaskの下
            for (name, goal) in [("X2", "HG"), ("X3", "Gs")] {
                let own = TaskAdd {
                    goals: vec![self.goal(goal)],
                    assignee: Some(self.actor(D)),
                    ..TaskAdd::default()
                };
                self.add_task(name, own, true);
            }
        }
        if self.has("mid_docs") {
            self.source = Some(format!("{THREAD}#turn=13"));
            self.add_doc("X4", "# 見出し\n秘密語 共通語\n", true, vec![p]);
            let n = self.text("N");
            let a = self.text("A");
            for to in [
                format!("{n}@2#line=4"),
                format!("{n}@1#line=1-2"),
                format!("{a}@2#t=505-510"),
                GIT.into(),
                "git:abcdef0@abcdef1".into(),
            ] {
                self.link("X4", &to, true);
            }
            self.add_doc("X5", "古い", true, vec![]);
            let next = DocId(self.obj("N").id);
            self.revise("X5", None, Some(next), true);
            let targets = vec![self.at("N", 2), self.at("A", 2)];
            let draft = self.draft(
                "X6",
                QuestionKind::Decide,
                K,
                targets,
                vec![Node::Task(self.task("T3")), Node::Goal(g)],
                true,
            );
            self.ask("X6", true, draft);
            let op = Op::ArtifactAdd(ArtifactAdd {
                title: "秘密の成果物".into(),
                summary: None,
                kind: "図".into(),
                content: ArtifactContent {
                    place: Some("x".into()),
                    made_from: Some(vec![self.at("A", 1)]),
                    ..ArtifactContent::default()
                },
                ai: Some(codex_no()),
                external: None,
                derived_from: vec![],
            });
            self.make("X7", U, true, op);
        }
        if self.has("mid_upper") {
            self.add_goal("X8", vec![("条件", vec![g])], true, vec![p]);
        }
        if self.has("mid_proxy") {
            self.judge = Some(U);
            self.source = Some(format!("{THREAD}#turn=20"));
            let add = TaskAdd {
                title: "秘密の代理".into(),
                requester: Some(self.actor(U)),
                ai: Some(codex_no()),
                ..TaskAdd::default()
            };
            self.make("X9", K, true, Op::TaskAdd(add));
        }
        if self.has("mid_child") {
            let own = TaskAdd {
                parent: Some(self.task("Tp")),
                assignee: Some(self.actor(D)),
                ..TaskAdd::default()
            };
            self.add_task("Xc", own, true);
        }
        if self.has("mid_subproject") {
            let op = Op::ProjectAdd(ProjectAdd {
                title: "秘密の下のProject".into(),
                parent: Some(p),
                ai: Some(codex_no()),
                ..ProjectAdd::default()
            });
            self.make("Xp", U, true, op);
        }
        if self.has("fix") {
            // 読める作業に付いた、受入待ちでない、送れない報告
            self.hidden_report("HF", None);
        }
    }

    /// 作業 T2 への、送れない報告。`old` があれば、その訂正
    fn hidden_report(&mut self, name: &'static str, old: Option<&str>) {
        let op = Op::RunReport(RunReport {
            on: Reported::Task(self.task("T2"), None),
            expect: None,
            result: Ending::Failed,
            summary: "秘密の要点".into(),
            body: "秘密の本文 共通語".into(),
            checked: None,
            unchecked: None,
            checks: Vec::new(),
            artifacts: vec![],
            corrects: old.map(|old| ReportId(self.obj(old).id)),
            executor: None,
            ai: Some(codex_no()),
            external: None,
            derived_from: vec![],
        });
        let done = self.act(K, old.is_some(), op);
        let mut made = done.items.iter().filter(|own| own.made);
        let made = made.find(|own| own.obj.kind == Kind::Report);
        self.names.insert(name, made.unwrap().obj);
    }

    /// 前からある、送れないものの変化
    fn late(&mut self) {
        if self.has("late_child") {
            let own = TaskAdd {
                parent: Some(self.task("T5")),
                assignee: Some(self.actor(D)),
                ..TaskAdd::default()
            };
            self.add_task("Xl", own, true);
        }
        if self.has("fixed") {
            self.hidden_report("HF2", Some("HF"));
        }
        if self.has("ht_done") {
            self.report("HTr", "HT", K, Ending::Succeeded, true);
            self.accept("HT", "HTr", true);
        }
        if self.has("ht_review") {
            self.report("HTr", "HT", K, Ending::Succeeded, true);
        }
        if self.has("ht_cancel") {
            self.cancel("HT", true);
        }
        if self.has("hq_done") {
            self.conclude("HQ", true);
        }
        if self.has("hq_withdraw") {
            let op = Op::QuestionWithdraw(self.turn("HQ"));
            self.act(L, true, op);
        }
        if self.has("hq_defer") {
            let op = Op::QuestionDefer(QuestionDefer {
                question: QuestionId(self.obj("HQ").id),
                expect: None,
                condition: "後で".into(),
                reason: None,
            });
            self.act(U, true, op);
        }
        if self.has("hg_end") {
            let op = Op::GoalAbandon(GoalTurn {
                goal: self.goal("HG"),
                expect: None,
                reason: "理由".into(),
            });
            self.act(U, true, op);
        }
        if self.has("hr_fallen") {
            let op = Op::TaskCorrect(TaskCorrect {
                task: self.task("HT2"),
                expect: None,
                reason: "理由".into(),
            });
            self.act(U, true, op);
        }
        if self.has("hn_new") {
            self.revise("HN", Some("次の本文"), None, true);
        }
        if self.has("g2_task") {
            // 読めるTaskのない目標に、送れないTaskを結ぶ
            let own = TaskAdd {
                goals: vec![self.goal("G2")],
                assignee: Some(self.actor(D)),
                ..TaskAdd::default()
            };
            self.add_task("Xg", own, true);
        }
        if self.has("qb_done") {
            self.conclude("Qb", true);
        }
    }

    fn build(flags: &[&'static str]) -> Self {
        let mut own = Self::new(flags);
        let step = |own: &mut Self| own.minute += 1;
        let project = |title: &str, hidden: bool| {
            Op::ProjectAdd(ProjectAdd {
                title: title.into(),
                ai: Some(if hidden { codex_no() } else { everyone() }),
                ..ProjectAdd::default()
            })
        };
        own.make("P", U, false, project("見えるProject", false));
        step(&mut own);
        own.make("HP", U, false, project("秘密のProject", true));
        // 後の操作の発端を、送れないProjectか、ない対象にする
        if own.has("source_withheld") {
            own.origin = Some(own.text("HP"));
        }
        if own.has("source_missing") {
            own.origin = Some(format!("wmh:project/{MISSING}"));
        }
        let p = ProjectId(own.obj("P").id);
        step(&mut own);
        own.add_doc("N", "一\n二\n三\n四\n五\n六\n", false, vec![p]);
        step(&mut own);
        own.revise("N", Some("一\n二\n参 共通語\n四\n五\n六\n"), None, false);
        step(&mut own);
        let add = Op::ArtifactAdd(ArtifactAdd {
            title: "見える成果物".into(),
            summary: None,
            kind: "映像".into(),
            content: ArtifactContent {
                place: Some("a".into()),
                ..ArtifactContent::default()
            },
            ai: Some(everyone()),
            external: None,
            derived_from: vec![],
        });
        let a = ArtifactId(own.make("A", U, false, add).id);
        step(&mut own);
        own.act(
            U,
            false,
            Op::ArtifactVersion(ArtifactVersionAdd {
                artifact: a,
                expect: None,
                content: ArtifactContent {
                    place: Some("b".into()),
                    ..ArtifactContent::default()
                },
            }),
        );
        step(&mut own);
        own.add_goal("Gs", vec![("子の条件", vec![])], false, vec![p]);
        own.add_goal("HG", vec![("秘密の条件", vec![])], true, vec![]);
        step(&mut own);
        let (gs, hg) = (own.goal("Gs"), own.goal("HG"));
        own.add_goal(
            "G",
            vec![("一", vec![gs]), ("二", vec![hg]), ("三", vec![])],
            false,
            vec![p],
        );
        own.add_goal("G4", vec![("一", vec![])], false, vec![]);
        let g = own.goal("G");
        step(&mut own);
        let task = |own: &Self, who: usize| TaskAdd {
            assignee: Some(own.actor(who)),
            ..TaskAdd::default()
        };
        let add = task(&own, K);
        own.add_task("HT", add, true);
        own.take("HT", K, true);
        step(&mut own);
        let draft = own.draft("HQ", QuestionKind::Decide, U, vec![], vec![], true);
        own.ask("HQ", true, draft);
        step(&mut own);
        let (ht, hq) = (own.task("HT"), QuestionId(own.obj("HQ").id));
        let depend = |task| {
            Op::TaskDepend(TaskDepend {
                task,
                expect: None,
                on: ht,
                kind: DependKind::Done,
                remove: false,
                reason: None,
            })
        };
        let wait = |task, blocks| {
            Op::TaskWait(TaskWait {
                task,
                expect: None,
                step: WaitStep::Add {
                    kind: WaitKind::Question,
                    on: Some(hq),
                    text: Some("控え".into()),
                    blocks,
                },
            })
        };
        // 引き受け前で、送れない先のTaskを待つ
        let add = TaskAdd {
            goals: vec![g],
            projects: vec![p],
            ..task(&own, K)
        };
        let t1 = own.add_task("T1", add, false);
        own.act(U, false, depend(t1));
        step(&mut own);
        // 作業中で、送れない問いを、始めるのは止めずに待つ
        let add = TaskAdd {
            projects: vec![p],
            ..task(&own, K)
        };
        let t2 = own.add_task("T2", add, false);
        own.take("T2", K, false);
        own.act(U, false, wait(t2, false));
        step(&mut own);
        let add = TaskAdd {
            goals: vec![g],
            ..task(&own, D)
        };
        let tp = own.add_task("Tp", add, false);
        own.take("Tp", D, false);
        step(&mut own);
        let add = TaskAdd {
            parent: Some(tp),
            projects: vec![p],
            ..task(&own, K)
        };
        let t3 = own.add_task("T3", add, false);
        own.take("T3", K, false);
        step(&mut own);
        own.middle();
        step(&mut own);
        let add = TaskAdd {
            goals: vec![gs, own.goal("G4")],
            projects: vec![p],
            ..task(&own, K)
        };
        own.add_task("T4", add, false);
        own.take("T4", K, false);
        step(&mut own);
        own.report("R4", "T4", K, Ending::Succeeded, false);
        step(&mut own);
        own.accept("T4", "R4", false);
        step(&mut own);
        let add = TaskAdd {
            projects: vec![p],
            ..task(&own, K)
        };
        own.add_task("T5", add, false);
        own.take("T5", K, false);
        own.report("R5", "T5", K, Ending::Succeeded, false);
        step(&mut own);
        let targets = vec![own.at("N", 1)];
        let draft = own.draft(
            "Q1",
            QuestionKind::Decide,
            U,
            targets,
            vec![Node::Task(t3), Node::Goal(g)],
            false,
        );
        own.ask("Q1", false, draft);
        step(&mut own);
        // 送れない問いと一つの組にした問い
        let questions = vec![
            own.draft("Qa", QuestionKind::Decide, U, vec![], vec![], false),
            own.draft("Qb", QuestionKind::Decide, U, vec![], vec![], true),
        ];
        let done = own.act(
            L,
            false,
            Op::QuestionAsk(QuestionAsk {
                group_title: Some("組の題 共通語".into()),
                questions,
            }),
        );
        let made: Vec<Obj> = done
            .items
            .iter()
            .filter(|own| own.made)
            .map(|own| own.obj)
            .collect();
        own.names.insert("Qa", made[0]);
        own.names.insert("Qb", made[1]);
        step(&mut own);
        own.add_doc("N3", "三つ目 共通語", false, vec![]);
        let (n, art) = (own.text("N"), own.text("A"));
        for to in [
            format!("{n}@2#line=4-5"),
            format!("{n}@1#line=3"),
            format!("{art}@2#t=500-520"),
            GIT.into(),
        ] {
            own.link("N3", &to, false);
        }
        step(&mut own);
        let add = TaskAdd {
            projects: vec![p],
            ..task(&own, K)
        };
        own.add_task("T7", add, false);
        own.cancel("T7", false);
        step(&mut own);
        // 引き受け前で、送れない問いを待つ
        let t8 = own.add_task("T8", task(&own, K), false);
        own.act(U, false, wait(t8, true));
        step(&mut own);
        // 送れない根拠のある目標
        own.add_doc("HN", "秘密の根拠", true, vec![]);
        let add = task(&own, K);
        own.add_task("HT2", add, true);
        own.take("HT2", K, true);
        own.report("HR", "HT2", K, Ending::Succeeded, true);
        own.accept("HT2", "HR", true);
        step(&mut own);
        own.add_goal("G3", vec![("一", vec![])], false, vec![]);
        let evidence = vec![Ref::Wmh(own.obj("HR"), None, None), own.at("N", 2)];
        own.assess("G3", 0, evidence, false);
        step(&mut own);
        own.add_goal("G2", vec![("一", vec![])], false, vec![]);
        let evidence = vec![own.at("HN", 1), own.at("N", 2)];
        own.assess("G2", 0, evidence, false);
        step(&mut own);
        if own.has("texts") {
            own.words();
        }
        if own.has("limits") {
            // 読めるが、gemini には送れないものを混ぜる
            let deny = (Provider::parse("gemini").unwrap(), Permission::Deny);
            let ai = Ai::new(Permission::Allow, [deny].into_iter().collect());
            let targets = ["T5", "N3", "Q1"].map(|name| (own.obj(name), None)).into();
            let op = Op::Visibility(Visibility {
                targets,
                ai: Some(ai),
                external: None,
                linked: Some(false),
                reason: None,
            });
            own.act(U, false, op);
        }
        step(&mut own);
        own.late();
        own
    }

    /// 読めるものに付いた、送れない文章。`alt` では、中身だけが違う
    fn words(&mut self) {
        let alt = self.has("alt");
        let word = if alt {
            "別の言葉 ほかの長い文章"
        } else {
            "秘密語 共通語"
        };
        let path = if alt {
            "git:abcdef0@abcdef1:docs/zz.md#line=9"
        } else {
            "git:abcdef0@abcdef1:docs/a.md#line=3"
        };
        let secret = || Conversation::Value(codex_no());
        for (name, kind) in [("Q1", AnswerKind::Counter), ("Qa", AnswerKind::Answer)] {
            self.talk = secret();
            let op = Op::QuestionAnswer(QuestionAnswer {
                question: QuestionId(self.obj(name).id),
                expect: None,
                kind,
                text: word.into(),
                evidence: vec![Ref::parse(path).unwrap()],
            });
            self.act(K, false, op);
        }
        self.talk = secret();
        let wait = Op::TaskWait(TaskWait {
            task: self.task("T3"),
            expect: None,
            step: WaitStep::Add {
                kind: WaitKind::External,
                on: None,
                text: Some(word.into()),
                blocks: true,
            },
        });
        self.act(K, false, wait);
        self.judge = Some(U);
        self.source = Some(format!("{THREAD}#turn=30"));
        self.talk = secret();
        let link = Op::LinkAdd(LinkStep {
            from: self.obj("N"),
            expect: None,
            to: Ref::parse(path).unwrap(),
            role: LinkRole::Related,
        });
        self.act(K, false, link);
        self.judge = Some(U);
        self.source = Some(format!("memo:{word}"));
        self.talk = secret();
        let text = Some(word.to_string());
        let conclude = Op::QuestionConclude(QuestionConclude {
            items: vec![ConcludeItem {
                question: QuestionId(self.obj("Qa").id),
                expect: Some(self.rev("Qa")),
                answer: ConclusionInput {
                    text,
                    ..ConclusionInput::default()
                },
                for_old_target: false,
            }],
        });
        self.act(K, false, conclude);
    }

    /// `op` を、`ai:codex` として呼ぶ。`limits` では、呼ぶたびに新しい、会話の値のファイルを渡す
    fn see(&self, op: &str, args: &[&str]) -> Value {
        static FILES: AtomicUsize = AtomicUsize::new(0);
        let (caller, args) = (self.place.with(&[]), &[args, &CODEX].concat());
        if !self.has("limits") {
            return caller.call(op, args, None);
        }
        let name = format!("ai-{}.jsonl", FILES.fetch_add(1, Ordering::Relaxed));
        let first = "{\"ai\":{\"all\":\"allow\"}}\n";
        std::fs::write(self.place.dir.join(&name), first).unwrap();
        caller
            .set("WMH_AI", &format!("@{name}"))
            .call(op, args, None)
    }

    fn see_all(&self, calls: &[Call]) -> Vec<Value> {
        many(calls, |(op, args)| {
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            let mut own = self.see(op, &args);
            own["text"] = self.told(op, &args).into();
            own
        })
    }

    /// 人向けの文にだけ、次に打つものを足す操作の、文。件数の行を除く。`brief` は、読む人ごとに違うので、人を
    /// 替えて読む
    fn told(&self, op: &str, args: &[&str]) -> Vec<String> {
        let people = match op {
            _ if self.has("limits") => vec![],
            "brief" => [U, L, K].map(|at| vec!["--as".into(), self.who(at)]).into(),
            "next" | "inbox" => vec![vec![]],
            _ => vec![],
        };
        let told = people.iter().map(|more: &Vec<String>| {
            let more = more.iter().map(String::as_str);
            let args: Vec<&str> = [op]
                .into_iter()
                .chain(args.iter().copied())
                .chain(more)
                .chain(CODEX)
                .collect();
            let own = self.place.with(&[]).run(&args, None);
            let own = own.stdout + &own.stderr;
            let lines = own
                .lines()
                .filter(|own| !own.contains("送れずに省いた件数"));
            lines.collect::<Vec<_>>().join("\n")
        });
        told.collect()
    }

    fn count(&self, op: &str, args: &[&str]) -> Value {
        self.see(op, args)["more"]["withheld"].clone()
    }

    fn who(&self, at: usize) -> String {
        Obj::from(self.actor(at)).to_string()
    }
}

const SEEN: [&str; 21] = [
    "P", "N", "A", "Gs", "G", "G4", "T1", "T2", "Tp", "T3", "T4", "R4", "T5", "R5", "Q1", "Qa",
    "N3", "T7", "T8", "G3", "G2",
];

type Call = (&'static str, Vec<String>);

/// 読めるものだけを知っている相手が、できる呼び方
fn calls(own: &Twin) -> Vec<Call> {
    let mut all: Vec<Call> = Vec::new();
    let actors: Vec<String> = [U, D, L, K]
        .iter()
        .map(|at| Obj::from(own.actor(*at)).to_string())
        .collect();
    let mut add = |op: &'static str, args: &[&str]| {
        all.push((op, args.iter().map(|own| String::from(*own)).collect()))
    };
    let states: [(&str, &[&str]); 9] = [
        (
            "task",
            &[
                "draft",
                "ready",
                "in_progress",
                "in_review",
                "done",
                "cancelled",
                "ready,in_progress",
            ],
        ),
        ("goal", &["candidate", "active", "achieved", "abandoned"]),
        ("question", &["open", "deferred", "resolved", "withdrawn"]),
        ("run", &["running", "succeeded", "failed"]),
        ("report", &["pending", "accepted", "returned", "recorded"]),
        ("artifact", &["available", "lost"]),
        ("doc", &["current", "replaced", "draft"]),
        ("project", &["active"]),
        ("actor", &["active"]),
    ];
    let (p, g, gs, g4) = (own.text("P"), own.text("G"), own.text("Gs"), own.text("G4"));
    for (kind, states) in states {
        for limit in ["1", "2", "3", "200"] {
            add("list", &[kind, "--limit", limit]);
        }
        add("list", &[kind, "--show-restricted"]);
        for state in states {
            add("list", &[kind, "--state", state]);
            add("list", &[kind, "--state", state, "--limit", "1"]);
        }
        for name in SEEN {
            let obj = own.obj(name);
            if obj.kind.name() == kind {
                let id = obj.id.to_string();
                add("list", &[kind, "--after", &id]);
                add("list", &[kind, "--after", &id, "--limit", "1"]);
            }
        }
        if ["goal", "question", "task", "artifact", "doc"].contains(&kind) {
            add("list", &[kind, "--project", &p]);
            add("list", &[kind, "--project", &p, "--limit", "1"]);
        }
    }
    for who in &actors {
        for kind in ["task", "goal"] {
            add("list", &[kind, "--assignee", who]);
            add("list", &[kind, "--assignee", who, "--project", &p]);
        }
        for state in ["ready", "in_progress", "in_review", "done"] {
            add("list", &["task", "--assignee", who, "--state", state]);
        }
        add("next", &["--as", who]);
        add("inbox", &["--as", who]);
    }
    for goal in [&g, &gs, &g4] {
        for depth in ["direct", "children", "subgoals"] {
            add("list", &["task", "--goal", goal, "--depth", depth]);
            add(
                "list",
                &["task", "--goal", goal, "--depth", depth, "--limit", "1"],
            );
            for name in ["T1", "Tp", "T3", "T4"] {
                let id = own.obj(name).id.to_string();
                add(
                    "list",
                    &["task", "--goal", goal, "--depth", depth, "--after", &id],
                );
            }
        }
    }
    for word in [
        "共通語",
        "秘密語",
        "秘密",
        "見える",
        "本文 共通語",
        "組の題",
        "条件",
    ] {
        for kind in [
            "decision",
            "report",
            "doc",
            "goal",
            "task",
            "question",
            "decision,report,doc,goal,task,question",
        ] {
            add("find", &[word, "--kind", kind]);
            add("find", &[word, "--kind", kind, "--all", "--limit", "1"]);
        }
    }
    for name in ["N3", "T4", "R4", "G"] {
        let id = own.obj(name).id.to_string();
        add(
            "find",
            &[
                "共通語",
                "--kind",
                "doc,report,task,goal",
                "--after",
                &id,
                "--limit",
                "1",
            ],
        );
    }
    let (n, a) = (own.text("N"), own.text("A"));
    let mut spots: Vec<String> = ["", "@1", "@2"]
        .iter()
        .map(|own| format!("{n}{own}"))
        .collect();
    for line in ["1", "2", "3", "4", "5", "6", "1-2", "4-6", "3-9"] {
        spots.push(format!("{n}@2#line={line}"));
        spots.push(format!("{n}@1#line={line}"));
    }
    spots.push(format!("{n}@2#sec=見出し"));
    for time in ["499", "505", "507", "515", "530"] {
        spots.push(format!("{a}@2#t={time}"));
    }
    spots.extend([a.clone(), format!("{a}@1")]);
    spots.extend(
        [
            GIT,
            "git:abcdef0@abcdef1",
            "git:abcdef0@abcdef1:docs/b.md",
            "git:abcdef0@abcdef1:docs/a.md#line=3",
            THREAD,
        ]
        .map(String::from),
    );
    spots.extend([format!("{THREAD}#turn=13"), format!("{THREAD}#turn=14")]);
    spots.extend(["G", "Gs", "T1", "T3", "T4", "R4", "Q1"].map(|name| own.text(name)));
    for to in &spots {
        add("links", &[to]);
        add("links", &[to, "--limit", "1"]);
        if to.contains('@') && to.starts_with("wmh:") {
            add("links", &[to, "--same-version"]);
        }
    }
    let id = own.obj("N3").id.to_string();
    for place in [id.clone(), format!("{id}:2")] {
        add("links", &[&n, "--after", &place]);
        add(
            "links",
            &[&format!("{n}@2"), "--after", &place, "--limit", "1"],
        );
    }
    for name in [
        "G", "Gs", "G2", "G3", "G4", "T1", "T2", "Tp", "T3", "T4", "T5", "T7", "T8",
    ] {
        let on = own.text(name);
        add("brief", &[&on]);
        add("brief", &[&format!("{on}@1"), "--as", &actors[K]]);
        add("diff", &[&format!("{on}@1"), &format!("{on}@1")]);
    }
    for name in SEEN {
        add("show", &[&own.text(name)]);
        add("resolve", &[&own.text(name)]);
    }
    for run in own.runs() {
        add("show", &[&run]);
    }
    for on in [&n, &a] {
        add("diff", &[&format!("{on}@1"), &format!("{on}@2")]);
    }
    for list in ["actor list", "project list"] {
        add(list, &[]);
        add(list, &["--limit", "1"]);
    }
    all
}

fn many<T: Sync, R: Send>(all: &[T], work: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let (next, out) = (AtomicUsize::new(0), Mutex::new(Vec::new()));
    std::thread::scope(|scope| {
        for _ in 0..10 {
            scope.spawn(|| {
                loop {
                    let at = next.fetch_add(1, Ordering::Relaxed);
                    let Some(own) = all.get(at) else { return };
                    let got = work(own);
                    out.lock().unwrap().push((at, got));
                }
            });
        }
    });
    let mut out = out.into_inner().unwrap();
    out.sort_by_key(|own| own.0);
    out.into_iter().map(|own| own.1).collect()
}

/// 二つの返事の、違う所
fn differ(at: &str, one: &Value, two: &Value, out: &mut BTreeSet<String>) {
    match (one, two) {
        (Value::Object(one), Value::Object(two)) => {
            for key in one.keys().chain(two.keys()).collect::<BTreeSet<_>>() {
                let none = Value::Null;
                differ(
                    &format!("{at}.{key}"),
                    one.get(key).unwrap_or(&none),
                    two.get(key).unwrap_or(&none),
                    out,
                );
            }
        }
        (Value::Array(a), Value::Array(b)) if a.len() == b.len() => {
            for (no, (one, two)) in a.iter().zip(b).enumerate() {
                differ(&format!("{at}[{no}]"), one, two, out);
            }
        }
        _ if one == two => {}
        _ => _ = out.insert(format!("{at}: {} -> {}", cut(one), cut(two))),
    }
}

fn cut(own: &Value) -> String {
    let text = own.to_string();
    text.chars().take(160).collect()
}

/// 送れないものの違い。`docs/detail.md` の7章に、分かってしまうと書いたものは含まない
const VARIANTS: [&[&str]; 20] = [
    &["mid_ready"],
    &["mid_L"],
    &["mid_run"],
    &["mid_review"],
    &["mid_done"],
    &["mid_cancel"],
    &["mid_low"],
    &["mid_docs"],
    &["mid_upper"],
    &["mid_proxy"],
    &["ht_done"],
    &["ht_review"],
    &["ht_cancel"],
    &["hq_done"],
    &["hq_withdraw"],
    &["hq_defer"],
    &["hg_end"],
    &["hn_new"],
    &["qb_done"],
    &["g2_task"],
];

/// 読めるものの更新番号が進む違い。結んだのは、送れないものの側。`docs/detail.md` の7章に書いたとおり、番号のほかは
/// 変わらない
const LINKED: [&[&str]; 3] = [&["mid_child"], &["late_child"], &["mid_subproject"]];

/// ふだんの試験で呼ぶ、代表の呼び方
fn few(own_twin: &Twin) -> Vec<Call> {
    let own = own_twin;
    let [u, l, k] = [U, L, K].map(|at| own.who(at));
    let [p, g, n, a] = ["P", "G", "N", "A"].map(|name| own.text(name));
    let id = own.obj("T3").id.to_string();
    let (line, time) = (format!("{n}@2#line=4"), format!("{a}@2#t=507"));
    let (turn, all) = (
        format!("{THREAD}#turn=13"),
        "decision,report,doc,goal,task,question",
    );
    let briefs = ["G", "G2", "G3", "T1", "T2", "Tp", "T3", "T5", "T8"].map(|name| own.text(name));
    let (old, new) = (format!("{g}@1"), format!("{n}@2"));
    let mut calls: Vec<(&'static str, Vec<&str>)> = vec![
        ("list", vec!["task"]),
        ("list", vec!["task", "--after", &id, "--limit", "2"]),
        (
            "list",
            vec!["task", "--state", "ready,in_progress", "--assignee", &k],
        ),
        ("list", vec!["task", "--goal", &g, "--depth", "subgoals"]),
        ("list", vec!["doc", "--project", &p]),
        ("list", vec!["question"]),
        ("list", vec!["goal", "--limit", "1"]),
        ("list", vec!["report"]),
        ("find", vec!["共通語", "--kind", all, "--all"]),
        ("find", vec!["秘密語", "--kind", all, "--limit", "1"]),
        ("links", vec![&n]),
        ("links", vec![&line, "--limit", "1"]),
        ("links", vec![&time]),
        ("links", vec![GIT]),
        ("links", vec![&turn]),
        ("next", vec!["--as", &k]),
        ("next", vec!["--as", &l]),
        ("inbox", vec!["--as", &u]),
        ("inbox", vec!["--as", &l]),
        ("diff", vec![&old, &old]),
        ("links", vec![&new, "--same-version"]),
        ("project list", vec![]),
        ("actor list", vec![]),
        ("grant list", vec![]),
    ];
    calls.extend(briefs.iter().map(|on| ("brief", vec![on.as_str()])));
    let shown = [
        "P", "N", "A", "Gs", "G", "Tp", "T2", "T3", "T4", "T5", "R4", "Q1",
    ];
    let shown = shown.map(|name| own.text(name));
    calls.push(("show", shown.iter().map(String::as_str).collect()));
    let own =
        |(op, args): (&'static str, Vec<&str>)| (op, args.into_iter().map(String::from).collect());
    calls.into_iter().map(own).chain(tries(own_twin)).collect()
}

/// 試すだけの変更。通るか、断られるときの文、返す対象、知らせが、送れないものに依らないかを見る
fn tries(own: &Twin) -> Vec<Call> {
    let [l, k] = [L, K].map(|at| own.who(at));
    let next = own.text("N3");
    let ways: [(&'static str, &str, &[&str]); 18] = [
        ("task cancel", "Tp", &["--reason", "理由"]),
        ("task cancel", "T3", &["--reason", "理由"]),
        ("task cancel", "T5", &["--reason", "理由"]),
        ("task edit", "T3", &["--title", "別の題"]),
        ("task edit", "Tp", &["--assignee", &k]),
        ("task reopen", "T7", &["--reason", "理由"]),
        ("task correct", "T4", &["--reason", "理由"]),
        ("goal abandon", "G", &["--reason", "理由"]),
        ("goal abandon", "Gs", &["--reason", "理由"]),
        ("goal edit", "Gs", &["--title", "別の題"]),
        ("goal edit", "G", &["--assignee", &k]),
        ("doc revise", "N", &["--replaced-by", &next]),
        ("doc revise", "N", &["--body", "次の本文"]),
        ("project edit", "P", &["--state", "retired"]),
        ("question withdraw", "Q1", &["--reason", "理由"]),
        ("question defer", "Q1", &["--condition", "後で"]),
        ("grant give", "Tp", &["--right", "plan", "--to", &l]),
        ("task take", "T1", &[]),
    ];
    let me = own.who(U);
    let ways = ways.into_iter().map(|(op, on, more)| {
        let mut args = vec![own.text(on)];
        args.extend(more.iter().map(|own| String::from(*own)));
        // 更新番号を渡すのは、送れないものが結ばれても番号の変わらない対象だけにする
        if op == "doc revise" {
            args.extend(["--expect".into(), own.rev(on).0.to_string()]);
        }
        args.extend(["--dry-run".into(), "--as".into(), me.clone()]);
        (op, args)
    });
    ways.collect()
}

/// `variants` のどれでも、件数のほかの返事が、`base` と一字も違わず、送れないもののIDも出ない
fn compare(base: &[&'static str], variants: &[&[&'static str]], calls: fn(&Twin) -> Vec<Call>) {
    let first = Twin::build(base);
    let calls = calls(&first);
    let before = first.see_all(&calls);
    let next = AtomicUsize::new(0);
    // 世界を作るのは重いので、少しずつ並べて作り、呼ぶのも並べる
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                while let Some(own) = variants.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let twin = Twin::build(&[base, *own].concat());
                    let after = twin.see_all(&calls);
                    // 更新番号が進むと分かっている違いでは、番号のほかを比べる
                    let bumps = LINKED.contains(own) || *own == ["fixed"];
                    for (call, (one, two)) in calls.iter().zip(before.iter().zip(&after)) {
                        let out = match bumps {
                            true => differences(&unnumbered(one), &unnumbered(two)),
                            false => differences(one, two),
                        };
                        assert!(out.is_empty(), "{own:?} {call:?}: {out:?}");
                        twin.shows_no_secret(call, two);
                    }
                }
            });
        }
    });
}

/// 案内も比べていることを確かめる
#[test]
fn what_to_do_next_is_compared_too() {
    let own = Twin::build(&[]);
    let calls = few(&own);
    let all: Vec<Value> = own.see_all(&calls);
    let all = Value::from(all).to_string();
    for word in [
        "次に打てるもの:",
        "wmh task accept",
        "wmh task",
        "wmh run",
        "goal assess で評価",
    ] {
        assert!(all.contains(word), "{word}");
    }
}

/// 更新番号を除く。人向けの文の中の番号も除く
fn unnumbered(own: &Value) -> Value {
    match own {
        Value::Object(all) => {
            let all = all.iter().map(|(name, value)| match name.as_str() {
                "rev" => (name.clone(), Value::Null),
                _ => (name.clone(), unnumbered(value)),
            });
            all.collect()
        }
        Value::Array(all) => all.iter().map(unnumbered).collect(),
        Value::String(text) => {
            let (mut out, mut number) = (String::new(), false);
            for part in text.split_inclusive(['\n', ' ']) {
                let word = part.trim_end();
                match number && word.parse::<u64>().is_ok() {
                    true => out += &part.replace(word, "*"),
                    false => out += part,
                }
                number = matches!(word, "rev:" | "--expect");
            }
            out.into()
        }
        _ => own.clone(),
    }
}

/// 件数のほかの違い
fn differences(one: &Value, two: &Value) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    differ("", one, two, &mut out);
    // 試すだけの変更の、操作と作る権利のIDは、呼ぶたびに違う
    let apart = [".more.withheld:", ".op:", ".data.grant:"];
    out.retain(|own| !apart.iter().any(|name| own.starts_with(name)));
    out
}

impl Twin {
    /// 読めるTaskの、実行のすべて
    fn runs(&self) -> Vec<String> {
        let tasks = SEEN.iter().filter(|name| self.obj(name).kind == Kind::Task);
        let all = tasks.flat_map(|name| {
            let own = self.see("show", &[&self.text(name)])["data"]["items"][0].take();
            let runs = own["detail"]["runs"].as_array().unwrap().iter();
            runs.map(|own| own.as_str().unwrap().to_owned())
                .collect::<Vec<_>>()
        });
        all.collect()
    }

    fn shows_no_secret(&self, call: &Call, reply: &Value) {
        let text = reply.to_string();
        for (name, obj) in &self.names {
            let secret = !SEEN.contains(name);
            assert!(
                !secret || !text.contains(&obj.id.to_string()),
                "{name} {call:?}"
            );
        }
    }

    /// 任せて、任せた記録のIDを返す
    fn give(&mut self, on: &str, to: usize, hidden: bool) -> Ulid {
        self.minute += 1;
        let op = Op::GrantGive(GrantGive {
            on: Node::Task(self.task(on)),
            expect: None,
            power: Power::Right(Right::Plan),
            to: self.actor(to),
            may_delegate: false,
            on_behalf_of: None,
        });
        self.act(U, hidden, op).grant.unwrap()
    }
}

// ---- 分からないこと ----

/// WMH-17。送れないものが、ない、ある、状態が違う、結び方が違う、語を含む、並びの途中にある、のどれでも同じ
#[test]
fn wmh_17_replies_do_not_depend_on_what_is_withheld() {
    compare(&[], &VARIANTS, few);
}

/// 呼び方のすべて。会話の値のファイルがあって、制限のあるものが `restricted` に分かれるときも確かめる
#[test]
#[ignore = "数分かかる"]
fn wmh_17_no_reply_depends_on_what_is_withheld() {
    compare(&[], &VARIANTS, calls);
    compare(&["limits"], &VARIANTS, calls);
}

/// WMH-17。送れない先のTaskが終わっても、送れない問いに答えが出ても、待つ側を見ても分からない。どの操作でも、
/// 伏せたことは、いつも示す
#[test]
fn wmh_17_hidden_partners_are_hidden_whether_they_ended_or_not() {
    let calls = |own: &Twin| -> Vec<Call> {
        let mut all: Vec<Call> = vec![("next", vec!["--as".into(), own.who(K)])];
        for name in ["T1", "T2", "T8"] {
            all.extend(["brief", "show", "task check"].map(|op| (op, vec![own.text(name)])));
        }
        all
    };
    let ends: [&[&str]; 3] = [&["ht_done", "hq_done"], &["ht_cancel"], &["hq_withdraw"]];
    compare(&[], &ends, calls);
    for flags in [&[][..], &["ht_done", "hq_done"]] {
        let own = Twin::build(flags);
        for name in ["T1", "T2", "T8"] {
            let hidden = own.see("brief", &[&own.text(name)])["data"]["hidden"].clone();
            assert!(
                hidden.as_array().unwrap().contains(&json!("waits")),
                "{name}"
            );
        }
        let next = own.see("next", &["--as", &own.who(K)]);
        for task in next["data"]["tasks"].as_array().unwrap() {
            let waits = ["T1", "T2", "T8"].map(|name| own.text(name));
            let waits = waits
                .iter()
                .any(|own| task["ref"].as_str().unwrap().starts_with(own));
            let hidden = task["hidden"]
                .as_array()
                .is_some_and(|own| own.contains(&json!("reasons")));
            assert_eq!(waits, hidden, "{task}");
        }
    }
}

/// WMH-17。AIには、発端が送れない対象を指していても、指す対象がないときと、返事は一字も違わない
#[test]
fn wmh_17_a_withheld_source_looks_like_a_missing_one() {
    let told = ["source_missing", "source_withheld"].map(|flag| {
        let own = Twin::build(&[flag]);
        let mut calls = few(&own);
        let readable = ["N3", "T4", "T5", "R5", "Q1", "G3"].map(|name| own.text(name));
        for op in ["show", "history"] {
            calls.extend(readable.iter().map(|on| (op, vec![on.clone()])));
        }
        let replies = own.see_all(&calls);
        for (call, reply) in calls.iter().zip(&replies) {
            own.shows_no_secret(call, reply);
        }
        let now = own.see("changes", &[])["data"]["position"].take();
        let start = format!("{}:0", now.as_str().unwrap().split_once(':').unwrap().0);
        let changes = own.see("changes", &["--after", &start, "--limit", "200"]);
        (replies, changes["data"]["items"].clone())
    });
    let ((missing, changes), (withheld, others)) = (&told[0], &told[1]);
    assert_eq!(missing.len(), withheld.len());
    for (one, two) in missing.iter().zip(withheld) {
        let out = differences(one, two);
        assert!(out.is_empty(), "{out:?}");
    }
    let out = differences(changes, others);
    assert!(out.is_empty(), "{out:?}");
    // 伏せた所がなければ、比べたことにならない
    let hid = |own: &Value| own["source"].is_null() && own["hidden"] == json!(["source"]);
    assert!(others.as_array().unwrap().iter().any(hid));
    let events = withheld.last().unwrap()["data"]["events"]
        .as_array()
        .unwrap();
    assert!(events.iter().all(hid), "{events:?}");
}

/// WMH-17。読めるものに付いた、送れない文章の中身だけが違えば、どの返事も同じ
#[test]
fn wmh_17_words_that_cannot_be_sent_do_not_matter() {
    compare(&["texts"], &[&["alt"], &["mid_docs"]], few);
}

#[test]
#[ignore = "数分かかる"]
fn wmh_17_no_reply_depends_on_words_that_cannot_be_sent() {
    compare(&["texts"], &[&["alt"], &["mid_docs"], &["hq_done"]], calls);
}

/// WMH-17。送れないものの件数は、上限、続きの位置、箇所、版で変わらない
#[test]
fn wmh_17_counts_do_not_depend_on_pages_or_spots() {
    let mut own = Twin::build(&["mid_run", "mid_docs"]);
    let after = own.obj("T3").id.to_string();
    let all = |own: &Twin, op: &str, first: &[&str], after: &str| {
        let ways: [&[&str]; 4] = [
            &[],
            &["--limit", "1"],
            &["--after", after],
            &["--after", after, "--limit", "2"],
        ];
        let counts = ways.map(|more| own.count(op, &[first, more].concat()));
        assert!(
            counts.iter().all(|own| *own == counts[0]),
            "{op} {counts:?}"
        );
        counts[0].clone()
    };
    assert_ne!(all(&own, "list", &["task"], &after), json!(0));

    let n = own.text("N");
    let spots = [
        "",
        "@1",
        "@2",
        "@2#line=1",
        "@2#line=4",
        "@1#line=2",
        "@2#sec=x",
    ];
    let spots = spots.map(|spot| own.count("links", &[&format!("{n}{spot}")]));
    assert!(
        spots.iter().all(|own| *own == spots[0] && *own != json!(0)),
        "{spots:?}"
    );
    let git = [GIT, "git:abcdef0@abcdef1:docs/none.md"].map(|to| own.count("links", &[to]));
    assert_eq!(git[0], git[1]);

    // 任せた記録は、送れない対象のものを、読めるものの間に置く
    let first = own.give("T1", L, false);
    let hidden = own.give("HT", D, true);
    let last = own.give("T3", L, false);
    assert_eq!(all(&own, "grant list", &[], &first.to_string()), json!(1));
    let ids = |args: &[&str]| -> Vec<String> {
        let got = own.see("grant list", args)["data"]["grants"].take();
        let all = got.as_array().unwrap().iter();
        all.map(|own| own["id"].as_str().unwrap().into()).collect()
    };
    assert_eq!(ids(&[]), [first, last].map(|own| own.to_string()));
    assert_eq!(ids(&["--after", &first.to_string()]), [last.to_string()]);
    // 送れないものの位置は、ないものと同じに断る。時刻を当てるために、間の番号も渡せない
    let between = Ulid::from_bits(hidden.bits() - 1).to_string();
    let told = [hidden.to_string(), between, MISSING.into()].map(|after| {
        let got = own.see("grant list", &["--after", &after]);
        assert_eq!(got["error"]["code"], "invalid_input", "{after}: {got}");
        got["error"].clone()
    });
    assert!(told.iter().all(|own| *own == told[0]));
}

/// WMH-17。絞り込みを一つでも付けたら、件数を示さない。0件でも同じなので、あるかも分からない
#[test]
fn wmh_17_narrowed_counts_are_not_told() {
    let mut own = Twin::build(&["mid_run"]);
    own.give("HT", D, true);
    let [l, k] = [L, K].map(|at| own.who(at));
    let [p, g] = ["P", "G"].map(|name| own.text(name));
    let now = own.see("changes", &[])["data"]["position"].clone();
    let now = now.as_str().unwrap();
    let start = format!("{}:0", now.split_once(':').unwrap().0);
    let ways: [(&str, &[&str]); 12] = [
        ("changes", &["--type", "created"]),
        ("changes", &["--after", &start, "--type", "assignment"]),
        ("changes", &["--after", now, "--type", "answer"]),
        ("list", &["task", "--assignee", &k]),
        ("list", &["task", "--assignee", &l]),
        ("list", &["task", "--state", "in_progress"]),
        ("list", &["task", "--state", "draft"]),
        ("list", &["run", "--state", "running"]),
        ("list", &["task", "--project", &p]),
        ("list", &["task", "--goal", &g, "--depth", "children"]),
        ("grant list", &["--to", &own.who(D)]),
        ("grant list", &["--to", &k]),
    ];
    for (op, args) in ways {
        assert_eq!(own.count(op, args), Value::Null, "{op} {args:?}");
        let text = [&op.split(' ').collect::<Vec<_>>()[..], args].concat();
        let text = [&text[..], &CODEX].concat();
        let text = own.place.with(&[]).run(&text, None).stdout;
        assert!(!text.contains("送れずに省いた件数"), "{text}");
    }
    // 上限、続きの位置、分けずに返す指定は、絞り込みではない
    let id = own.obj("T3").id.to_string();
    let ways: [(&str, &[&str]); 6] = [
        ("list", &["task"]),
        ("list", &["task", "--limit", "1", "--after", &id]),
        ("list", &["task", "--show-restricted"]),
        ("list", &["run"]),
        ("grant list", &["--limit", "1"]),
        ("changes", &["--after", &start, "--limit", "200"]),
    ];
    for (op, args) in ways {
        assert!(own.count(op, args).as_u64().unwrap() > 0, "{op} {args:?}");
    }
}

/// WMH-17。読める文書を置き換えた文書を送れなければ、参照を伏せ、項目の名前を示す
#[test]
fn wmh_17_a_hidden_successor_is_not_named() {
    let mut own = Twin::build(&[]);
    own.add_doc("Xn", "次の本文", true, vec![]);
    let next = DocId(own.obj("Xn").id);
    own.revise("N3", None, Some(next), false);
    let on = own.text("N3");
    for (op, args) in [
        ("show", [on.as_str(), "--as"]),
        ("resolve", [&on, "--as"]),
        ("list", ["doc", "--as"]),
    ] {
        let got = own.see(op, &[&args[..], &[&own.who(K)]].concat());
        let mut items = got["data"]["items"].as_array().unwrap().iter();
        let item = items
            .find(|own| own["ref"].as_str().unwrap().starts_with(&on))
            .unwrap();
        assert_eq!(item["state"], "replaced");
        assert_eq!(
            (&item["replaced_by"], &item["hidden"]),
            (&Value::Null, &json!(["replaced_by"]))
        );
        assert!(!got.to_string().contains(&next.0.to_string()), "{op}");
    }
}

/// WMH-17。送れないもの、ないもの、別の種類のものを続きの位置に渡しても、同じに断る
#[test]
fn wmh_17_places_that_cannot_be_shown_are_unknown() {
    let own = Twin::build(&["mid_run", "mid_docs"]);
    let n = own.text("N");
    let ways: [(&str, &[&str]); 5] = [
        ("list", &["task"]),
        ("list", &["doc", "--limit", "1"]),
        ("find", &["共通語"]),
        ("links", &[&n]),
        ("project list", &[]),
    ];
    for (op, args) in ways {
        let ids = ["X1", "X4", "HQ", "HP"].map(|name| own.obj(name).id.to_string());
        let ids = ids.iter().map(String::as_str).chain([MISSING]);
        let told: BTreeSet<String> = ids
            .map(|id| own.see(op, &[args, &["--after", id]].concat())["error"].to_string())
            .collect();
        assert_eq!(told.len(), 1, "{op} {args:?} {told:?}");
        assert!(told.first().unwrap().contains("invalid_input"));
    }
}

/// WMH-17。件数を示さないときは、人向けの文にも出さない
#[test]
fn wmh_17_untold_counts_are_not_in_the_text() {
    let own = Twin::build(&["texts", "mid_docs"]);
    let text = |args: &[&str]| {
        let args = [args, &CODEX].concat();
        own.place.with(&[]).run(&args, None).stdout
    };
    assert_eq!(own.count("links", &["memo:秘密語 共通語"]), Value::Null);
    assert!(!text(&["links", "memo:秘密語 共通語"]).contains("送れずに省いた件数"));
    assert!(text(&["links", GIT]).contains("送れずに省いた件数"));
}

// ---- 分かってしまうこと（`docs/detail.md` の7章） ----

/// 送れないものが、読めるものに結ばれても、変わるのは更新番号だけ。更新日時、並び、続きの位置、印は変わらない
/// （WMH-17）。更新番号は、読んだ後に変わったことを `--expect` で気付けるように、進める
#[test]
fn wmh_17_what_is_tied_from_the_other_side_moves_only_the_number() {
    compare(&[], &LINKED, few);
    // 送れない報告が訂正されたか
    compare(&["fix"], &[&["fixed"]], few);
    let base = Twin::build(&["fix"]);
    for (own, name, by) in [
        (Twin::build(&["mid_child"]), "Tp", 1),
        (Twin::build(&["late_child"]), "T5", 1),
        (Twin::build(&["mid_subproject"]), "P", 1),
        (Twin::build(&["fix", "fixed"]), "T2", 1),
    ] {
        let see = |own: &Twin| own.see("show", &[&own.text(name)])["data"]["items"][0].take();
        let (one, two) = (see(&base), see(&own));
        let rev = |own: &Value| own["rev"].as_u64().unwrap();
        assert_eq!(rev(&two), rev(&one) + by, "{name}");
        assert_eq!(one["updated_at"], two["updated_at"], "{name}");
    }
}

/// 呼び方のすべて
#[test]
#[ignore = "数分かかる"]
fn wmh_17_no_reply_depends_on_what_is_tied_from_the_other_side() {
    compare(&[], &LINKED, calls);
    compare(&["fix"], &[&["fixed"]], calls);
}

/// 状態が合わないときの文。わけを示さずに、次にすることを示す
const WRONG_STATE: &str = "今の状態では、その操作ができない。\
    show で今の状態を確かめ、読んだ時から変わっていなければ、人に確かめてください";

/// WMH-17。送れない子だけが妨げなら、断り方は、状態が合わないときと少しも違わない。試すだけでも、同じ
#[test]
fn wmh_17_hidden_blockers_look_like_a_wrong_state() {
    let own = Twin::build(&["late_child", "mid_child"]);
    let me = own.who(U);
    let wrong = |on: &str| {
        json!({
            "code": "blocked", "message": WRONG_STATE, "refs": [on],
            "rule": "WMH-18",
        })
    };
    let refused = |own: &Twin, op: &str, args: &[&str]| {
        let mut error = own.see(op, &[args, &["--as", &me, "--dry-run"]].concat())["error"].take();
        let all = error.as_object_mut().unwrap();
        all.retain(|name, _| ["code", "message", "refs", "rule"].contains(&name.as_str()));
        error
    };
    let accept = |own: &Twin, task: &str, report: &str| {
        let (on, report) = (own.text(task), own.text(report));
        let rev = own.rev(task).0.to_string();
        let args = [&*on, "--report", &report, "--expect", &rev];
        refused(own, "task accept", &args)
    };
    let hidden = accept(&own, "T5", "R5");
    assert_eq!(hidden, wrong(&own.text("T5")));
    // 本当に状態が合わないとき
    assert_eq!(accept(&own, "T4", "R4"), wrong(&own.text("T4")));

    // 送れない子の実行だけが動いている
    let mut own = own;
    own.take("Xc", D, true);
    own.start("Xc", D, true);
    let tp = own.text("Tp");
    let cancel = refused(&own, "task cancel", &[&tp, "--reason", "理由"]);
    assert_eq!(cancel, wrong(&tp));

    // 送れないものを通ってだけ循環する。読めるものだけで循環すれば、そう示す
    let on = own.task("T8");
    let depend = Op::TaskDepend(TaskDepend {
        task: own.task("Xc"),
        expect: None,
        on,
        kind: DependKind::Done,
        remove: false,
        reason: None,
    });
    own.act(U, true, depend);
    let criterion = |own: &Twin, name: &str| {
        let goal = own.goal(name);
        let read = |view: &DbView| view.goal_definition(goal, Ver::new(1));
        own.world.store.read(read).unwrap().unwrap().criteria[0].0
    };
    let require = Op::GoalRequire(GoalRequire {
        goal: own.goal("HG"),
        expect: None,
        criterion: criterion(&own, "HG"),
        child: own.goal("G4"),
        remove: false,
    });
    own.act(U, true, require);
    for (name, parent) in [("Xp", "P"), ("P2", "Xp")] {
        let op = Op::ProjectAdd(ProjectAdd {
            title: format!("Project {name}"),
            parent: Some(ProjectId(own.obj(parent).id)),
            ai: Some(if name == "Xp" { codex_no() } else { everyone() }),
            ..ProjectAdd::default()
        });
        own.make(name, U, true, op);
    }
    own.add_doc("Xd", "途中", true, vec![]);
    for (from, to) in [("Xd", "N"), ("N3", "Xd")] {
        let next = DocId(own.obj(to).id);
        own.revise(from, None, Some(next), true);
    }
    let [t8, g, g4, p, p2, n, n3, t3, gs] =
        ["T8", "G", "G4", "P", "P2", "N", "N3", "T3", "Gs"].map(|name| own.text(name));
    let [low, sub] = ["G4", "Gs"].map(|name| criterion(&own, name).0.to_string());
    let rev = own.rev("N").0.to_string();
    let circle = |given: &str| {
        json!({
            "code": "blocked", "message": "親子か、依存か、文書の置き換えが循環する",
            "refs": [given], "rule": "WMH-5",
        })
    };
    let ways: [(&str, &[&str], Option<&str>); 9] = [
        ("task depend", &[&t8, "--on", &tp, "--kind", "done"], None),
        ("task edit", &[&tp, "--parent", &t8], None),
        (
            "goal require",
            &[&g4, "--criterion", &low, "--child", &g],
            None,
        ),
        ("project edit", &[&p, "--parent", &p2], None),
        (
            "doc revise",
            &[&n, "--replaced-by", &n3, "--expect", &rev],
            None,
        ),
        (
            "task depend",
            &[&t3, "--on", &tp, "--kind", "done"],
            Some(&tp),
        ),
        (
            "goal require",
            &[&gs, "--criterion", &sub, "--child", &g],
            Some(&g),
        ),
        ("project edit", &[&p, "--parent", &p], Some(&p)),
        (
            "doc revise",
            &[&n, "--replaced-by", &n, "--expect", &rev],
            Some(&n),
        ),
    ];
    for (op, args, seen) in ways {
        let expected = seen.map_or_else(|| wrong(args[0]), circle);
        assert_eq!(refused(&own, op, args), expected, "{op} {args:?}");
        // 人には、いつも循環すると示す
        let all = [args, &["--as", &me, "--dry-run"]].concat();
        let human = own.place.with(&[("WMH_FOR", "human")]).call(op, &all, None);
        assert_eq!(human["error"]["rule"], "WMH-5", "{op} {args:?}");
    }
}

/// 送れない根拠が崩れると、目標が番から消える。確定できる人には、`goal achieve` でも分かる
#[test]
fn a_fallen_hidden_ground_ends_the_turn() {
    let (one, two) = (Twin::build(&[]), Twin::build(&["hr_fallen"]));
    let calls = few(&one);
    let without = |own: &Value| {
        let mut own = own.clone();
        if let Some(items) = own["data"]["items"].as_array_mut() {
            items.retain(|own| own["kind"] != "goal_judge");
        }
        // 人向けの文の、番の2行と、確定の案内も同じ。案内がほかになければ、見出しも消える
        for own in own["text"].as_array_mut().into_iter().flatten() {
            let (mut kept, mut skip) = (Vec::new(), false);
            for line in own.as_str().unwrap().lines() {
                let judge = line.contains("（goal_judge）");
                let achieve = line.starts_with("  wmh goal achieve ") || line == "次に打てるもの:";
                if !judge && !skip && !achieve {
                    kept.push(line);
                }
                skip = judge;
            }
            *own = kept.join("\n").into();
        }
        own
    };
    for (call, (one, two)) in calls
        .iter()
        .zip(one.see_all(&calls).iter().zip(&two.see_all(&calls)))
    {
        let out = differences(&without(one), &without(two));
        assert!(out.is_empty(), "{call:?}: {out:?}");
    }
    for (own, turns, code) in [(&one, 2, Value::Null), (&two, 1, json!("blocked"))] {
        let inbox = own.see("inbox", &["--as", &own.who(U)])["data"]["items"].take();
        let goals = inbox.as_array().unwrap().iter();
        assert_eq!(
            goals.filter(|own| own["kind"] == "goal_judge").count(),
            turns
        );
        let rev = own.rev("G3").0.to_string();
        let args = [
            &own.text("G3"),
            "--as",
            &own.who(U),
            "--expect",
            &rev,
            "--dry-run",
        ];
        assert_eq!(own.see("goal achieve", &args)["error"]["code"], code);
    }
}

/// 種類で絞って1件ずつ読んだ、変化の並びと残り。位置は、番号の飛びを見るために、別に返す
fn typed_changes(own: &Twin, kind: &str) -> (Vec<Value>, Vec<u64>) {
    let now = own.see("changes", &[])["data"]["position"].clone();
    let now = now.as_str().unwrap();
    let mut after = format!("{}:0", now.split_once(':').unwrap().0);
    let (mut pages, mut places) = (Vec::new(), Vec::new());
    loop {
        let got = own.see(
            "changes",
            &["--after", &after, "--type", kind, "--limit", "1"],
        );
        assert_eq!(got["more"]["withheld"], Value::Null);
        let limited = &got["more"]["limited"];
        pages.push(json!([got["data"]["items"], limited]));
        after = got["data"]["position"].as_str().unwrap().into();
        places.push(after.split_once(':').unwrap().1.parse().unwrap());
        if *limited == json!(0) {
            // 残りがなくなれば、今の位置まで進む
            assert_eq!(after, now);
            return (pages, places);
        }
        // 途中の位置は、どれも、返したもののある所。飛ばしたものの所では止まらない
        assert_eq!(got["data"]["items"].as_array().unwrap().len(), 1);
    }
}

/// WMH-17。種類で絞った変化は、送れないものがいくつ変わっていても、返すものも残りも同じ。位置の番号だけが、
/// ほかの変化の分だけ飛ぶ。飛びは、種類の合わない変化でもできるので、送れないものがあったかは分からない
#[test]
fn wmh_17_typed_changes_tell_only_what_can_be_sent() {
    const KINDS: [&str; 2] = ["run", "acceptance,assignment"];
    let worlds: [&[&str]; 4] = [&[], &["mid_done"], &["mid_docs"], &["ht_done"]];
    let all = many(&worlds, |flags| {
        let own = Twin::build(flags);
        KINDS.map(|kind| typed_changes(&own, kind))
    });
    for (flags, own) in worlds.iter().zip(&all).skip(1) {
        for (at, kind) in KINDS.iter().enumerate() {
            assert_eq!(own[at].0, all[0][at].0, "{flags:?} {kind}");
            assert_ne!(own[at].1, all[0][at].1, "{flags:?} {kind}");
        }
    }
}

/// WMH-17。公開範囲を変えたとき、前から送れないもので一緒に変わったものは、件数だけが分かる。
///
/// 分かってよいこと：
/// - 元にした、送れないものが、いくつ厳しくなったか。`--dry-run` で相手を変えて試せば、そのうちいくつが、どの
///   プロバイダに送れるか。試せるのは、対象の公開範囲を変えてよい人だけ
/// - 変えた後なら、その参照。`changes` は、公開範囲の変化を、写しを片付ける合図として、参照だけ示す
///
/// 分かってはならないこと：試したときの参照と、題と中身。ほかの操作で、送れないものが一緒に変わったこと
#[test]
fn wmh_17_closing_tells_only_how_many_unseen_ones_follow() {
    let mut own = Twin::build(&["mid_child"]);
    let deny = |names: &[&str]| {
        let except = names
            .iter()
            .map(|name| (Provider::parse(name).unwrap(), Permission::Deny));
        Ai::new(Permission::Allow, except.collect())
    };
    let doc = |own: &Twin, title: &str, ai: Ai, from: Option<&str>| {
        Op::DocAdd(DocAdd {
            title: title.into(),
            summary: None,
            body: "本文".into(),
            state: None,
            projects: vec![],
            ai: Some(ai),
            external: None,
            derived_from: from
                .map(|from| Origin {
                    to: Ref::Wmh(own.obj(from), None, None),
                    audience: None,
                })
                .into_iter()
                .collect(),
        })
    };
    let first = doc(&own, "元の控え", everyone(), None);
    own.make("Da", K, false, first);
    for (name, ai) in [("Db", deny(&["codex"])), ("Dc", deny(&["codex", "gemini"]))] {
        let copy = doc(&own, "秘密の写し", ai, Some("Da"));
        own.make(name, U, true, copy);
    }
    let (on, me) = (own.text("Da"), own.who(K));
    let call = |op: &str, args: &[&str], input: Value| {
        let args = [args, &CODEX].concat();
        let caller = own.place.with(&[]);
        caller.call(op, &args, Some(&input.to_string()))
    };
    let close = |names: &[&str], more: &[&str]| {
        let except: BTreeMap<&str, &str> = names.iter().map(|name| (*name, "deny")).collect();
        let input = json!({"ai": {"all": "allow", "except": except}});
        let got = call(
            "visibility",
            &[&[on.as_str(), "--as", &me], more].concat(),
            input,
        );
        assert_eq!(got["data"]["items"].as_array().unwrap().len(), 1, "{got}");
        for secret in ["Db", "Dc"] {
            assert!(
                !got.to_string().contains(&own.obj(secret).id.to_string()),
                "{got}"
            );
        }
        assert!(!got.to_string().contains("秘密"));
        got["more"]["withheld"].clone()
    };
    for (names, count) in [
        (&["gemini"][..], 1),
        (&["agy"], 2),
        (&["agy", "gemini"], 2),
        // もう送れないので、変わらない
        (&["codex"], 0),
    ] {
        assert_eq!(close(names, &["--dry-run"]), json!(count), "{names:?}");
    }
    // 変えてよい人でなければ、件数の前に断る
    let other = own.who(D);
    let got = call(
        "visibility",
        &[&on, "--as", &other, "--dry-run"],
        json!({"ai": {"all": "deny"}}),
    );
    assert_eq!(got["error"]["code"], "not_permitted");
    assert_eq!(got.get("more"), None);

    // 送り直しでも、最初と同じ数を返す。別の操作なら、もう変わるものがない
    let id = "01QAP8QZ00YYPN7BZNJT28ZW05";
    for _ in 0..2 {
        assert_eq!(close(&["gemini"], &["--op", id]), json!(1));
    }
    assert_eq!(close(&["gemini"], &[]), json!(0));
    let start = format!("{}:0", common::world::GENERATION);
    let args = ["--after", &start, "--type", "visibility", "--limit", "200"];
    let told = own.see("changes", &args).to_string();
    assert!(told.contains(&own.obj("Db").id.to_string()) && !told.contains("秘密"));

    // 送れない子も一緒に中止するが、件数は示さない。変えずに試すだけで、子があることが分かるため
    let args = [
        &own.text("Tp"),
        "--as",
        &own.who(U),
        "--reason",
        "理由",
        "--end-runs",
    ];
    let dry = [&args[..], &["--dry-run"]].concat();
    for args in [&dry[..], &args] {
        let got = own.see("task cancel", args);
        assert_eq!(
            (&got["ok"], &got["more"]["withheld"]),
            (&json!(true), &json!(0))
        );
    }
}

// ---- 索引を作る製品 ----

/// `at` に、`value` の中の、文字と真を足す。伏せた項目の名前、値、数は、送れない中身ではないので除く
fn leaves(value: &Value, at: &str, out: &mut BTreeSet<(String, String)>) {
    match value {
        Value::Object(all) => {
            for (name, own) in all {
                if !["hidden", "ai", "external"].contains(&name.as_str()) {
                    leaves(own, &format!("{at}.{name}"), out);
                }
            }
        }
        Value::Array(all) => all.iter().for_each(|own| leaves(own, at, out)),
        Value::String(own) => _ = out.insert((at.into(), own.clone())),
        Value::Bool(true) => _ = out.insert((at.into(), "true".into())),
        _ => {}
    }
}

/// 付いた値だけを見て、`codex` に送れるとみなすか。索引を作る製品がすることと同じ
fn sends_codex(ai: &Value) -> bool {
    ai["except"].get("codex").unwrap_or(&ai["all"]) == "allow"
}

impl Twin {
    fn to_index(&self, op: &str, args: &[&str]) -> Value {
        let who = Obj::from(self.world.actors[4]).to_string();
        let args = [args, &["--as", &who]].concat();
        let caller = self.place.with(&[("WMH_FOR", "index")]);
        caller.call(op, &args, None)
    }

    /// 公開範囲のある対象のそれぞれを、`seed` で決まる値に変える
    fn shuffle(&mut self, mut seed: u64) {
        let ai = |all: Permission, names: &[&str]| {
            let other = match all {
                Permission::Allow => Permission::Deny,
                Permission::Deny => Permission::Allow,
            };
            let names = names.iter().map(|name| Provider::parse(name).unwrap());
            Ai::new(all, names.map(|name| (name, other)).collect())
        };
        let all: Vec<Obj> = self.names.values().copied().collect();
        for obj in all {
            let mut pick = |many: u64| {
                seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
                (seed >> 33) % many
            };
            // 広く送れるものを多くして、結んだ相手だけが厳しい組を増やす
            let value = match pick(8) {
                0..=3 => everyone(),
                4 | 5 => codex_no(),
                6 => ai(Permission::Allow, &["gemini"]),
                _ => ai(Permission::Deny, &["codex", "claude"]),
            };
            let external = [External::None, External::None, External::Public][pick(3) as usize];
            self.minute += 1;
            self.act(
                U,
                false,
                Op::Visibility(Visibility {
                    targets: vec![(obj, None)],
                    ai: Some(value),
                    external: Some(external),
                    linked: Some(false),
                    reason: None,
                }),
            );
        }
    }

    /// 索引に返した1件ずつが、付いた値（なければ、参照する対象の値）で `codex` に絞っても、`codex` が直に読める
    /// ものだけになる。比べた件数を返す
    fn check_index(&self) -> usize {
        let names: Vec<(String, Kind)> = self
            .names
            .values()
            .map(|own| (own.to_string(), own.kind))
            .collect();
        let shown = self.to_index("show", &names.iter().map(|own| &*own.0).collect::<Vec<_>>());
        let items = shown["data"]["items"].as_array().unwrap();
        assert_eq!(items.len(), names.len());
        let open: BTreeSet<&str> = items
            .iter()
            .filter(|own| own["status"] == "ok" && sends_codex(&own["ai"]))
            .map(|own| own["ref"].as_str().unwrap())
            .collect();
        let sends = |own: &Value| {
            let on = own.as_str().unwrap();
            open.contains(on.split('@').next().unwrap())
        };
        let mut count = 0;
        // 同じものを同じ操作で開いて、項目ごとに比べる
        let mut compare = |op: &str, args: &[&str], one: &Value, two: &Value| {
            let (mut got, mut may) = (BTreeSet::new(), BTreeSet::new());
            leaves(one, "", &mut got);
            leaves(two, "", &mut may);
            if one["hidden"]
                .as_array()
                .is_some_and(|own| own.contains(&json!("title")))
            {
                got.retain(|own| own != &(".title".into(), "報告".into()));
            }
            let more: Vec<_> = got.difference(&may).collect();
            assert!(more.is_empty(), "{op} {args:?}: {more:?}");
            count += 1;
        };
        for (on, kind) in &names {
            for op in ["show", "resolve", "history", "brief", "diff", "task check"] {
                let fits = match op {
                    "brief" => matches!(kind, Kind::Goal | Kind::Task),
                    "task check" => *kind == Kind::Task,
                    "diff" => matches!(kind, Kind::Doc | Kind::Artifact),
                    _ => true,
                };
                if !fits || !open.contains(on.as_str()) {
                    continue;
                }
                let versions = [format!("{on}@1"), format!("{on}@2")];
                let args = match op {
                    "diff" => versions.iter().map(String::as_str).collect(),
                    _ => vec![on.as_str()],
                };
                let (one, two) = (self.to_index(op, &args), self.see(op, &args));
                // 版が一つだけのもの
                if op == "diff" && one["ok"] == false {
                    continue;
                }
                assert_eq!(
                    (&one["ok"], &two["ok"]),
                    (&json!(true), &json!(true)),
                    "{op} {on}"
                );
                let item = |own: &Value| match own["data"]["items"].as_array() {
                    Some(all) => all[0].clone(),
                    None => own["data"].clone(),
                };
                compare(op, &args, &item(&one), &item(&two));
            }
            if !open.contains(on.as_str()) {
                continue;
            }
            let (one, two) = (self.to_index("links", &[on]), self.see("links", &[on]));
            for own in one["data"]["items"].as_array().unwrap() {
                if sends(&own["ref"]) {
                    let place = |own: &Value| json!([own["ref"], own["role"], own["to"]]);
                    let mut all = two["data"]["items"].as_array().unwrap().iter();
                    let same = all.find(|two| place(two) == place(own));
                    compare("links", &[on], own, same.unwrap_or(&Value::Null));
                }
            }
        }
        for kind in Kind::ALL {
            let args = [kind.name(), "--limit", "200"];
            let (one, two) = (self.to_index("list", &args), self.see("list", &args));
            let direct = two["data"]["items"].as_array().unwrap();
            for own in one["data"]["items"].as_array().unwrap() {
                if sends_codex(&own["ai"]) {
                    let same = direct.iter().find(|two| two["ref"] == own["ref"]);
                    compare("list", &args, own, same.unwrap_or(&Value::Null));
                }
            }
        }
        // 当たった所は、索引と `codex` で違ってよいので、`codex` が直に読めるどれかの文章の中にあるかを見る
        let mut corpus = String::new();
        for (on, _) in &names {
            for op in ["show", "history"] {
                corpus += &self.see(op, &[on]).to_string();
            }
        }
        let known = |own: &str| {
            let own = own.trim_matches('…');
            let own = serde_json::to_string(own).unwrap();
            corpus.contains(&own[1..own.len() - 1])
        };
        // 「別の言葉」は、送れない文章にだけある
        for word in ["共通語", "別の言葉", "見える", "本文", "条件", "理由"] {
            let args = [
                word,
                "--kind",
                "decision,report,doc,goal,task,question",
                "--all",
            ];
            let got = self.to_index("find", &[&args[..], &["--limit", "200"]].concat());
            for own in got["data"]["items"].as_array().unwrap() {
                if sends_codex(&own["ai"]) {
                    let excerpt = own["hit"]["excerpt"].as_str().unwrap();
                    assert!(known(excerpt), "find {word}: {own}");
                    let title = own["title"].as_str().unwrap();
                    assert!(title == "報告" || known(title), "find {word}: {own}");
                    count += 1;
                }
            }
        }
        // 値の付かない変化は、参照する対象の値で絞る
        let now = self.to_index("changes", &[])["data"]["position"].clone();
        let mut after = format!("{}:0", now.as_str().unwrap().split_once(':').unwrap().0);
        loop {
            let got = self.to_index("changes", &["--after", &after, "--limit", "200"]);
            for own in got["data"]["items"].as_array().unwrap() {
                if let Some(source) = own["source"].as_str().filter(|_| sends(&own["ref"])) {
                    assert!(known(source), "changes: {own}");
                    count += 1;
                }
            }
            match got["more"]["next"].as_str() {
                Some(next) => after = next.into(),
                None => break,
            }
        }
        count
    }
}

/// WMH-17。索引に返す1件は、付いた値だけで後から絞っても、送れない文章と参照が残らない
#[test]
fn wmh_17_what_the_index_gets_is_covered_by_its_value() {
    let flags: [&[&str]; 3] = [
        &[
            "texts",
            "alt",
            "mid_docs",
            "mid_upper",
            "mid_child",
            "fix",
            "fixed",
        ],
        &["texts", "alt", "mid_run", "ht_done", "hq_done", "hr_fallen"],
        &[
            "mid_low",
            "late_child",
            "mid_subproject",
            "mid_docs",
            "hn_new",
        ],
    ];
    std::thread::scope(|scope| {
        for (seed, flags) in (1..).zip(flags.iter().cycle().take(6)) {
            scope.spawn(move || {
                let mut own = Twin::build(flags);
                own.shuffle(seed);
                // 会話の値が厳しいときに作った文書の、発端の文字。文書だけを緩めても、厳しいまま残る
                own.minute += 1;
                own.talk = Conversation::Value(codex_no());
                own.source = Some("file:別の場所.md".into());
                let add = Op::DocAdd(DocAdd {
                    title: "発端のある文書".into(),
                    summary: None,
                    body: "本文".into(),
                    state: Some(DocState::Current),
                    projects: vec![],
                    ai: None,
                    external: None,
                    derived_from: vec![],
                });
                let made = own.make("Xs", K, false, add);
                let loosen = Op::Visibility(Visibility {
                    targets: vec![(made, None)],
                    ai: Some(everyone()),
                    external: None,
                    linked: Some(false),
                    reason: None,
                });
                own.act(U, false, loosen);
                let count = own.check_index();
                assert!(count > 100, "{seed}: {count}");
            });
        }
    });
}

/// WMH-17。作業を送れない相手がいて、報告だけをすべての相手に緩めたとき、索引に返す報告に、作業の題を入れない。
/// 付いた値だけを見ると、作業を送れない相手にも送れることになるため
#[test]
fn wmh_17_a_report_for_the_index_does_not_carry_the_title_of_its_task() {
    let mut own = Twin::build(&[]);
    for (name, ai) in [("T4", codex_no()), ("R4", everyone())] {
        own.minute += 1;
        let op = Op::Visibility(Visibility {
            targets: vec![(own.obj(name), None)],
            ai: Some(ai),
            external: None,
            linked: Some(false),
            reason: None,
        });
        own.act(U, false, op);
    }
    let (report, task) = (own.text("R4"), own.text("T4"));
    let words = ["共通語", "--kind", "report"];
    let title = "見える作業 T4";
    for (op, args) in [
        ("show", vec![report.as_str()]),
        ("resolve", vec![&report]),
        ("list", vec!["report"]),
        ("find", words.to_vec()),
    ] {
        let got = own.to_index(op, &args);
        let mut items = got["data"]["items"].as_array().unwrap().iter();
        let item = items.find(|own| own["ref"] == report).unwrap();
        assert_eq!(
            (&item["title"], &item["status"]),
            (&json!("報告"), &json!("ok")),
            "{op}"
        );
        assert_eq!(item["ai"], json!({"all": "allow", "except": {}}), "{op}");
        assert!(
            item["hidden"].as_array().unwrap().contains(&json!("title")),
            "{op}"
        );
        assert!(!item.to_string().contains(title), "{op}: {item}");
    }
    // 作業そのものは、厳しい値を付けて、題も返す
    let item = own.to_index("show", &[&task])["data"]["items"][0].take();
    assert_eq!(item["title"], title);
    assert!(!sends_codex(&item["ai"]));
}
