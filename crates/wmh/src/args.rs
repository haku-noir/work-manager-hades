//! 引数の解釈。

use std::ffi::{OsStr, OsString};

use clap::error::{ContextKind, ContextValue, ErrorKind};
use clap::{Arg, ArgAction, ArgMatches, Command};

use crate::about::{about, about_option};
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
                return Err(Refusal::invalid(twice(&format!("--{name}"))));
            }
        }
        let args = joined(args);
        let own = command().try_get_matches_from(&args);
        let own = own.map_err(|error| bad_usage(&error, &args))?;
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
            None => Err(unsupported::operation()),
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

/// その操作で使える、共通の指定か
fn is_common(operation: &Operation, name: &str) -> bool {
    let (options, switches) = common(operation);
    let mut all = options.iter().chain(switches).chain(&GLOBAL);
    all.any(|own| *own == name)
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

/// 必ず要る項目か指定に付ける説明。要らないものは `None`。`name` は、JSONでだけ渡す項目なら `json` を真にする。
/// 項目の `as` と、操作する人の `--as` を分けるため
fn demand(operation: &Operation, name: &str, json: bool) -> Option<String> {
    let changes = matches!(
        operation.run,
        Run::Act(_) | Run::Change(_) | Run::ChangeEach(_)
    );
    if name == "as" && !json {
        let needs = changes || operation.needs.contains(&name);
        return needs.then(|| "必ず要る（人でなければ、WMH_ACTOR でも渡せる）".into());
    }
    let needs = operation.needs.contains(&name) || name == "expect" && operation.needs_expect;
    needs.then(|| match operation.unless {
        None => "必ず要る".into(),
        Some(other) if operation.only_json.contains(&other) => {
            format!("必ず要る（{other} に並べるときは、1件ごとに書く）")
        }
        Some(other) => format!("必ず要る（--{other} のときは要らない）"),
    })
}

/// 使い方に出す説明。必ず要るものには、その印を付ける。項目と同じ名前の共通の指定があれば、JSONでだけ渡せる
/// 項目だけを、項目の方とみなす
fn told(operation: &Operation, name: &str, json: bool) -> String {
    let own = match !json && is_common(operation, name) {
        true => about_option(name),
        false => about(operation.name, name),
    };
    match demand(operation, name, json) {
        Some(demand) => format!("{own}。{demand}"),
        None => own.into(),
    }
}

/// 項目 `item` を、操作 `op` に渡す書き方
pub fn way(op: &str, item: &str) -> String {
    let own = OPERATIONS.iter().find(|own| own.name == op);
    let option = long(item);
    if own.is_some_and(|own| own.only_json.contains(&item)) {
        format!("--input のJSONの {item} に書く。形は {}", about(op, item))
    } else if own.is_some_and(|own| own.flags.contains(&item)) {
        format!("--{option} yes か --{option} no で渡す")
    } else {
        format!("--{option} で渡す")
    }
}

fn twice(name: &str) -> String {
    format!("同じ指定を、二度書いている: {name}")
}

/// clap の誤りを、どの指定が悪いかを示す文にする。clap が返す名前は、渡された値のことがあるので、値は出さない
/// （WMH-17）
fn bad_usage(error: &clap::Error, args: &[OsString]) -> Refusal {
    // 省けない引数は、対象だけ
    if error.kind() == ErrorKind::MissingRequiredArgument {
        return no_target("対象を、操作の名前の後に書く。書き方は --help で分かる");
    }
    let of = |kind| match error.get(kind) {
        Some(ContextValue::String(own)) => own.as_str(),
        _ => "",
    };
    let operation = operation_in(args).1;
    let given = of(ContextKind::InvalidArg);
    if error.kind() == ErrorKind::UnknownArgument {
        let like = named(of(ContextKind::SuggestedArg));
        return Refusal::invalid(unknown(operation, given, like, args));
    }
    let Some(name) = named(given) else {
        return Refusal::invalid("指定の書き方が合わない");
    };
    let is_flag = operation.is_some_and(|own| own.flags.iter().any(|own| long(own) == name[2..]));
    Refusal::invalid(match error.kind() {
        ErrorKind::ArgumentConflict => twice(name),
        ErrorKind::TooManyValues => format!("{name} は、値を取らない"),
        ErrorKind::InvalidValue if is_flag => format!("{name} yes か {name} no で渡す"),
        ErrorKind::InvalidValue => format!("{name} に、値がない"),
        _ => format!("指定の書き方が合わない: {name}"),
    })
}

/// 使えない引数の文。`like` は、似た名前の指定
fn unknown(
    operation: Option<&Operation>,
    given: &str,
    like: Option<&str>,
    args: &[OsString],
) -> String {
    if !given.starts_with('-') {
        return "対象が多いか、空白のある値が引用符で囲まれていない".into();
    }
    // 値の要る指定の、すぐ後にあれば、値のつもりで書いたもの
    let at = args.iter().position(|own| {
        let own = own.to_str().unwrap_or_default();
        own == given || own.split('=').next() == Some(given)
    });
    let before = at.and_then(|at| args.get(at.checked_sub(1)?)?.to_str());
    let before = before.and_then(|own| own.strip_prefix("--"));
    if let Some(name) = before.filter(|name| operation.is_some_and(|own| takes_value(own, name))) {
        return format!("--{name} に、値がない。- で始まる値は、--{name}=<値> の形で渡す");
    }
    let Some(name) = named(given) else {
        return "知らない指定がある。指定は -- で始まる".into();
    };
    let item = name[2..].replace('-', "_");
    let all = OPERATIONS.iter().flat_map(|own| {
        let all = [
            own.texts,
            own.numbers,
            own.flags,
            own.only_json,
            own.options,
        ];
        all.into_iter().flatten()
    });
    let mut all = all.chain(&CHANGE).chain(&SWITCHES);
    let known = all.any(|own| long(own) == name[2..]);
    let Some(operation) = operation else {
        return match known {
            true => format!("{name} は、操作の名前の後に書く"),
            false => format!("知らない指定: {name}"),
        };
    };
    let op = operation.name;
    if operation.only_json.contains(&item.as_str()) {
        return format!("{name} は、引数では渡せない。{}", way(op, &item));
    }
    let first = match known {
        true => format!("{op} では使えない指定: {name}"),
        false => format!("知らない指定: {name}"),
    };
    let like = like.map(|like| format!("。似た指定: {like}"));
    let like = like.unwrap_or_default();
    format!("{first}{like}。使える指定は wmh {op} --help で分かる")
}

/// 文に出してよい、指定の名前。値を書き損じたものは、名前に見えないので出さない（WMH-17）
fn named(given: &str) -> Option<&str> {
    let head = given.split([' ', '=', '[']).next()?;
    let own = head.strip_prefix("--")?;
    let fits = (1..=30).contains(&own.len());
    let plain = |c: char| c.is_ascii_alphabetic() || c == '-' || c == '_';
    (fits && own.chars().all(plain)).then_some(head)
}

/// 値の要る指定か。`name` は `--` を除いたもの
fn takes_value(operation: &Operation, name: &str) -> bool {
    let own = [operation.texts, operation.numbers, operation.options];
    let mut all = own.into_iter().flatten().chain(common(operation).0);
    name == "space" || all.any(|own| long(own) == name)
}

// ---- 使い方 ----

/// `--help` があれば、人向けの使い方。操作が分かれば、その操作のもの、語の途中までなら、その下の一覧
pub fn help(args: &[OsString]) -> Option<String> {
    if !args.iter().any(|own| own == "--help") {
        return None;
    }
    let (first, found) = operation_in(args);
    Some(found.map_or_else(|| overview(first), usage))
}

/// 引数の始めの語と、それが示す操作
fn operation_in(args: &[OsString]) -> (&str, Option<&'static Operation>) {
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
    let mut all = OPERATIONS.iter();
    let found = all.find(|own| own.name == two || own.name == first);
    (first, found)
}

/// 操作の一覧。`group` の操作があれば、それだけ
fn overview(group: &str) -> String {
    let below = |own: &&Operation| own.name.split(' ').next() == Some(group);
    let mut all: Vec<&Operation> = OPERATIONS.iter().filter(below).collect();
    if all.is_empty() {
        all = OPERATIONS.iter().collect();
    }
    let mut out = String::from("使い方: wmh <操作> [対象] [指定]\n\n操作:\n");
    let rows = all
        .iter()
        .map(|own| (own.name.to_owned(), own.about.into()));
    table(&mut out, rows.collect());
    out += "\n操作ごとの使い方: wmh <操作> --help\n";
    if all.len() < OPERATIONS.len() {
        return out + "進め方と、共通の指定: wmh --help";
    }
    out += FLOWS;
    out += "\n共通の指定（操作の名前の後に書く）:\n";
    let row = |name: &&str| (option(name), about_option(name).into());
    let anywhere = ["as", "for", "data", "space", "json", "help"];
    table(&mut out, anywhere.iter().map(row).collect());
    out += "\n変更の操作だけの、共通の指定:\n";
    let changes = CHANGE.iter().chain(&SWITCHES);
    let changes = changes.filter(|own| !anywhere.contains(own));
    table(&mut out, changes.map(row).collect());
    out.trim_end().into()
}

/// 操作の一覧の後に書く、進め方と、番号の違い
const FLOWS: &str = "
作業の流れ:
  task add      起票する。下書きになる
  task ready    依頼する。task add --ready なら、起票と一緒にできる
  task take     担当が引き受ける
  run start     担当が始める
  run report    担当が結果を報告する。受入待ちになる
  task accept   依頼した側が受け入れる。直してもらうなら task return

目標の流れ:
  goal add      目標と達成条件を書く。候補になる
  goal start    取り組む。task add の goals で、作業を結ぶ
  goal assess   条件ごとに、満たしたかを根拠と一緒に評価する
  goal achieve  すべて満たしたら、達成を確定する

自分の番は、next（担当の作業）と inbox（答えるもの、決めるもの）で分かる。

番号:
  rev   更新番号。対象が変わるたびに増える。--expect に渡すと、読んだ後に変わっていれば断る
  @1    内容の版。依頼した後に中身を直すと増える。参照に付けると、その版を指す
";

/// 共通の指定の書き方
fn option(name: &str) -> String {
    let switch = SWITCHES.contains(&name) || ["json", "help"].contains(&name);
    match switch {
        true => format!("--{name}"),
        false => format!("--{name} <値>"),
    }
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
    if !operation.more.is_empty() {
        out += &format!("\n{}\n", operation.more);
    }
    let reads = matches!(operation.run, Run::Read(_) | Run::Version);
    let value = |own: &&str| {
        let told = told(operation, own, false);
        (format!("--{} <値>", long(own)), told)
    };
    let valued = operation.texts.iter().chain(operation.numbers);
    let mut items: Vec<_> = valued.map(value).collect();
    items.extend(operation.flags.iter().map(|own| {
        // 必ず要るものは、省ける書き方に見せない
        let values = match demand(operation, own, false) {
            _ if reads => "",
            Some(_) => " <yes|no>",
            None => " [yes|no]",
        };
        (
            format!("--{}{values}", long(own)),
            told(operation, own, false),
        )
    }));
    if !reads && !items.is_empty() {
        out += "\n項目（--input のJSONでも渡せる。名前の - は _ にする）:\n";
        if operation
            .flags
            .iter()
            .any(|own| demand(operation, own, false).is_none())
        {
            out += "（[yes|no] の項目は、名前だけ書くと yes。JSONでは true か false）\n";
        }
        table(&mut out, std::mem::take(&mut items));
    }
    if !operation.only_json.is_empty() {
        out += "\nJSONでだけ渡せる項目と、その形（--input で渡す）:\n";
        let all = operation.only_json.iter();
        let all = all.map(|own| ((*own).to_owned(), told(operation, own, true)));
        table(&mut out, all.collect());
    }
    // この操作だけのものと、必ず要るものを書き、ほかの共通のものは、名前だけにする
    let (options, switches) = common(operation);
    let (needed, rest): (Vec<&str>, Vec<&str>) = options
        .iter()
        .partition(|own| demand(operation, own, false).is_some());
    items.extend(operation.options.iter().chain(&needed).map(value));
    if !items.is_empty() {
        out += "\n指定:\n";
        table(&mut out, items);
    }
    let rest = rest.into_iter().chain(switches.iter().copied());
    let rest: Vec<_> = rest.chain(["space", "json", "help"]).collect();
    out += &format!("\nほかの共通の指定: --{}\n", rest.join("、--"));
    out + "  説明は、wmh --help の後半にある"
}

/// 名前と説明を、説明の始まりをそろえて並べる
fn table(out: &mut String, rows: Vec<(String, String)>) {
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

    /// 使い方の `--名前` の行は、同じ名前の項目がある操作でも、共通の指定の説明になる
    #[test]
    fn a_common_option_is_never_explained_as_an_item() {
        let mut same = Vec::new();
        for operation in OPERATIONS {
            let (options, switches) = common(operation);
            for name in options.iter().chain(switches).chain(&GLOBAL) {
                let told = told(operation, name, false);
                assert!(
                    told.starts_with(about_option(name)),
                    "{} --{name}: {told}",
                    operation.name
                );
                let items = [
                    operation.texts,
                    operation.numbers,
                    operation.flags,
                    operation.only_json,
                    operation.options,
                ];
                if items.concat().contains(name) {
                    same.push((operation.name, *name));
                }
            }
        }
        // 名前の重なりは、引数では渡せない項目にだけある
        assert_eq!(same, [("artifact integrated", "as")]);
        let own = OPERATIONS.iter().find(|own| own.name == same[0].0).unwrap();
        assert!(own.only_json.contains(&"as"));
        assert!(usage(own).contains("--as <値>") && usage(own).contains("操作する人"));
    }

    #[test]
    fn every_common_option_is_explained() {
        for operation in OPERATIONS {
            assert!(!operation.about.is_empty(), "{}", operation.name);
            let (options, switches) = common(operation);
            for name in options.iter().chain(switches).chain(&GLOBAL) {
                assert!(!about(operation.name, name).is_empty(), "{name}");
            }
        }
    }
}
