"""wmh.schema.json と ops.json を書き出す。使い方: python -I -B make_schema.py"""
import json
import os
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
sys.dont_write_bytecode = True
from world import CONTRACT  # noqa: E402


def ref(name):
    return {"$ref": "#/$defs/" + name}


def obj(required, optional=None, extra=True):
    """required / optional は {項目名: 形}。知らない項目は、読む側が無視する約束なので許す。"""
    props = dict(required)
    props.update(optional or {})
    return {"type": "object", "properties": props, "required": sorted(required), "additionalProperties": extra}


def arr(of, **kw):
    return dict({"type": "array", "items": of}, **kw)


def null(of):
    return {"anyOf": [of, {"type": "null"}]}


S = {"type": "string"}
B = {"type": "boolean"}
N = {"type": "integer", "minimum": 0}
TITLE = {"type": "string", "minLength": 1, "maxLength": 120, "pattern": "^[^\\n\\r]*$"}
SUMMARY = {"type": "string", "maxLength": 240, "pattern": "^[^\\n\\r]*$"}
ULID = "[0-9A-HJKMNP-TV-Z]{26}"
KINDS = ["project", "actor", "goal", "question", "task", "run", "report", "artifact", "doc"]

NOW = ["project", "actor", "run"]        # 約束2章で「今の値だけ」の種類


def enum(*v):
    return {"enum": list(v)}


def wref(*kinds, version=False, spot=True):
    """WMHの参照。version=True なら版まで要る。spot=False なら箇所を付けられない。今の値だけの種類（NOW）は、版も箇所も持たない。"""
    kinds = kinds or KINDS
    now, rest = [k for k in kinds if k in NOW], [k for k in kinds if k not in NOW]
    v = "@[1-9][0-9]*" if version else "(@[1-9][0-9]*)?"
    parts = (["%s/%s" % (now[0] if len(now) == 1 else "(%s)" % "|".join(now), ULID)] if now else []) + (["(%s)/%s%s%s" % ("|".join(rest), ULID, v, "(#.+)?" if spot else "")] if rest else [])
    return {"type": "string", "pattern": "^wmh:%s$" % (parts[0] if len(parts) == 1 else "(%s)" % "|".join(parts))}


# 代理で記録したときだけ付く項目。op は、答えでは、いつも付く
PROXIED = {"proxy": enum("unreviewed", "confirmed", "rejected"), "recorded_by": {"$ref": "#/$defs/actor_ref"}}

defs = {
    "ulid": {"type": "string", "pattern": "^%s$" % ULID},
    "time": {"type": "string", "pattern": "^\\d{4}-\\d{2}-\\d{2}T\\d{2}:\\d{2}:\\d{2}\\.\\d{3}Z$"},
    "any_ref": {"type": "string", "pattern": "^[a-z]+:.+$"},
    "wmh_ref": wref(),
    "actor_ref": wref("actor"),
    "evidence_ref": {
        "description": "根拠や判断に使う参照。版か、IDだけで中身が決まる種類に限る",
        "anyOf": [
            wref("goal", "question", "task", "artifact", "doc", version=True),
            {"type": "string", "pattern": "^wmh:report/%s(#.+)?$" % ULID},
            {"type": "string", "pattern": "^kbp:(source|knowledge|proposal)/%s@[1-9][0-9]*(#.+)?$" % ULID},
            {"type": "string", "pattern": "^(kbp:entry|acz:message)/%s(#.+)?$" % ULID},
            {"type": "string", "pattern": "^acz:thread/%s#turn=.+$" % ULID},
            {"type": "string", "pattern": "^git:[^@]+@[0-9a-f]{7,64}(:.+)?$"},
            {"type": "string", "pattern": "^(wp|ad|kh):.+$"},
        ],
    },
    "ai": obj({"all": enum("allow", "deny")},
              {"except": {"type": "object", "additionalProperties": enum("allow", "deny")}}, extra=False),
    "external": enum("none", "limited", "public"),
    "warning": obj({"code": S, "message": S}, {"ref": ref("any_ref"), "next": arr(S)}),
    "more": obj({"limited": N, "withheld": null(N), "next": null(S)}, extra=False),
    "item_ok": obj(
        {"ref": ref("wmh_ref"), "status": enum("ok", "lost"), "title": TITLE, "summary": null(SUMMARY),
         "state": S, "version": null(N), "current_version": null(N), "changed": B, "rev": N,
         "replaced_by": null(ref("wmh_ref")), "updated_at": ref("time"), "ai": ref("ai"),
         "external": ref("external")},
        {"actor_kind": enum("person", "agent", "automation"), "detail": {"type": "object"}, "hit": {"type": "object"},
         "hidden": arr(S),
         "via": enum("direct", "child", "subgoal")}),
    "item_closed": obj({"ref": ref("any_ref"),
                        "status": enum("not_found", "withheld", "foreign", "unavailable")}, extra=False),
    "item": {"anyOf": [ref("item_ok"), ref("item_closed")]},
    "changed": obj({"ref": ref("wmh_ref"), "state": S, "version": null(N), "rev": N, "made": B}),
}

# ---- 種類ごとの detail（show が返す全体） ----
who = {"requester": null(ref("actor_ref")), "owner": null(ref("actor_ref")), "created_by": ref("actor_ref"),
       "created_at": ref("time"), "source": null(ref("any_ref"))}
judged = {"decided_by": ref("actor_ref"), "recorded_by": ref("actor_ref"), "channel": enum("cli", "screen"),
          "source": null(ref("any_ref")), "at": ref("time"), "op": ref("ulid")}
defs.update({
    "judgment": obj(judged, {"proxy": null(enum("unreviewed", "confirmed", "rejected")), "reason": null(S)}),
    "returned": obj(dict(judged, kind=enum("returned", "withdrawn"), reason=S), {"proxy": enum("unreviewed", "confirmed", "rejected")}),
    "achievement": obj(dict(judged, goal_version=N), {"proxy": null(enum("unreviewed", "confirmed", "rejected")), "note": null(S)}),
    "condition": obj({"id": ref("ulid"), "text": S}),
    "input": dict(obj({"ref": ref("any_ref"), "changed": null(B), "state": null(S)}, {"title": null(TITLE), "hidden": arr(S)}),
                  description="Taskの資料。title と state は今のもの。ほかの製品のものは分からないので、changed も title も state も null"),
    "related": dict(obj({"ref": ref("any_ref"), "role": S},
                        {"title": TITLE, "state": S, "choice": null(obj({"no": {"type": "integer", "minimum": 1}, "label": S})),
                         "answer": null(S), "scope": null(S), "hidden": arr(S)}),
                    description="結んだもの。choice から後は、role が question の、答えの確定した問いだけに付く"),
    "check": obj({"condition": ref("ulid"), "text": null(S), "result": enum("met", "unmet", "unknown"), "how": null(S)}, {"hidden": arr(S)}),
    "acceptance": obj(dict(judged, task_version=N, report=wref("report"),
                           artifacts=arr(wref("artifact", version=True)), meets_current=B, own_result=B,
                           by_entrusted=B),
                      {"proxy": null(enum("unreviewed", "confirmed", "rejected")), "note": null(S)}),
    "need_review": obj({"code": enum("dependency_cancelled", "dependency_corrected", "integration_plan_changed",
                                     "question_withdrawn", "child_reopened", "report_not_accepted",
                                     "evidence_lost"),
                        "ref": ref("wmh_ref")}),
    "detail_task": obj(dict(who, purpose=null(S), scope=null(S), out_of_scope=null(S),
                            conditions=arr(ref("condition")),
                            inputs=arr(ref("input")),
                            integrate_into=null(S), assignee=null(ref("actor_ref")), parent=null(wref("task")),
                            children=arr(wref("task")), goals=arr(wref("goal")), projects=arr(wref("project")),
                            depends_on=arr(obj({"on": wref("task"), "kind": enum("done", "integrated"), "met": B})),
                            waits=arr(obj({"id": ref("ulid"), "kind": enum("question", "external"),
                                           "on": null(wref("question")), "text": null(S), "blocks": B, "cleared": B})),
                            runs=arr(wref("run")), report_in_review=null(wref("report")),
                            acceptance=null(ref("acceptance")), needs_review=arr(ref("need_review")))),
    "detail_goal": obj(dict(who, outcome=null(S), scope=null(S), out_of_scope=null(S), assignee=null(ref("actor_ref")),
                            criteria=arr(obj({"id": ref("ulid"), "text": S, "requires": arr(wref("goal")),
                                              "result": enum("met", "unmet", "unknown"),
                                              "evidence": arr(ref("evidence_ref")), "note": null(S),
                                              "assessed_by": null(ref("actor_ref")),
                                              "needs_recheck": arr(ref("need_review"))},
                                             dict(PROXIED, op=ref("ulid")))),
                            parents=arr(wref("goal")), projects=arr(wref("project")),
                            achievement=null(ref("achievement")))),
    "option": obj({"no": {"type": "integer", "minimum": 1}, "label": S}, {"text": null(S)}),
    "conclusion": obj(dict(judged, question_version=N, choice=null(N), text=null(S), scope=null(S),
                           evidence=arr(ref("evidence_ref")), targets=arr(ref("any_ref"))),
                      {"proxy": null(enum("unreviewed", "confirmed", "rejected")), "for_old_target": B,
                       "on_behalf_of": null(ref("actor_ref"))}),
    "detail_question": obj(dict(who, kind=enum("decide", "fact"), text=S, to=null(ref("actor_ref")),
                                person_only=B, options=arr(ref("option")), recommended=null(N),
                                recommended_reason=null(S),
                                targets=arr(obj({"ref": ref("any_ref"), "changed": null(B)})),
                                links=arr(wref("goal", "task")), group=null(ref("ulid")),
                                answers=arr(obj({"kind": enum("answer", "counter"), "text": S, "by": ref("actor_ref"),
                                                 "question_version": N, "at": ref("time"), "op": ref("ulid")},
                                                dict(PROXIED, evidence=arr(ref("evidence_ref"))))),
                                deferred_until=null(S), conclusion=null(ref("conclusion")),
                                reflected_in=arr(ref("any_ref"))), {"group_title": null(S)}),
    "detail_run": obj({"task": wref("task", version=True), "executor": ref("actor_ref"), "started_at": ref("time"),
                       "ended_at": null(ref("time")), "report": null(wref("report")), "source": null(ref("any_ref"))}),
    "detail_report": obj(dict(who, task=wref("task", version=True), run=wref("run"),
                              result=enum("succeeded", "failed", "interrupted", "unknown"), executor=ref("actor_ref"),
                              recorded_by=ref("actor_ref"), body=null(S), checked=null(S), unchecked=null(S),
                              artifacts=arr(wref("artifact", version=True)), corrects=null(wref("report")),
                              corrected_by=null(wref("report")),
                              returned=null(ref("returned"))), {"checks": arr(ref("check"))}),
    "detail_artifact": obj(dict(who, kind=S, place=null(S), digest=null(S), made_from=arr(ref("any_ref")),
                                made_by=null(wref("run")),
                                integrations=arr(obj({"version": N, "into": S, "as": ref("any_ref"), "accepted": B,
                                                      "at": ref("time")})))),
    "detail_doc": obj(dict(who, body=null(S), projects=arr(wref("project")), note=null(S))),
    "detail_project": obj({"parent": null(wref("project"))}),
    "detail_actor": obj({"kind": enum("person", "agent", "automation"), "admin": B,
                         "registered_by": null(ref("actor_ref"))}),
})

# ---- 読む操作の data ----
BACKUP = {"id": ref("ulid"), "at": ref("time"), "by": null(ref("actor_ref")), "place": S, "schema": N, "position": S, "objects": N}
section_text = obj({"bytes": N, "text": null(S)})
section_items = obj({"bytes": N, "items": arr({"type": "object"})})
defs.update({
    "data_version": obj({"product": S, "contract": S, "schema": N}),
    "data_items": obj({"items": arr(ref("item"))}, {"restricted": arr(ref("restricted"))}),
    "restricted": obj({"ref": ref("any_ref"), "ai": ref("ai")}, extra=False),
    "data_found": obj({"items": arr(ref("item")), "restricted": arr(ref("restricted"))}),
    "data_history": obj({"ref": ref("wmh_ref"),
                         "events": arr(obj({"at": ref("time"), "type": S, "ref": ref("wmh_ref"),
                                            "actor": ref("actor_ref"), "op": ref("ulid"), "source": null(ref("any_ref"))},
                                           {"decided_by": null(ref("actor_ref")), "from": null(S), "to": null(S),
                                            "reason": null(S), "field": S, "proxy": enum("unreviewed", "confirmed", "rejected"),
                                            "hidden": arr(S), "grant": ref("history_grant")}))}),
    "history_grant": obj({"id": ref("ulid"), "right": enum("manage", "plan", "accept", "achieve", "answer", "own-results"),
                          "to": ref("actor_ref"), "may_delegate": B, "on_behalf_of": null(ref("actor_ref"))}),
    "data_diff": obj({"from": ref("wmh_ref"), "to": ref("wmh_ref"),
                      "changes": arr(obj({"field": S, "before": {}, "after": {}}, {"unified": S}))}, {"hidden": arr(S)}),
    "data_brief": obj({"ref": wref("goal", "task"), "state": S, "rev": N, "changed": B, "ai": ref("ai"),
                       "external": ref("external"),
                       "sections": {"type": "object", "minProperties": 1,
                                    "properties": {"inputs": obj({"bytes": N, "items": arr(ref("input"))}),
                                                   "related": obj({"bytes": N, "items": arr(ref("related"))})},
                                    "additionalProperties": {"anyOf": [section_text, section_items]}}}, {"hidden": arr(S)}),
    "data_inbox": obj({"items": arr({"anyOf": [ref("inbox_turn"), ref("inbox_proxy")]})}),
    "inbox_proxy": obj(
        {"kind": {"const": "proxy_review"}, "ref": ref("wmh_ref"), "title": TITLE, "summary": null(SUMMARY), "rev": N,
         "since": ref("time"), "from": ref("actor_ref"), "record": ref("ulid"), "judgment": S,
         "source": null(ref("any_ref")), "op": ref("ulid")},
        {"own_result": B, "hidden": arr(S)}),
    "inbox_turn": obj(
        {"kind": enum("question_decide", "question_answer", "question_judge", "task_review", "goal_judge"),
         "ref": ref("wmh_ref"), "title": TITLE, "summary": null(SUMMARY), "rev": N, "since": ref("time"),
         "from": ref("actor_ref")},
        {"person_only": B, "group": null(ref("ulid")), "own_result": B,
         "old_version": B, "target_changed": B, "hidden": arr(S)}),
    "data_next": obj({"tasks": arr(obj({"ref": wref("task"), "title": TITLE, "state": S, "rev": N, "can_start": B,
                                        "reasons": arr(obj({"code": enum("draft", "not_taken", "dependency", "question",
                                                                         "external", "running", "in_review"),
                                                            "message": S}, {"ref": ref("wmh_ref")})),
                                        "needs_review": arr(ref("need_review"))},
                                       {"returned": wref("report"), "hidden": arr(S)})),
                      "goals": arr(obj({"ref": wref("goal"), "title": TITLE, "rev": N, "message": S}))}),
    "data_check": obj({"ref": wref("task"), "can_ready": B, "missing": arr(ref("missing")),
                       "notes": arr(ref("warning"))}),
    "missing": obj({"field": S, "message": S}),
    "grant": obj({"id": ref("ulid"), "target": wref("goal", "task", "doc"),
                  "right": enum("manage", "plan", "accept", "achieve", "answer", "own-results"),
                  "to": ref("actor_ref"), "from": ref("actor_ref"), "may_delegate": B, "effective": B,
                  "at": ref("time")}, {"proxy": null(enum("unreviewed", "confirmed", "rejected")), "on_behalf_of": null(ref("actor_ref"))}),
    "data_grants": obj({"grants": arr(ref("grant"))}),
    "data_links": obj({"ref": ref("any_ref"), "restricted": arr(ref("restricted")),
                       "items": arr(obj({"ref": ref("wmh_ref"), "role": S, "title": TITLE, "state": S, "to": ref("any_ref"),
                                         "match": enum("overlap", "whole", "object", "unclear"), "other_version": B,
                                         "ai": ref("ai"), "external": ref("external")}))}),
    "data_changes": obj({"position": {"type": "string", "pattern": "^%s:[0-9]+$" % ULID},
                         "items": arr(obj({"ref": ref("wmh_ref"), "type": S, "source": null(ref("any_ref")),
                                           "actor": ref("actor_ref"), "op": ref("ulid"), "at": ref("time")}, {"hidden": arr(S)}))}),
    "backup": obj(BACKUP),
    "data_backups": obj({"backups": arr(obj(BACKUP, {"reapplicable": B}))},
                        {"troubles": arr(obj({"code": enum("backup_failed", "backup_note_restarted"), "at": ref("time")}))}),
    "data_verify": obj({"backup": ref("backup"), "good": B, "problems": arr(S)}),
    # ---- 変更の操作の data ----
    "data_init": obj({"data_root": S, "settings": enum("created", "same"), "admin": ref("actor_ref")}),
    "data_backup": obj({"backup": ref("backup")}),
    "data_export": obj({"place": S, "at": ref("time"), "schema": N, "objects": N, "bytes": N, "sha256": {"type": "string", "pattern": "^[0-9a-f]{64}$"}}),
    "data_restore": obj({"backup": ref("backup"), "position": null(S), "numbers": enum("carried", "skipped"),
                         "reapplied": obj({"visibility": N, "redacted": N}), "previous_place": null(S), "complete": B},
                        {"database": enum("readable", "broken", "missing"), "resync": {"const": True}}),
    "data_changed": obj({"items": arr(ref("changed"), minItems=1)}, {"grant": ref("ulid")}),
    "data_redact": obj({"found": arr(obj({"ref": ref("wmh_ref"), "field": S, "count": N})), "erased": B,
                        "pending": B, "backups_erased": N,
                        "outside": arr(obj({"kind": enum("backup_copy", "export", "broken"), "place": S, "at": ref("time")}))}),
})

# ---- 変更の操作の入力 ----
def whole(*kinds):
    """対象の全体を指す項目。箇所は付けられない。"""
    return wref(*kinds, spot=False)


text_list = arr(S)
derived = {"derived_from": arr({"anyOf": [ref("wmh_ref"), obj({"ref": ref("any_ref"), "ai": ref("ai"),
                                                           "external": ref("external")})]})}
vis = dict(derived, ai=ref("ai"), external=ref("external"))
goal_f = {"summary": SUMMARY, "outcome": S, "scope": S, "out_of_scope": S,
          "criteria": arr(obj({"text": S}, {"id": ref("ulid"), "requires": arr(whole("goal"))})),
          "assignee": null(ref("actor_ref")), "requester": ref("actor_ref"), "projects": arr(wref("project"))}
task_f = {"summary": SUMMARY, "purpose": S, "scope": S, "out_of_scope": S, "conditions": text_list,
          "inputs": arr(ref("evidence_ref")), "integrate_into": null(S), "parent": null(whole("task")),
          "goals": arr(whole("goal")), "projects": arr(wref("project")), "requester": ref("actor_ref"),
          "assignee": null(ref("actor_ref"))}
question_one = obj({"kind": enum("decide", "fact"), "title": TITLE, "text": S},
                   dict({"summary": SUMMARY, "to": ref("actor_ref"),
                         "options": arr(obj({"label": S}, {"text": S})), "recommended": N, "recommended_reason": S,
                         "targets": arr(ref("evidence_ref")), "links": arr(whole("goal", "task")), "person_only": B,
                         "requester": ref("actor_ref"),
                         "conclusion": obj({}, {"choice": N, "text": S, "scope": S, "evidence": arr(ref("evidence_ref"))})},
                        **vis))
conclude_one = {"choice": N, "text": S, "scope": S, "evidence": arr(ref("evidence_ref")), "for_old_target": B}
artifact_new = {"kind": S, "place": S, "digest": S, "made_from": arr(ref("any_ref")),
                "availability": enum("available", "unverified", "lost")}
inputs = {
    "init": obj({"admin_name": TITLE}, {}),
    "project add": obj({"title": TITLE}, dict({"summary": SUMMARY, "parent": wref("project")}, **vis)),
    "project edit": obj({}, {"title": TITLE, "summary": SUMMARY, "parent": null(wref("project")), "state": enum("active", "retired")}),
    "actor add": obj({"name": TITLE, "kind": enum("person", "agent", "automation")}, {"admin": B}),
    "actor edit": obj({}, {"name": TITLE, "admin": B, "state": enum("active", "retired")}),
    "visibility": {"anyOf": [obj({"ai": ref("ai")}, {"external": ref("external"), "linked": B, "reason": S}),
                             obj({"external": ref("external")}, {"linked": B, "reason": S})]},
    "backup create": obj({}, {"to": S}),
    "backup restore": {"anyOf": [obj({"backup": ref("ulid")}, {"accept_loss": B}), obj({"place": S}, {"accept_loss": B})]},
    "export": obj({"to": S}),
    "goal add": obj({"title": TITLE}, dict(goal_f, **vis)),
    "goal edit": obj({}, dict(goal_f, title=TITLE, reason=S, **derived)),
    "goal start": obj({}),
    "goal require": obj({"criterion": ref("ulid"), "child": whole("goal")}, {"remove": B}),
    "goal assess": obj({"criterion": ref("ulid"), "result": enum("met", "unmet", "unknown")},
                       {"evidence": arr(ref("evidence_ref")), "note": S}),
    "goal achieve": obj({}, {"note": S}),
    "goal abandon": obj({"reason": S}),
    "goal reopen": obj({"reason": S}),
    "question ask": {"anyOf": [question_one, obj({"questions": arr(question_one, minItems=1)}, {"group_title": TITLE})]},
    "question edit": obj({}, dict({"title": TITLE, "summary": SUMMARY, "text": S,
                              "options": arr(obj({"label": S}, {"text": S})), "recommended": N, "recommended_reason": S,
                              "targets": arr(ref("evidence_ref")), "links": arr(whole("goal", "task")),
                              "person_only": B}, **derived)),
    "question answer": obj({"kind": enum("answer", "counter"), "text": S}, {"evidence": arr(ref("evidence_ref"))}),
    "question conclude": {"anyOf": [obj({}, conclude_one),
                                    obj({"items": arr(obj({"question": whole("question"), "expect": N}, conclude_one),
                                                      minItems=1)})]},
    "question defer": obj({"condition": S}, {"reason": S}),
    "question withdraw": obj({"reason": S}),
    "question reopen": obj({"reason": S}),
    "task add": obj({"title": TITLE}, dict(task_f, ready=B, start=B, **vis)),
    "task edit": obj({}, dict(task_f, title=TITLE, reason=S, **derived)),
    "task ready": obj({}),
    "task take": obj({}),
    "task wait": {"anyOf": [obj({"kind": enum("question", "external"), "blocks": B}, {"on": whole("question"), "text": S}),
                            obj({"clear": ref("ulid")})]},
    "task depend": obj({"on": whole("task"), "kind": enum("done", "integrated")}, {"remove": B, "reason": S}),
    "task accept": obj({"report": whole("report")}, {"meets_current": B, "note": S}),
    "task return": obj({"reason": S}),
    "task correct": obj({"reason": S}),
    "task cancel": obj({"reason": S}, {"keep": arr(whole("task")), "end_runs": B}),
    "task reopen": obj({"reason": S}, {"detach": B}),
    "run start": obj({}),
    "run report": obj({"result": enum("succeeded", "failed", "interrupted"), "summary": SUMMARY, "body": S},
                      dict({"checked": S, "unchecked": S, "corrects": whole("report"), "executor": ref("actor_ref"),
                       "checks": arr(obj({"condition": ref("ulid"), "result": enum("met", "unmet", "unknown")}, {"how": S}, extra=False)),
                       "artifacts": arr({"anyOf": [obj({"ref": wref("artifact", version=True, spot=False)}),
                                                   obj({"artifact": whole("artifact"), "place": S}, {k: v for k, v in artifact_new.items() if k != "kind"}, extra=False),
                                                   obj({"title": TITLE, "kind": S, "place": S}, artifact_new)]})}, **vis)),
    "run settle": obj({"to": enum("unknown", "failed", "interrupted"), "reason": S}),
    "artifact add": obj({"title": TITLE, "kind": S}, dict(artifact_new, summary=SUMMARY, **vis)),
    "artifact version": obj({"place": S}, {k: v for k, v in artifact_new.items() if k not in ("kind", "place")}),
    "artifact integrated": obj({"into": S, "as": ref("any_ref")}),
    "doc add": obj({"title": TITLE, "body": S},
                   dict({"summary": SUMMARY, "state": enum("draft", "current"), "projects": arr(wref("project"))}, **vis)),
    "doc revise": obj({}, dict({"title": TITLE, "body": S, "summary": SUMMARY, "projects": arr(wref("project")), "state": enum("draft", "current", "replaced", "rejected"),
                                "replaced_by": whole("doc"), "note": S}, **derived)),
    "grant give": obj({"right": enum("manage", "plan", "accept", "achieve", "answer", "own-results"),
                       "to": ref("actor_ref")}, {"may_delegate": B, "on_behalf_of": ref("actor_ref")}),
    "grant take-over": obj({}),
    "grant revoke": obj({"grant": ref("ulid")}, {"reason": S}),
    "link add": obj({"to": ref("any_ref"), "role": enum("reflected_in", "related")}),
    "link remove": obj({"to": ref("any_ref"), "role": enum("reflected_in", "related")}),
    "review": obj({"items": arr(obj({"record": ref("ulid"), "action": enum("confirm", "cancel")}, {"reason": S}),
                                minItems=1)}),
    "redact": obj({"reason": S}, {"target": wref("report", "doc", "artifact", version=False)}),
}
for name, shape in inputs.items():
    defs["input_" + name.replace(" ", "_")] = shape

CODES = ["invalid_input", "not_found", "withheld", "not_permitted", "needs_person", "blocked", "conflict",
         "op_mismatch", "resync", "busy", "unavailable", "internal", "unsupported"]
defs["ok"] = obj({"contract": S, "ok": {"const": True}, "space": S, "op": null(ref("ulid")), "data": {"type": "object"},
                  "warnings": arr(ref("warning")), "more": ref("more")}, extra=False)
defs["error"] = obj({"contract": S, "ok": {"const": False}, "space": null(S), "op": null(ref("ulid")),
                     "error": obj({"code": enum(*CODES), "message": S, "rule": null({"type": "string", "pattern": "^WMH-[0-9]+$"}),
                                   "missing": arr(ref("missing")), "next": arr(S), "refs": arr(ref("wmh_ref"))})},
                    extra=False)

schema = {"$schema": "https://json-schema.org/draft/2020-12/schema", "$id": "wmh.schema.json",
          "title": "WMHの公開操作の入出力（約束%s）" % CONTRACT, "anyOf": [ref("ok"), ref("error")], "$defs": defs}

# ---- 操作の一覧 ----
reads = {
    "version": ("data_version", []),
    "resolve": ("data_items", ["<参照>..."]),
    "show": ("data_items", ["<参照>..."]),
    "list": ("data_found", ["<種類>"]),
    "find": ("data_found", ["<語>"]),
    "history": ("data_history", ["<参照>"]),
    "diff": ("data_diff", ["<参照>", "<参照>"]),
    "brief": ("data_brief", ["<goalかtask>"]),
    "inbox": ("data_inbox", []),
    "next": ("data_next", []),
    "task check": ("data_check", ["<task>"]),
    "links": ("data_links", ["<参照>"]),
    "backup list": ("data_backups", []),
    "backup verify": ("data_verify", ["<控え>"]),
    "changes": ("data_changes", []),
    "project list": ("data_found", []),
    "actor list": ("data_items", []),
    "grant list": ("data_grants", []),
}
targets = {"init": None, "project add": None, "actor add": None, "goal add": None, "question ask": None, "task add": None,
           "artifact add": None, "doc add": None, "review": None, "redact": None, "grant revoke": None,
           "question conclude": "<question>", "run start": "<task>", "run report": "<taskかrun>", "run settle": "<run>",
           "grant give": "<goal・task・doc>", "grant take-over": "<goal・task・doc>", "link add": "<参照>", "link remove": "<参照>",
           "visibility": "<参照>...", "backup create": None, "backup restore": None, "export": None, "artifact integrated": "<artifact@版>"}
need_expect = {"task accept", "task return", "goal achieve", "question conclude", "doc revise"}
ops = []
for name, (data, args) in reads.items():
    ops.append({"op": name, "type": "read", "args": args, "input": None, "data": data, "expect": False})
for name in inputs:
    t = targets.get(name, "<%s>" % name.split()[0]) if name in targets else "<%s>" % name.split()[0]
    ops.append({"op": name, "type": "change", "args": [t] if t else [], "input": "input_" + name.replace(" ", "_"),
                "data": {"init": "data_init", "redact": "data_redact", "backup create": "data_backup", "backup restore": "data_restore", "export": "data_export"}.get(name, "data_changed"),
                "expect": name in need_expect})


def dump(path, value):
    with open(os.path.join(HERE, path), "w", encoding="utf-8", newline="\n") as fh:
        json.dump(value, fh, ensure_ascii=False, indent=1)
        fh.write("\n")


if __name__ == "__main__":
    dump("wmh.schema.json", schema)
    dump("ops.json", {"contract": CONTRACT, "exit_codes": {
        "0": ["ok"], "1": ["not_found", "withheld", "not_permitted", "needs_person", "blocked", "conflict",
                           "op_mismatch", "resync"],
        "2": ["invalid_input", "unsupported"], "3": ["busy", "unavailable"], "4": ["internal"]}, "ops": ops})
    print("defs", len(defs), "ops", len(ops))
