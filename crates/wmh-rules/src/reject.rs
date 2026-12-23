//! 断る理由。人が書いた文章は持たず、対象は参照だけで示す（WMH-17）。

use alloc::vec::Vec;

use crate::{ids::*, names::names, refs::Obj};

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
    }
    /// 次にできること。
    Next {
        AsOption = "--as",
        Show = "show",
        BackupCreate = "backup create",
        TaskEdit = "task edit",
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
    /// 代理で記録できるのは、エージェントが、人の判断を記録するときだけ。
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
    /// 自分の結果への許可を、許される本人か、本人が任せた相手が代理で記録しようとした。
    PermitRecorder,
    /// 自動処理は判断できない。
    AutomationCannotDecide,
    /// 管理者だけができる。
    NotAdmin,
    /// その権利を任されていない。または、さらに任せてよいとされていない。
    NotEntrusted,
    /// 今の決定権者だけができる。
    NotOwner,
    /// 担当ではない。
    NotAssignee,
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
    /// 今の状態では、その操作ができない。結ぶ相手が、もう終わっているときも同じ。
    WrongState,
    /// 依頼者は、一度決めたら変えられない。
    RequesterFixed,
    /// 動いている実行がある。
    RunActive,
    /// 満たしようのない依存。先のTaskが中止されているか、取り込み先の予定がない。
    Unmeetable,
    /// もう結んである。
    AlreadyTied,
    /// 外そうとした依存か待つ理由がない。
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
    /// もう取り消してある。
    AlreadyEnded,
    /// 消す文章がない。
    NothingToErase,
    /// 人は、許可がなくても自分の結果を受け入れてよい。自動処理は受け入れられない。
    PermitNotNeeded,
}

impl Reason {
    fn facts(self) -> (Code, Option<u8>, Option<Next>) {
        use Code::*;
        match self {
            // 発端は、代理の記録のときにだけ必ず要る
            Self::Missing(Input::Source) => (InvalidInput, Some(25), None),
            Self::Missing(_) | Self::Unfit(_) => (InvalidInput, None, None),
            Self::PersonByEnvironment => (InvalidInput, None, Some(Next::AsOption)),
            Self::NoAudience => (InvalidInput, None, None),
            Self::NeedsPersonToLoosen => (NeedsPerson, Some(26), None),
            Self::NeedsPersonToLink => (NeedsPerson, None, None),
            Self::SourceStillClosed => (Blocked, Some(26), None),
            Self::MalformedOrigin | Self::OriginNotAllowed => (InvalidInput, Some(26), None),
            Self::OtherActor | Self::OtherReader => (NotPermitted, Some(40), None),
            Self::ReaderNotAllowed => (NotPermitted, Some(17), None),
            Self::Retired
            | Self::NotAdmin
            | Self::NotEntrusted
            | Self::NotOwner
            | Self::NotAssignee => (NotPermitted, Some(8), None),
            Self::ProxyNotAllowed => (NotPermitted, Some(25), None),
            Self::ConversationUnreadable => (Unavailable, Some(33), None),
            Self::NotFound => (NotFound, None, None),
            Self::Withheld => (Withheld, Some(17), None),
            Self::NeedsPerson => (NeedsPerson, Some(25), None),
            Self::NeedsPersonToCopy => (NeedsPerson, Some(41), Some(Next::BackupCreate)),
            Self::NeedsPersonForAll => (NeedsPerson, Some(41), None),
            Self::PermitRecorder => (NeedsPerson, Some(22), None),
            Self::PermitNotAllowed => (NotPermitted, Some(22), None),
            Self::PermitNotNeeded => (Blocked, Some(22), None),
            Self::AutomationCannotDecide => (NotPermitted, Some(23), None),
            Self::Changed { .. } => (Conflict, Some(11), Some(Next::Show)),
            Self::AdminNotPerson | Self::LastAdmin => (Blocked, Some(24), None),
            Self::Cycle => (Blocked, Some(5), None),
            Self::NotReady(_) => (Blocked, Some(18), Some(Next::TaskEdit)),
            Self::WrongState => (Blocked, Some(18), None),
            Self::RunActive => (Blocked, Some(2), None),
            Self::Unmeetable => (Blocked, Some(16), None),
            Self::RequesterFixed
            | Self::AlreadyTied
            | Self::NotTied
            | Self::NotEmpty
            | Self::RetiredActor
            | Self::AlreadyHolds
            | Self::AlreadyGiven
            | Self::AlreadyEnded
            | Self::NothingToErase => (Blocked, None, None),
        }
    }
}

/// 断った結果。何も変えない。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reject {
    pub reason: Reason,
    /// 断る原因になった対象。
    pub refs: Vec<(Obj, Option<Ver>)>,
}

impl Reject {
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
            _ => Vec::new(),
        }
    }

    pub fn next(&self) -> Option<Next> {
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

    pub(crate) fn about<E>(self, refs: Vec<(Obj, Option<Ver>)>) -> Stop<E> {
        Stop::Reject(Reject { reason: self, refs })
    }
}
