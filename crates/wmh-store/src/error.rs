use std::fmt;

use wmh_rules::ids::ActorId;

/// 保存の側の断りと失敗。文に、渡された値、パス、記録の中身を入れない（WMH-17）
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StoreError {
    /// 待つ上限までに、鍵かDBが空かなかった（`busy`）
    Busy,
    /// DBがまだない。作れるのは `init` だけ（`unavailable`）
    Missing,
    /// DBはもうある（`init` を断る）
    AlreadyExists,
    /// DBの形が、この実行ファイルより新しい。何も書いていない（`unsupported`。WMH-38）
    NewerSchema { found: i64, known: u32 },
    /// 渡された位置が、今のDBのものではない。全体を読み直す（`resync`）
    Resync,
    /// 控えの後の記録がそろわず、戻すと、厳しくした公開範囲と消した本文が元に戻り得る（`blocked`。
    /// WMH-37）
    CannotReapply,
    /// 戻す人が、控えの中では管理者でない。戻した後に、誰の操作かを残せない（`not_permitted`）。
    /// 持つのは、控えの中の管理者
    NotAdminThen(Vec<ActorId>),
    /// DBかフォルダを開けない、読み書きできない（`unavailable`）
    Unavailable(String),
    /// 起こらないはずの失敗（`internal`）
    Internal(String),
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Busy => f.write_str("ほかの変更、控え、控えから戻す操作のどれかが終わらなかった"),
            Self::Missing => f.write_str("DBがまだない"),
            Self::AlreadyExists => f.write_str("DBはもうある"),
            Self::NewerSchema { found, known } => write!(
                f,
                "DBの形は第{found}版で、このWMHは第{known}版までしか扱えない"
            ),
            Self::Resync => f.write_str("渡された位置は、今のDBのものではない"),
            Self::CannotReapply => f.write_str(
                "控えの後の記録がそろわない。戻すと、控えの後に厳しくした公開範囲と、消した本文が、元に戻ることがある。承知の上なら続けられる",
            ),
            Self::NotAdminThen(_) => f.write_str(
                "控えを作ったときに、この人は管理者でなかった。そのときの管理者が戻す",
            ),
            Self::Unavailable(why) => write!(f, "DBを開けない（{why}）"),
            Self::Internal(why) => write!(f, "保存の中で失敗した（{why}）"),
        }
    }
}

impl std::error::Error for StoreError {}

impl From<std::io::Error> for StoreError {
    fn from(error: std::io::Error) -> Self {
        Self::Unavailable(format!("OS: {}", error.kind()))
    }
}

impl From<rusqlite::Error> for StoreError {
    fn from(error: rusqlite::Error) -> Self {
        use rusqlite::ErrorCode as Code;
        // SQLiteの文にはパスが入ることがあるので、番号だけを残す
        let why = match error.sqlite_extended_error_code() {
            Some(code) => format!("SQLite {code}"),
            None => return Self::Internal("SQLiteの使い方".into()),
        };
        match error.sqlite_error_code() {
            Some(Code::DatabaseBusy | Code::DatabaseLocked) => Self::Busy,
            Some(
                Code::CannotOpen
                | Code::NotADatabase
                | Code::DatabaseCorrupt
                | Code::SystemIoFailure
                | Code::PermissionDenied
                | Code::ReadOnly
                | Code::DiskFull
                | Code::FileLockingProtocolFailed,
            ) => Self::Unavailable(why),
            _ => Self::Internal(why),
        }
    }
}
