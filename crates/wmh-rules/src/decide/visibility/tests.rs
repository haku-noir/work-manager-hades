use std::{collections::BTreeMap, convert::Infallible, vec};

use super::*;
use crate::tests::world::*;

const KINDS: [Kind; 7] = [
    Kind::Project,
    Kind::Goal,
    Kind::Question,
    Kind::Task,
    Kind::Report,
    Kind::Artifact,
    Kind::Doc,
];

/// 種類ごとに一つずつの対象。`KINDS` の順。
fn one_of_each() -> (World, ActorId, [Obj; 7]) {
    let mut world = World::team();
    let user = world.actors[0];
    let task = world.put_task(user, None, &[]);
    let (_, report, artifact) = world.put_report(task, user, &[]);
    let all = [
        world.projects[0].into(),
        world.put_goal(user, &[]).into(),
        world.put_question(user, user, &[]).into(),
        task.into(),
        report.into(),
        artifact.into(),
        world.put_doc(user).into(),
    ];
    (world, user, all)
}

/// 今の世界で、部品だけを動かす。
fn at<T>(
    world: &World,
    request: &Request,
    work: impl FnOnce(&mut Desk<World>) -> Result<T, Stop<Infallible>>,
) -> Result<(T, Outcome), Stop<Infallible>> {
    let (mut ids, mut result) = (Counter(5000), None);
    let outcome = at_desk(world, &mut ids, request, |desk| {
        result = Some(work(desk)?);
        Ok(([world.projects[1].into()].into(), Decision::Edit))
    })?;
    Ok((result.unwrap(), outcome))
}

fn close(world: &mut World, obj: Obj, name: &str) {
    let own = world.objects.get_mut(&obj).unwrap().audience_mut().unwrap();
    *own = own.strictest(&Audience {
        ai: deny(name),
        external: External::None,
    });
}

/// 7章の「作るときの値」の表。結ぶ先の値を引き継ぐ種類の組。
#[test]
fn wmh_26_ties_hand_down_by_the_table() {
    let (world, user, all) = one_of_each();
    for (from, obj) in KINDS.into_iter().zip(all) {
        let mut world = world.clone();
        close(&mut world, obj, "codex");
        let expected: &[Kind] = match from {
            Kind::Project => &[
                Kind::Goal,
                Kind::Question,
                Kind::Task,
                Kind::Artifact,
                Kind::Doc,
            ],
            Kind::Goal => &[Kind::Question, Kind::Task],
            Kind::Task => &[Kind::Question, Kind::Task, Kind::Report, Kind::Artifact],
            _ => &[],
        };
        let mut request = by(user);
        request.given.reader_arg = Some(Reader::Human);
        for to in KINDS {
            let basis = Basis {
                ties: &[obj],
                ..Basis::default()
            };
            let ((value, warned), _) = at(&world, &request, |desk| {
                let sources = desk.sources(to, basis)?;
                let value = desk.made_value(obj, (None, None), &sources)?;
                Ok((value, desk.warnings.len()))
            })
            .unwrap();
            let handed = expected.contains(&to);
            assert_eq!(value.ai == deny("codex"), handed, "{from:?} {to:?}");
            assert_eq!(warned, usize::from(handed));
        }
    }
}

/// WMH-26、33：指定、内容の元、成果物の元、結ぶ先、会話の値の、すべてを合わせる。
#[test]
fn wmh_26_a_made_value_joins_every_source() {
    let (mut world, user, [project, goal, _, _, report, artifact, _]) = one_of_each();
    let agent = world.actors[2];
    for (obj, name) in [(project, "a"), (goal, "b"), (report, "c"), (artifact, "d")] {
        close(&mut world, obj, name);
    }
    let foreign = Ref::parse("kbp:source/01QAP30VM0P3WHJWZ8S2GTZJ0Y@1").unwrap();
    let limit = Audience {
        ai: deny("e"),
        external: External::Public,
    };
    let derived_from = [
        Origin {
            to: foreign.clone(),
            audience: Some(limit),
        },
        Origin {
            to: Ref::Wmh(report, None, None),
            audience: None,
        },
    ];
    // 値を持たない外の元は、成果物の元では数えない
    let made_from = [Ref::Wmh(artifact, Ver::new(1), None), foreign];
    let ties = [project, goal];
    let basis = Basis {
        derived_from: &derived_from,
        made_from: &made_from,
        ties: &ties,
    };
    let mut request = by(agent);
    request.given.reader_env = Some(Reader::Ai(provider("reader")));
    request.conversation = Conversation::Value(deny("f"));
    let make = |request: &Request| {
        at(&world, request, |desk| {
            let sources = desk.sources(Kind::Task, basis)?;
            let given = (Some(deny("g")), Some(External::Public));
            desk.made_value(goal, given, &sources)
        })
    };
    let (value, _) = make(&request).unwrap();
    let names = ["a", "b", "c", "d", "e", "f", "g"];
    let all = names.map(|name| (provider(name), Permission::Deny));
    assert_eq!(value.ai, Ai::new(Permission::Allow, BTreeMap::from(all)));
    assert_eq!(value.external, External::None);
    // 人が書くなら、会話の値は合わせない
    let (value, _) = make(&Request {
        conversation: Conversation::Value(deny("f")),
        ..{
            let mut own = by(user);
            own.given.reader_arg = Some(Reader::Human);
            own
        }
    })
    .unwrap();
    let all = names.into_iter().filter(|name| *name != "f");
    let all = all.map(|name| (provider(name), Permission::Deny)).collect();
    assert_eq!(value.ai, Ai::new(Permission::Allow, all));

    // WMH-17：送れない元や結ぶ先は、参照を示して断る
    for (name, obj) in [("a", project), ("c", report), ("d", artifact)] {
        request.given.reader_env = Some(Reader::Ai(provider(name)));
        let Err(Stop::Reject(reject)) = make(&request) else {
            panic!("{name}")
        };
        assert_eq!((reject.reason, reject.refs[0].0), (Reason::Withheld, obj));
    }
}

/// WMH-26、32：後から厳しい相手に結ぶと、結んだものと、それを元にした記録が厳しくなる。下に
/// 結んだだけの記録には伝わらない。
#[test]
fn wmh_32_a_later_tie_closes_the_object() {
    let (mut world, user, [project, goal, _, task, report, artifact, doc]) = one_of_each();
    let Node::Task(parent) = world.nodes[0] else {
        panic!()
    };
    let child = Obj::from(world.put_task(user, Some(parent), &[]));
    close(&mut world, goal, "codex");
    let mut request = by(user);
    request.given.reader_arg = Some(Reader::Human);
    let ((), outcome) = at(&world, &request, |desk| desk.tie(task, &[project, goal])).unwrap();
    world.apply(&outcome);
    let denied = |obj: &Obj| world.objects[obj].audience().unwrap().ai == deny("codex");
    let after = [task, report, artifact, child, doc, project].map(|obj| denied(&obj));
    assert_eq!(after, [true, true, true, false, false, false]);
    assert_eq!(outcome.warnings.len(), 1);
    // もう同じか、引き継がない組なら、変わらない
    let again = at(&world, &request, |desk| desk.tie(task, &[goal]))
        .unwrap()
        .1;
    let unrelated = at(&world, &request, |desk| desk.tie(doc, &[goal]))
        .unwrap()
        .1;
    assert_eq!((again.changes, unrelated.changes), (vec![], vec![]));
}

/// WMH-17：後から結ぶ部品は、結ばれる対象も読めなければ断る。その値がどうでも、答えは同じ。
#[test]
fn wmh_17_a_later_tie_needs_a_readable_object() {
    let (mut world, user, [_, goal, _, task, ..]) = one_of_each();
    close(&mut world, goal, "codex");
    let mut request = by(user);
    request.given.reader_arg = Some(Reader::Ai(provider("claude")));
    close(&mut world, task, "claude");
    for _ in 0..2 {
        let Err(Stop::Reject(reject)) = at(&world, &request, |desk| desk.tie(task, &[goal])) else {
            panic!()
        };
        assert_eq!(
            (reject.reason, reject.refs),
            (Reason::Withheld, vec![(task, None)])
        );
        close(&mut world, task, "codex");
    }
}

/// WMH-17：警告にも、操作の前に読めなかった対象の参照を出さない。
#[test]
fn wmh_17_warnings_leave_out_what_was_withheld() {
    let (mut world, user, [_, goal, _, task, ..]) = one_of_each();
    close(&mut world, task, "claude");
    let mut request = by(user);
    request.given.reader_arg = Some(Reader::Ai(provider("claude")));
    let ((), outcome) = at(&world, &request, |desk| {
        for obj in [task, goal] {
            desk.warn(WarningCode::StricterApplied, obj);
        }
        Ok(())
    })
    .unwrap();
    let warned = outcome.warnings.iter().map(|own| own.obj);
    assert!(warned.eq([Some((goal, None))]));
}

/// WMH-26：値をたどれない元は、どの種類を作るときも、読む前に断る。
#[test]
fn wmh_26_untraceable_sources_are_refused_for_every_kind() {
    let (world, user, [.., task, _, _, _]) = one_of_each();
    let parse = |text: &str| Ref::parse(text).unwrap();
    let missing = parse("wmh:task/00000000000000000000000005");
    let run = world
        .objects
        .keys()
        .find(|obj| obj.kind == Kind::Run)
        .unwrap();
    let not_allowed = [Obj::from(user), *run].map(|obj| {
        let refs = vec![(obj, None)];
        (Ref::Wmh(obj, None, None), Reason::OriginNotAllowed, refs)
    });
    let broken = (parse("wmh:bad"), Reason::MalformedOrigin, vec![]);
    let foreign = parse("kbp:source/01QAP30VM0P3WHJWZ8S2GTZJ0Y@1");
    let no_value = Reason::Missing(Input::DerivedFrom);
    let open = Some(Audience::unrestricted());
    let sources = |kind, derived_from: &[Origin], made_from: &[Ref]| {
        let basis = Basis {
            derived_from,
            made_from,
            ties: &[],
        };
        let got = at(&world, &by(user), |desk| desk.sources(kind, basis));
        got.map(|own| own.0).map_err(|stop| match stop {
            Stop::Reject(reject) => (reject.reason, reject.refs),
            other => panic!("{other:?}"),
        })
    };
    let origin = |to: &Ref, audience: &Option<Audience>| Origin {
        to: to.clone(),
        audience: audience.clone(),
    };
    for kind in KINDS {
        for (to, reason, refs) in not_allowed.iter().chain([&broken]) {
            let expected = Err((*reason, refs.clone()));
            // 先に挙げた元がなくても、形の誤りを先に知らせる
            let derived = [origin(&missing, &None), origin(to, &open)];
            assert_eq!(sources(kind, &derived, &[]), expected, "{kind:?} {to:?}");
            let made = [missing.clone(), to.clone()];
            assert_eq!(sources(kind, &[], &made), expected, "{kind:?} {to:?}");
        }
        let got = sources(kind, &[origin(&foreign, &None)], &[]);
        assert_eq!(got, Err((no_value, vec![])), "{kind:?}");
        // 成果物の元なら、ほかの製品の値は求めない
        let made = [foreign.clone(), Ref::Wmh(task, None, None)];
        assert_eq!(sources(kind, &[], &made).map(|own| own.len()), Ok(1));
    }
}
