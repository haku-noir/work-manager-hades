//! `wmh` コマンド。人向けの表示と、機械向けの入出力を受け持つ。

use std::ffi::{OsStr, OsString};
use std::io::Write;
use std::process::ExitCode;

use clap::error::{ContextKind, ContextValue};
use clap::{Arg, ArgAction, Command};
use serde_json::{Value, json};
use wmh_store::SCHEMA_VERSION;

/// 製品間の約束の版
const CONTRACT: &str = "0.9";
/// 扱う領域。一つだけ
const SPACE: &str = "main";
/// `invalid_input` と `unsupported` の終了コード
const EXIT_REFUSED: u8 = 2;
/// 返事を書けなかったときの終了コード（`internal`）
const EXIT_INTERNAL: u8 = 4;
/// 知っている指定。断りの文に出してよい指定の名前は、これだけ
const OPTIONS: [&str; 2] = ["--json", "--space"];

struct Reply {
    data: Value,
    /// 人向けの文章
    text: String,
}

/// 断り。`message` には、渡された値を入れない（WMH-17）
struct Refusal {
    code: &'static str,
    message: String,
}

impl Refusal {
    fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

/// 引数が、指定 `name` か `name=値` の形か
fn is_option(arg: &OsStr, name: &str) -> bool {
    arg.to_str()
        .is_some_and(|a| a.split('=').next() == Some(name))
}

/// `main` でない領域が、どこかで指定されているか
fn asks_other_space(args: &[OsString]) -> bool {
    args.windows(2)
        .any(|w| w[0] == "--space" && w[1] != SPACE && !w[1].as_encoded_bytes().starts_with(b"-"))
        || args
            .iter()
            .filter_map(|a| a.to_str()?.strip_prefix("--space="))
            .any(|space| space != SPACE)
}

fn command() -> Command {
    Command::new("wmh")
        .no_binary_name(true)
        .disable_help_flag(true)
        .disable_help_subcommand(true)
        // 知らない操作は、指定の誤りと分けて `unsupported` にする
        .allow_external_subcommands(true)
        .arg(
            Arg::new("json")
                .long("json")
                .global(true)
                .action(ArgAction::SetTrue),
        )
        .arg(Arg::new("space").long("space").global(true))
        .subcommand(Command::new("version"))
}

fn run(args: &[OsString]) -> Result<Reply, Refusal> {
    // `--` の後ろは指定として読まれないので、受け付けない
    if args.iter().any(|a| a == "--") {
        return Err(Refusal::new("invalid_input", "`--` は使えない"));
    }
    // 操作名の前後に分けて重ねた指定は、clap では後の値が勝つので、ここで断る
    for name in OPTIONS {
        if args.iter().filter(|a| is_option(a, name)).count() > 1 {
            let message = format!("同じ指定が重なっている: {name}");
            return Err(Refusal::new("invalid_input", message));
        }
    }
    let matches = command().try_get_matches_from(args).map_err(|e| {
        // clap が返す指定の名前は、渡された値のことがある。知っている名前だけを出す
        let known = match e.get(ContextKind::InvalidArg) {
            Some(ContextValue::String(arg)) => OPTIONS
                .into_iter()
                .find(|name| arg.split([' ', '=']).next() == Some(*name)),
            _ => None,
        };
        let message = match known {
            Some(name) => format!("指定の書き方が合わない: {name}"),
            None => "指定の書き方が合わない".into(),
        };
        Refusal::new("invalid_input", message)
    })?;
    match matches.subcommand() {
        Some(("version", _)) if asks_other_space(args) => Err(Refusal::new(
            "unsupported",
            "この版で扱える領域は main だけ",
        )),
        Some(("version", _)) => Ok(version()),
        Some(_) => Err(Refusal::new(
            "unsupported",
            "知らない操作。この版で扱えるのは version だけ",
        )),
        None => Err(Refusal::new("invalid_input", "操作を指定する")),
    }
}

fn version() -> Reply {
    let product = env!("CARGO_PKG_VERSION");
    Reply {
        data: json!({"product": product, "contract": CONTRACT, "schema": SCHEMA_VERSION}),
        text: format!("wmh {product}（約束 {CONTRACT}、DBの形 {SCHEMA_VERSION}）"),
    }
}

fn main() -> ExitCode {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    // 引数の解釈に失敗しても、`--json` があれば約束の形で返す
    let as_json = args.iter().any(|a| a == "--json");
    // 断りの返事の領域。ほかの領域を指定されたときは、どの領域とも言わない
    let space = (!asks_other_space(&args)).then_some(SPACE);
    let result = run(&args);
    let exit = if result.is_ok() { 0 } else { EXIT_REFUSED };
    let written = match result {
        Ok(reply) if as_json => writeln!(
            std::io::stdout(),
            "{}",
            json!({
                "contract": CONTRACT, "ok": true, "space": SPACE, "op": null,
                "data": reply.data, "warnings": [],
                "more": {"limited": 0, "withheld": 0, "next": null},
            })
        ),
        Ok(reply) => writeln!(std::io::stdout(), "{}", reply.text),
        Err(refusal) if as_json => writeln!(
            std::io::stdout(),
            "{}",
            json!({
                "contract": CONTRACT, "ok": false, "space": space, "op": null,
                "error": {
                    "code": refusal.code, "message": refusal.message, "rule": null,
                    "missing": [], "next": [], "refs": [],
                },
            })
        ),
        Err(refusal) => writeln!(std::io::stderr(), "wmh: {}", refusal.message),
    };
    ExitCode::from(if written.is_ok() { exit } else { EXIT_INTERNAL })
}
