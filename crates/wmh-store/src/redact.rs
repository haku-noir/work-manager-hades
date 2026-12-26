//! 本文を消す（docs/detail.md 8章。WMH-27）。
//!
//! DBの文章を書き換えて確定した後、控えの中、DBの空き領域、WALを片付ける。控えの中で直す文章は、確定と同時に
//! 表（`erasing`）に残し、片付けはこの表だけを見る。消したい文字列は、直す文章を決めることにだけ使うので、
//! 途中で止まり、次に別の文字列を消す操作が来ても、混ざらない。

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::ops::Range;
use std::path::Path;
use std::time::{Duration, Instant, UNIX_EPOCH};

use rusqlite::{Connection, OpenFlags, OptionalExtension, Transaction, TransactionBehavior};
use serde_json::{Value, json};
use unicode_normalization::UnicodeNormalization;
use wmh_rules::change::EventKind;
use wmh_rules::ids::{ActorId, OpId, TextId, Time, Ulid, Ver};
use wmh_rules::refs::{Kind, Obj};
use wmh_rules::reject::{Reason, Reject, Stop};
use wmh_rules::{Audience, Reader, Request, Special, View, authorize, caller, text_value};

use crate::apply::version_of;
use crate::backup::{Met, new_id};
use crate::codec::{ai_text, broken, named, number, ulid};
use crate::erasures;
use crate::lock::Lock;
use crate::notes::{self, Effect, FOLDER};
use crate::request::{Key, Record};
use crate::store::{connect, exists};
use crate::{ChangeError, DbView, Input, Store, StoreError, Trouble};

/// 消した所に置く文字
pub const ERASED: &str = "［消去］";

/// 消したい文字列。どこにも残さない
pub struct Words {
    own: String,
    /// 同じ文字の、まとめた形（NFC）と、分けた形（NFD）も含めた、探す文字列
    all: Vec<String>,
}

impl Words {
    /// 渡された文字列の、終わりの改行を取る。改行の書き方は問わない。何も残らないか、消した跡の文字の中に
    /// あるものは、消せないので `None`
    pub fn new(given: &str) -> Option<Self> {
        let own = given.trim_start_matches('\u{feff}');
        let own = flat(own.trim_end_matches(['\n', '\r'])).0;
        if own.is_empty() || ERASED.contains(&own) {
            return None;
        }
        let mut all = vec![own.clone()];
        for other in [own.nfc().collect(), own.nfd().collect::<String>()] {
            if !all.contains(&other) {
                all.push(other);
            }
        }
        Some(Self { own, all })
    }

    /// ほかの所にも当たりやすい、短いもの。3文字までか、数字だけの8桁未満
    pub fn is_short(&self) -> bool {
        let long = self.own.nfc().count();
        long <= 3 || (long < 8 && self.own.bytes().all(|own| own.is_ascii_digit()))
    }

    pub fn is_in(&self, text: &str) -> bool {
        !self.places(text).is_empty()
    }

    /// 当たった所。重なるものは、一つにする
    fn places(&self, text: &str) -> Vec<Range<usize>> {
        let mut found: Vec<Range<usize>> = Vec::new();
        for words in &self.all {
            let long = words.len();
            if words.contains('\n') {
                let (own, at) = flat(text);
                let all = own.match_indices(words);
                found.extend(all.map(|(from, _)| at[from]..at[from + long]));
            } else {
                found.extend(text.match_indices(words).map(|(at, _)| at..at + long));
            }
        }
        found.sort_unstable_by_key(|own| (own.start, own.end));
        let mut all: Vec<Range<usize>> = Vec::new();
        for own in found {
            match all.last_mut() {
                Some(last) if own.start < last.end => last.end = last.end.max(own.end),
                _ => all.push(own),
            }
        }
        all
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
        let mut all = self.all.clone();
        let lines = self.all.iter().filter(|own| own.contains('\n'));
        all.extend(lines.map(|own| own.replace('\n', "\r\n")));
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
    Export,
    Broken,
}

impl OutsideKind {
    pub fn name(self) -> &'static str {
        match self {
            Self::BackupCopy => "backup_copy",
            Self::Export => "export",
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
    /// 送り直しだが、最初の結果が失われている。空の項目は、なかったという意味ではない
    pub lost: bool,
    /// 控えの場所で起きたこと。残さないので、再送では空
    pub troubles: Vec<Trouble>,
}

/// 消す文章の1件
struct Hit {
    row: Row,
    versions: Vec<Option<Ver>>,
    count: u64,
    /// 消した後の本文と、何回目の消去になるか
    body: String,
    erasures: i64,
    /// 今のDBにあるか。なければ、控えの中だけにある
    live: bool,
    /// 消すものが残っている控え
    holders: Vec<String>,
}

impl Hit {
    fn marks(&self) -> Vec<erasures::Mark> {
        let all = self.versions.iter().map(|version| erasures::Mark {
            obj: self.row.of,
            version: *version,
            field: self.row.field.clone(),
        });
        all.collect()
    }
}

/// 控えの中で直す文章。本文がなければ、全体を消す
struct Task {
    text: String,
    erasures: i64,
    body: Option<String>,
}

/// `texts` の1行
#[derive(Clone)]
struct Row {
    text: String,
    of: Obj,
    field: String,
    body: String,
    erasures: i64,
    author: ActorId,
}

fn rows(conn: &Connection) -> Result<Vec<Row>, StoreError> {
    let sql = "SELECT id, of_kind, of_id, field, body, erasures, by_actor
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
        Some(own) => as_reference(own, ERASED.into(), None),
        None => ERASED.into(),
    })
}

/// `new` が参照の形でなければ、元の種類を付ける。種類にも消すものがあれば、残さない
fn as_reference(old: &str, new: String, words: Option<&Words>) -> String {
    let kind = |own: &str| {
        let (head, rest) = own.split_once(':')?;
        let named = !head.is_empty() && head.bytes().all(|b| b.is_ascii_lowercase());
        (named && !rest.is_empty()).then(|| head.to_owned())
    };
    let clean = |own: &String| !words.is_some_and(|words| words.is_in(own));
    if kind(&new).is_some() && clean(&new) {
        return new;
    }
    let heads = kind(old)
        .into_iter()
        .chain(["unknown", "erased", "x"].map(Into::into));
    let mut all = heads.map(|head| format!("{head}:{ERASED}"));
    all.find(clean).unwrap_or_else(|| format!("x:{ERASED}"))
}

/// その文章を使っている版のすべて。版に入らない文章なら、対象の今の版。版ごとに写しを持つ相手が、どの写しを
/// 消すかを知るために要る
pub(crate) fn versions_with(
    conn: &Connection,
    text: &str,
    of: Obj,
    field: &str,
) -> Result<Vec<Option<Ver>>, StoreError> {
    if ["title", "summary"].contains(&field) {
        return versions_during(conn, text, of);
    }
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

/// 題か要点の文章を使っていた間に、今の版だったもののすべて。題と要点は、版の表にはなく、履歴だけから分かる
fn versions_during(conn: &Connection, text: &str, of: Obj) -> Result<Vec<Option<Ver>>, StoreError> {
    struct Told {
        op: String,
        /// 版が変わったときの、前と後
        versions: Option<(Option<Ver>, Option<Ver>)>,
        /// この文章が、ほかの文章に替わった
        dropped: bool,
    }
    let sql = "SELECT op_id, kind, from_value, to_value,
                      kind = 'edited' AND from_text = ?3 AS dropped
               FROM events WHERE obj_kind = ?1 AND obj_id = ?2 ORDER BY seq";
    let number = |own: Option<String>| Ver::new(own?.strip_prefix("version:")?.parse().ok()?);
    let own = (of.kind.name(), of.id.to_string(), text);
    let events = DbView(conn).all(sql, own, |row| {
        let version = row.get::<_, String>("kind")? == "version";
        let ends = (number(row.get("from_value")?), number(row.get("to_value")?));
        Ok(Told {
            op: row.get("op_id")?,
            versions: version.then_some(ends),
            dropped: row.get::<_, Option<bool>>("dropped")? == Some(true),
        })
    })?;
    let sql = "SELECT op_id FROM texts WHERE id = ?1";
    let written: String = conn.query_row(sql, [text], |row| row.get(0))?;
    // 一つの操作の中の順は問わず、操作の終わりの形で見る
    let from = events.iter().position(|own| own.op == written).unwrap_or(0);
    let until = events.iter().find(|own| own.dropped).map(|own| &own.op);
    let until = until.and_then(|op| events.iter().position(|own| own.op == *op));
    let until = until.unwrap_or(events.len());
    let first = events.iter().find_map(|own| own.versions);
    let now = version_of(DbView(conn).object(of)?.as_ref()).now;
    let mut version = first.map_or(now, |(before, _)| before);
    let mut all = BTreeSet::new();
    for (no, own) in events.iter().enumerate().take(until) {
        if let Some((_, next)) = own.versions {
            version = next;
        }
        let last = events.get(no + 1).is_none_or(|next| next.op != own.op);
        if no >= from && last {
            all.extend(version);
        }
    }
    Ok(match all.is_empty() {
        true => vec![version.filter(|_| events.is_empty())],
        false => all.into_iter().map(Some).collect(),
    })
}

/// 版ごと、項目ごとに合わせる
fn places(hits: &[Hit]) -> Vec<Place> {
    let mut all = BTreeMap::new();
    for own in hits {
        for version in &own.versions {
            let of = own.row.of;
            let order = Kind::ALL.iter().position(|kind| *kind == of.kind);
            let key = (order, of.id, *version, own.row.field.clone(), of);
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

/// 片付けた結果
struct Cleaned {
    backups: u64,
    pending: bool,
}

impl Looked {
    /// 見られなかった控えがあれば、断る。そこにだけある文章は、文字列を残さないので、後からは分からない
    fn seen(self) -> Result<Self, ChangeError> {
        match self.unseen {
            Some(name) => Err(ChangeError::BackupInUse(format!("{FOLDER}/{name}"))),
            None => Ok(self),
        }
    }
}

/// 今の内容と控えを調べた結果
#[derive(Default)]
struct Looked {
    hits: Vec<Hit>,
    /// 今の回数より前のままの控えがある文章。前に直せなかったか、後から置かれたもの
    stale: Vec<Task>,
    /// 書き換える控えの数
    backups: u64,
    /// ほかの接続が使っていて、見られなかった控え
    unseen: Option<String>,
    others: Others,
}

/// 文章でない所にある、人の決めた文字
#[derive(Default)]
struct Others {
    /// プロバイダの名前と、控えを写した場所
    names: BTreeSet<String>,
    /// 参照の相手。初めの種類（`git:` など）は、決まった名前
    targets: BTreeSet<String>,
}

impl Others {
    fn hold(&self, words: &Words) -> bool {
        let rest = |own: &str| own.split_once(':').is_some_and(|(_, own)| words.is_in(own));
        self.names.iter().any(|own| words.is_in(own))
            || self
                .targets
                .iter()
                .any(|own| rest(own) || (words.own.contains(':') && words.is_in(own)))
    }

    fn extend(&mut self, other: Self) {
        self.names.extend(other.names);
        self.targets.extend(other.targets);
    }
}

/// 開けなかった控え
enum Unopened {
    /// 使用中か、読み書きの失敗。待てば、開けることがある
    Later,
    Broken,
}

/// 中が壊れているための失敗か。使用中や、読み書きの失敗なら偽
fn is_damage(error: &StoreError) -> bool {
    match error {
        StoreError::Busy => false,
        StoreError::Unavailable(why) if why.starts_with("OS: ") => false,
        StoreError::Unavailable(why) => match why.strip_prefix("SQLite ") {
            // 11は壊れたDB、26はDBではないもの。ほかは、開けないか、読み書きの失敗
            Some(code) => code
                .parse()
                .is_ok_and(|own: i64| [11, 26].contains(&(own & 0xff))),
            None => true,
        },
        _ => true,
    }
}

/// 調べる間の、文章の一番新しい形。今のDBにあればその内容、なければ、最も多く消した控えのもの
struct Latest {
    row: Row,
    live: bool,
    /// 控えと記録も含めた、消した回数の最も大きいもの
    most: i64,
    /// 今の形と違う本文に、消すものが残っている控えの、最も大きい回数と、当たった数
    other: Option<(i64, u64)>,
    holders: Vec<String>,
}

impl Store {
    /// 消す所の一覧だけを見る。何も変えない。
    ///
    /// ファイルを書き換えないので、空き領域に残ったものは、確かめきれない
    pub fn look_to_redact(&self, request: &Request, what: &What) -> Result<Redacted, ChangeError> {
        self.read(|view| {
            check_person(view, request)?;
            let looked = self.look(view, what)?.seen()?;
            check_authors(view, request, &looked.hits)?;
            let mut own = Redacted::none(places(&looked.hits));
            own.pending = is_erasing(view.0)?;
            if let What::Words { words, .. } = what {
                own.pending |= looked.hits.is_empty() && self.remains(&self.db, words)?;
                own.elsewhere = looked.others.hold(words);
            }
            Ok(own)
        })
    }

    /// 本文を消す。人が本人として、読む相手を人にして行う。
    ///
    /// 同じ操作の再送では、まだ残っている片付けを進めてから、最初の返事を返す。違う文字列を渡されたと分かれば
    /// 断る。消すものがなければ、WALと空き領域を空にしてから、何もなかったと返す。それも操作IDの記録に残し、
    /// 送り直しで、後から書いた文章を消さない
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
        // 誰の操作かを、探すより先に確かめる。後にすると、断り方で、あるかどうかが分かる
        check_person(&DbView(&conn), request)?;
        self.remove_leftovers()?;
        let rest = is_erasing(&conn)? && self.clean_up(&mut conn, deadline)?.pending;
        wait_until(&conn, deadline)?;

        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(StoreError::from)?;
        let view = DbView(&tx);
        let key = Key::of(&view, request, input);
        let words = match what {
            What::Words { words, .. } => Some(*words),
            What::Target(..) => None,
        };
        let known = match Record::find(&tx, request.op)? {
            None => self.noted(request.op)?,
            known => known,
        };
        if let Some(record) = known {
            let own = serde_json::from_str(record.reply(&key?)?).ok();
            let own = own.and_then(|own: Value| read_reply(&own["erased"]));
            let mut own = own.ok_or_else(broken)?;
            // 消した文字列は残していないので、違うものを渡されても、照合値では分からない。まだ見つかれば断る
            let hits = match self.look(&view, what) {
                Err(ChangeError::Refused(own)) if own.reason == Reason::NotFound => Vec::new(),
                looked => looked?.hits,
            };
            if self.still_holds(&tx, &hits, rest)? {
                return Err(ChangeError::OpMismatch);
            }
            own.pending = rest;
            // 結果が失われていれば、その後に移した、読めないDBにも残っている
            let until = (!own.lost).then_some(request.op);
            own.outside = self.outside(&tx, words, until)?;
            return Ok(own);
        }
        // 済んだ記録はないのに、消し始めた行があれば、確定する前に止まったか、確定した記録を失ったか
        let begun = self.begun(request.op)?;
        let mut looked = match self.look(&view, what) {
            Err(ChangeError::Refused(own))
                if own.reason == Reason::NotFound && !begun.is_empty() =>
            {
                Looked::default()
            }
            looked => looked?.seen()?,
        };
        let mut lost = false;
        if !begun.is_empty() {
            if self.still_holds(&tx, &looked.hits, rest)? {
                // 消し始めた文章に残っていれば、確定していないので、いつもどおり消す。ほかの所だけにあれば、後から
                // 書いたものか、違う文字列
                let own = |own: &Hit| begun.contains_key(&own.row.text);
                if !looked.hits.iter().any(own) {
                    return Err(ChangeError::OpMismatch);
                }
            } else {
                lost = !is_untouched(&tx, &begun)?;
            }
        }
        if lost {
            looked.hits.clear();
        }
        let by = check_authors(&view, request, &looked.hits)?;
        let key = key?;
        let mut done = Redacted::none(places(&looked.hits));
        done.lost = lost;
        // 今のDBで消えていれば、消したことは分かる
        done.erased = lost && is_any_erased(&tx, &begun)?;
        done.elsewhere = words.is_some_and(|words| looked.others.hold(words));
        if looked.hits.is_empty() {
            add_tasks(&tx, &looked.stale)?;
            begin_packing(&tx)?;
            keep(&tx, request, &key, by, &done)?;
            // 何も消さないので、確定する前に、控えの後の記録に書いてよい。確定した後に止まっても、失われない
            notes::note(&tx, &self.folder, request.at, &Effect::default(), &met)?;
            tx.commit().map_err(StoreError::from)?;
            #[cfg(test)]
            crate::stop::at("redact:committed");
            // 一覧が空でも、前に書き換えた文字が、WALや空き領域に残っていることがある
            let cleaned = self.clean_up(&mut conn, deadline)?;
            done.pending = cleaned.pending;
            done.outside = self.outside(&conn, words, None)?;
            done.troubles = met.all();
            return Ok(done);
        }
        let count: u64 = done.found.iter().map(|own| own.count).sum();
        if let What::Words { words, count: seen } = what
            && *seen != Some(count)
            && (words.is_short() || seen.is_some())
        {
            return Err(ChangeError::Unconfirmed { count });
        }
        if let Some(reason) = reason {
            // 対象で消すときは、消す本文の全体が入っていないかを見る
            let whole = |own: &Hit| {
                let body = own.row.body.trim();
                words.is_none() && !body.is_empty() && reason.contains(body)
            };
            if words.is_some_and(|words| words.is_in(reason)) || looked.hits.iter().any(whole) {
                return Err(ChangeError::ReasonHoldsIt);
            }
        }

        done.erased = true;
        done.backups = looked.backups;
        let top = write(&tx, request, by, &looked, reason)?;
        // 消したことは、確定する前に記録する。後にすると、止まるのとDBが壊れるのが重なったときに、元に戻る
        let effect = Effect {
            top,
            gone: looked
                .hits
                .iter()
                .map(|own| (own.row.text.clone(), own.erasures, own.marks()))
                .collect(),
            op: request.op.0.to_string(),
            ..Effect::default()
        };
        done.unnoted = notes::note(&tx, &self.folder, request.at, &effect, &met)?;
        #[cfg(test)]
        crate::stop::at("redact:noted");
        keep(&tx, request, &key, by, &done)?;
        #[cfg(test)]
        crate::stop::at("redact:written");
        tx.commit().map_err(StoreError::from)?;
        #[cfg(test)]
        crate::stop::at("redact:committed");

        // もう確定したので、この後の失敗は、消せなかったことにしない。表が残り、次の操作が続ける
        let _ = self.say_unsaid(&mut conn, request.at, &met);
        let cleaned = self.clean_up(&mut conn, deadline).unwrap_or(Cleaned {
            backups: 0,
            pending: true,
        });
        (done.backups, done.pending) = (cleaned.backups, cleaned.pending);
        done.outside = self.outside(&conn, words, None)?;
        done.troubles = met.all();
        Ok(done)
    }

    /// 前の消去の片付けが残っていれば、続きを行う。できなくても、今の操作は止めない
    pub(crate) fn finish_erasing(
        &self,
        conn: &mut Connection,
        deadline: Instant,
    ) -> Result<(), StoreError> {
        if is_erasing(conn)? {
            // ほかの接続が読んでいても、待たない
            let _ = self.clean_up(conn, Instant::now());
            wait_until(conn, deadline)?;
        }
        Ok(())
    }

    /// まだ書けていない分を、控えの後の記録に足す
    pub(crate) fn say_unsaid(
        &self,
        conn: &mut Connection,
        at: Time,
        met: &Met,
    ) -> Result<(), StoreError> {
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        notes::note(&tx, &self.folder, at, &Effect::default(), met)?;
        Ok(tx.commit()?)
    }

    /// 控えの後の記録にだけ残っている消去。DBが読めなくなったか、古い写しに替わって、記録を失ったもの
    fn noted(&self, op: OpId) -> Result<Option<Record>, StoreError> {
        let all = erasures::known(None, &notes::whole(&self.folder)?.bodies())?;
        let own = all.iter().find(|own| own.op == op.0.to_string());
        own.map(Record::of).transpose()
    }

    /// 控えの後の記録に、この操作が消し始めたとある文章と、何回目の消去になるか
    fn begun(&self, op: OpId) -> Result<BTreeMap<String, i64>, StoreError> {
        let mut lines = notes::whole(&self.folder)?.bodies();
        lines.retain(|own| own["op"] == op.0.to_string());
        Ok(gone_in(&lines))
    }

    /// 消すものが、まだ残っているか。片付けが済んでいれば（`rest` が偽）、直せない控えに残っているのは、分かって
    /// いるので数えない
    fn still_holds(&self, conn: &Connection, hits: &[Hit], rest: bool) -> Result<bool, StoreError> {
        for left in hits {
            let mut others = false;
            for name in left.holders.iter().filter(|_| !rest) {
                others |= !self.is_beyond_repair(conn, name)?;
            }
            if left.live || others {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// 今のDBと、控えの中を探す
    fn look(&self, view: &DbView, what: &What) -> Result<Looked, ChangeError> {
        let chosen = match what {
            What::Words { .. } => BTreeSet::new(),
            What::Target(obj, version) => texts_of(view, *obj, *version)?,
        };
        let mut others = self.others(view.0)?;
        let mut latest: BTreeMap<String, Latest> = BTreeMap::new();
        for row in rows(view.0)? {
            let own = Latest {
                most: row.erasures,
                row,
                live: true,
                other: None,
                holders: Vec::new(),
            };
            latest.insert(own.row.text.clone(), own);
        }
        // 控えごとの、文章と、消した回数
        let mut seen: Vec<BTreeMap<String, i64>> = Vec::new();
        let mut unseen = None;
        for name in self.backup_names()? {
            let conn = match self.open_backup(&name) {
                Ok(conn) => conn,
                Err(Unopened::Later) => {
                    unseen = Some(name);
                    continue;
                }
                Err(Unopened::Broken) => continue,
            };
            let all = match rows(&conn).and_then(|own| Ok((own, others_in(&conn)?))) {
                Ok((all, more)) => {
                    others.extend(more);
                    all
                }
                Err(error) => {
                    if !is_damage(&error) {
                        unseen = Some(name);
                    }
                    continue;
                }
            };
            seen.push(
                all.iter()
                    .map(|own| (own.text.clone(), own.erasures))
                    .collect(),
            );
            for row in all {
                // 今の形に当たらなくても、控えの形には残っていることがある
                let left = match what {
                    What::Words { words, .. } => words.erase(&row.body).1,
                    What::Target(..) if chosen.contains(&row.text) => {
                        u64::from(row.body != whole(&conn, &row.text)?)
                    }
                    What::Target(..) => 0,
                };
                let (text, found) = (row.text.clone(), (row.erasures, left));
                match latest.get_mut(&row.text) {
                    Some(own) => {
                        own.most = own.most.max(row.erasures);
                        if !own.live && own.row.erasures < row.erasures {
                            own.row = row;
                        }
                    }
                    None => {
                        let own = Latest {
                            most: row.erasures,
                            row,
                            live: false,
                            other: None,
                            holders: Vec::new(),
                        };
                        latest.insert(own.row.text.clone(), own);
                    }
                }
                if left > 0
                    && let Some(own) = latest.get_mut(&text)
                {
                    own.other = own.other.max(Some(found));
                    own.holders.push(name.clone());
                }
            }
        }
        // まだ直していない控えだけにある文章は、直した後の形で見る
        for task in tasks(view.0)? {
            if let Some(own) = latest.get_mut(&task.text)
                && !own.live
                && own.row.erasures < task.erasures
            {
                own.row.body = task.body.unwrap_or_else(|| ERASED.into());
                (own.row.erasures, own.most) = (task.erasures, own.most.max(task.erasures));
            }
        }
        for (text, erasures) in self.gone(view.0)? {
            if let Some(own) = latest.get_mut(&text) {
                own.most = own.most.max(erasures);
            }
        }

        let (mut hits, mut stale) = (Vec::new(), Vec::new());
        for own in latest.values() {
            let (body, count) = match what {
                What::Words { words, .. } => words.erase(&own.row.body),
                What::Target(..) if chosen.contains(&own.row.text) => {
                    let body = whole(view.0, &own.row.text)?;
                    let changed = u64::from(body != own.row.body);
                    (body, changed)
                }
                What::Target(..) => (String::new(), 0),
            };
            // 回数の少ない控えは、今の形に直すだけでよい。同じか多ければ、回数を増やさないと直せない
            let other = own.other.filter(|(at, _)| *at >= own.row.erasures);
            if count > 0 {
                hits.push(self.hit(view, own, body, count, what)?);
            } else if let Some((_, count)) = other {
                hits.push(self.hit(view, own, own.row.body.clone(), count, what)?);
            } else if seen.iter().any(|all| {
                all.get(&own.row.text)
                    .is_some_and(|at| *at < own.row.erasures)
            }) {
                stale.push(Task {
                    text: own.row.text.clone(),
                    erasures: own.row.erasures,
                    body: Some(own.row.body.clone()),
                });
            }
        }
        let backups = seen.iter().filter(|all| {
            let behind = |text: &str, to: i64| all.get(text).is_some_and(|at| *at < to);
            hits.iter().any(|own| behind(&own.row.text, own.erasures))
                || stale.iter().any(|own| behind(&own.text, own.erasures))
        });
        let backups = backups.count() as u64;
        Ok(Looked {
            hits,
            stale,
            backups,
            unseen,
            others,
        })
    }

    fn hit(
        &self,
        view: &DbView,
        own: &Latest,
        body: String,
        count: u64,
        what: &What,
    ) -> Result<Hit, StoreError> {
        let row = own.row.clone();
        let words = match what {
            What::Words { words, .. } => Some(*words),
            What::Target(..) => None,
        };
        // 参照の全体を書いた文章は、消した後も、参照として読める形にする
        let is_whole = "SELECT EXISTS (SELECT 1 FROM refs WHERE whole_text = ?1)";
        let mut versions = None;
        let mut whole = false;
        if own.live {
            whole = view
                .0
                .query_row(is_whole, [&row.text], |found| found.get(0))?;
            versions = Some(versions_with(view.0, &row.text, row.of, &row.field)?);
        } else {
            for name in self.backup_names()? {
                let Ok(conn) = self.open_backup(&name) else {
                    continue;
                };
                let has = "SELECT EXISTS (SELECT 1 FROM texts WHERE id = ?1)";
                if conn.query_row(has, [&row.text], |found| found.get::<_, bool>(0))? {
                    whole = conn.query_row(is_whole, [&row.text], |found| found.get(0))?;
                    versions = Some(versions_with(&conn, &row.text, row.of, &row.field)?);
                    break;
                }
            }
        }
        let body = match whole {
            true => as_reference(&row.body, body, words),
            false => body,
        };
        Ok(Hit {
            erasures: own.most.max(own.row.erasures) + 1,
            live: own.live,
            holders: own.holders.clone(),
            versions: versions.unwrap_or_else(|| vec![None]),
            row,
            count,
            body,
        })
    }

    fn open_backup(&self, name: &str) -> Result<Connection, Unopened> {
        let sort = |error| match is_damage(&error) {
            true => Unopened::Broken,
            false => Unopened::Later,
        };
        let conn = crate::backup::open(&self.folder.join(FOLDER).join(name)).map_err(sort)?;
        crate::backup::describe(&conn, String::new()).map_err(sort)?;
        Ok(conn)
    }

    /// 控えの後の記録と、まだ書けていない分にある、文章ごとの、消した回数
    fn gone(&self, conn: &Connection) -> Result<BTreeMap<String, i64>, StoreError> {
        let mut lines = notes::read(&self.folder).unwrap_or_default().bodies();
        lines.extend(notes::unsaid(conn)?);
        Ok(gone_in(&lines))
    }

    /// 控えの中、DBの空き領域、WALに残ったものを消す。見るのは表（`erasing`）だけで、控えがすべて直れば、
    /// 表を空にする。DBを詰め直し、WALを空にできれば、印を外す
    fn clean_up(&self, conn: &mut Connection, deadline: Instant) -> Result<Cleaned, StoreError> {
        self.remove_leftovers()?;
        let tasks = tasks(conn)?;
        let (mut backups, mut pending) = (0, false);
        if !tasks.is_empty() {
            for name in self.backup_names()? {
                match self.clean_backup(&name, &tasks, deadline) {
                    Ok(changed) => backups += u64::from(changed),
                    // 直せない控えは、[`Store::outside`] が示す
                    Err(_) => pending |= !self.is_beyond_repair(conn, &name)?,
                }
            }
            if !pending {
                conn.execute("DELETE FROM erasing", [])?;
            }
        }
        // 書き換えた後のページの隙間に、前の写しが残ることがあるので、詰め直す
        let mut packed = conn.execute_batch("VACUUM").is_ok();
        #[cfg(test)]
        crate::stop::at("redact:packed");
        wait_until(conn, deadline)?;
        packed &= truncate(conn)?;
        #[cfg(test)]
        crate::stop::at("redact:truncated");
        if packed && !pending {
            conn.execute("DELETE FROM unpacked", [])?;
            // 秘密は入らないので、残ってもよい
            conn.busy_timeout(Duration::ZERO)?;
            let _ = truncate(conn);
        }
        let pending = pending || !packed;
        Ok(Cleaned { backups, pending })
    }

    /// 途中で落ちた操作の、作りかけのファイルを消す。どれも、本文の写しを持つ
    fn remove_leftovers(&self) -> Result<(), StoreError> {
        self.remove_unfinished_copies();
        self.remove_unfinished_backups()?;
        self.remove_unfinished()
    }

    /// 控えの写しの中で書き換え、開けることを確かめて入れ替える。直す所がなければ偽。壊れた控えは、
    /// [`Store::outside`] が示す
    fn clean_backup(
        &self,
        name: &str,
        tasks: &[Task],
        deadline: Instant,
    ) -> Result<bool, StoreError> {
        let conn = match self.open_backup(name) {
            Ok(conn) => conn,
            Err(Unopened::Later) => return Err(StoreError::Busy),
            Err(Unopened::Broken) => return Ok(false),
        };
        let new = due(&conn, tasks)?;
        if new.is_empty() {
            return Ok(false);
        }
        drop(conn);
        self.rewrite_backup(name, deadline, |conn| erase_due(conn, &new))?;
        Ok(true)
    }

    /// 今のDB、控えを写した場所、記録と、まだ書けていない分にある、文章でない文字
    fn others(&self, conn: &Connection) -> Result<Others, StoreError> {
        let mut own = others_in(conn)?;
        let mut lines = notes::read(&self.folder).unwrap_or_default().bodies();
        lines.extend(notes::unsaid(conn)?);
        for line in &lines {
            if line["kind"] == "copy" || line["kind"] == "export" {
                own.names.extend(line["place"].as_str().map(Into::into));
            }
            providers(&line["ai"], &mut own.names);
        }
        Ok(own)
    }

    /// DBのファイルかWALに、どの行にもない形で残っているか。項目の名前のような、いつもある文字は、残りではない。
    /// ページの境で分かれたものは、見つけられない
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

    /// WMHから消えない所。`until` があれば、その操作が記録に書いた時までのもの。場所の名前に、消す文字列が
    /// あれば伏せる
    fn outside(
        &self,
        conn: &Connection,
        words: Option<&Words>,
        until: Option<OpId>,
    ) -> Result<Vec<Outside>, StoreError> {
        let mut lines = notes::read(&self.folder).unwrap_or_default().bodies();
        // 時計は戻ることがあるので、時刻でなく、書いた順で決める
        let until = until.and_then(|op| {
            let op = op.0.to_string();
            lines.iter().position(|own| {
                ["gone", "erased"].map(Value::from).contains(&own["kind"]) && own["op"] == *op
            })
        });
        let folder = self.folder.join(FOLDER);
        let mut all = Vec::new();
        for name in self.backup_names()? {
            if !self.is_beyond_repair(conn, &name)? {
                continue;
            }
            let mut noted = lines.iter().rev();
            let noted = noted.find(|own| own["kind"] == "backup" && own["file"] == *name);
            // 記録にない控えは、ファイルの時刻で示す
            let at = match noted.and_then(|own| own["at"].as_u64()) {
                Some(at) => at,
                None => {
                    let at = fs::metadata(folder.join(&name))?.modified()?;
                    let at = at.duration_since(UNIX_EPOCH).unwrap_or_default();
                    u64::try_from(at.as_millis()).map_err(|_| broken())?
                }
            };
            all.push(Outside {
                kind: OutsideKind::Broken,
                place: format!("{FOLDER}/{name}"),
                at: Time(at),
            });
        }
        lines.truncate(until.unwrap_or(lines.len()));
        for own in &lines {
            let Some(at) = own["at"].as_u64().map(Time) else {
                continue;
            };
            let (kind, place) = match (own["kind"].as_str(), &own["place"], &own["folder"]) {
                (Some("copy"), Value::String(place), _) => (OutsideKind::BackupCopy, place.clone()),
                (Some("export"), Value::String(place), _) => (OutsideKind::Export, place.clone()),
                (Some("broken"), _, Value::String(name)) if folder.join(name).is_dir() => {
                    (OutsideKind::Broken, format!("{FOLDER}/{name}"))
                }
                _ => continue,
            };
            let own = Outside { kind, place, at };
            if !all.contains(&own) {
                all.push(own);
            }
        }
        for own in &mut all {
            if let Some(words) = words {
                own.place = words.erase(&own.place).0;
            }
        }
        Ok(all)
    }

    /// 壊れていて、直せない控えか。開けても、消した分が残ったままなら、中が壊れていないかを調べる
    fn is_beyond_repair(&self, conn: &Connection, name: &str) -> Result<bool, StoreError> {
        let own = match self.open_backup(name) {
            Ok(own) => own,
            Err(Unopened::Later) => return Ok(false),
            Err(Unopened::Broken) => return Ok(true),
        };
        let Ok(all) = rows(&own) else {
            return Ok(true);
        };
        let sql = "SELECT id, erasures FROM texts WHERE erasures > 0";
        let mut erased: BTreeMap<String, i64> = DbView(conn)
            .all(sql, [], |row| Ok((row.get("id")?, row.get("erasures")?)))?
            .into_iter()
            .collect();
        // 今のDBにない文章は、控えの後の記録の回数と比べる
        for (text, count) in self.gone(conn)? {
            let own = erased.entry(text).or_insert(count);
            *own = count.max(*own);
        }
        let behind = |own: &Row| erased.get(&own.text).is_some_and(|to| own.erasures < *to);
        Ok(all.iter().any(behind)
            && !crate::backup::look(&own).is_ok_and(|problems| problems.is_empty()))
    }
}

impl Redacted {
    /// まだ何も消していない返事
    fn none(found: Vec<Place>) -> Self {
        Self {
            found,
            erased: false,
            pending: false,
            backups: 0,
            outside: Vec::new(),
            elsewhere: false,
            unnoted: false,
            lost: false,
            troubles: Vec::new(),
        }
    }
}

/// 人が本人として、読む相手を人にして行っているか。一覧には、公開範囲によらず、すべての所が出るため
fn check_person(view: &DbView, request: &Request) -> Result<(), ChangeError> {
    check_authors(view, request, &[])?;
    match caller(view, &request.given)?.reader {
        Reader::Human => Ok(()),
        _ => Err(ChangeError::ReaderNotHuman),
    }
}

/// 管理者か、消す文章のすべてを書いた人か。消すものがなければ、人が本人として行っているかだけを確かめ、
/// `None` を返す
fn check_authors(
    view: &DbView,
    request: &Request,
    hits: &[Hit],
) -> Result<Option<ActorId>, ChangeError> {
    let authors: BTreeSet<ActorId> = hits.iter().map(|own| own.row.author).collect();
    let authors = Vec::from_iter(authors);
    let special = Special::Redact { authors: &authors };
    match authorize(view, &request.given, request.decided_by, special) {
        Err(Stop::Reject(own)) if own.reason == Reason::NothingToErase => Ok(None),
        own => Ok(Some(own?.id)),
    }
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
             WHERE id = ?1 AND ?2 IS NULL
             UNION ALL SELECT how, NULL, NULL, NULL FROM report_checks WHERE report = ?1"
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
    match found.is_empty() {
        true => Err(refused(Reason::NotFound)),
        false => Ok(found.into_iter().flatten().flatten().collect()),
    }
}

/// 一つの文章を書き換え、その対象に履歴を残したか、返事に挙げた操作の、入力の照合値を消す。文章を足さなかった
/// 操作や、何も変えなかった操作の入力にも、同じ文章が入っていることがあるため
pub(crate) fn erase(
    conn: &Connection,
    text: &str,
    of: Obj,
    body: &str,
    erasures: i64,
) -> Result<(), StoreError> {
    let sql = "UPDATE texts SET body = ?2, erasures = ?3 WHERE id = ?1";
    conn.execute(sql, (text, body, erasures))?;
    let sql = "UPDATE requests SET input = NULL WHERE input IS NOT NULL AND op_id IN (
             SELECT op_id FROM texts WHERE id = ?1
             UNION SELECT op_id FROM events WHERE obj_kind = ?2 AND obj_id = ?3
             UNION SELECT op_id FROM requests WHERE instr(reply, ?3) > 0)";
    conn.execute(sql, (text, of.kind.name(), of.id.to_string()))?;
    Ok(())
}

/// 消したこと、履歴、理由、更新番号、控えの中で直す文章を書く。使った更新番号の、最も大きいものを返す
fn write(
    tx: &Transaction,
    request: &Request,
    by: Option<ActorId>,
    looked: &Looked,
    reason: Option<&str>,
) -> Result<u64, StoreError> {
    let op = request.op.0.to_string();
    let by = by.ok_or_else(broken)?.0.to_string();
    // 理由の値は、書き換える前に決める
    let live = || looked.hits.iter().filter(|own| own.live);
    let mut values: BTreeMap<Obj, Audience> = BTreeMap::new();
    for own in live() {
        let id = Ulid::parse(&own.row.text).ok_or_else(broken)?;
        let value = text_value(&DbView(tx), TextId(id)).map_err(|stop| match stop {
            Stop::Read(error) => error,
            _ => broken(),
        })?;
        let known = values.entry(own.row.of).or_insert_with(|| value.clone());
        *known = known.strictest(&value);
    }
    tx.execute(
        "INSERT INTO acts(op_id, by_actor, decided_by, channel, at) VALUES (?1, ?2, ?2, ?3, ?4)",
        (&op, by, request.channel.name(), number(request.at.0)?),
    )?;
    let mut top = 0;
    let mut reasons: BTreeMap<Obj, Option<String>> = BTreeMap::new();
    for (obj, value) in &values {
        // 消す前に読んだ番号のまま、消した本文を書き戻せないようにする（WMH-11）
        let (table, id) = (crate::restore::table_of(obj.kind)?, obj.id.to_string());
        let sql = format!("UPDATE {table} SET rev = rev + 1, updated_op = ?2 WHERE id = ?1");
        tx.execute(&sql, (&id, &op))?;
        let sql = format!("SELECT rev FROM {table} WHERE id = ?1");
        let rev: i64 = tx.query_row(&sql, [&id], |row| row.get(0))?;
        top = top.max(u64::try_from(rev).map_err(|_| broken())?);
        let reason = reason.map(|reason| write_reason(tx, request, *obj, reason, value));
        reasons.insert(*obj, reason.transpose()?);
    }
    let mut told = BTreeSet::new();
    for own in &looked.hits {
        let of = own.row.of;
        if own.live {
            erase(tx, &own.row.text, of, &own.body, own.erasures)?;
        }
        // 控えの中にだけあるものも、写しを持つ相手に知らせる。理由は、今のDBにある対象にだけ置く
        let reason = reasons.get(&of).cloned().flatten();
        for version in &own.versions {
            if told.insert((of, *version, own.row.field.clone())) {
                tell(tx, &op, of, *version, &own.row.field, &reason)?;
            }
        }
    }
    let hits = looked.hits.iter().map(|own| Task {
        text: own.row.text.clone(),
        erasures: own.erasures,
        body: Some(own.body.clone()),
    });
    add_tasks(tx, &hits.collect::<Vec<_>>())?;
    add_tasks(tx, &looked.stale)?;
    begin_packing(tx)?;
    Ok(top)
}

/// 理由は、対象ごとに置く。消した文章を送れなかった相手には、理由も送れない
fn write_reason(
    tx: &Transaction,
    request: &Request,
    of: Obj,
    reason: &str,
    value: &Audience,
) -> Result<String, StoreError> {
    let id = new_id(request.at)?.to_string();
    let op = request.op.0.to_string();
    let sql = "INSERT INTO texts(id, of_kind, of_id, field, body, ai, external, op_id)
               VALUES (?1, ?2, ?3, 'reason', ?4, ?5, ?6, ?7)";
    let (kind, own) = (of.kind.name(), of.id.to_string());
    let (ai, external) = (ai_text(&value.ai), value.external.name());
    tx.execute(sql, (&id, kind, own, reason, ai, external, op))?;
    Ok(id)
}

/// 消したことを、版ごとに、変化として残す
pub(crate) fn tell(
    tx: &Connection,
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

/// 控えの中で直す文章
fn tasks(conn: &Connection) -> Result<Vec<Task>, StoreError> {
    let sql = "SELECT text, erasures, body FROM erasing";
    DbView(conn).all(sql, [], |row| {
        Ok(Task {
            text: row.get("text")?,
            erasures: row.get("erasures")?,
            body: row.get("body")?,
        })
    })
}

/// 控えの中で直す文章を足す。もうあれば、多く消した方を残す
fn add_tasks(tx: &Transaction, all: &[Task]) -> Result<(), StoreError> {
    for own in all {
        tx.execute(
            "INSERT INTO erasing(text, erasures, body) VALUES (?1, ?2, ?3)
             ON CONFLICT(text) DO UPDATE SET erasures = ?2, body = ?3 WHERE erasures < ?2",
            (&own.text, own.erasures, &own.body),
        )?;
    }
    Ok(())
}

/// 消し始めた文章のそれぞれの、今のDBでの回数が、足りているか。今のDBになければ `None`
fn reached(
    conn: &Connection,
    begun: &BTreeMap<String, i64>,
) -> Result<Vec<Option<bool>>, StoreError> {
    let sql = "SELECT erasures FROM texts WHERE id = ?1";
    let all = begun.iter().map(|(text, to)| {
        let own = conn.query_row(sql, [text], |row| row.get::<_, i64>(0));
        Ok(own.optional()?.map(|own| own >= *to))
    });
    all.collect()
}

/// どの文章も今のDBにあり、まだ消していないか。それなら、確定する前に止まっただけ
fn is_untouched(conn: &Connection, begun: &BTreeMap<String, i64>) -> Result<bool, StoreError> {
    let all = reached(conn, begun)?;
    Ok(all.iter().all(|own| *own == Some(false)))
}

fn is_any_erased(conn: &Connection, begun: &BTreeMap<String, i64>) -> Result<bool, StoreError> {
    Ok(reached(conn, begun)?.contains(&Some(true)))
}

/// DBを詰め直し、WALを空にするまで残す印
fn begin_packing(tx: &Transaction) -> Result<(), StoreError> {
    tx.execute("INSERT OR IGNORE INTO unpacked(one) VALUES (1)", [])?;
    Ok(())
}

/// 控えから戻した内容に合わせて、控えのファイルと空き領域を片付ける。`lines` は、今のDBが読めなかったときの、
/// 控えの後の記録。戻した内容にない文章は、消した後の本文が分からないので、全体を消す
pub(crate) fn after_restore(tx: &Transaction, lines: &[Value]) -> Result<(), StoreError> {
    let sql = "SELECT id, erasures, body FROM texts WHERE erasures > 0";
    let erased = DbView(tx).all(sql, [], |row| {
        Ok(Task {
            text: row.get("id")?,
            erasures: row.get("erasures")?,
            body: Some(row.get("body")?),
        })
    })?;
    add_tasks(tx, &erased)?;
    let known = "SELECT EXISTS (SELECT 1 FROM texts WHERE id = ?1)";
    for (text, erasures) in gone_in(lines) {
        if !tx.query_row(known, [&text], |row| row.get::<_, bool>(0))? {
            let body = None;
            add_tasks(
                tx,
                &[Task {
                    text,
                    erasures,
                    body,
                }],
            )?;
        }
    }
    begin_packing(tx)
}

/// 控えの中の、まだ直していない文章と、直した後の本文、消した回数
fn due(copy: &Connection, tasks: &[Task]) -> Result<Vec<(Row, String, i64)>, StoreError> {
    let all = rows(copy)?.into_iter();
    let mut all: BTreeMap<String, Row> = all.map(|own| (own.text.clone(), own)).collect();
    let mut new = Vec::new();
    for task in tasks {
        let Some(own) = all.remove(&task.text) else {
            continue;
        };
        if own.erasures < task.erasures {
            let body = match &task.body {
                Some(body) => body.clone(),
                None => whole(copy, &task.text)?,
            };
            new.push((own, body, task.erasures));
        }
    }
    Ok(new)
}

fn erase_due(copy: &Connection, new: &[(Row, String, i64)]) -> Result<(), StoreError> {
    for (own, body, erasures) in new {
        erase(copy, &own.text, own.of, body, *erasures)?;
    }
    Ok(())
}

/// 残っている片付けが、控えに済んだのと同じ形にする。どちらも、試すときの写しに限る。`copy` が、決まった
/// 場所の控えの写しでなければ、片付けは届かないので、渡さない
pub(crate) fn finish_in(now: &Connection, copy: Option<&Connection>) -> Result<(), StoreError> {
    if let Some(copy) = copy {
        erase_due(copy, &due(copy, &tasks(now)?)?)?;
    }
    now.execute_batch("DELETE FROM erasing; DELETE FROM unpacked;")?;
    Ok(())
}

/// まだ直していない控えにある文章の、消した回数と、消した後の本文
pub(crate) fn left(
    conn: &Connection,
) -> Result<BTreeMap<String, (i64, Option<String>)>, StoreError> {
    let all = tasks(conn)?.into_iter();
    Ok(all
        .map(|own| (own.text, (own.erasures, own.body)))
        .collect())
}

fn gone_in(lines: &[Value]) -> BTreeMap<String, i64> {
    let mut all = BTreeMap::new();
    for own in lines {
        let text = own["text"].as_str().filter(|_| own["kind"] == "gone");
        if let Some((text, erasures)) = text.zip(own["erasures"].as_i64()) {
            let last = all.entry(text.to_owned()).or_insert(erasures);
            *last = erasures.max(*last);
        }
    }
    all
}

/// DBの、文章でない列にある、人の決めた文字。プロバイダの名前と、参照の相手。ほかの列には、決まった名前と、
/// 番号と、WMHが作ったIDしかない
fn others_in(conn: &Connection) -> Result<Others, StoreError> {
    let mut others = Others::default();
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
            providers(&own.unwrap_or_default(), &mut others.names);
        }
    }
    let sql = "SELECT DISTINCT target AS own FROM refs WHERE target NOT LIKE 'wmh:%'";
    let all = DbView(conn).all(sql, [], |row| Ok(row.get::<_, String>("own")?))?;
    others.targets.extend(all);
    Ok(others)
}

fn is_erasing(conn: &Connection) -> Result<bool, StoreError> {
    let sql = "SELECT 1 FROM erasing UNION ALL SELECT one FROM unpacked";
    Ok(conn.prepare(sql)?.exists([])?)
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

/// 済んだ消去を、操作IDの記録に残す。控えの後の記録には、確定した後に足す。確定と同時に「まだ書けていない分」に
/// 入れるので、足す前に止まっても、次の操作が足す
fn keep(
    tx: &Transaction,
    request: &Request,
    key: &Key,
    by: Option<ActorId>,
    done: &Redacted,
) -> Result<(), StoreError> {
    let reply = json!({"erased": reply(done), "act": erasures::act(request, by)?});
    let line = erasures::line(request.op, &key.who, &reply);
    tx.execute("INSERT INTO unsaid(body) VALUES (?1)", [line])?;
    tx.execute(
        "INSERT INTO requests(op_id, who, input, reply) VALUES (?1, ?2, ?3, ?4)",
        (
            request.op.0.to_string(),
            key.who,
            key.input,
            reply.to_string(),
        ),
    )?;
    Ok(())
}

/// 操作IDの記録に残す返事。消した文字列も、控えの場所も残さない
fn reply(own: &Redacted) -> Value {
    let found = own.found.iter().map(|own| {
        let place = erasures::Mark {
            obj: own.obj,
            version: own.version,
            field: own.field.clone(),
        };
        let mut place = place.json();
        place["count"] = own.count.into();
        place
    });
    json!({
        "found": found.collect::<Vec<_>>(), "erased": own.erased, "backups": own.backups,
        "elsewhere": own.elsewhere, "unnoted": own.unnoted, "lost": own.lost,
    })
}

fn read_reply(own: &Value) -> Option<Redacted> {
    let found = own["found"].as_array()?.iter().map(|own| {
        let place = erasures::Mark::read(own)?;
        Some(Place {
            obj: place.obj,
            version: place.version,
            field: place.field,
            count: own["count"].as_u64()?,
        })
    });
    Some(Redacted {
        found: found.collect::<Option<_>>()?,
        erased: own["erased"].as_bool()?,
        pending: false,
        backups: own["backups"].as_u64()?,
        outside: Vec::new(),
        elsewhere: own["elsewhere"].as_bool()?,
        unnoted: own["unnoted"].as_bool()?,
        lost: own["lost"] == true,
        troubles: Vec::new(),
    })
}
