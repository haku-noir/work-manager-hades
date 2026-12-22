//! 終了コード：0＝問題なし、1＝見つかった、2＝調べられなかった。

mod git;
mod install;
mod scan;

use scan::Target;
use std::process::ExitCode;

const USAGE: &str = "使い方: repo-guard staged | message <ファイル> | tree [<コミット>] | history \
    | install --words <ファイル>（調べる命令には --without-words --without-identity を足せる）";

fn run(mut args: Vec<String>) -> Result<Vec<String>, String> {
    let mut flag = |name: &str| {
        let before = args.len();
        args.retain(|a| a != name);
        args.len() != before
    };
    let installed = flag("--installed");
    let without_words = flag("--without-words");
    let without_identity = flag("--without-identity");
    let target = match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["staged"] => Target::Staged,
        ["message", file] => Target::Message(file.into()),
        ["tree"] => Target::Tree("HEAD".into()),
        ["tree", rev] => Target::Tree(rev.into()),
        ["history"] => Target::History,
        ["install", "--words", file] => return install::install(file).map(|()| Vec::new()),
        _ => return Err(USAGE.into()),
    };
    if installed {
        install::check_version()?;
    }
    if without_words {
        eprintln!("repo-guard: 語の一覧の検査を省いた（--without-words）");
    }
    if without_identity {
        eprintln!("repo-guard: 作者のアドレスの照合を省いた（--without-identity）");
    }
    Ok(scan::run(target, without_words, without_identity)?.findings)
}

fn main() -> ExitCode {
    // 内部の失敗の説明には中身が混じり得るので、出さずに 2 で終える。
    std::panic::set_hook(Box::new(|_| {
        eprintln!("repo-guard: 調べられない: 内部の失敗");
        std::process::exit(2);
    }));
    match run(std::env::args().skip(1).collect()) {
        Ok(findings) if findings.is_empty() => {
            println!("repo-guard: 問題なし");
            ExitCode::SUCCESS
        }
        Ok(findings) => {
            for finding in &findings {
                eprintln!("{finding}");
            }
            eprintln!("repo-guard: {} 件見つかった", findings.len());
            ExitCode::from(1)
        }
        Err(error) => {
            eprintln!("repo-guard: 調べられない: {error}");
            ExitCode::from(2)
        }
    }
}
