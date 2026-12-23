//! 規則の試験と同じ無作為の操作の列を、メモリの世界と実際のDBの両方に流し、答えと状態が同じに
//! なることを確かめる。

use std::collections::BTreeSet;

use proptest::collection::vec as many;
use wmh_rules::ids::Ulid;
use wmh_rules::rows::{Handed, Right};
use wmh_rules::{GrantGive, GrantRevoke, Op, Power};
use wmh_store::Position;

mod both;

use both::Both;
use both::world::{by, dice, fixed, read};

/// 権利と許可を渡し、それぞれを取り消す
fn hand_and_end(both: &mut Both) {
    let (admin, on) = (by(both.world.actors[0]), both.world.nodes[4]);
    for power in [Power::Right(Right::Accept), Power::OwnResults] {
        let give = GrantGive {
            on,
            expect: None,
            power,
            to: both.world.actors[2],
            may_delegate: false,
            on_behalf_of: None,
        };
        both.step(&admin, &Op::GrantGive(give)).unwrap();
        let revoke = GrantRevoke {
            grant: *both.world.handed.last_key_value().unwrap().0,
            expect: None,
            reason: Some("架空の理由".into()),
        };
        both.step(&admin, &Op::GrantRevoke(revoke)).unwrap();
    }
}

#[test]
fn the_database_answers_like_the_world_in_memory() {
    const THREADS: usize = 8;
    let all = fixed(many(dice(), 30), 6 * THREADS);
    let seen: Vec<BTreeSet<String>> = std::thread::scope(|scope| {
        let parts = all.chunks(6).enumerate().map(|(part, sequences)| {
            scope.spawn(move || {
                let mut seen = BTreeSet::new();
                for (at, steps) in sequences.iter().enumerate() {
                    let name = format!("same-{part}-{at}");
                    // 半分は、権利を任せられる対象のある世界
                    let mut both = match at % 2 {
                        0 => Both::with_nodes(&name),
                        _ => Both::team(&name),
                    };
                    // 無作為の列ではまれにしか起きない取り消しを、必ず通る列を混ぜる
                    if at % 4 == 0 {
                        hand_and_end(&mut both);
                    }
                    for dice in steps {
                        let (request, op) = read(dice, &both.world);
                        let name = match both.step(&request, &op) {
                            Ok(()) => format!("{op:?}").split('(').next().unwrap().into(),
                            Err(reason) => reason,
                        };
                        seen.insert(name);
                    }
                    both.compare();
                    for (own, live) in both.world.handed.values() {
                        let name = match own {
                            Handed::Grant(_) => "EndedGrant",
                            Handed::Permit(_) => "EndedPermit",
                        };
                        seen.extend((!live).then(|| name.into()));
                    }
                    let entrusted = !both.world.entrusted.is_empty();
                    seen.extend(entrusted.then(|| "Entrusted".into()));
                }
                seen
            })
        });
        let parts: Vec<_> = parts.collect();
        parts.into_iter().map(|own| own.join().unwrap()).collect()
    });
    // 空振りでないこと。どの操作も通り、多くの理由で断られている
    let seen: BTreeSet<String> = seen.into_iter().flatten().collect();
    for op in [
        "ActorAdd",
        "ActorEdit",
        "ProjectAdd",
        "ProjectEdit",
        "GrantGive",
        "GrantRevoke",
        "GrantTakeOver",
        "EndedGrant",
        "EndedPermit",
        "Entrusted",
    ] {
        assert!(seen.contains(op), "{op}");
    }
    assert!(seen.len() >= 30, "{seen:?}");
}

#[test]
fn positions_are_written_and_read_back() {
    let text = "01QAP30VM0WSGZ9J9NX2JTGCT9:412";
    let position = Position::parse(text).unwrap();
    assert_eq!((position.seq, position.to_string()), (412, text.into()));
    assert_eq!(Some(position.generation), Ulid::parse(&text[..26]));
    for wrong in ["", "412", "01QAP30VM0WSGZ9J9NX2JTGCT9", "x:1"] {
        assert_eq!(Position::parse(wrong), None, "{wrong}");
    }
    for end in ["", "-1", "+1", " 1", "1:1", "99999999999999999999"] {
        let wrong = format!("{}:{end}", &text[..26]);
        assert_eq!(Position::parse(&wrong), None, "{wrong}");
    }
}
