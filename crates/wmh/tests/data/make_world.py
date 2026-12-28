"""例の世界（contracts/wmh-io/world.py）を、試験が読む world.json に書き出す。
使い方: python -I -B -X utf8 crates/wmh/tests/data/make_world.py"""
import hashlib
import json
import os
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
IO = os.path.join(HERE, "..", "..", "..", "..", "contracts", "wmh-io")
sys.path.insert(0, IO)
sys.dont_write_bytecode = True
from world import GRANTS, REQUIRES, W, ulid  # noqa: E402

# 例に出る操作IDの、名前と分（make_examples.py）
OPS = {"h1": 25, "h2": 43, "h3": 58, "h4": 62, "h5": 90, "h6": 95, "h8": 45, "h10": 55,
       "judged-L-75": 75, "judged-U-29": 29, "hg1": 21, "hg2": 100,
       "h-loosen-R8": 60}


def minute(time):
    return (int(time[11:13]) - 9) * 60 + int(time[14:16])


def with_record(own, at):
    """代理の記録のIDを付ける"""
    return dict(own, record_id=ulid(own["record"], at)) if own.get("record") else own


def main():
    with open(os.path.join(IO, "world.py"), "rb") as fh:
        made_from = hashlib.sha256(fh.read().replace(b"\r\n", b"\n")).hexdigest()
    objects = {}
    for key, own in W.items():
        own = dict(own, created=minute(own["created"]), updated=minute(own["updated"]))
        for name in ("conditions", "criteria"):
            own[name] = [dict(id=ulid(row[0], 1), text=row[1], key=row[0], rest=list(row[2:])) for row in own.get(name) or []]
        own["waits"] = [dict(id=ulid(row[0], 70), row=row) for row in own.get("waits") or []]
        # 答えと、確定した答え、代理の評価の、操作ID
        own["answers"] = [dict(row=row, op=ulid("answer-" + key, row[4])) for row in own.get("answers") or []]
        for row in own["answers"]:
            if len(row["row"]) > 5:
                row["more"] = with_record(row["row"][5], row["row"][4])
        if own.get("group"):
            own["group_id"] = ulid(own["group"][0], own["created"])
        if own.get("conclusion"):
            told = with_record(own["conclusion"], own["conclusion"]["at"])
            own["conclusion"] = dict(told, op=ulid("judged-%s-%d" % (told["decided"], told["at"]), told["at"]))
        for row in own["criteria"]:
            if len(row["rest"]) > 3:
                more = row["rest"][3] = with_record(row["rest"][3], row["rest"][3]["at"])
                more["op"] = ulid("judged-%s-%d" % (row["rest"][2], more["at"]), more["at"])
        objects[key] = own
    names = ("key", "on", "right", "from", "to", "may_delegate", "minute")
    grants = [dict(zip(names, row), id=ulid(row[0], row[-1])) for row in GRANTS]
    out = {"made_from": made_from, "objects": objects, "grants": grants, "requires": REQUIRES,
           "ops": {name: ulid(name, at) for name, at in OPS.items()}}
    with open(os.path.join(HERE, "world.json"), "w", encoding="utf-8", newline="\n") as fh:
        json.dump(out, fh, ensure_ascii=False, indent=1)
        fh.write("\n")


if __name__ == "__main__":
    main()
