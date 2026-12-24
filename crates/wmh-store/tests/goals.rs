//! 条件の評価、目標の達成とその取り消し、文書の版と置き換え。規則が出さない形も断るかを見るので、手で
//! 作った変更を当てる。

use wmh_rules::View;
use wmh_rules::change::{Change, Event, EventKind, Field, State, Value};
use wmh_rules::ids::*;
use wmh_rules::refs::{Obj, Ref};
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

fn goal(desk: &Desk, id: GoalId) -> Goal {
    match &desk.both.world.objects[&id.into()] {
        Object::Goal(own) => own.clone(),
        other => panic!("{other:?}"),
    }
}

/// 今の目標を置き換える変更。状態か版が変わるなら、履歴も付ける
fn moving(desk: &Desk, id: GoalId, edit: impl FnOnce(&mut GoalNow)) -> Vec<Change> {
    let old = goal(desk, id);
    let mut now = old.now.clone();
    now.held.rev.0 += 1;
    edit(&mut now);
    let [from, to] = [&old.now, &now].map(|own| (own.state, own.version.now));
    let turn = turned(EventKind::State, id, State::Goal(from.0), State::Goal(to.0));
    let mut all = vec![Change::Put(Row::Goal(id, now))];
    all.extend((from.0 != to.0).then_some(turn));
    all.extend(new_version(id, from.1, to.1));
    all
}

/// 候補を、第1版で取り組み中にする
fn start_goal(desk: &mut Desk, id: GoalId) {
    let def = goal(desk, id).now.draft.unwrap();
    let act = desk.goal.made;
    let mut changes = moving(desk, id, |now| {
        (now.state, now.draft) = (GoalState::Active, None);
        (now.version.now, now.version.used) = (Some(ver(1)), 1);
    });
    changes.insert(0, goal_version(id, 1, &def, act));
    desk.hand_every_part("取り組む", &changes);
}

/// 代理なら付ける、確かめを待つ記録
fn noted(desk: &Desk, id: GoalId, decision: Decision, record: Ulid) -> Option<Change> {
    let (by, decided_by) = desk.acting();
    (by != decided_by).then(|| {
        let version = goal(desk, id).now.version.now;
        let row = proxied(&desk.task, decision, record, desk.goal.made);
        Change::Add(Fixed::Proxy(Proxy {
            obj: id.into(),
            version,
            ..row
        }))
    })
}

/// 評価の、条件と結果と根拠
struct Judge {
    criterion: (CriterionId, u32),
    result: Assessed,
    evidence: Vec<(Ref<TextId>, Option<AcceptanceId>)>,
    children: Vec<(GoalId, AchievementId)>,
}

/// 評価する変更。注記、根拠の参照、評価、今の状態、履歴の順
fn assessing(desk: &mut Desk, id: GoalId, own: Judge) -> Vec<Change> {
    let (note, text) = desk.text(id, Field::Note);
    let mut changes = vec![text];
    let mut evidence = Vec::new();
    for (to, accepted) in own.evidence {
        let (id, from, role) = (RefId(desk.both.id()), id.into(), Role::Evidence);
        changes.push(Change::Add(Fixed::Ref { id, from, role, to }));
        evidence.push((id, accepted));
    }
    let row = Assessment {
        id: AssessmentId(desk.both.id()),
        goal: id,
        criterion: own.criterion.0,
        revision: own.criterion.1,
        result: own.result,
        evidence,
        children: own.children,
        note: Some(note),
        act: desk.goal.made,
    };
    let version = goal(desk, id).now.version.now;
    let proxy = noted(desk, id, Decision::Assess, row.id.0);
    changes.push(Change::Add(Fixed::Assessment(row)));
    changes.extend(moving(desk, id, |_| ()));
    changes.push(Change::Event(told(EventKind::Assessment, id, version)));
    changes.extend(proxy);
    changes
}

fn assess(desk: &mut Desk, id: GoalId, own: Judge) {
    let changes = assessing(desk, id, own);
    desk.hand(&changes);
}

/// 達成する変更
fn achieving(desk: &mut Desk, id: GoalId) -> (AchievementId, Vec<Change>) {
    let own = AchievementId(desk.both.id());
    let version = goal(desk, id).now.version.now.unwrap();
    let row = Fixed::Achievement {
        id: own,
        goal: id,
        version,
        note: None,
        act: desk.goal.made,
    };
    let mut changes = vec![Change::Add(row)];
    changes.extend(moving(desk, id, |now| now.state = GoalState::Achieved));
    changes.extend(noted(desk, id, Decision::Achieve, own.0));
    (own, changes)
}

/// 達成を取り消す変更。`rejected` があれば、その代理の記録を認めない
fn reopening(
    desk: &mut Desk,
    id: GoalId,
    achieved: AchievementId,
    rejected: Option<ProxyId>,
) -> Vec<Change> {
    let (reason, text) = desk.text(id, Field::Reason);
    let act = desk.goal.made;
    let mut changes = moving(desk, id, |now| now.state = GoalState::Active);
    because(&mut changes, Some(reason));
    let reason = Some(reason);
    let end = End::Achievement {
        id: achieved,
        reason,
        act,
    };
    changes.extend([text, Change::End(end)]);
    changes.extend(match rejected {
        Some(id) => Some(Change::End(End::Proxy {
            id,
            result: Reviewed::Rejected,
            reason,
            act,
        })),
        None => noted(desk, id, Decision::Reopen, achieved.0),
    });
    changes
}

fn row(changes: &mut [Change]) -> &mut Assessment {
    let found = changes.iter_mut().find_map(|own| match own {
        Change::Add(Fixed::Assessment(own)) => Some(own),
        _ => None,
    });
    found.unwrap()
}

/// 条件を一つ持つ子と、その子を必要とする条件とほかの条件を持つ親を、取り組み中にする。受け入れた
/// 報告も一つある
struct Family {
    desk: Desk,
    child: GoalId,
    top: GoalId,
    /// 子の条件、子を必要とする親の条件、親のほかの条件
    criteria: [(CriterionId, u32); 3],
    accepted: Accepting,
}

impl Family {
    fn new(name: &str) -> Self {
        let mut desk = Desk::new(name);
        begin(&mut desk);
        let (own, _) = hand_in_result(&mut desk, &[]);
        let accepted = accept(&mut desk, &own);
        let (child, top) = (desk.child(), desk.goal.id);
        let other = CriterionId(desk.both.id());
        let mut changes = desk.criterion(other, 1, &[]);
        changes.extend(moving(&desk, top, |now| {
            let def = now.draft.as_mut().unwrap();
            def.criteria.push((other, 1));
        }));
        desk.hand(&changes);
        let of = |id| goal(&desk, id).now.draft.unwrap().criteria;
        let criteria = [of(child)[0], of(top)[0], (other, 1)];
        start_goal(&mut desk, child);
        start_goal(&mut desk, top);
        Self {
            desk,
            child,
            top,
            criteria,
            accepted,
        }
    }

    /// 受け入れた報告を根拠に「満たした」とする
    fn by_report(&self, criterion: usize) -> Judge {
        let report = Obj::from(self.accepted.report.id);
        Judge {
            criterion: self.criteria[criterion],
            result: Assessed::Met,
            evidence: vec![(Ref::Wmh(report, None, None), Some(self.accepted.row.id))],
            children: Vec::new(),
        }
    }

    /// 子の達成によって「満たした」とする
    fn by_child(&self, achieved: AchievementId) -> Judge {
        Judge {
            criterion: self.criteria[1],
            result: Assessed::Met,
            evidence: Vec::new(),
            children: vec![(self.child, achieved)],
        }
    }

    fn achieve_child(&mut self) -> AchievementId {
        let own = self.by_report(0);
        assess(&mut self.desk, self.child, own);
        let (achieved, changes) = achieving(&mut self.desk, self.child);
        self.desk.hand(&changes);
        achieved
    }
}

fn thread() -> Ref<TextId> {
    let own = Ref::parse("acz:thread/01QAP30VM0P3WHJWZ8S2GTZJ0Y#turn=3");
    own.unwrap().map(|own| panic!("{own}"))
}

/// WMH-6、12。評価は、今の版の条件に、その時に有効な根拠と、必要な子の達成を付けて残す
#[test]
fn wmh_6_assessments_rest_on_what_stands() {
    let mut own = Family::new("assessments");
    let (child, top) = (own.child, own.top);
    let doc = own.desk.both.world.nodes[5].into();
    let judge = own.by_report(0);
    let right = assessing(&mut own.desk, child, judge);
    let stray = AcceptanceId(own.desk.both.id());
    let to = |own: &mut Vec<Change>, new: Ref<TextId>| {
        let Change::Add(Fixed::Ref { to, .. }) = &mut own[1] else {
            panic!()
        };
        *to = new;
    };
    let [_, other, _] = own.criteria;
    let swaps: Vec<Swap> = vec![
        (
            "ほかの目標の条件",
            Box::new(|own| row(own).criterion = other.0),
        ),
        ("ない改訂", Box::new(|own| row(own).revision = 2)),
        (
            "受入を挙げない報告",
            Box::new(|own| row(own).evidence[0].1 = None),
        ),
        (
            "ほかの受入",
            Box::new(|own| row(own).evidence[0].1 = Some(stray)),
        ),
        (
            "根拠のない「満たした」",
            Box::new(|own| {
                row(own).evidence.clear();
                own.remove(1);
            }),
        ),
        (
            "挙げていない根拠の参照",
            Box::new(|own| row(own).evidence.clear()),
        ),
        ("報告でない根拠の受入", Box::new(|own| to(own, thread()))),
        (
            "ない版の根拠",
            Box::new(|own| {
                to(own, Ref::Wmh(doc, Some(ver(9)), None));
                row(own).evidence[0].1 = None;
            }),
        ),
        (
            "根拠でない参照",
            Box::new(|own| {
                let Change::Add(Fixed::Ref { role, .. }) = &mut own[1] else {
                    panic!()
                };
                *role = Role::Related;
            }),
        ),
        (
            "版の違う履歴",
            Box::new(|own| {
                *own.last_mut().unwrap() = Change::Event(told(EventKind::Assessment, child, None));
            }),
        ),
    ];
    refuse_each(&mut own.desk, &right, swaps);
    own.desk.hand_every_part("評価する", &right);
    let read = own.desk.read(|view| view.assessment(own.criteria[0].0, 1));
    let read = read.unwrap();
    let mut expected = right.clone();
    let expected = row(&mut expected);
    expected.act = read.act;
    assert_eq!(&read, expected);
    let users = own.desk.read(|view| view.users(own.accepted.row.id));
    assert_eq!(users, [(child.into(), Some(ver(1)))]);
    // 使っているのは、最後の評価だけ
    let unknown = Judge {
        result: Assessed::Unknown,
        evidence: Vec::new(),
        ..own.by_report(0)
    };
    assess(&mut own.desk, child, unknown);
    assert_eq!(own.desk.read(|view| view.users(own.accepted.row.id)), []);
    let judge = own.by_report(0);
    assess(&mut own.desk, child, judge);

    // 同じ操作で受け入れた報告は、まだ根拠にならない
    let (_, back, changes) = undoing(&mut own.desk, &own.accepted, false);
    own.desk.hand(&changes);
    own.desk.task = back;
    assert_eq!(own.desk.read(|view| view.users(own.accepted.row.id)), []);
    let (report, _) = hand_in_result(&mut own.desk, &[]);
    own.accepted = accepting(&mut own.desk, &report);
    let judge = own.by_report(0);
    let same = assessing(&mut own.desk, child, judge);
    let same = [own.accepted.changes.clone(), same].concat();
    own.desk.refuse_all("同じ操作の受入", &same);
    own.desk.hand(&own.accepted.changes);
    own.desk.task = own.accepted.task.clone();

    // 受け入れていない報告は、「満たした」の根拠にならない。満たしていないとするなら、挙げられる
    let (_, back, changes) = undoing(&mut own.desk, &own.accepted, false);
    own.desk.hand(&changes);
    own.desk.task = back;
    assert_eq!(own.desk.read(|view| view.users(own.accepted.row.id)), []);
    let mut judge = own.by_report(0);
    let ended = own.by_report(0);
    let right = assessing(&mut own.desk, child, ended);
    own.desk.refuse_all("取り消した受入", &right);
    judge.evidence[0].1 = None;
    let mut right = assessing(&mut own.desk, child, judge);
    own.desk.refuse_all("受け入れていない報告", &right);
    row(&mut right).result = Assessed::Unmet;
    own.desk.hand(&right);

    // 必要な子
    let (accepting, _) = hand_in_result(&mut own.desk, &[]);
    own.accepted = accept(&mut own.desk, &accepting);
    let mut early = own.by_child(AchievementId(stray.0));
    early.children.clear();
    let early = assessing(&mut own.desk, top, early);
    own.desk.refuse_all("達成していない子のある条件", &early);
    let judge = own.by_report(0);
    assess(&mut own.desk, child, judge);
    let (achieved, changes) = achieving(&mut own.desk, child);
    let judge = own.by_child(achieved);
    let same = assessing(&mut own.desk, top, judge);
    let same = [changes.clone(), same].concat();
    own.desk.refuse_all("同じ操作の達成", &same);
    own.desk.hand(&changes);
    let judge = own.by_child(achieved);
    let right = assessing(&mut own.desk, top, judge);
    let swaps: Vec<Swap> = vec![
        (
            "子の抜けた「満たした」",
            Box::new(|own| row(own).children.clear()),
        ),
        (
            "ほかの目標の達成",
            Box::new(|own| row(own).children[0].0 = top),
        ),
        (
            "ない達成",
            Box::new(|own| row(own).children[0].1 = AchievementId(stray.0)),
        ),
        (
            "子を二度挙げる",
            Box::new(|own| {
                let twice = row(own).children[0];
                row(own).children.push(twice);
            }),
        ),
    ];
    refuse_each(&mut own.desk, &right, swaps);
    own.desk.hand_every_part("子で評価する", &right);
    // 終わった目標は、評価できない
    let judge = own.by_report(0);
    let late = assessing(&mut own.desk, child, judge);
    own.desk.refuse_all("達成した目標の評価", &late);
}

/// WMH-6、18。達成するのは、今の版のすべての条件の、最後の評価が「満たした」で、根拠も子の達成も
/// 崩れていないときだけ
#[test]
fn wmh_6_18_goals_are_achieved_only_while_everything_stands() {
    let mut own = Family::new("achieving");
    let (child, top) = (own.child, own.top);
    let first = own.achieve_child();
    let judge = own.by_child(first);
    assess(&mut own.desk, top, judge);
    let (_, right) = achieving(&mut own.desk, top);
    own.desk.refuse_all("評価していない条件", &right);
    let other = || Judge {
        criterion: own.criteria[2],
        result: Assessed::Met,
        evidence: vec![(thread(), None)],
        children: Vec::new(),
    };
    let (met, unmet) = (
        other(),
        Judge {
            result: Assessed::Unmet,
            ..other()
        },
    );
    let again = other();
    assess(&mut own.desk, top, met);
    assess(&mut own.desk, top, unmet);
    let (_, right) = achieving(&mut own.desk, top);
    own.desk.refuse_all("満たしていないとした条件", &right);
    assess(&mut own.desk, top, again);

    // 子の達成が取り消されると、達成し直しても、評価し直すまで崩れたまま
    let changes = reopening(&mut own.desk, child, first, None);
    let (elsewhere, text) = own.desk.text(child, Field::Reason);
    let swaps: Vec<Swap> = vec![
        (
            "理由のどこにもない取り消し",
            Box::new(|own| {
                because(&mut own[..2], None);
                let Some(Change::End(End::Achievement { reason, .. })) = own.last_mut() else {
                    panic!()
                };
                *reason = None;
            }),
        ),
        (
            "別の履歴にだけ理由を付けた取り消し",
            Box::new(|own| {
                let Change::Event(event) = own[1].clone() else {
                    panic!()
                };
                because(&mut own[..2], None);
                own.push(Change::Event(Event {
                    from: None,
                    to: None,
                    ..event
                }));
            }),
        ),
        (
            "履歴に理由のない取り消し",
            Box::new(|own| because(&mut own[..2], None)),
        ),
        (
            "履歴と違う理由の取り消し",
            Box::new(|own| {
                because(&mut own[..2], Some(elsewhere));
                own.push(text.clone());
            }),
        ),
        (
            "候補に戻す",
            Box::new(|own| {
                let Change::Put(Row::Goal(_, now)) = &mut own[0] else {
                    panic!()
                };
                now.state = GoalState::Candidate;
                let Change::Event(event) = &mut own[1] else {
                    panic!()
                };
                let to = State::Goal(GoalState::Candidate);
                event.to = Some(Value::State(to));
            }),
        ),
    ];
    refuse_each(&mut own.desk, &changes, swaps);
    let empty = Change::Event(told(EventKind::State, child, None));
    let more = [&changes[..], &[empty]].concat();
    let why = "状態を持てない履歴か、前後のそろわない履歴";
    own.desk.refuse_because("状態のない状態の履歴", why, &more);
    own.desk.hand_every_part("達成を取り消す", &changes);
    assert_eq!(own.desk.read(|view| view.achieved(child)), None);
    let (_, right) = achieving(&mut own.desk, top);
    own.desk.refuse_all("達成を取り消した子", &right);
    let (second, changes) = achieving(&mut own.desk, child);
    own.desk.hand(&changes);
    own.desk.refuse_all("達成し直した子", &right);
    let stale = own.by_child(first);
    let stale = assessing(&mut own.desk, top, stale);
    own.desk.refuse_all("前の達成による評価", &stale);
    let judge = own.by_child(second);
    assess(&mut own.desk, top, judge);
    let judge = own.by_report(2);
    assess(&mut own.desk, top, judge);

    let (achieved, right) = achieving(&mut own.desk, top);
    let swaps: Vec<Swap> = vec![
        (
            "ほかの目標の達成の記録",
            Box::new(|own| {
                let Change::Add(Fixed::Achievement { goal, .. }) = &mut own[0] else {
                    panic!()
                };
                *goal = child;
            }),
        ),
        (
            "ない版の達成",
            Box::new(|own| {
                let Change::Add(Fixed::Achievement { version, .. }) = &mut own[0] else {
                    panic!()
                };
                *version = ver(2);
            }),
        ),
    ];
    refuse_each(&mut own.desk, &right, swaps);
    own.desk.refuse_all("達成の行だけ", &right[..1]);
    own.desk.hand_every_part("達成する", &right);
    let read = own.desk.read(|view| view.achieved(top)).unwrap();
    assert_eq!((read.id, read.version), (achieved, ver(1)));
    // 達成した後は、版も、ほかの状態にも変えられない
    let away = moving(&own.desk, top, |now| now.state = GoalState::Abandoned);
    own.desk.refuse_all("達成したまま中止する", &away);
    let def = own
        .desk
        .read(|view| view.goal_definition(top, Some(ver(1))));
    let mut next = moving(&own.desk, top, |now| {
        (now.version.now, now.version.used) = (Some(ver(2)), 2);
    });
    next.push(goal_version(top, 2, &def.unwrap(), own.desk.goal.made));
    own.desk.refuse_all("達成した目標の新しい版", &next);
    let changes = reopening(&mut own.desk, top, first, None);
    own.desk.refuse_all("前に取り消した達成", &changes);
    let changes = reopening(&mut own.desk, top, achieved, None);
    own.desk.hand(&changes);

    // 根拠の受入が取り消された
    let (_, back, changes) = undoing(&mut own.desk, &own.accepted, false);
    own.desk.hand(&changes);
    own.desk.task = back;
    let (_, right) = achieving(&mut own.desk, top);
    own.desk.refuse_all("受入の取り消された根拠", &right);
}

/// WMH-6、13。文面の変わった条件は、評価し直すまで満たしていない。変わらない条件の評価は、次の版に
/// 引き継ぐ
#[test]
fn wmh_6_13_assessments_follow_the_revision() {
    let mut own = Family::new("revisions");
    let (child, top) = (own.child, own.top);
    let achieved = own.achieve_child();
    let judge = own.by_child(achieved);
    assess(&mut own.desk, top, judge);
    let judge = own.by_report(2);
    assess(&mut own.desk, top, judge);

    // ほかの条件だけを直して、第2版にする
    let old = own.criteria[2];
    let def = own
        .desk
        .read(|view| view.goal_definition(top, Some(ver(1))));
    let mut def = def.unwrap();
    def.criteria[1].1 = 2;
    let mut changes = own.desk.criterion(old.0, 2, &[]);
    changes.push(goal_version(top, 2, &def, own.desk.goal.made));
    changes.extend(moving(&own.desk, top, |now| {
        (now.version.now, now.version.used) = (Some(ver(2)), 2);
    }));
    own.desk.hand(&changes);
    let (_, right) = achieving(&mut own.desk, top);
    own.desk.refuse_all("直した後に評価していない条件", &right);
    let judge = own.by_report(2);
    let stale = assessing(&mut own.desk, top, judge);
    own.desk.refuse_all("今の版にない改訂の評価", &stale);
    let mut right = right;
    let Change::Add(Fixed::Achievement { version, .. }) = &mut right[0] else {
        panic!()
    };
    *version = ver(1);
    own.desk.refuse_all("前の版の達成", &right);

    own.criteria[2].1 = 2;
    let judge = own.by_report(2);
    assess(&mut own.desk, top, judge);
    let (_, right) = achieving(&mut own.desk, top);
    own.desk.hand(&right);
    let read = own.desk.read(|view| view.achieved(top)).unwrap();
    assert_eq!(read.version, ver(2));

    // 代理で題だけを直す操作に、していない判断の記録は付けられない
    let [admin, agent] = [0, 2].map(|at| own.desk.both.world.actors[at]);
    own.desk.both.acting = Some((agent, admin));
    let moved = moving(&own.desk, child, |_| ());
    for decision in [Decision::Assess, Decision::Achieve] {
        let row = noted(&own.desk, child, decision, achieved.0).unwrap();
        let name = format!("していない判断の記録 {}", decision.name());
        own.desk.refuse_all(&name, &[&moved[..], &[row]].concat());
    }
    let unchanged = "代理の記録の対象を、変えていない";
    for decision in [Decision::Edit, Decision::Audience] {
        let row = noted(&own.desk, top, decision, achieved.0).unwrap();
        let wrong = [&moved[..], &[row]].concat();
        own.desk
            .refuse_because("変えていない対象の代理の記録", unchanged, &wrong);
    }
    // 公開範囲を変えていても、ほかの種類の記録は付けられない
    let audience = Some(Value::Audience(
        goal(&own.desk, child).now.held.audience.clone(),
    ));
    let turned = Change::Event(Event {
        from: audience.clone(),
        to: audience,
        ..told(EventKind::Visibility, child, None)
    });
    let row = noted(&own.desk, top, Decision::Edit, achieved.0).unwrap();
    let wrong = [&moved[..], &[turned, row]].concat();
    let name = "公開範囲を変えた操作の、変えていない対象の記録";
    own.desk.refuse_because(name, unchanged, &wrong);
    let row = noted(&own.desk, child, Decision::Edit, achieved.0).unwrap();
    own.desk.hand(&[&moved[..], &[row]].concat());
}

/// WMH-6。根拠の成果物は、その版が失われているかで見る。後の版が取得できても、前の版は戻らない
#[test]
fn wmh_6_a_lost_version_stays_lost() {
    let mut own = Family::new("lost-version");
    let child = own.child;
    let artifact = own.accepted.report.artifacts[0].0;
    let read = |own: &Family| match &own.desk.both.world.objects[&artifact.into()] {
        Object::Artifact(own) => own.now.clone(),
        other => panic!("{other:?}"),
    };
    let turn = |own: &Family, to, version: Option<Option<Ver>>| {
        let mut now = read(own);
        let from = std::mem::replace(&mut now.availability, to);
        now.held.rev.0 += 1;
        let at = now.version.now.unwrap().number();
        let mut told = turned_at(at, artifact, from, to);
        if let (Change::Event(event), Some(version)) = (&mut told, version) {
            event.version = version;
        }
        vec![Change::Put(Row::Artifact(artifact, now)), told]
    };
    let one = Some(ver(1));
    let lost = |own: &Family, at| {
        own.desk
            .read(|view| view.is_lost(artifact.into(), Some(ver(at))))
    };
    let mut judge = own.by_report(0);
    judge.evidence = vec![(Ref::Wmh(artifact.into(), one, None), None)];
    let right = assessing(&mut own.desk, child, judge);
    own.desk.hand(&right);
    let (gone, back) = (Availability::Lost, Availability::Available);
    for (name, version) in [("版のない履歴", None), ("ない版の履歴", Some(ver(2)))] {
        let wrong = turn(&own, gone, Some(version));
        own.desk.refuse_all(name, &wrong);
    }
    // 失われて、戻って、また失われる
    for (to, expected) in [(gone, true), (back, false), (gone, true)] {
        let changes = turn(&own, to, None);
        own.desk.hand(&changes);
        assert_eq!(lost(&own, 1), expected);
    }
    let judge = Judge {
        evidence: vec![(Ref::Wmh(artifact.into(), one, None), None)],
        ..own.by_report(0)
    };
    let late = assessing(&mut own.desk, child, judge);
    own.desk.refuse_all("失われた版による評価", &late);

    // 取得できる第2版を足す
    let mut now = read(&own);
    now.held.rev.0 += 1;
    (now.version.now, now.version.used, now.availability) = (Some(ver(2)), 2, back);
    let act = own.desk.goal.made;
    let row = ArtifactVersion {
        artifact,
        version: ver(2),
        place: None,
        digest: None,
        availability: back,
        made_from: Vec::new(),
        made_by: None,
        act,
    };
    let changes = [
        Change::Add(Fixed::ArtifactVersion(row)),
        Change::Put(Row::Artifact(artifact, now)),
        turned_at(2, artifact, gone, back),
        new_version(artifact, one, Some(ver(2))).unwrap(),
    ];
    own.desk.hand(&changes);
    assert_eq!([1, 2].map(|at| lost(&own, at)), [true, false]);
    let (_, right) = achieving(&mut own.desk, child);
    own.desk.refuse_all("失われた前の版の根拠", &right);
}

/// WMH-6。根拠は、指す内容が後から変わらない参照だけ。参照の中の文章が消えても崩れる
#[test]
fn wmh_6_evidence_is_pinned_and_readable() {
    let mut own = Family::new("pinned");
    let child = own.child;
    let doc = own.desk.both.world.nodes[5].into();
    let foreign = |own: &str| {
        let own = Ref::parse(own).unwrap();
        own.map(|own| panic!("{own}"))
    };
    let loose = "acz:thread/01QAP30VM0P3WHJWZ8S2GTZJ0Y";
    for (name, to) in [
        ("版のない文書", Ref::Wmh(doc, None, None)),
        ("箇所のない会話", foreign(loose)),
    ] {
        for result in [Assessed::Met, Assessed::Unmet] {
            let judge = Judge {
                criterion: own.criteria[0],
                result,
                evidence: vec![(to.clone(), None)],
                children: Vec::new(),
            };
            let wrong = assessing(&mut own.desk, child, judge);
            own.desk.refuse_all(name, &wrong);
        }
    }
    // 参照の全体を、文章で持つもの
    let whole = |own: &mut Family, body: &str| {
        let (text, change) = own.desk.text(child, Field::Reference);
        let Change::Text(mut new) = change else {
            panic!()
        };
        new.body = body.into();
        let judge = Judge {
            criterion: own.criteria[0],
            result: Assessed::Met,
            evidence: vec![(Ref::Unknown(text), None)],
            children: Vec::new(),
        };
        let mut changes = assessing(&mut own.desk, child, judge);
        changes.push(Change::Text(new));
        changes
    };
    let wrong = whole(&mut own, loose);
    own.desk
        .refuse_all("箇所のない会話を、文章で書いた参照", &wrong);
    let right = whole(&mut own, "架空の製品:記録/7");
    own.desk.hand(&right);
    let (_, right) = achieving(&mut own.desk, child);
    let conn = own.desk.both.raw();
    let sql = "UPDATE texts SET body = 'x', erasures = erasures + 1 WHERE body LIKE '架空の製品%'";
    assert_eq!(conn.execute(sql, []).unwrap(), 1);
    drop(conn);
    own.desk.refuse_all("消えた参照の文章", &right);
}

/// WMH-13。取り組み中の目標は、条件のある版だけを持つ。前の改訂の条件には戻せない
#[test]
fn wmh_13_goal_definitions_never_go_back() {
    let mut own = Family::new("definitions");
    let (child, top) = (own.child, own.top);
    let act = own.desk.goal.made;
    let read = |own: &Family, at| {
        let def = own
            .desk
            .read(|view| view.goal_definition(top, Some(ver(at))));
        def.unwrap()
    };
    let next = |own: &Family, at: u64, def: &GoalDef| {
        let mut changes = moving(&own.desk, top, |now| {
            (now.version.now, now.version.used) = (Some(ver(at)), at);
        });
        changes.insert(0, goal_version(top, at, def, act));
        changes
    };
    let first = read(&own, 1);
    let (changed, dropped) = (first.criteria[1], first.criteria[0]);
    let mut second = first.clone();
    second.criteria = vec![(changed.0, 2)];
    let mut changes = own.desk.criterion(changed.0, 2, &[]);
    changes.extend(next(&own, 2, &second));
    own.desk.hand(&changes);
    for (name, criteria) in [
        ("前の改訂に戻す", vec![changed]),
        (
            "外した条件を、前の改訂で戻す",
            vec![(changed.0, 2), dropped],
        ),
        ("条件のない版", Vec::new()),
    ] {
        let def = GoalDef {
            criteria,
            ..first.clone()
        };
        let wrong = next(&own, 3, &def);
        own.desk.refuse_all(name, &wrong);
    }
    let mut wrong = moving(&own.desk, top, |now| now.draft = Some(first.clone()));
    own.desk.refuse_all("取り組み中の下書き", &wrong);
    wrong.clear();

    // 達成と一緒に、評価していない条件の下書きを持たせる
    let judge = own.by_report(0);
    assess(&mut own.desk, child, judge);
    let (_, mut changes) = achieving(&mut own.desk, child);
    let Change::Put(Row::Goal(_, now)) = &mut changes[1] else {
        panic!()
    };
    now.draft = Some(GoalDef {
        criteria: Vec::new(),
        ..first
    });
    own.desk.refuse_all("達成した目標の下書き", &changes);

    // 版のない候補を、そのまま取り組み中にする
    let mut desk = Desk::new("no-version");
    let id = desk.child();
    let bare = moving(&desk, id, |now| {
        (now.state, now.draft) = (GoalState::Active, None);
    });
    let why = "目標の状態、版、下書き、条件の組が合わない";
    desk.refuse_because("版のない取り組み", why, &bare);
}

/// WMH-25。受入と達成は、同じIDでも取り違えない
#[test]
fn wmh_25_reviews_do_not_cross_kinds() {
    let mut own = Family::new("same-ids");
    let child = own.child;
    let [admin, agent] = [0, 2].map(|at| own.desk.both.world.actors[at]);
    let judge = own.by_report(0);
    assess(&mut own.desk, child, judge);
    // 達成に、受入と同じ値のIDを使う
    let same = own.accepted.row.id.0;
    let reuse = |changes: &mut Vec<Change>, id: ProxyId| {
        for change in changes {
            match change {
                Change::Add(Fixed::Achievement { id, .. }) => id.0 = same,
                Change::Add(Fixed::Proxy(own)) => (own.id, own.record) = (id, Some(same)),
                _ => {}
            }
        }
    };
    own.desk.both.acting = Some((agent, admin));
    let (_, mut changes) = achieving(&mut own.desk, child);
    let proxy = ProxyId(own.desk.both.id());
    reuse(&mut changes, proxy);
    own.desk.hand(&changes);
    own.desk.both.acting = None;

    // 代理の達成を認めない代わりに、本人の受入を取り消す
    let (_, _, mut wrong) = undoing(&mut own.desk, &own.accepted, true);
    for change in &mut wrong {
        if let Change::End(End::Proxy { id, .. }) = change {
            *id = proxy;
        }
    }
    own.desk.refuse_all("達成の代わりに受入を取り消す", &wrong);
    let right = reopening(&mut own.desk, child, AchievementId(same), Some(proxy));
    own.desk.hand(&right);

    // 代理の受入を認めない代わりに、本人の達成を取り消す
    let (_, back, changes) = undoing(&mut own.desk, &own.accepted, false);
    own.desk.hand(&changes);
    own.desk.task = back;
    let (report, _) = hand_in_result(&mut own.desk, &[]);
    own.desk.both.acting = Some((agent, admin));
    let accepted = accept(&mut own.desk, &report);
    own.desk.both.acting = None;
    own.accepted = accepted;
    let judge = own.by_report(0);
    assess(&mut own.desk, child, judge);
    let same = own.accepted.row.id.0;
    let (_, mut changes) = achieving(&mut own.desk, child);
    let Change::Add(Fixed::Achievement { id, .. }) = &mut changes[0] else {
        panic!()
    };
    id.0 = same;
    own.desk.hand(&changes);
    let wrong = reopening(
        &mut own.desk,
        child,
        AchievementId(same),
        Some(own.accepted.proxy),
    );
    own.desk.refuse_all("受入の代わりに達成を取り消す", &wrong);
}

/// WMH-6。根拠の本文か実体が失われた条件では、達成できない
#[test]
fn wmh_6_lost_evidence_does_not_stand() {
    for lost in ["report", "doc", "artifact"] {
        let mut own = Family::new("lost");
        let child = own.child;
        let artifact = own.accepted.report.artifacts[0].0;
        let doc = own.desk.both.world.nodes[5].into();
        let mut judge = own.by_report(0);
        match lost {
            "doc" => judge.evidence = vec![(Ref::Wmh(doc, Some(ver(1)), None), None)],
            "artifact" => {
                let to = Ref::Wmh(artifact.into(), Some(ver(1)), None);
                judge.evidence = vec![(to, None)];
            }
            _ => {}
        }
        assess(&mut own.desk, child, judge);
        let (_, right) = achieving(&mut own.desk, child);
        let conn = own.desk.both.raw();
        let erase = |of: &str| {
            let sql = format!("UPDATE texts SET body = 'x', erasures = erasures + 1 WHERE {of}");
            assert_eq!(conn.execute(&sql, []).unwrap(), 1, "{sql}");
        };
        let report = own.accepted.report.id.0;
        match lost {
            "report" => erase(&format!("field = 'body' AND of_id = '{report}'")),
            "doc" => erase("field = 'body' AND of_kind = 'doc'"),
            _ => {
                let Object::Artifact(old) = &own.desk.both.world.objects[&artifact.into()] else {
                    panic!()
                };
                let mut now = old.now.clone();
                (now.availability, now.held.rev.0) = (Availability::Lost, 2);
                let told = turned_at(1, artifact, old.now.availability, now.availability);
                let put = Change::Put(Row::Artifact(artifact, now));
                own.desk.hand(&[put, told]);
            }
        }
        drop(conn);
        own.desk.refuse_all(lost, &right);
    }
}

/// WMH-25。代理の評価、達成、取り消しは、判断した人が確かめるまで待つ。達成を認めなければ、取り組み中に
/// 戻る
#[test]
fn wmh_25_proxied_goal_judgements_are_reviewed() {
    let mut own = Family::new("proxied-goals");
    let child = own.child;
    let [admin, agent] = [0, 2].map(|at| own.desk.both.world.actors[at]);
    own.desk.both.acting = Some((agent, admin));
    let judge = own.by_report(0);
    let changes = assessing(&mut own.desk, child, judge);
    own.desk.hand_every_part("代理で評価する", &changes);
    let (first, right) = achieving(&mut own.desk, child);
    fn proxy(changes: &mut [Change]) -> &mut Proxy {
        match changes.last_mut() {
            Some(Change::Add(Fixed::Proxy(own))) => own,
            other => panic!("{other:?}"),
        }
    }
    let task = own.desk.task.id;
    let swaps: Vec<Swap> = vec![
        (
            "種類の違う代理の記録",
            Box::new(|own| proxy(own).decision = Decision::Assess),
        ),
        (
            "記録を指さない代理の記録",
            Box::new(|own| proxy(own).record = None),
        ),
        (
            "ほかの対象の代理の記録",
            Box::new(|own| proxy(own).obj = task.into()),
        ),
        (
            "自分の結果の印",
            Box::new(|own| proxy(own).own_result = true),
        ),
    ];
    refuse_each(&mut own.desk, &right, swaps);
    own.desk.hand_every_part("代理で達成する", &right);

    // 認めない
    own.desk.both.acting = None;
    let id = ProxyId(first.0);
    let changes = reopening(&mut own.desk, child, first, Some(id));
    let swaps: Vec<Swap> = vec![(
        "認めながら取り消す",
        Box::new(|own| {
            let Some(Change::End(End::Proxy { result, .. })) = own.last_mut() else {
                panic!()
            };
            *result = Reviewed::Confirmed;
        }),
    )];
    refuse_each(&mut own.desk, &changes, swaps);
    let mut wrong = changes.clone();
    let Some(Change::End(End::Proxy { reason, .. })) = wrong.last_mut() else {
        panic!()
    };
    *reason = None;
    let why = "有効な判断を認めないのに、理由がない";
    own.desk.refuse_because("理由なく認めない", why, &wrong);
    let only = changes.last().unwrap().clone();
    own.desk.refuse_all("達成を残して、認めない", &[only]);
    // 代理の記録を残して取り消すのは、本人の再開としては正しい
    let count = changes.len();
    own.desk.hand(&changes[..count]);
    assert_eq!(goal(&own.desk, child).now.state, GoalState::Active);

    // もう一度代理で達成し、認めてから、代理で再開する。前の達成には結び付けられない
    own.desk.both.acting = Some((agent, admin));
    let (second, mut right) = achieving(&mut own.desk, child);
    proxy(&mut right).record = Some(first.0);
    own.desk.refuse_all("取り消した達成の代理の記録", &right);
    proxy(&mut right).record = Some(second.0);
    own.desk.hand(&right);
    own.desk.both.acting = None;
    let act = own.desk.goal.made;
    let confirm = |id| {
        let (result, reason) = (Reviewed::Confirmed, None);
        Change::End(End::Proxy {
            id,
            result,
            reason,
            act,
        })
    };
    own.desk.hand(&[confirm(ProxyId(second.0))]);
    assert_eq!(goal(&own.desk, child).now.state, GoalState::Achieved);
    own.desk.both.acting = Some((agent, admin));
    let mut changes = reopening(&mut own.desk, child, second, None);
    // 記録のIDは、試験の中で重ならないようにする
    proxy(&mut changes).id = ProxyId(own.desk.both.id());
    own.desk.hand_every_part("代理で再開する", &changes);
}

/// WMH-13。評価と達成は、書き換えることも、並びに足すこともできない
#[test]
fn wmh_13_goal_judgements_cannot_be_rewritten() {
    let mut own = Family::new("kept-goals");
    let achieved = own.achieve_child();
    let judge = own.by_child(achieved);
    assess(&mut own.desk, own.top, judge);
    let desk = &mut own.desk;
    let lists = ["assessment_evidence", "assessment_children"];
    desk.assert_kept(&["assessments"], &[]);
    desk.assert_kept(&lists, &[]);
    desk.assert_kept(&["achievements"], &["ended_op", "end_reason"]);
    let conn = desk.both.raw();
    conn.pragma_update(None, "foreign_keys", 0).unwrap();
    for sql in [
        "INSERT INTO assessment_evidence(assessment, goal, no, ref)
         SELECT assessment, goal, 9, 'x' FROM assessment_evidence",
        "INSERT INTO assessment_children(assessment, criterion, revision, no, child, achievement)
         SELECT assessment, criterion, revision, 9, 'x', achievement FROM assessment_children",
    ] {
        let refused = conn.execute(sql, []).unwrap_err().to_string();
        assert!(refused.contains("残した行"), "{refused}");
    }
    drop(conn);
    let changes = reopening(desk, own.child, achieved, None);
    desk.hand(&changes);
    desk.assert_kept(&["achievements"], &[]);
}

fn doc(desk: &Desk, id: DocId) -> Doc {
    match &desk.both.world.objects[&id.into()] {
        Object::Doc(own) => own.clone(),
        other => panic!("{other:?}"),
    }
}

/// 前と新しい置き換え先の履歴
fn successor(id: DocId, from: Option<DocId>, to: Option<DocId>) -> Change {
    let [from, to] = [from, to].map(|own| own.map(|id| Value::Obj(id.into())));
    Change::Event(Event {
        from,
        to,
        ..told(EventKind::Replaced, id, None)
    })
}

/// 文書を置き換える変更。今の状態、状態の履歴、置き換え先の履歴の順
fn revising(desk: &Desk, id: DocId, edit: impl FnOnce(&mut DocNow)) -> Vec<Change> {
    let old = doc(desk, id);
    let mut now = old.now.clone();
    now.held.rev.0 += 1;
    edit(&mut now);
    let kind = match now.state {
        DocState::Replaced => EventKind::Replaced,
        _ => EventKind::State,
    };
    let turn = turned(kind, id, State::Doc(old.now.state), State::Doc(now.state));
    let turn = (old.now.state != now.state).then_some(turn);
    let [from, to] = [old.now.replaced_by, now.replaced_by];
    let version = new_version(id, old.now.version.now, now.version.now);
    let mut all = vec![Change::Put(Row::Doc(id, now))];
    all.extend(turn);
    all.extend((from != to).then(|| successor(id, from, to)));
    all.extend(version);
    all
}

/// WMH-12、13。文書は、版を足し、後の文書に置き換えられる。版も置き換えも、履歴と一つずつ合う
#[test]
fn wmh_12_documents_are_revised_and_replaced() {
    let mut desk = Desk::new("documents");
    let lead = desk.both.world.actors[2];
    let [second, third] = [0; 2].map(|_| desk.both.place(|world| world.put_doc(lead)));
    let first = match desk.both.world.nodes[5] {
        Node::Doc(id) => id,
        other => panic!("{other:?}"),
    };
    let act = desk.goal.made;
    let ((body, one), (note, two)) = (desk.text(first, Field::Body), desk.text(first, Field::Note));
    let mut changes = revising(&desk, first, |now| {
        now.state = DocState::Current;
        (now.version.now, now.version.used) = (Some(ver(2)), 2);
    });
    changes.extend([one, two]);
    changes.push(Change::Add(Fixed::DocVersion {
        doc: first,
        version: ver(2),
        body,
        note: Some(note),
        act,
    }));
    desk.hand_every_part("文書の版を足す", &changes);
    let read = desk.read(|view| view.doc_text(first, ver(2))).unwrap();
    assert_eq!((read.body, read.note), (body, Some(note)));

    let by = |next| {
        move |now: &mut DocNow| {
            (now.state, now.replaced_by) = (DocState::Replaced, next);
        }
    };
    let right = revising(&desk, first, by(Some(second)));
    let nobody = DocId(desk.both.id());
    let swap = |own: &mut Vec<Change>, edit: &dyn Fn(&mut DocNow)| {
        let Change::Put(Row::Doc(_, now)) = &mut own[0] else {
            panic!()
        };
        edit(now);
    };
    let event = |own: &mut Vec<Change>, edit: &dyn Fn(&mut Event)| {
        let Change::Event(event) = &mut own[1] else {
            panic!()
        };
        edit(event);
    };
    let swaps: Vec<Swap> = vec![
        (
            "後の文書のない置き換え",
            Box::new(|own| swap(own, &|now| now.replaced_by = None)),
        ),
        (
            "ない文書への置き換え",
            Box::new(|own| {
                swap(own, &|now| now.replaced_by = Some(nobody));
            }),
        ),
        (
            "自分への置き換え",
            Box::new(|own| swap(own, &|now| now.replaced_by = Some(first))),
        ),
        (
            "種類の違う履歴",
            Box::new(|own| event(own, &|own| own.kind = EventKind::State)),
        ),
    ];
    refuse_each(&mut desk, &right, swaps);
    let states = [DocState::Current, DocState::Replaced].map(State::Doc);
    let only = turned(EventKind::Replaced, first, states[0], states[1]);
    let other = successor(first, None, Some(third));
    for (name, at, new) in [
        ("ほかの置き換え先の履歴", 2, other),
        ("置き換え先の代わりに状態を挙げた履歴", 2, only),
        (
            "値のない置き換えの履歴",
            2,
            Change::Event(told(EventKind::Replaced, first, None)),
        ),
    ] {
        let mut wrong = right.clone();
        wrong[at] = new;
        desk.refuse_all(name, &wrong);
    }
    let misfit = "置き換えの履歴が、対象に合わない";
    let flags = [false, true].map(|own| Some(Value::Flag(own)));
    let (obj, state) = (Value::Obj(second.into()), Value::State(states[1]));
    for (obj_of, from, to) in [
        (Obj::from(first), flags[0].clone(), flags[1].clone()),
        (first.into(), None, flags[1].clone()),
        (first.into(), Some(state.clone()), Some(obj.clone())),
        (first.into(), Some(obj), Some(state)),
        (desk.task.id.into(), None, None),
    ] {
        let event = Event {
            from,
            to,
            ..told(EventKind::Replaced, obj_of, None)
        };
        let event = [Change::Event(event)];
        desk.refuse_because("状態でも置き換え先でもない値", misfit, &event);
    }
    let kept = revising(&desk, first, |now| now.replaced_by = Some(second));
    desk.refuse_all("置き換えていないのに、後の文書がある", &kept);

    // 同じ操作で作った文書には、置き換えられない
    let mut new = doc(&desk, second);
    new.id = DocId(desk.both.id());
    let ((title, one), (body, two)) = (
        desk.text(new.id, Field::Title),
        desk.text(new.id, Field::Body),
    );
    (new.now.title, new.now.held.rev) = (title, Rev(1));
    let version = Change::Add(Fixed::DocVersion {
        doc: new.id,
        version: ver(1),
        body,
        note: None,
        act,
    });
    let id = new.id;
    let made = [one, two, version, Change::Make(Object::Doc(new))];
    let on = revising(&desk, first, by(Some(id)));
    desk.refuse_all("新しい文書への置き換え", &[&made[..], &on[..]].concat());
    desk.hand_every_part("置き換える", &right);

    // たどると元に戻る
    let back = revising(&desk, second, by(Some(first)));
    desk.refuse_all("互いを置き換える", &back);
    let on = revising(&desk, second, by(Some(third)));
    desk.hand(&on);
    let round = revising(&desk, third, by(Some(first)));
    desk.refuse_all("一回りする置き換え", &round);
    // 後の文書を替える
    let again = revising(&desk, first, by(Some(third)));
    desk.refuse_all("履歴のない、後の文書の替え", &again[..1]);
    desk.hand(&again);
    // 置き換えを取り消す
    let back = revising(&desk, first, |now| {
        (now.state, now.replaced_by) = (DocState::Current, None);
    });
    desk.hand_every_part("現行に戻す", &back);
}

/// WMH-13。一つの操作で足す版は、番号の増える順で、最後が今の版。履歴を省けるのは、作ったときの最初の版
/// だけ
#[test]
fn wmh_13_versions_are_added_in_order() {
    let mut desk = Desk::new("version-order");
    let first = match desk.both.world.nodes[5] {
        Node::Doc(id) => id,
        other => panic!("{other:?}"),
    };
    let act = desk.goal.made;
    let version = |desk: &mut Desk, doc: DocId, at: u64| {
        let (body, text) = desk.text(doc, Field::Body);
        let row = Fixed::DocVersion {
            doc,
            version: ver(at),
            body,
            note: None,
            act,
        };
        vec![text, Change::Add(row)]
    };
    let step = |doc, from: u64, to: u64| new_version(doc, Some(ver(from)), Some(ver(to)));
    let rows = [2, 3].map(|at| version(&mut desk, first, at));
    let put = revising(&desk, first, |now| {
        (now.version.now, now.version.used) = (Some(ver(3)), 3);
    });
    let put = put[..1].to_vec();
    let told = |steps: [(u64, u64); 2]| steps.map(|(a, b)| step(first, a, b).unwrap()).to_vec();
    let [two, three] = rows;
    // 最後の版は、今の版に合わせる
    let mut last = put.clone();
    let Change::Put(Row::Doc(_, now)) = &mut last[0] else {
        panic!()
    };
    (now.version.now, now.version.used) = (Some(ver(4)), 4);
    let back = [
        three.clone(),
        two.clone(),
        version(&mut desk, first, 4),
        last,
        told([(1, 3), (3, 2)]),
        vec![step(first, 2, 4).unwrap()],
    ];
    let why = "版の番号が、使った番号か今の版に合わない";
    desk.refuse_because("番号の減る順の版", why, &back.concat());
    let right = [two, three, put, told([(1, 2), (2, 3)])];
    desk.hand_every_part("二つの版を足す", &right.concat());

    // 作るときに、二つの版を足す
    let mut new = doc(&desk, first);
    new.id = DocId(desk.both.id());
    let (title, text) = desk.text(new.id, Field::Title);
    (new.now.title, new.now.held.rev) = (title, Rev(1));
    (new.now.version.now, new.now.version.used) = (Some(ver(2)), 2);
    let id = new.id;
    let rows = [1, 2].map(|at| version(&mut desk, id, at)).concat();
    let made = [vec![text, Change::Make(Object::Doc(new))], rows].concat();
    desk.refuse_all("作ったときの、二つ目の版の履歴がない", &made);
    let told = step(id, 1, 2).unwrap();
    desk.hand(&[made, vec![told]].concat());
}
