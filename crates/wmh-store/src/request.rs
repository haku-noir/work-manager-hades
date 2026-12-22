//! 操作IDの照合と、返事。

use rusqlite::{Connection, OptionalExtension};
use serde_json::Value;
use sha2::{Digest, Sha256};
use wmh_rules::change::{Item, Warning};
use wmh_rules::ids::{OpId, Ulid};
use wmh_rules::reject::{Reject, Stop};

use crate::StoreError;
use crate::codec::{broken, read_reply};

/// 操作IDと、入力の照合値
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Key {
    pub(crate) op: OpId,
    pub(crate) digest: [u8; 32],
}

impl Key {
    /// `content` には、操作の名前、対象、入力、操作する人、判断した人、読む相手、読んだときの
    /// 更新番号を入れる。発端、経路、会話の値、秘密ではないと確かめた印は、送り直すときに
    /// 変わり得るので入れない。項目の並び順は問わない
    pub fn new(op: OpId, content: &Value) -> Self {
        let mut content = content.clone();
        content.sort_all_objects();
        let digest = Sha256::digest(content.to_string()).into();
        Self { op, digest }
    }
}

/// 操作の返事。再送には、残しておいた最初のものを返す
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reply {
    pub items: Vec<Item>,
    pub withheld: u32,
    pub grant: Option<Ulid>,
    pub warnings: Vec<Warning>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Done {
    /// 今回、保存した
    Applied(Reply),
    /// 前に保存してあった。何も変えていない（WMH-10）
    Replayed(Reply),
}

/// 変更できなかった理由。どれも、何も変えていない。
///
/// ただし、`Store` の `Unavailable` では、確定できたかが分からないことがある。同じ操作IDで
/// 送り直せば、確定していれば最初の返事が、していなければ今回の結果が返る
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChangeError {
    /// 規則が断った
    Refused(Reject),
    /// 同じ操作IDが、違う内容で使われている（WMH-10）
    OpMismatch,
    Store(StoreError),
}

impl From<StoreError> for ChangeError {
    fn from(error: StoreError) -> Self {
        Self::Store(error)
    }
}

impl From<Stop<StoreError>> for ChangeError {
    fn from(stop: Stop<StoreError>) -> Self {
        match stop {
            Stop::Reject(reject) => Self::Refused(reject),
            Stop::Read(error) => Self::Store(error),
            Stop::Broken(why) => Self::Store(StoreError::Internal(why.into())),
        }
    }
}

/// 操作IDの記録との照合
pub(crate) enum Seen {
    New,
    Same(Reply),
    Different,
}

pub(crate) fn seen(conn: &Connection, key: &Key) -> Result<Seen, StoreError> {
    let sql = "SELECT digest, reply FROM requests WHERE op_id = ?1";
    let found: Option<(Option<[u8; 32]>, String)> = conn
        .query_row(sql, [key.op.0.to_string()], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })
        .optional()?;
    Ok(match found {
        None => Seen::New,
        Some((Some(digest), _)) if digest != key.digest => Seen::Different,
        // 照合値を消した操作は、同じ内容かを確かめられない。何も書かないので、最初の返事を返す
        Some((_, reply)) => Seen::Same(read_reply(&reply).ok_or_else(broken)?),
    })
}
