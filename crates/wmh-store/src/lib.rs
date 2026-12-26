//! 保存と読み出し、控えと復元を受け持つ部品。
//!
//! 環境変数は読まない。場所は、呼ぶ側が値で渡す。

#![forbid(unsafe_code)]

mod apply;
mod backup;
mod changes;
mod codec;
mod config;
mod erasures;
mod error;
mod export;
mod listed;
mod lock;
mod notes;
mod redact;
mod request;
mod restore;
mod schema;
mod show;
mod store;
mod uses;
mod view;
mod waiting;

#[cfg(test)]
#[path = "../tests/common/mod.rs"]
mod common;
#[cfg(test)]
mod stop;
#[cfg(test)]
mod tests;

pub use backup::{Backup, Backups, Trouble};
pub use changes::{Changes, Position, Recorded, Shown};
pub use config::{
    ConfigError, CosmosFile, DataRoot, Places, Settings, claim_data_root, data_root, settings,
};
pub use error::StoreError;
pub use export::Exported;
pub use listed::Listed;
pub use redact::{ERASED, Outside, OutsideKind, Place, Redacted, What, Words};
pub use request::{ChangeError, Done, Input, Reply};
pub use restore::{Database, Preview, Restored, Source};
pub use show::{Achieved, DocText, Integrated};
pub use store::Store;
pub use uses::{Use, Used};
pub use view::DbView;

/// DBの形の版
pub const SCHEMA_VERSION: u32 = 1;
