//! ID、時刻、番号。どれも外から渡される。

use core::{fmt, num::NonZeroU32};

const DIGITS: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

/// ULID。文字では、大文字の26文字で書く。
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Ulid(u128);

impl Ulid {
    pub const fn from_bits(bits: u128) -> Self {
        Self(bits)
    }

    pub const fn bits(self) -> u128 {
        self.0
    }

    /// 決まった書き方でなければ `None`。小文字と、128ビットに収まらないものは受けない。
    pub fn parse(text: &str) -> Option<Self> {
        if text.len() != 26 || text.as_bytes()[0] > b'7' {
            return None;
        }
        let digit = |byte| DIGITS.iter().position(|digit| *digit == byte);
        let mut bits = text.bytes().map(digit);
        let bits = bits.try_fold(0, |bits, digit| Some(bits << 5 | digit? as u128))?;
        Some(Self(bits))
    }
}

impl fmt::Display for Ulid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut digits = (0..26).rev().map(|at| (self.0 >> (at * 5)) as usize & 31);
        digits.try_for_each(|digit| write!(f, "{}", DIGITS[digit] as char))
    }
}

impl fmt::Debug for Ulid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

/// 種類ごとのID。取り違えると、ビルドできない。
macro_rules! ids {
    ($($(#[$meta:meta])* $name:ident,)+) => {$(
        $(#[$meta])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
        pub struct $name(pub Ulid);
    )+};
}

ids! {
    ProjectId, ActorId, GoalId, QuestionId, TaskId, RunId, ReportId, ArtifactId, DocId,
    /// `texts` の行。使い回さない。
    TextId,
    /// `refs` の行。
    RefId,
    /// 版をまたいで同じ達成条件を指す。
    CriterionId,
    /// 受入条件。
    ConditionId,
    GrantId,
    /// 「自分の結果を受け入れてよい」という許可。`grant revoke` には、権利と同じように渡す。
    PermitId,
    /// 待つ理由。
    WaitId,
    /// 問いの組。
    GroupId,
    AcceptanceId, AssessmentId, AchievementId, AnswerId, ConclusionId,
    /// 代理の記録。`review` に渡す。
    ProxyId,
    /// 操作ID。
    OpId,
}

/// 1970年からのミリ秒（UTC）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Time(pub u64);

/// 更新番号。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Rev(pub u32);

/// 版。1から始まる。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Ver(NonZeroU32);

impl Ver {
    /// 0は `None`。
    pub fn new(number: u32) -> Option<Self> {
        NonZeroU32::new(number).map(Self)
    }

    pub fn number(self) -> u32 {
        self.0.get()
    }
}
