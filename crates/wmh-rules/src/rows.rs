//! 表に写す行の型。
//!
//! 対象は、作ったときに決まって変わらない分と、今の状態（`now`）に分ける。変更が置き換え
//! られるのは [`Row`] の今の状態だけで、[`Fixed`] は足すだけ、[`End`] は空いている終わりの
//! 欄を一度だけ埋める（WMH-13）。
//!
//! 文章は持たず、`texts` の行を [`TextId`] で指す。参照は `refs` の行を [`RefId`] で指す。
//! `Vec` は並び順に意味があり、親の行のIDと順番を付けた別の表に写す。
//!
//! 対象の更新日時は、最後に作ったか置き換えた操作の `Outcome::act` の時刻とする。

use alloc::vec::Vec;

use crate::{audience::Audience, ids::*, names::names, refs::*};

names! {
    ActorKind { Person = "person", Agent = "agent", Automation = "automation", }
    /// ProjectとActorの状態。
    Life { Active = "active", Retired = "retired", }
    GoalState {
        Candidate = "candidate",
        Active = "active",
        Achieved = "achieved",
        Abandoned = "abandoned",
    }
    QuestionState {
        Open = "open",
        Deferred = "deferred",
        Resolved = "resolved",
        Withdrawn = "withdrawn",
    }
    TaskState {
        Draft = "draft",
        Ready = "ready",
        InProgress = "in_progress",
        InReview = "in_review",
        Done = "done",
        Cancelled = "cancelled",
    }
    RunState {
        Running = "running",
        Succeeded = "succeeded",
        Failed = "failed",
        Interrupted = "interrupted",
        Unknown = "unknown",
    }
    ReportState {
        Pending = "pending",
        Accepted = "accepted",
        Returned = "returned",
        Corrected = "corrected",
        Recorded = "recorded",
    }
    /// 成果物の版を取得できるか。
    Availability { Available = "available", Unverified = "unverified", Lost = "lost", }
    DocState {
        Draft = "draft",
        Current = "current",
        Replaced = "replaced",
        Rejected = "rejected",
    }
    QuestionKind { Decide = "decide", Fact = "fact", }
    AnswerKind { Answer = "answer", Counter = "counter", }
    /// 条件の評価。評価のない条件は、行がない。
    Assessed { Met = "met", Unmet = "unmet", Unknown = "unknown", }
    Channel { Cli = "cli", Screen = "screen", }
    /// 任せられる権利。「自分の結果を受け入れてよい」は [`Permit`] で持つ。
    Right {
        Manage = "manage",
        Plan = "plan",
        Accept = "accept",
        Achieve = "achieve",
        Answer = "answer",
    }
    /// 参照の役割。
    Role {
        Source = "source",
        Evidence = "evidence",
        Input = "input",
        Target = "target",
        Related = "related",
        ReflectedIn = "reflected_in",
        DerivedFrom = "derived_from",
        MadeFrom = "made_from",
        /// 取り込んだ後の版。
        IntegratedAs = "integrated_as",
    }
    /// 一度でも任せた相手と数える理由。
    EntrustedBy { Grant = "grant", Assignment = "assignment", Below = "below", }
    /// 代理で記録した判断の種類。
    Decision {
        Ready = "ready",
        Edit = "edit",
        Audience = "audience",
        Cancel = "cancel",
        Reopen = "reopen",
        Accept = "accept",
        Return = "return",
        Correct = "correct",
        Assess = "assess",
        Achieve = "achieve",
        Answer = "answer",
        Conclude = "conclude",
        Defer = "defer",
        Withdraw = "withdraw",
        Grant = "grant",
        Permit = "permit",
        /// 権利か許可を取り消した、返した。
        Revoke = "revoke",
        Assign = "assign",
        Register = "register",
    }
    Reviewed { Confirmed = "confirmed", Rejected = "rejected", }
    /// 報告が `returned` になった理由。
    ReturnKind { Returned = "returned", Withdrawn = "withdrawn", }
}

impl Right {
    /// この権利だけの並び。
    pub(crate) fn alone(self) -> &'static [Self] {
        match self {
            Self::Manage => &[Self::Manage],
            Self::Plan => &[Self::Plan],
            Self::Accept => &[Self::Accept],
            Self::Achieve => &[Self::Achieve],
            Self::Answer => &[Self::Answer],
        }
    }
}

/// 誰の操作か。`by` と `decided_by` が違うものが、代理の記録（WMH-25）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Act {
    /// 操作し、記録した人。
    pub by: ActorId,
    /// 判断した人。
    pub decided_by: ActorId,
    pub channel: Channel,
    pub source: Option<RefId>,
    pub at: Time,
    pub op: OpId,
}

/// 依頼者と決定権者を持つ対象に共通の、今の状態。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Held {
    pub requester: Option<ActorId>,
    pub owner: ActorId,
    pub rev: Rev,
    pub audience: Audience,
}

/// 今の版と、これまでに使った一番大きい番号。控えから戻した後は、離れることがある。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Version {
    pub now: Option<Ver>,
    pub used: u64,
}

// ---- 対象 ----

/// `projects`
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Project {
    pub id: ProjectId,
    pub made: Act,
    pub now: ProjectNow,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectNow {
    pub title: TextId,
    pub summary: Option<TextId>,
    pub parent: Option<ProjectId>,
    pub state: Life,
    pub rev: Rev,
    pub audience: Audience,
}

/// `actors`。最初の管理者は、登録した人（`made.by`）を自分とする。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Actor {
    pub id: ActorId,
    pub kind: ActorKind,
    pub made: Act,
    pub now: ActorNow,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActorNow {
    pub name: TextId,
    pub admin: bool,
    pub state: Life,
    pub rev: Rev,
}

/// `goals`
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Goal {
    pub id: GoalId,
    pub made: Act,
    pub now: GoalNow,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GoalNow {
    pub held: Held,
    pub title: TextId,
    pub summary: Option<TextId>,
    pub state: GoalState,
    pub version: Version,
    /// まだ版になっていない定義。`goal_versions` の、版のない1行。
    pub draft: Option<GoalDef>,
    /// 推進する担当。
    pub assignee: Option<ActorId>,
}

/// 目標の定義。達成条件は、`criteria` の行をIDと改訂番号で並べる。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GoalDef {
    pub outcome: Option<TextId>,
    pub scope: Option<TextId>,
    pub out_of_scope: Option<TextId>,
    pub criteria: Vec<(CriterionId, u32)>,
}

/// `questions`
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Question {
    pub id: QuestionId,
    pub kind: QuestionKind,
    /// 宛先。決める問いには必ずある。
    pub to: Option<ActorId>,
    pub group: Option<GroupId>,
    pub made: Act,
    pub now: QuestionNow,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuestionNow {
    pub held: Held,
    pub title: TextId,
    pub summary: Option<TextId>,
    pub state: QuestionState,
    pub version: Version,
    pub person_only: bool,
    /// 保留の間の、再検討の条件。
    pub deferred_until: Option<TextId>,
}

/// 問いの定義。選択肢は `question_options`。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuestionDef {
    pub text: TextId,
    pub options: Vec<Choice>,
    /// 選択肢の番号。1から始まる。
    pub recommended: Option<u32>,
    pub recommended_reason: Option<TextId>,
    pub targets: Vec<RefId>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choice {
    pub label: TextId,
    pub text: Option<TextId>,
}

/// `tasks`
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Task {
    pub id: TaskId,
    pub made: Act,
    pub now: TaskNow,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskNow {
    pub held: Held,
    pub title: TextId,
    pub summary: Option<TextId>,
    pub state: TaskState,
    pub version: Version,
    /// まだ版になっていない定義。`task_versions` の、版のない1行。
    pub draft: Option<TaskDef>,
    pub assignee: Option<ActorId>,
    pub parent: Option<TaskId>,
    /// 受入待ちの報告。
    pub in_review: Option<ReportId>,
}

/// 作業の定義。受入条件は `acceptance_conditions`。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskDef {
    pub purpose: Option<TextId>,
    pub scope: Option<TextId>,
    pub out_of_scope: Option<TextId>,
    pub conditions: Vec<(ConditionId, TextId)>,
    pub inputs: Vec<RefId>,
    pub integrate_into: Option<TextId>,
}

/// `runs`。公開範囲は、Taskと同じとする。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Run {
    pub id: RunId,
    pub task: TaskId,
    pub task_version: Ver,
    pub executor: ActorId,
    /// 始まり。記録した人は `by`。
    pub made: Act,
    pub now: RunNow,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunNow {
    pub state: RunState,
    pub ended_at: Option<Time>,
    pub rev: Rev,
}

/// `reports`。依頼者と決定権者はTaskから求め、行には持たない。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Report {
    pub id: ReportId,
    pub task: TaskId,
    pub task_version: Ver,
    pub run: RunId,
    pub executor: ActorId,
    /// 終わった実行の結果。`Running` と `Unknown` にはならない。
    pub result: RunState,
    pub summary: TextId,
    pub body: TextId,
    pub checked: Option<TextId>,
    pub unchecked: Option<TextId>,
    /// 受入条件ごとの確かめ。`report_checks` の行を、作業の条件の並びの順に並べる。受入の判断には使わない。
    pub checks: Vec<ReportCheck>,
    /// `run_artifacts`
    pub artifacts: Vec<(ArtifactId, Ver)>,
    pub corrects: Option<ReportId>,
    /// 記録した人は `by`。
    pub made: Act,
    pub now: ReportNow,
}

/// 報告した版の受入条件の一つを、実行した側が確かめた結果。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReportCheck {
    pub condition: ConditionId,
    pub result: Assessed,
    pub how: Option<TextId>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReportNow {
    pub state: ReportState,
    pub corrected_by: Option<ReportId>,
    pub rev: Rev,
    pub audience: Audience,
}

/// `artifacts`
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Artifact {
    pub id: ArtifactId,
    /// 種類。決まった一覧はなく、書いた文字を残す。
    pub kind: TextId,
    pub made: Act,
    pub now: ArtifactNow,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArtifactNow {
    pub held: Held,
    pub title: TextId,
    pub summary: Option<TextId>,
    pub version: Version,
    /// 今の版を取得できるか。
    pub availability: Availability,
}

/// `documents`
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Doc {
    pub id: DocId,
    pub made: Act,
    pub now: DocNow,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DocNow {
    pub held: Held,
    pub title: TextId,
    pub summary: Option<TextId>,
    pub state: DocState,
    pub version: Version,
    pub replaced_by: Option<DocId>,
}

/// 9種類の対象を、まとめて扱う型と、今の状態だけの型を作る。
macro_rules! rows {
    ($($name:ident($id:ident, $now:ident),)+) => {
        /// 対象の全体。作るときは、このまま1行を足す。
        #[derive(Clone, Debug, PartialEq, Eq)]
        pub enum Object {
            $($name($name),)+
        }

        /// 対象の今の状態。IDの行の、この列だけを置き換える。
        #[derive(Clone, Debug, PartialEq, Eq)]
        pub enum Row {
            $($name($id, $now),)+
        }

        impl Object {
            pub fn obj(&self) -> Obj {
                match self {
                    $(Self::$name(own) => own.id.into(),)+
                }
            }

            /// 対象を作った操作。
            pub fn made(&self) -> Act {
                match self {
                    $(Self::$name(own) => own.made,)+
                }
            }

            /// 今の状態を置き換える。違う対象の行なら、何も変えずに `false`。
            pub fn set(&mut self, row: Row) -> bool {
                match (self, row) {
                    $((Self::$name(own), Row::$name(id, now)) if own.id == id => own.now = now,)+
                    _ => return false,
                }
                true
            }

            pub(crate) fn row(self) -> Row {
                match self {
                    $(Self::$name(own) => Row::$name(own.id, own.now),)+
                }
            }
        }

        impl Row {
            pub fn obj(&self) -> Obj {
                match self {
                    $(Self::$name(id, _) => (*id).into(),)+
                }
            }
        }
    };
}

rows! {
    Project(ProjectId, ProjectNow),
    Actor(ActorId, ActorNow),
    Goal(GoalId, GoalNow),
    Question(QuestionId, QuestionNow),
    Task(TaskId, TaskNow),
    Run(RunId, RunNow),
    Report(ReportId, ReportNow),
    Artifact(ArtifactId, ArtifactNow),
    Doc(DocId, DocNow),
}

/// どの対象にもある更新番号を指す。
macro_rules! rev_of {
    ($object:expr, $($borrow:tt)+) => {
        match $object {
            Object::Project(own) => $($borrow)+ own.now.rev,
            Object::Actor(own) => $($borrow)+ own.now.rev,
            Object::Goal(own) => $($borrow)+ own.now.held.rev,
            Object::Question(own) => $($borrow)+ own.now.held.rev,
            Object::Task(own) => $($borrow)+ own.now.held.rev,
            Object::Run(own) => $($borrow)+ own.now.rev,
            Object::Report(own) => $($borrow)+ own.now.rev,
            Object::Artifact(own) => $($borrow)+ own.now.held.rev,
            Object::Doc(own) => $($borrow)+ own.now.held.rev,
        }
    };
}

/// 公開範囲を指す。
macro_rules! audience_of {
    ($object:expr, $($borrow:tt)+) => {
        match $object {
            Object::Project(own) => Some($($borrow)+ own.now.audience),
            Object::Actor(_) | Object::Run(_) => None,
            Object::Goal(own) => Some($($borrow)+ own.now.held.audience),
            Object::Question(own) => Some($($borrow)+ own.now.held.audience),
            Object::Task(own) => Some($($borrow)+ own.now.held.audience),
            Object::Report(own) => Some($($borrow)+ own.now.audience),
            Object::Artifact(own) => Some($($borrow)+ own.now.held.audience),
            Object::Doc(own) => Some($($borrow)+ own.now.held.audience),
        }
    };
}

/// 依頼者と決定権者を指す。
macro_rules! held_of {
    ($object:expr, $($borrow:tt)+) => {
        match $object {
            Object::Goal(own) => Some($($borrow)+ own.now.held),
            Object::Question(own) => Some($($borrow)+ own.now.held),
            Object::Task(own) => Some($($borrow)+ own.now.held),
            Object::Artifact(own) => Some($($borrow)+ own.now.held),
            Object::Doc(own) => Some($($borrow)+ own.now.held),
            Object::Project(_) | Object::Actor(_) | Object::Run(_) | Object::Report(_) => None,
        }
    };
}

impl Actor {
    /// 管理者として数えるか。活動を終えた人は数えない（WMH-24）。
    pub(crate) fn is_admin(&self) -> bool {
        self.kind == ActorKind::Person && self.now.admin && self.now.state == Life::Active
    }
}

impl Object {
    pub(crate) fn held(&self) -> Option<&Held> {
        held_of!(self, &)
    }

    pub(crate) fn held_mut(&mut self) -> Option<&mut Held> {
        held_of!(self, &mut)
    }

    pub(crate) fn rev(&self) -> Rev {
        *rev_of!(self, &)
    }

    /// 更新番号だけを置き換える。
    pub fn renumber(&mut self, rev: Rev) {
        *self.rev_mut() = rev;
    }

    pub(crate) fn rev_mut(&mut self) -> &mut Rev {
        rev_of!(self, &mut)
    }

    /// 対象が持つ公開範囲。Actorは名前の文章が、実行はTaskが持つので、`None`。
    pub(crate) fn audience(&self) -> Option<&Audience> {
        audience_of!(self, &)
    }

    pub(crate) fn audience_mut(&mut self) -> Option<&mut Audience> {
        audience_of!(self, &mut)
    }
}

// ---- 足すだけの行 ----

/// 権利を任せられる対象。文書に効くのは `manage` だけ。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Node {
    Goal(GoalId),
    Task(TaskId),
    Doc(DocId),
}

/// 足すだけで、書き換えない行。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fixed {
    /// `refs`。`from` が `to` を、`role` として使う。
    Ref {
        id: RefId,
        from: Obj,
        role: Role,
        to: Ref<TextId>,
    },
    /// `assignments`。`to` がなければ、担当を外した。前の担当の期間は、次の行まで。
    Assignment {
        on: Node,
        to: Option<ActorId>,
        act: Act,
    },
    Grant(Grant),
    /// `entrustments`。`from` が `to` を、一度でも任せた。エージェントどうしだけ。
    Entrustment {
        from: ActorId,
        to: ActorId,
        by: EntrustedBy,
        act: Act,
    },
    Permit(Permit),
    /// `proxy_reviews`
    Proxy(Proxy),
    /// `goal_versions`
    GoalVersion {
        goal: GoalId,
        version: Ver,
        def: GoalDef,
        act: Act,
    },
    /// `criteria`。文面か、必要な子（`goal_requirements`）が変わるたびに、改訂番号を1増やす。
    Criterion {
        id: CriterionId,
        revision: u32,
        goal: GoalId,
        text: TextId,
        requires: Vec<GoalId>,
    },
    Assessment(Assessment),
    /// `achievements`
    Achievement {
        id: AchievementId,
        goal: GoalId,
        version: Ver,
        note: Option<TextId>,
        act: Act,
    },
    /// `question_groups`
    Group {
        id: GroupId,
        title: TextId,
        act: Act,
    },
    /// `question_versions`
    QuestionVersion {
        question: QuestionId,
        version: Ver,
        def: QuestionDef,
        act: Act,
    },
    Answer(Answer),
    Conclusion(Conclusion),
    /// `task_versions`
    TaskVersion {
        task: TaskId,
        version: Ver,
        def: TaskDef,
        act: Act,
    },
    Wait(Wait),
    Acceptance(Acceptance),
    ArtifactVersion(ArtifactVersion),
    /// `integrations`。`into` は取り込み先、`integrated` は取り込んだ後の版。
    Integration {
        artifact: ArtifactId,
        version: Ver,
        into: TextId,
        integrated: RefId,
        act: Act,
    },
    /// `document_versions`
    DocVersion {
        doc: DocId,
        version: Ver,
        body: TextId,
        note: Option<TextId>,
        act: Act,
    },
}

impl Fixed {
    /// 版の行なら、その対象と番号。
    pub fn version(&self) -> Option<(Obj, Ver)> {
        match self {
            Self::GoalVersion { goal, version, .. } => Some(((*goal).into(), *version)),
            Self::QuestionVersion {
                question, version, ..
            } => Some(((*question).into(), *version)),
            Self::TaskVersion { task, version, .. } => Some(((*task).into(), *version)),
            Self::ArtifactVersion(own) => Some((own.artifact.into(), own.version)),
            Self::DocVersion { doc, version, .. } => Some(((*doc).into(), *version)),
            _ => None,
        }
    }
}

/// `grants`。`act.decided_by` が任せた人。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Grant {
    pub id: GrantId,
    pub on: Node,
    pub right: Right,
    pub to: ActorId,
    pub may_delegate: bool,
    /// 誰宛ての問いか。`answer` には必ずあり、ほかの権利にはない。
    pub on_behalf_of: Option<ActorId>,
    pub act: Act,
}

/// `own_result_permits`。`act.decided_by` が許した人。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Permit {
    pub id: PermitId,
    pub task: TaskId,
    pub to: ActorId,
    pub act: Act,
}

impl Grant {
    /// 任せた人。
    pub fn from(&self) -> ActorId {
        self.act.decided_by
    }
}

/// `grants` か `own_result_permits` の行。IDは、二つの表で重ならない。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Handed {
    Grant(Grant),
    Permit(Permit),
}

impl Handed {
    pub fn id(&self) -> Ulid {
        match self {
            Self::Grant(own) => own.id.0,
            Self::Permit(own) => own.id.0,
        }
    }

    pub fn on(&self) -> Node {
        match self {
            Self::Grant(own) => own.on,
            Self::Permit(own) => Node::Task(own.task),
        }
    }

    pub fn from(&self) -> ActorId {
        match self {
            Self::Grant(own) => own.from(),
            Self::Permit(own) => own.act.decided_by,
        }
    }

    pub fn to(&self) -> ActorId {
        match self {
            Self::Grant(own) => own.to,
            Self::Permit(own) => own.to,
        }
    }
}

/// 代理の記録。確かめた結果は [`End::Proxy`]。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Proxy {
    pub id: ProxyId,
    pub decision: Decision,
    pub obj: Obj,
    pub version: Option<Ver>,
    /// 判断の記録が別の行にあるときの、そのID。
    pub record: Option<Ulid>,
    /// 実行した本人、報告を記録した人、本人が任せた相手のどれかが、その結果の受入を記録した。
    pub own_result: bool,
    pub act: Act,
}

/// `assessments`
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Assessment {
    pub id: AssessmentId,
    pub goal: GoalId,
    pub criterion: CriterionId,
    pub revision: u32,
    pub result: Assessed,
    /// 根拠と、報告なら、評価したときに有効だった受入。
    pub evidence: Vec<(RefId, Option<AcceptanceId>)>,
    /// 必要な子と、評価したときに有効だった達成。
    pub children: Vec<(GoalId, AchievementId)>,
    pub note: Option<TextId>,
    pub act: Act,
}

/// `answers`
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Answer {
    pub id: AnswerId,
    pub question: QuestionId,
    pub version: Ver,
    pub kind: AnswerKind,
    pub text: TextId,
    pub evidence: Vec<RefId>,
    pub act: Act,
}

/// `conclusions`。一つの版に一つだけ。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Conclusion {
    pub id: ConclusionId,
    pub question: QuestionId,
    pub version: Ver,
    /// 選択肢の番号。
    pub choice: Option<u32>,
    pub text: Option<TextId>,
    pub scope: Option<TextId>,
    pub evidence: Vec<RefId>,
    pub for_old_target: bool,
    /// 宛先に代わって確定したときの、宛先。
    pub on_behalf_of: Option<ActorId>,
    pub act: Act,
}

/// `task_waits`
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wait {
    pub id: WaitId,
    pub task: TaskId,
    /// 待っている問い。なければ、外部の都合。
    pub on: Option<QuestionId>,
    pub text: Option<TextId>,
    /// 実行の開始を止めるか。
    pub blocks: bool,
    pub act: Act,
}

/// `acceptances`
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Acceptance {
    pub id: AcceptanceId,
    pub task: TaskId,
    pub task_version: Ver,
    pub report: ReportId,
    pub artifacts: Vec<(ArtifactId, Ver)>,
    pub meets_current: bool,
    pub own_result: bool,
    /// 実行した本人が任せた相手による受入か。
    pub by_entrusted: bool,
    pub note: Option<TextId>,
    pub act: Act,
}

/// `artifact_versions`
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArtifactVersion {
    pub artifact: ArtifactId,
    pub version: Ver,
    pub place: Option<TextId>,
    pub digest: Option<TextId>,
    pub availability: Availability,
    pub made_from: Vec<RefId>,
    /// 作った実行。
    pub made_by: Option<RunId>,
    pub act: Act,
}

// ---- 終わりの欄 ----

/// 足した行の、終わりの欄。空いているときに一度だけ埋める。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum End {
    /// `refs`：結び付きを外した。
    Ref { id: RefId, act: Act },
    /// `grants`：取り消したか、返した。
    Grant {
        id: GrantId,
        reason: Option<TextId>,
        act: Act,
    },
    /// `own_result_permits`：同上。
    Permit {
        id: PermitId,
        reason: Option<TextId>,
        act: Act,
    },
    /// `task_waits`：待つ理由を外した。
    Wait { id: WaitId, act: Act },
    /// `acceptances`：受入を取り消した。
    Acceptance {
        id: AcceptanceId,
        reason: Option<TextId>,
        act: Act,
    },
    /// `achievements`：達成を取り消した。
    Achievement {
        id: AchievementId,
        reason: Option<TextId>,
        act: Act,
    },
    /// `reports`：差し戻したか、受入を取り消した。
    Report {
        id: ReportId,
        kind: ReturnKind,
        reason: TextId,
        act: Act,
    },
    /// `proxy_reviews`：判断した人が確かめた。
    Proxy {
        id: ProxyId,
        result: Reviewed,
        reason: Option<TextId>,
        act: Act,
    },
}

// ---- 結び付き ----

/// 二つの対象の、今の結び付き。同じ組は一つだけ。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Edge {
    /// `project_links`
    Project { project: ProjectId, obj: Obj },
    /// `question_links`。文書には結べない。
    Question { question: QuestionId, on: Node },
    /// `task_goals`
    TaskGoal { task: TaskId, goal: GoalId },
    /// `task_dependencies`。`into` があれば取り込み待ち（`integrated`）で、登録した時の
    /// 取り込み先。なければ完了待ち（`done`）。
    Dependency {
        task: TaskId,
        on: TaskId,
        into: Option<TextId>,
    },
}
