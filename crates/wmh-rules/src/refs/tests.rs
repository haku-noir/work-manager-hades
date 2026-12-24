use std::{format, string::String, vec, vec::Vec};

use proptest::prelude::*;

use super::*;

const ID: &str = "01QAP3N0509ZZZZZZZZZZZZZZZ";
const REPO: &str = "9f1c2d3e4b5a69788796a5b4c3d2e1f00f1e2d3c";

fn parse(text: &str) -> Ref {
    Ref::parse(text).unwrap_or_else(|| panic!("{text}"))
}

#[test]
fn a_ulid_has_one_spelling() {
    assert_eq!(format!("{}", Ulid::parse(ID).unwrap()), ID);
    let top = "7ZZZZZZZZZZZZZZZZZZZZZZZZZ";
    assert_eq!(Ulid::parse(top), Some(Ulid::from_bits(u128::MAX)));
    for wrong in [
        "8ZZZZZZZZZZZZZZZZZZZZZZZZZ",
        "01qap3n0509zzzzzzzzzzzzzzz",
        "01QAP3N0509ZZZZZZZZZZZZZZI",
        "01QAP3N0509ZZZZZZZZZZZZZZ",
        "01QAP3N0509ZZZZZZZZZZZZZZZZ",
        "01QAP3N0509ZZZZZZZZZZZZZあ",
        "",
    ] {
        assert_eq!(Ulid::parse(wrong), None, "{wrong}");
    }
}

#[test]
fn known_forms_are_split() {
    let id = Ulid::parse(ID).unwrap();
    let task = Obj::from(TaskId(id));
    let hex = |text| Hex::parse(text).unwrap();
    for (text, expected) in [
        (format!("wmh:task/{ID}"), Ref::Wmh(task, None, None)),
        (
            format!("wmh:task/{ID}@12#line=10-20"),
            Ref::Wmh(task, Ver::new(12), Some(Spot::Range(Unit::Line, 10, 20))),
        ),
        (
            format!("acz:thread/{ID}#turn=4"),
            Ref::Foreign(
                Foreign::AczThread,
                id,
                None,
                Some(Spot::Range(Unit::Turn, 4, 4)),
            ),
        ),
        (
            format!("kbp:source/{ID}@1#sec=%E6%84%8F"),
            Ref::Foreign(
                Foreign::KbpSource,
                id,
                Ver::new(1),
                Some(Spot::Text("sec=%E6%84%8F".into())),
            ),
        ),
        (
            format!("wmh:artifact/{ID}@2#t=509.5-518.75"),
            Ref::Wmh(
                ArtifactId(id).into(),
                Ver::new(2),
                Some(Spot::Range(Unit::Time, 509_500, 518_750)),
            ),
        ),
        (
            format!("git:{REPO}@1111aaaa:docs/list.md#page=3"),
            Ref::Git {
                repo: hex(REPO),
                commit: hex("1111aaaa"),
                path: Some("docs/list.md".into()),
                spot: Some(Spot::Range(Unit::Page, 3, 3)),
            },
        ),
        (
            format!("git:{REPO}@1111aaaa"),
            Ref::Git {
                repo: hex(REPO),
                commit: hex("1111aaaa"),
                path: None,
                spot: None,
            },
        ),
    ] {
        assert_eq!(parse(&text), expected);
        assert_eq!(format!("{expected}"), text);
    }
}

/// 形の分からないものは、書かれたとおりに残す。
#[test]
fn unknown_forms_keep_the_whole_text() {
    for text in [
        "wp:decision/12",
        "file:preview/0401.mp4",
        "git:local-name@1111aaaa:docs/list.md",
        "git:9f1c2d3@1111aaaa:",
        "wmh:task/short",
        &format!("wmh:note/{ID}"),
        &format!("acz:other/{ID}"),
        &format!("wmh:task/{ID}@0"),
        &format!("wmh:task/{ID}@01"),
        &format!("wmh:task/{ID}@+1"),
        &format!("wmh:task/{ID}@9007199254740992"),
        &format!("wmh:task/{ID}@18446744073709551617"),
        &format!("wmh:task/{ID}#"),
        &format!("wmh:task/{ID}@"),
    ] {
        assert_eq!(parse(text), Ref::Unknown(text.into()));
        assert_eq!(format!("{}", parse(text)), text);
    }
    for wrong in [
        "", "wmh:", ":x", "task", "Wmh:x", "a b:c", "wp:1\n2", "3a:x",
    ] {
        assert_eq!(Ref::parse(wrong), None, "{wrong}");
    }
}

/// 数として読めない範囲は、文字のまま残す。
#[test]
fn unreadable_ranges_stay_text() {
    for spot in [
        "line=20-10",
        "line=1.5",
        "t=1.2345",
        "turn=",
        "line=1-",
        "t=.5",
        "t=1.",
        "row=3",
        "line=-1",
    ] {
        let text = format!("wmh:doc/{ID}@1#{spot}");
        let Ref::Wmh(_, _, Some(Spot::Text(own))) = parse(&text) else {
            panic!("{text}")
        };
        assert_eq!(own, spot);
        assert_eq!(format!("{}", parse(&text)), text);
    }
}

#[test]
fn texts_are_taken_out_and_put_back() {
    for text in [
        format!("git:{REPO}@1111aaaa:docs/list.md#sec=a"),
        format!("wmh:doc/{ID}@1#sec=a"),
        format!("kbp:source/{ID}@1#sec=a"),
        format!("wmh:doc/{ID}@1#line=1"),
        String::from("wp:decision/12"),
    ] {
        let mut out = Vec::new();
        let stored = parse(&text).map(|text| {
            out.push(text);
            out.len() - 1
        });
        assert_eq!(format!("{}", stored.map(|at| out[at].clone())), text);
    }
    let mut out = vec![];
    parse(&format!("git:{REPO}@1111aaaa:docs/list.md#sec=a")).map(|text| out.push(text));
    assert_eq!(out, ["docs/list.md", "sec=a"]);
}

proptest! {
    #![proptest_config(ProptestConfig { failure_persistence: None, ..Default::default() })]

    /// 一度読んで書いたものは、もう一度読んでも同じ。
    #[test]
    fn writing_and_reading_agree(
        head in "(wmh:task|wmh:doc|kbp:source|acz:thread|wmh:x)/",
        bits: u128,
        tail in "(@[0-9]{1,3})?(#(t|line|sec|turn)=[0-9]{1,4}(\\.[0-9]{1,3})?(-[0-9]{1,4}(\\.[0-9]{1,4})?)?)?",
    ) {
        let text = format!("{head}{}{tail}", Ulid::from_bits(bits));
        let once = parse(&text);
        prop_assert_eq!(parse(&format!("{once}")), once);
    }
}

/// 版と更新番号は、2の53乗から1を引いた数まで。超えれば、小さい数に折り返さず、読まない
#[test]
fn numbers_stop_at_what_every_tool_can_read() {
    let most = 9_007_199_254_740_991;
    assert_eq!(MAX_NUMBER, most);
    for number in [4_294_967_296, most] {
        let text = format!("wmh:task/{ID}@{number}");
        let Some(Ref::<String>::Wmh(_, version, None)) = Ref::parse(&text) else {
            panic!("{text}")
        };
        assert_eq!(version.map(Ver::number), Some(number));
        assert_eq!(format!("{}", parse(&text)), text);
        assert_eq!(Rev::new(number), Some(Rev(number)));
    }
    assert_eq!((Ver::new(0), Ver::new(most + 1)), (None, None));
    assert_eq!(Rev(most - 1).next(), Some(Rev(most)));
    assert_eq!((Rev(most).next(), Rev(u64::MAX).next()), (None, None));
    assert_eq!(Rev::new(most + 1), None);
}
