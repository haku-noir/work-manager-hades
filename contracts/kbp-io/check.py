"""例が、形と約束に合うかを確かめる。使い方: python -I -B check.py [約束の文書]
形の調べ方は、WMHの wmh-io/check.py と同じ。KBPでは、送れないものの混ざりと、会話の値の書き漏れも調べる。"""
import json
import os
import re
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
sys.dont_write_bytecode = True
from rules import combine, limited, readable  # noqa: E402
from world import E, K, P, S  # noqa: E402

TYPES = {"object": dict, "array": list, "string": str, "boolean": bool, "null": type(None)}


def validate(value, shape, defs, path="$"):
    """形に合わない所を文章の一覧で返す。"""
    if "$ref" in shape:
        return validate(value, defs[shape["$ref"].split("/")[-1]], defs, path)
    if "anyOf" in shape:
        found = [validate(value, s, defs, path) for s in shape["anyOf"]]
        return [] if any(not f for f in found) else min(found, key=len)
    if "const" in shape:
        return [] if value == shape["const"] else ["%s: %r ではない" % (path, shape["const"])]
    if "enum" in shape:
        return [] if value in shape["enum"] else ["%s: %r は選べない値" % (path, value)]
    out, t = [], shape.get("type")
    if t == "integer":
        if not isinstance(value, int) or isinstance(value, bool):
            return ["%s: 整数ではない" % path]
        if value < shape.get("minimum", value):
            out.append("%s: 小さすぎる" % path)
    elif t and not isinstance(value, TYPES[t]):
        return ["%s: %s ではない（%r）" % (path, t, value)]
    if isinstance(value, str):
        if len(value) > shape.get("maxLength", len(value)) or len(value) < shape.get("minLength", 0):
            out.append("%s: 長さが合わない" % path)
        if "pattern" in shape and not re.search(shape["pattern"], value):
            out.append("%s: 書き方が合わない（%s）" % (path, value[:60]))
    if isinstance(value, list):
        if len(value) < shape.get("minItems", 0):
            out.append("%s: 少なすぎる" % path)
        for i, v in enumerate(value):
            out += validate(v, shape.get("items", {}), defs, "%s[%d]" % (path, i))
    if isinstance(value, dict):
        props = shape.get("properties", {})
        out += ["%s: %s がない" % (path, k) for k in shape.get("required", []) if k not in value]
        for k, v in value.items():
            if k in props:
                out += validate(v, props[k], defs, path + "." + k)
            elif shape.get("additionalProperties") is False:
                out.append("%s: 知らない項目 %s" % (path, k))
            elif isinstance(shape.get("additionalProperties"), dict):
                out += validate(v, shape["additionalProperties"], defs, path + "." + k)
    return out


def unknown_fields(value, shape, defs, path="$"):
    """例にあって形にない項目。形の書き漏れを見つける。"""
    if "$ref" in shape:
        return unknown_fields(value, defs[shape["$ref"].split("/")[-1]], defs, path)
    if "anyOf" in shape:
        ok = [s for s in shape["anyOf"] if not validate(value, s, defs)]
        return min([unknown_fields(value, s, defs, path) for s in ok], key=len) if ok else []
    out = []
    if isinstance(value, list):
        for i, v in enumerate(value):
            out += unknown_fields(v, shape.get("items", {}), defs, "%s[%d]" % (path, i))
    if isinstance(value, dict) and "properties" in shape:
        for k, v in value.items():
            out += unknown_fields(v, shape["properties"][k], defs, path + "." + k) if k in shape["properties"] else [path + "." + k]
    return out


def valued(x, skip=(), out=None):
    """値の付いた参照を集める。"""
    out = [] if out is None else out
    if isinstance(x, dict):
        if "ai" in x and "ref" in x:
            out.append((x["ref"], x["ai"]))
        for k, v in x.items():
            if k not in skip:
                valued(v, skip, out)
    elif isinstance(x, list):
        for v in x:
            valued(v, skip, out)
    return out


def one_value(ex):
    """一つの返事の中で、同じ参照の値が、場所によって違わないか。値は箇所を除いた参照ごとに持つので、箇所を除いて比べる。会話は、Turnごとに持つ。
    links の行の値は、結んだ先の値も合わせたもので、同じ知識でも行ごとに違ってよいので、比べない（KBP-IO.md の「links の項目」）。"""
    if ex["op"] == "links" or not ex["stdout"]["ok"]:
        return []
    seen, out = {}, []
    for r, v in valued(ex["stdout"]["data"]):
        name = r if r.startswith("acz:") else r.split("#")[0]
        if seen.setdefault(name, v) != v:
            out.append("同じ参照の値が、場所によって違う: " + name)
    return list(dict.fromkeys(out))


def apart(x, out=None):
    """題を出さずに分けたもの（restricted）を、すべて集める。"""
    out = [] if out is None else out
    for k, v in x.items() if isinstance(x, dict) else enumerate(x) if isinstance(x, list) else ():
        if k == "restricted":
            out += [(r["ref"], r["ai"]) for r in v]
        else:
            apart(v, out)
    return out


def listed_values(ex, session):
    """一覧と検索で、会話の今の値より厳しくなるものを分けているか（約束4章）。照合では、分けずに知らせる。"""
    out, data = [], ex["stdout"]["data"]
    floor = combine([x["ai"] for x in session["before"]])
    harder = lambda base, v: combine([base, v]) != base
    if ex["op"] in ("search", "links") and "--show-restricted" not in ex["argv"]:
        out += ["会話より厳しいものの題を出している: " + r for r, v in valued(data, skip=("restricted",)) if harder(floor, v)]
    if ex["op"] == "open" and "--show-restricted" not in ex["argv"]:
        base = combine([floor, data["heading"]["ai"]])
        out += ["会話より厳しい根拠を、分けずに出している: " + r for r, v in valued(data["parts"]) if harder(base, v)]
    out += ["分けなくてよいものを、分けている: " + r for r, v in apart(data) if not harder(floor, v)]
    if ex["op"] == "match":
        told = {w.get("ref") for w in ex["stdout"]["warnings"] if w["code"] == "conversation_stricter"}
        out += ["会話が厳しくなることを知らせていない: " + r for r, v in valued(data) if harder(floor, v) and r not in told]
    return out


def pointed(ex, reader):
    """返事に、読む相手に送れない対象の参照を、呼ぶ側が渡していないのに出していないか。あることが分かってしまう。
    人には伏せない。自動処理（index）には、送れなくなったことが届くように、参照を返す。"""
    if reader in ("human", "index"):
        return []
    given, told = json.dumps([ex["argv"], ex["input"]]), json.dumps(ex["stdout"])
    hidden = [o for table in (K, P, E, S) for o in table.values() if not readable(o["ai"], reader)]
    return ["返事に、送れない対象の参照が出ている: " + o["id"] for o in hidden if o["id"] in told and o["id"] not in given]


def meaning(ex, defs):
    """形では分からない決まり。"""
    out, env, argv, answer = [], ex["env"], ex["argv"], ex["stdout"]
    reader = env.get("KBP_FOR", "ai")
    person = "--as" in argv
    if "--space" not in argv or "--json" not in argv:
        out.append("--space か --json がない")
    if answer["op"] is not None and answer["op"] not in argv:
        out.append("操作IDが引数と違う")
    if person != (reader == "human") and ex["op"] not in ("version", "init"):        # init の前には、まだ担当がいない
        out.append("人は、環境変数ではなく --as で渡し、読む相手を human にする")
    if ex["op"] in ("search", "match") and answer["ok"] and answer["more"]["withheld"] is not None:
        out.append("検索と照合で、伏せた件数を示している")
    if ex["op"] in ("search", "match") and answer["ok"] and "--all" not in argv:
        rows = answer["data"]["knowledge"]["items"] if ex["op"] == "search" else answer["data"]["items"]
        out += ["今は有効でない知識を、断りなく出している: " + r["ref"] for r in rows if r["state"] != "current"]
    if "--decided-by" in argv and answer["ok"] and "--source" not in argv and "KBP_SOURCE" not in env:
        out.append("代理の記録に、発端がない")
    session = ex.get("ai_file")
    if ("KBP_AI" in env) != (session is not None):
        out.append("会話の値のファイルの有無が、環境変数と合わない")
    if answer["ok"] and ex["op"] in PERSON_ONLY and not person:
        out.append("人だけの操作を、人でない担当が行っている")
    if answer["ok"]:
        for r, v in valued(answer["data"]) if ex["op"] != "visibility" else ():        # 厳しくした結果は、参照と値だけで、題は付かない
            if not readable(v, reader):
                out.append("送れないものを返している: " + r)
    elif re.search("|".join(re.escape(x) for x in SECRET_TITLES), answer["error"]["message"]):
        out.append("断る文に、題が入っている")
    out += pointed(ex, reader) + one_value(ex)
    if session:
        before, after = session["before"], session["after"]
        for i, line in enumerate(before + after):
            out += validate(line, defs["ai_file_line"], defs, "$.ai_file[%d]" % i)
        if after[:len(before)] != before:
            out.append("会話の値のファイルを、書き足す以外の形で変えている")
        written = {x.get("ref"): x["ai"] for x in after}
        if reader in ("human", "index") and after != before:
            out.append("人と索引が読んだときに、会話の値のファイルへ書いている")
        if answer["ok"]:
            out += listed_values(ex, session)
        if answer["ok"] and "items" in answer["data"] and any(x.get("made") for x in answer["data"]["items"] if isinstance(x, dict)):
            floor = combine([x["ai"] for x in before])
            for x in answer["data"]["items"]:
                if "ai" in x and x["ai"] != combine([x["ai"], floor]):
                    out.append("書いたものが、会話の値より緩い: " + x["ref"])
        elif answer["ok"] and any(w["code"] == "value_file_failed" for w in answer["warnings"]):
            out += ["書き足せないのに、制限のあるものを返した: " + r for r, v in valued(answer["data"], skip=("restricted",)) if limited(v)] + (["書き足せないのに、行が増えている"] if after != before else [])
        elif answer["ok"] and ex["op"] not in CHANGES:
            for r, v in valued(answer["data"], skip=("restricted", "basis")):
                if written.get(r) != v:
                    out.append("会話の値のファイルに書き足していない: " + r)
    elif answer["ok"] and reader not in ("human", "index") and ex["op"] not in CHANGES:
        told = {w.get("ref") for w in answer["warnings"] if w["code"] == "cite_source"}
        for r, v in valued(answer["data"], skip=("restricted", "basis", "hit")):
            if limited(v) and r not in told:
                out.append("制限のあることを知らせていない: " + r)
    return out


SECRET_TITLES = ["預かった写真は、別の場所で試す", "預かった写真の一覧"]
PERSON_ONLY = {"review", "redact", "export", "backup restore", "actor add", "actor link", "actor automation"}
CHANGES = {"capture", "visibility", "init", "export", "backup create", "backup restore", "proposal accept", "proposal return", "proposal reject", "review", "redact", "actor add", "actor link", "actor automation"}


def problems(ex, defs, ops, exits):
    op, out = ops[ex["op"]], ex["stdout"]
    found = validate(out, defs["ok" if out["ok"] else "error"], defs)
    if found:
        return found
    if out["ok"]:
        shape = defs[op["data"]]
        found += validate(out["data"], shape, defs, "$.data") + ["形にない項目: " + u for u in unknown_fields(out["data"], shape, defs, "$.data")]
        for i, x in enumerate(out["data"].get("items", []) if ex["op"] == "show" else []):
            kind = re.match(r"^kbp:(\w+)/", x["ref"])
            if kind and "detail" in x:
                d = defs["detail_" + kind[1]]
                found += validate(x["detail"], d, defs, "$.items[%d].detail" % i) + ["形にない項目: " + u for u in unknown_fields(x["detail"], d, defs, "$.detail")]
        if ex["exit"] != 0:
            found.append("終了コードが0ではない")
        if op["expect"] and "--expect" not in ex["argv"]:
            found.append("--expect がない")
    elif ex["exit"] != exits[out["error"]["code"]]:
        found.append("終了コードが合わない")
    if op["input"] and ex["input"] is not None and (out["ok"] or out["error"]["code"] != "invalid_input"):
        shape = defs[op["input"]]
        found += validate(ex["input"], shape, defs, "$.input") + ["形にない項目: " + u for u in unknown_fields(ex["input"], shape, defs, "$.input")]
    return found + (meaning(ex, defs) if not found else [])


def feed(examples):
    """changes に出た変更案の op が、proposal show の判断と取り消しの op と同じか。ACZは、これを比べて、同じ知らせを二度届けない。"""
    told, out = {}, []
    for e in examples:
        if e["op"] == "changes" and e["stdout"]["ok"]:
            for i in e["stdout"]["data"]["items"]:
                if i["type"] == "state":
                    told.setdefault(i["ref"], set()).add(i["op"])
    for e in examples:
        if e["op"] == "proposal show" and e["stdout"]["ok"]:
            d = e["stdout"]["data"]
            mine = {x["op"] for x in d["decisions"]} | {x["withdrawn"]["op"] for x in d["decisions"] if x["withdrawn"]}
            if d["ref"] in told and told[d["ref"]] != mine:
                out.append("%s: 判断の op が、changes の op と違う" % e["name"])
    return out


def load(path):
    with open(os.path.join(HERE, path), "rb") as fh:
        raw = fh.read()
    return raw, json.loads(raw.decode("utf-8"))


def main():
    defs, catalog = load("kbp.schema.json")[1]["$defs"], load("ops.json")[1]
    ops, exits = {o["op"]: o for o in catalog["ops"]}, {c: int(k) for k, cs in catalog["exit_codes"].items() for c in cs}
    bad, ok_ops, codes, rules, n, every = [], set(), set(), set(), 0, []
    for file in sorted(os.listdir(os.path.join(HERE, "examples"))):
        raw, ex = load(os.path.join("examples", file))
        n += 1
        every.append(ex)
        found = (["BOMがある"] if raw.startswith(b"\xef\xbb\xbf") else []) + problems(ex, defs, ops, exits)
        if ex["stdout"]["ok"]:
            ok_ops.add(ex["op"])
        else:
            codes.add(ex["stdout"]["error"]["code"])
            rules.add(ex["stdout"]["error"]["rule"])
        bad += ["%s: %s" % (file, f) for f in found]
    print("例 %d、操作 %d、断る記号 %d、触れた決まり %s" % (n, len(ops), len(codes), " ".join(sorted((r for r in rules if r), key=lambda x: int(x[4:])))))
    bad += feed(every)
    bad += ["成功の例がない操作: %s" % o for o in sorted(set(ops) - ok_ops)] + ["例がない記号: %s" % c for c in sorted(set(exits) - {"ok"} - codes)]
    if len(sys.argv) > 1:
        with open(sys.argv[1], encoding="utf-8") as fh:
            text = fh.read()
        part, listed = text[text.index("### KBP"):text.index("### ACZ", text.index("### KBP"))], set()
        for cell in re.findall(r"^\| (`[^|]+) \|", part, re.M):
            for block in re.findall(r"`([^`]+)`", cell):
                block = re.sub(r"\s*(<|\[|--).*", "", block).strip()
                head, _, rest = block.partition(" ")
                listed.update([head + " " + x for x in rest.split("・")] if rest else [head])
        bad += ["約束にあるが、一覧にない操作: %s" % x for x in sorted(listed - set(ops))]
        print("約束の操作 %d。約束にない操作: %s" % (len(listed), "、".join(sorted(set(ops) - listed)) or "なし"))
    for b in bad:
        print("NG", b)
    print("OK" if not bad else "NG %d件" % len(bad))
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
