"""TLCを設定ごとに一つずつ流し、結果を checks.json の期待と比べる。

使い方: python -I -B run_tlc.py --out <出力を置くフォルダ> [--tools <道具のフォルダ>] [--workers 8] [設定の名前 ...]

- 流す前に、TLCとJavaの照合値を checks.json の値と比べる。違えば何も流さない。ダウンロードはしない。
- 成り立つはずの設定は --workers の数で、破れるはずの設定は1つで流す（幅優先で、いちばん短い反例になる）。
- 優先度を下げ、一つずつ流す。小さな設定は --jobs で並べて流せる。--minutes で、一つの設定にかける上限を決める。
- Walk_ の設定は、大きな構成を無作為に歩く。すべての状態を調べるものではない。
- 期待の distinct（状態の数）と steps（反例の歩数）が null の設定は、数を比べずに示すだけにする。
- --record を付けると、成り立つ・破れるが期待どおりだった設定の数を results.json に残す。
  make_cfg.py を流すと、その数が checks.json の期待に入る。
- 道具のフォルダは、--tools か環境変数 TLA_TOOLS_DIR で渡す。
"""
import argparse
import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import time
from concurrent.futures import ThreadPoolExecutor

sys.stdout.reconfigure(encoding="utf-8")
HERE = os.path.dirname(os.path.abspath(__file__))
DEFAULT_TOOLS = os.environ.get("TLA_TOOLS_DIR")


def file_sha256(path):
    h = hashlib.sha256()
    with open(path, "rb") as fh:
        for chunk in iter(lambda: fh.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def tree_sha256(folder):
    rows = []
    for root, _, files in os.walk(folder):
        for name in files:
            path = os.path.join(root, name)
            rows.append((os.path.relpath(path, folder).replace(os.sep, "/"), file_sha256(path)))
    rows.sort()
    return hashlib.sha256("".join("%s %s\n" % r for r in rows).encode("utf-8")).hexdigest(), len(rows)


def check_tools(tools_dir, pins):
    """照合値が合えば (java, jar)、合わなければ文章の一覧を返す。"""
    problems = []
    jar = os.path.join(tools_dir, pins["tlc"]["file"])
    jre = os.path.join(tools_dir, pins["jre"]["dir"])
    java = os.path.join(jre, "bin", "java.exe" if os.name == "nt" else "java")
    if not os.path.isfile(jar) or file_sha256(jar) != pins["tlc"]["sha256"]:
        problems.append("TLC %s がないか、照合値が違う: %s" % (pins["tlc"]["version"], jar))
    if not os.path.isfile(java) or tree_sha256(jre) != (pins["jre"]["tree_sha256"], pins["jre"]["files"]):
        problems.append("Java %s がないか、照合値が違う: %s" % (pins["jre"]["version"], jre))
    return (java, jar), problems


def parse(text, walks=None):
    if "TIMEOUT after" in text:
        m = re.findall(r"([\d,]+) distinct states found", text)
        return {"status": "timeout", "distinct": int(m[-1].replace(",", "")) if m else None}
    bad = re.findall(r"^Error: (?:Invariant|Action property|Temporal properties were) ?(\S*) (?:is )?violated", text, re.M)
    if bad:
        states = [int(n) for n in re.findall(r"^State (\d+): ", text, re.M)]
        return {"status": "violated", "property": bad[0], "steps": (max(states) - 1) if states else None}
    if "Model checking completed. No error has been found." in text:
        m = re.search(r"([\d,]+) states generated, ([\d,]+) distinct states found", text)
        return {"status": "holds", "distinct": int(m.group(2).replace(",", "")) if m else None}
    errors = [l for l in text.splitlines() if l.startswith("Error:") or "***" in l]
    if walks and not errors and "Finished in" in text:
        return {"status": "walked", "walks": walks}
    return {"status": "error", "message": " / ".join(errors[:4]) or "TLCの出力に結果がない"}


def describe(r):
    if r["status"] == "holds":
        return "成り立つ（%s 状態）" % (format(r["distinct"], ",") if r.get("distinct") else "?")
    if r["status"] == "violated":
        return "破れる %s（%s 歩）" % (r.get("property"), r.get("steps"))
    if r["status"] == "walked":
        return "無作為の%s本で破れない" % format(r["walks"], ",")
    if r["status"] == "timeout":
        return "時間切れ（%s 状態まで）" % (format(r["distinct"], ",") if r.get("distinct") else "?")
    return "エラー: %s" % r.get("message")


def compare(expect, got):
    keys = ["status"] + {"holds": ["distinct"], "walked": ["walks"]}.get(expect["status"], ["property", "steps"])
    return [k for k in keys if expect.get(k) is not None and expect.get(k) != got.get(k)]


def run_one(name, spec, java, jar, workers, seconds, heap, walks=None):
    meta = tempfile.mkdtemp(prefix="tlc_" + name + "_")
    cmd = [java, "-XX:+UseParallelGC", "-Xmx%dg" % heap, "-Djava.io.tmpdir=" + meta, "-cp", jar, "tlc2.TLC", "-config", os.path.join("tlc", name + ".cfg"),
           "-metadir", meta, "-workers", str(workers), "-checkpoint", "0"] + \
          (["-simulate", "num=%d" % max(1, walks // workers), "-depth", "60"] if walks else []) + [spec + ".tla"]
    flags = subprocess.BELOW_NORMAL_PRIORITY_CLASS if os.name == "nt" else 0
    try:
        p = subprocess.run(cmd, cwd=HERE, capture_output=True, timeout=seconds, creationflags=flags)
        return p.stdout.decode("utf-8", "replace") + p.stderr.decode("utf-8", "replace")
    except subprocess.TimeoutExpired as e:
        return (e.stdout or b"").decode("utf-8", "replace") + "\nTIMEOUT after %ds\n" % seconds
    finally:
        shutil.rmtree(meta, ignore_errors=True)


def main():
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("names", nargs="*")
    ap.add_argument("--out", required=True)
    ap.add_argument("--tools", default=DEFAULT_TOOLS)
    ap.add_argument("--workers", type=int, default=8)
    ap.add_argument("--minutes", type=float, default=60)
    ap.add_argument("--heap", type=int, default=12, help="Javaに渡すメモリ（GB）")
    ap.add_argument("--jobs", type=int, default=1, help="同時に流す設定の数。小さな設定だけに使う")
    ap.add_argument("--record", action="store_true")
    a = ap.parse_args()
    if not a.tools:
        ap.error("TLCとJavaの場所を、--tools か環境変数 TLA_TOOLS_DIR で渡してください")
    with open(os.path.join(HERE, "checks.json"), encoding="utf-8") as fh:
        checks = json.load(fh)
    configs = checks["configs"]
    on_disk = sorted(f[:-4] for f in os.listdir(os.path.join(HERE, "tlc")) if f.endswith(".cfg"))
    if sorted(configs) != on_disk:
        print("checks.json と tlc/ が合わない: 表だけ %s、ファイルだけ %s"
              % (sorted(set(configs) - set(on_disk)), sorted(set(on_disk) - set(configs))))
        return 2
    names = a.names or on_disk
    unknown = [n for n in names if n not in configs]
    if unknown:
        print("知らない設定: %s" % "、".join(unknown))
        return 2
    (java, jar), problems = check_tools(a.tools, checks["tools"])
    if problems:
        print("道具が合わないので、何も流さない:\n  " + "\n  ".join(problems))
        return 2
    os.makedirs(a.out, exist_ok=True)

    kept = {}

    def check(name):
        expect = configs[name]
        t0 = time.time()
        text = run_one(name, expect["spec"], java, jar, 1 if expect["status"] == "violated" else a.workers, a.minutes * 60, a.heap,
                       expect.get("walks"))
        with open(os.path.join(a.out, name + ".txt"), "w", encoding="utf-8") as fh:
            fh.write(text)
        got = parse(text, expect.get("walks"))
        diff = compare(expect, got)
        if got["status"] == expect["status"] and got.get("property") == expect.get("property"):
            kept[name] = {k: got[k] for k in ("distinct", "steps") if got.get(k) is not None}
        print("%s %-24s %6.0f秒  %s%s" % ("NG" if diff else "OK", name, time.time() - t0, describe(got),
                                         ("  期待: " + describe(expect)) if diff else ""), flush=True)
        return bool(diff)

    with ThreadPoolExecutor(max_workers=max(1, a.jobs)) as pool:
        bad = sum(pool.map(check, names))
    print("%d件中、期待どおり %d件" % (len(names), len(names) - bad))
    if a.record:
        path = os.path.join(HERE, "results.json")
        old = json.load(open(path, encoding="utf-8")) if os.path.isfile(path) else {}
        old.update(kept)
        with open(path, "w", encoding="utf-8", newline="\n") as fh:
            json.dump(dict(sorted(old.items())), fh, indent=1)
            fh.write("\n")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
