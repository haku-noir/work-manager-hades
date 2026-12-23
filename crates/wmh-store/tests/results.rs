//! 成果物とその版、取り込み、受入と、代理の受入の確かめ。規則にまだ操作がないので、手で作った変更を
//! 当てる。

use wmh_rules::change::{Change, EventKind, Field, State, Value};
use wmh_rules::ids::*;
use wmh_rules::refs::{Obj, Ref};
use wmh_rules::rows::*;
use wmh_rules::{Reader, TaskNote, View, check_task};

mod both;

use both::desk::*;

/// `own` の次の版を足す変更。文章、参照、版、今の状態、履歴の順
fn next_version(desk: &mut Desk, own: &Artifact, from: Obj) -> (Artifact, Vec<Change>) {
    let mut next = own.clone();
    let number = own.now.version.used + 1;
    next.now.version = Version {
        now: Some(ver(number)),
        used: number,
    };
    next.now.held.rev.0 += 1;
    let (digest, text) = desk.text(own.id, Field::Digest);
    let source = RefId(desk.both.id());
    let refer = Fixed::Ref {
        id: source,
        from: own.id.into(),
        role: Role::MadeFrom,
        to: Ref::Wmh(from, None, None),
    };
    let row = ArtifactVersion {
        artifact: own.id,
        version: ver(number),
        place: None,
        digest: Some(digest),
        availability: next.now.availability,
        made_from: vec![source],
        made_by: None,
        act: own.made,
    };
    let mut event = told(EventKind::Version, own.id, None);
    event.from = own.now.version.now.map(Value::Version);
    event.to = Some(Value::Version(ver(number)));
    let changes = vec![
        text,
        Change::Add(refer),
        Change::Add(Fixed::ArtifactVersion(row)),
        Change::Put(Row::Artifact(own.id, next.now.clone())),
        Change::Event(event),
    ];
    (next, changes)
}

/// `own` の今の版を取り込んだと記録する変更。文章、参照、記録、今の状態、履歴の順
fn integrate(desk: &mut Desk, own: &Artifact) -> (Artifact, TextId, Vec<Change>) {
    let mut next = own.clone();
    next.now.held.rev.0 += 1;
    let (into, text) = desk.text(own.id, Field::IntegrateInto);
    let commit = RefId(desk.both.id());
    let refer = Fixed::Ref {
        id: commit,
        from: own.id.into(),
        role: Role::IntegratedAs,
        to: Ref::parse("git:9f1c2d3@1111aaaa")
            .unwrap()
            .map(|own| panic!("{own}")),
    };
    let version = own.now.version.now.unwrap();
    let row = Fixed::Integration {
        artifact: own.id,
        version,
        into,
        integrated: commit,
        act: own.made,
    };
    let changes = vec![
        text,
        Change::Add(refer),
        Change::Add(row),
        Change::Put(Row::Artifact(own.id, next.now.clone())),
        Change::Event(told(EventKind::Integration, own.id, Some(version))),
    ];
    (next, into, changes)
}

/// 取得できるかが変わる変更
fn turn(own: &Artifact, to: Availability, kind: EventKind) -> (Artifact, Vec<Change>) {
    let mut next = own.clone();
    (next.now.availability, next.now.held.rev.0) = (to, own.now.held.rev.0 + 1);
    let [from, to] = [own.now.availability, to].map(State::Artifact);
    let put = Change::Put(Row::Artifact(own.id, next.now.clone()));
    (next, vec![put, turned(kind, own.id, from, to)])
}

/// 差し戻して、作業に戻す
fn send_back(desk: &mut Desk, own: &Report) {
    let (reason, text) = desk.text(own.id, Field::Reason);
    let (_, mut changes) = move_report(own, ReportState::Returned);
    because(&mut changes, Some(reason));
    let task = desk.put_task(|now| (now.state, now.in_review) = (TaskState::InProgress, None));
    changes.extend(desk.move_task(&task));
    let (id, kind, act) = (own.id, ReturnKind::Returned, own.made);
    let end = End::Report {
        id,
        kind,
        reason,
        act,
    };
    changes.extend([text, Change::End(end)]);
    desk.hand(&changes);
    desk.task = task;
}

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

fn version_row(changes: &mut [Change]) -> &mut ArtifactVersion {
    let found = changes.iter_mut().find_map(|own| match own {
        Change::Add(Fixed::ArtifactVersion(own)) => Some(own),
        _ => None,
    });
    found.unwrap()
}

/// WMH-12、13。成果物は、作ってから、版を足し、取り込み、失われるまで、決めたとおりに読み戻せる。
/// どの変更も、一部が欠けるか余れば残さない
#[test]
fn wmh_12_artifacts_and_versions_are_kept_together() {
    let mut desk = Desk::new("artifacts");
    let doc = match desk.both.world.nodes[5] {
        Node::Doc(id) => Obj::from(id),
        other => panic!("{other:?}"),
    };
    let (first, changes) = new_artifact(&mut desk, None);
    desk.hand_every_part("作る", &changes);
    let (second, changes) = next_version(&mut desk, &first, doc);
    // 第1版は、前の操作のもの
    let (_, reused) = next_version(&mut desk, &first, doc);
    let used: Vec<Swap> = vec![
        (
            "使った番号の版",
            Box::new(|own| version_row(own).version = ver(1)),
        ),
        (
            "今の状態と違う版",
            Box::new(|own| {
                version_row(own).availability = Availability::Unverified;
            }),
        ),
        (
            "ない実行が作った版",
            Box::new(|own| {
                version_row(own).made_by = Some(RunId(doc.id));
            }),
        ),
        (
            "項目の違う文章",
            Box::new(|own| {
                let row = version_row(own);
                (row.place, row.digest) = (row.digest, None);
            }),
        ),
        (
            "並びにない参照",
            Box::new(|own| version_row(own).made_from.clear()),
        ),
        (
            "前の版が違う履歴",
            Box::new(|own| {
                let Some(Change::Event(event)) = own.last_mut() else {
                    panic!()
                };
                event.from = Some(Value::Version(ver(3)));
            }),
        ),
        (
            "自分の新しい版を元にする",
            Box::new(|own| {
                let Change::Add(Fixed::Ref { to, .. }) = &mut own[1] else {
                    panic!()
                };
                *to = Ref::Wmh(first.id.into(), Some(ver(2)), None);
            }),
        ),
    ];
    refuse_each(&mut desk, &changes, used);
    desk.hand_every_part("版を足す", &changes);

    // 前の操作で足した参照を、別の版の元にする
    let Change::Add(Fixed::Ref { id: old, .. }) = changes[1] else {
        panic!()
    };
    let (third, mut changes) = next_version(&mut desk, &second, doc);
    let fresh = changes.remove(1);
    version_row(&mut changes).made_from = vec![old];
    desk.refuse_all("前の版の参照", &changes);
    changes.insert(1, fresh);
    desk.refuse_all("前の版の参照と、並びにない参照", &changes);
    drop((third, reused));

    // 互いを元にする、二つの新しい成果物
    let pair = [0, 1].map(|_| new_artifact(&mut desk, None));
    let mut changes = Vec::new();
    for (at, (own, made)) in pair.iter().enumerate() {
        let (id, other) = (RefId(desk.both.id()), pair[1 - at].0.id);
        let mut made = made.clone();
        version_row(&mut made).made_from = vec![id];
        changes.extend(made);
        changes.push(Change::Add(Fixed::Ref {
            id,
            from: own.id.into(),
            role: Role::MadeFrom,
            to: Ref::Wmh(other.into(), Some(ver(1)), None),
        }));
    }
    desk.refuse_all("互いを元にする、新しい版", &changes);

    // 取り込み。今の版のほかに、前の版も取り込める
    let (third, one, changes) = integrate(&mut desk, &second);
    let swaps: Vec<Swap> = vec![
        (
            "ない版の取り込み",
            Box::new(|own| {
                let Change::Add(Fixed::Integration { version, .. }) = &mut own[2] else {
                    panic!()
                };
                *version = ver(9);
                own[4] = Change::Event(told(EventKind::Integration, first.id, Some(ver(9))));
            }),
        ),
        (
            "別の版の履歴",
            Box::new(|own| {
                own[4] = Change::Event(told(EventKind::Integration, first.id, Some(ver(1))));
            }),
        ),
        (
            "前の操作の参照",
            Box::new(move |own| {
                let Change::Add(Fixed::Integration { integrated, .. }) = &mut own[2] else {
                    panic!()
                };
                *integrated = old;
            }),
        ),
    ];
    refuse_each(&mut desk, &changes, swaps);
    desk.hand_every_part("取り込む", &changes);
    let (fourth, other, changes) = integrate(&mut desk, &third);
    desk.hand(&changes);
    let into = desk.read(|view| view.integrated_into(first.id, ver(2)));
    assert_eq!(into, [one, other]);
    assert_eq!(desk.read(|view| view.integrated_into(first.id, ver(1))), []);

    // 失われたことだけは、`lost` で残す
    let lost = Availability::Lost;
    for (to, right, wrong) in [
        (Availability::Unverified, EventKind::State, EventKind::Lost),
        (lost, EventKind::Lost, EventKind::State),
    ] {
        let (_, changes) = turn(&fourth, to, wrong);
        desk.refuse_all("種類の違う履歴", &changes);
        let (_, changes) = turn(&fourth, to, right);
        if to == lost {
            desk.hand_every_part("失われる", &changes);
            // 取得できる新しい版を足す。状態の変化も、履歴に残す
            let (gone, _) = turn(&fourth, lost, right);
            let (mut next, mut changes) = next_version(&mut desk, &gone, doc);
            next.now.availability = Availability::Available;
            version_row(&mut changes).availability = Availability::Available;
            changes[3] = Change::Put(Row::Artifact(first.id, next.now));
            let [from, to] = [lost, Availability::Available].map(State::Artifact);
            changes.push(turned(EventKind::State, first.id, from, to));
            desk.hand_every_part("取得できる版を足す", &changes);
        } else {
            desk.refuse_all("履歴のない状態", &changes[..1]);
        }
    }
    desk.assert_kept(&["artifacts"], &MOVING_ARTIFACT);
    let tables = ["artifact_versions", "artifact_made_from", "integrations"];
    desk.assert_kept(&tables, &[]);
    let conn = desk.both.raw();
    let sql = "INSERT INTO artifact_made_from(artifact, version, no, ref) VALUES (?1, 1, 9, '')";
    let refused = conn.execute(sql, [first.id.0.to_string()]).unwrap_err();
    assert!(refused.to_string().contains("残した行"), "{refused}");
}

/// 成果物の、今の状態の列
const MOVING_ARTIFACT: [&str; 11] = [
    "state",
    "rev",
    "updated_op",
    "ai",
    "external",
    "title",
    "summary",
    "version",
    "used",
    "requester",
    "owner",
];

/// 実行が作った版は、その実行の結果を決めた報告と一緒に登録する。報告には、前からある版も挙げられる
#[test]
fn a_result_is_registered_with_its_report() {
    let mut desk = Desk::new("registered");
    begin(&mut desk);
    let (old, changes) = new_artifact(&mut desk, None);
    desk.hand(&changes);
    let (first, made, changes) = hand_in_with(&mut desk, &[(old.id, ver(1))]);
    let with = |own: &mut Vec<Change>, edit: &dyn Fn(&mut Report)| {
        for change in own {
            if let Change::Make(Object::Report(own)) = change {
                edit(own);
            }
        }
    };
    let swaps: Vec<Swap> = vec![
        (
            "挙げていない、実行が作った版",
            Box::new(|own| {
                with(own, &|own| own.artifacts.truncate(1));
            }),
        ),
        (
            "ない版を挙げた報告",
            Box::new(|own| {
                with(own, &|own| own.artifacts[0].1 = ver(2));
            }),
        ),
        (
            "同じ版を二度挙げた報告",
            Box::new(|own| {
                with(own, &|own| own.artifacts.push((old.id, ver(1))));
            }),
        ),
    ];
    refuse_each(&mut desk, &changes, swaps);
    desk.hand_every_part("報告する", &changes);
    desk.task = to_review(&desk, first.id).0;
    let sources = |desk: &Desk, id: ArtifactId| {
        let own = desk.read(|view| view.sources(id.into()));
        own.len()
    };
    assert_eq!((sources(&desk, old.id), sources(&desk, made.id)), (0, 1));
    assert_eq!(desk.read(|view| view.tasks_of(made.id)), [desk.task.id]);
    send_back(&mut desk, &first);

    // 前の実行が作ったことにした版。作業、版、実行した人は同じ
    let (second, _, mut changes) = hand_in_with(&mut desk, &[]);
    version_row(&mut changes).made_by = Some(first.run);
    desk.refuse_all("前の実行が作った版", &changes);
    version_row(&mut changes).made_by = Some(second.run);
    desk.hand(&changes);
    desk.assert_kept(&["run_artifacts"], &[]);
    let sql = "INSERT INTO run_artifacts(report, no, artifact, version) VALUES (?1, 9, ?2, 1)";
    let own = [first.id.0.to_string(), old.id.0.to_string()];
    let refused = desk.both.raw().execute(sql, own).unwrap_err();
    assert!(refused.to_string().contains("残した行"), "{refused}");

    // 訂正の報告に、忘れていた成果物を足す。前からの成果物は、両方の報告を元に持つ
    let run = match object(&desk, second.run) {
        Some(Object::Run(own)) => own,
        other => panic!("{other:?}"),
    };
    desk.task = to_review(&desk, second.id).0;
    let (mut new, texts) = new_pending(&mut desk, &run, second.id);
    let (forgotten, made) = new_artifact(&mut desk, Some(run.id));
    new.artifacts = [&second.artifacts[..], &[(forgotten.id, ver(1))]].concat();
    let mut old = second.clone();
    (old.now.state, old.now.rev.0) = (ReportState::Corrected, 2);
    old.now.corrected_by = Some(new.id);
    let [from, to] = [ReportState::Pending, ReportState::Corrected].map(State::Report);
    let task = desk.put_task(|now| now.in_review = Some(new.id));
    let marked = vec![
        Change::Put(Row::Report(old.id, old.now)),
        turned(EventKind::Replaced, old.id, from, to),
        Change::Make(Object::Report(new)),
        Change::Put(Row::Task(task.id, task.now)),
    ];
    desk.hand(&[texts, made, marked].concat());
    assert_eq!(sources(&desk, second.artifacts[0].0), 2);
    assert_eq!(sources(&desk, forgotten.id), 1);
}

/// WMH-1、3。受入は、受入待ちの報告、今の版、挙げた成果物の版に結び付き、作業の完了と一つずつ対応する
#[test]
fn wmh_1_3_a_done_task_has_one_acceptance() {
    let mut desk = Desk::new("accepting");
    let def = begin(&mut desk);
    let (returned, _) = hand_in_result(&mut desk, &[]);
    send_back(&mut desk, &returned);
    let (own, made) = hand_in_result(&mut desk, &[]);
    let id = desk.task.id;
    let right = accepting(&mut desk, &own);
    let other = desk.other_task();
    fn row(changes: &mut [Change]) -> &mut Acceptance {
        match &mut changes[0] {
            Change::Add(Fixed::Acceptance(own)) => own,
            other => panic!("{other:?}"),
        }
    }
    let wrong_reason = desk.text(own.id, Field::Reason);
    let wrong_note = desk.text(id, Field::Note);
    let twice = AcceptanceId(desk.both.id());
    let swaps: Vec<Swap> = vec![
        (
            "差し戻した報告の受入",
            Box::new(|own| {
                let row = row(own);
                (row.report, row.artifacts) = (returned.id, returned.artifacts.clone());
            }),
        ),
        ("ほかの作業の受入", Box::new(|own| row(own).task = other)),
        (
            "ない版の受入",
            Box::new(|own| {
                let row = row(own);
                (row.task_version, row.meets_current) = (ver(2), true);
            }),
        ),
        (
            "報告にない成果物",
            Box::new(|own| {
                row(own).artifacts.push((made.id, ver(2)));
            }),
        ),
        (
            "成果物の抜けた受入",
            Box::new(|own| row(own).artifacts.clear()),
        ),
        (
            "二つの受入",
            Box::new(|own| {
                let mut more = own[0].clone();
                row(std::slice::from_mut(&mut more)).id = twice;
                own.push(more);
            }),
        ),
        (
            "理由の付いた受入の履歴",
            Box::new(|own| {
                because(&mut own[..3], Some(wrong_reason.0));
                own.push(wrong_reason.1.clone());
            }),
        ),
        (
            "報告でない対象の注記",
            Box::new(|own| {
                row(own).note = Some(wrong_note.0);
                own.push(wrong_note.1.clone());
            }),
        ),
        (
            "代理でない受入の、確かめを待つ記録",
            Box::new(|own| {
                let act = row(own).act;
                own.push(Change::Add(Fixed::Proxy(Proxy {
                    id: right.proxy,
                    decision: Decision::Accept,
                    obj: id.into(),
                    version: Some(ver(1)),
                    record: Some(right.row.id.0),
                    own_result: false,
                    act,
                })));
            }),
        ),
    ];
    refuse_each(&mut desk, &right.changes, swaps);
    assert_eq!(desk.read(|view| view.accepted(id)), None);
    desk.hand_every_part("受け入れる", &right.changes);
    desk.assert_kept(&["acceptances"], &["ended_op", "end_reason"]);
    let read = desk.read(|view| view.accepted(id)).unwrap();
    let act = read.act;
    assert_eq!(
        read,
        Acceptance {
            act,
            ..right.row.clone()
        }
    );
    desk.task = right.task.clone();

    // 完了のまま、版を進めることも、受入なしに状態を変えることもできない
    let mut next = desk.put_task(|now| now.version.used = 2);
    next.now.version.now = Some(ver(2));
    let put = desk.move_task(&next);
    desk.refuse("完了した作業の新しい版", |act| {
        [vec![task_version(id, 2, &def, act)], put].concat()
    });
    let back = desk.put_task(|now| now.state = TaskState::InProgress);
    let moved = desk.move_task(&back);
    desk.refuse_all("受入の残った、作業中の作業", &moved);

    // 一度に始めて終えた実行の報告を、受入の記録なしに、受け入れたことにする
    let mut run = run(&mut desk);
    (run.now.state, run.now.ended_at) = (RunState::Succeeded, Some(Time(9)));
    let (mut more, texts) = report(&mut desk, &run, RunState::Succeeded);
    more.now.state = ReportState::Accepted;
    let made = [Object::Run(run), Object::Report(more)].map(Change::Make);
    desk.refuse_all(
        "受入のない、受け入れた報告",
        &[texts, made.to_vec()].concat(),
    );

    // 受入の取り消し
    let (after, back, changes) = undoing(&mut desk, &right, false);
    let (other, text) = desk.text(own.id, Field::Reason);
    let swaps: Vec<Swap> = vec![
        (
            "報告と違う理由の取り消し",
            Box::new(|own| {
                let Some(Change::End(End::Acceptance { reason, .. })) = own.last_mut() else {
                    panic!()
                };
                *reason = Some(other);
                own.push(text.clone());
            }),
        ),
        (
            "理由のない取り消し",
            Box::new(|own| {
                let Some(Change::End(End::Acceptance { reason, .. })) = own.last_mut() else {
                    panic!()
                };
                *reason = None;
            }),
        ),
    ];
    refuse_each(&mut desk, &changes, swaps);
    // 代理でない受入は、受入待ちに戻せない
    let (_, _, pending) = undoing(&mut desk, &right, true);
    let pending: Vec<_> = pending
        .into_iter()
        .filter(|own| !matches!(own, Change::End(End::Proxy { .. })))
        .collect();
    desk.refuse_all("代理でない受入を、受入待ちに戻す", &pending);
    desk.hand_every_part("受入を取り消す", &changes);
    assert_eq!(object(&desk, own.id), Some(Object::Report(after)));
    assert_eq!(desk.read(|view| view.accepted(id)), None);
    desk.task = back;

    // 取り消した受入を、後の行が使う
    let (last, _) = hand_in_result(&mut desk, &[]);
    let again = accepting(&mut desk, &last);
    let mut reused = again.changes.clone();
    row(&mut reused).id = right.row.id;
    desk.refuse_all("取り消した受入と同じID", &reused);
    accept(&mut desk, &last);
    let (_, _, changes) = undoing(&mut desk, &again, false);
    desk.refuse_all("ない受入の取り消し", &changes);
    let mut old = changes;
    let Some(Change::End(End::Acceptance { id: ended, .. })) = old.last_mut() else {
        panic!()
    };
    *ended = right.row.id;
    desk.refuse_all("前に取り消した受入の取り消し", &old);
    desk.assert_kept(&["acceptances"], &[]);
}

/// WMH-1。古い版で行った報告は、「今の条件も満たす」と示したときだけ受け入れられる
#[test]
fn wmh_1_an_older_report_needs_the_statement() {
    let mut desk = Desk::new("older");
    let def = begin(&mut desk);
    let (own, _) = hand_in_result(&mut desk, &[]);
    let id = desk.task.id;
    let mut next = desk.put_task(|now| now.version.used = 2);
    next.now.version.now = Some(ver(2));
    let put = desk.move_task(&next);
    let version = |act| [vec![task_version(id, 2, &def, act)], put].concat();
    desk.both.hand(version).unwrap();
    desk.task = next;

    let right = accepting(&mut desk, &own);
    assert!(right.row.meets_current);
    let mut changes = right.changes.clone();
    for (name, version, meets_current) in [
        ("示していない、古い版の報告", 2, false),
        ("前の版の受入", 1, false),
        ("前の版の受入", 1, true),
    ] {
        let Change::Add(Fixed::Acceptance(row)) = &mut changes[0] else {
            panic!()
        };
        (row.task_version, row.meets_current) = (ver(version), meets_current);
        desk.refuse_all(name, &changes);
    }
    desk.hand(&right.changes);
    let read = desk.read(|view| view.accepted(id)).unwrap();
    assert_eq!((read.task_version, read.meets_current), (ver(2), true));
}

/// WMH-3、25。代理の受入は、判断した人が認めるか、認めずに受入待ちへ戻すまで、確かめを待つ
#[test]
fn wmh_3_25_a_proxied_acceptance_is_reviewed_by_its_decider() {
    let mut desk = Desk::new("proxied");
    begin(&mut desk);
    let (own, _) = hand_in_result(&mut desk, &[]);
    let id = desk.task.id;
    let [admin, person, agent] = [0, 1, 2].map(|at| desk.both.world.actors[at]);
    desk.both.acting = Some((agent, admin));
    let first = accepting(&mut desk, &own);
    fn proxy(changes: &mut [Change]) -> &mut Proxy {
        match changes.last_mut() {
            Some(Change::Add(Fixed::Proxy(own))) => own,
            other => panic!("{other:?}"),
        }
    }
    let nobody = desk.both.id();
    let swaps: Vec<Swap> = vec![
        (
            "ない受入の代理の記録",
            Box::new(move |own| proxy(own).record = Some(nobody)),
        ),
        (
            "記録を指さない代理の記録",
            Box::new(|own| proxy(own).record = None),
        ),
        (
            "ほかの対象の代理の記録",
            Box::new(|new| proxy(new).obj = own.id.into()),
        ),
        (
            "ほかの版の代理の記録",
            Box::new(|own| proxy(own).version = Some(ver(2))),
        ),
        (
            "種類の違う代理の記録",
            Box::new(|own| proxy(own).decision = Decision::Return),
        ),
    ];
    refuse_each(&mut desk, &first.changes, swaps);
    desk.hand_every_part("代理で受け入れる", &first.changes);
    desk.assert_kept(&["proxy_reviews"], &["ended_op", "result", "end_reason"]);
    desk.task = first.task.clone();

    // 認めずに、受入待ちへ戻す
    let (pending, back, changes) = undoing(&mut desk, &first, true);
    for by in [(agent, admin), (person, person), (agent, agent)] {
        desk.both.acting = Some(by);
        desk.refuse_all("判断した人でない人の確かめ", &changes);
    }
    desk.both.acting = None;
    let edit_proxy = |own: &mut Vec<Change>, edit: &dyn Fn(&mut Reviewed, &mut Option<TextId>)| {
        for change in own {
            if let Change::End(End::Proxy { result, reason, .. }) = change {
                edit(result, reason);
            }
        }
    };
    let swaps: Vec<Swap> = vec![
        (
            "認めたのに取り消す",
            Box::new(|own| {
                edit_proxy(own, &|result, reason| {
                    (*result, *reason) = (Reviewed::Confirmed, None);
                });
            }),
        ),
        (
            "履歴に理由のない取り消し",
            Box::new(|own| because(&mut own[..2], None)),
        ),
        (
            "理由のない確かめ",
            Box::new(|own| edit_proxy(own, &|_, reason| *reason = None)),
        ),
    ];
    refuse_each(&mut desk, &changes, swaps);
    desk.hand_every_part("認めない", &changes);
    assert_eq!(object(&desk, own.id), Some(Object::Report(pending.clone())));
    assert_eq!(desk.read(|view| view.accepted(id)), None);
    desk.task = back;

    // 同じ報告を、もう一度代理で受け入れる。前の受入の記録には結び付けられない
    desk.both.acting = Some((agent, admin));
    let second = accepting(&mut desk, &pending);
    let mut wrong = second.changes.clone();
    proxy(&mut wrong).record = Some(first.row.id.0);
    desk.refuse_all("取り消した受入の代理の記録", &wrong);
    desk.hand(&second.changes);
    desk.task = second.task.clone();
    desk.both.acting = None;
    let confirm = |id, result, reason| {
        let act = second.row.act;
        Change::End(End::Proxy {
            id,
            result,
            reason,
            act,
        })
    };
    let (confirmed, rejected) = (Reviewed::Confirmed, Reviewed::Rejected);
    desk.refuse_all("二度の確かめ", &[confirm(first.proxy, confirmed, None)]);
    let live = confirm(second.proxy, rejected, None);
    desk.refuse_all("有効な受入を残して、認めない", &[live]);

    // 本人が取り消した後は、認めないとした印だけを付ける
    let (_, back, changes) = undoing(&mut desk, &second, false);
    desk.hand(&changes);
    desk.task = back;
    let (elsewhere, text) = desk.text(own.id, Field::Reason);
    let wrong = [text, confirm(second.proxy, rejected, Some(elsewhere))];
    desk.refuse_all("ほかの対象に書いた理由", &wrong);
    let (reason, text) = desk.text(id, Field::Reason);
    desk.hand(&[text, confirm(second.proxy, rejected, Some(reason))]);

    // 認めても、受入は変わらない
    let (last, _) = hand_in_result(&mut desk, &[]);
    desk.both.acting = Some((agent, admin));
    let third = accept(&mut desk, &last);
    desk.both.acting = None;
    desk.hand(&[confirm(third.proxy, confirmed, None)]);
    let read = desk.read(|view| view.accepted(id)).unwrap();
    assert_eq!(
        (read.id, read.act.by, read.act.decided_by),
        (third.row.id, agent, admin)
    );
    desk.assert_kept(&["proxy_reviews"], &[]);
}

/// WMH-15。取り込みを待つ依存は、受け入れた報告の成果物が、登録した時の取り込み先に入ると解ける。使い
/// 始めた後に受入が取り消されたことも分かる。どの段でも、DBから同じ答えになる
#[test]
fn wmh_15_an_integrated_dependency_follows_the_stored_rows() {
    let mut desk = Desk::new("integrated");
    begin(&mut desk);
    let (admin, on) = (desk.both.world.actors[0], desk.task.id);
    let working = TaskState::InProgress;
    let mut place = || {
        let both = &mut desk.both;
        let task = both.place(|world| world.put_fixed_task(admin, Some(admin), working));
        both.place(|world| world.put_dependency(task, on, true));
        task
    };
    let (early, task, late) = (place(), place(), place());
    let notes = |desk: &Desk, task| {
        desk.both.compare();
        let expected = check_task(&desk.both.world, &Reader::AnyAi, task).unwrap();
        let read = desk.read(|view| Ok(check_task(view, &Reader::AnyAi, task).unwrap()));
        assert_eq!(read, expected);
        read.notes
    };
    let open = [TaskNote::DependencyOpen];
    let (own, artifact) = hand_in_result(&mut desk, &[]);
    assert_eq!(notes(&desk, task), open);
    desk.both.place(|world| world.put_running(early, admin));
    let accepted = accept(&mut desk, &own);
    assert_eq!(notes(&desk, task), open);
    let (_, _, changes) = integrate(&mut desk, &artifact);
    desk.hand(&changes);
    assert_eq!(notes(&desk, task), []);

    desk.both.place(|world| world.put_running(task, admin));
    let (_, back, changes) = undoing(&mut desk, &accepted, false);
    desk.hand(&changes);
    desk.task = back;
    // 受け入れる前か、取り消した後に始めた側は、当たらない
    desk.both.place(|world| world.put_running(late, admin));
    let read = |task| desk.read(|view| view.used_corrected(task, on));
    assert_eq!([early, task, late].map(read), [false, true, false]);
    assert_eq!(notes(&desk, late), open);
    assert_eq!(notes(&desk, task), open);
}
