"""check.py が誤りを見つけるかを、壊した例で確かめる。ファイルは書き換えない。使い方: python -I -B test_check.py"""
import copy
import os
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
sys.dont_write_bytecode = True
from check import feed, load, problems  # noqa: E402
from world import kref  # noqa: E402

DEFS, CATALOG = load("kbp.schema.json")[1]["$defs"], load("ops.json")[1]
OPS, EXITS = {o["op"]: o for o in CATALOG["ops"]}, {c: int(k) for k, cs in CATALOG["exit_codes"].items() for c in cs}
NO_CODEX = {"all": "allow", "except": {"codex": "deny"}}
data = lambda e: e["stdout"]["data"]
CASES = [
    ("codex に送れないものを返した", "match.codex", lambda e: data(e)["items"][0].update(ai=NO_CODEX)),
    ("照合で、伏せた件数を示した", "match.codex", lambda e: e["stdout"]["more"].update(withheld=1)),
    ("会話の値のファイルへの書き漏れ", "open.level4", lambda e: e["ai_file"]["after"].pop()),
    ("会話の値のファイルを作り直した", "open.level4", lambda e: e["ai_file"]["after"].pop(0)),
    ("書いたものが、会話の値より緩い", "capture.conversation-value", lambda e: data(e)["items"][0].update(ai={"all": "allow", "except": {}})),
    ("書き足せないのに、制限のあるものを返した", "show.value-file-failed", lambda e: data(e)["items"][0].update(ai=NO_CODEX)),
    ("ファイルがないのに、制限を知らせていない", "search.no-value-file", lambda e: e["stdout"]["warnings"].pop()),
    ("担当の指定がない照合で、制限を知らせていない", "match.ok", lambda e: e["stdout"]["warnings"].pop()),
    ("伏せた一覧に題が付いた", "search.ok", lambda e: data(e)["restricted"][0].update(title="題")),
    ("送れない対象に題が付いた", "resolve.ok", lambda e: data(e)["items"][5].update(title="題")),
    ("断る文に題が入った", "open.withheld", lambda e: e["stdout"]["error"].update(message="「預かった写真は、別の場所で試す」は送れない")),
    ("変更案の元の値が、根拠の値と違う", "proposal-show.commit-evidence", lambda e: data(e)["basis"][0].update(ai={"all": "allow", "except": {}})),
    ("箇所だけが違う参照の値が、違う", "search.ok", lambda e: data(e)["restricted"].append(
        {"ref": data(e)["documents"]["items"][0]["hit"]["ref"], "ai": NO_CODEX})),
    ("断る返事に、送れない対象の参照が出た", "proposal-accept.withheld", lambda e: e["stdout"]["error"]["refs"].append(kref("K6"))),
    ("読める投入の中に、送れない知識の参照が出た", "show.hidden-refs", lambda e: data(e)["items"][0]["detail"]["refs"].append(kref("K5"))),
    ("伏せた項目の名前を、detail の中に置いた", "show.hidden-refs", lambda e: data(e)["items"][0]["detail"].update(hidden=data(e)["items"][0].pop("hidden"))),
    ("会話より厳しいものの題を、逆引きに出した", "links.ok", lambda e: (data(e)["results"][0]["items"][0].update(ai=NO_CODEX), e["ai_file"]["after"].append(
        {"ref": data(e)["results"][0]["items"][0]["ref"], "ai": NO_CODEX}))),
    ("会話より厳しい根拠を、分けずに出した", "open.level4", lambda e: (data(e)["parts"][0]["items"][0].update(ai=NO_CODEX), e["ai_file"]["after"].append(
        {"ref": data(e)["parts"][0]["items"][0]["ref"], "ai": NO_CODEX}))),
    ("分けなくてよいものを分けた", "links.restricted", lambda e: data(e)["results"][0]["restricted"][0].update(ai={"all": "allow", "except": {}})),
    ("照合で、会話が厳しくなることを知らせない", "match.conversation", lambda e: e["stdout"]["warnings"].pop()),
    ("公開範囲を変えた結果に、題が付いた", "visibility.ok", lambda e: data(e)["items"][0].update(title="題")),
    ("失われた版に、題と値が付いた", "resolve.lost-version", lambda e: data(e)["items"][0].update(title="題", ai={"all": "allow", "except": {}})),
    ("人でない担当が、控えから戻した", "backup-restore.ok", lambda e: (e["argv"].remove("--as"), e["env"].update(KBP_FOR="ai:claude", KBP_ACTOR="wmh:actor/x"))),
    ("置き換え済みの知識を、普通の検索に出した", "search.ok", lambda e: data(e)["knowledge"]["items"][0].update(state="superseded")),
    ("値のファイルが読めないのに、制限のあるものの題を出した", "search.value-file-unreadable", lambda e: data(e)["knowledge"]["items"][0].update(ai=NO_CODEX)),
    ("変化の一覧に題が付いた", "changes.ok", lambda e: data(e)["items"][0].update(title="題")),
    ("変化の種類が、約束にない", "changes.ok", lambda e: data(e)["items"][0].update(type="created")),
    ("エージェントが全部を書き出した", "export.ok", lambda e: (e["argv"].remove("--as"), e["env"].update(KBP_FOR="ai:claude", KBP_ACTOR="wmh:actor/x"))),
    ("理由のない候補", "match.ok", lambda e: data(e)["items"][0].update(reasons=[])),
    ("版のない知識の参照", "links.ok", lambda e: data(e)["results"][0]["items"][0].update(ref=data(e)["results"][0]["items"][0]["ref"].split("@")[0])),
    ("長すぎる題", "search.ok", lambda e: data(e)["knowledge"]["items"][0].update(title="長" * 121)),
    ("更新番号を渡していない採用", "proposal-accept.person", lambda e: e["argv"].remove("--expect")),
    ("発端のない代理の記録", "proposal-accept.by-proxy", lambda e: e["argv"].remove("--source")),
    ("人を環境変数で渡した", "inbox.person", lambda e: (e["argv"].remove("--as"), e["env"].update(KBP_ACTOR="wmh:actor/x"))),
    ("終了コードの違い", "capture.busy", lambda e: e.update(exit=1)),
    ("形にない項目", "inbox.person", lambda e: data(e)["items"][0].update(colour="red")),
]
if __name__ == "__main__":
    missed = 0
    for about, name, change in CASES:
        e = load("examples/%s.json" % name)[1]
        assert not problems(e, DEFS, OPS, EXITS), name
        broken = copy.deepcopy(e)
        change(broken)
        found = problems(broken, DEFS, OPS, EXITS)
        missed += not found
        print("%s %s: %s" % ("見つけた" if found else "見逃した", about, found[:1]))
    every = [load(os.path.join("examples", f))[1] for f in sorted(os.listdir(os.path.join(HERE, "examples")))]
    assert not feed(every)
    for e in every:                                     # 取り消しの op だけを、別の値にする
        if e["name"] == "proposal-show.withdrawn":
            data(e)["decisions"][0]["withdrawn"]["op"] = data(e)["decisions"][0]["op"]
    found = feed(every)
    missed += not found
    print("%s 判断の op が、変化の op と違う: %s" % ("見つけた" if found else "見逃した", found[:1]))
    print("OK" if not missed else "NG %d件" % missed)
    sys.exit(1 if missed else 0)
