"""例と試験データの答えを計算する規則。KBP-DETAIL.md の5章、7章「探し方」、8章をそのまま書いた参照用で、製品のコードではない。"""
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


# ---- 検索（7章「探し方」） ----
def pieces(words):
    """文を、漢字、カタカナ、英数字の続きに分け、2文字以上のものを、初めから20個まで返す。"""
    runs = re.compile("[々\u3400-\u9fff]{2,}|[ァ-ヺー]{2,}|[^\\W々\u3040-\u30ff\u3400-\u9fff_]{2,}")
    return list(dict.fromkeys(x for w in words for x in runs.findall(norm(w))))[:20]


def tied(word, topics):
    """語と同じに探す語。対象の語か同義語なら、結ばれた語のすべて。"""
    w = norm(word)
    return [w] + [norm(x) for name, words in topics.items() if w in map(norm, [name] + words) for x in [name] + words]


def kinds(query, *texts):
    """文のどれかに含まれる、語の種類。語は、そのまま含まれるかだけを見る。"""
    return {i for i, words in enumerate(query) if any(w in norm(t) for w in words for t in texts)}


def search(words, topics, columns):
    """columns は {欄: [もの]}。ものは title、heads（見出し。知識では対象の語、資料では目次）、texts（ほかの文）、updated、ref を持つ。
    読む相手に送れるものだけを渡す。(返す words, 一部だけの語で探したか, 探した語, {欄: 並べたもの}) を返す。"""
    def look(query, partial):
        out = {}
        for column, things in columns.items():
            rows = []
            for x in things:
                title, near = kinds(query, x["title"]), kinds(query, x["title"], *x["heads"])
                every = near | kinds(query, *x["texts"])
                if len(every) == len(query) or partial and every:
                    rows.append(((-len(every), -len(title), -len(near)), x))
            rows.sort(key=lambda r: r[1]["ref"])                    # 後の並べ替えほど強い。同じなら、前の順のまま
            rows.sort(key=lambda r: r[1]["updated"], reverse=True)
            rows.sort(key=lambda r: r[0])
            out[column] = [x for _, x in rows]
        return out
    query = [tied(w, topics) for w in words]
    found, parts = look(query, False), pieces(words)
    if not any(found.values()) and parts and parts != [norm(w) for w in words]:
        split = [tied(w, topics) for w in parts]
        some = look(split, True)
        if any(some.values()):
            return parts, True, split, some
    return list(words), False, query, found


def hit(query, sections):
    """当たった所：語の種類を最も多く含む節のうち、初めのもの。sections は (見出し, 文) の並び。(何番目か, 抜粋) を返す。
    抜粋は、文の中で当たった所の12字前から60字まで。文に当たらなければ、文の始めから。"""
    at = max(range(len(sections)), key=lambda i: (len(kinds(query, sections[i][0] or "", sections[i][1])), -i))
    text = sections[at][1].strip()
    if len(norm(text)) != len(text):
        raise ValueError("文字をそろえると長さが変わる文は、この参照用の計算では扱わない")
    for line in text.split("\n"):
        places = [norm(line).find(w) for words in query for w in words if w in norm(line)]
        if places:
            start = max(0, text.index(line) + min(places) - 12)
            break
    else:
        start = 0
    return at, ("…" if start else "") + text[start:start + 60].strip().replace("\n", " ")
