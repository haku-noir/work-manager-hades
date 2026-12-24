"""設定と結果の表を書き出す。README.md の「結果」の章に入れる。使い方: python -I -B table.py"""
import json
import os
import sys

sys.stdout.reconfigure(encoding="utf-8")
HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
sys.dont_write_bytecode = True
from make_cfg import CONFIGS  # noqa: E402

RESULTS = json.load(open(os.path.join(HERE, "results.json"), encoding="utf-8"))
NAMES = {"Tasks": "Task", "MaxRuns": "実行", "MaxReps": "報告", "MaxVer": "版", "Goals": "目標", "Crits": "条件", "Reports": "根拠の報告",
         "MaxRev": "条件の改訂", "MaxAch": "達成の回数", "Persons": "人", "Agents": "エージェント", "Nodes": "TaskとGoal",
         "MaxGrants": "任せた権利", "MaxAnswers": "任せた答え", "MaxLeave": "許可",
         "MaxNow": "日数", "MaxBackups": "控え", "MaxRestores": "戻す回数", "Day": "1日の版", "Gap": "1日に飛ばす幅"}
print("| 設定 | 大きさ | 調べた状態の数 |\n|---|---|---|")
for name, (c, expect) in CONFIGS.items():
    if expect["status"] != "holds":
        continue
    size = "、".join("%s%s" % (NAMES[k], len(v) if isinstance(v, list) else v) for k, v in c["consts"].items()
                    if k in NAMES and (len(v) if isinstance(v, list) else v))
    print("| `%s` | %s | %s |" % (name, size, format(RESULTS.get(name, {}).get("distinct", 0), ",")))
groups = {}
for name, (c, expect) in CONFIGS.items():
    groups.setdefault(name.split("_")[0], []).append(name)
print("\n" + "、".join("%s %d件" % (k, len(v)) for k, v in groups.items()))
print("結果のない設定:", [n for n in CONFIGS if n not in RESULTS])
