"""check.py が誤りを見つけるかを、壊した例で確かめる。ファイルは書き換えない。
使い方: python -I -B test_check.py"""
import copy
import json
import os
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
sys.dont_write_bytecode = True
from check import load as shapes, problems  # noqa: E402


def load(path):
    with open(os.path.join(HERE, path), encoding="utf-8") as fh:
        return json.load(fh)


SHAPES = shapes()


CASES = [
    ("版のない根拠", "goal-assess.ok", lambda v: v["input"]["evidence"].append("wmh:task/" + "0" * 26)),
    ("更新番号の抜け", "resolve.ok", lambda v: v["stdout"]["data"]["items"][0].pop("rev")),
    ("形にない項目", "inbox.person", lambda v: v["stdout"]["data"]["items"][0].update(colour="red")),
    ("長すぎる題", "show.task", lambda v: v["stdout"]["data"]["items"][0].update(title="長" * 121)),
    ("送れない対象に題が付いた", "resolve.ok", lambda v: v["stdout"]["data"]["items"][5].update(title="題")),
    ("知らない断る記号", "task-add.busy", lambda v: v["stdout"]["error"].update(code="later")),
    ("小文字のID", "task-take.ok", lambda v: v["stdout"]["data"]["items"][0].update(ref="wmh:task/" + "a" * 26)),
    ("空の変更", "task-take.ok", lambda v: v["stdout"]["data"].update(items=[])),
    ("送れない対象の題が、断る理由の文に出た", "task-depend.withheld", lambda v: v["stdout"]["error"].update(message="「預かった写真で試す」は、codex に送れない")),
    ("restricted に分けた対象の題が、知らせに出た", "find.restricted", lambda v: v["stdout"]["warnings"].append({"code": "x", "message": "預かった写真の一覧"})),
    ("渡された読む相手を、引数で替えて通った", "show.narrower-reader", lambda v: v["argv"].__setitem__(v["argv"].index("--for") + 1, "ai:agy")),
    ("渡された操作する人を、引数で替えて通った", "task-take.ok", lambda v: v["env"].update(WMH_ACTOR="wmh:actor/" + "0" * 26)),
    ("送れない答えの本文が出た", "show.question-conclusion-hidden",
     lambda v: v["stdout"]["data"]["items"][0]["detail"]["conclusion"].update(text="試した人の画面に合わせて、右上に置く。")),
    ("送れない答えの番号が出た", "show.question-conclusion-hidden", lambda v: v["stdout"]["data"]["items"][0]["detail"]["conclusion"].update(choice=1)),
    ("断る返事に、送れない対象の参照が出た", "task-take.withheld", lambda v: v["stdout"]["error"]["refs"].append("wmh:doc/01QAP54KK05PG9W7XCE7RJAZGE")),
    ("引き継ぎの資料に、今の状態がない", "brief.task-inputs", lambda v: v["stdout"]["data"]["sections"]["inputs"]["items"][0].pop("state")),
    ("状態で絞った一覧に、件数が出た", "list.paged", lambda v: v["stdout"]["more"].update(withheld=0)),
    ("相手で絞った権利の一覧に、件数が出た", "grant-list.ok", lambda v: v["stdout"]["more"].update(withheld=0)),
    ("種類で絞った変化に、件数が出た", "changes.acceptance", lambda v: v["stdout"]["more"].update(withheld=1)),
    ("前の約束の版", "version.ok", lambda v: v["stdout"].update(contract="0.8")),
    ("終了コードの違い", "export.by-agent", lambda v: v.update(exit=0)),
]

if __name__ == "__main__":
    missed = 0
    for about, name, change in CASES:
        ex = load("examples/%s.json" % name)
        assert not problems(ex, *SHAPES), name
        broken = copy.deepcopy(ex)
        change(broken)
        found = problems(broken, *SHAPES)
        missed += not found
        print("%s %s: %s" % ("見つけた" if found else "見逃した", about, found[:1]))
    print("OK" if not missed else "NG %d件" % missed)
    sys.exit(1 if missed else 0)
