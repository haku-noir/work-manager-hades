//! 送れない内容と、人だけの操作の、抜け道になり得る場面。

use std::{format, vec};

use proptest::{collection::vec as many, prelude::*};

use super::{
    examples::*,
    flow::{sends, within},
    *,
};

fn reads(mut request: Request, name: &str) -> Request {
    request.given.reader_env = Some(Reader::Ai(provider(name)));
    request
}

/// 人が、すべてを読める相手として行う。
fn sees_all(person: ActorId) -> Request {
    let mut request = by(person);
    request.given.reader_arg = Some(Reader::Human);
    request
}

fn tells(mut request: Request, name: &str) -> Request {
    request.conversation = Conversation::Value(deny(name));
    request
}

fn edit(edit: ProjectEdit) -> Op {
    Op::ProjectEdit(edit)
}

/// `codex` に送れないProjectを足す。
fn add_secret(world: &mut World, derived_from: Vec<Origin>) -> ProjectId {
    let ai = Some(deny("codex"));
    let secret = ProjectAdd {
        ai,
        derived_from,
        ..add_project()
    };
    world.run(&by(world.actors[0]), &Op::ProjectAdd(secret));
    *world.projects.last().unwrap()
}

/// WMH-17：送れない親の下からは、外すことも、付け替えることもできない。
#[test]
fn wmh_17_a_withheld_parent_is_not_changed_from_below() {
    let (mut world, [admin, _, agent, _]) = team();
    let secret = add_secret(&mut world, vec![]);
    let parent = Some(secret);
    world.run(
        &sees_all(admin),
        &Op::ProjectAdd(ProjectAdd {
            parent,
            ..add_project()
        }),
    );
    let child = *world.projects.last().unwrap();
    for parent in [None, Some(world.projects[0])] {
        let parent = Some(parent);
        let op = edit(ProjectEdit {
            parent,
            ..edit_project(child)
        });
        let reject = refused(world.decide(&reads(proxy(agent, admin), "codex"), &op));
        assert_eq!(
            (reject.reason, reject.refs),
            (Reason::Withheld, vec![(secret.into(), None)])
        );
        assert!(
            world
                .decide(&reads(proxy(agent, admin), "claude"), &op)
                .is_ok()
        );
    }
    // 親を変えなければ、子は直せる
    let title = Some("別の題".into());
    let op = edit(ProjectEdit {
        title,
        ..edit_project(child)
    });
    assert!(
        world
            .decide(&reads(proxy(agent, admin), "codex"), &op)
            .is_ok()
    );
}

/// WMH-17、32：前から送れない対象が、伝わって変わったことは、何も示さない。
#[test]
fn wmh_17_unseen_changes_are_not_returned() {
    let (mut world, [admin, _, agent, _]) = team();
    let [source, open] = [world.projects[0], world.projects[1]];
    let secret = add_secret(&mut world, vec![from(source)]);
    let op = edit(ProjectEdit {
        title: Some("別の題".into()),
        ..edit_project(source)
    });
    let request = tells(reads(proxy(agent, admin), "codex"), "claude");
    let outcome = world.run(&request, &op);
    assert_eq!(world.project(secret).now.rev, Rev(2));
    let items = outcome.items.iter().map(|item| item.obj);
    assert_eq!(items.collect::<Vec<_>>(), [source, open].map(Obj::from));
    // 内容を直したために厳しくなったのなら、件数も示さない。公開範囲を変えたときだけ示す
    assert_eq!(outcome.withheld, 0);
    let close = |names: &[&str]| {
        Op::Visibility(Visibility {
            targets: vec![(source.into(), None)],
            ai: Some(super::scenes::deny_all(names)),
            external: None,
            linked: Some(false),
            reason: None,
        })
    };
    // 人は、端末で相手を挙げて行う
    let mut reader = by(admin);
    reader.given.reader_arg = Some(Reader::Ai(provider("codex")));
    // 直したときに、どれも `claude` に送れなくなっている。変わらなければ、数えない
    for (names, count) in [(&["claude"][..], 0), (&["claude", "agy"], 1)] {
        let outcome = world.clone().run(&reader, &close(names));
        assert_eq!(outcome.withheld, count, "{names:?}");
        assert!(outcome.items.iter().all(|item| item.obj != secret.into()));
    }
    // 新しく作ったものは、送れなくても返す
    let hidden = ProjectAdd {
        ai: Some(deny("codex")),
        ..add_project()
    };
    let outcome = world.run(&reader, &Op::ProjectAdd(hidden));
    assert_eq!(outcome.items.len(), 1);
}

/// 前に読めた対象は、この操作で送れなくなっても返す。相手は、必ず返る。
#[test]
fn objects_closed_by_the_operation_are_returned() {
    let (mut world, [admin, _, agent, _]) = team();
    let [source, user] = [world.projects[0], world.projects[1]];
    let title = Some("別の題".into());
    let op = edit(ProjectEdit {
        title,
        ..edit_project(source)
    });
    let outcome = world.run(&tells(reads(proxy(agent, admin), "codex"), "codex"), &op);
    let items = outcome.items.iter().map(|item| (item.obj, item.rev));
    let expected = [source, user].map(|id| (Obj::from(id), Rev(2)));
    assert_eq!(items.collect::<Vec<_>>(), expected);
}

/// WMH-17：判断した人も、送れなければ、種別や活動の状態を示さずに断る。
#[test]
fn wmh_17_a_withheld_judge_is_not_described() {
    let (mut world, [admin, _, agent, _]) = team();
    let named = tells(proxy(agent, admin), "codex");
    for kind in [ActorKind::Agent, ActorKind::Person, ActorKind::Person] {
        world.run(&named, &add_actor(kind, false));
    }
    let hidden = world.actors[4..].to_vec();
    world.run(&sees_all(admin), &retire(hidden[2]));
    for judge in hidden {
        let request = reads(proxy(agent, judge), "codex");
        let reject = refused(world.decide(&request, &add_actor(ActorKind::Agent, false)));
        assert_eq!(
            (reject.reason, reject.refs),
            (Reason::Withheld, vec![(judge.into(), None)])
        );
    }
}

/// 名前の文章の行がないActorは、制限のないものとして扱わずに止める。
#[test]
fn a_missing_name_stops() {
    let (world, [admin, ..]) = team();
    let mut own = world.actor(admin);
    own.now.name = TextId(Ulid::from_bits(3));
    let got = readable(&world, &Object::Actor(own), &Reader::Human);
    assert!(matches!(got, Err(Stop::Broken(_))), "{got:?}");
}

/// WMH-33：発端に添えたパスと見出しも、会話の値より緩くしない。対象の値は変えない。
#[test]
fn wmh_33_texts_in_references_are_limited() {
    let (mut world, [admin, _, agent, _]) = team();
    let mut request = tells(proxy(agent, admin), "codex");
    request.source = Ref::parse("git:9f1c2d3@1111aaaa:docs/list.md#sec=a");
    let state = Some(Life::Retired);
    let project = world.projects[0];
    let retire = edit(ProjectEdit {
        state,
        ..edit_project(project)
    });
    for op in [retire, add_actor(ActorKind::Agent, false)] {
        let outcome = world.run(&request, &op);
        let texts = outcome.changes.iter().filter_map(|change| match change {
            Change::Text(text) if text.field == Field::Reference => Some(text.audience.clone()),
            _ => None,
        });
        let texts: Vec<_> = texts.map(|value| value.map(|value| value.ai)).collect();
        assert_eq!(texts, [Some(deny("codex")), Some(deny("codex"))]);
    }
    assert_eq!(world.project(project).now.audience.ai, Ai::open());
}

/// WMH-17：送れない名前は、変更の結果の違いから当てられない。
#[test]
fn wmh_17_a_withheld_name_cannot_be_guessed() {
    let (mut world, [admin, _, agent, _]) = team();
    world.run(
        &tells(by(agent), "codex"),
        &add_actor(ActorKind::Agent, false),
    );
    let named = *world.actors.last().unwrap();
    for name in ["名前", "違う名前"] {
        let name = Some(name.into());
        let op = Op::ActorEdit(ActorEdit {
            name,
            ..edit_actor(named)
        });
        let reject = refused(world.decide(&reads(proxy(agent, admin), "codex"), &op));
        let refs = vec![(named.into(), None)];
        assert_eq!((reject.reason, reject.refs), (Reason::Withheld, refs));
        assert!(
            world
                .decide(&reads(proxy(agent, admin), "claude"), &op)
                .is_ok()
        );
    }
}

/// WMH-26、32：公開範囲をたどれないものは、内容の元に挙げられない。
#[test]
fn wmh_26_untraceable_origins_are_refused() {
    let (mut world, [admin, ..]) = team();
    let secret = add_secret(&mut world, vec![]);
    let audience = Some(Audience {
        ai: Ai::open(),
        external: External::Public,
    });
    let actor = Obj::from(admin);
    let run = Obj::from(RunId(Ulid::from_bits(9)));
    let secret = Obj::from(secret);
    for text in [
        format!("{actor}"),
        format!("{run}"),
        format!("{secret}@9007199254740992"),
        format!("{secret}@0"),
        format!("{secret}#"),
        "wmh:project/short".into(),
    ] {
        let (to, audience) = (Ref::parse(&text).unwrap(), audience.clone());
        let derived_from = vec![Origin { to, audience }];
        let op = Op::ProjectAdd(ProjectAdd {
            derived_from,
            ..add_project()
        });
        let reject = refused(world.decide(&by(admin), &op));
        assert_eq!(reject.code(), Code::InvalidInput, "{text}");
    }
}

/// 管理の権利が戻る活動の再開も、管理者の指名と同じく、本人が行う。
#[test]
fn an_admin_comes_back_only_by_a_person() {
    let (mut world, [admin, person, agent, _]) = team();
    world.run(&by(admin), &nominate(person));
    world.run(&by(admin), &retire(person));
    world.run(&by(admin), &retire(agent));
    world.run(&by(admin), &add_actor(ActorKind::Agent, false));
    let other = *world.actors.last().unwrap();
    let back = |actor| {
        let state = Some(Life::Active);
        Op::ActorEdit(ActorEdit {
            state,
            ..edit_actor(actor)
        })
    };
    let reject = refused(world.decide(&proxy(other, admin), &back(person)));
    assert_eq!(reject.reason, Reason::NeedsPerson);
    assert!(world.decide(&by(admin), &back(person)).is_ok());
    // 管理者でないActorの再開は、代理で記録できる
    assert!(world.decide(&proxy(other, admin), &back(agent)).is_ok());
}

/// `human` は人だけ、`index` は自動処理だけが使える。
#[test]
fn readers_belong_to_their_kinds() {
    let (world, [admin, _, agent, automation]) = team();
    for (actor, reader, allowed) in [
        (admin, Reader::Human, true),
        (agent, Reader::Human, false),
        (automation, Reader::Human, false),
        (admin, Reader::Index, false),
        (agent, Reader::Index, false),
        (automation, Reader::Index, true),
    ] {
        let mut given = by(actor).given;
        given.reader_arg = Some(reader.clone());
        assert_eq!(
            caller(&world, &given).is_ok(),
            allowed,
            "{actor:?} {reader:?}"
        );
    }
}

/// WMH-24、33：最初の管理者は、何もない領域にだけ作れる。
#[test]
fn wmh_24_the_first_admin_needs_an_empty_space() {
    let mut ids = Counter(0);
    let outcome = init(&World::empty(), &mut ids, &first("名前")).unwrap();
    let [item] = outcome.items.as_slice() else {
        panic!()
    };
    assert_eq!((item.obj, item.made), (outcome.act.by.into(), true));
    let world = World::new();
    let own = world.actor(world.actors[0]);
    assert_eq!((own.kind, own.now.admin), (ActorKind::Person, true));
    let again = refused(init(&world, &mut Counter(0), &first("名前")));
    assert_eq!(
        (again.reason, again.code()),
        (Reason::NotEmpty, Code::Blocked)
    );

    let refuse = |init_: Init| refused(init(&World::empty(), &mut Counter(0), &init_)).reason;
    assert_eq!(refuse(first(" ")), Reason::Missing(Input::AdminName));
    let conversation = Conversation::Unreadable;
    let unread = Init {
        conversation,
        ..first("名前")
    };
    assert_eq!(refuse(unread), Reason::ConversationUnreadable);
    let conversation = Conversation::Value(deny("codex"));
    let told = Init {
        conversation,
        ..first("名前")
    };
    let outcome = init(&World::empty(), &mut ids, &told).unwrap();
    let Change::Text(name) = &outcome.changes[0] else {
        panic!()
    };
    assert_eq!(name.audience.as_ref().unwrap().ai, deny("codex"));
}

/// WMH-17：実行を送れるかは、Taskの値で決まる。
#[test]
fn wmh_17_a_run_follows_its_task() {
    let (mut world, [admin, ..]) = team();
    let made = world.actor(admin).made;
    let (id, task, rev) = (
        RunId(Ulid::from_bits(8)),
        TaskId(Ulid::from_bits(9)),
        Rev(1),
    );
    let now = RunNow {
        state: RunState::Running,
        ended_at: None,
        rev,
    };
    let task_version = Ver::new(1).unwrap();
    let run = Object::Run(Run {
        id,
        task,
        task_version,
        executor: admin,
        made,
        now,
    });
    let codex = Reader::Ai(provider("codex"));
    let missing = readable(&world, &run, &codex);
    assert!(matches!(missing, Err(Stop::Broken(_))));
    let audience = Audience {
        ai: deny("codex"),
        external: External::None,
    };
    let held = Held {
        requester: None,
        owner: admin,
        rev,
        audience,
    };
    let now = TaskNow {
        held,
        title: TextId(Ulid::from_bits(10)),
        summary: None,
        state: TaskState::Draft,
        version: Version::default(),
        draft: None,
        assignee: None,
        parent: None,
        in_review: None,
    };
    let task = Object::Task(Task {
        id: task,
        made,
        now,
    });
    world.objects.insert(task.obj(), task);
    assert_eq!(readable(&world, &run, &codex), Ok(false));
    assert_eq!(
        readable(&world, &run, &Reader::Ai(provider("claude"))),
        Ok(true)
    );
}

// ---- 読めない対象の値 ----

/// 読む相手に送れない対象の値を、送れないまま置き換える。`shut` なら、誰にも送れなくする。そうでなければ、
/// できるだけ多くの相手に送れるようにする。
fn disguise(world: &World, reader: &Reader, shut: bool) -> World {
    let ai = match reader {
        Reader::Ai(provider) if !shut => deny(provider.as_str()),
        Reader::AnyAi if !shut => deny("other"),
        _ => Ai::new(Permission::Deny, [].into()),
    };
    let external = match shut {
        true => External::None,
        false => External::Public,
    };
    let value = Audience { ai, external };
    let mut world = world.clone();
    for object in world.objects.values_mut() {
        // 問いの対象に新しい版が出たかも、表れてはならない
        if let Object::Doc(own) = object
            && shut
            && !sends(&own.now.held.audience, reader)
        {
            let next = own
                .now
                .version
                .now
                .and_then(|own| Ver::new(own.number() + 1));
            own.now.version.now = next;
        }
        let own = match object {
            Object::Actor(own) => world
                .texts
                .get_mut(&own.now.name)
                .unwrap()
                .audience
                .as_mut(),
            object => object.audience_mut(),
        };
        if let Some(own) = own.filter(|own| !sends(own, reader)) {
            *own = value.clone();
        }
    }
    // 文章だけが送れないなら、その値を変える。参照の文章なら、中身も違うものにする
    for text in world.texts.values_mut() {
        if let Some(own) = text.audience.as_mut().filter(|own| !sends(own, reader)) {
            *own = value.clone();
            if text.field == Field::Reference {
                text.body = if shut { "docs/other.md" } else { "x" }.into();
            }
        }
    }
    world
}

/// 読む相手に送れない対象の、状態、版、受入を変える。
fn turn_withheld(world: &World, reader: &Reader, states: &[usize]) -> World {
    let mut other = world.clone();
    let hides = |own: &Object| own.audience().is_some_and(|own| !sends(own, reader));
    for (object, at) in other.objects.values_mut().zip(states.iter().cycle()) {
        if !hides(object) {
            continue;
        }
        match object {
            Object::Task(own) => own.now.state = TaskState::ALL[*at],
            Object::Question(own) => own.now.state = QuestionState::ALL[*at % 4],
            Object::Doc(own) => own.now.version.now = Ver::new(*at as u64 + 1),
            _ => {}
        }
    }
    other
        .acceptances
        .retain(|_, (own, _)| !hides(&world.objects[&own.task.into()]));
    other
}

/// 答えのうち、読む相手に見えるもの。
fn answer(decided: Decided) -> Result<Outcome, Reject> {
    match decided {
        Ok(outcome) => Ok(Outcome {
            changes: vec![],
            ..outcome
        }),
        Err(Stop::Reject(reject)) => Err(reject),
        Err(stop) => panic!("{stop:?}"),
    }
}

/// 最初の管理者が、結んだ記録と一緒に緩める操作。
fn open_linked(dice: &[u8], world: &World) -> (Request, Op) {
    let at = |at: usize| usize::from(dice[at]);
    let objs = world
        .objects
        .iter()
        .filter(|own| own.1.audience().is_some());
    let objs = Vec::from_iter(objs);
    let mut request = by(world.actors[0]);
    request.given.reader_arg = [Some(Reader::Ai(provider("claude"))), None][at(0) % 2].clone();
    let targets = (0..1 + at(1) % 2).map(|own| (*objs[at(2 + own) % objs.len()].0, None));
    let op = Op::Visibility(Visibility {
        targets: targets.collect(),
        ai: Some(Ai::open()),
        external: None,
        linked: Some(true),
        reason: None,
    });
    (request, op)
}

/// 決定権者が、Taskの資料だけを置き換える操作。
pub fn replace_inputs(dice: &[u8], world: &World) -> (Request, Op) {
    let at = |at: usize, sides: usize| usize::from(dice[at]) % sides;
    let tasks = world.objects.values().filter_map(|own| match own {
        Object::Task(own) => Some((own.id, own.now.held.owner)),
        _ => None,
    });
    let tasks = Vec::from_iter(tasks);
    let (task, owner) = tasks[at(0, tasks.len())];
    let mut request = by(owner);
    request.given.reader_arg = Some(Reader::Ai(provider(["claude", "codex"][at(1, 2)])));
    let path = ["docs/list.md", "docs/other.md", "x"][at(2, 3)];
    let path = Ref::parse(&format!("git:9f1c2d3@1111aaaa:{path}")).unwrap();
    let fields = TaskFields {
        inputs: Some(vec![path]),
        ..TaskFields::default()
    };
    let op = Op::TaskEdit(TaskEdit {
        task,
        expect: None,
        title: None,
        summary: None,
        fields,
        requester: None,
        assignee: None,
        parent: None,
        goals: None,
        projects: None,
        derived_from: vec![],
        reason: None,
    });
    (request, op)
}

/// 質問した側が、問いの対象だけを置き換える操作。
pub fn replace_targets(dice: &[u8], world: &World) -> (Request, Op) {
    let at = |at: usize, sides: usize| usize::from(dice[at]) % sides;
    let all = world.objects.values().filter_map(|own| match own {
        Object::Question(own) => Some((own.id, own.now.held.owner)),
        _ => None,
    });
    let all = Vec::from_iter(all);
    let (question, asker) = all[at(0, all.len())];
    let mut request = by(asker);
    request.given.reader_arg = Some(Reader::Ai(provider(["claude", "codex"][at(1, 2)])));
    let path = ["docs/list.md", "docs/other.md", "x"][at(2, 3)];
    let path = Ref::parse(&format!("git:9f1c2d3@1111aaaa:{path}")).unwrap();
    let op = Op::QuestionEdit(QuestionEdit {
        targets: Some(vec![path]),
        ..questions::edit_question(question)
    });
    (request, op)
}

/// 結べる人が、結び付きのある対象に、同じ役割でパスを結ぶか、外す操作。
fn relink(dice: &[u8], world: &World) -> (Request, Op) {
    let at = |at: usize, sides: usize| usize::from(dice[at]) % sides;
    let ties = world
        .refs
        .values()
        .filter_map(|(from, role, _)| match role {
            Role::ReflectedIn => Some((*from, LinkRole::ReflectedIn)),
            Role::Related => Some((*from, LinkRole::Related)),
            _ => None,
        });
    let ties = Vec::from_iter(ties);
    let (from, role) = ties[at(0, ties.len())];
    let who = match &world.objects[&from] {
        Object::Project(_) => world.actors[0],
        Object::Report(own) => own.made.by,
        Object::Artifact(own) => own.made.by,
        own => own.held().unwrap().owner,
    };
    let mut request = by(who);
    request.given.reader_arg = Some(Reader::Ai(provider(["claude", "codex"][at(1, 2)])));
    let path = ["docs/list.md", "docs/other.md", "x"][at(2, 3)];
    let step = LinkStep {
        from,
        expect: None,
        to: Ref::parse(&format!("git:9f1c2d3@1111aaaa:{path}")).unwrap(),
        role,
    };
    match at(3, 2) {
        0 => (request, Op::LinkAdd(step)),
        _ => (request, Op::LinkRemove(step)),
    }
}

/// 緩めるだけの `visibility` か、ほかの操作か。
///
/// 厳しくする `visibility` は、読めない記録が途中にあっても断らない。結んだ記録ごとに、新しく
/// 送れなくなった分を先へ伝えるので、その先の変わり方に、読めない記録の値が表れることがある。
/// `docs/detail.md` の7章で認めたことなので、比べない。
///
/// どのAIか分からない相手向けに、会話の値なしで書くと、元に挙げた対象と一緒に示す、どれかのAIに送れる
/// 文章の値も引き継ぐ。これも、7章で認めたこととして比べない。
fn is_compared(world: &World, request: &Request, op: &Op) -> bool {
    let reader = tasks::reader_of(request);
    let hides = |to: &Ref| match *to {
        Ref::Wmh(obj, ..) => {
            world.objects.contains_key(&obj) && visibility::hides_words(world, obj)
        }
        _ => false,
    };
    let guesses = *reader == Reader::AnyAi && request.conversation == Conversation::NotGiven;
    let origins = flow::origins_of(op).into_iter().flatten();
    let mut sources = origins.map(|own| &own.to).chain(made_from(op));
    if guesses && sources.any(hides) {
        return false;
    }
    let Op::Visibility(change) = op else {
        return true;
    };
    let opens = change.targets.iter().all(|(obj, _)| {
        let own = world.objects.get(obj).and_then(Object::audience);
        own.is_none_or(|own| {
            let new = Audience {
                ai: change.ai.clone().unwrap_or(own.ai.clone()),
                external: change.external.unwrap_or(own.external),
            };
            within(own, &new)
        })
    });
    // 結んだ記録に当てはめる値そのものにも、送れない相手があってはならない
    let whole = change.ai.as_ref().is_none_or(|ai| *ai == Ai::open())
        && change.external.is_none_or(|own| own == External::Public);
    opens && (change.linked != Some(true) || whole)
}

/// 成果物を作った元に挙げたもの。
fn made_from(op: &Op) -> Vec<&Ref> {
    let contents = match op {
        Op::ArtifactAdd(own) => vec![&own.content],
        Op::ArtifactVersion(own) => vec![&own.content],
        Op::RunReport(own) => {
            let own = own.artifacts.iter().filter_map(|own| match own {
                ReportedArtifact::Listed(..) => None,
                ReportedArtifact::Version { content, .. }
                | ReportedArtifact::New { content, .. } => Some(content),
            });
            own.collect()
        }
        _ => vec![],
    };
    let made_from = contents
        .into_iter()
        .filter_map(|own| own.made_from.as_ref());
    made_from.flatten().collect()
}

/// 読めない対象の値を変えても、答えが変わらないことを確かめ、答えの元を返す。
fn same_for_any_withheld(world: &mut World, request: &Request, op: &Op) -> Decided {
    let given = &request.given;
    let reader = given.reader_arg.as_ref().or(given.reader_env.as_ref());
    let reader = reader.unwrap_or(&Reader::AnyAi);
    let others = [true, false].map(|shut| disguise(world, reader, shut));
    let decided = world.decide(request, op);
    for mut other in others {
        let other = answer(other.decide(request, op));
        assert_eq!(other, answer(decided.clone()), "{op:?}");
    }
    decided
}

proptest! {
    #![proptest_config(config(1_500))]

    /// WMH-17：読めない対象の値を変えても、答えは変わらない。`visibility` は、緩めるだけのものを比べる。
    #[test]
    fn wmh_17_no_answer_depends_on_a_withheld_value(
        steps in many(dice(), 1..20),
        start in 0..6usize,
    ) {
        let starts = [World::with_records, World::with_tasks, World::with_questions, World::with_artifacts, World::with_docs, World::with_proxies];
        let mut world = starts[start]();
        for dice in &steps {
            let (request, op) = read_all(dice, &world);
            let decided = match is_compared(&world, &request, &op) {
                true => same_for_any_withheld(&mut world, &request, &op),
                false => world.decide(&request, &op),
            };
            if let Ok(outcome) = decided {
                world.apply(&outcome);
            }
        }
    }

    /// WMH-17：参照の文章だけが送れないときも、その中身で、答えは変わらない。
    #[test]
    fn wmh_17_no_answer_depends_on_a_withheld_path(
        steps in many(dice(), 1..20),
        names in many(0..3usize, 40),
        start in 0..3usize,
    ) {
        let mut world = [World::with_tasks, World::with_questions, World::with_docs][start]();
        let paths = world.texts.values_mut().filter(|text| text.field == Field::Reference);
        for (text, at) in paths.zip(names) {
            let name = ["codex", "claude", ""][at];
            text.audience = (!name.is_empty()).then(|| Audience {
                ai: deny(name),
                external: External::None,
            });
        }
        for (at, dice) in steps.iter().enumerate() {
            let (request, op) = match at % 2 {
                0 => read_all(dice, &world),
                _ if start == 1 => replace_targets(dice, &world),
                _ if start == 2 => relink(dice, &world),
                _ => replace_inputs(dice, &world),
            };
            if is_compared(&world, &request, &op)
                && let Ok(outcome) = same_for_any_withheld(&mut world, &request, &op)
            {
                world.apply(&outcome);
            }
        }
    }

    /// WMH-17：読めない相手の状態、版、受入を変えても、読めるTaskの `task check` は変わらない。
    #[test]
    fn wmh_17_no_check_depends_on_a_withheld_state(
        values in many(0..4usize, 80),
        states in many(0..6usize, 80),
        steps in many(dice(), 0..6),
    ) {
        let mut world = World::with_tasks();
        for dice in &steps {
            let (request, op) = read_all(dice, &world);
            if let Ok(outcome) = world.decide(&request, &op) {
                world.apply(&outcome);
            }
        }
        let own = world.objects.values_mut().filter_map(Object::audience_mut);
        for (own, at) in own.zip(values) {
            own.ai = [Ai::open(), Ai::open(), deny("codex"), deny("claude")][at].clone();
        }
        for reader in [Reader::Ai(provider("codex")), Reader::Ai(provider("claude")), Reader::AnyAi] {
            let other = turn_withheld(&world, &reader, &states);
            for on in &world.nodes {
                let Node::Task(id) = on else { continue };
                prop_assert_eq!(check_task(&world, &reader, *id), check_task(&other, &reader, *id));
            }
        }
    }

    /// WMH-17、26：値がばらばらの記録を一緒に緩めるときも、答えは変わらない。
    #[test]
    fn wmh_17_opening_along_links_tells_nothing_withheld(
        values in many(0..8usize, 40),
        dice in dice(),
    ) {
        let mut world = World::with_records();
        let own = world.objects.values_mut().filter_map(Object::audience_mut);
        for (own, at) in own.zip(values) {
            let two = ["claude", "codex"].map(|name| (provider(name), Permission::Deny));
            let two = Ai::new(Permission::Allow, two.into());
            let limits = [Ai::open(), deny("codex"), deny("claude"), two];
            own.ai = limits.get(at).cloned().unwrap_or(Ai::open());
        }
        let (request, op) = open_linked(&dice, &world);
        let _ = same_for_any_withheld(&mut world, &request, &op);
    }
}
