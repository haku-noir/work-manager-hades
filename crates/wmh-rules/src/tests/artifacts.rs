//! 成果物の登録、版、取り込みの試験。別の判定は、前の世界と入力から、あるはずの行を作って比べる。

use std::{array, collections::BTreeSet, string::ToString, vec};

use super::{
    examples::refused,
    flow::sends,
    goals::active,
    tasks::*,
    visibility::{Bits, bits, check_values, from_origin, from_source, open},
    *,
};

pub fn artifact(world: &World, id: ArtifactId) -> Artifact {
    match &world.objects[&id.into()] {
        Object::Artifact(own) => own.clone(),
        other => panic!("{other:?}"),
    }
}

// ---- 別の判定 ----

fn both(a: Bits, b: Bits) -> Bits {
    array::from_fn(|at| a[at] && b[at])
}

fn row_of(world: &World, id: ArtifactId, version: Ver) -> &ArtifactVersion {
    let mut all = world.artifact_versions.iter();
    all.find(|own| (own.artifact, own.version) == (id, version))
        .unwrap()
}

fn current(world: &World, id: ArtifactId) -> &ArtifactVersion {
    row_of(world, id, artifact(world, id).now.version.now.unwrap())
}

/// 場所、照合値、作った元。
type Content = (Option<String>, Option<String>, Vec<Ref>);

fn content_of(world: &World, own: &ArtifactVersion) -> Content {
    let text = |id: Option<TextId>| id.map(|id| body(world, id));
    let made_from = own.made_from.iter().map(|id| {
        let (from, role, to) = &world.refs[id];
        assert_eq!((*from, *role), (own.artifact.into(), Role::MadeFrom));
        written(world, to)
    });
    (text(own.place), text(own.digest), made_from.collect())
}

fn given(own: &ArtifactContent) -> Content {
    let text = |text: &Option<String>| text.as_deref().and_then(filled);
    let made_from = own.made_from.clone().unwrap_or_default();
    (text(&own.place), text(&own.digest), made_from)
}

/// 書かれた項目が、どれも今の版と同じか。
pub fn unchanged(world: &World, id: ArtifactId, own: &ArtifactContent) -> bool {
    let (now, new) = (content_of(world, current(world, id)), given(own));
    now.0 == new.0
        && (own.digest.is_none() || now.1 == new.1)
        && (own.made_from.is_none() || now.2 == new.2)
}

/// 登録や版の内容として、通るはずか。
fn acceptable(world: &World, reader: &Reader, own: &ArtifactContent, needs_place: bool) -> bool {
    let place = own.place.as_deref().map(|text| filled(text).is_some());
    place.unwrap_or(!needs_place)
        && own.made_from.iter().flatten().all(|to| match to {
            Ref::Wmh(obj, at, _) => {
                ![Kind::Actor, Kind::Run].contains(&obj.kind)
                    && shown(world, *obj, reader)
                    && at.is_none_or(|at| world.versions.contains(&(*obj, at)))
            }
            Ref::Unknown(text) => !text.starts_with("wmh:"),
            _ => true,
        })
}

/// 同じ操作で版を足す成果物を、版なしで元に挙げているか。
fn vague(own: &ArtifactContent, revised: &[ArtifactId]) -> bool {
    let named = revised.iter().map(|id| Ref::Wmh((*id).into(), None, None));
    let bare = |to: &Ref| match to {
        Ref::Wmh(obj, None, _) => Ref::Wmh(*obj, None, None),
        other => other.clone(),
    };
    let all: Vec<Ref> = own.made_from.iter().flatten().map(bare).collect();
    named.into_iter().any(|to| all.contains(&to))
}

/// 今の版の文章を、すべて読む相手に送れるか。
fn legible(world: &World, reader: &Reader, id: ArtifactId) -> bool {
    let own = current(world, id);
    let words = own
        .made_from
        .iter()
        .flat_map(|id| words_in(&world.refs[id].2));
    let mut all = words.chain(own.place).chain(own.digest);
    all.all(|id| {
        let value = world.texts[&id].audience.as_ref();
        value.is_none_or(|own| sends(own, reader))
    })
}

/// 報告に挙げる成果物が、通るはずか。
pub fn reported_well(world: &World, reader: &Reader, all: &[ReportedArtifact]) -> bool {
    let mut revised = Vec::new();
    let named = all.iter().filter_map(|own| match own {
        ReportedArtifact::Version { artifact, .. } => Some(*artifact),
        _ => None,
    });
    let named: Vec<ArtifactId> = named.collect();
    let clear = all.iter().all(|own| match own {
        ReportedArtifact::Listed(..) => true,
        ReportedArtifact::Version { content, .. } | ReportedArtifact::New { content, .. } => {
            !vague(content, &named)
        }
    });
    clear
        && all.iter().all(|own| match own {
            ReportedArtifact::Listed(id, at) => {
                let obj = Obj::from(*id);
                shown(world, obj, reader) && world.versions.contains(&(obj, *at))
            }
            ReportedArtifact::Version { artifact, content } => {
                let first = !revised.contains(artifact);
                revised.push(*artifact);
                first
                    && shown(world, (*artifact).into(), reader)
                    && acceptable(world, reader, content, true)
                    && legible(world, reader, *artifact)
            }
            ReportedArtifact::New {
                title,
                kind,
                content,
            } => {
                filled(title).is_some()
                    && filled(kind).is_some()
                    && acceptable(world, reader, content, true)
            }
        })
}

pub fn allowed(world: &World, request: &Request, op: &Op, by: ActorId) -> bool {
    let reader = reader_of(request);
    let find = |id: ArtifactId, expect: Option<Rev>| {
        let own = shown(world, id.into(), reader).then(|| artifact(world, id));
        own.filter(|own| expect.is_none_or(|rev| rev == own.now.held.rev))
    };
    // 登録と取り込みは、判断ではなく事実なので、代理では記録できない
    request.decided_by.is_none_or(|own| own == by)
        && match op {
            Op::ArtifactAdd(own) => {
                filled(&own.title).is_some()
                    && filled(&own.kind).is_some()
                    && acceptable(world, reader, &own.content, false)
                    && own.derived_from.iter().all(|own| match own.to {
                        Ref::Wmh(obj, ..) => shown(world, obj, reader),
                        _ => own.audience.is_some(),
                    })
            }
            Op::ArtifactVersion(own) => {
                find(own.artifact, own.expect).is_some()
                    && !vague(&own.content, &[own.artifact])
                    && acceptable(world, reader, &own.content, true)
                    && legible(world, reader, own.artifact)
            }
            Op::ArtifactIntegrated(own) => find(own.artifact, own.expect).is_some_and(|item| {
                let obj = Obj::from(own.artifact);
                let rows = world.artifact_versions.iter();
                let mut runs = rows.filter(|row| row.artifact == own.artifact);
                let mut tasks = Vec::new();
                for run in runs.by_ref().filter_map(|row| row.made_by) {
                    let Object::Run(run) = &world.objects[&run.into()] else {
                        panic!()
                    };
                    tasks.push(run.task);
                }
                let stands = tasks.iter().any(|id| {
                    let on = Node::Task(*id);
                    task(world, *id).now.assignee == Some(by)
                        || holds(world, by, Right::Plan, on)
                        || holds(world, by, Right::Accept, on)
                });
                let whole = ArtifactContent {
                    made_from: Some(vec![own.integrated_as.clone()]),
                    ..ArtifactContent::default()
                };
                filled(&own.into).is_some()
                    && world.versions.contains(&(obj, own.version))
                    && acceptable(world, reader, &whole, false)
                    && (stands || (tasks.is_empty() && item.made.by == by))
            }),
            other => panic!("{other:?}"),
        }
}

type Told = (Obj, EventKind, Option<Value>, Option<Value>);

/// あるはずの成果物と、履歴、文章、知らせ。
pub struct Filed {
    pub own: Artifact,
    pub version: Ver,
    pub events: Vec<Told>,
    pub texts: Vec<(Obj, Field, String)>,
    pub warned: bool,
    /// 変わったか、作ったか。
    pub changed: bool,
    /// 前からあり、値が変わったか。
    pub turned: bool,
}

/// 会話、元、報告から決まる、値の上限。
#[derive(Clone, Copy)]
pub struct Limits<'a> {
    pub request: &'a Request,
    pub agent: bool,
    pub report: Bits,
    /// 同じ報告のほかの成果物から、伝わる値。
    pub spread: Bits,
}

impl Limits<'_> {
    fn told(&self) -> Bits {
        match &self.request.conversation {
            Conversation::Value(ai) if self.agent => bits(&Audience {
                ai: ai.clone(),
                external: External::Public,
            }),
            _ => [true; 6],
        }
    }

    fn made_from(&self, old: &World, own: &ArtifactContent) -> Bits {
        let all = own.made_from.iter().flatten();
        all.fold(self.report, |now, to| {
            both(now, from_source(old, self.request, self.agent, to))
        })
    }
}

fn availability(own: Availability) -> Option<Value> {
    Some(Value::State(State::Artifact(own)))
}

fn words(obj: Obj, own: &ArtifactContent) -> Vec<(Obj, Field, String)> {
    let (place, digest, _) = given(own);
    let place = place.map(|text| (obj, Field::Place, text));
    let digest = digest.map(|text| (obj, Field::Digest, text));
    place.into_iter().chain(digest).collect()
}

/// 足した版の行が、入力に合うか。
fn check_row(
    world: &World,
    old: &World,
    id: ArtifactId,
    own: &ArtifactContent,
    run: Option<RunId>,
) {
    let row = current(world, id);
    let known = old.artifact_versions.contains(row);
    assert!(!known, "版が足されていない");
    assert_eq!(content_of(world, row), given(own));
    let to = own.availability.unwrap_or(Availability::Available);
    assert_eq!((row.availability, row.made_by), (to, run));
}

/// 版を足すときの、伝わる分を除いた値。
pub fn direct(old: &World, id: ArtifactId, own: &ArtifactContent, limits: Limits) -> Bits {
    let before = bits(&artifact(old, id).now.held.audience);
    match unchanged(old, id, own) {
        true => before,
        false => both(both(before, limits.told()), limits.made_from(old, own)),
    }
}

/// 新しい版を足すか、状態だけを変えた後の、あるはずの成果物。
pub fn revised(
    world: &World,
    old: &World,
    id: ArtifactId,
    own: &ArtifactContent,
    run: Option<RunId>,
    limits: Limits,
) -> Filed {
    let (was, is, obj) = (artifact(old, id), artifact(world, id), Obj::from(id));
    let mut now = was.clone();
    let (mut events, mut texts) = (Vec::new(), Vec::new());
    let before = bits(&was.now.held.audience);
    let mut closed = before;
    let from = was.now.availability;
    let to = match unchanged(old, id, own) {
        true => own.availability.unwrap_or(from),
        false => {
            let version = was.now.version;
            let next = Ver::new(version.used + 1).unwrap();
            let numbers = [version.now, Some(next)].map(|own| own.map(Value::Version));
            let [first, second] = numbers;
            events.push((obj, EventKind::Version, first, second));
            now.now.version = Version {
                now: Some(next),
                used: next.number(),
            };
            texts = words(obj, own);
            check_row(world, old, id, own, run);
            closed = both(both(closed, limits.told()), limits.made_from(old, own));
            own.availability.unwrap_or(Availability::Available)
        }
    };
    if to != from {
        let kind = match to {
            Availability::Lost => EventKind::Lost,
            _ => EventKind::State,
        };
        events.push((obj, kind, availability(from), availability(to)));
        now.now.availability = to;
    }
    let warned = closed != before;
    closed = both(closed, limits.spread);
    assert_eq!(bits(&is.now.held.audience), closed);
    let turned = closed != before;
    if turned {
        let [from, to] = [&was, &is].map(|own| own.now.held.audience.clone());
        let [from, to] = [from, to].map(|own| Some(Value::Audience(own)));
        events.push((obj, EventKind::Visibility, from, to));
    }
    now.now.held.audience = is.now.held.audience.clone();
    let changed = !events.is_empty();
    now.now.held.rev.0 += u64::from(changed);
    Filed {
        version: now.now.version.now.unwrap(),
        own: now,
        events,
        texts,
        warned,
        changed,
        turned,
    }
}

/// 登録した後の、あるはずの成果物。`first` は、指定した値と内容の元を合わせた値。`held` は、依頼者と決定権者。
#[allow(clippy::too_many_arguments)]
pub fn registered(
    world: &World,
    old: &World,
    id: ArtifactId,
    (title, summary, kind): (&str, Option<&str>, &str),
    own: &ArtifactContent,
    (given, first): (Bits, Bits),
    (run, held, made): (Option<RunId>, (Option<ActorId>, ActorId), Act),
    limits: Limits,
) -> Filed {
    let (is, obj) = (artifact(world, id), Obj::from(id));
    assert!(!old.objects.contains_key(&obj));
    let closed = both(both(first, limits.told()), limits.made_from(old, own));
    assert_eq!(bits(&is.now.held.audience), closed);
    check_row(world, old, id, own, run);
    let to = own.availability.unwrap_or(Availability::Available);
    let mut texts = vec![
        (obj, Field::Title, title.to_string()),
        (obj, Field::ArtifactKind, kind.to_string()),
    ];
    let summary = summary.and_then(filled);
    texts.extend(summary.clone().map(|text| (obj, Field::Summary, text)));
    texts.extend(words(obj, own));
    assert_eq!(body(world, is.now.title), title);
    assert_eq!(body(world, is.kind), kind);
    assert_eq!(is.now.summary.map(|id| body(world, id)), summary);
    let version = Ver::new(1);
    let expected = Artifact {
        id,
        kind: is.kind,
        made,
        now: ArtifactNow {
            held: Held {
                requester: held.0,
                owner: held.1,
                rev: Rev(1),
                audience: is.now.held.audience.clone(),
            },
            title: is.now.title,
            summary: is.now.summary,
            version: Version {
                now: version,
                used: 1,
            },
            availability: to,
        },
    };
    Filed {
        own: expected,
        version: version.unwrap(),
        events: vec![(obj, EventKind::Created, None, availability(to))],
        texts,
        warned: closed != given,
        changed: true,
        turned: false,
    }
}

/// 有効な受入が、この版を挙げているか。
fn taken(world: &World, id: ArtifactId, version: Ver) -> bool {
    let mut all = world.acceptances.values();
    all.any(|(own, live)| *live && own.artifacts.contains(&(id, version)))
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
    let act = outcome.act;
    let agent = world.actor(act.by).kind == ActorKind::Agent;
    let limits = Limits {
        request,
        agent,
        report: [true; 6],
        spread: [true; 6],
    };
    let mut warned = Vec::new();
    let stricter = |obj| Warning {
        code: WarningCode::StricterApplied,
        obj: Some((obj, None)),
    };
    let mut told_version = None;
    let mut integrations = old.integrations.clone();
    let filed = match op {
        Op::ArtifactAdd(own) => {
            let id = ArtifactId(outcome.items[0].obj.id);
            let first = bits(&Audience {
                ai: own.ai.clone().unwrap_or(open()),
                external: own.external.unwrap_or(External::None),
            });
            let origins = own.derived_from.iter();
            let closed = origins.fold(first, |now, to| {
                both(now, from_origin(old, request, agent, to))
            });
            let names = (&own.title[..], own.summary.as_deref(), &own.kind[..]);
            let held = (Some(act.by), act.by);
            seen.insert("成果物を登録する".into());
            let row = (None, held, act);
            let values = (first, closed);
            registered(world, old, id, names, &own.content, values, row, limits)
        }
        Op::ArtifactVersion(own) => {
            let id = own.artifact;
            let filed = revised(world, old, id, &own.content, None, limits);
            let was = artifact(old, id).now;
            let same = unchanged(old, id, &own.content);
            for (name, happened) in [
                ("成果物の版を足す", !same),
                ("成果物の状態だけを変える", same && filed.changed),
                ("同じ内容で版を足す", same && !filed.changed),
                (
                    "足した版で状態が変わる",
                    !same && was.availability != filed.own.now.availability,
                ),
                ("成果物を厳しくする", filed.turned),
                (
                    "失われた成果物が戻る",
                    was.availability == Availability::Lost
                        && filed.own.now.availability != Availability::Lost,
                ),
            ] {
                seen.extend(happened.then(|| name.into()));
            }
            filed
        }
        Op::ArtifactIntegrated(own) => {
            let (id, obj) = (own.artifact, Obj::from(own.artifact));
            let mut now = artifact(old, id);
            now.now.held.rev.0 += 1;
            let rows = outcome.changes.iter().filter_map(|change| match change {
                Change::Add(Fixed::Integration {
                    artifact,
                    version,
                    into,
                    integrated,
                    act,
                }) => Some((*artifact, *version, *into, *integrated, *act)),
                _ => None,
            });
            let [(of, version, into, integrated, by)] = rows.collect::<Vec<_>>()[..] else {
                panic!("{outcome:?}")
            };
            assert_eq!((of, version, by), (id, own.version, act));
            assert_eq!(body(world, into), own.into);
            let (from, role, to) = &world.refs[&integrated];
            assert_eq!((*from, *role), (obj, Role::IntegratedAs));
            assert_eq!(written(world, to), own.integrated_as);
            integrations.push((id, version, into, integrated));
            told_version = Some(version);
            let maker = row_of(old, id, version).made_by.map(|run| {
                let Object::Run(run) = &old.objects[&run.into()] else {
                    panic!()
                };
                Obj::from(run.task)
            });
            let about = maker.unwrap_or(obj);
            let new = !taken(old, id, version);
            let shows = shown(old, about, reader_of(request));
            warned.extend((new && shows).then_some(Warning {
                code: WarningCode::NotAccepted,
                obj: Some((about, None)),
            }));
            for (name, happened) in [
                ("取り込みを記録する", !new),
                (
                    "受け入れていない版を取り込む",
                    new && maker.is_some() && shows,
                ),
                ("読めないTaskの版を取り込む", new && !shows),
                ("Taskのない版を取り込む", maker.is_none()),
            ] {
                seen.extend(happened.then(|| name.into()));
            }
            Filed {
                own: now,
                version,
                events: vec![(obj, EventKind::Integration, None, None)],
                texts: vec![(obj, Field::IntegrateInto, own.into.clone())],
                warned: false,
                changed: true,
                turned: false,
            }
        }
        other => panic!("{other:?}"),
    };
    let obj = Obj::from(filed.own.id);
    warned.extend(filed.warned.then(|| stricter(obj)));
    assert_eq!(others(outcome), warned, "{op:?}");
    assert_eq!(world.integrations, integrations);
    let grown = matches!(op, Op::ArtifactAdd(_))
        || filed.own.now.version != artifact(old, filed.own.id).now.version;
    let (before, added) = world
        .artifact_versions
        .split_at(old.artifact_versions.len());
    assert_eq!(
        (before, added.len()),
        (&old.artifact_versions[..], usize::from(grown))
    );

    // WMH-7：ほかの対象は、伝わった値と、そのための更新番号のほかは変わらない
    let turned = match filed.turned {
        true => vec![(obj, filed.own.now.held.audience.clone())],
        false => vec![],
    };
    check_values(world, old, &turned, false, None);
    let reader = reader_of(request);
    let mut items = vec![(obj, filed.own.now.held.rev)];
    let mut objects = old.objects.clone();
    objects.insert(obj, Object::Artifact(filed.own.clone()));
    for (other, own) in objects.iter_mut().filter(|own| *own.0 != obj) {
        let is = &world.objects[other];
        if is.audience() != own.audience() {
            *own.audience_mut().unwrap() = is.audience().unwrap().clone();
            own.rev_mut().0 += 1;
            items.extend(shown(old, *other, reader).then_some((*other, is.rev())));
        }
    }
    assert_eq!(world.objects, objects, "{op:?}");
    let returned: BTreeSet<_> = outcome.items.iter().map(|own| (own.obj, own.rev)).collect();
    assert_eq!(
        (outcome.items.len(), returned),
        (items.len(), items.into_iter().collect())
    );

    // 文章と履歴。版は、今の版か、取り込んだ版
    let mut texts = Vec::new();
    let mut happened = Vec::new();
    for change in &outcome.changes {
        match change {
            Change::Text(own) if own.field == Field::Reference => {}
            Change::Text(own) => {
                let apart = own.field == Field::IntegrateInto;
                assert_eq!(own.audience.is_some(), apart && agent);
                texts.push((own.of, own.field, own.body.clone()));
            }
            Change::Add(Fixed::Proxy(_)) => panic!("代理の記録がある"),
            Change::Event(own) if own.obj == obj => {
                let version = told_version.or(filed.own.now.version.now);
                assert_eq!((own.version, own.field, own.reason), (version, None, None));
                happened.push((own.obj, own.kind, own.from.clone(), own.to.clone()));
            }
            Change::Event(own) => assert_eq!(own.kind, EventKind::Visibility),
            _ => {}
        }
    }
    let sorted = |mut all: Vec<(Obj, Field, String)>| {
        all.sort_by_key(|own| (own.0, own.1.name(), own.2.clone()));
        all
    };
    assert_eq!(sorted(texts), sorted(filed.texts));
    assert_eq!(happened, filed.events, "{op:?}");
}

// ---- 場面 ----

/// `place` にある内容。
pub fn at(place: &str) -> ArtifactContent {
    ArtifactContent {
        place: Some(place.into()),
        ..ArtifactContent::default()
    }
}

pub fn add(content: ArtifactContent) -> ArtifactAdd {
    ArtifactAdd {
        title: "題".into(),
        summary: None,
        kind: "code".into(),
        content,
        ai: None,
        external: None,
        derived_from: vec![],
    }
}

fn register(world: &mut World, who: ActorId, content: ArtifactContent) -> ArtifactId {
    let outcome = world.run(&by(who), &Op::ArtifactAdd(add(content)));
    ArtifactId(outcome.items[0].obj.id)
}

fn version(artifact: ArtifactId, content: ArtifactContent) -> Op {
    Op::ArtifactVersion(ArtifactVersionAdd {
        artifact,
        expect: None,
        content,
    })
}

fn turned(artifact: ArtifactId, place: &str, to: Availability) -> Op {
    let content = ArtifactContent {
        availability: Some(to),
        ..at(place)
    };
    version(artifact, content)
}

fn integrate(artifact: ArtifactId, no: u64) -> Op {
    Op::ArtifactIntegrated(ArtifactIntegrated {
        artifact,
        version: Ver::new(no).unwrap(),
        expect: None,
        into: "配布用".into(),
        integrated_as: Ref::parse("git:9f1c2d3@1111aaaa").unwrap(),
    })
}

fn number(world: &World, id: ArtifactId) -> u64 {
    artifact(world, id).now.version.now.unwrap().number()
}

fn close(world: &mut World, obj: Obj, name: &str) {
    let own = world.objects.get_mut(&obj).unwrap();
    own.audience_mut().unwrap().ai = deny(name);
}

fn new_one(content: ArtifactContent) -> ReportedArtifact {
    ReportedArtifact::New {
        title: "題".into(),
        kind: "code".into(),
        content,
    }
}

/// `worker` の実行の、成功の報告。
fn told(task: TaskId, artifacts: Vec<ReportedArtifact>) -> RunReport {
    RunReport {
        artifacts,
        ..runs::told(Reported::Task(task, None), Ending::Succeeded)
    }
}

/// 例の `artifact-add`、`artifact-version`、`artifact-integrated`、`run-report.succeeded` の返す形。
#[test]
fn answers_look_like_the_examples() {
    let (mut world, [user, _, lead, worker, _]) = team_of_five();
    let row = |own: &Item| {
        let version = own.version.map(Ver::number);
        (own.obj.kind, own.state.name(), version, own.rev.0, own.made)
    };
    let rows = |outcome: &Outcome| outcome.items.iter().map(row).collect::<Vec<_>>();
    let outcome = world.run(&by(worker), &Op::ArtifactAdd(add(at("file:a.mp4"))));
    assert_eq!(
        rows(&outcome),
        [(Kind::Artifact, "available", Some(1), 1, true)]
    );
    let id = ArtifactId(outcome.items[0].obj.id);
    let next = ArtifactContent {
        made_from: Some(vec![Ref::Wmh(id.into(), Ver::new(1), None)]),
        ..at("file:b.mp4")
    };
    let outcome = world.run(&by(worker), &version(id, next));
    assert_eq!(
        rows(&outcome),
        [(Kind::Artifact, "available", Some(2), 2, false)]
    );

    let task = world.put_fixed_task(lead, Some(worker), TaskState::InProgress);
    let run = world.put_running(task, worker);
    let report = RunReport {
        on: Reported::Run(run),
        ..told(task, vec![new_one(at("git:9f1c2d3@1111aaaa:data/a.csv"))])
    };
    let outcome = world.run(&by(worker), &Op::RunReport(report));
    let expected = [
        (Kind::Run, "succeeded", None, 2, false),
        (Kind::Report, "pending", None, 1, true),
        (Kind::Artifact, "available", Some(1), 1, true),
        (Kind::Task, "in_review", Some(1), 2, false),
    ];
    assert_eq!(rows(&outcome), expected);
    let id = ArtifactId(outcome.items[2].obj.id);
    let row = current(&world, id);
    assert_eq!((row.made_by, row.act.op), (Some(run), outcome.act.op));

    // 受け入れていない版でも残し、作ったTaskを知らせる
    let outcome = world.run(&by(worker), &integrate(id, 1));
    assert_eq!(
        rows(&outcome),
        [(Kind::Artifact, "available", Some(1), 2, false)]
    );
    let warning = Warning {
        code: WarningCode::NotAccepted,
        obj: Some((task.into(), None)),
    };
    assert_eq!(outcome.warnings, [warning]);
    let accept = accept::accept(&world, task);
    world.run(&by(lead), &Op::TaskAccept(accept));
    let outcome = world.run(&by(worker), &integrate(id, 1));
    assert_eq!((outcome.warnings, outcome.items[0].rev), (vec![], Rev(3)));
    let _ = user;
}

#[test]
fn what_an_artifact_needs() {
    let (mut world, [user, _, _, worker, _]) = team_of_five();
    let id = register(&mut world, worker, at("a"));
    let task = world.put_fixed_task(user, Some(worker), TaskState::InProgress);
    world.put_running(task, worker);
    let report = |artifacts| Op::RunReport(told(task, artifacts));
    let bare = ArtifactContent::default();
    let from_it = ArtifactContent {
        made_from: Some(vec![Ref::Wmh(id.into(), None, None)]),
        ..at("b")
    };
    let blank = ArtifactAdd {
        kind: " ".into(),
        ..add(at("a"))
    };
    let untitled = ArtifactAdd {
        title: " ".into(),
        ..add(at("a"))
    };
    let revise = |place: &str| ReportedArtifact::Version {
        artifact: id,
        content: at(place),
    };
    for (op, reason) in [
        (Op::ArtifactAdd(blank), Reason::Missing(Input::Kind)),
        (Op::ArtifactAdd(untitled), Reason::Missing(Input::Title)),
        (Op::ArtifactAdd(add(at(" "))), Reason::Missing(Input::Place)),
        (version(id, bare.clone()), Reason::Missing(Input::Place)),
        (
            report(vec![new_one(bare.clone())]),
            Reason::Missing(Input::Place),
        ),
        (report(vec![revise(" ")]), Reason::Missing(Input::Place)),
        // 同じ成果物に、二つの版は足せない
        (
            report(vec![revise("b"), revise("c")]),
            Reason::Unfit(Input::Artifacts),
        ),
        // 同じ操作で版を足すものを元にするなら、どの版かが要る
        (version(id, from_it.clone()), Reason::Unfit(Input::MadeFrom)),
        (
            report(vec![revise("b"), new_one(from_it.clone())]),
            Reason::Unfit(Input::MadeFrom),
        ),
    ] {
        assert_eq!(why(world.decide(&by(worker), &op)).0, reason, "{op:?}");
    }
    let old = ArtifactContent {
        made_from: Some(vec![Ref::Wmh(id.into(), Ver::new(1), None)]),
        ..at("b")
    };
    for op in [
        version(id, old.clone()),
        report(vec![revise("b"), new_one(old)]),
        report(vec![new_one(from_it)]),
    ] {
        assert!(world.decide(&by(worker), &op).is_ok(), "{op:?}");
    }
    // 場所のない登録はできる
    assert!(
        world
            .decide(&by(worker), &Op::ArtifactAdd(add(bare)))
            .is_ok()
    );
    let Op::ArtifactIntegrated(own) = integrate(id, 1) else {
        panic!()
    };
    let nowhere = ArtifactIntegrated {
        into: " ".into(),
        ..own
    };
    let got = world.decide(&by(worker), &Op::ArtifactIntegrated(nowhere));
    assert_eq!(why(got).0, Reason::Missing(Input::Into));
}

/// WMH-13、4章：場所、照合値、元が同じなら版は増えず、状態だけが変わる。省いた項目は、違いとしない。
#[test]
fn wmh_13_only_new_content_makes_a_version() {
    use Availability::*;
    let (mut world, [user, _, _, worker, _]) = team_of_five();
    let doc = world.put_doc(user);
    let source = Ref::Wmh(doc.into(), Ver::new(1), None);
    let outside = Ref::parse("git:9f1c2d3@1111aaaa:docs/a.md#sec=a").unwrap();
    let first = ArtifactContent {
        digest: Some("sha".into()),
        made_from: Some(vec![source.clone(), outside.clone()]),
        ..at("a")
    };
    let id = register(&mut world, worker, first.clone());
    let kinds = |outcome: &Outcome| {
        let events = outcome.changes.iter().filter_map(|change| match change {
            Change::Event(own) => Some((own.kind, own.version.map(Ver::number))),
            _ => None,
        });
        events.collect::<Vec<_>>()
    };
    let state = |to| ArtifactContent {
        availability: Some(to),
        ..at("a")
    };
    for (content, version_now, rev, expected) in [
        (first.clone(), 1, 1, vec![]),
        (at("a"), 1, 1, vec![]),
        (state(Available), 1, 1, vec![]),
        (state(Lost), 1, 2, vec![(EventKind::Lost, Some(1))]),
        // 状態を省けば、失われたまま
        (first.clone(), 1, 2, vec![]),
        (state(Unverified), 1, 3, vec![(EventKind::State, Some(1))]),
        (state(Lost), 1, 4, vec![(EventKind::Lost, Some(1))]),
        // 新しい版は、省けば取得できる
        (
            at("b"),
            2,
            5,
            vec![(EventKind::Version, Some(2)), (EventKind::State, Some(2))],
        ),
        (
            ArtifactContent {
                availability: Some(Lost),
                ..at("c")
            },
            3,
            6,
            vec![(EventKind::Version, Some(3)), (EventKind::Lost, Some(3))],
        ),
        // 失われた版の次も失われていれば、状態は変わらない
        (
            ArtifactContent {
                availability: Some(Lost),
                ..at("d")
            },
            4,
            7,
            vec![(EventKind::Version, Some(4))],
        ),
    ] {
        let outcome = world.run(&by(worker), &version(id, content));
        let now = artifact(&world, id).now;
        assert_eq!((number(&world, id), now.held.rev), (version_now, Rev(rev)));
        assert_eq!(kinds(&outcome), expected);
        assert_eq!(outcome.items.len(), 1);
    }
    let lost = [1, 2, 3, 4].map(|no| world.is_lost(id.into(), Ver::new(no)).unwrap());
    assert_eq!(lost, [true, false, true, true]);

    // 一つでも違えば、新しい版になる
    let id = register(&mut world, worker, first.clone());
    let with = |edit: &dyn Fn(&mut ArtifactContent)| {
        let mut own = first.clone();
        edit(&mut own);
        own
    };
    for content in [
        with(&|own| own.place = Some("b".into())),
        with(&|own| own.digest = Some("other".into())),
        with(&|own| own.digest = Some(" ".into())),
        with(&|own| own.made_from = Some(vec![])),
        with(&|own| own.made_from = Some(vec![source.clone()])),
        with(&|own| own.made_from = Some(vec![outside.clone(), source.clone()])),
    ] {
        let mut world = world.clone();
        world.run(&by(worker), &version(id, content.clone()));
        assert_eq!(number(&world, id), 2, "{content:?}");
        // 前の版は、そのまま残る
        let old = row_of(&world, id, Ver::new(1).unwrap());
        assert_eq!(content_of(&world, old), given(&first));
    }
}

/// WMH-6：根拠にした版の実体が失われると、条件は確かめ直しになる。取得できるように戻れば、戻る。
#[test]
fn wmh_6_a_lost_version_shakes_the_ground() {
    let (mut world, [user, _, _, worker, _]) = team_of_five();
    let id = register(&mut world, worker, at("a"));
    let goal = active(&mut world, user);
    let ground = Ref::Wmh(id.into(), Ver::new(1), None);
    let assess = achieve::assess(&world, goal, Assessed::Met, vec![ground]);
    world.run(&by(user), &Op::GoalAssess(assess));
    let met = |world: &World| criteria_standing(world, goal).unwrap()[0].is_met();
    assert!(met(&world));
    world.run(&by(worker), &turned(id, "a", Availability::Lost));
    assert!(!met(&world));
    // 次の版を足しても、前の版は失われたまま
    let mut other = world.clone();
    other.run(&by(worker), &version(id, at("b")));
    assert!(!met(&other));
    world.run(&by(worker), &turned(id, "a", Availability::Available));
    assert!(met(&world));
}

/// WMH-17：今の版に、読む相手に送れない文章があれば、版を足すのを断る。元も、読めて、実際にある版だけ。
#[test]
fn wmh_17_content_is_compared_only_when_readable() {
    let (mut world, [user, _, lead, worker, _]) = team_of_five();
    let doc = world.put_doc(user);
    let mut request = by(worker);
    request.given.reader_arg = Some(Reader::Ai(provider("claude")));
    request.conversation = Conversation::Value(deny("codex"));
    let path = Ref::parse("git:9f1c2d3@1111aaaa:docs/a.md").unwrap();
    let own = ArtifactContent {
        made_from: Some(vec![path]),
        ..at("a")
    };
    let outcome = world.run(&request, &Op::ArtifactAdd(add(own)));
    let id = ArtifactId(outcome.items[0].obj.id);
    // 対象は送れても、元のパスだけが送れない
    let object = world.objects.get_mut(&id.into()).unwrap();
    object.audience_mut().unwrap().ai = open();
    let mut other = by(lead);
    other.given.reader_arg = Some(Reader::Ai(provider("codex")));
    for op in [version(id, at("a")), version(id, at("b"))] {
        let got = world.decide(&other, &op);
        assert_eq!(why(got), (Reason::Withheld, vec![id.into()]));
        assert!(world.decide(&request, &op).is_ok());
    }
    // 場所と照合値だけが送れないときも同じ
    let hashed = ArtifactContent {
        digest: Some("sha".into()),
        ..at("a")
    };
    let plain = register(&mut world, worker, hashed);
    let row = current(&world, plain).clone();
    for text in [row.place.unwrap(), row.digest.unwrap()] {
        let mut world = world.clone();
        world.texts.get_mut(&text).unwrap().audience = Some(Audience {
            ai: deny("codex"),
            external: External::None,
        });
        for (request, readable) in [(&other, false), (&request, true)] {
            let got = world.decide(request, &version(plain, at("b")));
            match readable {
                true => assert!(got.is_ok(), "{got:?}"),
                false => assert_eq!(why(got), (Reason::Withheld, vec![plain.into()])),
            }
        }
    }
    close(&mut world, doc.into(), "codex");
    let actor = Obj::from(user);
    for (to, reason, about) in [
        (
            Ref::Wmh(doc.into(), Ver::new(1), None),
            Reason::Withheld,
            vec![doc.into()],
        ),
        (
            Ref::Wmh(id.into(), Ver::new(9), None),
            Reason::NotFound,
            vec![id.into()],
        ),
        (
            Ref::Wmh(actor, None, None),
            Reason::OriginNotAllowed,
            vec![actor],
        ),
        (
            Ref::parse("wmh:bad").unwrap(),
            Reason::MalformedOrigin,
            vec![],
        ),
    ] {
        let own = ArtifactContent {
            made_from: Some(vec![to]),
            ..at("b")
        };
        let mut reader = by(worker);
        reader.given.reader_arg = Some(Reader::AnyAi);
        let mut world = world.clone();
        let object = world.objects.get_mut(&id.into()).unwrap();
        object.audience_mut().unwrap().ai = open();
        world.texts.values_mut().for_each(|text| {
            text.audience = text
                .audience
                .take()
                .filter(|_| text.field != Field::Reference);
        });
        let got = world.decide(&reader, &Op::ArtifactAdd(add(own.clone())));
        assert_eq!(why(got), (reason, about.clone()));
        // どれか分からなければ、渡された対象を示す
        let about = if about.is_empty() {
            vec![id.into()]
        } else {
            about
        };
        assert_eq!(
            why(world.decide(&reader, &version(id, own))),
            (reason, about)
        );
    }
}

/// 5章の表：登録と版は誰でも。取り込みは、作ったTaskの担当、`plan`、`accept`。Taskがなければ、登録した人。
#[test]
fn wmh_8_who_records_an_integration() {
    let (mut world, [user, other, lead, worker, automation]) = team_of_five();
    let task = world.put_fixed_task(lead, Some(worker), TaskState::InProgress);
    world.put_running(task, worker);
    let report = told(task, vec![new_one(at("a"))]);
    let outcome = world.run(&by(worker), &Op::RunReport(report));
    let made = ArtifactId(outcome.items[2].obj.id);
    let own = register(&mut world, automation, at("a"));
    let on = Node::Task(task);
    let no_way = || no_right(Kind::Task, &[Right::Plan, Right::Accept]);
    for (id, allowed) in [(made, vec![lead, worker]), (own, vec![automation])] {
        for who in [user, other, lead, worker, automation] {
            assert!(world.decide(&by(who), &version(id, at("b"))).is_ok());
            let got = world.decide(&by(who), &integrate(id, 1));
            match allowed.contains(&who) {
                true => assert!(got.is_ok(), "{got:?}"),
                false => {
                    let expected = match id == made {
                        true => (no_way(), vec![id.into(), task.into()]),
                        false => (Reason::NotRegistrant, vec![id.into()]),
                    };
                    assert_eq!(why(got), expected);
                }
            }
        }
    }
    // 登録した人でも、Taskが新しい版を作った後は、そのTaskの人だけ
    let mut later = world.clone();
    let shared = register(&mut later, other, at("a"));
    assert!(later.decide(&by(other), &integrate(shared, 1)).is_ok());
    let again = later.put_fixed_task(lead, Some(worker), TaskState::InProgress);
    later.put_running(again, worker);
    let revised = ReportedArtifact::Version {
        artifact: shared,
        content: at("b"),
    };
    later.run(&by(worker), &Op::RunReport(told(again, vec![revised])));
    let got = later.decide(&by(other), &integrate(shared, 1));
    assert_eq!(why(got).0, no_way());
    assert!(later.decide(&by(worker), &integrate(shared, 1)).is_ok());
    // 前の版に関わったTaskの人も、後の版を作ったTaskの人も、どの版の取り込みも記録できる
    let last = later.put_fixed_task(user, Some(user), TaskState::InProgress);
    later.put_running(last, user);
    let revised = ReportedArtifact::Version {
        artifact: shared,
        content: at("c"),
    };
    later.run(&by(user), &Op::RunReport(told(last, vec![revised])));
    for no in [1, 2, 3] {
        for who in [lead, worker, user] {
            let got = later.decide(&by(who), &integrate(shared, no));
            assert!(got.is_ok(), "{no} {got:?}");
        }
        let got = later.decide(&by(other), &integrate(shared, no));
        assert_eq!(why(got).0, no_way());
    }
    for right in [Right::Plan, Right::Accept] {
        let mut world = world.clone();
        let give = rights::give(on, Power::Right(right), other);
        world.run(&by(lead), &Op::GrantGive(give));
        assert!(world.decide(&by(other), &integrate(made, 1)).is_ok());
    }
    // 事実の記録なので、代理では記録できない
    for op in [
        Op::ArtifactAdd(add(at("a"))),
        version(made, at("b")),
        integrate(made, 1),
    ] {
        let got = world.decide(&proxy(worker, user), &op);
        assert_eq!(why(got).0, Reason::ProxyNotAllowed);
    }
}

/// WMH-17：受け入れていないことの知らせは、作ったTaskを読む相手に送れるときだけ。
#[test]
fn wmh_17_a_withheld_task_is_not_warned_about() {
    let (mut world, [user, _, _, worker, _]) = team_of_five();
    let task = world.put_fixed_task(user, Some(worker), TaskState::InProgress);
    world.put_running(task, worker);
    let report = told(task, vec![new_one(at("a"))]);
    let outcome = world.run(&by(worker), &Op::RunReport(report));
    let id = ArtifactId(outcome.items[2].obj.id);
    close(&mut world, task.into(), "codex");
    let outcome = world.run(&by(worker), &integrate(id, 1));
    assert_eq!(outcome.warnings, []);
    // 前にない版は、記録できない
    let got = world.decide(&by(worker), &integrate(id, 2));
    assert_eq!(why(got), (Reason::NotFound, vec![id.into()]));
}

/// WMH-16：取り込みを待つ依存は、受け入れた版が、登録した時の取り込み先に入ると解ける。
#[test]
fn wmh_16_an_integration_frees_the_waiting_task() {
    let (mut world, [user, _, _, worker, _]) = team_of_five();
    let task = world.put_fixed_task(user, Some(worker), TaskState::InProgress);
    let edit = TaskEdit {
        fields: TaskFields {
            integrate_into: Some("配布用".into()),
            ..TaskFields::default()
        },
        ..edit(task)
    };
    world.run(&by(user), &Op::TaskEdit(edit));
    let waiter = world.put_fixed_task(user, Some(worker), TaskState::InProgress);
    world.put_dependency(waiter, task, true);
    world.put_running(task, worker);
    let report = told(task, vec![new_one(at("a"))]);
    let outcome = world.run(&by(worker), &Op::RunReport(report));
    let id = ArtifactId(outcome.items[2].obj.id);
    let waits = |world: &World| standing(world, waiter).unwrap().waiting;
    let held = vec![(Waiting::Dependency(task), true)];
    world.run(&by(worker), &integrate(id, 1));
    assert_eq!(waits(&world), held);
    let mut accept = accept::accept(&world, task);
    accept.meets_current = true;
    world.run(&by(user), &Op::TaskAccept(accept));
    assert_eq!(waits(&world), []);
    // 後の版を足しても、受け入れた版が入っていればよい
    world.run(&by(worker), &version(id, at("b")));
    assert_eq!(waits(&world), []);
}

/// WMH-1、13：実行が作った版は、報告と同じ操作で足し、報告に挙げる。訂正でも同じ。内容が同じなら、今の版を挙げる。
#[test]
fn wmh_1_13_a_report_registers_what_its_run_made() {
    let (mut world, [user, _, lead, worker, _]) = team_of_five();
    let known = register(&mut world, worker, at("a"));
    let kept = register(&mut world, worker, at("k"));
    let task = world.put_fixed_task(lead, Some(worker), TaskState::InProgress);
    let run = world.put_running(task, worker);
    let one = Ver::new(1).unwrap();
    let revise = |id, place: &str| ReportedArtifact::Version {
        artifact: id,
        content: at(place),
    };
    let all = vec![
        ReportedArtifact::Listed(kept, one),
        revise(known, "b"),
        new_one(at("n")),
        // 内容が同じなら、もう挙げた版と重なる
        revise(kept, "k"),
    ];
    let outcome = world.run(&by(worker), &Op::RunReport(told(task, all)));
    let kinds: Vec<Kind> = outcome.items.iter().map(|own| own.obj.kind).collect();
    let artifacts = [Kind::Artifact; 2];
    assert_eq!(
        kinds,
        [&[Kind::Run, Kind::Report][..], &artifacts, &[Kind::Task]].concat()
    );
    let new = ArtifactId(outcome.items[3].obj.id);
    let two = Ver::new(2).unwrap();
    let reports = |world: &World| {
        let all = world.objects.values().filter_map(|own| match own {
            Object::Report(own) => Some(own.clone()),
            _ => None,
        });
        all.collect::<Vec<_>>()
    };
    let first = reports(&world).pop().unwrap();
    assert_eq!(first.artifacts, [(kept, one), (known, two), (new, one)]);
    let makers = [
        (kept, one, None),
        (known, two, Some(run)),
        (new, one, Some(run)),
    ];
    for (id, version, expected) in makers {
        assert_eq!(row_of(&world, id, version).made_by, expected);
    }
    // 報告と一緒に登録したものは、Taskと同じ決定権者を持つ
    let held = artifact(&world, new).now.held;
    assert_eq!((held.requester, held.owner), (Some(lead), lead));
    assert_eq!(artifact(&world, new).made.by, worker);

    // 訂正で足した版も、同じ実行が作ったものとし、受入は訂正の報告の版に付く
    let correction = RunReport {
        corrects: Some(first.id),
        ..told(task, vec![revise(new, "m"), new_one(at("z"))])
    };
    world.run(&by(worker), &Op::RunReport(correction));
    assert_eq!(row_of(&world, new, two).made_by, Some(run));
    let accept = accept::accept(&world, task);
    world.run(&by(lead), &Op::TaskAccept(accept));
    let taken = world.accepted(task).unwrap().unwrap().artifacts;
    assert_eq!((taken.len(), taken[0]), (2, (new, two)));
    let _ = user;
}

/// WMH-26、33：報告と一緒に登録したものは、報告より緩くならない。元の値も合わせる。ほかの製品の元は数えない。
#[test]
fn wmh_26_33_an_artifact_is_as_closed_as_what_it_came_from() {
    let (mut world, [user, _, _, worker, _]) = team_of_five();
    let task = world.put_fixed_task(user, Some(worker), TaskState::InProgress);
    let doc = world.put_doc(user);
    let known = register(&mut world, worker, at("a"));
    world.put_running(task, worker);
    close(&mut world, task.into(), "a");
    close(&mut world, doc.into(), "b");
    let mut request = by(worker);
    request.given.reader_arg = Some(Reader::Ai(provider("claude")));
    request.conversation = Conversation::Value(deny("c"));
    let content = |place: &str| ArtifactContent {
        made_from: Some(vec![
            Ref::Wmh(doc.into(), None, None),
            Ref::parse("kbp:source/01QAP30VM0P3WHJWZ8S2GTZJ0Y@1").unwrap(),
        ]),
        ..at(place)
    };
    let all = |names: &[&str]| {
        let all = names.iter().map(|name| (provider(name), Permission::Deny));
        Ai::new(Permission::Allow, all.collect())
    };
    let report = RunReport {
        ai: Some(deny("d")),
        ..told(
            task,
            vec![
                new_one(content("n")),
                ReportedArtifact::Version {
                    artifact: known,
                    content: content("m"),
                },
            ],
        )
    };
    let outcome = world.run(&request, &Op::RunReport(report));
    for id in [ArtifactId(outcome.items[2].obj.id), known] {
        assert_eq!(
            artifact(&world, id).now.held.audience.ai,
            all(&["a", "b", "c", "d"])
        );
    }
    // 単独で足した版も、元と会話に合わせる。状態だけなら、変わらない
    let own = register(&mut world, worker, at("a"));
    world.run(&request, &turned(own, "a", Availability::Lost));
    assert_eq!(artifact(&world, own).now.held.audience.ai, open());
    world.run(&request, &version(own, content("b")));
    assert_eq!(artifact(&world, own).now.held.audience.ai, all(&["b", "c"]));
}

/// WMH-26：同じ報告で厳しくなる成果物を、報告が、Task、前の報告、一緒に登録する成果物のどれを通して元に
/// していても、報告は、それより緩くならない。
#[test]
fn wmh_26_a_report_follows_what_it_tightens() {
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Path {
        None,
        Task,
        Old,
        New,
    }
    for path in [Path::None, Path::Task, Path::Old, Path::New] {
        let (mut world, [user, _, _, worker, _]) = team_of_five();
        let secret = world.put_doc(user);
        let known = register(&mut world, worker, at("a"));
        let task = world.put_fixed_task(user, Some(worker), TaskState::InProgress);
        world.put_running(task, worker);
        if path == Path::Task {
            world.put_ref(task.into(), Role::DerivedFrom, known.into());
        }
        let mut corrects = None;
        if path == Path::Old {
            let outcome = world.run(&by(worker), &Op::RunReport(told(task, vec![])));
            let first = outcome.items[1].obj;
            world.put_ref(first, Role::DerivedFrom, known.into());
            corrects = Some(ReportId(first.id));
        }
        close(&mut world, secret.into(), "codex");
        let from = |to: Obj| ArtifactContent {
            made_from: Some(vec![Ref::Wmh(to, Ver::new(1), None)]),
            ..at("b")
        };
        let mut artifacts = vec![ReportedArtifact::Version {
            artifact: known,
            content: from(secret.into()),
        }];
        artifacts.extend((path == Path::New).then(|| new_one(from(known.into()))));
        let mut reads = by(worker);
        reads.given.reader_arg = Some(Reader::Ai(provider("claude")));
        let report = RunReport {
            corrects,
            ..told(task, artifacts)
        };
        let outcome = world.run(&reads, &Op::RunReport(report));
        let made = outcome.items.iter().filter(|own| own.made);
        for own in made.filter(|own| own.obj.kind != Kind::Run) {
            let value = world.objects[&own.obj].audience().unwrap().ai.clone();
            // 元にしていなければ、報告は厳しくならない
            let expected = if path == Path::None {
                open()
            } else {
                deny("codex")
            };
            assert_eq!(value, expected, "{path:?} {}", own.obj);
        }
    }
}

/// WMH-26：訂正で挙げ直しただけの成果物は、訂正の報告を元にしない。登録した元の報告からだけ引き継ぐ。
#[test]
fn wmh_26_a_relisted_artifact_follows_its_first_report() {
    let (mut world, [user, _, _, worker, _]) = team_of_five();
    let task = world.put_fixed_task(user, Some(worker), TaskState::InProgress);
    world.put_running(task, worker);
    let report = told(task, vec![new_one(at("a"))]);
    let outcome = world.run(&by(worker), &Op::RunReport(report));
    let [first, id] = [1, 2].map(|at| outcome.items[at].obj);
    let correction = RunReport {
        corrects: Some(ReportId(first.id)),
        ai: Some(deny("codex")),
        ..told(task, vec![(ArtifactId(id.id), Ver::new(1).unwrap()).into()])
    };
    let outcome = world.run(&by(worker), &Op::RunReport(correction));
    let second = outcome.items[0].obj;
    let value = |obj: Obj| world.objects[&obj].audience().unwrap().ai.clone();
    assert_eq!((value(second), value(id)), (deny("codex"), open()));
    let derived = |obj| {
        world
            .derived(obj)
            .unwrap()
            .into_iter()
            .collect::<BTreeSet<_>>()
    };
    assert_eq!(
        (derived(first), derived(second)),
        ([second, id].into(), [].into())
    );
}

/// WMH-26：版を足した成果物が厳しくなると、それを元にしたもの（Task、前の報告、同じ報告の成果物）にも伝わる。
/// 一緒に書き換える行で、伝わった値と更新番号を消さない。
#[test]
fn wmh_26_what_a_report_tightens_stays_tight() {
    let (mut world, [user, _, _, worker, _]) = team_of_five();
    let secret = world.put_doc(user);
    let known = register(&mut world, worker, at("a"));
    let from_known = |to: Obj| ArtifactContent {
        made_from: Some(vec![Ref::Wmh(to, Ver::new(1), None)]),
        ..at("b")
    };
    let user_of_known = register(&mut world, worker, from_known(known.into()));
    let task = world.put_fixed_task(user, Some(worker), TaskState::InProgress);
    world.put_ref(task.into(), Role::DerivedFrom, known.into());
    world.put_running(task, worker);
    let outcome = world.run(&by(worker), &Op::RunReport(told(task, vec![])));
    let first = outcome.items[1].obj;
    world.put_ref(first, Role::DerivedFrom, known.into());
    close(&mut world, secret.into(), "codex");
    let mut reads = by(worker);
    reads.given.reader_arg = Some(Reader::Ai(provider("claude")));
    let revise = |id, content| ReportedArtifact::Version {
        artifact: id,
        content,
    };
    let artifacts = vec![
        revise(known, from_known(secret.into())),
        revise(user_of_known, at("c")),
        new_one(from_known(known.into())),
    ];
    let value = |world: &World, obj: Obj| world.objects[&obj].audience().unwrap().ai.clone();
    for corrects in [None, Some(ReportId(first.id))] {
        let mut world = world.clone();
        if corrects.is_none() {
            let back = TaskReturn {
                task,
                expect: Some(self::task(&world, task).now.held.rev),
                reason: "理由".into(),
            };
            world.run(&by(user), &Op::TaskReturn(back));
        }
        let before = world.objects.clone();
        let report = RunReport {
            corrects,
            ..told(task, artifacts.clone())
        };
        let outcome = world.run(&reads, &Op::RunReport(report));
        let made = outcome.items.iter().filter(|own| own.made);
        let made: Vec<Obj> = made
            .map(|own| own.obj)
            .filter(|own| own.kind != Kind::Run)
            .collect();
        assert_eq!(made.len(), 2);
        let all = [known.into(), user_of_known.into(), task.into(), first];
        for obj in all.iter().chain(&made) {
            assert_eq!(value(&world, *obj), deny("codex"), "{obj}");
        }
        for obj in all {
            assert_eq!(
                world.objects[&obj].rev().0,
                before[&obj].rev().0 + 1,
                "{obj}"
            );
        }
    }
}

/// 7章、WMH-17、26、33：会話の値がないとき、エージェントが元に挙げた対象に、それより厳しい文章があれば、その値も
/// 引き継ぐ。読む相手に送れない文章は、読んでいないので引き継がない。どのAIか分からないときは、どれかのAIに
/// 送れるものを引き継ぐ。値があるときと、人が書くときは、対象の値だけ。
#[test]
fn wmh_26_33_an_origin_brings_its_stricter_words() {
    let (mut world, [user, _, _, worker, _]) = team_of_five();
    let question = questions::asked(&mut world, worker, questions::decide_by(user));
    let mut told_by = by(worker);
    told_by.conversation = Conversation::Value(deny("d"));
    let answer = QuestionAnswer {
        question,
        expect: None,
        kind: AnswerKind::Counter,
        text: "答え".into(),
        evidence: vec![],
    };
    world.run(&told_by, &Op::QuestionAnswer(answer));
    let origin = |to: Obj| Origin {
        to: Ref::Wmh(to, None, None),
        audience: None,
    };
    let own = ArtifactAdd {
        derived_from: vec![origin(question.into())],
        ..add(at("a"))
    };
    let op = Op::ArtifactAdd(own);
    let reads = |who, name| {
        let mut request = by(who);
        request.given.reader_arg = Some(Reader::Ai(provider(name)));
        request
    };
    let mut given = reads(worker, "claude");
    given.conversation = Conversation::Value(open());
    for (request, expected) in [
        (reads(worker, "claude"), deny("d")),
        // 送れない文章があることは、値に表れない
        (reads(worker, "d"), open()),
        (by(worker), deny("d")),
        (given, open()),
        (reads(user, "claude"), open()),
    ] {
        let mut world = world.clone();
        let outcome = world.run(&request, &op);
        let id = ArtifactId(outcome.items[0].obj.id);
        assert_eq!(artifact(&world, id).now.held.audience.ai, expected);
    }
    // どのAIにも送れない文章は、読んだはずがない
    let mut shut = world.clone();
    let words = shut.texts.values_mut();
    for own in words.filter_map(|own| own.audience.as_mut()) {
        own.ai = Ai::new(Permission::Deny, [].into());
    }
    let id = shut.run(&by(worker), &op).items[0].obj;
    assert_eq!(
        artifact(&shut, ArtifactId(id.id)).now.held.audience.ai,
        open()
    );
    // ほかの種類の対象も、直すときも、同じ
    let task = world.put_task(worker, None, &[]);
    let edit = TaskEdit {
        derived_from: vec![origin(question.into())],
        ..edit(task)
    };
    world.run(&reads(worker, "claude"), &Op::TaskEdit(edit));
    assert_eq!(self::task(&world, task).now.held.audience.ai, deny("d"));
    // 元に挙げていない対象の文章は、関わらない
    let ask = QuestionDraft {
        derived_from: vec![origin(task.into())],
        ..questions::decide_by(user)
    };
    let outcome = world.run(&reads(worker, "claude"), &questions::ask_one(ask));
    let other = QuestionId(outcome.items[0].obj.id);
    let value = questions::question(&world, other).now.held.audience.ai;
    assert_eq!(value, deny("d"));
    let free = questions::asked(&mut world, worker, questions::decide_by(user));
    assert_eq!(
        questions::question(&world, free).now.held.audience.ai,
        open()
    );
    let reject =
        refused(world.decide(&by(user), &version(ArtifactId(Ulid::from_bits(5)), at("a"))));
    assert_eq!(reject.reason, Reason::NotFound);
}

/// WMH-16：取り込みの行と `not_accepted` は、取り込んだ版のもの。
#[test]
fn wmh_16_integrations_name_their_version() {
    scenes::integrations_name_their_version(&mut World::team());
}

/// WMH-11：結び付きの履歴は、今の版と、足したか外した行を持つ。
#[test]
fn wmh_11_link_events_name_the_row() {
    scenes::link_events_name_the_row(&mut World::team());
}
