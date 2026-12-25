//! 文書と結び付きの試験。別の判定は、前の世界と入力から、あるはずの行を作って比べる。

use std::{array, collections::BTreeSet, string::ToString, vec};

use super::{
    examples::refused,
    questions::{concludes, question},
    tasks::*,
    visibility::{Bits, bits, check_values, from_origin, narrows, open},
    *,
};

pub fn doc(world: &World, id: DocId) -> Doc {
    match &world.objects[&id.into()] {
        Object::Doc(own) => own.clone(),
        other => panic!("{other:?}"),
    }
}

// ---- 別の判定 ----

fn both(a: Bits, b: Bits) -> Bits {
    array::from_fn(|at| a[at] && b[at])
}

fn body_of(world: &World, id: DocId) -> String {
    let version = doc(world, id).now.version.now.unwrap();
    body(world, world.doc_versions[&(id, version)].0)
}

fn projects_of(world: &World, id: DocId) -> BTreeSet<ProjectId> {
    let own = world.project_links.iter().filter(|own| own.1 == id.into());
    own.map(|own| own.0).collect()
}

/// 直した後の、状態と後の文書。決まらなければ `None`。
fn turned(world: &World, own: &DocRevise) -> Option<(DocState, Option<DocId>)> {
    let now = doc(world, own.doc).now;
    let to = match (own.replaced_by, own.state) {
        (Some(_), None | Some(DocState::Replaced)) => DocState::Replaced,
        (Some(_), Some(_)) => return None,
        (None, state) => state.unwrap_or(now.state),
    };
    if to != DocState::Replaced {
        return Some((to, None));
    }
    let next = own.replaced_by.or(now.replaced_by)?;
    // 後の文書をたどっても、元に戻らない
    let mut at = Some(next);
    while let Some(id) = at {
        if id == own.doc {
            return None;
        }
        at = doc(world, id).now.replaced_by;
    }
    Some((to, Some(next)))
}

/// 結ぶ側の、同じ結び方の参照と、書いた文章のすべてを読む相手に送れるか。
fn ties(world: &World, reader: &Reader, own: &LinkStep) -> Vec<(RefId, Ref, bool)> {
    let role = role_of(own.role);
    let all = world
        .refs
        .iter()
        .filter(|(_, tie)| (tie.0, tie.1) == (own.from, role));
    let all = all.map(|(id, (.., to))| {
        let sent = words_in(to).into_iter().all(|id| {
            let value = world.texts[&id].audience.as_ref();
            value.is_none_or(|own| flow::sends(own, reader))
        });
        (*id, written(world, to), sent)
    });
    all.collect()
}

fn role_of(role: LinkRole) -> Role {
    match role {
        LinkRole::ReflectedIn => Role::ReflectedIn,
        LinkRole::Related => Role::Related,
    }
}

/// 5章の表：結べる人。
fn relates(world: &World, who: ActorId, from: Obj) -> bool {
    match from.kind {
        Kind::Question => {
            let own = question(world, QuestionId(from.id));
            own.now.held.requester == Some(who) || concludes(world, &own, who)
        }
        _ => narrows(world, who, from),
    }
}

pub fn allowed(world: &World, request: &Request, op: &Op, judge: &Actor) -> bool {
    let reader = reader_of(request);
    let origins = |all: &[Origin]| {
        all.iter().all(|own| match &own.to {
            Ref::Wmh(obj, ..) => shown(world, *obj, reader),
            Ref::Unknown(text) if text.starts_with("wmh:") => false,
            _ => own.audience.is_some(),
        })
    };
    judge.kind != ActorKind::Automation
        && match op {
            Op::DocAdd(own) => {
                filled(&own.title).is_some()
                    && filled(&own.body).is_some()
                    && own.state != Some(DocState::Replaced)
                    && own
                        .projects
                        .iter()
                        .all(|id| shown(world, (*id).into(), reader))
                    && origins(&own.derived_from)
            }
            Op::DocRevise(own) => {
                shown(world, own.doc.into(), reader)
                    && own.expect == Some(doc(world, own.doc).now.held.rev)
                    && [&own.title, &own.body]
                        .into_iter()
                        .flatten()
                        .all(|text| filled(text).is_some())
                    && own.projects.as_ref().is_none_or(|all| {
                        // 外すものも、読めなければならない
                        let now = projects_of(world, own.doc);
                        now.union(&all.iter().copied().collect())
                            .all(|id| shown(world, (*id).into(), reader))
                    })
                    && own
                        .replaced_by
                        .is_none_or(|id| shown(world, id.into(), reader))
                    && origins(&own.derived_from)
                    && holds(world, judge.id, Right::Manage, Node::Doc(own.doc))
                    && turned(world, own).is_some()
            }
            Op::LinkAdd(own) | Op::LinkRemove(own) => {
                let named = match &own.to {
                    Ref::Wmh(obj, at, _) => {
                        shown(world, *obj, reader)
                            && at.is_none_or(|at| world.versions.contains(&(*obj, at)))
                    }
                    Ref::Unknown(text) => !text.starts_with("wmh:"),
                    _ => true,
                };
                let ties = ties(world, reader, own);
                let known = ties.iter().any(|tie| tie.2 && tie.1 == own.to);
                ![Kind::Actor, Kind::Run].contains(&own.from.kind)
                    && shown(world, own.from, reader)
                    && named
                    && (own.role == LinkRole::Related || pinned(&own.to))
                    && own.expect.is_none_or(|rev| rev == rev_of(world, own.from))
                    && relates(world, judge.id, own.from)
                    && known == matches!(op, Op::LinkRemove(_))
            }
            other => panic!("{other:?}"),
        }
}

fn rev_of(world: &World, obj: Obj) -> Rev {
    match &world.objects[&obj] {
        Object::Project(own) => own.now.rev,
        Object::Goal(own) => own.now.held.rev,
        Object::Question(own) => own.now.held.rev,
        Object::Task(own) => own.now.held.rev,
        Object::Report(own) => own.now.rev,
        Object::Artifact(own) => own.now.held.rev,
        Object::Doc(own) => own.now.held.rev,
        other => panic!("{other:?}"),
    }
}

/// 履歴の一行。種類、項目、前、後。
type Told = (EventKind, Option<Field>, Option<Value>, Option<Value>);

/// あるはずの対象と、履歴、文章。
struct Expected {
    own: Object,
    told: Vec<Told>,
    texts: Vec<(Field, String)>,
    /// 履歴に付く理由。
    reason: Option<String>,
    /// 初めの値より厳しくなったか。
    warned: bool,
    /// 前からあり、値が変わったか。
    turned: bool,
    decision: Decision,
}

/// 会話の値を知らせたエージェントが書いたときの、値の上限。
fn told_limit(request: &Request, agent: bool) -> Bits {
    match &request.conversation {
        Conversation::Value(ai) if agent => bits(&Audience {
            ai: ai.clone(),
            external: External::Public,
        }),
        _ => [true; 6],
    }
}

fn state(own: DocState) -> Option<Value> {
    Some(Value::State(State::Doc(own)))
}

fn added(
    world: &World,
    old: &World,
    (request, agent): (&Request, bool),
    own: &DocAdd,
    outcome: &Outcome,
    seen: &mut BTreeSet<String>,
) -> Expected {
    let id = DocId(outcome.items[0].obj.id);
    assert!(!old.objects.contains_key(&id.into()));
    let is = doc(world, id);
    let first = bits(&Audience {
        ai: own.ai.clone().unwrap_or(open()),
        external: own.external.unwrap_or(External::None),
    });
    let mut closed = both(first, told_limit(request, agent));
    for project in &own.projects {
        closed = both(closed, bits(&old.project(*project).now.audience));
    }
    for origin in &own.derived_from {
        closed = both(closed, from_origin(old, request, agent, origin));
    }
    assert_eq!(bits(&is.now.held.audience), closed);
    let version = Ver::new(1);
    let summary = own.summary.as_deref().and_then(filled);
    assert_eq!(body(world, is.now.title), own.title);
    assert_eq!(is.now.summary.map(|id| body(world, id)), summary);
    let to = own.state.unwrap_or(DocState::Draft);
    let expected = Doc {
        id,
        made: outcome.act,
        now: DocNow {
            held: Held {
                requester: Some(outcome.act.by),
                owner: outcome.act.by,
                rev: Rev(1),
                audience: is.now.held.audience.clone(),
            },
            title: is.now.title,
            summary: is.now.summary,
            state: to,
            version: Version {
                now: version,
                used: 1,
            },
            replaced_by: None,
        },
    };
    let mut versions = old.doc_versions.clone();
    let row = world.doc_versions[&(id, version.unwrap())];
    assert_eq!((body(world, row.0), row.1), (own.body.clone(), None));
    versions.insert((id, version.unwrap()), row);
    assert_eq!(world.doc_versions, versions);
    let mut links = old.project_links.clone();
    let all: BTreeSet<_> = own.projects.iter().copied().collect();
    links.extend(all.into_iter().map(|project| (project, id.into())));
    assert_eq!(world.project_links, links);
    let mut texts = vec![
        (Field::Title, own.title.clone()),
        (Field::Body, own.body.clone()),
    ];
    texts.extend(summary.map(|text| (Field::Summary, text)));
    for (name, happened) in [
        ("文書を足す", true),
        ("文書をProjectに結ぶ", !own.projects.is_empty()),
    ] {
        seen.extend(happened.then(|| name.into()));
    }
    Expected {
        own: Object::Doc(expected),
        told: vec![(EventKind::Created, None, None, state(to))],
        texts,
        reason: None,
        warned: closed != first,
        turned: false,
        decision: Decision::Register,
    }
}

fn revised(
    world: &World,
    old: &World,
    (request, agent): (&Request, bool),
    own: &DocRevise,
    seen: &mut BTreeSet<String>,
) -> Expected {
    let (id, was, is) = (own.doc, doc(old, own.doc), doc(world, own.doc));
    let mut now = was.clone();
    let (mut told, mut texts) = (Vec::new(), Vec::new());
    let words = |id: Option<TextId>| id.map(|id| body(world, id));
    let title = own.title.clone();
    let title = title.filter(|to| *to != body(world, was.now.title));
    if let Some(to) = &title {
        assert_eq!(body(world, is.now.title), *to);
        now.now.title = is.now.title;
        let [from, to_id] = [was.now.title, is.now.title].map(|id| Some(Value::Text(id)));
        told.push((EventKind::Edited, Some(Field::Title), from, to_id));
        texts.push((Field::Title, to.clone()));
    }
    let summary = own.summary.as_deref().map(filled);
    let summary = summary.filter(|to| *to != words(was.now.summary));
    if let Some(to) = &summary {
        assert_eq!(words(is.now.summary), *to);
        now.now.summary = is.now.summary;
        let [from, to_id] = [was.now.summary, is.now.summary].map(|id| id.map(Value::Text));
        told.push((EventKind::Edited, Some(Field::Summary), from, to_id));
        texts.extend(to.clone().map(|text| (Field::Summary, text)));
    }
    let grown = own.body.clone().filter(|text| *text != body_of(old, id));
    let note = own.note.as_deref().and_then(filled);
    let mut versions = old.doc_versions.clone();
    if let Some(text) = &grown {
        let next = Ver::new(was.now.version.used + 1).unwrap();
        let [from, to] = [was.now.version.now, Some(next)].map(|own| own.map(Value::Version));
        told.push((EventKind::Version, None, from, to));
        now.now.version = Version {
            now: Some(next),
            used: next.number(),
        };
        // 注記は、版の行に付く
        let row = world.doc_versions[&(id, next)];
        assert_eq!(
            (body(world, row.0), words(row.1)),
            (text.clone(), note.clone())
        );
        versions.insert((id, next), row);
        texts.push((Field::Body, text.clone()));
        texts.extend(note.clone().map(|text| (Field::Note, text)));
    }
    assert_eq!(world.doc_versions, versions);
    let (to, next) = turned(old, own).unwrap();
    if to != was.now.state {
        let kind = match to {
            DocState::Replaced => EventKind::Replaced,
            _ => EventKind::State,
        };
        told.push((kind, None, state(was.now.state), state(to)));
    }
    if next != was.now.replaced_by {
        let [from, to] = [was.now.replaced_by, next];
        let [from, to] = [from, to].map(|own| own.map(|id| Value::Obj(id.into())));
        told.push((EventKind::Replaced, None, from, to));
    }
    (now.now.state, now.now.replaced_by) = (to, next);
    // 足したProject、外したProjectの順に、一つずつ残す
    let had = projects_of(old, id);
    let given = own.projects.as_ref();
    let has = given.map_or(had.clone(), |all| all.iter().copied().collect());
    assert_eq!(projects_of(world, id), has);
    let others = |world: &World| {
        let mut all = world.project_links.clone();
        all.retain(|own| own.1 != id.into());
        all
    };
    assert_eq!(others(world), others(old));
    let value = |id: &ProjectId| Some(Value::Obj((*id).into()));
    let tied = has.difference(&had);
    told.extend(tied.map(|own| (EventKind::Link, None, None, value(own))));
    let left = had.difference(&has);
    told.extend(left.map(|own| (EventKind::Link, None, value(own), None)));
    for origin in &own.derived_from {
        let to = match origin.to {
            Ref::Wmh(obj, ..) => Some(Value::Obj(obj)),
            _ => None,
        };
        told.push((EventKind::Link, Some(Field::DerivedFrom), None, to));
    }
    let reason = note.clone().filter(|_| grown.is_none() && !told.is_empty());
    texts.extend(reason.clone().map(|text| (Field::Reason, text)));

    let before = bits(&was.now.held.audience);
    let wrote = grown.is_some() || title.is_some() || matches!(&summary, Some(Some(_)));
    let mut closed = match wrote {
        true => both(before, told_limit(request, agent)),
        false => before,
    };
    for origin in &own.derived_from {
        closed = both(closed, from_origin(old, request, agent, origin));
    }
    // 新しく結んだProjectの値も合わせる。外しても、緩めない
    for project in has.difference(&had) {
        closed = both(closed, bits(&old.project(*project).now.audience));
    }
    assert_eq!(bits(&is.now.held.audience), closed);
    let changes = closed != before;
    now.now.held.audience = is.now.held.audience.clone();
    now.now.held.rev.0 += u64::from(!told.is_empty());
    for (name, happened) in [
        ("文書の版が増える", grown.is_some()),
        ("版の注記を残す", grown.is_some() && note.is_some()),
        ("版のない注記を理由に残す", reason.is_some()),
        ("同じ内容で文書を直す", told.is_empty()),
        (
            "文書を置き換える",
            was.now.replaced_by.is_none() && next.is_some(),
        ),
        (
            "後の文書を替える",
            was.now.replaced_by.is_some() && next.is_some() && next != was.now.replaced_by,
        ),
        (
            "置き換えをやめる",
            was.now.replaced_by.is_some() && next.is_none(),
        ),
        ("文書を厳しくする", changes),
        ("文書の題を変える", title.is_some()),
        (
            "文書を直してProjectに結ぶ",
            has.difference(&had).count() > 0,
        ),
        ("文書をProjectから外す", had.difference(&has).count() > 0),
    ] {
        seen.extend(happened.then(|| name.into()));
    }
    Expected {
        own: Object::Doc(now),
        told,
        texts,
        reason,
        warned: changes,
        turned: changes,
        decision: Decision::Edit,
    }
}

/// 結ぶ側の更新番号と、参照の行だけが変わる。
fn related(
    world: &World,
    old: &World,
    reader: &Reader,
    own: &LinkStep,
    adds: bool,
    outcome: &Outcome,
) -> Expected {
    let was: BTreeSet<RefId> = old.refs.keys().copied().collect();
    let is: BTreeSet<RefId> = world.refs.keys().copied().collect();
    let mut new: Vec<RefId> = is.difference(&was).copied().collect();
    new.retain(|id| Some(*id) != outcome.act.source);
    let gone: Vec<RefId> = was.difference(&is).copied().collect();
    let ties = ties(old, reader, own).into_iter();
    let same = ties.filter(|tie| tie.2 && tie.1 == own.to).map(|tie| tie.0);
    let field = Some(Field::Reference);
    let record = |id: &RefId| Some(Value::Record(id.0));
    let told = match adds {
        true => {
            let [id] = new[..] else { panic!("{new:?}") };
            let (from, role, to) = &world.refs[&id];
            assert_eq!((*from, *role), (own.from, role_of(own.role)));
            assert_eq!(written(world, to), own.to);
            assert_eq!(gone, []);
            vec![(EventKind::Link, field, None, record(&id))]
        }
        false => {
            assert_eq!((new, &gone), (vec![], &same.collect()));
            let told = gone
                .iter()
                .map(|id| (EventKind::Link, field, record(id), None));
            told.collect()
        }
    };
    let mut now = old.objects[&own.from].clone();
    match &mut now {
        Object::Project(own) => own.now.rev.0 += 1,
        Object::Goal(own) => own.now.held.rev.0 += 1,
        Object::Question(own) => own.now.held.rev.0 += 1,
        Object::Task(own) => own.now.held.rev.0 += 1,
        Object::Report(own) => own.now.rev.0 += 1,
        Object::Artifact(own) => own.now.held.rev.0 += 1,
        Object::Doc(own) => own.now.held.rev.0 += 1,
        other => panic!("{other:?}"),
    }
    Expected {
        own: now,
        told,
        texts: vec![],
        reason: None,
        warned: false,
        turned: false,
        decision: Decision::Edit,
    }
}

/// 前の版を挙げている、生きている相手。使う側の行から、役割ごとに引く。種類とIDの順に並べる。
fn citing(world: &World, of: Obj) -> Vec<(Obj, Option<Ver>)> {
    let named = world.refs.iter().filter(|(_, own)| match own.2 {
        Ref::Wmh(to, ..) => to == of,
        _ => false,
    });
    let mut all = BTreeSet::new();
    for (id, (from, role, _)) in named {
        let own = &world.objects[from];
        let version = flow::version_of(own);
        let lives = match (own, role) {
            (Object::Question(own), Role::Target) => {
                let row = &world.question_versions[&(own.id, version.unwrap())];
                let ended = [QuestionState::Resolved, QuestionState::Withdrawn];
                row.targets.contains(id) && !ended.contains(&own.now.state)
            }
            (Object::Task(own), Role::Input) => {
                definition(world, own).inputs.contains(id) && !is_over(world, *from)
            }
            (Object::Goal(own), Role::Evidence) => {
                let mut rows = world.goal_now(own).criteria.into_iter();
                let last = |row: (CriterionId, u32)| {
                    let mut all = world.assessments.iter();
                    all.rfind(|own| (own.criterion, own.revision) == row)
                };
                own.now.state == GoalState::Active
                    && rows.any(|row| {
                        let last = last(row).filter(|own| own.result == Assessed::Met);
                        last.is_some_and(|own| own.evidence.iter().any(|own| own.0 == *id))
                    })
            }
            _ => false,
        };
        all.extend(lives.then_some((*from, version)));
    }
    all.into_iter().collect()
}

/// 通った操作の、前と後を比べる。
pub fn check(
    world: &World,
    old: &World,
    request: &Request,
    op: &Op,
    outcome: &Outcome,
    seen: &mut BTreeSet<String>,
) {
    let (act, reader) = (outcome.act, reader_of(request));
    let agent = world.actor(act.by).kind == ActorKind::Agent;
    let who = (request, agent);
    let expected = match op {
        Op::DocAdd(own) => added(world, old, who, own, outcome, seen),
        Op::DocRevise(own) => revised(world, old, who, own, seen),
        Op::LinkAdd(own) => {
            let hidden = ties(old, reader, own)
                .iter()
                .any(|tie| !tie.2 && tie.1 == own.to);
            seen.extend(hidden.then(|| "送れない同じ結び付きがあっても結ぶ".into()));
            seen.insert(std::format!("{}を結ぶ", own.from.kind.name()));
            related(world, old, reader, own, true, outcome)
        }
        Op::LinkRemove(own) => {
            seen.insert(std::format!("{}から外す", own.from.kind.name()));
            seen.extend((!matches!(own.to, Ref::Wmh(..))).then(|| "ほかの製品のものを外す".into()));
            related(world, old, reader, own, false, outcome)
        }
        other => panic!("{other:?}"),
    };
    let (obj, changed) = (expected.own.obj(), !expected.told.is_empty());
    assert_eq!(changed, !outcome.changes.is_empty());
    let used = expected.told.iter().any(|own| own.0 == EventKind::Version);
    let used = if used { citing(old, obj) } else { vec![] };
    let hidden = used.iter().any(|own| !shown(old, own.0, reader));
    seen.extend(hidden.then(|| "送れない相手が前の版を挙げている".into()));
    let used = used.into_iter().filter(|own| shown(old, own.0, reader));
    let mut warned = Vec::new();
    for own in used {
        seen.insert(std::format!(
            "前の版を挙げている{}を知らせる",
            own.0.kind.name()
        ));
        warned.push((WarningCode::UsedBy, own));
    }
    let stricter = (WarningCode::StricterApplied, (obj, None));
    warned.extend(expected.warned.then_some(stricter));
    let got = others(outcome)
        .iter()
        .map(|own| (own.code, own.obj.unwrap()));
    assert_eq!(got.collect::<Vec<_>>(), warned, "{op:?}");

    // WMH-7：ほかの対象は、伝わった値と、そのための更新番号のほかは変わらない
    let value = world.objects[&obj].audience().unwrap().clone();
    let turned = Vec::from_iter(expected.turned.then_some((obj, value.clone())));
    check_values(world, old, &turned, false, None);
    let mut objects = old.objects.clone();
    objects.insert(obj, expected.own.clone());
    let mut items = vec![(obj, rev_of(world, obj))];
    for (other, own) in objects.iter_mut().filter(|own| *own.0 != obj) {
        let is = &world.objects[other];
        if is.audience() != own.audience() {
            *own.audience_mut().unwrap() = is.audience().unwrap().clone();
            own.rev_mut().0 += 1;
            items.extend(shown(old, *other, reader).then_some((*other, is.rev())));
        }
    }
    assert_eq!(world.objects, objects, "{op:?}");
    assert_eq!(outcome.items[0].obj, obj);
    let returned: BTreeSet<_> = outcome.items.iter().map(|own| (own.obj, own.rev)).collect();
    let count = (outcome.items.len(), returned);
    assert_eq!(count, (items.len(), items.into_iter().collect()));
    let made = outcome.items.iter().filter(|own| own.made).count();
    assert_eq!(made, usize::from(matches!(op, Op::DocAdd(_))));

    // WMH-25：代理なら、確かめを待つ記録が一つ付く
    let version = flow::version_of(&expected.own);
    let noted = changed && act.by != act.decided_by;
    let proxied = noted.then_some((obj, version, expected.decision, None));
    assert_eq!(questions::proxies(outcome), Vec::from_iter(proxied));
    seen.extend(noted.then(|| "文書か結び付きを代理で変える".into()));

    // 文章と履歴。理由と注記だけが、自分の値を持つ
    let (mut texts, mut told, mut reasons) = (Vec::new(), Vec::new(), BTreeSet::new());
    for change in &outcome.changes {
        match change {
            Change::Text(own) => {
                let words = [Field::Reference, Field::Reason, Field::Note];
                let apart = words.contains(&own.field);
                assert_eq!((own.of, own.audience.is_some()), (obj, apart && agent));
                if apart && agent {
                    let limit = both(
                        told_limit(request, agent),
                        [true, true, true, true, false, false],
                    );
                    let value = bits(own.audience.as_ref().unwrap());
                    assert_eq!(value[..4], limit[..4], "{op:?}");
                }
                if own.field != Field::Reference {
                    texts.push((own.field, own.body.clone()));
                }
            }
            Change::Event(own) if own.kind == EventKind::Visibility => {
                assert_eq!(own.reason, None);
            }
            Change::Event(own) => {
                assert_eq!((own.obj, own.version), (obj, version));
                reasons.insert(own.reason.map(|id| body(world, id)));
                told.push((own.kind, own.field, own.from.clone(), own.to.clone()));
            }
            _ => {}
        }
    }
    let sorted = |mut all: Vec<(Field, String)>| {
        all.sort();
        all
    };
    assert_eq!(sorted(texts), sorted(expected.texts));
    assert_eq!(told, expected.told, "{op:?}");
    let reason = changed.then_some(expected.reason);
    assert_eq!(reasons, BTreeSet::from_iter(reason), "{op:?}");
}

/// どの文書も、置き換え済みのときだけ後の文書を持ち、たどっても元に戻らない（WMH-5）。
pub fn check_successors(world: &World) {
    for own in world.objects.values() {
        let Object::Doc(own) = own else { continue };
        let replaced = own.now.state == DocState::Replaced;
        assert_eq!(own.now.replaced_by.is_some(), replaced, "{own:?}");
        let (mut at, mut steps) = (own.now.replaced_by, 0);
        while let Some(id) = at {
            assert!(id != own.id && steps < world.objects.len(), "循環: {own:?}");
            (at, steps) = (doc(world, id).now.replaced_by, steps + 1);
        }
    }
}

// ---- 場面 ----

fn add(text: &str) -> DocAdd {
    DocAdd {
        title: "題".into(),
        body: text.into(),
        ..DocAdd::default()
    }
}

fn register(world: &mut World, who: ActorId, state: DocState) -> DocId {
    let own = DocAdd {
        state: Some(state),
        ..add("本文")
    };
    DocId(world.run(&by(who), &Op::DocAdd(own)).items[0].obj.id)
}

/// 何も変えない改訂。
fn nothing(world: &World, doc: DocId) -> DocRevise {
    DocRevise {
        doc,
        expect: Some(self::doc(world, doc).now.held.rev),
        title: None,
        body: None,
        summary: None,
        projects: None,
        state: None,
        replaced_by: None,
        note: None,
        derived_from: vec![],
    }
}

fn revise(world: &World, doc: DocId, edit: impl FnOnce(&mut DocRevise)) -> Op {
    let mut own = nothing(world, doc);
    edit(&mut own);
    Op::DocRevise(own)
}

fn step(from: impl Into<Obj>, to: &str, role: LinkRole) -> LinkStep {
    LinkStep {
        from: from.into(),
        expect: None,
        to: Ref::parse(to).unwrap(),
        role,
    }
}

const PLACE: &str = "git:9f1c2d3@1111aaaa:docs/list.md";

fn link(from: impl Into<Obj>, to: &str) -> Op {
    Op::LinkAdd(step(from, to, LinkRole::ReflectedIn))
}

fn unlink(from: impl Into<Obj>, to: &str) -> Op {
    Op::LinkRemove(step(from, to, LinkRole::ReflectedIn))
}

fn kinds(outcome: &Outcome) -> Vec<EventKind> {
    let events = outcome.changes.iter().filter_map(|change| match change {
        Change::Event(own) => Some(own.kind),
        _ => None,
    });
    events.collect()
}

fn close(world: &mut World, obj: impl Into<Obj>, name: &str) {
    let own = world.objects.get_mut(&obj.into()).unwrap();
    own.audience_mut().unwrap().ai = deny(name);
}

fn reads(who: ActorId, name: &str) -> Request {
    let mut request = by(who);
    request.given.reader_arg = Some(Reader::Ai(provider(name)));
    request
}

/// 例の `doc-add.ok`、`doc-revise.ok`、`doc-revise.title`、`link-add.ok`、`link-remove.ok` の返す形。
#[test]
fn answers_look_like_the_examples() {
    let (mut world, [user, _, lead, ..]) = team_of_five();
    let row = |outcome: &Outcome| {
        let [own] = outcome.items[..] else {
            panic!("{outcome:?}")
        };
        assert_eq!(outcome.warnings, []);
        let version = own.version.map(Ver::number);
        (own.obj.kind, own.state.name(), version, own.rev.0, own.made)
    };
    world.run(&by(user), &Op::ProjectAdd(add_project()));
    let project = world.projects[0];
    let own = DocAdd {
        state: Some(DocState::Draft),
        projects: vec![project],
        ..add("# 見出し\n\n二つの案。\n")
    };
    let outcome = world.run(&by(lead), &Op::DocAdd(own));
    assert_eq!(row(&outcome), (Kind::Doc, "draft", Some(1), 1, true));
    let id = DocId(outcome.items[0].obj.id);
    // 例の知らせは、`a_new_version_tells_who_cites_the_old_one` で確かめる
    let op = revise(&world, id, |own| {
        own.body = Some("短くした".into());
        own.note = Some("説明を短くした".into());
    });
    let outcome = world.run(&by(lead), &op);
    assert_eq!(row(&outcome), (Kind::Doc, "draft", Some(2), 2, false));
    // 例の `doc-revise.title`：題とProjectだけなら、版は増えない
    let op = revise(&world, id, |own| {
        own.title = Some("直した題".into());
        own.projects = Some(vec![]);
    });
    let outcome = world.run(&by(lead), &op);
    assert_eq!(row(&outcome), (Kind::Doc, "draft", Some(2), 3, false));
    assert_eq!(kinds(&outcome), [EventKind::Edited, EventKind::Link]);

    let asked = questions::asked(&mut world, lead, questions::decide_by(user));
    let mut resolved = question(&world, asked);
    resolved.now.state = QuestionState::Resolved;
    world
        .objects
        .insert(asked.into(), Object::Question(resolved));
    for (op, rev) in [(link(asked, PLACE), 2), (unlink(asked, PLACE), 3)] {
        let outcome = world.run(&by(lead), &op);
        let expected = (Kind::Question, "resolved", Some(1), rev, false);
        assert_eq!(row(&outcome), expected);
        assert_eq!(kinds(&outcome), [EventKind::Link]);
    }
}

#[test]
fn what_a_document_needs() {
    let (mut world, [user, ..]) = team_of_five();
    let [id, other] = [0; 2].map(|_| register(&mut world, user, DocState::Current));
    let blank = |edit: &dyn Fn(&mut DocAdd)| {
        let mut own = add("本文");
        edit(&mut own);
        Op::DocAdd(own)
    };
    for (op, reason) in [
        (
            blank(&|own| own.title = " ".into()),
            Reason::Missing(Input::Title),
        ),
        (
            blank(&|own| own.body = " ".into()),
            Reason::Missing(Input::Body),
        ),
        // 後の文書を示せないので、置き換え済みでは足せない
        (
            blank(&|own| own.state = Some(DocState::Replaced)),
            Reason::Unfit(Input::State),
        ),
        // WMH-11：読んだときの更新番号が、必ず要る
        (
            revise(&world, id, |own| own.expect = None),
            Reason::Missing(Input::Expect),
        ),
        (
            revise(&world, id, |own| own.expect = Some(Rev(9))),
            Reason::Changed { now: Rev(1) },
        ),
        (
            revise(&world, id, |own| own.body = Some(" ".into())),
            Reason::Missing(Input::Body),
        ),
        (
            revise(&world, id, |own| own.title = Some(" ".into())),
            Reason::Missing(Input::Title),
        ),
        (
            revise(&world, id, |own| own.state = Some(DocState::Replaced)),
            Reason::Missing(Input::ReplacedBy),
        ),
        (
            revise(&world, id, |own| {
                (own.state, own.replaced_by) = (Some(DocState::Current), Some(other));
            }),
            Reason::Unfit(Input::ReplacedBy),
        ),
    ] {
        assert_eq!(why(world.decide(&by(user), &op)).0, reason, "{op:?}");
    }
    // 状態を省けば、検討中
    let outcome = world.run(&by(user), &Op::DocAdd(add("本文")));
    assert_eq!(outcome.items[0].state, State::Doc(DocState::Draft));
}

/// WMH-13、4章：版が増えるのは、本文が変わったときだけ。前の版は、そのまま残る。
#[test]
fn wmh_13_only_a_new_body_makes_a_version() {
    let (mut world, [user, ..]) = team_of_five();
    let id = register(&mut world, user, DocState::Draft);
    let first = world.doc_versions.clone();
    type Edit = fn(&mut DocRevise);
    let steps: [(Edit, u64, u64, &[EventKind]); 6] = [
        (|_| (), 1, 1, &[]),
        (|own| own.body = Some("本文".into()), 1, 1, &[]),
        (
            |own| own.summary = Some("要点".into()),
            1,
            2,
            &[EventKind::Edited],
        ),
        (
            |own| own.state = Some(DocState::Current),
            1,
            3,
            &[EventKind::State],
        ),
        (
            |own| own.body = Some("直した本文".into()),
            2,
            4,
            &[EventKind::Version],
        ),
        (
            |own| {
                own.body = Some("本文".into());
                own.summary = Some(" ".into());
                own.state = Some(DocState::Rejected);
            },
            3,
            5,
            &[EventKind::Edited, EventKind::Version, EventKind::State],
        ),
    ];
    for (edit, version, rev, expected) in steps {
        let op = revise(&world, id, |own| {
            edit(own);
            own.note = Some("注記".into());
        });
        let outcome = world.run(&by(user), &op);
        let now = doc(&world, id).now;
        let number = now.version.now.unwrap().number();
        assert_eq!((number, now.held.rev), (version, Rev(rev)), "{op:?}");
        assert_eq!(kinds(&outcome), expected);
        // 注記は、版を足せば版に、足さなければ履歴に残る。何も変えなければ、残さない
        let added = expected.contains(&EventKind::Version);
        let told = outcome.changes.iter().filter_map(|change| match change {
            Change::Event(own) => Some(own.reason.is_some()),
            _ => None,
        });
        assert!(told.into_iter().all(|has| has != added));
        let note = world.doc_versions[&(id, now.version.now.unwrap())].1;
        assert_eq!(note.is_some(), number > 1);
    }
    assert!(first.iter().all(|(at, row)| world.doc_versions[at] == *row));
    assert_eq!(doc(&world, id).now.summary, None);
}

/// 4章、WMH-17、26：題、要点、Projectだけを直しても、版は増えない。結んだProjectの値には合わせ、外しても緩めない。
/// 読めないProjectは、結ぶことも、外すこともできない。
#[test]
fn the_title_and_the_projects_are_not_a_version() {
    let (mut world, [user, ..]) = team_of_five();
    for _ in 0..2 {
        world.run(&by(user), &Op::ProjectAdd(add_project()));
    }
    let [one, other] = [0, 1].map(|at| world.projects[at]);
    let id = register(&mut world, user, DocState::Current);
    let versions = world.doc_versions.clone();
    let all = |own: &mut DocRevise, projects: &[ProjectId]| {
        own.title = Some("直した題".into());
        own.summary = Some("要点".into());
        own.projects = Some(projects.into());
    };
    let op = revise(&world, id, |own| all(own, &[one, one]));
    let outcome = world.run(&by(user), &op);
    assert_eq!(
        kinds(&outcome),
        [EventKind::Edited, EventKind::Edited, EventKind::Link]
    );
    // 同じ内容なら、何も変わらない
    let op = revise(&world, id, |own| all(own, &[one]));
    assert_eq!(world.run(&by(user), &op).changes, []);

    close(&mut world, other, "codex");
    let op = revise(&world, id, |own| own.projects = Some(vec![other]));
    let got = why(world.decide(&reads(user, "codex"), &op));
    assert_eq!(got, (Reason::Withheld, vec![other.into()]));
    let outcome = world.run(&reads(user, "claude"), &op);
    assert_eq!(kinds(&outcome)[..2], [EventKind::Link; 2]);
    assert_eq!(world.projects(id.into()), Ok(vec![other]));
    let value = |world: &World| doc(world, id).now.held.audience.ai;
    assert_eq!(value(&world), deny("codex"));
    // 文書だけを送れるようにしても、読めないProjectは外せない
    let mut opened = world.clone();
    let own = opened.objects.get_mut(&id.into()).unwrap();
    own.audience_mut().unwrap().ai = open();
    let op = revise(&world, id, |own| own.projects = Some(vec![]));
    let got = why(opened.decide(&reads(user, "codex"), &op));
    assert_eq!(got, (Reason::Withheld, vec![other.into()]));
    world.run(&reads(user, "claude"), &op);
    assert_eq!(world.projects(id.into()), Ok(vec![]));
    assert_eq!(value(&world), deny("codex"));
    assert_eq!(world.doc_versions, versions);
}

/// 10章：置き換えは、状態と後の文書を分けて残す。やめると、後の文書もなくなる。
#[test]
fn a_replaced_document_names_the_next_one() {
    let (mut world, [user, ..]) = team_of_five();
    let [id, next, last] = [0; 3].map(|_| register(&mut world, user, DocState::Current));
    let obj = |id: DocId| Some(Value::Obj(id.into()));
    let was = |own| state(own);
    let (current, replaced) = (DocState::Current, DocState::Replaced);
    for (given, to, expected) in [
        // 状態を省いても、後の文書を渡せば置き換える
        (
            (None, Some(next)),
            (replaced, Some(next)),
            vec![
                (EventKind::Replaced, was(current), was(replaced)),
                (EventKind::Replaced, None, obj(next)),
            ],
        ),
        ((Some(replaced), None), (replaced, Some(next)), vec![]),
        ((None, None), (replaced, Some(next)), vec![]),
        (
            (Some(replaced), Some(last)),
            (replaced, Some(last)),
            vec![(EventKind::Replaced, obj(next), obj(last))],
        ),
        (
            (Some(current), None),
            (current, None),
            vec![
                (EventKind::State, was(replaced), was(current)),
                (EventKind::Replaced, obj(last), None),
            ],
        ),
    ] {
        let op = revise(&world, id, |own| (own.state, own.replaced_by) = given);
        let before = [next, last].map(|id| doc(&world, id));
        let outcome = world.run(&by(user), &op);
        let now = doc(&world, id).now;
        assert_eq!((now.state, now.replaced_by), to);
        let told = outcome.changes.iter().filter_map(|change| match change {
            Change::Event(own) => Some((own.kind, own.from.clone(), own.to.clone())),
            _ => None,
        });
        assert_eq!(told.collect::<Vec<_>>(), expected);
        // 後の文書は変わらない
        assert_eq!([next, last].map(|id| doc(&world, id)), before);
    }
}

/// 3章：新しい版を足すと、前の版を挙げている、まだ生きている相手を知らせる。終わったものと、挙げ直したものは知らせない。
#[test]
fn a_new_version_tells_who_cites_the_old_one() {
    let (mut world, [user, ..]) = team_of_five();
    let id = register(&mut world, user, DocState::Current);
    let cited = Ref::Wmh(id.into(), Ver::new(1), None);
    let with_input = |inputs: Vec<Ref>| TaskFields {
        inputs: Some(inputs),
        ..TaskFields::default()
    };
    let add = |world: &mut World| {
        let add = TaskAdd {
            title: "題".into(),
            fields: with_input(vec![cited.clone()]),
            ..TaskAdd::default()
        };
        TaskId(world.run(&by(user), &Op::TaskAdd(add)).items[0].obj.id)
    };
    let [draft, ended, dropped] = [0; 3].map(|_| add(&mut world));
    let own = world.objects.get_mut(&ended.into()).unwrap();
    let Object::Task(own) = own else { panic!() };
    own.now.state = TaskState::Cancelled;
    let edit = TaskEdit {
        fields: with_input(vec![]),
        ..edit(dropped)
    };
    world.run(&by(user), &Op::TaskEdit(edit));
    let ask = |world: &mut World| {
        let own = QuestionDraft {
            targets: vec![cited.clone()],
            ..questions::decide_by(user)
        };
        questions::asked(world, user, own)
    };
    let states = [
        QuestionState::Open,
        QuestionState::Deferred,
        QuestionState::Resolved,
        QuestionState::Withdrawn,
    ];
    let asked = states.map(|state| {
        let id = ask(&mut world);
        let mut own = question(&world, id);
        own.now.state = state;
        world.objects.insert(id.into(), Object::Question(own));
        id
    });
    let results = [Assessed::Met, Assessed::Unmet, Assessed::Met, Assessed::Met];
    let goals = results.map(|result| {
        let goal = goals::active(&mut world, user);
        let assess = achieve::assess(&world, goal, result, vec![cited.clone()]);
        world.run(&by(user), &Op::GoalAssess(assess));
        goal
    });
    // 評価し直したものと、達成したもの
    let again = achieve::assess(&world, goals[2], Assessed::Unknown, vec![]);
    world.run(&by(user), &Op::GoalAssess(again));
    let mut own = goals::goal(&world, goals[3]);
    own.now.state = GoalState::Achieved;
    world.objects.insert(goals[3].into(), Object::Goal(own));
    // 結んだだけの相手と、元にした相手は、含まない
    let to = Obj::from(id).to_string() + "@1";
    let other = register(&mut world, user, DocState::Current);
    world.run(&by(user), &link(other, &to));
    world.put_ref(other.into(), Role::DerivedFrom, id.into());

    let one = Ver::new(1);
    let mut expected = vec![(goals[0].into(), one)];
    expected.extend([(asked[0].into(), one), (asked[1].into(), one)]);
    expected.push((Obj::from(draft), None));
    let told = |world: &mut World, request: &Request, text: &str| {
        let op = revise(world, id, |own| own.body = Some(text.into()));
        let outcome = world.run(request, &op);
        let all = outcome.warnings.iter().map(|own| {
            assert_eq!(own.code, WarningCode::UsedBy);
            own.obj.unwrap()
        });
        all.collect::<Vec<_>>()
    };
    let same = revise(&world, id, |own| {
        own.body = Some("本文".into());
        own.summary = Some("要点".into());
    });
    assert_eq!(world.run(&by(user), &same).warnings, []);
    assert_eq!(told(&mut world, &by(user), "二"), expected);
    // さらに後の版でも、前の版を挙げたままなら知らせる。送れない相手は示さない
    close(&mut world, asked[0], "codex");
    expected.remove(1);
    assert_eq!(told(&mut world, &reads(user, "codex"), "三"), expected);
}

/// WMH-5：後の文書をたどって、元に戻る置き換えと、自分での置き換えは断る。
#[test]
fn wmh_5_a_replacement_never_comes_back() {
    let (mut world, [user, ..]) = team_of_five();
    let [a, b, c] = [0; 3].map(|_| register(&mut world, user, DocState::Current));
    let by_next = |world: &World, id, next| revise(world, id, |own| own.replaced_by = Some(next));
    for (id, next) in [(a, b), (b, c)] {
        let op = by_next(&world, id, next);
        world.run(&by(user), &op);
    }
    for (id, next) in [(a, a), (b, a), (c, a), (c, b)] {
        let op = by_next(&world, id, next);
        let got = refused(world.decide(&by(user), &op));
        assert_eq!((got.reason, got.rule()), (Reason::Cycle, Some(5)));
        assert_eq!(got.refs, [(next.into(), None)]);
    }
    let op = by_next(&world, a, c);
    assert!(world.decide(&by(user), &op).is_ok());
    // 途中の文書を送れなければ、循環することも示さない（WMH-17）
    close(&mut world, b, "codex");
    for (next, expected) in [(a, (Reason::HiddenBlocks, c)), (c, (Reason::Cycle, c))] {
        let op = by_next(&world, c, next);
        let got = refused(world.decide(&reads(user, "codex"), &op));
        assert_eq!(
            (got.reason, got.refs),
            (expected.0, vec![(expected.1.into(), None)])
        );
    }
}

/// WMH-8、23：足すのは、判断できる人なら誰でも。直すのは、文書の `manage`。
#[test]
fn wmh_8_23_who_writes_a_document() {
    let (mut world, [user, other, lead, worker, automation]) = team_of_five();
    for who in [user, other, lead, worker] {
        assert!(world.decide(&by(who), &Op::DocAdd(add("本文"))).is_ok());
    }
    let id = register(&mut world, lead, DocState::Draft);
    let give = rights::give(Node::Doc(id), Power::Right(Right::Manage), worker);
    world.run(&by(lead), &Op::GrantGive(give));
    let op = revise(&world, id, |own| own.body = Some("直した".into()));
    for who in [lead, worker] {
        assert!(world.decide(&by(who), &op).is_ok());
    }
    for who in [user, other] {
        let got = why(world.decide(&by(who), &op));
        let no = no_right(Kind::Doc, &[Right::Manage]);
        assert_eq!(got, (no, vec![id.into()]));
    }
    let own = link(id, PLACE);
    for op in [Op::DocAdd(add("本文")), op, own] {
        let got = why(world.decide(&by(automation), &op));
        assert_eq!(got.0, Reason::AutomationCannotDecide);
    }
}

/// WMH-25：代理で足した文書の決定権者は、記録した人。確かめを待つ記録が、一つずつ付く。
#[test]
fn wmh_25_a_proxied_document_is_noted() {
    let (mut world, [user, _, lead, ..]) = team_of_five();
    let outcome = world.run(&proxy(lead, user), &Op::DocAdd(add("本文")));
    let id = DocId(outcome.items[0].obj.id);
    let version = Ver::new(1);
    let noted = |decision| vec![(Obj::from(id), version, decision, None)];
    assert_eq!(questions::proxies(&outcome), noted(Decision::Register));
    let held = doc(&world, id).now.held;
    assert_eq!((held.requester, held.owner), (Some(lead), lead));
    let id = register(&mut world, user, DocState::Current);
    let noted = |decision| vec![(Obj::from(id), version, decision, None)];
    for op in [
        revise(&world, id, |own| own.state = Some(DocState::Rejected)),
        link(id, PLACE),
        unlink(id, PLACE),
    ] {
        let outcome = world.run(&proxy(lead, user), &op);
        assert_eq!(
            questions::proxies(&outcome),
            noted(Decision::Edit),
            "{op:?}"
        );
    }
}

/// WMH-17：送れない文書は直せず、送れない文書を後の文書にも、結ぶ相手にもできない。
#[test]
fn wmh_17_what_a_document_names_is_read_first() {
    let (mut world, [user, _, lead, ..]) = team_of_five();
    let [id, hidden] = [0; 2].map(|_| register(&mut world, lead, DocState::Current));
    close(&mut world, hidden, "codex");
    let to = Obj::from(hidden).to_string() + "@1";
    let refs = |obj: DocId| vec![Obj::from(obj)];
    for (op, about) in [
        (
            revise(&world, hidden, |own| own.expect = Some(Rev(9))),
            refs(hidden),
        ),
        (
            revise(&world, id, |own| own.replaced_by = Some(hidden)),
            refs(hidden),
        ),
        (link(hidden, PLACE), refs(hidden)),
        (link(id, &to), refs(hidden)),
        (unlink(id, &to), refs(hidden)),
    ] {
        // 権利のない人にも、先に、送れないことだけを返す
        for who in [lead, user] {
            let got = why(world.decide(&reads(who, "codex"), &op));
            assert_eq!(got, (Reason::Withheld, about.clone()), "{op:?}");
        }
    }
    let nobody = DocId(Ulid::from_bits(5));
    let next = revise(&world, id, |own| own.replaced_by = Some(nobody));
    let missing = [next, link(id, &(Obj::from(hidden).to_string() + "@9"))];
    for (op, about) in missing.into_iter().zip([nobody, hidden]) {
        let got = why(world.decide(&reads(lead, "claude"), &op));
        assert_eq!(got, (Reason::NotFound, refs(about)));
    }
}

/// WMH-26、33：足した文書は、Project、元、会話の値より緩くない。直すときは、本文か要点を書けば会話の値に合わせ、
/// 状態だけなら変わらない。注記は、自分の値だけを持つ。
#[test]
fn wmh_26_33_a_document_is_as_closed_as_what_it_came_from() {
    let (mut world, [user, _, _, worker, _]) = team_of_five();
    let all = |names: &[&str]| {
        let all = names.iter().map(|name| (provider(name), Permission::Deny));
        Ai::new(Permission::Allow, all.collect())
    };
    let source = register(&mut world, user, DocState::Current);
    close(&mut world, source, "a");
    world.run(&by(user), &Op::ProjectAdd(add_project()));
    let project = world.projects[0];
    close(&mut world, project, "b");
    let mut request = reads(worker, "claude");
    request.conversation = Conversation::Value(deny("c"));
    let origin = Origin {
        to: Ref::Wmh(source.into(), None, None),
        audience: None,
    };
    let own = DocAdd {
        projects: vec![project],
        ai: Some(deny("d")),
        derived_from: vec![origin.clone()],
        ..add("本文")
    };
    let outcome = world.run(&request, &Op::DocAdd(own));
    let id = DocId(outcome.items[0].obj.id);
    let value = |world: &World, id| doc(world, id).now.held.audience.ai;
    assert_eq!(value(&world, id), all(&["a", "b", "c", "d"]));

    let id = register(&mut world, worker, DocState::Current);
    // 元にした文書にも伝わる
    let user_of_it = register(&mut world, worker, DocState::Current);
    world.put_ref(user_of_it.into(), Role::DerivedFrom, id.into());
    type Edit = fn(&mut DocRevise);
    let steps: [(Edit, bool); 5] = [
        (|own| own.title = Some("直した題".into()), true),
        (|own| own.state = Some(DocState::Rejected), false),
        (|own| own.summary = Some(" ".into()), false),
        (|own| own.summary = Some("要点".into()), true),
        (|own| own.body = Some("直した".into()), true),
    ];
    for (edit, closes) in steps {
        let mut world = world.clone();
        let op = revise(&world, id, |own| {
            edit(own);
            own.note = Some("注記".into());
        });
        let outcome = world.run(&request, &op);
        let expected = if closes { deny("c") } else { open() };
        for id in [id, user_of_it] {
            assert_eq!(value(&world, id), expected, "{op:?}");
        }
        let notes = outcome.changes.iter().filter_map(|change| match change {
            Change::Text(own) if [Field::Note, Field::Reason].contains(&own.field) => {
                Some(own.audience.clone().unwrap().ai)
            }
            _ => None,
        });
        assert!(notes.into_iter().all(|own| own == deny("c")));
    }
    let op = revise(&world, id, |own| own.derived_from = vec![origin]);
    world.run(&reads(worker, "claude"), &op);
    assert_eq!(value(&world, id), deny("a"));
    // 結んだだけなら、相手の値は引き継がない
    let free = register(&mut world, worker, DocState::Current);
    let to = Obj::from(source).to_string() + "@1";
    world.run(&request, &link(free, &to));
    assert_eq!(value(&world, free), open());
}

/// 5章の表：対象ごとの、結べる人と外せる人。
#[test]
fn wmh_8_who_links() {
    let mut world = World::with_nodes();
    let [admin, other, lead, automation, worker] = [0, 1, 2, 3, 4].map(|at| world.actors[at]);
    let everyone = [admin, other, lead, automation, worker];
    let goal = world.put_goal(lead, &[]);
    let task = world.put_task(lead, None, &[]);
    let id = register(&mut world, lead, DocState::Current);
    // 決める問いは worker から other へ。確かめる問いは worker が確定する
    let decide = questions::asked(&mut world, worker, questions::decide_by(other));
    let fact = QuestionDraft {
        kind: QuestionKind::Fact,
        ..questions::decide_by(other)
    };
    let fact = questions::asked(&mut world, worker, fact);
    // 担当は worker、決定権者は lead。実行と記録は other の分も
    let done = world.put_fixed_task(lead, Some(worker), TaskState::InProgress);
    let (_, report, artifact) = world.put_report(done, other, &[]);
    let alone = world.put_artifact(other, &[], None);
    let project = world.projects[0];
    let cases: [(Obj, &[ActorId]); 9] = [
        (goal.into(), &[lead]),
        (task.into(), &[lead]),
        (id.into(), &[lead]),
        (decide.into(), &[worker, other]),
        (fact.into(), &[worker]),
        (report.into(), &[lead, worker, other]),
        (artifact.into(), &[lead, worker, other]),
        (alone.into(), &[other]),
        (project.into(), &[admin]),
    ];
    for (from, allowed) in cases {
        let mut tied = world.clone();
        tied.run(&by(allowed[0]), &link(from, PLACE));
        for who in everyone {
            for (world, op) in [
                (&mut world, link(from, PLACE)),
                (&mut tied, unlink(from, PLACE)),
            ] {
                let got = world.decide(&by(who), &op);
                match allowed.contains(&who) {
                    true => assert!(got.is_ok(), "{from} {got:?}"),
                    false if who == automation => {
                        assert_eq!(why(got).0, Reason::AutomationCannotDecide);
                    }
                    false => {
                        let rights: &[Right] = match from.kind {
                            Kind::Goal | Kind::Task | Kind::Doc => &[Right::Manage],
                            _ => &[],
                        };
                        let expected = (no_right(from.kind, rights), vec![from]);
                        assert_eq!(why(got), expected, "{from}");
                    }
                }
            }
        }
    }
    // `manage` か、宛先の `answer` を任された相手も結べる。`plan` では結べない
    let node = Node::Task(task);
    for (right, stands) in [(Right::Manage, true), (Right::Plan, false)] {
        let mut world = world.clone();
        let give = rights::give(node, Power::Right(right), worker);
        world.run(&by(lead), &Op::GrantGive(give));
        let got = world.decide(&by(worker), &link(task, PLACE));
        assert_eq!(got.is_ok(), stands);
    }
    let give = rights::give(node, Power::Right(Right::Answer), lead);
    world.run(&by(other), &Op::GrantGive(give));
    for (person_only, stands) in [(false, true), (true, false)] {
        let draft = QuestionDraft {
            links: vec![node],
            person_only,
            ..questions::decide_by(other)
        };
        let asked = questions::asked(&mut world, worker, draft);
        // 「本人が答える」問いを確定できるのは、宛先だけ
        assert_eq!(world.decide(&by(lead), &link(asked, PLACE)).is_ok(), stands);
        assert!(world.decide(&by(other), &link(asked, PLACE)).is_ok());
    }
}

/// 終わった対象にも結べる。版は増えない。
#[test]
fn a_finished_object_can_be_linked() {
    let (mut world, [user, _, _, worker, _]) = team_of_five();
    let states = [TaskState::Done, TaskState::Cancelled];
    let mut all: Vec<Obj> = Vec::new();
    for state in states {
        all.push(world.put_fixed_task(user, Some(worker), state).into());
    }
    for state in [QuestionState::Resolved, QuestionState::Withdrawn] {
        let id = questions::asked(&mut world, user, questions::decide_by(user));
        let mut own = question(&world, id);
        own.now.state = state;
        world.objects.insert(id.into(), Object::Question(own));
        all.push(id.into());
    }
    for state in [GoalState::Achieved, GoalState::Abandoned] {
        let id = goals::active(&mut world, user);
        let mut own = goals::goal(&world, id);
        own.now.state = state;
        world.objects.insert(id.into(), Object::Goal(own));
        all.push(id.into());
    }
    let next = register(&mut world, user, DocState::Current);
    let gone = register(&mut world, user, DocState::Current);
    let op = revise(&world, gone, |own| own.replaced_by = Some(next));
    world.run(&by(user), &op);
    all.push(gone.into());
    for from in all {
        let before = world.objects[&from].clone();
        let version = flow::version_of(&before);
        for (op, rev) in [(link(from, PLACE), 1), (unlink(from, PLACE), 2)] {
            let outcome = world.run(&by(user), &op);
            let [own] = outcome.items[..] else { panic!() };
            assert_eq!((own.version, own.rev.0), (version, before.rev().0 + rev));
        }
        let mut now = world.objects[&from].clone();
        *now.rev_mut() = before.rev();
        assert_eq!(now, before);
    }
}

/// 結び付きの形。反映した場所には、版まで決まる参照が要る。同じものは二つ結べず、ないものは外せない。
#[test]
fn what_a_link_needs() {
    let (mut world, [user, ..]) = team_of_five();
    let id = register(&mut world, user, DocState::Current);
    let own = Obj::from(id).to_string();
    let thread = "acz:thread/01QAP30VM0P3WHJWZ8S2GTZJ0Y";
    let (reflected, related) = (LinkRole::ReflectedIn, LinkRole::Related);
    for (to, role, stands) in [
        (PLACE, reflected, true),
        ("git:9f1c2d3", reflected, false),
        ("git:9f1c2d3", related, true),
        (thread, reflected, false),
        (thread, related, true),
        ("wp:task/1", reflected, true),
        ("wmh:bad", reflected, false),
        ("wmh:bad", related, false),
        (&own, reflected, false),
        (&own, related, true),
        (&(own.clone() + "@1"), reflected, true),
    ] {
        let got = world.decide(&by(user), &Op::LinkAdd(step(id, to, role)));
        match stands {
            true => assert!(got.is_ok(), "{to} {got:?}"),
            false => assert_eq!(why(got).0, Reason::Unfit(Input::To), "{to}"),
        }
    }
    let run = RunId(Ulid::from_bits(5));
    for from in [Obj::from(user), run.into()] {
        let got = world.decide(&by(user), &link(from, PLACE));
        assert_eq!(why(got).0, Reason::Unfit(Input::Target));
    }
    world.run(&by(user), &link(id, PLACE));
    let got = world.decide(&by(user), &link(id, PLACE));
    assert_eq!(why(got).0, Reason::AlreadyTied);
    // 結び方か、箇所が違えば、別の結び付き
    let part = PLACE.to_string() + "#line=3-5";
    for op in [
        Op::LinkRemove(step(id, PLACE, related)),
        unlink(id, &part),
        unlink(id, "git:9f1c2d3@2222bbbb:docs/list.md"),
    ] {
        assert_eq!(why(world.decide(&by(user), &op)).0, Reason::NotTied);
    }
    for op in [Op::LinkAdd(step(id, PLACE, related)), link(id, &part)] {
        world.run(&by(user), &op);
    }
    world.run(&by(user), &unlink(id, PLACE));
    let left = |role| world.related(id.into(), role).unwrap().len();
    assert_eq!([left(Role::ReflectedIn), left(Role::Related)], [1, 1]);
    // 外した後は、また結べる
    assert!(world.decide(&by(user), &link(id, PLACE)).is_ok());
    let late = LinkStep {
        expect: Some(Rev(1)),
        ..step(id, PLACE, reflected)
    };
    let got = why(world.decide(&by(user), &Op::LinkAdd(late)));
    assert_eq!(got.0, Reason::Changed { now: Rev(5) });
}

/// WMH-17：送れない結び付きと同じかどうかは、答えに出さない。結ぶのは通し、外すのは断る。
#[test]
fn wmh_17_a_withheld_link_is_not_compared() {
    let (mut world, [_, _, lead, worker, _]) = team_of_five();
    let id = register(&mut world, lead, DocState::Current);
    let mut told = reads(lead, "claude");
    told.conversation = Conversation::Value(deny("codex"));
    world.run(&told, &link(id, PLACE));
    let codex = reads(lead, "codex");
    for to in [PLACE, "git:9f1c2d3@1111aaaa:docs/other.md"] {
        assert!(world.decide(&codex, &link(id, to)).is_ok());
        let got = why(world.decide(&codex, &unlink(id, to)));
        assert_eq!(got, (Reason::Withheld, vec![id.into()]));
    }
    let got = why(world.decide(&reads(lead, "claude"), &link(id, PLACE)));
    assert_eq!(got.0, Reason::AlreadyTied);
    // 同じものが二つになっても、読めるものだけを、まとめて外す
    world.run(&codex, &link(id, PLACE));
    let mut other = world.clone();
    other.run(&codex, &unlink(id, PLACE));
    assert_eq!(
        other.related(id.into(), Role::ReflectedIn).unwrap().len(),
        1
    );
    let outcome = world.run(&reads(lead, "claude"), &unlink(id, PLACE));
    assert_eq!(kinds(&outcome), [EventKind::Link; 2]);
    assert_eq!(world.related(id.into(), Role::ReflectedIn).unwrap(), []);
    let _ = worker;
}
