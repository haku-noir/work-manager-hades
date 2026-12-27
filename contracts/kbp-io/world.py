"""例の元になる、架空の一つの案件。WMHの例（wmh-io/world.py）と同じ「写真整理アプリ」の続きで、同じ参照を使う。
どの例も、この状態から一回だけ呼んだ結果を表す。"""
import datetime
import hashlib

B32 = "0123456789ABCDEFGHJKMNPQRSTVWXYZ"
T0 = datetime.datetime(2030, 4, 1, 9, 0, tzinfo=datetime.timezone.utc)
SPACE, CONTRACT, NOW = "main", "0.9", 100


def at(minute):
    return (T0 + datetime.timedelta(minutes=minute)).strftime("%Y-%m-%dT%H:%M:%S.") + "000Z"


def ulid(name, minute=0):
    ms = int((T0 + datetime.timedelta(minutes=minute)).timestamp() * 1000)
    rnd = int.from_bytes(hashlib.sha256(name.encode("utf-8")).digest()[:10], "big")
    value = (ms << 80) | rnd
    return "".join(B32[(value >> (5 * i)) & 31] for i in range(25, -1, -1))


ALLOW = {"all": "allow", "except": {}}
DENY = {"all": "deny", "except": {}}
NO_CODEX = {"all": "allow", "except": {"codex": "deny"}}

# ---- WMHとACZの参照（wmh-io/world.py と同じ値になる） ----
WMH = {"U": ("actor", 0), "D": ("actor", 1), "L": ("actor", 2), "K": ("actor", 3), "X": ("actor", 4),
       "R0": ("report", 44), "R1": ("report", 55), "R2": ("report", 90), "R4": ("report", 70),
       "N1": ("doc", 42), "N3": ("doc", 37), "Q2": ("question", 62), "T2": ("task", 25)}


# WMHとACZの記録の値。WMHの world.py と同じ。会話Lは、ACZの例ではTurnごとに値が違うので、ここに置かず、使えば止まるようにする
PEER_ALLOW, PEER_NO_CODEX = ("R0", "R1", "R2", "R4", "N1", "Q2", "T2"), ("N3",)


def wmh(key, version=None, place=""):
    kind, minute = WMH[key]
    return "wmh:%s/%s%s%s" % (kind, ulid(key, minute), "@%d" % version if version else "", place)


def thread(name, turns=None):
    return "acz:thread/%s%s" % (ulid("thread-" + name), "#turn=%s" % turns if turns else "")


PEER_VALUES = dict({wmh(k): ALLOW for k in PEER_ALLOW}, **{wmh(k): NO_CODEX for k in PEER_NO_CODEX}, **{thread("K"): ALLOW})
REPO = "9f1c2d3e4b5a69788796a5b4c3d2e1f00f1e2d3c"          # 写真整理アプリ
OLD = "7c6b5a49382716055f4e3d2c1b0a99887766554a"           # 凍結した、前のアプリ
# 取り込み元「写真整理アプリ」で、パスの型ごとに人が決めた公開範囲の初期値。試し用の文書だけ、codex に送れない
PATH_VALUES = [("docs/design/**", ALLOW), ("docs/trial/**", NO_CODEX), ("README.md", ALLOW)]
COMMIT_MINUTE = 76                      # C3 のコミットの日時。取り込み元の文書の日時になる
C1, C3 = "1111aaaa2222bbbb3333cccc4444dddd5555eeee", "3333cccc4444dddd5555eeee6666ffff7777aaaa"
C8, C9 = "8888aaaa9999bbbb0000cccc1111dddd2222eeee", "9999bbbb0000cccc1111dddd2222eeee3333ffff"

# ---- 作業の種類と、対象の語 ----
WORKS = [("research", "調査", "分からないことを調べ、事実と出典をそろえる。候補の比較も含む", "字幕を読み取る道具を比べる", ["調査", "調べ", "比べ"]),
         ("design", "設計", "作る前に、形、分担、守る決まりを決める", "画面の構成と保存の形を決める", ["設計", "仕様"]),
         ("build", "実装", "新しい機能や道具を作る、今あるものに足す", "検索の画面を足す", ["実装", "作る", "足す", "付ける"]),
         ("fix", "修正", "期待と違う動きの原因を突き止めて直す", "書き出すと字幕が遅れるのを直す", ["修正", "直す", "不具合"]),
         ("improve", "改良", "できることを変えずに、速く、軽く、分かりやすくする", "起動を速くする。使わない機能を除く", ["速く", "整理"]),
         ("test", "試験", "決めたとおりに動くかを確かめる", "配る前に一通り動かす", ["試験", "確かめ"]),
         ("measure", "計測", "速さ、量、精度、良し悪しを数で表す", "二つの方式の精度を測る", ["計測", "測る"]),
         ("review", "レビュー", "ほかの人やAIが作ったものを、基準と照らして確かめる", "設計書を点検する", ["レビュー", "点検"]),
         ("migrate", "移行", "データや仕組みを、新しい場所や形に移す", "記録を新しい製品へ移す", ["移行", "移す"]),
         ("configure", "設定", "道具を入れる、設定や権限を変える、環境を整える", "新しいPCで開発できるようにする", ["設定", "導入"]),
         ("release", "公開", "版を決めて配る、使える場所に出す、外へ見せる", "新しい版を配る。動画を公開する", ["公開", "配る"]),
         ("operate", "運用", "動いているものを見守り、止まったら戻す。控えと復元も含む", "止まったサーバーを戻す", ["運用", "復旧"]),
         ("write", "執筆", "説明書、報告、論文、記事などの文章を書く、直す", "使い方の説明を書く", ["文書", "説明"]),
         ("produce", "制作", "動画、画像、音声、台本、ゲームの素材などを作る", "動画の台本を作る", ["制作", "台本"])]
WORK_WORDS = {code: words for code, _, _, _, words in WORKS}
TOPICS = {"撮影日": ["撮影日", "撮った日", "exif"], "並べ替え": ["並べ替え", "並び順"], "写真ファイル": ["写真ファイル", "元の写真", "jpeg"],
          "預かった写真": ["預かった写真"], "取り込み": ["取り込み"]}

# ---- 知識 ----
K = {}


def know(key, minute, title, version, rev, updated, summary, state="current", kind="method", impact="normal", support="confirmed",
         works=(), topics=(), cues=(), env="", applies="", not_when="", exceptions=(), scope="", body="", ai=ALLOW, evidence=(),
         basis=(), marks=(), replaced_by=None, by="K", relations=()):
    K[key] = dict(key=key, id=ulid("kbp-" + key, minute), minute=minute, title=title, version=version, rev=rev, updated=at(updated),
                  created=at(minute), summary=summary, state=state, kind=kind, impact=impact, support=support, works=list(works),
                  topics=list(topics), cues=list(cues), env_note=env, applies_when=applies, not_when=not_when,
                  exceptions=list(exceptions), checked_scope=scope, body=body, ai=ai, external="none", evidence=list(evidence),
                  basis=list(basis), marks=list(marks), replaced_by=replaced_by, by=by, relations=list(relations))


def kref(key, version=None, place=""):
    return "kbp:knowledge/%s@%d%s" % (K[key]["id"], version or K[key]["version"], place)


# 根拠：(短い名前, 参照, 役割, 照合の深さ, 抜粋, 今の版でも同じか, 公開範囲)
know("K1", 60, "撮影日は、写真の中の記録から読む", 2, 6, 92, "写真の中の記録を先に見る。なければ日付なしとし、ファイルの更新日は使わない",
     works=["build", "fix"], topics=["撮影日"], cues=["日付を読"], applies="写真の並べ替えや検索に、撮った日を使うとき",
     not_when="写真を取り込んだ日を使うとき", exceptions=["撮影日の記録がないとき：日付なしとして残す"],
     scope="撮影日のある写真20枚と、ない写真5枚で確かめた。壊れたファイルは確かめていない",
     body="## やり方\n\n写真の中の記録から、撮影日を読む。記録がなければ、日付なしとして残す。\n\n## 理由\n\n"
          "[Quote] 「ファイルの更新日は使わない」（" + wmh("N1", 2) + "）。写しを作ると更新日が変わり、撮った日と合わなくなるため。\n",
     evidence=[("v1", wmh("R2"), "origin", "checked", "撮影日のある写真20枚と、ない写真5枚で確かめた。", "same", ALLOW),
               ("v2", wmh("N1", 2), "origin", "checked", "写真の中の記録を先に見る。なければ、日付なしとする。", "same", ALLOW),
               ("v3", wmh("R1"), "case", "checked", "撮影日のある写真で、日付を読み取れることを確かめた。", "same", ALLOW),
               ("v4", wmh("N3", 1), "case", "summary", "預かった写真でも、同じ場所に記録があった。", "same", NO_CODEX)],
     basis=[wmh("R2"), wmh("N1", 2)])
know("K2", 64, "撮影日のない写真が、一定の割合で混ざる", 1, 2, 70, "手元の1000枚のうち34枚には、撮影日の記録がなかった", kind="finding",
     support="hypothesis", topics=["撮影日"], applies="撮った日を使う機能を考えるとき", scope="一人の手元の写真1000枚だけ",
     body="## 分かったこと\n\n手元の1000枚のうち34枚に、撮影日の記録がなかった。\n",
     evidence=[("v5", thread("K", 13), "origin", "checked", "1000枚のうち34枚だった。", "same", ALLOW)], basis=[thread("K", 13)])
know("K3", 50, "元の写真ファイルを書き換えない", 1, 3, 58, "直した結果は別に持つ。書き換えると、元の写真に戻せない", impact="high",
     works=["build", "fix", "migrate"], topics=["写真ファイル"], cues=["向きを直"], applies="写真の向きや日付を直す機能を作るとき",
     not_when="写しに書くとき", scope="向きと日付の書き換えで確かめた", body="## やり方\n\n直した結果は、別のファイルか、アプリの記録に持つ。\n",
     evidence=[("v6", "git:%s@%s:docs/design/DATES.md#sec=%s" % (REPO, C1, "%E5%85%83%E3%81%AE%E5%86%99%E7%9C%9F"), "origin", "checked",
                "元の写真ファイルには書き込まない。", "changed", ALLOW)], basis=["git:%s@%s:docs/design/DATES.md" % (REPO, C1)])
know("K4", 45, "撮影日は、ファイルの更新日から読む", 1, 2, 60, "更新日を撮った日とみなす", state="superseded", works=["build"], topics=["撮影日"],
     body="## やり方\n\nファイルの更新日を読む。\n", replaced_by="K1", scope="手元の写真10枚", applies="撮った日を使うとき", not_when="写しを使うとき")
know("K5", 66, "預かった写真は、別の場所で試す", 1, 2, 72, "預かった写真は、手元の一覧に混ぜずに試す", works=["test", "measure"],
     topics=["預かった写真", "撮影日"], applies="ほかの人の写真で試すとき", not_when="自分の写真で試すとき", scope="預かった写真の一覧で確かめた",
     body="## やり方\n\n試す場所を分け、終わったら写しを消す。\n", ai=NO_CODEX,
     evidence=[("v7", wmh("N3", 1), "origin", "checked", None, "same", NO_CODEX)], basis=[wmh("N3", 1)])
know("K6", 52, "公開する前に、位置の記録を消す", 1, 4, 95, "写真に残る位置の記録から、撮った場所が分かる", impact="high", works=["release"],
     topics=["写真ファイル"], applies="写真を外へ出すとき", not_when="手元だけで使うとき", scope="一つの形式の写真だけ", ai=DENY,
     body="## やり方\n\n外へ出す写しから、位置の記録を消す。\n", marks=["scope"], evidence=[], basis=[])

know("K7", 54, "取り込みは、1枚ずつ保存する", 3, 5, 89, "途中で止まっても、読み終わった写真が残る", works=["build", "improve"], topics=["取り込み"], applies="多くの写真を取り込むとき",
     not_when="数枚だけのとき", scope="1000枚で確かめた", body="## やり方\n\n1枚ごとに保存し、止まった所から続ける。\n", evidence=[("v10", wmh("R4"), "origin", "checked",
                "1000枚の取り込み中に一覧を3回開き、どれも2秒以内だった。", "same", ALLOW)], basis=[wmh("R4")])

know("K8", 80, "一覧の色分けは、三つまでにする", 1, 2, 86, "四つ以上では、見分けにくい", state="retired", works=["design"], cues=["色分け"], applies="一覧の色を決めるとき", not_when="色を使わないとき",
     support="hypothesis", scope="一人で確かめただけ", body="## やり方\n\n色分けは三つまでにする。\n", evidence=[("v12", thread("K", 9), "origin", "checked", "四色では、二つを取り違えた。", "same", ALLOW)],
     basis=[thread("K", 9)])

LOST = {("K7", 4)}                      # 控えから戻して失われた版。次の版は5になる
BACKUP = dict(id=ulid("kbp-backup-1", 30), minute=30, place="backups/kbp-20300401-0930.sqlite3", at=at(30), objects=12)      # 控え
GENERATION = ulid("kbp-generation-1")

# ---- 変更案 ----
P = {}


def prop(key, minute, action, target, state, rev, author, needed, why, title, summary, reason, changes, base=None, version=1,
         ai=ALLOW, evidence=(), basis=(), checks=(), decisions=(), new_ai=None, source=None):
    """source は発端。基になった会話のTurn"""
    P[key] = dict(source=source, key=key, id=ulid("kbp-" + key, minute), minute=minute, action=action, target=target, state=state, rev=rev,
                  author=author, needed=needed, why=why, title=title, summary=summary, reason=reason, changes=list(changes),
                  base=base, version=version, ai=ai, external="none", evidence=list(evidence), basis=list(basis),
                  checks=list(checks), decisions=list(decisions), updated=at(minute + rev), created=at(minute), new_ai=new_ai)


def judged(result, by, minute, reason=None, recorded=None, source=None, channel="cli", proxy=None, author=None, made=None, before=None, withdrawn=None):
    """判断の記録。by は判断した人、recorded は記録した人（代理のとき）。made は作った版、before はその前の版。
    withdrawn は、本人が取り消したときの（人、分、理由）。"""
    return dict(withdrawn=withdrawn, result=result, by=by, recorded=recorded or by, minute=minute, reason=reason, source=source, channel=channel, proxy=proxy,
                by_author=bool(recorded and recorded == author), record=ulid("rec-%s-%d" % (by, minute), minute), made=made, before=before)


def pref(key, version=None):
    return "kbp:proposal/%s@%d" % (P[key]["id"], version or P[key]["version"])


prop("P1", 93, "revise", "K1", "open", 1, "K", "other", None, "撮影日は、写真の中の記録から読む", "回転した写真の扱いを、例外に足す",
     "回転した写真で、日付の記録の場所が違うことがあったため", [("exceptions", ["撮影日の記録がないとき：日付なしとして残す"],
      ["撮影日の記録がないとき：日付なしとして残す", "回転した写真：回転する前の記録を読む"])], base=2,
     evidence=[("v8", thread("K", 17), "origin", "checked", "回転した3枚で、日付の場所が違った。", "same", ALLOW)],
     source=thread("K", 17), basis=[thread("K", 17), "K1"], checks=[("examples", True, "照合例12件がすべて通った"), ("base", True, "今の版に対する変更")])
prop("P2", 94, "retire", "K3", "open", 2, "L", "person", "high_impact", "元の写真ファイルを書き換えない", "写真ファイルの扱いを変えたので、廃止する",
     "書き込みを止める仕組みを入れたので、知識として持つ必要がなくなったため", [("state", "current", "retired")], base=1, version=2, basis=["K3"],
     checks=[("examples", True, "この知識の例のほかは、すべて通った"), ("base", True, "今の版に対する変更")])
prop("P3", 88, "new", None, "returned", 3, "K", "other", None, "並べ替えの順は、画面ごとに覚える", "選んだ順を、画面ごとに残す",
     "利用者が選び直す手間を減らすため", [("title", None, "並べ替えの順は、画面ごとに覚える")], source=thread("K", 14),
     decisions=[judged("returned", "L", 90, "一つの画面でしか確かめていない。ほかの画面でも成り立つかを示してください", source=thread("L", 18))],
     checks=[("examples", True, "照合例2件が通った")])
prop("P4", 95, "scope", "K6", "open", 1, "X", "person", "hidden_high_impact", "公開する前に、位置の記録を消す", "エージェントが伏せた知識を、元に戻すか",
     "リードが、送れない資料に基づくと考えて、すべてのAIに送らない設定にした", [("ai", ALLOW, DENY)], base=1, ai=DENY, new_ai=ALLOW, basis=["K6"])
# codex にだけ送れない知識を、緩める変更案。claude の担当は読めるが、代わりに採用することはできない
prop("P12", 73, "scope", "K5", "open", 1, "K", "person", "loosen", "預かった写真は、別の場所で試す", "codex にも送れるようにする",
     "預かった写真の名前を、知識から除いたため", [("ai", NO_CODEX, ALLOW)], base=1, ai=NO_CODEX, new_ai=ALLOW, basis=["K5"])
prop("P5", 96, "new", None, "open", 1, "U", "other", None, "試すときは、写真を1000枚そろえる", "少ない枚数では、速さが測れない", "100枚では測れなかったため",
     [("title", None, "試すときは、写真を1000枚そろえる")], evidence=[("v9", wmh("R0"), "origin", "checked", "条件の1000枚に足りない。", "same", ALLOW)],
     basis=[wmh("R0")], checks=[("examples", True, "照合例2件が通った")])
prop("P6", 70, "revise", "K1", "open", 1, "L", "other", None, "撮影日は、写真の中の記録から読む", "要点を短くする", "一覧で読みやすくするため",
     [("summary", "写真の中の記録を先に見る", "写真の中の記録を読む")], base=1, basis=["K1"], checks=[("base", False, "知識が第2版に進んでいる")])

# 送れない文書と、知識K1の両方を元にした変更案。codex には、あることも示さない
prop("P9", 97, "new", None, "open", 1, "K", "other", None, "預かった写真は、撮影日のあるものから試す", "先に日付のある写真で動きを確かめる", "日付のない写真では、並べ替えを確かめられないため",
     [("title", None, "預かった写真は、撮影日のあるものから試す")], source=thread("K", 17), ai=NO_CODEX, basis=["K1", wmh("N3", 1)],
     evidence=[("v11", wmh("N3", 1), "origin", "checked", None, "same", NO_CODEX)], checks=[("examples", True, "照合例2件が通った")])

# 利用者の返事を、エージェントが代わりに記録した採用。まだ本人が確かめていない
prop("P7", 90, "revise", "K1", "accepted", 2, "K", "other", None, "撮影日は、写真の中の記録から読む", "ファイルの更新日を使わない、と加える", "写しを作ると更新日が変わるため",
     [("summary", "写真の中の記録を先に見る", "写真の中の記録を先に見る。なければ日付なしとし、ファイルの更新日は使わない")], base=1, basis=["K1"], source=thread("K", 14),
     checks=[("examples", True, "照合例12件がすべて通った")],
     decisions=[judged("accepted", "U", 92, recorded="K", source=thread("K", 15), proxy="unreviewed", author="K", made=2, before=1)])
prop("P8", 82, "revise", "K7", "accepted", 2, "K", "other", None, "取り込みは、1枚ずつ保存する", "途中で止まったときの扱いを加える", "止まった所から続けられるようにするため",
     [("body", None, "止まった所から続ける。")], base=1, basis=["K7"], source=thread("K", 11), checks=[("examples", True, "照合例2件が通った")],
     decisions=[judged("accepted", "U", 84, recorded="L", source=thread("L", 16), proxy="unreviewed", author="K", made=2, before=1)])

# コミットの全体を根拠にした変更案。該当箇所がないので、抜粋は写さない。値は、取り込み元で最も厳しいもの
prop("P11", 98, "new", None, "open", 1, "K", "other", None, "撮影日の読み方を変えたら、並べ替えも確かめる", "読む順を変えると、並び順も変わる", "読む順を変えたコミットの後に、並び順が変わったため",
     [("title", None, "撮影日の読み方を変えたら、並べ替えも確かめる")], source=thread("K", 18), ai=NO_CODEX, basis=["git:%s@%s" % (REPO, C3)],
     evidence=[("v14", "git:%s@%s" % (REPO, C3), "case", "unchecked", None, "same", NO_CODEX)], checks=[("examples", True, "照合例2件が通った")])

# 代わりに記録された採用を、利用者が取り消したもの。作った知識K8は廃止になった
prop("P10", 78, "new", None, "returned", 3, "K", "other", None, "一覧の色分けは、三つまでにする", "四つ以上では、見分けにくい", "一覧で取り違えたため", [("title", None, "一覧の色分けは、三つまでにする")],
     source=thread("K", 9), basis=[thread("K", 9)], evidence=[("v13", thread("K", 9), "origin", "checked", "四色では、二つを取り違えた。", "same", ALLOW)], checks=[("examples", True, "照合例2件が通った")],
     decisions=[judged("accepted", "U", 80, recorded="K", source=thread("K", 10), proxy="rejected", author="K", made=1, withdrawn=("U", 86, "まだ決めていない。ほかの人にも見てもらう"))])

# ---- 投入 ----
E = {"E1": dict(id=ulid("kbp-E1", 91), minute=91, state="unhandled", title="回転した写真で、日付が読めないことがある", by="K", ai=ALLOW,
                body="回転した写真で、日付が読めないことがある。記録の場所が違うように見える。", refs=[thread("K", 17)], basis=[thread("K", 17)], source=thread("K", 17)),
     "E2": dict(id=ulid("kbp-E2", 40), minute=40, state="dropped", title="試した環境の控え", by="L", ai=ALLOW, body="試した環境の控え。接続の鍵は［消去］。", refs=[], basis=[],
                source=thread("L", 12))}


def eref(key):
    return "kbp:entry/%s" % E[key]["id"]


# ---- 台帳の資料と、索引の文書 ----
S = {"S1": dict(id=ulid("kbp-S1", 5), minute=5, kind="paper", title="写真に残る日付の記録のしかた", summary="形式ごとに、日付が残る場所をまとめた架空の論文",
                version=1, state="available", ai=ALLOW, place="<資料の場所>/dates.pdf", terms="引用だけ可", caution=None, own=False,
                toc=[("1 はじめに", "#page=1"), ("3 形式ごとの違い", "#page=4")], digest="a" * 64),
     "S2": dict(id=ulid("kbp-S2", 6), minute=6, kind="tool", title="datepeek", summary="写真の中の日付の記録を一覧にする", version=2, state="available",
                ai=ALLOW, place="datepeek <写真>", terms="MIT", caution="日本語のフォルダ名では、引用符で囲む", own=False, toc=[], digest=None,
                version_check="datepeek --version"),
     "S3": dict(id=ulid("kbp-S3", 7), minute=7, kind="skill", title="photo-check", summary="写真の扱いを変える前に、確かめる手順", version=1,
                state="available", ai=ALLOW, place="<home>/skills/photo-check", terms=None, caution=None, own=True, toc=[], digest=None),
     "S4": dict(id=ulid("kbp-S4", 8), minute=8, kind="archive", title="日付の読み取りの相談", summary="前のアプリで、古い順に並びません。", version=1,
                state="available", ai=ALLOW, place="archive/ad-thread/0a1b2c.md", terms=None, caution=None, own=True, toc=[], digest="b" * 64,
                old="ad:thread/0a1b2c3d4e5f")}
# 写しの節：（行の範囲, 発言）。一つの節は、一つの入力とそれへの応答。記録ごとに、印、本文、空行の3行。初めの5行は囲み
S["S4"]["sections"] = [("line=6-11", "［利用者］前のアプリで、古い順に並びません。\n［担当］並べる元を調べます。\n"),
                       ("line=12-17", "［利用者］日付は、ファイルの更新日でよいですか。\n［担当］写しを作ると変わるので、写真の中の記録を先に見ます。\n")]
OLD_LINES = {(11762, 11765): (12, 17), (11770, 11770): None}     # 写しにある発言と、ツールの結果だけの番号
OLD_IDS = {"x-0123456789abcdef": "git:%s@%s:docs/ai-context/x-0123456789abcdef/RESULT.md" % (OLD, C9)}


def sref(key, version=None, place=""):
    return "kbp:source/%s@%d%s" % (S[key]["id"], version or S[key]["version"], place)


def doc(ref, cls, title, summary, minute, collection, ai=ALLOW, frozen=False, branch=None, others=0, sections=()):
    """sections は（見出し, 見出しの行と前後の空行を除いた文）。summary が None なら、Gitの文書の決まりで、題の見出しの後の初めの段落にする。"""
    sections = list(sections)
    if summary is None:
        summary = sections[0][1].split("\n\n")[0].replace("\n", "")
    return dict(ref=ref, cls=cls, title=title, summary=summary, updated=at(minute), collection=collection, ai=ai, frozen=frozen,
                branch=branch, others=others, sections=list(sections))


DOCS = {
    "G1": doc("git:%s@%s:docs/design/DATES.md" % (REPO, C3), "design", "撮影日の扱い", None, COMMIT_MINUTE, "写真整理アプリ",
              sections=[("撮影日の扱い", "撮影日を読む順と、日付のない写真の出し方を決める。"),
                        ("読み取りの順", "写真の中の記録を読む。なければ日付なしとする。"), ("元の写真", "元の写真ファイルには書き込まない。直した結果は別に持つ。")]),
    "R4": doc(wmh("R4"), "report", "取り込み中の表示を付ける（1回目）", "取り込みの途中でも、一覧が2秒で開く", 70, "WMH",
              sections=[("本文", "1000枚の取り込み中に一覧を3回開き、どれも2秒以内だった。")]),
    "N1": doc(wmh("N1", 2), "document", "撮影日の読み取り方の検討", "写真の中の記録を先に見て、なければ日付なしとする", 61, "WMH",
              sections=[("撮影日の読み取り方の検討", "写真の中の記録を先に見る。なければ、日付なしとする。ファイルの更新日は使わない。")]),
    "N3": doc(wmh("N3", 1), "document", "預かった写真の一覧", "試すために預かった写真の一覧", 37, "WMH", ai=NO_CODEX,
              sections=[("預かった写真", "撮影日の分かる写真だけを預かった。架空の一覧。")]),
    "O1": doc("git:%s@%s:docs/design/OLD_DATES.md" % (OLD, C8), "design", "日付の決め方", None, 1, "前のアプリ", frozen=True,
              branch="try/date", others=2, sections=[("日付の決め方", "撮影日の記録がなければ、更新日を使う。")]),
}


def written(key):
    """文書に書かれている全部。"""
    return "\n".join("# %s\n\n%s\n" % s for s in DOCS[key]["sections"])


# ---- 変化（通し番号の順）。対象、種類、発端、操作した人、分 ----
EVENTS = [(106, pref("P10"), "state", P["P10"]["source"], "K", 80), (107, pref("P10"), "state", P["P10"]["source"], "U", 86), (108, pref("P8"), "state", P["P8"]["source"], "L", 84), (109, pref("P3"), "state", P["P3"]["source"], "L", 90), (110, pref("P7"), "state", P["P7"]["source"], "K", 92),
          (111, kref("K6"), "visibility", None, "L", 95), (112, eref("E2"), "redacted", E["E2"]["source"], "U", 96)]
