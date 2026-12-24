//! 誰の番か。番であることと、その操作が通ることを照らす。
//!
//! 通るかの期待は、操作の試験の、規則の関数を使わずに書いた `allowed` を使う。

use std::vec;

use super::*;

/// `objects` のうち、問い、Task、Goalについて、すべての人の番を確かめる。
pub fn check(world: &World, objects: &[Obj]) {
    for obj in objects {
        for who in &world.actors {
            check_one(world, *obj, &world.actor(*who));
        }
    }
}

fn check_one(world: &World, obj: Obj, who: &Actor) {
    if who.now.state == Life::Retired {
        return;
    }
    let Some(object) = world.objects.get(&obj) else {
        return;
    };
    let mut request = by(who.id);
    let reader = match who.kind {
        ActorKind::Person => Reader::Human,
        ActorKind::Agent => Reader::Ai(provider("claude")),
        ActorKind::Automation => Reader::Index,
    };
    request.given.reader_arg = Some(reader.clone());
    let sends = |obj: Obj| flow::sends(&audience_of(world, &world.objects[&obj]).unwrap(), &reader);
    let expect = Some(object.item(false).rev);
    let turn = |answered| turn_of(world, who, obj, answered).unwrap();
    // 送れないものへの操作は、番でも断られる
    if !sends(obj) {
        return;
    }
    match object {
        Object::Question(own) => {
            let answer = ConclusionInput {
                text: Some("答え".into()),
                ..ConclusionInput::default()
            };
            let item = ConcludeItem {
                question: own.id,
                expect,
                answer,
                // 対象に新しい版が出ているかは、番を変えない
                for_old_target: true,
            };
            let op = Op::QuestionConclude(QuestionConclude { items: vec![item] });
            let people = tasks::people(world, &request).unwrap();
            let open = own.now.state == QuestionState::Open;
            let may = open && questions::allowed(world, &request, &op, &people);
            let expected = match own.kind {
                QuestionKind::Decide => [may.then_some(Turn::Decide); 2],
                QuestionKind::Fact => {
                    let asked = open && who.kind != ActorKind::Automation && own.to == Some(who.id);
                    [asked.then_some(Turn::Answer), may.then_some(Turn::Judge)]
                }
            };
            assert_eq!([turn(false), turn(true)], expected, "{who:?} {own:?}");
        }
        Object::Task(own) => {
            let Some(report) = own.now.in_review else {
                assert_eq!(turn(false), None);
                return;
            };
            if !sends(report.into()) {
                return;
            }
            // 差し戻しは、自分の結果でも、古い版でも通る
            let op = Op::TaskReturn(TaskReturn {
                task: own.id,
                expect,
                reason: "理由".into(),
            });
            let may = accept::allowed(world, &request, &op, who);
            let Some(Object::Report(of)) = world.objects.get(&report.into()) else {
                panic!()
            };
            let mine = who.id == of.executor || who.id == of.made.by;
            let expected = may.then_some(Turn::Review {
                report,
                own_result: mine && who.kind == ActorKind::Agent,
                old_version: Some(of.task_version) != own.now.version.now,
            });
            assert_eq!(turn(false), expected, "{who:?} {own:?}");
        }
        Object::Goal(own) => {
            let op = Op::GoalAchieve(GoalAchieve {
                goal: own.id,
                expect,
                note: None,
            });
            let may = achieve::allowed(world, &request, &op, who);
            assert_eq!(turn(false), may.then_some(Turn::Achieve), "{who:?} {own:?}");
        }
        _ => assert_eq!(turn(false), None),
    }
}
