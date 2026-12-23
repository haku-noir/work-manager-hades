//! 会話の値のファイル（`WMH_AI`）。読んで規則に渡し、返したものの値を書き足す（WMH-33、34）。

use std::fs::{self, File};
use std::io::Write;
use std::path::PathBuf;

use serde_json::{Value, json};
use wmh_rules::{Ai, Conversation};

use crate::input;

pub struct ValueFile {
    /// 書き足す先。指定がないか、指定の形が違えば `None`
    path: Option<PathBuf>,
    /// 最後の行が、改行で終わっているか
    ended: bool,
    pub conversation: Conversation,
}

impl ValueFile {
    /// 指定の形が違うときと読めないときは、断らずに「読めない」とする。断るかは規則が決める
    pub fn read() -> Self {
        let Some(given) = std::env::var_os("WMH_AI") else {
            return Self {
                path: None,
                ended: true,
                conversation: Conversation::NotGiven,
            };
        };
        let path = given.to_str().and_then(|own| own.strip_prefix('@'));
        let path = path.map(PathBuf::from);
        let text = path.as_ref().and_then(|own| fs::read_to_string(own).ok());
        let text = text.unwrap_or_default();
        // 空の行には、値がない。ほかの行は、一つでも形が違えば、全体を読めないものとする
        let lines = text.lines().filter(|line| !line.trim().is_empty());
        Self {
            path,
            ended: text.is_empty() || text.ends_with('\n'),
            conversation: Conversation::from_lines(lines.map(line)),
        }
    }

    /// 返すものの参照と値を、1回の書き込みで足す。足せなければ偽。
    ///
    /// 読めなかったファイルにも足さない。切れた行に続けて書くと、渡した側が、足した値を読み落とす
    pub fn append<'a>(&self, shown: impl Iterator<Item = (&'a str, &'a Ai)>) -> bool {
        if self.conversation == Conversation::Unreadable {
            return false;
        }
        let mut text = String::from(if self.ended { "" } else { "\n" });
        for (own, ai) in shown {
            text += &json!({"ref": own, "ai": ai_json(ai)}).to_string();
            text.push('\n');
        }
        // ファイルがなければ作らない。渡した側が読む場所と、違うかもしれないため
        let open = |path| File::options().append(true).open(path);
        let written = self
            .path
            .as_ref()
            .map(|path| open(path)?.write(text.as_bytes()));
        matches!(written, Some(Ok(size)) if size == text.len())
    }
}

/// 1行の値。知らない項目は見ない
fn line(text: &str) -> Option<Ai> {
    input::ai(input::json(text)?.get("ai")?)
}

pub fn ai_json(ai: &Ai) -> Value {
    let except = ai.exceptions();
    let except = except.map(|(name, own)| (name.as_str().to_owned(), own.name().into()));
    json!({"all": ai.all().name(), "except": Value::Object(except.collect())})
}
