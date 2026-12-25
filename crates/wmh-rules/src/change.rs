//! 一つの操作の結果。保存の側は、これを順に当て、一度に確定する。

use alloc::{string::String, vec::Vec};

use crate::{
    audience::Audience,
    ids::*,
    names::names,
    refs::{Kind, Obj},
    rows::*,
};

names! {
    /// `texts` の行が、対象のどの項目か。
    Field {
        Title = "title",
        /// Actorの名前。
        Name = "name",
        Summary = "summary",
        Outcome = "outcome",
        Purpose = "purpose",
        Scope = "scope",
        OutOfScope = "out_of_scope",
        Criterion = "criterion",
        Condition = "condition",
        IntegrateInto = "integrate_into",
        QuestionText = "text",
        OptionLabel = "option_label",
        OptionText = "option_text",
        RecommendedReason = "recommended_reason",
        GroupTitle = "group_title",
        DeferredUntil = "deferred_until",
        Answer = "answer",
        Conclusion = "conclusion",
        ConclusionScope = "conclusion_scope",
        Body = "body",
        Checked = "checked",
        Unchecked = "unchecked",
        /// 受入条件を、どう確かめたか。
        How = "how",
        ArtifactKind = "artifact_kind",
        Place = "place",
        Digest = "digest",
        Wait = "wait",
        Reason = "reason",
        Note = "note",
        /// 参照の中の、パスや見出しなど。
        Reference = "reference",
        /// 先のTask。`link` の履歴だけに付ける。
        Dependency = "dependency",
        /// 内容の元。`link` の履歴だけに付ける。
        DerivedFrom = "derived_from",
    }
    /// 履歴の種類。
    EventKind {
        Created = "created",
        Version = "version",
        State = "state",
        /// 題、要点、名前が変わった。
        Edited = "edited",
        Run = "run",
        Answer = "answer",
        Acceptance = "acceptance",
        Assessment = "assessment",
        Assignment = "assignment",
        Rights = "rights",
        Link = "link",
        Integration = "integration",
        Visibility = "visibility",
        Replaced = "replaced",
        Redacted = "redacted",
        Lost = "lost",
    }
    /// 知らせの記号。
    WarningCode {
        OlderVersion = "older_version",
        UsedBy = "used_by",
        NotAccepted = "not_accepted",
        StricterApplied = "stricter_applied",
        CiteSource = "cite_source",
        ValueFileFailed = "value_file_failed",
        BackupNoteFailed = "backup_note_failed",
        RevokeSecret = "revoke_secret",
        /// 代わりに記録したので、本人の確かめを待っている。
        ProxyUnreviewed = "proxy_unreviewed",
    }
}

/// `texts` の行。書いた人、時刻、操作IDは [`Outcome::act`] のもの。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewText {
    pub id: TextId,
    pub of: Obj,
    pub field: Field,
    pub body: String,
    /// 文章だけの値。なければ、対象の値に従う。値を持たないActorの文章では、制限しない。
    pub audience: Option<Audience>,
}

/// 対象の状態。返事と履歴に、名前で書く。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Life(Life),
    Goal(GoalState),
    Question(QuestionState),
    Task(TaskState),
    Run(RunState),
    Report(ReportState),
    Artifact(Availability),
    Doc(DocState),
}

impl State {
    /// 資料として、今も使えるか。採用する前のもの、やめたか置き換えたもの、失われたものは使えない。失敗の記録の
    /// ように、受入の対象にならない報告（`recorded`）は、事実の資料として使える。
    pub(crate) fn is_in_use(self) -> bool {
        match self {
            Self::Life(own) => own == Life::Active,
            Self::Goal(own) => matches!(own, GoalState::Active | GoalState::Achieved),
            Self::Question(own) => own == QuestionState::Resolved,
            Self::Task(own) => !matches!(own, TaskState::Draft | TaskState::Cancelled),
            Self::Run(_) => true,
            Self::Report(own) => matches!(own, ReportState::Accepted | ReportState::Recorded),
            Self::Artifact(own) => own != Availability::Lost,
            Self::Doc(own) => own == DocState::Current,
        }
    }

    /// 種類ごとの、状態の名前から作る。
    pub fn from_name(kind: Kind, name: &str) -> Option<Self> {
        Some(match kind {
            Kind::Project | Kind::Actor => Self::Life(Life::from_name(name)?),
            Kind::Goal => Self::Goal(GoalState::from_name(name)?),
            Kind::Question => Self::Question(QuestionState::from_name(name)?),
            Kind::Task => Self::Task(TaskState::from_name(name)?),
            Kind::Run => Self::Run(RunState::from_name(name)?),
            Kind::Report => Self::Report(ReportState::from_name(name)?),
            Kind::Artifact => Self::Artifact(Availability::from_name(name)?),
            Kind::Doc => Self::Doc(DocState::from_name(name)?),
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Life(state) => state.name(),
            Self::Goal(state) => state.name(),
            Self::Question(state) => state.name(),
            Self::Task(state) => state.name(),
            Self::Run(state) => state.name(),
            Self::Report(state) => state.name(),
            Self::Artifact(state) => state.name(),
            Self::Doc(state) => state.name(),
        }
    }
}

/// 履歴に残す、前と後の値。文章は `texts` に残る行を指し、ここには入れない。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Value {
    State(State),
    Version(Ver),
    Text(TextId),
    Obj(Obj),
    Audience(Audience),
    Flag(bool),
    /// 権利か許可の行。`link` で足したか外した、参照の行。
    Record(Ulid),
}

/// `events` の行。した人、判断した人、時刻、発端、操作IDは [`Outcome::act`] のもの。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Event {
    pub kind: EventKind,
    pub obj: Obj,
    pub version: Option<Ver>,
    pub field: Option<Field>,
    pub from: Option<Value>,
    pub to: Option<Value>,
    pub reason: Option<TextId>,
}

impl Event {
    pub(crate) fn new(kind: EventKind, obj: Obj) -> Self {
        Self {
            kind,
            obj,
            version: None,
            field: None,
            from: None,
            to: None,
            reason: None,
        }
    }
}

/// 変更。並びの順に当てる。
///
/// 対象、文章、参照は互いに指し合うので、指す先の行があるかは、すべてを当ててから確かめる。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    Text(NewText),
    /// 対象を作る。
    Make(Object),
    /// 対象の今の状態を置き換える。更新日時も、この操作のものになる。
    Put(Row),
    /// 更新番号だけを進める。更新日時も内容も変えない。相手の側から
    /// 結ばれただけのもの（子が増えたか減った親、報告が訂正されたTask）に使う。
    Bump(Obj, Rev),
    Add(Fixed),
    End(End),
    Link(Edge),
    Unlink(Edge),
    Event(Event),
}

/// 返事に出す、変わった対象。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Item {
    pub obj: Obj,
    pub state: State,
    pub version: Option<Ver>,
    pub rev: Rev,
    /// 新しく作ったか。
    pub made: bool,
}

impl Object {
    pub(crate) fn item(&self, made: bool) -> Item {
        let (state, version) = match self {
            Self::Project(own) => (State::Life(own.now.state), None),
            Self::Actor(own) => (State::Life(own.now.state), None),
            Self::Goal(own) => (State::Goal(own.now.state), own.now.version.now),
            Self::Question(own) => (State::Question(own.now.state), own.now.version.now),
            Self::Task(own) => (State::Task(own.now.state), own.now.version.now),
            Self::Run(own) => (State::Run(own.now.state), None),
            Self::Report(own) => (State::Report(own.now.state), None),
            Self::Artifact(own) => (State::Artifact(own.now.availability), own.now.version.now),
            Self::Doc(own) => (State::Doc(own.now.state), own.now.version.now),
        };
        let (obj, rev) = (self.obj(), self.rev());
        Item {
            obj,
            state,
            version,
            rev,
            made,
        }
    }
}

/// 知らせ。文は、記号と参照だけから作る。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Warning {
    pub code: WarningCode,
    pub obj: Option<(Obj, Option<Ver>)>,
}

/// 一つの操作の結果。`changes` のほかは `requests` にも残し、再送の返事を作る。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Outcome {
    pub act: Act,
    pub changes: Vec<Change>,
    /// 変わった対象のうち、操作の前に読む相手が読めたものと、この操作で作ったもの。
    pub items: Vec<Item>,
    /// 公開範囲を変える操作で、一緒に変わった、操作の前から読む相手に送れないものの件数。ほかの操作では、
    /// 送れないものが変わっても、いつも0にする。変えずに試すだけで、送れないものがあることが分かるため（WMH-17）。
    pub withheld: usize,

    /// `grant give` で作った権利か許可のID。
    pub grant: Option<Ulid>,
    pub warnings: Vec<Warning>,
}
