//! データの根元と、設定ファイル（docs/detail.md 11章「場所と設定」）。

use std::fmt;
use std::fs::{self, File};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use toml::{Table, Value};

/// 3製品に共通の設定ファイル
const COSMOS: &str = "cosmos.toml";
const DATA_ROOT: &str = "data_root";
/// WMHの設定ファイル
const WMH: &str = "wmh.toml";
const LOCK_WAIT: &str = "lock_wait_seconds";
const CHANGES_INTERVAL: &str = "changes_interval_seconds";

/// 設定できる秒数の上限
pub(crate) const MAX_WAIT: Duration = Duration::from_secs(3600);
/// 変化を見る間隔の下限。0にすると、休まずに見続けてしまう
const MIN_INTERVAL: Duration = Duration::from_millis(50);

/// 場所を決めるもの。環境変数とOSの違いは、呼ぶ側が解いて渡す
#[derive(Debug, Clone)]
pub struct Places {
    /// 引数か環境変数で渡された、データの根元
    pub data: Option<PathBuf>,
    /// 設定ファイルを置くフォルダ
    pub config_dir: PathBuf,
    /// OSごとの決まった、データの根元
    pub default_root: PathBuf,
}

/// `wmh.toml` の設定
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    /// 鍵を待つ上限
    pub lock_wait: Duration,
    /// `changes --wait` で、変化を見る間隔
    pub changes_interval: Duration,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            lock_wait: Duration::from_secs(5),
            changes_interval: Duration::from_millis(500),
        }
    }
}

/// `claim_data_root` が `cosmos.toml` にしたこと
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CosmosFile {
    /// データの根元を書いた
    Created,
    /// 同じ場所が書いてあった
    Same,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfigError {
    Unreadable(&'static str),
    Unwritable(&'static str),
    Syntax(&'static str),
    BadValue {
        file: &'static str,
        key: &'static str,
    },
    UnknownKey(&'static str),
    /// データの根元が、絶対パスでない
    NotAbsolute,
    /// `cosmos.toml` に、別の場所が書いてある
    OtherPlace(PathBuf),
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unreadable(file) => write!(f, "{file} を読めない"),
            Self::Unwritable(file) => write!(f, "{file} を書けない"),
            Self::Syntax(file) => write!(f, "{file} がTOMLの形になっていない"),
            Self::BadValue { file, key } => write!(f, "{file} の {key} の値が正しくない"),
            Self::UnknownKey(file) => write!(
                f,
                "{file} に知らない設定がある。書けるのは {LOCK_WAIT} と {CHANGES_INTERVAL}"
            ),
            Self::NotAbsolute => f.write_str("データの根元は、絶対パスで書く"),
            Self::OtherPlace(root) => write!(
                f,
                "データの根元は、{COSMOS} で {} に決まっている",
                root.display()
            ),
        }
    }
}

impl std::error::Error for ConfigError {}

/// データの根元。渡された値、`cosmos.toml`、OSごとの場所の順に見る
pub fn data_root(places: &Places) -> Result<PathBuf, ConfigError> {
    let root = match &places.data {
        Some(given) => given.clone(),
        None => configured_root(&places.config_dir)?.unwrap_or_else(|| places.default_root.clone()),
    };
    absolute(root)
}

/// `init` のために、データの根元を決め、`cosmos.toml` になければ書く。
/// 別の場所が書いてあれば断る。ほかの製品が書いたものは変えない
pub fn claim_data_root(places: &Places) -> Result<(PathBuf, CosmosFile), ConfigError> {
    let configured = configured_root(&places.config_dir)?;
    let root = data_root(places)?;
    match configured {
        Some(other) if !same_place(&other, &root) => Err(ConfigError::OtherPlace(other)),
        Some(_) => Ok((root, CosmosFile::Same)),
        None => {
            write_root(&places.config_dir, &root)?;
            Ok((root, CosmosFile::Created))
        }
    }
}

/// `wmh.toml` を読む。なければ初めの値
pub fn settings(config_dir: &Path) -> Result<Settings, ConfigError> {
    let mut settings = Settings::default();
    for (key, value) in table(WMH, &read(config_dir, WMH)?)? {
        let (key, least, target) = match key.as_str() {
            LOCK_WAIT => (LOCK_WAIT, Duration::ZERO, &mut settings.lock_wait),
            CHANGES_INTERVAL => (
                CHANGES_INTERVAL,
                MIN_INTERVAL,
                &mut settings.changes_interval,
            ),
            _ => return Err(ConfigError::UnknownKey(WMH)),
        };
        *target = seconds(&value)
            .filter(|found| (least..=MAX_WAIT).contains(found))
            .ok_or(ConfigError::BadValue { file: WMH, key })?;
    }
    Ok(settings)
}

fn seconds(value: &Value) -> Option<Duration> {
    let number = match value {
        Value::Integer(n) => return u64::try_from(*n).ok().map(Duration::from_secs),
        Value::Float(n) => *n,
        _ => return None,
    };
    Duration::try_from_secs_f64(number).ok()
}

fn configured_root(config_dir: &Path) -> Result<Option<PathBuf>, ConfigError> {
    match table(COSMOS, &read(config_dir, COSMOS)?)?.remove(DATA_ROOT) {
        None => Ok(None),
        Some(Value::String(root)) => absolute(root.into()).map(Some),
        Some(_) => Err(bad_root()),
    }
}

fn bad_root() -> ConfigError {
    ConfigError::BadValue {
        file: COSMOS,
        key: DATA_ROOT,
    }
}

fn absolute(root: PathBuf) -> Result<PathBuf, ConfigError> {
    if root.is_absolute() {
        Ok(root)
    } else {
        Err(ConfigError::NotAbsolute)
    }
}

/// 書き方が違っても、同じフォルダなら真
fn same_place(a: &Path, b: &Path) -> bool {
    a == b || matches!((fs::canonicalize(a), fs::canonicalize(b)), (Ok(a), Ok(b)) if a == b)
}

/// 設定ファイルの中身。ファイルがなければ空。先頭のBOMは除く
fn read(config_dir: &Path, name: &'static str) -> Result<String, ConfigError> {
    match fs::read_to_string(config_dir.join(name)) {
        Ok(text) => Ok(text.trim_start_matches('\u{feff}').to_owned()),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(String::new()),
        Err(_) => Err(ConfigError::Unreadable(name)),
    }
}

fn table(name: &'static str, text: &str) -> Result<Table, ConfigError> {
    text.parse().map_err(|_| ConfigError::Syntax(name))
}

/// `cosmos.toml` の先頭に、データの根元の行を足す。今ある中身は、注記も含めてそのまま残す。
/// 途中で落ちても半端なファイルが残らないよう、別の名前で書いてから入れ替える
fn write_root(config_dir: &Path, root: &Path) -> Result<(), ConfigError> {
    let value = Value::from(root.to_str().ok_or_else(bad_root)?);
    let rest = read(config_dir, COSMOS)?;
    let new = config_dir.join(format!("{COSMOS}.{}.new", std::process::id()));
    let write = || {
        fs::create_dir_all(config_dir)?;
        let mut file = File::create(&new)?;
        file.write_all(format!("{DATA_ROOT} = {value}\n{rest}").as_bytes())?;
        file.sync_all()?;
        drop(file);
        fs::rename(&new, config_dir.join(COSMOS))
    };
    write().map_err(|_| {
        // 残っても害はないので、消せなくても元の失敗を伝える
        let _ = fs::remove_file(&new);
        ConfigError::Unwritable(COSMOS)
    })
}
