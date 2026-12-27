//! 人が本人として行う操作と、AIに渡す環境（WMH-25、26、40、41）。

use std::{format, vec, vec::Vec};

use super::{
    examples::{nominate, refused, team},
    questions::{ask_one, asked, decide_by},
    *,
};

fn ai(name: &str) -> Option<Reader> {
    Some(Reader::Ai(provider(name)))
}

/// 環境変数と引数の、読む相手のすべての組。
fn readers() -> [Option<Reader>; 6] {
    [
        None,
        Some(Reader::Human),
        Some(Reader::AnyAi),
        ai("claude"),
        ai("codex"),
        Some(Reader::Index),
    ]
}

/// 断った理由。通れば `None`。
fn why<T, E: std::fmt::Debug>(own: Result<T, Stop<E>>) -> Option<Reason> {
    match own {
        Ok(_) => None,
        Err(Stop::Reject(own)) => Some(own.reason),
        Err(stop) => panic!("{stop:?}"),
    }
}

/// 環境変数、引数、操作する人の種類の、すべての組。
#[test]
fn wmh_40_who_may_change_for_every_reader() {
    let (mut world, people) = team();
    let [admin, _, agent, automation] = people;
    // 行は環境変数、列は引数。並びは `readers`。-：渡し方の決まりで断る
    // 人：o：本人とみなす。p：プロバイダを挙げたので、本人が行う操作だけを断る。x：どの変更も断る
    let person = [
        "ooopp-", // なし
        "ooo---", // human
        "x-x---", // ai
        "x-xx--", // ai:claude
        "x-x-x-", // ai:codex
        "x-x--x", // index
    ];
    // ほかの種類：o：本人の操作のほかは通る
    let others = [
        ["o-ooo-", "--o---", "o-o---", "o-oo--", "o-o-o-", "--o---"],
        ["o-oooo", "--o---", "o-o---", "o-oo--", "o-o-o-", "o-o--o"],
    ];
    let given = |who: ActorId, at: usize, column: usize| {
        let mut request = by(who);
        request.given.reader_env = readers()[at].clone();
        request.given.reader_arg = readers()[column].clone();
        request
    };
    let unfit = [Some(Reason::OtherReader), Some(Reason::ReaderNotAllowed)];
    let everyone = [(admin, person), (agent, others[0]), (automation, others[1])];
    for (who, table) in everyone {
        for (at, row) in table.iter().enumerate() {
            for (column, expected) in row.chars().enumerate() {
                let request = given(who, at, column);
                let read = world.clone();
                let special = |own| why(authorize(&read, &request.given, None, own));
                let got = [
                    why(world.decide(&request, &nominate(people[1]))),
                    special(Special::Export),
                    special(Special::BackupElsewhere),
                    special(Special::Backup),
                    // 読むだけの操作
                    why(caller(&world, &request.given)),
                ];
                let personal = [InPerson::Act, InPerson::All, InPerson::Copy];
                let [act, all, copy] = personal.map(|own| {
                    Some(match who == admin {
                        true => Reason::ForProvider(own),
                        false => own.reason(),
                    })
                });
                let about = format!("{who:?} {:?}", request.given);
                match expected {
                    'o' if who == admin => assert_eq!(got, [None; 5], "{about}"),
                    'o' | 'p' => assert_eq!(got, [act, all, copy, None, None], "{about}"),
                    'x' => {
                        let shut = Some(Reason::PersonInAiEnv);
                        assert_eq!(got[..4], [shut; 4], "{about}");
                        // 人は、`index` を選んで読めない。ほかは読める
                        let index = *tasks::reader_of(&request) == Reader::Index;
                        assert_eq!(got[4], index.then_some(Reason::ReaderNotAllowed), "{about}");
                    }
                    _ => assert!(unfit.contains(&got[0]) && got == [got[0]; 5], "{about}"),
                }
            }
        }
    }
}

/// 本人が行うと決めている操作の、すべて。前の世界、操作、その種類。
fn personal() -> Vec<(World, Op, InPerson)> {
    let (mut world, [admin, person, agent, _]) = team();
    let mut all = vec![
        (world.clone(), nominate(person), InPerson::Act),
        (
            world.clone(),
            add_actor(ActorKind::Person, true),
            InPerson::Act,
        ),
    ];
    // 活動の再開で、管理の権利が戻る
    let state = |state| {
        Op::ActorEdit(ActorEdit {
            state: Some(state),
            ..edit_actor(person)
        })
    };
    let mut back = world.clone();
    back.run(&by(admin), &nominate(person));
    back.run(&by(admin), &state(Life::Retired));
    all.push((back, state(Life::Active), InPerson::Act));

    let task = world.put_task(admin, None, &[]);
    let take = GrantTakeOver {
        on: Node::Task(task),
        expect: None,
    };
    all.push((world.clone(), Op::GrantTakeOver(take), InPerson::Act));
    let change = |external: External| {
        Op::Visibility(Visibility {
            targets: vec![(task.into(), None)],
            ai: None,
            external: Some(external),
            linked: Some(false),
            reason: None,
        })
    };
    all.push((world.clone(), change(External::Public), InPerson::Loosen));

    let mut noted = world.clone();
    noted.run(&by(admin), &change(External::Public));
    noted.run(&proxy(agent, admin), &change(External::None));
    let record = *noted.proxies.last_key_value().unwrap().0;
    let review = Op::Review(ProxyReview {
        items: vec![ReviewItem {
            record,
            action: ReviewAction::Confirm,
            reason: None,
        }],
    });
    all.push((noted, review, InPerson::Act));

    let marked = QuestionDraft {
        person_only: true,
        ..decide_by(admin)
    };
    let question = asked(&mut world, agent, marked.clone());
    let answer = QuestionAnswer {
        question,
        expect: None,
        kind: AnswerKind::Answer,
        text: "架空の答え".into(),
        evidence: vec![],
    };
    all.push((world.clone(), Op::QuestionAnswer(answer), InPerson::Answer));
    let said = || ConclusionInput {
        text: Some("架空の答え".into()),
        ..ConclusionInput::default()
    };
    let conclude = Op::QuestionConclude(QuestionConclude {
        items: vec![ConcludeItem {
            question,
            expect: Some(Rev(1)),
            answer: said(),
            for_old_target: false,
        }],
    });
    all.push((world.clone(), conclude, InPerson::Answer));
    let unmark = Op::QuestionEdit(QuestionEdit {
        person_only: Some(false),
        ..questions::edit_question(question)
    });
    all.push((world.clone(), unmark, InPerson::Answer));
    let at_once = QuestionDraft {
        requester: Some(agent),
        conclusion: Some(said()),
        ..marked
    };
    all.push((world, ask_one(at_once), InPerson::Answer));
    all
}

/// 引数でプロバイダを挙げれば、人を名乗っても、本人が行う操作は通さない。記号と決まりの番号は、エージェントが
/// 行おうとしたときと同じ。
#[test]
fn wmh_25_26_nothing_personal_passes_for_a_provider() {
    for (mut world, op, what) in personal() {
        let admin = world.actors[0];
        let request = |reader| {
            let mut request = by(admin);
            request.given.reader_arg = reader;
            request
        };
        let reject = refused(world.decide(&request(ai("claude")), &op));
        assert_eq!(reject.reason, Reason::ForProvider(what), "{op:?}");
        assert_eq!(reject.code(), Code::NeedsPerson);
        let plain = Reject {
            reason: what.reason(),
            ..reject.clone()
        };
        assert_eq!((reject.rule(), reject.next()), (plain.rule(), plain.next()));
        // 端末で、相手を省くか、`ai` か `human` を挙げたときは通る
        for reader in [None, Some(Reader::AnyAi), Some(Reader::Human)] {
            assert_eq!(why(world.decide(&request(reader), &op)), None, "{op:?}");
        }
    }
}

/// 引数でプロバイダを挙げても、本人が要らない操作は通る。宛先のエージェントは、本人として答えられる。
#[test]
fn other_changes_pass_for_a_provider() {
    let (mut world, [admin, _, agent, _]) = team();
    let task = world.put_task(admin, None, &[]);
    let close = Op::Visibility(Visibility {
        targets: vec![(task.into(), None)],
        ai: Some(deny("agy")),
        external: None,
        linked: Some(true),
        reason: None,
    });
    let mut request = by(admin);
    request.given.reader_arg = ai("claude");
    let adds = [ActorKind::Agent, ActorKind::Person].map(|own| add_actor(own, false));
    for op in [close].into_iter().chain(adds) {
        assert_eq!(why(world.decide(&request, &op)), None, "{op:?}");
    }
    let marked = QuestionDraft {
        person_only: true,
        ..decide_by(agent)
    };
    let question = asked(&mut world, admin, marked);
    let answer = Op::QuestionAnswer(QuestionAnswer {
        question,
        expect: None,
        kind: AnswerKind::Answer,
        text: "架空の答え".into(),
        evidence: vec![],
    });
    let mut request = by(agent);
    request.given.reader_env = ai("claude");
    assert_eq!(why(world.decide(&request, &answer)), None);
}

/// 人が行えた操作は、どれも、AIか自動処理に渡す環境からは通らない（WMH-40）。
pub fn check(old: &World, request: &Request, op: &Op) {
    let given = &request.given;
    let who = given.actor_env.or(given.actor_arg).unwrap();
    if old.actor(who).kind != ActorKind::Person {
        return;
    }
    assert!(
        [None, Some(Reader::Human)].contains(&given.reader_env),
        "{op:?}"
    );
    let mut world = old.clone();
    for reader in [Some(Reader::AnyAi), ai("claude"), Some(Reader::Index)] {
        for narrow in [None, Some(Reader::AnyAi)] {
            let mut request = request.clone();
            request.given.reader_env = reader.clone();
            request.given.reader_arg = narrow;
            let got = why(world.decide(&request, op));
            assert_eq!(got, Some(Reason::PersonInAiEnv), "{op:?}");
        }
    }
}
