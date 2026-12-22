//! コミットしてはいけないものを、中身から見分ける。Git には触れない。

use regex::Regex;
use sha2::{Digest, Sha256};

/// 設定（repo-guard.toml）。
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub max_bytes: usize,
    pub extensions: Vec<String>,
    pub files: Vec<String>,
    pub authors: Vec<String>,
    #[serde(default)]
    pub automation_emails: Vec<String>,
    #[serde(default)]
    pub exceptions: Vec<Exception>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Exception {
    pub path: String,
    pub sha256: String,
}

/// 見つけた種類と行番号（0 はファイル全体）。見つけた文字列は持たない。
pub type Hit = (&'static str, usize);

/// ドライブ付き、Git Bash・WSL、Unix の形で、人のフォルダを指す絶対パス。
/// 区切りの重なりと、大文字小文字の違いも拾う。
const PATHS: [&str; 3] = [
    r#"(?i)(?:^|[^a-z0-9]|\\[nrt])[a-z]:[\\/]+(?:users|documents and settings)[\\/]+[^\s\\/<>"'`$%{}*|?:.]"#,
    r#"(?i)(?:^|[^a-z0-9_.\-/>}]|\\[nrt]|file://)/+(?:mnt/+)?[a-z]/+users/+[^\s\\/<>"'`$%{}*|?:.]"#,
    r#"(?i)(?:^|[^a-z0-9_.\-/>}~]|\\[nrt]|file://)/+(?:home|users)/+[^\s\\/<>"'`$%{}*|?:.]"#,
];

/// 鍵は、直前の文字によらず見つける。
const KEYS: [&str; 9] = [
    r"sk-ant-[A-Za-z0-9_\-]{20,}",
    r"sk-[A-Za-z0-9]{32,}",
    r"sk-(?:proj|svcacct|admin|None)-[A-Za-z0-9_\-]{20,}",
    r"AIza[0-9A-Za-z_\-]{35}",
    r"gh[pousr]_[A-Za-z0-9]{36}|github_pat_[A-Za-z0-9_]{40,}",
    r"(?:AKIA|ASIA)[0-9A-Z]{16}",
    r"xox[baprs]-[A-Za-z0-9\-]{10,}",
    r"-----BEGIN [A-Z ]*PRIVATE KEY[A-Z ]*-----",
    r"tskey-[A-Za-z0-9_\-]{16,}",
];

/// 名前を伏せるためだけの、広い判定。
const ALIKE: &str =
    r"(?i)@|(?:gh[pousr]_|github_pat_|sk-|akia|asia|aiza|xox[a-z]-|tskey-)[a-z0-9_\-]{8,}";

/// 引用符付きの宛名と、国際化ドメインも含む。
const EMAIL: &str = r#"(?i)(?:"[^"\r\n]+"|[\p{L}\p{M}\p{N}._%+\-]+)@((?:[\p{L}\p{M}\p{N}\-]+\.)+(?:xn--[a-z0-9\-]+|[a-z]{2,}|[\p{L}\p{M}--a-z]{2,}))"#;

/// `git@ホスト:組/名前` の、ホストより後ろ。
const SCP_PATH: &str = r"^:/?[\w.~\-]+(?:/[\w.\-]+)+|^:/?[\w.\-]+\.git(?-u:\b)";

/// 半角カナ U+FF61..U+FF9F に対応する全角の文字。
const KANA: &str = "。「」、・ヲァィゥェォャュョッーアイウエオカキクケコサシスセソタチツテトナニヌネノハヒフヘホマミムメモヤユヨラリルレロワン\u{3099}\u{309A}";

/// 濁点・半濁点を前のかなと合わせた1文字。ワ゛（ヷ）の仲間は合わせない。
fn voiced(base: char, mark: char) -> Option<char> {
    let next = |n| char::from_u32(base as u32 + n);
    match mark {
        '\u{309A}' | '゜' => "はひふへほハヒフヘホ".contains(base).then(|| next(2))?,
        '\u{3099}' | '゛' if base == 'ウ' => Some('ヴ'),
        '\u{3099}' | '゛' => {
            "かきくけこさしすせそたちつてとはひふへほカキクケコサシスセソタチツテトハヒフヘホ"
                .contains(base)
                .then(|| next(1))?
        }
        _ => None,
    }
}

/// 大文字と小文字、全角と半角の違いをなくす。
fn fold(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        let c = match c as u32 {
            0xFF01..=0xFF5E => char::from_u32(c as u32 - 0xFEE0).unwrap_or(c),
            0xFF61..=0xFF9F => KANA.chars().nth(c as usize - 0xFF61).unwrap_or(c),
            0x3000 => ' ',
            _ => c,
        };
        match out.chars().last().and_then(|base| voiced(base, c)) {
            Some(joined) => {
                out.pop();
                out.push(joined);
            }
            None => out.extend(c.to_lowercase()),
        }
    }
    out
}

/// 語の一覧。1行に1語、`#` で始まる行は注記。使えない一覧は断る。
pub fn parse_words(text: &str) -> Result<Vec<String>, &'static str> {
    // UTF-16 で保存した一覧は、NUL が混じる。
    if text
        .chars()
        .any(|c| c.is_control() && !"\t\r\n".contains(c))
    {
        return Err("語の一覧に NUL などの制御文字がある（UTF-8 で保存する）");
    }
    let words: Vec<String> = (text.replace('\u{feff}', "").split(['\r', '\n']))
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(fold)
        .collect();
    match words.iter().any(|w| w.chars().any(char::is_alphanumeric)) {
        true => Ok(words),
        false => Err("語の一覧に使える語がない"),
    }
}

/// 英数字で始まる（終わる）語は、その側に英数字が続かないときだけ当たる。
fn has_word(line: &str, word: &str) -> bool {
    let alnum = |c: Option<char>| c.is_some_and(|c| c.is_ascii_alphanumeric());
    line.char_indices().any(|(i, _)| {
        line[i..].starts_with(word)
            && !(alnum(word.chars().next()) && alnum(line[..i].chars().next_back()))
            && !(alnum(word.chars().next_back()) && alnum(line[i + word.len()..].chars().next()))
    })
}

/// 名前の全体が `[id]` のように閉じた置き場所か、正規表現の否定 `[^`。
fn is_placeholder(name: &str) -> bool {
    let closed = name.strip_prefix('[').and_then(|n| n.split_once(']'));
    let ends = |c: char| c.is_whitespace() || "/\\\"'`),:;?#|<>}。、）」".contains(c);
    name.starts_with("[^")
        || closed.is_some_and(|(inner, after)| {
            !inner.contains(['/', '\\']) && after.chars().next().is_none_or(ends)
        })
}

/// 置き場所でないパスが、行のどこかにあるか。
fn has_path(pattern: &Regex, line: &str) -> bool {
    let mut from = 0;
    while let Some(found) = pattern.find_at(line, from) {
        // 一致の最後の1文字が、名前の始まり。
        let last = found.as_str().char_indices().next_back();
        from = found.start() + last.map_or(0, |(i, _)| i);
        if !is_placeholder(&line[from..]) {
            return true;
        }
    }
    false
}

/// 領域の終わりには使われない、ファイルの拡張子。引用符付きの宛名にだけ使う。
const FILE_ENDS: [&str; 7] = ["json", "jsonl", "log", "toml", "txt", "yaml", "yml"];

/// `at` の引用符が、文字列の終わりか。同じ書き方（`"` か `\"`）の引用符が、前に奇数個ある。
fn closes_quote(line: &str, at: usize) -> bool {
    let escaped = |i: usize| line[..i].ends_with('\\');
    let same = |i: &usize| escaped(*i) == escaped(at);
    line[..at]
        .match_indices('"')
        .map(|(i, _)| i)
        .filter(same)
        .count()
        % 2
        == 1
}

/// 例の領域。
fn is_example(domain: &str) -> bool {
    let d = domain.to_ascii_lowercase();
    ["example.com", "example.org", "example.net"]
        .iter()
        .any(|e| d == *e || d.ends_with(&format!(".{e}")))
        || [".example", ".test", ".invalid", ".localhost"]
            .iter()
            .any(|t| d.ends_with(t))
}

pub struct Rules {
    pub config: Config,
    words: Vec<String>,
    paths: Vec<Regex>,
    keys: Vec<Regex>,
    email: Regex,
    scp_path: Regex,
    alike: Regex,
    session: Regex,
    thread: Regex,
    role: Regex,
}

// 式はすべて定数なので、失敗は道具の誤り。
fn re(pattern: &str) -> Regex {
    Regex::new(pattern).expect("constant pattern")
}

impl Rules {
    /// `words` は `parse_words` の結果。
    pub fn new(config: Config, words: &[String]) -> Rules {
        Rules {
            config,
            words: words.to_vec(),
            paths: PATHS.iter().map(|p| re(p)).collect(),
            keys: KEYS.iter().map(|p| re(p)).collect(),
            email: re(EMAIL),
            scp_path: re(SCP_PATH),
            alike: re(ALIKE),
            session: re(r#""sessionId"\s*:\s*"|"thread_events"\s*:"#),
            thread: re(r#""(?:thread_id|session_id)"\s*:\s*["0-9]"#),
            role: re(r#""role"\s*:\s*""#),
        }
    }

    /// 1行ずつ、パス・鍵・メール・語を調べる（G3〜G6）。
    pub fn text(&self, text: &str) -> Vec<Hit> {
        let mut hits = Vec::new();
        for (i, line) in text.lines().enumerate() {
            if self.paths.iter().any(|r| has_path(r, line)) {
                hits.push(("絶対パス", i + 1));
            }
            hits.extend(self.name(line).into_iter().map(|kind| (kind, i + 1)));
        }
        hits
    }

    /// `git@` で始まる Git の接続先は、メールではない。
    fn is_git_remote(&self, line: &str, found: std::ops::Range<usize>) -> bool {
        let after = &line[found.end..];
        line[found.start..].starts_with("git@")
            && (self.scp_path.is_match(after)
                || line[..found.start].ends_with("ssh://") && after.starts_with(['/', ':']))
    }

    /// 結果に名前を出してはいけないか。見つける決まりより広く伏せる。
    pub fn hides(&self, name: &str) -> bool {
        let long_token = |w: &str| {
            w.len() >= 20
                && w.contains(|c: char| c.is_ascii_digit())
                && w.contains(|c: char| c.is_ascii_alphabetic())
        };
        !self.text(name).is_empty()
            || self.alike.is_match(name)
            || name
                .split(|c: char| !c.is_ascii_alphanumeric())
                .any(long_token)
    }

    /// ファイル名や参照名にも当てる決まり（鍵・メール・語）。
    pub fn name(&self, name: &str) -> Vec<&'static str> {
        let mut kinds = Vec::new();
        if self.keys.iter().any(|r| r.is_match(name)) {
            kinds.push("鍵");
        }
        let automation = &self.config.automation_emails;
        let mut from = 0;
        while let Some(c) = self.email.captures_at(name, from) {
            let whole = c.get(0).map_or(0..0, |m| m.range());
            let last = c[1].rsplit('.').next().unwrap_or_default();
            let file = FILE_ENDS.iter().any(|e| e.eq_ignore_ascii_case(last));
            if c[0].starts_with('"') && (file || closes_quote(name, whole.start)) {
                // `"A", "@b.jsonl"` の `", "` を、引用符付きの宛名と読まない。中は調べ直す。
                from = whole.start + 1;
                continue;
            }
            from = whole.end;
            // 前に続く日本語は、アドレスに含めない。
            let address = c[0].trim_start_matches(|c: char| !c.is_ascii());
            if !is_example(&c[1])
                && !automation.iter().any(|a| a.eq_ignore_ascii_case(address))
                && !self.is_git_remote(name, whole.end - address.len()..whole.end)
            {
                kinds.push("メール");
                break;
            }
        }
        if !self.words.is_empty() {
            let folded = fold(name);
            if self.words.iter().any(|w| has_word(&folded, w)) {
                kinds.push("語");
            }
        }
        kinds
    }

    /// 1ファイルの中身（G1・G2・G7 と、行ごとの決まり）。
    pub fn file(&self, path: &str, bytes: &[u8]) -> Vec<Hit> {
        let digest = Sha256::digest(bytes);
        let sha256: String = digest.iter().map(|b| format!("{b:02x}")).collect();
        let excepted = (self.config.exceptions.iter())
            .any(|e| e.path == path && e.sha256.eq_ignore_ascii_case(&sha256));
        let base = path.rsplit('/').next().unwrap_or(path);
        let listed = self.config.files.iter().any(|f| f == base)
            || base.rsplit_once('.').is_some_and(|(_, ext)| {
                self.config
                    .extensions
                    .iter()
                    .any(|x| x.eq_ignore_ascii_case(ext))
            });
        let mut hits = Vec::new();
        if bytes.starts_with(b"SQLite format 3\0") {
            hits.push(("SQLiteのDB", 0));
        }
        if !excepted {
            if !listed {
                hits.push(("種類外", 0));
            }
            // 断るので、この先の中身は調べない。
            if bytes.len() > self.config.max_bytes {
                hits.push(("大きすぎ", 0));
                return hits;
            }
            if bytes.contains(&0) {
                hits.push(("NULを含む", 0));
                return hits;
            }
            if std::str::from_utf8(bytes).is_err() {
                hits.push(("UTF-8でない", 0));
                return hits;
            }
        }
        // 例外の1件は、読める範囲を同じ決まりで調べる。
        let text = String::from_utf8_lossy(bytes);
        if self.session.is_match(&text)
            || (self.thread.is_match(&text) && self.role.is_match(&text))
        {
            hits.push(("会話の記録", 0));
        }
        hits.extend(self.text(&text));
        hits
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // 見つかるべき見本は、この道具自身に当たらないように実行時に組み立てる。
    fn join(parts: &[&str]) -> String {
        parts.concat()
    }

    fn rules(words: &str) -> Rules {
        let config = toml::from_str(
            "max_bytes = 64\nextensions = [\"md\"]\nfiles = [\"LICENSE\"]\nauthors = []\n\
             automation_emails = [\"noreply@anthropic.com\"]",
        );
        // 語を使わない試験は、空の一覧にする。
        Rules::new(config.unwrap(), &parse_words(words).unwrap_or_default())
    }

    fn kinds(rules: &Rules, text: &str) -> Vec<&'static str> {
        rules.text(text).into_iter().map(|h| h.0).collect()
    }

    #[test]
    fn g1_only_listed_types_and_exact_exceptions() {
        let mut r = rules("");
        assert!(r.file("docs/a.MD", b"ok").is_empty());
        assert!(r.file("x/LICENSE", b"ok").is_empty());
        assert_eq!(r.file("a.exe", b"ok"), [("種類外", 0)]);
        except(&mut r, "a.exe", b"ok");
        assert!(r.file("a.exe", b"ok").is_empty());
        assert_eq!(r.file("b.exe", b"ok"), [("種類外", 0)]);
        assert_eq!(r.file("a.exe", b"ng"), [("種類外", 0)]);
    }

    #[test]
    fn g2_unreadable_content_is_rejected_not_skipped() {
        let r = rules("");
        assert_eq!(r.file("a.md", &[b'a'; 65]), [("大きすぎ", 0)]);
        assert_eq!(r.file("a.md", &[0x93, 0xfa]), [("UTF-8でない", 0)]);
        assert_eq!(r.file("a.md", b"a\0b"), [("NULを含む", 0)]);
    }

    #[test]
    fn g3_paths_into_a_persons_folder() {
        let r = rules("");
        let (u, h) = (join(&["Us", "ers"]), join(&["ho", "me"]));
        for bad in [
            format!(r"C:\{u}\zed"),
            format!("C:/{u}/zed"),
            format!(r"C:\\{u}\\zed"),
            format!("/c/{u}/zed"),
            format!("/mnt/c/{u}/zed"),
            format!("/{h}/zed"),
            format!("/{u}/zed"),
            format!("file:///C:/{u}/zed"),
            format!("file:///{h}/zed"),
            format!("`/{h}/zed`"),
            format!("root=C:/{u}/山田\r"),
            format!(r"a\nC:/{u}/zed"),
            format!(r"a\t/{h}/zed"),
            // `[` で始まる名前は、閉じた置き場所の全体でなければ止める。
            format!("C:/{u}/[QA]zed/a"),
            format!("/{h}/[qa]zed/a"),
            format!("/{h}/[qa"),
            format!("/{u}/[id] /{h}/zed"),
        ] {
            assert_eq!(kinds(&r, &bad), ["絶対パス"], "{}", bad.len());
        }
        for ok in [
            "<home>/dev",
            "C:/Users/<user>/dev",
            "D:/cosmos",
            "/home/<user>",
            "/home/$USER",
            "https://example.com/home/page",
            "/api/users/1",
            "C:/Users/...",
            "/users/[id]/posts",
            "C:/Users/[name]",
            "`/home/[user]`",
            "/users/[^/]+",
        ] {
            assert!(r.text(ok).is_empty(), "{ok}");
        }
    }

    #[test]
    fn g4_key_shapes() {
        let r = rules("");
        let body = "a1B2".repeat(12);
        for head in [
            "sk-ant-",
            "sk-",
            "sk-proj-",
            "sk-svcacct-",
            "tskey-auth-",
            "github_pat_",
        ] {
            assert_eq!(kinds(&r, &join(&["k = ", head, &body])), ["鍵"], "{head}");
        }
        for head in ["ghp_", "gho_", "ghs_", "ghu_", "ghr_"] {
            assert_eq!(kinds(&r, &join(&[head, &body[..36]])), ["鍵"], "{head}");
        }
        assert_eq!(kinds(&r, &join(&["AKIA", &"Q7".repeat(8)])), ["鍵"]);
        assert_eq!(kinds(&r, &join(&["AIza", &body[..35]])), ["鍵"]);
        assert_eq!(kinds(&r, &join(&["xoxb-", &body])), ["鍵"]);
        assert_eq!(
            kinds(&r, &join(&["-----BEGIN RSA PRIVATE", " KEY-----"])),
            ["鍵"]
        );
        assert!(r.text("task-list, sk-short").is_empty());
    }

    #[test]
    fn g5_email_addresses() {
        let r = rules("");
        let bad = join(&["someone", "@", "corp.co.jp"]);
        assert_eq!(kinds(&r, &format!("a <{bad}>")), ["メール"]);
        assert!(
            r.text("a@example.com b@sub.example.org c@host.invalid")
                .is_empty()
        );
        assert!(
            r.text("Co-Authored-By: X <noreply@anthropic.com>")
                .is_empty()
        );
        assert!(r.text("@types/node react@18.2.0").is_empty());
    }

    #[test]
    fn g6_words_ignore_case_and_width() {
        let r = rules("\u{feff}# 注記\nZorb\n\n架空太郎\nガンマ\n");
        for bad in [
            "zORB!",
            "ＺＯＲＢ",
            "x_zorb.md",
            "私は架空太郎です",
            "ｶﾞﾝﾏ線",
        ] {
            assert_eq!(kinds(&r, bad), ["語"], "{bad}");
        }
        assert!(r.text("zorbing azorb zorb2 注記 カンマ").is_empty());
        assert_eq!(r.name("dir/Zorb memo.md"), ["語"]);
    }

    #[test]
    fn g7_chat_logs_and_sqlite_whatever_the_extension() {
        let r = rules("");
        let q = |k: &str| format!("\"{k}\": \"v\"");
        for bad in [
            q("sessionId"),
            format!("{{{},\n {}}}", q("thread_id"), q("role")),
        ] {
            assert_eq!(r.file("LICENSE", bad.as_bytes()), [("会話の記録", 0)]);
        }
        assert!(
            r.file("a.md", b"const sessionId: string; \"role\": \"x\"")
                .is_empty()
        );
        assert_eq!(
            r.file("a.md", b"SQLite format 3\0"),
            [("SQLiteのDB", 0), ("NULを含む", 0)]
        );
    }

    fn except(rules: &mut Rules, path: &str, bytes: &[u8]) {
        let digest = Sha256::digest(bytes);
        rules.config.exceptions.push(Exception {
            path: path.into(),
            sha256: digest.iter().map(|b| format!("{b:02x}")).collect(),
        });
    }

    #[test]
    fn g1_exceptions_never_cover_keys_chats_or_databases() {
        let mut r = rules("");
        for (bytes, kind) in [
            (join(&["ghp_", &"a1".repeat(18)]).into_bytes(), "鍵"),
            (b"{\"sessionId\": \"v\"}".to_vec(), "会話の記録"),
            (b"SQLite format 3\0".to_vec(), "SQLiteのDB"),
        ] {
            except(&mut r, "a.bin", &bytes);
            assert_eq!(r.file("a.bin", &bytes)[0].0, kind);
        }
    }

    #[test]
    fn g2_exceptions_cover_size_broken_utf8_and_nul() {
        let mut r = rules("");
        for bytes in [vec![b'a'; 65], vec![0x93, 0xfa], b"a\0b".to_vec()] {
            except(&mut r, "a.md", &bytes);
            assert!(r.file("a.md", &bytes).is_empty());
        }
    }

    #[test]
    fn g3_repeated_slashes_and_lowercase() {
        let r = rules("");
        let (u, h) = (join(&["us", "ers"]), join(&["ho", "me"]));
        for bad in [
            format!("/{h}//zed"),
            format!("/{u}/zed"),
            format!("//{h}/zed"),
            format!("/mnt//c//{u}//zed"),
            format!("cd /{}/zed", h.to_uppercase()),
        ] {
            assert_eq!(kinds(&r, &bad), ["絶対パス"], "{bad:.3}");
        }
    }

    #[test]
    fn g4_keys_whatever_precedes_them() {
        let r = rules("");
        let body = "a1B2".repeat(12);
        for key in [
            join(&["ghp_", &body[..36]]),
            join(&["sk-", &body]),
            join(&["sk-proj-", &body]),
            join(&["AKIA", &"Q7".repeat(8)]),
            join(&["tskey-", &body]),
        ] {
            for text in [format!("鍵{key}"), format!("x_{key}"), format!("{key}です")] {
                assert_eq!(kinds(&r, &text), ["鍵"], "{text:.6}");
            }
        }
    }

    #[test]
    fn g5_quoted_and_international_addresses() {
        let r = rules("");
        for (local, domain) in [
            ("\"two words\"", "corp.co.jp"),
            ("a", "日本語.jp"),
            ("山田", "corp.co.jp"),
            ("a", "例え.みんな"),
            ("a", "xn--wgv71a.xn--p1ai"),
        ] {
            let bad = join(&["宛先 ", local, "@", domain]);
            assert_eq!(kinds(&r, &bad), ["メール"], "{domain}");
        }
        assert!(r.text("a@example.comです").is_empty());
        assert!(r.text("詳しくはnoreply@anthropic.comまで").is_empty());
    }

    #[test]
    fn g5_end_of_a_string_does_not_start_an_address() {
        let r = rules("");
        for ok in [
            r#"x("A", "@ai.jsonl")"#,
            r#"set A="1" B="@ai.jsonl""#,
            r#".env("KBP_AI", "@run/k/ai.jsonl")"#,
            r#""{\"A\": \"1\", \"B\": \"@ai.jsonl\"}""#,
        ] {
            assert!(r.text(ok).is_empty(), "{ok}");
        }
        let (at, inner) = (join(&["@", "corp.co.jp"]), "\"two words\"");
        for bad in [
            format!(r#"x("A", {inner}{at})"#),
            format!(r#"x("A", me{at}, "@ai.jsonl")"#),
            format!(r#"x("A", "me{at}")"#),
            format!(r#""to \"two words\"{at}""#),
        ] {
            assert_eq!(kinds(&r, &bad), ["メール"], "{}", bad.len());
        }
    }

    #[test]
    fn g5_git_remotes_are_not_addresses() {
        let r = rules("");
        for ok in [
            "git@github.com:org/repo.git",
            "接続先はgit@github.com:org/repo.gitです",
            "接続先はgit@host.co.jp:repo.gitです",
            "git@host.co.jp:/org/repo.git",
            "ssh://git@github.com/org/repo.git",
        ] {
            assert!(r.text(ok).is_empty(), "{ok}");
        }
        for (local, rest) in [("git", ""), ("git", ":/"), ("someone", ":org/repo.git")] {
            let bad = join(&["接続先は", local, "@", "example.co.jp", rest]);
            assert_eq!(kinds(&r, &bad), ["メール"], "{local}{rest}");
        }
    }

    #[test]
    fn g7_numeric_thread_id() {
        let r = rules("");
        let log = b"{\"thread_id\": 12, \"role\": \"user\"}";
        assert_eq!(r.file("LICENSE", log), [("会話の記録", 0)]);
    }
}
