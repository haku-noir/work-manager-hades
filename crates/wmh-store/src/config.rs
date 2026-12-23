//! データの根元と、設定ファイル（docs/detail.md 11章「場所と設定」）。

use std::fmt;
use std::fs::{self, File};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use toml::{Table, Value};

use crate::store::sync_folder;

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

/// データの根元。絶対パスであることを確かめたもの
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DataRoot(PathBuf);

impl DataRoot {
    pub fn new(path: PathBuf) -> Result<Self, ConfigError> {
        if path.is_absolute() {
            Ok(Self(path))
        } else {
            Err(ConfigError::NotAbsolute)
        }
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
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
    /// ファイルがなかったので、データの根元を書いて作った
    Created,
    /// 同じ場所が書いてあった
    Same,
}

impl CosmosFile {
    /// 返事に書く名前
    pub fn name(self) -> &'static str {
        match self {
            Self::Created => "created",
            Self::Same => "same",
        }
    }

    pub(crate) fn from_name(name: &str) -> Option<Self> {
        [Self::Created, Self::Same]
            .into_iter()
            .find(|own| own.name() == name)
    }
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
    /// `cosmos.toml` はあるのに、データの根元が書かれていない
    MissingRoot,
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
            Self::MissingRoot => write!(
                f,
                "{COSMOS} に {DATA_ROOT} がない。3製品で共に使うデータの根元を、絶対パスで書いてください"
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
pub fn data_root(places: &Places) -> Result<DataRoot, ConfigError> {
    let root = match &places.data {
        Some(given) => DataRoot(given.clone()),
        None => {
            configured_root(&places.config_dir)?.unwrap_or(DataRoot(places.default_root.clone()))
        }
    };
    DataRoot::new(root.0)
}

/// `init` のために、データの根元を決め、`cosmos.toml` がなければ書いて作る。
/// 今あるファイルは変えない。別の場所が書いてあれば断る
pub fn claim_data_root(places: &Places) -> Result<(DataRoot, CosmosFile), ConfigError> {
    if configured_root(&places.config_dir)?.is_none() {
        let root = data_root(places)?;
        if create_cosmos(&places.config_dir, &root)? {
            return Ok((root, CosmosFile::Created));
        }
        // 同時に、ほかの製品が先に作った。その場所と照らす
    }
    let configured = configured_root(&places.config_dir)?.ok_or(ConfigError::Unreadable(COSMOS))?;
    let root = data_root(places)?;
    if same_place(&configured.0, &root.0) {
        Ok((root, CosmosFile::Same))
    } else {
        Err(ConfigError::OtherPlace(configured.0))
    }
}

/// `wmh.toml` を読む。なければ初めの値
pub fn settings(config_dir: &Path) -> Result<Settings, ConfigError> {
    let mut settings = Settings::default();
    for (key, value) in table(WMH, &read(config_dir, WMH)?.unwrap_or_default())? {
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

/// `cosmos.toml` に書かれた場所。ファイルがなければ `None`
fn configured_root(config_dir: &Path) -> Result<Option<DataRoot>, ConfigError> {
    let Some(text) = read(config_dir, COSMOS)? else {
        return Ok(None);
    };
    match table(COSMOS, &text)?.remove(DATA_ROOT) {
        None => Err(ConfigError::MissingRoot),
        Some(Value::String(root)) => DataRoot::new(root.into()).map(Some),
        Some(_) => Err(bad_root()),
    }
}

fn bad_root() -> ConfigError {
    ConfigError::BadValue {
        file: COSMOS,
        key: DATA_ROOT,
    }
}

/// 書き方が違っても、同じフォルダなら真
fn same_place(a: &Path, b: &Path) -> bool {
    a == b || matches!((fs::canonicalize(a), fs::canonicalize(b)), (Ok(a), Ok(b)) if a == b)
}

/// 設定ファイルの中身。ファイルがなければ `None`。先頭のBOMは除く
fn read(config_dir: &Path, name: &'static str) -> Result<Option<String>, ConfigError> {
    match fs::read_to_string(config_dir.join(name)) {
        Ok(text) => Ok(Some(text.trim_start_matches('\u{feff}').to_owned())),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(_) => Err(ConfigError::Unreadable(name)),
    }
}

fn table(name: &'static str, text: &str) -> Result<Table, ConfigError> {
    text.parse().map_err(|_| ConfigError::Syntax(name))
}

/// データの根元だけを書いた `cosmos.toml` を作る。既にあれば、何も変えずに偽を返す。
///
/// 3製品が同じファイルを作るので、別の名前で書き終えてから、「なければ置く」を
/// 一回の操作（ハードリンク）で行う。書きかけの `cosmos.toml` は、誰からも見えない
fn create_cosmos(config_dir: &Path, root: &DataRoot) -> Result<bool, ConfigError> {
    let value = Value::from(root.0.to_str().ok_or_else(bad_root)?);
    let text = format!("{DATA_ROOT} = {value}\n");
    let unwritable = |_| ConfigError::Unwritable(COSMOS);
    fs::create_dir_all(config_dir).map_err(unwritable)?;
    let (mut file, written) = create_beside(config_dir).map_err(unwritable)?;
    let placed = file
        .write_all(text.as_bytes())
        .and_then(|()| file.sync_all())
        .and_then(|()| {
            #[cfg(test)]
            crate::stop::at("claim:written");
            let placed = fs::hard_link(&written, config_dir.join(COSMOS));
            #[cfg(test)]
            crate::stop::at("claim:placed");
            placed.and_then(|()| sync_folder(config_dir))
        });
    drop(file);
    // 自分が作ったもの。残っても害はないので、消せなくても結果は変えない
    let _ = fs::remove_file(&written);
    match placed {
        Ok(()) => Ok(true),
        Err(error) if error.kind() == ErrorKind::AlreadyExists => Ok(false),
        Err(error) => Err(unwritable(error)),
    }
}

/// まだない名前で、`cosmos.toml` の隣にファイルを作る。今あるファイルは変えない。
///
/// 番号は、プロセスの中で使い回さない。Windowsでは、ほかのスレッドが消している途中の名前で作ろうと
/// すると、「もうある」ではなく「書けない」と返り、本当に書けないフォルダと見分けられない
fn create_beside(config_dir: &Path) -> std::io::Result<(File, PathBuf)> {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let id = std::process::id();
    loop {
        let number = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = config_dir.join(format!("{COSMOS}.{id}-{number}.new"));
        match File::create_new(&path) {
            Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
            made => return Ok((made?, path)),
        }
    }
}
