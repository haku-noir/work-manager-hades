//! 断る理由。人が書いた文章は持たず、対象は参照だけで示す（WMH-17）。

use alloc::vec::Vec;

use crate::{
    caller::InPerson,
    ids::*,
    names::names,
    refs::{Kind, Obj},
    rows::{ReportState, Right},
};

names! {
    /// 断る理由の記号。
    Code {
        InvalidInput = "invalid_input",
        NotFound = "not_found",
        Withheld = "withheld",
        NotPermitted = "not_permitted",
        NeedsPerson = "needs_person",
        Blocked = "blocked",
        Conflict = "conflict",
        Unavailable = "unavailable",
    }
    /// 足りない項目。
    Input {
        As = "as",
        Source = "source",
        Name = "name",
        AdminName = "admin_name",
        Title = "title",
        DerivedFrom = "derived_from",
        Right = "right",
        MayDelegate = "may_delegate",
        OnBehalfOf = "on_behalf_of",
        Target = "target",
        Ai = "ai",
        Requester = "requester",
        Purpose = "purpose",
        Conditions = "conditions",
        Inputs = "inputs",
        Reason = "reason",
        On = "on",
        Keep = "keep",
        Summary = "summary",
        Body = "body",
        Corrects = "corrects",
        Executor = "executor",
        Expect = "expect",
        Criteria = "criteria",
        Criterion = "criterion",
        Assignee = "assignee",
        Evidence = "evidence",
        To = "to",
        Text = "text",
        Options = "options",
        Recommended = "recommended",
        Targets = "targets",
        Links = "links",
        Questions = "questions",
        GroupTitle = "group_title",
        PersonOnly = "person_only",
        Items = "items",
        Choice = "choice",
        Condition = "condition",
        Kind = "kind",
        Place = "place",
        Into = "into",
        Checks = "checks",
        Artifacts = "artifacts",
        MadeFrom = "made_from",
        State = "state",
        ReplacedBy = "replaced_by",
    }
    /// 次にできること。
    Next {
        AsOption = "--as",
        Show = "show",
        BackupCreate = "backup create",
        TaskEdit = "task edit",
        TaskReturn = "task return",
        TaskCorrect = "task correct",
        AcceptMeetsCurrent = "task accept --meets-current",
        GrantGive = "grant give",
        GoalEdit = "goal edit",
        GoalAssess = "goal assess",
        RunReport = "run report",
        QuestionWithdraw = "question withdraw",
        ConcludeForOldTarget = "question conclude --for-old-target",
        RunSettle = "run settle",
        CancelEndRuns = "task cancel --end-runs",
    }
}

/// 依頼に足りないもの。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Lack {
    pub requester: bool,
    pub purpose: bool,
    pub conditions: bool,
}

impl Lack {
    pub fn inputs(self) -> Vec<Input> {
        let all = [
            (self.requester, Input::Requester),
            (self.purpose, Input::Purpose),
            (self.conditions, Input::Conditions),
        ];
        let lacking = all.into_iter().filter(|(lacks, _)| *lacks);
        lacking.map(|(_, input)| input).collect()
    }
}

/// 目標に取り組むのに足りないもの。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GoalLack {
    pub requester: bool,
    pub assignee: bool,
    pub criteria: bool,
}

impl GoalLack {
    pub fn inputs(self) -> Vec<Input> {
        let all = [
            (self.requester, Input::Requester),
            (self.assignee, Input::Assignee),
            (self.criteria, Input::Criteria),
        ];
        let lacking = all.into_iter().filter(|(lacks, _)| *lacks);
        lacking.map(|(_, input)| input).collect()
    }
}

/// 操作に要る権利。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Needed {
    /// 権利の要る対象の種類。
    pub on: Kind,
    /// どれか一つがあればよい。任せる権利では決まらない操作なら、空。
    pub rights: &'static [Right],
    /// さらに任せてよいとされていることが要る。
    pub to_pass: bool,
    /// 任せてもらう相手。決定権者で、`answer` では宛先。読む相手に送れるときだけある（WMH-17）。
    pub root: Option<ActorId>,
}

/// 断る理由。記号、決まりの番号、足りない項目、次にできることは、これで決まる。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    /// 要る項目がない。操作する人がない、題が空、代理の記録に発端がない、など。
    Missing(Input),
    /// 項目が、対象か、ほかの項目に合わない。文書に `accept` を任せる、など。
    Unfit(Input),
    /// 環境変数で人が渡された。
    PersonByEnvironment,
    /// 環境変数で渡された操作する人を、引数で替えた。
    OtherActor,
    /// 環境変数で渡された読む相手を、引数で替えた。
    OtherReader,
    /// その種別のActorには使えない読む相手。
    ReaderNotAllowed,
    /// 活動を終えたActorが操作したか、その判断を記録しようとした。
    Retired,
    /// 代理で記録できるのは、エージェントが、人の判断か実行を記録するときだけ。
    ProxyNotAllowed,
    /// 会話の値が読めない。
    ConversationUnreadable,
    NotFound,
    /// 読む相手に送れない。
    Withheld,
    /// 形が正しくない `wmh:` の参照を、内容の元に挙げた。
    MalformedOrigin,
    /// Actorか実行を、内容の元に挙げた。実行の内容は、報告を挙げる。
    OriginNotAllowed,
    /// 公開範囲を持たない対象。実行はTaskの値に従い、Actorは名前ごとに値を持つ。
    NoAudience,
    /// 人が本人として行う操作。
    NeedsPerson,
    /// 公開範囲を緩めるのは、人が本人として行う。
    NeedsPersonToLoosen,
    /// 結んだ記録への当てはめを明記できるのは、人が判断したときだけ。
    NeedsPersonToLink,
    /// 控えをほかの場所へ書くのは、人が本人として行う。
    NeedsPersonToCopy,
    /// すべての本文の書き出しと、控えから戻すことは、人が本人として行う。
    NeedsPersonForAll,
    /// 読む相手にプロバイダを挙げたので、人を名乗っても、本人とはみなさない。
    ForProvider(InPerson),
    /// 環境変数の読む相手が人でないので、人として変更できない。
    PersonInAiEnv,
    /// 環境変数の読む相手が人でないので、最初の管理者を作れない。
    AdminInAiEnv,
    /// 自分の結果への許可を、許される本人か、本人が任せた相手が代理で記録しようとした。
    PermitRecorder,
    /// 自動処理は判断できない。
    AutomationCannotDecide,
    /// 管理者だけができる。
    NotAdmin,
    /// 要る権利を任されていないか、さらに任せてよいとされていない。
    NotEntrusted(Needed),
    /// 今の決定権者だけができる。
    NotOwner,
    /// 担当ではない。
    NotAssignee,
    /// 実行した本人でも、担当でもない。
    NotExecutor,
    /// 自分の結果への許可を出せる人ではない。
    PermitNotAllowed,
    /// 読んだ後に変わった。
    Changed {
        now: Rev,
    },
    /// 管理者は人に限る。
    AdminNotPerson,
    /// 管理者がいなくなる。
    LastAdmin,
    /// 親子が循環する。
    Cycle,
    /// 依頼に要るものが、そろっていない。
    NotReady(Lack),
    /// 目標に取り組むのに要るものが、そろっていない。取り組み中になくす直しも同じ。
    GoalNotReady(GoalLack),
    /// 今の状態では、その操作ができない。結ぶ相手が、もう終わっているときも同じ。
    WrongState,
    /// 相手の側から結ばれたものだけが妨げで、どれも、読む相手に送れない。送れないものを通ってだけ循環するときも同じ。
    /// あることを示さないように、答えは [`Reason::WrongState`] と少しも変えない（WMH-17）。
    HiddenBlocks,
    /// 依頼者は、一度決めたら変えられない。
    RequesterFixed,
    /// 動いている実行がある。
    RunActive,
    /// 動いている実行があるので、次の実行を始められない。
    AlreadyRunning,
    /// 先のTask、問いの答え、外部の都合を待っていて、実行を始められない。
    StillWaiting,
    /// 取り込みを待つ先のTaskの、受け入れた報告に、成果物がない。待っても、始められない。
    NothingToIntegrate,
    /// 中止するTaskに、動いている実行が残っている。
    RunsLeft,
    /// 実行の結果は、訂正では変えられない。直し方は、報告の今の状態で決まる。受入待ちなら差し戻し、受け入れて
    /// あれば受入の取り消し、ほかは、新しい報告。
    ResultFixed(ReportState),
    /// もう訂正してある。直すなら、その訂正を直す。
    AlreadyCorrected,
    /// Taskが今指している、受入待ちの報告ではない。
    OtherReport,
    /// 報告が古い版で行われていて、今の条件も満たすと示していない。
    OldVersion,
    /// 作業中に入った後にTaskの版が変わったのに、どの版の報告かが示されていない。
    VersionMoved,
    /// 動いている実行か、訂正する報告とは、違う版への報告だと示した。
    OtherVersion,
    /// 完了していない子がある。
    ChildrenOpen,
    /// エージェントが、許可なしに、自分が実行した結果か、自分が記録した報告を受け入れようとした。
    OwnResult,
    /// 「満たした」の根拠に挙げた報告に、今も有効な受入がない。
    EvidenceNotAccepted,
    /// 「満たした」の根拠に挙げたものの、本文か実体が失われている。
    EvidenceLost,
    /// 条件に必要な子が、達成されていない。
    ChildNotAchieved,
    /// 「満たした」と確かめていない条件か、確かめ直す条件がある。どれかは [`Reject::criteria`] に示す。
    CriteriaUnmet,
    /// Taskのない成果物を、登録した人ではない。
    NotRegistrant,
    /// 質問した側ではない。
    NotAsker,
    /// 決める問いの答えを、質問した側が確定しようとした。
    AskerCannotConclude,
    /// 決める問いの、宛先でも、宛先が認めた相手でもない。
    NotConcluder,
    /// 宛先本人が確定した答えを、ほかの相手が取り消そうとした。
    ConcludedByAsked,
    /// 尋ねた後に、対象に新しい版が出た。
    TargetChanged,
    /// 宛先ではない。「本人が答える」の印を外せるのは、宛先だけ。
    NotAsked,
    /// 「本人が答える」問いへの回答と確定、その印を外すことは、宛先が、代理の記録を使わずに行う。
    AskedOnly,
    /// 満たしようのない依存。先のTaskが中止されているか、取り込み先の予定がない。
    Unmeetable,
    /// もう結んである。
    AlreadyTied,
    /// 外そうとした、依存、待つ理由、親がない。
    NotTied,
    /// 一緒に緩める記録に、まだ送れないほかの元がある。
    SourceStillClosed,
    /// 領域には、もう対象がある。
    NotEmpty,
    /// 活動を終えたActorには任せられない。
    RetiredActor,
    /// 任せる本人か、権利の元の持ち主に任せた。
    AlreadyHolds,
    /// 同じものを、もう任せている。
    AlreadyGiven,
    /// 判断したとされた本人ではない。代理の記録を確かめるのは、その本人だけ。
    NotJudge,
    /// 代理の記録は、もう確かめてある。
    AlreadyReviewed,
    /// もう取り消してある。
    AlreadyEnded,
    /// 消す文章がない。
    NothingToErase,
    /// 人は、許可がなくても自分の結果を受け入れてよい。自動処理は受け入れられない。
    PermitNotNeeded,
}

impl Reason {
    /// ほかの対象が妨げになる理由か。どれも示していなければ、すべて送れない（WMH-17）。
    fn names_blockers(self) -> bool {
        matches!(
            self,
            Self::StillWaiting
                | Self::ChildrenOpen
                | Self::RunsLeft
                | Self::AlreadyCorrected
                | Self::OwnResult
                | Self::ChildNotAchieved
                | Self::EvidenceNotAccepted
                | Self::EvidenceLost
        )
    }

    fn facts(self) -> (Code, Option<u8>, &'static [Next]) {
        use Code::*;
        match self {
            // 発端は、代理の記録のときにだけ必ず要る
            Self::Missing(Input::Source) => (InvalidInput, Some(25), &[]),
            Self::Missing(_) | Self::Unfit(_) => (InvalidInput, None, &[]),
            Self::PersonByEnvironment => (InvalidInput, None, &[Next::AsOption]),
            Self::NoAudience => (InvalidInput, None, &[]),
            Self::NeedsPersonToLoosen => (NeedsPerson, Some(26), &[]),
            Self::NeedsPersonToLink => (NeedsPerson, None, &[]),
            Self::SourceStillClosed => (Blocked, Some(26), &[]),
            Self::MalformedOrigin | Self::OriginNotAllowed => (InvalidInput, Some(26), &[]),
            Self::OtherActor | Self::OtherReader => (NotPermitted, Some(40), &[]),
            Self::ReaderNotAllowed => (NotPermitted, Some(17), &[]),
            Self::Retired
            | Self::NotAdmin
            | Self::NotEntrusted(_)
            | Self::NotOwner
            | Self::NotAssignee
            | Self::NotExecutor => (NotPermitted, Some(8), &[]),
            Self::ProxyNotAllowed | Self::NotJudge => (NotPermitted, Some(25), &[]),
            Self::AlreadyReviewed => (Blocked, Some(25), &[]),
            Self::ConversationUnreadable => (Unavailable, Some(33), &[]),
            Self::NotFound => (NotFound, None, &[]),
            Self::Withheld => (Withheld, Some(17), &[]),
            Self::NeedsPerson => (NeedsPerson, Some(25), &[]),
            Self::NeedsPersonToCopy => (NeedsPerson, Some(41), &[Next::BackupCreate]),
            Self::NeedsPersonForAll => (NeedsPerson, Some(41), &[]),
            Self::ForProvider(what) => what.reason().facts(),
            Self::PersonInAiEnv | Self::AdminInAiEnv => (NeedsPerson, Some(40), &[]),
            Self::PermitRecorder => (NeedsPerson, Some(22), &[]),
            Self::PermitNotAllowed => (NotPermitted, Some(22), &[]),
            Self::PermitNotNeeded => (Blocked, Some(22), &[]),
            Self::AutomationCannotDecide => (NotPermitted, Some(23), &[]),
            Self::Changed { .. } => (Conflict, Some(11), &[Next::Show]),
            Self::AdminNotPerson | Self::LastAdmin => (Blocked, Some(24), &[]),
            Self::Cycle => (Blocked, Some(5), &[]),
            Self::NotReady(_) => (Blocked, Some(18), &[Next::TaskEdit]),
            Self::GoalNotReady(_) => (Blocked, Some(18), &[Next::GoalEdit]),
            Self::WrongState | Self::HiddenBlocks => (Blocked, Some(18), &[]),
            Self::RunActive => (Blocked, Some(2), &[Next::RunSettle]),
            Self::AlreadyRunning => (Blocked, Some(19), &[Next::RunReport, Next::RunSettle]),
            Self::StillWaiting | Self::NothingToIntegrate => (Blocked, Some(15), &[]),
            Self::RunsLeft => (Blocked, Some(2), &[Next::RunSettle, Next::CancelEndRuns]),
            Self::ResultFixed(ReportState::Pending) => (Blocked, Some(13), &[Next::TaskReturn]),
            Self::ResultFixed(ReportState::Accepted) => (Blocked, Some(13), &[Next::TaskCorrect]),
            Self::ResultFixed(_) => (Blocked, Some(13), &[Next::RunReport]),
            Self::AlreadyCorrected => (Blocked, Some(13), &[Next::Show]),
            Self::OtherReport => (Blocked, Some(1), &[Next::Show]),
            Self::OldVersion => (
                Blocked,
                Some(1),
                &[Next::AcceptMeetsCurrent, Next::TaskReturn],
            ),
            Self::VersionMoved => (Conflict, Some(1), &[Next::Show, Next::RunReport]),
            Self::OtherVersion => (Conflict, Some(1), &[Next::Show]),
            Self::ChildrenOpen => (Blocked, Some(4), &[]),
            Self::OwnResult => (NotPermitted, Some(22), &[Next::GrantGive]),
            Self::EvidenceNotAccepted | Self::EvidenceLost | Self::ChildNotAchieved => {
                (Blocked, Some(6), &[])
            }
            Self::CriteriaUnmet => (Blocked, Some(6), &[Next::GoalAssess]),
            Self::NotRegistrant => (NotPermitted, Some(8), &[]),
            Self::NotAsker => (NotPermitted, Some(8), &[]),
            Self::AskerCannotConclude => (NotPermitted, Some(21), &[Next::QuestionWithdraw]),
            Self::NotConcluder | Self::ConcludedByAsked => (NotPermitted, Some(21), &[]),
            Self::TargetChanged => (Conflict, Some(1), &[Next::Show, Next::ConcludeForOldTarget]),
            Self::NotAsked => (NotPermitted, Some(21), &[]),
            Self::AskedOnly => (NeedsPerson, Some(25), &[]),
            Self::Unmeetable => (Blocked, Some(16), &[]),
            Self::RequesterFixed
            | Self::AlreadyTied
            | Self::NotTied
            | Self::NotEmpty
            | Self::RetiredActor
            | Self::AlreadyHolds
            | Self::AlreadyGiven
            | Self::AlreadyEnded
            | Self::NothingToErase => (Blocked, None, &[]),
        }
    }
}

/// 断った結果。何も変えない。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reject {
    pub reason: Reason,
    /// 断る原因になった対象。
    pub refs: Vec<(Obj, Option<Ver>)>,
    /// 満たしていない条件。[`Reason::CriteriaUnmet`] のときだけある。
    pub criteria: Vec<CriterionId>,
}

impl Reject {
    /// どれも示していなければ、渡された対象 `on` を示す。渡されたものを返すだけなので、送れないものでも
    /// よい（WMH-17）。ほかの対象が妨げなら、渡された対象が妨げに見えるので、示さない。
    pub(crate) fn on(mut self, on: Obj) -> Self {
        if self.refs.is_empty() && !self.reason.names_blockers() {
            self.refs.push((on, None));
        }
        self
    }

    pub fn code(&self) -> Code {
        self.reason.facts().0
    }

    /// `docs/detail.md` の9章の番号。
    pub fn rule(&self) -> Option<u8> {
        self.reason.facts().1
    }

    pub fn missing(&self) -> Vec<Input> {
        match self.reason {
            Reason::Missing(input) => [input].into(),
            Reason::NotReady(lack) => lack.inputs(),
            Reason::GoalNotReady(lack) => lack.inputs(),
            _ => Vec::new(),
        }
    }

    pub fn next(&self) -> &'static [Next] {
        self.reason.facts().2
    }
}

/// 操作を終えられなかった理由。どれも、何も変えない。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Stop<E> {
    Reject(Reject),
    /// 読み出しに失敗した。
    Read(E),
    /// 続けられない。保存の内容が壊れているか、渡されたIDが重なっている。
    Broken(&'static str),
}

impl<E> From<E> for Stop<E> {
    fn from(error: E) -> Self {
        Self::Read(error)
    }
}

impl Reason {
    pub(crate) fn stop<E>(self) -> Stop<E> {
        self.about(Vec::new())
    }

    /// 満たしていない条件を示して断る。
    pub(crate) fn of<E>(self, criteria: Vec<CriterionId>) -> Stop<E> {
        Stop::Reject(Reject {
            reason: self,
            refs: Vec::new(),
            criteria,
        })
    }

    pub(crate) fn about<E>(self, refs: Vec<(Obj, Option<Ver>)>) -> Stop<E> {
        let criteria = Vec::new();
        Stop::Reject(Reject {
            reason: self,
            refs,
            criteria,
        })
    }
}
