//! ID、時刻、番号。どれも外から渡される。

use core::{fmt, num::NonZeroU64};

const DIGITS: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

/// 文字ごとの、[`DIGITS`] の中の位置。一覧や検索では何万回も読むので、探さずに引く。
const VALUES: [u8; 256] = {
    let mut all = [NOT_DIGIT; 256];
    let mut at = 0;
    while at < DIGITS.len() {
        all[DIGITS[at] as usize] = at as u8;
        at += 1;
    }
    all
};
const NOT_DIGIT: u8 = u8::MAX;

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
        let mut bits = 0;
        for byte in text.bytes() {
            let digit = VALUES[usize::from(byte)];
            if digit == NOT_DIGIT {
                return None;
            }
            bits = bits << 5 | u128::from(digit);
        }
        Some(Self(bits))
    }
}

impl fmt::Display for Ulid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut text = [0; 26];
        for (byte, at) in text.iter_mut().zip((0..26).rev()) {
            *byte = DIGITS[(self.0 >> (at * 5)) as usize & 31];
        }
        f.write_str(core::str::from_utf8(&text).map_err(|_| fmt::Error)?)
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

/// 版と更新番号の上限。JSONの整数として、どの道具でも正しく読める、いちばん大きい数。
pub const MAX_NUMBER: u64 = (1 << 53) - 1;

/// 更新番号。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Rev(pub u64);

impl Rev {
    /// 上限を超えれば `None`。
    pub fn new(number: u64) -> Option<Self> {
        (number <= MAX_NUMBER).then_some(Self(number))
    }

    /// 次の番号。尽きていれば `None`。
    pub fn next(self) -> Option<Self> {
        Self::new(self.0.checked_add(1)?)
    }
}

/// 版。1から始まる。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Ver(NonZeroU64);

impl Ver {
    /// 0と、上限を超えるものは `None`。
    pub fn new(number: u64) -> Option<Self> {
        let number = Some(number).filter(|own| *own <= MAX_NUMBER)?;
        NonZeroU64::new(number).map(Self)
    }

    pub fn number(self) -> u64 {
        self.0.get()
    }
}
