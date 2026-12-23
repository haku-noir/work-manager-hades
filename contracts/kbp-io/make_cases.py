"""visibility-cases.json（公開範囲の計算の試験データ）を書き出す。使い方: python -I -B make_cases.py
答えは rules.py で計算し、別の考え方の計算（プロバイダごとの表と、つながりの閉包）でも確かめてから書く。"""
import itertools
import json
import os
import random
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
sys.dont_write_bytecode = True
import rules  # noqa: E402

NAMES = ("claude", "codex", "agy", None)        # None は、書いていないプロバイダ（一括の値）
value = lambda bits: rules.tidy("allow" if bits[3] else "deny", {n: "allow" if b else "deny" for n, b in zip(NAMES, bits) if n})
table = lambda v: tuple(rules.get(v, n) == "allow" if n else v["all"] == "allow" for n in NAMES)
ALL = [value(b) for b in itertools.product((True, False), repeat=4)]
READERS = ["ai:claude", "ai:codex", "ai:agy", "ai:newcomer", "ai", "index", "human"]
A, D = value((1, 1, 1, 1)), value((0, 0, 0, 0))
only = lambda *names: value([n in names for n in NAMES])
no = lambda *names: value([n not in names for n in NAMES])


def closure(basis, root):
    out = set()
    while True:
        more = {n for n, src in basis.items() if n not in out and any(s == root or s in out for s in src)}
        if not more:
            return out
        out |= more


def replay(start, basis, steps):
    values, out = dict(start), []
    for s in steps:
        if s["op"] == "source":
            before, want = table(values[s["of"]]), {k: table(v) for k, v in values.items()}
            after = table(s["value"])
            for n in closure(basis, s["of"]):
                want[n] = tuple(w and not (b and not a) for w, b, a in zip(want[n], before, after))
            want[s["of"]] = after
            values = rules.after_change(basis, values, s["of"], s["value"])
            assert {k: table(v) for k, v in values.items()} == want, s
        else:                                   # 人が緩める
            values = dict(values, **{s["of"]: s["value"]})
        out.append(values)
    return out


source, person = lambda of, v: {"op": "source", "of": of, "value": v}, lambda of, v: {"op": "person", "of": of, "value": v}
STORIES = [
    ("一段", "報告を元に知識を書いた。報告が厳しくなり、戻る", {"R": no("codex"), "K1": no("codex")}, {"K1": ["R"]},
     [source("R", only("claude")), source("R", A), person("K1", only("claude", "agy")), source("R", D)]),
    ("改訂をはさむ", "第2版の元は第1版だけ。人が第2版を緩めた後に、報告がまた厳しくなる。間の第1版は、先に不可になっている",
     {"R": A, "K1": A, "K2": A}, {"K1": ["R"], "K2": ["K1"]}, [source("R", no("agy")), source("R", A), person("K2", A), source("R", no("agy"))]),
    ("二つの元", "片方だけが厳しくなる。もう片方の値は変わらない", {"R": A, "N": no("codex"), "K1": no("codex")}, {"K1": ["R", "N"]}, [source("R", no("claude")), source("N", D)]),
    ("枝分かれと合流", "一つの報告から二つの知識を書き、それを統合した", {"R": A, "K1": A, "K2": A, "M1": A}, {"K1": ["R"], "K2": ["R"], "M1": ["K1", "K2"]}, [source("R", no("agy", "codex"))]),
    ("読み直し", "同じ値を二度知らされても、人が緩めた判断は消えない", {"R": A, "K1": A}, {"K1": ["R"]}, [source("R", no("codex")), person("K1", A), source("R", no("codex"))]),
    ("後から増えたプロバイダ", "一括の値だけが不可になる", {"R": A, "K1": A}, {"K1": ["R"]}, [source("R", value((1, 1, 1, 0)))]),
    ("中の記録を厳しくする", "知識そのものを厳しくした。それを元にしたものにも伝わり、元の報告は変わらない", {"R": A, "K1": A, "K2": A}, {"K1": ["R"], "K2": ["K1"]}, [source("K1", no("claude"))]),
]
SESSIONS = [("制限なし", [{"ai": A}], A, []), ("制限のある知識を読んだ後", [{"ai": A}, {"ref": "kbp:knowledge/（例）@1", "ai": no("codex")}], A, []),
            ("会話が初めから制限されている", [{"ai": no("agy")}], A, []), ("指定した値のほうが厳しい", [{"ai": A}], D, []),
            ("元にした資料と、読んだものの両方", [{"ai": A}, {"ref": "wmh:doc/（例）@1", "ai": no("codex")}], A, [no("agy")]), ("ファイルがない", [], A, [no("codex")])]

RESYNC = [("相手が戻って、厳しくした値が失われた", no("codex"), A), ("戻った後の値のほうが厳しい", A, no("agy")), ("両方が違う向きに変わった", no("codex"), no("agy")), ("変わっていない", only("claude"), only("claude"))]

# 値の読み取り。同じ鍵が二度ある値は、読み解いた後では分からないので、JSONの文字列のまま渡す。ok が偽なら invalid_input で断る
PARSE = [("一括だけ", '{"all":"allow"}', A), ("個別の指定がある", '{"all":"allow","except":{"codex":"deny"}}', no("codex")), ("後から増えたプロバイダの名前", '{"all":"deny","except":{"new-ai_2":"allow"}}', {"all": "deny", "except": {"new-ai_2": "allow"}}),
         ("名前が32文字", '{"all":"allow","except":{"%s":"deny"}}' % ("a" * 32), {"all": "allow", "except": {"a" * 32: "deny"}}), ("名前が33文字", '{"all":"allow","except":{"%s":"deny"}}' % ("a" * 33), None),
         ("大文字の名前", '{"all":"allow","except":{"CODEX":"deny"}}', None), ("名前に空白", '{"all":"allow","except":{"codex ":"deny"}}', None), ("全角の名前", '{"all":"allow","except":{"ｃｏｄｅｘ":"deny"}}', None),
         ("all が二度ある", '{"all":"deny","all":"allow"}', None), ("書き方を変えて、all が二度ある", '{"all":"deny","\\u0061ll":"allow"}', None), ("同じプロバイダが二度ある", '{"all":"allow","except":{"codex":"deny","codex":"allow"}}', None),
         ("except が二度ある", '{"all":"allow","except":{"codex":"deny"},"except":{}}', None), ("知らない項目", '{"all":"allow","codex":"deny"}', None), ("allow と deny のほかの値", '{"all":"allow","except":{"codex":"Deny"}}', None),
         ("値が真偽値", '{"all":true}', None), ("all がない", '{"except":{"codex":"deny"}}', None), ("except がオブジェクトでない", '{"all":"allow","except":["codex"]}', None)]


def main():
    rnd, pairs = random.Random(7), list(itertools.combinations_with_replacement(ALL, 2))
    for a, b in pairs:                          # 合わせた値で読めるのは、両方で読めるときだけ
        for r in READERS[:5]:
            assert rules.readable(rules.combine([a, b]), r) == (rules.readable(a, r) and rules.readable(b, r))
    one = [(v, b, a) for v, b, a in itertools.product(ALL, repeat=3) if sum(x != y for x, y in zip(table(b), table(a))) <= 1 and v in (A, no("codex"), D)]
    many = [tuple(rnd.choice(ALL) for _ in range(3)) for _ in range(60)]
    for v, b, a in one + many:
        assert table(rules.tighten(v, b, a)) == tuple(x and not (p and not q) for x, p, q in zip(table(v), table(b), table(a)))
    cases = {"contract": "0.9", "about": "公開範囲の計算の試験データ。3製品が、同じ答えになることを確かめる。値は意味で比べる（except に一括と同じ値を書いても同じ）",
             "combine": [{"in": [a, b], "out": rules.combine([a, b])} for a, b in pairs],
             "readable": [{"value": v, "for": r, "out": rules.readable(v, r)} for v in ALL for r in READERS],
             "tighten": [{"value": v, "before": b, "after": a, "out": rules.tighten(v, b, a)} for v, b, a in rnd.sample(one, 60) + many],
             "propagate": [{"name": n, "about": t, "start": s, "from": f, "steps": st, "after": replay(s, f, st)} for n, t, s, f, st in STORIES],
             "session": [{"name": n, "lines": lines, "own": own, "from": src, "out": rules.write_value(own, src, lines)} for n, lines, own, src in SESSIONS],
             "resync": [{"name": n, "known": k, "now": now, "keep": rules.after_resync(k, now), "derived_before": k, "derived_after": rules.tighten(k, k, now)} for n, k, now in RESYNC],
             "parse": [{"name": n, "text": t, "ok": v is not None, **({"value": v} if v else {})} for n, t, v in PARSE]}
    with open(os.path.join(HERE, "visibility-cases.json"), "w", encoding="utf-8", newline="\n") as fh:
        fh.write("{\n" + ",\n".join(' %s: %s' % (json.dumps(k), json.dumps(v, ensure_ascii=False) if not isinstance(v, list) else
                                                  "[\n  " + ",\n  ".join(json.dumps(x, ensure_ascii=False) for x in v) + "\n ]") for k, v in cases.items()) + "\n}\n")
    print("合わせる %(combine)d、読めるか %(readable)d、厳しくする %(tighten)d、伝える %(propagate)d、会話の値 %(session)d、相手が戻ったとき %(resync)d、値の読み取り %(parse)d" % {k: len(v) for k, v in cases.items() if isinstance(v, list)})


if __name__ == "__main__":
    main()
