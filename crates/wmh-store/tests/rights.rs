//! 権利の行。渡す、取り消す、残す。

use serde_json::json;
use wmh_rules::change::{Change, Event, EventKind, Outcome, Value};
use wmh_rules::ids::{ActorId, GrantId, OpId, PermitId, RefId, Rev, TaskId, TextId, Ulid, Ver};
use wmh_rules::reject::Stop;
use wmh_rules::rows::{End, EntrustedBy, Fixed, Grant, Handed, Node, Object, Right, Row, TaskNow};
use wmh_rules::{GrantGive, GrantRevoke, GrantTakeOver, Ids, Op, Power, Request, View, decide};
use wmh_store::{ChangeError, DbView, Done, Input, Position, Reply, StoreError};

mod both;

use both::Both;
use both::world::by;

fn give(on: Node, power: Power, to: ActorId) -> Op {
    Op::GrantGive(GrantGive {
        on,
        expect: None,
        power,
        to,
        may_delegate: false,
        on_behalf_of: None,
    })
}

fn revoke(grant: Ulid) -> Op {
    Op::GrantRevoke(GrantRevoke {
        grant,
        expect: None,
        reason: Some("架空の理由".into()),
    })
}

/// 最初の管理者が決定権者のTask
fn own_task(both: &Both) -> Node {
    both.world.nodes[4]
}

/// 権利と許可は、取り消しても、取り消し済みの印を付けて残る。二度は取り消せない
#[test]
fn what_was_handed_stays_after_it_ends() {
    let mut both = Both::with_nodes("handed");
    let admin = by(both.world.actors[0]);
    let (on, agent) = (own_task(&both), both.world.actors[2]);
    let Node::Task(task) = on else {
        panic!("{on:?}")
    };
    for power in [Power::Right(Right::Accept), Power::OwnResults] {
        both.step(&admin, &give(on, power, agent)).unwrap();
        let (id, (own, live)) = both.world.handed.last_key_value().unwrap();
        let (id, own) = (*id, own.clone());
        assert!(live);
        let read = || {
            let read = both.store.read(|view| {
                let alive = match &own {
                    Handed::Grant(own) => view.grants(on)?.contains(own),
                    Handed::Permit(own) => view.permits(task)?.contains(own),
                };
                Ok::<_, StoreError>((view.handed(id)?, alive))
            });
            read.unwrap()
        };
        assert_eq!(read(), (Some((own.clone(), true)), true));
        both.step(&admin, &revoke(id)).unwrap();
        let read = both.store.read(|view| view.handed(id)).unwrap();
        assert_eq!(read, Some((own, false)));
        let again = both.step(&admin, &revoke(id));
        assert_eq!(again, Err("AlreadyEnded".into()));
    }
    both.compare();
    let reasons: i64 = both
        .raw()
        .query_row(
            "SELECT count(*) FROM grants, own_result_permits AS permits, texts AS a, texts AS b
             WHERE a.id = grants.end_reason AND b.id = permits.end_reason AND a.body = b.body",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(reasons, 1);
}

/// 操作の結果に手を加えて、保存に渡す
fn change(both: &mut Both, op: &Op, edit: impl FnOnce(&mut Outcome)) -> Result<Reply, ChangeError> {
    let mut ids = both.world.ids.clone();
    let request = Request {
        op: OpId(ids.next()),
        ..by(both.world.actors[0])
    };
    let input = Input::new("test", &json!(format!("{op:?}")));
    let done = both.store.change(&request, &input, |view| {
        let mut outcome = decide(view, &mut ids, &request, op)?;
        edit(&mut outcome);
        Ok::<_, Stop<StoreError>>(outcome)
    });
    done.map(|done| match done {
        Done::Applied(reply) => reply,
        Done::Replayed(_) => panic!("送り直していない"),
    })
}

fn event(own: &mut Outcome) -> &mut Event {
    let mut all = own.changes.iter_mut();
    all.find_map(|change| match change {
        Change::Event(own) if own.kind == EventKind::Rights => Some(own),
        _ => None,
    })
    .unwrap()
}

fn task(own: &mut Outcome) -> &mut TaskNow {
    let mut all = own.changes.iter_mut();
    all.find_map(|change| match change {
        Change::Put(Row::Task(_, now)) => Some(now),
        _ => None,
    })
    .unwrap()
}

/// WMH-12。当てられない結果は、何も残さない
#[test]
fn wmh_12_rights_that_do_not_fit_leave_nothing() {
    let mut both = Both::with_nodes("unfit-rights");
    let admin = by(both.world.actors[0]);
    let (on, agent) = (own_task(&both), both.world.actors[2]);
    let accept = Power::Right(Right::Accept);
    both.step(&admin, &give(on, accept, agent)).unwrap();
    let given = *both.world.handed.last_key_value().unwrap().0;

    type Edit = Box<dyn Fn(&mut Outcome)>;
    let grant = |edit: fn(&mut Grant)| -> Edit {
        Box::new(move |own| {
            for change in &mut own.changes {
                if let Change::Add(Fixed::Grant(own)) = change {
                    edit(own);
                }
            }
        })
    };
    let plan = give(on, Power::Right(Right::Plan), agent);
    let cases: Vec<(&str, &Op, Edit)> = vec![
        (
            "いない相手",
            &plan,
            grant(|own| own.to = ActorId(Ulid::from_bits(5))),
        ),
        (
            "ない対象",
            &plan,
            grant(|own| own.on = Node::Task(TaskId(Ulid::from_bits(5)))),
        ),
        (
            "宛先のある権利",
            &plan,
            grant(|own| own.on_behalf_of = Some(own.to)),
        ),
        ("違う記録", &plan, grant(|own| own.act.at.0 += 1)),
        (
            "返事と違うID",
            &plan,
            grant(|own| own.id = GrantId(Ulid::from_bits(5))),
        ),
        (
            "前に渡したID",
            &plan,
            Box::new(move |own| own.grant = Some(given)),
        ),
        (
            "二度目の組",
            &plan,
            Box::new(move |own| {
                let (act, by) = (own.act, EntrustedBy::Grant);
                let to = agent;
                for _ in 0..2 {
                    own.changes.push(Change::Add(Fixed::Entrustment {
                        from: act.by,
                        to,
                        by,
                        act,
                    }));
                }
            }),
        ),
        (
            "まだ保存できない資料",
            &plan,
            Box::new(|own| {
                let inputs = &mut task(own).draft.as_mut().unwrap().inputs;
                inputs.push(RefId(Ulid::from_bits(5)));
            }),
        ),
        (
            "ない版",
            &plan,
            Box::new(|own| {
                let version = &mut task(own).version;
                (version.now, version.used) = (Ver::new(1), 1);
            }),
        ),
        (
            "飛んだ更新番号",
            &plan,
            Box::new(|own| task(own).held.rev = Rev(9)),
        ),
    ];
    let count = |both: &Both| -> i64 {
        let sql = "SELECT (SELECT count(*) FROM requests) + (SELECT count(*) FROM texts)";
        both.raw().query_row(sql, [], |row| row.get(0)).unwrap()
    };
    let before = count(&both);
    let refused = |changed: Result<Reply, ChangeError>, name: &str| {
        let internal = matches!(changed, Err(ChangeError::Store(StoreError::Internal(_))));
        assert!(internal, "{name}: {changed:?}");
    };
    for (name, op, edit) in cases {
        let changed = change(&mut both, op, edit);
        refused(changed, name);
        assert_eq!(count(&both), before, "{name}");
        both.compare();
    }

    // 終わりの欄
    type EditEnd = fn(&mut End);
    let ends: [(&str, EditEnd); 2] = [
        ("ない権利", |end| {
            if let End::Grant { id, .. } = end {
                *id = GrantId(Ulid::from_bits(5));
            }
        }),
        ("ない理由", |end| {
            if let End::Grant { reason, .. } = end {
                *reason = Some(TextId(Ulid::from_bits(5)));
            }
        }),
    ];
    for (name, edit) in ends {
        let changed = change(&mut both, &revoke(given), |own| {
            for change in &mut own.changes {
                if let Change::End(end) = change {
                    edit(end);
                }
            }
        });
        refused(changed, name);
    }
    let changed = change(&mut both, &revoke(given), |own| {
        let end = own.changes.iter().find(|own| matches!(own, Change::End(_)));
        let end = end.cloned().unwrap();
        own.changes.push(end);
    });
    refused(changed, "二度の取り消し");
    assert_eq!(count(&both), before);
    both.compare();
}

/// WMH-12。渡した・取り消した行は、履歴の対象、ID、理由と、更新した対象に、一つずつ合う
#[test]
fn wmh_12_rights_match_their_history() {
    let mut both = Both::with_nodes("rights-history");
    let admin = by(both.world.actors[0]);
    let (on, other) = (both.world.nodes[4], both.world.nodes[1]);
    let [agent, second] = [2, 4].map(|at| both.world.actors[at]);
    let accept = Power::Right(Right::Accept);
    let plan = Power::Right(Right::Plan);
    let hand = |both: &mut Both, on, power, to| {
        both.step(&admin, &give(on, power, to)).unwrap();
        *both.world.handed.last_key_value().unwrap().0
    };
    // 取り消す権利と許可、同じ対象の別の相手のもの、別の対象のもの
    let grant = hand(&mut both, on, accept, agent);
    let same_on = hand(&mut both, on, accept, second);
    let elsewhere = hand(&mut both, other, plan, agent);
    let permit = hand(&mut both, on, Power::OwnResults, agent);
    let same_permit = hand(&mut both, on, Power::OwnResults, second);
    let Node::Task(task) = on else {
        panic!("{on:?}")
    };
    // 別のTaskの許可は、引き取ってから渡す
    let lead_task = both.world.nodes[2];
    let take = Op::GrantTakeOver(GrantTakeOver {
        on: lead_task,
        expect: None,
    });
    both.step(&admin, &take).unwrap();
    let Node::Task(lead_task) = lead_task else {
        panic!("{lead_task:?}")
    };
    let other_permit = hand(&mut both, Node::Task(lead_task), Power::OwnResults, second);

    let dump = |both: &Both| -> Vec<String> {
        let conn = both.raw();
        let mut all = conn
            .prepare(
                "SELECT concat_ws(' ', id, ended_op, end_reason) FROM grants
                 UNION ALL SELECT concat_ws(' ', id, ended_op, end_reason) FROM own_result_permits
                 UNION ALL SELECT op_id FROM requests",
            )
            .unwrap();
        let rows = all.query_map([], |row| row.get(0)).unwrap();
        rows.map(Result::unwrap).collect()
    };
    let before = dump(&both);
    let check = |both: &mut Both, name: &str, op: &Op, edit: &dyn Fn(&mut Outcome)| {
        let changed = change(both, op, edit);
        let internal = matches!(changed, Err(ChangeError::Store(StoreError::Internal(_))));
        assert!(internal, "{name}: {changed:?}");
        assert_eq!(dump(both), before, "{name}");
    };

    for reason in [None, Some("架空の理由".to_owned())] {
        let ending = |grant| {
            Op::GrantRevoke(GrantRevoke {
                grant,
                expect: None,
                reason: reason.clone(),
            })
        };
        for wrong in [same_on, elsewhere] {
            check(
                &mut both,
                "違う権利の取り消し",
                &ending(grant),
                &|own| {
                    for change in &mut own.changes {
                        if let Change::End(End::Grant { id, .. }) = change {
                            *id = GrantId(wrong);
                        }
                    }
                },
            );
        }
        for wrong in [same_permit, other_permit] {
            check(
                &mut both,
                "違う許可の取り消し",
                &ending(permit),
                &|own| {
                    for change in &mut own.changes {
                        if let Change::End(End::Permit { id, .. }) = change {
                            *id = PermitId(wrong);
                        }
                    }
                },
            );
        }
    }
    check(&mut both, "履歴にない理由", &revoke(grant), &|own| {
        event(own).reason = None;
    });

    let giving = give(on, plan, agent);
    check(&mut both, "違う対象の権利", &giving, &|own| {
        for change in &mut own.changes {
            if let Change::Add(Fixed::Grant(own)) = change {
                own.on = other;
            }
        }
    });
    let permitting = give(on, Power::OwnResults, both.world.actors[5]);
    check(&mut both, "違うTaskの許可", &permitting, &|own| {
        for change in &mut own.changes {
            if let Change::Add(Fixed::Permit(own)) = change {
                assert_eq!(own.task, task);
                own.task = lead_task;
            }
        }
    });
    check(&mut both, "違う対象の履歴", &giving, &|own| {
        event(own).obj = other.into();
    });
    check(&mut both, "履歴のない権利", &giving, &|own| {
        own.changes.retain(|own| !matches!(own, Change::Event(_)));
    });
    check(&mut both, "二つある履歴", &giving, &|own| {
        let twice = Change::Event(event(own).clone());
        own.changes.push(twice);
    });
    check(&mut both, "権利のない履歴", &giving, &|own| {
        let grant = |own: &Change| matches!(own, Change::Add(Fixed::Grant(_)));
        own.changes.retain(|own| !grant(own));
        own.grant = None;
    });
    check(&mut both, "更新しない対象", &giving, &|own| {
        own.changes.retain(|own| !matches!(own, Change::Put(_)));
        own.items.clear();
    });
    check(&mut both, "返事にない権利", &giving, &|own| {
        own.grant = None;
    });
    both.compare();
}

/// 権利と許可は、二つの表を通して、同じIDを使わない。取り消した後も同じ
#[test]
fn rights_and_permits_never_share_an_id() {
    let mut both = Both::with_nodes("same-id");
    let admin = by(both.world.actors[0]);
    let (on, agent) = (own_task(&both), both.world.actors[2]);
    both.step(&admin, &give(on, Power::Right(Right::Accept), agent))
        .unwrap();
    let grant = *both.world.handed.last_key_value().unwrap().0;
    both.step(&admin, &give(on, Power::OwnResults, agent))
        .unwrap();
    let permit = *both.world.handed.last_key_value().unwrap().0;
    let next = both.world.actors[4];
    for ended in [false, true] {
        if ended {
            both.step(&admin, &revoke(grant)).unwrap();
            both.step(&admin, &revoke(permit)).unwrap();
        }
        for (power, used) in [
            (Power::OwnResults, grant),
            (Power::Right(Right::Accept), permit),
        ] {
            let changed = change(&mut both, &give(on, power, next), |own| {
                own.grant = Some(used);
                event(own).to = Some(Value::Record(used));
                for change in &mut own.changes {
                    match change {
                        Change::Add(Fixed::Grant(own)) => own.id = GrantId(used),
                        Change::Add(Fixed::Permit(own)) => own.id = PermitId(used),
                        _ => {}
                    }
                }
            });
            let internal = matches!(changed, Err(ChangeError::Store(StoreError::Internal(_))));
            assert!(internal, "{ended} {power:?}: {changed:?}");
        }
        both.compare();
    }
}

/// 目標の定義には、その目標の条件だけを並べられる
#[test]
fn a_goal_uses_only_its_own_criteria() {
    let mut both = Both::with_nodes("other-criteria");
    let [child, parent] = [0, 1].map(|at| both.world.nodes[at]);
    let criteria = |node: Node| match &both.world.objects[&node.into()] {
        Object::Goal(own) => own.now.draft.as_ref().unwrap().criteria.clone(),
        other => panic!("{other:?}"),
    };
    let others = criteria(child);
    let give = give(parent, Power::Right(Right::Plan), both.world.actors[2]);
    let changed = change(&mut both, &give, |own| {
        for change in &mut own.changes {
            if let Change::Put(Row::Goal(_, now)) = change {
                now.draft.as_mut().unwrap().criteria = others.clone();
            }
        }
    });
    let internal = matches!(changed, Err(ChangeError::Store(StoreError::Internal(_))));
    assert!(internal, "{changed:?}");
    both.compare();
}

/// 誰の操作か分からない行は、ないものとして飛ばさずに止める
#[test]
fn rows_without_their_act_are_not_skipped() {
    let mut both = Both::with_nodes("no-act");
    let admin = by(both.world.actors[0]);
    let (on, agent) = (own_task(&both), both.world.actors[2]);
    for power in [Power::Right(Right::Accept), Power::OwnResults] {
        both.step(&admin, &give(on, power, agent)).unwrap();
    }
    let conn = both.raw();
    conn.execute_batch("PRAGMA foreign_keys = OFF; DROP TRIGGER acts_no_delete; DELETE FROM acts;")
        .unwrap();
    let read = |name: &str, read: &dyn Fn(&DbView) -> Result<(), StoreError>| {
        let read = both.store.read(read);
        assert!(
            matches!(read, Err(StoreError::Internal(_))),
            "{name}: {read:?}"
        );
    };
    for obj in both.world.objects.keys() {
        read(&obj.to_string(), &|view| view.object(*obj).map(drop));
    }
    for id in both.world.handed.keys() {
        read("handed", &|view| view.handed(*id).map(drop));
    }
    read("grants", &|view| view.grants(on).map(drop));
    let Node::Task(task) = on else {
        panic!("{on:?}")
    };
    read("permits", &|view| view.permits(task).map(drop));
    read("changes", &|view| {
        let start = Position {
            seq: 0,
            ..view.position()?
        };
        view.changes(start, None, 1).map(drop)
    });
}

/// WMH-13。残した行は、消すことも書き換えることもできない。版のない定義だけを置き換えられる
#[test]
fn wmh_13_kept_rights_cannot_be_rewritten() {
    let mut both = Both::with_nodes("kept-rights");
    let admin = by(both.world.actors[0]);
    let (on, agent) = (own_task(&both), both.world.actors[2]);
    for power in [Power::Right(Right::Accept), Power::OwnResults] {
        both.step(&admin, &give(on, power, agent)).unwrap();
        let id = *both.world.handed.last_key_value().unwrap().0;
        both.step(&admin, &revoke(id)).unwrap();
        both.step(&admin, &give(on, power, agent)).unwrap();
    }
    // エージェントがエージェントに任せると、任せた組も残る
    let (lead, worker) = (by(agent), both.world.actors[4]);
    let task = both.world.nodes[2];
    both.step(&lead, &give(task, Power::Right(Right::Accept), worker))
        .unwrap();
    assert_eq!(both.world.entrusted, [(agent, worker)]);
    both.compare();
    let conn = both.raw();
    conn.pragma_update(None, "recursive_triggers", 1).unwrap();
    let tables = [
        "goals",
        "tasks",
        "documents",
        "criteria",
        "goal_requirements",
        "task_goals",
        "document_versions",
        "grants",
        "own_result_permits",
        "entrustments",
    ];
    for table in tables {
        let rows: i64 = conn
            .query_row(&format!("SELECT count(*) FROM {table}"), [], |row| {
                row.get(0)
            })
            .unwrap();
        assert!(rows > 0, "{table}");
        for sql in [
            format!("DELETE FROM {table}"),
            format!("REPLACE INTO {table} SELECT * FROM {table} LIMIT 1"),
        ] {
            assert!(conn.execute(&sql, []).is_err(), "{sql}");
        }
    }
    for sql in [
        "UPDATE goals SET made_op = made_op",
        "UPDATE criteria SET revision = 2",
        "UPDATE document_versions SET note = body",
        "UPDATE entrustments SET reason = 'below'",
        "UPDATE grants SET to_actor = to_actor",
        "UPDATE grants SET may_delegate = 1",
        "UPDATE own_result_permits SET task = task",
        // 終わりの欄は、埋めたら変えられない。空に戻すこともできない
        "UPDATE grants SET ended_op = NULL, end_reason = NULL WHERE ended_op IS NOT NULL",
        "UPDATE own_result_permits SET ended_op = op_id WHERE ended_op IS NOT NULL",
        "UPDATE grants SET end_reason = 'x' WHERE ended_op IS NULL",
        // 二つの表で、同じIDは使えない
        "INSERT INTO own_result_permits(id, task, to_actor, op_id)
         SELECT grants.id, task, permits.to_actor, permits.op_id
         FROM grants, own_result_permits AS permits LIMIT 1",
    ] {
        assert!(conn.execute(sql, []).is_err(), "{sql}");
    }
    // 版になった定義は変えられない
    conn.pragma_update(None, "foreign_keys", 0).unwrap();
    for (table, sql) in [
        (
            "goal_versions",
            "UPDATE goal_versions SET scope = NULL WHERE version > 0",
        ),
        (
            "task_versions",
            "DELETE FROM task_versions WHERE version > 0",
        ),
        (
            "goal_version_criteria",
            "DELETE FROM goal_version_criteria WHERE version > 0",
        ),
    ] {
        let raise = format!("UPDATE {table} SET version = 1 WHERE version = 0");
        assert!(conn.execute(&raise, []).unwrap() > 0, "{table}");
        assert!(conn.execute(sql, []).is_err(), "{sql}");
    }
}
