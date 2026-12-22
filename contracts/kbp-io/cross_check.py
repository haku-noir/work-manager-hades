"""3製品の形と例を突き合わせる。使い方: python -I -B cross_check.py <wmh-io のフォルダ> [<acz-io のフォルダ>]
1. KBPの例に出るWMHとACZの参照が、WMHの例と同じ案件のものか。 2. 共通の部分の形が、同じか。 3. 約束の版が、同じか。"""
import json
import os
import re
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
PATTERN = re.compile(r"(?:wmh:\w+|acz:thread)/[0-9A-HJKMNP-TV-Z]{26}(?:@\d+)?")
SHARED = ["ai", "external", "more", "warning", "missing", "time", "ulid", "restricted", "data_init", "data_changes", "data_export", "backup", "data_backup", "data_backups", "data_verify", "data_restore", "ai_file_line",
          "item_closed", "changed", "data_redact"]


def load(path):
    with open(path, encoding="utf-8") as fh:
        return json.load(fh)


def texts(folder):
    for f in sorted(os.listdir(folder)):
        if f.endswith(".json"):
            with open(os.path.join(folder, f), encoding="utf-8") as fh:
                yield f, fh.read()


def refs(folder):
    theirs, versions = set(), {}
    for _, t in texts(os.path.join(folder, "examples")):
        for r in PATTERN.findall(t):
            base, _, v = r.partition("@")
            theirs.add(base)
            versions.setdefault(base, set()).add(v)
    mine, bad = set(), []
    for f, t in texts(os.path.join(HERE, "examples")):
        for r in set(PATTERN.findall(t)):
            base, _, v = r.partition("@")
            mine.add(base)
            if base not in theirs or v and v not in versions[base]:
                bad.append((r, f))
    print("KBPの例に出るほかの製品の参照 %d、WMHの例にあるもの %d" % (len(mine), len(mine & theirs)))
    for r in sorted({r for r, _ in bad}):
        print("  WMHの例にない:", r, "←", sorted(f for x, f in bad if x == r)[:3])


def shape(defs, x, depth=0):
    """名前の違いと説明を除いた形。$ref は中身に置き換える。"""
    if isinstance(x, dict):
        if "$ref" in x:
            name = x["$ref"].split("/")[-1]
            return name if name.endswith("_ref") or depth > 4 else shape(defs, defs[name], depth + 1)
        return {k: sorted(v) if k == "required" else shape(defs, v, depth) for k, v in sorted(x.items()) if k not in ("description", "pattern", "additionalProperties")}
    return [shape(defs, v, depth) for v in x] if isinstance(x, list) else x


def differences(a, b, path=""):
    if isinstance(a, dict) and isinstance(b, dict):
        return [d for k in sorted(set(a) | set(b)) for d in ([path + "." + k + ("：KBPだけ" if k in a else "：相手だけ")] if (k in a) != (k in b) else differences(a[k], b[k], path + "." + k))]
    if isinstance(a, list) and isinstance(b, list) and all(isinstance(x, (str, int, bool)) for x in a + b):
        only, other = [x for x in a if x not in b], [x for x in b if x not in a]
        return ["%s：KBPだけ %s、相手だけ %s" % (path, only, other)] if only or other else []
    if isinstance(a, list) and isinstance(b, list) and len(a) == len(b):
        return [d for i, (x, y) in enumerate(zip(a, b)) for d in differences(x, y, "%s[%d]" % (path, i))]
    return [] if a == b else ["%s：%s と %s" % (path, str(a)[:60], str(b)[:60])]


mine = load(os.path.join(HERE, "kbp.schema.json"))["$defs"]
refs(sys.argv[1])
for folder in sys.argv[1:]:
    file = next(f for f in os.listdir(folder) if f.endswith(".schema.json"))
    theirs, name = load(os.path.join(folder, file))["$defs"], file.split(".")[0]
    ours, other = load(os.path.join(HERE, "ops.json"))["contract"], load(os.path.join(folder, "ops.json"))["contract"]
    print("%s：約束の版 %s%s" % (name, other, "" if other == ours else "（KBPは %s）" % ours))
    for n in SHARED:
        if n in theirs:
            found = differences(shape(mine, mine[n]), shape(theirs, theirs[n]))
            print("  %-14s %s" % (n, "同じ" if not found else "違う: " + "、".join(found)[:300]))
