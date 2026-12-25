//! 条件の評価、達成、中止、再開の試験。別の判定は、前の世界と入力から、あるはずの世界を作って比べる。

use std::{collections::BTreeSet, vec};

use super::{accept::accept, examples::refused, goals::*, tasks::*, *};

// ---- 別の判定 ----

/// 今の条件への、最後の評価。
fn last_of(world: &World, row: (CriterionId, u32)) -> Option<&Assessment> {
    let mut all = world.assessments.iter().rev();
    all.find(|own| (own.criterion, own.revision) == row)
}

fn achieved_now(world: &World, id: GoalId) -> Option<AchievementId> {
    let mut all = world.achievements.iter();
    all.find(|(_, own)| own.0 == id && own.2).map(|own| *own.0)
}

/// 報告の、取り消していない受入。
fn accepted_now(world: &World, id: ReportId) -> Option<AcceptanceId> {
    let mut all = world.acceptances.values();
    let own = all.find(|(own, live)| *live && own.report == id);
    own.map(|own| own.0.id)
}

fn is_gone(world: &World, to: &Ref<TextId>) -> bool {
    match to {
        Ref::Wmh(obj, version, _) => world.lost.contains(&(*obj, *version)),
        _ => false,
    }
}

/// 参照の中の文章が、消されたか。
fn is_blotted(world: &World, to: &Ref<TextId>) -> bool {
    let words = words_in(to);
    words.iter().any(|id| world.erased.contains(id))
}

/// 「満たした」と評価され、その時の達成と受入が一度も取り消されず、根拠が失われていないか。
fn holds_still(world: &World, row: (CriterionId, u32)) -> bool {
    last_of(world, row).is_some_and(|own| {
        let children = own.children.iter().all(|own| world.achievements[&own.1].2);
        let grounds = own.evidence.iter().all(|(id, accepted)| {
            let live = accepted.is_none_or(|id| world.acceptances[&id].1);
            let to = &world.refs[id].2;
            live && !is_gone(world, to) && !is_blotted(world, to)
        });
        own.result == Assessed::Met && children && grounds
    })
}

/// 今の条件の「満たした」の根拠に、受入を使っているか。
pub fn rests_on(world: &World, id: GoalId, accepted: AcceptanceId) -> bool {
    rows(world, id).into_iter().any(|row| {
        let last = last_of(world, row).filter(|own| own.result == Assessed::Met);
        last.is_some_and(|own| own.evidence.iter().any(|own| own.1 == Some(accepted)))
    })
}

/// 3章から5章の条件。`judge` は、渡し方の決まりに合う、判断した人。
pub fn allowed(world: &World, request: &Request, op: &Op, judge: &Actor) -> bool {
    let shows = |obj: Obj| shown(world, obj, reader_of(request));
    let find = |id: GoalId, expect: Option<Rev>| {
        let own = shows(id.into()).then(|| goal(world, id));
        own.filter(|own| expect.is_none_or(|rev| rev == own.now.held.rev))
    };
    let may = |own: &Goal, right| holds(world, judge.id, right, Node::Goal(own.id));
    let state = |own: &Goal| own.now.state;
    judge.kind != ActorKind::Automation
        && match op {
            Op::GoalAssess(assess) => find(assess.goal, assess.expect).is_some_and(|own| {
                let row = rows(world, own.id)
                    .into_iter()
                    .find(|row| row.0 == assess.criterion);
                let stands = own.now.assignee == Some(judge.id)
                    || may(&own, Right::Plan)
                    || may(&own, Right::Achieve);
                let named = assess.evidence.iter().all(|to| {
                    pinned(to)
                        && match to {
                            Ref::Wmh(obj, version, _) => {
                                shows(*obj)
                                    && version.is_none_or(|at| world.versions.contains(&(*obj, at)))
                            }
                            _ => true,
                        }
                });
                let grounds = || {
                    assess.evidence.iter().all(|to| {
                        let accepted = match to {
                            Ref::Wmh(obj, ..) if obj.kind == Kind::Report => {
                                accepted_now(world, ReportId(obj.id)).is_some()
                            }
                            _ => true,
                        };
                        let bare = to.clone().map(|_| TextId(Ulid::from_bits(5)));
                        accepted && !is_gone(world, &bare)
                    })
                };
                named
                    && stands
                    && state(&own) == GoalState::Active
                    && row.is_some_and(|row| {
                        let children = &world.criteria[&row].1;
                        assess.result != Assessed::Met
                            || (children.iter().all(|id| achieved_now(world, *id).is_some())
                                && (!children.is_empty() || !assess.evidence.is_empty())
                                && grounds())
                    })
            }),
            Op::GoalAchieve(achieve) => find(achieve.goal, achieve.expect).is_some_and(|own| {
                achieve.expect.is_some()
                    && may(&own, Right::Achieve)
                    && state(&own) == GoalState::Active
                    && rows(world, own.id)
                        .into_iter()
                        .all(|row| holds_still(world, row))
            }),
            Op::GoalAbandon(turn) => find(turn.goal, turn.expect).is_some_and(|own| {
                let makes = state(&own) == GoalState::Candidate && own.made.by == judge.id;
                filled(&turn.reason).is_some()
                    && (makes || may(&own, Right::Manage))
                    && [GoalState::Candidate, GoalState::Active].contains(&state(&own))
            }),
            Op::GoalReopen(turn) => find(turn.goal, turn.expect).is_some_and(|own| {
                filled(&turn.reason).is_some()
                    && match state(&own) {
                        GoalState::Achieved => may(&own, Right::Achieve),
                        GoalState::Abandoned => may(&own, Right::Manage),
                        _ => false,
                    }
            }),
            other => panic!("{other:?}"),
        }
}

/// 通った判断の、前と後を比べる。
pub fn check(
    world: &World,
    old: &World,
    request: &Request,
    op: &Op,
    outcome: &Outcome,
    seen: &mut BTreeSet<String>,
) {
    use GoalState::*;
    let act = outcome.act;
    let agent = world.actor(act.by).kind == ActorKind::Agent;
    let (id, field, text) = match op {
        Op::GoalAssess(own) => (own.goal, Field::Note, own.note.as_deref()),
        Op::GoalAchieve(own) => (own.goal, Field::Note, own.note.as_deref()),
        Op::GoalAbandon(own) | Op::GoalReopen(own) => {
            (own.goal, Field::Reason, Some(own.reason.as_str()))
        }
        other => panic!("{other:?}"),
    };
    let obj = Obj::from(id);
    let mut own = goal(old, id);
    let (from, version) = (own.now.state, own.now.version.now);
    let was_achieved = achieved_now(old, id);
    let (to, decision) = match op {
        Op::GoalAssess(_) => (Active, Decision::Assess),
        Op::GoalAchieve(_) => (Achieved, Decision::Achieve),
        Op::GoalAbandon(_) => (Abandoned, Decision::Cancel),
        _ if version.is_none() => (Candidate, Decision::Reopen),
        _ => (Active, Decision::Reopen),
    };

    // WMH-7、18：変わるのは、このGoalの状態と更新番号だけ
    own.now.state = to;
    own.now.held.rev.0 += 1;
    let mut expected = old.objects.clone();
    expected.insert(obj, Object::Goal(own));
    assert_eq!(world.objects, expected, "{op:?}");
    assert_eq!(world.goal_versions, old.goal_versions);
    assert_eq!(world.criteria, old.criteria);
    assert_eq!(
        (&world.task_goals, &world.acceptances),
        (&old.task_goals, &old.acceptances)
    );
    assert_eq!(
        (&world.handed, &world.entrusted),
        (&old.handed, &old.entrusted)
    );

    // 書いた文章は、注記か理由の一つだけ
    let texts = outcome.changes.iter().filter_map(|change| match change {
        Change::Text(own) if own.field != Field::Reference => Some(own),
        _ => None,
    });
    let texts: Vec<_> = texts.collect();
    let given = text.and_then(filled).map(|text| (obj, field, text));
    assert!(
        texts
            .iter()
            .map(|own| (own.of, own.field, own.body.clone()))
            .eq(given)
    );
    for own in &texts {
        assert_eq!(own.audience.is_some(), agent);
        if let (Some(own), Conversation::Value(ai)) = (&own.audience, &request.conversation) {
            let limit = Audience {
                ai: ai.clone(),
                external: External::Public,
            };
            assert!(flow::within(own, &limit));
        }
    }
    let text = texts.first().map(|own| own.id);

    // 評価の行。根拠には、その時の受入を、必要な子には、その時の達成を付ける
    let (before, added) = world.assessments.split_at(old.assessments.len());
    assert_eq!(before, old.assessments);
    let mut record = None;
    if let Op::GoalAssess(assess) = op {
        let [row] = added else { panic!("{added:?}") };
        let revision = rows(old, id)
            .into_iter()
            .find(|own| own.0 == assess.criterion);
        let revision = revision.unwrap().1;
        let met = assess.result == Assessed::Met;
        let children = old.criteria[&(assess.criterion, revision)].1.iter();
        let children = children
            .filter(|_| met)
            .map(|id| (*id, achieved_now(old, *id).unwrap()));
        let evidence = row.evidence.iter().zip(&assess.evidence);
        for ((id, accepted), given) in evidence {
            let (from, role, to) = world.refs[id].clone();
            assert_eq!((from, role), (obj, Role::Evidence));
            assert_eq!(written(world, &to), *given);
            let live = match given {
                Ref::Wmh(obj, ..) if obj.kind == Kind::Report => {
                    accepted_now(old, ReportId(obj.id))
                }
                _ => None,
            };
            assert_eq!(*accepted, live);
            seen.extend(live.map(|_| "受け入れた報告を根拠にする".into()));
            seen.extend((met && live.is_none()).then(|| "外の根拠を使う".into()));
        }
        assert_eq!(row.evidence.len(), assess.evidence.len());
        let expected = Assessment {
            id: row.id,
            goal: id,
            criterion: assess.criterion,
            revision,
            result: assess.result,
            evidence: row.evidence.clone(),
            children: children.collect(),
            note: text,
            act,
        };
        assert_eq!(*row, expected);
        assert!(old.assessments.iter().all(|own| own.id != row.id));
        record = Some(row.id.0);
        for (name, happened) in [
            ("子の達成で満たす", !row.children.is_empty()),
            ("根拠を省いて満たす", met && row.evidence.is_empty()),
            ("満たしていないとする", !met),
            (
                "崩れた条件を評価し直す",
                last_of(old, (row.criterion, revision))
                    .is_some_and(|own| own.result == Assessed::Met)
                    && !holds_still(old, (row.criterion, revision)),
            ),
        ] {
            seen.extend(happened.then(|| name.into()));
        }
    } else {
        assert_eq!(added, []);
    }

    // 達成の行。取り消したものは、残して終わらせる
    let mut achievements = old.achievements.clone();
    if to == Achieved {
        let new = achieved_now(world, id).unwrap();
        assert!(!old.achievements.contains_key(&new));
        achievements.insert(new, (id, version.unwrap(), true));
        record = Some(new.0);
        seen.extend(
            (!rows(old, id)
                .iter()
                .any(|row| last_of(old, *row).unwrap().children.is_empty()))
            .then(|| "子の達成だけで達成する".into()),
        );
    }
    if let Some(ended) = was_achieved {
        achievements.get_mut(&ended).unwrap().2 = false;
        record = Some(ended.0);
        let ends = outcome.changes.iter().filter_map(|change| match change {
            Change::End(own) => Some(own.clone()),
            _ => None,
        });
        let reason = text;
        assert!(ends.eq([End::Achievement {
            id: ended,
            reason,
            act
        }]));
        seen.insert("達成を取り消す".into());
    }
    assert_eq!(world.achievements, achievements);
    seen.extend((from == Abandoned).then(|| "中止から戻す".into()));
    seen.extend((to == Candidate).then(|| "候補に戻す".into()));

    // その達成で「満たした」とした、読める親だけを知らせる
    let mut warned = BTreeSet::new();
    for object in old.objects.values() {
        let Object::Goal(parent) = object else {
            continue;
        };
        let uses = rows(old, parent.id).into_iter().any(|row| {
            let last = last_of(old, row).filter(|own| own.result == Assessed::Met);
            let mut children = last.iter().flat_map(|own| &own.children);
            was_achieved.is_some_and(|ended| children.any(|own| own.1 == ended))
        });
        let shows = shown(old, parent.id.into(), reader_of(request));
        if uses && shows {
            warned.insert((Obj::from(parent.id), parent.now.version.now));
        }
        seen.extend((uses && shows).then(|| "使った親がいる".into()));
    }
    let told: Vec<_> = others(outcome)
        .iter()
        .map(|own| (own.code, own.obj.unwrap()))
        .collect();
    assert!(told.iter().all(|own| own.0 == WarningCode::UsedBy));
    assert_eq!(told.len(), warned.len());
    assert_eq!(
        told.into_iter().map(|own| own.1).collect::<BTreeSet<_>>(),
        warned
    );

    // 返事、履歴、代理の記録
    let items = outcome
        .items
        .iter()
        .map(|own| (own.obj, own.rev, own.version, own.made));
    assert!(items.eq([(obj, goal(world, id).now.held.rev, version, false)]));
    assert_eq!(outcome.grant, None);
    let state = |own| Some(Value::State(State::Goal(own)));
    let event = match op {
        Op::GoalAssess(_) => Event {
            version,
            ..Event::new(EventKind::Assessment, obj)
        },
        _ => Event {
            version,
            from: state(from),
            to: state(to),
            reason: text.filter(|_| field == Field::Reason),
            ..Event::new(EventKind::State, obj)
        },
    };
    let events = outcome.changes.iter().filter_map(|change| match change {
        Change::Event(own) => Some(own.clone()),
        _ => None,
    });
    assert!(events.eq([event]), "{op:?}");
    let noted = outcome.changes.iter().filter_map(|change| match change {
        Change::Add(Fixed::Proxy(own)) => Some((
            (own.obj, own.version, own.decision),
            (own.record, own.own_result, own.act),
        )),
        _ => None,
    });
    let proxied = act.by != act.decided_by;
    assert!(noted.eq(proxied.then_some(((obj, version, decision), (record, false, act)))));
}

/// どのGoalの条件でも、崩れていないかの答えが、行を直接見た答えと同じになる（WMH-6）。
pub fn check_standing(world: &World) {
    for on in &world.nodes {
        let Node::Goal(id) = on else { continue };
        let all = criteria_standing(world, *id).unwrap();
        let expected: Vec<_> = rows(world, *id)
            .into_iter()
            .map(|row| (row, last_of(world, row).cloned(), holds_still(world, row)))
            .collect();
        let got = all.into_iter().map(|own| {
            let met = own.is_met();
            let result = own.assessment.as_ref().map(|own| own.result);
            assert!(own.recheck.is_empty() || result == Some(Assessed::Met));
            ((own.id, own.revision), own.assessment, met)
        });
        assert_eq!(got.collect::<Vec<_>>(), expected);
    }
}

// ---- 場面 ----

/// 最初の条件の評価。
pub fn assess(world: &World, goal: GoalId, result: Assessed, evidence: Vec<Ref>) -> GoalAssess {
    GoalAssess {
        goal,
        expect: None,
        criterion: goals::rows(world, goal)[0].0,
        result,
        evidence,
        note: None,
    }
}

fn met(world: &World, goal: GoalId, evidence: Vec<Ref>) -> Op {
    Op::GoalAssess(assess(world, goal, Assessed::Met, evidence))
}

fn achieve(world: &World, id: GoalId) -> Op {
    Op::GoalAchieve(GoalAchieve {
        goal: id,
        expect: Some(goal(world, id).now.held.rev),
        note: None,
    })
}

fn turn(goal: GoalId) -> GoalTurn {
    GoalTurn {
        goal,
        expect: None,
        reason: "理由".into(),
    }
}

fn abandon(goal: GoalId) -> Op {
    Op::GoalAbandon(turn(goal))
}

fn reopen(goal: GoalId) -> Op {
    Op::GoalReopen(turn(goal))
}

/// 中身の変わらない、外の根拠。
fn outside() -> Ref {
    Ref::parse("git:9f1c2d3@1111aaaa:docs/list.md").unwrap()
}

fn to_report(id: ReportId) -> Ref {
    Ref::Wmh(id.into(), None, None)
}

/// 外の根拠で「満たした」とし、達成する。
fn achieved(world: &mut World, owner: ActorId, id: GoalId) {
    let op = met(world, id, vec![outside()]);
    world.run(&by(owner), &op);
    let op = achieve(world, id);
    world.run(&by(owner), &op);
}

fn standing_of(world: &World, id: GoalId) -> Vec<(Option<Assessed>, Vec<Recheck>)> {
    let all = criteria_standing(world, id).unwrap().into_iter();
    all.map(|own| (own.assessment.map(|own| own.result), own.recheck))
        .collect()
}

/// 受け入れたTaskと、その報告。
fn accepted(world: &mut World, owner: ActorId) -> (TaskId, ReportId) {
    let task = world.put_fixed_task(owner, None, TaskState::Done);
    (task, world.accepted(task).unwrap().unwrap().report)
}

fn unaccept(task: TaskId) -> Op {
    Op::TaskCorrect(TaskCorrect {
        task,
        expect: None,
        reason: "理由".into(),
    })
}

/// `contracts/wmh-io/examples` の `goal-assess`、`goal-achieve`、`goal-abandon`、`goal-reopen` の返す形。
#[test]
fn answers_look_like_the_examples() {
    let (mut world, [user, _, _, worker, automation]) = team_of_five();
    let row = |outcome: &Outcome| {
        let [own] = &outcome.items[..] else { panic!() };
        let version = own.version.map(Ver::number);
        (own.state.name(), version, own.rev.0, own.made)
    };
    let id = active(&mut world, user);
    let unmet = Op::GoalAssess(assess(&world, id, Assessed::Unmet, vec![]));
    let outcome = world.run(&by(user), &unmet);
    assert_eq!(row(&outcome), ("active", Some(1), 3, false));

    let reject = refused(world.decide(&by(user), &achieve(&world, id)));
    assert_eq!((reject.code(), reject.rule()), (Code::Blocked, Some(6)));
    assert_eq!(
        (reject.next(), reject.refs),
        (&[Next::GoalAssess][..], vec![(id.into(), None)])
    );
    assert_eq!(reject.criteria, [rows(&world, id)[0].0]);

    let (_, report) = accepted(&mut world, user);
    let op = met(&world, id, vec![to_report(report)]);
    let outcome = world.run(&by(user), &op);
    assert_eq!(row(&outcome), ("active", Some(1), 4, false));
    let reject = refused(world.decide(&by(automation), &achieve(&world, id)));
    assert_eq!(
        (reject.code(), reject.rule()),
        (Code::NotPermitted, Some(23))
    );
    let op = achieve(&world, id);
    let outcome = world.run(&by(user), &op);
    assert_eq!(row(&outcome), ("achieved", Some(1), 5, false));
    let outcome = world.run(&by(user), &reopen(id));
    assert_eq!(row(&outcome), ("active", Some(1), 6, false));
    let outcome = world.run(&by(user), &abandon(id));
    assert_eq!(row(&outcome), ("abandoned", Some(1), 7, false));
    let outcome = world.run(&by(user), &reopen(id));
    assert_eq!(row(&outcome), ("active", Some(1), 8, false));

    let bare = add(&mut world, &by(worker), candidate(user));
    let outcome = world.run(&by(user), &abandon(bare));
    assert_eq!(row(&outcome), ("abandoned", None, 2, false));
}

/// WMH-18：移れるのは3章の表のとおり。一度も取り組んでいなければ、再開すると候補に戻る。
#[test]
fn wmh_18_only_listed_moves() {
    use GoalState::*;
    let (mut world, [user, ..]) = team_of_five();
    let open = add(&mut world, &by(user), candidate(user));
    let [busy, done, gone] = [0; 3].map(|_| active(&mut world, user));
    let op = met(&world, busy, vec![outside()]);
    world.run(&by(user), &op);
    achieved(&mut world, user, done);
    world.run(&by(user), &abandon(gone));
    let never = add(&mut world, &by(user), candidate(user));
    world.run(&by(user), &abandon(never));
    for (id, state, moves) in [
        (open, Candidate, [None, None, Some(Abandoned), None]),
        (
            busy,
            Active,
            [Some(Active), Some(Achieved), Some(Abandoned), None],
        ),
        (done, Achieved, [None, None, None, Some(Active)]),
        (gone, Abandoned, [None, None, None, Some(Active)]),
        (never, Abandoned, [None, None, None, Some(Candidate)]),
    ] {
        assert_eq!(goal(&world, id).now.state, state);
        let ops = [
            met(&world, id, vec![outside()]),
            achieve(&world, id),
            abandon(id),
            reopen(id),
        ];
        for (op, expected) in ops.into_iter().zip(moves) {
            let mut world = world.clone();
            match expected {
                None => assert_eq!(
                    why(world.decide(&by(user), &op)),
                    (Reason::WrongState, vec![id.into()])
                ),
                Some(to) => {
                    world.run(&by(user), &op);
                    assert_eq!(goal(&world, id).now.state, to);
                    let live = world.achievement(id).unwrap().is_some();
                    assert_eq!(live, to == Achieved);
                }
            }
        }
    }
    // 再開しても、定義と版は変わらない
    let mut world = world.clone();
    let before = goal(&world, never).now.draft;
    world.run(&by(user), &reopen(never));
    let now = goal(&world, never).now;
    assert_eq!((now.draft, now.version.now), (before, None));
    world.run(&by(user), &start_goal(never));
}

/// WMH-6：今の版の条件が、すべて「満たした」でなければ達成できない。足りない条件をすべて示す。
#[test]
fn wmh_6_every_criterion_is_met() {
    let (mut world, [user, ..]) = team_of_five();
    let id = active(&mut world, user);
    let three = ["一", "二", "三"].map(criterion).to_vec();
    world.run(&by(user), &with_criteria(id, three));
    let all: Vec<_> = rows(&world, id).into_iter().map(|own| own.0).collect();
    for (at, result, left) in [
        (0, Assessed::Met, vec![all[1], all[2]]),
        (1, Assessed::Unmet, vec![all[1], all[2]]),
        (2, Assessed::Unknown, vec![all[1], all[2]]),
        (1, Assessed::Met, vec![all[2]]),
        (2, Assessed::Met, vec![]),
        // 後の評価が効く
        (0, Assessed::Unmet, vec![all[0]]),
        (0, Assessed::Met, vec![]),
    ] {
        let own = GoalAssess {
            criterion: all[at],
            ..assess(&world, id, result, vec![outside()])
        };
        world.run(&by(user), &Op::GoalAssess(own));
        let got = world.decide(&by(user), &achieve(&world, id));
        match left.is_empty() {
            true => assert!(got.is_ok(), "{got:?}"),
            false => {
                let reject = refused(got);
                assert_eq!(
                    (reject.reason, reject.criteria),
                    (Reason::CriteriaUnmet, left)
                );
            }
        }
    }
}

/// 4章：文面も必要な子も変わらない条件の評価は、次の版に引き継ぐ。変わった条件は未確認に戻る。
#[test]
fn wmh_6_an_assessment_follows_an_unchanged_criterion() {
    let (mut world, [user, ..]) = team_of_five();
    let id = active(&mut world, user);
    world.run(
        &by(user),
        &with_criteria(id, vec![criterion("一"), criterion("二")]),
    );
    let [first, second] = [0, 1].map(|at| rows(&world, id)[at].0);
    for criterion in [first, second] {
        let own = GoalAssess {
            criterion,
            ..assess(&world, id, Assessed::Met, vec![outside()])
        };
        world.run(&by(user), &Op::GoalAssess(own));
    }
    let named = |id, text: &str| CriterionInput {
        id: Some(id),
        ..criterion(text)
    };
    let edit = with_criteria(id, vec![named(second, "直した"), named(first, "一")]);
    world.run(&by(user), &edit);
    let states = standing_of(&world, id);
    assert_eq!(states, [(None, vec![]), (Some(Assessed::Met), vec![])]);
    // 文面を戻しても、前の評価は戻らない
    let edit = with_criteria(id, vec![named(second, "二"), named(first, "一")]);
    world.run(&by(user), &edit);
    assert_eq!(standing_of(&world, id)[0], (None, vec![]));
    // 必要な子を足しても、確かめ直す
    let child = active(&mut world, user);
    let own = CriterionInput {
        requires: Some(vec![child]),
        ..named(first, "一")
    };
    world.run(&by(user), &with_criteria(id, vec![own]));
    assert_eq!(standing_of(&world, id), [(None, vec![])]);
}

/// WMH-6：「満たした」には根拠が要る。報告は、今も有効な受入のあるもの、必要な子は、すべて達成したもの。
#[test]
fn wmh_6_what_makes_a_criterion_met() {
    let (mut world, [user, _, _, worker, _]) = team_of_five();
    let id = active(&mut world, user);
    let reject = refused(world.decide(&by(user), &met(&world, id, vec![])));
    assert_eq!(
        (reject.code(), reject.missing()),
        (Code::InvalidInput, vec![Input::Evidence])
    );
    // 受入待ち、差し戻し、記録だけ、受入を取り消した報告は、「満たした」の根拠にできない
    let waiting = world.put_fixed_task(user, Some(worker), TaskState::InReview);
    let pending = self::task(&world, waiting).now.in_review.unwrap();
    let (_, recorded, artifact) = world.put_report(waiting, worker, &[]);
    let (task, taken) = accepted(&mut world, user);
    world.run(&by(user), &unaccept(task));
    for report in [pending, recorded, taken] {
        let got = world.decide(
            &by(user),
            &met(&world, id, vec![outside(), to_report(report)]),
        );
        assert_eq!(why(got), (Reason::EvidenceNotAccepted, vec![report.into()]));
        for result in [Assessed::Unmet, Assessed::Unknown] {
            let own = Op::GoalAssess(assess(&world, id, result, vec![to_report(report)]));
            assert!(world.decide(&by(user), &own).is_ok());
        }
    }
    let accept = Op::TaskAccept(accept(&world, waiting));
    world.run(&by(user), &accept);
    let live = world.accepted(waiting).unwrap().unwrap().id;
    let one = Ver::new(1);
    let of_artifact = Ref::Wmh(artifact.into(), one, None);
    let op = met(&world, id, vec![to_report(pending), of_artifact.clone()]);
    world.run(&by(user), &op);
    let own = world.assessments.last().unwrap();
    let kept = own.evidence.iter().map(|own| own.1);
    assert!(kept.eq([Some(live), None]));

    // もう失われたものも、根拠にできない
    world.lost.insert((pending.into(), None));
    let got = world.decide(&by(user), &met(&world, id, vec![to_report(pending)]));
    assert_eq!(why(got), (Reason::EvidenceLost, vec![pending.into()]));

    // 形、版、あることも確かめる
    let nothing = ReportId(Ulid::from_bits(5));
    for (to, reason) in [
        (
            Ref::Wmh(artifact.into(), None, None),
            Reason::Unfit(Input::Evidence),
        ),
        (
            Ref::Wmh(user.into(), None, None),
            Reason::Unfit(Input::Evidence),
        ),
        (
            Ref::Wmh(artifact.into(), Ver::new(2), None),
            Reason::NotFound,
        ),
        (to_report(nothing), Reason::NotFound),
    ] {
        assert_eq!(
            why(world.decide(&by(user), &met(&world, id, vec![to]))).0,
            reason
        );
    }
    let other = GoalAssess {
        criterion: CriterionId(Ulid::from_bits(5)),
        ..assess(&world, id, Assessed::Met, vec![outside()])
    };
    let got = world.decide(&by(user), &Op::GoalAssess(other));
    assert_eq!(why(got).0, Reason::Unfit(Input::Criterion));
}

/// WMH-6：必要な子がある条件は、子がすべて達成していれば、根拠を省ける。読めない子は示さない（WMH-17）。
#[test]
fn wmh_6_17_required_children_are_achieved() {
    let (mut world, [user, ..]) = team_of_five();
    let id = active(&mut world, user);
    let [one, two] = [0; 2].map(|_| active(&mut world, user));
    for child in [one, two] {
        let op = require(&world, id, child, false);
        world.run(&by(user), &op);
    }
    let op = met(&world, id, vec![outside()]);
    let both = vec![one.into(), two.into()];
    assert_eq!(
        why(world.decide(&by(user), &op)),
        (Reason::ChildNotAchieved, both)
    );
    achieved(&mut world, user, one);
    let got = world.decide(&by(user), &op);
    assert_eq!(why(got), (Reason::ChildNotAchieved, vec![two.into()]));
    let mut hidden = world.clone();
    let own = hidden.objects.get_mut(&two.into()).unwrap();
    own.audience_mut().unwrap().ai = deny("codex");
    let got = hidden.decide(&by(user), &op);
    assert_eq!(why(got), (Reason::ChildNotAchieved, vec![]));
    // 「満たしていない」なら、子の達成を待たない
    let unmet = Op::GoalAssess(assess(&world, id, Assessed::Unmet, vec![]));
    assert!(world.decide(&by(user), &unmet).is_ok());

    achieved(&mut world, user, two);
    world.run(&by(user), &met(&world.clone(), id, vec![]));
    let own = world.assessments.last().unwrap().children.clone();
    let expected = [one, two].map(|child| (child, world.achievement(child).unwrap().unwrap()));
    assert_eq!(own, expected);
    let op = achieve(&world, id);
    world.run(&by(user), &op);
}

/// WMH-6：根拠が崩れたら「要再確認」になり、元に戻っても、評価し直すまで消えない。
#[test]
fn wmh_6_a_fallen_ground_stays_until_reassessed() {
    let (mut world, [user, _, _, worker, _]) = team_of_five();
    let id = active(&mut world, user);
    let child = active(&mut world, user);
    let four = ["一", "二", "三", "四"].map(criterion).to_vec();
    world.run(&by(user), &with_criteria(id, four));
    let op = require(&world, id, child, false);
    world.run(&by(user), &op);
    achieved(&mut world, user, child);
    let task = world.put_fixed_task(user, Some(worker), TaskState::InReview);
    let report = self::task(&world, task).now.in_review.unwrap();
    let op = Op::TaskAccept(accept(&world, task));
    world.run(&by(user), &op);
    let doc = world.put_doc(user);
    let artifact = world.put_artifact(user, &[], None);
    let first = Ver::new(1);
    let [doc, artifact] = [Obj::from(doc), artifact.into()];
    let evidence = [
        vec![],
        vec![outside(), to_report(report)],
        vec![Ref::Wmh(doc, first, None)],
        vec![Ref::Wmh(artifact, first, None)],
    ];
    let judge = |world: &mut World, at: usize| {
        let own = GoalAssess {
            criterion: rows(world, id)[at].0,
            ..assess(world, id, Assessed::Met, evidence[at].clone())
        };
        world.run(&by(user), &Op::GoalAssess(own));
    };
    (0..4).for_each(|at| judge(&mut world, at));
    assert!(world.decide(&by(user), &achieve(&world, id)).is_ok());

    // 子を再開して達成し直し、受入を取り消して受け入れ直す
    world.run(&by(user), &reopen(child));
    achieved(&mut world, user, child);
    world.run(&by(user), &unaccept(task));
    let again = runs::told(Reported::Task(task, None), Ending::Succeeded);
    let mut assigned = by(worker);
    assigned.given.reader_arg = None;
    world.run(&assigned, &Op::RunReport(again));
    let op = Op::TaskAccept(accept(&world, task));
    world.run(&by(user), &op);
    world.lost.extend([(doc, first), (artifact, first)]);
    // 次の版が取得できても、前の版を根拠にした評価は崩れたまま
    let Some(Object::Artifact(own)) = world.objects.get_mut(&artifact) else {
        panic!()
    };
    own.now.version = Version {
        now: Ver::new(2),
        used: 2,
    };
    world.versions.push((artifact, Ver::new(2).unwrap()));
    let fallen = [
        Recheck::ChildReopened(child),
        Recheck::ReportNotAccepted(report),
        Recheck::EvidenceLost(doc, first),
        Recheck::EvidenceLost(artifact, first),
    ];
    let expected = fallen.map(|own| (Some(Assessed::Met), vec![own]));
    assert_eq!(standing_of(&world, id), expected);
    // 読めない相手のことは、見せない
    let mut hidden = world.clone();
    for obj in [child.into(), report.into(), doc] {
        let own = hidden.objects.get_mut(&obj).unwrap();
        own.audience_mut().unwrap().ai = deny("codex");
    }
    let shown = |name| {
        let reader = Reader::Ai(provider(name));
        let all = criteria_standing(&hidden, id).unwrap().into_iter();
        all.flat_map(|own| own.recheck_for(&hidden, &reader).unwrap())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        (shown("codex"), shown("claude")),
        (vec![fallen[3]], fallen.to_vec())
    );
    let all: Vec<_> = rows(&world, id).into_iter().map(|own| own.0).collect();
    let reject = refused(world.decide(&by(user), &achieve(&world, id)));
    assert_eq!(
        (reject.reason, reject.criteria),
        (Reason::CriteriaUnmet, all.clone())
    );

    // 取得できる次の版なら、根拠にできる
    let next = GoalAssess {
        criterion: all[3],
        ..assess(
            &world,
            id,
            Assessed::Met,
            vec![Ref::Wmh(artifact, Ver::new(2), None)],
        )
    };
    let mut newer = world.clone();
    newer.run(&by(user), &Op::GoalAssess(next));
    assert_eq!(standing_of(&newer, id)[3].1, []);

    // 評価し直せば消える
    judge(&mut world, 0);
    let live = world.accepted(task).unwrap().unwrap().report;
    for (at, to) in [(1, to_report(live)), (2, outside()), (3, outside())] {
        let own = GoalAssess {
            criterion: all[at],
            ..assess(&world, id, Assessed::Met, vec![to])
        };
        world.run(&by(user), &Op::GoalAssess(own));
    }
    let op = achieve(&world, id);
    world.run(&by(user), &op);

    // 達成した後に崩れても、状態は変わらず、示すだけ
    world.run(&by(user), &reopen(child));
    assert_eq!(goal(&world, id).now.state, GoalState::Achieved);
    assert_eq!(
        standing_of(&world, id)[0].1,
        [Recheck::ChildReopened(child)]
    );
}

/// WMH-6：同じ報告を受け入れ直しても、前の受入で評価した条件は、確かめ直すまで崩れたまま。
#[test]
fn wmh_6_a_new_acceptance_of_the_report_is_not_the_old_one() {
    let (mut world, [user, ..]) = team_of_five();
    let id = active(&mut world, user);
    let (task, report) = accepted(&mut world, user);
    let op = met(&world, id, vec![to_report(report)]);
    world.run(&by(user), &op);
    let first = world.accepted(task).unwrap().unwrap().id;
    world.put_unaccepted(first);
    world.put_accepted(task, report, &[]);
    let fallen = vec![Recheck::ReportNotAccepted(report)];
    assert_eq!(standing_of(&world, id)[0].1, fallen);
    let op = met(&world, id, vec![to_report(report)]);
    world.run(&by(user), &op);
    assert_eq!(standing_of(&world, id)[0].1, []);
}

/// WMH-6：参照の中のパスが消されたら、どこを根拠にしたかを確かめられないので、確かめ直す。
#[test]
fn wmh_6_an_erased_path_is_reassessed() {
    let (mut world, [user, ..]) = team_of_five();
    let id = active(&mut world, user);
    let op = met(&world, id, vec![outside()]);
    world.run(&by(user), &op);
    let own = world.assessments.last().unwrap().evidence[0].0;
    let mut texts = vec![];
    let _ = world.refs[&own].2.clone().map(|text| texts.push(text));
    world.erased.extend(texts);
    let fallen = vec![Recheck::ReferenceErased(own)];
    assert_eq!(standing_of(&world, id), [(Some(Assessed::Met), fallen)]);
    let got = world.decide(&by(user), &achieve(&world, id));
    assert_eq!(why(got).0, Reason::CriteriaUnmet);
    // 同じ根拠を、挙げ直せばよい
    let op = met(&world, id, vec![outside()]);
    world.run(&by(user), &op);
    let op = achieve(&world, id);
    world.run(&by(user), &op);
}

/// WMH-6：パスと見出しのどちらか一つだけが消されても、確かめ直す。
#[test]
fn wmh_6_an_erased_heading_is_reassessed() {
    let (mut world, [user, ..]) = team_of_five();
    let id = active(&mut world, user);
    let to = Ref::parse("git:9f1c2d3@1111aaaa:docs/list.md#sec=a").unwrap();
    let op = met(&world, id, vec![to]);
    world.run(&by(user), &op);
    let own = world.assessments.last().unwrap().evidence[0].0;
    let Ref::Git {
        path: Some(path),
        spot: Some(Spot::Text(heading)),
        ..
    } = world.refs[&own].2
    else {
        panic!()
    };
    assert_ne!(path, heading);
    assert_eq!(standing_of(&world, id), [(Some(Assessed::Met), vec![])]);
    for erased in [heading, path] {
        let mut world = world.clone();
        world.erased.insert(erased);
        let fallen = vec![Recheck::ReferenceErased(own)];
        assert_eq!(standing_of(&world, id), [(Some(Assessed::Met), fallen)]);
        let got = world.decide(&by(user), &achieve(&world, id));
        assert_eq!(why(got).0, Reason::CriteriaUnmet);
    }
}

/// 「満たしていない」「分からない」の根拠は、崩れたかを見ず、受入を取り消しても知らせない。
#[test]
fn an_unmet_ground_is_not_watched() {
    let (mut world, [user, ..]) = team_of_five();
    let [low, high] = [0; 2].map(|_| active(&mut world, user));
    let (task, report) = accepted(&mut world, user);
    for (id, result) in [(low, Assessed::Unmet), (high, Assessed::Met)] {
        let op = Op::GoalAssess(assess(&world, id, result, vec![to_report(report)]));
        world.run(&by(user), &op);
    }
    let outcome = world.run(&by(user), &unaccept(task));
    let warning = Warning {
        code: WarningCode::UsedBy,
        obj: Some((high.into(), Ver::new(1))),
    };
    assert_eq!(outcome.warnings, [warning]);
    assert_eq!(standing_of(&world, low), [(Some(Assessed::Unmet), vec![])]);
    let fallen = vec![Recheck::ReportNotAccepted(report)];
    assert_eq!(standing_of(&world, high), [(Some(Assessed::Met), fallen)]);
}

/// 達成を取り消すと、その達成で「満たした」とした親を知らせる。読めない親は知らせない（WMH-17）。
#[test]
fn wmh_7_17_reopening_tells_the_parents() {
    let (mut world, [user, ..]) = team_of_five();
    let child = active(&mut world, user);
    achieved(&mut world, user, child);
    let [used, hidden, unmet, tied] = [0; 4].map(|_| {
        let id = active(&mut world, user);
        let op = require(&world, id, child, false);
        world.run(&by(user), &op);
        id
    });
    for (id, result) in [
        (used, Assessed::Met),
        (hidden, Assessed::Met),
        (unmet, Assessed::Unmet),
    ] {
        let op = Op::GoalAssess(assess(&world, id, result, vec![]));
        world.run(&by(user), &op);
    }
    let op = achieve(&world, used);
    world.run(&by(user), &op);
    let own = world.objects.get_mut(&hidden.into()).unwrap();
    own.audience_mut().unwrap().ai = deny("codex");
    let before = [used, hidden, unmet, tied].map(|id| goal(&world, id));
    let outcome = world.run(&by(user), &reopen(child));
    let warning = Warning {
        code: WarningCode::UsedBy,
        obj: Some((used.into(), Ver::new(2))),
    };
    assert_eq!((outcome.warnings, outcome.items.len()), (vec![warning], 1));
    // ほかのGoalの状態も更新番号も変わらない
    assert_eq!(
        [used, hidden, unmet, tied].map(|id| goal(&world, id)),
        before
    );
    // 達成し直してから、もう一度取り消しても、前の達成を使った親は知らせない
    achieved(&mut world, user, child);
    let outcome = world.run(&by(user), &reopen(child));
    assert_eq!(outcome.warnings, []);
}

/// 3章の表、WMH-8：評価は担当、`plan`、`achieve`。達成と取り消しは `achieve`。中止と、中止からの再開は `manage`。
#[test]
fn wmh_8_who_judges_a_goal() {
    let (mut world, [user, _, lead, worker, automation]) = team_of_five();
    let mut own = candidate(user);
    own.assignee = Some(lead);
    let id = add(&mut world, &by(user), own.clone());
    world.run(&by(user), &start_goal(id));
    let op = met(&world, id, vec![outside()]);
    world.run(&by(lead), &op);
    let mut done = world.clone();
    let op = achieve(&done, id);
    done.run(&by(user), &op);
    let mut gone = world.clone();
    gone.run(&by(user), &abandon(id));
    let give = |right, to| {
        Op::GrantGive(GrantGive {
            on: Node::Goal(id),
            expect: None,
            power: Power::Right(right),
            to,
            may_delegate: false,
            on_behalf_of: None,
        })
    };
    use Right::*;
    // 評価、達成、中止、達成の取り消し、中止からの再開
    for (right, expected) in [
        (None, [false; 5]),
        (Some(Plan), [true, false, false, false, false]),
        (Some(Achieve), [true, true, false, true, false]),
        (Some(Manage), [false, false, true, false, true]),
    ] {
        for (who, extra) in [(worker, false), (lead, true)] {
            let tries = [&world, &world, &world, &done, &gone];
            let got: [bool; 5] = std::array::from_fn(|at| {
                let mut world = tries[at].clone();
                if let Some(right) = right {
                    world.run(&by(user), &give(right, who));
                }
                let op = match at {
                    0 => met(&world, id, vec![outside()]),
                    1 => achieve(&world, id),
                    2 => abandon(id),
                    _ => reopen(id),
                };
                world.decide(&by(who), &op).is_ok()
            });
            let mut expected = expected;
            expected[0] |= extra;
            assert_eq!(got, expected, "{right:?} {who:?}");
        }
    }
    // 自動処理は、担当でも、任されていても、判断できない
    for right in [Plan, Achieve, Manage] {
        world.run(&by(user), &give(right, automation));
    }
    for op in [
        met(&world, id, vec![outside()]),
        achieve(&world, id),
        abandon(id),
    ] {
        let got = world.decide(&by(automation), &op);
        assert_eq!(why(got).0, Reason::AutomationCannotDecide);
    }
    // 候補なら、起票者も中止できる。再開はできない
    let open = add(&mut world, &by(worker), own);
    assert!(world.decide(&by(lead), &abandon(open)).is_err());
    world.run(&by(worker), &abandon(open));
    assert_eq!(
        why(world.decide(&by(worker), &reopen(open))),
        (no_right(Kind::Goal, &[Right::Manage]), vec![open.into()])
    );
}

/// WMH-11：達成には、読んだときの更新番号が必ず要る。中止と再開には、理由が要る。
#[test]
fn wmh_11_an_achievement_names_what_was_read() {
    let (mut world, [user, ..]) = team_of_five();
    let id = active(&mut world, user);
    let op = met(&world, id, vec![outside()]);
    world.run(&by(user), &op);
    let own = |expect| {
        Op::GoalAchieve(GoalAchieve {
            goal: id,
            expect,
            note: None,
        })
    };
    let reject = refused(world.decide(&by(user), &own(None)));
    assert_eq!(reject.missing(), [Input::Expect]);
    let got = world.decide(&by(user), &own(Some(Rev(2))));
    assert_eq!(why(got).0, Reason::Changed { now: Rev(3) });
    let quiet = GoalTurn {
        reason: " ".into(),
        ..turn(id)
    };
    for op in [Op::GoalAbandon(quiet.clone()), Op::GoalReopen(quiet)] {
        let reject = refused(world.decide(&by(user), &op));
        assert_eq!(reject.missing(), [Input::Reason]);
    }
}

/// WMH-7、3章：Goalを終えても、結んだTaskは変わらない。終わったGoalには、Taskを結べず、外せない。
#[test]
fn wmh_7_an_ended_goal_keeps_its_tasks() {
    let (mut world, [user, ..]) = team_of_five();
    for ends in [true, false] {
        let id = active(&mut world, user);
        let own = TaskAdd {
            goals: vec![id],
            ..whole(user)
        };
        let task = added(&mut world, &by(user), own.clone());
        let before = self::task(&world, task);
        match ends {
            true => achieved(&mut world, user, id),
            false => drop(world.run(&by(user), &abandon(id))),
        }
        assert_eq!(self::task(&world, task), before);
        let free = added(&mut world, &by(user), whole(user));
        let retie = |task, goals| {
            Op::TaskEdit(TaskEdit {
                goals: Some(goals),
                ..edit(task)
            })
        };
        let over = (Reason::WrongState, vec![Obj::from(id)]);
        for op in [Op::TaskAdd(own), retie(free, vec![id]), retie(task, vec![])] {
            assert_eq!(why(world.decide(&by(user), &op)), over);
        }
        // 定義も変えられない。再開すれば、どれもできる
        let redefine = with_criteria(id, vec![criterion("別")]);
        assert_eq!(
            why(world.decide(&by(user), &redefine)).0,
            Reason::WrongState
        );
        world.run(&by(user), &reopen(id));
        assert_eq!(self::task(&world, task), before);
        world.run(&by(user), &retie(free, vec![id]));
        world.run(&by(user), &redefine);
    }
    // 中止した子は、新しく必要な子にできない
    let [top, gone] = [0; 2].map(|_| active(&mut world, user));
    world.run(&by(user), &abandon(gone));
    let got = world.decide(&by(user), &require(&world, top, gone, false));
    assert_eq!(why(got), (Reason::WrongState, vec![gone.into()]));
}

/// WMH-25：代理の記録は、評価では評価を、達成と、その取り消しでは達成を指す。中止と再開は、別の行を指さない。
#[test]
fn wmh_25_what_a_proxy_of_a_goal_names() {
    let (mut world, [user, _, lead, ..]) = team_of_five();
    let id = active(&mut world, user);
    let request = proxy(lead, user);
    let op = met(&world, id, vec![outside()]);
    let first = world.run(&request, &op);
    let assessed = world.assessments.last().unwrap().id.0;
    let op = achieve(&world, id);
    let second = world.run(&request, &op);
    let achieved = world.achievement(id).unwrap().unwrap().0;
    let third = world.run(&request, &reopen(id));
    let fourth = world.run(&request, &abandon(id));
    let fifth = world.run(&request, &reopen(id));
    for (outcome, decision, record) in [
        (first, Decision::Assess, Some(assessed)),
        (second, Decision::Achieve, Some(achieved)),
        (third, Decision::Reopen, Some(achieved)),
        (fourth, Decision::Cancel, None),
        (fifth, Decision::Reopen, None),
    ] {
        let noted = outcome.changes.iter().filter_map(|change| match change {
            Change::Add(Fixed::Proxy(own)) => {
                Some((own.obj, own.version, own.decision, own.record))
            }
            _ => None,
        });
        assert!(
            noted.eq([(id.into(), Ver::new(1), decision, record)]),
            "{decision:?}"
        );
    }
}

/// WMH-17、33：読めない根拠は挙げられない。注記と理由は会話の値に従い、Goalの値は変わらない。
#[test]
fn wmh_17_33_grounds_and_notes() {
    let (mut world, [user, _, lead, ..]) = team_of_five();
    let id = active(&mut world, lead);
    let secret = world.put_doc(user);
    let own = world.objects.get_mut(&secret.into()).unwrap();
    own.audience_mut().unwrap().ai = deny("codex");
    let to = Ref::Wmh(secret.into(), Ver::new(1), None);
    let got = world.decide(&by(lead), &met(&world, id, vec![to.clone()]));
    assert_eq!(why(got), (Reason::Withheld, vec![secret.into()]));
    // 読める相手なら挙げられ、根拠の値はGoalに移らない
    let mut told = by(lead);
    told.given.reader_arg = Some(Reader::Ai(provider("claude")));
    told.conversation = Conversation::Value(deny("codex"));
    let own = GoalAssess {
        note: Some("注記".into()),
        ..assess(&world, id, Assessed::Met, vec![to])
    };
    let outcome = world.run(&told, &Op::GoalAssess(own));
    assert_eq!(goal(&world, id).now.held.audience.ai, Ai::open());
    let note = world.assessments.last().unwrap().note.unwrap();
    let text = &world.texts[&note];
    assert_eq!((text.of, text.field), (id.into(), Field::Note));
    assert_eq!(text.audience.as_ref().unwrap().ai, deny("codex"));
    assert_eq!(outcome.warnings, []);
}
