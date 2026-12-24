//! データの根元と、設定ファイルのフォルダ。OSごとの違いは、ここで解く（docs/detail.md 11章）。

use std::path::{Path, PathBuf};

use wmh_store::Places;

use crate::refusal::Refusal;

/// 環境変数の値。UTF-8でなければ断る
pub fn variable(name: &'static str) -> Result<Option<String>, Refusal> {
    match std::env::var_os(name).map(|own| own.into_string()) {
        None => Ok(None),
        Some(Ok(own)) => Ok(Some(own)),
        Some(Err(_)) => Err(bad_variable(name)),
    }
}

pub fn bad_variable(name: &str) -> Refusal {
    Refusal::invalid(format!("環境変数の値の形が違う: {name}"))
}

/// 引数か `WMH_DATA` で場所を渡されなければ、OSごとの環境変数から決める。変数がなければ断り、
/// 別の場所を推し量らない
pub fn places(data: Option<&str>) -> Result<Places, Refusal> {
    let data = match data {
        Some(own) => Some(absolute(own, "--data")?),
        None => given("WMH_DATA")?,
    };
    let config_dir = match given("WMH_CONFIG")? {
        Some(own) => own,
        None => usual("APPDATA", "XDG_CONFIG_HOME", ".config")?,
    };
    let default_root = match &data {
        // 使わない
        Some(own) => own.clone(),
        None => match usual("LOCALAPPDATA", "XDG_DATA_HOME", ".local/share") {
            // 設定ファイルが場所を決めるので、使わない。空の場所は、もし使われても断られる
            Err(_) if config_dir.join("cosmos.toml").exists() => PathBuf::new(),
            found => found?,
        },
    };
    Ok(Places {
        data,
        config_dir,
        default_root,
    })
}

/// 設定ファイルのフォルダを、`WMH_CONFIG` で渡されたか
pub fn config_is_given() -> Result<bool, Refusal> {
    Ok(given("WMH_CONFIG")?.is_some())
}

/// `init` では、環境変数と引数で、別の場所を渡すことを断る。片方を黙って捨てると、頼んだのと違う
/// 場所に、新しいDBを作るため
pub fn agree(data: Option<&str>) -> Result<(), Refusal> {
    match (data, given("WMH_DATA")?) {
        (Some(own), Some(env)) if Path::new(own) != env => Err(Refusal::invalid(
            "--data と WMH_DATA が、別の場所を指している",
        )),
        _ => Ok(()),
    }
}

fn given(name: &'static str) -> Result<Option<PathBuf>, Refusal> {
    let own = variable(name)?;
    own.map(|own| absolute(&own, name)).transpose()
}

fn absolute(path: &str, name: &str) -> Result<PathBuf, Refusal> {
    match Path::new(path).is_absolute() {
        true => Ok(path.into()),
        false => Err(Refusal::invalid(format!("絶対パスで渡す: {name}"))),
    }
}

/// OSごとの決まった場所
fn usual(windows: &'static str, xdg: &'static str, below_home: &str) -> Result<PathBuf, Refusal> {
    let folder = |name: &'static str| match std::env::var_os(name).map(PathBuf::from) {
        Some(own) if own.is_absolute() => Ok(own),
        _ => Err(Refusal::no_place(format!(
            "場所を決められない。環境変数に絶対パスがない: {name}"
        ))),
    };
    let base = if cfg!(windows) {
        folder(windows)?
    } else if cfg!(target_os = "macos") {
        folder("HOME")?.join("Library/Application Support")
    } else if std::env::var_os(xdg).is_some_and(|own| !own.is_empty()) {
        folder(xdg)?
    } else {
        folder("HOME")?.join(below_home)
    };
    Ok(base.join("cosmos"))
}
