"""kbp.schema.json と ops.json を書き出す。使い方: python -I -B make_schema.py
共通の部分（返事の外側、参照、公開範囲、変更の結果）は、WMHの wmh-io/make_schema.py とそろえた。"""
import json
import os

HERE = os.path.dirname(os.path.abspath(__file__))
ref = lambda name: {"$ref": "#/$defs/" + name}
arr = lambda of, **kw: dict({"type": "array", "items": of}, **kw)
null = lambda of: {"anyOf": [of, {"type": "null"}]}
enum = lambda *v: {"enum": list(v)}


def obj(required, optional=None, extra=True):
    """required / optional は {項目名: 形}。知らない項目は、読む側が無視する約束なので許す。"""
    props = dict(required)
    props.update(optional or {})
    return {"type": "object", "properties": props, "required": sorted(required), "additionalProperties": extra}


S, B, N = {"type": "string"}, {"type": "boolean"}, {"type": "integer", "minimum": 0}
TITLE = {"type": "string", "minLength": 1, "maxLength": 120, "pattern": "^[^\\n\\r]*$"}
SUMMARY = {"type": "string", "maxLength": 240, "pattern": "^[^\\n\\r]*$"}
ULID = "[0-9A-HJKMNP-TV-Z]{26}"
WORKS = ["research", "design", "build", "fix", "improve", "test", "measure", "review", "migrate", "configure", "release", "operate",
         "write", "produce"]


def kref(*kinds):
    """KBPの参照。投入のほかは、返すときに必ず版を付ける。"""
    v = "" if kinds == ("entry",) else "@[1-9][0-9]*"
    return {"type": "string", "pattern": "^kbp:(%s)/%s%s(#.+)?$" % ("|".join(kinds), ULID, v)}


defs = {
    "ulid": {"type": "string", "pattern": "^%s$" % ULID},
    "time": {"type": "string", "pattern": "^\\d{4}-\\d{2}-\\d{2}T\\d{2}:\\d{2}:\\d{2}\\.\\d{3}Z$"},
    "any_ref": {"type": "string", "pattern": "^([a-z]+:.+|[wxdgq]-[0-9a-f]{8,})$"},
    "actor_ref": {"description": "WMHの担当。KBPを単独で使うときの名前と、担当のない会話も入る",
                  "anyOf": [{"type": "string", "pattern": "^wmh:actor/%s$" % ULID}, {"type": "string", "pattern": "^acz:thread/%s$" % ULID},
                            {"type": "string", "pattern": "^name:.+$"}]},
    "evidence_ref": {"description": "根拠や、本文の元に使う参照。中身が一つに決まるものに限る", "anyOf": [
        {"type": "string", "pattern": "^wmh:(goal|question|task|artifact|doc)/%s@[1-9][0-9]*(#.+)?$" % ULID},
        {"type": "string", "pattern": "^wmh:report/%s(#.+)?$" % ULID}, kref("source", "knowledge", "proposal"),
        {"type": "string", "pattern": "^(kbp:entry|acz:message)/%s(#.+)?$" % ULID}, {"type": "string", "pattern": "^acz:thread/%s#turn=.+$" % ULID},
        {"type": "string", "pattern": "^git:[^@]+@[0-9a-f]{7,64}(:.+)?$"}, {"type": "string", "pattern": "^((wp|ad|kh):.+|[wxdgq]-[0-9a-f]{8,})$"}]},
    "ai": obj({"all": enum("allow", "deny")}, {"except": {"type": "object", "additionalProperties": enum("allow", "deny")}}, extra=False),
    "external": enum("none", "limited", "public"),
    "warning": obj({"code": S, "message": S}, {"ref": ref("any_ref"), "next": arr(S)}),
    "missing": obj({"field": S, "message": S}),
    "more": obj({"limited": N, "withheld": null(N), "next": null(S)}, extra=False),
    "changed": obj({"ref": ref("any_ref"), "state": S, "version": null(N), "rev": null(N), "made": B}, {"ai": ref("ai"), "restored_from": ref("any_ref")}),
}
vis = {"ai": ref("ai"), "external": ref("external")}
KIND, IMPACT = enum("finding", "method"), enum("high", "normal")
SUPPORT, STATE = enum("hypothesis", "confirmed", "refuted"), enum("current", "superseded", "retired")
CLASS = enum("design", "report", "document", "tool", "skill", "paper", "video", "audio", "image", "file", "archive")
ROLE, DEPTH = enum("origin", "support", "counter", "case", "applied"), enum("checked", "secondary", "summary", "unchecked")
MARK = enum("scope", "counter", "conflict", "source_changed", "source_lost", "example", "manual")
hit = obj({"ref": ref("any_ref"), "heading": null(S), "excerpt": S, "bytes": N})
head_k = {"ref": kref("knowledge"), "title": TITLE, "summary": SUMMARY, "kind": KIND, "works": arr(enum(*WORKS)), "topics": arr(S), "applies_when": S,
          "has_exceptions": B, "has_conflict": B, "support": SUPPORT, "state": STATE, "impact": IMPACT, "marks": arr(MARK), "version": N,
          "current_version": N, "updated_at": ref("time"), **vis}
head_d = {"ref": ref("any_ref"), "class": CLASS, "title": TITLE, "summary": null(SUMMARY), "state": enum("available", "unverified", "lost"),
          "collection": null(S), "updated_at": ref("time"), "frozen": B, "branch": null(S), "other_versions": N, **vis}
tool = {"place": S, "caution": null(S), "terms": null(S), "own": B, "version_check": null(S)}
item_ok = {"ref": ref("any_ref"), "status": enum("ok", "lost"), "title": TITLE, "summary": null(SUMMARY), "state": S, "version": null(N),
           "current_version": null(N), "changed": B, "rev": null(N), "replaced_by": null(ref("any_ref")), "updated_at": ref("time"), **vis}
judgment = obj({"result": enum("accepted", "returned", "rejected", "withdrawn"), "decided_by": ref("actor_ref"), "recorded_by": ref("actor_ref"), "channel": enum("cli", "screen"),
                "source": null(ref("any_ref")), "at": ref("time"), "op": ref("ulid"), "withdrawn": null(ref("withdrawn"))},
               {"reason": null(S), "proxy": null(enum("unreviewed", "confirmed", "rejected")), "by_author": B, "record": ref("ulid")})
part = obj({"name": S, "bytes": N}, {"text": S, "items": arr({"type": "object"}), "ref": ref("any_ref")})
evidence = obj({"id": ref("ulid"), "ref": ref("evidence_ref"), "role": ROLE, "depth": DEPTH, "excerpt": null(S), "note": null(S),
                "now": enum("same", "changed", "missing", "unknown"), "ai": ref("ai")}, {"hidden": arr(S)})
defs.update({
    "heading_knowledge": obj(head_k),
    "heading_document": obj(head_d, tool),
    "found_knowledge": obj(dict(head_k, hit=hit)),
    "found_document": obj(dict(head_d, hit=hit), tool),
    "evidence": evidence,
    "item": {"anyOf": [obj(item_ok, {"detail": {"type": "object"}, "hidden": arr(S), "note": S}), ref("item_closed")]},
    "item_closed": dict(obj({"ref": ref("any_ref"), "status": enum("not_found", "withheld", "foreign", "unavailable", "lost")}, {"note": S}, extra=False),
                        description="題も値も返さないもの。控えから戻して失われた版（lost）も、値が分からないのでこの形になる"),
    "restricted": dict(obj({"ref": ref("any_ref"), "ai": ref("ai")}, extra=False), description="会話の今の値より厳しくなるもの。題を出さず、参照と値だけを示す"),
    # ---- show の detail ----
    "detail_knowledge": obj({"kind": KIND, "applies_when": S, "not_when": S, "env_note": S, "exceptions": arr(S), "checked_scope": S, "body": S,
                             "works": arr(enum(*WORKS)), "topics": arr(S), "cues": arr(S), "support": SUPPORT, "impact": IMPACT, "marks": arr(MARK),
                             "relations": arr(obj({"kind": enum("premise", "general", "exception", "conflict", "supersedes"), "ref": kref("knowledge")})),
                             "evidence_counts": {"type": "object", "additionalProperties": N}, "created_by": ref("actor_ref"), "created_at": ref("time")}),
    "detail_entry": obj({"body": S, "refs": arr(ref("any_ref")), "source": null(ref("any_ref")), "created_by": null(ref("actor_ref")), "created_at": ref("time"), "used_in": null(kref("proposal")),
                         "dropped_reason": null(S)}),
    "detail_source": obj({"class": CLASS, "place": S, "caution": null(S), "terms": null(S), "own": B, "version_check": null(S),
                          "toc": arr(obj({"heading": S, "place": S})), "files": arr(obj({"name": S, "sha256": S, "bytes": N}))}),
    "group_knowledge": obj({"items": arr(ref("found_knowledge")), "limited": N, "next": null(S)}),
    "group_document": obj({"items": arr(ref("found_document")), "limited": N, "next": null(S)}),
    # ---- 読む操作の data ----
    "data_version": obj({"product": S, "contract": S, "schema": N}),
    "data_items": obj({"items": arr(ref("item"))}),
    "data_kinds": obj({"kinds": arr(obj({"code": enum(*WORKS), "label": S, "description": S, "example": S}))}),
    "data_search": obj({"words": arr(S), "partial": B, "indexed_at": ref("time"), "knowledge": ref("group_knowledge"), "documents": ref("group_document"),
                        "past": ref("group_document"), "restricted": arr(ref("restricted"))}),
    "data_match": obj({"picked": obj({"works": arr(enum(*WORKS)), "topics": arr(S)}),
                       "items": arr(obj(dict(head_k, result=enum("match", "check"), bytes=N,
                                             reasons=arr(obj({"axis": enum("topic", "cue", "work"), "name": S, "word": S}), minItems=1),
                                             unknown=arr(obj({"axis": enum("topic", "work", "env"), "message": S})))))}),
    "data_open": obj({"level": enum(1, 2, 3, 4, 5), "heading": {"anyOf": [ref("heading_knowledge"), ref("heading_document")]}, "parts": arr(part),
                      "next": arr(obj({"level": enum(1, 2, 3, 4, 5), "ref": ref("any_ref"), "label": S, "bytes": null(N)}))},
                     {"owner": obj({"product": enum("wmh", "acz"), "ref": ref("any_ref"), "command": S}), "old_ref": S, "restricted": arr(ref("restricted"))}),
    "data_links": obj({"results": arr(obj({"ref": ref("any_ref"), "restricted": arr(ref("restricted")), "items": arr(obj({
        "ref": {"anyOf": [kref("knowledge", "proposal"), kref("entry")]}, "role": enum("origin", "support", "counter", "case", "applied", "basis", "source"), "title": TITLE,
        "state": S, "to": ref("any_ref"), "match": enum("overlap", "whole", "object", "unclear"), "other_version": B, "impact": null(IMPACT), "excerpt_bytes": N,
        "ai": ref("ai"), "external": ref("external")}))}))}),
    "judgment": judgment,
    "withdrawn": dict(obj({"decided_by": ref("actor_ref"), "recorded_by": ref("actor_ref"), "channel": enum("cli", "screen"), "source": null(ref("any_ref")), "at": ref("time"), "op": ref("ulid")},
                          {"reason": null(S)}), description="代理の記録を、本人が取り消した操作。WMHの受入の withdrawn と同じ項目"),
    "data_inbox": obj({"items": arr({"anyOf": [ref("inbox_proposal"), ref("inbox_proxy")]})}),
    "inbox_proxy": obj({"kind": {"const": "proxy_review"}, "ref": kref("proposal"), "rev": N, "title": TITLE, "summary": null(SUMMARY), "record": ref("ulid"),
                        "judgment": enum("proposal accept", "proposal return", "proposal reject"), "by_author": B, "from": ref("actor_ref"), "since": ref("time"),
                        "source": null(ref("any_ref")), "op": ref("ulid"), "target": null(kref("knowledge")), "bytes": N}, {"hidden": arr(S)}),
    "inbox_proposal": obj({"kind": {"const": "proposal"}, "ref": kref("proposal"), "rev": N, "title": TITLE, "summary": null(SUMMARY),
                                         "action": enum("new", "revise", "link", "retire", "scope", "words"),
                                         "why": enum("loosen", "high_impact", "conflict", "hidden_high_impact"), "why_text": S, "before": null(S), "after": null(S),
                                         "reason": S, "from": ref("actor_ref"), "since": ref("time"), "target": null(kref("knowledge")), "impact": null(IMPACT), "bytes": N}),
    "data_proposal": obj({"ref": kref("proposal"), "state": enum("open", "returned", "accepted", "rejected", "withdrawn"), "rev": N, "version": N, "title": TITLE,
                          "summary": null(SUMMARY), "action": enum("new", "revise", "link", "retire", "scope", "words"),
                          "needed": enum("author", "other", "person"), "why": null(enum("loosen", "high_impact", "conflict", "hidden_high_impact")),
                          "target": null(obj({"ref": kref("knowledge"), "base_version": N, "current_version": N, "stale": B})), "replaces": arr(kref("knowledge")),
                          "changes": arr(obj({"field": S, "before": {}, "after": {}}, {"unified": S})), "reason": S, "authors": arr(ref("actor_ref")),
                          "evidence": arr(ref("evidence")), "basis": arr(obj({"ref": ref("any_ref"), "ai": ref("ai")})),
                          "checks": arr(obj({"code": enum("fields", "refs", "base", "quote", "secret", "examples", "cycle"), "ok": B, "message": S})),
                          "similar": arr(obj({"ref": kref("knowledge"), "title": TITLE})),
                          "decisions": arr(ref("judgment")),
                          **vis}, {"hidden": arr(S)}),
    "data_check": obj({"checked": N, "matches": arr(obj({"name": S, "sha256": S, "source": kref("source"), "title": TITLE, "class": CLASS}))}),
    # ---- 初めの設定と控え（WMHと同じ形） ----
    "data_actors": obj({"items": arr(obj({"ref": ref("actor_ref"), "actor_kind": enum("person", "agent", "automation"), "linked_to": null(ref("actor_ref")), "automation": B}))}),
    "data_init": obj({"data_root": S, "settings": enum("created", "same"), "admin": ref("actor_ref")}),
    "backup": obj({"id": ref("ulid"), "at": ref("time"), "by": null(ref("actor_ref")), "place": S, "schema": N, "position": S, "objects": N}),
    "data_backup": obj({"backup": ref("backup")}),
    "data_backups": obj({"backups": arr(ref("backup"))}),
    "data_verify": obj({"backup": ref("backup"), "good": B, "problems": arr(S)}),
    "data_restore": obj({"backup": ref("backup"), "position": null(S), "numbers": enum("carried", "skipped"), "reapplied": obj({"visibility": N, "redacted": N}),
                         "previous_place": null(S)}, {"database": enum("readable", "broken", "missing"), "resync": {"const": True}}),
    "data_export": obj({"place": S, "at": ref("time"), "schema": N, "objects": N, "bytes": N, "sha256": {"type": "string", "pattern": "^[0-9a-f]{64}$"}}),
    # ---- 変化（WMHと同じ形） ----
    "data_changes": obj({"position": {"type": "string", "pattern": "^%s:[0-9]+$" % ULID}, "items": arr(obj({
        "ref": {"anyOf": [kref("knowledge", "proposal", "source"), kref("entry")]}, "type": enum("visibility", "redacted", "state"), "source": null(ref("any_ref")),
        "actor": ref("actor_ref"), "op": ref("ulid"), "at": ref("time")}))}),
    # ---- 変更の操作の data ----
    "data_changed": obj({"items": arr(ref("changed"), minItems=1)}),
    "data_redact": obj({"found": arr(obj({"ref": ref("any_ref"), "field": S, "count": N})), "erased": B, "pending": B, "backups_erased": N,
                        "outside": arr(obj({"kind": enum("backup_copy", "export", "broken", "original", "source"), "place": S, "at": null(ref("time"))}))},
                       {"remaining": arr(S, minItems=1)}),
})
inputs = {
    "match": obj({}, {"title": S, "purpose": S, "scope": S, "text": S, "works": arr(enum(*WORKS)), "topics": arr(S), "env": arr(S), "project": ref("any_ref")}),
    "source check": obj({"files": arr(obj({"name": S, "sha256": {"type": "string", "pattern": "^[0-9a-f]{64}$"}, "bytes": N}), minItems=1)}),
    "capture": obj({"body": S}, dict(refs=arr(ref("any_ref")), basis=arr(ref("evidence_ref")), **vis)),
    "visibility": {"anyOf": [obj({"ai": ref("ai")}, {"external": ref("external"), "reason": S}), obj({"external": ref("external")}, {"reason": S})]},
    "init": {"anyOf": [obj({"admin": {"type": "string", "pattern": "^wmh:actor/%s$" % ULID}, "automation": {"type": "string", "pattern": "^wmh:actor/%s$" % ULID}}), obj({"admin_name": TITLE})]},
    "actor add": {"anyOf": [obj({"name": TITLE, "kind": enum("person", "agent", "automation")}), obj({"actor": {"type": "string", "pattern": "^wmh:actor/%s$" % ULID}})]},
    "actor link": obj({"name": TITLE, "actor": {"type": "string", "pattern": "^wmh:actor/%s$" % ULID}}, {"automation": {"type": "string", "pattern": "^wmh:actor/%s$" % ULID}}),
    "actor automation": obj({"actor": {"type": "string", "pattern": "^wmh:actor/%s$" % ULID}}),
    "export": obj({"to": S}),
    "backup create": obj({}, {"to": S}),
    "backup restore": {"anyOf": [obj({"backup": ref("ulid")}, {"accept_loss": B}), obj({"place": S}, {"accept_loss": B})]},
    "proposal accept": obj({}, {"note": S}),
    "proposal return": obj({"reason": S}),
    "proposal reject": obj({"reason": S}),
    "review": obj({"items": arr(obj({"record": ref("ulid"), "action": enum("confirm", "cancel")}, {"reason": S}), minItems=1)}),
    "redact": obj({"reason": S}, {"target": {"anyOf": [kref("entry"), kref("source", "knowledge", "proposal")]}}),
}
for name, shape in inputs.items():
    defs["input_" + name.replace(" ", "_")] = shape
CODES = ["invalid_input", "not_found", "withheld", "not_permitted", "needs_person", "blocked", "conflict", "op_mismatch", "resync", "busy", "unavailable",
         "internal", "unsupported"]
defs["ok"] = obj({"contract": S, "ok": {"const": True}, "space": S, "op": null(ref("ulid")), "data": {"type": "object"}, "warnings": arr(ref("warning")),
                  "more": ref("more")}, extra=False)
defs["error"] = obj({"contract": S, "ok": {"const": False}, "space": null(S), "op": null(ref("ulid")),
                     "error": obj({"code": enum(*CODES), "message": S, "rule": null({"type": "string", "pattern": "^KBP-[0-9]+$"}),
                                   "refs": arr(ref("any_ref")), "missing": arr(ref("missing")), "next": arr(S)})}, extra=False)
defs["ai_file_line"] = obj({"ai": ref("ai")}, {"ref": ref("any_ref")}, extra=False)
schema = {"$schema": "https://json-schema.org/draft/2020-12/schema", "$id": "kbp.schema.json", "title": "KBPの公開操作の入出力（約束0.9）",
          "anyOf": [ref("ok"), ref("error")], "$defs": defs}

R, C = "read", "change"
OPS = [("version", R, [], None, "data_version"), ("resolve", R, ["<参照>..."], None, "data_items"), ("show", R, ["<参照>..."], None, "data_items"),
       ("search", R, ["<語>"], None, "data_search"), ("match", R, [], "match", "data_match"), ("open", R, ["<参照>"], None, "data_open"),
       ("links", R, ["<参照>..."], None, "data_links"), ("kinds", R, [], None, "data_kinds"), ("inbox", R, [], None, "data_inbox"),
       ("proposal show", R, ["<変更案>"], None, "data_proposal"), ("source check", R, [], "source check", "data_check"),
       ("capture", C, [], "capture", "data_changed"), ("visibility", C, ["<参照>..."], "visibility", "data_changed"), ("proposal accept", C, ["<変更案@版>"], "proposal accept", "data_changed"),
       ("proposal return", C, ["<変更案@版>"], "proposal return", "data_changed"), ("proposal reject", C, ["<変更案@版>"], "proposal reject", "data_changed"),
       ("review", C, [], "review", "data_changed"), ("redact", C, [], "redact", "data_redact"),
       ("actor list", R, [], None, "data_actors"), ("actor add", C, [], "actor add", "data_changed"), ("actor link", C, [], "actor link", "data_changed"), ("actor automation", C, [], "actor automation", "data_changed"),
       ("init", C, [], "init", "data_init"), ("export", C, [], "export", "data_export"), ("changes", R, [], None, "data_changes"), ("backup list", R, [], None, "data_backups"), ("backup verify", R, ["<控え>"], None, "data_verify"), ("backup create", C, [], "backup create", "data_backup"),
       ("backup restore", C, [], "backup restore", "data_restore")]
ops = [{"op": o, "type": t, "args": a, "input": "input_" + i.replace(" ", "_") if i else None, "data": d,
        "expect": o in ("proposal accept", "proposal return", "proposal reject"), "stage": "later" if o == "source check" else "first"}
       for o, t, a, i, d in OPS]
catalog = {"product": "kbp", "contract": "0.9", "exit_codes": {"0": ["ok"], "1": ["not_found", "withheld", "not_permitted", "needs_person", "blocked", "conflict",
           "op_mismatch", "resync"], "2": ["invalid_input", "unsupported"], "3": ["busy", "unavailable"], "4": ["internal"]}, "ops": ops}
if __name__ == "__main__":
    for path, value in (("kbp.schema.json", schema), ("ops.json", catalog)):
        with open(os.path.join(HERE, path), "w", encoding="utf-8", newline="\n") as fh:
            json.dump(value, fh, ensure_ascii=False, indent=1)
            fh.write("\n")
    print("操作 %d、形 %d" % (len(ops), len(defs)))
