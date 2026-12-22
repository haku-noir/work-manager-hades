//! 場所と設定（docs/detail.md 11章「場所と設定」）。

use std::fs;
use std::path::PathBuf;
use std::time::Duration;

use wmh_store::{ConfigError, CosmosFile, Places, Settings, claim_data_root, data_root, settings};

mod common;
use common::TempDir;

const COSMOS: &str = "cosmos.toml";
const WMH: &str = "wmh.toml";

/// 設定のフォルダはまだなく、渡された値もない
fn places(dir: &TempDir) -> Places {
    Places {
        data: None,
        config_dir: dir.join("config"),
        default_root: dir.join("default"),
    }
}

fn write(places: &Places, name: &str, text: &str) {
    fs::create_dir_all(&places.config_dir).unwrap();
    fs::write(places.config_dir.join(name), text).unwrap();
}

/// パスを、TOMLの加工しない文字列にする
fn literal(path: PathBuf) -> String {
    format!("'{}'", path.to_str().unwrap())
}

#[test]
fn data_root_is_looked_up_in_order() {
    let dir = TempDir::new("order");
    let mut places = places(&dir);
    assert_eq!(data_root(&places), Ok(dir.join("default")));

    write(&places, COSMOS, "other = 1\n");
    assert_eq!(data_root(&places), Ok(dir.join("default")));

    let text = format!("data_root = {}\n", literal(dir.join("shared")));
    write(&places, COSMOS, &text);
    assert_eq!(data_root(&places), Ok(dir.join("shared")));

    places.data = Some(dir.join("given"));
    assert_eq!(data_root(&places), Ok(dir.join("given")));
}

#[test]
fn a_wrong_cosmos_file_is_refused_instead_of_falling_back() {
    let dir = TempDir::new("wrong");
    let places = places(&dir);
    for (text, expected) in [
        ("data_root = 'relative/place'", ConfigError::NotAbsolute),
        ("data_root = ''", ConfigError::NotAbsolute),
        (
            "data_root = 3",
            ConfigError::BadValue {
                file: COSMOS,
                key: "data_root",
            },
        ),
        ("data_root = ", ConfigError::Syntax(COSMOS)),
    ] {
        write(&places, COSMOS, text);
        assert_eq!(data_root(&places), Err(expected.clone()), "{text}");
        assert_eq!(claim_data_root(&places), Err(expected), "{text}");
        let left = fs::read_to_string(places.config_dir.join(COSMOS)).unwrap();
        assert_eq!(left, text);
    }
}

#[test]
fn relative_given_place_is_refused() {
    let dir = TempDir::new("relative");
    let mut places = places(&dir);
    places.data = Some("relative".into());
    assert_eq!(data_root(&places), Err(ConfigError::NotAbsolute));
}

#[test]
fn claiming_writes_the_root_once_and_refuses_another_place() {
    let dir = TempDir::new("claim");
    let mut places = places(&dir);
    // 引用符と、Windowsでは区切りの「\」も、そのまま書いて読み戻せる
    places.data = Some(dir.join("架空の'\"場所"));
    let root = places.data.clone().unwrap();
    let claimed = claim_data_root(&places);
    assert_eq!(claimed, Ok((root.clone(), CosmosFile::Created)));
    let claimed = claim_data_root(&places);
    assert_eq!(claimed, Ok((root.clone(), CosmosFile::Same)));

    // 次からは、渡さなくても同じ場所になる
    places.data = None;
    assert_eq!(data_root(&places), Ok(root.clone()));

    let file = places.config_dir.join(COSMOS);
    let before = fs::read_to_string(&file).unwrap();
    places.data = Some(dir.join("another"));
    assert_eq!(claim_data_root(&places), Err(ConfigError::OtherPlace(root)));
    assert_eq!(fs::read_to_string(&file).unwrap(), before);
    assert_eq!(fs::read_dir(&places.config_dir).unwrap().count(), 1);
}

#[test]
fn claiming_keeps_what_other_products_wrote() {
    let dir = TempDir::new("keep");
    let places = places(&dir);
    let others = "# 共通の注記\nother = 1\n\n[product]\nname = 'x' # 注記\n";
    write(&places, COSMOS, &format!("\u{feff}{others}"));
    let claimed = claim_data_root(&places);
    assert_eq!(claimed, Ok((dir.join("default"), CosmosFile::Created)));
    assert_eq!(data_root(&places), Ok(dir.join("default")));
    let text = fs::read_to_string(places.config_dir.join(COSMOS)).unwrap();
    assert!(text.starts_with("data_root = ") && text.ends_with(others));
}

#[test]
fn settings_have_defaults_and_can_be_changed() {
    let dir = TempDir::new("settings");
    let places = places(&dir);
    let seconds = Duration::from_secs_f64;
    let with = |lock, interval| {
        Ok(Settings {
            lock_wait: seconds(lock),
            changes_interval: seconds(interval),
        })
    };
    assert_eq!(settings(&places.config_dir), with(5.0, 0.5));
    for (text, expected) in [
        ("", with(5.0, 0.5)),
        ("lock_wait_seconds = 12", with(12.0, 0.5)),
        ("lock_wait_seconds = 0", with(0.0, 0.5)),
        ("changes_interval_seconds = 0.25", with(5.0, 0.25)),
    ] {
        write(&places, WMH, text);
        assert_eq!(settings(&places.config_dir), expected, "{text}");
    }
}

#[test]
fn wrong_settings_are_refused() {
    let dir = TempDir::new("wrong-settings");
    let places = places(&dir);
    let bad = |key| ConfigError::BadValue { file: WMH, key };
    for (text, expected) in [
        ("lock_wait_seconds = -1", bad("lock_wait_seconds")),
        ("lock_wait_seconds = '5'", bad("lock_wait_seconds")),
        ("lock_wait_seconds = nan", bad("lock_wait_seconds")),
        ("lock_wait_seconds = 1e300", bad("lock_wait_seconds")),
        (
            "changes_interval_seconds = 0",
            bad("changes_interval_seconds"),
        ),
        ("data_root = 'C:/x'", ConfigError::UnknownKey(WMH)),
        ("lock_wait_seconds 5", ConfigError::Syntax(WMH)),
    ] {
        write(&places, WMH, text);
        assert_eq!(settings(&places.config_dir), Err(expected), "{text}");
    }
}
