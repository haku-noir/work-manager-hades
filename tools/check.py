"""検査を順に流す。使い方: python -I -B tools/check.py
一つでも失敗したら、終了コード1。標準のPythonだけで動く。"""
import json
import os
import re
import subprocess
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
LICENSE = "Apache-2.0"
# wmh-rules が依存してよい部品の名前。std、DB、時刻、ファイル、環境変数に触れないものだけを足す
RULES_DEPENDENCIES = frozenset()
# 試験のときだけ依存してよい部品の名前。[dev-dependencies] に書いたときだけ通す
RULES_TEST_DEPENDENCIES = frozenset({"proptest", "serde_json"})

# std がないターゲット。ここでビルドできなければ、std に触れている
NO_STD_TARGET = "x86_64-unknown-none"

# 注記（1つ目のまとまり）と、文字列と文字（2つ目）
COMMENT_OR_TEXT = re.compile(
    r"""(//[^\n]*|/\*.*?\*/)|(\bb?r(\#*)".*?"\3|"(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])')""", re.S)
# 試験の中だけで std を取り込むときの、ただ一つの書き方
TEST_ONLY_STD = re.compile(r"#\[cfg\(test\)\]\s*extern\s+crate\s+std\s*;")
ANY_STD = re.compile(r"\bextern\s+crate\s+(?:r#)?std\b")
# 自分を wmh_rules の名前で呼ぶ、ただ一つの書き方。lib.rs にだけ置ける
TEST_ONLY_SELF = re.compile(r"#\[cfg\(test\)\]\s*extern\s+crate\s+self\s+as\s+wmh_rules\s*;")
ANY_SELF = re.compile(r"\bextern\s+crate\s+self\b")
# ビルド時にファイルや環境変数を読むか、src の外を取り込む書き方
BANNED = re.compile(
    r"\b(?:env|option_env|include|include_str|include_bytes)\s*!(?!=)"
    r"|#\s*!?\s*\[\s*(?:path\b|cfg_attr\b[^\]]*\bpath\s*=)")
# 試験のファイルを取り込む、ただ一つの書き方と、同じ名前の宣言のすべて
TEST_ONLY_TESTS = re.compile(r"#\[cfg\(test\)\]\s*mod\s+tests\s*;")
ANY_TESTS = re.compile(r"\bmod\s+(?:r#)?tests\b")
# 試験のファイルでだけ使える書き方。試験データを読むため
TESTS_MAY_USE = "include_str!"
# ファイルの先頭に並ぶ、crate 全体への属性
HEAD = re.compile(r"\A\s*(?:#!\[[^\]]*\]\s*)*")
REQUIRED_HEAD = ("#![no_std]", "#![forbid(unsafe_code)]")


def members(root):
    """ワークスペースの crate の一覧（cargo metadata の packages）"""
    out = subprocess.run(
        ["cargo", "metadata", "--format-version", "1", "--no-deps",
         "--manifest-path", os.path.join(root, "Cargo.toml")],
        cwd=ROOT, check=True, stdout=subprocess.PIPE, encoding="utf-8").stdout
    return json.loads(out)["packages"]


def code_only(source):
    """注記を除き、文字列と文字の中身を空にする"""
    return COMMENT_OR_TEXT.sub(lambda m: " " if m[1] else '""', source)


def test_places(sources, lib):
    """試験のときにだけ取り込まれる tests の場所。tests.rs と、tests/ の下を指す"""
    out = []
    for path, code in sources.items():
        declared = len(TEST_ONLY_TESTS.findall(code))
        if declared and declared == len(ANY_TESTS.findall(code)):
            beside = path == lib or os.path.basename(path) == "mod.rs"
            out.append(os.path.join(os.path.dirname(path) if beside else path[:-len(".rs")], "tests"))
    return out


def rules_problems(root):
    """wmh-rules が std とほかの部品に触れられる形になっていないか"""
    package = next((p for p in members(root) if p["name"] == "wmh-rules"), None)
    if package is None:
        return ["wmh-rules がない"]
    out = ["wmh-rules が、許していない部品に依存している: " + d["name"]
           for d in package["dependencies"]
           if d["name"] not in RULES_DEPENDENCIES
           and not (d["kind"] == "dev" and d["name"] in RULES_TEST_DEPENDENCIES)]
    lib = None
    for target in package["targets"]:
        if "custom-build" in target["kind"]:
            out.append("wmh-rules にビルドスクリプトがある")
        if "lib" in target["kind"]:
            lib = target["src_path"]
    if lib is None:
        return out + ["wmh-rules にライブラリがない"]
    sources = {}
    for folder, _, files in os.walk(os.path.dirname(lib)):
        for name in sorted(f for f in files if f.endswith(".rs")):
            with open(os.path.join(folder, name), encoding="utf-8") as fh:
                sources[os.path.join(folder, name)] = code_only(fh.read())
    places = test_places(sources, lib)
    for path, code in sources.items():
        name = os.path.basename(path)
        if path == lib:
            head = re.sub(r"\s", "", HEAD.match(code)[0])
            out += ["wmh-rules の lib.rs の先頭に %s がない" % a for a in REQUIRED_HEAD if a not in head]
        if ANY_STD.search(TEST_ONLY_STD.sub("", code)):
            out.append("wmh-rules が、試験のとき以外にも std を取り込んでいる: " + name)
        if ANY_SELF.search(TEST_ONLY_SELF.sub("", code) if path == lib else code):
            out.append("wmh-rules が、lib.rs の試験のとき以外に、自分の名前を付けている: " + name)
        in_tests = any(path == p + ".rs" or path.startswith(p + os.sep) for p in places)
        used = (re.sub(r"\s", "", found[0]) for found in BANNED.finditer(code))
        out += ["wmh-rules で使えない書き方がある: %s（%s）" % (word, name)
                for word in used if not (in_tests and word == TESTS_MAY_USE)]
    return out


def rules_build(root, *extra, **options):
    """wmh-rules をビルドする。options は subprocess.run に渡す"""
    manifest = os.path.join(root, "Cargo.toml")
    args = ["cargo", "build", "--manifest-path", manifest, "-p", "wmh-rules", *extra]
    return subprocess.run(args, cwd=ROOT, **options)


def std_free_build_problems(root, **options):
    """std がないターゲットで、wmh-rules がビルドできるか"""
    if rules_build(root, "--target", NO_STD_TARGET, **options).returncode == 0:
        return []
    return ["wmh-rules が、std のない %s でビルドできない" % NO_STD_TARGET]


def license_problems(root):
    """ライセンスの記載がないか、違う crate"""
    return ["%s: license が %s ではない（%s）" % (p["name"], LICENSE, p["license"])
            for p in members(root) if p["license"] != LICENSE]


def command(*args):
    """命令を流し、失敗を誤りにする手順"""
    def step():
        code = subprocess.run(args, cwd=ROOT).returncode
        return [] if code == 0 else ["終了コード %d: %s" % (code, " ".join(args))]
    return step


def script(path):
    return command(sys.executable, "-I", "-B", "-X", "utf8", path)


STEPS = [
    ("書式", command("cargo", "fmt", "--check")),
    ("clippy", command("cargo", "clippy", "--all-targets", "--", "-D", "warnings")),
    ("試験", command("cargo", "test")),
    ("約束の写しが変わっていないか", command(sys.executable, "-I", "-B", "-X", "utf8", "contracts/bundle.py", "verify")),
    ("約束の例", script("contracts/wmh-io/check.py")),
    ("約束の例の検査の試験", script("contracts/wmh-io/test_check.py")),
    ("判断の規則の部品", lambda: rules_problems(ROOT)),
    ("判断の規則の部品を std なしでビルド", lambda: std_free_build_problems(ROOT)),
    ("ライセンスの記載", lambda: license_problems(ROOT)),
    ("この検査の試験", script("tools/test_check.py")),
]


def run(steps):
    """手順を順に流し、終了コードを返す。失敗があっても、残りを流す"""
    failed = []
    for name, step in steps:
        print("== " + name, flush=True)
        try:
            problems = step()
        except (OSError, subprocess.CalledProcessError, ValueError) as error:
            problems = [str(error)]
        for problem in problems:
            print("NG", problem, flush=True)
        if problems:
            failed.append(name)
    print("NG: " + "、".join(failed) if failed else "OK", flush=True)
    return 1 if failed else 0


if __name__ == "__main__":
    sys.stdout.reconfigure(encoding="utf-8")
    sys.exit(run(STEPS))
