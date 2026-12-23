//! 場所と設定（docs/detail.md 11章「場所と設定」）。

use std::fs;
use std::path::PathBuf;
use std::sync::Barrier;
use std::time::Duration;

use wmh_store::{
    ConfigError, CosmosFile, DataRoot, Places, Settings, claim_data_root, data_root, settings,
};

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

fn root(path: PathBuf) -> DataRoot {
    DataRoot::new(path).unwrap()
}

/// パスを、TOMLの加工しない文字列にする
fn literal(path: PathBuf) -> String {
    format!("'{}'", path.to_str().unwrap())
}

#[test]
fn data_root_is_looked_up_in_order() {
    let dir = TempDir::new("order");
    let mut places = places(&dir);
    assert_eq!(data_root(&places), Ok(root(dir.join("default"))));

    let shared = literal(dir.join("shared"));
    let text = format!("# 共通の注記\ndata_root = {shared}\nother = 1\n[product]\nname = 'x'\n");
    write(&places, COSMOS, &text);
    assert_eq!(data_root(&places), Ok(root(dir.join("shared"))));

    places.data = Some(dir.join("given"));
    assert_eq!(data_root(&places), Ok(root(dir.join("given"))));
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
        // 製品がこの形を作ることはないので、補わずに、人に書いてもらう
        ("", ConfigError::MissingRoot),
        ("other = 1", ConfigError::MissingRoot),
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
    let made = DataRoot::new("relative".into());
    assert_eq!(made, Err(ConfigError::NotAbsolute));
}

#[test]
fn claiming_writes_the_root_once_and_refuses_another_place() {
    let dir = TempDir::new("claim");
    let mut places = places(&dir);
    // 引用符と、Windowsでは区切りの「\」も、そのまま書いて読み戻せる
    places.data = Some(dir.join("架空の'\"場所"));
    let given = root(places.data.clone().unwrap());
    let claimed = claim_data_root(&places);
    assert_eq!(claimed, Ok((given.clone(), CosmosFile::Created)));
    let claimed = claim_data_root(&places);
    assert_eq!(claimed, Ok((given.clone(), CosmosFile::Same)));

    // 次からは、渡さなくても同じ場所になる
    places.data = None;
    assert_eq!(data_root(&places), Ok(given.clone()));

    let file = places.config_dir.join(COSMOS);
    let before = fs::read_to_string(&file).unwrap();
    places.data = Some(dir.join("another"));
    let other = ConfigError::OtherPlace(given.path().to_owned());
    assert_eq!(claim_data_root(&places), Err(other));
    assert_eq!(fs::read_to_string(&file).unwrap(), before);
    assert_eq!(fs::read_dir(&places.config_dir).unwrap().count(), 1);
}

/// 3製品が同時に作っても、書けるのは一つだけで、ほかは書かれた場所と照らす
#[test]
fn only_one_place_wins_when_claimed_at_the_same_time() {
    const RIVALS: usize = 4;
    for round in 0..10 {
        let dir = TempDir::new("rivals");
        let start = Barrier::new(RIVALS);
        let claims: Vec<_> = std::thread::scope(|scope| {
            let rivals: Vec<_> = (0..RIVALS)
                .map(|n| {
                    let mut places = places(&dir);
                    places.data = Some(dir.join(format!("place-{n}")));
                    let start = &start;
                    scope.spawn(move || {
                        start.wait();
                        claim_data_root(&places)
                    })
                })
                .collect();
            rivals.into_iter().map(|r| r.join().unwrap()).collect()
        });

        let places = places(&dir);
        let winner = data_root(&places).unwrap();
        let won = Ok((winner.clone(), CosmosFile::Created));
        let lost = Err(ConfigError::OtherPlace(winner.path().to_owned()));
        assert_eq!(claims.iter().filter(|c| **c == won).count(), 1, "{round}");
        let refused = claims.iter().filter(|c| **c == lost).count();
        assert_eq!(refused, RIVALS - 1, "{round}: {claims:?}");
        assert_eq!(fs::read_dir(&places.config_dir).unwrap().count(), 1);
    }
}

/// 同じ名前のファイルが先にあっても、上書きも削除もしない
#[test]
fn claiming_leaves_files_it_did_not_make() {
    let dir = TempDir::new("leftover");
    let places = places(&dir);
    let id = std::process::id();
    // 番号は、この試験のプロセスの中で増え続けるので、使われうる番号のすべてに置く
    let names: Vec<_> = (0..300).map(|n| format!("{COSMOS}.{id}-{n}.new")).collect();
    for name in &names {
        write(&places, name, "ほかの誰かの中身");
    }
    let claimed = claim_data_root(&places);
    let expected = root(dir.join("default"));
    assert_eq!(claimed, Ok((expected, CosmosFile::Created)));
    for name in &names {
        let left = fs::read_to_string(places.config_dir.join(name));
        assert_eq!(left.unwrap(), "ほかの誰かの中身");
    }
    assert_eq!(fs::read_dir(&places.config_dir).unwrap().count(), 301);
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
    let root = format!("data_root = {}", literal(dir.join("x")));
    for (text, expected) in [
        ("lock_wait_seconds = -1", bad("lock_wait_seconds")),
        ("lock_wait_seconds = '5'", bad("lock_wait_seconds")),
        ("lock_wait_seconds = nan", bad("lock_wait_seconds")),
        ("lock_wait_seconds = 1e300", bad("lock_wait_seconds")),
        (
            "changes_interval_seconds = 0",
            bad("changes_interval_seconds"),
        ),
        (&*root, ConfigError::UnknownKey(WMH)),
        ("lock_wait_seconds 5", ConfigError::Syntax(WMH)),
    ] {
        write(&places, WMH, text);
        assert_eq!(settings(&places.config_dir), Err(expected), "{text}");
    }
}
