//! 保存と読み出し、控えと復元を受け持つ部品。
//!
//! 環境変数は読まない。場所は、呼ぶ側が値で渡す。

#![forbid(unsafe_code)]

mod config;

pub use config::{ConfigError, CosmosFile, Places, Settings, claim_data_root, data_root, settings};

/// DBの形の版
pub const SCHEMA_VERSION: u32 = 1;
