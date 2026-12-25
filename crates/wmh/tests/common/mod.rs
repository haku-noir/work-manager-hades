//! ビルドしたコマンドを、一時フォルダの場所を渡して起動する。返事は、いつも約束の形と照らす。

#![allow(dead_code, reason = "読み込む側ごとに、使うものが違う")]

pub mod always;
pub mod shape;
pub mod world;

use std::fmt::{self, Display, Formatter};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};

use serde_json::{Value, json};

/// 場所を決める環境変数。どの試験でも、一時フォルダを指すか、なくす
const PLACES: [&str; 5] = [
    "LOCALAPPDATA",
    "APPDATA",
    "HOME",
    "XDG_DATA_HOME",
    "XDG_CONFIG_HOME",
];
const OURS: [&str; 7] = [
    "WMH_ACTOR",
    "WMH_FOR",
    "WMH_AI",
    "WMH_SOURCE",
    "WMH_SPACE",
    "WMH_DATA",
    "WMH_CONFIG",
];

/// 一時フォルダと、そこに作る領域。終わりに消す
pub struct Place {
    pub dir: PathBuf,
    env: Vec<(String, String)>,
}

/// 終わったコマンドの結果。試験が落ちたときは、これをそのまま出す
pub struct Out {
    pub code: i32,
    pub stdout: String,
    pub stderr: String,
    /// 呼んだ引数と、足した環境変数
    asked: String,
}

impl Out {
    pub fn new(asked: String, out: Output) -> Self {
        let text = |own: Vec<u8>| match String::from_utf8(own) {
            Ok(own) => own,
            Err(own) => {
                let own = String::from_utf8_lossy(own.as_bytes()).into_owned();
                panic!("UTF-8でない出力 {}", masked(&format!("{asked} {own}")))
            }
        };
        Self {
            // 外から止められると、番号がない
            code: out.status.code().unwrap_or(-1),
            stdout: text(out.stdout),
            stderr: text(out.stderr),
            asked,
        }
    }

    pub fn json(&self) -> Value {
        serde_json::from_str(&self.stdout)
            .unwrap_or_else(|error| panic!("標準出力がJSONでない（{error}）\n{self}"))
    }
}

impl Display for Out {
    fn fmt(&self, to: &mut Formatter) -> fmt::Result {
        let Self {
            code,
            stdout,
            stderr,
            asked,
        } = self;
        let text =
            format!("引数: {asked}\n終了コード: {code}\n標準出力: {stdout}\n標準エラー: {stderr}");
        to.write_str(&masked(&text))
    }
}

/// 鍵のような文字の並びを伏せる。試験の記録に、秘密らしい文字列を残さないため。IDとコミットの番号は、大文字と小文字が
/// 混ざらないので、残る
pub fn masked(text: &str) -> String {
    let plain = |own: char| own.is_ascii_alphanumeric() || "-_".contains(own);
    let mut out = String::new();
    let mut rest = text;
    while !rest.is_empty() {
        let word = &rest[..rest.find(|own| !plain(own)).unwrap_or(rest.len())];
        let has = |fits: fn(&char) -> bool| word.chars().any(|own| fits(&own));
        let mixed = has(char::is_ascii_lowercase)
            && has(char::is_ascii_uppercase)
            && has(char::is_ascii_digit);
        match word.len() >= 12 && (mixed || word.starts_with("sk-")) {
            true => out += "＊＊＊",
            false => out += word,
        }
        rest = &rest[word.len()..];
        if let Some(next) = rest.chars().next() {
            out.push(next);
            rest = &rest[next.len_utf8()..];
        }
    }
    out
}

impl Place {
    pub fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let name = format!(
            "wmh-cli-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        );
        let dir = std::env::temp_dir().join(name);
        fs::create_dir(&dir).unwrap();
        let env = PLACES.map(|name| (name.into(), dir.join(name).to_str().unwrap().into()));
        Self {
            dir,
            env: env.into(),
        }
    }

    pub fn path(&self, name: &str) -> String {
        self.dir.join(name).to_str().unwrap().into()
    }

    /// 環境変数を足した、同じ場所
    pub fn with(&self, env: &[(&str, &str)]) -> Caller<'_> {
        let mut own = Caller {
            place: self,
            env: self.env.clone(),
        };
        for (name, value) in env {
            own = own.set(name, value);
        }
        own
    }

    pub fn run(&self, args: &[&str]) -> Out {
        self.with(&[]).run(args, None)
    }

    /// 最初の管理者を作り、その参照を返す
    pub fn init(&self) -> String {
        let out = self.with(&[]).ok("init", &["--admin-name", "利用者"], None);
        out["data"]["admin"].as_str().unwrap().into()
    }

    /// OSごとの決まった、データの根元
    pub fn root(&self) -> PathBuf {
        self.dir.join(if cfg!(windows) {
            "LOCALAPPDATA/cosmos"
        } else if cfg!(target_os = "macos") {
            "HOME/Library/Application Support/cosmos"
        } else {
            "XDG_DATA_HOME/cosmos"
        })
    }

    /// OSごとの決まった、設定ファイルのフォルダ
    pub fn config(&self) -> PathBuf {
        let own = if cfg!(windows) {
            self.dir.join("APPDATA")
        } else if cfg!(target_os = "macos") {
            self.dir.join("HOME").join("Library/Application Support")
        } else {
            self.dir.join("XDG_CONFIG_HOME")
        };
        own.join("cosmos")
    }

    pub fn db(&self) -> PathBuf {
        self.root().join("main/underworld/wmh.sqlite3")
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let removed = fs::remove_dir_all(&self.dir);
        if !std::thread::panicking() {
            removed.expect("一時フォルダが消せない");
        }
    }
}

#[derive(Clone)]
pub struct Caller<'a> {
    place: &'a Place,
    env: Vec<(String, String)>,
}

impl Caller<'_> {
    pub fn set(mut self, name: &str, value: &str) -> Self {
        self = self.unset(name);
        self.env.push((name.into(), value.into()));
        self
    }

    pub fn unset(mut self, name: &str) -> Self {
        self.env.retain(|(own, _)| own != name);
        self
    }

    /// 起動だけをする。標準入力は、書き終えて閉じる
    pub fn start(&self, args: &[&str], input: Option<&[u8]>) -> Child {
        let mut child = self.spawn(args);
        // 読まずに断る操作では、書けないことがある
        let _ = child
            .stdin
            .take()
            .unwrap()
            .write_all(input.unwrap_or_default());
        child
    }

    /// 起動だけをする。標準入力は、開いたまま
    pub fn spawn(&self, args: &[&str]) -> Child {
        let mut command = Command::new(env!("CARGO_BIN_EXE_wmh"));
        PLACES
            .iter()
            .chain(&OURS)
            .for_each(|name| _ = command.env_remove(name));
        command
            .args(args)
            .envs(self.env.iter().map(|(name, value)| (name, value)))
            .current_dir(&self.place.dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap()
    }

    pub fn run(&self, args: &[&str], input: Option<&[u8]>) -> Out {
        let out = self.start(args, input).wait_with_output().unwrap();
        let env = self.env.iter();
        let env: Vec<_> = env
            .filter(|(name, _)| !PLACES.contains(&name.as_str()))
            .collect();
        Out::new(format!("{args:?} {env:?}"), out)
    }

    /// `--json` で呼び、返事の全体を、約束の形、終了コード、標準エラーの操作IDと照らして返す
    pub fn call(&self, op: &str, args: &[&str], input: Option<&str>) -> Value {
        self.called(op, args, input).0
    }

    fn called(&self, op: &str, args: &[&str], input: Option<&str>) -> (Value, Out) {
        let mut all: Vec<&str> = op.split(' ').chain(args.iter().copied()).collect();
        if input.is_some() {
            all.extend(["--input", "-"]);
        }
        all.push("--json");
        self.replied(op, &all, input)
    }

    pub fn reply(&self, op: &str, args: &[&str], input: Option<&str>) -> Value {
        self.replied(op, args, input).0
    }

    fn replied(&self, op: &str, args: &[&str], input: Option<&str>) -> (Value, Out) {
        let out = self.run(args, input.map(str::as_bytes));
        let own = out.json();
        shape::check(op, &own, out.code, &out);
        let told = match own["op"].as_str() {
            Some(op) => format!("op: {op}\n"),
            None => String::new(),
        };
        assert!(out.stderr == told, "標準エラーが {told:?} でない\n{out}");
        (own, out)
    }

    pub fn ok(&self, op: &str, args: &[&str], input: Option<&str>) -> Value {
        let (own, out) = self.called(op, args, input);
        assert!(own["ok"] == true, "断られた\n{out}");
        own
    }

    /// 断られることを確かめ、`error` を返す
    pub fn refused(&self, op: &str, args: &[&str], input: Option<&str>, code: &str) -> Value {
        let (own, out) = self.called(op, args, input);
        assert!(own["error"]["code"] == code, "{code} で断られない\n{out}");
        own["error"].clone()
    }

    /// 一つを作り、その参照を返す
    pub fn make(&self, op: &str, args: &[&str], input: Value) -> String {
        let (own, out) = self.called(op, args, Some(&input.to_string()));
        let item = &own["data"]["items"][0];
        assert!(item["made"] == true, "作られない\n{out}");
        let made = item["ref"].as_str().unwrap();
        made.split('@').next().unwrap().into()
    }
}

/// 人向けの文にある、`名前: 値` の値。始めに出てくるもの。値は、行の終わりか、空白二つまで
pub fn told(text: &str, name: &str) -> Option<String> {
    let head = format!("{name}: ");
    let parts = text.lines().flat_map(|own| own.split("  "));
    let mut parts = parts.map(|own| own.strip_prefix("- ").unwrap_or(own));
    parts.find_map(|own| own.strip_prefix(&head).map(str::to_owned))
}

/// codex にだけ送れない値
pub fn no_codex() -> Value {
    json!({"all": "allow", "except": {"codex": "deny"}})
}

pub fn contract(path: &str) -> Value {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../contracts");
    serde_json::from_str(&fs::read_to_string(root.join(path)).unwrap()).unwrap()
}

/// まだ確かめていない代理の記録のIDを、残した順に返す
pub fn records(place: &Place) -> Vec<String> {
    let conn = rusqlite::Connection::open(place.db()).unwrap();
    let sql = "SELECT id FROM proxy_reviews JOIN acts USING (op_id)
               WHERE ended_op IS NULL ORDER BY seq, id";
    let mut all = conn.prepare(sql).unwrap();
    let all = all.query_map([], |row| row.get(0)).unwrap();
    all.map(Result::unwrap).collect()
}
