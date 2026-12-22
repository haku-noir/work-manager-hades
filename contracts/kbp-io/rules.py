"""例と試験データの答えを計算する規則。KBP-DETAIL.md の5章と8章をそのまま書いた参照用で、製品のコードではない。"""
import re
import unicodedata

PROVIDERS = ("claude", "codex", "agy")


# ---- 公開範囲（8章） ----
def get(value, provider):
    return value.get("except", {}).get(provider, value["all"])


def keys(*values):
    return sorted({p for v in values for p in v.get("except", {})})


def tidy(all_, table):
    """一括の値と同じものは except に書かない。"""
    return {"all": all_, "except": {p: x for p, x in sorted(table.items()) if x != all_}}


def combine(values):
    """合わせる：プロバイダごとに、一つでも不可なら不可。"""
    pick = lambda xs: "deny" if "deny" in xs else "allow"
    return tidy(pick([v["all"] for v in values]), {p: pick([get(v, p) for v in values]) for p in keys(*values)})


def newly_denied(before, after):
    """新しく不可になったもの。None は、書いていないプロバイダ（一括の値）を指す。"""
    out = [p for p in keys(before, after) if get(before, p) == "allow" and get(after, p) == "deny"]
    return ([None] if before["all"] == "allow" and after["all"] == "deny" else []) + out


def tighten(value, before, after):
    """厳しくする：元で新しく不可になったものだけを、不可にする。"""
    names = keys(value, before, after)
    turned = lambda p: get(before, p) == "allow" and get(after, p) == "deny"
    all_ = "deny" if before["all"] == "allow" and after["all"] == "deny" else value["all"]
    return tidy(all_, {p: "deny" if turned(p) else get(value, p) for p in names})


def readable(value, reader):
    if reader == "human":
        return True
    everyone = [value["all"]] + list(value.get("except", {}).values())
    if reader == "ai":
        return "deny" not in everyone
    if reader == "index":
        return "allow" in everyone
    return get(value, reader.split(":", 1)[1]) == "allow"


def limited(value):
    """一部かすべてのプロバイダに送れないか。"""
    return not readable(value, "ai")


def after_resync(known, now):
    """相手が控えから戻ったとき（resync）に覚える値。厳しくなる向きだけを取り込む。元にしたものへは、known との差を伝える。"""
    return combine([known, now])


def after_change(basis, values, root, new):
    """root の値を new に変え、直接か間接に元にしたすべてへ伝えた後の値を返す。"""
    out, before = dict(values), values[root]
    out[root] = new
    todo, seen = [root], set()
    while todo:
        x = todo.pop()
        for name, sources in basis.items():
            if x in sources and name not in seen:
                seen.add(name)
                out[name] = tighten(out[name], before, new)
                todo.append(name)
    return out


# ---- 逆引き（11章） ----
def place(ref):
    """参照を、対象、版、箇所に分ける。Gitの文書では、コミットを版とみなす。"""
    body, _, spot = ref.partition("#")
    git = re.match(r"(git:[^@]+)@([^:]+)(:.*)$", body)
    if git:
        return git[1] + git[3], git[2], spot
    name, _, version = body.partition("@")
    return name, version or None, spot


def link_match(asked, linked):
    """(合い方, 違う版か)。合わなければ None。範囲の端が触れるものも含む。書き方が違って比べられない箇所は、落とさずに unclear とする。"""
    (a, v, p), (b, w, q) = place(asked), place(linked)
    if a != b:
        return None
    other = bool(v and w and v != w)
    if not p or not q:
        return ("object" if not p else "whole"), other
    m, n = (re.match(r"(turn|line|t|page)=([\d.]+)(?:-([\d.]+))?$", x) for x in (p, q))
    if m and n and m[1] == n[1]:
        (lo, hi), (lo2, hi2) = ((float(x[2]), float(x[3] or x[2])) for x in (m, n))
        return ("overlap", other) if lo <= hi2 and lo2 <= hi else None
    if p.split("=")[0] == q.split("=")[0]:
        return ("overlap", other) if p == q else None
    return "unclear", other


# ---- 照合（5章） ----
def norm(text):
    return unicodedata.normalize("NFKC", text or "").lower()


def has(text, word):
    w = norm(word)
    left = "(?<![a-z])" if re.match("[a-z]", w) else ""
    right = "(?![a-z])" if re.search("[a-z]$", w) else ""
    return re.search(left + re.escape(w) + right, text) is not None


def pick(text, table):
    """辞書 {名前: [語]} から、文に出てくるものを {名前: 当たった語} で返す。"""
    t = norm(text)
    return {name: next(w for w in words if has(t, w)) for name, words in table.items() if any(has(t, w) for w in words)}


IMPACT = {"high": 0, "normal": 1}
SUPPORT = {"confirmed": 0, "hypothesis": 1, "refuted": 2}


def match(text, works, topics, knowledge, given_works=(), given_topics=()):
    w = dict(pick(text, works), **{x: x for x in given_works})
    t = dict(pick(text, topics), **{x: x for x in given_topics})
    found = []
    for k in knowledge:
        tp = [x for x in k["topics"] if x in t]
        cu = [c for c in k["cues"] if has(norm(text), c)]
        if not tp and not cu:
            continue
        wk = [x for x in k["works"] if x in w]
        work_ok = bool(wk) or not k["works"]
        full = bool(tp) and work_ok and not k["env_note"]
        unknown = ([] if work_ok else [{"axis": "work", "message": "作業の種類が合わないか、分からない"}]) + \
                  ([{"axis": "env", "message": k["env_note"]}] if k["env_note"] else []) + \
                  ([] if tp else [{"axis": "topic", "message": "対象の語が合わない。場面の語だけが合った"}])
        reasons = [{"axis": "topic", "name": x, "word": t[x]} for x in tp] + [{"axis": "cue", "name": c, "word": c} for c in cu] + \
                  [{"axis": "work", "name": x, "word": w[x]} for x in wk]
        order = (0 if full else 1, IMPACT[k["impact"]], -(len(tp) + len(cu) + bool(wk)), SUPPORT[k["support"]], k["id"])
        found.append((order, k["key"], "match" if full else "check", reasons, unknown))
    found.sort(key=lambda x: x[0])
    return sorted(w), sorted(t), [x[1:] for x in found]


# ---- 会話の値のファイル（8章） ----
def session_value(lines):
    return combine([x["ai"] for x in lines])


def write_value(own, basis_values, lines):
    """エージェントが書いたものの値。自分の値、元にした資料、会話の値のうち、最も厳しいもの。"""
    return combine([own] + list(basis_values) + ([session_value(lines)] if lines else []))
