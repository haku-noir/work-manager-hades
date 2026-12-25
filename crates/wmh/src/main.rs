//! `wmh` コマンド。人向けの表示と、機械向けの入出力を受け持つ。

#![forbid(unsafe_code)]

mod about;
mod args;
mod backup;
mod call;
mod export;
mod human;
mod input;
mod ops;
mod place;
mod redact;
mod refusal;
mod reply;
mod secret;
mod show;
mod stamp;
mod unsupported;
mod value_file;

use std::ffi::OsString;
use std::io::Write;
use std::process::ExitCode;

use call::Call;
use reply::SPACE;

/// 返事を書けなかったときの終了コード（`internal`）
const EXIT_INTERNAL: u8 = 4;

fn main() -> ExitCode {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    if let Some(text) = args::help(&args) {
        // 使い方は人向けの文章で、`--json` の決まりは当てはめない
        let written = writeln!(std::io::stdout(), "{text}");
        return ExitCode::from(if written.is_ok() { 0 } else { EXIT_INTERNAL });
    }
    // 引数の解釈に失敗しても、`--json` があれば約束の形で返す
    let as_json = args.iter().any(|a| a == "--json");
    let call = Call::new(&args);
    let op = call.as_ref().ok().and_then(|call| call.op);
    if let Some(op) = op {
        // 途中で切れても、同じ操作IDで送り直せるように、実行の前に知らせる
        let _ = writeln!(std::io::stderr(), "op: {}", op.0);
    }
    let result = call.and_then(|call| {
        let reply = call.run()?;
        let tried = call.args.has("dry-run");
        let shown = (!as_json).then(|| human::body(call.args.operation, &reply.data, tried));
        Ok((reply, shown.flatten()))
    });
    let exit = result.as_ref().map_or_else(|own| own.exit_code(), |_| 0);
    let written = match result {
        Ok((reply, _)) if as_json => writeln!(std::io::stdout(), "{}", reply.json(op)),
        Ok((reply, shown)) => writeln!(std::io::stdout(), "{}", reply.text(shown)),
        Err(refusal) if as_json => {
            // ほかの領域を指定されたときと、決まる前に断ったときは、どの領域とも言わない
            let decided = !refusal.before_space && !args::asks_other_space(&args);
            let space = decided.then_some(SPACE);
            writeln!(std::io::stdout(), "{}", refusal.json(space, op))
        }
        Err(refusal) => writeln!(std::io::stderr(), "{}", refusal.text()),
    };
    ExitCode::from(if written.is_ok() { exit } else { EXIT_INTERNAL })
}
