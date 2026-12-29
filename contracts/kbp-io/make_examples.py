"""examples/ の例を書き出す。使い方: python -I -B make_examples.py"""
import hashlib
import json
import os
import re
import sys
from fnmatch import fnmatchcase
from urllib.parse import quote

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
sys.dont_write_bytecode = True
import rules  # noqa: E402
from world import (ALLOW, BACKUP, COMMIT_MINUTE, PATH_VALUES, EVENTS, GENERATION, C1, C3, C8, CONTRACT, DENY, DOCS, E, K, NO_CODEX, NOW, OLD, OLD_IDS, P, PEER_VALUES, REPO, S, SPACE, TOPICS, WORKS, WORK_WORDS,  # noqa: E402
                   at, eref, kref, pref, sref, thread, ulid, wmh, written)

OUT, EX = os.path.join(HERE, "examples"), {}
size = lambda x: len((x if isinstance(x, str) else json.dumps(x, ensure_ascii=False, separators=(",", ":"))).encode("utf-8"))
START = [{"ai": ALLOW}]                 # Turnの始めにACZが書いた1行
NO_AGY = {"all": "allow", "except": {"agy": "deny"}}
stricter = lambda session, value: rules.combine([rules.session_value(session), value]) != rules.session_value(session)      # 返すと、会話の値が厳しくなるか


def refs_with_value(x, out):
    """返す中身のうち、値の付いた参照。会話の値のファイルに書き足すもの。題を伏せた一覧と、元にした資料の一覧は除く。"""
    if isinstance(x, dict):
        if "ai" in x and "ref" in x and x.get("status", "ok") in ("ok", "lost"):
            out.append((x["ref"], x["ai"]))
        for name, v in x.items():
            if name not in ("restricted", "basis"):
                refs_with_value(v, out)
    elif isinstance(x, list):
        for v in x:
            refs_with_value(v, out)
    return out


def ex(name, op, about, args, data=None, error=None, who=None, reader="ai:claude", session=None, given=None, limited=0, withheld=0, nxt=None,
       warnings=(), failed=False):
    """who: 担当の短い名前。人は --as、ほかは環境変数で渡す。session: 呼ぶ前のファイルの行。None はファイルなし。"""
    change = op in ("capture", "visibility", "review", "redact", "init", "export", "backup create", "backup restore", "actor add", "actor link", "actor automation") or op.startswith("proposal ") and op != "proposal show"
    opid = ulid("op-" + name, NOW) if change else None
    env, argv = {"KBP_FOR": reader}, ["kbp"] + op.split() + list(args)
    if who:
        actor = who if ":" in who else wmh(who)
        if who == "U" or reader == "human":
            argv += ["--as", actor]
        else:
            env["KBP_ACTOR"] = actor
    if session is not None:
        env["KBP_AI"] = "@run/thread-K/ai.jsonl"
    if given is not None:
        argv += ["--input", "-"]
    if opid:
        argv += ["--op", opid]
    argv += ["--space", SPACE, "--json"]
    out = {"contract": CONTRACT, "ok": error is None, "space": SPACE, "op": opid}
    if error is None:
        out.update(data=data, warnings=[w if isinstance(w, dict) else dict(zip(("code", "message", "ref"), w)) for w in warnings],
                   more={"limited": limited, "withheld": withheld, "next": nxt})
        code = 0
    else:
        code = {"invalid_input": 2, "unsupported": 2, "busy": 3, "unavailable": 3, "internal": 4}.get(error["code"], 1)
        out["error"] = dict({"rule": None, "refs": [], "missing": [], "next": []}, **error)
    e = {"name": name, "op": op, "about": about, "env": env, "argv": argv, "input": given, "exit": code, "stdout": out}
    if session is not None:
        lines = [] if error or change or failed else [{"ref": r, "ai": v} for r, v in {r: v for r, v in refs_with_value(data, [])}.items()]
        e["ai_file"] = {"before": session, "after": session + lines}
    assert name not in EX, name
    EX[name] = e


# ---- 部品 ----
def head_k(key, version=None):
    k = K[key]
    return {"ref": kref(key, version), "title": k["title"], "summary": k["summary"], "kind": k["kind"], "works": k["works"], "topics": k["topics"],
            "applies_when": k["applies_when"], "has_exceptions": bool(k["exceptions"]), "has_conflict": any(r[0] == "conflict" for r in k["relations"]),
            "support": k["support"], "state": k["state"], "impact": k["impact"], "marks": k["marks"], "version": version or k["version"],
            "current_version": k["version"], "updated_at": k["updated"], "ai": k["ai"], "external": k["external"]}


def head_d(key):
    d = DOCS[key]
    return {"ref": d["ref"], "class": d["cls"], "title": d["title"], "summary": d["summary"], "state": "available", "collection": d["collection"],
            "updated_at": d["updated"], "frozen": d["frozen"], "branch": d["branch"], "other_versions": d["others"], "ai": d["ai"], "external": "none"}


def head_s(key):
    s = S[key]
    h = {"ref": sref(key), "class": s["kind"], "title": s["title"], "summary": s["summary"], "state": s["state"], "collection": None,
         "updated_at": at(s["minute"]), "frozen": False, "branch": None, "other_versions": 0, "ai": s["ai"], "external": "none"}
    if s["kind"] != "archive":              # 原本がKBPの外にあるので、場所と使い方を示す
        h.update(place=s["place"], caution=s["caution"], terms=s["terms"], own=s["own"], version_check=s.get("version_check"))
    return h


def sections(key):
    if key in DOCS:
        return DOCS[key]["sections"]
    return re.findall(r"## ([^\n]+)\n\n(.*?)\n(?=\n## |\Z)", K[key]["body"], re.S)


def sec_ref(base, heading):
    return "%s#sec=%s" % (base, quote(heading))


def item(reference, title, summary, state, version, current, rev, updated, ai=ALLOW, replaced_by=None, changed=None, status="ok", **more):
    return dict({"ref": reference, "status": status, "title": title, "summary": summary, "state": state, "version": version, "current_version": current,
                 "changed": (version != current) if changed is None else changed, "rev": rev, "replaced_by": replaced_by, "updated_at": updated,
                 "ai": ai, "external": "none"}, **more)


def k_item(key, version=None, **more):
    k = K[key]
    v = version or k["version"]
    return item(kref(key, v), k["title"], k["summary"], k["state"], v, k["version"], k["rev"], k["updated"], k["ai"],
                kref(k["replaced_by"]) if k["replaced_by"] else None, **more)


def group(items, limited=0, nxt=None):
    return {"items": items, "limited": limited, "next": nxt}


def matched(text, reader, **given):
    live = [k for k in K.values() if k["state"] == "current" and rules.readable(k["ai"], reader)]
    works, topics, rows = rules.match(text, WORK_WORDS, TOPICS, live, given.get("works", ()), given.get("topics", ()))
    items = []
    for key, result, reasons, unknown in rows:
        h = head_k(key)
        items.append(dict(h, result=result, reasons=reasons, unknown=unknown, bytes=size(dict(h, reasons=reasons))))
    return {"picked": {"works": works, "topics": topics}, "items": items}


def ev(row, reader):
    name, r, role, depth, excerpt, now, ai = row
    return {"id": ulid(name, 1), "ref": r, "role": role, "depth": depth, "excerpt": excerpt, "note": None, "now": now, "ai": ai}


def part(name, text=None, items=None, **more):
    return dict({"name": name, "bytes": size(text if items is None else items)}, **dict({"text": text} if items is None else {"items": items}, **more))


def counts(key):
    out = {}
    for row in K[key]["evidence"]:
        out[row[2]] = out.get(row[2], 0) + 1
    return out


def level2(key):
    k = K[key]
    toc = [{"heading": h, "ref": sec_ref(kref(key), h), "bytes": size(t)} for h, t in sections(key)]
    parts = [part("applies_when", k["applies_when"]), part("not_when", k["not_when"]), part("exceptions", items=[{"text": x} for x in k["exceptions"]]),
             part("checked_scope", k["checked_scope"]), part("toc", items=toc), part("evidence_counts", items=[{"role": r, "count": n} for r, n in counts(key).items()])]
    nxt = [{"level": 3, "ref": t["ref"], "label": t["heading"], "bytes": t["bytes"]} for t in toc] + \
          [{"level": 4, "ref": kref(key), "label": "根拠 %d件" % len(k["evidence"]), "bytes": size([ev(r, None) for r in k["evidence"]])}]
    return {"level": 2, "heading": head_k(key), "parts": parts, "next": nxt}


def changed(reference, state, version, rev, made=False, ai=None):
    return dict({"ref": reference, "state": state, "version": version, "rev": rev, "made": made}, **({"ai": ai} if ai else {}))


WHY = {"high_impact": "影響が「大」の知識を廃止するため", "hidden_high_impact": "影響が「大」の知識が、AIに送らない設定に変わったため", "loosen": "公開範囲を緩めるため",
       "conflict": "矛盾を、新しい根拠なしに決着させるため"}
show_value = lambda v: v if isinstance(v, str) or v is None else json.dumps(v, ensure_ascii=False)


def inbox_item(key):
    p = P[key]
    field, before, after = p["changes"][0]
    if p["action"] == "scope":          # 公開範囲：今の値と、採用した後の値
        before, after = K[p["target"]]["ai"], p["new_ai"]
    x = {"kind": "proposal", "ref": pref(key), "rev": p["rev"], "title": p["title"], "summary": p["summary"], "action": p["action"], "why": p["why"],
         "why_text": WHY[p["why"]], "before": show_value(before), "after": show_value(after), "reason": p["reason"], "from": wmh(p["author"]),
         "since": p["created"], "target": kref(p["target"]) if p["target"] else None, "impact": K[p["target"]]["impact"] if p["target"] else None}
    return dict(x, bytes=size(x))


def proxy_item(key):
    p, d = P[key], P[key]["decisions"][-1]
    x = {"kind": "proxy_review", "ref": pref(key), "rev": p["rev"], "title": p["title"], "summary": p["summary"], "record": d["record"], "judgment": "proposal accept",
         "by_author": d["by_author"], "from": wmh(d["recorded"]), "since": at(d["minute"]), "source": d["source"], "op": event_op(pref(key), d["minute"]), "target": kref(p["target"], d["made"])}
    return dict(x, bytes=size(x))


def event_op(ref, minute):
    """変更案の状態が変わった操作のID。changes の op と、判断の記録の op は、同じ値になる。"""
    return next(ulid("op-event-%d" % n, m) for n, r, t, _, _, m in EVENTS if (r, t, m) == (ref, "state", minute))


def withdrawal(key, w):
    return w and {"decided_by": wmh(w[0]), "recorded_by": wmh(w[0]), "channel": "screen", "source": None, "at": at(w[1]), "op": event_op(pref(key), w[1]), "reason": w[2]}


def value_of(ref):
    """参照の本当の値。値は、版と箇所を除いたものごとに持つ。知識と資料と変更案は版ごとだが、この世界では、どの版も同じ。"""
    whole = ref.split("#")[0]
    for table, name in ((K, "knowledge"), (P, "proposal"), (E, "entry"), (S, "source")):
        if whole.startswith("kbp:%s/" % name):
            return next(x["ai"] for x in table.values() if x["id"] == whole.split("/")[1].split("@")[0])
    git = re.match(r"git:([^@]+)@[^:]+(?::(.+))?$", whole)
    if git and git[1] == REPO:               # パスがなければ、コミットの全体。取り込み元で最も厳しい値にする
        return next(v for p, v in PATH_VALUES if fnmatchcase(git[2], p)) if git[2] else rules.combine([v for _, v in PATH_VALUES])
    if whole.split("@")[0] in PEER_VALUES:
        return PEER_VALUES[whole.split("@")[0]]
    raise KeyError("値の分からない参照: " + ref)


def proposal(key, similar=()):
    p = P[key]
    t = K.get(p["target"])
    return {"ref": pref(key), "state": p["state"], "rev": p["rev"], "version": p["version"], "title": p["title"], "summary": p["summary"], "action": p["action"],
            "needed": p["needed"], "why": p["why"], "target": {"ref": kref(p["target"], p["base"]), "base_version": p["base"], "current_version": t["version"],
                                                              "stale": p["base"] != t["version"]} if t else None,
            "replaces": [], "changes": [{"field": f, "before": b, "after": a} for f, b, a in p["changes"]], "reason": p["reason"], "authors": [wmh(p["author"])],
            "evidence": [ev(r, None) for r in p["evidence"]], "basis": [{"ref": r, "ai": value_of(r)} for r in (kref(b, p["base"]) if b in K else b for b in p["basis"])],
            "checks": [{"code": c, "ok": ok, "message": m} for c, ok, m in p["checks"]], "similar": [{"ref": kref(x), "title": K[x]["title"]} for x in similar],
            "decisions": [{"result": d["result"], "decided_by": wmh(d["by"]), "recorded_by": wmh(d["recorded"]), "channel": d["channel"], "source": d["source"],
                           "at": at(d["minute"]), "reason": d["reason"], "proxy": d["proxy"], "by_author": d["by_author"], "record": d["record"],
                           "op": event_op(pref(key), d["minute"]), "withdrawn": withdrawal(key, d["withdrawn"])} for d in p["decisions"]],
            "ai": p["ai"], "external": p["external"]}


err = lambda code, message, **more: dict({"code": code, "message": message}, **more)
UNKNOWN = "kbp:knowledge/" + ulid("ない知識", 1) + "@1"
G1 = DOCS["G1"]["ref"]

# ---- 読む：参照 ----
ex("version.ok", "version", "製品、約束、DBの形の版", [], {"product": "0.1.0", "contract": CONTRACT, "schema": 1}, reader="human")
ex("kinds.ok", "kinds", "作業の種類の一覧", [], {"kinds": [{"code": c, "label": n, "description": d, "example": e} for c, n, d, e, _ in WORKS]})
p1, s2 = P["P1"], S["S2"]
ex("resolve.ok", "resolve", "いくつかの参照を一度に確かめる。古い版、送れないもの、ほかの製品、存在しないものが混ざる",
   [kref("K1", 1), pref("P1"), eref("E1"), sref("S2", 1), "git:%s@%s:docs/design/DATES.md" % (REPO, C1), kref("K5"), wmh("T2"), UNKNOWN],
   {"items": [k_item("K1", 1), item(pref("P1"), p1["title"], p1["summary"], p1["state"], 1, 1, p1["rev"], p1["updated"]),
              item(eref("E1"), "回転した写真で、日付が読めないことがある", None, "unhandled", None, None, 1, at(91)),
              item(sref("S2", 1), s2["title"], s2["summary"], s2["state"], 1, 2, None, at(6)),
              item("git:%s@%s:docs/design/DATES.md" % (REPO, C1), DOCS["G1"]["title"], DOCS["G1"]["summary"], "available", None, None, None, DOCS["G1"]["updated"],
                   changed=True, note="今の版は " + G1),
              {"ref": kref("K5"), "status": "withheld"}, {"ref": wmh("T2"), "status": "foreign"}, {"ref": UNKNOWN, "status": "not_found"}]},
   who="L", reader="ai:codex", session=START, withheld=1)
AD, X1 = "ad:thread/0a1b2c3d4e5f#seq=11762..11765", "x-0123456789abcdef"
commit = "git:%s@%s" % (REPO, C3)
whole = rules.combine([v for _, v in PATH_VALUES])       # どのファイルを含むか決めつけず、取り込み元で最も厳しい値にする
gone = "git:%s@%s" % ("0123456789abcdef" * 2 + "01234567", C1)
ex("resolve.commit", "resolve", "パスのないGitの参照は、コミットの全体を指す。コミット文は、パスごとの公開範囲では守れないので、題に使わない。値は、その取り込み元で最も厳しいもの。登録していないリポジトリは、値を決められないので返さない", [commit, gone],
   {"items": [item(commit, "%s のコミット %s" % (DOCS["G1"]["collection"], C3[:12]), None, "available", None, None, None, at(COMMIT_MINUTE), ai=whole, changed=False),
              {"ref": gone, "status": "not_found", "note": "このリポジトリは、取り込み元に登録されていない"}]}, who="K", session=START)
ex("resolve.commit-codex", "resolve", "取り込み元に codex に送れない文書があるので、コミットの題も返さない", [commit], {"items": [{"ref": commit, "status": "withheld"}]}, who="L", reader="ai:codex",
   session=START, withheld=1)
ex("resolve.old-refs", "resolve", "旧い参照と、裸のID。今の参照を replaced_by に返す。写しにない会話は、その理由を示す",
   [AD, X1, "ad:thread/ffff00001111#seq=3..3"],
   {"items": [item(AD, S["S4"]["title"], S["S4"]["summary"], "archived", None, None, None, at(8), replaced_by=sref("S4", 1, "#" + S["S4"]["sections"][1][0])),
              item(X1, "日付の読み取りを試す", "写真20枚で、更新日から日付を決めた", "archived", None, None, None, at(1), replaced_by=OLD_IDS[X1]),
              {"ref": "ad:thread/ffff00001111#seq=3..3", "status": "not_found", "note": "この会話は、写しに入れていない"}]}, who="L", session=START)
ex("resolve.unavailable", "resolve", "取り込み元のフォルダが読めない。索引にあるものとしては返さず、今は確かめられないと示す", [G1],
   {"items": [{"ref": G1, "status": "unavailable", "note": "写真整理アプリのフォルダを読めない。最後に読めたのは " + at(76)}]}, who="K", session=START)
PENDING_NOTE = "元の記録の公開範囲を確かめ直しているため、確認待ちのものは返していない"
ex("resolve.source-pending", "resolve", "元の会話の公開範囲が変わったと知っていて、まだ確かめられない。AIには前の値で返さず unavailable にする", [kref("K2")],
   {"items": [{"ref": kref("K2"), "status": "unavailable", "note": PENDING_NOTE}]}, who="K", session=START,
   warnings=[("stale_source", "変化を、まだ読み終えていない。ACZの記録の公開範囲と変化は、" + at(80) + " に確かめたもので答えた。" + PENDING_NOTE)])
k1 = K["K1"]
k1_detail = {
    "kind": k1["kind"], "applies_when": k1["applies_when"], "not_when": k1["not_when"], "env_note": k1["env_note"], "exceptions": k1["exceptions"],
    "checked_scope": k1["checked_scope"], "body": k1["body"], "works": k1["works"], "topics": k1["topics"], "cues": k1["cues"], "support": k1["support"],
    "impact": k1["impact"], "marks": k1["marks"], "relations": [{"kind": "supersedes", "ref": kref("K4")}], "evidence_counts": counts("K1"),
    "created_by": wmh(k1["by"]), "created_at": k1["created"]}
ex("resolve.internal", "resolve", "内部の異常", [kref("K1")], error=err("internal", "内部の異常。結果を作れなかった"), who="K", session=START)
ex("resolve.lost-version", "resolve", "控えから戻して失われた版。中身と一緒に値も失われたので、題も値も返さない。使う側は、前に確かめた値を使う", [kref("K7", 4), kref("K7")], {"items": [
   {"ref": kref("K7", 4), "status": "lost", "note": "控えから戻したときに失われた。今の版は第3版"}, k_item("K7")]}, who="K", session=START)
ex("show.knowledge", "show", "知識の全体", [kref("K1")], {"items": [k_item("K1", detail=k1_detail)]}, who="K", session=START)
ex("show.index-source-pending", "show", "index で読むとき、確認待ちの1件だけを前の値なしの unavailable とし、ほかの対象は今までどおり返す", [kref("K2"), kref("K1")],
   {"items": [{"ref": kref("K2"), "status": "unavailable", "note": PENDING_NOTE}, k_item("K1", detail=k1_detail)]}, who="X", reader="index",
   warnings=[("stale_source", PENDING_NOTE)])
ex("show.superseded", "show", "置き換えられた知識。当時の本文と、置き換え先を返す", [kref("K4")], {"items": [k_item("K4", detail={
    "kind": "method", "applies_when": K["K4"]["applies_when"], "not_when": K["K4"]["not_when"], "env_note": "", "exceptions": [], "checked_scope": K["K4"]["checked_scope"],
    "body": K["K4"]["body"], "works": K["K4"]["works"], "topics": K["K4"]["topics"], "cues": [], "support": "confirmed", "impact": "normal", "marks": [],
    "relations": [], "evidence_counts": {}, "created_by": wmh("K"), "created_at": K["K4"]["created"]})]}, who="K", session=START)
e1 = E["E1"]
e1_detail = {"body": e1["body"], "refs": e1["refs"], "source": e1["source"], "created_by": wmh("K"), "created_at": at(91), "used_in": None, "dropped_reason": None}
ex("show.value-file-failed", "show", "会話の値のファイルに書き足せない。制限のないものだけを返す", [eref("E1"), kref("K5")], {"items": [item(eref("E1"), "回転した写真で、日付が読めないことがある", None,
   "unhandled", None, None, 1, at(91), detail=e1_detail), {"ref": kref("K5"), "status": "unavailable"}]}, who="K", session=START, failed=True,
   warnings=[("value_file_failed", "会話の値のファイルに書き足せない。制限のあるものは返さない")])
ex("show.entry", "show", "投入の全体。まだ変更案に使われていない", [eref("E1")], {"items": [item(eref("E1"), "回転した写真で、日付が読めないことがある", None, "unhandled", None, None, 1,
   at(91), detail=e1_detail)]}, who="L", session=START)
new = lambda name: "kbp:entry/" + ulid("new-" + name, NOW)


def veiled(reference, title, hides, **more):
    """読める投入の中で、送れない参照を伏せたもの。"""
    detail = {"body": title + "。", "refs": [], "source": None, "created_by": wmh("K"), "created_at": at(NOW), "used_in": None, "dropped_reason": None}
    return {"items": [item(reference, title, None, "unhandled", None, None, 1, at(NOW), hidden=hides, detail=dict(detail, **more))]}


ex("show.hidden-refs", "show", "挙げた二つのうち、送れない知識の参照だけを省き、件の hidden に項目の名前を示す。旧い参照は、送れるかをKBPが知らないので返す", [new("f")],
   veiled(new("f"), "撮影日のない写真がある", ["refs"], refs=["wp:goal/g-1"]), who="L", reader="ai:codex", session=START)
ex("show.hidden-thread", "show", "担当のない会話が書いた投入。後からその会話を送れなくしたので、発端だけでなく、書いた人も伏せる", [new("g")],
   veiled(new("g"), "一覧の色分けは、三つまでが見やすい", ["source", "created_by"], created_by=None), who="L", reader="ai:codex", session=START)
ex("show.tool", "show", "道具の台帳", [sref("S2")], {"items": [item(sref("S2"), s2["title"], s2["summary"], s2["state"], 2, 2, None, at(6), detail={
    "class": "tool", "place": s2["place"], "caution": s2["caution"], "terms": s2["terms"], "own": False, "version_check": s2["version_check"], "toc": [], "files": []})]},
   who="K", session=START)

# ---- 読む：検索 ----
def thing(key):
    """探すものの、題、見出し、ほかの文（7章「探す文」）。"""
    if key in K:
        k = K[key]
        return dict(key=key, ref=kref(key), ai=k["ai"], updated=k["updated"], title=k["title"], heads=k["topics"],
                    texts=[k["summary"], *k["cues"], k["applies_when"], *k["exceptions"], k["body"]])
    if key in DOCS:
        d = DOCS[key]
        return dict(key=key, ref=d["ref"], ai=d["ai"], updated=d["updated"], title=d["title"], heads=[h for h, _ in d["sections"]], texts=[t for _, t in d["sections"]])
    s = S[key]
    if s["kind"] == "archive":
        return dict(key=key, ref=sref(key), ai=s["ai"], updated=at(s["minute"]), title=s["title"], heads=[], texts=[t for _, t in s["sections"]])
    toc = [h for h, _ in s["toc"]]
    return dict(key=key, ref=sref(key), ai=s["ai"], updated=at(s["minute"]), title=s["title"], heads=toc, texts=[s["summary"], s["caution"] or ""])


def found(key, query):
    """当たったものの見出しと、当たった所。大きさは、その参照を段3で開いたときの文の大きさ。"""
    if key in S and S[key]["kind"] != "archive":            # 節がないので、そのものを指す
        s = S[key]
        return dict(head_s(key), hit={"ref": sref(key), "heading": None, "excerpt": s["summary"], "bytes": size(s["summary"])})
    if key in S:
        spots = S[key]["sections"]
        n, excerpt = rules.hit(query, [(None, text) for _, text in spots])
        return dict(head_s(key), hit={"ref": sref(key, None, "#" + spots[n][0]), "heading": None, "excerpt": excerpt, "bytes": size(spots[n][1])})
    head, base = (head_d(key), DOCS[key]["ref"]) if key in DOCS else (head_k(key), kref(key))
    n, excerpt = rules.hit(query, sections(key))
    heading, text = sections(key)[n]
    return dict(head, hit={"ref": sec_ref(base, heading), "heading": heading, "excerpt": excerpt, "bytes": size(text)})


def ex_search(name, about, words, *flags, who="K", reader="ai:claude", session=START, indexed=96, no_index=False, warnings=(), **more):
    """例の世界を、設計の決まりのとおりに探す。no_index は、索引を読めない場面。"""
    option = lambda flag: flags[flags.index(flag) + 1] if flag in flags else None
    chosen, wanted = (option("--in") or "knowledge,documents,past").split(","), option("--class")
    broken, whole = more.get("failed", False), "--show-restricted" in flags
    harder = lambda v: v != ALLOW if broken else session is not None and stricter(session, v)
    live = [k for k, x in K.items() if not wanted and (x["state"] == "current" or "--all" in flags)]
    docs = [k for k, d in DOCS.items() if not no_index and (not wanted or d["cls"] == wanted)]
    held = [k for k, s in S.items() if (not wanted or s["kind"] == wanted) and not (no_index and s["kind"] == "archive")]
    columns = {"knowledge": live, "documents": [k for k in docs if not DOCS[k]["frozen"]] + [k for k in held if S[k]["kind"] != "archive"],
               "past": [k for k in docs if DOCS[k]["frozen"]] + [k for k in held if S[k]["kind"] == "archive"]}
    columns = {c: [x for x in map(thing, keys if c in chosen else []) if rules.readable(x["ai"], reader)] for c, keys in columns.items()}
    # 辞書は、読む相手に見える知識が使う対象の語だけ。会話を厳しくするものは使わない
    named = {t for k in K.values() if k["state"] == "current" and rules.readable(k["ai"], reader) and (whole or not harder(k["ai"])) for t in k["topics"]}
    typed = words
    words, partial, query, rows = rules.search(typed, {t: TOPICS[t] for t in named}, columns)
    assert all(len(x) <= 10 for x in rows.values()), name
    apart = lambda x: not whole and harder(x["ai"])
    shown = {c: group([found(x["key"], query) for x in xs if not apart(x)]) for c, xs in rows.items()}
    data = dict({"words": words, "partial": partial, "indexed_at": at(indexed)}, **shown, restricted=[{"ref": x["ref"], "ai": x["ai"]} for xs in rows.values() for x in xs if apart(x)])
    if session is None:
        warnings = [*warnings, *(("cite_source", "codex には送れない。この内容を元に書くときは、basis に挙げてください", x["ref"]) for xs in rows.values() for x in xs if x["ai"] != ALLOW)]
    ex(name, "search", about, [*typed, *flags], data, who=who, reader=reader, session=session, withheld=None, warnings=warnings, **more)


ex_search("search.ok", "三つの欄に分けて返す。会話がより厳しく制限されるものは、題を出さずに restricted に並べる", ["撮影日"])
ex_search("search.show-restricted", "制限のあるものも題を出す。会話の値のファイルに書き足され、この会話は codex に送れなくなる", ["撮影日"], "--show-restricted")
ex_search("search.already-limited", "会話が既に codex に送れないときは、同じ制限のものを普通に返す", ["預かった写真"], session=START + [{"ref": kref("K5"), "ai": NO_CODEX}])
ex_search("search.codex", "codex に送れないものだけに当たる語で探す。当たったことも、件数も示さない", ["預かった"], who="L", reader="ai:codex")
ex_search("search.no-value-file", "ACZを使わないとき。制限のあるものは題を出し、元にして書くなら挙げるよう知らせる", ["預かった写真"], session=None)
ex_search("search.partial", "すべての語を含むものがない。文を語に分け、多く含む順に返す", ["横向きの写真で撮影日がずれる原因"])
ex_search("search.all", "置き換え済みの知識も探す。state で、今のものではないと分かる", ["撮影日"], "--in", "knowledge", "--all")
ex_search("search.none", "見つからない", ["地図"])
ex_search("search.tool", "用途で道具を探す", ["日付"], "--class", "tool")
ex_search("search.stale", "読めない取り込み元がある。前の索引のまま答え、いつの時点かを示す", ["読み取り"], indexed=76,
          warnings=[("collection_unreadable", "写真整理アプリのフォルダを読めない。%s の索引で答えた" % at(76))])
ex_search("search.index-unavailable", "索引を読めない。知識と台帳の資料だけで答え、取り込み元の文書と写しを探していないことを知らせる", ["写真の中"], indexed=NOW, no_index=True,
          warnings=[{"code": "index_unavailable", "message": "索引を読めない。取り込み元の文書は探せていない", "next": ["sync"]}])
ex_search("search.value-file-unreadable", "会話の値のファイルが読めない。制限のあるものは、すべて参照だけに分ける", ["撮影日"], failed=True,
          warnings=[("value_file_failed", "会話の値のファイルを読めない。制限のあるものは、参照だけを返した")])
after = "10:" + hashlib.sha256("前の並び".encode("utf-8")).hexdigest()[:20]       # 件数と、そこまでに返した参照の並びの照合値
ex("search.resync", "search", "続きの位置が、並びが変わって使えなくなった", ["撮影日", "--in", "documents", "--after", after], error=err("resync", "続きの位置が、今の並びと合わない。初めから探してください",
   next=["search"]), who="K", session=START)
# どのパスも送れない取り込み元は、世界の表には置かない。ないときの返事と、一字も違わないことが、この例の中身のため
ex("search.collection-hidden", "search", "どのパスも codex に送れない取り込み元を、名指しして探す。あることを示さず、ないときと同じ文で断る", ["撮影日", "--collection", "預かりもの"],
   error=err("not_found", "その名前の取り込み元はない"), who="L", reader="ai:codex", session=START)
ex("search.unsupported", "search", "盲検の資料は、最小版では扱わない", ["撮影日", "--class", "dataset"], error=err("unsupported", "dataset は、この版では扱えない"), who="K", session=START)

# ---- 読む：照合 ----
TASK = {"title": "撮った日の読み取りを直す", "purpose": "回転した写真でも、日付を読めるようにする", "scope": "写真ファイルの読み取り"}
text = "\n".join(TASK.values())
# 会話の値のファイルを渡さないので、制限のあるものを返したことを、知らせで伝える
cite = ("cite_source", "codex には送れない。この内容を元に書くときは、basis に挙げてください", kref("K5"))
ex("match.ok", "match", "作業の始めに、ACZが題、目的、範囲を渡す。影響の大きいものが先に出る", [], matched(text, "ai:claude"), given=TASK, withheld=None, warnings=[cite])
ex("match.codex", "match", "同じ作業を codex に頼む。送れない知識は、あることも件数も示さない", [], matched(text, "ai:codex"), reader="ai:codex", given=TASK, withheld=None)
ex("match.conversation", "match", "作業の途中で、担当が照合する。見落とさないよう、制限のある知識も見出しを出し、会話が厳しくなることを知らせる", [], matched(text, "ai:claude"), given=TASK, who="K", session=START,
   withheld=None, warnings=[("conversation_stricter", "codex には送れない。この会話は、これから codex に送れなくなる", kref("K5"))])
ex("match.wmh-mismatch", "match", "WMHの約束の版が合わない。WMHは読まず、最後に確かめた値で答え、更新する製品を示す", [], matched(text, "ai:claude"), given=TASK, withheld=None, warnings=[
   ("product_mismatch", "wmh の約束は0.8で、この kbp（0.9）とつながらない。wmh を更新してください"), ("stale_source", "WMHを読めない。公開範囲は %s に確かめた値" % at(80)), cite])
none = {"title": "画面の色を選べるようにする", "purpose": "見やすい色で使えるようにする", "scope": "一覧の画面"}
ex("match.no-words", "match", "辞書の語を一つも拾えない。ないとは言い切らず、探し方を示す", [], matched("\n".join(none.values()), "ai:claude"), given=none, withheld=None,
   warnings=[("no_words", "対象の語を拾えなかった。search で探すか、topics で指定してください")])
more = {"title": "速さを測る準備", "topics": ["写真ファイル"], "works": ["migrate"]}
ex("match.given", "match", "作業の種類と対象を指定する。作業の途中で道具が変わったときにも使う", [], matched(more["title"], "ai:claude", topics=more["topics"], works=more["works"]),
   given=more, who="K", session=START, withheld=None)
ex("match.wmh-down", "match", "WMHに届かない。最後に確かめた値で返し、いつ確かめたかを示す", [], matched(text, "ai:claude"), given=TASK, withheld=None,
   warnings=[("stale_source", "WMHに届かない。公開範囲は %s に確かめた値" % at(80)), cite])
ex("match.empty", "match", "渡すものがない", [], error=err("invalid_input", "題、目的、範囲、語のどれかが要る", missing=[{"field": "title", "message": "照合する文がない"}]), given={})

# ---- 読む：段ごと ----
ex("open.level1", "open", "見出しだけ", [kref("K1"), "--level", "1"], {"level": 1, "heading": head_k("K1"), "parts": [],
   "next": [{"level": 2, "ref": kref("K1"), "label": "要点", "bytes": size(level2("K1")["parts"])}]}, who="K", session=START)
ex("open.level2", "open", "条件と例外の全文、目次、根拠の件数", [kref("K1")], level2("K1"), who="K", session=START)
h3, t3 = sections("K1")[1]
ex("open.level3", "open", "指定した節の本文", [sec_ref(kref("K1"), h3), "--level", "3"], {"level": 3, "heading": head_k("K1"), "parts": [part("section", t3, ref=sec_ref(kref("K1"), h3))],
   "next": [{"level": 4, "ref": kref("K1"), "label": "根拠 4件", "bytes": size([ev(r, None) for r in k1["evidence"]])}]}, who="K", session=START)
for reader, who, name, about, more_args in (
        ("ai:claude", "K", "open.level4", "根拠と抜粋。会話の値より厳しい根拠は、参照だけを restricted に分ける", []),
        ("ai:claude", "K", "open.level4-show-restricted", "分けた根拠も出す。会話の値のファイルに書き足され、この会話は codex に送れなくなる", ["--show-restricted"]),
        ("ai:codex", "L", "open.level4-codex", "送れない根拠は、そのリンクだけを伏せ、件数を withheld に示す", [])):
    sent = [ev(r, reader) for r in k1["evidence"] if rules.readable(r[6], reader)]
    apart = [] if more_args else [r for r in sent if stricter(START, r["ai"])]
    rows = [r for r in sent if r not in apart]
    ex(name, "open", about, [kref("K1"), "--level", "4"] + more_args, {"level": 4, "heading": head_k("K1"), "parts": [part("evidence", items=rows)], "next": [
        {"level": 5, "ref": r["ref"], "label": "原本", "bytes": None} for r in rows], "restricted": [{"ref": r["ref"], "ai": r["ai"]} for r in apart]},
       who=who, reader=reader, session=START, withheld=len(k1["evidence"]) - len(sent))
hidden_ev = [dict(ev(r, "ai:claude"), excerpt=None, hidden=["excerpt"]) for r in K["K2"]["evidence"]]
ex("open.level4-excerpt-pending", "open", "消去の通知を受けた根拠の原本を確かめ直している間は、抜粋を伏せて stale_source で知らせる", [kref("K2"), "--level", "4"],
   {"level": 4, "heading": head_k("K2"), "parts": [part("evidence", items=hidden_ev)], "next": [
       {"level": 5, "ref": r["ref"], "label": "原本", "bytes": None} for r in hidden_ev], "restricted": []},
   who="K", reader="ai:claude", session=START,
   warnings=[("stale_source", "変化を、まだ読み終えていない。ACZの記録の公開範囲と変化は、" + at(80) + " に確かめたもので答えた。抜粋は原本を確かめ直している途中なので、一時的に伏せている")])
g_sec = sections("G1")
ex("open.level5-git", "open", "Gitの文書の該当箇所と、その前後", [sec_ref(G1, "元の写真"), "--level", "5"], {"level": 5, "heading": head_d("G1"), "parts": [
    part("section", g_sec[2][1], ref=sec_ref(G1, "元の写真")), part("before", g_sec[1][1], ref=sec_ref(G1, "読み取りの順"))],
   "next": [{"level": 5, "ref": G1, "label": "全体（--all）", "bytes": size(written("G1"))}]}, who="K", session=START)
r4 = DOCS["R4"]["ref"]
ex("open.wmh-copy", "open", "WMHの文書の目次と本文は、索引の写しから返す", [DOCS["N1"]["ref"], "--level", "3"], {"level": 3, "heading": head_d("N1"), "parts": [
    part("section", sections("N1")[0][1], ref=sec_ref(DOCS["N1"]["ref"], sections("N1")[0][0]))], "next": [
    {"level": 5, "ref": DOCS["N1"]["ref"], "label": "原本（WMH）", "bytes": None}]}, who="K", session=START)
ex("open.level5-wmh", "open", "原本がWMHにある。参照だけを返し、呼んだ側が開く", [r4, "--level", "5"], {"level": 5, "heading": head_d("R4"), "parts": [], "next": [],
   "owner": {"product": "wmh", "ref": r4, "command": "show"}}, who="K", session=START)
o1 = DOCS["O1"]["ref"]
ex("open.frozen", "open", "凍結したリポジトリの、本線にない文書。枝の名前と、ほかの版の数が分かる", [o1], {"level": 2, "heading": head_d("O1"), "parts": [
    part("toc", items=[{"heading": h, "ref": sec_ref(o1, h), "bytes": size(t)} for h, t in sections("O1")])], "next": [
    {"level": 3, "ref": sec_ref(o1, h), "label": h, "bytes": size(t)} for h, t in sections("O1")]}, who="K", session=START)
spot, talk = S["S4"]["sections"][1]
line = sref("S4", 1, "#" + spot)
ex("open.old-ref", "open", "旧い会話の参照から、写しの該当箇所を開く", [AD, "--level", "3"], {"level": 3, "heading": head_s("S4"), "parts": [part("section", talk, ref=line)], "next": [
    {"level": 2, "ref": sref("S4"), "label": "会話の目次", "bytes": None}], "old_ref": AD}, who="K", session=START)
AD2 = "ad:thread/0a1b2c3d4e5f#seq=11770..11770"
ex("open.old-ref-no-talk", "open", "番号がツールの結果を指している。前後の発言を返し、そのことを知らせる", [AD2, "--level", "3"], {"level": 3, "heading": head_s("S4"), "parts": [
    part("section", talk, ref=line)], "next": [], "old_ref": AD2}, who="K", session=START, warnings=[("not_in_archive", "11770 は発言ではなく、写しにない。前の発言を返した", AD2)])
ex("open.reread-pending", "open", "変わったと知っているWMHの文書を、WMHに届かず、まだ読み直せていない。ないのではなく、今は返せない", [wmh("N1", 2)], error=err("unavailable",
   "読み直し終えていない。WMHに届くようになってから開き直すか、wmh show " + wmh("N1", 2) + " で開ける。相手が控えから戻った後なら、sync も要る", next=["open", "sync"]), who="K", session=START)
ex("open.not-found", "open", "存在しない", [UNKNOWN], error=err("not_found", "見つからない"), who="K", session=START)
ex("open.lost-version", "open", "控えから戻して失われた版", [kref("K7", 4)], error=err("not_found", "控えから戻したときに失われた版。今の版は第3版", rule="KBP-33", refs=[kref("K7", 4)], next=["open"]),
   who="K", session=START)
ex("open.reader-changed", "open", "codex の担当が、引数で claude を名乗った", [kref("K5"), "--for", "ai:claude"], error=err("not_permitted", "読む相手は ai:codex として渡されている。引数では、ほかの相手に替えられない",
   rule="KBP-35"), who="L", reader="ai:codex", session=START)
ex("open.withheld", "open", "読む相手に送れない", [kref("K5")], error=err("withheld", "codex には送れない", rule="KBP-11", refs=[kref("K5")]), who="L", reader="ai:codex", session=START)
ex("open.value-file-failed", "open", "会話の値のファイルに書き足せない。制限のあるものは返さない", [kref("K5")], error=err("unavailable",
   "会話の値のファイルに書き足せないため、制限のある内容は返せない", rule="KBP-28", refs=[kref("K5")]), who="K", session=START)


# ---- 読む：逆引き ----
def link_rows(target):
    """この参照に結んだものを、結び方ごとに1行にする。リンクだけが送れないこともあるので、値はリンクと合わせる。"""
    rows = []

    def add(ref, title, state, role, to, ai, excerpt=None, impact=None, link_ai=ALLOW):
        got = rules.link_match(target, to)
        if got:
            rows.append({"ref": ref, "role": role, "title": title, "state": state, "to": to, "match": got[0], "other_version": got[1], "impact": impact,
                         "excerpt_bytes": size(excerpt) if excerpt else 0, "ai": rules.combine([ai, link_ai]), "external": "none"})
    for key, k in K.items():
        for r in k["evidence"]:
            add(kref(key), k["title"], k["state"], r[2], r[1], k["ai"], r[4], k["impact"], r[6])
        for b in k["basis"]:
            add(kref(key), k["title"], k["state"], "basis", b, k["ai"], None, k["impact"])
    for key, p in P.items():
        for r in p["evidence"]:
            add(pref(key), p["title"], p["state"], r[2], r[1], p["ai"], r[4], None, r[6])
        for b in p["basis"]:
            add(pref(key), p["title"], p["state"], "basis", kref(b, p["base"]) if b in K else b, p["ai"])
        for s in [p["source"]] + [d["source"] for d in p["decisions"]]:
            if s:
                add(pref(key), p["title"], p["state"], "source", s, p["ai"])
    for key, e in E.items():
        for role, tos in (("basis", e["basis"]), ("source", [e["source"]])):
            for to in tos:
                add(eref(key), e["title"], e["state"], role, to, e["ai"])
    return sorted(rows, key=lambda r: (r["other_version"], r["ref"], r["role"]))


def linked(targets, reader, session=None):
    """返す data と、送れずに省いた件数"""
    results, dropped = [], 0
    for target in targets:
        rows = link_rows(target)
        sent = [r for r in rows if rules.readable(r["ai"], reader)]
        apart = [r for r in sent if session and stricter(session, r["ai"])]
        dropped += len(rows) - len(sent)
        results.append({"ref": target, "items": [r for r in sent if r not in apart], "restricted": [dict(x) for x in {(r["ref"], json.dumps(r["ai"])): {"ref": r["ref"], "ai": r["ai"]} for r in apart}.values()]})
    return {"results": results}, dropped


def ex_links(name, about, targets, who, reader="ai:claude", session=START):
    data, dropped = linked(targets, reader, session)
    ex(name, "links", about, targets, data, who=who, reader=reader, session=session, withheld=dropped)


ex_links("links.ok", "この報告を根拠にしている知識。根拠と、本文の元の、結び方ごとに1行で返す", [wmh("R2"), wmh("R4")], "K")
ex_links("links.thread", "会話を消す前に、結んだものと、抜粋の残る知識を確かめる。箇所を省くと、会話の全部を調べる", [thread("K")], "U", "human", None)
ex_links("links.range", "箇所を付けると、範囲が重なるものだけを返す。そのTurnの発言を受けて書いた投入と変更案は、source で分かる", [thread("K", "12-13"), thread("K", 17), thread("K", "1-5")], "L")
ex_links("links.other-version", "違う版へのリンクも、印を付けて返す", [wmh("N1", 1)], "K")
ex_links("links.restricted", "会話の値より厳しいものは、参照だけを分ける。リンクだけに制限があるときも同じ", [wmh("N3", 1)], "K")
ex_links("links.commit", "パスのないGitの参照で引く。コミットの全体に結んだものだけを返し、ファイルごとのものは混ぜない", [commit], "U", "human", None)
ex_links("links.codex", "読める知識に、送れない変更案が結び付いている。件数だけを withheld に示す", [kref("K1")], "L", "ai:codex")
ex("links.withheld", "links", "送れない文書を渡した。使われているかが分かるので、件数も返さない", [wmh("N3", 1)], error=err("withheld", "codex には送れない", rule="KBP-11", refs=[wmh("N3", 1)]), who="L", reader="ai:codex", session=START)


# ---- 読む：変化（WMHと同じ形） ----
VALUE = dict({kref(k): v["ai"] for k, v in K.items()}, **{pref(k): v["ai"] for k, v in P.items()}, **{eref(k): v["ai"] for k, v in E.items()})
place = lambda n: "%s:%d" % (GENERATION, n)


def ex_changes(name, about, after=None, types=None, limit=None, wait=None, who="X", reader="index", session=None):
    rows = [e for e in EVENTS if after is not None and e[0] > after and (not types or e[2] in types)]
    sent = rows[:limit] if limit else rows
    shown = [e for e in sent if reader in ("human", "index") or rules.readable(VALUE[e[1]], reader)]
    last = sent[-1][0] if limit and len(sent) < len(rows) else EVENTS[-1][0]
    args = (["--after", place(after)] if after is not None else []) + (["--type", ",".join(types)] if types else []) + (["--limit", str(limit)] if limit else []) + (["--wait", str(wait)] if wait else [])
    ex(name, "changes", about, args, {"position": place(last), "items": [{"ref": r, "type": t, "source": s, "actor": wmh(a), "op": ulid("op-event-%d" % n, m), "at": at(m)} for n, r, t, s, a, m in shown]},
       who=who, reader=reader, session=session, limited=len(rows) - len(sent), withheld=None if types else len(sent) - len(shown), nxt=place(last) if len(sent) < len(rows) else None)


ex_changes("changes.start", "今の位置だけを知る。渡した知識の全体を読み直す前に呼ぶ")
ex_changes("changes.ok", "位置の後に変わったもの。変更案の状態、公開範囲、消した。題と要点は含めない。source は、変更案を書いた会話", 107)
ex_changes("changes.visibility", "AIに渡す直前に、公開範囲と消去だけを読む。どこにも送れなくなったものも、参照は返す", 107, types=["visibility", "redacted"])
ex_changes("changes.more", "上限で切れたとき。position は返した所まで。limited が0になるまで、その位置から続ける", 107, limit=2)
ex_changes("changes.withdrawn", "代わりに記録された採用と、その取り消し。1件ずつ出る。op を proposal show の decisions と比べれば、同じ知らせを二度届けない", 105, types=["state"], limit=2)
ex_changes("changes.agent", "読む相手がAIのとき。見せられないものは、件数だけを withheld に示す", 107, who="K", reader="ai:claude", session=START)
ex_changes("changes.wait-timeout", "待っても変化がなかったとき", 112, wait=30)
ex("changes.resync", "changes", "控えから戻した後。渡した知識を、すべて読み直す", ["--after", ulid("kbp-generation-0") + ":96"], error=err("resync", "渡された位置は、控えから戻す前のもの。全体を読み直してください", next=["resolve", "changes"]),
   who="X", reader="index")

ex("changes.after-restore", "changes", "控えから戻した後に、初めから読む。控えの後に作って、消したものと厳しくしたものは、もう開けないが、参照だけが出る",
   ["--after", ulid("kbp-generation-2", NOW) + ":0", "--type", "redacted,visibility"], {"position": ulid("kbp-generation-2", NOW) + ":114", "items": [
       {"ref": "kbp:knowledge/" + ulid("lost-knowledge-1", NOW) + "@1", "type": "redacted", "source": None, "actor": wmh("U"), "op": ulid("op-lost-1", NOW), "at": at(NOW)},
       {"ref": "kbp:knowledge/" + ulid("lost-knowledge-2", NOW) + "@1", "type": "visibility", "source": None, "actor": wmh("U"), "op": ulid("op-lost-2", NOW), "at": at(NOW)}]}, who="X", reader="index", withheld=None)

# ---- 変える：公開範囲 ----
def tightened(root, new, reader):
    """厳しくしたものと、それを直接か間接に元にしたもの。読む相手に見せられなかったものは、件数だけにする。"""
    nodes = dict(K, **P, **E)
    before = {n: x["ai"] for n, x in nodes.items()}
    after = rules.after_change({n: x["basis"] for n, x in nodes.items()}, before, root, new)
    names = [root] + sorted(n for n in nodes if n != root and after[n] != before[n])
    row = lambda n: changed(kref(n), K[n]["state"], K[n]["version"], K[n]["rev"] + 1, ai=after[n]) if n in K else changed(pref(n), P[n]["state"], P[n]["version"], P[n]["rev"] + 1, ai=after[n]) \
        if n in P else changed(eref(n), E[n]["state"], None, 2, ai=after[n])
    shown = [n for n in names if rules.readable(before[n], reader)]
    return [row(n) for n in shown], len(names) - len(shown)


every = lambda key: kref(key).split("@")[0]          # 版を省くと、すべての版に効く
items, _ = tightened("K1", NO_CODEX, "ai:claude")
ex("visibility.ok", "visibility", "知識のすべての版を厳しくする。それを元にした変更案にも伝わり、変わったものをすべて返す。題は付けない", [every("K1")], {"items": items}, who="L", session=START,
   given={"ai": NO_CODEX, "reason": "例外の書き方に、外へ出さない写真の話が入っている"})
items, dropped = tightened("K1", NO_AGY, "ai:codex")
ex("visibility.codex", "visibility", "codex の担当が厳しくする。変わったもののうち、codex に見せられないものは件数だけにする", [every("K1")], {"items": items}, who="L", reader="ai:codex", session=START, withheld=dropped,
   given={"ai": NO_AGY})
items, _ = tightened("K3", DENY, "ai:claude")
ex("visibility.high-impact", "visibility", "影響の大きい知識を伏せた。元に戻すかを利用者に尋ねる変更案ができる", [every("K3")], {"items": items + [
   changed("kbp:proposal/%s@1" % ulid("new-restore", NOW), "open", 1, 1, True, DENY)]}, who="L", session=START, given={"ai": DENY, "reason": "送れない資料に基づくと分かった"},
   warnings=[("restore_proposed", "影響が「大」のため、元に戻すかを利用者に尋ねる", kref("K3"))])
items, _ = tightened("K2", NO_CODEX, "ai:claude")
ex("visibility.note-failed", "visibility", "控えの後の記録を書けない。厳しくすることは止めず、知らせて、次の操作で足す", [every("K2")], {"items": items}, who="L", session=START, given={"ai": NO_CODEX},
   warnings=[("backup_note_failed", "控えの後の記録を書けなかった。次の操作で足す。その前にDBが壊れると、戻したときに緩む")])
ex("visibility.source", "visibility", "版が2つある資料を、版を省いて厳しくする。版1にも効き、版1を元にした知識があれば伝わる。返事では、今の版の1件にまとめる", [sref("S2").split("@")[0]],
   {"items": [changed(sref("S2"), "available", 2, None, ai=NO_CODEX)]}, who="L", session=START, given={"ai": NO_CODEX})
ex("visibility.loosen-agent", "visibility", "エージェントが、公開範囲を緩めようとした", [kref("K5")], error=err("needs_person", "公開範囲を緩められるのは、人が本人として行うときだけ", rule="KBP-7", refs=[kref("K5")],
   next=["proposal add"]), who="K", session=START, given={"ai": ALLOW})
ex("visibility.loosen-knowledge", "visibility", "知識は、本人でもこの操作では緩められない。変更案で行う", [kref("K5")], error=err("blocked", "知識の公開範囲を緩めるときは、変更案で理由を残す", rule="KBP-7",
   refs=[kref("K5")], next=["proposal add"]), who="U", reader="human", given={"ai": ALLOW})

# ---- 変える：投入 ----
memo = {"body": "回転した3枚で、日付の場所が違った。回転する前の記録を読むと合う。", "refs": [thread("K", 17)], "basis": [thread("K", 17)]}
ex("capture.ok", "capture", "気づきを投入する", [], {"items": [changed(new("a"), "unhandled", None, 1, True, ALLOW)]}, who="K", session=START, given=memo)
ex("capture.thread", "capture", "担当のない会話からの投入。この会話は、WMHとACZの例には出てこない", [], {"items": [changed(new("b"), "unhandled", None, 1, True, ALLOW)]}, who=thread("Z"), session=START,
   given={"body": "一覧の色分けは、三つまでが見やすかった。"})
lim = START + [{"ref": kref("K5"), "ai": NO_CODEX}]
ex("capture.conversation-value", "capture", "制限のある知識を読んだ後の投入。元に挙げていなくても、会話の値より緩くならない", [], {"items": [changed(new("c"), "unhandled", None, 1, True,
   rules.write_value(ALLOW, [], lim))]}, who="K", session=lim, given={"body": "試す場所を分けると、手元の一覧に混ざらない。"},
   warnings=[("stricter_applied", "会話で読んだものに合わせ、codex に送れない値にした")])
ex("capture.no-actor", "capture", "操作する人の指定がない", [], error=err("invalid_input", "操作する人の指定がない", missing=[{"field": "as", "message": "--as か KBP_ACTOR が要る"}]), given=memo)
ex("capture.commit", "capture", "本文の元に、コミットの全体を挙げた。どのファイルかが決まらないので、取り込み元で最も厳しい値にする", [], {"items": [changed(new("d"), "unhandled", None, 1, True,
   rules.write_value(ALLOW, [whole], START))]}, who="K", session=START, given={"body": "撮影日を読む順を決めた変更で、並べ替えの見直しも要ると分かった。", "basis": [commit]},
   warnings=[("stricter_applied", "元にしたコミットのリポジトリに、codex に送れない文書がある。codex に送れない値にした", commit)])
ex("capture.secret", "capture", "秘密らしい文字列がある。場所だけを知らせる", [], error=err("blocked", "body の1行目に、鍵の形をした文字列がある。消すか、秘密ではないと確かめてください", rule="KBP-30",
   next=["capture --secret-checked"]), who="K", session=START, given={"body": "（鍵を含む本文）"})
ex("capture.op-mismatch", "capture", "同じ操作IDで、内容が違う", [], error=err("op_mismatch", "この操作IDは、別の内容で使われている", rule="KBP-5"), who="K", session=START, given=memo)
ex("capture.value-file-unreadable", "capture", "会話の値のファイルが読めない。書くものの値を決められないので、エージェントの書き込みを断る", [], error=err("unavailable", "会話の値のファイルを読めない", rule="KBP-29"), who="K",
   session=START, given=memo)
# 担当は、変更のたびにWMHに尋ねる（約束の3章）。newcomer は、WMHの例 actor-add.ok で登録した「実装担当2」
nobody, newcomer = "wmh:actor/" + ulid("nobody", 7), "wmh:actor/" + ulid("new-k2", NOW)
ex("capture.actor-unknown", "capture", "操作する人が、WMHにいない", [], error=err("not_found", "その担当はいない"), who=nobody, given=memo)
ex("capture.actor-retired", "capture", "操作する人が、WMHで活動を終えている（actor-edit.retire の後）", [], error=err("not_permitted", "活動を終えた担当は、変更できない"), who="K", given=memo)
ex("capture.actor-unverified", "capture", "WMHに尋ねられない間の、KBPがまだ確かめていない担当。WMHが戻れば、同じ操作IDで通る", [], error=err("unavailable",
   "担当の種別を、WMHで確かめられない。WMHに届かない。同じ操作IDで、後から送り直せる", next=["capture --op " + ulid("op-capture.actor-unverified", NOW)]), who=newcomer, given=memo)
older = "WMHと約束の版が合わないので、担当を確かめられない。WMH を更新する"
ex("capture.wmh-mismatch", "capture", "WMHの約束の版が合わない間の、KBPがまだ確かめていない担当。送り直しても通らないので、unavailable とは分ける", [], error=err("unsupported",
   older), who=newcomer, given=memo)
ex("capture.actor-remembered", "capture", "WMHに尋ねられない間の、前に確かめた担当。覚えている状態で決めて、受け付ける", [], {"items": [changed(new("e"), "unhandled", None, 1, True, ALLOW)]},
   who="K", session=START, given=memo, warnings=[("stale_source", "WMHに届かない。操作する人は、%s に確かめた状態で決めた" % at(80))])
ex("capture.busy", "capture", "混み合っている。ほかの変更、控え、控えから戻す操作のどれかが行われている", [], error=err("busy", "ほかの操作が書き込んでいる。同じ操作IDでやり直してください"), who="K", session=START, given=memo)

# ---- 変える：変更案 ----
ex("inbox.person", "inbox", "利用者だけが決める変更案と、まだ確かめていない代理の記録。一つ目は、公開範囲を緩めるもの。三つ目は、エージェントが伏せた影響の大きい知識を、元に戻すかどうか", [], {"items": [
    inbox_item("P12"), inbox_item("P2"), inbox_item("P4"), proxy_item("P7"), proxy_item("P8")]}, who="U", reader="human")
ex("proposal-show.person", "proposal show", "利用者が、採否を決める前に中身を見る", [pref("P2")], proposal("P2"), who="U", reader="human")
ex("proposal-show.agent", "proposal show", "確認するエージェントが、根拠と機械検査の結果を見る", [pref("P1")], proposal("P1", ["K2"]), who="L", session=START)
ex("proposal-show.stale", "proposal show", "対象の知識が先に改訂されている。直さないと採用できない", [pref("P6")], proposal("P6"), who="L", session=START)
ex("proposal-show.withdrawn", "proposal show", "代わりに記録された採用を、利用者が取り消した。理由と、取り消した操作のIDが withdrawn に付く。op は、changes の op と同じ値", [pref("P10")], proposal("P10"), who="K", session=START)
ex("proposal-show.commit-evidence", "proposal show", "コミットの全体を根拠にした変更案。該当箇所がないので、抜粋は null、照合の深さは unchecked になる", [pref("P11")], proposal("P11"), who="K", session=START)
hidden = proposal("P3")
hidden["decisions"][0]["reason"] = None
ex("proposal-show.hidden-reason", "proposal show", "差し戻しの理由だけが codex に送れない。変更案は返し、伏せた項目の名前を示す", [pref("P3")], dict(hidden, hidden=["decisions.0.reason"]), who="L",
   reader="ai:codex", session=START)
as_screen = ["--channel", "screen"]
ex("proposal-accept.person", "proposal accept", "利用者が、影響の大きい知識の廃止を採用する", [pref("P2"), "--expect", "2"] + as_screen, {"items": [
    changed(pref("P2"), "accepted", 2, 3), changed(kref("K3"), "retired", 1, 4)]}, who="U", reader="human", given={"note": "仕組みで止まることを確かめた"})
ex("proposal-accept.restore", "proposal accept", "伏せられた知識を、元の公開範囲に戻す", [pref("P4"), "--expect", "1"] + as_screen, {"items": [
    changed(pref("P4"), "accepted", 1, 2), changed(kref("K6"), "current", 1, 5, ai=ALLOW)]}, who="U", reader="human", given={})
ex("proposal-accept.agent", "proposal accept", "別のエージェントが、改訂を採用する。新しい版ができる", [pref("P1"), "--expect", "1"], {"items": [
    changed(pref("P1"), "accepted", 1, 2), changed(kref("K1", 3), "current", 3, 7, ai=ALLOW)]}, who="L", session=START, given={"note": "3枚の結果と合う"})
ex("proposal-accept.needs-person", "proposal accept", "人だけが決める変更を、エージェントが採用しようとした", [pref("P2"), "--expect", "2"], error=err("needs_person",
   "影響が「大」の知識の廃止は、利用者が本人として決める", rule="KBP-7", refs=[kref("K3")], next=["inbox"]), who="K", session=START, given={})
ex("proposal-accept.own", "proposal accept", "自分が書いた変更案を採用しようとした", [pref("P1"), "--expect", "1"], error=err("not_permitted", "自分が書いた変更案は採用できない", rule="KBP-6",
   refs=[pref("P1")]), who="K", session=START, given={})
said = ["--decided-by", wmh("U"), "--source", thread("L", 21)]
ex("proposal-accept.by-proxy", "proposal accept", "利用者が会話で採ると答えた。担当が代わりに記録する", [pref("P2"), "--expect", "2"] + said, {"items": [
    changed(pref("P2"), "accepted", 2, 3), changed(kref("K3"), "retired", 1, 4)]}, who="L", session=START, given={},
   warnings=[("proxy_unreviewed", "代理の記録。利用者が確かめるまで「未確認」と示す", pref("P2"))])
ex("proposal-accept.withheld", "proposal accept", "送れない変更案。何の変更案か、どの知識が対象かは示さない", [pref("P4"), "--expect", "1"] + said, error=err("withheld", "claude には送れない", rule="KBP-11",
   refs=[pref("P4")]), who="L", session=START, given={})
ex("proposal-accept.proxy-loosen", "proposal accept", "公開範囲を緩める変更は、代わりに記録できない", [pref("P12"), "--expect", "1"] + said, error=err("needs_person",
   "公開範囲を緩める変更は、利用者が画面かコマンドで決める", rule="KBP-7", refs=[kref("K5")], next=["inbox"]), who="L", session=START, given={})
ex("proposal-accept.proxy-no-source", "proposal accept", "代理の記録に、発端の発言がない", [pref("P2"), "--expect", "2", "--decided-by", wmh("U")], error=err("invalid_input",
   "代わりに記録するときは、利用者の発言への参照が要る", rule="KBP-31", missing=[{"field": "source", "message": "発端の発言"}]), who="L", session=START, given={})
ex("proposal-accept.proxy-for-agent", "proposal accept", "ほかのエージェントの判断を、代わりに記録しようとした", [pref("P1"), "--expect", "1", "--decided-by", wmh("L"), "--source", thread("K", 19)],
   error=err("not_permitted", "エージェントの判断は、本人だけが記録できる", rule="KBP-31"), who="K", session=START, given={})
ex("proposal-accept.conflict", "proposal accept", "見ていた後に、変更案が直されている", [pref("P2"), "--expect", "1"] + as_screen, error=err("conflict", "見ていた後に変わっている。読み直してください",
   rule="KBP-3", refs=[pref("P2")], next=["proposal show"]), who="U", reader="human", given={})
ex("proposal-accept.stale", "proposal accept", "対象の知識が、先に改訂されている", [pref("P6"), "--expect", "1"], error=err("conflict", "対象の知識は第2版に進んでいる。今の版に合わせて直してください",
   rule="KBP-3", refs=[kref("K1")], next=["proposal revise"]), who="K", session=START, given={})
ex("proposal-accept.examples", "proposal accept", "採用すると、ほかの知識の照合例が外れる", [pref("P1"), "--expect", "1"], error=err("blocked", "この変更で、通っていた照合例が1件外れる", rule="KBP-14",
   refs=[kref("K2")], missing=[{"field": "examples", "message": "「撮影日のない写真を数える」に、K2の知識が出なくなる"}], next=["proposal revise"]), who="L", session=START, given={})
ex("proposal-accept.examples-hidden", "proposal accept", "外れる照合例が、codex に送れない知識のもの。どの知識か、どんな例かは示さない", [pref("P1"), "--expect", "1"], error=err("blocked",
   "この変更で、通っていた照合例が外れる", rule="KBP-14", missing=[{"field": "examples", "message": "codex に送れない知識の例。人か、見られる担当に直してもらってください"}], next=["proposal return"]), who="L",
   reader="ai:codex", session=START, given={})
ex("proposal-accept.source-unknown", "proposal accept", "元にした資料の公開範囲を、今は確かめられない", [pref("P5"), "--expect", "1"], error=err("unavailable",
   "WMHに届かず、元にした報告の公開範囲を確かめられない。確かめられるまで採用を待つ", rule="KBP-8", refs=[wmh("R0")]), who="L", session=START, given={})
ex("proposal-return.ok", "proposal return", "理由を付けて差し戻す", [pref("P1"), "--expect", "1"], {"items": [changed(pref("P1"), "returned", 1, 2)]}, who="L", session=START,
   given={"reason": "3枚だけでは、ほかの形式でも成り立つか分からない"})
ex("proposal-return.no-reason", "proposal return", "理由がない", [pref("P1"), "--expect", "1"], error=err("invalid_input", "差し戻す理由がない", missing=[{"field": "reason",
   "message": "作成者が直せるように、理由が要る"}]), who="L", session=START, given={})
ex("proposal-reject.ok", "proposal reject", "利用者が、伏せたままにすると決める", [pref("P4"), "--expect", "1"] + as_screen, {"items": [changed(pref("P4"), "rejected", 1, 2)]}, who="U", reader="human",
   given={"reason": "位置の扱いは、外に出さない資料に基づくため"})
# 影響が「大」の K3 を、codex に送れなくした後にできた変更案。claude の担当は読める
restore = "kbp:proposal/" + ulid("restore-K3", NOW) + "@1"
ex("proposal-reject.proxy-hidden", "proposal reject", "K3を codex に送れなくした後、元に戻すかを尋ねる変更案を、エージェントが、利用者が却下したことにして残そうとした。差し戻しも同じ", [restore, "--expect", "1"] + said,
   error=err("needs_person", "伏せられた、影響が「大」の知識を元に戻すかは、利用者が画面かコマンドで決める", rule="KBP-7", refs=[kref("K3")], next=["inbox"]), who="L", session=START, given={"reason": "伏せたままでよいと聞いた"})
ex("proposal-reject.persons", "proposal reject", "人が書いた変更案を、エージェントが却下しようとした", [pref("P5"), "--expect", "1"], error=err("not_permitted",
   "人が書いた変更案は却下できない。差し戻しはできる", rule="KBP-7", refs=[pref("P5")], next=["proposal return"]), who="L", session=START, given={"reason": "似た知識がある"})

# ---- 変える：代理の記録を確かめる ----
rec7, rec8 = P["P7"]["decisions"][0]["record"], P["P8"]["decisions"][0]["record"]
ex("review.confirm", "review", "代理の記録を、自分の判断として認める", [], {"items": [changed(pref("P7"), "accepted", 1, 3)]}, who="U", reader="human", given={"items": [{"record": rec7, "action": "confirm"}]})
ex("review.cancel", "review", "代理の記録を取り消す。前の内容で新しい版を作り、変更案は差し戻しになる", [], {"items": [changed(pref("P7"), "returned", 1, 3),
    dict(changed(kref("K1", 3), "current", 3, 7, ai=ALLOW), restored_from=kref("K1", 1))]}, who="U", reader="human",
   given={"items": [{"record": rec7, "action": "cancel", "reason": "まだ決めていない"}]})
ex("review.cancel-later", "review", "採用の後に、ほかの改訂がある。戻さずに見直しの印を付ける", [], {"items": [changed(pref("P8"), "accepted", 1, 3), changed(kref("K7"), "current", 3, 6)]}, who="U",
   reader="human", given={"items": [{"record": rec8, "action": "cancel", "reason": "続け方は決めていない"}]},
   warnings=[("not_restored", "採用の後に改訂があるため、戻していない。見直しの印を付けた", kref("K7"))])
ex("review.agent", "review", "エージェントが、代理の記録を確かめたことにしようとした", [], error=err("needs_person", "代理の記録を確かめられるのは、判断したとされた本人だけ", rule="KBP-31"), who="K",
   session=START, given={"items": [{"record": rec7, "action": "confirm"}]})

ex("review.by-proxy", "review", "エージェントが、代理の記録を、本人が確かめたことにして残そうとした", said, error=err("needs_person", "代理の記録を確かめるのは、判断した本人が行う。代わりに記録できない", rule="KBP-31"), who="K",
   session=START, given={"items": [{"record": rec7, "action": "confirm"}]})

# ---- 変える：消去。後で足す：公開前の点検 ----
spots = [{"ref": eref("E1"), "field": "body", "count": 1}, {"ref": sref("S4", 1, "#line=16"), "field": "archive", "count": 1}]
outside = [{"kind": "backup_copy", "place": "外付けの保存場所", "at": at(40)}, {"kind": "original", "place": "廃止した製品のDBとその控え、写しを作ったフォルダ", "at": None},
           {"kind": "source", "place": E["E1"]["source"], "at": at(91)}]
ex("redact.look", "redact", "消す前に、同じ文字列のある所を一覧で見る。文字列は標準入力で渡す", ["--match", "-", "--dry-run"], {"found": spots, "erased": False, "pending": False,
   "backups_erased": 0, "outside": outside}, who="U", reader="human")
ex("redact.ok", "redact", "本文、写し、索引、KBPの控えから消す。ほかの場所のものと、その文章が書かれた会話は、一覧で知らせる", ["--match", "-", "--reason", "鍵を貼り付けていた"], {"found": spots, "erased": True, "pending": False,
   "backups_erased": 7, "outside": outside}, who="U", reader="human", warnings=[("revoke_secret", "AIに送った分は消えない。鍵そのものを無効にしてください")])
ex("redact.pending", "redact", "使用中で直せない控えがある。本文は消したが、残っている場所を remaining に示す。次の操作でやり直す", ["--match", "-", "--reason", "鍵を貼り付けていた"], {"found": spots, "erased": True, "pending": True,
   "backups_erased": 6, "outside": outside, "remaining": ["backups/kbp-20300401-0930.sqlite3"]}, who="U", reader="human", warnings=[("revoke_secret", "AIに送った分は消えない。鍵そのものを無効にしてください")])
ex("redact.count-needed", "redact", "短い文字列を、件数を確かめずに消そうとした。何も消さない", ["--match", "-", "--reason", "暗証の番号を書いていた"], error=err("blocked",
   "短い文字列なので、消す前に件数を確かめる。今は2件に当たる。--dry-run で見て、--count で渡す", rule="KBP-21", next=["redact --dry-run"]), who="U", reader="human")
ex("redact.op-mismatch", "redact", "消した後に、同じ文字列がまた書かれた。同じ操作IDで送り直しても、消さない", ["--match", "-", "--reason", "鍵を貼り付けていた"], error=err("op_mismatch",
   "この操作IDの消去は終わっている。同じ文字列が、その後にまた書かれている。消すなら、新しい操作IDで行う", rule="KBP-5"), who="U", reader="human")
ex("redact.agent", "redact", "エージェントが消そうとした", ["--match", "-", "--reason", "鍵らしい文字列"], error=err("needs_person", "本文を消せるのは、人が本人として行うときだけ", rule="KBP-2"), who="K", session=START)
ex("source-check.ok", "source check", "公開するファイルに、台帳の資料と同じものがないかを調べる（最小版の後）", [], {"checked": 2, "matches": [{"name": "docs/dates.pdf", "sha256": "a" * 64,
   "source": sref("S1"), "title": S["S1"]["title"], "class": "paper"}]}, who="K", given={"files": [{"name": "docs/dates.pdf", "sha256": "a" * 64, "bytes": 120000},
   {"name": "README.md", "sha256": "c" * 64, "bytes": 2100}]})

# ---- 初めの設定と控え（WMHと同じ形） ----
root = ["--data", "D:/cosmos"]
ex("init.ok", "init", "領域を作る。WMHを先に用意したときは、その管理者を最初の人にし、WMHを読むときに使う自動処理の担当も渡す。cosmos.toml には、同じ場所が書いてある", root, {"data_root": "D:/cosmos", "settings": "same", "admin": wmh("U")}, reader="human",
   given={"admin": wmh("U"), "automation": wmh("X")})
ex("init.alone", "init", "KBPだけを使う。名前だけの担当を作り、cosmos.toml がないので作る", root, {"data_root": "D:/cosmos", "settings": "created", "admin": "name:利用者"}, reader="human", given={"admin_name": "利用者"})
alone, auto = "name:利用者", "name:ACZの自動処理"
ex("actor-add.automation", "actor add", "KBPだけを使う領域で、利用者が、索引のために読む自動処理の担当を足す", [], {"items": [{"ref": auto, "state": "active", "version": None, "rev": None, "made": True}]}, who=alone, reader="human",
   given={"name": "ACZの自動処理", "kind": "automation"})
ex("actor-add.taken", "actor add", "同じ名前の担当がもういる", [], error=err("blocked", "同じ担当がもういる", rule="KBP-40"), who=alone, reader="human", given={"name": "ACZの自動処理", "kind": "automation"})
ex("actor-add.agent", "actor add", "エージェントが担当を足そうとした", [], error=err("needs_person", "人が本人として行うときだけできる"), who="name:架空の担当", given={"name": "別の担当", "kind": "agent"})
ex("actor-list.alone", "actor list", "KBPだけを使う領域の担当。automation は、WMHを読むときに使う担当か", [], {"items": [{"ref": alone, "actor_kind": "person", "linked_to": None, "automation": False},
   {"ref": auto, "actor_kind": "automation", "linked_to": None, "automation": False}]}, who=alone, reader="human")
ex("actor-link.first", "actor link", "後からWMHにつなぐ。最初は、利用者が自分の名前を自分のWMHの担当に結び、WMHを読む自動処理の担当も渡す", [], {"items": [{"ref": alone, "state": "active", "version": None, "rev": None, "made": False},
   {"ref": wmh("U"), "state": "active", "version": None, "rev": None, "made": True}]}, who=alone,
   reader="human", given={"name": "利用者", "actor": wmh("U"), "automation": wmh("X")})
renewed, other, plain = "wmh:actor/" + ulid("Y", 6), "wmh:actor/" + ulid("other-admin", 8), "wmh:actor/" + ulid("plain-person", 9)
renew = {"actor": renewed}
taken = {"items": [{"ref": renewed, "state": "active", "version": None, "rev": None, "made": True}]}
ex("actor-automation.ok", "actor automation", "WMHを、自動処理の担当ができる前の控えに戻した後に、新しい担当に替える。返すのは、新しい担当。WMHの記録は、すべて読み直す", [], taken, who="U", reader="human", given=renew)
ex("actor-automation.other-admin", "actor automation", "KBPの初めの管理者とは違う、WMHの今の管理者が替える。この人は、WMHの例には出てこない", [], taken, who=other, reader="human", given=renew)
ex("actor-automation.unknown", "actor automation", "渡された担当が、WMHにいない", [], error=err("not_found", "その担当はいない"), who="U", reader="human", given={"actor": nobody})
ex("actor-automation.not-automation", "actor automation", "替える先に、エージェントを渡した。活動を終えた担当でも同じ", [], error=err("invalid_input", "渡された自動処理の担当では、WMHを読めない。活動中の、自動処理の担当を渡す"),
   who="U", reader="human", given={"actor": wmh("K")})
ex("actor-automation.not-admin", "actor automation", "WMHにいるが、管理者でない人が替えようとした。この人は、WMHの例には出てこない", [], error=err("not_permitted", "WMHの今の管理者だけができる", rule="KBP-42"), who=plain, reader="human", given=renew)
ex("actor-automation.needs-person", "actor automation", "エージェントが替えようとした", [], error=err("needs_person", "人が本人として行うときだけできる"), who="K", given=renew)
ex("actor-automation.not-connected", "actor automation", "WMHにつないでいない領域で替えようとした", [], error=err("blocked", "WMHにつないでいないので、付け替える自動処理の担当がない", rule="KBP-42", next=["actor link"]), who=alone, reader="human", given=renew)
ex("init.other-place", "init", "cosmos.toml に、別の場所が書いてある", root, error=err("blocked", "データの根元は、設定ファイルで E:/cosmos に決まっている。3製品で同じ場所を使うため、別の場所には作れない", next=["init"]), reader="human",
   given={"admin_name": "利用者"})
ex("init.admin-unknown", "init", "渡された管理者が、WMHにいない", root, error=err("not_found", "その担当はいない"), reader="human", given={"admin": nobody, "automation": wmh("X")})
ex("init.automation-is-agent", "init", "WMHを読む担当に、エージェントを渡した", root, error=err("invalid_input", "渡された自動処理の担当では、WMHを読めない。活動中の、自動処理の担当を渡す"), reader="human",
   given={"admin": wmh("U"), "automation": wmh("K")})
ex("init.wmh-mismatch", "init", "WMHの約束の版が合わないので、渡された担当を確かめられない。何も作らない", root, error=err("unsupported", older), reader="human",
   given={"admin": wmh("U"), "automation": wmh("X")})
kept = {"id": BACKUP["id"], "at": BACKUP["at"], "by": None, "place": BACKUP["place"], "schema": 1, "position": GENERATION + ":31", "objects": BACKUP["objects"]}
made = {"id": ulid("kbp-backup-2", NOW), "at": at(NOW), "by": wmh("X"), "place": "backups/kbp-20300401-1040.sqlite3", "schema": 1, "position": GENERATION + ":112", "objects": len(K) + len(P) + len(E) + len(S)}
ex("export.ok", "export", "すべての表を、1行に1件のJSONで書き出す。書いた場所と日時は残り、後で本文を消すときに示す", [], {"place": "外付けの保存場所/kbp-20300401.jsonl", "at": at(NOW), "schema": 1, "objects": made["objects"],
   "bytes": 48210, "sha256": "e" * 64}, who="U", reader="human", given={"to": "外付けの保存場所/kbp-20300401.jsonl"})
ex("export.agent", "export", "エージェントが書き出そうとした。公開範囲の確かめを通らずに、全部が読めてしまう", [], error=err("needs_person", "全部の本文を書き出せるのは、人が本人として行うときだけ", rule="KBP-37"), who="K",
   session=START, given={"to": "work/all.jsonl"})
ex("backup-create.ok", "backup create", "控えを作り、開けることと件数を確かめる。by は作り手。自動で作ったものは null", [], {"backup": made}, who="X", reader="index", given={})
ex("backup-create.to-by-person", "backup create", "人が、控えをほかの場所へ書く。控えの後の記録も一緒に写す", [], {"backup": dict(made, by=wmh("U"), place="外付けの保存場所/kbp-20300401-1040.sqlite3")}, who="U", reader="human",
   given={"to": "外付けの保存場所"})
ex("backup-create.to-by-agent", "backup create", "エージェントが、控えを作業フォルダへ書こうとした。DBの全部が読めてしまう", [], error=err("needs_person", "控えをほかの場所へ書けるのは、人が本人として行うときだけ", rule="KBP-37"),
   who="K", session=START, given={"to": "work/kbp.sqlite3"})
ex("backup-list.ok", "backup list", "控えの一覧", [], {"backups": [kept]}, who="X", reader="index")
ex("backup-verify.ok", "backup verify", "控えが壊れていないかを確かめる", [BACKUP["id"]], {"backup": kept, "good": True, "problems": []}, who="X", reader="index")
again = {"backup": BACKUP["id"]}
ex("backup-restore.ok", "backup restore", "控えから戻す。今のDBが読めたので、番号を引き継ぎ、厳しくした公開範囲と消した本文を当て直した", [], {"backup": kept, "position": ulid("kbp-generation-2", NOW) + ":34", "numbers": "carried",
   "reapplied": {"visibility": 2, "redacted": 1}, "previous_place": "backups/kbp-20300401-1040.sqlite3"}, who="U", reader="human", given=again)
ex("backup-restore.database-broken", "backup restore", "今のDBが読めない。番号は飛ばし、控えの後の記録から当て直した。壊れたファイルは移して残した", [], {"backup": kept, "position": ulid("kbp-generation-2", NOW) + ":34", "numbers": "skipped",
   "reapplied": {"visibility": 2, "redacted": 1}, "previous_place": "backups/broken-20300401-1040"}, who="U", reader="human", given=again,
   warnings=[("restore_may_miss", "今のDBが読めないまま戻した。控えの場所の記録に書けなかったことがあれば、当て直せていない")])
ex("backup-restore.tried", "backup restore", "戻す前に試す。何も変えない。戻すまで決まらない position と previous_place は null", ["--dry-run"], {"backup": kept, "position": None, "numbers": "carried",
   "reapplied": {"visibility": 2, "redacted": 1}, "previous_place": None, "database": "readable", "resync": True}, who="U", reader="human", given=again)
ex("backup-restore.cannot-reapply", "backup restore", "控えの後に厳しくした公開範囲と、消した本文を、当て直せない", [], error=err("blocked",
   "今のDBも、控えの場所の記録も読めない。控えの後に厳しくした公開範囲と消した本文が、元に戻る。承知の上なら続けられる", rule="KBP-34", next=["backup restore --accept-loss"]), who="U", reader="human",
   given={"place": "外付けの保存場所/kbp-0325.sqlite3"})
ex("backup-restore.agent", "backup restore", "エージェントが戻そうとした", [], error=err("needs_person", "控えから戻せるのは、人が本人として行うときだけ", rule="KBP-34"), who="K", session=START, given=again)

if __name__ == "__main__":
    os.makedirs(OUT, exist_ok=True)
    for f in os.listdir(OUT):
        if f.endswith(".json"):
            os.remove(os.path.join(OUT, f))
    for name, e in EX.items():
        with open(os.path.join(OUT, name + ".json"), "w", encoding="utf-8", newline="\n") as fh:
            json.dump(e, fh, ensure_ascii=False, indent=1)
            fh.write("\n")
    print("例 %d" % len(EX))
