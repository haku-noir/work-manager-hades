//! 実行と報告、下書きから外した資料。規則にまだ操作がないので、手で作った変更を当てる。

use wmh_rules::change::{Change, Event, EventKind, Field, State};
use wmh_rules::ids::*;
use wmh_rules::refs::Obj;
use wmh_rules::rows::*;
use wmh_rules::{Source, View};

mod both;

use both::desk::*;

/// 第1版が決まった、作業中の作業にする。返すのは、最初の版の定義
fn begin(desk: &mut Desk) -> TaskDef {
    let condition = ConditionId(desk.both.id());
    let (def, texts) = desk.task_def(condition);
    let id = desk.task.id;
    let task = desk.put_task(|now| {
        make_ready(now, 1);
        now.state = TaskState::InProgress;
    });
    let put = Change::Put(Row::Task(id, task.now.clone()));
    // 一つの操作で二度移った状態も、履歴がつながればよい
    let [draft, ready, working] = [TaskState::Draft, TaskState::Ready, TaskState::InProgress];
    let turns = [(draft, ready), (ready, working)]
        .map(|(from, to)| turned(EventKind::State, id, State::Task(from), State::Task(to)));
    desk.both
        .hand(|act| {
            [
                texts,
                vec![task_version(id, 1, &def, act), put],
                turns.to_vec(),
            ]
            .concat()
        })
        .unwrap();
    desk.task = task;
    def
}

fn run(desk: &mut Desk) -> Run {
    let id = RunId(desk.both.id());
    let admin = desk.both.world.actors[0];
    Run {
        id,
        task: desk.task.id,
        task_version: ver(1),
        executor: admin,
        made: desk.goal.made,
        now: RunNow {
            state: RunState::Running,
            ended_at: None,
            rev: Rev(1),
        },
    }
}

fn make_run(run: &mut Run, act: Act) -> Change {
    run.made = act;
    Change::Make(Object::Run(run.clone()))
}

/// 実行を始める
fn start(desk: &mut Desk) -> Run {
    let mut own = run(desk);
    desk.both.hand(|act| vec![make_run(&mut own, act)]).unwrap();
    own
}

/// 実行の結果を決める変更
fn settle(run: &mut Run, to: RunState) -> Vec<Change> {
    let from = run.now.state;
    run.now = RunNow {
        state: to,
        ended_at: Some(Time(9)),
        rev: Rev(run.now.rev.0 + 1),
    };
    vec![
        Change::Put(Row::Run(run.id, run.now.clone())),
        turned(EventKind::Run, run.id, State::Run(from), State::Run(to)),
    ]
}

fn report(desk: &mut Desk, run: &Run, result: RunState) -> (Report, Vec<Change>) {
    let id = ReportId(desk.both.id());
    let [summary, body, checked] =
        [Field::Summary, Field::Body, Field::Checked].map(|field| desk.text(id, field));
    let state = match result {
        RunState::Succeeded => ReportState::Pending,
        _ => ReportState::Recorded,
    };
    let own = Report {
        id,
        task: run.task,
        task_version: run.task_version,
        run: run.id,
        executor: run.executor,
        result,
        summary: summary.0,
        body: body.0,
        checked: Some(checked.0),
        unchecked: None,
        artifacts: Vec::new(),
        corrects: None,
        made: run.made,
        now: ReportNow {
            state,
            corrected_by: None,
            rev: Rev(1),
            audience: desk.task.now.held.audience.clone(),
        },
    };
    (own, vec![summary.1, body.1, checked.1])
}

fn make_report(report: &mut Report, act: Act) -> Change {
    report.made = act;
    Change::Make(Object::Report(report.clone()))
}

fn move_report(report: &Report, to: ReportState) -> (Report, Vec<Change>) {
    let mut own = report.clone();
    (own.now.state, own.now.rev.0) = (to, own.now.rev.0 + 1);
    let from = State::Report(report.now.state);
    let told = turned(EventKind::Acceptance, own.id, from, State::Report(to));
    let put = Change::Put(Row::Report(own.id, own.now.clone()));
    (own, vec![put, told])
}

/// 受入待ちにする変更
fn to_review(desk: &Desk, report: ReportId) -> (Task, Vec<Change>) {
    let task = desk.put_task(|now| {
        (now.state, now.in_review) = (TaskState::InReview, Some(report));
    });
    let changes = desk.move_task(&task);
    (task, changes)
}

/// 成功した実行と、受入待ちの報告を置く
fn hand_in(desk: &mut Desk) -> (Run, Report) {
    let mut run = start(desk);
    let (mut own, texts) = report(desk, &run, RunState::Succeeded);
    let ended = settle(&mut run, RunState::Succeeded);
    let (task, review) = to_review(desk, own.id);
    desk.both
        .hand(|act| [texts, ended, vec![make_report(&mut own, act)], review].concat())
        .unwrap();
    desk.task = task;
    (run, own)
}

fn replaced(report: ReportId) -> Change {
    Change::Event(Event {
        kind: EventKind::Replaced,
        obj: report.into(),
        version: None,
        field: None,
        from: None,
        to: None,
        reason: None,
    })
}

/// `of` を訂正する、受入待ちの報告
fn new_pending(desk: &mut Desk, run: &Run, of: ReportId) -> (Report, Vec<Change>) {
    let (mut own, texts) = report(desk, run, RunState::Succeeded);
    own.corrects = Some(of);
    (own, texts)
}

fn object(desk: &Desk, obj: impl Into<Obj>) -> Option<Object> {
    let obj = obj.into();
    desk.read(|view| view.object(obj))
}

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
    let (back, changes) = move_report(&own, ReportState::Returned);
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
    (early.now.state, early.now.ended_at) = (RunState::Succeeded, Some(Time(1)));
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
    desk.refuse("報告のない受入待ち", |_| {
        [ended.clone(), review].concat()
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
    desk.both.hand(|_| ended.clone()).unwrap();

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
    desk.refuse("履歴のない訂正", |act| {
        [made(act), vec![put.clone()]].concat()
    });
    let mut both = new_pending(&mut desk, &run, own.id);
    let mark = {
        let mut old = own.clone();
        (old.now.corrected_by, old.now.rev.0) = (Some(both.0.id), 2);
        vec![Change::Put(Row::Report(old.id, old.now)), replaced(own.id)]
    };
    let task = desk.put_task(|now| now.in_review = Some(both.0.id));
    let review = desk.move_task(&task);
    desk.refuse("受入待ちが二つ", |act| {
        [both.1, vec![make_report(&mut both.0, act)], mark, review].concat()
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
    desk.both.hand(|act| all(act, dropped)).unwrap();
    desk.task = task;
    assert_eq!(desk.read(|view| view.reference(dropped)), None);
    assert!(desk.read(|view| view.reference(kept)).is_some());
    let task = desk.put_task(|_| ());
    let put = desk.move_task(&task);
    desk.refuse("二度外す", |act| {
        [vec![end(dropped, act), told], put].concat()
    });
}

/// WMH-13。残した実行と報告は、消すことも、置き換えることも、当時の内容を書き換えることもできない
#[test]
fn wmh_13_reports_cannot_be_rewritten() {
    let mut desk = Desk::new("kept-reports");
    begin(&mut desk);
    hand_in(&mut desk);
    let before = desk.both.dump();
    let conn = desk.both.raw();
    conn.pragma_update(None, "recursive_triggers", 1).unwrap();
    conn.pragma_update(None, "foreign_keys", 0).unwrap();
    let columns = |table: &str| -> Vec<String> {
        let mut all = conn
            .prepare("SELECT name FROM pragma_table_info(?1)")
            .unwrap();
        let rows = all.query_map([table], |row| row.get(0)).unwrap();
        rows.map(Result::unwrap).collect()
    };
    let moving = [
        "state",
        "rev",
        "updated_op",
        "ended_at",
        "corrected_by",
        "ai",
        "external",
        "returned_op",
        "return_kind",
        "return_reason",
        "ended_op",
    ];
    for table in ["runs", "reports", "refs"] {
        let fixed: Vec<_> = columns(table)
            .into_iter()
            .filter(|name| !moving.contains(&&**name))
            .collect();
        assert!(fixed.len() >= 5, "{table}: {fixed:?}");
        let updates = fixed
            .iter()
            .map(|name| format!("UPDATE {table} SET {name} = {name}"));
        let others = [
            format!("DELETE FROM {table}"),
            format!("REPLACE INTO {table} SELECT * FROM {table} LIMIT 1"),
        ];
        for sql in updates.chain(others) {
            assert!(conn.execute(&sql, []).is_err(), "{sql}");
        }
    }
    assert!(desk.both.dump() == before);
}
