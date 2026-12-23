//! 実行と報告、下書きから外した資料。
//! 規則が出さない形も断るかを見るので、手で作った変更を当てる。

use wmh_rules::change::{Change, Event, EventKind, Field, State, Value};
use wmh_rules::ids::*;
use wmh_rules::refs::Obj;
use wmh_rules::rows::*;
use wmh_rules::{Source, View};

mod both;

use both::desk::*;

/// 始めてから、報告、差し戻し、やり直しまで。どの段でも、決めたとおりに読み戻せる
#[test]
fn runs_and_reports_are_read_back() {
    let mut desk = Desk::new("runs");
    begin(&mut desk);
    let task = desk.task.id;
    let first = start(&mut desk);
    assert_eq!(object(&desk, first.id), Some(Object::Run(first.clone())));
    assert_eq!(desk.read(|view| view.running(task)), Some(first.id));
    // 分からないまま終わったことにし、後から届いた報告で決める
    let mut late = first;
    let unknown = settle(&mut late, RunState::Unknown);
    desk.both.hand(|_| unknown).unwrap();
    assert_eq!(desk.read(|view| view.running(task)), None);
    let (mut failed, texts) = report(&mut desk, &late, RunState::Failed);
    let ended = settle(&mut late, RunState::Failed);
    desk.both
        .hand(|act| [texts, ended, vec![make_report(&mut failed, act)]].concat())
        .unwrap();
    assert_eq!(object(&desk, late.id), Some(Object::Run(late)));
    assert_eq!(
        object(&desk, failed.id),
        Some(Object::Report(failed.clone()))
    );

    let (_, own) = hand_in(&mut desk);
    assert_eq!(object(&desk, task), Some(Object::Task(desk.task.clone())));
    assert_eq!(object(&desk, own.id), Some(Object::Report(own.clone())));
    let mut reports = desk.read(|view| view.derived(task.into()));
    reports.sort();
    assert_eq!(reports, [failed.id, own.id].map(Obj::from));
    let sources = desk.read(|view| view.sources(own.id.into()));
    assert_eq!(sources, [Source::Wmh(task.into())]);

    // 差し戻す
    let (reason, text) = desk.text(own.id, Field::Reason);
    let (back, mut changes) = move_report(&own, ReportState::Returned);
    because(&mut changes, Some(reason));
    let working = desk.put_task(|now| {
        (now.state, now.in_review) = (TaskState::InProgress, None);
    });
    let review = desk.move_task(&working);
    let end = |act| {
        Change::End(End::Report {
            id: own.id,
            kind: ReturnKind::Returned,
            reason,
            act,
        })
    };
    let returned = desk
        .both
        .hand(|act| [vec![text, end(act)], changes, review].concat())
        .unwrap();
    desk.task = working;
    assert_eq!(object(&desk, own.id), Some(Object::Report(back)));
    let read: (String, String, String) = desk
        .both
        .raw()
        .query_row(
            "SELECT returned_op, return_kind, return_reason FROM reports WHERE id = ?1",
            [own.id.0.to_string()],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    let expected = (
        returned.op.0.to_string(),
        "returned".into(),
        reason.0.to_string(),
    );
    assert_eq!(read, expected);
    desk.refuse("二度の差し戻し", |act| vec![end(act)]);
    hand_in(&mut desk);
}

/// 訂正は、同じ実行の新しい報告にし、元の報告と両方から結ぶ。書く順は問わない
#[test]
fn a_correction_replaces_the_report() {
    for old_first in [false, true] {
        let mut desk = Desk::new("correction");
        begin(&mut desk);
        let (run, own) = hand_in(&mut desk);
        let (mut new, texts) = new_pending(&mut desk, &run, own.id);
        let mut old = move_report(&own, ReportState::Corrected).0;
        old.now.corrected_by = Some(new.id);
        let put = Change::Put(Row::Report(old.id, old.now.clone()));
        let state = State::Report(ReportState::Corrected);
        let told = turned(
            EventKind::Replaced,
            old.id,
            State::Report(ReportState::Pending),
            state,
        );
        let task = desk.put_task(|now| now.in_review = Some(new.id));
        let review = desk.move_task(&task);
        let made = |act| {
            let mut own = vec![make_report(&mut new, act), put, told];
            if old_first {
                own.rotate_left(1);
            }
            [texts, own, review].concat()
        };
        desk.both.hand(made).unwrap();
        desk.task = task;
        assert_eq!(object(&desk, old.id), Some(Object::Report(old.clone())));
        assert_eq!(object(&desk, new.id), Some(Object::Report(new.clone())));

        // 同じ報告を、二度は訂正できない
        let (mut again, texts) = report(&mut desk, &run, RunState::Succeeded);
        (again.corrects, again.now.state) = (Some(old.id), ReportState::Recorded);
        old.now.corrected_by = Some(again.id);
        old.now.rev.0 += 1;
        let put = Change::Put(Row::Report(old.id, old.now.clone()));
        desk.refuse("二度目の訂正", |act| {
            let own = vec![make_report(&mut again, act), put, replaced(old.id)];
            [texts, own].concat()
        });
    }
}

/// WMH-2、19。動いている実行は、作業中の作業に、一つまで
#[test]
fn wmh_2_19_one_run_moves_in_a_working_task() {
    let mut desk = Desk::new("running");
    let mut early = run(&mut desk);
    (early.now.state, early.now.ended_at) = (RunState::Failed, Some(Time(1)));
    desk.refuse("版のない作業の実行", |act| {
        vec![make_run(&mut early, act)]
    });
    begin(&mut desk);
    let mut own = start(&mut desk);
    let mut second = run(&mut desk);
    desk.refuse("二つ目の実行", |act| vec![make_run(&mut second, act)]);
    for state in [TaskState::Ready, TaskState::Cancelled] {
        let task = desk.put_task(|now| now.state = state);
        let moved = desk.move_task(&task);
        desk.refuse("動いているまま、作業中でなくす", |_| moved);
    }
    // 終わらせれば、作業を動かせる。同じ操作の中で、次を始めてもよい
    let ended = settle(&mut own, RunState::Interrupted);
    desk.both
        .hand(|act| [ended, vec![make_run(&mut second, act)]].concat())
        .unwrap();
    let ended = settle(&mut second, RunState::Unknown);
    let task = desk.put_task(|now| now.state = TaskState::Ready);
    let moved = desk.move_task(&task);
    desk.both.hand(|_| [ended, moved].concat()).unwrap();
    desk.task = task;
    let mut third = run(&mut desk);
    desk.refuse("作業中でない作業の実行", |act| {
        vec![make_run(&mut third, act)]
    });
}

/// WMH-12、13。形の合わない実行と報告は、何も残さない
#[test]
fn wmh_12_reports_that_do_not_fit_leave_nothing() {
    let mut desk = Desk::new("unfit-reports");
    begin(&mut desk);
    let running = start(&mut desk);
    let other = desk.other_task();

    // 実行と違う報告
    type Swap = fn(&mut Report, TaskId, ActorId);
    let swaps: [(&str, Swap); 7] = [
        ("ほかの作業の報告", |own, other, _| {
            (own.task, own.now.state) = (other, ReportState::Recorded);
        }),
        ("違う版の報告", |own, _, _| own.task_version = ver(2)),
        ("違う実行者の報告", |own, _, agent| {
            own.executor = agent
        }),
        ("違う結果の報告", |own, _, _| {
            (own.result, own.now.state) = (RunState::Failed, ReportState::Recorded);
        }),
        ("ない報告の訂正", |own, other, _| {
            own.corrects = Some(ReportId(other.0))
        }),
        ("違う項目の文章", |own, _, _| own.body = own.summary),
        ("まだ保存できない成果物", |own, other, _| {
            own.artifacts = vec![(ArtifactId(other.0), ver(1))];
        }),
    ];
    let agent = desk.both.world.actors[2];
    for (name, swap) in swaps {
        let mut run = running.clone();
        let ended = settle(&mut run, RunState::Succeeded);
        let (mut own, texts) = report(&mut desk, &run, RunState::Succeeded);
        swap(&mut own, other, agent);
        let (_, review) = to_review(&desk, own.id);
        let review = if own.now.state == ReportState::Pending {
            review
        } else {
            Vec::new()
        };
        desk.refuse(name, |act| {
            [texts, ended, vec![make_report(&mut own, act)], review].concat()
        });
    }

    // 終わっていない実行、受入待ちとの食い違い
    let mut run = running.clone();
    let ended = settle(&mut run, RunState::Succeeded);
    let (mut own, texts) = report(&mut desk, &run, RunState::Succeeded);
    let (_, review) = to_review(&desk, own.id);
    let mut made = |act| [texts.clone(), vec![make_report(&mut own, act)]].concat();
    desk.refuse("終わっていない実行の報告", |act| {
        [made(act), review.clone()].concat()
    });
    let waiting = desk.put_task(|now| now.state = TaskState::InReview);
    let waiting = desk.move_task(&waiting);
    desk.refuse("報告を指さない受入待ち", |_| waiting);
    desk.refuse("作業が指さない、受入待ちの報告", |act| {
        [made(act), ended.clone()].concat()
    });
    let failed = settle(&mut running.clone(), RunState::Failed);
    desk.refuse("報告のない受入待ち", |_| {
        [failed, review.clone()].concat()
    });

    // 状態の履歴
    desk.refuse("履歴のない結果", |_| vec![ended[0].clone()]);
    desk.refuse("変えていない結果の履歴", |_| {
        vec![ended[1].clone()]
    });
    let [unknown, done] = [RunState::Unknown, RunState::Succeeded].map(State::Run);
    let wrong = turned(EventKind::Run, run.id, unknown, done);
    desk.refuse("前の状態が違う履歴", |_| {
        vec![ended[0].clone(), wrong]
    });
    let visible = turned(
        EventKind::Visibility,
        run.id,
        State::Run(RunState::Running),
        done,
    );
    desk.refuse("種類の違う履歴", |_| vec![ended[0].clone(), visible]);
    let Change::Event(mut half) = ended[1].clone() else {
        panic!("履歴ではない")
    };
    half.to = None;
    desk.refuse("前の状態だけの履歴", |_| vec![Change::Event(half)]);
    desk.refuse("報告のない成功", |_| ended.clone());
    let all = |act| [made(act), ended.clone(), review.clone()].concat();
    desk.both.hand(all).unwrap();

    // 決まった結果
    for to in [RunState::Running, RunState::Failed, RunState::Unknown] {
        let mut again = run.clone();
        let changes = settle(&mut again, to);
        desk.refuse("決まった結果を変える", |_| changes);
    }
    let mut later = run.clone();
    (later.now.ended_at, later.now.rev.0) = (Some(Time(10)), 3);
    desk.refuse("終わった時刻を変える", |_| {
        vec![Change::Put(Row::Run(run.id, later.now))]
    });
}

/// 差し戻しと訂正は、状態、記録、履歴がそろわなければ残さない
#[test]
fn returns_and_corrections_need_every_part() {
    let mut desk = Desk::new("unfit-returns");
    begin(&mut desk);
    let (run, own) = hand_in(&mut desk);
    let (reason, text) = desk.text(own.id, Field::Reason);
    let (elsewhere, other) = desk.text(desk.task.id, Field::Reason);
    let end = |reason, act| {
        Change::End(End::Report {
            id: own.id,
            kind: ReturnKind::Returned,
            reason,
            act,
        })
    };
    let (_, back) = move_report(&own, ReportState::Returned);
    let working = desk.put_task(|now| {
        (now.state, now.in_review) = (TaskState::InProgress, None);
    });
    let back = [back, desk.move_task(&working)].concat();
    desk.refuse("記録のない差し戻し", |_| back.clone());
    desk.refuse("状態の変わらない差し戻し", |act| {
        vec![text.clone(), end(reason, act)]
    });
    desk.refuse("ほかの対象の理由", |act| {
        [vec![other, end(elsewhere, act)], back.clone()].concat()
    });

    // 訂正。前の報告を受入待ちのまま、訂正だけを足す
    let (mut new, texts) = report(&mut desk, &run, RunState::Succeeded);
    (new.corrects, new.now.state) = (Some(own.id), ReportState::Recorded);
    let by = Some(new.id);
    let mut made = |act| [texts.clone(), vec![make_report(&mut new, act)]].concat();
    desk.refuse("印のない訂正", &mut made);
    let mut old = own.clone();
    (old.now.corrected_by, old.now.rev.0) = (by, 2);
    let put = Change::Put(Row::Report(old.id, old.now.clone()));
    let mut second = self::run(&mut desk);
    let mut later = second.clone();
    // 同じ操作の中では、更新番号は増えない
    later.now.rev = Rev(0);
    let ended = settle(&mut later, RunState::Succeeded);
    let (mut other, words) = report(&mut desk, &later, RunState::Succeeded);
    desk.refuse("受入待ちが二つ", |act| {
        let made = vec![make_run(&mut second, act), make_report(&mut other, act)];
        [words, made, ended].concat()
    });
    let only = vec![put, replaced(own.id)];
    desk.refuse("ない報告による訂正", |_| only);
    let (mut twice, texts) = report(&mut desk, &run, RunState::Succeeded);
    twice.now.state = ReportState::Recorded;
    desk.refuse(
        "一つの実行に、訂正でない二つ目の報告",
        |act| [texts, vec![make_report(&mut twice, act)]].concat(),
    );
}

/// 報告は、その操作で結果を決めた実行に付ける
#[test]
fn a_report_belongs_to_the_run_it_settles() {
    let mut desk = Desk::new("settling");
    begin(&mut desk);
    // 報告なしで、分からないものを失敗に確定する（`run settle`）
    let mut old = start(&mut desk);
    let steps = [
        settle(&mut old, RunState::Unknown),
        settle(&mut old, RunState::Failed),
    ];
    for changes in steps {
        desk.both.hand(|_| changes).unwrap();
    }
    let mut run = start(&mut desk);
    let ended = settle(&mut run, RunState::Failed);
    for (name, of, ended) in [
        ("前に決まった実行への報告", &old, ended.clone()),
        ("決めていない実行への報告", &old, Vec::new()),
    ] {
        let (mut own, texts) = report(&mut desk, of, RunState::Failed);
        desk.refuse(name, |act| {
            [texts, ended, vec![make_report(&mut own, act)]].concat()
        });
    }
    let (mut own, texts) = report(&mut desk, &run, RunState::Failed);
    desk.both
        .hand(|act| [texts, ended, vec![make_report(&mut own, act)]].concat())
        .unwrap();

    // 初めの状態と、最初の履歴の前の状態が合う。二度移っても、履歴がつながればよい
    let mut twice = self::run(&mut desk);
    let turn = |id: RunId, from, to| turned(EventKind::Run, id, State::Run(from), State::Run(to));
    let [running, unknown, broken] = [RunState::Running, RunState::Unknown, RunState::Interrupted];
    let put = Change::Put(Row::Run(
        twice.id,
        RunNow {
            state: broken,
            ended_at: Some(Time(9)),
            rev: Rev(1),
        },
    ));
    let id = twice.id;
    let wrong = [turn(id, unknown, broken)];
    desk.refuse("初めの状態と違う履歴", |act| {
        [vec![make_run(&mut twice, act), put.clone()], wrong.to_vec()].concat()
    });
    let right = [turn(id, running, unknown), turn(id, unknown, broken)];
    desk.both
        .hand(|act| [vec![make_run(&mut twice, act), put], right.to_vec()].concat())
        .unwrap();
}

/// 分からないまま終えた実行に、後から成功の報告が届く。作業が進んでいれば、報告だけを残す
#[test]
fn a_late_report_is_kept_without_moving_the_task() {
    #[derive(Clone, Copy, PartialEq)]
    enum Then {
        Nothing,
        Again,
        Cancelled,
    }
    for then in [Then::Nothing, Then::Again, Then::Cancelled] {
        let mut desk = Desk::new("late");
        begin(&mut desk);
        let mut late = start(&mut desk);
        let unknown = settle(&mut late, RunState::Unknown);
        desk.both.hand(|_| unknown).unwrap();
        if then == Then::Cancelled {
            let task = desk.put_task(|now| now.state = TaskState::Cancelled);
            let moved = desk.move_task(&task);
            desk.both.hand(|_| moved).unwrap();
            desk.task = task;
        }
        let running = (then == Then::Again).then(|| start(&mut desk).id);
        let (mut own, texts) = report(&mut desk, &late, RunState::Succeeded);
        let mut moved = settle(&mut late, RunState::Succeeded);
        if then == Then::Nothing {
            // ほかに動いている実行がなければ、受入待ちになる
            let (task, review) = to_review(&desk, own.id);
            moved.extend(review);
            desk.task = task;
        } else {
            own.now.state = ReportState::Recorded;
        }
        desk.both
            .hand(|act| [texts, moved, vec![make_report(&mut own, act)]].concat())
            .unwrap();
        let task = desk.task.id;
        assert_eq!(desk.read(|view| view.running(task)), running);
        assert_eq!(object(&desk, task), Some(Object::Task(desk.task.clone())));
        assert_eq!(object(&desk, own.id), Some(Object::Report(own)));
    }
}

/// 実行と報告は版を持たないので、履歴に、作業の版も付けられない
#[test]
fn runs_and_reports_tell_no_version() {
    let mut desk = Desk::new("run-versions");
    begin(&mut desk);
    let mut run = run(&mut desk);
    let (mut own, texts) = report(&mut desk, &run, RunState::Failed);
    (run.now.state, run.now.ended_at) = (RunState::Failed, Some(Time(9)));
    own.now.state = ReportState::Recorded;
    let made = |act| {
        let (mut run, mut own) = (run.clone(), own.clone());
        [
            texts.clone(),
            vec![make_run(&mut run, act), make_report(&mut own, act)],
        ]
        .concat()
    };
    for (obj, version) in [
        (Obj::from(run.id), Some(ver(1))),
        (own.id.into(), Some(ver(1))),
        (run.id.into(), None),
    ] {
        // 状態の移り変わりでない履歴でも同じ
        let event = Event {
            field: Some(Field::Reference),
            ..told(EventKind::Edited, obj, version)
        };
        let changes = |act| [made(act), vec![Change::Event(event.clone())]].concat();
        match version {
            Some(_) => desk.refuse("版の付いた履歴", changes),
            None => drop(desk.both.hand(changes).unwrap()),
        }
    }
}

/// 種類の違う対象の状態を、一つの操作で移す。履歴の種類は、対象の種類ごとに決まる
#[test]
fn turns_of_many_kinds_fit_their_objects() {
    let mut desk = Desk::new("many-kinds");
    begin(&mut desk);
    let mut run = start(&mut desk);
    let (actor, project) = (desk.both.world.actors[1], desk.both.world.projects[1]);
    let row = |obj: Obj| match desk.both.world.objects[&obj].clone() {
        Object::Actor(mut own) => {
            (own.now.state, own.now.rev.0) = (Life::Retired, own.now.rev.0 + 1);
            Change::Put(Row::Actor(own.id, own.now))
        }
        Object::Project(mut own) => {
            (own.now.state, own.now.rev.0) = (Life::Retired, own.now.rev.0 + 1);
            Change::Put(Row::Project(own.id, own.now))
        }
        other => panic!("{other:?}"),
    };
    let rows = vec![row(actor.into()), row(project.into())];
    let life = |kind, obj: Obj| {
        let [from, to] = [Life::Active, Life::Retired].map(State::Life);
        turned(kind, obj, from, to)
    };
    let task = desk.put_task(|now| now.state = TaskState::Ready);
    let others = [
        rows,
        settle(&mut run, RunState::Interrupted),
        desk.move_task(&task),
    ]
    .concat();
    let told = |kind| {
        vec![
            life(kind, actor.into()),
            life(EventKind::State, project.into()),
        ]
    };
    desk.refuse("人の状態を、実行の履歴で移す", |_| {
        [others.clone(), told(EventKind::Run)].concat()
    });
    desk.refuse("ほかの対象の履歴", |_| {
        let twice = [actor, actor].map(|id| life(EventKind::State, id.into()));
        [others.clone(), twice.to_vec()].concat()
    });
    desk.both
        .hand(|_| [others.clone(), told(EventKind::State)].concat())
        .unwrap();
}

/// 受け入れた後の訂正では、元の報告は変わらず、訂正は記録だけになる。その後でも、代理の受入を
/// 取り消して受入待ちに戻せる
#[test]
fn a_correction_after_acceptance_keeps_the_accepted_report() {
    let mut desk = Desk::new("late-correction");
    begin(&mut desk);
    let (run, own) = hand_in(&mut desk);
    let [admin, agent] = [0, 2].map(|at| desk.both.world.actors[at]);
    desk.both.acting = Some((agent, admin));
    let mut proxied = accept(&mut desk, &own);
    desk.both.acting = None;
    let own = proxied.report.clone();
    let marked = |by, state: ReportState| {
        let mut old = own.clone();
        (old.now.corrected_by, old.now.state) = (Some(by), state);
        old.now.rev.0 += 1;
        old
    };
    let put = |old: &Report| Change::Put(Row::Report(old.id, old.now.clone()));
    let (accepted, corrected) = (ReportState::Accepted, ReportState::Corrected);
    let (mut new, texts) = new_pending(&mut desk, &run, own.id);
    new.now.state = ReportState::Recorded;
    let by = new.id;
    let gone = put(&marked(by, corrected));
    let told = turned(
        EventKind::Replaced,
        own.id,
        State::Report(accepted),
        State::Report(corrected),
    );
    let mut made = |act| [texts.clone(), vec![make_report(&mut new, act)]].concat();
    desk.refuse("受け入れた報告を訂正済みにする", |act| {
        [made(act), vec![gone, told]].concat()
    });
    let kept = marked(by, accepted);
    let change = put(&kept);
    desk.refuse("履歴のない訂正", |act| {
        [made(act), vec![change.clone()]].concat()
    });
    let flagged = Change::Event(Event {
        from: Some(Value::Flag(false)),
        to: Some(Value::Flag(true)),
        ..both::desk::told(EventKind::Replaced, own.id, None)
    });
    let wrong = [made(desk.goal.made), vec![change.clone(), flagged]].concat();
    let why = "置き換えの履歴が、対象に合わない";
    desk.refuse_because("状態でない値を持つ訂正の履歴", why, &wrong);
    desk.both
        .hand(|act| [made(act), vec![change, replaced(own.id)]].concat())
        .unwrap();
    assert_eq!(object(&desk, own.id), Some(Object::Report(kept.clone())));
    // 新旧の報告と、それぞれの内容の元が残る。訂正は、前の報告も元にする
    let task = desk.task.id.into();
    let mut reports = desk.read(|view| view.derived(task));
    reports.sort();
    assert_eq!(reports, [own.id, by].map(Obj::from));
    assert_eq!(desk.read(|view| view.derived(own.id.into())), [by.into()]);
    for (id, sources) in [(own.id, vec![task]), (by, vec![task, own.id.into()])] {
        let sources: Vec<_> = sources.into_iter().map(Source::Wmh).collect();
        assert_eq!(desk.read(|view| view.sources(id.into())), sources);
    }

    // 代理の受入を取り消す
    proxied.report = kept;
    let (back, _, changes) = undoing(&mut desk, &proxied, true);
    desk.hand(&changes);
    assert_eq!(object(&desk, own.id), Some(Object::Report(back)));
}

/// 訂正は、操作の前からある報告を、一度に一つずつ直す
#[test]
fn corrections_start_from_a_kept_report() {
    let mut desk = Desk::new("correction-parts");
    begin(&mut desk);
    let (run, own) = hand_in(&mut desk);
    // 受入待ちの報告を訂正したら、訂正の方が受入の対象になる
    let (mut new, texts) = new_pending(&mut desk, &run, own.id);
    new.now.state = ReportState::Recorded;
    let mut old = own.clone();
    (old.now.corrected_by, old.now.rev.0) = (Some(new.id), 2);
    let put = Change::Put(Row::Report(old.id, old.now));
    desk.refuse("訂正前の報告が、受入待ちに残る", |act| {
        [
            texts,
            vec![make_report(&mut new, act), put, replaced(own.id)],
        ]
        .concat()
    });
    desk.refuse("訂正のない履歴", |_| vec![replaced(own.id)]);

    // 互いを訂正する二つ
    let [(mut one, first), (mut two, second)] =
        [0, 1].map(|_| report(&mut desk, &run, RunState::Succeeded));
    for (own, other) in [(&mut one, two.id), (&mut two, own.id)] {
        own.corrects = Some(other);
        own.now.corrected_by = Some(other);
        own.now.state = ReportState::Corrected;
    }
    two.corrects = Some(one.id);
    two.now.corrected_by = Some(one.id);
    desk.refuse("互いの訂正", |act| {
        let told = vec![replaced(one.id), replaced(two.id)];
        let made = vec![make_report(&mut one, act), make_report(&mut two, act)];
        [first, second, made, told].concat()
    });
}

/// 差し戻しの種類、理由、履歴が合う
#[test]
fn a_return_tells_its_kind_and_reason() {
    for accepted in [false, true] {
        let mut desk = Desk::new("return-kind");
        begin(&mut desk);
        let (_, mut own) = hand_in(&mut desk);
        let acceptance = accepted.then(|| accept(&mut desk, &own));
        if let Some(accepted) = &acceptance {
            own = accepted.report.clone();
        }
        let (right, wrong) = match accepted {
            false => (ReturnKind::Returned, ReturnKind::Withdrawn),
            true => (ReturnKind::Withdrawn, ReturnKind::Returned),
        };
        let (reason, text) = desk.text(own.id, Field::Reason);
        let (another, other) = desk.text(own.id, Field::Reason);
        let end = |kind, reason, act| {
            let ended = acceptance.iter().map(|own| End::Acceptance {
                id: own.row.id,
                reason: Some(reason),
                act,
            });
            let id = own.id;
            let report = End::Report {
                id,
                kind,
                reason,
                act,
            };
            ended.chain([report]).map(Change::End).collect::<Vec<_>>()
        };
        let (_, mut back) = move_report(&own, ReportState::Returned);
        because(&mut back, Some(reason));
        let working = desk.put_task(|now| {
            (now.state, now.in_review) = (TaskState::InProgress, None);
        });
        let back = [back, desk.move_task(&working)].concat();
        let texts = vec![text, other];
        desk.refuse("違う種類", |act| {
            [texts.clone(), end(wrong, reason, act), back.clone()].concat()
        });
        desk.refuse("履歴と違う理由", |act| {
            [texts.clone(), end(right, another, act), back.clone()].concat()
        });
        let mut silent = back.clone();
        because(&mut silent[..2], None);
        desk.refuse("履歴にない理由", |act| {
            [texts.clone(), end(right, reason, act), silent].concat()
        });
        // 前の操作で書いた理由
        let task = desk.put_task(|_| ());
        let put = desk.move_task(&task);
        let (older, before) = desk.text(own.id, Field::Reason);
        desk.both.hand(|_| [vec![before], put].concat()).unwrap();
        desk.task = task;
        let working = desk.put_task(|now| {
            (now.state, now.in_review) = (TaskState::InProgress, None);
        });
        let back = [back[..2].to_vec(), desk.move_task(&working)].concat();
        desk.refuse("前の操作の理由", |act| {
            [texts.clone(), end(right, older, act), back.clone()].concat()
        });
        desk.both
            .hand(|act| [texts, end(right, reason, act), back].concat())
            .unwrap();
    }

    // 初めから差し戻された報告は作れない
    let mut desk = Desk::new("born-returned");
    begin(&mut desk);
    let mut run = start(&mut desk);
    let (mut own, texts) = report(&mut desk, &run, RunState::Succeeded);
    own.now.state = ReportState::Returned;
    let ended = settle(&mut run, RunState::Succeeded);
    let (reason, text) = desk.text(own.id, Field::Reason);
    desk.refuse("初めから差し戻された報告", |act| {
        let id = own.id;
        let end = Change::End(End::Report {
            id,
            kind: ReturnKind::Returned,
            reason,
            act,
        });
        [texts, ended, vec![text, make_report(&mut own, act), end]].concat()
    });
}

/// 下書きから外した資料は、ないものになる。決まった版が使っている資料は、外せない
#[test]
fn inputs_are_dropped_only_when_unused() {
    let mut desk = Desk::new("inputs");
    let fixed = begin(&mut desk);
    let id = desk.task.id;
    let (kept, dropped, change) = {
        let (first, one) = desk.input(id, Role::Input);
        let (second, other) = desk.input(id, Role::Input);
        (first, second, [one, other])
    };
    let def = |inputs: Vec<RefId>| TaskDef {
        inputs,
        ..fixed.clone()
    };
    let task = desk.put_task(|now| now.draft = Some(def(vec![kept, dropped])));
    let put = desk.move_task(&task);
    desk.both.hand(|_| [change.to_vec(), put].concat()).unwrap();
    desk.task = task;

    let end = |id, act| Change::End(End::Ref { id, act });
    let told = Change::Event(Event {
        kind: EventKind::Edited,
        obj: id.into(),
        version: None,
        field: Some(Field::Reference),
        from: None,
        to: None,
        reason: None,
    });
    let task = desk.put_task(|now| now.draft = Some(def(vec![kept])));
    let put = desk.move_task(&task);
    let all = |act, id| [vec![end(id, act), told.clone()], put.clone()].concat();
    desk.refuse("決まった版の資料", |act| all(act, fixed.inputs[0]));
    desk.refuse("下書きに残した資料", |act| all(act, kept));
    desk.refuse("履歴のない資料", |act| {
        [vec![end(dropped, act)], put.clone()].concat()
    });
    desk.refuse("更新しない作業の資料", |act| {
        vec![end(dropped, act), told.clone()]
    });
    let (related, other) = desk.input(id, Role::Related);
    desk.refuse("資料でない参照", |act| {
        [vec![other], all(act, related)].concat()
    });
    assert!(desk.read(|view| view.reference(dropped)).is_some());
    let (source, change) = desk.input(id, Role::DerivedFrom);
    let child = desk.child();
    let linked = Change::Event(Event {
        kind: EventKind::Link,
        obj: id.into(),
        version: None,
        field: None,
        from: None,
        to: Some(Value::Obj(child.into())),
        reason: None,
    });
    let next = desk.put_task(|_| ());
    let put_first = desk.move_task(&next);
    let right = [vec![change, linked], put_first].concat();
    let why = "結び付きの対象の更新番号が、増えていない";
    desk.refuse_because("更新しない対象の内容の元", why, &right[..2]);
    desk.both.hand(|_| right).unwrap();
    desk.task = next;
    let task = desk.put_task(|now| now.draft = Some(def(vec![kept])));
    let put = desk.move_task(&task);
    let all = |act, id| [vec![end(id, act), told.clone()], put.clone()].concat();
    desk.both.hand(|act| all(act, dropped)).unwrap();
    // 同じ対象を内容の元にもしていれば、資料だけが外れる
    assert_eq!(
        desk.read(|view| view.sources(id.into())),
        [Source::Wmh(child.into())]
    );
    assert!(
        desk.read(|view| view.derived(child.into()))
            .contains(&id.into())
    );
    desk.task = task;
    assert_eq!(desk.read(|view| view.reference(dropped)), None);
    assert!(desk.read(|view| view.reference(kept)).is_some());
    let task = desk.put_task(|_| ());
    let put = desk.move_task(&task);
    desk.refuse("二度外す", |act| {
        [vec![end(dropped, act), told.clone()], put].concat()
    });

    // 外した資料は、下書きにも、決まった版にも、もう置けない
    let task = desk.put_task(|now| now.draft = Some(def(vec![kept, dropped])));
    let put = desk.move_task(&task);
    desk.refuse("外した資料を下書きに戻す", |_| {
        [vec![told.clone()], put].concat()
    });
    let mut next = desk.put_task(|now| {
        now.draft = None;
        (now.version.now, now.version.used) = (Some(ver(2)), 2);
    });
    let put = desk.move_task(&next);
    let again = def(vec![kept, dropped]);
    desk.refuse("外した資料を版に入れる", |act| {
        [vec![task_version(id, 2, &again, act)], put].concat()
    });

    // 下書きから消えて、どこにも残らない資料は、外したことも残す
    let task = desk.put_task(|now| now.draft = Some(def(Vec::new())));
    let put = desk.move_task(&task);
    desk.refuse("外さずに消えた資料", |_| {
        [vec![told], put].concat()
    });
    // 版になった資料は、外さなくてよい
    let last = def(vec![kept]);
    next.now.draft = None;
    let put = desk.move_task(&next);
    desk.both
        .hand(|act| [vec![task_version(id, 2, &last, act)], put].concat())
        .unwrap();

    // 外せるのは資料だけで、版が使っているものは外せないことを、DBも守る
    let conn = desk.both.raw();
    conn.pragma_update(None, "foreign_keys", 1).unwrap();
    for own in [source, kept] {
        let sql = "UPDATE refs SET ended_op = op_id WHERE id = ?1";
        let refused = conn.execute(sql, [own.0.to_string()]).unwrap_err();
        assert!(refused.to_string().contains("外せるのは"), "{refused}");
    }
    let sql = "INSERT INTO task_inputs(task, version, no, ref) VALUES (?1, 0, 9, ?2)";
    let own = [id.0.to_string(), dropped.0.to_string()];
    let refused = conn.execute(sql, own).unwrap_err().to_string();
    assert!(refused.contains("外した資料"), "{refused}");
}

/// WMH-13。残した実行と報告は、消すことも、置き換えることも、当時の内容を書き換えることもできない
#[test]
fn wmh_13_reports_cannot_be_rewritten() {
    let mut desk = Desk::new("kept-reports");
    begin(&mut desk);
    hand_in(&mut desk);
    let mut own = MOVING.to_vec();
    own.push("ended_op");
    desk.assert_kept(&["runs", "reports", "refs"], &own);
}
