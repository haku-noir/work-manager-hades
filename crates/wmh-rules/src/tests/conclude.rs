//! 問いを確定する、保留する、再開する試験。

use std::{collections::BTreeSet, vec};

use super::{
    examples::refused,
    questions::*,
    rights::{give, pass},
    tasks::*,
    *,
};

// ---- 場面 ----

fn say(text: &str) -> ConclusionInput {
    ConclusionInput {
        text: Some(text.into()),
        ..ConclusionInput::default()
    }
}

/// 今の更新番号を添えて確定する。
fn item(world: &World, id: QuestionId, answer: ConclusionInput) -> ConcludeItem {
    ConcludeItem {
        question: id,
        expect: Some(question(world, id).now.held.rev),
        answer,
        for_old_target: false,
    }
}

fn conclude_all(items: Vec<ConcludeItem>) -> Op {
    Op::QuestionConclude(QuestionConclude { items })
}

pub fn conclude(world: &World, id: QuestionId) -> Op {
    conclude_all(vec![item(world, id, say("答え"))])
}

fn defer(question: QuestionId) -> Op {
    Op::QuestionDefer(QuestionDefer {
        question,
        expect: None,
        condition: "割合が分かったら".into(),
        reason: None,
    })
}

fn turn(question: QuestionId) -> QuestionTurn {
    QuestionTurn {
        question,
        expect: None,
        reason: "理由".into(),
    }
}

fn reopen(question: QuestionId) -> Op {
    Op::QuestionReopen(turn(question))
}

fn withdraw(question: QuestionId) -> Op {
    Op::QuestionWithdraw(turn(question))
}

/// 対象を、次の版にする。
fn revise(world: &mut World, doc: DocId) {
    let Some(Object::Doc(own)) = world.objects.get_mut(&doc.into()) else {
        panic!()
    };
    let next = Ver::new(own.now.version.used + 1).unwrap();
    own.now.version = Version {
        now: Some(next),
        used: next.number(),
    };
    world.versions.push((doc.into(), next));
}

fn close(world: &mut World, obj: Obj, name: &str) {
    match world.objects.get_mut(&obj) {
        Some(Object::Doc(own)) => own.now.held.audience.ai = deny(name),
        Some(Object::Question(own)) => own.now.held.audience.ai = deny(name),
        Some(Object::Report(own)) => own.now.audience.ai = deny(name),
        other => panic!("{other:?}"),
    }
}

/// `question-conclude`、`question-defer`、`question-reopen`、`question-ask.decided` の例の返す形。
#[test]
fn answers_look_like_the_examples() {
    let (mut world, [user, _, lead, worker, _]) = team_of_five();
    let row = |own: &Item| {
        let version = own.version.map(Ver::number);
        (own.state.name(), version, own.rev.0, own.made)
    };
    let rows = |outcome: &Outcome| outcome.items.iter().map(row).collect::<Vec<_>>();
    let [one, two, three] = [0; 3].map(|_| asked(&mut world, worker, decide_by(user)));
    let outcome = world.run(&by(user), &defer(one));
    assert_eq!(rows(&outcome), [("deferred", Some(1), 2, false)]);
    let outcome = world.run(&by(user), &conclude(&world.clone(), one));
    assert_eq!(rows(&outcome), [("resolved", Some(1), 3, false)]);
    let outcome = world.run(&by(user), &reopen(one));
    assert_eq!(rows(&outcome), [("open", Some(2), 4, false)]);
    let both = [two, three].map(|id| item(&world, id, say("答え")));
    let outcome = world.run(&by(user), &conclude_all(both.into()));
    assert_eq!(rows(&outcome), [("resolved", Some(1), 2, false); 2]);
    assert_ne!(world.conclusions[1].id, world.conclusions[2].id);

    let decided = QuestionDraft {
        conclusion: Some(say("白にする。")),
        ..decide_by(user)
    };
    let outcome = world.run(&proxy(lead, user), &ask_one(decided));
    assert_eq!(rows(&outcome), [("resolved", Some(1), 1, true)]);

    let reject = refused(world.decide(&by(worker), &conclude(&world.clone(), one)));
    assert_eq!(
        (reject.code(), reject.rule()),
        (Code::NotPermitted, Some(21))
    );
    assert_eq!(
        (reject.next(), reject.refs),
        (&[Next::QuestionWithdraw][..], vec![])
    );
}

/// 選択肢か本文が要り、選択肢は今の版にあるもの。更新番号は必ず渡し、同じ問いは一度だけ挙げる。
#[test]
fn wmh_11_what_a_conclusion_needs() {
    let (mut world, [user, _, _, worker, _]) = team_of_five();
    let options = ["一", "二"].map(|label| OptionInput {
        label: label.into(),
        text: None,
    });
    let own = QuestionDraft {
        options: options.into(),
        ..decide_by(user)
    };
    let id = asked(&mut world, worker, own.clone());
    let doc = world.put_doc(user);
    let base = item(&world, id, say("答え"));
    let choose = |no| ConclusionInput {
        choice: Some(no),
        ..ConclusionInput::default()
    };
    let with = |answer| {
        vec![ConcludeItem {
            answer,
            ..base.clone()
        }]
    };
    let loose = ConclusionInput {
        evidence: vec![Ref::Wmh(doc.into(), None, None)],
        ..say("答え")
    };
    for (items, reason) in [
        (vec![], Reason::Missing(Input::Items)),
        (
            vec![base.clone(), base.clone()],
            Reason::Unfit(Input::Items),
        ),
        (
            vec![ConcludeItem {
                expect: None,
                ..base.clone()
            }],
            Reason::Missing(Input::Expect),
        ),
        (
            with(ConclusionInput::default()),
            Reason::Missing(Input::Choice),
        ),
        (with(say(" ")), Reason::Missing(Input::Choice)),
        (with(loose), Reason::Unfit(Input::Evidence)),
        (with(choose(0)), Reason::Unfit(Input::Choice)),
        (with(choose(3)), Reason::Unfit(Input::Choice)),
    ] {
        let got = world.decide(&by(user), &conclude_all(items));
        assert_eq!(why(got).0, reason);
    }
    let stale = ConcludeItem {
        expect: Some(Rev(9)),
        ..base.clone()
    };
    let got = world.decide(&by(user), &conclude_all(vec![stale]));
    assert_eq!(why(got).0, Reason::Changed { now: Rev(1) });
    // 起票と一度に確定するときも同じ
    for (answer, reason) in [
        (say(" "), Reason::Missing(Input::Choice)),
        (choose(3), Reason::Unfit(Input::Choice)),
    ] {
        let own = QuestionDraft {
            conclusion: Some(answer),
            requester: Some(worker),
            ..own.clone()
        };
        assert_eq!(why(world.decide(&by(user), &ask_one(own))).0, reason);
    }
    let answer = ConclusionInput {
        choice: Some(2),
        text: Some("答え".into()),
        scope: Some("範囲".into()),
        evidence: vec![Ref::Wmh(doc.into(), Ver::new(1), None)],
    };
    world.run(&by(user), &conclude_all(with(answer)));
    let row = world.conclusions.last().unwrap();
    assert_eq!(
        (row.question, row.version, row.choice),
        (id, Ver::new(1).unwrap(), Some(2))
    );
    let texts = [row.text, row.scope].map(|id| body(&world, id.unwrap()));
    assert_eq!(texts, ["答え", "範囲"]);
    assert_eq!(world.refs[&row.evidence[0]].1, Role::Evidence);
    let empty = ConclusionInput {
        scope: Some(" ".into()),
        ..say("答え")
    };
    let next = asked(&mut world, worker, decide_by(user));
    world.run(
        &by(user),
        &conclude_all(vec![item(&world.clone(), next, empty)]),
    );
    assert_eq!(world.conclusions.last().unwrap().scope, None);
    let mut defer_blank = QuestionDefer {
        question: id,
        expect: None,
        condition: " ".into(),
        reason: None,
    };
    let got = world.decide(&by(user), &Op::QuestionDefer(defer_blank.clone()));
    assert_eq!(why(got).0, Reason::Missing(Input::Condition));
    defer_blank.condition = "条件".into();
    let got = world.decide(&by(user), &Op::QuestionDefer(defer_blank));
    assert_eq!(why(got).0, Reason::WrongState);
}

/// WMH-18：移れるのは3章の表のとおり。終結からの再開だけが、次の版になる。
#[test]
fn wmh_18_only_listed_moves() {
    use QuestionState::*;
    let (mut world, [user, _, _, worker, _]) = team_of_five();
    let [open, held, done, gone] = [0; 4].map(|_| asked(&mut world, worker, decide_by(user)));
    world.run(&by(user), &defer(held));
    world.run(&by(user), &conclude(&world.clone(), done));
    world.run(&by(worker), &withdraw(gone));
    let (first, second) = (Some((Resolved, 1)), Some((Deferred, 1)));
    for (id, state, moves) in [
        (open, Open, [first, second, Some((Withdrawn, 1)), None]),
        (
            held,
            Deferred,
            [first, None, Some((Withdrawn, 1)), Some((Open, 1))],
        ),
        (done, Resolved, [None, None, None, Some((Open, 2))]),
        (gone, Withdrawn, [None, None, None, Some((Open, 1))]),
    ] {
        let now = question(&world, id).now;
        assert_eq!(
            (now.state, now.deferred_until.is_some()),
            (state, state == Deferred)
        );
        let back = if state == Withdrawn { worker } else { user };
        let ops = [
            (user, conclude(&world, id)),
            (user, defer(id)),
            (worker, withdraw(id)),
            (back, reopen(id)),
        ];
        for ((who, op), expected) in ops.into_iter().zip(moves) {
            let mut world = world.clone();
            let Some((to, version)) = expected else {
                let got = world.decide(&by(who), &op);
                assert_eq!(
                    why(got),
                    (Reason::WrongState, vec![id.into()]),
                    "{state:?} {op:?}"
                );
                continue;
            };
            world.run(&by(who), &op);
            let now = question(&world, id).now;
            assert_eq!((now.state, now.version.now), (to, Ver::new(version)));
            assert_eq!(now.deferred_until.is_some(), to == Deferred);
        }
    }
    // 再開しても内容は同じで、前の版と確定は、そのまま残る
    let before = (world.question_versions.clone(), world.conclusions.clone());
    world.run(&by(user), &reopen(done));
    let [one, two] = [1, 2].map(|no| &world.question_versions[&(done, Ver::new(no).unwrap())]);
    assert_eq!(one, two);
    assert_eq!(before.0[&(done, Ver::new(1).unwrap())], *one);
    assert_eq!(world.conclusions, before.1);
    world.run(&by(user), &conclude(&world.clone(), done));
    let versions = world.conclusions.iter().map(|own| own.version.number());
    assert_eq!(versions.collect::<Vec<_>>(), [1, 2]);
}

/// 5章、WMH-21：決める問いを確定、保留できるのは、宛先か、宛先が認めた相手。質問した側と、そこから任された
/// 相手はできない。確かめる問いは、質問した側。
#[test]
fn wmh_21_who_concludes() {
    let (mut world, [user, other, lead, worker, automation]) = team_of_five();
    world.run(&by(user), &add_actor(ActorKind::Agent, false));
    let sub = *world.actors.last().unwrap();
    let goal = world.put_goal(user, &[]);
    let task = world.put_task(user, None, &[goal]);
    let on = Node::Goal(goal);
    world.run(&by(user), &pass(on, Right::Answer, lead));
    let further = GrantGive {
        on_behalf_of: Some(user),
        ..give(on, Power::Right(Right::Answer), sub)
    };
    world.run(&by(lead), &Op::GrantGive(further));
    let to = |maker, requester, links: &[Node]| {
        let own = QuestionDraft {
            links: links.into(),
            requester,
            ..decide_by(user)
        };
        (maker, own)
    };
    let below = [Node::Task(task)];
    let asker = Reason::AskerCannotConclude;
    let no = Reason::NotConcluder;
    for ((maker, own), refusals) in [
        // Goalで任された分が、下のTaskの問いにも効く
        (
            to(worker, None, &below),
            [(other, no), (worker, asker)].to_vec(),
        ),
        (
            to(worker, None, &[]),
            [(lead, no), (sub, no), (other, no)].to_vec(),
        ),
        // 起票者でも、依頼者でも、そこから任された相手でもない
        (to(lead, None, &below), [(lead, asker), (sub, no)].to_vec()),
        (
            to(lead, Some(worker), &below),
            [(lead, no), (sub, no), (worker, asker)].to_vec(),
        ),
        (
            to(worker, Some(lead), &below),
            [(lead, asker), (sub, no), (worker, no)].to_vec(),
        ),
    ] {
        let id = asked(&mut world, maker, own);
        let refused: Vec<ActorId> = refusals.iter().map(|own| own.0).collect();
        for (who, reason) in refusals {
            for op in [conclude(&world, id), defer(id)] {
                // 質問した側には、取り下げを案内する
                let refs = match reason {
                    Reason::AskerCannotConclude => vec![],
                    _ => vec![id.into()],
                };
                let got = why(world.decide(&by(who), &op));
                assert_eq!(got, (reason, refs), "{who:?}");
            }
        }
        for who in [user, lead, sub] {
            for op in [conclude(&world, id), defer(id)] {
                let got = world.decide(&by(who), &op);
                assert_eq!(got.is_ok(), !refused.contains(&who), "{who:?} {got:?}");
            }
        }
        let got = world.decide(&by(automation), &conclude(&world.clone(), id));
        assert_eq!(why(got).0, Reason::AutomationCannotDecide);
    }
    // 誰に代わって確定したかを残す
    let id = asked(&mut world, worker, to(worker, None, &below).1);
    for (who, expected) in [(sub, Some(user)), (user, None)] {
        let mut world = world.clone();
        world.run(&by(who), &conclude(&world.clone(), id));
        assert_eq!(world.conclusions.last().unwrap().on_behalf_of, expected);
    }
    // 代理で起票したものは、依頼者がほかの人でも、記録した人と判断した人の両方が起票したことになる
    let own = QuestionDraft {
        links: below.into(),
        requester: Some(lead),
        ..decide_by(user)
    };
    let outcome = world.run(&proxy(worker, other), &ask_one(own.clone()));
    let by_proxy = QuestionId(outcome.items[0].obj.id);
    let another = asked(&mut world, lead, own);
    for who in [other, worker] {
        world.run(&by(user), &pass(on, Right::Answer, who));
        let got = world.decide(&by(who), &conclude(&world.clone(), by_proxy));
        assert_eq!(why(got).0, no);
        // ほかの人が起票した問いなら、確定できる
        assert!(
            world
                .decide(&by(who), &conclude(&world.clone(), another))
                .is_ok()
        );
    }

    let fact = QuestionDraft {
        kind: QuestionKind::Fact,
        requester: Some(lead),
        links: below.into(),
        ..decide_by(user)
    };
    let id = asked(&mut world, worker, fact);
    for op in [conclude(&world, id), defer(id)] {
        for who in [user, other, sub, worker] {
            assert_eq!(why(world.decide(&by(who), &op)).0, Reason::NotAsker);
        }
        assert!(world.decide(&by(lead), &op).is_ok());
    }
    world.run(&by(lead), &conclude(&world.clone(), id));
    assert_eq!(world.conclusions.last().unwrap().on_behalf_of, None);
}

/// 3章の表、5章：終結からは確定できる人、取り下げからは質問した側、保留からは両方が再開する。宛先本人の
/// 答えは、宛先だけが取り消せる。
#[test]
fn wmh_21_who_reopens() {
    let (mut world, [user, other, lead, worker, automation]) = team_of_five();
    let goal = world.put_goal(user, &[]);
    world.run(&by(user), &pass(Node::Goal(goal), Right::Answer, lead));
    let own = QuestionDraft {
        links: vec![Node::Goal(goal)],
        ..decide_by(user)
    };
    let [by_user, by_lead, held, gone] = [0; 4].map(|_| asked(&mut world, worker, own.clone()));
    world.run(&by(user), &conclude(&world.clone(), by_user));
    world.run(&by(lead), &conclude(&world.clone(), by_lead));
    world.run(&by(lead), &defer(held));
    world.run(&by(worker), &withdraw(gone));
    let asker = Reason::AskerCannotConclude;
    let mine = Reason::ConcludedByAsked;
    let (no, not_asker) = (Reason::NotConcluder, Reason::NotAsker);
    for (id, expected) in [
        (by_user, [None, Some(mine), Some(asker), Some(no)]),
        (by_lead, [None, None, Some(asker), Some(no)]),
        (held, [None, None, None, Some(no)]),
        (
            gone,
            [Some(not_asker), Some(not_asker), None, Some(not_asker)],
        ),
    ] {
        for (who, reason) in [user, lead, worker, other].into_iter().zip(expected) {
            let got = world.decide(&by(who), &reopen(id));
            match reason {
                Some(reason) => assert_eq!(why(got).0, reason, "{who:?}"),
                None => assert!(got.is_ok(), "{who:?} {got:?}"),
            }
        }
        let got = world.decide(&by(automation), &reopen(id));
        assert_eq!(why(got).0, Reason::AutomationCannotDecide);
    }
}

/// 5章、WMH-25：「本人が答える」問いは、宛先だけが、代理の記録を使わずに確定する。認めた相手にもできない。
#[test]
fn wmh_25_a_marked_question_is_concluded_in_person() {
    let (mut world, [user, _, lead, worker, _]) = team_of_five();
    let goal = world.put_goal(user, &[]);
    world.run(&by(user), &pass(Node::Goal(goal), Right::Answer, lead));
    let own = QuestionDraft {
        links: vec![Node::Goal(goal)],
        person_only: true,
        ..decide_by(user)
    };
    let id = asked(&mut world, worker, own.clone());
    let op = conclude(&world, id);
    let reject = refused(world.decide(&proxy(lead, user), &op));
    assert_eq!(
        (reject.code(), reject.rule()),
        (Code::NeedsPerson, Some(25))
    );
    assert_eq!((reject.next(), reject.refs), (&[][..], vec![]));
    for op in [op.clone(), defer(id)] {
        assert_eq!(why(world.decide(&by(lead), &op)).0, Reason::NotAsked);
        assert!(world.decide(&by(user), &op).is_ok());
    }
    // 保留は答えではないので、代理でも記録できる
    assert!(world.decide(&proxy(lead, user), &defer(id)).is_ok());
    let both = QuestionDraft {
        conclusion: Some(say("答え")),
        ..own
    };
    let got = world.decide(&proxy(lead, user), &ask_one(both.clone()));
    assert_eq!(why(got).0, Reason::AskedOnly);
    assert!(world.decide(&by(user), &ask_one(both)).is_ok());
    world.run(&by(user), &op);
    assert_eq!(
        why(world.decide(&by(lead), &reopen(id))).0,
        Reason::NotAsked
    );
    assert!(world.decide(&proxy(lead, user), &reopen(id)).is_ok());
}

/// WMH-1：尋ねた後に対象の新しい版が出たら、古い版への答えだと示さなければ確定できない。
#[test]
fn wmh_1_an_answer_is_for_the_version_asked_about() {
    let (mut world, [user, _, _, worker, _]) = team_of_five();
    let [doc, same] = [0; 2].map(|_| world.put_doc(user));
    let to = |doc: DocId, no| Ref::Wmh(doc.into(), Ver::new(no), None);
    let outside = Ref::parse("git:9f1c2d3@1111aaaa:docs/list.md").unwrap();
    let own = QuestionDraft {
        targets: vec![to(same, 1), outside, to(doc, 1)],
        ..decide_by(user)
    };
    let id = asked(&mut world, worker, own.clone());
    assert!(
        world
            .decide(&by(user), &conclude(&world.clone(), id))
            .is_ok()
    );
    revise(&mut world, doc);
    let op = conclude(&world, id);
    let reject = refused(world.decide(&by(user), &op));
    assert_eq!((reject.code(), reject.rule()), (Code::Conflict, Some(1)));
    assert_eq!(reject.next(), [Next::Show, Next::ConcludeForOldTarget]);
    assert_eq!(reject.refs, [(doc.into(), Ver::new(2))]);
    // 起票と一度に確定するときも、古い版を対象にはできない
    let both = |doc_version| QuestionDraft {
        conclusion: Some(say("答え")),
        targets: vec![to(doc, doc_version)],
        requester: Some(worker),
        ..own.clone()
    };
    let got = world.decide(&by(user), &ask_one(both(1)));
    assert_eq!(why(got), (Reason::TargetChanged, vec![doc.into()]));
    assert!(world.decide(&by(user), &ask_one(both(2))).is_ok());
    // 答えの形より、版の違いを先に示す。保留と取り下げは止めない
    assert!(world.decide(&by(user), &defer(id)).is_ok());
    let old = ConcludeItem {
        for_old_target: true,
        ..item(&world, id, say("答え"))
    };
    let mut other = world.clone();
    other.run(&by(user), &conclude_all(vec![old]));
    assert!(other.conclusions.last().unwrap().for_old_target);
    // 今の版について尋ね直せば、そのまま確定できる
    let edit = QuestionEdit {
        targets: Some(vec![to(doc, 2)]),
        ..edit_question(id)
    };
    world.run(&by(worker), &Op::QuestionEdit(edit));
    world.run(&by(user), &conclude(&world.clone(), id));
    assert!(!world.conclusions.last().unwrap().for_old_target);
}

/// WMH-1、17：対象を読む相手に送れないときは、新しい版が出ていてもいなくても、同じ答えを返す。
#[test]
fn wmh_1_17_a_withheld_target_tells_nothing() {
    let (mut world, [user, _, lead, worker, _]) = team_of_five();
    let doc = world.put_doc(user);
    let own = QuestionDraft {
        targets: vec![Ref::Wmh(doc.into(), Ver::new(1), None)],
        ..decide_by(lead)
    };
    let id = asked(&mut world, worker, own);
    close(&mut world, doc.into(), "codex");
    let mut revised = world.clone();
    revise(&mut revised, doc);
    for mut world in [world, revised] {
        let got = world.decide(&by(lead), &conclude(&world.clone(), id));
        assert_eq!(why(got), (Reason::Withheld, vec![doc.into()]));
        let old = ConcludeItem {
            for_old_target: true,
            ..item(&world, id, say("答え"))
        };
        world.run(&by(lead), &conclude_all(vec![old]));
        assert!(world.conclusions.last().unwrap().for_old_target);
    }
}

/// WMH-1、17：対象の報告には版がないが、読めなければ、同じように断る。文書と混ぜても、まとめても同じ。
#[test]
fn wmh_1_17_a_withheld_report_stops_the_conclusion() {
    let (mut world, [user, _, lead, worker, _]) = team_of_five();
    let task = world.put_fixed_task(user, Some(worker), TaskState::Done);
    let report = Obj::from(world.accepted(task).unwrap().unwrap().report);
    let doc = Obj::from(world.put_doc(user));
    let to_report = Ref::Wmh(report, None, None);
    let to_doc = Ref::Wmh(doc, Ver::new(1), None);
    let ask = |world: &mut World, targets: &[&Ref]| {
        let own = QuestionDraft {
            targets: targets.iter().map(|to| (*to).clone()).collect(),
            ..decide_by(lead)
        };
        asked(world, worker, own)
    };
    let free = ask(&mut world, &[]);
    let only = ask(&mut world, &[&to_report]);
    let mixed = [
        ask(&mut world, &[&to_doc, &to_report]),
        ask(&mut world, &[&to_report, &to_doc]),
    ];
    let all = [only, mixed[0], mixed[1]];
    let both = |world: &World, id| {
        let items = [free, id].map(|id| item(world, id, say("答え")));
        conclude_all(items.into())
    };
    for id in all {
        assert!(
            world
                .decide(&by(lead), &conclude(&world.clone(), id))
                .is_ok()
        );
        assert!(world.decide(&by(lead), &both(&world.clone(), id)).is_ok());
    }
    close(&mut world, report, "codex");
    for id in all {
        let got = world.decide(&by(lead), &conclude(&world.clone(), id));
        assert_eq!(why(got), (Reason::Withheld, vec![report]));
        let got = world.decide(&by(lead), &both(&world.clone(), id));
        assert_eq!(why(got), (Reason::Withheld, vec![id.into(), report]));
        let old = ConcludeItem {
            for_old_target: true,
            ..item(&world, id, say("答え"))
        };
        assert!(world.decide(&by(lead), &conclude_all(vec![old])).is_ok());
    }
}

/// まとめての確定では、入力の不足で断るときも、どの問いかを示す。一つだけなら、示さない。
#[test]
fn wmh_11_a_batch_names_the_question_that_lacks_something() {
    let (mut world, [user, _, _, worker, _]) = team_of_five();
    let [one, two] = [0; 2].map(|_| asked(&mut world, worker, decide_by(user)));
    let doc = world.put_doc(user);
    let base = item(&world, two, say("答え"));
    let loose = ConclusionInput {
        evidence: vec![Ref::Wmh(doc.into(), None, None)],
        ..say("答え")
    };
    let chosen = ConclusionInput {
        choice: Some(1),
        ..ConclusionInput::default()
    };
    let with = |answer| ConcludeItem {
        answer,
        ..base.clone()
    };
    let bare = ConcludeItem {
        expect: None,
        ..base.clone()
    };
    for (wrong, reason) in [
        (bare, Reason::Missing(Input::Expect)),
        (
            with(ConclusionInput::default()),
            Reason::Missing(Input::Choice),
        ),
        (with(loose), Reason::Unfit(Input::Evidence)),
        (with(chosen), Reason::Unfit(Input::Choice)),
    ] {
        let good = item(&world, one, say("答え"));
        let got = world.decide(&by(user), &conclude_all(vec![good, wrong.clone()]));
        assert_eq!(why(got), (reason, vec![two.into()]));
        let got = world.decide(&by(user), &conclude_all(vec![wrong]));
        assert_eq!(why(got), (reason, vec![]));
    }
    // 一つに決められない誤りでは、示さない
    for items in [vec![], vec![base.clone(), base.clone()]] {
        assert_eq!(why(world.decide(&by(user), &conclude_all(items))).1, []);
    }
}

/// WMH-21、25：宛先本人の答えは、代理で記録したエージェントにも、自分の判断では取り消せない。
#[test]
fn wmh_21_25_a_recorder_cannot_undo_the_asked_persons_answer() {
    let (mut world, [user, _, lead, worker, _]) = team_of_five();
    let goal = world.put_goal(user, &[]);
    world.run(&by(user), &pass(Node::Goal(goal), Right::Answer, lead));
    let own = QuestionDraft {
        links: vec![Node::Goal(goal)],
        ..decide_by(user)
    };
    let id = asked(&mut world, worker, own);
    world.run(&proxy(lead, user), &conclude(&world.clone(), id));
    let got = world.decide(&by(lead), &reopen(id));
    assert_eq!(why(got), (Reason::ConcludedByAsked, vec![id.into()]));
    world.run(&proxy(lead, user), &reopen(id));
    assert_eq!(question(&world, id).now.state, QuestionState::Open);
    // 自分の判断で答えたものなら、取り消せる
    world.run(&by(lead), &conclude(&world.clone(), id));
    assert!(world.decide(&by(lead), &reopen(id)).is_ok());
}

/// まとめての確定は、一つでも通らなければ全体を断り、どの問いかを示す。代理の記録は、問いごとに残る。
#[test]
fn wmh_25_a_batch_is_all_or_nothing() {
    let (mut world, [user, other, lead, worker, _]) = team_of_five();
    let [one, two] = [0; 2].map(|_| asked(&mut world, worker, decide_by(user)));
    let foreign = asked(&mut world, worker, decide_by(other));
    let marked = QuestionDraft {
        person_only: true,
        ..decide_by(user)
    };
    let marked = asked(&mut world, worker, marked);
    let gone = asked(&mut world, worker, decide_by(user));
    world.run(&by(worker), &withdraw(gone));
    let hidden = asked(&mut world, worker, decide_by(user));
    close(&mut world, hidden.into(), "codex");
    let doc = world.put_doc(user);
    let about = QuestionDraft {
        targets: vec![Ref::Wmh(doc.into(), Ver::new(1), None)],
        ..decide_by(user)
    };
    let about = asked(&mut world, worker, about);
    revise(&mut world, doc);
    let with = |world: &World, id| {
        let all = [one, id].map(|id| item(world, id, say("答え")));
        conclude_all(all.into())
    };
    for (id, reason) in [
        (foreign, Reason::NotConcluder),
        (marked, Reason::AskedOnly),
        (gone, Reason::WrongState),
        (hidden, Reason::Withheld),
    ] {
        let got = world.decide(&proxy(lead, user), &with(&world.clone(), id));
        assert_eq!(why(got), (reason, vec![id.into()]));
    }
    let got = world.decide(&proxy(lead, user), &with(&world.clone(), about));
    let reject = refused(got);
    let expected = [(about.into(), None), (doc.into(), Ver::new(2))];
    assert_eq!(
        (reject.reason, &reject.refs[..]),
        (Reason::TargetChanged, &expected[..])
    );

    let outcome = world.run(&proxy(lead, user), &with(&world.clone(), two));
    let rows = world.conclusions.iter();
    let expected = rows.map(|own| {
        (
            own.question.into(),
            Some(own.version),
            Decision::Conclude,
            Some(own.id.0),
        )
    });
    assert_eq!(proxies(&outcome), expected.collect::<Vec<_>>());
    assert_eq!(world.conclusions.len(), 2);
}

/// 決まったことを、起票と確定を一度に残す。確定した問いだけに、終結の履歴と、確定を指す代理の記録が付く。
#[test]
fn wmh_14_asking_and_concluding_at_once() {
    let (mut world, [user, other, lead, worker, _]) = team_of_five();
    let decided = |to, requester| QuestionDraft {
        conclusion: Some(say("答え")),
        requester: Some(requester),
        ..decide_by(to)
    };
    let op = Op::QuestionAsk(QuestionAsk {
        group_title: Some("組の題".into()),
        questions: vec![decided(user, worker), decide_by(user)],
    });
    let outcome = world.run(&proxy(lead, user), &op);
    let [first, second] = [0, 1].map(|at| outcome.items[at].obj);
    let states = outcome.changes.iter().filter_map(|change| match change {
        Change::Event(own) if own.obj == first => {
            Some((own.kind, own.version, own.from.clone(), own.to.clone()))
        }
        _ => None,
    });
    let state = |own| Some(Value::State(State::Question(own)));
    let (open, resolved) = (state(QuestionState::Open), state(QuestionState::Resolved));
    let one = Ver::new(1);
    let expected = [
        (EventKind::Created, one, None, open.clone()),
        (EventKind::State, one, open, resolved),
    ];
    assert_eq!(states.collect::<Vec<_>>(), expected);
    let record = world.conclusions[0].id.0;
    assert_eq!(
        proxies(&outcome),
        [
            (first, one, Decision::Conclude, Some(record)),
            (second, one, Decision::Register, None),
        ]
    );
    // 確定できる人が判断したときだけ
    for (who, reason) in [
        (other, Reason::NotConcluder),
        (worker, Reason::AskerCannotConclude),
    ] {
        let got = world.decide(&by(who), &ask_one(decided(user, worker)));
        assert_eq!(why(got).0, reason);
    }
    let fact = QuestionDraft {
        kind: QuestionKind::Fact,
        to: None,
        ..decided(user, worker)
    };
    assert_eq!(
        why(world.decide(&by(lead), &ask_one(fact.clone()))).0,
        Reason::NotAsker
    );
    world.run(&by(worker), &ask_one(fact));
}

/// WMH-17：答えの根拠も、あって、読む相手に送れるものだけ。起票と一度に確定するときも同じ。
#[test]
fn wmh_17_grounds_are_read_first() {
    let (mut world, [_, _, lead, worker, _]) = team_of_five();
    let [doc, hidden] = [0; 2].map(|_| world.put_doc(worker));
    close(&mut world, hidden.into(), "codex");
    let id = asked(&mut world, worker, decide_by(lead));
    for (doc, no, reason) in [
        (hidden, 1, Some(Reason::Withheld)),
        (doc, 2, Some(Reason::NotFound)),
        (doc, 1, None),
    ] {
        let answer = ConclusionInput {
            evidence: vec![Ref::Wmh(doc.into(), Ver::new(no), None)],
            ..say("答え")
        };
        let own = QuestionDraft {
            conclusion: Some(answer.clone()),
            ..decide_by(lead)
        };
        for op in [ask_one(own), conclude_all(vec![item(&world, id, answer)])] {
            let got = world.decide(&by(lead), &op);
            match reason {
                Some(reason) => assert_eq!(why(got), (reason, vec![doc.into()]), "{op:?}"),
                None => assert!(got.is_ok(), "{got:?}"),
            }
        }
    }
}

/// 3章「依存と待つ理由」：待っている問いが終結すると解け、再開するとまた待つ。Task自身は変わらない。
#[test]
fn wmh_15_a_conclusion_frees_the_waiting_task() {
    let (mut world, [user, _, _, worker, _]) = team_of_five();
    let task = world.put_fixed_task(user, Some(worker), TaskState::InProgress);
    let id = asked(&mut world, worker, decide_by(user));
    let wait = TaskWait {
        task,
        expect: None,
        step: WaitStep::Add {
            kind: WaitKind::Question,
            on: Some(id),
            text: None,
            blocks: true,
        },
    };
    world.run(&by(worker), &Op::TaskWait(wait));
    let before = self::task(&world, task);
    let held = Standing {
        waiting: vec![(Waiting::Question(id), true)],
        review: vec![],
    };
    let start = runs::start(task);
    world.run(&by(user), &defer(id));
    assert_eq!(standing(&world, task), Ok(held.clone()));
    let got = world.decide(&by(worker), &start);
    assert_eq!(why(got), (Reason::StillWaiting, vec![id.into()]));
    world.run(&by(user), &conclude(&world.clone(), id));
    assert_eq!(standing(&world, task), Ok(Standing::default()));
    assert!(world.decide(&by(worker), &start).is_ok());
    world.run(&by(user), &reopen(id));
    assert_eq!(standing(&world, task), Ok(held.clone()));
    // 取り下げは見直しになり、取り下げから再開すれば、待つだけに戻る
    world.run(&by(worker), &withdraw(id));
    let review = vec![Review::QuestionWithdrawn(id)];
    assert_eq!(standing(&world, task).unwrap().review, review);
    world.run(&by(worker), &reopen(id));
    assert_eq!(standing(&world, task), Ok(held));
    assert_eq!(self::task(&world, task), before);
}

/// WMH-33：答え、範囲、条件、理由は、それだけの値を持つ。問いの値は変わらない。
#[test]
fn wmh_33_what_is_added_keeps_its_own_value() {
    let (mut world, [user, _, lead, worker, _]) = team_of_five();
    let id = asked(&mut world, worker, decide_by(user));
    let mut request = proxy(lead, user);
    request.conversation = Conversation::Value(deny("d"));
    let held = question(&world, id).now.held.audience;
    let answer = ConclusionInput {
        scope: Some("範囲".into()),
        ..say("答え")
    };
    let mut fields = BTreeSet::new();
    for op in [
        defer(id),
        conclude_all(vec![ConcludeItem {
            expect: Some(Rev(2)),
            ..item(&world, id, answer)
        }]),
        reopen(id),
    ] {
        let outcome = world.run(&request, &op);
        for change in &outcome.changes {
            let Change::Text(own) = change else { continue };
            assert_eq!(own.audience.as_ref().unwrap().ai, deny("d"));
            fields.insert(own.field.name());
        }
        assert_eq!(question(&world, id).now.held.audience, held);
    }
    let expected = [
        "conclusion",
        "conclusion_scope",
        "deferred_until",
        "reason",
        "reference",
    ];
    assert_eq!(fields, expected[..4].iter().copied().collect());
}

/// 7章、WMH-17：組の題は、組の問いをすべて送れる相手にだけ示す。後から厳しくなっても同じ。
#[test]
fn wmh_17_a_group_title_is_shown_with_every_question() {
    let (mut world, [user, _, _, worker, _]) = team_of_five();
    let op = Op::QuestionAsk(QuestionAsk {
        group_title: Some("組の題".into()),
        questions: vec![decide_by(user), decide_by(user)],
    });
    let outcome = world.run(&by(worker), &op);
    let ids = [0, 1].map(|at| outcome.items[at].obj);
    let group = question(&world, QuestionId(ids[0].id)).group.unwrap();
    let readers = || {
        [
            Reader::Human,
            Reader::Ai(provider("claude")),
            Reader::Ai(provider("codex")),
            Reader::AnyAi,
        ]
    };
    let title = world.groups[&group];
    let shows = |world: &World| {
        let value = text_value(world, title).unwrap();
        readers().map(|own| value.readable(&own))
    };
    assert_eq!(shows(&world), [true; 4]);
    for id in ids {
        let mut world = world.clone();
        close(&mut world, id, "codex");
        assert_eq!(shows(&world), [true, true, false, false]);
    }
    // 題だけが送れないときも、示さない
    world
        .texts
        .get_mut(&title)
        .unwrap()
        .audience
        .as_mut()
        .unwrap()
        .ai = deny("claude");
    assert_eq!(shows(&world), [true, false, true, false]);
}
