"""ACZの公開操作の形（acz.schema.json）、一覧（ops.json）、例（examples/）を作る。標準のPythonだけで動く。
例の場面は、WMHの wmh-io/ と同じ架空の「写真整理アプリ」。Thread、Actor、Taskの番号もそろえる。
どの例も、同じ状態から一回だけ呼んだ結果を表す。"""
import json
import os

HERE = os.path.dirname(os.path.abspath(__file__))
S, I, B, N = {"type": "string"}, {"type": "integer", "minimum": 0}, {"type": "boolean"}, {"type": "null"}
R = lambda n: {"$ref": "#/$defs/" + n}
MAYBE = lambda s: {"anyOf": [s, N]}
def obj(req, opt=None, more=True):
    p = dict(req); p.update(opt or {})
    return {"type": "object", "properties": p, "required": sorted(req), "additionalProperties": more}
LINE = lambda n: {"type": "string", "maxLength": n, "pattern": "^[^\\n\\r]*$"}
U = "[0-9A-HJKMNP-TV-Z]{26}"
HIDDEN = {"type": "array", "items": S}
TURN = {"enum": ["waiting", "sent", "completed", "interrupted", "unknown"]}

DEFS = {
    "ulid": {"type": "string", "pattern": "^" + U + "$"},
    "time": {"type": "string", "pattern": "^\\d{4}-\\d{2}-\\d{2}T\\d{2}:\\d{2}:\\d{2}\\.\\d{3}Z$"},
    "any_ref": {"type": "string", "pattern": "^[a-z]+:.+$"},
    "acz_ref": {"type": "string", "pattern": "^acz:(thread|message|profile|workspace)/" + U + "(#turn=[1-9][0-9]*(-[1-9][0-9]*)?)?$"},
    "thread_ref": {"type": "string", "pattern": "^acz:thread/" + U + "(#turn=[1-9][0-9]*(-[1-9][0-9]*)?)?$"},
    "actor_ref": {"type": "string", "pattern": "^wmh:actor/" + U + "$"},
    "position": {"type": "string", "pattern": "^" + U + ":[0-9]+$"},
    "ai": obj({"all": {"enum": ["allow", "deny"]}}, {"except": {"type": "object", "additionalProperties": {"enum": ["allow", "deny"]}}}, False),
    "external": {"enum": ["none", "limited", "public"]},
    "warning": obj({"code": S, "message": S}, {"ref": R("any_ref"), "next": {"type": "array", "items": S}}),
    "more": obj({"limited": I, "withheld": MAYBE(I), "next": MAYBE(S)}, None, False),
    "missing": obj({"field": S, "message": S}),
    "ok": obj({"contract": S, "ok": {"const": True}, "space": S, "op": MAYBE(R("ulid")), "data": {"type": "object"},
               "warnings": {"type": "array", "items": R("warning")}, "more": R("more")}, None, False),
    "error": obj({"contract": S, "ok": {"const": False}, "space": MAYBE(S), "op": MAYBE(R("ulid")),
                  "error": obj({"code": {"enum": ["invalid_input", "not_found", "withheld", "not_permitted", "needs_person", "blocked", "conflict", "op_mismatch", "resync", "busy", "unavailable", "internal", "unsupported"]}, "message": S, "rule": MAYBE(S), "refs": {"type": "array", "items": R("any_ref")},
                                "missing": {"type": "array", "items": R("missing")}, "next": {"type": "array", "items": S}}, None, False)}, None, False),
    "turn_mark": obj({"no": {"type": "integer", "minimum": 1}, "state": TURN, "undone": B, "ai": R("ai")}, None, False),
    "item_ok": obj({"ref": R("acz_ref"), "status": {"enum": ["ok", "undone"]}, "title": dict(LINE(120), minLength=1),
                    "summary": MAYBE(LINE(240)), "state": S, "version": N, "current_version": N, "changed": B, "rev": I,
                    "replaced_by": N, "updated_at": R("time"), "ai": R("ai"), "external": R("external")},
                   {"turns": {"type": "array", "items": R("turn_mark")}, "actor": MAYBE(R("actor_ref")), "hidden": HIDDEN}),
    "item_closed": obj({"ref": R("any_ref"), "status": {"enum": ["not_found", "withheld", "foreign", "unavailable"]}}, None, False),
    "item_lost": obj({"ref": R("acz_ref"), "status": {"const": "lost"}}, {"note": LINE(240)}, False),
    "item": {"anyOf": [R("item_ok"), R("item_lost"), R("item_closed")]},
    "speaker": obj({"kind": {"enum": ["person", "agent", "thread", "system"]}}, {"name": S, "actor": MAYBE(R("actor_ref")), "thread": R("thread_ref"), "message": R("acz_ref")}, False),
    "utterance": obj({"no": {"type": "integer", "minimum": 1}, "at": R("time"), "speaker": R("speaker"), "text": S, "masked": I}, None, False),
    "turn_ok": obj({"no": {"type": "integer", "minimum": 1}, "status": {"enum": ["ok", "undone"]}, "state": TURN, "ai": R("ai"),
                    "started_at": MAYBE(R("time")), "ended_at": MAYBE(R("time")), "provider": MAYBE(S), "model": MAYBE(S),
                    "utterances": {"type": "array", "items": R("utterance")}}, {"hidden": HIDDEN}, False),
    "turn_closed": obj({"no": {"type": "integer", "minimum": 1}, "status": {"enum": ["withheld", "lost"]}}, None, False),
    "data_version": obj({"product": S, "contract": S, "schema": I}),
    "data_items": obj({"items": {"type": "array", "items": R("item")}}),
    "data_read": obj({"ref": R("thread_ref"), "status": {"enum": ["ok", "undone", "lost"]}, "title": MAYBE(S),
                      "turns": {"type": "array", "items": {"anyOf": [R("turn_ok"), R("turn_closed")]}}}, {"hidden": HIDDEN}),
    "data_changes": obj({"position": R("position"), "items": {"type": "array", "items": obj(
        {"ref": R("thread_ref"), "type": {"enum": ["visibility", "redacted", "lost"]}, "first_turn": MAYBE({"type": "integer", "minimum": 1}),
         "source": N, "actor": MAYBE(R("actor_ref")), "op": R("ulid"), "at": R("time")})}}),
    "data_redact": obj({"found": {"type": "array", "items": obj({"ref": MAYBE(R("acz_ref")), "field": {"enum": ["title", "input", "utterance", "tool_call", "tool_result", "file_name", "note", "message", "handover", "attachment", "approval", "outside", "notice", "instructions", "setting", "reason"]}, "count": I}, None, False)},
                        "erased": B, "pending": B, "backups_erased": I,
                        "outside": {"type": "array", "items": obj({"kind": {"enum": ["provider_history", "workspace_file", "backup_copy", "export", "broken", "unusable_backup"]}, "place": S, "at": MAYBE(R("time"))}, None, False)}}, None, False),
}
EXITS = {"0": ["ok"], "1": ["not_found", "withheld", "not_permitted", "needs_person", "blocked", "op_mismatch", "resync"], "2": ["invalid_input", "unsupported"], "3": ["busy", "unavailable"], "4": ["internal"]}
OPS = [("version", [], "data_version"), ("resolve", ["<参照>..."], "data_items"),
       ("thread read", ["<thread の参照>"], "data_read"), ("changes", [], "data_changes"), ("redact", [], "data_redact")]

# ---- 架空の状態 ----
WORK, LEAD, DIR = "01QAP30VM0NM418HTA2QJPQM4A", "01QAP30VM0P3WHJWZ8S2GTZJ0Y", "01QAP30VM0SK2MJHHSDZYQQ1XE"
GONE, PLAIN = "01QAP30VM0GQ6T1MZB0W4K7E2D", "01QAP30VM0K5V9C3R8N2X6J1TF"
USER, A_DIR, A_LEAD, A_WORK = ("wmh:actor/" + x for x in ("01QAP30VM0M9AH7HZ0YVNAG2HK", "01QAP32P707WWXBGT8WPVST1Q8", "01QAP34GT0EBFWZC64E2P2AQ6Y", "01QAP36BD0GTZ9MNBP5MRPMC16"))
MSG, MSG2 = "01QAP4F2T0R9D5W3E7H1K8B6CQ", "01QAP6A5B0J7M3X9V1C4D8N2ST"
PROFILE, SPACE = "01QAP30VM0B2Y7Q4Z9S5A1G3HN", "01QAP30VM0E8J3M6X1T5R9V2WC"
GEN, OLDGEN = "01QAP30VM0H4N8P2C6F0Q9D7ZA", "01QAP30VM02B6K1W5Y8G3S7RXE"
ALLOW, NOCODEX = {"all": "allow", "except": {}}, {"all": "allow", "except": {"codex": "deny"}}
at = lambda h, m: "2030-04-01T%02d:%02d:00.000Z" % (h, m)
th = lambda t, loc="": "acz:thread/" + t + (("#turn=" + loc) if loc else "")

def item(ref, title, state, ai=ALLOW, status="ok", summary=None, rev=1, when=at(10, 30), **extra):
    d = {"ref": ref, "status": status, "title": title, "summary": summary, "state": state, "version": None, "current_version": None,
         "changed": False, "rev": rev, "replaced_by": None, "updated_at": when, "ai": ai, "external": "none"}
    d.update(extra); return d
mark = lambda no, state="completed", ai=ALLOW, undone=False: {"no": no, "state": state, "undone": undone, "ai": ai}
def say(no, h, m, speaker, text, masked=0): return {"no": no, "at": at(h, m), "speaker": speaker, "text": text, "masked": masked}
person = {"kind": "person", "name": "利用者", "actor": USER}
agent = lambda name, actor: {"kind": "agent", "name": name, "actor": actor}
def turn(no, us, ai=ALLOW, status="ok", state="completed", s=None, e=None, provider="claude", model="claude-opus-5-6"):
    return {"no": no, "status": status, "state": state, "ai": ai, "started_at": s, "ended_at": e, "provider": provider, "model": model, "utterances": us}

T12 = turn(12, [say(1, 9, 52, person, "並べ替えの初めの順は、新しい順にしてください。"),
                say(2, 9, 53, agent("claude", A_DIR), "新しい順に決めたと、代わりに記録しました。違っていれば直してください。")], s=at(9, 52), e=at(9, 53))
T4 = turn(4, [say(1, 9, 25, {"kind": "thread", "name": "ディレクター", "actor": A_DIR, "thread": th(DIR, "3"), "message": "acz:message/" + MSG},
                  "写真を撮った日で並べ替えられるようにしてください。"),
              say(2, 9, 26, agent("claude", A_LEAD), "撮影日を読み取る作業と、一覧に並べ替えを付ける作業に分けました。")], s=at(9, 25), e=at(9, 26))
T7 = turn(7, [say(1, 9, 40, person, "写真の置き場所の鍵は token=[伏せた値] です。使い終わったら消します。", 1),
              say(2, 9, 41, agent("claude", A_LEAD), "受け取りました。記録には残しません。")], s=at(9, 40), e=at(9, 41))

# 送り手のTurn（LEADの11）は、頼んだ後に、codexに送れないものを読んだ
T13 = dict(turn(13, [say(1, 9, 58, {"kind": "thread", "name": "リード", "actor": A_LEAD, "message": "acz:message/" + MSG2}, "撮影日のない写真を、どう並べるつもりですか。"),
                     say(2, 9, 59, agent("claude", A_WORK), "一覧の最後にまとめる案です。")], s=at(9, 58), e=at(9, 59)), hidden=["utterances.0.speaker.thread"])
T1 = turn(1, [say(1, 9, 1, person, "写真を整理するアプリを作りたい。"),
              say(2, 9, 2, agent("claude", A_DIR), "まず、何枚くらいの写真を、どう探したいかを教えてください。")], s=at(9, 1), e=at(9, 2))
T10 = turn(10, [say(1, 9, 56, {"kind": "system", "name": "ACZ"}, "実装担当から、結果が届きました。"),
                say(2, 9, 56, agent("claude", A_LEAD), "報告を読み、受入条件と照らします。")], s=at(9, 56), e=at(9, 56))
EXAMPLES = []
def ex(name, op, about, argv, data=None, error=None, env="ai:claude", more=(0, 0, None), warnings=(), opid=None, rule=None):
    head = {"contract": "0.9", "ok": error is None, "space": "main", "op": opid}
    if error is None:
        out = dict(head, data=data, warnings=list(warnings), more=dict(zip(("limited", "withheld", "next"), more)))
    else:
        code, message, nxt = error
        out = dict(head, error={"code": code, "message": message, "rule": rule, "refs": [], "missing": [], "next": nxt})
    exits = {c: int(k) for k, cs in EXITS.items() for c in cs}
    EXAMPLES.append({"name": name, "op": op, "about": about, "env": {"ACZ_FOR": env} if env else {},
                     "argv": ["acz"] + op.split() + argv + ["--space", "main", "--json"], "input": None,
                     "exit": 0 if error is None else exits[error[0]], "stdout": out})

ex("version.ok", "version", "製品、約束、DBの形の版", [], {"product": "0.1.0", "contract": "0.9", "schema": 1}, env=None)
ex("resolve.ok", "resolve", "Threadだけの参照の値は、全部のTurnを合わせたもの。箇所を付けると、そのTurnの値になる。作業場所のフォルダの場所は返さない",
   [th(DIR, "12"), th(LEAD), "acz:message/" + MSG, "acz:profile/" + PROFILE, "acz:workspace/" + SPACE],
   {"items": [item(th(DIR, "12"), "写真整理アプリの相談", "completed", when=at(9, 53), actor=A_DIR, turns=[mark(12)]),
              item(th(LEAD), "撮った日で並べ替える", "active", NOCODEX, summary="撮影日の読み取りと一覧の並べ替えを分けて進める", rev=18, actor=A_LEAD),
              item("acz:message/" + MSG, "依頼：撮った日で並べ替える", "accepted", when=at(9, 26)),
              item("acz:profile/" + PROFILE, "リード", "active", when=at(9, 0)),
              item("acz:workspace/" + SPACE, "写真整理アプリ", "active", when=at(9, 0))]}, env="human")
ex("resolve.mixed", "resolve", "取り消したTurn、送れないTurn、削除したThread、ほかの製品、存在しないものが混ざる。送れないものは題も返さない",
   [th(DIR, "8-9"), th(LEAD, "11"), th(GONE, "3"), "wmh:task/01QAP4EMF01XGQQACED87M4S8Q@1", th(PLAIN[:-1] + "Z", "1")],
   {"items": [item(th(DIR, "8-9"), "写真整理アプリの相談", "interrupted", status="undone", when=at(9, 45), actor=A_DIR, turns=[mark(8), mark(9, "interrupted", undone=True)]),
              {"ref": th(LEAD, "11"), "status": "withheld"},
              {"ref": th(GONE, "3"), "status": "lost", "note": "利用者が削除した"},
              {"ref": "wmh:task/01QAP4EMF01XGQQACED87M4S8Q@1", "status": "foreign"},
              {"ref": th(PLAIN[:-1] + "Z", "1"), "status": "not_found"}]}, env="ai:codex", more=(0, 1, None))
NO_TITLE = {"code": "title_withheld", "message": "題は、送れないTurnを含むため返さない"}
ex("resolve.title-hidden", "resolve", "Turnは送れるが、会話の題は、全部のTurnを合わせた値に従うので送れない。題を種類の名前に替え、hidden に示す", [th(LEAD, "4")],
   {"items": [item(th(LEAD, "4"), "会話", "completed", when=at(9, 26), actor=A_LEAD, turns=[mark(4)], hidden=["title"])]}, env="ai:codex",
   warnings=[dict(NO_TITLE, ref=th(LEAD, "4"))])
ex("resolve.lost-turn", "resolve", "控えから戻して失われたTurn。値も一緒に失われたので、題も値も返さない。使う側は、前に確かめた値を使う。戻した後のTurnは、ずっと大きい番号になる", [th(LEAD, "19"), th(LEAD, "1019")],
   {"items": [{"ref": th(LEAD, "19"), "status": "lost", "note": "控えから戻したときに失われた"},
              item(th(LEAD, "1019"), "撮った日で並べ替える", "completed", NOCODEX, when=at(12, 5), actor=A_LEAD, turns=[mark(1019, ai=NOCODEX)])]})
ex("resolve.unavailable", "resolve", "DBを開けない", [th(DIR, "12")], error=("unavailable", "DBを開けません。時間を置いて、もう一度試してください", []))
ex("resolve.busy", "resolve", "控えを入れ替えている間", [th(DIR, "12")], error=("busy", "控えから戻している途中です", []))
ex("resolve.internal", "resolve", "内部の異常", [th(DIR, "12")], error=("internal", "結果を作れませんでした", []))
ex("resolve.unsupported", "resolve", "知らない種類の参照", ["acz:note/" + MSG], error=("unsupported", "acz:note は、この版では開けません", []))
ex("thread-read.ok", "thread read", "根拠にしたTurnの発言を読む。ツールの呼び出しと結果は含まない", [th(DIR, "12")],
   {"ref": th(DIR, "12"), "status": "ok", "title": "写真整理アプリの相談", "turns": [T12]})
ex("thread-read.from-thread", "thread read", "ほかのThreadからの依頼は、送り手のTurnとメッセージの参照を付ける", [th(LEAD, "4")],
   {"ref": th(LEAD, "4"), "status": "ok", "title": "撮った日で並べ替える", "turns": [T4]})
ex("thread-read.masked", "thread read", "秘密らしい文字列は伏せ、その数を masked に示す。人が読むときも同じ", [th(LEAD, "7")],
   {"ref": th(LEAD, "7"), "status": "ok", "title": "撮った日で並べ替える", "turns": [T7]}, env="human")
ex("thread-read.withheld-turn", "thread read", "範囲の一部だけが送れない。そのTurnは番号だけを返す。送れないものを渡したTurnから後は、すべて送れない", [th(LEAD, "10-12")],
   {"ref": th(LEAD, "10-12"), "status": "ok", "title": None, "hidden": ["title"], "turns": [T10, {"no": 11, "status": "withheld"}, {"no": 12, "status": "withheld"}]}, env="ai:codex", more=(0, 2, None),
   warnings=[NO_TITLE])
ex("thread-read.paged", "thread read", "箇所を省くと、初めから順に返す。limited は、上限で省いたTurnの数。続きは next を --after に渡す", [th(DIR), "--limit", "1"],
   {"ref": th(DIR), "status": "ok", "title": "写真整理アプリの相談", "turns": [T1]}, more=(17, 0, "2"))
ex("thread-read.index", "thread read", "索引のために読む。値を必ず付ける", [th(LEAD, "11")],
   {"ref": th(LEAD, "11"), "status": "ok", "title": "撮った日で並べ替える", "turns": [
       turn(11, [say(1, 9, 57, agent("claude", A_LEAD), "撮影日のない写真の扱いが確かめられていないので、差し戻しました。")], NOCODEX, s=at(9, 57), e=at(9, 58))]}, env="index")
ex("thread-read.index-title-hidden", "thread read", "索引のために読む。題の値が、一緒に返すTurnの値より厳しい。Turnの値で題を覚えると、送れない相手に渡るので、伏せる", [th(LEAD, "4")],
   {"ref": th(LEAD, "4"), "status": "ok", "title": None, "hidden": ["title"], "turns": [T4]}, env="index", warnings=[NO_TITLE])
ex("thread-read.sender-hidden", "thread read", "送り手のTurnの値が、届いたTurnの値より厳しい。送り手のTurnの参照を伏せ、そのTurnの直下の hidden に示す", [th(WORK, "13")],
   {"ref": th(WORK, "13"), "status": "ok", "title": "撮影日を読み取る", "turns": [T13]}, env="index")
ex("thread-read.undone", "thread read", "巻き戻しで取り消したTurn。読めるが、取り消し済みと示す", [th(DIR, "9")],
   {"ref": th(DIR, "9"), "status": "undone", "title": "写真整理アプリの相談", "turns": [
       turn(9, [say(1, 9, 44, person, "古い順にしてください。")], status="undone", state="interrupted", s=at(9, 44), e=at(9, 45))]})
ex("thread-read.lost", "thread read", "削除した会話。中身は返さない", [th(GONE, "3")], {"ref": th(GONE, "3"), "status": "lost", "title": None, "turns": []})
ex("thread-read.lost-turn", "thread read", "範囲の中に、控えから戻して失われたTurnがある。そのTurnは番号だけを返す", [th(DIR, "12-13")],
   {"ref": th(DIR, "12-13"), "status": "ok", "title": "写真整理アプリの相談", "turns": [T12, {"no": 13, "status": "lost"}]})
ex("thread-read.reader-changed", "thread read", "codex の担当が、引数で claude を名乗った", [th(LEAD, "11"), "--for", "ai:claude"], env="ai:codex", rule="ACZ-28",
   error=("not_permitted", "読む相手は ai:codex として渡されている。引数では、ほかの相手に替えられない", []))
ex("thread-read.withheld", "thread read", "全部が送れない", [th(LEAD, "11")], error=("withheld", "この会話は、codexに送れません", []), env="ai:codex")
ex("thread-read.not-found", "thread read", "存在しない", [th(PLAIN[:-1] + "Z", "1")], error=("not_found", "見つかりません", []))
ex("thread-read.bad-range", "thread read", "範囲の書き方が違う", ["acz:thread/" + DIR + "#turn=9-3"], error=("invalid_input", "範囲の終わりが、始まりより前です", []))
ex("changes.start", "changes", "今の位置だけを知る。全体を読む前に呼ぶ", [], {"position": GEN + ":57", "items": []}, env="index")
ex("changes.ok", "changes", "公開範囲、消した、削除だけを返す。first_turn は、値が変わった最初のTurn。WMHにつないでいないとき、元の資料が厳しくなって自動で変わったものは、actor が null になる",
   ["--after", GEN + ":54"],
   {"position": GEN + ":57", "items": [
       {"ref": th(LEAD), "type": "visibility", "first_turn": 11, "source": None, "actor": None, "op": "01QAP6CF80Z3W7K2N5T9B4H1RM", "at": at(9, 59)},
       {"ref": th(PLAIN), "type": "visibility", "first_turn": 1, "source": None, "actor": USER, "op": "01QAP7QH50X8D2J6C0V4P9S3EG", "at": at(10, 22)},
       {"ref": th(GONE), "type": "lost", "first_turn": None, "source": None, "actor": USER, "op": "01QAP85E30F1Y5M9R7A3W6Q2KT", "at": at(10, 29)}]}, env="index")
ex("changes.automation", "changes", "WMHにつないでいるとき。元の資料が厳しくなって自動で変わったものの actor は、ACZの自動処理の担当", ["--after", GEN + ":54", "--limit", "1"],
   {"position": GEN + ":55", "items": [
       {"ref": th(LEAD), "type": "visibility", "first_turn": 11, "source": None, "actor": "wmh:actor/01QAP3BV6033TKGKARQJRVQ85W", "op": "01QAP6CF80Z3W7K2N5T9B4H1RM", "at": at(9, 59)}]}, env="index", more=(2, 0, GEN + ":55"))
ex("changes.limited", "changes", "上限で切れたとき。position は、返した所まで。limited が0になるまで、next を --after に渡して続ける", ["--after", GEN + ":54", "--limit", "1"],
   {"position": GEN + ":55", "items": [
       {"ref": th(LEAD), "type": "visibility", "first_turn": 11, "source": None, "actor": None, "op": "01QAP6CF80Z3W7K2N5T9B4H1RM", "at": at(9, 59)}]}, env="index", more=(2, 0, GEN + ":55"))
ex("changes.wait-timeout", "changes", "待っても変化がなかった", ["--after", GEN + ":57", "--wait", "30"], {"position": GEN + ":57", "items": []}, env="index")
ex("changes.resync", "changes", "控えから戻した後。全体を読み直す", ["--after", OLDGEN + ":41"],
   error=("resync", "渡された位置は、控えから戻す前のもの。全体を読み直してください", ["resolve", "changes"]), env="index")

FOUND = [{"ref": th(LEAD, "7"), "field": "utterance", "count": 1}, {"ref": th(LEAD, "7"), "field": "tool_result", "count": 2},
         {"ref": th(WORK, "14"), "field": "message", "count": 1}]
STAYS = [{"kind": "provider_history", "place": "claude", "at": at(10, 29)}, {"kind": "workspace_file", "place": "写真整理アプリ: .env", "at": None}]
ex("redact.look", "redact", "消す前に、同じ文字列のある所と、消しても残る所を一覧で見る。文字列は標準入力で渡す", ["--match", "-", "--dry-run", "--as", USER, "--op", "01QAP8QZ00D4N7W2C9K5T8R1XB"],
   {"found": FOUND, "erased": False, "pending": False, "backups_erased": 0, "outside": STAYS}, env="human", opid="01QAP8QZ00D4N7W2C9K5T8R1XB")
ex("redact.ok", "redact", "消す。控えの中も消す。プロバイダ側と作業フォルダに残るものは、一覧で知らせる", ["--match", "-", "--reason", "鍵を貼り付けていた", "--as", USER, "--op", "01QAP8QZ00M6V3H9Q2E7J5S0YD"],
   {"found": FOUND, "erased": True, "pending": False, "backups_erased": 9, "outside": STAYS},
   env="human", opid="01QAP8QZ00M6V3H9Q2E7J5S0YD", warnings=[{"code": "revoke_secret", "message": "AIに送った分は消せない。鍵は、発行した側で無効にする"}])
ex("redact.outside-threads", "redact", "会話のほかの所にもある。設定のように参照のないものは、ref が null になる", ["--match", "-", "--dry-run", "--as", USER, "--op", "01QAP8QZ00T5C8Y1V4X7J2M9QE"],
   {"found": [{"ref": th(WORK, "14"), "field": "approval", "count": 1}, {"ref": None, "field": "setting", "count": 1}], "erased": False, "pending": False, "backups_erased": 0,
    "outside": [{"kind": "provider_history", "place": "claude", "at": at(10, 5)}]},
   env="human", opid="01QAP8QZ00T5C8Y1V4X7J2M9QE")
ex("redact.count-needed", "redact", "短い文字列を、件数を確かめずに消そうとした。何も消さない", ["--match", "-", "--reason", "暗証の番号を書いていた", "--as", USER, "--op", "01QAP8QZ00K2S6X9D3G7N1W5TA"],
   error=("blocked", "短い文字列なので、消す前に件数を確かめる。今は4件に当たる。--dry-run で見て、--count で渡す", ["redact --dry-run"]), env="human", opid="01QAP8QZ00K2S6X9D3G7N1W5TA", rule="ACZ-9")
ex("redact.op-mismatch", "redact", "消した後に、同じ文字列がまた書かれた。同じ操作IDで送り直しても、消さない", ["--match", "-", "--reason", "鍵を貼り付けていた", "--as", USER, "--op", "01QAP8QZ00M6V3H9Q2E7J5S0YD"],
   error=("op_mismatch", "この操作IDの消去は終わっている。同じ文字列が、その後にまた書かれている。消すなら、新しい操作IDで行う", []), env="human", opid="01QAP8QZ00M6V3H9Q2E7J5S0YD", rule="ACZ-9")
ex("redact.agent", "redact", "エージェントは消せない", ["--match", "-", "--op", "01QAP8QZ00F8B1Z6R4P0G3K7WN"], error=("needs_person", "消せるのは、利用者だけです。画面か、自分の端末から行ってください", []), opid="01QAP8QZ00F8B1Z6R4P0G3K7WN")
ex("changes.redacted", "changes", "人が文章を消した。写しを持つ側は、first_turn 以降のTurnから写したものを見直す", ["--after", GEN + ":57"],
   {"position": GEN + ":58", "items": [
       {"ref": th(LEAD), "type": "redacted", "first_turn": 7, "source": None, "actor": USER, "op": "01QAP8QZ00M6V3H9Q2E7J5S0YD", "at": at(10, 41)}]}, env="index")

def dump(name, value):
    with open(os.path.join(HERE, name), "w", encoding="utf-8", newline="\n") as fh:
        json.dump(value, fh, ensure_ascii=False, indent=1); fh.write("\n")
dump("acz.schema.json", {"$schema": "https://json-schema.org/draft/2020-12/schema", "$id": "acz.schema.json",
                         "title": "ACZの公開操作の入出力（約束0.9）", "anyOf": [R("ok"), R("error")], "$defs": DEFS})
dump("ops.json", {"contract": "0.9", "exit_codes": EXITS, "ops": [
    {"op": o, "type": "change" if o == "redact" else "read", "args": a, "input": None, "data": d, "expect": False} for o, a, d in OPS]})
os.makedirs(os.path.join(HERE, "examples"), exist_ok=True)
for e in EXAMPLES: dump(os.path.join("examples", e["name"] + ".json"), e)
print("例", len(EXAMPLES))
