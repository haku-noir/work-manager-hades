use std::collections::BTreeSet;

use crate::{audience::*, change::*, refs::*, reject::*, rows::*};

/// どの一覧も、名前が重ならず、名前から同じ値に戻る。
#[test]
fn names_are_unique_and_read_back() {
    macro_rules! check {
        ($($name:ident)+) => {$(
            let names: BTreeSet<_> = $name::ALL.iter().map(|value| value.name()).collect();
            assert_eq!(names.len(), $name::ALL.len(), stringify!($name));
            for value in $name::ALL {
                assert_eq!($name::from_name(value.name()), Some(*value));
            }
            assert_eq!($name::from_name("no-such-name"), None);
        )+};
    }
    check!(Permission External);
    check!(Kind Foreign Unit);
    check!(ActorKind Life GoalState QuestionState TaskState RunState ReportState Availability DocState);
    check!(QuestionKind AnswerKind Assessed Channel Right Role EntrustedBy);
    check!(Decision Reviewed ReturnKind);
    check!(Field EventKind WarningCode);
    check!(Code Input Next);
}
