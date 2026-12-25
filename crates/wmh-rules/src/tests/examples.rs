//! 一つずつの場面。

use std::{format, vec};

use super::*;

pub fn refused(stop: Decided) -> Reject {
    match stop {
        Err(Stop::Reject(reject)) => reject,
        other => panic!("{other:?}"),
    }
}

/// 管理者、管理者でない人、エージェント、自動処理。
pub fn team() -> (World, [ActorId; 4]) {
    let world = World::team();
    let actors = world.actors.clone().try_into().unwrap();
    (world, actors)
}

/// WMH-40：渡された人と読む相手は、引数で替えられない。`ai` に狭めることだけができる。
#[test]
fn wmh_40_the_given_caller_is_not_replaced() {
    let (world, [admin, _, agent, automation]) = team();
    let claude = || Some(Reader::Ai(provider("claude")));
    let codex = || Some(Reader::Ai(provider("codex")));
    for (actor_env, actor_arg, reader_env, reader_arg, expected) in [
        (
            Some(agent),
            None,
            claude(),
            None,
            Ok((Some(agent), claude())),
        ),
        (
            Some(agent),
            Some(agent),
            claude(),
            claude(),
            Ok((Some(agent), claude())),
        ),
        (
            None,
            Some(admin),
            None,
            Some(Reader::Human),
            Ok((Some(admin), Some(Reader::Human))),
        ),
        (
            None,
            None,
            claude(),
            Some(Reader::AnyAi),
            Ok((None, Some(Reader::AnyAi))),
        ),
        (None, None, None, None, Ok((None, Some(Reader::AnyAi)))),
        (
            Some(automation),
            None,
            Some(Reader::Index),
            None,
            Ok((Some(automation), Some(Reader::Index))),
        ),
        (
            Some(agent),
            Some(automation),
            None,
            None,
            Err(Reason::OtherActor),
        ),
        (
            Some(agent),
            None,
            claude(),
            codex(),
            Err(Reason::OtherReader),
        ),
        (
            Some(agent),
            None,
            Some(Reader::AnyAi),
            claude(),
            Err(Reason::OtherReader),
        ),
        (
            Some(agent),
            None,
            claude(),
            Some(Reader::Human),
            Err(Reason::OtherReader),
        ),
        (
            Some(admin),
            None,
            None,
            None,
            Err(Reason::PersonByEnvironment),
        ),
        (
            None,
            Some(agent),
            None,
            Some(Reader::Human),
            Err(Reason::ReaderNotAllowed),
        ),
        (
            None,
            Some(agent),
            None,
            Some(Reader::Index),
            Err(Reason::ReaderNotAllowed),
        ),
        (
            None,
            Some(admin),
            None,
            Some(Reader::Index),
            Err(Reason::ReaderNotAllowed),
        ),
        (
            None,
            None,
            None,
            Some(Reader::Human),
            Err(Reason::Missing(Input::As)),
        ),
        (
            None,
            None,
            Some(Reader::Index),
            None,
            Err(Reason::Missing(Input::As)),
        ),
        (
            None,
            Some(ActorId(Ulid::from_bits(1))),
            None,
            None,
            Err(Reason::NotFound),
        ),
    ] {
        let given = Given {
            actor_env,
            actor_arg,
            reader_env,
            reader_arg,
        };
        let got = match caller(&world, &given) {
            Ok(caller) => Ok((caller.actor.map(|own| own.id), Some(caller.reader))),
            Err(Stop::Reject(reject)) => Err(reject.reason),
            Err(other) => panic!("{other:?}"),
        };
        assert_eq!(got, expected, "{given:?}");
    }
    for (reason, rule) in [
        (Reason::OtherActor, Some(40)),
        (Reason::OtherReader, Some(40)),
        (Reason::PersonByEnvironment, None),
    ] {
        let refs = Vec::new();
        let criteria = vec![];
        let own = Reject {
            reason,
            refs,
            criteria,
        };
        assert_eq!(own.rule(), rule);
    }
}

/// WMH-23、24、25：誰が何を登録し、変えられるか。
#[test]
fn who_may_register_and_change() {
    use {ActorKind::*, Reason::*};
    let (mut world, [admin, person, agent, automation]) = team();
    let title = Some("別の題".into());
    let retitle = Op::ProjectEdit(ProjectEdit {
        title,
        ..edit_project(world.projects[0])
    });
    let project = Op::ProjectAdd(add_project());
    let name = Some("別の名前".into());
    let rename = Op::ActorEdit(ActorEdit {
        name,
        ..edit_actor(agent)
    });
    let no_source = Request {
        source: None,
        ..proxy(agent, admin)
    };
    let nobody = Request {
        given: Given::default(),
        ..by(admin)
    };
    for (request, op, expected) in [
        (by(automation), add_actor(Agent, false), None),
        (by(agent), add_actor(Agent, false), None),
        (by(person), add_actor(Automation, false), None),
        (by(person), add_actor(Person, false), Some(NotAdmin)),
        (by(agent), add_actor(Person, false), Some(NotAdmin)),
        (
            by(automation),
            add_actor(Person, false),
            Some(AutomationCannotDecide),
        ),
        (by(admin), add_actor(Person, false), None),
        (proxy(agent, admin), add_actor(Person, false), None),
        (
            proxy(agent, person),
            add_actor(Person, false),
            Some(NotAdmin),
        ),
        (by(admin), add_actor(Person, true), None),
        (by(admin), add_actor(Agent, true), Some(AdminNotPerson)),
        (by(person), add_actor(Person, true), Some(NotAdmin)),
        (
            proxy(agent, admin),
            add_actor(Person, true),
            Some(NeedsPerson),
        ),
        (by(admin), nominate(person), None),
        (by(admin), nominate(agent), Some(AdminNotPerson)),
        (by(person), nominate(person), Some(NotAdmin)),
        (proxy(agent, admin), nominate(person), Some(NeedsPerson)),
        (by(agent), nominate(person), Some(NeedsPerson)),
        (by(admin), rename.clone(), None),
        (proxy(agent, admin), rename.clone(), None),
        (by(agent), rename, Some(NotAdmin)),
        (by(admin), project.clone(), None),
        (by(person), project.clone(), Some(NotAdmin)),
        (by(automation), project, Some(AutomationCannotDecide)),
        (proxy(agent, admin), retitle.clone(), None),
        (by(agent), retitle.clone(), Some(NotAdmin)),
        (by(automation), retitle, Some(AutomationCannotDecide)),
        // 代理の記録そのものの条件
        (
            proxy(admin, person),
            add_actor(Agent, false),
            Some(ProxyNotAllowed),
        ),
        (
            proxy(automation, admin),
            add_actor(Agent, false),
            Some(ProxyNotAllowed),
        ),
        (
            proxy(agent, automation),
            add_actor(Agent, false),
            Some(ProxyNotAllowed),
        ),
        (
            no_source,
            add_actor(Person, false),
            Some(Missing(Input::Source)),
        ),
        (nobody, add_actor(Agent, false), Some(Missing(Input::As))),
    ] {
        let got = world.decide(&request, &op);
        match expected {
            None => assert!(got.is_ok(), "{got:?} {request:?} {op:?}"),
            Some(reason) => assert_eq!(refused(got).reason, reason, "{request:?} {op:?}"),
        }
    }
}

pub fn nominate(actor: ActorId) -> Op {
    let admin = Some(true);
    Op::ActorEdit(ActorEdit {
        admin,
        ..edit_actor(actor)
    })
}

pub fn retire(actor: ActorId) -> Op {
    let state = Some(Life::Retired);
    Op::ActorEdit(ActorEdit {
        state,
        ..edit_actor(actor)
    })
}

/// WMH-24：最後の管理者は、外すことも、活動を終えることもできない。
#[test]
fn wmh_24_the_last_admin_stays() {
    let (mut world, [admin, person, agent, _]) = team();
    let no = Some(false);
    let drop = Op::ActorEdit(ActorEdit {
        admin: no,
        ..edit_actor(admin)
    });
    for op in [&drop, &retire(admin)] {
        let reject = refused(world.decide(&by(admin), op));
        assert_eq!((reject.code(), reject.rule()), (Code::Blocked, Some(24)));
        assert_eq!(reject.refs, [(admin.into(), None)]);
    }
    // 活動を終えた管理者は数えず、操作も、判断の代理もできない
    world.run(&by(admin), &nominate(person));
    assert!(world.decide(&by(admin), &drop).is_ok());
    world.run(&by(admin), &retire(person));
    for (request, reason) in [
        (by(admin), Reason::LastAdmin),
        (by(person), Reason::Retired),
        (proxy(agent, person), Reason::Retired),
    ] {
        assert_eq!(refused(world.decide(&request, &drop)).reason, reason);
    }
}

/// WMH-5、11：Projectの親子の循環と、古い更新番号を断る。親の更新番号も1増える。
#[test]
fn projects_keep_a_tree_and_their_numbers() {
    let (mut world, [admin, _, agent, _]) = team();
    let child = |parent| {
        Op::ProjectAdd(ProjectAdd {
            parent,
            ..add_project()
        })
    };
    let items = |outcome: &Outcome| -> Vec<_> {
        let items = outcome.items.iter();
        items
            .map(|item| (item.obj, item.rev.0, item.made))
            .collect()
    };
    let top = world.projects[0];
    let outcome = world.run(&by(admin), &child(Some(top)));
    let middle = world.projects[2];
    assert_eq!(
        items(&outcome),
        [(middle.into(), 1, true), (top.into(), 2, false)]
    );
    world.run(&by(admin), &child(Some(middle)));
    let low = world.projects[3];
    let edit = |project, expect: Option<u64>, parent| {
        let (expect, parent) = (expect.map(Rev), Some(parent));
        Op::ProjectEdit(ProjectEdit {
            expect,
            parent,
            ..edit_project(project)
        })
    };
    for parent in [top, middle, low] {
        let reject = refused(world.decide(&by(admin), &edit(top, None, Some(parent))));
        assert_eq!((reject.reason, reject.rule()), (Reason::Cycle, Some(5)));
        assert_eq!(reject.refs, [(parent.into(), None)]);
    }
    // 途中のProjectを送れなければ、循環することも示さない（WMH-17）
    let mut hidden = world.clone();
    let own = hidden.objects.get_mut(&middle.into()).unwrap();
    own.audience_mut().unwrap().ai = deny("codex");
    let mut request = by(admin);
    request.given.reader_arg = Some(Reader::Ai(provider("codex")));
    for (parent, expected) in [(low, Reason::HiddenBlocks), (top, Reason::Cycle)] {
        let reject = refused(hidden.decide(&request, &edit(top, None, Some(parent))));
        assert_eq!(
            (reject.reason, reject.refs),
            (expected, vec![(top.into(), None)])
        );
    }
    let reject = refused(world.decide(&by(admin), &edit(top, Some(1), None)));
    assert_eq!(reject.reason, Reason::Changed { now: Rev(2) });
    assert_eq!((reject.code(), reject.rule()), (Code::Conflict, Some(11)));
    // 何も変わらない編集は、更新番号も増やさず、代理の記録も残さない
    let outcome = world.run(&proxy(agent, admin), &edit(top, Some(2), None));
    assert_eq!(items(&outcome), [(top.into(), 2, false)]);
    assert_eq!((outcome.changes, outcome.act.source), (vec![], None));
    // 付け替えると、前の親と新しい親の両方が増える
    let outcome = world.run(&by(admin), &edit(low, Some(1), Some(top)));
    let expected = [(low, 2), (middle, 3), (top, 3)];
    assert_eq!(
        items(&outcome),
        expected.map(|(id, rev)| (id.into(), rev, false))
    );
}

/// WMH-17：送れないProjectは、状態や権利より先に `withheld` で断り、題を出さない。
#[test]
fn wmh_17_a_withheld_project_is_refused_first() {
    let (mut world, [admin, _, agent, _]) = team();
    let (title, ai) = ("秘密の題".into(), Some(deny("codex")));
    let secret = ProjectAdd {
        title,
        ai,
        ..add_project()
    };
    world.run(&by(admin), &Op::ProjectAdd(secret));
    let project = world.projects[2];
    let mut request = by(agent);
    request.given.reader_env = Some(Reader::Ai(provider("codex")));
    let (expect, parent, derived_from) = (Some(Rev(9)), Some(project), vec![from(project)]);
    let edit = Op::ProjectEdit(ProjectEdit {
        expect,
        ..edit_project(project)
    });
    let child = Op::ProjectAdd(ProjectAdd {
        parent,
        ..add_project()
    });
    let derived = Op::ProjectAdd(ProjectAdd {
        derived_from,
        ..add_project()
    });
    let cited = [(project.into(), None)];
    for op in [edit, child, derived] {
        let reject = refused(world.decide(&request, &op));
        assert_eq!(
            (reject.reason, reject.refs.as_slice()),
            (Reason::Withheld, &cited[..])
        );
        assert!(!format!("{reject:?}").contains("秘密"));
    }
}

/// WMH-26、32、33：エージェントが書くと会話の値まで厳しくなり、元にしたProjectにも伝わる。
#[test]
fn wmh_33_the_conversation_limits_what_an_agent_writes() {
    let (mut world, [admin, _, agent, _]) = team();
    let source = world.projects[0];
    let both = [source, world.projects[1]];
    let mut request = proxy(agent, admin);
    request.conversation = Conversation::Value(deny("codex"));
    request.given.reader_env = Some(Reader::Ai(provider("claude")));

    // 文章を書かなければ、値は変わらない
    let state = Some(Life::Retired);
    let retire = Op::ProjectEdit(ProjectEdit {
        state,
        ..edit_project(source)
    });
    world.run(&request, &retire);
    assert_eq!(world.project(source).now.audience.ai, Ai::open());
    let title = Some("新しい題".into());
    let retitle = Op::ProjectEdit(ProjectEdit {
        title,
        ..edit_project(source)
    });
    let outcome = world.run(&request, &retitle);
    for id in both {
        assert_eq!(world.project(id).now.audience.ai, deny("codex"));
    }
    let items = outcome.items.iter().map(|item| item.obj);
    assert_eq!(items.collect::<Vec<_>>(), both.map(Obj::from));
    let (code, obj) = (WarningCode::StricterApplied, Some((source.into(), None)));
    assert_eq!(others(&outcome), [Warning { code, obj }]);

    // Actorは値を持たないので、名前の文章が値を持つ
    let outcome = world.run(&request, &add_actor(ActorKind::Agent, false));
    let name = outcome.changes.iter().find_map(|change| match change {
        Change::Text(text) if text.field == Field::Name => text.audience.clone(),
        _ => None,
    });
    assert_eq!(name.unwrap().ai, deny("codex"));

    request.conversation = Conversation::Unreadable;
    let reject = refused(world.decide(&request, &retire));
    assert_eq!(
        (reject.code(), reject.rule()),
        (Code::Unavailable, Some(33))
    );
}

/// 題と要点の前の値は、文章の表に残し、履歴からはIDで指す。
#[test]
fn an_edited_title_keeps_the_old_text() {
    let (mut world, [admin, ..]) = team();
    let project = world.projects[0];
    let old = world.project(project).now.title;
    let edit = |title: &str, summary: &str| {
        let (title, summary) = (Some(title.into()), Some(summary.into()));
        Op::ProjectEdit(ProjectEdit {
            title,
            summary,
            ..edit_project(project)
        })
    };
    let outcome = world.run(&by(admin), &edit("別の題", "要点"));
    let new = world.project(project).now;
    let events = outcome.changes.iter().filter_map(|change| match change {
        Change::Event(own) => Some((own.kind, own.field, own.from.clone(), own.to.clone())),
        _ => None,
    });
    let edited = |field, from: Option<TextId>, to: Option<TextId>| {
        let (from, to) = (from.map(Value::Text), to.map(Value::Text));
        (EventKind::Edited, Some(field), from, to)
    };
    let title = edited(Field::Title, Some(old), Some(new.title));
    let summary = edited(Field::Summary, None, new.summary);
    assert_eq!(events.collect::<Vec<_>>(), [title, summary]);
    assert_eq!(world.same_text(old, "題"), Ok(true));
    // 同じ題なら変わらず、空の要点は消す
    world.run(&by(admin), &edit("別の題", " "));
    let last = world.project(project).now;
    assert_eq!(
        (last.title, last.summary, last.rev),
        (new.title, None, Rev(3))
    );
}

/// 空の名前と題、値のない外の参照は、受けない。
#[test]
fn missing_inputs_are_named() {
    let (mut world, [admin, ..]) = team();
    let (name, kind, admin_flag) = (" ".into(), ActorKind::Agent, false);
    let name = ActorAdd {
        name,
        kind,
        admin: admin_flag,
    };
    let to = Ref::parse("kbp:source/01QAP30VM0P3WHJWZ8S2GTZJ0Y@1").unwrap();
    let derived_from = vec![Origin { to, audience: None }];
    let origin = ProjectAdd {
        derived_from,
        ..add_project()
    };
    for (op, input) in [
        (Op::ActorAdd(name), Input::Name),
        (Op::ProjectAdd(ProjectAdd::default()), Input::Title),
        (Op::ProjectAdd(origin), Input::DerivedFrom),
    ] {
        let reject = refused(world.decide(&by(admin), &op));
        assert_eq!(
            (reject.code(), reject.missing()),
            (Code::InvalidInput, vec![input])
        );
    }
}
