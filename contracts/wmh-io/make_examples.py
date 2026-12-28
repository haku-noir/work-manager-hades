"""examples/ の例を書き出す。使い方: python -I -B make_examples.py"""
import json
import os
import shutil
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
sys.dont_write_bytecode = True
from world import (ALLOW, C1, C2, C3, CONTRACT, GRANTS, NO_CODEX, REPO, REQUIRES, SPACE, USES, USES_N1, W, at, ref, turn, ulid)  # noqa: E402

OUT = os.path.join(HERE, "examples")
NOW = 100           # どの例も、この時刻に呼んだものとする
EX = []


def r(key, version=None):
    return ref(key, version) if key else None


def cur(key):
    """版を持つ種類なら今の版を付けた参照"""
    return ref(key, W[key]["version"]) if W[key]["version"] else ref(key)


def item(key, version=None, detail=False, **more):
    o = W[key]
    v = version or o["version"]
    d = {"ref": ref(key, version), "status": "ok", "title": o["title"], "summary": o["summary"], "state": o["state"],
         "version": v, "current_version": o["version"], "changed": v != o["version"], "rev": o["rev"],
         "replaced_by": r(o.get("replaced_by")), "updated_at": o["updated"], "ai": o["ai"], "external": o["external"]}
    if o["kind"] == "actor":
        d["actor_kind"] = o["actor_kind"]
    if detail:
        d["detail"] = d_question(key, o, version) if o["kind"] == "question" else DETAIL[o["kind"]](key, o)
    d.update(more)
    return d


def closed(reference, status):
    return {"ref": reference, "status": status}


def who(o):
    return {"requester": r(o.get("owner")), "owner": r(o.get("owner")), "created_by": r(o["by"]), "created_at": o["created"],
            "source": o.get("source")}


def judgment(decided, recorded, minute, source=None, channel="cli", op=None, **more):
    return dict({"op": ulid(op or "judged-%s-%d" % (decided, minute), minute), "decided_by": r(decided), "recorded_by": r(recorded), "channel": channel, "source": source, "at": at(minute)}, **more)


def as_input(key, version):
    """Taskの資料。版が進まないまま置き換えられることがあるので、今の状態も示す。"""
    return {"title": W[key]["title"], "ref": r(key, version), "changed": W[key]["version"] != version, "state": W[key]["state"]}


def d_task(key, o):
    reports = [k for k, x in W.items() if x["kind"] == "report" and W[x["run"]]["task"] == key]
    acc = None
    if o["accept"]:
        rep = W[o["accept"]]
        acc = dict(judgment(o["owner"], o["owner"], 75, turn("L", 15)), task_version=W[rep["run"]]["tver"], report=r(o["accept"]),
                   artifacts=[r(a, v) for a, v in rep["artifacts"]], meets_current=False, own_result=False, by_entrusted=False,
                   proxy=None, note=None)
    return dict(who(o), purpose=o["purpose"], scope=o["scope"] or ("目的のとおり" if o["version"] else None), out_of_scope=o["out"],
                conditions=[{"id": ulid(k, 1), "text": t} for k, t in o["conditions"]],
                inputs=[as_input(k, v) for k, v in o["inputs"]], integrate_into=o["into"],
                assignee=r(o["assignee"]), parent=r(o["parent"]), children=[r(c) for c in o["children"]],
                goals=[r(g) for g in o["goals"]], projects=[r(p) for p in o["projects"]],
                depends_on=[{"on": r(k), "kind": kind, "met": met} for k, kind, met in o["depends"]],
                waits=[{"id": ulid(w, 70), "kind": kind, "on": r(on), "text": text, "blocks": blocks, "cleared": cleared}
                       for w, kind, on, text, blocks, cleared in o["waits"]],
                runs=[r(x) for x in o["runs"]], report_in_review=r(o["review"]), acceptance=acc, needs_review=[])


def proxied(decided, minute, more, op=None):
    """代理で記録したときだけ付ける項目"""
    if not more.get("recorded"):
        return {}
    return {"op": op or ulid("judged-%s-%d" % (decided, minute), minute), "proxy": "unreviewed", "recorded_by": r(more["recorded"])}


def criterion(c, text, result, evidence, by, more=None):
    more = more or {}
    return dict({"id": ulid(c, 1), "text": text, "requires": [r(x) for x in req_of(c)], "result": result, "evidence": [r(k, v) for k, v in evidence],
                 "note": more.get("note"), "assessed_by": r(by), "needs_recheck": []}, **proxied(by, more.get("at"), more))


def d_goal(key, o):
    return dict(who(o), outcome=o["outcome"], scope=o["scope"], out_of_scope=o["out"], assignee=r(o["assignee"]),
                criteria=[criterion(*c) for c in o["criteria"]],
                parents=[r(k) for k, x in W.items() if x["kind"] == "goal" and any(key in req_of(c[0]) for c in x["criteria"])],
                projects=[r(p) for p in o["projects"]],
                achievement=judgment(o["owner"], o["owner"], o["achieved"], goal_version=o["version"], proxy=None, note=None) if o.get("achieved") else None)


def req_of(criterion):
    return REQUIRES.get(criterion, [])


def answer(key, kind, text, by, version, minute, more=None):
    more, op = more or {}, ulid("answer-" + key, minute)
    return dict({"kind": kind, "text": text, "by": r(by), "question_version": version, "at": at(minute), "op": op},
                **({"evidence": more["evidence"]} if more.get("evidence") else {}), **proxied(by, minute, more, op))


def d_question(key, o, version=None):
    """version を指定すると、その版の文と、その版に届いた答えだけにする。"""
    shown = version or o["version"]
    c = o["conclusion"] if shown == o["version"] else None
    con = None
    if c:
        con = dict(judgment(c["decided"], c["recorded"], c["at"], c["source"]), question_version=o["version"], choice=c["choice"],
                   text=c["text"], scope=None, evidence=[], targets=[r(k, v) for k, v in o["targets"]],
                   proxy="unreviewed" if c["decided"] != c["recorded"] else None, for_old_target=False,
                   on_behalf_of=r(c.get("on_behalf_of")))
    group = {"group_title": o["group"][1]} if o["group"] else {}
    return dict(who(o), kind=o["qkind"], text=o.get("texts", {}).get(shown, o["text"]), to=r(o["to"]), person_only=o["person_only"],
                options=[{"no": i + 1, "label": x} for i, x in enumerate(o["options"])], recommended=o["recommended"],
                recommended_reason=o["reason"], targets=[{"ref": r(k, v), "changed": W[k]["version"] != v} for k, v in o["targets"]],
                links=[r(k) for k in o["links"]], group=ulid(o["group"][0], 67) if o["group"] else None,
                answers=[answer(key, *a) for a in o["answers"] if version in (None, a[3])],
                deferred_until=None, conclusion=con, reflected_in=o["reflected"], **group)


def d_run(key, o):
    return {"task": r(o["task"], o["tver"]), "executor": r(o["executor"]), "started_at": o["created"],
            "ended_at": at(o["end"]) if o["end"] else None, "report": r(o["report"]), "source": o["source"]}


def d_report(key, o):
    x, b = W[o["run"]], o["returned"]
    told = {c: (result, how) for c, result, how in o["checks"]}
    checks = [{"condition": ulid(c, 1), "text": text, "result": told[c][0], "how": told[c][1]}
              for c, text in W[x["task"]]["conditions"] if c in told]
    return dict(who(o), task=r(x["task"], x["tver"]), run=r(o["run"]), result=x["state"], executor=r(x["executor"]),
                recorded_by=r(o["by"]), body=o["body"], checked=o["checked"], unchecked=o["unchecked"], checks=checks,
                artifacts=[r(k, v) for k, v in o["artifacts"]], corrects=None, corrected_by=None,
                returned=dict(judgment(b["by"], b["by"], b["at"], b["source"], op=b["op"]), kind="returned", reason=b["reason"]) if b else None)


def d_artifact(key, o):
    v = o["version"]
    return dict(who(o), kind=o["akind"], place=o["places"][v], digest=None, made_from=[], made_by=r(o["made"][v]),
                integrations=[{"version": n, "into": into, "as": a, "accepted": True, "at": at(m)} for n, into, a, m in o["integrated"]])


def d_doc(key, o):
    return dict(who(o), body=o["body"], projects=[r(p) for p in o["projects"]], note=None)


DETAIL = {"task": d_task, "goal": d_goal, "question": d_question, "run": d_run, "report": d_report, "artifact": d_artifact,
          "doc": d_doc, "project": lambda k, o: {"parent": None},
          "actor": lambda k, o: {"kind": o["actor_kind"], "admin": o["admin"], "registered_by": r(o["by"])}}


# ---- 例を足す ----
def example(name, about, args, data=None, error=None, given=None, more=None, warnings=(), actor=None, env=None, change=None, ai_file=None):
    """args の先頭の語が操作名。change を付けると、変更された対象の一覧を data にする。"""
    op_name = name.split(".")[0].replace("-", " ", 1) if name.split(".")[0].replace("-", " ", 1) in OPS else name.split(".")[0]
    is_change = OPS[op_name]["type"] == "change"
    op_id = ulid("op-" + name, NOW) if is_change else None
    argv = ["wmh"] + op_name.split() + [a for a in args] + (["--as", r(actor)] if actor else []) + \
           (["--input", "-"] if given is not None else []) + (["--op", op_id] if op_id else []) + ["--space", SPACE, "--json"]
    if change is not None:
        data = dict(data or {}, items=change)
    if error is None and OPS[op_name]["data"] in ("data_found", "data_links"):
        data = dict(data, restricted=data.get("restricted", []))
    if error is None:
        out = {"contract": CONTRACT, "ok": True, "space": SPACE, "op": op_id, "data": data, "warnings": list(warnings),
               "more": more or {"limited": 0, "withheld": 0, "next": None}}
        code = 0
    else:
        out = {"contract": CONTRACT, "ok": False, "space": SPACE, "op": op_id, "error": error}
        code = EXIT[error["code"]]
    one = {"name": name, "op": op_name, "about": about, "env": env or {}, "argv": argv, "input": given, "exit": code, "stdout": out}
    if ai_file:
        one["ai_file"] = {"before": ai_file[0], "after": ai_file[1]}
    EX.append((name, one))


def err(code, message, rule=None, missing=(), nxt=(), refs=None):
    e = {"code": code, "message": message, "rule": rule,
         "missing": [{"field": f, "message": m} for f, m in missing], "next": list(nxt), "refs": list(refs or [])}
    return e


def ch(key, state=None, version="same", rev=None, made=False):
    """今ある対象が変わった後"""
    o = W[key]
    v = o["version"] if version == "same" else version
    return {"ref": ref(key, v), "state": state or o["state"], "version": v, "rev": rev or o["rev"] + 1, "made": made}


def new(kind, name, state, version=None, rev=1):
    i = "wmh:%s/%s" % (kind, ulid("new-" + name, NOW))
    return {"ref": i + ("@%d" % version if version else ""), "state": state, "version": version, "rev": rev, "made": True}


with open(os.path.join(HERE, "ops.json"), encoding="utf-8") as fh:
    _ops = json.load(fh)
OPS = {o["op"]: o for o in _ops["ops"]}
EXIT = {c: int(k) for k, cs in _ops["exit_codes"].items() for c in cs}
UNKNOWN = "wmh:task/" + ulid("nothing", 1)
CLAUDE, CODEX, INDEX = {"WMH_FOR": "ai:claude"}, {"WMH_FOR": "ai:codex"}, {"WMH_FOR": "index"}
WITH_FILE = {"WMH_FOR": "ai:claude", "WMH_AI": "@run/thread-K/ai.jsonl"}


UNTOLD = {"limited": 0, "withheld": None, "next": None}


def line(key, version=None):
    return {"ref": ref(key, version), "ai": W[key]["ai"]}


# ==== 読む操作 ====
example("version.ok", "製品、約束、DBの形の版を返す", [], {"product": "0.1.0", "contract": CONTRACT, "schema": 1})
example("resolve.ok", "いくつかの参照を一度に確かめる。古い版、送れないもの、ほかの製品、存在しないものが混ざる",
        [r("T2", 1), r("R2"), r("Q3", 1), r("N2", 1), r("U"), r("N3", 1), turn("D", 12), UNKNOWN],
        {"items": [item("T2", 1), item("R2"), item("Q3", 1), item("N2", 1), item("U"), closed(r("N3", 1), "withheld"),
                   closed(turn("D", 12), "foreign"), closed(UNKNOWN, "not_found")]}, env=CODEX,
        more={"limited": 0, "withheld": 1, "next": None})
example("show.task", "Taskの全体。受入の記録がない、受入待ちの状態", [r("T2")], {"items": [item("T2", detail=True)]}, env=CLAUDE)
example("show.task-accepted", "受け入れたTask。受け入れた版は acceptance で分かる", [r("T6")], {"items": [item("T6", detail=True)]}, env=CLAUDE)
example("show.report", "報告の本文と、作られた成果物の版", [r("R2")], {"items": [item("R2", detail=True)]}, env=CLAUDE)
example("show.report-returned", "差し戻された報告。差し戻した人、理由、発端、操作IDが returned に入る", [r("R1")], {"items": [item("R1", detail=True)]}, env=CLAUDE)
example("resolve.lost-version", "控えから戻して失われた版。記録はあるので題は返し、中身は返さない", [r("N6", 3), r("N6", 4)],
        {"items": [item("N6", 3, status="lost"), item("N6", 4)]}, env=CLAUDE)
example("show.report-for-index", "KBPが索引のために読む。受け入れられた報告", [r("R4")], {"items": [item("R4", detail=True)]}, actor="X", env=INDEX)
# 題を作業から借りる報告。作業の値の方が厳しければ、題を種類の名前に替え、依頼者と決定権者も伏せる
BORROWED = {"title": "報告", "hidden": ["title"]}
APART = item("R8", detail=True, title="報告", hidden=["title", "requester", "owner"])
APART["detail"].update(requester=None, owner=None)
example("show.report-title-for-index", "KBPが索引のために読む。作業は codex に送れず、その報告だけを緩めてある。件の値はどの相手にも送れるので、作業から借りる題は入れない", [r("R8")],
        {"items": [APART]}, actor="X", env=INDEX)
example("show.doc-replaced", "置き換え済みの文書。後の文書を replaced_by に示す", [r("N2")], {"items": [item("N2", detail=True)]}, actor="X", env=INDEX)
example("show.index-keeps-value-file", "KBPが、エージェントに呼ばれた中で索引のために読む。WMH_AI があっても書き足さない", [r("N3")], {"items": [item("N3", detail=True)]}, actor="X",
        env={"WMH_FOR": "index", "WMH_AI": "@run/thread-K/ai.jsonl"}, ai_file=([{"ai": ALLOW}], [{"ai": ALLOW}]))
example("show.conversation-value", "制限のある文書を返す前に、会話の値のファイルへ、参照と値を1行書き足す", [r("N3")],
        {"items": [item("N3", detail=True)]}, actor="K", env=WITH_FILE, ai_file=([{"ai": ALLOW}], [{"ai": ALLOW}, line("N3", 1)]))
example("show.conversation-value-failed", "ファイルに書き足せないとき。制限のないものだけを返し、制限のあるものは返さない", [r("N1"), r("N3")],
        {"items": [item("N1", detail=True), closed(r("N3"), "unavailable")]}, actor="K", env=WITH_FILE,
        warnings=[{"code": "value_file_failed", "message": "会話の値のファイルに書き足せない。制限のあるものは返さない"}], ai_file=([{"ai": ALLOW}], [{"ai": ALLOW}]))
example("show.no-value-file", "ACZを使わないとき。制限のあるものを返し、元として挙げるよう知らせる", [r("N3")], {"items": [item("N3", detail=True)]}, actor="K", env=CLAUDE,
        warnings=[{"code": "cite_source", "message": "codex には送れない。この内容を元に書くときは、derived_from に挙げてください", "ref": r("N3", 1)}])
example("show.narrower-reader", "渡された相手より狭い ai（すべてのプロバイダに送れるもの）で読む", [r("N1"), r("N3"), "--for", "ai"],
        {"items": [item("N1", detail=True), closed(r("N3"), "withheld")]}, env=CLAUDE, more={"limited": 0, "withheld": 1, "next": None})
example("show.report-interrupted", "中断で終わった実行の報告", [r("R0")], {"items": [item("R0", detail=True)]}, env=CLAUDE)
example("show.question", "決める問い。選択肢、推奨、対象の版", [r("Q1")], {"items": [item("Q1", detail=True)]}, actor="U",
        env={"WMH_FOR": "human"})
example("show.question-resolved", "終結した決める問い。代理の記録で、まだ本人が確かめていない", [r("Q3")],
        {"items": [item("Q3", detail=True)]}, env=CLAUDE)
HIDDEN = item("Q7", detail=True, hidden=["conclusion"])
HIDDEN["detail"]["conclusion"].update(choice=None, text=None)
example("show.question-conclusion-hidden", "答えの本文だけを送れない相手が、問いを開く。本文と一緒に、選んだ番号も null にする。group_title は、組の題", [r("Q7")],
        {"items": [HIDDEN]}, env=CODEX)
example("show.question-version", "版を指定すると、answers はその版に届いたものだけになる。省けば、全部の版の分。代理の答えには、proxy と recorded_by が付く",
        [r("Q8", 1), r("Q8")], {"items": [item("Q8", 1, detail=True), item("Q8", detail=True)]}, env=CLAUDE)
example("show.goal", "Goalの全体", [r("G2")], {"items": [item("G2", detail=True)]}, env=CLAUDE)
example("show.goal-assessed-by-proxy", "代理で評価した条件。記録した人、本人が確かめたか、操作IDが付く", [r("G7")], {"items": [item("G7", detail=True)]}, env=CLAUDE)
example("show.others", "文書、成果物、実行、Project、Actor", [r("N1"), r("A1"), r("E3"), r("P"), r("K")],
        {"items": [item(k, detail=True) for k in ("N1", "A1", "E3", "P", "K")]}, env=CLAUDE)
example("list.goal-tasks", "目標に関係するTask。直接結んだものと、その内訳。複数の道で見つかっても一度だけ返す",
        ["task", "--goal", r("G1"), "--depth", "children"],
        {"items": [item("T1", via="direct"), item("T7", via="direct"), item("T13", via="direct"),
                   item("T2", via="child"), item("T3", via="child"), item("T4", via="child")]}, env=CLAUDE, more=UNTOLD)
DOCS = ["N1", "N5", "N4", "N6"]
example("list.restricted", "会話の今の値より厳しくなるものは、題を出さず、参照と値だけを restricted に分ける。ファイルにも書かない", ["doc", "--state", "current"],
        {"items": [item(k) for k in DOCS], "restricted": [line("N3", 1)]}, actor="K", env=WITH_FILE,
        ai_file=([{"ai": ALLOW}], [{"ai": ALLOW}] + [line(k, W[k]["version"]) for k in DOCS]), more=UNTOLD)
example("list.show-restricted", "--show-restricted を付けると、制限のあるものも題を出す。会話の値が厳しくなる", ["doc", "--state", "current", "--show-restricted"],
        {"items": [item(k) for k in DOCS[:1] + ["N3"] + DOCS[1:]]}, actor="K", env=WITH_FILE,
        ai_file=([{"ai": ALLOW}], [{"ai": ALLOW}] + [line(k, W[k]["version"]) for k in DOCS[:1] + ["N3"] + DOCS[1:]]), more=UNTOLD)
example("list.already-limited", "会話が既に codex に送れないときは、同じ制限のものを普通に返す", ["task", "--state", "ready"],
        {"items": [item("T9"), item("T12")]}, actor="K", env=WITH_FILE, ai_file=([{"ai": NO_CODEX}], [{"ai": NO_CODEX}, line("T9", 1), line("T12", 1)]), more=UNTOLD)
example("list.reports-for-index", "状態は、コンマで区切って複数を渡せる。題を伏せた報告も、同じ形で並ぶ", ["report", "--state", "accepted,recorded"],
        {"items": [item("R4"), item("R8", **BORROWED), item("R0")]}, actor="X", env=INDEX, more=UNTOLD)
example("list.paged", "上限で切ったとき。続きは next の値を --after に渡す", ["task", "--state", "in_review", "--limit", "2"],
        {"items": [item("T13"), item("T2")]}, env=CLAUDE, more=dict(UNTOLD, limited=2, next=W["T2"]["id"]))
example("find.ok", "決定、報告、文書を、日本語の部分一致で探す", ["撮影日", "--kind", "decision,report,doc"],
        {"items": [item("N1", hit={"field": "title", "excerpt": "撮影日の読み取り方の検討"}),
                   item("R2", hit={"field": "summary", "excerpt": "撮影日のない写真も、日付なしとして残る"})]}, env=CLAUDE, more=UNTOLD)
example("find.decision", "決定を探す。問いの文、選択肢、答え、理由のどれに当たってもよい", ["新しい順", "--kind", "decision"],
        {"items": [item("Q3", hit={"field": "title", "excerpt": "並べ替えの初めの順を、新しい順にするか"})]}, env=CLAUDE, more=UNTOLD)
example("find.restricted", "検索でも同じ。中身は、選んで show で開いたときに返す", ["預かった写真", "--kind", "doc"], {"items": [], "restricted": [line("N3", 1)]},
        actor="K", env=WITH_FILE, more=UNTOLD, ai_file=([{"ai": ALLOW}], [{"ai": ALLOW}]))
example("find.none", "当たらないとき。送れないものがあっても、件数は示さない", ["預かった写真", "--kind", "doc"], {"items": []}, env=CODEX, more=UNTOLD)
def event(minute, kind, of, actor, op, source, before, after, reason=None):
    return {"at": at(minute), "type": kind, "ref": of, "actor": r(actor), "op": ulid(op, minute), "source": source, "decided_by": r(actor),
            "from": before, "to": after, "reason": reason}


example("history.ok", "いつ、誰が、何をしたか。版が決まったことと、状態が変わったことは、別に残る。差し戻しの理由は、報告の履歴にある", [r("T2")], {"ref": r("T2"), "events": [
    event(25, "created", r("T2"), "L", "h1", turn("L", 4), None, "draft"),
    event(25, "assignment", r("T2"), "L", "h1", turn("L", 4), None, r("K")),
    event(43, "version", r("T2", 1), "L", "h2", turn("L", 8), None, "1"),
    event(43, "state", r("T2", 1), "L", "h2", turn("L", 8), "draft", "ready"),
    event(45, "state", r("T2", 1), "K", "h8", W["E1"]["source"], "ready", "in_progress"),
    event(55, "state", r("T2", 1), "K", "h10", turn("K", 11), "in_progress", "in_review"),
    event(58, "state", r("T2", 1), "L", "h3", turn("L", 11), "in_review", "in_progress"),
    event(62, "version", r("T2", 2), "L", "h4", turn("L", 12), "1", "2"),
    event(90, "state", r("T2", 2), "K", "h5", turn("K", 18), "in_progress", "in_review")]}, env=CLAUDE)
example("history.report-returned", "差し戻された報告の履歴。差し戻しと理由は、報告の側に残る", [r("R1")], {"ref": r("R1"), "events": [
    event(55, "created", r("R1"), "K", "h10", turn("K", 11), None, "pending"),
    event(58, "acceptance", r("R1"), "L", "h3", turn("L", 11), "pending", "returned", W["R1"]["returned"]["reason"])]}, env=CLAUDE)
example("diff.task", "Taskの二つの版の違い。参照する資料は、第2版で足した", [r("T2", 1), r("T2", 2)], {"from": r("T2", 1), "to": r("T2", 2), "changes": [
    {"field": "conditions", "before": ["撮影日のある写真は、その日付を読み取る"],
     "after": ["撮影日のある写真は、その日付を読み取る", "撮影日のない写真は、日付なしとして残す"]},
    {"field": "inputs", "before": [], "after": [r("N1", 2)]}]}, env=CLAUDE)
example("diff.doc", "文書の二つの版の違い", [r("N1", 1), r("N1", 2)], {"from": r("N1", 1), "to": r("N1", 2), "changes": [
    {"field": "body", "before": None, "after": None,
     "unified": "@@ -3 +3 @@\n-写真の中の記録を先に見る。なければ、ファイルの更新日を使う。\n+写真の中の記録を先に見る。なければ、日付なしとする。ファイルの更新日は使わない。\n"}]},
        env=CLAUDE)


def sec(value):
    if isinstance(value, list):
        return {"bytes": len(json.dumps(value, ensure_ascii=False, separators=(",", ":")).encode("utf-8")), "items": value}
    return {"bytes": len((value or "").encode("utf-8")), "text": value}


def short(key):
    return {"ref": cur(key), "title": W[key]["title"], "state": W[key]["state"]}


def settled(key, hidden=False):
    """答えの確定した問い。答えの本文を送れない相手には、選んだ案と範囲も伏せる。"""
    con, found = W[key]["conclusion"], dict(short(key), role="question")
    if hidden:
        return dict(found, choice=None, answer=None, scope=None, hidden=["choice", "answer", "scope"])
    no = con["choice"]
    return dict(found, choice={"no": no, "label": W[key]["options"][no - 1]} if no else None, answer=con["text"])


t3 = W["T3"]


def brief_t3(ai, question):
    return {
      "ref": r("T3", 1), "state": t3["state"], "rev": t3["rev"], "changed": False, "ai": ai, "external": t3["external"], "sections": {
        "title": sec(t3["title"]), "summary": sec(t3["summary"]), "purpose": sec(t3["purpose"]), "scope": sec(t3["scope"]), "out_of_scope": sec(None),
        "conditions": sec([{"id": ulid(k, 1), "text": x} for k, x in t3["conditions"]]), "inputs": sec([]),
        "assignee": sec([short("K")]), "acceptors": sec([short("L")]),
        "open_questions": sec([dict(short("Q1"), to=r("U"))]),
        "waits": sec([{"code": "dependency", "ref": r("T2"), "kind": "integrated", "message": "「撮影日を読み取る」が、写真整理アプリ main に入るのを待っている"},
                      {"code": "question", "ref": r("Q1"), "message": "「撮影日のない写真を、どこに並べるか」の答えを待っている"}]),
        "my_rights": sec([]), "related": sec([dict(short("T1"), role="parent"), dict(short("T2"), role="depends_on"), question])}}


example("brief.task", "担当に渡す「今の仕事」。項目ごとに大きさを付ける。WMHは削らない。確定した問いには、選んだ案と答えも付く", [r("T3")],
        brief_t3(NO_CODEX, settled("Q7")), actor="K", env=CLAUDE,
        warnings=[{"code": "cite_source", "message": "codex には送れない。この内容を元に書くときは、derived_from に挙げてください", "ref": r("T3", 1)}])
example("brief.task-answer-hidden", "確定した答えの本文を送れない相手。選んだ案と範囲も null にし、伏せた項目を、その問いの hidden に示す", [r("T3")],
        brief_t3(t3["ai"], settled("Q7", hidden=True)), actor="K", env=CODEX)
g1 = W["G1"]
example("brief.goal", "目標の今", [r("G1")], {
    "ref": r("G1", 1), "state": "active", "rev": g1["rev"], "changed": False, "ai": g1["ai"], "external": g1["external"], "sections": {
        "title": sec(g1["title"]), "summary": sec(g1["summary"]), "outcome": sec(g1["outcome"]), "scope": sec(g1["scope"]), "out_of_scope": sec(g1["out"]),
        "criteria": sec([{"id": ulid(c, 1), "text": t, "result": res, "evidence": 0, "needs_recheck": False} for c, t, res, *_ in g1["criteria"]]),
        "assignee": sec([short("L")]), "deciders": sec([short("U")]), "open_questions": sec([]),
        "my_rights": sec([{"right": "plan"}, {"right": "answer", "on_behalf_of": r("U")}]),
        "related": sec([dict(short(k), role="task") for k in ("T1", "T7", "T13")])}}, actor="L", env=CLAUDE)


t2 = W["T2"]
example("brief.task-inputs", "資料のある作業。資料の題を title に、今の状態を state に示す。置き換えられた資料なら replaced になる", [r("T2")], {
    "ref": r("T2", 2), "state": t2["state"], "rev": t2["rev"], "changed": False, "ai": t2["ai"], "external": t2["external"], "sections": {
        "title": sec(t2["title"]), "summary": sec(t2["summary"]), "purpose": sec(t2["purpose"]), "scope": sec(t2["scope"]), "out_of_scope": sec(t2["out"]),
        "conditions": sec([{"id": ulid(k, 1), "text": x} for k, x in t2["conditions"]]),
        "inputs": sec([as_input(k, v) for k, v in t2["inputs"]]), "integrate_into": sec(t2["into"]),
        "assignee": sec([short("K")]), "acceptors": sec([short("L")]), "open_questions": sec([dict(short("Q5"), to=r("U"))]), "waits": sec([]),
        "my_rights": sec([]), "related": sec([dict(short("T1"), role="parent")])}}, actor="K", env=CLAUDE)


def box(kind, key, since, frm, **more):
    o = W[key]
    return dict({"kind": kind, "ref": cur(key), "title": o["title"], "summary": o["summary"], "rev": o["rev"], "since": at(since),
                 "from": r(frm)}, **more)


example("inbox.person", "利用者の番。答える問い、受入、達成の判断、代理の記録の確認", [], {"items": [
    box("question_decide", "Q1", 66, "K", person_only=False, target_changed=False),
    box("question_decide", "Q4", 81, "K", person_only=True, target_changed=False),
    box("question_decide", "Q5", 59, "L", person_only=False, target_changed=True),
    box("task_review", "T8", 88, "L", own_result=False, old_version=False),
    box("task_review", "T13", 86, "K", own_result=False, old_version=True),
    box("goal_judge", "G2", 95, "L"),
    box("proxy_review", "Q8", 50, "D", record=ulid("rec2", 50), judgment="question answer", own_result=False,
        source=turn("D", 11), op=ulid("answer-Q8", 50)),
    box("proxy_review", "Q3", 53, "D", record=ulid("rec1", 53), judgment="question conclude", own_result=False,
        source=turn("D", 12), op=ulid("judged-U-53", 53)),
    box("proxy_review", "G7", 56, "D", record=ulid("rec3", 56), judgment="goal assess", own_result=False,
        source=turn("D", 13), op=ulid("judged-U-56", 56))]}, actor="U",
        env={"WMH_FOR": "human"})
example("inbox.agent", "リードの番。利用者の代わりに先に答えてよい問いも並ぶ。自分が質問した問いは並ばない", [], {"items": [
    box("question_decide", "Q1", 66, "K", person_only=False, target_changed=False),
    box("question_judge", "Q2", 64, "K"),
    box("task_review", "T2", 90, "K", own_result=False, old_version=False),
    box("task_review", "T7", 85, "L", own_result=True, old_version=False),
    box("task_review", "T13", 86, "K", own_result=False, old_version=True)]}, actor="L", env=CLAUDE)


def todo(key, can, reasons, **more):
    o = W[key]
    return dict({"ref": cur(key), "title": o["title"], "state": o["state"], "rev": o["rev"], "can_start": can, "reasons": reasons, "needs_review": []}, **more)


def untouched(key):
    """結んだTaskがまだない目標"""
    return {"ref": cur(key), "title": W[key]["title"], "rev": W[key]["rev"], "message": "まだTaskがない。次の手を決める"}


example("show.goal-achieved", "達成した目標。どの版で達成したかを goal_version に示す", [r("G5")], {"items": [item("G5", detail=True)]}, env=CLAUDE)
example("next.worker", "担当のTaskと、始められない理由", [], {"tasks": [
    todo("T5", False, [{"code": "running", "message": "動いている実行がある", "ref": r("E3")}]),
    todo("T3", False, [{"code": "dependency", "message": "「撮影日を読み取る」が、写真整理アプリ main に入るのを待っている", "ref": r("T2")},
                       {"code": "question", "message": "「撮影日のない写真を、どこに並べるか」の答えを待っている", "ref": r("Q1")}]),
    todo("T2", False, [{"code": "in_review", "message": "受入を待っている"}]),
    todo("T13", False, [{"code": "in_review", "message": "受入を待っている"}]),
    todo("T11", False, [{"code": "draft", "message": "まだ下書きで、依頼されていない"}])], "goals": []}, actor="K", env=CLAUDE)
example("next.returned", "差し戻された後の、担当の番（task-return.ok の後）。差し戻された報告を returned に示す。報告し直すと、なくなる", [], {"tasks": [
    dict(todo("T2", True, [], returned=r("R2")), state="in_progress", rev=W["T2"]["rev"] + 1),
    todo("T5", False, [{"code": "running", "message": "動いている実行がある", "ref": r("E3")}]),
    todo("T3", False, [{"code": "dependency", "message": "「撮影日を読み取る」が、写真整理アプリ main に入るのを待っている", "ref": r("T2")},
                       {"code": "question", "message": "「撮影日のない写真を、どこに並べるか」の答えを待っている", "ref": r("Q1")}]),
    todo("T13", False, [{"code": "in_review", "message": "受入を待っている"}]),
    todo("T11", False, [{"code": "draft", "message": "まだ下書きで、依頼されていない"}])], "goals": []}, actor="K", env=CLAUDE)
example("next.lead", "リードの番。goals には、結んだTaskがすべて終わった目標と、まだTaskのない目標が入る", [], {"tasks": [
    todo("T1", True, []), todo("T8", False, [{"code": "in_review", "message": "受入を待っている"}]),
    todo("T7", False, [{"code": "in_review", "message": "受入を待っている"}])], "goals": [untouched("G7"), untouched("G6")]}, actor="L", env=CLAUDE)
example("task-check.missing", "依頼に足りないもの", [r("T4")], {"ref": r("T4"), "can_ready": False,
        "missing": [{"field": "conditions", "message": "受入条件がない"}],
        "notes": [{"code": "no_assignee", "message": "担当が決まっていない"}]}, env=CLAUDE)
example("task-check.notes", "依頼はできるが、気を付けること", [r("T12", 1)], {"ref": r("T12", 1), "can_ready": True, "missing": [],
        "notes": [{"code": "not_for_all_providers", "message": "codex には送れない"},
                  {"code": "no_assignee", "message": "担当が決まっていない"}]}, env=CLAUDE)
def use(key, role, to, match="object", other=False, at=None):
    return {"ref": at or cur(key), "role": role, "title": W[key]["title"], "state": W[key]["state"], "to": to, "match": match, "other_version": other,
            "ai": W[key]["ai"], "external": W[key]["external"]}


example("links.ok", "その参照を使っている対象", [r("N1")], {"ref": r("N1"), "items": [
    use(k, role, r(a, v) + part) for k, role, a, v, part in USES_N1]}, env=CLAUDE)
example("links.unclear", "見出しで引いたとき、行で結んだものは重なりを比べられない。落とさずに unclear で返す", [r("N1", 2) + "#sec=撮影日の読み取り方の検討"],
        {"ref": r("N1", 2) + "#sec=撮影日の読み取り方の検討", "items": [
            use(k, role, r(a, v) + part, "unclear" if part else "whole", bool(v) and v != 2) for k, role, a, v, part in USES_N1]}, env=CLAUDE)
example("links.range", "映像の一時点から、その時刻を含む区間に結んだものを引く。同じ版へのリンクが先。違う版へのリンクには印を付ける", [r("A3", 2) + "#t=509.5"],
        {"ref": r("A3", 2) + "#t=509.5", "items": [
            use(k, role, r(a, v) + part, "overlap" if part else "whole", v != 2) for k, role, a, v, part in USES]}, env=CLAUDE)
example("links.restricted", "使っている側に制限があるときも、参照と値だけを分ける", [r("N3")], {"ref": r("N3"), "items": [], "restricted": [line("T12", 1)]}, actor="K",
        env=WITH_FILE, ai_file=([{"ai": ALLOW}], [{"ai": ALLOW}]))
def said_by_k():
    """実装担当のThreadを発端にする操作が、変えたもののすべて。使った時の版を付け、更新の新しい順に並べる。

    実行の開始は実行を、報告は実行、報告、成果物、成功ならTaskも変える。T2は、初めの実行と同じ発端で引き受けている。
    """
    found = {("T2", 1, W["E1"]["source"])}
    for key, o in W.items():
        if o["kind"] == "question" and o["by"] == "K":
            found.add((key, 1, o["source"]))
        if o["kind"] == "run" and o["executor"] == "K":
            found.add((key, None, o["source"]))
            if o["report"]:
                told = W[o["report"]]
                parts = [(key, None), (o["report"], None)] + told["artifacts"]
                parts += [(o["task"], o["tver"])] if o["state"] == "succeeded" else []
                found |= {(k, v, told["source"]) for k, v in parts}
    order = sorted(found, key=lambda own: (W[own[0]]["updated"], W[own[0]]["id"]), reverse=True)
    return [use(k, "source", to, at=r(k, v)) for k, v, to in order]


SAID = said_by_k()
example("links.thread", "ほかの製品の参照も、文字列で引ける。箇所を省くと、そのThreadの全部。発端は、その操作が変えたもののすべてについて、使った時の版を付けて返す",
        ["acz:thread/" + ulid("thread-K"), "--limit", "2"], {"ref": "acz:thread/" + ulid("thread-K"), "items": SAID[:2]}, env=CLAUDE,
        more={"limited": len(SAID) - 2, "withheld": 0, "next": SAID[1]["ref"].split("/")[1].split("@")[0]})
GEN = ulid("generation", 0)
example("changes.start", "今の位置だけを知る。全体を読む前に呼ぶ", [], {"position": GEN + ":412", "items": []}, actor="U", env={"WMH_FOR": "human"})
example("changes.ok", "位置の後に変わったもの。題と要点は含めない", ["--after", GEN + ":407"], {"position": GEN + ":412", "items": [
    {"ref": r("E2"), "type": "run", "source": W["E2"]["source"], "actor": r("K"), "op": ulid("h5", 90), "at": at(90)},
    {"ref": r("A1", 2), "type": "version", "source": W["A1"]["source"], "actor": r("K"), "op": ulid("h5", 90), "at": at(90)},
    {"ref": r("R2"), "type": "created", "source": W["R2"]["source"], "actor": r("K"), "op": ulid("h5", 90), "at": at(90)},
    {"ref": r("T2", 2), "type": "state", "source": W["T2"]["source"], "actor": r("K"), "op": ulid("h5", 90), "at": at(90)},
    {"ref": r("G2", 1), "type": "assessment", "source": W["G2"]["source"], "actor": r("L"), "op": ulid("h6", 95), "at": at(95)}]}, actor="U",
        env={"WMH_FOR": "human"})
example("changes.more", "上限で切れたとき。position は返した所まで。limited が0になるまで、その位置から続ける", ["--after", GEN + ":407", "--limit", "2"], {
    "position": GEN + ":409", "items": [
        {"ref": r("E2"), "type": "run", "source": W["E2"]["source"], "actor": r("K"), "op": ulid("h5", 90), "at": at(90)},
        {"ref": r("A1", 2), "type": "version", "source": W["A1"]["source"], "actor": r("K"), "op": ulid("h5", 90), "at": at(90)}]}, actor="U",
        env={"WMH_FOR": "human"}, more={"limited": 3, "withheld": 0, "next": GEN + ":409"})
example("changes.acceptance", "受入の取り消し。Taskの状態と、報告の受入を、別々に1件ずつ返す", ["--after", GEN + ":412", "--type", "state,acceptance"], {
    "position": GEN + ":415", "items": [
        {"ref": r("T6", 1), "type": "state", "source": W["T6"]["source"], "actor": r("L"), "op": ulid("h7", 97), "at": at(97)},
        {"ref": r("R4"), "type": "acceptance", "source": W["R4"]["source"], "actor": r("L"), "op": ulid("h7", 97), "at": at(97)}]}, actor="X", env=INDEX, more=UNTOLD)
example("changes.visibility", "公開範囲が変わった対象を1件ずつ返す。報告を厳しくすると、一緒に登録した成果物にも伝わる。どこにも送れなくなったものも、参照だけは返す", ["--after", GEN + ":412", "--type", "visibility,redacted"], {
    "position": GEN + ":416", "items": [
        {"ref": r("N1", 2), "type": "visibility", "source": W["N1"]["source"], "actor": r("U"), "op": ulid("h8", 98), "at": at(98)},
        {"ref": r("R2"), "type": "visibility", "source": W["R2"]["source"], "actor": r("U"), "op": ulid("h8", 98), "at": at(98)},
        {"ref": r("A1", 2), "type": "visibility", "source": W["A1"]["source"], "actor": r("U"), "op": ulid("h8", 98), "at": at(98)},
        {"ref": r("N1", 1), "type": "redacted", "source": W["N1"]["source"], "actor": r("U"), "op": ulid("h9", 99), "at": at(99)}]}, actor="X", env=INDEX, more=UNTOLD)
example("changes.denied-for-index", "どのプロバイダにも送れなくなった問いに、答えが届き、確定した。待っている製品が知れるように、参照だけを返す。結び付きの変更は、件数だけになる", ["--after", GEN + ":416"], {
    "position": GEN + ":420", "items": [
        {"ref": cur("Q4"), "type": "visibility", "source": W["Q4"]["source"], "actor": r("U"), "op": ulid("h12", 101), "at": at(101)},
        {"ref": cur("Q4"), "type": "answer", "source": W["Q4"]["source"], "actor": r("U"), "op": ulid("h13", 102), "at": at(102)},
        {"ref": cur("Q4"), "type": "state", "source": W["Q4"]["source"], "actor": r("U"), "op": ulid("h14", 103), "at": at(103)}]}, actor="X", env=INDEX,
        more={"limited": 0, "withheld": 1, "next": None})
example("changes.wait-timeout", "待っても変化がなかったとき", ["--after", GEN + ":412", "--wait", "30"], {"position": GEN + ":412", "items": []},
        actor="U", env={"WMH_FOR": "human"})
example("changes.resync", "控えから復元した後。全体を読み直す", ["--after", ulid("old-generation", 0) + ":350"],
        error=err("resync", "渡された位置は、復元する前のもの。全体を読み直してください", nxt=["list", "changes"]), actor="U", env={"WMH_FOR": "human"})
example("changes.after-restore", "控えから戻した後に、初めから読む。控えの後に作って、消したものと厳しくしたものは、もう開けないが、参照だけが出る。控えより前の、もう済んだ変化も一緒に返る", ["--after", ulid("restored-generation", 0) + ":0", "--type", "redacted,visibility"], {
    "position": ulid("restored-generation", 0) + ":414", "items": [
        {"ref": r("R8"), "type": "visibility", "source": W["R8"]["source"], "actor": r("U"), "op": ulid("h-loosen-R8", 60), "at": at(60)},
        {"ref": "wmh:doc/" + ulid("lost-doc-1", 90) + "@1", "type": "redacted", "source": None, "actor": r("U"), "op": ulid("h15", 104), "at": at(104)},
        {"ref": "wmh:doc/" + ulid("lost-doc-2", 91), "type": "visibility", "source": None, "actor": r("U"), "op": ulid("h16", 105), "at": at(105)}]}, actor="X", env=INDEX, more=UNTOLD)
example("project-list.ok", "Projectの一覧", [], {"items": [item("P")]}, env=CLAUDE)
example("actor-list.ok", "Actorの一覧。種別は後から変わらない", [], {"items": [item(k) for k in ("U", "D", "L", "K", "X", "Y")]}, env=CLAUDE)


def grant(g):
    gid, target, right, frm, to, deleg, m = g
    return {"id": ulid(gid, m), "target": r(target), "right": right, "from": r(frm), "to": r(to), "may_delegate": deleg, "effective": True,
            "at": at(m), "proxy": None, "on_behalf_of": r(frm) if right == "answer" else None}


def told(g):
    """`history` に示す、権利の中身。いま効いているかは入れない。"""
    return {k: v for k, v in grant(g).items() if k in ("id", "right", "to", "may_delegate", "on_behalf_of")}


# T1は、起票した20分に依頼して第1版になり、60分の直しで第2版になった。
G1 = next(g for g in GRANTS if g[0] == "g1")
example("history.rights", "任せて、後で取り消した権利の履歴。取り消した後でも、何をだれに任せたかを、中身で返す", [r(G1[1])], {"ref": r(G1[1]), "events": [
    dict(event(G1[6], "rights", r(G1[1], 1), G1[3], "hg1", None, None, ulid("g1", G1[6])), grant=told(G1)),
    dict(event(100, "rights", r(G1[1], 2), G1[3], "hg2", None, ulid("g1", G1[6]), None, "担当を替える"), grant=told(G1))]}, env=CLAUDE)
example("grant-list.ok", "任せた権利の一覧", ["--to", r("L")], {"grants": sorted((grant(g) for g in GRANTS if g[4] == "L"), key=lambda g: g["id"])}, env=CLAUDE, more=UNTOLD)

# ==== 変更の操作（成功） ====
H = {"WMH_FOR": "human"}
example("init.ok", "領域と最初の管理者を作る。共通の設定ファイル cosmos.toml がなければ、データの根元を書いて作る", ["--data", "D:/cosmos"], {
    "data_root": "D:/cosmos", "settings": "created", "admin": r("U")}, given={"admin_name": "利用者"}, env=H)
example("project-add.ok", "Projectの登録。管理者だけ", [], given={"title": "家計簿アプリ", "summary": "架空の二つ目のProject"}, actor="U", env=H,
        change=[new("project", "p2", "active")])
example("actor-add.ok", "エージェントの登録", [], given={"name": "実装担当2", "kind": "agent"}, actor="L", env=CLAUDE,
        change=[new("actor", "k2", "active")])
example("goal-add.ok", "候補を作る。題だけでよい", [], given={"title": "写真を人ごとに探せる", "requester": r("U"), "projects": [r("P")]}, actor="D",
        env=CLAUDE, change=[new("goal", "g9", "candidate")])
example("goal-edit.ok", "取り組み中の定義を変えると、次の版になる", [r("G1"), "--source", turn("D", 13)], given={
    "criteria": [{"id": ulid("c1", 1), "text": "撮影日のない写真も、抜けずに一覧に出る"},
                 {"id": ulid("c2", 1), "text": "試した5人の全員が、目当ての写真を1分以内に見つける"}]}, actor="U", env=H, change=[ch("G1", version=2)])
example("goal-start.ok", "候補を、取り組み中にする", [r("G3")], given={}, actor="U", env=H, change=[ch("G3", "active", 1)])
example("goal-require.ok", "条件に、必要な子の目標を結ぶ", [r("G1")], given={"criterion": ulid("c1", 1), "child": r("G2")}, actor="U", env=H,
        change=[ch("G1", version=2)])
example("goal-assess.ok", "条件を、根拠を付けて評価する", [r("G2")], given={"criterion": ulid("c3", 1), "result": "met", "evidence": [r("R4")],
        "note": "1000枚で3回測った"}, actor="L", env=CLAUDE, change=[ch("G2")])
example("goal-assess.by-child", "必要な子の目標がある条件。子が達成されているので、根拠を省いて「満たした」にできる", [r("G6")], given={
    "criterion": ulid("c7", 1), "result": "met"}, actor="L", env=CLAUDE, change=[ch("G6")])
example("goal-assess.unmet", "満たしていないとする。根拠は要らない", [r("G1")], given={"criterion": ulid("c2", 1), "result": "unmet", "note": "3人のうち1人が2分かかった"},
        actor="L", env=CLAUDE, change=[ch("G1")])
example("goal-achieve.ok", "達成を確定する", [r("G2"), "--expect", "9"], given={}, actor="U", env=H, change=[ch("G2", "achieved")])
example("goal-abandon.ok", "目標を中止する", [r("G3")], given={"reason": "今期は行わない"}, actor="U", env=H, change=[ch("G3", "abandoned")])
example("goal-reopen.ok", "中止した目標を再開する", [r("G4")], given={"reason": "要望があった"}, actor="U", env=H, change=[ch("G4", "active")])
example("question-ask.ok", "利用者に尋ねる", [], given={
    "kind": "decide", "to": r("U"), "title": "読み取れない写真を知らせるか", "text": "読み取れない写真があったとき、画面で知らせるかを決めてください。",
    "options": [{"label": "知らせる"}, {"label": "知らせない"}], "recommended": 1, "recommended_reason": "抜けに気付けるため", "links": [r("T2")]},
        actor="K", env=CLAUDE, change=[new("question", "q6", "open", 1)])
example("question-ask.group", "関係する問いを、一つの組にして尋ねる", [], given={"group_title": "一覧の見せ方", "questions": [
    {"kind": "decide", "to": r("U"), "title": "1画面に何枚出すか", "text": "一覧の1画面に出す枚数を決めてください。", "options": [{"label": "20枚"}, {"label": "50枚"}],
     "recommended": 2, "recommended_reason": "めくる回数が減るため", "links": [r("T3")]},
    {"kind": "decide", "to": r("U"), "title": "日付の見出しを付けるか", "text": "日ごとの見出しを付けるかを決めてください。", "options": [{"label": "付ける"}, {"label": "付けない"}],
     "recommended": 1, "recommended_reason": "区切りが分かるため", "links": [r("T3")]}]}, actor="K", env=CLAUDE,
        change=[new("question", "q7", "open", 1), new("question", "q8", "open", 1)])
example("question-ask.decided", "会話で決まったことを、起票と確定を一度に残す。代理の記録になる",
        ["--decided-by", r("U"), "--source", turn("D", 14)], given={
            "kind": "decide", "to": r("U"), "title": "一覧の背景の色", "text": "一覧の背景の色を決める。", "conclusion": {"text": "白にする。"}, "links": [r("T1")]},
        actor="D", env=CLAUDE, change=[new("question", "q9", "resolved", 1)],
        warnings=[{"code": "proxy_unreviewed", "message": "代理の記録。判断した人が確かめるまで「未確認」と示す", "ref": new("question", "q9", "resolved", 1)["ref"]}])
example("question-edit.ok", "問いを直すと、次の版になる", [r("Q1")], given={"options": [{"label": "いちばん上"}, {"label": "いちばん下"}], "recommended": 2},
        actor="K", env=CLAUDE, change=[ch("Q1", version=2)])
example("question-answer.counter", "質問を返す。問いは未解決のまま残る", [r("Q1")], given={"kind": "counter", "text": "撮影日のない写真は何枚くらいありますか。"}, actor="U",
        env=H, change=[ch("Q1")])
example("question-conclude.ok", "宛先の人が、答えを確定する", [r("Q1"), "--expect", "1", "--channel", "screen"], given={"choice": 2}, actor="U", env=H,
        change=[ch("Q1", "resolved")])
example("question-conclude.many", "推奨をまとめて承認する。答えは問いごとに残る", ["--channel", "screen"], given={"items": [
    {"question": r("Q1"), "expect": 1, "choice": 2}, {"question": r("Q4"), "expect": 1, "choice": 2}]}, actor="U", env=H,
        change=[ch("Q1", "resolved"), ch("Q4", "resolved")])
example("question-conclude.first", "利用者に認められたリードが、先に答える", [r("Q1"), "--expect", "1"], given={"choice": 2, "text": "割合が3%なので、下でよい。",
        "evidence": [r("Q2", 1)]}, actor="L", env=CLAUDE, change=[ch("Q1", "resolved")])
example("question-defer.ok", "保留にする", [r("Q1")], given={"condition": "撮影日のない写真の割合が分かったら"}, actor="U", env=H, change=[ch("Q1", "deferred")])
example("question-withdraw.ok", "質問した側が取り下げる", [r("Q1")], given={"reason": "先に割合を調べることにした"}, actor="K", env=CLAUDE,
        change=[ch("Q1", "withdrawn")])
example("question-reopen.ok", "終結した決定を考え直す。次の版になる", [r("Q3")], given={"reason": "使ってみて合わなかった"}, actor="U", env=H,
        change=[ch("Q3", "open", 2)])
example("task-add.draft", "下書き。題だけでよい", [], given={"title": "並べ替えを覚えておく"}, actor="K", env=CLAUDE, change=[new("task", "t20", "draft")])
example("task-add.child", "リードが、分担のTaskを自分の依頼として起票し、すぐ依頼できる状態にする", [], given={
    "title": "並べ替えの速さを確かめる", "parent": r("T1"), "requester": r("L"), "assignee": r("K"), "purpose": "枚数が増えても使えることを確かめる",
    "conditions": ["1万枚で並べ替えた時間を報告する"], "ready": True}, actor="L", env=CLAUDE, change=[new("task", "t21", "ready", 1), ch("T1")])
example("task-add.start", "小さな仕事を、起票から開始まで一度に行う", [], given={
    "title": "見出しの誤字を直す", "requester": r("U"), "assignee": r("U"), "purpose": "見出しの誤字をなくす", "conditions": ["見出しに誤字がない"], "start": True},
        actor="U", env=H, change=[new("task", "t22", "in_progress", 1), new("run", "e22", "running")])
example("task-edit.definition", "条件を足す。次の版になる", [r("T1"), "--source", turn("D", 15), "--decided-by", r("U")], given={
    "conditions": ["新しい順と古い順を選べる", "撮影日のない写真も一覧に出る", "スマホの幅でも使える"]}, actor="D", env=CLAUDE, change=[ch("T1", version=3)],
        warnings=[{"code": "proxy_unreviewed", "message": "代理の記録。判断した人が確かめるまで「未確認」と示す", "ref": r("T1", 3)}])
example("task-edit.detach", "不要になった子を、理由を残して親から外す", [r("T4")], given={"parent": None, "reason": "まとめは報告に含めることにした"}, actor="L", env=CLAUDE,
        change=[ch("T4"), ch("T1")])
example("task-ready.ok", "依頼できる状態にする。第1版が決まる", [r("T11")], given={}, actor="L", env=CLAUDE, change=[ch("T11", "ready", 1)])
example("task-take.ok", "引き受ける", [r("T9")], given={}, actor="K", env=CLAUDE, change=[ch("T9", "in_progress")])
example("task-wait.ok", "外部の都合を、待つ理由として足す", [r("T5")], given={"kind": "external", "text": "測る写真が届くのを待っている", "blocks": True}, actor="K",
        env=CLAUDE, change=[ch("T5")])
example("task-wait.clear", "待つ理由を外す", [r("T3")], given={"clear": ulid("w1", 70)}, actor="L", env=CLAUDE, change=[ch("T3")])
example("task-depend.ok", "先のTaskの完了を待つ", [r("T9")], given={"on": r("T3"), "kind": "done"}, actor="L", env=CLAUDE, change=[ch("T9")])
example("task-accept.ok", "報告を受け入れる", [r("T2"), "--expect", "17"], given={"report": r("R2")}, actor="L", env=CLAUDE,
        change=[ch("T2", "done"), ch("R2", "accepted")])
example("task-accept.meets-current", "古い版で行った報告を、今の条件も満たすと示して受け入れる", [r("T13"), "--expect", "10"], given={
    "report": r("R7"), "meets_current": True, "note": "元に戻せることは、画面で確かめた"}, actor="U", env=H, change=[ch("T13", "done"), ch("R7", "accepted")],
        warnings=[{"code": "older_version", "message": "報告は、今より古い版で行われた", "ref": r("R7")}])
example("task-return.ok", "差し戻す", [r("T2"), "--expect", "17"], given={"reason": "壊れた写真ファイルで確かめていない"}, actor="L", env=CLAUDE,
        change=[ch("T2", "in_progress"), ch("R2", "returned")])
example("task-correct.ok", "受入を取り消し、同じTaskを再開する。使っている対象を知らせる", [r("T6")], given={"reason": "スマホで表示が崩れる"}, actor="L", env=CLAUDE,
        change=[ch("T6", "in_progress"), ch("R4", "returned")],
        warnings=[{"code": "used_by", "message": "この報告を根拠にした条件に「要再確認」が付いた", "ref": r("G2", 1)}])
example("task-cancel.with-children", "親と一緒に中止する。残すと選んだものは、親から外れる", [r("T1")], given={"reason": "進め方を変える", "keep": [r("T2")]}, actor="U",
        env=H, change=[ch("T1", "cancelled"), ch("T3", "cancelled"), ch("T4", "cancelled"), ch("T2")])
example("task-reopen.ok", "中止したTaskを、下書きに戻す", [r("T10")], given={"reason": "地図の部品が使えるようになった"}, actor="U", env=H, change=[ch("T10", "draft")])
example("run-start.ok", "実行を始める", [r("T1")], given={}, actor="L", env=CLAUDE, change=[new("run", "e30", "running"), ch("T1")])
example("run-report.succeeded", "成功を報告する。実行、報告、成果物の版、Taskの状態を一度に保存する", [r("E3")], given={
    "result": "succeeded", "summary": "1000枚の取り込みに平均42秒かかった", "body": "3回測り、41秒、42秒、43秒だった。", "checked": "1000枚で3回",
    "unchecked": "ほかのPCでの時間", "artifacts": [{"title": "測った結果の表", "kind": "data", "place": "git:%s@%s:data/import.csv" % (REPO, C2)}]}, actor="K",
        env=CLAUDE, change=[ch("E3", "succeeded"), new("report", "r30", "pending"), new("artifact", "a30", "available", 1), ch("T5", "in_review")])
example("run-report.checks", "受入条件ごとに、どう確かめたかを付ける。書かない条件があってもよく、受入の決まりは変わらない", [r("E3")], given={
    "result": "succeeded", "summary": "1000枚の取り込みに平均42秒かかった", "body": "3回測り、41秒、42秒、43秒だった。",
    "checks": [{"condition": ulid("k6", 1), "result": "met", "how": "3回の時間と、測ったPCの条件を本文に書いた"}]}, actor="K",
        env=CLAUDE, change=[ch("E3", "succeeded"), new("report", "r34", "pending"), ch("T5", "in_review")])
example("run-report.conversation-value", "送れないものを読んだ会話での報告。報告の値が、会話の値に合わせて厳しくなる", [r("E3")], given={
    "result": "succeeded", "summary": "預かった写真でも、平均44秒で取り込めた", "body": "3回測り、43秒、44秒、45秒だった。", "checked": "預かった写真1000枚で3回"}, actor="K", env=WITH_FILE,
        change=[ch("E3", "succeeded"), new("report", "r32", "pending"), ch("T5", "in_review")],
        warnings=[{"code": "stricter_applied", "message": "会話で読んだものに合わせ、公開範囲を厳しくした", "ref": "wmh:report/" + ulid("new-r32", NOW)}],
        ai_file=([{"ai": ALLOW}, line("N3", 1)], [{"ai": ALLOW}, line("N3", 1)]))
example("run-report.failed", "失敗を報告する。Taskは作業中のまま", [r("E3")], given={
    "result": "failed", "summary": "取り込みが途中で止まった", "body": "700枚目で止まった。原因は分かっていない。"}, actor="K", env=CLAUDE,
        change=[ch("E3", "failed"), new("report", "r31", "recorded"), ch("T5")])
example("run-report.old-version", "引き受けた後にTaskの版が変わった。読んだ版を付けて、作業へ直接報告する。その版の報告として残る", [r("T1", 1)], given={
    "result": "failed", "summary": "新しい順には並べられたが、古い順で止まった", "body": "古い順を選ぶと、一覧が開かなかった。原因は分かっていない。"}, actor="L", env=CLAUDE,
        change=[new("run", "e33", "failed"), new("report", "r33", "recorded"), ch("T1")],
        warnings=[{"code": "older_version", "message": "報告は、今より古い版で行われた", "ref": "wmh:report/" + ulid("new-r33", NOW)}])
example("run-settle.unknown", "担当のエージェントが落ちた実行を「不明」にする", [r("E3")], given={"to": "unknown", "reason": "会話が止まり、続きが分からない"}, actor="U",
        env=H, change=[ch("E3", "unknown"), ch("T5")])
example("artifact-add.ok", "成果物を登録する", [], given={"title": "試写の映像", "kind": "video", "place": "file:preview/0401.mp4", "availability": "available"}, actor="K",
        env=CLAUDE, change=[new("artifact", "a31", "available", 1)])
example("artifact-version.ok", "新しい版を足す", [r("A1")], given={"place": "git:%s@%s" % (REPO, C3), "made_from": [r("A1", 2)]}, actor="K", env=CLAUDE,
        change=[ch("A1", version=3)])
example("artifact-integrated.ok", "取り込んだことを記録する", [r("A2", 1)], given={"into": "写真整理アプリ 配布用", "as": "git:%s@%s" % (REPO, C3)}, actor="L",
        env=CLAUDE, change=[ch("A2")])
example("artifact-integrated.not-accepted", "受け入れていない版でも、事実として残す。知らせが付く", [r("A1", 2)], given={"into": "写真整理アプリ main",
        "as": "git:%s@%s" % (REPO, C3)}, actor="L", env=CLAUDE, change=[ch("A1")],
        warnings=[{"code": "not_accepted", "message": "この版は、まだ受け入れられていない。依存は解けない", "ref": r("T2")}])
example("doc-add.ok", "文書を足す", [], given={"title": "一覧の見せ方の検討", "body": "# 一覧の見せ方\n\n二つの案を比べる。\n", "state": "draft", "projects": [r("P")]},
        actor="L", env=CLAUDE, change=[new("doc", "n9", "draft", 1)])
example("doc-revise.ok", "文書の新しい版。元にした版の更新番号を渡す。前の版を挙げている、終わっていない対象を知らせる", [r("N1"), "--expect", "3"], given={
    "body": "# 撮影日の読み取り方の検討\n\n写真の中の記録を先に見る。なければ、日付なしとする。\n", "note": "説明を短くした"}, actor="L", env=CLAUDE,
        change=[ch("N1", version=3)],
        warnings=[{"code": "used_by", "message": "これを使っている対象がある。見直してください", "ref": x} for x in (r("Q5", 1), r("Q1", 1), r("T2", 2))])
example("doc-revise.title", "題とProjectだけを直す。版は増えない", [r("N1"), "--expect", "3"], given={"title": "撮影日の読み取り方", "projects": [r("P")]}, actor="L", env=CLAUDE,
        change=[ch("N1")])
example("grant-give.ok", "受入を任せる", [r("T3")], given={"right": "accept", "to": r("D"), "may_delegate": False}, actor="L", env=CLAUDE,
        data={"grant": ulid("g30", NOW)}, change=[ch("T3")])
example("grant-give.answer", "自分宛ての問いに、先に答えることを任せる。on_behalf_of は誰宛ての問いかで、省くと任せる本人", [r("T5")],
        given={"right": "answer", "to": r("D"), "may_delegate": True, "on_behalf_of": r("U")}, actor="U", env=H, data={"grant": ulid("g33", NOW)}, change=[ch("T5")])
example("grant-give.own-results", "上の目標の決定権者が、自分の結果を受け入れてよいと許す", [r("T7")], given={"right": "own-results", "to": r("L")}, actor="U", env=H,
        data={"grant": ulid("g31", NOW)}, change=[ch("T7")])
example("grant-give.own-results-by-director", "受入を「さらに任せてよい」として任されたディレクターが、リードの自己受入を許す", [r("T8")],
        given={"right": "own-results", "to": r("L")}, actor="D", env=CLAUDE, data={"grant": ulid("g32", NOW)}, change=[ch("T8")])
example("grant-revoke.ok", "任せた権利を取り消す。その先に任せた分も止まる", [], given={"grant": ulid("g1", 21), "reason": "担当を替える"}, actor="U", env=H, change=[ch("T1")])
example("grant-take-over.ok", "管理者が、対象の権利を引き取る。前の決定権者が任せた権利は止まる", [r("T3")], given={}, actor="U", env=H, change=[ch("T3")])
example("link-add.ok", "決定を反映した場所と版を結ぶ", [r("Q3")], given={"to": "git:%s@%s:docs/list.md" % (REPO, C2), "role": "reflected_in"}, actor="L", env=CLAUDE,
        change=[ch("Q3")])
example("link-remove.ok", "結び付きを外す", [r("Q3")], given={"to": "git:%s@%s:docs/list.md" % (REPO, C1), "role": "reflected_in"}, actor="L", env=CLAUDE,
        change=[ch("Q3")])
example("visibility.stricter", "人が、Taskをcodexに送れないようにする。下のTask、結んだ問い、報告にも伝わり、変わったものを全部返す", [r("T1")], given={"ai": NO_CODEX}, actor="U", env=H,
        change=[ch("T1"), ch("T2"), ch("T3"), ch("T4"), ch("R1"), ch("R2"), ch("A1"), ch("Q1"), ch("Q2"), ch("Q3"), ch("Q5"), ch("Q7"), ch("Q9")])
example("visibility.only-this", "人が、結んだ記録には当てはめずに厳しくする。元にした報告と成果物には伝わる", [r("T2")], given={"ai": NO_CODEX, "linked": False}, actor="U", env=H,
        change=[ch("T2"), ch("R1"), ch("R2"), ch("A1")])
example("visibility.report", "登録済みの報告と成果物を、一度に厳しくする。版は増えない", [r("R4"), r("A2")], given={"ai": NO_CODEX, "reason": "預かった写真が写っている"},
        actor="L", env=CLAUDE, change=[ch("R4"), ch("A2")])
example("visibility.person-loosens", "人が本人として緩める", [r("T12")], given={"ai": ALLOW}, actor="U", env=H, change=[ch("T12")])
example("project-edit.ok", "Projectの名前を変える。参照は変わらない", [r("P")], given={"title": "写真整理"}, actor="U", env=H, change=[ch("P")])
example("actor-edit.retire", "活動を終えた印を付ける。新しい担当や宛先に選べなくなる", [r("K")], given={"state": "retired"}, actor="U", env=H, change=[ch("K", "retired")])
example("visibility.note-failed", "控えの場所の記録に書けなくても、厳しくすることは止めない", [r("A2")], given={"ai": NO_CODEX}, actor="L", env=CLAUDE, change=[ch("A2")],
        warnings=[{"code": "backup_note_failed", "message": "控えの場所の記録に書けなかった。次の操作で足す"}])
BK0 = {"id": ulid("backup0", 6), "at": at(6), "by": r("U"), "place": "backups/wmh-20300401-0906.sqlite3", "schema": 1, "position": GEN + ":6", "objects": 6}
BK = {"id": ulid("backup1", 30), "at": at(30), "by": None, "place": "backups/wmh-20300401-0930.sqlite3", "schema": 1, "position": GEN + ":120", "objects": 41}
BK2 = dict(BK, id=ulid("backup2", NOW), at=at(NOW), place="backups/wmh-20300401-1040.sqlite3", position=GEN + ":412", objects=68)
example("backup-create.ok", "控えを作り、開けることと件数を確かめる", [], {"backup": dict(BK2, by=r("X"))}, given={}, actor="X", env=INDEX)
example("backup-create.to-by-person", "人が、控えをほかの場所へ書く。控えの後の記録も一緒に写す", [], {"backup": dict(BK2, by=r("U"), place="外付けの保存場所/wmh-20300401-1040.sqlite3")},
        given={"to": "外付けの保存場所"}, actor="U", env=H)
example("backup-list.ok", "控えの一覧。by は作り手で、自動で作ったものは null", [], {"backups": [BK, BK0]}, env=CLAUDE)
example("backup-verify.ok", "控えが壊れていないかを確かめる", [BK["id"]], {"backup": BK, "good": True, "problems": []}, env=CLAUDE)
example("backup-restore.ok", "控えから戻す。今のDBが読めたので、番号を引き継ぎ、厳しくした公開範囲と消した本文を当て直した", [], {
    "backup": BK, "position": ulid("generation2", NOW) + ":124", "numbers": "carried", "reapplied": {"visibility": 3, "redacted": 1},
    "previous_place": "backups/wmh-20300401-1040.sqlite3", "complete": True}, given={"backup": BK["id"]}, actor="U", env=H)
example("backup-restore.database-broken", "今のDBが読めない。番号は飛ばし、控えの後の記録から当て直した。壊れたファイルは移して残した", [], {
    "backup": BK, "position": ulid("generation3", NOW) + ":125", "numbers": "skipped", "reapplied": {"visibility": 4, "redacted": 1},
    "previous_place": "backups/broken-20300401-1040", "complete": True}, given={"backup": BK["id"]}, actor="U", env=H,
    warnings=[{"code": "restore_may_miss", "message": "今のDBが読めないまま戻した。控えの場所の記録に書けなかったことがあれば、当て直せていない"}])
example("backup-restore.tried", "戻す前に試す。何も変えない。戻すまで決まらない position と previous_place は null", ["--dry-run"], {
    "backup": BK, "position": None, "numbers": "carried", "reapplied": {"visibility": 3, "redacted": 1}, "previous_place": None, "complete": True,
    "database": "readable", "resync": True}, given={"backup": BK["id"]}, actor="U", env=H)
example("backup-restore.tried-broken", "今のDBが読めないまま、試す。番号は飛ばすことになる", ["--dry-run"], {
    "backup": BK, "position": None, "numbers": "skipped", "reapplied": {"visibility": 4, "redacted": 1}, "previous_place": None, "complete": True,
    "database": "broken", "resync": True}, given={"backup": BK["id"]}, actor="U", env=H,
    warnings=[{"code": "restore_may_miss", "message": "今のDBが読めない。控えの場所の記録に書けなかったことがあれば、戻しても当て直せない"}])
example("redact.count-needed", "短い文字列を、件数を確かめずに消そうとした。何も消さない", ["--match", "-", "--reason", "暗証の番号を書いていた"], actor="U", env=H,
        error=err("blocked", "短い文字列なので、消す前に件数を確かめる。今は5件に当たる。--dry-run で見て、--count で渡す", rule="WMH-27", nxt=["redact --dry-run"]))
example("redact.count-given", "一覧で見た件数を渡して、短い文字列を消す", ["--match", "-", "--count", "5", "--reason", "暗証の番号を書いていた"], {
    "found": [{"ref": r("R4"), "field": "body", "count": 1}, {"ref": r("N1", 1), "field": "body", "count": 2}, {"ref": r("N1", 2), "field": "body", "count": 2}],
    "erased": True, "pending": False, "backups_erased": 12, "outside": []}, actor="U", env=H)
example("redact.op-mismatch", "消した後に、同じ文字列がまた書かれた。同じ操作IDで送り直しても、消さない", ["--match", "-", "--reason", "APIキーを貼り付けていた"], actor="U", env=H,
        error=err("op_mismatch", "この操作IDの消去は終わっている。同じ文字列が、その後にまた書かれている。消すなら、新しい操作IDで行う", rule="WMH-10"))
example("export.ok", "すべての版と公開範囲の値を、1行に1件のJSONで書き出す。人が行う", [], {
    "place": "外付けの保存場所/wmh-20300401.jsonl", "at": at(NOW), "schema": 1, "objects": 68, "bytes": 91824, "sha256": "ab" * 32},
        given={"to": "外付けの保存場所/wmh-20300401.jsonl"}, actor="U", env=H)
example("review.confirm", "代理の記録を認める", [], given={"items": [{"record": ulid("rec1", 53), "action": "confirm"}]}, actor="U", env=H, change=[ch("Q3")])
example("review.cancel", "代理の記録を取り消す。問いは未解決に戻る", [], given={"items": [{"record": ulid("rec1", 53), "action": "cancel", "reason": "まだ決めていない"}]},
        actor="U", env=H, change=[ch("Q3", "open", 2)])
example("review.by-proxy", "エージェントが、代理の記録を、本人が確かめたことにして残そうとした", ["--decided-by", r("U"), "--source", turn("D", 17)],
        given={"items": [{"record": ulid("rec1", 53), "action": "confirm"}]}, actor="D", env=CLAUDE,
        error=err("needs_person", "代理の記録を確かめるのは、判断した本人が行う。代わりに記録できない", rule="WMH-25"))
example("redact.look", "消す前に、同じ文字列のある所を一覧で見る。文字列は標準入力で渡す", ["--match", "-", "--dry-run"], {
    "found": [{"ref": r("R4"), "field": "body", "count": 1}, {"ref": r("N1", 1), "field": "body", "count": 2}, {"ref": r("N1", 2), "field": "body", "count": 2}],
    "erased": False, "pending": False, "backups_erased": 0, "outside": []}, actor="U", env=H)
example("redact.ok", "消す。控えの中も消す。ほかの場所の写しは一覧で知らせる", ["--match", "-", "--reason", "APIキーを貼り付けていた"], {
    "found": [{"ref": r("R4"), "field": "body", "count": 1}, {"ref": r("N1", 1), "field": "body", "count": 2}, {"ref": r("N1", 2), "field": "body", "count": 2}],
    "erased": True, "pending": False, "backups_erased": 12, "outside": [{"kind": "backup_copy", "place": "外付けの保存場所", "at": at(40)}]}, actor="U", env=H,
        warnings=[{"code": "revoke_secret", "message": "AIに送った分は消えない。APIキーそのものを無効にしてください"}])

# ==== 断る例 ====
example("task-add.no-title", "入力の形が違う", [], given={"purpose": "題を書き忘れた"}, actor="K", env=CLAUDE,
        error=err("invalid_input", "題がない", missing=[("title", "題は必ず要る")]))
example("task-add.person-by-env", "人を環境変数で渡した", [], given={"title": "題"}, env={"WMH_FOR": "ai:claude", "WMH_ACTOR": r("U")},
        error=err("invalid_input", "人は環境変数で渡せない。--as で渡してください", nxt=["--as"]))
example("task-add.no-actor", "操作する人の指定がない", [], given={"title": "題"}, env=CLAUDE,
        error=err("invalid_input", "操作する人の指定がない", missing=[("as", "--as か WMH_ACTOR が要る")]))
example("task-add.other-actor", "渡された担当を、引数で別の担当に替えようとした", [], given={"title": "題"}, actor="L", env={"WMH_FOR": "ai:claude", "WMH_ACTOR": r("K")},
        error=err("not_permitted", "操作する人は、環境変数で渡されている。引数では、ほかの人に替えられない", rule="WMH-40"))
example("show.other-reader", "codexの担当が、引数で claude を名乗った", [r("N3"), "--for", "ai:claude"], env={"WMH_FOR": "ai:codex", "WMH_ACTOR": r("K")},
        error=err("not_permitted", "読む相手は、ai:codex として渡されている。引数では、ほかの相手に替えられない", rule="WMH-40"))
example("task-take.unknown", "存在しない", [UNKNOWN], given={}, actor="K", env=CLAUDE, error=err("not_found", "見つからない", refs=[UNKNOWN]))
example("task-take.withheld", "このプロバイダに送れない対象は、操作もできない", [r("T12")], given={}, actor="K", env=CODEX,
        error=err("withheld", "codex には送れない", rule="WMH-17", refs=[r("T12")]))
example("task-depend.withheld", "相手に送れない対象に結ぼうとした。題は出さず、参照だけを示す", [r("T9")], given={"on": r("T12"), "kind": "done"}, actor="L", env=CODEX,
        error=err("withheld", "渡された対象のうち1件は、codex に送れない", rule="WMH-17", refs=[r("T12")]))
example("task-accept.not-permitted", "受入を任されていない", [r("T2"), "--expect", "17"], given={"report": r("R2")}, actor="K", env=CLAUDE,
        error=err("not_permitted", "受入を任されていない", rule="WMH-8", refs=[r("T2")]))
example("task-accept.own-result", "エージェントが、自分の結果を受け入れようとした", [r("T7"), "--expect", "7"], given={"report": r("R5")}, actor="L", env=CLAUDE,
        error=err("not_permitted", "自分が実行した結果は、許可がなければ受け入れられない。上の目標の決定権者か管理者が許せる", rule="WMH-22",
                  nxt=["grant give"], refs=[r("G1")]))
example("grant-give.own-results-refused", "任せた相手から、自分の結果を受け入れてよいという許可は受けられない", [r("T7")], given={"right": "own-results", "to": r("L")}, actor="K",
        env=CLAUDE, error=err("not_permitted", "このTaskの受入を任せられる人でも、上のTask・Goalの決定権者でもない", rule="WMH-22", refs=[r("T7")]))
example("grant-give.on-behalf-misplaced", "answer のほかの権利に、on_behalf_of を付けた", [r("T5")], given={"right": "accept", "to": r("D"), "on_behalf_of": r("U")},
        actor="U", env=H, error=err("invalid_input", "on_behalf_of は、answer を任せるときだけ使える", missing=[("on_behalf_of", "answer のときだけ")], refs=[r("T5")]))
example("grant-take-over.by-agent", "エージェントが、権利を引き取ろうとした", [r("T3")], given={}, actor="D", env=CLAUDE,
        error=err("needs_person", "権利を引き取れるのは、管理者が本人として行うときだけ", rule="WMH-25", refs=[r("T3")]))
example("visibility.agent-reaches-links", "エージェントが、自分の判断で、結んだ記録まで厳しくしようとした", [r("T2")], given={"ai": NO_CODEX, "linked": True}, actor="L", env=CLAUDE,
        error=err("needs_person", "結んだ記録まで厳しくできるのは、人の判断のときだけ", refs=[r("T2")]))
example("goal-achieve.automation", "自動処理は判断できない", [r("G2"), "--expect", "9"], given={}, actor="X", env={"WMH_FOR": "index"},
        error=err("not_permitted", "自動処理は、達成を確定できない", rule="WMH-23", refs=[r("G2")]))
example("question-conclude.asker", "質問した側は、決める問いの答えを確定できない", [r("Q1"), "--expect", "1"], given={"choice": 2}, actor="K", env=CLAUDE,
        error=err("not_permitted", "この問いの答えは、宛先か、宛先が認めた相手が確定する", rule="WMH-21", nxt=["question withdraw"], refs=[r("Q1")]))
example("question-conclude.person-only", "「本人が答える」問いを、代理で記録しようとした", [r("Q4"), "--expect", "1", "--decided-by", r("U"), "--source", turn("D", 16)],
        given={"choice": 1}, actor="D", env=CLAUDE, error=err("needs_person", "この問いは、宛先の本人が画面かコマンドで答える", rule="WMH-25", refs=[r("Q4")]))
example("visibility.agent-loosens", "エージェントが、公開範囲を緩めようとした", [r("T12")], given={"ai": ALLOW}, actor="D", env=CLAUDE,
        error=err("needs_person", "公開範囲を緩められるのは、人が本人として行うときだけ", rule="WMH-26", refs=[r("T12")]))
example("export.by-agent", "エージェントが、全部を作業フォルダへ書き出そうとした", [], given={"to": "work/all.jsonl"}, actor="K", env=CLAUDE,
        error=err("needs_person", "すべての本文を書き出せるのは、人が本人として行うときだけ", rule="WMH-41"))
example("backup-create.to-by-agent", "エージェントが、控えを作業フォルダへ書こうとした。場所を指定しなければ作れる", [], given={"to": "work"}, actor="K", env=CLAUDE,
        error=err("needs_person", "控えをほかの場所へ書けるのは、人が本人として行うときだけ", rule="WMH-41", nxt=["backup create"]))
example("backup-restore.by-agent", "エージェントが、控えから戻そうとした", [], given={"backup": BK["id"]}, actor="D", env=CLAUDE,
        error=err("needs_person", "控えから戻せるのは、管理者が本人として行うときだけ", rule="WMH-41"))
example("actor-edit.last-admin", "最後の管理者を外そうとした", [r("U")], given={"admin": False}, actor="U", env=H,
        error=err("blocked", "管理者がいなくなる。先に、ほかの人を管理者にしてください", rule="WMH-24", refs=[r("U")]))
example("backup-restore.cannot-reapply", "控えの後に厳しくした公開範囲と、消した本文を、当て直せない", [], given={"place": "外付けの保存場所/wmh-0325.sqlite3"}, actor="U", env=H,
        error=err("blocked", "今のDBも、控えの場所の記録も読めない。控えの後に厳しくした公開範囲と消した本文が、元に戻る。承知の上なら続けられる", rule="WMH-37",
                  nxt=["backup restore --accept-loss"]))
example("task-ready.missing", "依頼に足りないものがある", [r("T4")], given={}, actor="L", env=CLAUDE,
        error=err("blocked", "受入条件がないため、依頼できない", rule="WMH-18", missing=[("conditions", "受入条件がない")], nxt=["task edit"], refs=[r("T4")]))
example("task-accept.old-version", "報告が、古い版で行われている", [r("T13"), "--expect", "10"], given={"report": r("R7")}, actor="U", env=H,
        error=err("blocked", "報告は第1版で行われた。今は第2版。今の条件も満たすと示すか、差し戻してください", rule="WMH-1",
                  nxt=["task accept --meets-current", "task return"], refs=[r("R7")]))
example("task-accept.children", "終わっていない子がある", [r("T8"), "--expect", "9"], given={"report": r("R6")}, actor="U", env=H,
        error=err("blocked", "終わっていない子が1件ある", rule="WMH-4", refs=[r("T9")]))
example("task-cancel.running", "動いている実行がある", [r("T5")], given={"reason": "後回しにする"}, actor="U", env=H,
        error=err("blocked", "動いている実行がある。終わらせるか、不明にしてから中止してください", rule="WMH-2", nxt=["run settle", "task cancel --end-runs"], refs=[r("E3")]))
example("run-start.waiting", "依存と、答えを待っている", [r("T3")], given={}, actor="K", env=CLAUDE,
        error=err("blocked", "先のTaskの取り込みと、問いの答えを待っている", rule="WMH-15", refs=[r("T2"), r("Q1")]))
example("task-depend.cancelled", "中止したTaskには依存できない", [r("T9")], given={"on": r("T10"), "kind": "done"}, actor="L", env=CLAUDE,
        error=err("blocked", "先のTaskは中止されているため、待っても解けない", rule="WMH-16", refs=[r("T10")]))
example("task-edit.cycle", "親子の循環になる", [r("T1")], given={"parent": r("T2")}, actor="U", env=H,
        error=err("blocked", "親にしようとしたTaskは、このTaskの下にある", rule="WMH-5", refs=[r("T2")]))
example("goal-achieve.unmet", "満たしていない条件がある", [r("G1"), "--expect", "5"], given={}, actor="U", env=H,
        error=err("blocked", "確かめていない条件が2つある", rule="WMH-6", missing=[
            (ulid("c1", 1), "この条件を確かめていない"), (ulid("c2", 1), "この条件を確かめていない")], nxt=["goal assess"], refs=[r("G1")]))
example("doc-add.secret", "秘密らしい文字列がある。場所だけを知らせる", [], given={"title": "つなぎ方", "body": "つなぎ方のメモ\nsk-EXAMPLEexample0123456789"}, actor="L", env=CLAUDE,
        error=err("blocked", "body の2行目に、APIキーの形をした文字列がある。消すか、秘密ではないと確かめてください", rule="WMH-28", nxt=["doc add --secret-checked"]))
example("task-accept.conflict", "読んだ後に変わった", [r("T2"), "--expect", "16"], given={"report": r("R2")}, actor="L", env=CLAUDE,
        error=err("conflict", "読んだ後に変わった。今の更新番号は17", rule="WMH-11", nxt=["show"], refs=[r("T2", 2)]))
example("run-report.version-changed", "引き受けた後にTaskの版が変わったのに、どの版の報告かを示さずに、作業へ直接報告した", [r("T1")], given={
    "result": "failed", "summary": "古い順で止まった", "body": "古い順を選ぶと、一覧が開かなかった。"}, actor="L", env=CLAUDE,
        error=err("conflict", "作業中になってから、Taskの版が変わった。読み直し、どの版の報告かを <作業>@<版> で示してください", rule="WMH-1",
                  nxt=["show", "run report"], refs=[r("T1", 2)]))
example("run-report.other-condition", "報告する版の作業にない条件を、checks に書いた", [r("E3")], given={
    "result": "succeeded", "summary": "1000枚の取り込みに平均42秒かかった", "body": "3回測った。",
    "checks": [{"condition": ulid("k1", 1), "result": "met"}]}, actor="K", env=CLAUDE,
        error=err("invalid_input", "条件ごとの確かめが、報告する版の受入条件に合わない", missing=[("checks", "報告する版の受入条件を、1回ずつ挙げる")], refs=[r("E3")]))
example("question-conclude.target-changed", "尋ねた後に、対象の文書に新しい版が出た", [r("Q5"), "--expect", "1"], given={"choice": 1}, actor="U", env=H,
        error=err("conflict", "対象の文書は第2版になっている。問いは第1版について尋ねている", rule="WMH-1", nxt=["show", "question conclude --for-old-target"],
                  refs=[r("N1", 2)]))
example("run-start.op-mismatch", "同じ操作IDで、内容が違う", [r("T1")], given={}, actor="L", env=CLAUDE,
        error=err("op_mismatch", "この操作IDは、別の内容で使われている", rule="WMH-10"))
example("init.other-place", "cosmos.toml に、別の場所が書いてある", ["--data", "D:/cosmos"], given={"admin_name": "利用者"}, env=H,
        error=err("blocked", "データの根元は、設定ファイルで E:/cosmos に決まっている。3製品で同じ場所を使うため、別の場所には作れない", nxt=["init"]))
example("task-add.busy", "ほかの変更、控え、控えから戻す操作のどれかが続いている。同じ操作IDで送り直せる", [], given={"title": "題"}, actor="K", env=CLAUDE,
        error=err("busy", "5秒待っても、ほかの変更、控え、控えから戻す操作のどれかが終わらなかった"))
example("resolve.unavailable", "DBを開けない", [r("T2")], error=err("unavailable", "領域 main のDBを開けない"), env=CLAUDE)
example("task-add.value-file-unreadable", "会話の値のファイルが読めない。書くものの値を決められないので、エージェントの書き込みを断る", [], given={"title": "題"}, actor="K",
        env=WITH_FILE, error=err("unavailable", "会話の値のファイルが読めない", rule="WMH-33"))
example("resolve.newer-database", "DBの形が、この実行ファイルより新しい。何も変えずに止まる", [r("T2")], env=CLAUDE,
        error=err("unsupported", "DBの形は第2版で、このWMHは第1版までしか扱えない。WMHを更新してください", rule="WMH-38"))
example("resolve.internal", "内部の異常", [r("T2")], error=err("internal", "内部の異常。記録の番号は控えにある"), env=CLAUDE)
example("list.unsupported", "この版では扱えない", ["blind"], error=err("unsupported", "盲検は、この版では扱えない"), env=CLAUDE)

if __name__ == "__main__":
    shutil.rmtree(OUT, ignore_errors=True)
    os.makedirs(OUT)
    names = [n for n, _ in EX]
    assert len(names) == len(set(names)), "例の名前が重なっている"
    for name, value in EX:
        with open(os.path.join(OUT, name + ".json"), "w", encoding="utf-8", newline="\n") as fh:
            json.dump(value, fh, ensure_ascii=False, indent=1)
            fh.write("\n")
    print("examples", len(EX), "refusals", sum(1 for _, v in EX if not v["stdout"]["ok"]))
