//! 使い始めと、写した道具の版の確認（G10）。

use crate::git::{self, Objects};
use crate::scan;
use std::path::{Path, PathBuf};
use std::process::Stdio;

/// この道具をビルドしたソース。
const SOURCES: [(&str, &str); 6] = [
    ("Cargo.toml", include_str!("../Cargo.toml")),
    ("src/lib.rs", include_str!("lib.rs")),
    ("src/main.rs", include_str!("main.rs")),
    ("src/git.rs", include_str!("git.rs")),
    ("src/scan.rs", include_str!("scan.rs")),
    ("src/install.rs", include_str!("install.rs")),
];

const AGAIN: &str =
    "cargo run --manifest-path tools/repo-guard/Cargo.toml -- install --words <語の一覧>";

/// 索引の道具のソースが、写した道具のソースと同じか確かめる（G10）。
pub fn check_version() -> Result<(), String> {
    let mut objects = Objects::open()?;
    let (mut matched, mut differs) = (0, false);
    for entry in scan::index()? {
        let Some(rest) = entry.path.strip_prefix("tools/repo-guard/") else {
            continue;
        };
        if rest != "Cargo.toml" && rest != "build.rs" && !rest.starts_with("src/") {
            continue;
        }
        let staged = String::from_utf8_lossy(&objects.get(&entry.oid)?).replace('\r', "");
        let same = |(path, text): &(&str, &str)| *path == rest && text.replace('\r', "") == staged;
        differs |= !SOURCES.iter().any(same);
        matched += 1;
    }
    match !differs && matched == SOURCES.len() {
        true => Ok(()),
        false => Err(format!(
            "写した道具の版が、索引の道具のソースと違う。入れ直す: {AGAIN}"
        )),
    }
}

/// `dir` が属するリポジトリの、共通の `.git`。
fn common_dir(dir: &Path) -> Option<PathBuf> {
    let args = ["rev-parse", "--path-format=absolute", "--git-common-dir"];
    let mut command = git::command(&[&["-C", dir.to_str()?], &args[..]].concat());
    command.env_remove("GIT_DIR").env_remove("GIT_COMMON_DIR");
    let out = command.stderr(Stdio::null()).output().ok()?;
    let path = String::from_utf8(out.stdout).ok()?;
    let found = Path::new(path.trim_end_matches(['\r', '\n']));
    found.canonicalize().ok().filter(|_| out.status.success())
}

/// Git は、実行権のないフックを黙って飛ばす。
fn runnable(hook: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        hook.metadata()
            .is_ok_and(|m| m.permissions().mode() & 0o111 != 0)
    }
    #[cfg(not(unix))]
    {
        hook.is_file()
    }
}

pub fn install(words: &str) -> Result<(), String> {
    let top = PathBuf::from(git::line(&["rev-parse", "--show-toplevel"])?);
    let hooks = top.join(".githooks");
    if !["pre-commit", "commit-msg"]
        .iter()
        .all(|h| runnable(&hooks.join(h)))
        || !hooks.join("guard.sh").is_file()
    {
        return Err(".githooks のフックがないか、実行できない".into());
    }
    let words = std::path::absolute(words).map_err(|_| "語の一覧を読めない")?;
    let words = words.to_str().ok_or("語の一覧の場所が UTF-8 でない")?;
    scan::read_words(words)?;
    // 作業フォルダ、ほかの worktree、.git の中は、どれもリポジトリの中。
    let real = |p: &Path| p.canonicalize().map_err(|_| "場所を確かめられない");
    let (list, top) = (real(Path::new(words))?, real(&top)?);
    if list.starts_with(&top) || list.parent().and_then(common_dir) == common_dir(&top) {
        return Err("語の一覧は、リポジトリの中に置けない".into());
    }

    let copy = |_| "道具を .git の中へ写せない".to_string();
    let dir = PathBuf::from(git::line(&["rev-parse", "--git-common-dir"])?).join("repo-guard");
    std::fs::create_dir_all(&dir).map_err(copy)?;
    let to = dir.join(format!("repo-guard{}", std::env::consts::EXE_SUFFIX));
    let from = std::env::current_exe().map_err(copy)?;
    if from.canonicalize().ok() != to.canonicalize().ok() {
        std::fs::copy(from, to).map_err(copy)?;
    }

    let settings = [("repoguard.words", words), ("core.hooksPath", ".githooks")];
    for (key, value) in settings {
        let mut command = git::command(&["config", "--local", key, value]);
        // Git の失敗の文には絶対パスが出る（G8）。
        let status = command.stdout(Stdio::null()).stderr(Stdio::null()).status();
        if !status.is_ok_and(|s| s.success()) {
            return Err("Git の設定を書けない".into());
        }
    }
    // worktree の設定や環境変数が上書きしていれば、フックは期待どおりに動かない。
    for (key, value) in settings {
        if git::config(key)?.as_deref() != Some(value) {
            return Err(format!("効いている {key} が、書いた値と違う"));
        }
    }
    Ok(())
}
