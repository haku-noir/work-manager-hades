//! 問いの組、版、結び付き、回答と質問返し、確定と再開、問いを待つ理由。規則にまだ操作がないので、手で
//! 作った変更を当てる。

use wmh_rules::View;
use wmh_rules::change::{Change, Event, EventKind, Field, State, Value};
use wmh_rules::ids::*;
use wmh_rules::refs::Ref;
use wmh_rules::rows::*;

mod both;

use both::desk::*;

/// 名前と、正しい変更の変え方
type Swap<'a> = (&'a str, Box<dyn Fn(&mut Vec<Change>) + 'a>);

fn refuse_each(desk: &mut Desk, right: &[Change], swaps: Vec<Swap>) {
    for (name, swap) in swaps {
        let mut wrong = right.to_vec();
        swap(&mut wrong);
        assert_ne!(wrong, right, "{name}");
        desk.refuse_all(name, &wrong);
    }
}

fn question(desk: &Desk, id: QuestionId) -> Question {
    match &desk.both.world.objects[&id.into()] {
        Object::Question(own) => own.clone(),
        other => panic!("{other:?}"),
    }
}

fn thread(turn: u32) -> Ref<TextId> {
    let own = Ref::parse(&format!(
        "acz:thread/01QAP30VM0P3WHJWZ8S2GTZJ0Y#turn={turn}"
    ));
    own.unwrap().map(|own| panic!("{own}"))
}

fn refer(desk: &mut Desk, from: QuestionId, role: Role, to: Ref<TextId>) -> (RefId, Change) {
    let (id, from) = (RefId(desk.both.id()), from.into());
    (id, Change::Add(Fixed::Ref { id, from, role, to }))
}

/// 二つの選択肢のある定義。返すのは、文章の変更も
fn define(desk: &mut Desk, id: QuestionId, targets: Vec<RefId>) -> (QuestionDef, Vec<Change>) {
    let [text, reason, one, two, more] = [
        Field::QuestionText,
        Field::RecommendedReason,
        Field::OptionLabel,
        Field::OptionLabel,
        Field::OptionText,
    ]
    .map(|field| desk.text(id, field));
    let choice = |label: &(TextId, Change), text| Choice {
        label: label.0,
        text,
    };
    let def = QuestionDef {
        text: text.0,
        options: vec![choice(&one, None), choice(&two, Some(more.0))],
        recommended: Some(2),
        recommended_reason: Some(reason.0),
        targets,
    };
    (def, vec![text.1, reason.1, one.1, two.1, more.1])
}

/// 最初の管理者への、決める問い。文章、定義、版、対象、結び付きの順
fn asking(desk: &mut Desk, group: Option<GroupId>) -> (QuestionId, QuestionDef, Vec<Change>) {
    let id = QuestionId(desk.both.id());
    let doc = desk.both.world.nodes[5].into();
    let (target, refer) = refer(desk, id, Role::Target, Ref::Wmh(doc, Some(ver(1)), None));
    let (def, mut changes) = define(desk, id, vec![target]);
    let (title, text) = desk.text(id, Field::Title);
    let act = desk.goal.made;
    let own = Question {
        id,
        kind: QuestionKind::Decide,
        to: Some(desk.both.world.actors[0]),
        group,
        made: act,
        now: QuestionNow {
            held: Held {
                rev: Rev(1),
                ..desk.goal.now.held.clone()
            },
            title,
            summary: None,
            state: QuestionState::Open,
            version: Version {
                now: Some(ver(1)),
                used: 1,
            },
            person_only: false,
            deferred_until: None,
        },
    };
    let version = Fixed::QuestionVersion {
        question: id,
        version: ver(1),
        def: def.clone(),
        act,
    };
    let on = Node::Task(desk.task.id);
    changes.extend([
        text,
        refer,
        Change::Add(version),
        Change::Make(Object::Question(own)),
        Change::Link(Edge::Question { question: id, on }),
    ]);
    (id, def, changes)
}

fn ask(desk: &mut Desk) -> QuestionId {
    let (id, _, changes) = asking(desk, None);
    desk.hand(&changes);
    id
}

/// 今の状態を置き換える変更。状態か版が変わるなら、履歴も付ける
fn moving(desk: &Desk, id: QuestionId, edit: impl FnOnce(&mut QuestionNow)) -> Vec<Change> {
    let old = question(desk, id).now;
    let mut now = old.clone();
    now.held.rev.0 += 1;
    edit(&mut now);
    let [from, to] = [old.state, now.state].map(State::Question);
    let turn = turned(EventKind::State, id, from, to);
    let version = new_version(id, old.version.now, now.version.now);
    let mut all = vec![Change::Put(Row::Question(id, now))];
    all.extend((from != to).then_some(turn));
    all.extend(version);
    all
}

/// 代理なら付ける、確かめを待つ記録
fn noted(
    desk: &mut Desk,
    id: QuestionId,
    at: u32,
    decision: Decision,
    record: Ulid,
) -> Option<Change> {
    let (by, decided_by) = desk.acting();
    let own = ProxyId(desk.both.id());
    (by != decided_by).then(|| {
        let row = proxied(&desk.task, decision, record, desk.goal.made);
        Change::Add(Fixed::Proxy(Proxy {
            id: own,
            obj: id.into(),
            version: Some(ver(at)),
            ..row
        }))
    })
}

fn current(desk: &Desk, id: QuestionId) -> u32 {
    question(desk, id).now.version.now.unwrap().number()
}

/// 回答か質問返しの変更。文章、根拠、行、今の状態、履歴の順
fn answering(desk: &mut Desk, id: QuestionId, kind: AnswerKind) -> Vec<Change> {
    let (text, change) = desk.text(id, Field::Answer);
    let (evidence, refer) = refer(desk, id, Role::Evidence, thread(5));
    let version = current(desk, id);
    let row = Answer {
        id: AnswerId(desk.both.id()),
        question: id,
        version: ver(version),
        kind,
        text,
        evidence: vec![evidence],
        act: desk.goal.made,
    };
    let proxy = noted(desk, id, version, Decision::Answer, row.id.0);
    let mut changes = vec![change, refer, Change::Add(Fixed::Answer(row))];
    changes.extend(moving(desk, id, |_| ()));
    let version = Some(ver(version));
    changes.push(Change::Event(told(EventKind::Answer, id, version)));
    changes.extend(proxy);
    changes
}

/// 一つ目の選択肢で確定する変更。文章、根拠、行、今の状態、履歴の順
fn concluding(desk: &mut Desk, id: QuestionId) -> (Conclusion, Vec<Change>) {
    let (text, one) = desk.text(id, Field::Conclusion);
    let (scope, two) = desk.text(id, Field::ConclusionScope);
    let (evidence, refer) = refer(desk, id, Role::Evidence, thread(7));
    let version = current(desk, id);
    let to = question(desk, id).to;
    let row = Conclusion {
        id: ConclusionId(desk.both.id()),
        question: id,
        version: ver(version),
        choice: Some(1),
        text: Some(text),
        scope: Some(scope),
        evidence: vec![evidence],
        for_old_target: false,
        on_behalf_of: to.filter(|to| *to != desk.acting().1),
        act: desk.goal.made,
    };
    let proxy = noted(desk, id, version, Decision::Conclude, row.id.0);
    let mut changes = vec![one, two, refer, Change::Add(Fixed::Conclusion(row.clone()))];
    changes.extend(moving(desk, id, |now| {
        (now.state, now.deferred_until) = (QuestionState::Resolved, None);
    }));
    changes.extend(proxy);
    (row, changes)
}

/// 次の版にして、未解決に戻す変更。`rejected` があれば、その代理の記録を認めない
fn reopening(
    desk: &mut Desk,
    id: QuestionId,
    of: ConclusionId,
    rejected: Option<ProxyId>,
) -> Vec<Change> {
    let next = current(desk, id) + 1;
    let (def, mut changes) = define(desk, id, Vec::new());
    let (reason, text) = desk.text(id, Field::Reason);
    let act = desk.goal.made;
    let mut moved = moving(desk, id, |now| {
        now.state = QuestionState::Open;
        (now.version.now, now.version.used) = (Some(ver(next)), next);
    });
    because(&mut moved[..2], Some(reason));
    changes.extend(moved);
    let version = ver(next);
    let question = id;
    let row = Fixed::QuestionVersion {
        question,
        version,
        def,
        act,
    };
    changes.extend([text, Change::Add(row)]);
    changes.extend(match rejected {
        Some(id) => Some(Change::End(End::Proxy {
            id,
            result: Reviewed::Rejected,
            reason: Some(reason),
            act,
        })),
        None => noted(desk, id, next, Decision::Reopen, of.0),
    });
    changes
}

fn put(changes: &mut [Change], edit: impl Fn(&mut QuestionNow)) {
    for change in changes {
        match change {
            Change::Put(Row::Question(_, now)) => edit(now),
            Change::Make(Object::Question(own)) => edit(&mut own.now),
            _ => {}
        }
    }
}

fn turn_to(changes: &mut [Change], state: QuestionState) {
    put(changes, |now| now.state = state);
    for change in changes {
        if let Change::Event(event) = change
            && event.kind == EventKind::State
        {
            event.to = Some(Value::State(State::Question(state)));
        }
    }
}

fn conclusion(changes: &mut [Change]) -> &mut Conclusion {
    let found = changes.iter_mut().find_map(|own| match own {
        Change::Add(Fixed::Conclusion(own)) => Some(own),
        _ => None,
    });
    found.unwrap()
}

/// WMH-12、13。問いは、組と、版ごとの選択肢と対象と、結び付きまで、決めたとおりに読み戻せる
#[test]
fn wmh_12_questions_are_asked_together_and_revised() {
    let mut desk = Desk::new("asking");
    let group = GroupId(desk.both.id());
    let (first, def, one) = asking(&mut desk, Some(group));
    let (second, _, two) = asking(&mut desk, Some(group));
    let (title, text) = desk.text(first, Field::GroupTitle);
    let act = desk.goal.made;
    let id = group;
    let row = Change::Add(Fixed::Group { id, title, act });
    let mut right = [one, two, vec![text, row]].concat();
    // 作るときの結び付きは `created` に含まれる。ここでは、後から結ぶ
    right.retain(|own| !matches!(own, Change::Link(_)));

    let doc = desk.both.world.nodes[5];
    let stranger = desk.text(desk.task.id, Field::GroupTitle);
    let to = |own: &mut Vec<Change>, new: Ref<TextId>| {
        let refer = own.iter_mut().find_map(|own| match own {
            Change::Add(Fixed::Ref { to, .. }) => Some(to),
            _ => None,
        });
        *refer.unwrap() = new;
    };
    fn define(own: &mut [Change]) -> &mut QuestionDef {
        let found = own.iter_mut().find_map(|own| match own {
            Change::Add(Fixed::QuestionVersion { def, .. }) => Some(def),
            _ => None,
        });
        found.unwrap()
    }
    fn made(own: &mut [Change]) -> &mut Question {
        let found = own.iter_mut().find_map(|own| match own {
            Change::Make(Object::Question(own)) => Some(own),
            _ => None,
        });
        found.unwrap()
    }
    let swaps: Vec<Swap> = vec![
        ("宛先のない決める問い", Box::new(|own| made(own).to = None)),
        (
            "ない選択肢の推奨",
            Box::new(|own| define(own).recommended = Some(3)),
        ),
        (
            "並びにない対象の参照",
            Box::new(|own| define(own).targets.clear()),
        ),
        (
            "版のない対象",
            Box::new(|own| to(own, Ref::Wmh(doc.into(), None, None))),
        ),
        (
            "ない版の対象",
            Box::new(|own| to(own, Ref::Wmh(doc.into(), Some(ver(9)), None))),
        ),
        (
            "選択肢の題の項目が違う",
            Box::new(|own| {
                let def = define(own);
                def.options[0].label = def.text;
            }),
        ),
        (
            "条件のない保留",
            Box::new(|own| made(own).now.state = QuestionState::Deferred),
        ),
        (
            "保留でない問いの、再検討の条件",
            Box::new(|own| {
                let text = made(own).now.title;
                made(own).now.deferred_until = Some(text);
            }),
        ),
        (
            "文書への結び付き",
            Box::new(|own| {
                let question = first;
                own.push(Change::Link(Edge::Question { question, on: doc }));
            }),
        ),
        (
            "組にない対象に書いた題",
            Box::new(|own| {
                let Some(Change::Add(Fixed::Group { title, .. })) = own.last_mut() else {
                    panic!()
                };
                *title = stranger.0;
                own.push(stranger.1.clone());
            }),
        ),
        (
            "問いのない組",
            Box::new(|own| {
                let (id, act) = (GroupId(first.0), act);
                own.push(Change::Add(Fixed::Group { id, title, act }));
            }),
        ),
    ];
    refuse_each(&mut desk, &right, swaps);
    desk.hand_every_part("組で尋ねる", &right);
    let task = desk.task.id;
    let links = [first, second].map(|question| {
        let on = Node::Task(task);
        let event = Event {
            to: Some(Value::Obj(task.into())),
            ..told(EventKind::Link, question, None)
        };
        [
            Change::Link(Edge::Question { question, on }),
            Change::Event(event),
        ]
    });
    desk.hand_every_part("問いを結ぶ", &links.concat());
    assert_eq!(
        desk.read(|view| view.group(group)),
        Some((title, vec![first, second]))
    );
    assert_eq!(desk.read(|view| view.linked_to(first)), [task.into()]);
    assert_eq!(
        desk.read(|view| view.question_definition(first, ver(1))),
        Some(def.clone())
    );
    assert!(desk.read(|view| view.updated_at(first.into())).is_some());
    let (_, _, late) = asking(&mut desk, Some(group));
    desk.refuse_all("前の操作の組に足す", &late);

    // 次の版。前の対象を残し、一つ足す
    let (more, refer) = refer(&mut desk, first, Role::Target, thread(3));
    let (mut next, mut changes) = self::define(&mut desk, first, vec![def.targets[0], more]);
    next.options.pop();
    next.recommended = Some(1);
    changes.pop();
    changes.pop();
    let version = Fixed::QuestionVersion {
        question: first,
        version: ver(2),
        def: next.clone(),
        act,
    };
    changes.extend([refer, Change::Add(version)]);
    changes.extend(moving(&desk, first, |now| {
        (now.version.now, now.version.used) = (Some(ver(2)), 2);
    }));
    desk.hand_every_part("問いを直す", &changes);
    let read = [1, 2].map(|at| desk.read(|view| view.question_definition(first, ver(at))));
    assert_eq!(read, [Some(def), Some(next)]);

    // 結び付きを外す
    let on = Node::Task(task);
    let question = first;
    let unlink = Change::Unlink(Edge::Question { question, on });
    let event = Change::Event(Event {
        from: Some(Value::Obj(task.into())),
        ..told(EventKind::Link, first, None)
    });
    desk.refuse_all(
        "履歴のない、結び付きの取り消し",
        std::slice::from_ref(&unlink),
    );
    // 試験の世界は、問いの結び付きを外す変更を、まだ反映しない
    desk.both.hand(|_| vec![unlink, event]).unwrap();
    assert_eq!(desk.read(|view| view.linked_to(first)), []);
    assert_eq!(desk.read(|view| view.linked(task.into())), [second.into()]);
}

/// WMH-14、18。終結するのは、今の版への確定だけ。質問返し、回答、保留、取り下げでは、確定したことに
/// ならない
#[test]
fn wmh_14_18_only_a_conclusion_resolves() {
    let mut desk = Desk::new("concluding");
    let id = ask(&mut desk);
    let none = |desk: &Desk| {
        let read = desk.read(|view| view.conclusion(id, ver(1)));
        assert_eq!(read, None);
        assert_ne!(question(desk, id).now.state, QuestionState::Resolved);
    };
    for kind in [AnswerKind::Counter, AnswerKind::Answer] {
        let right = answering(&mut desk, id, kind);
        let mut wrong = right.clone();
        turn_to(&mut wrong, QuestionState::Resolved);
        let [from, to] = [QuestionState::Open, QuestionState::Resolved].map(State::Question);
        wrong.push(turned(EventKind::State, id, from, to));
        desk.refuse_all("回答で終結する", &wrong);
        desk.hand_every_part("答える", &right);
        none(&desk);
    }
    let answers = desk.read(|view| view.answers(id));
    let kinds: Vec<_> = answers.iter().map(|own| own.kind).collect();
    assert_eq!(kinds, [AnswerKind::Counter, AnswerKind::Answer]);
    assert_eq!(answers[0].evidence.len(), 1);

    let (until, text) = desk.text(id, Field::DeferredUntil);
    let mut changes = moving(&desk, id, |now| {
        (now.state, now.deferred_until) = (QuestionState::Deferred, Some(until));
    });
    changes.push(text);
    desk.hand_every_part("保留にする", &changes);
    none(&desk);
    let (_, right) = concluding(&mut desk, id);
    for state in [
        QuestionState::Deferred,
        QuestionState::Withdrawn,
        QuestionState::Open,
    ] {
        let mut wrong = right.clone();
        turn_to(&mut wrong, state);
        if state == QuestionState::Deferred {
            put(&mut wrong, |now| now.deferred_until = Some(until));
        }
        desk.refuse_all(&format!("{} のままの確定", state.name()), &wrong);
    }
    let withdrawn = moving(&desk, id, |now| {
        (now.state, now.deferred_until) = (QuestionState::Withdrawn, None);
    });
    desk.hand(&withdrawn);
    none(&desk);
    let opened = moving(&desk, id, |now| now.state = QuestionState::Open);
    desk.hand(&opened);

    let other = ask(&mut desk);
    let agent = desk.both.world.actors[2];
    let (row, right) = concluding(&mut desk, id);
    let swaps: Vec<Swap> = vec![
        (
            "ほかの問いの確定",
            Box::new(|own| conclusion(own).question = other),
        ),
        (
            "ない版の確定",
            Box::new(|own| conclusion(own).version = ver(2)),
        ),
        (
            "ない選択肢の確定",
            Box::new(|own| conclusion(own).choice = Some(3)),
        ),
        (
            "中身のない確定",
            Box::new(|own| {
                let own = conclusion(own);
                (own.choice, own.text) = (None, None);
            }),
        ),
        (
            "宛先が確定したのに、代わりとする",
            Box::new(|own| {
                conclusion(own).on_behalf_of = Some(agent);
            }),
        ),
        (
            "並びにない根拠",
            Box::new(|own| conclusion(own).evidence.clear()),
        ),
        (
            "版のない根拠",
            Box::new(|own| {
                let Change::Add(Fixed::Ref { to, .. }) = &mut own[2] else {
                    panic!()
                };
                *to = Ref::Wmh(other.into(), None, None);
            }),
        ),
    ];
    refuse_each(&mut desk, &right, swaps);
    desk.refuse_all("確定の行だけ", &right[..4]);
    desk.hand_every_part("確定する", &right);
    let read = desk.read(|view| view.conclusion(id, ver(1))).unwrap();
    assert_eq!(
        read,
        Conclusion {
            act: read.act,
            ..row.clone()
        }
    );

    // 終結したまま、二つ目の確定や、版の変更はできない
    let mut twice = concluding(&mut desk, id).1;
    desk.refuse_all("二つ目の確定", &twice);
    twice.clear();
    for state in [QuestionState::Withdrawn, QuestionState::Open] {
        let wrong = moving(&desk, id, |now| now.state = state);
        desk.refuse_all("次の版にしない再開", &wrong);
    }
    let changes = reopening(&mut desk, id, row.id, None);
    let mut wrong = changes.clone();
    turn_to(&mut wrong, QuestionState::Resolved);
    wrong.retain(|own| !matches!(own, Change::Event(own) if own.kind == EventKind::State));
    desk.refuse_all("確定のない版の終結", &wrong);
    desk.hand_every_part("再開する", &changes);
    let late = Conclusion {
        id: ConclusionId(desk.both.id()),
        ..row.clone()
    };
    let mut old = concluding(&mut desk, id).1;
    conclusion(&mut old).version = late.version;
    desk.refuse_all("前の版への確定", &old);
    let mut old = answering(&mut desk, id, AnswerKind::Answer);
    for own in &mut old {
        match own {
            Change::Add(Fixed::Answer(own)) => own.version = ver(1),
            Change::Event(own) if own.kind == EventKind::Answer => own.version = Some(ver(1)),
            _ => {}
        }
    }
    desk.refuse_all("前の版への回答", &old);
    let (second, changes) = concluding(&mut desk, id);
    desk.hand(&changes);
    let read = [1, 2].map(|at| desk.read(|view| view.conclusion(id, ver(at))).unwrap().id);
    assert_eq!(read, [row.id, second.id]);
}

/// WMH-21、25。宛先に代わって確定したら、宛先を残す。代理の回答、確定、再開は、判断した人が確かめるまで
/// 待つ。確定を認めなければ、次の版で未解決に戻る
#[test]
fn wmh_21_25_proxied_conclusions_are_reviewed() {
    let mut desk = Desk::new("proxied-questions");
    let [admin, person, agent] = [0, 1, 2].map(|at| desk.both.world.actors[at]);
    let [id, other] = [0; 2].map(|_| ask(&mut desk));
    desk.both.acting = Some((agent, person));
    let (row, right) = concluding(&mut desk, id);
    assert_eq!(row.on_behalf_of, Some(admin));
    let swaps: Vec<Swap> = vec![
        (
            "誰に代わったかのない確定",
            Box::new(|own| conclusion(own).on_behalf_of = None),
        ),
        (
            "ほかの人に代わった確定",
            Box::new(|own| conclusion(own).on_behalf_of = Some(agent)),
        ),
    ];
    refuse_each(&mut desk, &right, swaps);

    desk.both.acting = Some((agent, admin));
    let changes = answering(&mut desk, id, AnswerKind::Answer);
    desk.hand_every_part("代理で答える", &changes);
    // 二つをまとめて確定する。記録は、問いごとに一つ
    let [(one, first), (two, second)] = [id, other].map(|id| concluding(&mut desk, id));
    let right = [first, second].concat();
    fn proxies(own: &mut [Change]) -> Vec<&mut Proxy> {
        let all = own.iter_mut().filter_map(|own| match own {
            Change::Add(Fixed::Proxy(own)) => Some(own),
            _ => None,
        });
        all.collect()
    }
    let swaps: Vec<Swap> = vec![
        (
            "記録を取り違えた代理の記録",
            Box::new(|own| {
                let mut all = proxies(own);
                let record = all[0].record;
                all[1].record = record;
            }),
        ),
        (
            "前の版の代理の記録",
            Box::new(|own| proxies(own)[0].version = None),
        ),
        (
            "種類の違う代理の記録",
            Box::new(|own| proxies(own)[0].decision = Decision::Answer),
        ),
    ];
    refuse_each(&mut desk, &right, swaps);
    desk.hand_every_part("代理でまとめて確定する", &right);
    let proxy = |desk: &Desk, of: ConclusionId| {
        let all = desk.both.world.changes.iter().rev();
        let mut all = all.filter_map(|own| match own {
            Change::Add(Fixed::Proxy(own)) if own.record == Some(of.0) => Some(own.id),
            _ => None,
        });
        all.next().unwrap()
    };
    let (first, second) = (proxy(&desk, one.id), proxy(&desk, two.id));

    // 認めない
    desk.both.acting = None;
    let changes = reopening(&mut desk, id, one.id, Some(first));
    let elsewhere = desk.text(id, Field::Reason);
    let review = |own: &mut Vec<Change>, edit: &dyn Fn(&mut Reviewed, &mut Option<TextId>)| {
        let Some(Change::End(End::Proxy { result, reason, .. })) = own.last_mut() else {
            panic!()
        };
        edit(result, reason);
    };
    let swaps: Vec<Swap> = vec![
        (
            "認めながら再開する",
            Box::new(|own| {
                review(own, &|result, reason| {
                    (*result, *reason) = (Reviewed::Confirmed, None)
                });
            }),
        ),
        (
            "履歴と違う理由で認めない",
            Box::new(|own| {
                review(own, &|_, reason| *reason = Some(elsewhere.0));
                own.push(elsewhere.1.clone());
            }),
        ),
    ];
    refuse_each(&mut desk, &changes, swaps);
    let only = changes.last().unwrap().clone();
    desk.refuse_all("終結を残して、認めない", &[only]);
    desk.hand(&changes);
    assert_eq!(question(&desk, id).now.state, QuestionState::Open);

    // 代理で再開した後は、認めないとした印だけを付ける
    desk.both.acting = Some((agent, admin));
    let changes = reopening(&mut desk, other, two.id, None);
    desk.hand_every_part("代理で再開する", &changes);
    desk.both.acting = None;
    let act = desk.goal.made;
    let (reason, text) = desk.text(other, Field::Reason);
    let end = End::Proxy {
        id: second,
        result: Reviewed::Rejected,
        reason: Some(reason),
        act,
    };
    desk.hand(&[text, Change::End(end)]);
    assert_eq!(current(&desk, other), 2);

    // 組で尋ねることを代理で記録したら、問いごとに一つ付ける
    desk.both.acting = Some((agent, admin));
    let [(one, _, a), (two, _, b)] = [0; 2].map(|_| asking(&mut desk, None));
    let notes = [one, two].map(|id| {
        let own = desk.both.id();
        let Some(Change::Add(Fixed::Proxy(row))) = noted(&mut desk, id, 1, Decision::Register, own)
        else {
            panic!()
        };
        Change::Add(Fixed::Proxy(Proxy {
            record: None,
            ..row
        }))
    });
    desk.hand(&[&a[..], &b[..], &notes[..]].concat());
}

/// WMH-13。問いの版、回答、確定は、書き換えることも、並びに足すこともできない
#[test]
fn wmh_13_questions_cannot_be_rewritten() {
    let mut desk = Desk::new("kept-questions");
    let group = GroupId(desk.both.id());
    let (id, _, mut changes) = asking(&mut desk, Some(group));
    let (title, text) = desk.text(id, Field::GroupTitle);
    let act = desk.goal.made;
    let row = Fixed::Group {
        id: group,
        title,
        act,
    };
    changes.extend([text, Change::Add(row)]);
    desk.hand(&changes);
    let changes = answering(&mut desk, id, AnswerKind::Counter);
    desk.hand(&changes);
    let (_, changes) = concluding(&mut desk, id);
    desk.hand(&changes);
    desk.assert_kept(
        &[
            "question_groups",
            "question_versions",
            "question_options",
            "question_targets",
            "answers",
            "answer_evidence",
            "conclusions",
            "conclusion_evidence",
        ],
        &[],
    );
    let conn = desk.both.raw();
    conn.pragma_update(None, "recursive_triggers", 1).unwrap();
    conn.pragma_update(None, "foreign_keys", 0).unwrap();
    for sql in [
        "INSERT INTO question_options(question, version, no, label)
         SELECT question, version, 9, label FROM question_options",
        "INSERT INTO question_targets(question, version, no, ref)
         SELECT question, version, 9, 'x' FROM question_targets",
        "INSERT INTO answer_evidence(answer, question, no, ref)
         SELECT answer, question, 9, 'x' FROM answer_evidence",
        "INSERT INTO conclusion_evidence(conclusion, question, no, ref)
         SELECT conclusion, question, 9, 'x' FROM conclusion_evidence",
        "UPDATE questions SET kind = 'fact'",
        "UPDATE questions SET to_actor = NULL",
        "UPDATE questions SET group_id = NULL",
        "UPDATE questions SET made_op = updated_op",
        "DELETE FROM questions",
        "REPLACE INTO questions SELECT * FROM questions",
    ] {
        let refused = conn.execute(sql, []).unwrap_err().to_string();
        assert!(
            refused.contains("残した行") || refused.contains("書き換え"),
            "{sql} {refused}"
        );
    }
}

/// 問いを待つ理由は、履歴に問いを示す。添えた文章では、代えられない
#[test]
fn waiting_for_a_question_names_it() {
    let mut desk = Desk::new("awaited");
    let question = ask(&mut desk);
    let task = desk.task.id;
    let (text, change) = desk.text(task, Field::Wait);
    let id = WaitId(desk.both.id());
    let act = desk.goal.made;
    let row = Wait {
        id,
        task,
        on: Some(question),
        text: Some(text),
        blocks: true,
        act,
    };
    let told = |from: Option<Value>, to: Option<Value>| {
        Change::Event(Event {
            field: Some(Field::Wait),
            from,
            to,
            ..told(EventKind::Link, task, None)
        })
    };
    let on = Some(Value::Obj(question.into()));
    let next = desk.put_task(|_| ());
    let put = desk.move_task(&next);
    let right = [
        vec![
            change,
            Change::Add(Fixed::Wait(row)),
            told(None, on.clone()),
        ],
        put,
    ]
    .concat();
    let mut wrong = right.clone();
    wrong[2] = told(None, Some(Value::Text(text)));
    desk.refuse_all("問いの代わりに文章を示す履歴", &wrong);
    desk.hand_every_part("問いを待つ", &right);
    desk.task = next;
    let read = desk.read(|view| view.waits(task));
    assert_eq!(
        read.iter().map(|own| own.on).collect::<Vec<_>>(),
        [Some(question)]
    );
    let next = desk.put_task(|_| ());
    let put = desk.move_task(&next);
    let end = Change::End(End::Wait { id, act });
    desk.hand_every_part("待つのをやめる", &[vec![end, told(on, None)], put].concat());
    assert_eq!(desk.read(|view| view.waits(task)), []);
}
