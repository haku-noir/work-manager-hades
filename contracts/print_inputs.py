"""変更の操作の入力を、表の形で書き出す。docs/io.md の表の元にする。
使い方: python -I -B print_inputs.py"""
import json
import os
import sys

sys.stdout.reconfigure(encoding="utf-8")
HERE = os.path.dirname(os.path.abspath(__file__))
schema = json.load(open(os.path.join(HERE, "wmh.schema.json"), encoding="utf-8"))["$defs"]
ops = json.load(open(os.path.join(HERE, "ops.json"), encoding="utf-8"))["ops"]


def fields(shape):
    if "anyOf" in shape:
        shape = shape["anyOf"][0]
    req = shape.get("required", [])
    opt = [k for k in shape.get("properties", {}) if k not in req]
    return req, opt


for o in ops:
    if o["type"] != "change":
        continue
    req, opt = fields(schema[o["input"]])
    if o["expect"]:
        req = req + ["--expect"]
    print("| `%s%s` | %s | %s |" % (o["op"], " " + o["args"][0] if o["args"] else "", " ".join("`%s`" % k for k in req) or "—",
                                    " ".join("`%s`" % k for k in opt) or "—"))
