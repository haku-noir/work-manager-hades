//! `wmh` コマンド。人向けの表示と、機械向けの入出力を受け持つ。

use std::ffi::OsString;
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

struct Reply {
    data: Value,
    /// 人向けの文章
    text: String,
}

struct Refusal {
    code: &'static str,
    message: String,
    space: Option<&'static str>,
}

impl Refusal {
    fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            space: Some(SPACE),
        }
    }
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
    let matches = command().try_get_matches_from(args).map_err(|e| {
        let message = match e.get(ContextKind::InvalidArg) {
            Some(ContextValue::String(arg)) => format!("指定の書き方が合わない: {arg}"),
            _ => "指定の書き方が合わない".into(),
        };
        Refusal::new("invalid_input", message)
    })?;
    match matches.subcommand() {
        Some(("version", options)) => {
            if options
                .get_one::<String>("space")
                .is_some_and(|s| s != SPACE)
            {
                return Err(Refusal {
                    space: None,
                    ..Refusal::new("unsupported", "この版で扱える領域は main だけ")
                });
            }
            Ok(version())
        }
        Some((name, _)) => Err(Refusal::new(
            "unsupported",
            format!("この版では扱えない操作: {name}"),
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
    let as_json = args
        .iter()
        .take_while(|a| *a != "--")
        .any(|a| a == "--json");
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
                "contract": CONTRACT, "ok": false, "space": refusal.space, "op": null,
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
