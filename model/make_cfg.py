"""tlc/*.cfg と checks.json を書き出す。設定と期待は、このファイルの表だけを直す。
使い方: python -I -B make_cfg.py"""
import json
import os

HERE = os.path.dirname(os.path.abspath(__file__))
TOOLS = {
    "tlc": {"version": "2.19", "file": "tla2tools.jar", "sha256": "936a262061c914694dfd669a543be24573c45d5aa0ff20a8b96b23d01e050e88"},
    "jre": {"version": "Temurin-21.0.13+9", "dir": "jre/jdk-21.0.13+9-jre", "files": 315,
            "tree_sha256": "0ce5a8f295ebd782ad8d20f7321bf9a583ea5d46685c1fe9d7a8992eb20cf483"}}

WORK_INV = ["TypeOK", "WMH1_AcceptanceIsBound", "WMH2_RunningOnlyInProgress", "WMH3_DoneIffAccepted",
            "WMH4_DoneParentHasDoneChildren", "WMH5_NoCycle", "WMH19_OneRunAtATime", "WMH20_CancelledParentHasNoOpenChild",
            "ReviewHasAReport", "NothingIsStuck"]
WORK_PROP = ["WMH15_StartWhenReady", "WMH16_NewDependencyCanBeMet", "WMH18_OnlyListedMoves"]
GOAL_INV = ["TypeOK", "WMH5_NoGoalCycle", "ActiveHasVersionAndCriterion"]
GOAL_PROP = ["WMH6_AchievedOnFullEvidence", "WMH7_GoalsMoveAlone", "WMH18_OnlyListedMoves"]
RIGHT_INV = ["TypeOK", "WMH9_NothingWithoutTheOwner", "WMH24_AdminsArePersons"]
RIGHT_PROP = ["WMH8_JudgedWithTheRight", "WMH21_AskedOneDecides", "WMH22_OwnResultNeedsOutsideLeave", "WMH22_LeaveIsRecordedByOthers"]


ALL = ["runs", "edits", "waits", "integrated"]
TREE_INV = ["TypeOK", "WMH3_DoneIffAccepted", "WMH4_DoneParentHasDoneChildren", "WMH5_NoCycle",
            "WMH20_CancelledParentHasNoOpenChild", "NothingIsStuck"]


def work(tasks, runs, reps, ver, weak=(), inv=WORK_INV, prop=WORK_PROP, parts=ALL):
    ts = ["t%d" % (i + 1) for i in range(tasks)]
    return {"spec": "WmhWork", "consts": {"Tasks": ts, "NoTask": "NoTask", "MaxRuns": runs, "MaxReps": reps, "MaxVer": ver},
            "parts": parts, "weak": weak, "sym": "Sym", "inv": inv, "prop": prop}


def goals(n, crits, reports, rev, ver, ach, weak=(), inv=GOAL_INV, prop=GOAL_PROP):
    return {"spec": "WmhGoals", "consts": {"Goals": ["g%d" % (i + 1) for i in range(n)], "Crits": ["c%d" % (i + 1) for i in range(crits)],
                                           "Reports": ["r%d" % (i + 1) for i in range(reports)], "MaxRev": rev, "MaxVer": ver, "MaxAch": ach},
            "weak": weak, "sym": "Sym", "inv": inv, "prop": prop}


FULL = ["work", "moves", "revoke"]
ALONE = RIGHT_PROP + ["F2_SomeoneElseTookPart"]      # 代理の記録がなければ、一人で完結する道はない


def rights(persons, agents, uppers, grants, leave, parts=FULL, weak=(), answers=0, inv=RIGHT_INV, prop=RIGHT_PROP):
    ns = ["target"] + ["n%d" % (i + 1) for i in range(uppers)]
    return {"spec": "WmhRights", "consts": {"Persons": ["p%d" % (i + 1) for i in range(persons)],
                                            "Agents": ["a%d" % (i + 1) for i in range(agents)], "Nodes": ns, "Target": "target",
                                            "NoNode": "NoNode", "NoActor": "NoActor", "MaxGrants": grants, "MaxAnswers": answers, "MaxLeave": leave},
            "parts": list(parts), "weak": weak, "sym": "Sym", "inv": inv, "prop": prop, "only": "Unfinished"}


def restore(rule="ahead", now=2, backups=2, restores=3, gap=2, day=2, made=5, per_day=False, stale=False, weak=(), inv=("WMH36_NeverOtherContent", "WMH36_LostIsKnown")):
    return {"spec": "WmhRestore", "consts": {"MaxNow": now, "MaxBackups": backups, "MaxRestores": restores, "MaxMade": made, "Gap": gap, "Day": day, "PerDay": "TRUE" if per_day else "FALSE", "Rule": '"%s"' % rule,
                                             "Stale": "TRUE" if stale else "FALSE"}, "weak": weak, "inv": list(inv), "prop": []}


def reapply(backups, weak=(), inv=("WMH37_StricterStays", "WMH37_ErasedStays")):
    return {"spec": "WmhReapply", "consts": {"MaxBackups": backups}, "weak": weak, "inv": list(inv), "prop": []}


HOLDS = {"status": "holds", "distinct": None}


def walked(n):
    return {"status": "walked", "walks": n}


def broken(prop, steps=None):
    return {"status": "violated", "property": prop, "steps": steps}


CONFIGS = {
    # ---- 作業と実行 ----
    "Work_runs": (work(1, 3, 3, 3), dict(HOLDS)),
    "Work_pair": (work(2, 3, 3, 2, parts=["runs", "edits"]), dict(HOLDS)),
    "Work_pair_integrated": (work(2, 2, 2, 1, parts=["runs", "waits", "integrated"]), dict(HOLDS)),
    "Work_tree": (work(4, 1, 1, 1, inv=TREE_INV, parts=[]), dict(HOLDS)),
    "Work_tree_integrated": (work(3, 1, 1, 1, inv=TREE_INV, parts=["integrated"]), dict(HOLDS)),
    # わざと決まりを外した形。破れることを確かめる
    "Weak_work_one_run": (work(1, 2, 2, 1, ["one-run"]), broken("WMH19_OneRunAtATime")),
    "Weak_work_version": (work(1, 1, 1, 2, ["version-check"]), broken("WMH1_AcceptanceIsBound")),
    "Weak_work_frozen": (work(1, 1, 1, 2, ["done-is-frozen"]), broken("WMH1_AcceptanceIsBound")),
    "Weak_work_children": (work(2, 1, 1, 1, ["children-first"]), broken("WMH4_DoneParentHasDoneChildren")),
    "Weak_work_parent": (work(2, 2, 2, 1, ["closed-parent"]), broken("WMH20_CancelledParentHasNoOpenChild")),
    "Weak_work_detach": (work(2, 1, 1, 1, ["detach-kept"]), broken("WMH20_CancelledParentHasNoOpenChild")),
    "Weak_work_end_runs": (work(1, 1, 1, 1, ["end-runs"]), broken("WMH2_RunningOnlyInProgress")),
    "Weak_work_cycle": (work(2, 1, 1, 1, ["cycle-check"]), broken("WMH5_NoCycle")),
    "Weak_work_meetable": (work(2, 1, 1, 1, ["meetable"]), broken("WMH16_NewDependencyCanBeMet")),
    # ---- 目標 ----
    "Goals_one": (goals(1, 2, 1, 3, 4, 2), dict(HOLDS)),
    "Goals_pair": (goals(2, 1, 2, 3, 4, 3), dict(HOLDS)),
    "Goals_pair_two": (goals(2, 2, 1, 1, 1, 2), dict(HOLDS)),
    "Goals_three": (goals(3, 1, 1, 1, 1, 2), dict(HOLDS)),
    "Weak_goals_all": (goals(1, 2, 1, 1, 1, 1, ["all-criteria"]), broken("WMH6_AchievedOnFullEvidence")),
    "Weak_goals_same": (goals(2, 1, 1, 2, 2, 2, ["same-achievement"]), broken("WMH6_AchievedOnFullEvidence")),
    "Weak_goals_cycle": (goals(2, 1, 1, 2, 2, 1, ["cycle-check"]), broken("WMH5_NoGoalCycle")),
    # ---- 権利 ----
    "Rights_leave": (rights(1, 2, 1, 2, 2, prop=ALONE), dict(HOLDS)),
    "Rights_leave_three": (rights(1, 3, 1, 2, 1, ["work"], prop=ALONE), dict(HOLDS)),
    "Rights_tree": (rights(1, 2, 2, 1, 1, prop=ALONE), dict(HOLDS)),
    "Rights_chain": (rights(1, 2, 0, 3, 1, ["work", "revoke"], prop=ALONE), dict(HOLDS)),
    "Rights_questions": (rights(1, 3, 1, 0, 0, ["questions"], answers=3), dict(HOLDS)),
    "Rights_admins": (rights(2, 2, 1, 1, 1, FULL + ["admins"]), dict(HOLDS)),
    "Rights_proxies": (rights(1, 3, 1, 1, 2, ["work", "revoke", "proxies"]), dict(HOLDS)),
    "Weak_rights_recorder": (rights(1, 1, 0, 0, 1, ["work", "proxies"], weak=["recorder-out"]), broken("WMH22_LeaveIsRecordedByOthers")),
    "Weak_rights_recorder_people": (rights(1, 2, 0, 1, 1, ["work", "proxies"], weak=["recorder-entrusted"]), broken("WMH22_LeaveIsRecordedByOthers")),
    "Weak_rights_asker_chain": (rights(1, 2, 0, 0, 0, ["questions"], weak=["asker-chain"], answers=2), broken("WMH21_AskedOneDecides")),
    "Known_rights_proxy": (rights(1, 1, 0, 0, 0, ["work", "proxies"], inv=["TypeOK"], prop=["F2_SomeoneElseTookPart"]), broken("F2_SomeoneElseTookPart")),
    "Weak_rights_own": (rights(1, 1, 0, 0, 0, weak=["own-result"]), broken("WMH22_OwnResultNeedsOutsideLeave")),
    "Weak_rights_entrusted": (rights(1, 2, 1, 1, 1, weak=["entrusted-out"], prop=["WMH22_OwnResultNeedsOutsideLeave"]), broken("WMH22_OwnResultNeedsOutsideLeave")),
    "Weak_rights_again": (rights(1, 2, 1, 1, 1, weak=["check-again"]), broken("WMH22_OwnResultNeedsOutsideLeave")),
    "Weak_rights_assigner": (rights(1, 2, 1, 1, 1, weak=["assigner-counts"], prop=["WMH22_OwnResultNeedsOutsideLeave"]), broken("WMH22_OwnResultNeedsOutsideLeave")),
    "Weak_rights_grant": (rights(1, 2, 1, 1, 1, weak=["grant-counts"], prop=["WMH22_OwnResultNeedsOutsideLeave"]), broken("WMH22_OwnResultNeedsOutsideLeave")),
    "Weak_rights_below": (rights(1, 2, 2, 1, 1, weak=["below-counts"], prop=["WMH22_OwnResultNeedsOutsideLeave"]), broken("WMH22_OwnResultNeedsOutsideLeave")),
    "Weak_rights_indirect": (rights(1, 3, 1, 2, 1, ["work"], weak=["indirect"], prop=["WMH22_OwnResultNeedsOutsideLeave"]), broken("WMH22_OwnResultNeedsOutsideLeave")),
    "Weak_rights_trace": (rights(1, 2, 0, 3, 0, weak=["trace-to-root"]), broken("WMH9_NothingWithoutTheOwner")),
    "Weak_rights_asker": (rights(1, 1, 0, 0, 0, ["questions"], weak=["asker-out"], answers=1), broken("WMH21_AskedOneDecides")),
    "Weak_rights_admin_last": (rights(1, 1, 0, 0, 0, ["admins"], weak=["keep-one"]), broken("WMH24_AdminsArePersons")),
    "Weak_rights_admin_agent": (rights(1, 1, 0, 0, 0, ["admins"], weak=["persons-only"]), broken("WMH24_AdminsArePersons")),
    # ---- 控えから戻したときの番号 ----
    "Restore_ahead": (restore(), dict(HOLDS)),
    "Restore_carried": (restore(now=2, restores=1, gap=10, per_day=True, stale=True), dict(HOLDS)),
    "Weak_restore_days": (restore("days", inv=["WMH36_NeverOtherContent"]), broken("WMH36_NeverOtherContent")),
    "Weak_restore_limit_first": (restore(weak=["limit-first"], inv=["WMH36_NeverOtherContent"]), broken("WMH36_NeverOtherContent")),
    "Weak_restore_none": (restore("none", inv=["WMH36_NeverOtherContent"]), broken("WMH36_NeverOtherContent")),
    "Weak_restore_gap": (restore("gap", now=3, per_day=True, inv=["WMH36_NeverOtherContent"]), broken("WMH36_NeverOtherContent")),
    "Weak_restore_record": (restore(weak=["each-record"], inv=["WMH36_NeverOtherContent"]), broken("WMH36_NeverOtherContent")),
    "Weak_restore_others": (restore(weak=["others-wait"], inv=["WMH36_NeverOtherContent"]), broken("WMH36_NeverOtherContent")),
    "Weak_restore_two": (restore(weak=["one-restore"], inv=["WMH36_NeverOtherContent"]), broken("WMH36_NeverOtherContent")),
    "Restore_carried_twice": (restore(now=3, gap=10, made=4, per_day=True, stale=True), dict(HOLDS)),
    "Weak_restore_since_backup": (restore(now=3, gap=10, per_day=True, stale=True, weak=["since-backup"], inv=["WMH36_NeverOtherContent"]), broken("WMH36_NeverOtherContent")),
    "Weak_restore_same_time": (restore(gap=10, per_day=True, stale=True, weak=["same-time"], inv=["WMH36_NeverOtherContent"]), broken("WMH36_NeverOtherContent")),
    "Can_restore_lose": (restore(inv=["Never_LostThenRevised"]), broken("Never_LostThenRevised")),
    "Can_restore_bring_back": (restore(inv=["Never_BroughtBack"]), broken("Never_BroughtBack")),
    # ---- 控えの後に厳しくした値と、消した本文 ----
    "Reapply_notes": (reapply(4, inv=["WMH37_StricterStays", "WMH37_ErasedStays", "NothingUnsaid"]), dict(HOLDS)),
    "Weak_reapply_note_first": (reapply(1, ["note-first"]), broken("WMH37_StricterStays")),
    "Weak_reapply_note_first_erase": (reapply(1, ["note-first"], ["WMH37_ErasedStays"]), broken("WMH37_ErasedStays")),
    "Weak_reapply_strict_only": (reapply(1, ["strict-only"]), broken("WMH37_StricterStays")),
    "Weak_reapply_record": (reapply(2, ["each-record"]), broken("WMH37_StricterStays")),
    "Weak_reapply_one_at_a_time": (reapply(1, ["one-at-a-time"]), broken("WMH37_StricterStays")),
    "Weak_reapply_others": (reapply(1, ["others-wait"]), broken("WMH37_StricterStays")),
    "Weak_reapply_two": (reapply(1, ["one-restore"]), broken("WMH37_StricterStays")),
    "Can_reapply_from_notes": (reapply(1, inv=["Never_FromTheNotes"]), broken("Never_FromTheNotes")),
    "Can_reapply_bring_back": (reapply(2, inv=["Never_BackFromAbsence"]), broken("Never_BackFromAbsence")),
    "Known_reapply_stricter": (reapply(1, inv=["F3_NotStricter"]), broken("F3_NotStricter")),
    # ---- 起こるはずのことが起こる（「決して起こらない」が破れる） ----
    "Can_done_chain": (work(3, 1, 1, 1, inv=["Never_DoneChain"], prop=[], parts=[]), broken("Never_DoneChain")),
    "Can_old_report": (work(1, 1, 1, 2, inv=["Never_OldReportAccepted"], prop=[]), broken("Never_OldReportAccepted")),
    "Can_late_report": (work(1, 1, 1, 1, inv=["TypeOK"], prop=["Never_LateReportReviewed"]), broken("Never_LateReportReviewed")),
    "Can_integrated": (work(2, 2, 2, 1, inv=["Never_StartAfterIntegration"], prop=[], parts=["runs", "integrated"]), broken("Never_StartAfterIntegration")),
    "Can_keep_child": (work(2, 1, 1, 1, inv=["TypeOK"], prop=["Never_KeptChildLivesOn"], parts=[]), broken("Never_KeptChildLivesOn")),
    "Can_goal_chain": (goals(3, 1, 1, 1, 1, 1, inv=["Never_AchievedChain"], prop=[]), broken("Never_AchievedChain")),
    "Can_goal_shared": (goals(3, 1, 1, 1, 1, 1, inv=["Never_SharedChild"], prop=[]), broken("Never_SharedChild")),
    "Can_leave_by_agent": (rights(1, 2, 1, 0, 1, inv=["TypeOK"], prop=["Never_LeaveByAgent"]), broken("Never_LeaveByAgent")),
    "Can_leave_by_delegate": (rights(1, 2, 0, 2, 1, ["work"], inv=["TypeOK"], prop=["Never_LeaveByDelegate"]), broken("Never_LeaveByDelegate")),
    "Can_leave_second_goal": (rights(1, 2, 2, 0, 1, ["work", "moves"], inv=["TypeOK"], prop=["Never_LeaveFromTheSecondGoal"]), broken("Never_LeaveFromTheSecondGoal")),
    "Can_entrusted_accept": (rights(1, 2, 0, 1, 0, inv=["TypeOK"], prop=["Never_AcceptedByEntrusted"]), broken("Never_AcceptedByEntrusted")),
    "Can_three_steps": (rights(1, 3, 0, 3, 0, inv=["Never_ThreeSteps"], prop=[]), broken("Never_ThreeSteps")),
    "Can_answer_first": (rights(1, 2, 0, 0, 0, ["questions"], answers=1, inv=["Never_AnsweredFirst"], prop=[]), broken("Never_AnsweredFirst")),
    "Can_take_over": (rights(1, 1, 0, 0, 0, FULL + ["admins"], inv=["TypeOK"], prop=["Never_TakenOver"]), broken("Never_TakenOver")),
    # ---- 大きな構成を、無作為に歩く ----
    "Walk_rights": (dict(rights(2, 4, 3, 4, 3, FULL + ["admins", "proxies", "questions"], answers=3), sym=None, only=None), walked(5000)),
    # ---- 初めから成り立たないと分かっているもの ----
    "Known_goals_later": (goals(1, 1, 1, 1, 1, 1, inv=["F1_AchievedStaysJustified"], prop=[]), broken("F1_AchievedStaysJustified")),
}


def value(v):
    return "{" + ", ".join(v) + "}" if isinstance(v, list) else str(v)


def main():
    folder = os.path.join(HERE, "tlc")
    os.makedirs(folder, exist_ok=True)
    for f in os.listdir(folder):                       # この表から外した設定を片付ける
        if f.endswith(".cfg") and f[:-4] not in CONFIGS:
            os.remove(os.path.join(folder, f))
    checks = {"tools": TOOLS, "configs": {}}
    path = os.path.join(HERE, "results.json")          # run_tlc.py --record が残した数
    results = json.load(open(path, encoding="utf-8")) if os.path.isfile(path) else {}
    for name, (c, expect) in CONFIGS.items():
        lines = ["SPECIFICATION Spec", "CHECK_DEADLOCK FALSE", "CONSTANTS"]
        for k, v in c["consts"].items():
            if isinstance(v, list) and k != "Parts":
                lines += ["  %s = %s" % (x, x) for x in v]
        lines += ["  %s = %s" % (k, value(v)) for k, v in c["consts"].items()]
        if c.get("parts") is not None:
            lines.append("  Parts = {%s}" % ", ".join('"%s"' % w for w in c["parts"]))
        if "weak" in c:
            lines.append("  Weak = {%s}" % ", ".join('"%s"' % w for w in c["weak"]))
        if c.get("sym"):
            lines.append("SYMMETRY " + c["sym"])
        if c.get("only"):
            lines.append("CONSTRAINT " + c["only"])
        lines.append("INVARIANTS\n" + "\n".join("  " + x for x in c["inv"]))
        if c["prop"]:
            lines.append("PROPERTIES\n" + "\n".join("  " + x for x in c["prop"]))
        with open(os.path.join(folder, name + ".cfg"), "w", encoding="ascii", newline="\n") as fh:
            fh.write("\n".join(lines) + "\n")
        checks["configs"][name] = dict({"spec": c["spec"]}, **dict(expect, **results.get(name, {})))
    with open(os.path.join(HERE, "checks.json"), "w", encoding="utf-8", newline="\n") as fh:
        json.dump(checks, fh, ensure_ascii=False, indent=1)
        fh.write("\n")
    print("設定 %d件" % len(CONFIGS))


if __name__ == "__main__":
    main()
