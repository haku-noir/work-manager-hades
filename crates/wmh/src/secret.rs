//! 秘密らしい文字列の検査（WMH-28）。渡された入力だけを見て、場所と種類だけを返す。文字そのものは返さない。
//!
//! 見つけるのは、決まった形の鍵、名札（「パスワード」など）に続く値、URLに書いたパスワード。全角の英数字と、
//! `%` で書いた文字は、直してから見る。

use std::sync::LazyLock;

use regex::Regex;
use serde_json::Value;
use wmh_rules::Conversation;
use wmh_rules::refs::Ref;

use crate::refusal::Refusal;

const KEY: &str = "APIキーの形をした文字列";
const TOKEN: &str = "トークンの形をした文字列";
const PRIVATE: &str = "秘密鍵の形をした文字列";
const IN_URL: &str = "URLに書いたパスワードらしい文字列";
const LABELED: &str = "パスワードか鍵の名札に続く、値らしい文字列";

/// 決まった形。見つけた所を捕まえるまとまりが、一つある
const SHAPES: [(&str, &str); 7] = [
    // `task-<ハッシュ>` の中の `sk-` は、鍵ではない。文字で書いた改行（`\n`）の直後は、続きの語とみなさない
    (
        KEY,
        r"(?:^|[^A-Za-z0-9]|\\[nrt])(sk-(?:(?:ant|proj|svcacct|admin|None|or)-[A-Za-z0-9_\-]{20,}|[A-Za-z0-9]{20,}))",
    ),
    (
        KEY,
        r"(AIza[0-9A-Za-z_\-]{35}|(?:AKIA|ASIA)[0-9A-Z]{16}|gh[pousr]_[A-Za-z0-9]{36}|github_pat_[A-Za-z0-9_]{40,}|glpat-[A-Za-z0-9_\-]{20,}|npm_[A-Za-z0-9]{36}|pypi-[A-Za-z0-9_\-]{40,}|hf_[A-Za-z0-9]{30,}|GOCSPX-[A-Za-z0-9_\-]{20,})",
    ),
    (
        KEY,
        r"(xox[baprs]-[A-Za-z0-9\-]{10,}|xapp-[A-Za-z0-9\-]{20,}|tskey-[A-Za-z0-9_\-]{16,}|[sr]k_(?:live|test)_[A-Za-z0-9]{16,}|whsec_[A-Za-z0-9+/=]{20,}|SG\.[A-Za-z0-9_\-]{16,}\.[A-Za-z0-9_\-]{16,})",
    ),
    (
        TOKEN,
        r"(eyJ[A-Za-z0-9_\-]{10,}\.eyJ[A-Za-z0-9_\-]{10,}\.[A-Za-z0-9_\-]{10,}|ya29\.[A-Za-z0-9_\-]{20,})",
    ),
    (TOKEN, r"[Bb]earer\s+([A-Za-z0-9._~+/=\-]{16,})"),
    (
        PRIVATE,
        r"(-----BEGIN [A-Z ]*PRIVATE KEY|AGE-SECRET-KEY-1[0-9A-Z]{20,})",
    ),
    (IN_URL, r"[A-Za-z][A-Za-z0-9+.\-]*://[^\s/:@]*:([^\s/@]+)@"),
];

/// 名札。小さい文字にそろえた文の中で探す
const PASSWORDS: &str = "password|passwd|passphrase|pwd|パスワード|パスフレーズ|暗証番号";
const KEYS: &str = "api[ _-]?key|access[ _-]?key|secret[ _-]?key|private[ _-]?key|secret|token|credential\
    |apiキー|api鍵|アクセスキー|シークレットキー|シークレット|トークン|秘密鍵|秘密の鍵";
/// 名札と値の間
const BETWEEN: &str =
    r#"(?:の値)?["'`」)\]*]*(\s*(?:=>|->|→|:=|[:=]|は|が)\s*|\s+is\s+|[ \t]+)["'`「『(*]*([!-~]+)"#;

/// 値ではなく、値の決まりや方式の名前
const METHODS: &str = r"^(?:sha[0-9-]+|md5|utf-?(?:8|16|32)|argon2.*|pbkdf2.*|bcrypt.*|scrypt.*|oauth2?|base(?:32|64)(?:url)?|http2|v[0-9.]+|[0-9]+(?:days?|chars?|characters?|times|bytes|bits|min|sec|h))$";

struct Rules {
    shapes: Vec<(&'static str, Regex)>,
    passwords: Regex,
    keys: Regex,
    methods: Regex,
}

static RULES: LazyLock<Rules> = LazyLock::new(|| {
    let read = |own: &str| Regex::new(own).expect("決まった形の一覧は、正しい書き方");
    Rules {
        shapes: SHAPES.map(|(what, own)| (what, read(own))).into(),
        passwords: read(&format!("(?:{PASSWORDS}){BETWEEN}")),
        keys: read(&format!("(?:{KEYS}){BETWEEN}")),
        methods: read(METHODS),
    }
});

/// 見つけた所。行は、渡された文字列の中の、1から数えた番号
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Found {
    line: usize,
    what: &'static str,
}

/// 直した文と、その1バイトごとの、元の行
struct Flat {
    text: String,
    lines: Vec<usize>,
}

impl Flat {
    /// 全角の英数字と記号を、半角にする
    fn new(text: &str) -> Self {
        let mut own = Self {
            text: String::new(),
            lines: Vec::new(),
        };
        let mut line = 1;
        for c in text.chars() {
            let plain = match c {
                '\u{ff01}'..='\u{ff5e}' => char::from_u32(c as u32 - 0xfee0).unwrap_or(c),
                '\u{3000}' => ' ',
                c => c,
            };
            own.push(plain, line);
            line += usize::from(c == '\n');
        }
        own
    }

    fn push(&mut self, c: char, line: usize) {
        self.text.push(c);
        self.lines.resize(self.text.len(), line);
    }

    /// `%` で書いた文字を戻す。書いた所がなければ `None`
    fn decoded(&self) -> Option<Self> {
        let bytes = self.text.as_bytes();
        let hex = |at: usize| {
            let own = bytes.get(at..at + 3).filter(|own| own[0] == b'%')?;
            let digit = |own: u8| char::from(own).to_digit(16);
            u8::try_from(digit(own[1])? * 16 + digit(own[2])?).ok()
        };
        let mut own = Self {
            text: String::new(),
            lines: Vec::new(),
        };
        let (mut at, mut any) = (0, false);
        while let Some(c) = self.text[at..].chars().next() {
            let line = self.lines[at];
            let run: Vec<u8> = (0..).map_while(|no| hex(at + no * 3)).collect();
            if run.is_empty() {
                own.push(c, line);
                at += c.len_utf8();
                continue;
            }
            any = true;
            // 文字にならない所は、読める文字だけを残す
            for c in String::from_utf8_lossy(&run).chars() {
                own.push(c, line);
            }
            at += run.len() * 3;
        }
        any.then_some(own)
    }

    fn scan(&self, all: &mut Vec<Found>) {
        let rules = &*RULES;
        let mut put = |at: usize, what| {
            let line = self.lines[at];
            all.push(Found { line, what });
        };
        for (what, shape) in &rules.shapes {
            for own in shape.captures_iter(&self.text) {
                let Some(own) = own.get(1) else { continue };
                if fits(what, own.as_str()) {
                    put(own.start(), what);
                }
            }
        }
        let lower = self.text.to_ascii_lowercase();
        for (labels, is_password) in [(&rules.passwords, true), (&rules.keys, false)] {
            for own in labels.captures_iter(&lower) {
                let (Some(between), Some(value)) = (own.get(1), own.get(2)) else {
                    continue;
                };
                let next = lower[value.end()..].chars().next();
                let value = &self.text[value.range()];
                // 間が空白だけなら、文の続きのことが多い
                let loose = between.as_str().trim().is_empty();
                let found = match is_password {
                    true => is_password_value(value, next, loose),
                    false => is_key_value(value),
                };
                if found {
                    put(own.get(2).map_or(0, |own| own.start()), LABELED);
                }
            }
        }
    }
}

/// 決まった形に当たったもののうち、語をつないだだけのものを除く
fn fits(what: &str, own: &str) -> bool {
    match what {
        IN_URL => {
            let sample = ["pass", "password", "passwd", "pw", "secret", "token"];
            !is_blank(own)
                && own.contains(|c: char| c.is_ascii_alphanumeric())
                && !sample.contains(&&*own.to_ascii_lowercase())
        }
        PRIVATE => true,
        _ => own.contains(|c: char| c.is_ascii_digit()),
    }
}

/// 後で値を入れる所の書き方
fn is_blank(own: &str) -> bool {
    let shell = own.strip_prefix('$').map(value_of);
    let named = shell.is_some_and(|own| {
        let plain = |c: char| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_';
        !own.is_empty() && own.chars().all(plain)
    });
    named
        || ["${", "$(", "{", "<", "%("]
            .iter()
            .any(|head| own.starts_with(head))
}

/// パス、URL、ほかの記録への参照
fn is_place(own: &str) -> bool {
    let heads = [
        "/", "./", "../", "~/", "\\", "http://", "https://", "wmh:", "kbp:", "acz:", "git:",
    ];
    let drive = own.as_bytes().get(1..3);
    heads.iter().any(|head| own.starts_with(head))
        || drive.is_some_and(|own| own == b":\\" || own == b":/")
}

/// 値の終わりまで。後ろに続く記号を除く
fn value_of(own: &str) -> &str {
    let end = own.find([
        '"', '\'', '`', '<', '>', ',', ';', '&', '(', ')', '[', ']', '{', '}', '|',
    ]);
    own[..end.unwrap_or(own.len())].trim_end_matches(['.', ':', '!', '?', '*', '/', '\\'])
}

fn is_other(own: &str) -> bool {
    is_place(own) || RULES.methods.is_match(&own.to_ascii_lowercase())
}

fn counts(own: &str) -> (usize, usize) {
    let count = |is: fn(&char) -> bool| own.chars().filter(is).count();
    (
        count(char::is_ascii_alphabetic),
        count(char::is_ascii_digit),
    )
}

/// パスワードの名札に続く値。語だけのもの、`WMH-28` のような番号、「2026年」のような数は除く
fn is_password_value(own: &str, next: Option<char>, loose: bool) -> bool {
    if is_blank(own) {
        return false;
    }
    let whole = value_of(own);
    let ticket = whole.split_once('-').is_some_and(|(head, no)| {
        head.chars().all(|c| c.is_ascii_uppercase()) && no.chars().all(|c| c.is_ascii_digit())
    });
    if is_other(whole) || ticket {
        return false;
    }
    let (letters, digits) = counts(whole);
    let marks = whole.contains(['!', '@', '#', '$', '%', '^', '*']);
    let ended = next.is_none_or(|c| c.is_whitespace() || "。、」』でだをにと".contains(c));
    match (letters, digits) {
        (0, digits) => !loose && digits >= 4 && digits == whole.len() && ended,
        (_, 0) => !loose && marks && whole.len() >= 6,
        _ => whole.len() >= if loose { 6 } else { 4 },
    }
}

/// 鍵かトークンの名札に続く値。長く、語をつないだものには見えないもの
fn is_key_value(own: &str) -> bool {
    if is_blank(own) {
        return false;
    }
    let own = value_of(own);
    if is_other(own) || own.contains("://") || (own.contains('/') && own.contains('.')) {
        return false;
    }
    let (letters, digits) = counts(own);
    let mixed = own.contains(|c: char| c.is_ascii_uppercase())
        && own.contains(|c: char| c.is_ascii_lowercase());
    own.len() >= 12 && letters > 0 && digits > 0 && (mixed || digits > 1)
}

/// 秘密らしい所の、行と種類
fn find(text: &str) -> Vec<Found> {
    let mut all = Vec::new();
    let mut own = Flat::new(text);
    own.scan(&mut all);
    // 二重に `%` で書いたものも見る
    for _ in 0..3 {
        let Some(next) = own.decoded() else { break };
        own = next;
        own.scan(&mut all);
    }
    all.sort_unstable();
    all.dedup();
    // 名札と形の両方に当たった行は、形だけを知らせる
    let shaped: Vec<usize> = all
        .iter()
        .filter(|own| own.what != LABELED)
        .map(|own| own.line)
        .collect();
    all.retain(|own| own.what != LABELED || !shaped.contains(&own.line));
    all
}

/// プロバイダの名前が、鍵に見えるか。名前は、小文字と数字、`-`、`_` の32文字までなので、短い切れ端でも見る
fn is_secret_name(name: &str) -> bool {
    if !find(name).is_empty() {
        return true;
    }
    let digits = |own: &str| own.chars().filter(char::is_ascii_digit).count();
    let heads = [
        "sk-",
        "sk_",
        "ghp_",
        "gho_",
        "ghu_",
        "ghs_",
        "ghr_",
        "github_pat_",
        "glpat-",
        "akia",
        "asia",
        "aiza",
        "xoxb-",
        "xoxp-",
        "xoxa-",
        "xoxr-",
        "xoxs-",
        "xapp-",
        "tskey-",
        "npm_",
        "pypi-",
        "hf_",
    ];
    let mut heads = heads.iter().filter_map(|head| name.strip_prefix(head));
    heads.any(|rest| rest.len() >= 8 && digits(rest) > 0)
        || name.split(['-', '_']).any(|own| {
            let count = digits(own);
            own.len() >= 16 && count >= 3 && own.len() - count >= 3
        })
}

/// 項目の中の文字を、すべて見る。`named` は、名前に使う鍵（プロバイダの名前）の中か
fn walk(value: &Value, place: &str, named: bool, put: &mut dyn FnMut(&str, Found)) {
    match value {
        Value::String(own) => find(own).into_iter().for_each(|own| put(place, own)),
        Value::Array(all) => {
            for own in all {
                walk(own, place, named, put);
            }
        }
        Value::Object(all) => {
            for (name, own) in all {
                if named && is_secret_name(name) {
                    put(place, Found { line: 0, what: KEY });
                }
                walk(own, place, name == "except", put);
            }
        }
        _ => {}
    }
}

/// 知らせる所の数の上限
const MOST: usize = 5;

/// 操作の入力を見て、秘密らしい所があれば、断る理由を返す。`fields` は、項目の名前を確かめた後のもの。
/// 見るのは入力だけなので、対象の有無も、送れるかも、返事からは分からない
pub fn check(
    operation: &str,
    fields: &Value,
    source: Option<&Ref>,
    conversation: &Conversation,
) -> Option<Refusal> {
    let mut all: Vec<String> = Vec::new();
    let mut put = |place: &str, own: Found| {
        let line = match own.line {
            0 => "プロバイダの名前".into(),
            line => format!("{line}行目"),
        };
        let own = format!("{place}の{line}に、{}", own.what);
        if !all.contains(&own) {
            all.push(own);
        }
    };
    for (name, value) in fields.as_object().into_iter().flatten() {
        match value {
            Value::Array(each) => {
                for (no, own) in each.iter().enumerate() {
                    walk(own, &format!("{name} の{}件目", no + 1), false, &mut put);
                }
            }
            own => walk(own, &format!("{name} "), false, &mut put),
        }
    }
    if let Some(own) = source {
        walk(&own.to_string().into(), "発端", false, &mut put);
    }
    if let Conversation::Value(ai) = conversation {
        for (name, _) in ai.exceptions() {
            if is_secret_name(name.as_str()) {
                put("会話の値のファイル", Found { line: 0, what: KEY });
            }
        }
    }
    let rest = all.len().saturating_sub(MOST);
    if all.is_empty() {
        return None;
    }
    all.truncate(MOST);
    let rest = match rest {
        0 => String::new(),
        rest => format!("。ほかに{rest}か所にもある"),
    };
    let places = all.join("がある。");
    let message = format!("{places}がある{rest}。消すか、秘密ではないと確かめてください");
    // 操作の名前は決まった表のもので、呼び出し一回に一度だけ作る
    let next = String::leak(format!("{operation} --secret-checked"));
    Some(Refusal {
        rule: Some(28),
        next: vec![next],
        ..Refusal::new("blocked", message)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 鍵の形の文字列を、ソースにそのまま書かないために、分けて渡す
    fn join(parts: &[&str]) -> String {
        parts.concat()
    }

    fn kinds(text: &str) -> Vec<(usize, &'static str)> {
        let all = find(text).into_iter();
        all.map(|own| (own.line, own.what)).collect()
    }

    /// よくある鍵とトークンの形
    #[test]
    fn wmh_28_common_shapes_are_found() {
        let body = "a1B2".repeat(12);
        for head in [
            "sk-ant-",
            "sk-",
            "sk-proj-",
            "sk-svcacct-",
            "sk-or-",
            "tskey-auth-",
            "github_pat_",
            "xoxb-",
            "xapp-",
            "glpat-",
            "sk_live_",
            "rk_test_",
            "whsec_",
            "GOCSPX-",
            "hf_",
            "pypi-",
        ] {
            let own = join(&["使う鍵は", head, &body, "です"]);
            assert_eq!(kinds(&own), [(1, KEY)], "{head}");
        }
        for head in ["ghp_", "gho_", "ghs_", "ghu_", "ghr_", "npm_"] {
            assert_eq!(kinds(&join(&[head, &body[..36]])), [(1, KEY)], "{head}");
        }
        assert_eq!(kinds(&join(&["AKIA", &"Q7".repeat(8)])), [(1, KEY)]);
        assert_eq!(kinds(&join(&["AIza", &body[..35]])), [(1, KEY)]);
        assert_eq!(
            kinds(&join(&["SG.", &body[..22], ".", &body[..43]])),
            [(1, KEY)]
        );
        let token = join(&["eyJ", &body[..20], ".eyJ", &body[..20], ".", &body]);
        assert_eq!(kinds(&token), [(1, TOKEN)]);
        let header = join(&["Authorization: Bearer ", &body]);
        assert_eq!(kinds(&header), [(1, TOKEN)]);
        let block = join(&["次の鍵\n\n-----BEGIN RSA PRIVATE", " KEY-----\nMIIE"]);
        assert_eq!(kinds(&block), [(3, PRIVATE)]);
        let url = join(&["postgres://app:", "h4nter@db.example/main"]);
        assert_eq!(kinds(&url), [(1, IN_URL)]);
    }

    /// 前の文字、改行の書き方、全角、`%` で書いた文字で、見逃さない
    #[test]
    fn wmh_28_disguised_keys_are_found() {
        let body = "a1B2".repeat(12);
        let key = join(&["sk-ant-", &body]);
        for head in ["", "-", "_", "=", "\"", "は", "\n", "\\n", "\\t", "/", "("] {
            let line = 1 + usize::from(head == "\n");
            assert_eq!(kinds(&join(&[head, &key])), [(line, KEY)], "{head:?}");
        }
        let escape = |own: &str| own.replace('-', "%2D");
        let urls = [
            join(&["https://example.com/?k=", &escape(&key)]),
            join(&["https://example.com/?next=%2F", &key]),
            join(&[
                "https://example.com/?u=",
                &escape(&escape(&key)).replace('%', "%25"),
            ]),
        ];
        for own in &urls {
            assert_eq!(kinds(&format!("一行目\n{own}")), [(2, KEY)], "{own}");
        }
        let whole: String = key.bytes().map(|own| format!("%{own:02x}")).collect();
        assert_eq!(kinds(&whole), [(1, KEY)]);
        // `%0A` は、元の行を増やさない
        assert_eq!(kinds(&format!("%0A%0A\n{whole}")), [(2, KEY)]);
        let wide = |own: &str| {
            let own = own
                .chars()
                .map(|c| char::from_u32(c as u32 + 0xfee0).unwrap());
            own.collect::<String>()
        };
        assert_eq!(kinds(&wide(&key)), [(1, KEY)]);
        assert_eq!(
            kinds(&format!("パスワード：{}", wide("h4nter"))),
            [(1, LABELED)]
        );
        // 文字にならない書き方で、止まらない
        for own in ["%", "%2", "100%", "%zz", "%ff%2D", "%E3%83", "あ%"] {
            assert_eq!(kinds(own), []);
        }
    }

    /// 名札に続く値
    #[test]
    fn wmh_28_values_after_a_label_are_found() {
        let long = "a1B2".repeat(4);
        for (head, value, tail) in [
            ("パスワード: ", "h4nter", ""),
            ("パスワードは「", "h4nter", "」です"),
            ("パスワードは", "2468", "です"),
            ("暗証番号＝", "2468", ""),
            ("パスワード:\n", "h4nter", ""),
            ("パスワード ", "h4nter", " で入る"),
            ("password=", "h4nter", "&user=app"),
            ("Password is ", "h4nter", "."),
            ("{\"password\": \"", "h4nter", "\", \"user\": \"app\"}"),
            ("DB_PASSWORD='", "p@ssing!word", "'"),
            ("**パスワード**: `", "h4nter", "`"),
            ("password%3D", "h4nter", ""),
            (
                "%E3%83%91%E3%82%B9%E3%83%AF%E3%83%BC%E3%83%89:",
                "h4nter",
                "",
            ),
            ("api_key = ", &long, ""),
            ("APIキー：", &long, "を使う"),
            ("X-Api-Key: ", &long, ""),
            ("AWS_SECRET_ACCESS_KEY=", &long, ""),
            ("トークンは", &long, ""),
        ] {
            let own = join(&[head, value, tail]);
            let line = 1 + head.matches('\n').count();
            assert_eq!(kinds(&own), [(line, LABELED)], "{own}");
        }
    }

    /// 秘密ではない、よくある文を断らない
    #[test]
    fn wmh_28_ordinary_words_are_not_secrets() {
        let hash = "0a1b2c3d".repeat(5);
        let id = "01QAP8QZ00KXPWZNCZD2D0RY74";
        for own in [
            format!("task-{hash}"),
            format!("work/task-{hash}/disk-{hash}"),
            format!("コミット {hash}"),
            format!("wmh:task/{id}@3#sec=パスワードの扱い"),
            format!("git:example@{hash}:docs/token2/readme.md"),
            "sk-で始まる鍵。sk-short、risk-assessment-of-the-whole-project-plan".into(),
            join(&["sk-proj", "-the-whole-plan-of-the-project"]),
            "パスワードは8文字以上にする。パスワードは2026年に変える".into(),
            "パスワード: SHA256で照合する。password: argon2id".into(),
            "パスワードはwmh.tomlに書かない。パスワード: WMH-28を参照".into(),
            "password: string, password: required!, password = \"\"".into(),
            "password: ${DB_PASSWORD1}, token: $API_TOKEN_1234, api_key: <your-key-1234567>".into(),
            "PWD=/srv/app1/work pwd: C:/work1/app2".into(),
            "max_tokens: 120000, token: 4096, トークン: 60000".into(),
            "トークンは docs/detail2.md の12章。secret-checked を付ける".into(),
            "token: tokenizer-v2-large".into(),
            "https://user:password@example.com https://example.com:8080/a@b".into(),
            "パスワードを3回間違えた。暗証番号は4桁。パスワードの長さは12".into(),
            "トークン: https://example.com/a1b2c3d4e5f6".into(),
        ] {
            assert_eq!(kinds(&own), [], "{own}");
        }
    }

    /// プロバイダの名前は、短い切れ端でも見る。ふつうの名前は断らない
    #[test]
    fn wmh_28_a_provider_name_can_hide_a_key() {
        let hex = "0a1b2c3d".repeat(4);
        for own in [
            &*join(&["sk-", "a1b2c3d4e5"]),
            &hex,
            &join(&["ghp_", "a1b2c3d4"]),
        ] {
            assert!(is_secret_name(own), "{own}");
        }
        for own in [
            "claude",
            "codex",
            "openai-gpt-5",
            "gemini-2-5-pro",
            "qwen2-5-coder32b",
            "sk-telecom",
            "local_llama3-70b-instruct",
        ] {
            assert!(!is_secret_name(own), "{own}");
        }
    }

    /// 場所は、項目の名前、何件目か、行だけで示し、文字を出さない。数が多ければ、まとめる
    #[test]
    fn wmh_28_places_are_told_without_the_words() {
        let key = join(&["sk-ant-", &"a1B2".repeat(12)]);
        let fields = serde_json::json!({
            "title": "題", "body": format!("一\n{key}\n三"),
            "conditions": ["条件", {"text": format!("{key}\n{key}")}],
            "ai": {"all": "allow", "except": {(join(&["sk-", "a1b2c3d4e5"])): "deny"}},
        });
        let source = Ref::parse(&format!("url:https://example.com/{key}"));
        let own = check(
            "task add",
            &fields,
            source.as_ref(),
            &Conversation::NotGiven,
        )
        .unwrap();
        assert_eq!((own.code, own.rule), ("blocked", Some(28)));
        assert_eq!(own.next, ["task add --secret-checked"]);
        for place in [
            "body の2行目に",
            "conditions の2件目の1行目に",
            "conditions の2件目の2行目に",
            "ai のプロバイダの名前に",
        ] {
            assert!(own.message.contains(place), "{place} {}", own.message);
        }
        assert!(!own.message.contains("a1"));
        // 約束の例と同じ文
        let example = include_str!("../../../contracts/wmh-io/examples/doc-add.secret.json");
        let example: Value = serde_json::from_str(example).unwrap();
        let one = serde_json::json!({"title": "つなぎ方", "body": format!("使い方\n{key}")});
        let own = check("doc add", &one, None, &Conversation::NotGiven).unwrap();
        assert_eq!(own.message, example["stdout"]["error"]["message"]);
        assert_eq!(own.next, ["doc add --secret-checked"]);
        let many = serde_json::json!({"body": format!("{key}\n").repeat(9)});
        let own = check("doc add", &many, None, &Conversation::NotGiven).unwrap();
        assert!(own.message.contains("ほかに4か所"), "{}", own.message);
        let none = serde_json::json!({"title": "題"});
        assert!(check("task add", &none, None, &Conversation::NotGiven).is_none());
    }
}
