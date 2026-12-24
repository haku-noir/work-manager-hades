//! 引数の解釈。

use std::ffi::{OsStr, OsString};

use clap::error::{ContextKind, ContextValue, ErrorKind};
use clap::{Arg, ArgAction, ArgMatches, Command};

use crate::ops::{OPERATIONS, Operation, Refs, Run, no_target};
use crate::refusal::Refusal;
use crate::reply::SPACE;
use crate::unsupported;

/// どの操作の前後にも書ける指定
const GLOBAL: [&str; 2] = ["json", "space"];
/// 読む操作の指定
const READ: [&str; 3] = ["data", "as", "for"];
/// 値を取る、変更の操作の指定。`expect` は、今ある対象を変える操作だけ
const CHANGE: [&str; 9] = [
    "data",
    "as",
    "for",
    "decided-by",
    "channel",
    "source",
    "op",
    "input",
    "expect",
];
const INIT: [&str; 5] = ["data", "for", "channel", "op", "input"];
/// 値を取らない、変更の操作の指定
const SWITCHES: [&str; 2] = ["dry-run", "secret-checked"];

/// 解釈した引数
pub struct Args {
    pub operation: &'static Operation,
    own: ArgMatches,
}

impl Args {
    pub fn parse(args: &[OsString]) -> Result<Self, Refusal> {
        // `--` の後ろは指定として読まれないので、受け付けない
        if args.iter().any(|a| a == "--") {
            return Err(Refusal::invalid("`--` は使えない"));
        }
        // 操作名の前後に分けて重ねた指定は、clap では後の値が勝つので、ここで断る
        for name in GLOBAL {
            if args.iter().filter(|a| is_option(a, name)).count() > 1 {
                return Err(Refusal::invalid(format!(
                    "同じ指定が重なっている: --{name}"
                )));
            }
        }
        let args = joined(args);
        let own = command().try_get_matches_from(args).map_err(bad_usage)?;
        let (mut words, mut at) = (Vec::new(), own);
        while let Some((word, below)) = at.remove_subcommand() {
            words.push(word);
            // 知らない操作では、続きの語が、名前のない引数に入る
            if let Ok(Some(rest)) = below.try_get_many::<OsString>("") {
                words.extend(rest.filter_map(|own| own.to_str().map(Into::into)));
                break;
            }
            at = below;
        }
        let name = words.join(" ");
        match OPERATIONS.iter().find(|own| own.name == name) {
            Some(operation) => Ok(Self { operation, own: at }),
            None if words.is_empty() => Err(Refusal::invalid("操作を指定する")),
            None => {
                let words: Vec<&str> = words.iter().map(String::as_str).collect();
                Err(unsupported::operation(&words))
            }
        }
    }

    /// 指定の値。その操作にない指定も `None`
    pub fn value(&self, name: &str) -> Option<&str> {
        let found = self.own.try_get_one::<String>(name).ok().flatten();
        found.map(String::as_str)
    }

    pub fn has(&self, name: &str) -> bool {
        matches!(self.own.try_get_one::<bool>(name), Ok(Some(true)))
    }

    /// 対象の参照
    pub fn refs(&self) -> Vec<&str> {
        let found = self.own.try_get_many::<String>("refs").ok().flatten();
        found.into_iter().flatten().map(String::as_str).collect()
    }

    /// 指定の値を読む。形が違えば断る
    pub fn read<T>(
        &self,
        name: &str,
        read: impl FnOnce(&str) -> Option<T>,
    ) -> Result<Option<T>, Refusal> {
        let bad = || Refusal::invalid(format!("指定の値の形が違う: --{name}"));
        let value = self.value(name);
        value.map(|own| read(own).ok_or_else(bad)).transpose()
    }
}

/// `main` でない領域が、引数のどこかか、引数になければ `WMH_SPACE` で指定されているか。引数の解釈に
/// 失敗したときにも使う
pub fn asks_other_space(args: &[OsString]) -> bool {
    if !args.iter().any(|own| is_option(own, "space")) {
        return std::env::var_os("WMH_SPACE").is_some_and(|space| space != SPACE);
    }
    args.windows(2)
        .any(|w| w[0] == "--space" && w[1] != SPACE && !w[1].as_encoded_bytes().starts_with(b"-"))
        || args
            .iter()
            .filter_map(|a| a.to_str()?.strip_prefix("--space="))
            .any(|space| space != SPACE)
}

/// 引数が、指定 `--name` か `--name=値` の形か
fn is_option(arg: &OsStr, name: &str) -> bool {
    let own = arg.to_str().and_then(|own| own.strip_prefix("--"));
    own.is_some_and(|own| own.split('=').next() == Some(name))
}

fn command() -> Command {
    let base = |name: &'static str| {
        Command::new(name)
            .disable_help_flag(true)
            .disable_help_subcommand(true)
            // 知らない操作は、指定の誤りと分けて `unsupported` にする
            .allow_external_subcommands(true)
    };
    let mut root = base("wmh")
        .no_binary_name(true)
        .arg(switch("json").global(true));
    root = root.arg(Arg::new("space").long("space").global(true));
    for operation in OPERATIONS {
        root = match operation.name.split_once(' ') {
            None => root.subcommand(leaf(operation.name, operation)),
            Some((group, name)) => {
                if root.find_subcommand(group).is_none() {
                    root = root.subcommand(base(group));
                }
                root.mut_subcommand(group, |own| own.subcommand(leaf(name, operation)))
            }
        };
    }
    root
}

fn switch(name: &'static str) -> Arg {
    Arg::new(name).long(name).action(ArgAction::SetTrue)
}

type Names = &'static [&'static str];

/// どの操作にも共通の指定のうち、その操作に使えるもの。値を取るものと、取らないもの
fn common(operation: &Operation) -> (Names, Names) {
    match operation.run {
        Run::Version => (&[], &[]),
        Run::Init => (&INIT, &SWITCHES),
        Run::Read(_) => (&READ, &[]),
        Run::Act(_) => (&CHANGE[..CHANGE.len() - 1], &SWITCHES),
        Run::Change(_) | Run::ChangeEach(_) if operation.refs == Refs::None => {
            (&CHANGE[..CHANGE.len() - 1], &SWITCHES)
        }
        Run::Change(_) | Run::ChangeEach(_) => (&CHANGE, &SWITCHES),
    }
}

fn leaf(name: &'static str, operation: &Operation) -> Command {
    let mut own = Command::new(name).disable_help_flag(true);
    let (options, switches) = common(operation);
    let options = options.iter().chain(operation.texts);
    let options = options.chain(operation.numbers);
    let options = options.chain(operation.options);
    own = own.args(options.map(|name| Arg::new(*name).long(long(name))));
    own = own.args(switches.iter().map(|name| switch(name)));
    // `--admin` だけなら真。`--admin no` で偽。[`joined`] が、いつも値を付けた形にする
    own = own.args(operation.flags.iter().map(|name| {
        let flag = Arg::new(*name).long(long(name)).require_equals(true);
        flag.value_parser(["yes", "no"])
    }));
    match operation.refs {
        Refs::None | Refs::Inside => own,
        Refs::OneOrItems => own.arg(Arg::new("refs")),
        Refs::One => own.arg(Arg::new("refs").required(true)),
        Refs::Many => own.arg(Arg::new("refs").required(true).action(ArgAction::Append)),
    }
}

/// 真偽の指定を、`--名前=値` の形にする。後に続く対象の参照を、その値と読み違えないため
fn joined(args: &[OsString]) -> Vec<OsString> {
    let flags = OPERATIONS.iter().flat_map(|own| own.flags);
    let flags: Vec<String> = flags.map(|name| format!("--{}", long(name))).collect();
    let mut all = Vec::new();
    let mut args = args.iter().peekable();
    while let Some(own) = args.next() {
        let Some(name) = own
            .to_str()
            .filter(|own| flags.iter().any(|flag| flag == own))
        else {
            all.push(own.clone());
            continue;
        };
        let value = args.next_if(|next| *next == "yes" || *next == "no");
        let value = value.and_then(|own| own.to_str()).unwrap_or("yes");
        all.push(format!("{name}={value}").into());
    }
    all
}

/// 項目の名前を、指定の名前にする
fn long(name: &str) -> String {
    name.replace('_', "-")
}

/// clap が返す指定の名前は、渡された値のことがある。知っている名前だけを文に出す（WMH-17）
fn bad_usage(error: clap::Error) -> Refusal {
    // 省けない引数は、対象だけ
    if error.kind() == ErrorKind::MissingRequiredArgument {
        return no_target("対象を、操作の名前の後に書く。書き方は --help で分かる");
    }
    let fields = OPERATIONS.iter().flat_map(|own| {
        own.texts
            .iter()
            .chain(own.numbers)
            .chain(own.flags)
            .chain(own.options)
    });
    let all = GLOBAL.iter().chain(&CHANGE).chain(&SWITCHES).chain(fields);
    let mut all = all.map(|name| format!("--{}", long(name)));
    let known = match error.get(ContextKind::InvalidArg) {
        Some(ContextValue::String(arg)) => {
            let head = arg.split([' ', '=', '[']).next();
            all.find(|name| head == Some(name))
        }
        _ => None,
    };
    Refusal::invalid(match known {
        Some(name) => format!("指定の書き方が合わない: {name}"),
        None => "指定の書き方が合わない".into(),
    })
}

// ---- 使い方 ----

/// 指定の説明。項目には、名前だけを出す
const ABOUT: [(&str, &str); 26] = [
    ("json", "返事を、約束の形のJSONで出す"),
    ("space", "データの領域。扱えるのは main だけ"),
    ("data", "データの根元。絶対パス"),
    ("as", "操作する人。wmh:actor/<ID>"),
    ("for", "読む相手。human、index、ai、ai:<プロバイダ>"),
    (
        "decided-by",
        "代わりに記録するときの、判断した人。--source も要る",
    ),
    ("channel", "経路。cli か screen"),
    ("source", "発端の参照。@<ファイル> なら、ファイルから読む"),
    ("op", "操作ID（ULID）。同じIDで送り直すと、一度だけ反映する"),
    ("input", "項目をJSONで渡すファイル。- なら標準入力"),
    ("expect", "読んだときの更新番号。違っていれば断る"),
    ("dry-run", "何が変わるかを示し、保存しない"),
    (
        "secret-checked",
        "秘密らしい文字列を、秘密ではないと確かめた",
    ),
    ("limit", "返す件数。200まで"),
    ("after", "続きを読む位置。前の返事の next"),
    ("type", "変化の種類。コンマで区切って、いくつでも"),
    ("wait", "変化があるまで待つ秒数。3600まで"),
    ("to", "相手"),
    ("show_restricted", "制限のあるものも、題を出す"),
    (
        "depth",
        "direct、children（内訳も）、subgoals（子の目標のものも）",
    ),
    ("all", "置き換え済みと却下の文書、差し戻された報告も探す"),
    ("same_version", "同じ版へ結んだものだけにする"),
    (
        "match",
        "消す文字列。値は - だけで、文字列は標準入力から渡す",
    ),
    ("count", "一覧で見た件数。短い文字列を消すときに要る"),
    ("target", "本文の全体を消す、報告か、文書か成果物の版"),
    ("help", "この使い方"),
];

fn about(name: &str) -> &'static str {
    let found = ABOUT.iter().find(|(own, _)| *own == name);
    found.map_or("", |(_, about)| about)
}

/// `--help` があれば、人向けの使い方。操作が分かれば、その操作のもの、語の途中までなら、その下の一覧
pub fn help(args: &[OsString]) -> Option<String> {
    if !args.iter().any(|own| own == "--help") {
        return None;
    }
    let mut words = Vec::new();
    let mut args = args.iter().filter_map(|own| own.to_str());
    while let Some(own) = args.next() {
        if own == "--space" {
            args.next();
        } else if !own.starts_with('-') {
            words.push(own);
        }
    }
    let first = words.first().copied().unwrap_or_default();
    let two = words.get(..2).unwrap_or_default().join(" ");
    let found = OPERATIONS
        .iter()
        .find(|own| own.name == two || own.name == first);
    Some(found.map_or_else(|| overview(first), usage))
}

/// 操作の一覧。`group` の操作があれば、それだけ
fn overview(group: &str) -> String {
    let below = |own: &&Operation| own.name.split(' ').next() == Some(group);
    let mut all: Vec<&Operation> = OPERATIONS.iter().filter(below).collect();
    if all.is_empty() {
        all = OPERATIONS.iter().collect();
    }
    let mut out = String::from("使い方: wmh <操作> [対象] [指定]\n\n操作:\n");
    let rows = all.iter().map(|own| (own.name.to_owned(), own.about));
    table(&mut out, rows.collect());
    out + "\n操作ごとの使い方: wmh <操作> --help"
}

fn usage(operation: &Operation) -> String {
    let target = match operation.refs {
        Refs::None | Refs::Inside => "",
        Refs::OneOrItems => " [対象]",
        Refs::One => " <対象>",
        Refs::Many => " <対象>...",
    };
    let (name, about_it) = (operation.name, operation.about);
    let mut out = format!("{about_it}\n\n使い方: wmh {name}{target} [指定]\n");
    let reads = matches!(operation.run, Run::Read(_) | Run::Version);
    let value = |name: &&str| (format!("--{} <値>", long(name)), about(name));
    let valued = operation.texts.iter().chain(operation.numbers);
    let mut items: Vec<_> = valued.map(value).collect();
    items.extend(operation.flags.iter().map(|name| {
        let values = if reads { "" } else { " [yes|no]" };
        (format!("--{}{values}", long(name)), about(name))
    }));
    if !reads && (!items.is_empty() || !operation.only_json.is_empty()) {
        out += "\n項目（--input のJSONでも渡せる。名前の - は _ にする）:\n";
        table(&mut out, std::mem::take(&mut items));
        if !operation.only_json.is_empty() {
            let all = operation.only_json.join("、");
            out += &format!("  JSONでだけ渡せる項目: {all}\n");
        }
    }
    let (options, switches) = common(operation);
    items.extend(operation.options.iter().chain(options).map(value));
    let switches = switches.iter().chain(&["json", "help"]);
    items.extend(switches.map(|name| (format!("--{name}"), about(name))));
    items.push(value(&"space"));
    out += "\n指定:\n";
    table(&mut out, items);
    out.trim_end().into()
}

/// 名前と説明を、説明の始まりをそろえて並べる
fn table(out: &mut String, rows: Vec<(String, &str)>) {
    // `値` は、端末で2文字分の幅を取る
    let width = |own: &str| {
        own.chars()
            .map(|c| if c.is_ascii() { 1 } else { 2 })
            .sum::<usize>()
    };
    let most = rows.iter().map(|(own, _)| width(own)).max().unwrap_or(0);
    for (name, about) in rows {
        let pad = " ".repeat(most - width(&name) + 2);
        *out += format!("  {name}{pad}{about}").trim_end();
        out.push('\n');
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 真偽の項目の名前は、ほかの操作の、文字の項目や指定の名前と重ならない
    #[test]
    fn a_flag_is_a_flag_everywhere() {
        let texts = OPERATIONS
            .iter()
            .flat_map(|own| own.texts.iter().chain(own.numbers));
        let others: Vec<&str> = texts.chain(&CHANGE).chain(&GLOBAL).copied().collect();
        for flag in OPERATIONS.iter().flat_map(|own| own.flags) {
            assert!(!others.contains(flag), "{flag}");
        }
    }

    #[test]
    fn every_common_option_is_explained() {
        for operation in OPERATIONS {
            assert!(!operation.about.is_empty(), "{}", operation.name);
            let (options, switches) = common(operation);
            for name in options.iter().chain(switches).chain(&GLOBAL) {
                assert!(!about(name).is_empty(), "{name}");
            }
        }
    }
}
