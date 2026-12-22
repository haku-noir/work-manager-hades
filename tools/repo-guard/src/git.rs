//! Git の呼び出し。調べるときに使う命令は `READ` だけ（G9）。

use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

const READ: [&str; 8] = [
    "rev-parse",
    "rev-list",
    "ls-tree",
    "ls-files",
    "cat-file",
    "for-each-ref",
    "config",
    "var",
];

/// 索引を読むときに監視プログラムを動かさない。差し替えと取り寄せ、親の控えも使わない。
pub fn command(args: &[&str]) -> Command {
    let mut command = Command::new("git");
    command.args(["-c", "core.fsmonitor=false", "-c", "core.commitGraph=false"]);
    command.args(args);
    command
        .env("GIT_NO_REPLACE_OBJECTS", "1")
        .env("GIT_NO_LAZY_FETCH", "1");
    command
}

// Git の出力にはファイル名などが混じるので、失敗は命令の名前だけを伝える（G8）。
fn failed(name: &str) -> String {
    format!("git {name} が失敗した")
}

fn output(args: &[&str]) -> Result<(Option<i32>, Vec<u8>), String> {
    assert!(READ.contains(&args[0]) && (args[0] != "config" || args[1] == "--get"));
    let out = command(args)
        .stderr(Stdio::null())
        .output()
        .map_err(|_| failed(args[0]))?;
    Ok((out.status.code(), out.stdout))
}

pub fn read(args: &[&str]) -> Result<Vec<u8>, String> {
    match output(args)? {
        (Some(0), out) => Ok(out),
        _ => Err(failed(args[0])),
    }
}

/// 出力の末尾の改行を除いた文字。
fn utf8(out: Vec<u8>, name: &str) -> Result<String, String> {
    let text = String::from_utf8(out).map_err(|_| failed(name))?;
    Ok(text.trim_end_matches(['\r', '\n']).to_string())
}

/// 出力が1つの値の命令。
pub fn line(args: &[&str]) -> Result<String, String> {
    utf8(read(args)?, args[0])
}

/// 設定の値。ないときは `None`。
pub fn config(key: &str) -> Result<Option<String>, String> {
    match output(&["config", "--get", "--type=path", key])? {
        (Some(1), _) => Ok(None),
        (Some(0), out) => utf8(out, "config").map(Some),
        _ => Err(failed("config")),
    }
}

/// `cat-file --batch` を1つ動かして、中身を読む。
pub struct Objects {
    child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
}

impl Objects {
    pub fn open() -> Result<Objects, String> {
        let mut command = command(&["cat-file", "--batch"]);
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let mut child = command.spawn().map_err(|_| failed("cat-file"))?;
        let input = child.stdin.take().ok_or_else(|| failed("cat-file"))?;
        let output = BufReader::new(child.stdout.take().ok_or_else(|| failed("cat-file"))?);
        Ok(Objects {
            child,
            input,
            output,
        })
    }

    // 大きさの上限を調べる前に全部を読むので、とても大きいファイルはメモリを使う。
    pub fn get(&mut self, oid: &str) -> Result<Vec<u8>, String> {
        let error = |_| failed("cat-file");
        writeln!(self.input, "{oid}")
            .and_then(|()| self.input.flush())
            .map_err(error)?;
        let mut header = String::new();
        self.output.read_line(&mut header).map_err(error)?;
        // 「番号 種類 大きさ」。読めないものは「番号 missing」。
        let size: usize = (header.split_whitespace().nth(2))
            .and_then(|size| size.parse().ok())
            .ok_or_else(|| failed("cat-file"))?;
        let mut data = vec![0; size + 1];
        self.output.read_exact(&mut data).map_err(error)?;
        data.pop();
        Ok(data)
    }
}

impl Drop for Objects {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
