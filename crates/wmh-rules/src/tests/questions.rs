//! 問いを尋ねる、直す、答える、取り下げる試験。

use std::{array, collections::BTreeSet, format, vec};

use super::{
    examples::refused,
    flow::sends,
    tasks::*,
    visibility::{Bits, bits, check_values, from_origin, open},
    *,
};

pub fn question(world: &World, id: QuestionId) -> Question {
    match &world.objects[&id.into()] {
        Object::Question(own) => own.clone(),
        other => panic!("{other:?}"),
    }
}

fn definition_of(world: &World, id: QuestionId) -> QuestionDef {
    let version = question(world, id).now.version.now.unwrap();
    world.question_versions[&(id, version)].clone()
}

// ---- 別の判定 ----

/// 定義の内容。文章と参照を、文字で並べる。
#[derive(Clone, Debug, PartialEq, Eq)]
struct Content {
    text: String,
    options: Vec<(String, Option<String>)>,
    recommended: Option<u32>,
    reason: Option<String>,
    targets: Vec<Ref>,
}

fn content(world: &World, def: &QuestionDef) -> Content {
    let option = |own: &Choice| {
        let text = own.text.map(|id| body(world, id));
        (body(world, own.label), text)
    };
    let target = |id: &RefId| {
        let (from, role, to) = &world.refs[id];
        assert_eq!((from.kind, *role), (Kind::Question, Role::Target));
        written(world, to)
    };
    Content {
        text: body(world, def.text),
        options: def.options.iter().map(option).collect(),
        recommended: def.recommended,
        reason: def.recommended_reason.map(|id| body(world, id)),
        targets: def.targets.iter().map(target).collect(),
    }
}

fn given_options(all: &[OptionInput]) -> Vec<(String, Option<String>)> {
    let all = all.iter().map(|own| {
        let text = own.text.as_deref().and_then(filled);
        (own.label.clone(), text)
    });
    all.collect()
}

fn drafted(own: &QuestionDraft) -> Content {
    Content {
        text: own.text.clone(),
        options: given_options(&own.options),
        recommended: own.recommended,
        reason: own.recommended_reason.as_deref().and_then(filled),
        targets: own.targets.clone(),
    }
}

/// 直した後の内容。推奨が選択肢に合わなければ `None`。
fn applied(old: &Content, edit: &QuestionEdit) -> Option<Content> {
    let mut new = old.clone();
    new.text = edit.text.clone().unwrap_or(new.text);
    if let Some(options) = &edit.options {
        new.options = given_options(options);
        if options.is_empty() {
            (new.recommended, new.reason) = (None, None);
        } else if new.options != old.options {
            // 番号の指すものが変わったので、前の推奨は使えない
            new.recommended = None;
            if old.recommended.is_some() && edit.recommended.is_none() {
                return None;
            }
        }
    }
    new.recommended = edit.recommended.or(new.recommended);
    if let Some(reason) = &edit.recommended_reason {
        new.reason = filled(reason);
    }
    if let Some(targets) = &edit.targets {
        new.targets = targets.clone();
    }
    suits(new.recommended, &new.options).then_some(new)
}

fn suits<T>(recommended: Option<u32>, options: &[T]) -> bool {
    recommended.is_none_or(|no| (1..=options.len()).contains(&(no as usize)))
}

fn links_of(world: &World, id: QuestionId) -> BTreeSet<Node> {
    let own = world.question_links.iter().filter(|own| own.0 == id);
    own.map(|own| own.1).collect()
}

/// 今の対象の参照に、読む相手に送れない文章があるか。
fn hides_target(world: &World, id: QuestionId, reader: &Reader) -> bool {
    definition_of(world, id).targets.iter().any(|id| {
        words_in(&world.refs[id].2).into_iter().any(|id| {
            let value = world.texts[&id].audience.as_ref();
            value.is_some_and(|own| !sends(own, reader))
        })
    })
}

/// 印を外すほかは、何も指定していないか。
fn only_unmarks(edit: &QuestionEdit) -> bool {
    edit.person_only == Some(false)
        && *edit
            == QuestionEdit {
                expect: edit.expect,
                person_only: Some(false),
                ..edit_question(edit.question)
            }
}

/// 起票者と依頼者。代理で起票したものは、記録した人も、判断した人も起票者とする。
fn askers(own: &Question) -> BTreeSet<ActorId> {
    let made = [own.made.by, own.made.decided_by];
    made.into_iter().chain(own.now.held.requester).collect()
}

/// 5章「問いの答え」：確定できる人か。
pub fn concludes(world: &World, own: &Question, who: ActorId) -> bool {
    if own.kind == QuestionKind::Fact {
        return own.now.held.requester == Some(who);
    }
    let (to, askers) = (own.to.unwrap(), askers(own));
    if who == to || own.now.person_only || askers.contains(&who) {
        return who == to;
    }
    // 質問した側が任せた分を除いて、宛先までさかのぼれるか
    let mut rows = world.handed.clone();
    rows.retain(|_, own| !askers.contains(&own.0.from()));
    let linked = links_of(world, own.id).into_iter();
    let mut all = linked.flat_map(|on| rights::above(world, on));
    all.any(|on| rights::holds(world, &rows, who, (on, Right::Answer, Some(to)), false))
}

/// 対象のうち、尋ねた後に新しい版が出たもの。送れない対象があれば `None`。
fn outdated(world: &World, targets: &[Ref<TextId>], reader: &Reader) -> Option<usize> {
    let mut count = 0;
    for to in targets {
        let Ref::Wmh(obj, asked, _) = to else {
            continue;
        };
        if !shown(world, *obj, reader) {
            return None;
        }
        // 報告には版がない
        let now = flow::version_of(&world.objects[obj]);
        let newer = asked.is_some_and(|asked| now.unwrap().number() > asked.number());
        count += usize::from(newer);
    }
    Some(count)
}

fn targets_of(world: &World, id: QuestionId) -> Vec<Ref<TextId>> {
    let def = definition_of(world, id);
    def.targets
        .iter()
        .map(|id| world.refs[id].2.clone())
        .collect()
}

/// 答えの形が合うか。
fn answers_well(own: &ConclusionInput, options: usize) -> bool {
    let says = own.text.as_deref().and_then(filled).is_some();
    (says || own.choice.is_some())
        && own
            .choice
            .is_none_or(|no| (1..=options).contains(&(no as usize)))
}

/// 通るはずか。3章から5章の条件を、一つずつ見る。
pub fn allowed(world: &World, request: &Request, op: &Op, (by, judge): &(Actor, Actor)) -> bool {
    let shows = |obj: Obj| shown(world, obj, reader_of(request));
    let find = |id: QuestionId, expect: Option<Rev>| {
        let own = shows(id.into()).then(|| question(world, id));
        own.filter(|own| expect.is_none_or(|rev| rev == own.now.held.rev))
    };
    let named = |all: &[Ref]| {
        all.iter().all(|to| {
            pinned(to)
                && match to {
                    Ref::Wmh(obj, at, _) => {
                        let known = at.is_none_or(|at| world.versions.contains(&(*obj, at)));
                        shows(*obj) && known
                    }
                    _ => true,
                }
        })
    };
    let origins = |all: &[Origin]| {
        all.iter().all(|own| match own.to {
            Ref::Wmh(obj, ..) => shows(obj),
            _ => own.audience.is_some(),
        })
    };
    let labelled = |all: &[OptionInput]| all.iter().all(|own| filled(&own.label).is_some());
    let tied = |all: &[Node]| {
        all.iter()
            .all(|on| !matches!(on, Node::Doc(_)) && shows((*on).into()))
    };
    let answers = |id: ActorId| {
        let own = shows(id.into()).then(|| world.actor(id));
        own.is_some_and(|own| own.kind != ActorKind::Automation && own.now.state == Life::Active)
    };
    let waits =
        |own: &Question| [QuestionState::Open, QuestionState::Deferred].contains(&own.now.state);
    let asks = |own: &Question| own.now.held.requester == Some(judge.id);
    // 「本人が答える」問いでは、プロバイダを挙げて人を名乗っても、本人とみなさない
    let is_proxy = by.id != judge.id || borrows(world, request);
    let in_person = |own: &Question| own.to == Some(by.id) && !is_proxy;
    judge.kind != ActorKind::Automation
        && match op {
            Op::QuestionAsk(ask) => {
                let title = ask.group_title.as_deref();
                title.is_none_or(|text| filled(text).is_some())
                    && !ask.questions.is_empty()
                    && (title.is_some() || ask.questions.len() == 1)
                    && ask.questions.iter().all(|own| {
                        let needs_to = own.kind == QuestionKind::Decide || own.person_only;
                        filled(&own.title).is_some()
                            && filled(&own.text).is_some()
                            && (own.to.is_some() || !needs_to)
                            && own.to.is_none_or(answers)
                            && own.requester.is_none_or(answers)
                            && labelled(&own.options)
                            && suits(own.recommended, &own.options)
                            && named(&own.targets)
                            && tied(&own.links)
                            && origins(&own.derived_from)
                            && own.conclusion.as_ref().is_none_or(|answer| {
                                // 起票した人なので、宛先でなければ、決める問いは確定できない
                                let asker = own.requester.unwrap_or(by.id);
                                let who = match own.kind {
                                    QuestionKind::Decide => own.to.unwrap(),
                                    QuestionKind::Fact => asker,
                                };
                                let targets = own.targets.iter();
                                let bare =
                                    |to: &Ref| to.clone().map(|_| TextId(Ulid::from_bits(5)));
                                let targets: Vec<_> = targets.map(bare).collect();
                                who == judge.id
                                    && !(own.person_only && is_proxy)
                                    && answers_well(answer, own.options.len())
                                    && named(&answer.evidence)
                                    && outdated(world, &targets, reader_of(request)) == Some(0)
                            })
                    })
            }
            Op::QuestionConclude(conclude) => {
                let all: BTreeSet<_> = conclude.items.iter().map(|own| own.question).collect();
                !all.is_empty()
                    && all.len() == conclude.items.len()
                    && conclude.items.iter().all(|item| {
                        find(item.question, item.expect).is_some_and(|own| {
                            let options = definition_of(world, own.id).options.len();
                            let targets = targets_of(world, own.id);
                            item.expect.is_some()
                                && answers_well(&item.answer, options)
                                && named(&item.answer.evidence)
                                && waits(&own)
                                && !(own.now.person_only && is_proxy)
                                && concludes(world, &own, judge.id)
                                && (item.for_old_target
                                    || outdated(world, &targets, reader_of(request)) == Some(0))
                        })
                    })
            }
            Op::QuestionDefer(defer) => find(defer.question, defer.expect).is_some_and(|own| {
                filled(&defer.condition).is_some()
                    && own.now.state == QuestionState::Open
                    && concludes(world, &own, judge.id)
            }),
            Op::QuestionReopen(turn) => find(turn.question, turn.expect).is_some_and(|own| {
                let last = world
                    .conclusions
                    .iter()
                    .rfind(|last| last.question == own.id);
                let may = match own.now.state {
                    QuestionState::Open => false,
                    QuestionState::Withdrawn => asks(&own),
                    QuestionState::Deferred => asks(&own) || concludes(world, &own, judge.id),
                    QuestionState::Resolved => {
                        // 宛先本人の答えは、宛先だけが取り消せる
                        let by_asked = last.unwrap().on_behalf_of.is_none();
                        let decides = own.kind == QuestionKind::Decide;
                        concludes(world, &own, judge.id)
                            && (!decides || !by_asked || own.to == Some(judge.id))
                    }
                };
                filled(&turn.reason).is_some() && may
            }),
            Op::QuestionEdit(edit) => find(edit.question, edit.expect).is_some_and(|own| {
                let old = content(world, &definition_of(world, own.id));
                let now = links_of(world, own.id);
                let redefines = edit.text.is_some()
                    || edit.options.is_some()
                    || edit.recommended.is_some()
                    || edit.recommended_reason.is_some()
                    || edit.targets.is_some();
                let unmarks = edit.person_only == Some(false);
                let texts = [&edit.title, &edit.text];
                texts
                    .into_iter()
                    .flatten()
                    .all(|text| filled(text).is_some())
                    && labelled(edit.options.as_deref().unwrap_or_default())
                    && edit.targets.as_ref().is_none_or(|all| {
                        named(all) && !hides_target(world, own.id, reader_of(request))
                    })
                    && edit.links.as_ref().is_none_or(|all| {
                        let left = now.iter().filter(|on| !all.contains(on)).copied();
                        tied(all) && tied(&left.collect::<Vec<_>>())
                    })
                    && origins(&edit.derived_from)
                    && (asks(&own) || only_unmarks(edit))
                    && (!unmarks || in_person(&own) || (asks(&own) && !own.now.person_only))
                    && (waits(&own) || (!redefines && edit.person_only.is_none()))
                    && (edit.person_only != Some(true) || own.to.is_some())
                    && applied(&old, edit).is_some()
            }),
            Op::QuestionAnswer(answer) => find(answer.question, answer.expect).is_some_and(|own| {
                let counters = answer.kind == AnswerKind::Counter;
                filled(&answer.text).is_some()
                    && named(&answer.evidence)
                    && waits(&own)
                    && (counters || !own.now.person_only || in_person(&own))
            }),
            Op::QuestionWithdraw(turn) => find(turn.question, turn.expect)
                .is_some_and(|own| filled(&turn.reason).is_some() && asks(&own) && waits(&own)),
            other => panic!("{other:?}"),
        }
}

/// 履歴の一行。種類、項目、前、後。
type Told = (EventKind, Option<Field>, Option<Value>, Option<Value>);

fn both(a: Bits, b: Bits) -> Bits {
    array::from_fn(|at| a[at] && b[at])
}

/// 結ぶ相手と元に合わせた値。
fn joined(
    old: &World,
    (request, agent): (&Request, bool),
    first: Bits,
    links: &BTreeSet<Node>,
    origins: &[Origin],
) -> Bits {
    let value = |obj: Obj| bits(old.objects[&obj].audience().unwrap());
    let mut closed = links
        .iter()
        .fold(first, |now, on| both(now, value((*on).into())));
    for origin in origins {
        closed = both(closed, from_origin(old, request, agent, origin));
    }
    closed
}

/// 根拠の参照が、渡したとおりに並ぶ。
fn check_grounds(world: &World, obj: Obj, refs: &[RefId], given: &[Ref]) {
    assert_eq!(refs.len(), given.len());
    for (id, given) in refs.iter().zip(given) {
        let (from, role, to) = world.refs[id].clone();
        assert_eq!((from, role), (obj, Role::Evidence));
        assert_eq!(written(world, &to), *given);
    }
}

/// 終結した問いと、今の版の答えは、一つずつ対になる（WMH-14）。
pub fn check_settled(world: &World) {
    for own in world.objects.values() {
        let Object::Question(own) = own else { continue };
        let now = world
            .conclusions
            .iter()
            .filter(|last| last.question == own.id && Some(last.version) == own.now.version.now);
        let resolved = own.now.state == QuestionState::Resolved;
        assert_eq!(now.count(), usize::from(resolved), "{own:?}");
        let deferred = own.now.state == QuestionState::Deferred;
        assert_eq!(own.now.deferred_until.is_some(), deferred);
    }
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
    let told = match &request.conversation {
        Conversation::Value(ai) if agent => bits(&Audience {
            ai: ai.clone(),
            external: External::Public,
        }),
        _ => [true; 6],
    };
    let changed = !outcome.changes.is_empty();
    let state = |own| Some(Value::State(State::Question(own)));
    // WMH-13：決まった版は変わらず、答えは足すだけ
    let kept = old.question_versions.iter();
    assert!(
        kept.clone()
            .all(|(key, own)| &world.question_versions[key] == own)
    );
    let added_versions = world.question_versions.len() - old.question_versions.len();
    let (before, concluded) = world.conclusions.split_at(old.conclusions.len());
    assert_eq!(before, old.conclusions);
    let (before, answers) = world.answers.split_at(old.answers.len());
    assert_eq!(before, old.answers);
    // 書いた文章のうち、値を別に持つもの
    for change in &outcome.changes {
        let Change::Text(own) = change else { continue };
        let apart = [
            Field::Reference,
            Field::Reason,
            Field::Answer,
            Field::Conclusion,
            Field::ConclusionScope,
            Field::DeferredUntil,
        ];
        let apart = apart.contains(&own.field);
        let title = own.field == Field::GroupTitle;
        assert_eq!(own.audience.is_some(), title || (apart && agent), "{own:?}");
        if let (true, Some(value)) = (apart, &own.audience) {
            assert_eq!(
                bits(value),
                both(
                    told,
                    bits(&Audience {
                        external: External::None,
                        ai: open()
                    })
                )
            );
        }
    }

    let mut objects = old.objects.clone();
    let mut history: Vec<(Obj, Option<Ver>, Told)> = Vec::new();
    let (mut noted, mut warned) = (Vec::new(), Vec::new());
    let mut links: BTreeSet<_> = old.question_links.iter().copied().collect();
    let mut turned = Vec::new();
    let mut expected_answers = 0;
    let mut rows = concluded.iter();
    // 答えの行が入力に合うかを見て、代理の記録が指すIDを返す
    let mut concluded_as = |id: QuestionId, version, given: &ConclusionInput, old_target| {
        let row = rows.next().unwrap();
        let own = question(world, id);
        let text = |id: Option<TextId>| id.map(|id| body(world, id));
        let blank = |own: &Option<String>| own.as_deref().and_then(filled);
        assert_eq!((row.question, row.version, row.act), (id, version, act));
        assert_eq!((row.choice, row.for_old_target), (given.choice, old_target));
        assert_eq!(
            [text(row.text), text(row.scope)],
            [blank(&given.text), blank(&given.scope)]
        );
        let other = own.to.filter(|to| *to != act.decided_by);
        assert_eq!(
            row.on_behalf_of,
            other.filter(|_| own.kind == QuestionKind::Decide)
        );
        assert!(old.conclusions.iter().all(|own| own.id != row.id));
        check_grounds(world, id.into(), &row.evidence, &given.evidence);
        row.id.0
    };
    match op {
        Op::QuestionAsk(ask) => {
            assert_eq!(outcome.items.len(), ask.questions.len());
            assert_eq!(added_versions, ask.questions.len());
            let mut groups = BTreeSet::new();
            let mut closed_title = [true; 6];
            for (own, item) in ask.questions.iter().zip(&outcome.items) {
                let id = QuestionId(item.obj.id);
                let new = question(world, id);
                assert!(!old.objects.contains_key(&item.obj));
                let first = bits(&Audience {
                    ai: own.ai.clone().unwrap_or(open()),
                    external: own.external.unwrap_or(External::None),
                });
                let ties: BTreeSet<Node> = own.links.iter().copied().collect();
                let closed = both(
                    joined(old, (request, agent), first, &ties, &own.derived_from),
                    told,
                );
                assert_eq!(bits(&new.now.held.audience), closed);
                closed_title = both(closed_title, closed);
                warned.extend((closed != first).then_some(item.obj));
                let requester = own.requester.unwrap_or(act.by);
                let expected = Question {
                    id,
                    kind: own.kind,
                    to: own.to,
                    group: new.group,
                    made: act,
                    now: QuestionNow {
                        held: Held {
                            requester: Some(requester),
                            owner: requester,
                            rev: Rev(1),
                            audience: new.now.held.audience.clone(),
                        },
                        title: new.now.title,
                        summary: new.now.summary,
                        state: QuestionState::Open,
                        version: Version {
                            now: Ver::new(1),
                            used: 1,
                        },
                        person_only: own.person_only,
                        deferred_until: None,
                    },
                };
                let mut expected = expected;
                let mut note = (Decision::Register, None);
                let made = (EventKind::Created, None, None, state(QuestionState::Open));
                history.push((item.obj, Ver::new(1), made));
                if let Some(answer) = &own.conclusion {
                    expected.now.state = QuestionState::Resolved;
                    let record = concluded_as(id, Ver::new(1).unwrap(), answer, false);
                    note = (Decision::Conclude, Some(record));
                    let [from, to] = [QuestionState::Open, QuestionState::Resolved].map(state);
                    history.push((item.obj, Ver::new(1), (EventKind::State, None, from, to)));
                    seen.insert("一度に確定する".into());
                }
                noted.push((item.obj, Ver::new(1), note.0, note.1));
                assert_eq!(new, expected);
                assert_eq!(body(world, new.now.title), own.title);
                let summary = new.now.summary.map(|id| body(world, id));
                assert_eq!(summary, own.summary.as_deref().and_then(filled));
                assert_eq!(content(world, &definition_of(world, id)), drafted(own));
                groups.insert(new.group);
                links.extend(ties.iter().map(|on| (id, *on)));
                objects.insert(item.obj, Object::Question(new));
            }
            // 組は、題があるときだけ作り、どの問いも同じ組に入る
            let new: Vec<_> = world
                .groups
                .iter()
                .filter(|own| !old.groups.contains_key(own.0))
                .collect();
            let expected: BTreeSet<_> = match &ask.group_title {
                Some(title) => {
                    let [(group, text)] = new[..] else {
                        panic!("{new:?}")
                    };
                    assert_eq!(body(world, *text), *title);
                    let text = &world.texts[text];
                    assert_eq!(text.of, outcome.items[0].obj);
                    assert_eq!(bits(text.audience.as_ref().unwrap()), closed_title);
                    let first = bits(world.objects[&text.of].audience().unwrap());
                    seen.extend((closed_title != first).then(|| "組の題を閉じる".into()));
                    seen.extend((ask.questions.len() > 1).then(|| "組で尋ねる".into()));
                    [Some(*group)].into()
                }
                None => {
                    assert_eq!(new.len(), 0);
                    [None].into()
                }
            };
            assert_eq!(groups, expected);
        }
        Op::QuestionEdit(edit) => {
            let (id, obj) = (edit.question, Obj::from(edit.question));
            let (was, is) = (question(old, id), question(world, id));
            let mut own = was.clone();
            let mut told_here: Vec<Told> = Vec::new();
            // 題と要点は、内容が変わったときだけ書き直す
            let text = |world: &World, id: Option<TextId>| id.map(|id| body(world, id));
            let title = Some(edit.title.clone().unwrap_or(body(old, was.now.title)));
            let summary = match &edit.summary {
                Some(text) => filled(text),
                None => text(old, was.now.summary),
            };
            for (field, from, to, expected) in [
                (Field::Title, Some(was.now.title), Some(is.now.title), title),
                (Field::Summary, was.now.summary, is.now.summary, summary),
            ] {
                assert_eq!(text(world, to), expected);
                assert_eq!(from == to, text(old, from) == expected);
                let [from, to] = [from, to].map(|id| id.map(Value::Text));
                told_here.extend((from != to).then_some((
                    EventKind::Edited,
                    Some(field),
                    from,
                    to,
                )));
            }
            (own.now.title, own.now.summary) = (is.now.title, is.now.summary);
            let had = content(old, &definition_of(old, id));
            let has = applied(&had, edit).unwrap();
            assert_eq!(content(world, &definition_of(world, id)), has);
            assert_eq!(added_versions, usize::from(had != has));
            if had != has {
                let from = was.now.version.now.map(Value::Version);
                let next = Ver::new(was.now.version.used + 1).unwrap();
                told_here.push((EventKind::Version, None, from, Some(Value::Version(next))));
                own.now.version = Version {
                    now: Some(next),
                    used: next.number(),
                };
                seen.insert("問いの版が増える".into());
            } else if edit.text.is_some() || edit.options.is_some() || edit.targets.is_some() {
                seen.insert("同じ内容で問いを直す".into());
            }
            let ties = links_of(old, id);
            let given: BTreeSet<Node> = match &edit.links {
                Some(all) => all.iter().copied().collect(),
                None => ties.clone(),
            };
            let link = |on: &Node| Some(Value::Obj((*on).into()));
            let gained: BTreeSet<Node> = given.difference(&ties).copied().collect();
            for on in &gained {
                links.insert((id, *on));
                told_here.push((EventKind::Link, None, None, link(on)));
                seen.insert("問いを結ぶ".into());
            }
            for on in ties.difference(&given) {
                links.remove(&(id, *on));
                told_here.push((EventKind::Link, None, link(on), None));
                seen.insert("問いを外す".into());
            }
            for origin in &edit.derived_from {
                let to = match origin.to {
                    Ref::Wmh(to, ..) => Some(Value::Obj(to)),
                    _ => None,
                };
                told_here.push((EventKind::Link, Some(Field::DerivedFrom), None, to));
            }
            if let Some(mark) = edit.person_only.filter(|on| *on != was.now.person_only) {
                let [from, to] = [was.now.person_only, mark].map(|on| Some(Value::Flag(on)));
                told_here.push((EventKind::Edited, None, from, to));
                own.now.person_only = mark;
                seen.insert(
                    if mark {
                        "印を付ける"
                    } else {
                        "印を外す"
                    }
                    .into(),
                );
            }
            let first = bits(&was.now.held.audience);
            let mut closed = joined(old, (request, agent), first, &gained, &edit.derived_from);
            let wrote = outcome.changes.iter().any(|change| match change {
                Change::Text(own) => ![Field::Reference, Field::Reason].contains(&own.field),
                _ => false,
            });
            let mut left = had.targets;
            let same = has.targets.iter().all(|to| {
                let at = left.iter().position(|own| own == to);
                at.map(|at| left.remove(at)).is_some()
            });
            if wrote || !same {
                closed = both(closed, told);
            }
            assert_eq!(bits(&is.now.held.audience), closed, "{op:?}");
            if closed != first {
                let [from, to] =
                    [&was, &is].map(|own| Some(Value::Audience(own.now.held.audience.clone())));
                told_here.push((EventKind::Visibility, None, from, to));
                warned.push(obj);
                seen.insert("問いを厳しくする".into());
            }
            turned.push((obj, is.now.held.audience.clone()));
            own.now.held.audience = is.now.held.audience.clone();
            own.now.held.rev.0 += u64::from(!told_here.is_empty());
            assert_eq!(changed, !told_here.is_empty());
            let version = own.now.version.now;
            history.extend(told_here.into_iter().map(|told| (obj, version, told)));
            objects.insert(obj, Object::Question(own));
            noted.push((obj, version, Decision::Edit, None));
        }
        Op::QuestionAnswer(answer) => {
            let (id, obj) = (answer.question, Obj::from(answer.question));
            let mut own = question(old, id);
            own.now.held.rev.0 += 1;
            let version = own.now.version.now;
            let [row] = answers else {
                panic!("{answers:?}")
            };
            let expected = Answer {
                id: row.id,
                question: id,
                version: version.unwrap(),
                kind: answer.kind,
                text: row.text,
                evidence: row.evidence.clone(),
                act,
            };
            assert_eq!(*row, expected);
            assert!(old.answers.iter().all(|own| own.id != row.id));
            assert_eq!(body(world, row.text), answer.text);
            check_grounds(world, obj, &row.evidence, &answer.evidence);
            let name = match answer.kind {
                AnswerKind::Counter => "質問返しをする",
                AnswerKind::Answer if own.now.person_only => "印のある問いに本人が答える",
                AnswerKind::Answer => "回答する",
            };
            seen.insert(name.into());
            history.push((obj, version, (EventKind::Answer, None, None, None)));
            objects.insert(obj, Object::Question(own));
            noted.push((obj, version, Decision::Answer, Some(row.id.0)));
            expected_answers = 1;
        }
        Op::QuestionWithdraw(turn) => {
            let obj = Obj::from(turn.question);
            let mut own = question(old, turn.question);
            let from = own.now.state;
            (own.now.state, own.now.deferred_until) = (QuestionState::Withdrawn, None);
            own.now.held.rev.0 += 1;
            let version = own.now.version.now;
            let turn = (
                EventKind::State,
                None,
                state(from),
                state(QuestionState::Withdrawn),
            );
            history.push((obj, version, turn));
            objects.insert(obj, Object::Question(own));
            noted.push((obj, version, Decision::Withdraw, None));
            let name = match from {
                QuestionState::Deferred => "保留の問いを取り下げる",
                _ => "問いを取り下げる",
            };
            seen.insert(name.into());
        }
        Op::QuestionConclude(conclude) => {
            for item in &conclude.items {
                let obj = Obj::from(item.question);
                let mut own = question(old, item.question);
                let (from, version) = (own.now.state, own.now.version.now);
                let old_target = item.for_old_target;
                let record = concluded_as(own.id, version.unwrap(), &item.answer, old_target);
                let reader = reader_of(request);
                let late = outdated(old, &targets_of(old, own.id), reader);
                let agreed = own.kind == QuestionKind::Decide && own.to != Some(act.decided_by);
                for (name, happened) in [
                    ("確定する", true),
                    ("まとめて確定する", conclude.items.len() > 1),
                    ("認めた相手が確定する", agreed),
                    ("確かめる問いを確定する", own.kind == QuestionKind::Fact),
                    ("印のある問いを本人が確定する", own.now.person_only),
                    ("保留の問いを確定する", from == QuestionState::Deferred),
                    ("古い版への答えとする", late.is_some_and(|count| count > 0)),
                    ("送れない対象のまま確定する", late.is_none()),
                ] {
                    seen.extend(happened.then(|| name.into()));
                }
                (own.now.state, own.now.deferred_until) = (QuestionState::Resolved, None);
                own.now.held.rev.0 += 1;
                let turn = (
                    EventKind::State,
                    None,
                    state(from),
                    state(QuestionState::Resolved),
                );
                history.push((obj, version, turn));
                objects.insert(obj, Object::Question(own));
                noted.push((obj, version, Decision::Conclude, Some(record)));
            }
        }
        Op::QuestionDefer(defer) => {
            let obj = Obj::from(defer.question);
            let mut own = question(old, defer.question);
            let until = question(world, own.id).now.deferred_until;
            assert_eq!(body(world, until.unwrap()), defer.condition);
            (own.now.state, own.now.deferred_until) = (QuestionState::Deferred, until);
            own.now.held.rev.0 += 1;
            let version = own.now.version.now;
            let [from, to] = [QuestionState::Open, QuestionState::Deferred].map(state);
            history.push((obj, version, (EventKind::State, None, from, to)));
            objects.insert(obj, Object::Question(own));
            noted.push((obj, version, Decision::Defer, None));
        }
        Op::QuestionReopen(turn) => {
            let (id, obj) = (turn.question, Obj::from(turn.question));
            let mut own = question(old, id);
            let from = own.now.state;
            let mut record = None;
            if from == QuestionState::Resolved {
                let ended = old.conclusions.iter().rfind(|own| own.question == id);
                let ended = ended.unwrap();
                assert_eq!(Some(ended.version), own.now.version.now);
                record = Some(ended.id.0);
                let next = Ver::new(own.now.version.used + 1).unwrap();
                let was = own.now.version.now.map(Value::Version);
                own.now.version = Version {
                    now: Some(next),
                    used: next.number(),
                };
                let told = (EventKind::Version, None, was, Some(Value::Version(next)));
                history.push((obj, Some(next), told));
                assert_eq!(definition_of(world, id), definition_of(old, id));
                let agreed = own.to.is_some_and(|to| to != act.decided_by);
                let agreed = agreed && own.kind == QuestionKind::Decide;
                seen.extend(agreed.then(|| "認めた相手が再開する".into()));
            }
            assert_eq!(added_versions, usize::from(record.is_some()));
            (own.now.state, own.now.deferred_until) = (QuestionState::Open, None);
            own.now.held.rev.0 += 1;
            let version = own.now.version.now;
            let told = (
                EventKind::State,
                None,
                state(from),
                state(QuestionState::Open),
            );
            history.push((obj, version, told));
            objects.insert(obj, Object::Question(own));
            noted.push((obj, version, Decision::Reopen, record));
            seen.insert(format!("{from:?}から再開する"));
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(rows.count(), 0);
    assert_eq!(answers.len(), expected_answers);
    let now: BTreeSet<_> = world.question_links.iter().copied().collect();
    assert_eq!((now.len(), &now), (world.question_links.len(), &links));

    // WMH-7：ほかの対象は、値と、そのための更新番号のほかは変わらない。Taskの状態も、任せた相手も同じ
    check_values(world, old, &turned, false, None);
    let mut items: BTreeSet<_> = noted.iter().map(|own| own.0).collect();
    for (obj, is) in &world.objects {
        let mut expected = objects.remove(obj).unwrap();
        if !items.contains(obj) && is.audience() != expected.audience() {
            *expected.audience_mut().unwrap() = is.audience().unwrap().clone();
            expected.rev_mut().0 += 1;
            items.extend(shown(old, *obj, reader_of(request)).then_some(*obj));
        }
        assert_eq!(*is, expected, "{op:?}");
    }
    assert!(objects.is_empty());
    assert_eq!(
        (&world.handed, &world.entrusted),
        (&old.handed, &old.entrusted)
    );
    let returned: Vec<Obj> = outcome.items.iter().map(|own| own.obj).collect();
    assert_eq!(
        (returned.len(), returned.iter().copied().collect()),
        (items.len(), items)
    );
    for item in &outcome.items {
        let own = &world.objects[&item.obj];
        let made = !old.objects.contains_key(&item.obj);
        assert_eq!(
            (item.rev, item.version, item.made),
            (own.rev(), flow::version_of(own), made)
        );
    }
    let warnings = others(outcome).iter().map(|own| (own.code, own.obj));
    let expected = warned
        .iter()
        .map(|obj| (WarningCode::StricterApplied, Some((*obj, None))));
    assert!(warnings.eq(expected), "{:?}", outcome.warnings);

    // 履歴と理由
    let reasons = outcome.changes.iter().filter_map(|change| match change {
        Change::Text(own) if own.field == Field::Reason => Some((own.id, own.body.clone())),
        _ => None,
    });
    let reasons: Vec<_> = reasons.collect();
    let given = match op {
        Op::QuestionWithdraw(turn) | Op::QuestionReopen(turn) => Some(turn.reason.clone()),
        Op::QuestionDefer(defer) => defer.reason.as_deref().and_then(filled),
        _ => None,
    };
    assert!(reasons.iter().map(|own| own.1.clone()).eq(given));
    let mine: BTreeSet<Obj> = noted.iter().map(|own| own.0).collect();
    let mut happened = Vec::new();
    for change in &outcome.changes {
        let Change::Event(own) = change else { continue };
        if !mine.contains(&own.obj) {
            assert_eq!(own.kind, EventKind::Visibility);
            continue;
        }
        let reason = reasons.first().map(|own| own.0);
        assert_eq!(own.reason, reason);
        let row = (own.kind, own.field, own.from.clone(), own.to.clone());
        happened.push((own.obj, own.version, row));
    }
    assert_eq!(happened.len(), history.len(), "{happened:?} {history:?}");
    assert!(
        history.iter().all(|own| happened.contains(own)),
        "{happened:?} {history:?}"
    );

    // WMH-25：代理の記録は、問いごとに一つ。回答では、その回答を指す
    let expected = noted
        .into_iter()
        .filter(|_| changed && act.by != act.decided_by)
        .collect::<Vec<_>>();
    assert_eq!(proxies(outcome), expected, "{op:?}");
}

// ---- 場面 ----

/// `to` への、決める問い。
pub fn decide_by(to: ActorId) -> QuestionDraft {
    QuestionDraft {
        kind: QuestionKind::Decide,
        to: Some(to),
        title: "題".into(),
        summary: None,
        text: "問い".into(),
        options: vec![],
        recommended: None,
        recommended_reason: None,
        targets: vec![],
        links: vec![],
        person_only: false,
        requester: None,
        ai: None,
        external: None,
        derived_from: vec![],
        conclusion: None,
    }
}

pub fn ask_one(own: QuestionDraft) -> Op {
    Op::QuestionAsk(QuestionAsk {
        group_title: None,
        questions: vec![own],
    })
}

fn choices(all: &[&str]) -> Vec<OptionInput> {
    let all = all.iter().map(|label| OptionInput {
        label: (*label).into(),
        text: None,
    });
    all.collect()
}

pub fn asked(world: &mut World, who: ActorId, own: QuestionDraft) -> QuestionId {
    QuestionId(world.run(&by(who), &ask_one(own)).items[0].obj.id)
}

/// 何も変えない編集。
pub fn edit_question(question: QuestionId) -> QuestionEdit {
    QuestionEdit {
        question,
        expect: None,
        title: None,
        summary: None,
        text: None,
        options: None,
        recommended: None,
        recommended_reason: None,
        targets: None,
        links: None,
        person_only: None,
        derived_from: vec![],
    }
}

fn mark(question: QuestionId, person_only: bool) -> Op {
    Op::QuestionEdit(QuestionEdit {
        person_only: Some(person_only),
        ..edit_question(question)
    })
}

fn reword(question: QuestionId, text: &str) -> Op {
    Op::QuestionEdit(QuestionEdit {
        text: Some(text.into()),
        ..edit_question(question)
    })
}

fn answer(question: QuestionId, kind: AnswerKind) -> Op {
    Op::QuestionAnswer(QuestionAnswer {
        question,
        expect: None,
        kind,
        text: "答え".into(),
        evidence: vec![],
    })
}

fn withdraw(question: QuestionId) -> Op {
    Op::QuestionWithdraw(QuestionTurn {
        question,
        expect: None,
        reason: "理由".into(),
    })
}

fn set_state(world: &mut World, id: QuestionId, state: QuestionState) {
    let Some(Object::Question(own)) = world.objects.get_mut(&id.into()) else {
        panic!()
    };
    own.now.state = state;
}

fn close(world: &mut World, obj: Obj, name: &str) {
    let own = world.objects.get_mut(&obj).unwrap();
    own.audience_mut().unwrap().ai = deny(name);
}

pub fn proxies(outcome: &Outcome) -> Vec<(Obj, Option<Ver>, Decision, Option<Ulid>)> {
    let all = outcome.changes.iter().filter_map(|change| match change {
        Change::Add(Fixed::Proxy(own)) => Some((own.obj, own.version, own.decision, own.record)),
        _ => None,
    });
    all.collect()
}

/// `contracts/wmh-io/examples` の `question-ask`、`question-edit`、`question-answer`、`question-withdraw`。
#[test]
fn answers_look_like_the_examples() {
    let (mut world, [user, _, lead, worker, _]) = team_of_five();
    let row = |own: &Item| {
        let version = own.version.map(Ver::number);
        (own.state.name(), version, own.rev.0, own.made)
    };
    let task = world.put_fixed_task(lead, Some(worker), TaskState::InProgress);
    let own = QuestionDraft {
        options: choices(&["知らせる", "知らせない"]),
        recommended: Some(1),
        recommended_reason: Some("気付けるため".into()),
        links: vec![Node::Task(task)],
        ..decide_by(user)
    };
    let outcome = world.run(&by(worker), &ask_one(own.clone()));
    assert_eq!(
        outcome.items.iter().map(row).collect::<Vec<_>>(),
        [("open", Some(1), 1, true)]
    );
    let id = QuestionId(outcome.items[0].obj.id);
    // 質問した側は、省けば操作した人
    let held = question(&world, id).now.held;
    assert_eq!((held.requester, held.owner), (Some(worker), worker));
    assert_eq!(world.question_links, [(id, Node::Task(task))]);

    let both = Op::QuestionAsk(QuestionAsk {
        group_title: Some("組の題".into()),
        questions: vec![own.clone(), decide_by(user)],
    });
    let outcome = world.run(&by(worker), &both);
    let rows: Vec<_> = outcome.items.iter().map(row).collect();
    assert_eq!(rows, [("open", Some(1), 1, true); 2]);
    let [first, second] = [0, 1].map(|at| {
        let id = QuestionId(outcome.items[at].obj.id);
        question(&world, id).group.unwrap()
    });
    assert_eq!(first, second);
    assert_eq!(body(&world, world.groups[&first]), "組の題");

    let edit = QuestionEdit {
        options: Some(choices(&["いちばん上", "いちばん下"])),
        recommended: Some(2),
        ..edit_question(id)
    };
    let outcome = world.run(&by(worker), &Op::QuestionEdit(edit));
    assert_eq!(row(&outcome.items[0]), ("open", Some(2), 2, false));
    let outcome = world.run(&by(user), &answer(id, AnswerKind::Counter));
    assert_eq!(row(&outcome.items[0]), ("open", Some(2), 3, false));
    let outcome = world.run(&by(worker), &withdraw(id));
    assert_eq!(row(&outcome.items[0]), ("withdrawn", Some(2), 4, false));
    assert_eq!(outcome.items.len(), 1);
}

/// 3章の表：問いの文、宛先、組の題が要る。合わない選択肢の番号と、結べない相手を断る。
#[test]
fn what_a_question_needs() {
    let (mut world, [user, other, _, worker, automation]) = team_of_five();
    let own = decide_by(user);
    let doc = world.put_doc(user);
    let blank = |edit: &dyn Fn(&mut QuestionDraft)| {
        let mut own = own.clone();
        edit(&mut own);
        ask_one(own)
    };
    let missing = [
        (blank(&|own| own.text = " ".into()), Input::Text),
        (blank(&|own| own.title = " ".into()), Input::Title),
        (blank(&|own| own.to = None), Input::To),
        (
            blank(&|own| own.options = choices(&["一", " "])),
            Input::Options,
        ),
        (
            Op::QuestionAsk(QuestionAsk {
                group_title: None,
                questions: vec![own.clone(), own.clone()],
            }),
            Input::GroupTitle,
        ),
        (
            Op::QuestionAsk(QuestionAsk {
                group_title: Some("題".into()),
                questions: vec![],
            }),
            Input::Questions,
        ),
    ];
    for (op, input) in missing {
        let reject = refused(world.decide(&by(worker), &op));
        assert_eq!(
            (reject.code(), reject.missing()),
            (Code::InvalidInput, vec![input])
        );
    }
    let two = choices(&["一", "二"]);
    for (op, input) in [
        (blank(&|own| own.recommended = Some(1)), Input::Recommended),
        (
            blank(&|own| (own.options, own.recommended) = (two.clone(), Some(0))),
            Input::Recommended,
        ),
        (
            blank(&|own| (own.options, own.recommended) = (two.clone(), Some(3))),
            Input::Recommended,
        ),
        (blank(&|own| own.links = vec![Node::Doc(doc)]), Input::Links),
        (
            blank(&|own| own.targets = vec![Ref::Wmh(doc.into(), None, None)]),
            Input::Targets,
        ),
        // 自動処理は答えられず、質問した側にもなれない
        (blank(&|own| own.to = Some(automation)), Input::To),
        (
            blank(&|own| own.requester = Some(automation)),
            Input::Requester,
        ),
    ] {
        assert_eq!(
            why(world.decide(&by(worker), &op)).0,
            Reason::Unfit(input),
            "{op:?}"
        );
    }
    assert_eq!(
        why(world.decide(&by(automation), &ask_one(own.clone()))).0,
        Reason::AutomationCannotDecide
    );
    // 確かめる問いは、宛先を省ける
    let fact = QuestionDraft {
        kind: QuestionKind::Fact,
        to: None,
        ..own.clone()
    };
    world.run(&by(worker), &ask_one(fact));
    let retire = ActorEdit {
        state: Some(Life::Retired),
        ..edit_actor(other)
    };
    world.run(&by(user), &Op::ActorEdit(retire));
    let got = world.decide(&by(worker), &ask_one(decide_by(other)));
    assert_eq!(why(got), (Reason::RetiredActor, vec![other.into()]));
}

/// WMH-13：定義を直すと次の版になる。同じ内容、題、要点、結び付き、印だけなら、版は増えない。
#[test]
fn wmh_13_only_a_new_definition_makes_a_version() {
    let (mut world, [user, _, _, worker, _]) = team_of_five();
    let doc = world.put_doc(user);
    let goal = world.put_goal(user, &[]);
    let target = Ref::Wmh(doc.into(), Ver::new(1), None);
    let two = choices(&["一", "二"]);
    let own = QuestionDraft {
        options: two.clone(),
        recommended: Some(1),
        recommended_reason: Some("理由".into()),
        targets: vec![target.clone()],
        ..decide_by(user)
    };
    let id = asked(&mut world, worker, own);
    let first = definition_of(&world, id);
    let base = edit_question(id);
    let number = |world: &World| question(world, id).now.version.now.unwrap().number();
    for edit in [
        QuestionEdit {
            text: Some("問い".into()),
            options: Some(two.clone()),
            recommended: Some(1),
            recommended_reason: Some("理由".into()),
            targets: Some(vec![target.clone()]),
            ..base.clone()
        },
        QuestionEdit {
            title: Some("別の題".into()),
            summary: Some("要点".into()),
            ..base.clone()
        },
        QuestionEdit {
            links: Some(vec![Node::Goal(goal)]),
            ..base.clone()
        },
        QuestionEdit {
            person_only: Some(true),
            ..base.clone()
        },
    ] {
        world.run(&by(worker), &Op::QuestionEdit(edit));
        assert_eq!(
            (number(&world), definition_of(&world, id)),
            (1, first.clone())
        );
    }
    let now = question(&world, id).now;
    assert_eq!((now.held.rev, now.person_only), (Rev(4), true));
    for (at, edit) in [
        QuestionEdit {
            text: Some("別の問い".into()),
            ..base.clone()
        },
        QuestionEdit {
            options: Some(choices(&["二", "一"])),
            recommended: Some(2),
            ..base.clone()
        },
        QuestionEdit {
            recommended: Some(1),
            ..base.clone()
        },
        QuestionEdit {
            recommended_reason: Some(" ".into()),
            ..base.clone()
        },
        QuestionEdit {
            targets: Some(vec![]),
            ..base.clone()
        },
    ]
    .into_iter()
    .enumerate()
    {
        world.run(&by(worker), &Op::QuestionEdit(edit));
        assert_eq!(number(&world), at as u64 + 2);
    }
    // 前の版は、そのまま残る
    assert_eq!(world.question_versions[&(id, Ver::new(1).unwrap())], first);
    let last = definition_of(&world, id);
    assert_eq!((last.recommended, last.recommended_reason), (Some(1), None));
    assert_eq!(last.targets, []);
}

/// 選択肢を変えると、番号の指すものが変わる。推奨を渡し直さなければ断る。選択肢をなくせば、推奨もなくなる。
#[test]
fn a_recommendation_follows_its_options() {
    let (mut world, [user, _, _, worker, _]) = team_of_five();
    let own = QuestionDraft {
        options: choices(&["一", "二"]),
        recommended: Some(2),
        recommended_reason: Some("理由".into()),
        ..decide_by(user)
    };
    let id = asked(&mut world, worker, own);
    let replace = |options: &[&str], recommended| {
        Op::QuestionEdit(QuestionEdit {
            options: Some(choices(options)),
            recommended,
            ..edit_question(id)
        })
    };
    let got = world.decide(&by(worker), &replace(&["一", "三"], None));
    let reject = refused(got);
    assert_eq!(reject.missing(), [Input::Recommended]);
    let got = world.decide(&by(worker), &replace(&["一"], Some(2)));
    assert_eq!(why(got).0, Reason::Unfit(Input::Recommended));
    // 同じ選択肢なら、渡し直さなくてよい
    world.run(&by(worker), &replace(&["一", "二"], None));
    world.run(&by(worker), &replace(&[], None));
    let now = definition_of(&world, id);
    assert_eq!((now.recommended, now.recommended_reason), (None, None));
}

/// WMH-18、4章：答え、直し、取り下げられるのは、終結も取り下げもしていない問い。題と要点は、後でも直せる。
#[test]
fn wmh_18_what_each_state_allows() {
    use QuestionState::*;
    for state in QuestionState::ALL.iter().copied() {
        let (mut world, [user, _, _, worker, _]) = team_of_five();
        let id = asked(&mut world, worker, decide_by(user));
        set_state(&mut world, id, state);
        let open = matches!(state, Open | Deferred);
        let retitle = QuestionEdit {
            title: Some("別".into()),
            ..edit_question(id)
        };
        for (who, op, allowed) in [
            (worker, reword(id, "別"), open),
            (worker, mark(id, true), open),
            (user, answer(id, AnswerKind::Answer), open),
            (worker, withdraw(id), open),
            (worker, Op::QuestionEdit(retitle), true),
        ] {
            let mut world = world.clone();
            let got = world.decide(&by(who), &op);
            if !allowed {
                assert_eq!(
                    why(got),
                    (Reason::WrongState, vec![id.into()]),
                    "{state:?} {op:?}"
                );
                continue;
            }
            world.run(&by(who), &op);
            let now = question(&world, id).now.state;
            let expected = match op {
                Op::QuestionWithdraw(_) => Withdrawn,
                _ => state,
            };
            assert_eq!(now, expected);
        }
    }
}

/// 3章の表：直し、取り下げるのは質問した側だけ。答えるのは誰でもよい。
#[test]
fn wmh_8_the_asker_keeps_the_question() {
    let (mut world, [user, other, lead, worker, automation]) = team_of_five();
    let own = QuestionDraft {
        requester: Some(lead),
        ..decide_by(user)
    };
    // 質問した側は依頼者で、起票した人ではない
    let id = asked(&mut world, worker, own);
    for op in [reword(id, "別"), withdraw(id), mark(id, true)] {
        assert!(world.decide(&by(lead), &op).is_ok());
        for who in [user, other, worker] {
            assert_eq!(why(world.decide(&by(who), &op)).0, Reason::NotAsker);
        }
    }
    for who in [user, other, lead, worker] {
        for kind in [AnswerKind::Answer, AnswerKind::Counter] {
            assert!(world.decide(&by(who), &answer(id, kind)).is_ok());
        }
    }
    for op in [
        reword(id, "別"),
        withdraw(id),
        answer(id, AnswerKind::Answer),
    ] {
        let got = world.decide(&by(automation), &op);
        assert_eq!(why(got).0, Reason::AutomationCannotDecide);
    }
}

/// 5章、WMH-21、25：「本人が答える」印を付けるのは質問した側、外すのは宛先だけ。どちらも、代理では外せず、
/// 答えられない。
#[test]
fn wmh_21_25_only_the_asked_person_answers_a_marked_question() {
    let (mut world, [user, other, _, worker, _]) = team_of_five();
    let own = QuestionDraft {
        person_only: true,
        ..decide_by(user)
    };
    let id = asked(&mut world, worker, own);
    let told = answer(id, AnswerKind::Answer);
    for who in [other, worker] {
        assert_eq!(why(world.decide(&by(who), &told)).0, Reason::NotAsked);
        assert_eq!(
            why(world.decide(&by(who), &mark(id, false))).0,
            Reason::NotAsked
        );
    }
    for op in [&told, &mark(id, false)] {
        let reject = refused(world.decide(&proxy(worker, user), op));
        assert_eq!(
            (reject.code(), reject.rule()),
            (Code::NeedsPerson, Some(25))
        );
        assert!(world.decide(&by(user), op).is_ok());
    }
    // 質問返しは、答えではない
    assert!(
        world
            .decide(&proxy(worker, user), &answer(id, AnswerKind::Counter))
            .is_ok()
    );
    // 宛先は、印のほかは直せない
    let both = QuestionEdit {
        text: Some("別".into()),
        person_only: Some(false),
        ..edit_question(id)
    };
    for who in [user, worker] {
        assert!(
            world
                .decide(&by(who), &Op::QuestionEdit(both.clone()))
                .is_err()
        );
    }
    // もう付いている印を、付け直すのは質問した側
    assert!(world.decide(&by(worker), &mark(id, true)).is_ok());
    world.run(&by(user), &mark(id, false));
    assert!(!question(&world, id).now.person_only);
    // 印がなければ、代理でも答えられる
    world.run(&proxy(worker, user), &told);
}

/// WMH-14、25：回答も質問返しも、今の版に結び付く。問いは未解決のまま残る。代理の記録は回答を指す。
#[test]
fn wmh_14_an_answer_leaves_the_question_open() {
    let (mut world, [user, _, _, worker, _]) = team_of_five();
    let id = asked(&mut world, worker, decide_by(user));
    world.run(&by(worker), &reword(id, "別の問い"));
    let doc = world.put_doc(user);
    for kind in [AnswerKind::Counter, AnswerKind::Answer] {
        let own = QuestionAnswer {
            question: id,
            expect: None,
            kind,
            text: "答え".into(),
            evidence: vec![Ref::Wmh(doc.into(), Ver::new(1), None)],
        };
        let outcome = world.run(&proxy(worker, user), &Op::QuestionAnswer(own));
        let row = world.answers.last().unwrap().clone();
        assert_eq!(
            (row.question, row.kind, row.version),
            (id, kind, Ver::new(2).unwrap())
        );
        assert_eq!(row.act.decided_by, user);
        assert_eq!(world.refs[&row.evidence[0]].1, Role::Evidence);
        let expected = (id.into(), Ver::new(2), Decision::Answer, Some(row.id.0));
        assert_eq!(proxies(&outcome), [expected]);
        assert_eq!(question(&world, id).now.state, QuestionState::Open);
    }
}

/// 3章「依存と待つ理由」：待っている問いを取り下げたら、待つ側に見直しが必要になる。解けた扱いにはしない。
#[test]
fn wmh_15_a_withdrawn_question_needs_a_review() {
    let (mut world, [user, _, _, worker, _]) = team_of_five();
    let task = world.put_fixed_task(user, Some(worker), TaskState::InProgress);
    let own = QuestionDraft {
        links: vec![Node::Task(task)],
        ..decide_by(user)
    };
    let id = asked(&mut world, worker, own);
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
    let held = vec![(Waiting::Question(id), true)];
    let now = |world: &World| standing(world, task).unwrap();
    for op in [
        answer(id, AnswerKind::Counter),
        answer(id, AnswerKind::Answer),
    ] {
        world.run(&by(user), &op);
        assert_eq!(
            (now(&world).waiting, now(&world).review),
            (held.clone(), vec![])
        );
    }
    let before = task_of(&world, task);
    world.run(&by(worker), &withdraw(id));
    let after = now(&world);
    assert_eq!(
        (after.waiting, after.review),
        (held, vec![Review::QuestionWithdrawn(id)])
    );
    assert_eq!(task_of(&world, task), before);
    let got = world.decide(&by(worker), &runs::start(task));
    assert_eq!(why(got), (Reason::StillWaiting, vec![id.into()]));
}

fn task_of(world: &World, id: TaskId) -> Task {
    self::task(world, id)
}

/// WMH-13：対象の参照は、起票でも編集でも、その問いから、対象として、渡した相手と版を指す。
#[test]
fn wmh_13_targets_are_referred_to_as_targets() {
    let (mut world, [user, _, _, worker, _]) = team_of_five();
    let [first, second] = [0; 2].map(|_| world.put_doc(user));
    let to = |doc: DocId| Ref::Wmh(doc.into(), Ver::new(1), None);
    let own = QuestionDraft {
        targets: vec![to(first)],
        ..decide_by(user)
    };
    let id = asked(&mut world, worker, own);
    let edit = QuestionEdit {
        targets: Some(vec![to(second), to(first)]),
        ..edit_question(id)
    };
    world.run(&by(worker), &Op::QuestionEdit(edit));
    for (version, expected) in [(1, vec![first]), (2, vec![second, first])] {
        let targets = &world.question_versions[&(id, Ver::new(version).unwrap())].targets;
        assert_eq!(targets.len(), expected.len());
        for (target, doc) in targets.iter().zip(expected) {
            let row = (
                id.into(),
                Role::Target,
                Ref::Wmh(doc.into(), Ver::new(1), None),
            );
            assert_eq!(world.refs[target], row);
        }
    }
}

/// WMH-26、33：値は、指定、結んだGoalとTask、元、会話の値の、最も厳しいもの。後から結んでも厳しくなる。
#[test]
fn wmh_26_33_a_question_is_as_closed_as_what_it_is_tied_to() {
    let (mut world, [user, _, _, worker, _]) = team_of_five();
    let goal = world.put_goal(user, &[]);
    let task = world.put_fixed_task(user, Some(worker), TaskState::InProgress);
    let secret = world.put_doc(user);
    for (obj, name) in [
        (Obj::from(goal), "a"),
        (task.into(), "b"),
        (secret.into(), "c"),
    ] {
        close(&mut world, obj, name);
    }
    let mut request = by(worker);
    request.given.reader_arg = Some(Reader::Ai(provider("claude")));
    request.conversation = Conversation::Value(deny("d"));
    let own = QuestionDraft {
        links: vec![Node::Goal(goal)],
        derived_from: vec![Origin {
            to: Ref::Wmh(secret.into(), None, None),
            audience: None,
        }],
        ..decide_by(user)
    };
    let outcome = world.run(&request, &ask_one(own));
    let id = QuestionId(outcome.items[0].obj.id);
    let ai = |world: &World| question(world, id).now.held.audience.ai;
    let all = |names: &[&str]| {
        let all = names.iter().map(|name| (provider(name), Permission::Deny));
        Ai::new(Permission::Allow, all.collect())
    };
    assert_eq!(ai(&world), all(&["a", "c", "d"]));
    let warning = Warning {
        code: WarningCode::StricterApplied,
        obj: Some((id.into(), None)),
    };
    assert_eq!(outcome.warnings, [warning]);
    // 結び直すと厳しくなり、外しても緩まない
    request.conversation = Conversation::NotGiven;
    let tie = QuestionEdit {
        links: Some(vec![Node::Task(task)]),
        ..edit_question(id)
    };
    let outcome = world.run(&request, &Op::QuestionEdit(tie));
    assert_eq!(ai(&world), all(&["a", "b", "c", "d"]));
    let links = outcome.changes.iter().filter_map(|change| match change {
        Change::Event(own) if own.kind == EventKind::Link => {
            Some((own.obj, own.from.clone(), own.to.clone()))
        }
        _ => None,
    });
    let value = |obj: Obj| Some(Value::Obj(obj));
    let expected = [
        (id.into(), None, value(task.into())),
        (id.into(), value(goal.into()), None),
    ];
    assert_eq!(links.collect::<Vec<_>>(), expected);

    // 答えの文章は、それだけの値を持ち、問いの値は変わらない
    request.conversation = Conversation::Value(deny("e"));
    let before = ai(&world);
    world.run(&request, &answer(id, AnswerKind::Counter));
    assert_eq!(ai(&world), before);
    let text = &world.texts[&world.answers.last().unwrap().text];
    assert_eq!(text.audience.as_ref().unwrap().ai, deny("e"));
}

/// 組の題は、組のどの問いも送れる相手にだけ送れる。最初の問いに書く。
#[test]
fn a_group_title_is_as_closed_as_every_question() {
    let (mut world, [user, _, _, worker, _]) = team_of_five();
    let of = |name: Option<&str>| QuestionDraft {
        ai: name.map(deny),
        ..decide_by(user)
    };
    for names in [
        [None, Some("a")],
        [Some("a"), None],
        [None, None],
        [Some("a"), Some("b")],
    ] {
        let op = Op::QuestionAsk(QuestionAsk {
            group_title: Some("組の題".into()),
            questions: names.map(of).into(),
        });
        let outcome = world.run(&by(worker), &op);
        let first = outcome.items[0].obj;
        let group = question(&world, QuestionId(first.id)).group.unwrap();
        let text = &world.texts[&world.groups[&group]];
        assert_eq!((text.of, text.field), (first, Field::GroupTitle));
        let closed = names
            .iter()
            .flatten()
            .map(|name| (provider(name), Permission::Deny));
        let expected = Ai::new(Permission::Allow, closed.collect());
        assert_eq!(text.audience.as_ref().unwrap().ai, expected, "{names:?}");
    }
    // どの問いも外に出せるなら、題も出せる
    for (last, expected) in [
        (External::Public, External::Public),
        (External::None, External::None),
    ] {
        let open = |external| QuestionDraft {
            external: Some(external),
            ..decide_by(user)
        };
        let op = Op::QuestionAsk(QuestionAsk {
            group_title: Some("組の題".into()),
            questions: vec![open(External::Public), open(last)],
        });
        let outcome = world.run(&by(worker), &op);
        let group = question(&world, QuestionId(outcome.items[0].obj.id)).group;
        let text = &world.texts[&world.groups[&group.unwrap()]];
        assert_eq!(text.audience.as_ref().unwrap().external, expected);
    }
}

/// WMH-17：読めない宛先、対象、結ぶ相手、外す相手、根拠があれば断る。
#[test]
fn wmh_17_what_a_question_names_is_read_first() {
    let (mut world, [user, _, _, worker, _]) = team_of_five();
    let [goal, hidden] = [0; 2].map(|_| world.put_goal(user, &[]));
    let doc = world.put_doc(user);
    let own = QuestionDraft {
        links: vec![Node::Goal(goal)],
        ..decide_by(user)
    };
    let id = asked(&mut world, worker, own.clone());
    for obj in [Obj::from(goal), hidden.into(), doc.into()] {
        close(&mut world, obj, "codex");
    }
    let target = Ref::Wmh(doc.into(), Ver::new(1), None);
    let edit = |links: Option<Vec<Node>>, targets| {
        Op::QuestionEdit(QuestionEdit {
            links,
            targets,
            ..edit_question(id)
        })
    };
    let told = QuestionAnswer {
        question: id,
        expect: None,
        kind: AnswerKind::Answer,
        text: "答え".into(),
        evidence: vec![target.clone()],
    };
    let by_target = QuestionDraft {
        targets: vec![target.clone()],
        ..decide_by(user)
    };
    for (op, obj) in [
        (ask_one(own), Obj::from(goal)),
        (ask_one(by_target), doc.into()),
        (edit(Some(vec![]), None), goal.into()),
        (edit(Some(vec![Node::Goal(goal)]), None), goal.into()),
        (edit(None, Some(vec![target])), doc.into()),
        (Op::QuestionAnswer(told), doc.into()),
    ] {
        let got = world.decide(&by(worker), &op);
        assert_eq!(why(got), (Reason::Withheld, vec![obj]), "{op:?}");
    }
    let nobody = ActorId(Ulid::from_bits(5));
    let got = world.decide(&by(worker), &ask_one(decide_by(nobody)));
    assert_eq!(why(got), (Reason::NotFound, vec![nobody.into()]));
}

/// WMH-25：組を代理で尋ねると、問いごとに、確かめを待つ記録が一つ残る。
#[test]
fn wmh_25_a_proxied_group_is_noted_for_each_question() {
    let (mut world, [user, _, _, worker, _]) = team_of_five();
    let op = Op::QuestionAsk(QuestionAsk {
        group_title: Some("組の題".into()),
        questions: vec![decide_by(user), decide_by(worker)],
    });
    let outcome = world.run(&proxy(worker, user), &op);
    let expected = outcome
        .items
        .iter()
        .map(|own| (own.obj, own.version, Decision::Register, None));
    assert_eq!(proxies(&outcome), expected.collect::<Vec<_>>());
    let id = QuestionId(outcome.items[0].obj.id);
    let outcome = world.run(&proxy(worker, user), &answer(id, AnswerKind::Counter));
    assert_eq!(proxies(&outcome).len(), 1);
}
