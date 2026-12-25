//! 本物の `wmh` を、別々のプロセスとして同時に動かす（`docs/detail.md` 13章の4）。
//!
//! どの回でも、始める前に鍵を取っておき、全部のプロセスが鍵を待つ所まで来てから放す（半分の回）か、
//! 鍵を取らずに続けて起こす（残りの半分）。途中で強制終了するものと、待たずに `busy` で断られるものを混ぜ、
//! どちらも同じ操作IDで送り直す。終わったら、残った行の全部を、規則を使わずに確かめる（`common/always.rs`）。
//!
//! 回数、同時に動かす数、初めの種は、環境変数 `WMH_TOGETHER_ROUNDS`、`WMH_TOGETHER_AT_ONCE`、
//! `WMH_TOGETHER_SEED` で変えられる。長く流す分は
//! `cargo test -p wmh --test together -- --ignored --nocapture`。

mod common;

use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::Child;
use std::sync::{Condvar, Mutex};
use std::time::Duration;

use common::always::{Kept, broken, went_back};
use common::world::World;
use common::{Place, no_codex, shape};
use rusqlite::Connection;
use serde_json::{Value, json};

const HUMAN: [(&str, &str); 1] = [("WMH_FOR", "human")];
/// 待たずに断る設定を置くフォルダ
const QUICK: &str = "quick";

// ---- 回数と、乱数 ----

fn setting(name: &str, usual: u64) -> u64 {
    match std::env::var(name) {
        Ok(own) => own.parse().unwrap_or_else(|_| panic!("{name} は数")),
        Err(_) => usual,
    }
}

/// 種から決まる乱数（SplitMix64）
struct Dice(u64);

impl Dice {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut own = self.0;
        own = (own ^ (own >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        own = (own ^ (own >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        own ^ (own >> 31)
    }

    fn below(&mut self, limit: usize) -> usize {
        usize::try_from(self.next() % limit as u64).unwrap()
    }

    fn shuffle<T>(&mut self, all: &mut [T]) {
        for at in (1..all.len()).rev() {
            all.swap(at, self.below(at + 1));
        }
    }
}

/// 同じ時に流す場面の数。PCを、プロセスで埋めないため
struct Gate(Mutex<usize>, Condvar);

static GATE: Gate = Gate(Mutex::new(5), Condvar::new());

struct Turn;

impl Gate {
    fn enter(&self) -> Turn {
        let mut free = self.0.lock().unwrap();
        while *free == 0 {
            free = self.1.wait(free).unwrap();
        }
        *free -= 1;
        Turn
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        *GATE.0.lock().unwrap() += 1;
        GATE.1.notify_one();
    }
}

// ---- 同時に動かす操作 ----

/// 途中で何が起きるか
#[derive(Clone, Copy, PartialEq, Debug)]
enum Fate {
    /// 終わるまで待つ
    Whole,
    /// 放してから、この時間の後に強制終了する
    Killed(Duration),
    /// 鍵を待たずに断られる
    Busy,
}

/// 同時に動かす操作の一つ
#[derive(Clone, Debug)]
struct Act {
    op: &'static str,
    args: Vec<String>,
    /// 標準入力に渡すもの。`--input -` か、消す文字列
    input: Option<String>,
    id: String,
    /// この操作の文章にだけ入る語。残ったかを、これで見分ける
    mark: Option<String>,
    fate: Fate,
}

/// 一つの操作の、最後の答え
#[derive(Debug)]
struct Told {
    act: Act,
    reply: Value,
}

impl Told {
    fn ok(&self) -> bool {
        self.reply["ok"] == true
    }

    fn code(&self) -> &str {
        self.reply["error"]["code"].as_str().unwrap_or("ok")
    }

    /// 一つ目の、変わった対象
    fn made(&self) -> String {
        plain(&self.reply["data"]["items"][0]["ref"])
    }
}

/// 参照から、版を除く
fn plain(own: &Value) -> String {
    let own = own.as_str().unwrap();
    own.split('@').next().unwrap().into()
}

/// 参照のID
fn id(own: &str) -> &str {
    own.split('/').nth(1).unwrap()
}

/// 一つの領域。場面の回を、続けて行う
struct Field {
    place: Place,
    dice: Dice,
    seed: u64,
    used: u64,
    person: String,
    /// エージェント
    agents: Vec<String>,
}

impl Field {
    fn empty(seed: u64) -> Self {
        let place = Place::new();
        let quick = place.dir.join(QUICK);
        fs::create_dir(&quick).unwrap();
        fs::write(quick.join("wmh.toml"), "lock_wait_seconds = 0\n").unwrap();
        // 混んだPCで、待ちきれずに断られることを、誤りと取り違えない
        let patient = place.dir.join("patient");
        fs::create_dir(&patient).unwrap();
        fs::write(patient.join("wmh.toml"), "lock_wait_seconds = 600\n").unwrap();
        Self {
            place,
            dice: Dice(seed),
            seed,
            used: 0,
            person: String::new(),
            agents: Vec::new(),
        }
    }

    /// 管理者と、`agents` 人のエージェントがいる領域
    fn new(seed: u64, agents: usize) -> Self {
        let mut own = Self::empty(seed);
        own.person = own.place.init();
        for no in 0..agents {
            let agent = json!({"name": format!("担当{no}"), "kind": "agent"});
            let person = own.person.clone();
            own.agents.push(own.make(&person, "actor add", &[], agent));
        }
        own
    }

    /// 重ならない操作ID
    fn op_id(&mut self) -> String {
        self.used += 1;
        format!("01T0{:022}", self.used)
    }

    /// ほかのどこにもない語
    fn mark(&mut self) -> String {
        self.used += 1;
        format!("印{:06}終", self.used)
    }

    fn act(&mut self, by: &str, op: &'static str, args: &[&str], input: Value) -> Act {
        let input = (!input.is_null()).then(|| input.to_string());
        let mut all: Vec<String> = args.iter().map(|own| (*own).into()).collect();
        if !by.is_empty() {
            all.extend(["--as".into(), by.into()]);
        }
        if input.is_some() {
            all.extend(["--input".into(), "-".into()]);
        }
        Act {
            op,
            args: all,
            input,
            id: self.op_id(),
            mark: None,
            fate: Fate::Whole,
        }
    }

    /// 文章に、見分ける語を入れた操作。`input` は、語から中身を作る
    fn marked(
        &mut self,
        by: &str,
        op: &'static str,
        args: &[&str],
        input: impl Fn(&str) -> Value,
    ) -> Act {
        let mark = self.mark();
        let own = self.act(by, op, args, input(&mark));
        Act {
            mark: Some(mark),
            ..own
        }
    }

    /// 場面の用意。同時には動かさない
    fn make(&self, by: &str, op: &str, args: &[&str], input: Value) -> String {
        let reader = self.reader(by);
        let args = [args, &["--as", by]].concat();
        self.place
            .with(&[("WMH_FOR", reader)])
            .make(op, &args, input)
    }

    fn done(&self, by: &str, op: &str, args: &[&str], input: Option<Value>) -> Value {
        let reader = self.reader(by);
        let args = [args, &["--as", by]].concat();
        let input = input.map(|own| own.to_string());
        self.place
            .with(&[("WMH_FOR", reader)])
            .ok(op, &args, input.as_deref())
    }

    fn reader(&self, by: &str) -> &'static str {
        match self.agents.iter().any(|own| own == by) {
            true => "ai:claude",
            false => "human",
        }
    }

    fn rev(&self, on: &str) -> String {
        let own = self.done(&self.person, "show", &[on], None);
        own["data"]["items"][0]["rev"].to_string()
    }

    fn conn(&self) -> Connection {
        Connection::open(self.place.db()).unwrap()
    }

    fn start(&self, act: &Act) -> Child {
        let by = act.args.iter().position(|own| own == "--as");
        let reader = by.map_or("human", |at| self.reader(&act.args[at + 1]));
        let folder = match act.fate {
            Fate::Busy => QUICK,
            _ => "patient",
        };
        let own = self.place.with(&[("WMH_FOR", reader)]);
        // 設定を読むフォルダは、`init` のときだけ、設定ファイルを作る所になる
        let own = match act.op {
            "init" => own,
            _ => own.set("WMH_CONFIG", &self.place.path(folder)),
        };
        let words = act.op.split(' ').chain(act.args.iter().map(String::as_str));
        let args: Vec<&str> = words.chain(["--op", &act.id, "--json"]).collect();
        own.start(&args, act.input.as_ref().map(String::as_bytes))
    }

    /// 標準エラーに操作IDが出るまで待つ。その後に、鍵を取りに行く
    fn announced(child: &mut Child, act: &Act) {
        let mut line = String::new();
        BufReader::with_capacity(1, child.stderr.as_mut().unwrap())
            .read_line(&mut line)
            .unwrap();
        if line.trim_end() != format!("op: {}", act.id) {
            // 残りを読むと、終わるまで待つことになるので、先に止める
            let _ = child.kill();
            let (status, mut rest) = (child.wait(), String::new());
            let _ = child.stderr.as_mut().unwrap().read_to_string(&mut rest);
            panic!("操作IDが出ない {act:?}\n終了: {status:?}\n標準エラー: {line}{rest}");
        }
    }

    /// 終わった操作の返事。強制終了されて、返事を書き終えていなければ `None`
    fn reply(mut child: Child, act: &Act) -> Option<Value> {
        let status = child.wait().unwrap();
        let mut told = String::new();
        child
            .stdout
            .take()
            .unwrap()
            .read_to_string(&mut told)
            .unwrap();
        let mut rest = String::new();
        let errors = child
            .stderr
            .take()
            .map(|mut own| own.read_to_string(&mut rest));
        let whole = format!(
            "{act:?}\n終了: {status}\n標準出力: {told}\n標準エラーの残り: {rest} {errors:?}"
        );
        let own: Option<Value> = serde_json::from_str(&told).ok();
        if let (Some(own), Some(code)) = (&own, status.code())
            && (code != 1 || own["ok"] == false)
        {
            shape::check(act.op, own, code, &whole);
            assert_eq!(own["op"], act.id, "{whole}");
        }
        assert!(own.is_some() || act.fate != Fate::Whole, "{whole}");
        own
    }

    /// 全部を同時に動かし、終わらなかったものと `busy` を、同じ操作IDで送り直す。`mix` なら、途中で
    /// 強制終了するものと、待たずに断られるものを、混ぜる
    fn race(&mut self, mut all: Vec<Act>, mix: bool) -> Vec<Told> {
        self.dice.shuffle(&mut all);
        let held = self.place.db().exists() && self.dice.below(2) == 0;
        if mix {
            let killed = self.dice.below(all.len());
            let after = Duration::from_millis(self.dice.next() % 160);
            all[killed].fate = Fate::Killed(after);
            if held {
                let quick = self.dice.below(all.len());
                all[quick].fate = Fate::Busy;
            }
        }
        let lock = held.then(|| {
            let own = File::open(self.place.db().with_file_name("lock")).unwrap();
            own.lock().unwrap();
            own
        });
        let mut running: Vec<Child> = all.iter().map(|own| self.start(own)).collect();
        if held {
            for (child, act) in running.iter_mut().zip(&all) {
                Self::announced(child, act);
                if act.fate == Fate::Busy {
                    child.wait().unwrap();
                }
            }
        }
        drop(lock);
        let told: Vec<Option<Value>> = std::thread::scope(|scope| {
            let each = running.into_iter().zip(&all).map(|(mut child, act)| {
                scope.spawn(move || {
                    if let Fate::Killed(after) = act.fate {
                        std::thread::sleep(after);
                        let _ = child.kill();
                    }
                    Self::reply(child, act)
                })
            });
            let each: Vec<_> = each.collect();
            each.into_iter().map(|own| own.join().unwrap()).collect()
        });
        let all = all.into_iter().zip(told);
        all.map(|(act, told)| self.settle(act, told)).collect()
    }

    /// 最後の答えにする
    fn settle(&mut self, act: Act, told: Option<Value>) -> Told {
        let refused = |own: &Value, code: &str| own["error"]["code"] == code;
        if act.fate == Fate::Busy {
            let own = told.as_ref().unwrap();
            assert!(refused(own, "busy"), "{act:?}: {own}");
        }
        let done = told.filter(|own| !refused(own, "busy"));
        let reply = done.unwrap_or_else(|| {
            let again = Act {
                fate: Fate::Whole,
                ..act.clone()
            };
            let own = Self::reply(self.start(&again), &again).unwrap();
            assert!(!refused(&own, "busy"), "{act:?}: {own}");
            own
        });
        Told { act, reply }
    }

    /// 答えと、残ったものを照らし、いつも成り立つ決まりを確かめる
    fn check(&self, told: &[Told], kept: &Kept) {
        let conn = self.conn();
        for own in told {
            self.check_kept(&conn, own);
        }
        let mut found = broken(&conn);
        found.extend(kept.lost(&conn));
        assert!(found.is_empty(), "{}: {found:#?}\n{told:#?}", self.about());
    }

    /// 成功なら、操作の記録と文章が残り、断りなら、どちらも残らない
    fn check_kept(&self, conn: &Connection, own: &Told) {
        // 終わったかを確かめられなくても、活動を終えた人には、最初の返事を返さない
        let unsure = own.act.fate != Fate::Whole && own.code() == "not_permitted";
        if unsure && self.is_retired(conn, &own.act) {
            return;
        }
        let (request, words) = kept_in(conn, &own.act);
        let expected = own.ok();
        assert_eq!(request, expected, "{}: 操作の記録 {own:#?}", self.about());
        if own.act.mark.is_some() {
            assert_eq!(words, expected, "{}: 文章 {own:#?}", self.about());
        }
    }

    /// 操作した人が、もう活動を終えているか
    fn is_retired(&self, conn: &Connection, act: &Act) -> bool {
        let at = act.args.iter().position(|own| own == "--as");
        let sql = "SELECT state = 'retired' FROM actors WHERE id = ?1";
        at.is_some_and(|at| {
            let by = id(&act.args[at + 1]);
            conn.query_row(sql, [by], |row| row.get(0)).unwrap()
        })
    }

    /// 送り直しても、同じ答えになる（WMH-10）
    fn check_again(&mut self, told: &[Told]) {
        let conn = self.conn();
        let told = told.iter().filter(|own| own.ok());
        let told = told.filter(|own| !self.is_retired(&conn, &own.act));
        let done: Vec<&Told> = told.collect();
        if done.is_empty() {
            return;
        }
        let own = done[self.dice.below(done.len())];
        let act = Act {
            fate: Fate::Whole,
            ..own.act.clone()
        };
        let again = Self::reply(self.start(&act), &act).unwrap();
        assert_eq!(
            again["data"],
            own.reply["data"],
            "{}: {own:#?}",
            self.about()
        );
    }

    fn about(&self) -> String {
        format!("種 {}", self.seed)
    }

    /// 同時に動かし、答えと残ったものを照らす
    fn round(&mut self, all: Vec<Act>) -> Vec<Told> {
        let kept = Kept::new(&self.conn());
        let told = self.race(all, true);
        self.check(&told, &kept);
        self.check_again(&told);
        told
    }

    /// 操作の順の番号。残っていなければ `None`
    fn seq(&self, own: &Told) -> Option<i64> {
        let sql = "SELECT max(seq) FROM acts WHERE op_id = ?1";
        let conn = self.conn();
        conn.query_row(sql, [&own.act.id], |row| row.get(0))
            .unwrap()
    }
}

/// 操作の記録と、見分ける語が、そのDBにあるか
fn kept_in(conn: &Connection, act: &Act) -> (bool, bool) {
    let has = |sql: &str, own: &str| conn.query_row(sql, [own], |row| row.get(0)).unwrap();
    let request = has(
        "SELECT EXISTS (SELECT 1 FROM requests WHERE op_id = ?1)",
        &act.id,
    );
    let words = act.mark.as_ref().is_some_and(|own| {
        has(
            "SELECT EXISTS (SELECT 1 FROM texts WHERE instr(body, ?1))",
            own,
        )
    });
    (request, words)
}

fn passed<'a>(told: &'a [Told], op: &str) -> Vec<&'a Told> {
    let own = told.iter().filter(|own| own.act.op == op && own.ok());
    own.collect()
}

fn files(folder: &Path) -> Vec<PathBuf> {
    let all = fs::read_dir(folder).unwrap().map(|own| own.unwrap().path());
    all.flat_map(|own| match own.is_dir() {
        true => files(&own),
        false => vec![own],
    })
    .collect()
}

// ---- 場面 ----

/// 場面。一つの領域で、`rounds` 回、それぞれ約 `at_once` 個を同時に動かす
type Scene = fn(seed: u64, rounds: u64, at_once: usize);

const SCENES: [(&str, Scene); 12] = [
    ("受入と、定義の変更", accept_or_redefine),
    ("同じTaskの引き受け", take_the_same_task),
    ("逆向きの結び付き", tie_in_a_circle),
    ("同じ操作IDの再送", send_the_same_operation),
    ("まとめての確定と、問いの編集", conclude_or_edit),
    ("公開範囲と、それを元にした登録", close_or_derive),
    ("担当の変更と、実行の開始", reassign_or_start),
    ("最後の管理者", drop_every_admin),
    ("消去と、同じ文章の編集", redact_or_edit),
    ("控えの作成と、変更", back_up_or_change),
    ("控えから戻す操作と、変更", restore_or_change),
    ("領域を作る", init_together),
];

/// ふだん流す分
fn usual(name: &str) {
    let _turn = GATE.enter();
    let (no, (_, scene)) = SCENES
        .iter()
        .enumerate()
        .find(|(_, own)| own.0 == name)
        .unwrap();
    let seed = setting("WMH_TOGETHER_SEED", 1) * 100 + no as u64;
    let at_once = setting("WMH_TOGETHER_AT_ONCE", 6);
    scene(
        seed,
        setting("WMH_TOGETHER_ROUNDS", 2),
        usize::try_from(at_once).unwrap().max(4),
    );
}

/// 長く流す分。種を変えて、どの場面も繰り返す
#[test]
#[ignore = "長い。同時の操作の作りを変える前後に、別に流す"]
fn every_scene_for_long() {
    let (rounds, seed) = (
        setting("WMH_TOGETHER_ROUNDS", 40),
        setting("WMH_TOGETHER_SEED", 1),
    );
    let at_once = usize::try_from(setting("WMH_TOGETHER_AT_ONCE", 8)).unwrap();
    std::thread::scope(|scope| {
        for (no, (name, scene)) in SCENES.iter().enumerate() {
            scope.spawn(move || {
                let _turn = GATE.enter();
                let started = std::time::Instant::now();
                scene(seed * 1000 + no as u64, rounds, at_once.max(4));
                println!("{name}: {rounds}回、{}秒", started.elapsed().as_secs());
            });
        }
    });
}

macro_rules! usual {
    ($($test:ident: $name:literal,)*) => {$(
        #[test]
        fn $test() {
            usual($name);
        }
    )*};
}

usual! {
    wmh_1_11_accepting_while_the_definition_changes: "受入と、定義の変更",
    wmh_18_only_one_takes_a_task: "同じTaskの引き受け",
    wmh_5_opposite_ties_never_make_a_circle: "逆向きの結び付き",
    wmh_10_the_same_operation_is_applied_once: "同じ操作IDの再送",
    wmh_12_14_questions_are_concluded_together_or_not: "まとめての確定と、問いの編集",
    wmh_26_32_nothing_made_meanwhile_is_looser: "公開範囲と、それを元にした登録",
    wmh_2_8_19_only_the_assignee_starts_a_run: "担当の変更と、実行の開始",
    wmh_24_one_admin_always_stays: "最後の管理者",
    wmh_27_an_edit_meanwhile_is_erased_or_comes_after: "消去と、同じ文章の編集",
    wmh_12_a_backup_holds_whole_operations: "控えの作成と、変更",
    wmh_36_37_changes_are_before_or_after_a_restore: "控えから戻す操作と、変更",
    wmh_12_24_one_init_makes_the_space: "領域を作る",
}

/// 人が起こし、`to` が担当の、依頼できるTask
fn ready_task(field: &Field, to: Option<&str>) -> String {
    let task = json!({"title": "同時に触る作業", "purpose": "確かめる", "conditions": ["崩れない"],
                      "assignee": to, "ready": true});
    field.make(&field.person, "task add", &[], task)
}

fn accept_or_redefine(seed: u64, rounds: u64, at_once: usize) {
    let mut field = Field::new(seed, 2);
    let [worker, lead] = [0, 1].map(|at| field.agents[at].clone());
    let person = field.person.clone();
    for _ in 0..rounds {
        let task = ready_task(&field, Some(&worker));
        let accepts = json!({"right": "accept", "to": lead});
        field.done(&person, "grant give", &[&task], Some(accepts));
        field.done(&worker, "task take", &[&task], None);
        let report = json!({"result": "succeeded", "summary": "できた", "body": "本文"});
        let own = field.done(&worker, "run report", &[&task], Some(report));
        let items = own["data"]["items"].as_array().unwrap().iter();
        let mut items = items.map(|own| plain(&own["ref"]));
        let report = items.find(|own| own.starts_with("wmh:report/")).unwrap();
        let rev = field.rev(&task);
        let mut all = Vec::new();
        for no in 0..at_once {
            let expect = [task.as_str(), "--expect", &rev];
            all.push(match no % 4 {
                0 => field.marked(
                    &lead,
                    "task accept",
                    &expect,
                    |own| json!({"report": report, "note": own}),
                ),
                1 => field.marked(
                    &person,
                    "task edit",
                    &[&task],
                    |own| json!({"conditions": [own], "reason": "条件を変える"}),
                ),
                2 => field.marked(
                    &person,
                    "task accept",
                    &expect,
                    |own| json!({"report": report, "note": own, "meets_current": true}),
                ),
                _ => field.marked(&lead, "task return", &expect, |own| json!({"reason": own})),
            });
        }
        let told = field.round(all);
        let judged = [passed(&told, "task accept"), passed(&told, "task return")].concat();
        assert!(judged.len() <= 1, "WMH-11：{judged:#?}");
        // 受け入れた後は、定義を変えられない。変えた後は、前の番号で受け入れられない
        let accepted = passed(&told, "task accept");
        for edit in passed(&told, "task edit") {
            assert!(accepted.is_empty(), "WMH-1、11：{edit:#?} {accepted:#?}");
        }
        assert!(
            told.iter().any(Told::ok),
            "どれか一つは、必ず通る：{told:#?}"
        );
    }
}

fn take_the_same_task(seed: u64, rounds: u64, at_once: usize) {
    let mut field = Field::new(seed, at_once);
    for _ in 0..rounds {
        let task = ready_task(&field, None);
        let agents = field.agents.clone();
        let all = agents
            .iter()
            .map(|own| field.act(own, "task take", &[&task], Value::Null));
        let all = all.collect();
        let told = field.round(all);
        let taken = passed(&told, "task take");
        assert_eq!(taken.len(), 1, "{told:#?}");
        let sql = "SELECT assignee FROM tasks WHERE id = ?1";
        let own: String = field
            .conn()
            .query_row(sql, [id(&task)], |row| row.get(0))
            .unwrap();
        let by = taken[0].act.args.iter().position(|own| own == "--as");
        assert_eq!(own, id(&taken[0].act.args[by.unwrap() + 1]));
    }
}

/// 一つずつなら通り、全部がそろうと輪になる結び付き。Task、Project、目標、文書で行う
fn tie_in_a_circle(seed: u64, rounds: u64, at_once: usize) {
    let mut field = Field::new(seed, 0);
    let person = field.person.clone();
    let count = at_once.clamp(3, 5);
    // どの種類も、一度は行う
    for round in 0..rounds.max(4) {
        let kinds = ["task", "project", "goal", "doc"];
        let kind = kinds[usize::try_from(field.seed + round).unwrap() % kinds.len()];
        let made: Vec<String> = (0..count)
            .map(|_| match kind {
                "task" => field.make(&person, "task add", &[], json!({"title": "輪"})),
                "project" => field.make(&person, "project add", &[], json!({"title": "輪"})),
                "goal" => field.make(
                    &person,
                    "goal add",
                    &[],
                    json!({"title": "輪", "criteria": [{"text": "そろう"}]}),
                ),
                _ => field.make(
                    &person,
                    "doc add",
                    &[],
                    json!({"title": "輪", "body": "本文"}),
                ),
            })
            .collect();
        let mut all = Vec::new();
        for (at, own) in made.iter().enumerate() {
            let next = made[(at + 1) % count].clone();
            all.push(match kind {
                // 待つ向きは、依存では自分から相手へ、親子では親から子へ
                "task" if at % 2 == 0 => field.act(
                    &person,
                    "task depend",
                    &[own],
                    json!({"on": next, "kind": "done"}),
                ),
                "task" => field.act(&person, "task edit", &[&next], json!({"parent": own})),
                "project" => field.act(&person, "project edit", &[own], json!({"parent": next})),
                "goal" => {
                    let shown = field.done(&person, "show", &[own], None);
                    let criterion = shown["data"]["items"][0]["detail"]["criteria"][0]["id"]
                        .as_str()
                        .unwrap();
                    let input = json!({"criterion": criterion, "child": next});
                    field.act(&person, "goal require", &[own], input)
                }
                _ => field.act(
                    &person,
                    "doc revise",
                    &[own, "--expect", "1"],
                    json!({"replaced_by": next}),
                ),
            });
        }
        let told = field.round(all);
        let refused: Vec<&Told> = told.iter().filter(|own| !own.ok()).collect();
        assert!(!refused.is_empty(), "WMH-5：全部が通った {told:#?}");
        // 子が増えて番号の動いた対象は、文書にはない。どれも、番号を渡さないか、自分だけを変える
        assert_eq!(refused.len(), 1, "{refused:#?}");
        assert_eq!(refused[0].reply["error"]["rule"], "WMH-5", "{refused:#?}");
    }
}

/// 全部が同じ操作ID。半分の回では、内容の違うものを一つ混ぜる
fn send_the_same_operation(seed: u64, rounds: u64, at_once: usize) {
    let mut field = Field::new(seed, 0);
    let person = field.person.clone();
    for round in 0..rounds {
        let first = field.marked(&person, "task add", &[], |own| json!({"title": own}));
        let mut all = vec![first.clone(); at_once];
        if round % 2 == 1 {
            let other = field.marked(&person, "task add", &[], |own| json!({"title": own}));
            all[0] = Act {
                id: first.id.clone(),
                ..other
            };
        }
        let kept = Kept::new(&field.conn());
        let told = field.race(all, true);
        let done: Vec<&Told> = told.iter().filter(|own| own.ok()).collect();
        let marks: BTreeSet<_> = done.iter().map(|own| own.act.mark.clone()).collect();
        assert_eq!(marks.len(), 1, "WMH-10：{told:#?}");
        let made: BTreeSet<String> = done.iter().map(|own| own.made()).collect();
        assert_eq!(made.len(), 1, "WMH-10：{told:#?}");
        for own in &told {
            let same = marks.contains(&own.act.mark);
            assert_eq!(
                own.code(),
                if same { "ok" } else { "op_mismatch" },
                "{told:#?}"
            );
            // 操作IDの記録は、通ったもののものなので、文章だけを照らす
            assert_eq!(kept_in(&field.conn(), &own.act).1, same);
        }
        let sql = "SELECT count(*) FROM texts WHERE instr(body, ?1)";
        let mark = marks.first().unwrap().clone().unwrap();
        let count: i64 = field
            .conn()
            .query_row(sql, [mark], |row| row.get(0))
            .unwrap();
        assert_eq!(count, 1, "WMH-10");
        let found = [broken(&field.conn()), kept.lost(&field.conn())].concat();
        assert!(found.is_empty(), "{found:#?}");
    }
}

fn conclude_or_edit(seed: u64, rounds: u64, at_once: usize) {
    let mut field = Field::new(seed, 1);
    let (person, lead) = (field.person.clone(), field.agents[0].clone());
    for _ in 0..rounds {
        let ask = |no: usize| {
            json!({"kind": "decide", "title": format!("問い{no}"), "text": "どちらにするか",
                   "to": person, "options": [{"label": "一"}, {"label": "二"}]})
        };
        let input = json!({"group_title": "組", "questions": [ask(1), ask(2), ask(3)]});
        let own = field.done(&lead, "question ask", &[], Some(input));
        let items = own["data"]["items"].as_array().unwrap().iter();
        let asked: Vec<String> = items.map(|own| plain(&own["ref"])).collect();
        assert_eq!(asked.len(), 3);
        let mut all = Vec::new();
        for no in 0..at_once {
            all.push(match no % 3 {
                0 => field.marked(&person, "question conclude", &[], |own| {
                    let each = asked
                        .iter()
                        .map(|on| json!({"question": on, "expect": 1, "text": own}));
                    json!({"items": each.collect::<Vec<_>>()})
                }),
                1 => {
                    let on = asked[no / 3 % 3].clone();
                    field.marked(
                        &lead,
                        "question edit",
                        &[&on],
                        |own| json!({"text": format!("尋ね直し{own}")}),
                    )
                }
                _ => {
                    let on = asked[(no / 3 + 1) % 3].clone();
                    let args = [on.as_str(), "--expect", "1"];
                    field.marked(
                        &person,
                        "question conclude",
                        &args,
                        |own| json!({"choice": 1, "scope": own}),
                    )
                }
            });
        }
        let told = field.round(all);
        for own in told
            .iter()
            .filter(|own| own.act.op == "question conclude" && own.ok())
        {
            let many = own.reply["data"]["items"].as_array().unwrap().len();
            let sql = "SELECT count(*) FROM conclusions WHERE op_id = ?1";
            let saved: i64 = field
                .conn()
                .query_row(sql, [&own.act.id], |row| row.get(0))
                .unwrap();
            let whole = if own.act.args.iter().any(|own| own == "--expect") {
                1
            } else {
                3
            };
            assert_eq!(
                (many, saved),
                (whole, i64::try_from(whole).unwrap()),
                "WMH-12：{own:#?}"
            );
        }
    }
}

/// codex に送れなくする操作と、その文書を元にした登録と、さらにそれを元にした登録
fn close_or_derive(seed: u64, rounds: u64, at_once: usize) {
    let mut field = Field::new(seed, 1);
    let (person, lead) = (field.person.clone(), field.agents[0].clone());
    for _ in 0..rounds {
        let add = |title: &str, from: Vec<&str>| {
            let body = json!({"title": title, "body": "本文", "derived_from": from});
            field.make(&person, "doc add", &[], body)
        };
        let source = add("元", vec![]);
        let middle = add("間", vec![&source]);
        let mut all = Vec::new();
        for no in 0..at_once {
            let from = [&source, &middle][no % 2].clone();
            all.push(match no % 4 {
                0 => {
                    let shut = json!({"ai": no_codex(), "reason": "送らない"});
                    field.act(&person, "visibility", &[&source], shut)
                }
                1 => field.marked(
                    &lead,
                    "doc add",
                    &[],
                    |own| json!({"title": "写し", "body": own, "derived_from": [from]}),
                ),
                2 => field.marked(
                    &lead,
                    "task add",
                    &[],
                    |own| json!({"title": "写し", "purpose": own, "derived_from": [from]}),
                ),
                _ => field.marked(
                    &lead,
                    "goal add",
                    &[],
                    |own| json!({"title": "写し", "outcome": own, "derived_from": [from]}),
                ),
            });
        }
        let told = field.round(all);
        assert!(told.iter().all(Told::ok), "{told:#?}");
        // どれも、終わりには送れない。判定（`broken`）とは別に、返す所でも確かめる
        let codex = field.place.with(&[("WMH_FOR", "ai:codex")]);
        for own in told.iter().filter(|own| own.act.op != "visibility") {
            let made = own.made();
            let shown = codex.ok("resolve", &[&made], None);
            assert_eq!(
                shown["data"]["items"][0],
                json!({"ref": made, "status": "withheld"})
            );
        }
    }
}

fn reassign_or_start(seed: u64, rounds: u64, at_once: usize) {
    let mut field = Field::new(seed, 2);
    let [worker, other] = [0, 1].map(|at| field.agents[at].clone());
    let person = field.person.clone();
    for _ in 0..rounds {
        let task = ready_task(&field, Some(&worker));
        field.done(&worker, "task take", &[&task], None);
        let mut all = Vec::new();
        for no in 0..at_once {
            all.push(match no % 4 {
                0 => field.act(&worker, "run start", &[&task], Value::Null),
                1 => field.act(
                    &person,
                    "task edit",
                    &[&task],
                    json!({"assignee": other, "reason": "替わる"}),
                ),
                2 => field.act(&other, "run start", &[&task], Value::Null),
                _ => field.act(&worker, "task edit", &[&task], json!({"assignee": null})),
            });
        }
        let told = field.round(all);
        // 担当だった人が始めたことと、動いている実行が一つまでなのは、判定が見る
        for own in passed(&told, "run start") {
            let refused = told
                .iter()
                .filter(|own| own.act.op == "run start" && !own.ok());
            for other in refused {
                let codes = ["not_permitted", "blocked"];
                assert!(codes.contains(&other.code()), "{own:#?} {other:#?}");
            }
        }
        field.done(
            &person,
            "task cancel",
            &[&task],
            Some(json!({"reason": "終わり", "end_runs": true})),
        );
    }
}

/// 管理者の全員が、同時に自分か隣の人を外す
fn drop_every_admin(seed: u64, rounds: u64, at_once: usize) {
    let mut field = Field::new(seed, 0);
    let mut admins = vec![field.person.clone()];
    let mut spare = Vec::new();
    for no in 1..at_once.min(6) {
        let name = json!({"name": format!("人{no}"), "kind": "person"});
        spare.push(field.make(&admins[0].clone(), "actor add", &[], name));
    }
    for _ in 0..rounds {
        for own in spare.drain(..) {
            let args = [own.as_str(), "--admin", "yes"];
            field.done(&admins[0].clone(), "actor edit", &args, None);
            admins.push(own);
        }
        let mut all = Vec::new();
        for at in 0..admins.len() {
            let by = admins[at].clone();
            let on = admins[(at + field.dice.below(2)) % admins.len()].clone();
            let drop = match field.dice.below(2) {
                0 => json!({"admin": false}),
                _ => json!({"state": "retired"}),
            };
            all.push(field.act(&by, "actor edit", &[&on], drop));
        }
        field.round(all);
        let conn = field.conn();
        let sql = "SELECT 'wmh:actor/' || id FROM actors WHERE admin = 1 AND state = 'active'";
        let mut left = conn.prepare(sql).unwrap();
        let left: Vec<String> = left
            .query_map([], |row| row.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        assert!(!left.is_empty(), "WMH-24");
        for own in admins.drain(..).filter(|own| !left.contains(own)) {
            field.done(
                &left[0],
                "actor edit",
                &[&own],
                Some(json!({"state": "active", "admin": false})),
            );
            spare.push(own);
        }
        admins = left;
    }
}

/// 消す文字列を書いた文章の編集が、消去の前なら消え、後なら、その編集の分だけが残る
fn redact_or_edit(seed: u64, rounds: u64, at_once: usize) {
    const SECRET: &str = "Zq7-hX2kPv9_Lm4RtW8sYc3";
    let mut field = Field::new(seed, 1);
    let (person, lead) = (field.person.clone(), field.agents[0].clone());
    for round in 0..rounds {
        // 回ごとに違う文字列を消す
        let secret = format!("{SECRET}r{round}");
        let body = format!("書き始め\n{secret}\n終わり");
        let doc = field.make(
            &lead,
            "doc add",
            &[],
            json!({"title": "控え書き", "body": body}),
        );
        let mut all = Vec::new();
        for no in 0..at_once {
            let own = match no % 3 {
                0 if no < 6 => {
                    let args = ["--match", "-", "--reason", "誤って書いた"];
                    let own = field.act(&person, "redact", &args, Value::Null);
                    Act {
                        input: Some(secret.clone()),
                        ..own
                    }
                }
                1 => {
                    let args = [doc.as_str(), "--expect", "1"];
                    field.marked(
                        &lead,
                        "doc revise",
                        &args,
                        |own| json!({"body": format!("{body}{own}")}),
                    )
                }
                _ => field.marked(
                    &lead,
                    "task add",
                    &[],
                    |own| json!({"title": "写し", "purpose": format!("{own} {secret}")}),
                ),
            };
            all.push(own);
        }
        let kept = {
            // 消した文章のほかは、変わらない
            let conn = field.conn();
            Kept::new(&conn)
        };
        let told = field.race(all, true);
        let conn = field.conn();
        for own in told.iter().filter(|own| own.act.op != "redact") {
            field.check_kept(&conn, own);
        }
        let mut found = broken(&conn);
        found.extend(
            kept.lost(&conn)
                .into_iter()
                .filter(|own| !own.contains(&secret)),
        );
        assert!(found.is_empty(), "{}: {found:#?}", field.about());

        let mut last = 0;
        for own in told.iter().filter(|own| own.act.op == "redact") {
            let seq = field.seq(own);
            if own.ok() {
                // 消すものがなかった操作は、記録に残らない
                assert_eq!(own.reply["data"]["erased"], seq.is_some(), "{own:#?}");
            } else {
                // 消した後に強制終了し、その後に同じ文字列が書かれたので、送り直しを断った（8章）
                assert_eq!(own.code(), "op_mismatch", "{own:#?}");
                assert!(own.act.fate != Fate::Whole && seq.is_some(), "{own:#?}");
            }
            last = last.max(seq.unwrap_or(0));
        }
        assert!(last > 0, "{told:#?}");
        let sql = "SELECT op_id FROM texts WHERE instr(body, ?1)";
        let left: BTreeSet<String> = {
            let mut left = conn.prepare(sql).unwrap();
            let left = left.query_map([&secret], |row| row.get(0)).unwrap();
            left.map(Result::unwrap).collect()
        };
        let after = told
            .iter()
            .filter(|own| own.ok() && own.act.op != "redact")
            .filter(|own| field.seq(own).unwrap() > last);
        let after: BTreeSet<String> = after.map(|own| own.act.id.clone()).collect();
        assert_eq!(left, after, "WMH-27：{told:#?}");
        drop(conn);
        // もう一度消せば、控えのファイルを含めて、どこにも残らない
        if !left.is_empty() {
            let args = [
                "redact", "--match", "-", "--reason", "残り", "--as", &person, "--json",
            ];
            let own = field
                .place
                .with(&HUMAN)
                .reply("redact", &args, Some(&secret));
            assert_eq!(own["ok"], true, "{own}");
        }
        for file in files(&field.place.root()) {
            let bytes = fs::read(&file).unwrap();
            let held = bytes
                .windows(secret.len())
                .any(|own| own == secret.as_bytes());
            assert!(!held, "WMH-27：{}", file.display());
        }
    }
}

/// `place` の控えを開く
fn backup(field: &Field, place: &str) -> Connection {
    let file = field.place.db().with_file_name("").join(place);
    let only = rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY;
    Connection::open_with_flags(file, only).unwrap()
}

/// 控えの場所の一覧
fn backups(field: &Field) -> BTreeSet<String> {
    let own = field.done(&field.person, "backup list", &[], None);
    let own = own["data"]["backups"].as_array().unwrap().iter();
    own.map(|own| own["place"].as_str().unwrap().into())
        .collect()
}

fn back_up_or_change(seed: u64, rounds: u64, at_once: usize) {
    let mut field = Field::new(seed, 1);
    let (person, lead) = (field.person.clone(), field.agents[0].clone());
    for _ in 0..rounds {
        let mut all = Vec::new();
        for no in 0..at_once {
            all.push(match no % 3 {
                0 => field.act(&person, "backup create", &[], Value::Null),
                _ => field.marked(
                    &lead,
                    "task add",
                    &[],
                    |own| json!({"title": own, "purpose": own}),
                ),
            });
        }
        let told = field.round(all);
        assert!(told.iter().all(Told::ok), "{told:#?}");
        for own in passed(&told, "backup create") {
            let own = &own.reply["data"]["backup"];
            let args = [own["id"].as_str().unwrap()];
            let whole = field.done(&person, "backup verify", &args, None);
            assert_eq!(whole["data"]["good"], true, "{whole}");
            let conn = backup(&field, own["place"].as_str().unwrap());
            let found = broken(&conn);
            assert!(found.is_empty(), "{found:#?}");
            // 控えに入るのは、ある所までの操作の、全部
            let read = |conn: &Connection, sql: &str| -> Vec<String> {
                let mut all = conn.prepare(sql).unwrap();
                let all = all.query_map([], |row| row.get(0)).unwrap();
                all.map(Result::unwrap).collect()
            };
            let held = read(&conn, "SELECT op_id FROM acts ORDER BY seq");
            let now = read(&field.conn(), "SELECT op_id FROM acts ORDER BY seq");
            assert_eq!(held, now[..held.len()], "WMH-12");
            for own in told.iter().filter(|own| own.act.op == "task add") {
                let inside = held.contains(&own.act.id);
                assert_eq!(kept_in(&conn, &own.act), (inside, inside), "WMH-12");
            }
        }
    }
}

/// 変更は、戻す前にあったか、戻した後にあるかの、どちらか。戻す前なら、戻す前の控えに残る
fn restore_or_change(seed: u64, rounds: u64, at_once: usize) {
    let mut field = Field::new(seed, 1);
    let (person, lead) = (field.person.clone(), field.agents[0].clone());
    for _ in 0..rounds {
        let add = json!({"title": "戻す文書", "body": "初め"});
        let doc = field.make(&person, "doc add", &[], add);
        let made = field.done(&person, "backup create", &[], None);
        let old = made["data"]["backup"]["id"].as_str().unwrap().to_owned();
        let revise = json!({"body": "控えの後の本文"});
        field.done(
            &person,
            "doc revise",
            &[&doc, "--expect", "1"],
            Some(revise),
        );
        let shut = json!({"ai": no_codex(), "reason": "控えの後に送らなくした"});
        field.done(&person, "visibility", &[&doc], Some(shut));
        let before = backups(&field);
        let mut all = Vec::new();
        for no in 0..at_once {
            all.push(match no % 5 {
                0 => field.act(&person, "backup restore", &["--backup", &old], Value::Null),
                1 => field.marked(
                    &person,
                    "doc revise",
                    &[&doc, "--expect", "3"],
                    |own| json!({"body": own}),
                ),
                _ => field.marked(&lead, "task add", &[], |own| json!({"title": own})),
            });
        }
        let told = field.race(all, true);
        let conn = field.conn();
        let mut found = broken(&conn);
        let restored = passed(&told, "backup restore");
        assert!(!restored.is_empty(), "{told:#?}");
        // 戻す前の内容の控え。止まった操作が作った分もあるので、返事でなく、この回に増えたものを開く
        let saved: Vec<Connection> = backups(&field)
            .difference(&before)
            .map(|own| backup(&field, own))
            .collect();
        for own in &restored {
            let place = own.reply["data"]["previous_place"].as_str().unwrap();
            let before = backup(&field, place);
            found.extend(broken(&before));
            found.extend(went_back(&before, &conn));
        }
        assert!(found.is_empty(), "{}: {found:#?}\n{told:#?}", field.about());
        for own in told.iter().filter(|own| own.act.op != "backup restore") {
            let now = kept_in(&conn, &own.act);
            assert_eq!(now.0, now.1, "WMH-12：{own:#?}");
            let before = saved
                .iter()
                .any(|conn| kept_in(conn, &own.act) != (false, false));
            match own.ok() {
                true => assert!(now.0 || before, "なくなった：{own:#?}"),
                // 送り直して断られたものは、強制終了の前に通り、戻す前の控えにあることがある
                false => assert!(!now.0, "残っている：{own:#?}"),
            }
            if !own.ok() && own.act.fate == Fate::Whole {
                assert!(!before, "残っている：{own:#?}");
            }
        }
        // 控えの後に送れなくした値は、戻しても効いている（WMH-37）
        let codex = field.place.with(&[("WMH_FOR", "ai:codex")]);
        let shown = codex.ok("resolve", &[&doc], None);
        assert_eq!(shown["data"]["items"][0]["status"], "withheld");
    }
}

/// 同じ場所か、別々の場所に、同時に作る。領域は一つだけできる
fn init_together(seed: u64, rounds: u64, at_once: usize) {
    for round in 0..rounds {
        let mut field = Field::empty(seed + round * 1000);
        let apart = round % 2 == 1;
        let roots: Vec<String> = (0..at_once)
            .map(|no| field.place.path(&format!("root{no}")))
            .collect();
        let mut all = Vec::new();
        for root in &roots {
            let args: &[&str] = if apart { &["--data", root] } else { &[] };
            let own = field.marked("", "init", args, |own| json!({"admin_name": own}));
            all.push(own);
        }
        let told = field.race(all, true);
        let done = passed(&told, "init");
        assert_eq!(done.len(), 1, "WMH-24：{told:#?}");
        let root = PathBuf::from(done[0].reply["data"]["data_root"].as_str().unwrap());
        let mut made: Vec<PathBuf> = roots.iter().map(PathBuf::from).collect();
        made.push(field.place.root());
        let db = |root: &Path| root.join("main/underworld/wmh.sqlite3");
        let made: Vec<_> = made.iter().filter(|own| db(own).exists()).collect();
        assert_eq!(made, [&root], "{told:#?}");
        let conn = Connection::open(db(&root)).unwrap();
        for own in &told {
            let same = own.ok();
            assert_eq!(kept_in(&conn, &own.act), (same, same), "{told:#?}");
            assert!(["ok", "blocked"].contains(&own.code()), "{own:#?}");
        }
        assert_eq!(broken(&conn), Vec::<String>::new());
        let actors: i64 = conn
            .query_row("SELECT count(*) FROM actors", [], |row| row.get(0))
            .unwrap();
        assert_eq!(actors, 1);
    }
}

// ---- 判定そのものの確かめ ----

/// 例の世界では、どの決まりも成り立つ。行を直に書き換えて一つずつ破ると、その番号で見つかる
#[test]
fn the_checks_find_what_breaks_each_rule() {
    let place = Place::new();
    World::full(&place);
    let whole = Connection::open(place.db()).unwrap();
    assert_eq!(broken(&whole), Vec::<String>::new());
    let triggers = "SELECT group_concat('DROP TRIGGER ' || name, ';') FROM sqlite_schema
                    WHERE type = 'trigger'";
    let triggers: String = whole.query_row(triggers, [], |row| row.get(0)).unwrap();
    let kept = Kept::new(&whole);
    drop(whole);
    let cases = [
        (
            "WMH-1：",
            "UPDATE acceptances SET ended_op = (SELECT max(op_id) FROM acts) WHERE ended_op IS NULL",
        ),
        (
            "WMH-1：",
            "UPDATE tasks SET in_review = NULL WHERE state = 'in_review'",
        ),
        (
            "WMH-2",
            "UPDATE tasks SET state = 'ready' WHERE id IN (SELECT task FROM runs WHERE state = 'running')",
        ),
        (
            "WMH-3",
            "UPDATE tasks SET state = 'done' WHERE state = 'in_progress'",
        ),
        (
            "WMH-4",
            "UPDATE tasks SET parent = (SELECT id FROM tasks WHERE state = 'done') WHERE state = 'draft'",
        ),
        (
            "WMH-5",
            "UPDATE projects SET parent = id",
        ),
        (
            "WMH-6",
            "UPDATE goals SET state = 'achieved' WHERE state = 'active'",
        ),
        (
            "WMH-6：達成した時",
            "INSERT INTO achievements(id, goal, version, op_id) SELECT g.id, g.id, g.version,
             (SELECT op_id FROM acts ORDER BY seq DESC LIMIT 1) FROM goals g WHERE g.state = 'active'",
        ),
        (
            "WMH-8、9",
            "UPDATE tasks SET owner = (SELECT id FROM actors WHERE kind = 'automation' LIMIT 1);
             DELETE FROM grants",
        ),
        (
            "WMH-8：",
            "UPDATE runs SET executor = (SELECT id FROM actors WHERE kind = 'automation' LIMIT 1)",
        ),
        (
            "WMH-10",
            "DELETE FROM requests WHERE op_id = (SELECT max(op_id) FROM acts)",
        ),
        (
            "WMH-13",
            "UPDATE documents SET version = 1 WHERE version = 2",
        ),
        (
            "WMH-14",
            "UPDATE questions SET state = 'resolved' WHERE state = 'open'",
        ),
        (
            "WMH-15：始めた時に、先の",
            "INSERT INTO task_dependencies(task, on_task, op_id) SELECT r.task, t.id,
             (SELECT op_id FROM acts ORDER BY seq LIMIT 1) FROM runs r JOIN tasks t
             ON t.state = 'draft' AND t.id <> r.task LIMIT 1;
             UPDATE events SET op_id = (SELECT op_id FROM acts ORDER BY seq LIMIT 1)
             WHERE to_value = 'state:draft'",
        ),
        (
            "WMH-15：始めた時に、「始めない」",
            "INSERT INTO task_waits(id, task, blocks, op_id) SELECT id, task, 1,
             (SELECT op_id FROM acts ORDER BY seq LIMIT 1) FROM runs",
        ),
        (
            "WMH-16",
            "INSERT OR IGNORE INTO task_dependencies(task, on_task, op_id) SELECT t.id, c.id,
             (SELECT op_id FROM acts ORDER BY seq DESC LIMIT 1)
             FROM tasks c JOIN tasks t ON t.id <> c.id WHERE c.state = 'cancelled'",
        ),
        (
            "WMH-18：履歴が途切れている",
            "DELETE FROM events WHERE from_value = 'state:draft'",
        ),
        (
            "WMH-18：今の状態",
            "UPDATE documents SET state = 'rejected' WHERE state = 'current'",
        ),
        (
            "WMH-18：task",
            "UPDATE events SET to_value = 'state:in_review' WHERE obj_kind = 'task'
             AND from_value = 'state:draft'",
        ),
        (
            "WMH-19",
            "DROP INDEX one_running; UPDATE runs SET state = 'running',
             task = (SELECT id FROM tasks WHERE state = 'in_progress' LIMIT 1)",
        ),
        (
            "WMH-20",
            "UPDATE tasks SET parent = (SELECT id FROM tasks WHERE state = 'cancelled' LIMIT 1)
             WHERE state = 'draft'",
        ),
        (
            "WMH-21",
            "UPDATE questions SET to_actor = (SELECT id FROM actors WHERE kind = 'automation' LIMIT 1)",
        ),
        (
            "WMH-22",
            "UPDATE reports SET executor = (SELECT at.decided_by FROM acceptances a JOIN acts at
             ON at.op_id = a.op_id WHERE a.report = reports.id) WHERE state = 'accepted';
             UPDATE actors SET kind = 'agent', admin = 0; DELETE FROM own_result_permits",
        ),
        (
            "WMH-23",
            "UPDATE actors SET kind = 'automation'",
        ),
        ("WMH-24：活動中", "UPDATE actors SET admin = 0"),
        (
            "WMH-24：人でない",
            "UPDATE actors SET admin = 1 WHERE kind = 'agent'",
        ),
        ("WMH-25", "DELETE FROM proxy_reviews"),
        (
            "WMH-26、32",
            "UPDATE documents SET ai = '{\"all\":\"deny\",\"except\":{}}';
             UPDATE goals SET ai = '{\"all\":\"deny\",\"except\":{}}';
             UPDATE reports SET ai = '{\"all\":\"deny\",\"except\":{}}';
             UPDATE tasks SET ai = '{\"all\":\"allow\",\"except\":{}}';
             INSERT INTO refs(id, from_kind, from_id, role, target, op_id) SELECT id, 'task', id,
             'derived_from', 'wmh:doc/' || (SELECT id FROM documents LIMIT 1), made_op FROM tasks",
        ),
        (
            "WMH-31：外部キー",
            "UPDATE tasks SET title = 'なし'",
        ),
    ];
    for (number, sql) in cases {
        let copy = place.dir.join("copy.sqlite3");
        for end in ["", "-wal", "-shm"] {
            let _ = fs::remove_file(place.dir.join(format!("copy.sqlite3{end}")));
        }
        fs::copy(place.db(), &copy).unwrap();
        let conn = Connection::open(&copy).unwrap();
        let off = "PRAGMA foreign_keys = OFF; PRAGMA ignore_check_constraints = ON;";
        conn.execute_batch(&format!("{off}{triggers};{sql}"))
            .unwrap_or_else(|own| panic!("{number} {own}"));
        let found = broken(&conn);
        assert!(
            found.iter().any(|own| own.starts_with(number)),
            "{number} が見つからない: {found:#?}"
        );
    }

    let conn = Connection::open(place.dir.join("copy.sqlite3")).unwrap();
    conn.execute_batch(
        "PRAGMA foreign_keys = OFF; UPDATE texts SET body = '別の文' WHERE rowid = 1",
    )
    .unwrap();
    assert!(!kept.lost(&conn).is_empty(), "WMH-13");
    // 控えから戻した前後
    let whole = Connection::open(place.db()).unwrap();
    assert_eq!(went_back(&whole, &whole), Vec::<String>::new());
    let shut = "PRAGMA foreign_keys = OFF; PRAGMA ignore_check_constraints = ON;
                UPDATE tasks SET rev = rev + 1;
                UPDATE documents SET ai = '{\"all\":\"deny\",\"except\":{}}', state = 'rejected'";
    conn.execute_batch(shut).unwrap();
    let found = went_back(&conn, &whole).join("\n");
    for wanted in ["WMH-37", "番号が戻った tasks", "中身が違う documents"] {
        assert!(found.contains(wanted), "{wanted}: {found}");
    }
}
