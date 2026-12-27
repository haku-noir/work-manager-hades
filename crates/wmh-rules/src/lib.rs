//! 判断の規則を置く部品。
//!
//! DB、時刻、ファイル、環境変数には触れない。要るものは、呼ぶ側が値で渡す。
//! `tools/check.py` が、`std` のないターゲットでのビルドと文字の検査で、うっかり触れる
//! 書き方を止める。使える依存は、`tools/check.py` の一覧に限る。
#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

#[cfg(test)]
extern crate std;

// 試験の世界（`tests/world.rs`）を、外から使うのと同じ書き方で書くため
#[cfg(test)]
extern crate self as wmh_rules;

mod audience;
mod caller;
pub mod change;
mod decide;
pub mod ids;
mod names;
pub mod refs;
pub mod reject;
mod rights;
pub mod rows;
mod shown;
mod view;

pub use audience::{Ai, Audience, Conversation, External, Permission, Provider, Reader};
pub use caller::{Caller, Given, InPerson, caller, changer, is_own_terminal};
pub use decide::{
    ActorAdd, ActorEdit, ArtifactAdd, ArtifactContent, ArtifactIntegrated, ArtifactVersionAdd,
    CheckInput, ConcludeItem, ConclusionInput, CriterionInput, CriterionStanding, DependKind,
    DocAdd, DocRevise, Ending, GoalAchieve, GoalAdd, GoalAssess, GoalEdit, GoalFields, GoalRequire,
    GoalStep, GoalTurn, GrantGive, GrantRevoke, GrantTakeOver, Ids, Init, LinkRole, LinkStep, Op,
    OptionInput, Origin, Power, ProjectAdd, ProjectEdit, ProxyReview, QuestionAnswer, QuestionAsk,
    QuestionConclude, QuestionDefer, QuestionDraft, QuestionEdit, QuestionTurn, Recheck, Reported,
    ReportedArtifact, Request, Review, ReviewAction, ReviewItem, RunReport, RunSettle, Settled,
    ShownStanding, Special, Standing, TaskAccept, TaskAdd, TaskCancel, TaskCheck, TaskCorrect,
    TaskDepend, TaskEdit, TaskFields, TaskNote, TaskReopen, TaskReturn, TaskStep, TaskWait, Turn,
    Unreviewed, Visibility, WaitKind, WaitStep, Waiting, authorize, check_task, criteria_standing,
    decide, init, remedy, shown_standing, standing, turn_of, unreviewed,
};
pub use rights::{holders, in_force};
pub use shown::{Needs, TEXT_COLUMNS, TextColumn, text_value};
pub use view::{Source, TextAudience, Turned, View, audience_of, readable};

#[cfg(test)]
mod tests;
