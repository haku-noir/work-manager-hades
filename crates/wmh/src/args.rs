//! 引数の解釈。

use std::ffi::{OsStr, OsString};

use clap::error::{ContextKind, ContextValue};
use clap::{Arg, ArgAction, ArgMatches, Command};

use crate::ops::{OPERATIONS, Operation, Refs, Run};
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
/// 値を取らない、変更の操作の指定。`secret-checked` は受け取るだけで、秘密らしい文字列の検査（WMH-28）は
/// まだない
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

fn leaf(name: &'static str, operation: &Operation) -> Command {
    let mut own = Command::new(name).disable_help_flag(true);
    let (options, switches): (&[&'static str], &[&'static str]) = match operation.run {
        Run::Version => (&[], &[]),
        Run::Init => (&INIT, &SWITCHES),
        Run::Read(_) => (&READ, &[]),
        Run::Act(_) => (&CHANGE[..CHANGE.len() - 1], &SWITCHES),
        Run::Change(_) | Run::ChangeEach(_) if operation.refs == Refs::None => {
            (&CHANGE[..CHANGE.len() - 1], &SWITCHES)
        }
        Run::Change(_) | Run::ChangeEach(_) => (&CHANGE, &SWITCHES),
    };
    let options = options.iter().chain(operation.texts);
    own = own.args(options.map(|name| Arg::new(*name).long(long(name))));
    own = own.args(switches.iter().map(|name| switch(name)));
    // `--admin` だけなら真。`--admin no` で偽
    own = own.args(operation.flags.iter().map(|name| {
        let flag = Arg::new(*name).long(long(name)).num_args(0..=1);
        flag.default_missing_value("yes")
            .value_parser(["yes", "no"])
    }));
    match operation.refs {
        Refs::None | Refs::Inside => own,
        Refs::One => own.arg(Arg::new("refs").required(true)),
        Refs::Many => own.arg(Arg::new("refs").required(true).num_args(1..)),
    }
}

/// 項目の名前を、指定の名前にする
fn long(name: &str) -> String {
    name.replace('_', "-")
}

/// clap が返す指定の名前は、渡された値のことがある。知っている名前だけを文に出す（WMH-17）
fn bad_usage(error: clap::Error) -> Refusal {
    let fields = OPERATIONS
        .iter()
        .flat_map(|own| own.texts.iter().chain(own.flags));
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
