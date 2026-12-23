//! 操作IDの照合と、返事。

use rusqlite::{Connection, OptionalExtension};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use wmh_rules::change::{Item, Warning};
use wmh_rules::ids::{ActorId, OpId, Ulid};
use wmh_rules::reject::{Reject, Stop};
use wmh_rules::{Reader, Request};

use crate::StoreError;
use crate::codec::{broken, read_reply};

/// 誰が、誰に見せるために、何をするか。送り直すときも同じでなければならない。
///
/// 文章は入らないので、この照合値は、文章を消去した後も残す
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Who {
    /// 操作の名前。`project add` など
    pub operation: &'static str,
    /// 操作する人。最初の管理者を作るときは、まだいない
    pub actor: Option<ActorId>,
    /// 判断した人。省けば、操作する人と同じ
    pub decided_by: Option<ActorId>,
    pub reader: Reader,
}

impl Who {
    /// 規則に渡すものから作る。環境変数と引数のどちらで渡しても、同じになる
    pub fn of(operation: &'static str, request: &Request) -> Self {
        let given = &request.given;
        let reader = given.reader_arg.as_ref().or(given.reader_env.as_ref());
        Self {
            operation,
            actor: given.actor_env.or(given.actor_arg),
            decided_by: request.decided_by,
            reader: reader.cloned().unwrap_or(Reader::AnyAi),
        }
    }

    fn content(&self) -> Value {
        let id = |id: Option<ActorId>| id.map(|id| id.0.to_string());
        let reader = match &self.reader {
            Reader::Human => "human".into(),
            Reader::Index => "index".into(),
            Reader::AnyAi => "ai".into(),
            Reader::Ai(provider) => format!("ai:{}", provider.as_str()),
        };
        json!([
            self.operation,
            id(self.actor),
            id(self.decided_by.or(self.actor)),
            reader
        ])
    }
}

/// 操作IDと、二つの照合値
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Key {
    pub(crate) op: OpId,
    pub(crate) who: [u8; 32],
    pub(crate) input: [u8; 32],
}

impl Key {
    /// `input` は、入力の内容。対象、項目、読んだときの更新番号を入れる。発端、経路、会話の値、
    /// 秘密ではないと確かめた印は、送り直すときに変わり得るので入れない。項目の並び順は問わない
    pub fn new(op: OpId, who: &Who, input: &Value) -> Self {
        Self {
            op,
            who: digest(&who.content()),
            input: digest(input),
        }
    }
}

fn digest(content: &Value) -> [u8; 32] {
    let mut content = content.clone();
    content.sort_all_objects();
    Sha256::digest(content.to_string()).into()
}

/// 操作の返事。再送には、残しておいた最初のものを返す
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reply {
    pub items: Vec<Item>,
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
    let sql = "SELECT who, input, reply FROM requests WHERE op_id = ?1";
    let found: Option<([u8; 32], Option<[u8; 32]>, String)> = conn
        .query_row(sql, [key.op.0.to_string()], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })
        .optional()?;
    Ok(match found {
        None => Seen::New,
        Some((who, ..)) if who != key.who => Seen::Different,
        Some((_, Some(input), _)) if input != key.input => Seen::Different,
        // 消去で入力の照合値を消した操作は、同じ内容かを確かめられない。何も書かないので、
        // 最初の返事を返す
        Some((.., reply)) => Seen::Same(read_reply(&reply).ok_or_else(broken)?),
    })
}
