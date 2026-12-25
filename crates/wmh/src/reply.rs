//! 返事の外側と、人向けの表示。

use std::collections::BTreeMap;
use std::fmt::Write;

use serde_json::{Value, json};
use wmh_rules::ids::{OpId, Ver};
use wmh_rules::refs::{Obj, Ref};

use crate::refusal::Refusal;

/// 製品間の約束の版
pub const CONTRACT: &str = "0.9";
/// 扱う領域。一つだけ
pub const SPACE: &str = "main";

/// 人向けの表示にだけ足す、担当の作業の様子
#[derive(Default)]
pub struct Aside {
    /// 読んでいる人の実行が動いているか
    pub working: bool,
    /// 作業に結んだ、答えの決まっていない問い
    pub questions: Vec<String>,
}

/// 操作の返事
pub struct Reply {
    pub data: Value,
    pub warnings: Vec<Value>,
    pub limited: usize,
    /// AIに送れず省いた件数
    pub withheld: usize,
    /// `withheld` を示さず、`null` にする。語で探すときと、一覧を絞り込んだときは、件数から中身や担当を探れる
    /// ため（WMH-17）
    pub untold: bool,
    pub next: Option<String>,
    /// 人向けの文を、`data` から作らずに決めるとき
    pub text: Option<String>,
    /// 人向けの文にだけ足す行。約束の形にないので、JSONには出さない
    pub notes: Vec<String>,
    /// 同じく、`next` の作業ごとの様子。鍵は、返す参照
    pub asides: BTreeMap<String, Aside>,
    /// 試しただけで、保存していない
    pub tried: bool,
}

impl Reply {
    pub fn new(data: Value) -> Self {
        Self {
            data,
            warnings: Vec::new(),
            limited: 0,
            withheld: 0,
            untold: false,
            next: None,
            text: None,
            notes: Vec::new(),
            asides: BTreeMap::new(),
            tried: false,
        }
    }

    pub fn json(&self, op: Option<OpId>) -> Value {
        let withheld = (!self.untold).then_some(self.withheld);
        json!({
            "contract": CONTRACT, "ok": true, "space": SPACE, "op": op_text(op),
            "data": self.data, "warnings": self.warnings,
            "more": {"limited": self.limited, "withheld": withheld, "next": self.next},
        })
    }

    /// 人向けの文章。`shown` は、[`crate::human`] で作った本文。なければ、返事の項目をすべて縦に並べる
    pub fn text(&self, shown: Option<String>) -> String {
        if let Some(text) = &self.text {
            return text.clone();
        }
        let mut out = shown.unwrap_or_else(|| {
            let mut out = String::new();
            lines(&self.data, 0, &mut out);
            out
        });
        for note in &self.notes {
            let _ = writeln!(out, "{note}");
        }
        // 試しただけなら、これから作るもののIDは、保存するときに変わるので示さない
        let items = self.data["items"].as_array().into_iter().flatten();
        let made = items.filter(|own| self.tried && own["made"] == true);
        let made: Vec<&str> = made.filter_map(|own| own["ref"].as_str()).collect();
        for warning in &self.warnings {
            let part = |key: &str| match warning[key].as_str().unwrap_or_default() {
                own if key == "ref" && made.contains(&own) => kind_of(own),
                own => own,
            };
            let _ = writeln!(
                out,
                "知らせ: {}（{}）{}",
                part("message"),
                part("code"),
                part("ref")
            );
        }
        // 続きの位置は、上限で切ったときだけある
        match &self.next {
            Some(next) => {
                let left = self.limited;
                let _ = writeln!(out, "続きがある（あと{left}件）: --after {next} を付ける");
            }
            None if self.limited > 0 => {
                let _ = writeln!(out, "上限で省いた件数: {}", self.limited);
            }
            None => {}
        }
        if self.withheld > 0 && !self.untold {
            let _ = writeln!(out, "送れずに省いた件数: {}", self.withheld);
        }
        plain(out.trim_end())
    }
}

impl Refusal {
    pub fn json(&self, space: Option<&str>, op: Option<OpId>) -> Value {
        let missing = self.missing.iter();
        let missing = missing.map(|(field, message)| json!({"field": field, "message": message}));
        json!({
            "contract": CONTRACT, "ok": false, "space": space, "op": op_text(op),
            "error": {
                "code": self.code, "message": self.message,
                "rule": self.rule.map(|rule| format!("WMH-{rule}")),
                "missing": missing.collect::<Vec<_>>(), "next": self.next, "refs": self.refs,
            },
        })
    }

    pub fn text(&self) -> String {
        let rule = self.rule.map(|rule| format!("、WMH-{rule}"));
        let mut out = format!(
            "wmh: {}（{}{}）",
            self.message,
            self.code,
            rule.unwrap_or_default()
        );
        for (field, message) in &self.missing {
            let _ = write!(out, "\n  足りない項目 {field}: {message}");
        }
        for (label, all) in [
            ("次にできること", self.next.join("、")),
            ("対象", self.refs.join("、")),
        ] {
            if !all.is_empty() {
                let _ = write!(out, "\n  {label}: {all}");
            }
        }
        if self.kept {
            out += "\n  何も保存していない";
        }
        plain(&out)
    }
}

fn op_text(op: Option<OpId>) -> Option<String> {
    op.map(|op| op.0.to_string())
}

/// 参照の、対象の種類
pub fn kind_of(own: &str) -> &str {
    let own = own.strip_prefix("wmh:").unwrap_or(own);
    own.split('/').next().unwrap_or_default()
}

/// WMHの対象の参照
pub fn reference(obj: Obj, version: Option<Ver>) -> String {
    Ref::<String>::Wmh(obj, version, None).to_string()
}

/// 端末を操作する文字を、見える字に替える。記録の中身で、表示を偽れないようにするため
fn plain(text: &str) -> String {
    let shown = |c: char| {
        if c.is_control() && c != '\n' && c != '\t' {
            '\u{fffd}'
        } else {
            c
        }
    };
    text.chars().map(shown).collect()
}

/// 値を、項目ごとに1行で書く。中の並びは字下げする
fn lines(value: &Value, depth: usize, out: &mut String) {
    let pad = "  ".repeat(depth);
    let mut put = |head: String, own: &Value| match own {
        Value::Array(all) if all.is_empty() => _ = writeln!(out, "{pad}{head} なし"),
        Value::Object(all) if all.is_empty() => _ = writeln!(out, "{pad}{head} なし"),
        Value::Array(_) | Value::Object(_) => {
            let _ = writeln!(out, "{pad}{}", head.trim_end());
            lines(own, depth + 1, out);
        }
        Value::Null => _ = writeln!(out, "{pad}{head} なし"),
        Value::Bool(own) => {
            _ = writeln!(out, "{pad}{head} {}", if *own { "はい" } else { "いいえ" })
        }
        Value::Number(own) => _ = writeln!(out, "{pad}{head} {own}"),
        Value::String(own) => {
            let own = own.replace('\n', &format!("\n{pad}    "));
            let _ = writeln!(out, "{pad}{head} {own}");
        }
    };
    match value {
        Value::Object(all) => all
            .iter()
            .for_each(|(key, own)| put(format!("{key}:"), own)),
        Value::Array(all) => all.iter().for_each(|own| put("-".into(), own)),
        _ => {}
    }
}
