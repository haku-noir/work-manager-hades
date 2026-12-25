//! いつも成り立つはずの決まり（`docs/detail.md` の9章）を、DBの行だけから、番号ごとに確かめる。
//!
//! 規則と保存の部品は使わない。`wmh-rules` の `tests/always.rs` は、一つずつ順に行う操作の前後を比べる。
//! ここでは、同時に動いたプロセスが残した行の全部を、後から見る。

use std::collections::{BTreeMap, BTreeSet};

use rusqlite::Connection;
use rusqlite::types::Value as Cell;
use serde_json::Value;

/// 足すだけの表。書き換わるのは、消去のときの `texts` だけ（WMH-13）
const FIXED: [&str; 22] = [
    "acts",
    "events",
    "entrustments",
    "criteria",
    "goal_requirements",
    "document_versions",
    "assignments",
    "conditions",
    "run_artifacts",
    "report_checks",
    "artifact_versions",
    "artifact_made_from",
    "integrations",
    "assessments",
    "assessment_evidence",
    "assessment_children",
    "question_versions",
    "question_options",
    "question_targets",
    "answers",
    "conclusions",
    "texts",
];

/// 対象の種類、表、状態の列
const STATES: [(&str, &str); 9] = [
    ("actor", "actors"),
    ("project", "projects"),
    ("goal", "goals"),
    ("question", "questions"),
    ("task", "tasks"),
    ("run", "runs"),
    ("report", "reports"),
    ("artifact", "artifacts"),
    ("doc", "documents"),
];

/// 3章の表のとおりの移り変わり。どの操作によるものかは見ない
const MOVES: [(&str, &[(&str, &str)]); 6] = [
    ("actor", &[("active", "retired"), ("retired", "active")]),
    ("project", &[("active", "retired"), ("retired", "active")]),
    (
        "goal",
        &[
            ("candidate", "active"),
            ("active", "achieved"),
            ("candidate", "abandoned"),
            ("active", "abandoned"),
            ("achieved", "active"),
            ("abandoned", "active"),
            ("abandoned", "candidate"),
        ],
    ),
    (
        "question",
        &[
            ("open", "resolved"),
            ("deferred", "resolved"),
            ("open", "deferred"),
            ("open", "withdrawn"),
            ("deferred", "withdrawn"),
            ("deferred", "open"),
            ("withdrawn", "open"),
            ("resolved", "open"),
        ],
    ),
    (
        "task",
        &[
            ("draft", "ready"),
            ("ready", "in_progress"),
            ("in_progress", "in_review"),
            ("in_progress", "ready"),
            ("in_review", "done"),
            ("in_review", "in_progress"),
            ("done", "in_progress"),
            ("done", "in_review"),
            ("draft", "cancelled"),
            ("ready", "cancelled"),
            ("in_progress", "cancelled"),
            ("in_review", "cancelled"),
            ("cancelled", "draft"),
        ],
    ),
    (
        "run",
        &[
            ("running", "succeeded"),
            ("running", "failed"),
            ("running", "interrupted"),
            ("running", "unknown"),
            ("unknown", "succeeded"),
            ("unknown", "failed"),
            ("unknown", "interrupted"),
        ],
    ),
];

/// 破れている行を選ぶSQL。行が一つでも返れば、その番号の決まりが破れている
const RULES: [(&str, &str); 25] = [
    (
        "WMH-1：受け入れた報告に、有効な受入がない",
        "SELECT id FROM reports r WHERE state = 'accepted' AND NOT EXISTS
         (SELECT 1 FROM acceptances a WHERE a.report = r.id AND a.ended_op IS NULL)",
    ),
    (
        "WMH-1：受入が、今の版、受け入れた報告に付いていない",
        "SELECT a.id FROM acceptances a JOIN tasks t ON t.id = a.task JOIN reports r ON r.id = a.report
         WHERE a.ended_op IS NULL AND (a.task_version IS NOT t.version OR r.state <> 'accepted'
           OR r.result <> 'succeeded' OR r.task <> a.task
           OR (r.task_version <> a.task_version AND a.meets_current = 0))",
    ),
    (
        "WMH-1：受入待ちの報告と、Taskが指す報告が違う",
        "SELECT r.id FROM reports r JOIN tasks t ON t.id = r.task
         WHERE (r.state = 'pending') <> (t.in_review IS r.id)",
    ),
    (
        "WMH-2：動いている実行が、作業中でないTaskにある",
        "SELECT r.id FROM runs r JOIN tasks t ON t.id = r.task
         WHERE r.state = 'running' AND t.state <> 'in_progress'",
    ),
    (
        "WMH-3：完了と、有効な受入の数が合わない",
        "SELECT id FROM tasks t WHERE (state = 'done') <>
         (SELECT count(*) FROM acceptances a WHERE a.task = t.id AND a.ended_op IS NULL)",
    ),
    (
        "WMH-4：親が完了しているのに、子が完了していない",
        "SELECT low.id FROM tasks low JOIN tasks up ON up.id = low.parent
         WHERE up.state = 'done' AND low.state <> 'done'",
    ),
    (
        "WMH-6：達成と、今の版への有効な達成が合わない",
        "SELECT id FROM goals g WHERE (state = 'achieved') <> (SELECT count(*) FROM achievements a
           WHERE a.goal = g.id AND a.ended_op IS NULL AND a.version = g.version)
         UNION SELECT goal FROM achievements WHERE ended_op IS NULL GROUP BY goal HAVING count(*) > 1",
    ),
    (
        "WMH-6：達成した時に、「満たした」でない条件か、崩れた根拠があった",
        "SELECT own.id FROM achievements own JOIN acts at ON at.op_id = own.op_id
         JOIN goal_version_criteria c ON c.goal = own.goal AND c.version = own.version
         LEFT JOIN assessments s ON s.seq = (SELECT max(x.seq) FROM assessments x JOIN acts xa
             ON xa.op_id = x.op_id WHERE x.criterion = c.criterion AND x.revision = c.revision
             AND xa.seq < at.seq)
         WHERE s.id IS NULL OR s.result <> 'met'
           OR (SELECT count(*) FROM assessment_children k WHERE k.assessment = s.id)
              <> (SELECT count(*) FROM goal_requirements n
                  WHERE n.criterion = c.criterion AND n.revision = c.revision)
           OR NOT (EXISTS (SELECT 1 FROM assessment_children k WHERE k.assessment = s.id)
                   OR EXISTS (SELECT 1 FROM assessment_evidence e WHERE e.assessment = s.id))
           OR EXISTS (SELECT 1 FROM assessment_children k JOIN achievements b ON b.id = k.achievement
                      JOIN acts z ON z.op_id = b.ended_op WHERE k.assessment = s.id AND z.seq < at.seq)
           OR EXISTS (SELECT 1 FROM assessment_evidence e JOIN acceptances b ON b.id = e.acceptance
                      JOIN acts z ON z.op_id = b.ended_op WHERE e.assessment = s.id AND z.seq < at.seq)",
    ),
    (
        "WMH-8、9：受け入れた人に、決定権者からたどれる権利がなかった",
        "WITH RECURSIVE up(id, seq, task, who, first) AS (
           SELECT own.id, at.seq, own.task, at.decided_by, 1
           FROM acceptances own JOIN acts at ON at.op_id = own.op_id
           UNION SELECT up.id, up.seq, up.task, ga.decided_by, 0
           FROM up JOIN grants g ON g.on_kind = 'task' AND g.on_id = up.task AND g.power = 'accept'
             AND g.to_actor = up.who AND (up.first OR g.may_delegate)
           JOIN acts ga ON ga.op_id = g.op_id LEFT JOIN acts z ON z.op_id = g.ended_op
           WHERE ga.seq < up.seq AND (z.seq IS NULL OR z.seq > up.seq))
         SELECT id FROM acceptances own WHERE NOT EXISTS
           (SELECT 1 FROM up JOIN tasks t ON t.id = up.task WHERE up.id = own.id AND up.who = t.owner)",
    ),
    (
        "WMH-8：始めた時に、担当でなかった人の実行",
        "SELECT r.id FROM runs r JOIN acts at ON at.op_id = r.made_op
         WHERE r.executor IS NOT (SELECT a.to_actor FROM assignments a JOIN acts x ON x.op_id = a.op_id
           WHERE a.on_kind = 'task' AND a.on_id = r.task AND x.seq <= at.seq
           ORDER BY a.seq DESC LIMIT 1)",
    ),
    (
        "WMH-10、12：操作の記録と、保存した変更が、一つずつ対にならない",
        "SELECT op_id FROM acts WHERE op_id NOT IN (SELECT op_id FROM requests)
         UNION SELECT op_id FROM requests, json_each(reply, '$.items') item
           WHERE json_extract(item.value, '$.made') AND op_id NOT IN (SELECT op_id FROM acts)",
    ),
    (
        "WMH-13：今の版が、残した版の最後ではない",
        "SELECT id FROM tasks t WHERE version IS NOT
           (SELECT max(version) FROM task_versions WHERE task = t.id AND version > 0)
         UNION SELECT id FROM goals g WHERE version IS NOT
           (SELECT max(version) FROM goal_versions WHERE goal = g.id AND version > 0)
         UNION SELECT id FROM questions q WHERE version IS NOT
           (SELECT max(version) FROM question_versions WHERE question = q.id)
         UNION SELECT id FROM documents d WHERE version IS NOT
           (SELECT max(version) FROM document_versions WHERE doc = d.id)",
    ),
    (
        "WMH-14：終結した問いと、今の版の確定が合わない",
        "SELECT id FROM questions q WHERE (state = 'resolved') <> EXISTS
         (SELECT 1 FROM conclusions c WHERE c.question = q.id AND c.version = q.version)",
    ),
    (
        "WMH-15：始めた時に、先のTaskが完了していなかった",
        "SELECT r.id FROM runs r JOIN acts at ON at.op_id = r.made_op
         JOIN task_dependencies d ON d.task = r.task JOIN acts da ON da.op_id = d.op_id
         WHERE da.seq < at.seq AND (SELECT e.to_value FROM events e JOIN acts x ON x.op_id = e.op_id
           WHERE e.obj_kind = 'task' AND e.obj_id = d.on_task AND e.to_value GLOB 'state:*'
             AND x.seq < at.seq ORDER BY e.seq DESC LIMIT 1) <> 'state:done'",
    ),
    (
        "WMH-15：始めた時に、「始めない」理由が残っていた",
        "SELECT r.id FROM runs r JOIN acts at ON at.op_id = r.made_op
         JOIN task_waits w ON w.task = r.task AND w.blocks = 1 JOIN acts wa ON wa.op_id = w.op_id
         LEFT JOIN acts z ON z.op_id = w.ended_op
         WHERE wa.seq < at.seq AND (z.seq IS NULL OR z.seq > at.seq)
           AND (w.question IS NULL OR (SELECT e.to_value FROM events e JOIN acts x ON x.op_id = e.op_id
             WHERE e.obj_kind = 'question' AND e.obj_id = w.question AND e.to_value GLOB 'state:*'
               AND x.seq < at.seq ORDER BY e.seq DESC LIMIT 1) <> 'state:resolved')",
    ),
    (
        "WMH-16：中止したTaskへの依存を登録した",
        "SELECT d.task FROM task_dependencies d JOIN acts at ON at.op_id = d.op_id
         WHERE (SELECT e.to_value FROM events e JOIN acts x ON x.op_id = e.op_id
           WHERE e.obj_kind = 'task' AND e.obj_id = d.on_task AND e.to_value GLOB 'state:*'
             AND x.seq < at.seq ORDER BY e.seq DESC LIMIT 1) = 'state:cancelled'",
    ),
    (
        "WMH-19：一つのTaskで、二つの実行が動いている",
        "SELECT task FROM runs WHERE state = 'running' GROUP BY task HAVING count(*) > 1",
    ),
    (
        "WMH-20：親が中止なのに、終わっていない子がある",
        "SELECT low.id FROM tasks low JOIN tasks up ON up.id = low.parent
         WHERE up.state = 'cancelled' AND low.state NOT IN ('done', 'cancelled')",
    ),
    (
        "WMH-21：宛先でも、宛先が認めた相手でもない人が、決める問いを確定した",
        "SELECT c.id FROM conclusions c JOIN questions q ON q.id = c.question
         JOIN acts at ON at.op_id = c.op_id
         WHERE q.kind = 'decide' AND at.decided_by <> q.to_actor AND (c.on_behalf_of IS NOT q.to_actor
           OR at.decided_by IS q.requester OR NOT EXISTS (SELECT 1 FROM grants g
             JOIN acts ga ON ga.op_id = g.op_id LEFT JOIN acts z ON z.op_id = g.ended_op
             WHERE g.power = 'answer' AND g.on_behalf_of = q.to_actor AND g.to_actor = at.decided_by
               AND ga.seq < at.seq AND (z.seq IS NULL OR z.seq > at.seq)))",
    ),
    (
        "WMH-22：エージェントが、許可なしに、自分の結果を受け入れた",
        "SELECT own.id FROM acceptances own JOIN acts at ON at.op_id = own.op_id
         JOIN actors who ON who.id = at.decided_by AND who.kind = 'agent'
         JOIN reports r ON r.id = own.report JOIN acts made ON made.op_id = r.made_op
         WHERE who.id IN (r.executor, made.by_actor) AND (own.own_result = 0 OR NOT EXISTS
           (SELECT 1 FROM own_result_permits p JOIN acts pa ON pa.op_id = p.op_id
            LEFT JOIN acts z ON z.op_id = p.ended_op
            WHERE p.task = own.task AND p.to_actor = who.id AND who.id NOT IN (pa.decided_by, pa.by_actor)
              AND pa.seq < at.seq AND (z.seq IS NULL OR z.seq > at.seq)))",
    ),
    (
        "WMH-23：自動処理の判断がある",
        "SELECT at.op_id FROM acts at JOIN actors who ON who.id = at.decided_by AND who.kind = 'automation'
         WHERE at.op_id IN (SELECT op_id FROM acceptances UNION SELECT op_id FROM achievements
           UNION SELECT op_id FROM conclusions UNION SELECT op_id FROM assessments
           UNION SELECT op_id FROM grants UNION SELECT op_id FROM own_result_permits)",
    ),
    (
        "WMH-24：活動中の管理者がいない",
        "SELECT 0 WHERE NOT EXISTS (SELECT 1 FROM actors WHERE admin = 1 AND state = 'active')",
    ),
    (
        "WMH-24：人でない管理者がいる",
        "SELECT id FROM actors WHERE admin = 1 AND kind <> 'person'",
    ),
    (
        "WMH-25：代理の記録に、発端か、確かめを待つ行がない",
        "SELECT op_id FROM acts at WHERE by_actor <> decided_by AND (source IS NULL
           OR NOT EXISTS (SELECT 1 FROM proxy_reviews p WHERE p.op_id = at.op_id))",
    ),
    (
        "WMH-31：外部キーが合わない",
        "SELECT \"table\" FROM pragma_foreign_key_check",
    ),
];

fn rows(conn: &Connection, sql: &str) -> Vec<Vec<Cell>> {
    let mut all = conn
        .prepare(sql)
        .unwrap_or_else(|own| panic!("{own}: {sql}"));
    let width = all.column_count();
    let read = |row: &rusqlite::Row| (0..width).map(|at| row.get(at)).collect();
    let all = all.query_map([], read).unwrap();
    all.map(Result::unwrap).collect()
}

fn texts(conn: &Connection, sql: &str) -> Vec<Vec<Option<String>>> {
    let text = |own: Cell| match own {
        Cell::Text(own) => Some(own),
        _ => None,
    };
    let all = rows(conn, sql).into_iter();
    all.map(|own| own.into_iter().map(text).collect()).collect()
}

/// 破れている決まりを、番号を付けて返す。空なら、どれも成り立つ
pub fn broken(conn: &Connection) -> Vec<String> {
    let mut found = Vec::new();
    for (about, sql) in RULES {
        let own = rows(conn, sql);
        if !own.is_empty() {
            found.push(format!("{about} {own:?}"));
        }
    }
    let whole = texts(conn, "PRAGMA integrity_check");
    if whole != [[Some("ok".to_owned())]] {
        found.push(format!("WMH-31：DBが壊れている {whole:?}"));
    }
    found.extend(circles(conn));
    found.extend(moves(conn));
    found.extend(audiences(conn));
    found
}

/// 親子、必要な子、完了待ちと依存、置き換えの循環。葉から順に取り除き、残れば循環がある
fn circles(conn: &Connection) -> Option<String> {
    let pairs = "SELECT id, parent FROM projects WHERE parent IS NOT NULL
        UNION SELECT parent, id FROM tasks WHERE parent IS NOT NULL
        UNION SELECT task, on_task FROM task_dependencies
        UNION SELECT id, replaced_by FROM documents WHERE replaced_by IS NOT NULL
        UNION SELECT g.id, n.child FROM goals g JOIN goal_version_criteria c
          ON c.goal = g.id AND c.version = coalesce(g.version, 0)
        JOIN goal_requirements n ON n.criterion = c.criterion AND n.revision = c.revision";
    let mut pairs = texts(conn, pairs);
    loop {
        let starts: BTreeSet<_> = pairs.iter().map(|own| own[0].clone()).collect();
        let before = pairs.len();
        pairs.retain(|own| starts.contains(&own[1]));
        if pairs.len() == before {
            return (before > 0).then(|| format!("WMH-5：循環がある {pairs:?}"));
        }
    }
}

/// 状態は、作った時から今まで、履歴がつながり、表にある移り変わりだけをする（WMH-18）
fn moves(conn: &Connection) -> Vec<String> {
    let mut found = Vec::new();
    let events = "SELECT obj_kind, obj_id, from_value, to_value FROM events
                  WHERE to_value GLOB 'state:*' ORDER BY seq";
    let mut last: BTreeMap<(String, String), String> = BTreeMap::new();
    for own in texts(conn, events) {
        let [kind, id, from, to] = own.try_into().unwrap();
        let (kind, id) = (kind.unwrap(), id.unwrap());
        let name = |own: Option<String>| own.map(|own| own["state:".len()..].to_owned());
        let (from, to) = (name(from), name(to).unwrap());
        let before = last.insert((kind.clone(), id.clone()), to.clone());
        if before != from {
            found.push(format!("WMH-18：履歴が途切れている {kind} {id} {to}"));
        }
        let table = MOVES.iter().find(|own| own.0 == kind);
        if let (Some(from), Some((_, table))) = (from, table)
            && !table.contains(&(&from, &to))
        {
            found.push(format!("WMH-18：{kind} {id} {from} → {to}"));
        }
    }
    for (kind, table) in STATES {
        for own in texts(conn, &format!("SELECT id, state FROM {table}")) {
            let [id, state] = own.try_into().unwrap();
            let id = id.unwrap();
            if last.get(&(kind.to_owned(), id.clone())) != state.as_ref() {
                found.push(format!("WMH-18：今の状態が、履歴の最後と違う {kind} {id}"));
            }
        }
    }
    found
}

/// 公開範囲の値。プロバイダごとに、送れるか
#[derive(Clone, Debug)]
struct Audience {
    ai: Value,
    external: usize,
}

impl Audience {
    fn read(ai: &str, external: &str) -> Self {
        let order = ["none", "limited", "public"];
        Self {
            ai: serde_json::from_str(ai).unwrap(),
            external: order.iter().position(|own| *own == external).unwrap(),
        }
    }

    fn sends(&self, provider: &str) -> bool {
        let own = self.ai["except"].get(provider).unwrap_or(&self.ai["all"]);
        own == "allow"
    }

    /// `other` より緩くないか。名前の挙がっていないプロバイダは、`all` で比べる
    fn within(&self, other: &Self) -> bool {
        let names = [self, other].map(|own| own.ai["except"].as_object().unwrap().keys());
        let names: BTreeSet<&str> = names.into_iter().flatten().map(String::as_str).collect();
        let mut names = names.into_iter().chain(["挙がっていない"]);
        self.external <= other.external && names.all(|own| !self.sends(own) || other.sends(own))
    }
}

/// 種類とIDごとの、今の値
fn values(conn: &Connection) -> BTreeMap<String, Audience> {
    let mut all = BTreeMap::new();
    for (kind, table) in STATES {
        if ["actor", "run"].contains(&kind) {
            continue;
        }
        for own in texts(conn, &format!("SELECT id, ai, external FROM {table}")) {
            let [id, ai, external] = own.map_all();
            all.insert(format!("wmh:{kind}/{id}"), Audience::read(&ai, &external));
        }
    }
    all
}

trait MapAll {
    fn map_all<const N: usize>(self) -> [String; N];
}

impl MapAll for Vec<Option<String>> {
    fn map_all<const N: usize>(self) -> [String; N] {
        let all: Vec<String> = self.into_iter().map(Option::unwrap).collect();
        all.try_into().unwrap()
    }
}

/// 内容の元より緩い対象がない（WMH-26、32）。人が緩めた対象は、比べない
fn audiences(conn: &Connection) -> Vec<String> {
    let loosened = "SELECT obj_kind, obj_id, from_value, to_value FROM events
                    WHERE kind = 'visibility' AND from_value GLOB 'audience:*'";
    let mut opened = BTreeSet::new();
    for own in texts(conn, loosened) {
        let [kind, id, from, to] = own.map_all();
        let read = |own: &str| {
            let (external, ai) = own["audience:".len()..].split_once(':').unwrap();
            Audience::read(ai, external)
        };
        if !read(&to).within(&read(&from)) {
            opened.insert(format!("wmh:{kind}/{id}"));
        }
    }
    let values = values(conn);
    let ties = "SELECT from_kind, from_id, target FROM refs
                WHERE role = 'derived_from' AND target GLOB 'wmh:*'";
    let mut found = Vec::new();
    for own in texts(conn, ties) {
        let [kind, id, target] = own.map_all();
        let own = format!("wmh:{kind}/{id}");
        let (Some(made), Some(source)) = (values.get(&own), values.get(&target)) else {
            continue;
        };
        if !made.within(source) && !opened.contains(&own) {
            found.push(format!("WMH-26、32：{own} が、元の {target} より緩い"));
        }
    }
    found
}

/// 控えから戻す前より、緩くなった対象と、番号が戻ったか、同じ番号で中身の違う対象（WMH-36、37）
pub fn went_back(before: &Connection, now: &Connection) -> Vec<String> {
    let mut found = Vec::new();
    let (old, new) = (values(before), values(now));
    for (on, own) in &new {
        if old.get(on).is_some_and(|old| !own.within(old)) {
            found.push(format!("WMH-37：{on} が、戻す前より緩い"));
        }
    }
    for (_, table) in STATES {
        let sql = format!("SELECT * FROM {table}");
        let columns = before.prepare(&sql).unwrap();
        let at = |name: &str| columns.column_index(name).ok();
        let (rev, used) = (at("rev").unwrap(), at("used"));
        let key = |own: &Vec<Cell>| format!("{:?}", own[0]);
        let old = rows(before, &sql).into_iter().map(|own| (key(&own), own));
        let old: BTreeMap<_, _> = old.collect();
        for own in rows(now, &sql) {
            let Some(old) = old.get(&key(&own)) else {
                continue;
            };
            let number = |own: &Vec<Cell>, at: usize| match own[at] {
                Cell::Integer(own) => own,
                _ => panic!("{own:?}"),
            };
            let behind = |at: usize| number(&own, at) < number(old, at);
            if behind(rev) || used.is_some_and(behind) {
                found.push(format!("WMH-36：番号が戻った {table} {}", key(&own)));
            }
            if number(&own, rev) == number(old, rev) && own != *old {
                found.push(format!(
                    "WMH-36：同じ番号で中身が違う {table} {}",
                    key(&own)
                ));
            }
        }
    }
    found
}

/// 書き換わらない行の写し
pub struct Kept(Vec<(&'static str, BTreeSet<String>)>);

impl Kept {
    pub fn new(conn: &Connection) -> Self {
        let all = FIXED.map(|table| {
            let all = rows(conn, &format!("SELECT * FROM {table}")).into_iter();
            (table, all.map(|own| format!("{own:?}")).collect())
        });
        Self(all.into())
    }

    /// 前にあった行のうち、なくなったか、変わったもの（WMH-13）
    pub fn lost(&self, conn: &Connection) -> Vec<String> {
        let now = Self::new(conn);
        let mut found = Vec::new();
        for ((table, old), (_, now)) in self.0.iter().zip(&now.0) {
            let gone = old.difference(now);
            found.extend(gone.map(|own| format!("WMH-13：{table} の行が変わった {own}")));
        }
        found
    }
}
