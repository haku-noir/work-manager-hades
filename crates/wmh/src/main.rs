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

use std::cell::Cell;
use std::ffi::OsString;
use std::io::Write;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::process::ExitCode;

use call::Call;
use refusal::Refusal;
use reply::SPACE;
use wmh_rules::ids::OpId;

/// 返事を書けなかったときの終了コード（`internal`）
const EXIT_INTERNAL: u8 = 4;

fn main() -> ExitCode {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    if let Some(text) = args::help(&args) {
        // 使い方は人向けの文章で、`--json` の決まりは当てはめない
        return finish(&writeln!(std::io::stdout(), "{text}"), 0);
    }
    // 引数の解釈に失敗しても、`--json` があれば約束の形で返す
    let as_json = args.iter().any(|a| a == "--json");
    let done = answer(as_json, args::asks_other_space(&args), |op| {
        let call = Call::new(&args)?;
        op.set(call.op);
        if let Some(op) = call.op {
            // 途中で切れても、同じ操作IDで送り直せるように、実行の前に知らせる
            let _ = writeln!(std::io::stderr(), "op: {}", op.0);
        }
        let reply = call.run()?;
        Ok(match as_json {
            true => reply.json(call.op).to_string(),
            false => reply.text(human::body(call.args.operation, &reply)),
        })
    });
    let written = match done.told_apart {
        true => writeln!(std::io::stderr(), "{}", done.text),
        false => writeln!(std::io::stdout(), "{}", done.text),
    };
    finish(&written, done.exit)
}

/// 終了コード。返事を書き出せなければ、せめて、何が起きたかを標準エラーで知らせる
fn finish(written: &std::io::Result<()>, exit: u8) -> ExitCode {
    let Err(error) = written else {
        return ExitCode::from(exit);
    };
    let _ = writeln!(
        std::io::stderr(),
        "wmh: 返事を書き出せなかった: {error}（internal）"
    );
    ExitCode::from(EXIT_INTERNAL)
}

/// 書き出すもの
struct Answer {
    text: String,
    exit: u8,
    /// 標準エラーに書くか。断る理由を、人に示すとき
    told_apart: bool,
}

/// `work` の返事か、断る理由。思わぬ所で止まっても、`--json` なら、必ず一つのJSONを返す。`work` は、操作IDが
/// 決まったら、渡されたものに入れる
fn answer(
    as_json: bool,
    other_space: bool,
    work: impl FnOnce(&Cell<Option<OpId>>) -> Result<String, Refusal>,
) -> Answer {
    let op = Cell::new(None);
    // 止まった後は、`op` のほかを使わない
    let done = catch_unwind(AssertUnwindSafe(|| work(&op)));
    let refusal = match done {
        Ok(Ok(text)) => {
            return Answer {
                text,
                exit: 0,
                told_apart: false,
            };
        }
        Ok(Err(refusal)) => refusal,
        Err(_) => stopped(op.get().is_some()),
    };
    let text = match as_json {
        true => {
            // ほかの領域を指定されたときと、決まる前に断ったときは、どの領域とも言わない
            let decided = !refusal.before_space && !other_space;
            refusal.json(decided.then_some(SPACE), op.get()).to_string()
        }
        false => refusal.text(),
    };
    Answer {
        text,
        exit: refusal.exit_code(),
        told_apart: !as_json,
    }
}

/// 思わぬ所で止まった。変更なら、保存した後かもしれないので、確かめ方を示す
fn stopped(changes: bool) -> Refusal {
    let how = match changes {
        true => "。保存したかは、同じ操作IDで送り直すと分かる",
        false => "",
    };
    Refusal::new("internal", format!("内部の異常で止まった{how}"))
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};
    use wmh_rules::ids::Ulid;

    use super::*;

    /// 思わぬ所で止まっても、`--json` なら、断る形のJSONを一つ返す。人には、標準エラーで知らせる
    #[test]
    fn a_panic_is_answered_like_any_refusal() {
        let op = OpId(Ulid::from_bits(1));
        for known in [None, Some(op)] {
            let stop = |own: &Cell<Option<OpId>>| {
                own.set(known);
                panic!("試験で止める")
            };
            let own = answer(true, false, stop);
            assert_eq!((own.exit, own.told_apart), (EXIT_INTERNAL, false));
            let told: Value = serde_json::from_str(&own.text).unwrap();
            assert_eq!(told["ok"], false);
            assert_eq!(told["space"], SPACE);
            assert_eq!(told["op"], json!(known.map(|own| own.0.to_string())));
            assert_eq!(told["error"]["code"], "internal");
            let message = told["error"]["message"].as_str().unwrap();
            assert_eq!(message.contains("同じ操作ID"), known.is_some(), "{message}");

            let own = answer(false, false, stop);
            assert_eq!((own.exit, own.told_apart), (EXIT_INTERNAL, true));
            assert!(own.text.starts_with("wmh: 内部の異常"), "{}", own.text);
        }
    }
}
