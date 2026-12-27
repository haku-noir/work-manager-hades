//! 無作為の操作の列。どの操作の後も、守る決まりが成り立つことを確かめる。
//!
//! 期待は、規則の関数を使わずに書く。

use std::{
    array,
    collections::{BTreeMap, BTreeSet},
    format, vec,
};

use proptest::{collection::vec as many, prelude::*};

use super::{
    visibility::{Bits, bits},
    *,
};

pub fn allows(value: &Audience, provider: &str) -> bool {
    let own = value
        .ai
        .exceptions()
        .find(|(name, _)| name.as_str() == provider);
    own.map_or(value.ai.all(), |(_, own)| own) == Permission::Allow
}

/// 読む相手に送れるか。
pub fn sends(value: &Audience, reader: &Reader) -> bool {
    let mut providers = ["claude", "codex", "other", "newcomer"].iter();
    match reader {
        Reader::Human => true,
        Reader::Within(_) => unreachable!("操作する人の指定からは作らない"),
        Reader::Index => providers.any(|to| allows(value, to)),
        Reader::AnyAi => providers.all(|to| allows(value, to)),
        Reader::Ai(provider) => allows(value, provider.as_str()),
    }
}

/// `a` を送れる相手には、`b` も送れる。
pub fn within(a: &Audience, b: &Audience) -> bool {
    let providers = ["claude", "codex", "other", "newcomer"];
    providers.iter().all(|to| !allows(a, to) || allows(b, to)) && a.external <= b.external
}

pub fn is_admin(actor: &Actor) -> bool {
    actor.kind == ActorKind::Person && actor.now.admin && actor.now.state == Life::Active
}

struct Before {
    actors: Vec<Actor>,
    projects: Vec<Project>,
}

impl Before {
    fn new(world: &World) -> Self {
        let actors = world.actors.iter().map(|id| world.actor(*id)).collect();
        let projects = world.projects.iter().map(|id| world.project(*id)).collect();
        Self { actors, projects }
    }

    fn has(&self, obj: Obj) -> bool {
        let actors = self.actors.iter().map(|own| Obj::from(own.id));
        actors
            .chain(self.projects.iter().map(|own| own.id.into()))
            .any(|own| own == obj)
    }

    fn children(&self, id: ProjectId) -> BTreeSet<ProjectId> {
        let below = self
            .projects
            .iter()
            .filter(|own| own.now.parent == Some(id));
        below.map(|own| own.id).collect()
    }

    fn actor(&self, id: ActorId) -> &Actor {
        self.actors.iter().find(|own| own.id == id).unwrap()
    }
}

/// 今の版。
pub fn version_of(object: &Object) -> Option<Ver> {
    match object {
        Object::Goal(own) => own.now.version.now,
        Object::Task(own) => own.now.version.now,
        Object::Doc(own) => own.now.version.now,
        Object::Question(own) => own.now.version.now,
        Object::Artifact(own) => own.now.version.now,
        _ => None,
    }
}

fn after_of(world: &World, id: ProjectId) -> Audience {
    world.project(id).now.audience
}

/// 作るか直したProjectの値を、入力と前の状態から求めて比べる。初めの値より厳しくなったか（WMH-26、33）。
fn closer(world: &World, old: &World, request: &Request, op: &Op, by: ActorKind) -> bool {
    let both = |a: Bits, b: Bits| -> Bits { array::from_fn(|at| a[at] && b[at]) };
    let told = match &request.conversation {
        Conversation::Value(ai) if by == ActorKind::Agent => bits(&Audience {
            ai: ai.clone(),
            external: External::Public,
        }),
        _ => [true; 6],
    };
    let (id, first, value) = match op {
        Op::ProjectAdd(add) => {
            let asked = bits(&Audience {
                ai: add.ai.clone().unwrap_or(visibility::open()),
                external: add.external.unwrap_or(External::None),
            });
            let mut value = both(asked, told);
            for origin in &add.derived_from {
                let agent = by == ActorKind::Agent;
                value = both(value, visibility::from_origin(old, request, agent, origin));
            }
            (*world.projects.last().unwrap(), asked, value)
        }
        Op::ProjectEdit(edit) => {
            let own = old.project(edit.project).now;
            let body = |id: TextId| &old.texts[&id].body;
            let title = edit.title.as_ref().is_some_and(|to| to != body(own.title));
            let summary = edit.summary.as_ref().filter(|to| !to.trim().is_empty());
            let wrote = title || summary.is_some_and(|to| Some(to) != own.summary.map(body));
            let before = bits(&own.audience);
            let value = if wrote { both(before, told) } else { before };
            (edit.project, before, value)
        }
        _ => return false,
    };
    assert_eq!(bits(&after_of(world, id)), value, "{op:?}");
    value != first
}

/// 発端は、操作の先頭の対象にだけ結び、渡されたものをそのまま指す（WMH-25）。何も変えなければ残さない。
pub fn check_source(world: &World, request: &Request, op: &Op, outcome: &Outcome) {
    let made = |kind| {
        let mut all = outcome.changes.iter().filter_map(|change| match change {
            Change::Make(own) if own.obj().kind == kind => Some(own.obj()),
            _ => None,
        });
        all.next().unwrap()
    };
    // 実行の開始と報告では、作った実行か報告を先頭とする
    let first = || match op {
        Op::ActorAdd(_) => made(Kind::Actor),
        Op::ProjectAdd(_) => made(Kind::Project),
        Op::GoalAdd(_) => made(Kind::Goal),
        Op::TaskAdd(_) => made(Kind::Task),
        Op::RunStart(_) => made(Kind::Run),
        Op::RunReport(_) => made(Kind::Report),
        Op::ActorEdit(own) => own.actor.into(),
        Op::ProjectEdit(own) => own.project.into(),
        Op::GrantGive(own) => own.on.into(),
        Op::GrantTakeOver(own) => own.on.into(),
        Op::GrantRevoke(own) => match &world.handed[&own.grant].0 {
            Handed::Grant(own) => own.on.into(),
            Handed::Permit(own) => own.task.into(),
        },
        Op::Visibility(own) => own.targets[0].0,
        Op::TaskEdit(own) => own.task.into(),
        Op::TaskReady(own) | Op::TaskTake(own) => own.task.into(),
        Op::TaskDepend(own) => own.task.into(),
        Op::TaskWait(own) => own.task.into(),
        Op::TaskCancel(own) => own.task.into(),
        Op::TaskReopen(own) => own.task.into(),
        Op::TaskAccept(own) => own.task.into(),
        Op::TaskReturn(own) => own.task.into(),
        Op::TaskCorrect(own) => own.task.into(),
        Op::RunSettle(own) => own.run.into(),
        Op::GoalEdit(own) => own.goal.into(),
        Op::GoalStart(own) => own.goal.into(),
        Op::GoalRequire(own) => own.goal.into(),
        Op::GoalAssess(own) => own.goal.into(),
        Op::GoalAchieve(own) => own.goal.into(),
        Op::GoalAbandon(own) | Op::GoalReopen(own) => own.goal.into(),
        Op::QuestionAsk(_) => made(Kind::Question),
        Op::QuestionEdit(own) => own.question.into(),
        Op::QuestionAnswer(own) => own.question.into(),
        Op::QuestionConclude(own) => own.items[0].question.into(),
        Op::ArtifactAdd(_) => made(Kind::Artifact),
        Op::ArtifactVersion(own) => own.artifact.into(),
        Op::ArtifactIntegrated(own) => own.artifact.into(),
        Op::DocAdd(_) => made(Kind::Doc),
        Op::DocRevise(own) => own.doc.into(),
        Op::LinkAdd(own) | Op::LinkRemove(own) => own.from,
        // 渡した順で変わらないように、最も前に残した記録の対象とする
        Op::Review(own) => {
            let records = own.items.iter().map(|own| own.record);
            world.proxies[&records.min().unwrap()].0.obj
        }
        Op::QuestionDefer(own) => own.question.into(),
        Op::QuestionWithdraw(own) | Op::QuestionReopen(own) => own.question.into(),
    };
    let changed = !outcome.changes.is_empty();
    let given = request.source.clone().filter(|_| changed);
    let expected = given.map(|to| (outcome.act.source, first(), to));
    let sources = outcome.changes.iter().filter_map(|change| match change {
        Change::Add(Fixed::Ref {
            id,
            from,
            role: Role::Source,
            to,
        }) => {
            let to = tasks::written(world, to);
            Some((Some(*id), *from, to))
        }
        _ => None,
    });
    let sources: Vec<_> = sources.collect();
    assert_eq!(sources, Vec::from_iter(expected), "{op:?}");
    assert_eq!(outcome.act.source.is_some(), !sources.is_empty(), "{op:?}");
}

/// 渡された対象が一つに決まる操作の、その対象。
fn target_of(op: &Op) -> Option<Obj> {
    Some(match op {
        Op::ActorEdit(own) => own.actor.into(),
        Op::ProjectEdit(own) => own.project.into(),
        Op::GrantGive(own) => own.on.into(),
        Op::GrantTakeOver(own) => own.on.into(),
        Op::Visibility(own) if own.targets.len() == 1 => own.targets[0].0,
        Op::TaskEdit(own) => own.task.into(),
        Op::TaskReady(own) | Op::TaskTake(own) | Op::RunStart(own) => own.task.into(),
        Op::TaskDepend(own) => own.task.into(),
        Op::TaskWait(own) => own.task.into(),
        Op::TaskCancel(own) => own.task.into(),
        Op::TaskReopen(own) => own.task.into(),
        Op::RunReport(own) => match own.on {
            Reported::Run(id) => id.into(),
            Reported::Task(id, _) => id.into(),
        },
        Op::RunSettle(own) => own.run.into(),
        Op::TaskAccept(own) => own.task.into(),
        Op::TaskReturn(own) => own.task.into(),
        Op::TaskCorrect(own) => own.task.into(),
        Op::GoalEdit(own) => own.goal.into(),
        Op::GoalStart(own) => own.goal.into(),
        Op::GoalRequire(own) => own.goal.into(),
        Op::GoalAssess(own) => own.goal.into(),
        Op::GoalAchieve(own) => own.goal.into(),
        Op::GoalAbandon(own) | Op::GoalReopen(own) => own.goal.into(),
        Op::QuestionEdit(own) => own.question.into(),
        Op::QuestionAnswer(own) => own.question.into(),
        Op::QuestionConclude(own) if own.items.len() == 1 => own.items[0].question.into(),
        Op::QuestionDefer(own) => own.question.into(),
        Op::QuestionWithdraw(own) | Op::QuestionReopen(own) => own.question.into(),
        Op::ArtifactVersion(own) => own.artifact.into(),
        Op::ArtifactIntegrated(own) => own.artifact.into(),
        Op::DocRevise(own) => own.doc.into(),
        Op::LinkAdd(own) | Op::LinkRemove(own) => own.from,
        _ => return None,
    })
}

/// 対象を渡されても、`refs` に示さなくてよい理由。
fn may_be_silent(reason: Reason) -> bool {
    use Reason::*;
    matches!(
        reason,
        // 操作する人、読む相手、発端の渡し方の誤り。対象を見る前に断る
        Missing(Input::As | Input::Source) | PersonByEnvironment | OtherActor | OtherReader
            | ReaderNotAllowed | PersonInAiEnv | Retired | ProxyNotAllowed | ConversationUnreadable
            // 妨げになる相手が送れなければ、あることを示さない
            | StillWaiting | ChildrenOpen | RunsLeft | AlreadyCorrected | OwnResult
            | ChildNotAchieved | EvidenceNotAccepted | EvidenceLost
    )
}

/// WMH-8、17：断るときは、どの対象か、どの権利を、誰に任せてもらえばよいかを示す。送れないものは示さない。
fn check_refusal(world: &World, request: &Request, op: &Op, reject: &Reject) {
    let reader = tasks::reader_of(request);
    if target_of(op).is_some() && !may_be_silent(reject.reason) {
        assert!(!reject.refs.is_empty(), "{reject:?} {op:?}");
    }
    let Reason::NotEntrusted(needed) = reject.reason else {
        return;
    };
    let refs: Vec<Obj> = reject.refs.iter().map(|own| own.0).collect();
    let shows = |obj: Obj| tasks::shown(world, obj, reader);
    assert!(refs.iter().all(|own| shows(*own)), "{reject:?} {op:?}");
    let (_, who) = tasks::people(world, request).unwrap();
    let on = refs.iter().rfind(|own| own.kind == needed.on);
    let node = on.and_then(|own| match own.kind {
        Kind::Goal => Some(Node::Goal(GoalId(own.id))),
        Kind::Task => Some(Node::Task(TaskId(own.id))),
        Kind::Doc => Some(Node::Doc(DocId(own.id))),
        _ => None,
    });
    let owner = node.map(|on| rights::owner_of(world, on));
    let root = match op {
        Op::TaskAdd(own) if refs.is_empty() => own.requester,
        Op::GrantGive(own) if needed.rights == [Right::Answer] => own.on_behalf_of.or(Some(who.id)),
        Op::GrantRevoke(own) => {
            assert_eq!(needed.rights, []);
            match &world.handed[&own.grant].0 {
                Handed::Grant(own) if own.right == Right::Answer => own.on_behalf_of,
                _ => owner,
            }
        }
        _ => owner,
    };
    assert_eq!(needed.root, root.filter(|id| shows((*id).into())), "{op:?}");
    assert_eq!(needed.to_pass, matches!(op, Op::GrantGive(_)), "{op:?}");
    let named = node.is_some() && !matches!(op, Op::GrantRevoke(_));
    assert!(!named || !needed.rights.is_empty(), "{reject:?} {op:?}");
    for right in needed.rights {
        let asked = root.filter(|_| *right == Right::Answer);
        if let Some(on) = node {
            let key = (on, *right, asked);
            let holds = rights::holds(world, &world.handed, who.id, key, needed.to_pass);
            assert!(!holds, "{right:?} {reject:?} {op:?}");
        }
    }
}

/// 後から添えた文章は、どれも、その操作で足した行か履歴が指す。行が指す文章は、項目も、付ける相手も合う。
pub fn check_words(outcome: &Outcome) {
    use Field::*;
    let mut added = BTreeSet::new();
    for change in &outcome.changes {
        let Change::Text(own) = change else { continue };
        let apart = [
            Note,
            Reason,
            Answer,
            Conclusion,
            ConclusionScope,
            DeferredUntil,
        ];
        if apart.contains(&own.field) {
            assert!(added.insert((own.id, own.of, own.field)));
        }
    }
    let mut named = BTreeSet::new();
    let mut name = |text: Option<TextId>, field: Field, of: Option<Obj>| {
        let Some(text) = text else { return };
        let mut all = added.iter();
        let own = all.find(|own| own.0 == text && own.2 == field);
        let own = own.unwrap_or_else(|| panic!("{field:?} {text:?} がない"));
        assert!(of.is_none_or(|of| of == own.1), "{field:?} {own:?}");
        named.insert(*own);
    };
    for change in &outcome.changes {
        match change {
            Change::Add(Fixed::Assessment(own)) => name(own.note, Note, Some(own.goal.into())),
            Change::Add(Fixed::Achievement { goal, note, .. }) => {
                name(*note, Note, Some((*goal).into()));
            }
            Change::Add(Fixed::Acceptance(own)) => name(own.note, Note, Some(own.report.into())),
            Change::Add(Fixed::DocVersion { doc, note, .. }) => {
                name(*note, Note, Some((*doc).into()));
            }
            Change::Add(Fixed::Answer(own)) => {
                name(Some(own.text), Answer, Some(own.question.into()));
            }
            Change::End(
                End::Grant { reason, .. }
                | End::Permit { reason, .. }
                | End::Acceptance { reason, .. }
                | End::Achievement { reason, .. }
                | End::Proxy { reason, .. },
            ) => name(*reason, Reason, None),
            Change::Add(Fixed::Conclusion(own)) => {
                let of = Some(own.question.into());
                name(own.text, Conclusion, of);
                name(own.scope, ConclusionScope, of);
            }
            Change::Put(Row::Question(id, now)) if now.state == QuestionState::Deferred => {
                // 前からの条件は、足していない
                let new = now
                    .deferred_until
                    .filter(|id| added.iter().any(|own| own.0 == *id));
                name(new, DeferredUntil, Some((*id).into()));
            }
            Change::End(End::Report { reason, .. }) => name(Some(*reason), Reason, None),
            Change::Event(own) => name(own.reason, Reason, None),
            _ => {}
        }
    }
    assert_eq!(named, added);
}

/// 操作に挙げた、内容の元。
pub fn origins_of(op: &Op) -> Vec<&[Origin]> {
    match op {
        Op::ProjectAdd(own) => vec![&own.derived_from],
        Op::GoalAdd(own) => vec![&own.derived_from],
        Op::GoalEdit(own) => vec![&own.derived_from],
        Op::TaskAdd(own) => vec![&own.derived_from],
        Op::TaskEdit(own) => vec![&own.derived_from],
        Op::RunReport(own) => vec![&own.derived_from],
        Op::QuestionAsk(own) => {
            let all = own.questions.iter();
            all.map(|own| &own.derived_from[..]).collect()
        }
        Op::QuestionEdit(own) => vec![&own.derived_from],
        Op::ArtifactAdd(own) => vec![&own.derived_from],
        Op::DocAdd(own) => vec![&own.derived_from],
        Op::DocRevise(own) => vec![&own.derived_from],
        _ => vec![],
    }
}

/// 行が並べる参照は、その行の対象から、決まった役割で結ぶ。足した参照は、どれも、行か、内容の元か、発端の
/// ためにある。内容の元は、渡したとおりに並ぶ。
pub fn check_refs(world: &World, op: &Op, outcome: &Outcome) {
    let mut added = BTreeMap::new();
    for change in &outcome.changes {
        if let Change::Add(Fixed::Ref { id, from, role, to }) = change {
            assert_eq!(added.insert(*id, (*from, *role)), None);
            assert_eq!(world.refs[id], (*from, *role, to.clone()));
        }
    }
    let mut listed: Vec<(Obj, Role, RefId)> = Vec::new();
    let mut list = |from: Obj, role: Role, all: &[RefId]| {
        listed.extend(all.iter().map(|id| (from, role, *id)));
    };
    for change in &outcome.changes {
        match change {
            Change::Add(Fixed::TaskVersion { task, def, .. }) => {
                list((*task).into(), Role::Input, &def.inputs);
            }
            Change::Make(Object::Task(own)) => {
                let def = own.now.draft.as_ref();
                list(
                    own.id.into(),
                    Role::Input,
                    def.map_or(&[], |def| &def.inputs),
                );
            }
            Change::Put(Row::Task(id, now)) => {
                let def = now.draft.as_ref();
                list(
                    (*id).into(),
                    Role::Input,
                    def.map_or(&[], |def| &def.inputs),
                );
            }
            Change::Add(Fixed::QuestionVersion { question, def, .. }) => {
                list((*question).into(), Role::Target, &def.targets);
            }
            Change::Add(Fixed::Answer(own)) => {
                list(own.question.into(), Role::Evidence, &own.evidence);
            }
            Change::Add(Fixed::Conclusion(own)) => {
                list(own.question.into(), Role::Evidence, &own.evidence);
            }
            Change::Add(Fixed::Assessment(own)) => {
                let all: Vec<RefId> = own.evidence.iter().map(|own| own.0).collect();
                list(own.goal.into(), Role::Evidence, &all);
            }
            Change::Add(Fixed::ArtifactVersion(own)) => {
                list(own.artifact.into(), Role::MadeFrom, &own.made_from);
            }
            Change::Add(Fixed::Integration {
                artifact,
                integrated,
                ..
            }) => list((*artifact).into(), Role::IntegratedAs, &[*integrated]),
            // 結んだ参照は、履歴が指す
            Change::Event(own) if own.field == Some(Field::Reference) => {
                if let (EventKind::Link, Some(Value::Record(id)), Op::LinkAdd(step)) =
                    (own.kind, &own.to, op)
                {
                    let role = match step.role {
                        LinkRole::ReflectedIn => Role::ReflectedIn,
                        LinkRole::Related => Role::Related,
                    };
                    list(own.obj, role, &[RefId(*id)]);
                }
            }
            _ => {}
        }
    }
    for (from, role, id) in &listed {
        let (own, used, _) = &world.refs[id];
        assert_eq!((own, used), (from, role), "{op:?}");
        added.remove(id);
    }
    added.retain(|id, own| own.1 != Role::Source || outcome.act.source != Some(*id));
    // 残りは、内容の元だけ
    let changed = !outcome.changes.is_empty();
    let mut expected = Vec::new();
    for (own, item) in origins_of(op).iter().zip(outcome.items.iter()) {
        // 報告では、実行の次に返る
        let made = outcome
            .items
            .iter()
            .find(|own| own.obj.kind == Kind::Report);
        let from = match op {
            Op::RunReport(_) => made.unwrap().obj,
            _ => item.obj,
        };
        expected.extend(own.iter().map(|own| (from, own.to.clone())));
    }
    expected.retain(|_| changed);
    let got = added.into_iter().map(|(id, (from, role))| {
        assert_eq!(role, Role::DerivedFrom, "{op:?}");
        (from, tasks::written(world, &world.refs[&id].2))
    });
    assert_eq!(got.collect::<Vec<_>>(), expected, "{op:?}");
}

/// 通った操作の前と後を比べる。
fn check(
    world: &World,
    old: &World,
    before: &Before,
    request: &Request,
    op: &Op,
    outcome: &Outcome,
) {
    let after = Before::new(world);
    let act = outcome.act;
    let (by, judge) = (before.actor(act.by), before.actor(act.decided_by));

    // WMH-24：管理者は人だけで、活動中の人が一人以上いる
    assert!(after.actors.iter().any(is_admin));
    assert!(
        after
            .actors
            .iter()
            .all(|own| !own.now.admin || own.kind == ActorKind::Person)
    );
    // WMH-5：親をたどると、必ず終わる
    for project in &after.projects {
        let (mut at, mut steps) = (project.now.parent, 0);
        while let Some(parent) = at {
            assert!(
                steps < after.projects.len(),
                "循環: {}",
                Obj::from(project.id)
            );
            (at, steps) = (world.project(parent).now.parent, steps + 1);
        }
    }

    // WMH-40：渡された人のまま、活動中の人が行う
    assert_eq!(
        Some(act.by),
        request.given.actor_env.or(request.given.actor_arg)
    );
    assert!(request.given.actor_env.is_none() || by.kind != ActorKind::Person);
    assert_eq!(
        (by.now.state, judge.now.state),
        (Life::Active, Life::Active)
    );

    // WMH-8、23：人の登録、Actorの変更、Projectの登録と変更は、管理者の判断だけ
    let open = match op {
        Op::ActorAdd(add) => add.kind != ActorKind::Person,
        Op::GrantGive(_) | Op::GrantRevoke(_) => judge.kind != ActorKind::Automation,
        _ => false,
    };
    assert!(open || is_admin(judge), "{op:?}");
    // WMH-11、17：読んだ後に変わったもの、読む相手に送れないものは、変えられない
    let reader = request.given.reader_arg.as_ref();
    let reader = reader
        .or(request.given.reader_env.as_ref())
        .unwrap_or(&Reader::AnyAi);
    let own_name = |own: &Actor| world.texts[&own.now.name].audience.clone();
    let shown = |own: &Actor| own_name(own).is_none_or(|value| sends(&value, reader));
    let mut used = Vec::new();
    let (target, expect) = match op {
        Op::ActorAdd(_) => (Obj::from(after.actors.last().unwrap().id), None),
        Op::ActorEdit(edit) => {
            assert!(shown(before.actor(edit.actor)));
            (edit.actor.into(), edit.expect)
        }
        Op::ProjectAdd(add) => {
            let made = after.projects.last().unwrap();
            for origin in &add.derived_from {
                let Ref::Wmh(obj, ..) = origin.to else {
                    unreachable!()
                };
                used.push(ProjectId(obj.id));
                // WMH-26：添えて渡された値も合わせる
                let given = origin.audience.as_ref();
                assert!(given.is_none_or(|value| within(&made.now.audience, value)));
            }
            used.extend(add.parent);
            (made.id.into(), None)
        }
        Op::ProjectEdit(edit) => {
            let old = before
                .projects
                .iter()
                .find(|own| own.id == edit.project)
                .unwrap();
            let moved = edit.parent.is_some_and(|parent| parent != old.now.parent);
            used.extend(old.now.parent.filter(|_| moved));
            used.extend(edit.parent.flatten());
            used.push(edit.project);
            (edit.project.into(), edit.expect)
        }
        Op::GrantGive(GrantGive { on, expect, .. })
        | Op::GrantTakeOver(GrantTakeOver { on, expect }) => ((*on).into(), *expect),
        Op::GrantRevoke(revoke) => (old.handed[&revoke.grant].0.on().into(), revoke.expect),
        _ => unreachable!("別に確かめる"),
    };
    // WMH-17：任せる相手と、宛先も、読めたものだけ
    if let Op::GrantGive(give) = op {
        let people = [Some(give.to), give.on_behalf_of];
        assert!(people.iter().flatten().all(|id| shown(before.actor(*id))));
    }
    for old in before.projects.iter().filter(|own| used.contains(&own.id)) {
        assert!(sends(&old.now.audience, reader), "{reader:?} {old:?}");
    }

    // WMH-25：代理の記録には、発端と、確かめを待つ記録が一つずつ残る
    let proxies = outcome.changes.iter().filter_map(|change| match change {
        Change::Add(Fixed::Proxy(own)) => {
            assert!(!own.own_result);
            Some((own.obj, own.version, own.decision, own.record, own.act))
        }
        _ => None,
    });
    let proxies: Vec<_> = proxies.collect();
    if act.by == act.decided_by || outcome.changes.is_empty() {
        assert_eq!(proxies, []);
    } else {
        let decision = match op {
            Op::ActorAdd(_) | Op::ProjectAdd(_) => Decision::Register,
            Op::ActorEdit(_) | Op::ProjectEdit(_) => Decision::Edit,
            Op::GrantGive(give) if give.power == Power::OwnResults => Decision::Permit,
            Op::GrantGive(_) => Decision::Grant,
            Op::GrantRevoke(_) => Decision::Revoke,
            _ => panic!("{op:?}"),
        };
        assert_eq!((by.kind, judge.kind), (ActorKind::Agent, ActorKind::Person));
        let record = match op {
            Op::GrantRevoke(revoke) => Some(revoke.grant),
            _ => outcome.grant,
        };
        let version = version_of(&world.objects[&target]);
        assert_eq!(proxies, [(target, version, decision, record, act)]);
    }

    // 前と後の行の違いから、履歴、更新番号、返す対象を求める
    let mut events = Vec::new();
    let mut numbers = Vec::new();
    for old in &before.actors {
        let new = world.actor(old.id);
        let mut event = |kind, field, from, to| events.push((kind, old.id.into(), field, from, to));
        // WMH-13：種別と、登録したときの記録は変わらない
        assert_eq!((new.kind, new.made), (old.kind, old.made));
        if new.now.admin != old.now.admin || (is_admin(&new) && !is_admin(old)) {
            // 管理の権利は、人が本人として動かす。戻るときも同じ
            assert_eq!((act.by, by.kind), (act.decided_by, ActorKind::Person));
        }
        if new.now.name != old.now.name {
            let (from, to) = (Value::Text(old.now.name), Value::Text(new.now.name));
            event(EventKind::Edited, Some(Field::Name), Some(from), Some(to));
        }
        if new.now.admin != old.now.admin {
            let (from, to) = (Value::Flag(old.now.admin), Value::Flag(new.now.admin));
            event(EventKind::Rights, None, Some(from), Some(to));
        }
        if new.now.state != old.now.state {
            let [from, to] =
                [old.now.state, new.now.state].map(|own| Value::State(State::Life(own)));
            event(EventKind::State, None, Some(from), Some(to));
        }
        let same = ActorNow {
            rev: old.now.rev,
            ..new.now.clone()
        } == old.now;
        numbers.push((
            Obj::from(old.id),
            old.now.rev,
            new.now.rev,
            !same,
            shown(old),
        ));
    }
    for old in &before.projects {
        let new = world.project(old.id);
        let mut event = |kind, field, from, to| events.push((kind, old.id.into(), field, from, to));
        assert_eq!(new.made, old.made);
        // WMH-26：公開範囲は、これらの操作では緩まない
        assert!(within(&new.now.audience, &old.now.audience));
        let text = |id: TextId| Some(Value::Text(id));
        if new.now.title != old.now.title {
            let field = Some(Field::Title);
            event(
                EventKind::Edited,
                field,
                text(old.now.title),
                text(new.now.title),
            );
        }
        if new.now.summary != old.now.summary {
            let [from, to] = [old.now.summary, new.now.summary].map(|own| own.and_then(text));
            event(EventKind::Edited, Some(Field::Summary), from, to);
        }
        if new.now.parent != old.now.parent {
            let parents = [old.now.parent, new.now.parent];
            let [from, to] = parents.map(|own| own.map(|id| Value::Obj(id.into())));
            event(EventKind::Link, None, from, to);
        }
        if new.now.state != old.now.state {
            let [from, to] =
                [old.now.state, new.now.state].map(|own| Value::State(State::Life(own)));
            event(EventKind::State, None, Some(from), Some(to));
        }
        if new.now.audience != old.now.audience {
            let [from, to] = [&old.now, &new.now].map(|own| Value::Audience(own.audience.clone()));
            event(EventKind::Visibility, None, Some(from), Some(to));
        }
        let same = ProjectNow {
            rev: old.now.rev,
            ..new.now.clone()
        } == old.now;
        let children = before.children(old.id) != after.children(old.id);
        let shown = sends(&old.now.audience, reader);
        numbers.push((
            Obj::from(old.id),
            old.now.rev,
            new.now.rev,
            !same || children,
            shown,
        ));
    }
    let rights = matches!(
        op,
        Op::GrantGive(_) | Op::GrantRevoke(_) | Op::GrantTakeOver(_)
    );
    let mut reason = None;
    let changed = (rights && !outcome.changes.is_empty()).then(|| {
        let own = rights::check_rights(world, old, op, outcome);
        events.push((EventKind::Rights, own.on.into(), None, own.from, own.to));
        reason = own.reason;
        own.on
    });
    let edited = match op {
        Op::ProjectEdit(edit) => vec![(edit.project.into(), after_of(world, edit.project))],
        _ => vec![],
    };
    visibility::check_values(world, old, &edited, false, None);
    assert_eq!(
        others(outcome),
        Vec::from_iter(closer(world, old, request, op, by.kind).then_some(Warning {
            code: WarningCode::StricterApplied,
            obj: Some((target, None)),
        }))
    );
    let changed_obj = changed.map(Obj::from);
    let nodes = world.nodes.iter().map(|on| Obj::from(*on));
    let runs = |obj: &Obj| obj.kind != Kind::Run;
    let others: Vec<_> = nodes
        .chain(world.records.iter().copied().filter(runs))
        .collect();
    for on in &others {
        let [old, new] = [old, world].map(|world| &world.objects[on]);
        // WMH-13、17：権利の操作で変わるのは、決定権者と更新番号だけ
        let mut expected = old.clone();
        if let (Op::GrantTakeOver(_), Some(held)) = (op, expected.held_mut()) {
            held.owner = if changed_obj == Some(*on) {
                act.by
            } else {
                held.owner
            };
        }
        *expected.rev_mut() = new.rev();
        // 公開範囲の変わり方は、visibility::check_values が確かめる
        let [from, to] = [old, new].map(|own| own.audience().unwrap().clone());
        *expected.audience_mut().unwrap() = to.clone();
        assert_eq!(expected, *new);
        let shown = sends(&from, reader);
        let moved = from != to;
        if moved {
            let (from, to) = (Value::Audience(from), Value::Audience(to));
            events.push((EventKind::Visibility, *on, None, Some(from), Some(to)));
        }
        numbers.push((
            *on,
            old.rev(),
            new.rev(),
            moved || changed_obj == Some(*on),
            shown,
        ));
    }
    assert_eq!(
        world.handed == old.handed,
        changed.is_none() || matches!(op, Op::GrantTakeOver(_))
    );
    if let Some(on) = changed {
        rights::check_answers(world, on);
    }
    let happened = outcome.changes.iter().filter_map(|change| match change {
        Change::Event(own) if own.kind == EventKind::Created => {
            assert_eq!((own.obj, before.has(own.obj)), (target, false));
            assert_eq!((own.version, own.reason), (None, None));
            None
        }
        Change::Event(own) => {
            // WMH-13：対象の版と理由も残る
            assert_eq!(own.version, version_of(&world.objects[&own.obj]));
            assert_eq!(own.reason, reason);
            Some((
                own.kind,
                own.obj,
                own.field,
                own.from.clone(),
                own.to.clone(),
            ))
        }
        _ => None,
    });
    let happened: Vec<_> = happened.collect();
    assert_eq!(happened.len(), events.len(), "{happened:?} {events:?}");
    assert!(
        events.iter().all(|event| happened.contains(event)),
        "{happened:?} {events:?}"
    );

    for (obj, old, new, changed, shown) in numbers {
        assert!(expect.is_none_or(|rev| target != obj || rev == old));
        assert_eq!(new.0, old.0 + u64::from(changed), "{obj}");
        // WMH-17：変わったものか、操作の相手だけを、前に読めたときにだけ返す
        let item = outcome.items.iter().find(|item| item.obj == obj);
        assert_eq!(item.is_some(), shown && (changed || target == obj), "{obj}");
        assert!(item.is_none_or(|item| item.rev == new && !item.made));
    }
    let made = outcome
        .items
        .iter()
        .filter(|item| item.made)
        .map(|item| item.obj);
    let new = (!old.objects.contains_key(&target)).then_some(target);
    assert_eq!(made.collect::<Vec<_>>(), Vec::from_iter(new));

    // WMH-33：エージェントが書いた文章は、会話の値より緩くない
    for change in &outcome.changes {
        let Change::Text(text) = change else { continue };
        if by.kind != ActorKind::Agent {
            continue;
        }
        let value = match text.of.kind {
            Kind::Project if text.field != Field::Reference => {
                world.project(ProjectId(text.of.id)).now.audience
            }
            _ => text.audience.clone().unwrap(),
        };
        let limit = match &request.conversation {
            Conversation::NotGiven => continue,
            Conversation::Value(ai) => Audience {
                ai: ai.clone(),
                external: External::Public,
            },
            Conversation::Unreadable => panic!("読めないのに書いた"),
        };
        assert!(within(&value, &limit));
    }
}

/// 変わったのに、返さなかった対象があるか。
fn hidden(world: &World, before: &Before, outcome: &Outcome) -> bool {
    before.projects.iter().any(|old| {
        let returned = outcome.items.iter().any(|item| item.obj == old.id.into());
        world.project(old.id) != *old && !returned
    })
}

/// たまに、操作の外で、報告の本文か、成果物の版の実体が失われるか、根拠の参照の文章が消される。
fn lose(world: &mut World, dice: &[u8]) {
    let at = usize::from(dice[29]);
    let kinds = [Kind::Report, Kind::Artifact];
    let all = world.records.iter().filter(|own| kinds.contains(&own.kind));
    let all: Vec<Obj> = all.copied().collect();
    if all.is_empty() || !dice[28].is_multiple_of(32) {
        return;
    }
    if dice[27].is_multiple_of(3) {
        let mut texts = Vec::new();
        for (_, role, to) in world.refs.values() {
            if *role == Role::Evidence {
                texts.extend(tasks::words_in(to));
            }
        }
        world.erased.extend(texts.get(at % texts.len().max(1)));
        return;
    }
    let obj = all[at % all.len()];
    let version = Ver::new(1).filter(|_| obj.kind == Kind::Artifact);
    world.lost.insert((obj, version));
}

/// 一つの列を最後まで行い、起きたことの名前を集める。
fn run(world: World, steps: &[Dice], seen: &mut BTreeSet<String>) {
    walk(world, steps, read_all, &mut |_, _| {}, seen);
}

/// `read` で組み立てた列を最後まで行い、通った操作を、何番目かと一緒に `passed` に渡す。
pub fn run_with(world: World, steps: &[Dice], read: Read, passed: &mut dyn FnMut(usize, &Op)) {
    walk(world, steps, read, passed, &mut BTreeSet::new());
}

/// 目から、今の世界に合わせた操作を組み立てるもの。
type Read = fn(&[u8], &World) -> (Request, Op);

fn walk(
    mut world: World,
    steps: &[Dice],
    read: Read,
    passed: &mut dyn FnMut(usize, &Op),
    seen: &mut BTreeSet<String>,
) {
    let mut loosened = visibility::loosened(&world);
    for (at, dice) in steps.iter().enumerate() {
        lose(&mut world, dice);
        let (request, op) = read(dice, &world);
        let decided = world.decide(&request, &op);
        let is_task = matches!(
            op,
            Op::TaskAdd(_)
                | Op::TaskEdit(_)
                | Op::TaskReady(_)
                | Op::TaskTake(_)
                | Op::TaskDepend(_)
                | Op::TaskWait(_)
                | Op::TaskCancel(_)
                | Op::TaskReopen(_)
        );
        let is_run = matches!(op, Op::RunStart(_) | Op::RunReport(_) | Op::RunSettle(_));
        let judges = matches!(
            op,
            Op::TaskAccept(_) | Op::TaskReturn(_) | Op::TaskCorrect(_)
        );
        let is_goal = matches!(
            op,
            Op::GoalAdd(_) | Op::GoalEdit(_) | Op::GoalStart(_) | Op::GoalRequire(_)
        );
        let judges_goal = matches!(
            op,
            Op::GoalAssess(_) | Op::GoalAchieve(_) | Op::GoalAbandon(_) | Op::GoalReopen(_)
        );
        let is_artifact = matches!(
            op,
            Op::ArtifactAdd(_) | Op::ArtifactVersion(_) | Op::ArtifactIntegrated(_)
        );
        let is_doc = matches!(
            op,
            Op::DocAdd(_) | Op::DocRevise(_) | Op::LinkAdd(_) | Op::LinkRemove(_)
        );
        let reviews = matches!(op, Op::Review(_));
        let asks = matches!(
            op,
            Op::QuestionAsk(_)
                | Op::QuestionEdit(_)
                | Op::QuestionAnswer(_)
                | Op::QuestionWithdraw(_)
                | Op::QuestionConclude(_)
                | Op::QuestionDefer(_)
                | Op::QuestionReopen(_)
        );
        if is_task
            || is_run
            || judges
            || is_goal
            || judges_goal
            || asks
            || is_artifact
            || is_doc
            || reviews
        {
            let allowed = match is_run {
                _ if reviews => {
                    let Op::Review(review) = &op else { panic!() };
                    let people = tasks::people(&world, &request);
                    people.is_some_and(|(by, judge)| {
                        by.id == judge.id && review::allowed(&world, &request, review, &by)
                    })
                }
                _ if is_doc => tasks::people(&world, &request)
                    .is_some_and(|own| docs::allowed(&world, &request, &op, &own.1)),
                _ if is_artifact => tasks::people(&world, &request)
                    .is_some_and(|own| artifacts::allowed(&world, &request, &op, own.0.id)),
                _ if asks => tasks::people(&world, &request)
                    .is_some_and(|own| questions::allowed(&world, &request, &op, &own)),
                _ if judges_goal => tasks::people(&world, &request)
                    .is_some_and(|own| achieve::allowed(&world, &request, &op, &own.1)),
                _ if is_goal => tasks::people(&world, &request)
                    .is_some_and(|own| goals::allowed(&world, &request, &op, &own.1)),
                _ if judges => tasks::people(&world, &request)
                    .is_some_and(|own| accept::allowed(&world, &request, &op, &own.1)),
                true => tasks::people(&world, &request)
                    .is_some_and(|own| runs::allowed(&world, &request, &op, own.0.id)),
                false => tasks::allowed(&world, &request, &op),
            };
            assert_eq!(decided.is_ok(), allowed, "{decided:?} {request:?} {op:?}");
        }
        match decided {
            Ok(outcome) => {
                let before = Before::new(&world);
                let old = world.clone();
                world.apply(&outcome);
                check_source(&world, &request, &op, &outcome);
                check_words(&outcome);
                check_refs(&world, &op, &outcome);
                // WMH-17：公開範囲を変える操作のほかでは、送れないものが一緒に変わったことを示さない
                let changes = matches!(op, Op::Visibility(_));
                assert!(changes || outcome.withheld == 0, "{op:?}");
                in_person::check(&old, &request, &op);
                match &op {
                    Op::Visibility(change) => {
                        visibility::check(&world, &old, &request, change, &outcome, seen);
                    }
                    Op::TaskCancel(_) | Op::TaskReopen(_) => {
                        cancel::check(&world, &old, &request, &op, &outcome, seen);
                    }
                    _ if is_artifact => {
                        artifacts::check(&world, &old, &request, &op, &outcome, seen);
                    }
                    Op::Review(review) => {
                        review::check(&world, &old, &request, review, &outcome, seen);
                    }
                    _ if is_doc => docs::check(&world, &old, &request, &op, &outcome, seen),
                    _ if asks => {
                        questions::check(&world, &old, &request, &op, &outcome, seen);
                    }
                    _ if judges_goal => {
                        achieve::check(&world, &old, &request, &op, &outcome, seen);
                    }
                    _ if is_goal => goals::check(&world, &old, &request, &op, &outcome, seen),
                    _ if judges => accept::check(&world, &old, &request, &op, &outcome, seen),
                    _ if is_run => runs::check(&world, &old, &request, &op, &outcome, seen),
                    _ if is_task => tasks::check(&world, &old, &request, &op, &outcome, seen),
                    _ => check(&world, &old, &before, &request, &op, &outcome),
                }
                // 権利が変わったら、受入そのものも、誰についても確かめる
                if matches!(
                    op,
                    Op::GrantGive(_) | Op::GrantRevoke(_) | Op::GrantTakeOver(_)
                ) {
                    accept::check_answers(&world);
                    turns::check(&world, &world.objects.keys().copied().collect::<Vec<_>>());
                }
                let changed = outcome.items.iter().map(|own| own.obj);
                turns::check(&world, &changed.collect::<Vec<_>>());
                tasks::check_tree(&world);
                goals::check_circles(&world);
                questions::check_settled(&world);
                docs::check_successors(&world);
                review::check_kept(&world, &old, &outcome);
                achieve::check_standing(&world);
                visibility::check_sources(&world, &old, &op, &mut loosened);
                always::check(&world, &old, &request, &op, &outcome);
                passed(at, &op);
                let name = format!("{op:?}");
                seen.insert(name.split('(').next().unwrap().into());
                seen.extend(outcome.warnings.first().map(|_| "Warning".into()));
                let spread = outcome.changes.iter().filter(|change| {
                    matches!(change, Change::Event(own) if own.kind == EventKind::Visibility)
                });
                let spread = spread.count() > 1;
                seen.extend(spread.then(|| "Spread".into()));
                seen.extend(hidden(&world, &before, &outcome).then(|| "NotReturned".into()));
            }
            Err(Stop::Reject(reject)) => {
                let concludes = matches!(op, Op::QuestionConclude(_));
                if concludes && reject.reason == Reason::AskedOnly {
                    seen.insert("印のある問いの代理の確定を断る".into());
                }
                check_refusal(&world, &request, &op, &reject);
                let name = format!("{:?}", reject.reason);
                let name = name.split([' ', '{']).next().unwrap();
                seen.insert(name.trim_end_matches("(Needed").into());
            }
            Err(stop) => panic!("{stop:?} {op:?}"),
        }
    }
}

/// 列を始める世界。
pub const STARTS: [fn() -> World; 9] = [
    World::team,
    World::with_nodes,
    World::with_records,
    World::with_tasks,
    World::with_goals,
    World::with_questions,
    World::with_artifacts,
    World::with_docs,
    World::with_proxies,
];

/// 出発の世界ごとに分けて、並べて流す。
macro_rules! every_step_keeps_the_rules {
    ($($name:ident: $start:expr,)*) => {
        proptest! {
            #![proptest_config(config(1_000))]

            $(#[test]
            fn $name(steps in many(dice(), 1..40)) {
                run(STARTS[$start](), &steps, &mut BTreeSet::new());
            })*
        }
    };
}

every_step_keeps_the_rules! {
    every_step_keeps_the_rules: 0,
    every_step_on_nodes_keeps_the_rules: 1,
    every_step_on_records_keeps_the_rules: 2,
    every_step_on_tasks_keeps_the_rules: 3,
    every_step_on_goals_keeps_the_rules: 4,
    every_step_on_questions_keeps_the_rules: 5,
    every_step_on_artifacts_keeps_the_rules: 6,
    every_step_on_docs_keeps_the_rules: 7,
    every_step_on_proxies_keeps_the_rules: 8,
}

/// 上の試験が空振りでないこと。どの操作も通り、どの断る理由も起きる。
#[test]
fn every_outcome_happens() {
    // 列は互いに関わらないので、分けて並べて流す
    let all = fixed(many(dice(), 40), 18_000);
    let seen: Vec<BTreeSet<String>> = std::thread::scope(|scope| {
        let parts = all.chunks(2_250).map(|part| {
            scope.spawn(move || {
                let mut seen = BTreeSet::new();
                for (at, steps) in part.iter().enumerate() {
                    run(STARTS[at % 9](), steps, &mut seen);
                }
                seen
            })
        });
        let parts: Vec<_> = parts.collect();
        parts.into_iter().map(|own| own.join().unwrap()).collect()
    });
    let seen: BTreeSet<String> = seen.into_iter().flatten().collect();
    let expected = [
        "ActorAdd",
        "ActorEdit",
        "ProjectAdd",
        "ProjectEdit",
        "GrantGive",
        "GrantRevoke",
        "GrantTakeOver",
        "Visibility",
        "NoAudience",
        "NeedsPersonToLoosen",
        "PersonInAiEnv",
        "ForProvider(Act)",
        "ForProvider(Loosen)",
        "ForProvider(Answer)",
        "NeedsPersonToLink",
        "SourceStillClosed",
        "閉じる",
        "開く",
        "混ざる",
        "結び付きで閉じる",
        "結び付きで開く",
        "下だけを閉じる",
        "代理で閉じる",
        "送れないものも閉じる",
        "理由を残す",
        "変わらず理由を残さない",
        "TaskAdd",
        "TaskEdit",
        "TaskReady",
        "TaskTake",
        "TaskDepend",
        "TaskWait",
        "TaskCancel",
        "TaskReopen",
        "RunStart",
        "RunReport",
        "RunSettle",
        "一度に始める",
        "始めて報告する",
        "受入待ちに進む",
        "遅れて受入待ちに進む",
        "中止の後に報告する",
        "ほかの実行の間に報告する",
        "前の担当が報告する",
        "替わった担当が報告する",
        "古い版で報告する",
        "始めずに古い版で報告する",
        "VersionMoved",
        "OtherVersion",
        "不明にする",
        "不明を確定する",
        "GoalAdd",
        "GoalEdit",
        "GoalStart",
        "GoalRequire",
        "GoalNotReady(GoalLack",
        "GoalAssess",
        "GoalAchieve",
        "GoalAbandon",
        "GoalReopen",
        "CriteriaUnmet",
        "EvidenceNotAccepted",
        "EvidenceLost",
        "ChildNotAchieved",
        "Missing(Evidence)",
        "Unfit(Evidence)",
        "受け入れた報告を根拠にする",
        "外の根拠を使う",
        "子の達成で満たす",
        "根拠を省いて満たす",
        "満たしていないとする",
        "崩れた条件を評価し直す",
        "子の達成だけで達成する",
        "達成を取り消す",
        "中止から戻す",
        "候補に戻す",
        "使った親がいる",
        "始めて版になる",
        "目標の版が増える",
        "候補を直す",
        "目標の依頼者を決める",
        "必要な子を結ぶ",
        "候補から外す",
        "評価を引き継ぐ条件がある",
        "同じ内容で目標を直す",
        "必要な子で条件を見分ける",
        "目標を厳しくする",
        "Missing(Criteria)",
        "Unfit(Criteria)",
        "Unfit(Criterion)",
        "TaskAccept",
        "TaskReturn",
        "TaskCorrect",
        "任せた相手が受け入れる",
        "古い版を受け入れる",
        "許可で自分の結果を受け入れる",
        "成果物ごと受け入れる",
        "本人の側が代理で受け入れる",
        "使った相手がいる",
        "根拠にした目標がある",
        "OtherReport",
        "OldVersion",
        "ChildrenOpen",
        "HiddenBlocks",
        "OwnResult",
        "Missing(Expect)",
        "訂正で置き換える",
        "訂正だけを残す",
        "訂正を直す",
        "成果物を挙げて訂正する",
        "人の分を記録する",
        "人の分を始めて記録する",
        "ResultFixed(Pending)",
        "ResultFixed(Accepted)",
        "ResultFixed(Returned)",
        "ResultFixed(Recorded)",
        "AlreadyCorrected",
        "Unfit(Corrects)",
        "Unfit(Checks)",
        "条件ごとに確かめる",
        "Unfit(Executor)",
        "AlreadyRunning",
        "StillWaiting",
        "NothingToIntegrate",
        "NotExecutor",
        "Missing(Summary)",
        "Missing(Body)",
        "RunsLeft",
        "Unfit(Keep)",
        "実行を不明にする",
        "報告を受入から外す",
        "下も中止する",
        "残して親から外す",
        "読めない下も中止する",
        "読めない下を残す",
        "外して再開する",
        "Goalを結ぶ",
        "Goalを外す",
        "Projectを結ぶ",
        "Projectを外す",
        "Unmeetable",
        "AlreadyTied",
        "NotTied",
        "Missing(Reason)",
        "Missing(On)",
        "Unfit(On)",
        "親に結ぶ",
        "親を替える",
        "親から外す",
        "依存を外す",
        "待つ理由を外す",
        "Missing(Conditions)",
        "Missing(DerivedFrom)",
        "Unfit(Inputs)",
        "Unfit(Requester)",
        "NotReady(Lack",
        "WrongState",
        "RequesterFixed",
        "RunActive",
        "NotAssignee",
        "NotOwner",
        "版が増える",
        "同じ内容で直す",
        "下書きを直す",
        "依頼者を決める",
        "担当を外して戻る",
        "担当を替える",
        "作り手が直す",
        "管理者でない人",
        "自動処理が引き受ける",
        "上に結ぶ",
        "Taskで任せる",
        "元に合わせて厳しくする",
        "Warning",
        "Spread",
        "NotReturned",
        "Unfit(Right)",
        "Unfit(MayDelegate)",
        "Unfit(OnBehalfOf)",
        "NotEntrusted",
        "PermitNotAllowed",
        "PermitRecorder",
        "PermitNotNeeded",
        "RetiredActor",
        "AlreadyHolds",
        "AlreadyGiven",
        "AlreadyEnded",
        "Missing(Ai)",
        "Missing(As)",
        "Missing(Source)",
        "Missing(Name)",
        "Missing(Title)",
        "PersonByEnvironment",
        "OtherActor",
        "OtherReader",
        "ReaderNotAllowed",
        "Retired",
        "ProxyNotAllowed",
        "ConversationUnreadable",
        "NotFound",
        "Withheld",
        "NeedsPerson",
        "AutomationCannotDecide",
        "NotAdmin",
        "Changed",
        "AdminNotPerson",
        "LastAdmin",
        "Cycle",
        "QuestionAsk",
        "QuestionEdit",
        "QuestionAnswer",
        "QuestionWithdraw",
        "組で尋ねる",
        "組の題を閉じる",
        "問いの版が増える",
        "同じ内容で問いを直す",
        "問いを結ぶ",
        "問いを外す",
        "問いを厳しくする",
        "印を付ける",
        "印を外す",
        "回答する",
        "質問返しをする",
        "印のある問いに本人が答える",
        "問いを取り下げる",
        "保留の問いを取り下げる",
        "NotAsker",
        "NotAsked",
        "AskedOnly",
        "Missing(To)",
        "Missing(Text)",
        "Missing(Options)",
        "Missing(Recommended)",
        "Missing(Questions)",
        "Missing(GroupTitle)",
        "Unfit(To)",
        "Unfit(Recommended)",
        "Unfit(Targets)",
        "Unfit(Links)",
        "Unfit(PersonOnly)",
        "QuestionConclude",
        "QuestionDefer",
        "QuestionReopen",
        "一度に確定する",
        "確定する",
        "まとめて確定する",
        "認めた相手が確定する",
        "確かめる問いを確定する",
        "印のある問いを本人が確定する",
        "印のある問いの代理の確定を断る",
        "保留の問いを確定する",
        "古い版への答えとする",
        "送れない対象のまま確定する",
        "認めた相手が再開する",
        "Resolvedから再開する",
        "Deferredから再開する",
        "Withdrawnから再開する",
        "AskerCannotConclude",
        "NotConcluder",
        "ConcludedByAsked",
        "TargetChanged",
        "Missing(Items)",
        "Unfit(Items)",
        "Missing(Choice)",
        "Unfit(Choice)",
        "Missing(Condition)",
        "ArtifactAdd",
        "ArtifactVersion",
        "ArtifactIntegrated",
        "成果物を登録する",
        "成果物の版を足す",
        "成果物の状態だけを変える",
        "同じ内容で版を足す",
        "足した版で状態が変わる",
        "成果物を厳しくする",
        "失われた成果物が戻る",
        "取り込みを記録する",
        "受け入れていない版を取り込む",
        "読めないTaskの版を取り込む",
        "Taskのない版を取り込む",
        "報告で版を足す",
        "報告で同じ版を挙げる",
        "報告と一緒に登録する",
        "報告に、版の元の値も合わせる",
        "NotRegistrant",
        "Missing(Kind)",
        "Missing(Place)",
        "Missing(Into)",
        "Unfit(Artifacts)",
        "Unfit(MadeFrom)",
        "MalformedOrigin",
        "OriginNotAllowed",
        "DocAdd",
        "DocRevise",
        "LinkAdd",
        "LinkRemove",
        "文書を足す",
        "文書をProjectに結ぶ",
        "文書の版が増える",
        "版の注記を残す",
        "版のない注記を理由に残す",
        "同じ内容で文書を直す",
        "文書を置き換える",
        "後の文書を替える",
        "置き換えをやめる",
        "文書を厳しくする",
        "文書の題を変える",
        "文書を直してProjectに結ぶ",
        "文書をProjectから外す",
        "文書か結び付きを代理で変える",
        "送れない同じ結び付きがあっても結ぶ",
        "ほかの製品のものを外す",
        "projectを結ぶ",
        "goalを結ぶ",
        "questionを結ぶ",
        "taskを結ぶ",
        "reportを結ぶ",
        "artifactを結ぶ",
        "docを結ぶ",
        "projectから外す",
        "goalから外す",
        "questionから外す",
        "taskから外す",
        "reportから外す",
        "artifactから外す",
        "docから外す",
        "Unfit(State)",
        "Unfit(Target)",
        "Missing(ReplacedBy)",
        "Unfit(ReplacedBy)",
        "前の版を挙げているquestionを知らせる",
        "前の版を挙げているtaskを知らせる",
        "前の版を挙げているgoalを知らせる",
        "送れない相手が前の版を挙げている",
        "Review",
        "代理の記録を認める",
        "代理の記録に認めない印だけを付ける",
        "taskのreadyを取り消す",
        "taskのcancelを取り消す",
        "taskのacceptを取り消す",
        "taskのgrantを取り消す",
        "taskのpermitを取り消す",
        "goalのreadyを取り消す",
        "goalのcancelを取り消す",
        "goalのachieveを取り消す",
        "goalのgrantを取り消す",
        "questionのconcludeを取り消す",
        "取り消した判断を使っている相手がいる",
        "依頼と一緒に下も中止する",
        "NotJudge",
        "AlreadyReviewed",
    ];
    let expected: BTreeSet<_> = expected.map(String::from).into();
    let missing: Vec<_> = expected.difference(&seen).collect();
    let unknown: Vec<_> = seen.difference(&expected).collect();
    assert_eq!((missing, unknown), (vec![], vec![]));
}
