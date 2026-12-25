"""例が形に合うかを確かめる。使い方: python -I -B check.py [約束の文書]
標準のPythonだけで動く。JSON Schemaは、wmh.schema.json で使っている書き方だけに対応する。"""
import json
import os
import re
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
sys.dont_write_bytecode = True
from world import CONTRACT, W  # noqa: E402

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
    out = []
    t = shape.get("type")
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
        if len(value) < shape.get("minProperties", 0):
            out.append("%s: 項目が少ない" % path)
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
            if k in shape["properties"]:
                out += unknown_fields(v, shape["properties"][k], defs, path + "." + k)
            elif isinstance(shape.get("additionalProperties"), dict):       # 名前の決まっていない項目の形
                out += unknown_fields(v, shape["additionalProperties"], defs, path + "." + k)
            else:
                out.append(path + "." + k)
    return out


def option(ex, name, env):
    """引数の値。なければ環境変数の値"""
    argv = ex["argv"]
    return argv[argv.index(name) + 1] if name in argv else ex["env"].get(env)


def may_read(value, who):
    if who in ("human", "index"):
        return True
    if who == "ai":
        return value["all"] == "allow" and "deny" not in value["except"].values()
    return value["except"].get(who[3:], value["all"]) == "allow"


def leaks(ex):
    """読む相手に送れない対象と、restricted に分けた対象の、題と中身が、返事のどこかに出ていないか"""
    who = option(ex, "--for", "WMH_FOR") if ex["stdout"]["ok"] else ex["env"].get("WMH_FOR")
    text = json.dumps(ex["stdout"], ensure_ascii=False)
    apart = {x["ref"].split("@")[0] for x in ex["stdout"].get("data", {}).get("restricted", [])}
    out = []
    for o in W.values():
        if not may_read(o["ai"], who or "ai") or "wmh:%s/%s" % (o["kind"], o["id"]) in apart:
            out += ["送れない対象の %s が出ている: %s" % (k, o[k][:40]) for k in ("title", "summary", "body", "purpose") if o.get(k) and o[k] in text]
        told = o.get("conclusion") or {}
        if not may_read(told.get("ai", o["ai"]), who or "ai") and told.get("text"):
            out += ["送れない答えの本文が出ている"] if told["text"] in text else []
            out += ["送れない答えの番号が出ている" for c in shown_conclusions(ex, o["id"]) if c["choice"] is not None]
    return out


def pointed(ex):
    """断る返事に、読む相手に送れない対象の参照を、呼ぶ側が渡していないのに出していないか。あることが分かってしまう"""
    if ex["stdout"]["ok"]:
        return []
    who = ex["env"].get("WMH_FOR") or "ai"
    given, told = json.dumps([ex["argv"], ex["input"]]), json.dumps(ex["stdout"]["error"])
    hidden = [o["id"] for o in W.values() if not may_read(o["ai"], who)]
    return ["断る返事に、送れない対象の参照が出ている: " + own for own in hidden if own in told and own not in given]


def shown_conclusions(ex, question):
    """開いた問いの、確定した答え"""
    for item in ex["stdout"].get("data", {}).get("items", []):
        if item["ref"].split("@")[0].endswith("/" + question):
            yield from filter(None, [item.get("detail", {}).get("conclusion")])


def swapped(ex):
    """環境変数で渡された値を、引数で替えた呼び出しが通っていないか"""
    env, out = ex["env"], []
    if ex["stdout"]["ok"]:
        if env.get("WMH_ACTOR") and option(ex, "--as", "WMH_ACTOR") != env["WMH_ACTOR"]:
            out.append("渡された操作する人を替えている")
        if env.get("WMH_FOR") and option(ex, "--for", "WMH_FOR") not in ("ai", env["WMH_FOR"]):
            out.append("渡された読む相手を替えている")
    return out


# 対象の属性で絞る指定
FILTERS = {"list": {"--state", "--project", "--goal", "--depth", "--assignee"}, "grant list": {"--to"}, "changes": {"--type"}}


def counted(ex):
    """絞り込みを付けた一覧と、文での検索なのに、送れないものの件数を示していないか。0件でも示さない"""
    narrowed = ex["op"] == "find" or FILTERS.get(ex["op"], set()) & set(ex["argv"])
    told = ex["stdout"]["ok"] and ex["stdout"]["more"]["withheld"] is not None
    return ["絞り込んだのに、送れないものの件数を示している"] if narrowed and told else []


def problems(ex, defs, ops, exits):
    """一つの例の、形と約束に合わない所"""
    op, out = ops[ex["op"]], ex["stdout"]
    found = validate(out, defs["ok" if out["ok"] else "error"], defs) + leaks(ex) + pointed(ex) + swapped(ex) + counted(ex)
    if out["contract"] != CONTRACT:
        found.append("約束の版が違う")
    if not out["ok"]:
        return found + ([] if ex["exit"] == exits.get(out["error"]["code"]) else ["終了コードが合わない"])
    found += validate(out["data"], defs[op["data"]], defs, "$.data") + \
        ["形にない項目: " + u for u in unknown_fields(out["data"], defs[op["data"]], defs, "$.data")]
    if ex["exit"] != 0:
        found.append("終了コードが0ではない")
    if op["expect"] and "--expect" not in ex["argv"] and "expect" not in json.dumps(ex["input"]):
        found.append("--expect がない")
    if op["input"] and ex["input"] is not None:
        found += validate(ex["input"], defs[op["input"]], defs, "$.input") + \
            ["形にない項目: " + u for u in unknown_fields(ex["input"], defs[op["input"]], defs, "$.input")]
    return found


def load():
    """形、操作の一覧、終了コード"""
    with open(os.path.join(HERE, "wmh.schema.json"), encoding="utf-8") as fh:
        schema = json.load(fh)
    with open(os.path.join(HERE, "ops.json"), encoding="utf-8") as fh:
        catalog = json.load(fh)
    return schema["$defs"], {o["op"]: o for o in catalog["ops"]}, {c: int(k) for k, cs in catalog["exit_codes"].items() for c in cs}


def main():
    defs, ops, exits = load()
    bad, ok_ops, codes, rules, n = [], set(), set(), set(), 0
    folder = os.path.join(HERE, "examples")
    for file in sorted(os.listdir(folder)):
        with open(os.path.join(folder, file), "rb") as fh:
            raw = fh.read()
        ex = json.loads(raw.decode("utf-8"))
        n += 1
        out = ex["stdout"]
        if out["ok"]:
            ok_ops.add(ex["op"])
        else:
            codes.add(out["error"]["code"])
            rules.add(out["error"]["rule"])
        found = (["BOMがある"] if raw.startswith(b"\xef\xbb\xbf") else []) + problems(ex, defs, ops, exits)
        bad += ["%s: %s" % (file, f) for f in found]
    missing_ops = sorted(set(ops) - ok_ops)
    missing_codes = sorted(set(exits) - {"ok"} - codes)
    print("例 %d、操作 %d、断る記号 %d、触れた決まり %s" % (n, len(ops), len(codes), " ".join(sorted((r for r in rules if r), key=lambda x: int(x[4:])))))
    bad += ["成功の例がない操作: %s" % o for o in missing_ops] + ["例がない記号: %s" % c for c in missing_codes]
    if len(sys.argv) > 1:
        with open(sys.argv[1], encoding="utf-8") as fh:
            text = fh.read()
        part = text[text.index("### WMH"):text.index("### KBP", text.index("### WMH"))]
        listed = set()
        for cell in re.findall(r"^\| (`[^|]+) \|", part, re.M):
            for block in re.findall(r"`([^`]+)`", cell):
                block = re.sub(r"\s*[<\[].*", "", block).strip()
                head, _, rest = block.partition(" ")
                names = [head + " " + x for x in rest.split("・")] if rest else [head]
                listed.update(names)
        bad += ["約束にあるが、一覧にない操作: %s" % x for x in sorted(listed - set(ops))]
        print("約束の操作 %d。約束にない操作: %s" % (len(listed), "、".join(sorted(set(ops) - listed)) or "なし"))
    for b in bad:
        print("NG", b)
    print("OK" if not bad else "NG %d件" % len(bad))
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
