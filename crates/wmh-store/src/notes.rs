//! 控えの後の記録（docs/detail.md 12章）。DBが読めなくなっても、控えから戻すときに、使った番号と、
//! 厳しくした公開範囲を失わないよう、DBに確定する前に、控えの場所のファイルに書き足す（WMH-36、37）。
//!
//! 1件を1行に書く。行は `<照合値> <前の行の照合値> <JSON>` で、照合値は、残りの二つから作る。途中で
//! 切れた行があっても、ほかの行は一つずつ確かめて読める。DBは、最後に書いた行の場所と照合値を覚え、
//! そこにその行がなければ、記録が失われたか、別に進んだ写しに替わったとみなし、前の行のない行から
//! 続ける。前からある行は、消さず、書き換えない。

use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io::{self, ErrorKind, Read, Seek, SeekFrom, Write};
use std::path::Path;

use rusqlite::{Connection, OptionalExtension, Transaction};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use wmh_rules::Audience;
use wmh_rules::ids::{Time, Ulid};
use wmh_rules::refs::Obj;

use crate::StoreError;
use crate::backup::Trouble;
use crate::codec::{ai_value, broken, number};
use crate::store::sync_folder;

/// 控えと、控えの後の記録を置くフォルダ。DBの隣に作る
pub(crate) const FOLDER: &str = "backups";
const FILE: &str = "notes.jsonl";
/// 使ってよい番号の上限を、一度に伸ばす幅
const STEP: u64 = 1000;

/// 一つの操作が、記録に関わる分
#[derive(Default)]
pub(crate) struct Effect {
    /// 使った版と更新番号の、最も大きいもの
    pub top: u32,
    /// 前からある対象と、新しく送れなくなった分だけの値
    pub shut: Vec<(Obj, Audience)>,
}

/// まだ記録に書けていない行の中身
pub(crate) fn unsaid(conn: &Connection) -> Result<Vec<Value>, StoreError> {
    let sql = "SELECT body FROM unsaid ORDER BY no";
    let mut all = conn.prepare(sql)?;
    let all = all.query_map([], |row| row.get::<_, String>(0))?;
    all.map(|own| serde_json::from_str(&own?).map_err(|_| broken()))
        .collect()
}

/// 一つの行
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Line<'a> {
    /// ファイルの先頭からの位置
    pub at: u64,
    pub sum: &'a str,
    /// 前の行の照合値。初めの行と、前の記録が失われた後の行では [`none`]
    pub prev: &'a str,
    pub body: &'a str,
}

/// DBが覚えている、最後に書いた行と、書いた上限、その場所
struct Memory {
    at: u64,
    sum: String,
    top: u64,
    place: String,
}

/// 書き足す前の、ファイルの終わり
struct End {
    /// 続きにする行の照合値。続けられなければ `None`
    sum: Option<String>,
    len: u64,
    /// 最後の行が、改行で終わっているか
    closed: bool,
}

/// `effect` を記録し、記憶装置に届いたことを確かめる。DBに確定する前に、鍵を持って呼ぶ。
///
/// 番号を使うのに、要る上限を書けなければ断る。厳しくしたことを書けなければ、足りない分をDBに覚えて
/// 真を返す。覚えた分は、次の操作で足す。`effect` に何もなければ、覚えた分だけを足す
pub(crate) fn note(
    tx: &Transaction,
    folder: &Path,
    at: Time,
    effect: &Effect,
) -> Result<bool, StoreError> {
    let time = number(at.0)?;
    let mut told: Vec<String> = tx
        .prepare("SELECT body FROM unsaid ORDER BY no")?
        .query_map([], |row| row.get(0))?
        .collect::<Result<_, _>>()?;
    let known = told.len();
    told.extend(effect.shut.iter().map(|(obj, own)| shut(*obj, own, time)));
    if write(tx, folder, at, effect.top, &told)? {
        tx.execute("DELETE FROM unsaid", [])?;
        return Ok(false);
    }
    for body in &told[known..] {
        tx.execute("INSERT INTO unsaid(body) VALUES (?1)", [body])?;
    }
    Ok(!told.is_empty())
}

/// 新しく送れなくなった分の行
pub(crate) fn shut(obj: Obj, own: &Audience, at: i64) -> String {
    json!({"kind": "shut", "obj": obj.to_string(), "ai": ai_value(&own.ai),
           "external": own.external.name(), "at": at})
    .to_string()
}

/// `told` を書き足し、書けたら真を返す。`top` が上限を超えるか、続きにする行がないか、場所が変わって
/// いれば、先に上限を書く。番号を使う（`top` が0でない）のに、その上限を書けなければ断る。記録を読めず、
/// 失われたかが分からないだけなら、覚えている上限までの番号は使える
pub(crate) fn write(
    tx: &Transaction,
    folder: &Path,
    at: Time,
    top: u32,
    told: &[String],
) -> Result<bool, StoreError> {
    let memory = Memory::read(tx)?;
    let end = find(&folder.join(FOLDER).join(FILE), memory.as_ref());
    let here = place(folder)?;
    let lost = end.as_ref().is_ok_and(|end| end.sum.is_none());
    let (known, old) = (memory.is_some(), memory.as_ref().map_or(0, |own| own.top));
    let moved = memory.is_some_and(|own| own.place != here);
    let beyond = u64::from(top) > old;
    let stale = beyond || lost || moved;
    let mut limit = old;
    while limit < u64::from(top) {
        limit += STEP;
    }
    let mut bodies = Vec::new();
    if stale {
        let time = number(at.0)?;
        let mut own = json!({"kind": "limit", "top": limit, "place": here, "at": time});
        if lost {
            // 失われた記録と同じ行を、もう一度作らない
            own["id"] = random_id()?.to_string().into();
        }
        bodies.push(own.to_string());
    }
    bodies.extend(told.iter().cloned());
    if bodies.is_empty() {
        return Ok(true);
    }
    match end.and_then(|end| append(folder, end, &bodies)) {
        Ok((at, sum)) => {
            let (top, place) = (limit, here);
            Memory {
                at,
                sum,
                top,
                place,
            }
            .keep(tx)?;
        }
        Err(_) if stale && top > 0 => {
            return Err(StoreError::Unavailable(
                "使ってよい番号の上限を、控えの場所に書けない".into(),
            ));
        }
        Err(_) => return Ok(false),
    }
    if known && lost {
        Trouble::NotesRestarted.told(tx, at)?;
    }
    Ok(true)
}

/// 読んだ記録の全体
#[derive(Default)]
pub(crate) struct Record(Vec<u8>);

pub(crate) fn read(folder: &Path) -> io::Result<Record> {
    fs::read(folder.join(FOLDER).join(FILE)).map(Record)
}

/// 今のDBが読めずに戻すとき、控えが覚えていた行の続きにする。`limit` は、使ったかもしれない番号の上限
pub(crate) fn adopt(tx: &Transaction, limit: u32) -> Result<(), StoreError> {
    tx.execute("UPDATE notes SET top = max(top, ?1)", [limit])?;
    Ok(())
}

impl Record {
    /// 最後の上限が、この場所で書いたものか。写したものを置いただけなら偽
    pub fn is_kept_at(&self, folder: &Path) -> Result<bool, StoreError> {
        let here = place(folder)?;
        let all = self.bodies();
        let last = all.iter().rev().find(|own| own["kind"] == "limit");
        Ok(last.is_some_and(|own| own["place"] == *here))
    }

    /// 最後の行が、壊れていないか。書いている途中で切れた行は、確定していないので、壊れているとは見ない
    pub fn ends_whole(&self) -> bool {
        ends_whole(&self.0)
    }

    pub fn holds(&self, seen: &str) -> bool {
        lines(&self.0, 0).iter().any(|own| own.sum == seen)
    }

    /// 照合値が `seen` の行より後に、ほかの場所へ写したことを示す行があるか
    pub fn is_carried_after(&self, seen: &str) -> bool {
        self.rest(seen).iter().any(|own| own["kind"] == "carried")
    }

    /// 読める行の中身
    pub fn bodies(&self) -> Vec<Value> {
        let all = lines(&self.0, 0).into_iter();
        all.filter_map(|own| serde_json::from_str(own.body).ok())
            .collect()
    }

    /// 照合値が `seen` の行より後の中身。途切れていれば `None`
    pub fn after(&self, seen: &str) -> Option<Vec<Value>> {
        self.whole_since(seen).then(|| self.rest(seen))
    }

    /// 照合値が `seen` の行より後の、読める行の中身。その行がなければ空
    fn rest(&self, seen: &str) -> Vec<Value> {
        let all = lines(&self.0, 0).into_iter();
        let after = all.skip_while(|own| own.sum != seen).skip(1);
        after
            .filter_map(|own| serde_json::from_str(own.body).ok())
            .collect()
    }

    /// 今のDBが覚えている最後の行より後の行と、それで全部だと言えるか。どの種類の行でも、DBが古い印になる。
    ///
    /// 覚えている行がなければ、DBの方が新しいと言えるときだけ、何もないとする。言えなければ、読める行のすべてを
    /// 後の行とみなす
    pub fn ahead(&self, tx: &Transaction) -> Result<(Vec<Value>, bool), StoreError> {
        let memory = Memory::read(tx)?.ok_or_else(broken)?;
        if self.holds(&memory.sum) {
            let whole = self.whole_since(&memory.sum) && self.ends_whole();
            return Ok((self.rest(&memory.sum), whole));
        }
        let sql = "SELECT coalesce(max(at), 0) FROM acts";
        let last: i64 = tx.query_row(sql, [], |row| row.get(0))?;
        let behind = self.goes_beyond(memory.at) || !self.is_whole() || self.is_later_than(last);
        match behind {
            true => Ok((self.bodies(), false)),
            false => Ok((Vec::new(), true)),
        }
    }

    /// `seen` の位置から始まる、読める行か、その後から始まる、壊れた行があるか
    fn goes_beyond(&self, seen: u64) -> bool {
        let readable = lines(&self.0, 0).iter().any(|own| own.at >= seen);
        let mut at = 0;
        let mut starts = self.0.split_inclusive(|own| *own == b'\n').map(|own| {
            at += own.len() as u64;
            (at - own.len() as u64, own.ends_with(b"\n"))
        });
        readable || starts.any(|(at, closed)| closed && at > seen)
    }

    /// 初めの行から、途切れていないか
    fn is_whole(&self) -> bool {
        let mut known = BTreeSet::from([none()]);
        lines(&self.0, 0).iter().enumerate().all(|(no, own)| {
            let whole = known.contains(own.prev) && (no == 0) == (own.prev == none());
            known.insert(own.sum.to_owned());
            whole
        })
    }

    /// 始め直した記録には、DBが覚えている行がない。`time` より後の操作で書いた行があるかで見分ける。控えを作る
    /// 操作は、DBの操作の時刻に残らないので、その行は見ない
    fn is_later_than(&self, time: i64) -> bool {
        self.bodies().iter().any(|own| {
            let kind = own["kind"].as_str().unwrap_or_default();
            ["limit", "shut"].contains(&kind) && own["at"].as_i64().is_some_and(|own| own > time)
        })
    }

    /// 記録と、今のDBが覚えている、番号の上限の大きい方
    pub fn limit(&self, now: &Connection) -> Result<u32, StoreError> {
        let own = "SELECT coalesce(max(top), 0) FROM notes";
        let own: i64 = now.query_row(own, [], |row| row.get(0))?;
        let all = self.bodies();
        let all = all.iter().filter(|own| own["kind"] == "limit");
        let most = all
            .filter_map(|own| own["top"].as_i64())
            .fold(own, i64::max);
        most.try_into().map_err(|_| broken())
    }

    /// 今のDBが覚えている最後の行があり、DBにまだ書けていない分もないか
    pub fn is_current(&self, tx: &Transaction) -> Result<bool, StoreError> {
        let unsaid = tx.prepare("SELECT 1 FROM unsaid")?.exists([])?;
        let memory = Memory::read(tx)?.ok_or_else(broken)?;
        let mut all = lines(&self.0, 0).into_iter();
        Ok(!unsaid && all.any(|own| (own.at, own.sum) == (memory.at, &*memory.sum)))
    }

    /// 照合値が `seen` の行があり、その後に、前の行の失われた行がないか。書いた後に確定しなかった行が
    /// 間にあってもよい
    pub fn whole_since(&self, seen: &str) -> bool {
        let (mut known, mut found) = (BTreeSet::new(), false);
        for own in lines(&self.0, 0) {
            if found && !known.contains(own.prev) {
                return false;
            }
            known.insert(own.sum);
            found |= own.sum == seen;
        }
        found
    }
}

/// 記録の全体を、もう作ってある `to` に写す。最後に、写したものだと示す行を足す
pub(crate) fn copy(folder: &Path, at: Time, to: &Path) -> Result<(), StoreError> {
    let mut own = read(folder)?.0;
    let last = lines(&own, 0).last().map(|own| own.sum.to_owned());
    if own.last().is_some_and(|own| *own != b'\n') {
        own.push(b'\n');
    }
    let body = json!({"kind": "carried", "at": number(at.0)?}).to_string();
    let rest = format!("{} {body}", last.unwrap_or_else(none));
    own.extend(format!("{} {rest}\n", digest(rest.as_bytes())).bytes());
    let mut file = File::options().write(true).open(to)?;
    file.write_all(&own)?;
    file.sync_all()?;
    Ok(())
}

/// 控えに、今の記録の最後の行を覚えさせる。写した後に始め直した記録でも、その後をたどれる。まだ書けて
/// いない分も、今と同じにする。残っていれば、その控えの当て直しには欠けがある
///
/// `origin` が偽なら、覚えている行は、写した内容のままにする。その行より後に、写した内容にまだ当てていない
/// 行があるとき
pub(crate) fn remember(
    tx: &Transaction,
    copy: &Connection,
    origin: bool,
) -> Result<(), StoreError> {
    if origin {
        Memory::read(tx)?.ok_or_else(broken)?.keep(copy)?;
    }
    if !tx.prepare("SELECT 1 FROM unsaid")?.exists([])? {
        copy.execute("DELETE FROM unsaid", [])?;
    }
    Ok(())
}

impl Memory {
    fn keep(&self, conn: &Connection) -> Result<(), StoreError> {
        conn.execute(
            "INSERT INTO notes(one, at, sum, top, place) VALUES (1, ?1, ?2, ?3, ?4)
             ON CONFLICT(one) DO UPDATE SET at = ?1, sum = ?2, top = ?3, place = ?4",
            (number(self.at)?, &self.sum, number(self.top)?, &self.place),
        )?;
        Ok(())
    }

    /// まだ何も書いていなければ `None`
    fn read(tx: &Transaction) -> Result<Option<Self>, StoreError> {
        let sql = "SELECT at, sum, top, place FROM notes";
        let read = |row: &rusqlite::Row| {
            let own: (i64, i64) = (row.get("at")?, row.get("top")?);
            Ok((own, row.get("sum")?, row.get("place")?))
        };
        let found = tx.query_row(sql, [], read).optional()?;
        let unsigned = |own: i64| u64::try_from(own).map_err(|_| broken());
        found
            .map(|((at, top), sum, place)| {
                Ok(Self {
                    at: unsigned(at)?,
                    top: unsigned(top)?,
                    sum,
                    place,
                })
            })
            .transpose()
    }
}

/// ファイルの終わりを調べる。DBが覚えている行がその場所にあれば、そこから後だけを読む
fn find(path: &Path, memory: Option<&Memory>) -> io::Result<End> {
    let mut file = match File::open(path) {
        Err(error) if error.kind() == ErrorKind::NotFound => {
            return Ok(End {
                sum: None,
                len: 0,
                closed: true,
            });
        }
        found => found?,
    };
    let from = memory.map_or(0, |own| own.at);
    let mut bytes = Vec::new();
    let len = file.seek(SeekFrom::End(0))?;
    // 最後の1バイトは、覚えている行がなくても読む
    let start = from.min(len.saturating_sub(1));
    file.seek(SeekFrom::Start(start))?;
    file.read_to_end(&mut bytes)?;
    let all = lines(&bytes, start);
    // 1行も読めなければ、覚えている行がなくても、続けられない
    let known = memory.is_none_or(|own| {
        all.first()
            .is_none_or(|first| (own.at, &*own.sum) == (first.at, first.sum))
    });
    // 壊れた行の後を、その前の行の続きにすると、欠けたことが分からなくなる
    let known = known && ends_whole(&bytes);
    Ok(End {
        sum: all.last().filter(|_| known).map(|own| own.sum.to_owned()),
        len: start + bytes.len() as u64,
        closed: bytes.last().is_none_or(|own| *own == b'\n'),
    })
}

fn ends_whole(bytes: &[u8]) -> bool {
    let last = bytes.split_inclusive(|own| *own == b'\n').next_back();
    last.is_none_or(|own| !own.ends_with(b"\n") || !lines(own, 0).is_empty())
}

/// 読める行のすべて。途中で切れた行と、照合値の合わない行は除く。`from` は、`bytes` の初めの位置
pub(crate) fn lines(bytes: &[u8], from: u64) -> Vec<Line<'_>> {
    let (mut all, mut at) = (Vec::new(), from);
    for own in bytes.split_inclusive(|own| *own == b'\n') {
        let line = own.strip_suffix(b"\n").and_then(|own| {
            let (sum, rest) = str::from_utf8(own).ok()?.split_once(' ')?;
            let (prev, body) = rest.split_once(' ')?;
            let line = Line {
                at,
                sum,
                prev,
                body,
            };
            (sum == digest(rest.as_bytes())).then_some(line)
        });
        all.extend(line);
        at += own.len() as u64;
    }
    all
}

/// 書き足して、記憶装置に届ける。最後の行の位置と照合値を返す
fn append(folder: &Path, end: End, bodies: &[String]) -> io::Result<(u64, String)> {
    let backups = folder.join(FOLDER);
    fs::create_dir_all(&backups)?;
    let mut text = String::from(if end.closed { "" } else { "\n" });
    let (mut at, mut sum) = (0, end.sum.unwrap_or_else(none));
    for body in bodies {
        let rest = format!("{sum} {body}");
        (at, sum) = (end.len + text.len() as u64, digest(rest.as_bytes()));
        text += &format!("{sum} {rest}\n");
    }
    let path = backups.join(FILE);
    let mut file = File::options().append(true).create(true).open(path)?;
    #[cfg(test)]
    crate::stop::at("note:opened");
    file.write_all(text.as_bytes())?;
    #[cfg(test)]
    crate::stop::at("note:written");
    file.sync_all()?;
    if end.len == 0 {
        sync_folder(&backups)?;
        sync_folder(folder)?;
    }
    #[cfg(test)]
    crate::stop::at("note:synced");
    Ok((at, sum))
}

/// 前の行がないことを示す照合値
fn none() -> String {
    "0".repeat(64)
}

fn digest(bytes: &[u8]) -> String {
    let own = Sha256::digest(bytes);
    own.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// その場所で使い続けている記録かを見分ける値。パスそのものは残さない
fn place(folder: &Path) -> Result<String, StoreError> {
    let own = fs::canonicalize(folder)?;
    Ok(digest(own.as_os_str().as_encoded_bytes()))
}

pub(crate) fn random_id() -> Result<Ulid, StoreError> {
    let mut random = [0; 16];
    getrandom::fill(&mut random)
        .map_err(|_| StoreError::Internal("OSから乱数を得られない".into()))?;
    // ULIDは、一番上の桁が7まで
    Ok(Ulid::from_bits(u128::from_be_bytes(random)))
}
