//! 断る理由と、その文。文には、対象の題や中身、渡された値を入れない（WMH-17）。

use std::borrow::Cow;

use wmh_rules::Op;
use wmh_rules::change::WarningCode;
use wmh_rules::ids::Ver;
use wmh_rules::refs::{Kind, Obj};
use wmh_rules::reject::{Input, Needed, Reason, Reject, Stop};
use wmh_rules::rows::{ReportState, Right};
use wmh_store::{ChangeError, ConfigError, StoreError, Trouble};

use crate::about::about;
use crate::args::way;
use crate::ops::Operation;
use crate::reply::reference;

#[derive(Debug)]
pub struct Refusal {
    pub code: &'static str,
    pub message: String,
    /// `docs/detail.md` の9章の番号
    pub rule: Option<u8>,
    /// 足りない項目の名前か、満たしていない条件のIDと、説明
    pub missing: Vec<(Cow<'static, str>, String)>,
    pub next: Vec<&'static str>,
    pub refs: Vec<String>,
    /// 領域が決まる前に断ったか。返事の `space` を `null` にする
    pub before_space: bool,
    /// 変更を断り、何も保存していないと、人向けの文で示すか
    pub kept: bool,
}

impl Refusal {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            rule: None,
            missing: Vec::new(),
            next: Vec::new(),
            refs: Vec::new(),
            before_space: false,
            kept: false,
        }
    }

    /// 渡された対象のために断る。送れない対象の版は、合うかどうかが分からないように、付けずに渡す（WMH-17）
    pub fn on(reason: Reason, on: Obj, version: Option<Ver>) -> Self {
        let refs = vec![(on, version)];
        Reject {
            reason,
            refs,
            criteria: Vec::new(),
        }
        .into()
    }

    pub fn invalid(message: impl Into<String>) -> Self {
        Self::new("invalid_input", message)
    }

    /// 場所か設定が決まらない。直せば、同じ操作IDで送り直せる
    pub fn no_place(message: impl Into<String>) -> Self {
        Self {
            before_space: true,
            ..Self::new("unavailable", message)
        }
    }

    /// 必ず要る項目がない
    pub fn lacking(field: &'static str, message: &str, hint: impl Into<String>) -> Self {
        Self {
            missing: vec![(field.into(), hint.into())],
            ..Self::invalid(message)
        }
    }

    /// 足りない項目に、渡し方を足す。`has` は、その項目を渡されたか
    pub fn with_ways(mut self, operation: &Operation, has: impl Fn(&str) -> bool) -> Self {
        let inside = operation.unless.filter(|own| {
            let listed = operation.only_json.contains(own);
            listed && has(own)
        });
        for (field, hint) in &mut self.missing {
            let known = [
                operation.texts,
                operation.numbers,
                operation.flags,
                operation.only_json,
            ];
            let known = known.into_iter().flatten().any(|own| own == field);
            let way = match (&**field, inside) {
                (field, Some(list)) if field != list && (known || field == "expect") => {
                    format!("{list} の1件ごとに、{field} を書く")
                }
                ("expect", _) => "--expect <rev> で渡す。rev は、show <対象> で分かる".into(),
                // 足りないのは、ほかの製品のものに添える値
                ("derived_from", _) => {
                    r#"参照に、値を添える。形は {"ref": "<参照>", "ai": {"all": "allow"}, "external": "none"}"#.into()
                }
                ("source", _) => "--source で渡す".into(),
                (field, _) if known => {
                    let own = about(operation.name, field);
                    // どこを見れば分かるかが書いてあれば、それも示す
                    match own.contains("にある") || own.contains("list の") {
                        true => format!("{}（{own}）", way(operation.name, field)),
                        false => way(operation.name, field),
                    }
                }
                _ => continue,
            };
            *hint += &format!("。{way}");
        }
        self
    }

    pub fn exit_code(&self) -> u8 {
        match self.code {
            "invalid_input" | "unsupported" => 2,
            "busy" | "unavailable" => 3,
            "internal" => 4,
            _ => 1,
        }
    }
}

impl From<Reason> for Refusal {
    fn from(reason: Reason) -> Self {
        let refs = Vec::new();
        let criteria = Vec::new();
        Reject {
            reason,
            refs,
            criteria,
        }
        .into()
    }
}

impl From<Reject> for Refusal {
    fn from(reject: Reject) -> Self {
        let missing = reject.missing().into_iter().map(|input| {
            let hint = match (reject.reason, input) {
                (_, Input::As) => "--as で渡す。人でなければ、WMH_ACTOR でも渡せる".into(),
                (Reason::NotReady(_) | Reason::GoalNotReady(_), _) => {
                    format!("{}がない", label(input))
                }
                _ => format!("{}は必ず要る", label(input)),
            };
            (input.name().into(), hint)
        });
        let mut missing: Vec<_> = missing.collect();
        // 合わない項目も、どれかが分かるように挙げる
        if let Reason::Unfit(input) = reject.reason {
            let hint = match input {
                Input::OnBehalfOf => "answer のときだけ".into(),
                Input::Checks => {
                    "報告する版の受入条件を、1回ずつ挙げる。IDは、作業の show の conditions にある"
                        .into()
                }
                _ => format!("{}を直す", label(input)),
            };
            missing.push((input.name().into(), hint));
        }
        // 満たしていない条件は、IDで挙げる。崩れた根拠は、目標を開くと分かる
        let unmet = reject.criteria.iter().map(|own| {
            let hint = "この条件を確かめていない";
            (own.0.to_string().into(), hint.into())
        });
        missing.extend(unmet);
        Self {
            rule: reject.rule(),
            missing,
            next: reject.next().iter().map(|next| next.name()).collect(),
            refs: reject
                .refs
                .iter()
                .map(|(obj, at)| reference(*obj, *at))
                .collect(),
            ..Self::new(reject.code().name(), sentence(reject.reason))
        }
    }
}

impl From<StoreError> for Refusal {
    fn from(error: StoreError) -> Self {
        let message = error.to_string();
        match error {
            StoreError::Busy => Self::new("busy", message),
            StoreError::Missing => Self {
                next: vec!["init"],
                ..Self::new("unavailable", message)
            },
            StoreError::AlreadyExists => Self::new("blocked", message),
            StoreError::NewerSchema { .. } => Self {
                rule: Some(38),
                ..Self::new("unsupported", message + "。WMHを更新してください")
            },
            StoreError::Resync => Self {
                next: vec!["list", "changes"],
                ..Self::new("resync", message + "。全体を読み直してください")
            },
            StoreError::CannotReapply => Self {
                rule: Some(37),
                next: vec!["backup restore --accept-loss"],
                ..Self::new("blocked", message)
            },
            StoreError::NotAdminThen(admins) => Self {
                rule: Some(41),
                refs: admins
                    .into_iter()
                    .map(|own| reference(own.into(), None))
                    .collect(),
                ..Self::new("not_permitted", message)
            },
            StoreError::Unavailable(_) => Self::new("unavailable", message),
            StoreError::Internal(_) => Self::new("internal", message),
        }
    }
}

impl From<Stop<StoreError>> for Refusal {
    fn from(stop: Stop<StoreError>) -> Self {
        ChangeError::from(stop).into()
    }
}

impl From<ChangeError> for Refusal {
    fn from(error: ChangeError) -> Self {
        match error {
            ChangeError::Refused(reject) => reject.into(),
            ChangeError::Store(error) => error.into(),
            // 件数だけなら、文字列そのものは分からない
            ChangeError::Unconfirmed { count } => Self {
                rule: Some(27),
                next: vec!["redact --dry-run"],
                ..Self::new(
                    "blocked",
                    format!(
                        "当たる所は{count}件。短い文字列は、ほかの所にも当たりやすい。一覧（--dry-run）で確かめてから、件数を --count で渡してください"
                    ),
                )
            },
            ChangeError::ReaderNotHuman => Self {
                rule: Some(17),
                ..Self::new(
                    "not_permitted",
                    "本文を消すときは、読む相手を人にする（--for human）。一覧に、どの所も出るため",
                )
            },
            ChangeError::BackupInUse(place) => Self::new(
                "busy",
                format!(
                    "控え {place} を、ほかの道具が使っている。閉じてから、同じ操作IDで送り直してください"
                ),
            ),
            ChangeError::FileExists => Self::lacking(
                "to",
                "書き出す先に、もうファイルかフォルダがある",
                "まだない名前にする",
            ),
            ChangeError::ReasonHoldsIt => Self::invalid("理由に、消す本文が入っている"),
            ChangeError::OpMismatch => Self {
                rule: Some(10),
                ..Self::new("op_mismatch", "この操作IDは、別の内容で使われている")
            },
        }
    }
}

/// 規則が断った変更。`items` に並べるものの呼び名と、断った後にできることは、操作ごとに違う
pub fn refused(
    operation: &Operation,
    op: &Op,
    error: ChangeError,
    has: impl Fn(&str) -> bool,
) -> Refusal {
    let reason = match &error {
        ChangeError::Refused(reject) => Some(reject.reason),
        _ => None,
    };
    let own = Refusal::from(error);
    let lacking = match reason {
        Some(Reason::NotReady(lack)) => lack.inputs(),
        Some(Reason::GoalNotReady(lack)) => lack.inputs(),
        _ => Vec::new(),
    };
    if !lacking.is_empty() {
        let missing = lacking.into_iter().map(|input| {
            let hint = format!("{}がない。{}", label(input), how_to_give(operation, input));
            (input.name().into(), hint)
        });
        return Refusal {
            missing: missing.collect(),
            next: match op {
                // まだ起票していないので、直す相手がない
                Op::TaskAdd(_) => Vec::new(),
                _ => own.next,
            },
            ..own
        };
    }
    // 起票と一緒にしようとしたことなど、断った後には、いつもの直し方ができないもの
    let other: Option<(&str, &[&'static str])> = match (op, reason) {
        (Op::QuestionAsk(_), Some(Reason::AskerCannotConclude)) => Some((
            "決める問いの答えは、宛先が確定する。conclusion を外して尋ねてください",
            &[],
        )),
        (Op::QuestionAsk(_), Some(Reason::TargetChanged)) => Some((
            "挙げた対象に、もう新しい版が出ている。今の版を挙げてください",
            &["show"],
        )),
        // 取り下げられるのは、答えが決まる前だけ
        (Op::QuestionReopen(_), Some(Reason::AskerCannotConclude)) => Some((
            "決める問いを未解決に戻せるのは、宛先か、宛先が認めた相手。決め直してほしければ、新しく尋ねてください",
            &["question ask"],
        )),
        (Op::Review(_), Some(Reason::RunsLeft)) => Some((
            "依頼を取り消す作業に、動いている実行がある。先に終わらせてください",
            &["run settle"],
        )),
        _ => None,
    };
    if let Some((message, next)) = other {
        return Refusal {
            message: message.into(),
            next: next.into(),
            ..own
        };
    }
    let listed = match op {
        Op::Review(_) => "確かめる記録",
        _ => "確定する問い",
    };
    // 担当なら、権利がなくてもできる操作
    let by_assignee = matches!(
        op,
        Op::GoalAssess(_) | Op::TaskWait(_) | Op::RunSettle(_) | Op::ArtifactIntegrated(_)
    );
    let (message, hint) = match reason {
        Some(Reason::NotEntrusted(_)) if by_assignee => {
            return Refusal {
                message: format!("担当でなければ、{}", own.message),
                ..own
            };
        }
        Some(Reason::Missing(Input::Items)) => {
            (format!("{listed}がない"), format!("{listed}は必ず要る"))
        }
        Some(Reason::Unfit(Input::Items)) => (
            format!("同じ{listed}を、2回以上並べている"),
            format!("{listed}を、1回ずつ並べる"),
        ),
        Some(Reason::Missing(_)) => return own.with_ways(operation, has),
        _ => return own,
    };
    let own = Refusal {
        message,
        missing: vec![(Input::Items.name().into(), hint)],
        ..own
    };
    match reason {
        Some(Reason::Missing(_)) => own.with_ways(operation, has),
        _ => own,
    }
}

/// 依頼か取り組みに足りない項目の渡し方
fn how_to_give(operation: &Operation, input: Input) -> String {
    // 状態を進めるだけの操作では、項目を渡せない
    let (op, first) = match operation.name {
        "task ready" => ("task edit", "task edit の "),
        "goal start" => ("goal edit", "goal edit の "),
        own => (own, ""),
    };
    let way = way(op, input.name());
    match input {
        Input::Requester => {
            format!("依頼した人を、{first}{way}（自分が依頼するなら、自分のID）")
        }
        _ => format!("{first}{way}"),
    }
}

impl From<ConfigError> for Refusal {
    fn from(error: ConfigError) -> Self {
        match error {
            ConfigError::OtherPlace(root) => Self {
                next: vec!["init"],
                ..Self::new(
                    "blocked",
                    format!(
                        "データの根元は、設定ファイルで {} に決まっている。\
                         3製品で同じ場所を使うため、別の場所には作れない",
                        root.display()
                    ),
                )
            },
            other => Self::no_place(other.to_string()),
        }
    }
}

/// 項目の名前
pub fn label(input: Input) -> &'static str {
    match input {
        Input::As => "操作する人の指定",
        Input::Source => "発端",
        Input::Name => "名前",
        Input::AdminName => "管理者の名前",
        Input::Title => "題",
        Input::DerivedFrom => "内容の元の、公開範囲の値",
        Input::Right => "権利",
        Input::MayDelegate => "さらに任せてよいか",
        Input::OnBehalfOf => "誰宛ての問いか",
        Input::Target => "対象",
        Input::Ai => "公開範囲",
        Input::Requester => "依頼者",
        Input::Purpose => "目的",
        Input::Conditions => "受入条件",
        Input::Inputs => "参照する資料",
        Input::Reason => "理由",
        Input::On => "待つ相手",
        Input::Keep => "残すTask",
        Input::Summary => "要点",
        Input::Body => "本文",
        Input::Corrects => "訂正する報告",
        Input::Executor => "実行した人",
        Input::Expect => "読んだときの更新番号",
        Input::Criteria => "達成条件",
        Input::Criterion => "指定した条件",
        Input::Assignee => "担当",
        Input::Evidence => "根拠",
        Input::To => "宛先",
        Input::Text => "本文",
        Input::Options => "選択肢の名前",
        Input::Recommended => "推奨する選択肢の番号",
        Input::Targets => "問いの対象",
        Input::Links => "結ぶ対象",
        Input::Questions => "問い",
        Input::GroupTitle => "組の題",
        Input::PersonOnly => "「本人が答える」の印",
        Input::Items => "並べるもの",
        Input::Choice => "選択肢の番号か本文",
        Input::Condition => "再検討の条件",
        Input::Kind => "種類",
        Input::Place => "場所",
        Input::Into => "取り込み先",
        Input::Checks => "条件ごとの確かめ",
        Input::Artifacts => "成果物",
        Input::MadeFrom => "作った元の版",
        Input::State => "状態",
        Input::ReplacedBy => "後の文書",
    }
}

/// 要る権利と、任せてもらう相手。相手は、読む相手に送れるときだけ渡される（WMH-17）
fn lacking_right(needed: &Needed) -> String {
    let on = match needed.on {
        Kind::Goal => "目標",
        Kind::Task => "作業",
        Kind::Doc => "文書",
        _ => "対象",
    };
    let rights: Vec<_> = needed.rights.iter().map(|own| own.name()).collect();
    let rights = format!("`{}`", rights.join("` か `"));
    let lacks = match (needed.rights, needed.to_pass) {
        ([], _) => "この操作ができる人ではない".into(),
        (_, false) => format!("この操作には、{on}の {rights} の権利が要る"),
        (_, true) => format!(
            "{on}の {rights} を任せるには、自分が、さらに任せてよいと任されている必要がある"
        ),
    };
    let Some(root) = needed.root else {
        return lacks;
    };
    let root = reference(root.into(), None);
    match needed.rights {
        [] => format!("{lacks}。元の持ち主は {root}"),
        [Right::Answer] => {
            format!("{lacks}。宛先（{root}）に、`grant give` で任せてもらってください")
        }
        _ => format!("{lacks}。決定権者（{root}）に、`grant give` で任せてもらってください"),
    }
}

fn sentence(reason: Reason) -> String {
    let text = match reason {
        Reason::Missing(input) => return format!("{}がない", label(input)),
        Reason::Unfit(Input::OnBehalfOf) => "on_behalf_of は、answer を任せるときだけ使える",
        Reason::Unfit(Input::Checks) => "条件ごとの確かめが、報告する版の受入条件に合わない",
        Reason::Unfit(input) => return format!("{}が、対象かほかの項目に合わない", label(input)),
        Reason::NotReady(lack) => {
            let lacking: Vec<_> = lack.inputs().into_iter().map(label).collect();
            return format!("{}がないため、依頼できない", lacking.join("と"));
        }
        Reason::GoalNotReady(lack) => {
            let lacking: Vec<_> = lack.inputs().into_iter().map(label).collect();
            return format!("{}がないため、目標に取り組めない", lacking.join("と"));
        }
        Reason::PersonByEnvironment => "人は環境変数で渡せない。--as で渡してください",
        Reason::OtherActor => {
            "操作する人は、環境変数で渡されている。引数では、ほかの人に替えられない"
        }
        Reason::OtherReader => {
            "読む相手は、環境変数で渡されている。引数では、ほかの相手に替えられない"
        }
        Reason::ReaderNotAllowed => "操作する人の種別では、その読む相手を使えない",
        Reason::Retired => "活動を終えたActorは、操作も判断もできない",
        Reason::ProxyNotAllowed => {
            "代わりに記録できるのは、エージェントが、人の判断か実行を記録するときだけ"
        }
        Reason::ConversationUnreadable => "会話の値のファイルが読めない",
        Reason::NotFound => "対象が存在しない",
        Reason::Withheld => "読む相手に送れない対象がある",
        Reason::MalformedOrigin => "内容の元の参照の形が正しくない",
        Reason::OriginNotAllowed => {
            "Actorと実行は、内容の元に挙げられない。実行の内容は、報告を挙げてください"
        }
        Reason::NoAudience => "この種類の対象は、公開範囲を持たない",
        Reason::NeedsPerson => "人が本人として行う操作",
        Reason::NeedsPersonToLoosen => "公開範囲を緩められるのは、人が本人として行うときだけ",
        Reason::NeedsPersonToLink => "結んだ記録にも当てはめると書けるのは、人が判断したときだけ",
        Reason::NeedsPersonToCopy => "控えをほかの場所へ書けるのは、人が本人として行うときだけ",
        Reason::NeedsPersonForAll => "すべての本文を扱う操作は、人が本人として行うときだけできる",
        Reason::ForProvider(what) => {
            return format!(
                "{}。--for にプロバイダを挙げると、人を名乗っても、本人とはみなさない。--for を付けないか、\
                 human にして行う",
                sentence(what.reason())
            );
        }
        Reason::PersonInAiEnv => {
            "AIに渡す環境（WMH_FOR が human でない）からは、人として変更できない。人は、WMH_FOR のない自分の\
             端末で行う。エージェントが人の判断を記録するなら、エージェントとして名乗り、--decided-by を付ける"
        }
        Reason::AdminInAiEnv => {
            "最初の管理者は人なので、AIに渡す環境（WMH_FOR が human でない）からは作れない。人が、WMH_FOR の\
             ない自分の端末で行う"
        }
        Reason::PermitRecorder => {
            "自分の結果への許可は、許される本人と、本人が任せた相手には記録できない"
        }
        Reason::AutomationCannotDecide => "自動処理は判断できない",
        Reason::NotAdmin => "管理者だけができる",
        Reason::NotEntrusted(needed) => return lacking_right(&needed),
        Reason::NotOwner => "今の決定権者だけができる",
        Reason::NotAssignee => "担当ではない",
        Reason::NotExecutor => "実行した本人でも、担当でもない",
        Reason::PermitNotAllowed => "自分の結果への許可を出せる人ではない",
        Reason::Changed { .. } => "読んだ後に、ほかの操作で変わった。読み直してください",
        Reason::AdminNotPerson => "管理者は人に限る",
        Reason::LastAdmin => "管理者がいなくなる。先に、ほかの人を管理者にしてください",
        Reason::Cycle => "親子か、依存か、文書の置き換えが循環する",
        // 二つの答えは、少しも変えない。読み直しても変わらないのは、送れないものが妨げのことがあるので、同じ操作を
        // 繰り返さずに、人に確かめるよう勧める
        Reason::WrongState | Reason::HiddenBlocks => {
            "今の状態では、その操作ができない。show で今の状態を確かめ、読んだ時から変わって\
             いなければ、人に確かめてください"
        }
        Reason::RequesterFixed => "依頼者は、一度決めたら変えられない",
        Reason::RunActive => "動いている実行がある",
        Reason::AlreadyRunning => "動いている実行があるので、次の実行を始められない",
        Reason::StillWaiting => {
            "先のTask、問いの答え、外部の都合のどれかを待っていて、実行を始められない"
        }
        Reason::NothingToIntegrate => {
            "取り込みを待つ先のTaskの、受け入れた報告に、成果物がない。待っても解けない"
        }
        Reason::RunsLeft => {
            "動いている実行がある。先に終わらせるか、分からなければ end_runs を付けてください"
        }
        Reason::ResultFixed(ReportState::Pending) => {
            "実行の結果は、訂正では変えられない。違っていたら、差し戻してもらってください"
        }
        Reason::ResultFixed(ReportState::Accepted) => {
            "実行の結果は、訂正では変えられない。違っていたら、受入を取り消してもらってください"
        }
        Reason::ResultFixed(_) => {
            "実行の結果は、訂正では変えられない。違っていたら、新しく報告してください"
        }
        Reason::AlreadyCorrected => "もう訂正してある。直すなら、その訂正を直してください",
        Reason::OtherReport => "Taskが今指している、受入待ちの報告ではない",
        Reason::OldVersion => {
            "報告は、今より古い版で行われた。今の条件も満たすと示すか、差し戻してください"
        }
        Reason::VersionMoved => {
            "この作業は、作業中になった後に新しい版が出ている。新しい版を読み直し、\
             <作業>@<版> の形で、どの版の報告かを示してください"
        }
        Reason::OtherVersion => {
            "示した版が、報告する実行の版と違う。版を付けないか、示した版の実行を挙げてください"
        }
        Reason::ChildrenOpen => "完了していない子がある",
        Reason::OwnResult => {
            "自分が実行した結果と、自分が記録した報告は、許可がなければ受け入れられない。\
             管理者、受入を任せられる人、上の対象の決定権者が許せる"
        }
        Reason::EvidenceNotAccepted => {
            "「満たした」の根拠にできる報告は、受け入れられているものだけ"
        }
        Reason::EvidenceLost => "根拠の本文か実体が失われている",
        Reason::ChildNotAchieved => "条件に必要な子の目標が、達成されていない",
        Reason::CriteriaUnmet => "確かめていない条件か、確かめ直す条件がある",
        Reason::NotRegistrant => "この成果物を登録した人ではない",
        Reason::NotAsker => "質問した側ではない",
        Reason::AskerCannotConclude | Reason::NotConcluder => {
            "この問いの答えは、宛先か、宛先が認めた相手が確定する"
        }
        Reason::ConcludedByAsked => "宛先本人が確定した答えは、宛先だけが取り消せる",
        Reason::TargetChanged => "尋ねた後に、対象の新しい版が出ている",
        Reason::NotAsked => "この問いの宛先ではない",
        Reason::AskedOnly => "この問いは、宛先の本人が画面かコマンドで答える",
        Reason::Unmeetable => "満たしようのない依存",
        Reason::AlreadyTied => "もう結んである",
        Reason::NotTied => "外す結び付きがない",
        Reason::SourceStillClosed => "一緒に緩める記録に、まだ送れないほかの元がある",
        Reason::NotEmpty => "領域には、もう対象がある",
        Reason::RetiredActor => "活動を終えたActorには任せられない",
        Reason::AlreadyHolds => "その権利を、もともと持っている相手",
        Reason::AlreadyGiven => "同じものを、もう任せている",
        Reason::NotJudge => "代理の記録を確かめられるのは、判断したとされた本人だけ",
        Reason::AlreadyReviewed => "この代理の記録は、もう確かめてある",
        Reason::AlreadyEnded => "もう取り消してある",
        Reason::NothingToErase => "消す文章がない",
        Reason::PermitNotNeeded => "その相手には、許可が要らないか、許可を出せない",
    };
    text.into()
}

/// 控えの場所で起きたことの知らせ
pub fn trouble(own: Trouble) -> &'static str {
    match own {
        Trouble::BackupFailed => {
            "その日の自動の控えを作れなかった。変更は保存した。次の変更でまた試す"
        }
        Trouble::NotesRestarted => {
            "控えの後の記録が、消えたか壊れていたので、新しく始めた。これより前の控えから戻すとき、\
             今のDBも読めなければ、当て直せないものがある"
        }
    }
}

/// 変更の操作の知らせ。再送でも同じ文になるよう、版の番号やプロバイダの名前を入れない
pub fn warning(code: WarningCode) -> &'static str {
    match code {
        WarningCode::OlderVersion => "報告が、今より古い版で行われている",
        WarningCode::UsedBy => "これを使っている対象がある。見直してください",
        WarningCode::NotAccepted => "受け入れていない版を取り込んだ",
        WarningCode::StricterApplied => "会話の値か元に合わせて、公開範囲を厳しくした",
        WarningCode::CiteSource => {
            "制限のある内容。元にして書くときは、derived_from に挙げてください"
        }
        WarningCode::ValueFileFailed => {
            "会話の値のファイルを読めないか、書き足せない。制限のあるものは返さない"
        }
        WarningCode::BackupNoteFailed => {
            "厳しくしたことか消したことを、控えの場所の記録に書けなかった。次の操作で足す"
        }
        WarningCode::RevokeSecret => "消しても届かない所がある。秘密そのものを無効にしてください",
        WarningCode::ProxyUnreviewed => {
            "代わりに記録した。判断した本人に、inbox で確かめてもらってください"
        }
    }
}
