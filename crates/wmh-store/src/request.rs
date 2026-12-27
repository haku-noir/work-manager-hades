//! 操作IDの照合と、返事。

use rusqlite::{Connection, OptionalExtension};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use wmh_rules::change::{Item, Warning};
use wmh_rules::ids::{ActorId, OpId, Ulid};
use wmh_rules::reject::{Reject, Stop};
use wmh_rules::{Reader, Request, changer};

use crate::codec::{broken, read_reply};
use crate::erasures::Erasure;
use crate::{CosmosFile, DbView, StoreError, Trouble};

/// 操作の名前と、入力の内容の照合値。送り直すときも同じでなければならない
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Input {
    operation: &'static str,
    digest: [u8; 32],
}

impl Input {
    /// `operation` は `project add` など。`content` には、対象、項目、読んだときの更新番号を入れる。
    /// 発端、経路、会話の値、秘密ではないと確かめた印は、送り直すときに変わり得るので入れない。
    /// 項目の並び順は問わない
    pub fn new(operation: &'static str, content: &Value) -> Self {
        Self {
            operation,
            digest: digest(content),
        }
    }
}

/// 操作IDと、二つの照合値。
///
/// `who` は、誰が、誰に見せるために、何をするか。文章は入らないので、文章を消去した後も残す
pub(crate) struct Key {
    pub op: OpId,
    pub who: [u8; 32],
    pub input: [u8; 32],
}

impl Key {
    /// 操作する人と読む相手の渡し方を、規則で確かめて作る。送り直しにも、変更してよい渡し方のときだけ、最初の返事を
    /// 渡す（WMH-40）
    pub fn of(view: &DbView, request: &Request, input: &Input) -> Result<Self, Stop<StoreError>> {
        let caller = changer(view, &request.given)?;
        let actor = caller.actor.map(|actor| actor.id);
        let (op, judge) = (request.op, request.decided_by);
        Ok(Self::new(op, actor, judge, &caller.reader, input))
    }

    /// `actor` と `reader` は、渡し方を規則で確かめた後のもの。最初の管理者を作るときは、
    /// 操作する人がまだいない
    pub fn new(
        op: OpId,
        actor: Option<ActorId>,
        decided_by: Option<ActorId>,
        reader: &Reader,
        input: &Input,
    ) -> Self {
        let id = |id: Option<ActorId>| id.map(|id| id.0.to_string());
        let reader = match reader {
            Reader::Human => "human".into(),
            Reader::Index | Reader::Within(_) => "index".into(),
            Reader::AnyAi => "ai".into(),
            Reader::Ai(provider) => format!("ai:{}", provider.as_str()),
        };
        // 判断した人を省いたのと、操作する人を挙げたのは、同じ
        let judge = id(decided_by.or(actor));
        Self {
            op,
            who: digest(&json!([input.operation, id(actor), judge, reader])),
            input: input.digest,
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
    /// 一緒に変わった、送れないものの件数。公開範囲を変える操作のほかでは0
    pub withheld: usize,
    pub grant: Option<Ulid>,
    pub warnings: Vec<Warning>,
    /// この呼び出しの間に、控えの場所で起きたこと。残さないので、再送では空
    pub troubles: Vec<Trouble>,
    /// `init` が `cosmos.toml` にしたこと。ほかの操作では `None`
    pub settings: Option<CosmosFile>,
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
    /// 短い文字列を消すのに、一覧で見た件数がないか、今の件数と違う
    Unconfirmed {
        count: u64,
    },
    /// 本文を消す操作で、読む相手が人ではない。一覧には、公開範囲によらず、すべての所が出る
    ReaderNotHuman,
    /// 控えが使用中で、中を見られない。持つのは、その場所。何も変えていない
    BackupInUse(String),
    /// 書き出す先に、もうファイルがある。何も書いていない
    FileExists,
    /// 消した理由に、消す本文が入っている
    ReasonHoldsIt,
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

/// 前に保存した操作の記録
pub(crate) struct Record {
    who: [u8; 32],
    /// 消去で消した後は `None`
    input: Option<[u8; 32]>,
    reply: String,
}

impl Record {
    pub fn find(conn: &Connection, op: OpId) -> Result<Option<Self>, StoreError> {
        let sql = "SELECT who, input, reply FROM requests WHERE op_id = ?1";
        let found = conn.query_row(sql, [op.0.to_string()], |row| {
            Ok(Self {
                who: row.get(0)?,
                input: row.get(1)?,
                reply: row.get(2)?,
            })
        });
        Ok(found.optional()?)
    }

    /// DBの記録を失い、控えの後の記録にだけ残っている操作
    pub fn of(own: &Erasure) -> Result<Self, StoreError> {
        Ok(Self {
            who: own.who()?,
            input: None,
            reply: own.reply.to_string(),
        })
    }

    /// 同じ操作の再送なら、最初の返事
    pub fn replay(&self, key: &Key) -> Result<Done, ChangeError> {
        let reply = read_reply(self.reply(key)?).ok_or_else(broken)?;
        Ok(Done::Replayed(reply))
    }

    /// 同じ操作の再送なら、残した返事の文
    pub fn reply(&self, key: &Key) -> Result<&str, ChangeError> {
        // 入力の照合値を消した操作は、同じ内容かを確かめられない。何も書かないので、最初の返事を返す
        if self.who != key.who || self.input.is_some_and(|own| own != key.input) {
            return Err(ChangeError::OpMismatch);
        }
        Ok(&self.reply)
    }
}
