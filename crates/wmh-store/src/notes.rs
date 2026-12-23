//! 控えの後の記録（docs/detail.md 12章）。DBが読めなくなっても、控えから戻すときに、使った番号と、
//! 厳しくした公開範囲を失わないよう、DBに確定する前に、控えの場所のファイルに書き足す（WMH-36、37）。
//!
//! 1件を1行に書く。行は `<照合値> <前の行の照合値> <JSON>` で、照合値は、残りの二つから作る。途中で
//! 切れた行があっても、ほかの行は一つずつ確かめて読める。DBは、最後に書いた行の場所と照合値を覚え、
//! そこにその行がなければ、記録が失われたか、別に進んだ写しに替わったとみなし、前の行のない行から
//! 続ける。前からある行は、消さず、書き換えない。

use std::fs::{self, File};
use std::io::{self, ErrorKind, Read, Seek, SeekFrom, Write};
use std::path::Path;

use rusqlite::{OptionalExtension, Transaction};
use serde_json::json;
use sha2::{Digest, Sha256};
use wmh_rules::ids::{Time, Ulid};
use wmh_rules::refs::Obj;
use wmh_rules::{Ai, Audience, External, Permission};

use crate::StoreError;
use crate::codec::{ai_value, broken, number};
use crate::store::sync_folder;

/// 控えと、控えの後の記録を置くフォルダ。DBの隣に作る
const FOLDER: &str = "backups";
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
/// 番号が上限を超えるのに、先の上限を書けなければ断る。厳しくしたことを書けなければ、足りない分を
/// DBに覚えて真を返す。覚えた分は、次の操作で足す
pub(crate) fn note(
    tx: &Transaction,
    folder: &Path,
    at: Time,
    effect: &Effect,
) -> Result<bool, StoreError> {
    let (memory, at) = (Memory::read(tx)?, number(at.0)?);
    let mut told: Vec<String> = tx
        .prepare("SELECT body FROM unsaid ORDER BY no")?
        .query_map([], |row| row.get(0))?
        .collect::<Result<_, _>>()?;
    let new = effect.shut.iter().map(|(obj, own)| {
        let external = own.external.name();
        json!({"kind": "shut", "obj": obj.to_string(), "ai": ai_value(&own.ai),
               "external": external, "at": at})
    });
    let known = told.len();
    told.extend(new.map(|own| own.to_string()));

    let path = folder.join(FOLDER).join(FILE);
    let end = find(&path, memory.as_ref());
    let here = place(folder)?;
    let old = memory.as_ref().map_or(0, |own| own.top);
    let kept = memory.is_some_and(|own| own.place == here)
        && !end.as_ref().is_ok_and(|end| end.sum.is_none());
    let beyond = u64::from(effect.top) > old;
    let mut top = old;
    while top < u64::from(effect.top) {
        top += STEP;
    }
    let mut bodies = Vec::new();
    if beyond || !kept {
        let mut limit = json!({"kind": "limit", "top": top, "place": here, "at": at});
        if end.as_ref().is_ok_and(|end| end.sum.is_none()) {
            // 失われた記録と同じ行を、もう一度作らない
            limit["id"] = random_id()?.to_string().into();
        }
        bodies.push(limit.to_string());
    }
    bodies.extend(told.iter().cloned());
    if bodies.is_empty() {
        return Ok(false);
    }
    match end.and_then(|end| append(folder, end, &bodies)) {
        Ok((at, sum)) => {
            tx.execute(
                "INSERT INTO notes(one, at, sum, top, place) VALUES (1, ?1, ?2, ?3, ?4)
                 ON CONFLICT(one) DO UPDATE SET at = ?1, sum = ?2, top = ?3, place = ?4",
                (number(at)?, sum, number(top)?, here),
            )?;
            tx.execute("DELETE FROM unsaid", [])?;
            Ok(false)
        }
        Err(_) if beyond => Err(StoreError::Unavailable(
            "使ってよい番号の上限を、控えの場所に書けない".into(),
        )),
        Err(_) => {
            for body in &told[known..] {
                tx.execute("INSERT INTO unsaid(body) VALUES (?1)", [body])?;
            }
            Ok(!told.is_empty())
        }
    }
}

impl Memory {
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
    let known = match (memory, all.first()) {
        (Some(own), Some(first)) => (own.at, &*own.sum) == (first.at, first.sum),
        (Some(_), None) => false,
        (None, _) => true,
    };
    Ok(End {
        sum: all.last().filter(|_| known).map(|own| own.sum.to_owned()),
        len: start + bytes.len() as u64,
        closed: bytes.last().is_none_or(|own| *own == b'\n'),
    })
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

fn random_id() -> Result<Ulid, StoreError> {
    let mut random = [0; 16];
    getrandom::fill(&mut random)
        .map_err(|_| StoreError::Internal("OSから乱数を得られない".into()))?;
    // ULIDは、一番上の桁が7まで
    Ok(Ulid::from_bits(u128::from_be_bytes(random)))
}

/// `before` から `after` への変化で、新しく送れなくなった分だけの値。なければ `None`。緩んだ分と、
/// 前から送れなかった分は含めない。含めると、戻すときに、人が緩めたものまで厳しくなる
pub(crate) fn newly_shut(before: &Audience, after: &Audience) -> Option<Audience> {
    fn shut<T: Ord>(before: T, after: T, open: T) -> T {
        if after < before { after } else { open }
    }
    let of = |ai: &Ai, name| {
        let mut own = ai.exceptions().filter(|own| own.0 == name);
        own.next().map_or(ai.all(), |own| own.1)
    };
    let both = before.ai.exceptions().chain(after.ai.exceptions());
    let except = both.map(|(name, _)| {
        let [before, after] = [before, after].map(|own| of(&own.ai, name));
        (name.clone(), shut(before, after, Permission::Allow))
    });
    let all = shut(before.ai.all(), after.ai.all(), Permission::Allow);
    let own = Audience {
        ai: Ai::new(all, except.collect()),
        external: shut(before.external, after.external, External::Public),
    };
    let nothing = Audience {
        ai: Ai::new(Permission::Allow, [].into()),
        external: External::Public,
    };
    (own != nothing).then_some(own)
}
