"""例が形に合うかを確かめる。使い方: python -I -B check.py [約束の文書]
標準のPythonだけで動く。JSON Schemaは、acz.schema.json で使っている書き方だけに対応する。"""
import json
import os
import re
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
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
            else:
                out.append(path + "." + k)
    return out


def main():
    with open(os.path.join(HERE, "acz.schema.json"), encoding="utf-8") as fh:
        schema = json.load(fh)
    with open(os.path.join(HERE, "ops.json"), encoding="utf-8") as fh:
        catalog = json.load(fh)
    defs, ops = schema["$defs"], {o["op"]: o for o in catalog["ops"]}
    exits = {c: int(k) for k, cs in catalog["exit_codes"].items() for c in cs}
    bad, ok_ops, codes, rules, n = [], set(), set(), set(), 0
    folder = os.path.join(HERE, "examples")
    for file in sorted(os.listdir(folder)):
        with open(os.path.join(folder, file), "rb") as fh:
            raw = fh.read()
        ex = json.loads(raw.decode("utf-8"))
        n += 1
        op, out = ops[ex["op"]], ex["stdout"]
        found = ["BOMがある"] if raw.startswith(b"\xef\xbb\xbf") else []
        found += validate(out, defs["ok" if out["ok"] else "error"], defs)
        if out["ok"]:
            ok_ops.add(ex["op"])
            found += validate(out["data"], defs[op["data"]], defs, "$.data") + \
                ["形にない項目: " + u for u in unknown_fields(out["data"], defs[op["data"]], defs, "$.data")]
            if ex["exit"] != 0:
                found.append("終了コードが0ではない")
            if op["expect"] and "--expect" not in ex["argv"] and "expect" not in json.dumps(ex["input"]):
                found.append("--expect がない")
        else:
            codes.add(out["error"]["code"])
            rules.add(out["error"]["rule"])
            if ex["exit"] != exits[out["error"]["code"]]:
                found.append("終了コードが合わない")
        if op["type"] == "change" and op["input"] and ex["input"] is not None and out["ok"]:
            found += validate(ex["input"], defs[op["input"]], defs, "$.input") + \
                ["形にない項目: " + u for u in unknown_fields(ex["input"], defs[op["input"]], defs, "$.input")]
        bad += ["%s: %s" % (file, f) for f in found]
    missing_ops = sorted(set(ops) - ok_ops)
    missing_codes = sorted(set(exits) - {"ok"} - codes)
    print("例 %d、操作 %d、断る記号 %d、触れた決まり %s" % (n, len(ops), len(codes), " ".join(sorted((r for r in rules if r), key=lambda x: int(x[4:])))))
    bad += ["成功の例がない操作: %s" % o for o in missing_ops] + ["例がない記号: %s" % c for c in missing_codes]
    if len(sys.argv) > 1:
        with open(sys.argv[1], encoding="utf-8") as fh:
            text = fh.read()
        part = text[text.index("### ACZ"):text.index("## 7", text.index("### ACZ"))]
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
