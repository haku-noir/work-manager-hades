"""例の元になる、架空の一つの案件。どの例も、この状態から始める。"""
import datetime
import hashlib

B32 = "0123456789ABCDEFGHJKMNPQRSTVWXYZ"
T0 = datetime.datetime(2030, 4, 1, 9, 0, tzinfo=datetime.timezone.utc)


def at(minute):
    return (T0 + datetime.timedelta(minutes=minute)).strftime("%Y-%m-%dT%H:%M:%S.") + "000Z"


def ulid(name, minute=0):
    ms = int((T0 + datetime.timedelta(minutes=minute)).timestamp() * 1000)
    rnd = int.from_bytes(hashlib.sha256(name.encode("utf-8")).digest()[:10], "big")
    value = (ms << 80) | rnd
    return "".join(B32[(value >> (5 * i)) & 31] for i in range(25, -1, -1))


ALLOW = {"all": "allow", "except": {}}
NO_CODEX = {"all": "allow", "except": {"codex": "deny"}}
W = {}          # 短い名前 -> 中身
SPACE, CONTRACT = "main", "0.9"
REPO = "9f1c2d3e4b5a69788796a5b4c3d2e1f00f1e2d3c"
C1, C2, C3 = "1111aaaa2222bbbb3333cccc4444dddd5555eeee", "2222bbbb3333cccc4444dddd5555eeee6666ffff", "3333cccc4444dddd5555eeee6666ffff7777aaaa"


def add(key, kind, minute, title, state, version, rev, updated, summary=None, ai=ALLOW, external="none", **more):
    W[key] = dict(kind=kind, id=ulid(key, minute), title=title, state=state, version=version, rev=rev,
                  updated=at(updated), created=at(minute), summary=summary, ai=ai, external=external, **more)


def ref(key, version=None):
    o = W[key]
    return "wmh:%s/%s%s" % (o["kind"], o["id"], "@%d" % version if version else "")


def turn(name, n):
    return "acz:thread/%s#turn=%d" % (ulid("thread-" + name), n)


# ---- Actor と Project ----
add("U", "actor", 0, "利用者", "active", None, 1, 0, actor_kind="person", admin=True, by=None)
add("D", "actor", 1, "ディレクター", "active", None, 1, 1, actor_kind="agent", admin=False, by="U")
add("L", "actor", 2, "リード", "active", None, 1, 2, actor_kind="agent", admin=False, by="U")
add("K", "actor", 3, "実装担当", "active", None, 1, 3, actor_kind="agent", admin=False, by="L")
add("X", "actor", 4, "索引作り", "active", None, 1, 4, actor_kind="automation", admin=False, by="U")
add("Y", "actor", 6, "ACZの自動処理", "active", None, 1, 6, actor_kind="automation", admin=False, by="U")
add("P", "project", 5, "写真整理アプリ", "active", None, 1, 5, "手元の写真を整理して探すアプリ")

# ---- Goal ----
add("G1", "goal", 10, "撮った日で写真を探せる", "active", 1, 5, 20, "撮った日を手がかりに、目当ての写真を見つけられる",
    owner="U", by="D", source=turn("D", 3), assignee="L", projects=["P"],
    outcome="利用者が、撮った日を手がかりに、目当ての写真を見つけられる", scope="一覧の画面と並べ替え", out="地図での検索",
    criteria=[("c1", "撮影日のない写真も、抜けずに一覧に出る", "unknown", [], None),
              ("c2", "試した3人の全員が、目当ての写真を1分以内に見つける", "unknown", [], None)])
add("G2", "goal", 11, "取り込みを待たずに写真を見られる", "active", 1, 9, 95, "取り込みの途中でも一覧を使える",
    owner="U", by="D", source=turn("D", 4), assignee="L", projects=["P"],
    outcome="取り込みが終わる前から、写真の一覧を使える", scope="取り込み中の一覧", out="取り込みそのものの高速化",
    criteria=[("c3", "1000枚の取り込み中も、一覧が5秒以内に開く", "met", [("R4", None)], "L")])
add("G3", "goal", 12, "家族と写真を分けて持てる", "candidate", None, 2, 30, None, owner="U", by="D", source=turn("D", 5),
    assignee="L", projects=["P"], outcome="家族ごとに、見える写真を分けられる", scope=None, out=None,
    criteria=[("c4", "二人の利用者に、それぞれの写真だけが出る", "unknown", [], None)])
add("G4", "goal", 13, "動画も並べる", "abandoned", 1, 4, 40, None, owner="U", by="D", source=None, assignee="L",
    projects=["P"], outcome="動画も同じ一覧に出る", scope=None, out=None,
    criteria=[("c5", "動画も撮った日で並ぶ", "unknown", [], None)])
add("G5", "goal", 14, "印刷する写真を選べる", "achieved", 1, 5, 29, "選んだ写真を、印刷する一覧に入れられる", owner="U", by="U", source=None, assignee="L",
    projects=["P"], outcome="選んだ写真が、印刷する一覧に残る", scope=None, out=None, achieved=29,
    criteria=[("c6", "選んだ写真が、開き直しても一覧に残る", "met", [("N5", 1)], "L")])
add("G6", "goal", 15, "アルバムを注文できる", "active", 1, 3, 26, "選んだ写真で、アルバムを注文する", owner="U", by="U", source=None, assignee="L",
    projects=["P"], outcome="選んだ写真から、アルバムの注文まで進める", scope=None, out=None,
    criteria=[("c7", "印刷する写真を選べるようになっている", "unknown", [], None)])
add("G7", "goal", 16, "写真を消す前に確かめられる", "active", 1, 3, 56, "消す写真を、消す前に見直せる", owner="U", by="U", source=None, assignee="L",
    projects=["P"], outcome="消す前に、消す写真の一覧を見直せる", scope=None, out=None,
    criteria=[("c8", "消す前に、消す写真の一覧が出る", "unmet", [], "U",
               dict(recorded="D", at=56, record="rec3", source=turn("D", 13), note="一覧の出ない画面が一つあった"))])
REQUIRES = {"c7": ["G5"]}

# ---- Task ----
TASK = dict(goals=[], projects=["P"], parent=None, children=[], depends=[], waits=[], runs=[], review=None, accept=None,
            inputs=[], into=None, scope=None, out=None, source=None, purpose=None, conditions=[])


def task(key, minute, title, state, version, rev, updated, summary, owner, by, assignee, ai=ALLOW, **more):
    add(key, "task", minute, title, state, version, rev, updated, summary, ai=ai,
        **dict(TASK, owner=owner, by=by, assignee=assignee, **more))


task("T1", 20, "撮った日で並べ替える", "in_progress", 2, 12, 60, "一覧を、撮った日の順に並べ替えられるようにする", "U", "D", "L",
     source=turn("D", 7), goals=["G1"], children=["T2", "T3", "T4"], purpose="目当ての写真を、撮った日から探せるようにする",
     scope="一覧の画面", out="写真の編集", conditions=[("k1", "新しい順と古い順を選べる"), ("k2", "撮影日のない写真も一覧に出る")])
task("T2", 25, "撮影日を読み取る", "in_review", 2, 17, 90, "写真に記録された撮影日を読み取る", "L", "L", "K",
     source=turn("L", 4), parent="T1", purpose="並べ替えに使う日付を得る", scope="写真ファイルの読み取り", out="日付の書き換え",
     conditions=[("k3", "撮影日のある写真は、その日付を読み取る"), ("k4", "撮影日のない写真は、日付なしとして残す")],
     inputs=[("N1", 2)], into="写真整理アプリ main", runs=["E1", "E2"], review="R2")
task("T3", 26, "一覧に並べ替えを付ける", "in_progress", 1, 6, 70, "一覧の画面に、並べ替えの選択を付ける", "L", "L", "K",
     source=turn("L", 4), parent="T1", purpose="利用者が順を選べるようにする", scope="一覧の画面", out=None,
     conditions=[("k5", "選んだ順が、開き直しても残る")], depends=[("T2", "integrated", False)],
     waits=[("w1", "question", "Q1", None, True, False)])
task("T4", 27, "試した結果をまとめる", "draft", None, 2, 28, None, "L", "L", None, source=turn("L", 5), parent="T1",
     purpose="達成の判断に使う")
task("T5", 30, "取り込みの速さを測る", "in_progress", 1, 6, 80, "1000枚の写真で、取り込みにかかる時間を測る", "U", "D", "K",
     source=turn("D", 8), goals=["G2"], purpose="待ち時間の目標を決める材料にする", scope="1000枚の写真", out="速くする作業",
     conditions=[("k6", "3回測った時間と、測った条件を報告する")], runs=["E0", "E3"])
task("T6", 31, "取り込み中の表示を付ける", "done", 1, 11, 75, "取り込みの途中でも一覧を開けるようにする", "L", "L", "K",
     source=turn("L", 6), goals=["G2"], purpose="取り込みを待たずに見られるようにする", scope="一覧の画面", out=None,
     conditions=[("k7", "取り込みの途中でも、読み終わった写真が出る")], into="写真整理アプリ main", runs=["E4"], accept="R4")
task("T7", 32, "使い方の文書を直す", "in_review", 1, 7, 85, "並べ替えの説明を足す", "L", "L", "L", source=turn("L", 7),
     goals=["G1"], purpose="利用者が並べ替えに気付けるようにする", scope="使い方の文書", out=None,
     conditions=[("k8", "並べ替えの手順が書かれている")], runs=["E5"], review="R5")
task("T8", 33, "公開前の確かめ", "in_review", 1, 9, 88, "公開してよい状態かを確かめる", "U", "D", "L", source=turn("D", 8),
     children=["T9"], purpose="公開の判断に使う", scope="公開する版", out="公開の作業",
     conditions=[("k9", "確かめた項目と結果の一覧がある")], runs=["E6"], review="R6")
task("T9", 34, "画面の文言を確かめる", "ready", 1, 3, 50, "画面の文言の誤りを探す", "L", "L", None, source=turn("L", 8),
     parent="T8", purpose="誤字を公開前に直す", scope="すべての画面", out=None, conditions=[("k10", "見つけた誤りの一覧がある")])
task("T10", 35, "地図で探す", "cancelled", 1, 5, 45, "地図から写真を探す", "U", "D", None, source=turn("D", 9),
     purpose="場所から写真を探せるようにする", conditions=[("k11", "地図に写真の数が出る")])
task("T11", 36, "写真の向きをそろえる", "draft", None, 1, 36, "横向きの写真を正しい向きで出す", "L", "L", "K",
     source=turn("L", 9), purpose="見やすくする", conditions=[("k12", "横向きに撮った写真が正しい向きで出る")])
task("T12", 37, "預かった写真で試す", "ready", 1, 2, 38, "預かった写真で並べ替えを試す", "U", "D", None, ai=NO_CODEX,
     source=turn("D", 10), purpose="実際の写真で確かめる", conditions=[("k13", "気付いた点の一覧がある")], inputs=[("N3", 1)])
task("T13", 38, "同じ写真をまとめる", "in_review", 2, 10, 92, "重なった写真を一つにまとめて出す", "U", "D", "K",
     source=turn("D", 11), goals=["G1"], purpose="一覧を見やすくする",
     conditions=[("k14", "同じ写真は一つだけ出る"), ("k15", "まとめた写真を元に戻せる")], runs=["E7"], review="R7")
# 作業は codex に送れないまま、報告だけを、後から利用者が緩めた
task("T14", 39, "預かった写真の枚数を数える", "done", 1, 6, 57, "預かった写真の枚数を、月ごとに数える", "U", "D", "L", ai=NO_CODEX,
     source=turn("D", 12), purpose="試す量を決める", conditions=[("k16", "月ごとの枚数がある")], runs=["E8"], accept="R8")

# ---- 実行と報告 ----
def run(key, minute, tkey, tver, who, state, end, report):
    add(key, "run", minute, "%s（%s）" % (W[tkey]["title"], {"E0": "1回目", "E3": "2回目", "E2": "2回目"}.get(key, "1回目")),
        state, None, 2 if end else 1, end or minute, task=tkey, tver=tver, executor=who, end=end, report=report,
        source=turn("K" if who == "K" else "L", minute // 5))


def report(key, minute, rkey, state, summary, body, artifacts=(), checked=None, unchecked=None, returned=None, judged=None, checks=(), loosened=None):
    r = W[rkey]                              # judged は、差し戻しか受入の分。loosened は、公開範囲を緩めた分。報告も変わる
    judged = returned["at"] if returned else judged
    add(key, "report", minute, W[rkey]["title"], state, None, 1 + bool(judged) + bool(loosened), loosened or judged or minute, summary, run=rkey, body=body,
        artifacts=list(artifacts), checked=checked, unchecked=unchecked, checks=list(checks), returned=returned, by=r["executor"], owner=W[r["task"]]["owner"],
        source=turn(r["executor"], minute // 5))


run("E0", 40, "T5", 1, "K", "interrupted", 44, "R0")
report("R0", 44, "E0", "recorded", "写真が100枚しかなく、測れなかった", "用意した写真は100枚で、条件の1000枚に足りない。測る前に中断した。",
       unchecked="取り込みにかかる時間")
run("E1", 45, "T2", 1, "K", "succeeded", 55, "R1")
report("R1", 55, "E1", "returned", "撮影日のある写真の日付を読み取れる", "撮影日のある写真で、日付を読み取れることを確かめた。",
       [("A1", 1)], checked="撮影日のある写真20枚", unchecked="撮影日のない写真",
       returned=dict(by="L", at=58, op="h3", source=turn("L", 11), reason="撮影日のない写真の扱いが確かめられていない"))
run("E2", 65, "T2", 2, "K", "succeeded", 90, "R2")
report("R2", 90, "E2", "pending", "撮影日のない写真も、日付なしとして残る", "撮影日のある写真20枚と、ない写真5枚で確かめた。",
       [("A1", 2)], checked="撮影日のある写真20枚、ない写真5枚", unchecked="壊れた写真ファイル",
       checks=[("k3", "met", "20枚の日付が、写真に記録されたものと同じだった"), ("k4", "met", None)])
run("E3", 80, "T5", 1, "K", "running", None, None)
run("E4", 50, "T6", 1, "K", "succeeded", 70, "R4")
report("R4", 70, "E4", "accepted", "取り込みの途中でも、一覧が2秒で開く", "1000枚の取り込み中に一覧を3回開き、どれも2秒以内だった。",
       [("A2", 1)], checked="1000枚で3回", judged=75)
run("E5", 78, "T7", 1, "L", "succeeded", 85, "R5")
report("R5", 85, "E5", "pending", "並べ替えの手順を足した", "使い方の文書に、並べ替えの手順を足した。", checked="手順どおりに操作できること")
run("E6", 82, "T8", 1, "L", "succeeded", 88, "R6")
report("R6", 88, "E6", "pending", "12項目のうち11項目を確かめた", "画面の文言のほかは、確かめ終わった。", unchecked="画面の文言")
run("E7", 72, "T13", 1, "K", "succeeded", 86, "R7")
report("R7", 86, "E7", "pending", "同じ写真は一つだけ出る", "同じ写真を2枚ずつ入れ、一つだけ出ることを確かめた。", checked="同じ写真10組")
run("E8", 46, "T14", 1, "L", "succeeded", 52, "R8")
report("R8", 52, "E8", "accepted", "どの月も、試すのに足りる枚数がある", "12か月分を数え、いちばん少ない月でも40枚あった。", judged=57, loosened=60)

# ---- 問い ----
def question(key, minute, title, state, version, rev, updated, kind, asker, to, text, **more):
    add(key, "question", minute, title, state, version, rev, updated, more.pop("summary", None),
        **dict(dict(qkind=kind, owner=asker, by=asker, to=to, text=text, options=[], recommended=None, reason=None,
                    targets=[], links=[], answers=[], person_only=False, conclusion=None, reflected=[], group=None,
                    source=turn(asker if asker != "K" else "K", minute // 5)), **more))


question("Q1", 66, "撮影日のない写真を、どこに並べるか", "open", 1, 1, 66, "decide", "K", "U",
         "撮影日のない写真を、一覧のどこに出すかを決めてください。",
         options=["いちばん上", "いちばん下", "別の欄にまとめる"], recommended=2, reason="探している写真の邪魔になりにくいため",
         targets=[("N1", 2)], links=["T3"], summary="並べ替えの作業が、この答えを待っている")
question("Q2", 62, "撮影日のない写真は、どのくらいあるか", "open", 1, 2, 64, "fact", "L", "K", "手元の写真で、撮影日のないものの割合を知りたい。",
         links=["T1"], answers=[("answer", "1000枚のうち34枚だった。", "K", 1, 64)])
question("Q3", 47, "並べ替えの初めの順を、新しい順にするか", "resolved", 1, 3, 54, "decide", "L", "U", "一覧を開いたときの初めの順を決めてください。",
         options=["新しい順", "古い順"], recommended=1, reason="最近の写真を探すことが多いため", links=["T1"],
         conclusion=dict(choice=1, text="新しい順にする。", decided="U", recorded="D", source=turn("D", 12), at=53, record="rec1"),
         reflected=["git:%s@%s:docs/list.md" % (REPO, C1)])
question("Q4", 81, "測り終わった写真の写しを消してよいか", "open", 1, 1, 81, "decide", "K", "U", "元に戻せない操作のため、本人の答えが要ります。",
         options=["消してよい", "残す"], recommended=2, reason="もう一度測ることがあるため", links=["T5"], person_only=True)
question("Q5", 59, "読み取り方の案を採ってよいか", "open", 1, 1, 59, "decide", "L", "U", "読み取り方の検討の結論を採ってよいかを決めてください。",
         options=["採る", "採らない"], recommended=1, reason="読み取れない写真が最も少ないため", targets=[("N1", 1)], links=["T2"])

# 一つの組にして尋ねた問い。先の問いには、リードが、codex に送れない会話の中で答えたので、答えの本文は codex に送れない
GROUP = ("group1", "一覧の操作")
question("Q7", 67, "並べ替えの選択を、どこに置くか", "resolved", 1, 2, 68, "decide", "K", "U", "並べ替えの選択を置く場所を決めてください。",
         options=["右上", "左上"], recommended=1, reason="ほかの画面とそろうため", links=["T3"], group=GROUP,
         conclusion=dict(choice=1, text="試した人の画面に合わせて、右上に置く。", decided="L", recorded="L", source=turn("L", 13), at=68, record=None,
                         ai=NO_CODEX, on_behalf_of="U"))
question("Q9", 67, "選んだ順の名前を、見出しに出すか", "withdrawn", 1, 2, 69, "decide", "K", "U", "選んでいる順の名前を、見出しに出すかを決めてください。",
         options=["出す", "出さない"], recommended=2, reason="見出しが長くなるため", links=["T3"], group=GROUP,
         withdrawn=dict(at=69, reason="見出しの案がまとまってから尋ねる"))
# 質問返しを受けて直した問い。答えは、どの版に届いたかを持つ。質問返しは代理の記録
question("Q8", 49, "取り込む形式はいくつあるか", "resolved", 2, 5, 53, "fact", "L", None, "取り込みの対象になる、写真の形式の数を知りたい。動画は数えない。",
         texts={1: "取り込みの対象になる形式の数を知りたい。"}, edited=51, links=["T6"],
         answers=[("counter", "動画も数えますか。", "U", 1, 50, dict(recorded="D", record="rec2", source=turn("D", 11))),
                  ("answer", "3種類だった。", "K", 2, 52, dict(evidence=["git:%s@%s:docs/formats.md" % (REPO, C1)]))],
         conclusion=dict(choice=None, text="3種類とする。", decided="L", recorded="L", source=turn("L", 10), at=53, record=None))

# ---- 文書と成果物 ----
def doc(key, minute, title, state, version, rev, updated, summary, body, by, ai=ALLOW, replaced_by=None):
    add(key, "doc", minute, title, state, version, rev, updated, summary, ai=ai, body=body, by=by, owner=by, projects=["P"],
        replaced_by=replaced_by, source=turn("L", minute // 5))


doc("N1", 42, "撮影日の読み取り方の検討", "current", 2, 3, 61, "写真の中の記録を先に見て、なければ日付なしとする",
    "# 撮影日の読み取り方の検討\n\n写真の中の記録を先に見る。なければ、日付なしとする。ファイルの更新日は使わない。\n", "L")
doc("N2", 41, "撮影日の読み取り方の初めの案", "replaced", 1, 2, 42, "ファイルの更新日を使う案", "# 初めの案\n\nファイルの更新日を撮影日とみなす。\n", "L",
    replaced_by="N1")
doc("N3", 37, "預かった写真の一覧", "current", 1, 1, 37, "試すために預かった写真の一覧", "# 預かった写真\n\n架空の一覧。\n", "U", ai=NO_CODEX)
# 報告と一緒に登録した成果物には、要点を付けられない
add("A1", "artifact", 55, "撮影日の読み取り", "available", 2, 2, 90, None, akind="code", owner="L", by="K",
    source=turn("K", 11), places={1: "git:%s@%s" % (REPO, C1), 2: "git:%s@%s" % (REPO, C2)}, made={1: "E1", 2: "E2"}, integrated=[])
add("A2", "artifact", 70, "取り込み中の表示", "available", 1, 2, 76, None, akind="code", owner="L", by="K",
    source=turn("K", 14), places={1: "git:%s@%s" % (REPO, C1)}, made={1: "E4"},
    integrated=[(1, "写真整理アプリ main", "git:%s@%s" % (REPO, C3), 76)])

# 動画の試写と、その箇所に結んだ文書
add("A3", "artifact", 21, "試写の映像", "available", 2, 3, 24, "並べ替えの説明の動画", akind="video", owner="L", by="L", source=turn("L", 5),
    places={1: "file:preview/0401-1.mp4", 2: "file:preview/0401-2.mp4"}, made={1: None, 2: None}, integrated=[])
# 映像に結んだので、更新番号は、作ったときより1多い
doc("N4", 22, "1回目の試写で気付いた点", "current", 1, 2, 22, "第1版の映像について", "# 1回目\n\n説明が長い。\n", "L")
doc("N5", 24, "2回目の試写で気付いた点", "current", 1, 2, 24, "第2版の映像について", "# 2回目\n\n並べ替えの場面が速すぎる。\n", "L")
question("Q6", 23, "試写の映像を、この長さで進めるか", "resolved", 1, 2, 25, "decide", "L", "U", "映像の長さをこのままにするかを決めてください。",
         options=["このまま", "短くする"], recommended=1, reason="説明に足りるため", targets=[("A3", 2)],
         conclusion=dict(choice=1, text="このまま進める。", decided="U", recorded="U", source=None, at=25, record=None))
USES = [("N5", "related", "A3", 2, "#t=500-520"), ("Q6", "target", "A3", 2, ""), ("N4", "related", "A3", 1, "#t=505-515")]
USES_N1 = [("T2", "input", "N1", 2, ""), ("Q1", "target", "N1", 2, ""), ("N6", "related", "N1", 2, "#line=3-5"), ("N2", "replaced_by", "N1", None, ""),
           ("Q5", "target", "N1", 1, "")]
# 控えから戻したことのある文書。第3版は失われ、次の版は第4版になった
doc("N6", 17, "並べ替えの手引き", "current", 4, 9, 19, "並べ替えの使い方", "# 並べ替えの手引き\n\n順は、一覧の右上で選ぶ。\n", "L")

# ---- 任せた権利 ----
GRANTS = [("g1", "T1", "plan", "U", "L", False, 21), ("g2", "G1", "plan", "U", "L", False, 14),
          ("g3", "G2", "plan", "U", "L", False, 14), ("g4", "G1", "answer", "U", "L", False, 15),
          ("g5", "T13", "accept", "U", "L", False, 39), ("g6", "T8", "accept", "U", "D", True, 40),
          ("g7", "T2", "plan", "L", "U", False, 26), ("g8", "T2", "manage", "L", "U", False, 26),
          ("g9", "G1", "plan", "U", "D", False, 14), ("g10", "G2", "plan", "U", "D", False, 14), ("g11", "T8", "plan", "U", "L", False, 33)]
