"""検査を順に流す。使い方: python -I -B tools/check.py
一つでも失敗したら、終了コード1。標準のPythonだけで動く。
決まりごとに、何で確かめたかの表を見るとき: python -I -B tools/check.py rules"""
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

# docs/detail.md の9章の表の行。番号、決まり、確かめ方
RULE_ROW = re.compile(r"^\| WMH-(\d+) \| (.+) \| (.+) \|$", re.M)
# 「モデル（…）」の中の名前と、model/ のファイル
MODELS = {"作業": "WmhWork", "目標": "WmhGoals", "権利": "WmhRights",
          "控えの番号": "WmhRestore", "控えの後の記録": "WmhReapply"}
MODEL_NAMES = re.compile(r"モデル（([^）。]+)")
MODEL_PROPERTY = re.compile(r"^WMH(\d+)_\w+\s*==", re.M)
# 試験の関数。属性の間の注記は、先に除く。#[ignore] のものは、別に流すので数えない
TEST_NAME = re.compile(r"#\[test\]\s*((?:#\[[^\]]*\]\s*)*)fn (wmh_\w+)")
# 試験の関数を作るマクロに並べた名前
LISTED_NAME = re.compile(r"^\s*(wmh_\d\w+): \"", re.M)
NUMBERS = re.compile(r"wmh_((?:\d+_)+)")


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


def read(*path):
    with open(os.path.join(*path), encoding="utf-8") as fh:
        return fh.read()


def named_tests(root):
    """名前の先頭に番号のある試験。番号ごとの、(crate, 名前) の並び"""
    found = {}
    crates = os.path.join(root, "crates")
    for folder, _, files in sorted(os.walk(crates)):
        for name in sorted(f for f in files if f.endswith(".rs")):
            source = read(folder, name)
            code = COMMENT_OR_TEXT.sub(lambda m: " " if m[1] else m[2], source)
            tests = [m[2] for m in TEST_NAME.finditer(code) if "ignore" not in m[1]]
            if "macro_rules!" in code and "#[test]" in code:
                tests += LISTED_NAME.findall(code)
            crate = os.path.relpath(folder, crates).split(os.sep)[0]
            for test in tests:
                for number in NUMBERS.match(test)[1].split("_")[:-1] if NUMBERS.match(test) else []:
                    found.setdefault(int(number), []).append((crate, test))
    return found


def model_properties(root):
    """調べて成り立ったモデルの、番号ごとの性質の名前"""
    configs = json.loads(read(root, "model", "checks.json"))["configs"]
    results = json.loads(read(root, "model", "results.json"))
    held = {own["spec"] for name, own in configs.items() if own["status"] == "holds" and name in results}
    found = {}
    for spec in held:
        for own in MODEL_PROPERTY.finditer(read(root, "model", spec + ".tla")):
            found.setdefault((spec, int(own[1])), []).append(own[0].split()[0])
    return found


def evidence(root):
    """9章の決まりごとの、(番号, 決まり, モデルの性質, 試験, 前提か) と、確かめたものの足りない所"""
    text = read(root, "docs", "detail.md")
    rules = RULE_ROW.findall(text[text.index("\n## 9"):text.index("\n## 10")])
    tests, models = named_tests(root), model_properties(root)
    rows, bad = [], []
    for number, rule, how in rules:
        number, proofs = int(number), []
        named = [name for own in MODEL_NAMES.findall(how) for name in own.split("、")]
        if "モデル" in how and not named:
            bad.append("WMH-%d: どのモデルかが書かれていない" % number)
        for name in named:
            own = models.get((MODELS.get(name), number), [])
            if not own:
                bad.append("WMH-%d: モデル（%s）に、調べた性質がない" % (number, name))
            proofs += own
        own = tests.get(number, [])
        if "試験" in how and not own:
            bad.append("WMH-%d: 名前に番号のある試験がない" % number)
        assumed = how.strip() == "前提"
        if not (proofs or own or assumed):
            bad.append("WMH-%d: 確かめたものがない" % number)
        rows.append((number, rule, sorted(set(proofs)), own, assumed))
    numbers = [own[0] for own in rows]
    if numbers != list(range(1, len(rows) + 1)):
        bad.append("9章の番号が、1から続いていない")
    bad += ["9章にない番号の試験がある: WMH-%d（%s）" % (number, tests[number][0][1])
            for number in sorted(set(tests) - set(numbers))]
    return rows, bad


def print_evidence(root):
    """決まりごとの表を、標準出力に書く"""
    rows, bad = evidence(root)
    print("| 番号 | モデルの性質 | 試験の数 | 試験 |\n|---|---|---|---|")
    for number, _, proofs, tests, assumed in rows:
        crates = {}
        for crate, test in tests:
            crates.setdefault(crate, []).append("`%s`" % test)
        listed = "<br>".join("%s: %s" % (crate, "、".join(own)) for crate, own in sorted(crates.items()))
        proofs = "、".join("`%s`" % own for own in proofs) or "—"
        print("| WMH-%d | %s | %d | %s |" % (number, proofs, len(tests), listed or ("前提" if assumed else "—")))
    for own in bad:
        print("NG", own)
    return 1 if bad else 0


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
    ("決まりごとに、確かめたものがあるか", lambda: evidence(ROOT)[1]),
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
    sys.exit(print_evidence(ROOT) if sys.argv[1:] == ["rules"] else run(STEPS))
