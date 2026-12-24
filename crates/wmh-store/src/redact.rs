//! 本文を消す（docs/detail.md 8章。WMH-27）。
//!
//! DBの文章を書き換えて確定した後、控えの中、DBの空き領域、WALを片付ける。片付けが済むまで、DBに印
//! （`erasing`）を残し、途中で止まっても、次の操作が続きを行う。

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::ops::Range;
use std::path::Path;
use std::time::{Duration, Instant};

use rusqlite::{Connection, OpenFlags, Transaction, TransactionBehavior};
use serde_json::{Value, json};
use wmh_rules::change::EventKind;
use wmh_rules::ids::{ActorId, OpId, Time, Ulid, Ver};
use wmh_rules::refs::{Kind, Obj};
use wmh_rules::reject::{Reason, Reject, Stop};
use wmh_rules::{Request, Special, View, authorize};

use crate::apply::version_of;
use crate::backup::{Met, new_id};
use crate::codec::{broken, named, number, ulid};
use crate::lock::Lock;
use crate::notes::{self, Effect, FOLDER};
use crate::request::{Key, Record};
use crate::store::{connect, exists};
use crate::{ChangeError, DbView, Input, Store, StoreError, Trouble};

/// 消した所に置く文字
pub const ERASED: &str = "［消去］";

/// 消したい文字列。どこにも残さない
pub struct Words(String);

impl Words {
    /// 渡された文字列の、終わりの改行を取る。改行の書き方は問わない。何も残らないか、消した跡の文字の中に
    /// あるものは、消せないので `None`
    pub fn new(given: &str) -> Option<Self> {
        let own = given.trim_start_matches('\u{feff}');
        let own = flat(own.trim_end_matches(['\n', '\r'])).0;
        (!own.is_empty() && !ERASED.contains(&own)).then_some(Self(own))
    }

    /// ほかの所にも当たりやすい、短いもの。3文字までか、数字だけの8桁未満
    pub fn is_short(&self) -> bool {
        let long = self.0.chars().count();
        long <= 3 || (long < 8 && self.0.bytes().all(|own| own.is_ascii_digit()))
    }

    pub fn is_in(&self, text: &str) -> bool {
        !self.places(text).is_empty()
    }

    fn places(&self, text: &str) -> Vec<Range<usize>> {
        let long = self.0.len();
        if !self.0.contains('\n') {
            let all = text.match_indices(&self.0);
            return all.map(|(at, _)| at..at + long).collect();
        }
        let (own, at) = flat(text);
        let all = own.match_indices(&self.0);
        all.map(|(from, _)| at[from]..at[from + long]).collect()
    }

    /// 消した後の文と、当たった数
    fn erase(&self, text: &str) -> (String, u64) {
        let mut own = text.to_owned();
        let count = self.places(text).len() as u64;
        // 消した跡がつながって、また同じ文字列になることがある。数が減らなければ、全体を消す
        for _ in 0..8 {
            let places = self.places(&own);
            if places.is_empty() {
                return (own, count);
            }
            for place in places.into_iter().rev() {
                own.replace_range(place, ERASED);
            }
        }
        (ERASED.into(), count)
    }

    #[cfg(test)]
    pub(crate) fn erased(&self, text: &str) -> String {
        self.erase(text).0
    }

    /// ファイルの中での書き方
    fn written(&self) -> Vec<String> {
        let mut all = vec![self.0.clone()];
        if self.0.contains('\n') {
            all.push(self.0.replace('\n', "\r\n"));
        }
        all
    }
}

/// 改行を `\n` にそろえた文と、その1バイトごとの、元の位置。終わりの位置も入れる
fn flat(text: &str) -> (String, Vec<usize>) {
    let (mut own, mut at) = (String::with_capacity(text.len()), Vec::new());
    let mut all = text.char_indices().peekable();
    while let Some((from, c)) = all.next() {
        let c = match c {
            '\r' => {
                all.next_if(|(_, next)| *next == '\n');
                '\n'
            }
            c => c,
        };
        at.extend((0..c.len_utf8()).map(|no| from + no));
        own.push(c);
    }
    at.push(text.len());
    (own, at)
}

/// 何を消すか
pub enum What<'a> {
    /// 同じ文字列のすべて。短いものは、一覧で見た件数も要る
    Words {
        words: &'a Words,
        count: Option<u64>,
    },
    /// 報告か、文書か成果物のその版の、本文の全体
    Target(Obj, Option<Ver>),
}

/// 見つけた所
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Place {
    pub obj: Obj,
    pub version: Option<Ver>,
    /// 項目の名前
    pub field: String,
    pub count: u64,
}

/// WMHから消えない所の種類
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutsideKind {
    BackupCopy,
    Broken,
}

impl OutsideKind {
    pub fn name(self) -> &'static str {
        match self {
            Self::BackupCopy => "backup_copy",
            Self::Broken => "broken",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outside {
    pub kind: OutsideKind,
    pub place: String,
    pub at: Time,
}

/// 消した結果
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Redacted {
    pub found: Vec<Place>,
    pub erased: bool,
    /// まだ残っている所がある。次の操作でやり直す
    pub pending: bool,
    /// 書き換えた控えの数
    pub backups: u64,
    pub outside: Vec<Outside>,
    /// 文章でない所（プロバイダの名前、控えを書いた場所）に、同じ文字列がある。消せない
    pub elsewhere: bool,
    /// 消したことを、控えの後の記録に書けなかった。次の操作で足す
    pub unnoted: bool,
    /// 控えの場所で起きたこと。残さないので、再送では空
    pub troubles: Vec<Trouble>,
}

/// 消す文章の1件
struct Hit {
    text: String,
    of: Obj,
    field: String,
    op: String,
    author: ActorId,
    versions: Vec<Option<Ver>>,
    count: u64,
    /// 消した後の本文と、何回目の消去になるか
    body: String,
    erasures: i64,
    /// 今のDBにあるか。なければ、控えの中だけにある
    live: bool,
}

/// `texts` の1行
struct Row {
    text: String,
    of: Obj,
    field: String,
    body: String,
    erasures: i64,
    op: String,
    author: ActorId,
}

fn rows(conn: &Connection) -> Result<Vec<Row>, StoreError> {
    let sql = "SELECT id, of_kind, of_id, field, body, erasures, op_id, by_actor
               FROM texts JOIN acts USING (op_id) ORDER BY id";
    DbView(conn).all(sql, [], |row| {
        Ok(Row {
            text: row.get("id")?,
            of: Obj {
                kind: named(row, "of_kind", Kind::from_name)?,
                id: ulid(row, "of_id")?,
            },
            field: row.get("field")?,
            body: row.get("body")?,
            erasures: row.get("erasures")?,
            op: row.get("op_id")?,
            author: ActorId(ulid(row, "by_actor")?),
        })
    })
}

/// 文章の全体を消した後の本文。参照の全体を書いたものは、種類（`url:` など）を残さないと、参照として
/// 読めなくなる
pub(crate) fn whole(conn: &Connection, text: &str) -> Result<String, StoreError> {
    let sql = "SELECT body FROM texts JOIN refs ON whole_text = texts.id WHERE texts.id = ?1";
    let own = DbView(conn).all(sql, [text], |row| Ok(row.get::<_, String>("body")?))?;
    Ok(match own.first() {
        Some(own) => as_reference(own, ERASED.into()),
        None => ERASED.into(),
    })
}

/// `new` が参照の形でなければ、元の種類を付ける
fn as_reference(old: &str, new: String) -> String {
    let kind = |own: &str| {
        let (head, rest) = own.split_once(':')?;
        let named = !head.is_empty() && head.bytes().all(|b| b.is_ascii_lowercase());
        (named && !rest.is_empty()).then(|| head.to_owned())
    };
    match (kind(&new), kind(old)) {
        (Some(_), _) => new,
        (None, Some(head)) => format!("{head}:{ERASED}"),
        (None, None) => format!("unknown:{ERASED}"),
    }
}

/// その文章を使っている版のすべて。版に入らない文章なら、対象の今の版。版ごとに写しを持つ相手が、どの写しを
/// 消すかを知るために要る
pub(crate) fn versions_with(
    conn: &Connection,
    text: &str,
    of: Obj,
) -> Result<Vec<Option<Ver>>, StoreError> {
    let sql = "WITH own AS (SELECT id FROM refs WHERE ?1 IN (path_text, spot_text, whole_text))
         SELECT DISTINCT version FROM (
         SELECT version FROM goal_versions WHERE ?1 IN (outcome, scope, out_of_scope)
         UNION ALL SELECT version FROM goal_version_criteria
             JOIN criteria ON criteria.id = criterion AND criteria.revision = goal_version_criteria.revision
             WHERE text = ?1
         UNION ALL SELECT version FROM goal_version_criteria
             JOIN assessments USING (goal, criterion, revision)
             WHERE note = ?1 OR id IN (SELECT assessment FROM assessment_evidence WHERE ref IN own)
         UNION ALL SELECT version FROM achievements WHERE ?1 IN (note, end_reason)
         UNION ALL SELECT version FROM task_versions
             WHERE ?1 IN (purpose, scope, out_of_scope, integrate_into)
         UNION ALL SELECT version FROM acceptance_conditions WHERE text = ?1
         UNION ALL SELECT version FROM task_inputs WHERE ref IN own
         UNION ALL SELECT version FROM question_versions WHERE ?1 IN (text, recommended_reason)
         UNION ALL SELECT version FROM question_options WHERE ?1 IN (label, text)
         UNION ALL SELECT version FROM question_targets WHERE ref IN own
         UNION ALL SELECT version FROM answers WHERE text = ?1
             OR id IN (SELECT answer FROM answer_evidence WHERE ref IN own)
         UNION ALL SELECT version FROM conclusions WHERE ?1 IN (text, scope)
             OR id IN (SELECT conclusion FROM conclusion_evidence WHERE ref IN own)
         UNION ALL SELECT version FROM document_versions WHERE ?1 IN (body, note)
         UNION ALL SELECT version FROM artifact_versions WHERE ?1 IN (place, digest)
         UNION ALL SELECT version FROM artifact_made_from WHERE ref IN own
         UNION ALL SELECT version FROM integrations WHERE into_text = ?1 OR integrated IN own
         UNION ALL SELECT version FROM events WHERE reason = ?1 AND obj_id = ?2)
         WHERE version > 0 ORDER BY version";
    let own = (text, of.id.to_string());
    let found = DbView(conn).all(sql, own, |row| Ok(row.get::<_, u64>("version")?))?;
    if found.is_empty() {
        return Ok(vec![version_of(DbView(conn).object(of)?.as_ref()).now]);
    }
    Ok(found.into_iter().map(Ver::new).collect())
}

/// 版ごと、項目ごとに合わせる
fn places(hits: &[Hit]) -> Vec<Place> {
    let mut all = BTreeMap::new();
    for own in hits {
        for version in &own.versions {
            let order = Kind::ALL.iter().position(|kind| *kind == own.of.kind);
            let key = (order, own.of.id, *version, own.field.clone(), own.of);
            *all.entry(key).or_insert(0) += own.count;
        }
    }
    let all = all.into_iter();
    all.map(|((.., version, field, obj), count)| Place {
        obj,
        version,
        field,
        count,
    })
    .collect()
}

/// 今の内容と控えを調べた結果
struct Looked {
    hits: Vec<Hit>,
    /// 書き換える控えの数
    backups: u64,
}

/// 片付けた結果
struct Cleaned {
    backups: u64,
    pending: bool,
}

impl Store {
    /// 消す所の一覧だけを見る。何も変えない
    pub fn look_to_redact(&self, request: &Request, what: &What) -> Result<Redacted, ChangeError> {
        self.read(|view| {
            let looked = self.look(view, what)?;
            judge(view, request, &looked.hits)?;
            let mut pending = is_erasing(view.0)?;
            let mut elsewhere = false;
            if let What::Words { words, .. } = what {
                // 一覧にないのに、WALや空き領域に残っていれば、「ない」とは答えない
                pending |= looked.hits.is_empty() && self.remains(&self.db, words)?;
                elsewhere = self.is_elsewhere(view.0, words)?;
            }
            Ok(Redacted {
                found: places(&looked.hits),
                erased: false,
                pending,
                backups: 0,
                outside: Vec::new(),
                elsewhere,
                unnoted: false,
                troubles: Vec::new(),
            })
        })
    }

    /// 本文を消す。人が本人として行う。
    ///
    /// 同じ操作の再送では、まだ残っている片付けを進めてから、最初の返事を返す。違う文字列を渡されたと分かれば
    /// 断る。消すものがなければ、WALと空き領域まで確かめてから、何もなかったと返し、何も残さない
    pub fn redact(
        &self,
        request: &Request,
        input: &Input,
        what: &What,
        reason: Option<&str>,
    ) -> Result<Redacted, ChangeError> {
        if !exists(&self.folder)? {
            return Err(StoreError::Missing.into());
        }
        let (deadline, met) = (self.deadline(), Met::default());
        let _lock = Lock::acquire(&self.folder.join("lock"), deadline)?;
        let mut conn = self.open_to_write(deadline)?;
        self.remove_leftovers()?;
        let words = match what {
            What::Words { words, .. } => Some(*words),
            What::Target(..) => None,
        };
        let mut rest = false;
        if is_erasing(&conn)? {
            rest = self
                .clean_up(&mut conn, words, request.at, deadline)?
                .pending;
            wait_until(&conn, deadline)?;
        }

        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(StoreError::from)?;
        let view = DbView(&tx);
        let key = Key::of(&view, request, input);
        if let Some(record) = Record::find(&tx, request.op)? {
            let own = serde_json::from_str(record.reply(&key?)?).ok();
            let own = own.and_then(|own: Value| read_reply(&own["erased"]));
            let mut own = own.ok_or_else(broken)?;
            // 消した文字列は残していないので、違うものを渡されても、照合値では分からない
            let left = self.look(&view, what)?.hits;
            if words.is_some() && left.iter().any(|own| own.live || !rest) {
                return Err(ChangeError::OpMismatch);
            }
            own.pending = rest;
            own.outside = self.outside(self.time_of(&tx, request.op)?);
            return Ok(own);
        }
        let looked = self.look(&view, what)?;
        let by = judge(&view, request, &looked.hits)?;
        let key = key?;
        let elsewhere = match words {
            Some(words) => self.is_elsewhere(&tx, words)?,
            None => false,
        };
        let found = places(&looked.hits);
        if looked.hits.is_empty() {
            drop(tx);
            let mut pending = rest;
            if let Some(words) = words {
                // 前に書き換えた文字も、WALには残っていることがある
                pending |= !truncate(&conn)? || self.remains(&self.db, words)?;
                if pending {
                    pending = self
                        .clean_up(&mut conn, Some(words), request.at, deadline)?
                        .pending;
                }
            }
            return Ok(Redacted {
                found,
                erased: false,
                pending,
                backups: 0,
                outside: self.outside(None),
                elsewhere,
                unnoted: false,
                troubles: Vec::new(),
            });
        }
        let count: u64 = found.iter().map(|own| own.count).sum();
        if let What::Words { words, count: seen } = what
            && *seen != Some(count)
            && (words.is_short() || seen.is_some())
        {
            return Err(ChangeError::Unconfirmed { count });
        }

        // 消したことは、確定する前に記録する。後にすると、止まるのとDBが壊れるのが重なったときに、元に戻る
        let effect = Effect {
            gone: looked
                .hits
                .iter()
                .map(|own| (own.text.clone(), own.erasures))
                .collect(),
            ..Effect::default()
        };
        let unnoted = notes::note(&tx, &self.folder, request.at, &effect, &met)?;
        #[cfg(test)]
        crate::stop::at("redact:noted");
        let mut done = Redacted {
            found,
            erased: true,
            pending: true,
            backups: looked.backups,
            outside: Vec::new(),
            elsewhere,
            unnoted,
            troubles: Vec::new(),
        };
        write(&tx, request, by, &key, &looked.hits, reason, &done)?;
        #[cfg(test)]
        crate::stop::at("redact:written");
        tx.commit().map_err(StoreError::from)?;
        #[cfg(test)]
        crate::stop::at("redact:committed");

        // もう確定したので、片付けの失敗は、消せなかったことにしない。印が残り、次の操作が続ける
        match self.clean_up(&mut conn, words, request.at, deadline) {
            Ok(own) => (done.backups, done.pending) = (own.backups, own.pending),
            Err(_) => done.backups = 0,
        }
        done.outside = self.outside(None);
        done.troubles = met.all();
        Ok(done)
    }

    /// 前の消去の片付けが残っていれば、続きを行う。できなくても、今の操作は止めない
    pub(crate) fn finish_erasing(
        &self,
        conn: &mut Connection,
        at: Time,
        deadline: Instant,
    ) -> Result<(), StoreError> {
        if is_erasing(conn)? {
            // ほかの接続が読んでいても、待たない
            let _ = self.clean_up(conn, None, at, Instant::now());
            wait_until(conn, deadline)?;
        }
        Ok(())
    }

    fn time_of(&self, conn: &Connection, op: OpId) -> Result<Option<Time>, StoreError> {
        let sql = "SELECT at FROM acts WHERE op_id = ?1";
        let own = DbView(conn).all(sql, [op.0.to_string()], |row| Ok(row.get::<_, i64>("at")?))?;
        let own = own.first().map(|own| u64::try_from(*own));
        Ok(own.transpose().map_err(|_| broken())?.map(Time))
    }

    /// 今のDBと、控えの中を探す
    fn look(&self, view: &DbView, what: &What) -> Result<Looked, ChangeError> {
        let now = rows(view.0)?;
        let mut hits = Vec::new();
        let chosen = match what {
            What::Words { .. } => BTreeSet::new(),
            What::Target(obj, version) => texts_of(view, *obj, *version)?,
        };
        for own in &now {
            let (body, count) = match what {
                What::Words { words, .. } => match words.erase(&own.body) {
                    (_, 0) => continue,
                    (body, count) => (repaired(view.0, own, body)?, count),
                },
                What::Target(..) => {
                    let body = whole(view.0, &own.text)?;
                    if !chosen.contains(&own.text) || own.body == body {
                        continue;
                    }
                    (body, 1)
                }
            };
            hits.push(hit(view.0, own, body, own.erasures + 1, count, true)?);
        }
        let known: BTreeMap<&str, &Row> = now.iter().map(|own| (&*own.text, own)).collect();
        let gone = self.gone();
        let mut backups = 0;
        for name in self.backup_names()? {
            // 読めない控えは、消せない所として示す
            let Ok(conn) = self.open_backup(&name) else {
                continue;
            };
            let Ok(all) = rows(&conn) else { continue };
            let mut any = false;
            for own in all {
                if let Some(hit) = hits.iter_mut().find(|hit| hit.text == own.text) {
                    any |= own.erasures < hit.erasures;
                    if !hit.live {
                        hit.erasures = hit.erasures.max(own.erasures + 1);
                    }
                    continue;
                }
                let What::Words { words, .. } = what else {
                    continue;
                };
                let (body, count) = words.erase(&own.body);
                if count == 0 {
                    continue;
                }
                any = true;
                // 今のDBでは、もう消してあるもの。控えだけを直す
                let (body, erasures) = match known.get(&*own.text) {
                    Some(now) if now.erasures > own.erasures => (now.body.clone(), now.erasures),
                    _ => {
                        let gone = gone.get(&own.text).copied().unwrap_or(0);
                        (repaired(&conn, &own, body)?, own.erasures.max(gone) + 1)
                    }
                };
                hits.push(hit(&conn, &own, body, erasures, count, false)?);
            }
            backups += u64::from(any);
        }
        Ok(Looked { hits, backups })
    }

    fn open_backup(&self, name: &str) -> Result<Connection, StoreError> {
        let conn = crate::backup::open(&self.folder.join(FOLDER).join(name))?;
        crate::backup::describe(&conn, String::new())?;
        Ok(conn)
    }

    /// 控えの後の記録にある、文章ごとの、消した回数
    fn gone(&self) -> BTreeMap<String, i64> {
        let mut all = BTreeMap::new();
        for own in notes::read(&self.folder).unwrap_or_default().bodies() {
            let text = own["text"].as_str().filter(|_| own["kind"] == "gone");
            if let Some((text, erasures)) = text.zip(own["erasures"].as_i64()) {
                let last = all.entry(text.to_owned()).or_insert(erasures);
                *last = erasures.max(*last);
            }
        }
        all
    }

    /// 控えの中、DBの空き領域、WALに残ったものを消す。消し切ったら、印を外す。
    ///
    /// 今のDBにある文章は、今の内容に合わせる。ないものは、`words` があればその所だけを、なければ、記録にある
    /// 分の全体を消す
    fn clean_up(
        &self,
        conn: &mut Connection,
        words: Option<&Words>,
        at: Time,
        deadline: Instant,
    ) -> Result<Cleaned, StoreError> {
        self.remove_leftovers()?;
        let now: BTreeMap<String, Row> = rows(conn)?
            .into_iter()
            .map(|own| (own.text.clone(), own))
            .collect();
        let gone = self.gone();
        let (mut backups, mut pending) = (0, false);
        for name in self.backup_names()? {
            match self.clean_backup(&name, &now, &gone, words, at, deadline) {
                Ok(changed) => backups += u64::from(changed),
                Err(_) => pending = true,
            }
        }
        // 書き換えた後のページの隙間に、前の写しが残ることがあるので、詰め直す
        conn.pragma_update(None, "temp_store", "memory")?;
        pending |= conn.execute_batch("VACUUM").is_err();
        #[cfg(test)]
        crate::stop::at("redact:packed");
        wait_until(conn, deadline)?;
        pending |= !truncate(conn)?;
        #[cfg(test)]
        crate::stop::at("redact:truncated");
        if let Some(words) = words {
            pending |= self.remains(&self.db, words)?;
        }
        if !pending {
            conn.execute("DELETE FROM erasing", [])?;
            // 秘密は入らないので、残ってもよい
            conn.busy_timeout(Duration::ZERO)?;
            let _ = truncate(conn);
        }
        Ok(Cleaned { backups, pending })
    }

    /// 途中で落ちた操作の、作りかけのファイルを消す。どれも、本文の写しを持つ
    fn remove_leftovers(&self) -> Result<(), StoreError> {
        self.remove_unfinished_copies();
        self.remove_unfinished_backups()?;
        self.remove_unfinished()
    }

    /// 控えの写しの中で書き換え、開けることを確かめて入れ替える。直す所がなければ偽
    fn clean_backup(
        &self,
        name: &str,
        now: &BTreeMap<String, Row>,
        gone: &BTreeMap<String, i64>,
        words: Option<&Words>,
        at: Time,
        deadline: Instant,
    ) -> Result<bool, StoreError> {
        let Ok(conn) = self.open_backup(name) else {
            return Ok(false);
        };
        let mut new = Vec::new();
        for own in rows(&conn)? {
            let noted = gone.get(&own.text).copied().unwrap_or(0);
            let erased = words.map(|words| words.erase(&own.body));
            let (body, erasures) = match (now.get(&own.text), erased) {
                (Some(now), _) if now.erasures > own.erasures => (now.body.clone(), now.erasures),
                (_, Some((body, count))) if count > 0 => {
                    (repaired(&conn, &own, body)?, noted.max(own.erasures + 1))
                }
                (None, _) if noted > own.erasures => (whole(&conn, &own.text)?, noted),
                _ => continue,
            };
            new.push((own.text, body, erasures, own.op));
        }
        let path = self.folder.join(FOLDER).join(name);
        let stale = match words {
            Some(words) => self.remains(&path, words)?,
            None => false,
        };
        if new.is_empty() && !stale {
            return Ok(false);
        }
        drop(conn);
        self.rewrite_backup(name, at, deadline, |conn| {
            for (text, body, erasures, op) in &new {
                erase(conn, text, body, *erasures, op)?;
            }
            Ok(())
        })?;
        Ok(true)
    }

    /// 文章でない所に、同じ文字列があるか。人の決めた文字を持つのは、プロバイダの名前と、控えを写した場所だけ
    fn is_elsewhere(&self, conn: &Connection, words: &Words) -> Result<bool, StoreError> {
        let noted = notes::read(&self.folder).unwrap_or_default().bodies();
        let mut names: BTreeSet<String> = noted
            .iter()
            .filter(|own| own["kind"] == "copy")
            .filter_map(|own| own["place"].as_str().map(Into::into))
            .collect();
        for (table, column) in columns(conn)? {
            if !["ai", "from_value", "to_value"].contains(&&*column) {
                continue;
            }
            let sql = format!("SELECT DISTINCT {column} AS own FROM {table} WHERE own LIKE '%{{%'");
            let all = DbView(conn).all(&sql, [], |row| Ok(row.get::<_, String>("own")?))?;
            for own in all {
                let own = own
                    .find('{')
                    .and_then(|at| serde_json::from_str(&own[at..]).ok());
                providers(&own.unwrap_or_default(), &mut names);
            }
        }
        Ok(names.iter().any(|own| words.is_in(own)))
    }

    /// DBのファイルかWALに、どの行にもない形で残っているか。項目の名前のような、いつもある文字は、残りではない
    fn remains(&self, path: &Path, words: &Words) -> Result<bool, StoreError> {
        let mut any = false;
        for end in ["", "-wal"] {
            let mut own = path.as_os_str().to_owned();
            own.push(end);
            let bytes = match fs::read(&own) {
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                bytes => bytes?,
            };
            let all = words.written();
            let has = |part: &str| all.iter().any(|own| part.contains(own));
            any |= bytes.utf8_chunks().any(|own| has(own.valid()));
        }
        if !any {
            return Ok(false);
        }
        let conn = connect(path, OpenFlags::SQLITE_OPEN_READ_ONLY, Instant::now())?;
        let sql = "SELECT coalesce(group_concat(sql, ' '), '') FROM sqlite_schema";
        let schema: String = conn.query_row(sql, [], |row| row.get(0))?;
        if words.is_in(&schema) {
            return Ok(false);
        }
        for (table, name) in columns(&conn)? {
            if is_in_column(&conn, &table, &name, words)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// WMHから消えない所。`until` があれば、その時までのもの
    fn outside(&self, until: Option<Time>) -> Vec<Outside> {
        let lines = notes::read(&self.folder).unwrap_or_default().bodies();
        let folder = self.folder.join(FOLDER);
        let mut all = Vec::new();
        for own in &lines {
            let Some(at) = own["at"].as_u64().map(Time) else {
                continue;
            };
            let (kind, place) = match (own["kind"].as_str(), &own["place"], &own["folder"]) {
                (Some("copy"), Value::String(place), _) => (OutsideKind::BackupCopy, place.clone()),
                (Some("broken"), _, Value::String(name)) if folder.join(name).is_dir() => {
                    (OutsideKind::Broken, format!("{FOLDER}/{name}"))
                }
                // 読めないので、書き換えられない控え
                (Some("backup"), ..) => match own["file"].as_str() {
                    Some(name)
                        if folder.join(name).is_file() && self.open_backup(name).is_err() =>
                    {
                        (OutsideKind::Broken, format!("{FOLDER}/{name}"))
                    }
                    _ => continue,
                },
                _ => continue,
            };
            let own = Outside { kind, place, at };
            if until.is_none_or(|until| at <= until) && !all.contains(&own) {
                all.push(own);
            }
        }
        all
    }
}

/// 消してよい人か。消すものがなくても、人が本人として行っているかは確かめ、`None` を返す
fn judge(view: &DbView, request: &Request, hits: &[Hit]) -> Result<Option<ActorId>, ChangeError> {
    let authors: BTreeSet<ActorId> = hits.iter().map(|own| own.author).collect();
    let authors = Vec::from_iter(authors);
    let special = Special::Redact { authors: &authors };
    match authorize(view, &request.given, request.decided_by, special) {
        Err(Stop::Reject(own)) if own.reason == Reason::NothingToErase => Ok(None),
        own => Ok(Some(own?.id)),
    }
}

/// 消した後の本文を、参照として読める形にする
fn repaired(conn: &Connection, own: &Row, body: String) -> Result<String, StoreError> {
    let sql = "SELECT EXISTS (SELECT 1 FROM refs WHERE whole_text = ?1)";
    match own.field == "reference" && conn.query_row(sql, [&own.text], |row| row.get(0))? {
        true => Ok(as_reference(&own.body, body)),
        false => Ok(body),
    }
}

fn hit(
    conn: &Connection,
    own: &Row,
    body: String,
    erasures: i64,
    count: u64,
    live: bool,
) -> Result<Hit, StoreError> {
    Ok(Hit {
        text: own.text.clone(),
        of: own.of,
        field: own.field.clone(),
        op: own.op.clone(),
        author: own.author,
        versions: versions_with(conn, &own.text, own.of)?,
        count,
        body,
        erasures,
        live,
    })
}

/// 対象で消すときの、本文の全体。版に入らない題と要点は、文書と成果物では残す
fn texts_of(
    view: &DbView,
    obj: Obj,
    version: Option<Ver>,
) -> Result<BTreeSet<String>, ChangeError> {
    let refused = |reason| {
        ChangeError::Refused(Reject {
            reason,
            refs: Vec::new(),
            criteria: Vec::new(),
        })
    };
    let sql = match (obj.kind, version) {
        (Kind::Report, None) => {
            "SELECT summary AS a, body AS b, checked AS c, unchecked AS d FROM reports
             WHERE id = ?1 AND ?2 IS NULL"
        }
        (Kind::Doc, Some(_)) => {
            "SELECT body AS a, note AS b, NULL AS c, NULL AS d FROM document_versions
             WHERE doc = ?1 AND version = ?2"
        }
        (Kind::Artifact, Some(_)) => {
            "SELECT place AS a, digest AS b, NULL AS c, NULL AS d FROM artifact_versions
             WHERE artifact = ?1 AND version = ?2"
        }
        _ => return Err(refused(Reason::NotFound)),
    };
    let own = (obj.id.to_string(), version.map(Ver::number));
    let found = view.all(sql, own, |row| {
        let read = |name| row.get::<_, Option<String>>(name);
        Ok([read("a")?, read("b")?, read("c")?, read("d")?])
    })?;
    match found.into_iter().next() {
        Some(own) => Ok(own.into_iter().flatten().collect()),
        None => Err(refused(Reason::NotFound)),
    }
}

/// 一つの文章を書き換え、それを書いた操作の、入力の照合値を消す
pub(crate) fn erase(
    conn: &Connection,
    text: &str,
    body: &str,
    erasures: i64,
    op: &str,
) -> Result<(), StoreError> {
    let sql = "UPDATE texts SET body = ?2, erasures = ?3 WHERE id = ?1";
    conn.execute(sql, (text, body, erasures))?;
    let sql = "UPDATE requests SET input = NULL WHERE op_id = ?1 AND input IS NOT NULL";
    conn.execute(sql, [op])?;
    Ok(())
}

/// 消したこと、履歴、理由、返事、片付けの印を、一度に書く
fn write(
    tx: &Transaction,
    request: &Request,
    by: Option<ActorId>,
    key: &Key,
    hits: &[Hit],
    reason: Option<&str>,
    done: &Redacted,
) -> Result<(), StoreError> {
    let op = request.op.0.to_string();
    let by = by.ok_or_else(broken)?.0.to_string();
    tx.execute(
        "INSERT INTO acts(op_id, by_actor, decided_by, channel, at) VALUES (?1, ?2, ?2, ?3, ?4)",
        (&op, by, request.channel.name(), number(request.at.0)?),
    )?;
    let mut told = BTreeSet::new();
    let mut reasons: BTreeMap<Obj, Option<String>> = BTreeMap::new();
    // 今のDBにないものには、履歴を付ける対象がない
    for own in hits.iter().filter(|own| own.live) {
        erase(tx, &own.text, &own.body, own.erasures, &own.op)?;
        // 理由は、対象ごとに置き、その公開範囲に従う
        let written = match reasons.get(&own.of) {
            Some(written) => written.clone(),
            None => {
                let written = reason
                    .map(|reason| write_reason(tx, request, own.of, reason))
                    .transpose()?;
                reasons.insert(own.of, written.clone());
                written
            }
        };
        for version in &own.versions {
            if told.insert((own.of, *version, own.field.clone())) {
                tell(tx, &op, own.of, *version, &own.field, &written)?;
            }
        }
    }
    tx.execute(
        "INSERT INTO requests(op_id, who, input, reply) VALUES (?1, ?2, ?3, ?4)",
        (
            &op,
            key.who,
            key.input,
            json!({"erased": reply(done)}).to_string(),
        ),
    )?;
    begin_erasing(tx)
}

fn write_reason(
    tx: &Transaction,
    request: &Request,
    of: Obj,
    reason: &str,
) -> Result<String, StoreError> {
    let id = new_id(request.at)?.to_string();
    let op = request.op.0.to_string();
    let sql = "INSERT INTO texts(id, of_kind, of_id, field, body, op_id)
               VALUES (?1, ?2, ?3, 'reason', ?4, ?5)";
    tx.execute(sql, (&id, of.kind.name(), of.id.to_string(), reason, op))?;
    Ok(id)
}

/// 消したことを、版ごとに、変化として残す
pub(crate) fn tell(
    tx: &Transaction,
    op: &str,
    obj: Obj,
    version: Option<Ver>,
    field: &str,
    reason: &Option<String>,
) -> Result<(), StoreError> {
    tx.execute(
        "INSERT INTO events(kind, obj_kind, obj_id, version, field, reason, op_id)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        (
            EventKind::Redacted.name(),
            obj.kind.name(),
            obj.id.to_string(),
            version.map(Ver::number),
            field,
            reason,
            op,
        ),
    )?;
    Ok(())
}

pub(crate) fn begin_erasing(tx: &Transaction) -> Result<(), StoreError> {
    tx.execute("INSERT OR IGNORE INTO erasing(one) VALUES (1)", [])?;
    Ok(())
}

fn is_erasing(conn: &Connection) -> Result<bool, StoreError> {
    Ok(conn.prepare("SELECT 1 FROM erasing")?.exists([])?)
}

fn wait_until(conn: &Connection, deadline: Instant) -> Result<(), StoreError> {
    Ok(conn.busy_timeout(deadline.saturating_duration_since(Instant::now()))?)
}

/// WALの中身をDBに移し、空にする。ほかの接続が読んでいて、できなければ偽
fn truncate(conn: &Connection) -> Result<bool, StoreError> {
    let busy = conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| {
        row.get::<_, i64>(0)
    });
    match busy.map_err(StoreError::from) {
        Ok(busy) => Ok(busy == 0),
        Err(StoreError::Busy) => Ok(false),
        Err(other) => Err(other),
    }
}

/// すべての表の、すべての列
fn columns(conn: &Connection) -> Result<Vec<(String, String)>, StoreError> {
    let sql = "SELECT own.name AS name, part.name AS part FROM sqlite_schema own
               JOIN pragma_table_info(own.name) part WHERE own.type = 'table'";
    DbView(conn).all(sql, [], |row| Ok((row.get("name")?, row.get("part")?)))
}

/// 公開範囲の値の中の、プロバイダの名前
fn providers(own: &Value, names: &mut BTreeSet<String>) {
    for (key, own) in own.as_object().into_iter().flatten() {
        match own.as_object() {
            Some(all) if key == "except" => names.extend(all.keys().cloned()),
            _ => providers(own, names),
        }
    }
}

fn is_in_column(
    conn: &Connection,
    table: &str,
    name: &str,
    words: &Words,
) -> Result<bool, StoreError> {
    let sql = format!(
        "SELECT EXISTS (SELECT 1 FROM \"{table}\"
         WHERE instr(CAST(\"{name}\" AS BLOB), CAST(?1 AS BLOB)) > 0)"
    );
    for own in words.written() {
        if conn.query_row(&sql, [own], |row| row.get(0))? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// 操作IDの記録に残す返事。消した文字列も、控えの場所も残さない
fn reply(own: &Redacted) -> Value {
    let found = own.found.iter().map(|own| {
        json!({
            "kind": own.obj.kind.name(), "id": own.obj.id.to_string(),
            "version": own.version.map(Ver::number), "field": own.field, "count": own.count,
        })
    });
    json!({
        "found": found.collect::<Vec<_>>(), "backups": own.backups,
        "elsewhere": own.elsewhere, "unnoted": own.unnoted,
    })
}

fn read_reply(own: &Value) -> Option<Redacted> {
    let found = own["found"].as_array()?.iter().map(|own| {
        Some(Place {
            obj: Obj {
                kind: Kind::from_name(own["kind"].as_str()?)?,
                id: Ulid::parse(own["id"].as_str()?)?,
            },
            version: match &own["version"] {
                Value::Null => None,
                own => Some(Ver::new(own.as_u64()?)?),
            },
            field: own["field"].as_str()?.into(),
            count: own["count"].as_u64()?,
        })
    });
    Some(Redacted {
        found: found.collect::<Option<_>>()?,
        erased: true,
        pending: false,
        backups: own["backups"].as_u64()?,
        outside: Vec::new(),
        elsewhere: own["elsewhere"].as_bool()?,
        unnoted: own["unnoted"].as_bool()?,
        troubles: Vec::new(),
    })
}

/// 本文の全体が消されているか。報告と、文書と成果物のその版だけにある
impl DbView<'_> {
    pub fn is_wholly_erased(&self, of: Obj, version: Option<Ver>) -> Result<bool, StoreError> {
        let sql = match of.kind {
            Kind::Report => {
                "SELECT texts.body AS body FROM reports JOIN texts ON texts.id = reports.body
                 WHERE reports.id = ?1 AND ?2 IS NULL AND erasures > 0"
            }
            Kind::Doc => {
                "SELECT texts.body AS body FROM document_versions own
                 JOIN texts ON texts.id = own.body
                 WHERE doc = ?1 AND own.version = ?2 AND erasures > 0"
            }
            Kind::Artifact => {
                "SELECT texts.body AS body FROM artifact_versions own
                 JOIN texts ON texts.id = own.place
                 WHERE artifact = ?1 AND own.version = ?2 AND erasures > 0"
            }
            _ => return Ok(false),
        };
        let own = (of.id.to_string(), version.map(Ver::number));
        let found = self.all(sql, own, |row| Ok(row.get::<_, String>("body")?))?;
        Ok(found.iter().any(|own| own == ERASED))
    }
}
