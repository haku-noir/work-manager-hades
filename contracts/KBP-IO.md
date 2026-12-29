# KBPの入出力の形と例

`COMMON-CONTRACT.md`（0.9）の6章にあるKBPの操作について、渡すものと返すものを決める。作りは、WMHの `WMH-IO.md` と `wmh-io/` にそろえた。

## 1　ファイル

| 場所 | 内容 |
|---|---|
| `kbp-io/kbp.schema.json` | 形の定義（JSON Schema）。返事の外側、操作ごとの `data` と入力 |
| `kbp-io/ops.json` | 操作の一覧。読む・変えるの別、引数、使う形、`--expect` の要否、断る記号と終了コードの対応 |
| `kbp-io/examples/*.json` | 例167件。一つのファイルに一回の呼び出し。名前は `操作.場面.json` |
| `kbp-io/visibility-cases.json` | 公開範囲の計算の試験データ。3製品が、同じ答えになることを確かめる |
| `kbp-io/check.py`、`test_check.py` | 例が形と約束に合うかを確かめる。検査が誤りを見つけるかも、壊した例で確かめる |
| `kbp-io/cross_check.py` | WMHとACZの例と突き合わせる。同じ案件の参照か、共通の部分の形が同じか |

- 例は、WMHの例と同じ「写真整理アプリ」の続きで、同じ参照を使う。**どの例も、`world.py` の同じ状態から一回だけ呼んだ結果を表す。**
- 例の答えは、手で書かずに `rules.py`（照合、検索、公開範囲の規則をそのまま書いた参照用）で計算した。
- 例のファイルの項目は、WMHと同じ。`ai_file` は、会話の値のファイルの、呼ぶ前と後の行。

## 2　読む操作

| 操作 | 引数と主な指定 | `data` |
|---|---|---|
| `resolve`、`show` | 参照を50件まで。旧い参照と裸のIDも受ける | `items`。`show` は `detail` に全体を入れる。投入の `detail.source` は発端で、なければ `null`。担当のない会話が書いた投入では、`detail.created_by` がその会話になる。どちらも、送れないと分かっている会話なら `null` にし、件の `hidden` に示す（例は `show.hidden-refs`、`show.hidden-thread`）。`created_by` は、発端が同じ会話のTurnなら、そのTurnの値で決め、`source` と一緒に伏せるか返す。片方だけを伏せても、もう片方から会話が分かるため |
| `search <語>` | `--in knowledge,documents,past` `--class` `--collection` `--all` `--show-restricted` `--limit` `--after` | `knowledge`、`documents`、`past` の三つの欄と、`restricted`、`words`、`partial`、`indexed_at`。並び方と `--after` は、下の「`search` の並び方と続き」 |
| `match` | 入力：`title` `purpose` `scope` `text` `works` `topics` `env` `project`。どれか一つは要る。`--limit` | `picked`（拾った語）、`items` |
| `open <参照>` | `--level 1..5`（省くと2） `--all` `--show-restricted` `--after` | `heading`、`parts`、`next`。段4では `restricted` も。原本がほかの製品にあれば `owner` |
| `links <参照>...` | 箇所を省くと、その対象の全部。`--same-version` `--show-restricted` | `results`。参照ごとに `items` と `restricted` |
| `kinds` | — | `kinds` |
| `inbox` | `--as` が要る | `items` |
| `proposal show <変更案>` | — | 変更の前と後、根拠、機械検査の結果、似た知識、判断の記録（`decisions`） |
| `changes` | `--after` `--type` `--limit` `--wait`。`--after` を省くと、今の位置だけを返す | `position`、`items` |
| `backup list`、`backup verify <控え>` | — | `backups`、`good` と `problems` |
| `actor list` | — | 担当ごとに `ref`（名前だけなら `name:<名前>`）、`actor_kind`、`linked_to`（結んだWMHの担当）、`automation`（WMHを読むときに使う担当か） |
| `source check` | 入力：`files`（名前、照合値、大きさ） | `matches`。最小版の後で作る |

- `bytes` は、WMHと同じ数え方。文章はUTF-8での大きさ、項目は空白を入れないJSONの大きさ。
- 一覧は、欄ごとに10件まで返す。`--limit` で50件まで増やせる。
- `search` は有効な知識だけを返す。`--all` を付けると、置き換え済みと廃止も返し、`state` で分かる。
- **`more.withheld`** は、`search` と `match` では `null`（示さない）。決まった一覧（`resolve`、`open` の根拠、`links`、`visibility`、`changes`）では件数を示す。`changes` に `--type` を付けたときは、絞り込みに当たるので `null`。

### `search` の並び方と続き

- どの欄も、題に当たるもの、見出しに当たるもの（知識では対象の語、資料では目次）、ほかの文だけに当たるものの順に並べる。その中は、文書では、設計文書（`design`）、文書と資料（ほかの `class`）、報告（`report`）の順、その次に新しい順にする。知識と過去の記録では、新しい順にする。語が二つ以上なら、当たった語の種類が多いものを先にし、題と見出しでも種類の多さで比べる。Gitの文書の日時は、取り込み元で読んだコミットの日時。
- 欄に続きがあれば、`next` に位置を返す。**`--after` には、返された位置の中身を読まず、そのまま渡す。** このときは `--in` で欄を一つに決める。知識や索引が変わって並びが違えば、`resync` で断るので、初めから探す（例は `search.resync`）。

### `resolve` の項目

- Gitの文書、旧い参照、資料では、`rev` が `null` になる。Gitの文書は `version` も `null` で、`changed` が、枝の最新と違うかを示す。
- パスのないGitの参照は、コミットの全体を指す。題は「<取り込み元の名前> のコミット <番号の初めの12桁>」とする。コミット文は、パスごとの公開範囲では守れないので返さない。公開範囲は、その取り込み元でパスの型ごとに決めた値の中で、最も厳しいものにする。登録していないリポジトリは `not_found`。`open` では、開く箇所が決まらないので、`invalid_input` で「パスまで書く」と返す。
- 旧い参照は、`state` が `archived` で、`replaced_by` に、今開ける参照が入る。
- **控えから戻して失われた版は、`status` が `lost` で、題も値も返さない。** 知識の値は版ごとに違い、失われた版の値は分からないため。使う側は、最後に確かめた値を使う。覚えていなければ、送れないものとする。
- `note` は、開けない理由などの短い説明。

| 種類 | `state` の値 |
|---|---|
| `knowledge` | `current` `superseded` `retired` |
| `proposal` | `open` `returned` `accepted` `rejected` `withdrawn` |
| `entry` | `unhandled` `used` `dropped` |
| `source`、Gitの文書 | `available` `unverified` `lost` |

### `match` の値

| 項目 | 値 |
|---|---|
| `result` | `match`（一致）、`check`（要確認） |
| `reasons` | `axis` が `topic`（対象の語）、`cue`（場面の語）、`work`（作業の種類）。`word` は、文の中で当たった語 |
| `unknown` | 要確認の訳。`topic`、`work`、`env`（環境の条件） |
| `marks` | 見直しの印。`scope` `counter` `conflict` `source_changed` `source_lost` `example` `manual`。送れない知識か根拠から付いた印は、読む相手に見せない（約束の4章）。`has_conflict` と、`proposal show` の `needed`・`why` も同じで、送れない矛盾があるために人が決めることになる変更案では、採用のときに初めて `needs_person` で断る。文には、矛盾のためだと書かない |

### `open` の `parts`

| 段 | `name` |
|---|---|
| 2 | 知識は `applies_when` `not_when` `env_note` `exceptions` `checked_scope` `toc` `evidence_counts`。文書は `toc`。台帳の資料は `toc` `caution`（使い方の注意） `terms`（利用条件） |
| 3 | `section` |
| 4 | 知識は `evidence`。`now` は、今の版でも同じか（`same` `changed` `missing` `unknown`）。文書と資料は `cited_by`。それを根拠にしている有効な知識を、`ref` `title` `role` `to`（指している所） `other_version`（違う版を指すか） `ai` で返す |
| 5 | `section` `before` `after` `whole` |

- **残る限界**：根拠にした会話のTurnが巻き戻されても（`undone`）、それだけでは、見直しの印は付かない。ACZの `changes` が返すのは、公開範囲、消した、Threadの削除だけのため（約束の5章）。同じ会話の別の変化でそのTurnを読み直すと、`now` が `changed` になり、`source_changed` が付く。巻き戻しは会話をやり直す操作で、書いた知識が誤りとは限らない。秘密は、公開範囲か消去で伝える。
- 中身のない部分は、省くことがある。
- 節を見出しで選ぶと、`text` は、見出しの行と前後の空行を除いた文になる。`whole` は、書かれたままの全部。`bytes` と、目次、`next`、`search` の `hit` の大きさは、どれも、その参照を開いたときに返る文の大きさ。
- パスのないGitの参照（コミットの全体）を根拠にしたものは、`excerpt` が `null`、`depth` が `checked` 以外になる。該当箇所がなく、原文と照らせないため。

### `links` の項目

結び方ごとに1行で返す。`to`、`match`、`other_version` は、WMHの `links` と同じ。

- パスのないGitの参照で引くと、コミットの全体に結んだものだけを返す。ファイルごとのものは混ぜない。

| 項目 | 値 |
|---|---|
| `ref` | 結んでいる側。知識、変更案、投入 |
| `role` | 根拠なら `origin` `support` `counter` `case` `applied`。本文の元なら `basis`。発端なら `source`（その発言を受けて書いた投入と変更案、代理の記録） |
| `match` | `overlap`（範囲が重なる）、`whole`（箇所を付けずに全体へ結んだ）、`object`（箇所を指定せずに引いた）、`unclear`（行と見出しのように、書き方が違って比べられない） |
| `other_version` | 違う版へのリンクなら真。同じ版のものを先に並べる |
| `excerpt_bytes` | KBPに写した抜粋の大きさ。元が消えても残る |
| `ai`、`external` | 結んでいる側の値。どちらも、結び方の値と合わせて、厳しい方にする。どの行にも、指す先の参照（`to`）が載るため |

### `changes` の種類

形と読み方は、WMHの `changes` と同じ。控えから戻して、対象ごと失われたものの消去と、厳しくしたことも、参照だけで出る（例は `changes.after-restore`）。参照には版が付く。版を持たない投入だけは、版なしになる。`source` は、対象の発端。変更案なら、書いた会話が分かる。この件には題も文も値もないので、`source` を返すかは、`index` で読むときも、発端の `ai` だけで決める。会話の `external` はいつも `none` なので、`external` も比べると、いつも伏せることになるため。例は `changes.ok`。

| `type` | いつ |
|---|---|
| `visibility` | 公開範囲が変わった。変わった対象を1件ずつ出す。知識と資料は、変わった版ごとに1件。どのプロバイダにも送れなくなったものも、参照を出す |
| `redacted` | 人が本文を消した。担当の名前と取り込み元の登録は、ほかの製品が参照として持てないので、件を出さず、件数（`more.withheld`）にも数えずに、位置だけを進める |
| `state` | 変更案が、採用、差し戻し、却下、取り下げになった。直した版が出た。代理の記録が取り消された |

- 答える前に、WMHとACZの変化を読み、元にした知識へ伝える。
- `index` では、どのプロバイダにも送れない対象でも、上の3種類とも、参照だけで返す（約束の5章）。
- 読む相手がAIのときは、見せられないものを件数だけにする（例は `changes.agent`）。
- **変更案の `op` は、`proposal show` の `decisions` の `op` と同じ値。** 代理の記録が取り消されていれば、その操作は `withdrawn` にあり、`op` も別に付く。控えから戻った後（`resync`）は、これを届けた知らせの記録と比べれば、二度届けずに済む（例は `changes.withdrawn` と `proposal-show.withdrawn`）。

### `inbox` の種類

| `kind` | 何をする番か | 片付ける操作 |
|---|---|---|
| `proposal` | 人だけが決める変更案の採否。`why` は `loosen`（公開範囲を緩める）、`high_impact`（影響が「大」の知識を弱める）、`conflict`（根拠のない矛盾の決着）、`hidden_high_impact`（影響が「大」の知識が伏せられた。採用すると戻る） | `proposal accept・return・reject` |
| `proxy_review` | 自分の判断として、代わりに記録されたものを確かめる。`by_author` が真なら、変更案を書いた本人が記録した。発端の `source`（なければ `null`）と、`proposal show` の判断と同じ `op` が、いつも付く | `review` |

### `warnings` の記号

`cite_source`、`stricter_applied`、`value_file_failed`、`backup_note_failed`、`revoke_secret` は、WMHと同じ意味で使う。

| 記号 | いつ |
|---|---|
| `cite_source` | 会話の値のファイルがなく、一部のプロバイダに送れないものを返した。元にして書くときは挙げてほしい |
| `conversation_stricter` | `match` が、会話の今の値より厳しい知識を返した。会話は、これから、そのプロバイダに送れなくなる |
| `stricter_applied` | 会話の値か、元にした資料に合わせて、公開範囲を厳しくした |
| `value_file_failed` | 会話の値のファイルを読めないか、書き足せなかった。制限のあるものは返していない |
| `stale_source` | WMHかACZに届かず、最後に確かめた値で答えた。変わったか消えたと知っていて確かめ終えていないものは、AIに返していない（約束の4章と5章。例は `resolve.source-pending`、`show.index-source-pending`、`open.level4-excerpt-pending`）。操作する人を、最後に確かめた状態で決めたときも付ける（例は `capture.actor-remembered`） |
| `product_mismatch` | WMHかACZの約束の版が合わず、読んでいない。更新する製品を示す。操作する人は、最後に確かめた状態で決める |
| `collection_unreadable` | 取り込み元が読めず、前の索引で答えた |
| `index_stale` | `search` が、取り込み元をまだ読めていないか、時間内に読み直せなかった。まだ読めていない取り込み元の文書は探せておらず、ほかは前の索引で答えた。WMHの記録のうち、変わったと知っていて読み直し終えていないものは、古い文を出さないように、だれにも返していない。`open` では `unavailable` になる（例は `open.reread-pending`）。索引にないものは `not_found`、送れないものは `withheld`。WMHに届かないときは、`stale_source` も付く。`sync` で読み直す |
| `index_unavailable` | 索引を開けないか、壊れている。`search` は、知識と台帳の資料だけで答えた（例は `search.index-unavailable`）。取り込み元の一覧では、最後に読めたコミットを示せない。`redact` では、取り込み元の文書とWMHの記録に、同じ文字列があるかを調べきれていない（`outside` の `original` にないことを「ない」と読まない）。`sync` で直す |
| `result_lost` | `redact` の送り直しだが、控えから戻したときに、最初の結果が失われた（約束の3章）。`found` と `outside` を「なかった」と読まない |
| `index_remade` | `sync` が、壊れていたか前の形の索引を、消して作り直した。読めない取り込み元と、指さなかった取り込み元の文書は、次に読めるまで探せない |
| `collection_too_strict` | `backup restore` が、控えの後に厳しくした取り込み元の公開範囲を当て直した。どのパスの型の分かが残っていないので、全体とすべての型を厳しくした。厳しすぎれば、人が取り込み元の設定で直す |
| `no_words` | 照合で、対象の語を拾えなかった |
| `not_in_archive` | 旧い参照の番号が、写しにない |
| `proxy_unreviewed` | 代理の記録として残した |
| `not_restored` | 代理の記録を取り消したが、後に改訂などがあり、戻していない。何が変わっていたかを、当てはまるものすべて文で示す |
| `restore_proposed` | 影響が「大」の知識が伏せられ、元に戻すかを利用者に尋ねる変更案を作ったか、前からある変更案の、新しい版を出した |
| `backup_note_failed` | 厳しくしたことか消したことを、控えの場所の記録に書けなかった。次の操作で足す |
| `backup_failed` | その日の自動の控えを作れなかった。変更は保存した。次の変更でまた試す |
| `backup_note_restarted` | 控えの後の記録が、消えたか壊れていたので、新しく始めた。これより前の控えから戻すとき、今のDBも読めなければ、当て直せないものがある |
| `restore_may_miss` | 今のDBが読めないまま、控えから戻した。控えの場所の記録に書けなかったことがあれば、当て直せていない |
| `revoke_secret` | 消した秘密は、AIに送った分までは消えない |

## 3　変更の操作

| 操作 | 必ず要るもの | 省けるもの |
|---|---|---|
| `init` | `admin`（WMHの管理者）と `automation`（WMHを読む自動処理の担当）。KBPだけで使うなら `admin_name` | `--data` |
| `actor add` | `name` と `kind`（`person` `agent` `automation`）か、`actor`（WMHの担当） | — |
| `actor link` | `name` `actor` | `automation`（WMHを読む自動処理の担当。最初の1回で渡す）。返事は、名前の方と、結んだ相手の2件 |
| `actor automation` | `actor`（WMHを読む、新しい自動処理の担当） | — |
| `capture` | `body` | `refs` `basis` `ai` `external`。`--secret-checked` |
| `visibility <参照>...` | `ai` か `external` | `reason` |
| `proposal accept <変更案@版>` | `--expect` | `note`。代理では `--decided-by` と `--source` |
| `proposal return・reject <変更案@版>` | `reason` `--expect` | 同上 |
| `review` | `items` に `record` と `action`（`confirm` か `cancel`）。`confirm` は50件まで一度に出せる。`cancel` は一度に1件だけで、ほかと一緒に渡せば `invalid_input` | `reason` |
| `redact --match -`、`redact --target <参照>` | `--reason`。文字列は標準入力から。短い文字列では `--count`（約束の3章。例は `redact.count-needed`） | `--dry-run` `--count` |
| `export` | `to`（書く場所） | — |
| `backup create` | — | `to`（人だけが使える） |
| `backup restore` | `backup`（控えの番号）か `place` | `accept_loss` |

- 結果は `data.items` に、変わった対象を並べる。変更案を先に書く。公開範囲が決まったものには `ai` を、前の内容に戻したものには `restored_from` を付ける。題は付けない。
- `proposal add`・`proposal revise` の `similar`（似た知識）と、そこから分けた `restricted` は、呼び出しの時点の参考。同じ操作IDの再送では、最初と違うことがある（約束の3章）。作った変更案の参照と版は、最初と同じ。
- `basis` は、書く元にした資料。値はKBPが調べるので、渡さなくてよい。コミットの全体（パスのないGitの参照）も挙げられる。値は、取り込み元で最も厳しいものにする。抜粋は写さず、引用の根拠にはならない。
- `visibility` は、厳しくするときに使う。元にしたものにも伝わり、変わったものをすべて返す。
- **`visibility` で版を省くと、厳しくするときは、知識、資料、変更案のすべての版に効く。** 今の版だけにすると、前の版と、それを元にした知識が、送れるまま残るため。版を付ければ、その版だけに効く（その版を元にしたものと、その版を継いだ新しい版には、4章の「後から `deny` に変わったとき」と同じに伝わる）。緩めるときは、指した版だけに効き、省けば今の版だけ。前の版まで、まとめて緩めないため。操作する人に送れる版のうち、一つでも新しく送れなくなるなら、厳しくする操作とみなす。返事では、指した対象を、版を省けば今の版の1件にまとめる。例は `visibility.ok`、`visibility.source`。
- 読む相手に見せられないものは、`more.withheld` に件数だけを示す。知識を緩めるのは変更案で行う。
- `redact` の `remaining` は、`pending` が真のときだけ付く。まだ残っている場所の並び（使用中で直せない控えなど）。KBPのデータのフォルダから見た、ファイルの名前で示す。消した文字列と、フォルダの場所の全体は入れない。例は `redact.pending`。
- `redact` の `found` の `field` は、文字列のあった項目の名前（`body`、`title` など）。写しでは `archive`、使った文書のパスでは `path` になる。`ref` は、担当の名前では `name:…`、取り込み元の名前では `collection:…` とし、当たった部分を「［消去］」に替えて示す。
- `redact` の `--target` に付けられる箇所は、写しの行（`#line=`）だけ。
- `redact` の `outside` には、消えない場所を並べる。`source` は、その文章が書かれた会話。KBPで消しても会話には残るので、そちらでも消す。`broken` は、壊れていて、戻すときに移したDB。`original` は、KBPが写した元。取り込み元のファイル、WMHの本文、旧い版のDBとその控えが当たる。KBPからは消せないので、それぞれの場所で消す。`at` は、日時が分からなければ `null` になる。 索引で当たった文書は、後から確かめ直せないので、呼び直しでもそのまま返す。文書を直した後も、直す前のコミットの場所として残る（約束の3章）。 DBを失って控えから戻した後の呼び直しでは、索引で当たったGitの場所は、パスを省いてコミットまでを返す。控えの場所の記録に、パスの文字を残さないため。
- `init` に渡した管理者がWMHにいなければ `not_found`、活動を終えていれば `not_permitted`、渡した自動処理の担当でWMHを読めなければ `invalid_input` で断る（例は `init.admin-unknown`、`init.automation-is-agent`）。
- **`actor automation` は、つないだ後に、WMHを読む自動処理の担当を替える**（例は `actor-automation.ok`）。WMHを、その担当ができる前の控えに戻すと、KBPはWMHに尋ねられなくなるため。
  - 行えるのは、人が本人として行うときだけ。新しい担当を名乗ってWMHに尋ね、新しい担当が活動中の自動処理で、行う人がWMHの有効な管理者であることを確かめる。KBPの初めの管理者と違う人でもよい（例は `actor-automation.other-admin`）。
  - 新しい担当がWMHにいなければ `not_found`、自動処理でないか、活動を終えていれば `invalid_input`。行う人がWMHにいなければ `not_found`、管理者でないか、活動を終えていれば `not_permitted`。WMHにつないでいなければ `blocked`、WMHに届かなければ `unavailable`。
  - 替えた後の初めの読み直しは、`resync` の知らせを待たずに、約束の5章の順で、WMHの全体を、厳しくなる向きだけで読む。
  - 時間が足りずに読み直しが残っても、替えたことは残り、`stale_source` で知らせる。続きは、AIに返す次の操作が読む。WMHが控えから戻っていれば、WMHの報告と文書は、`sync` を1回行うまで検索に出ない（`index_stale`）。
  - 今と同じ担当を渡せば、読み直しだけを行い、`made` は偽。
  - 前の担当の名前で残っている記録は、書き換えない。返事は `data.items` に、新しい担当の1件。
- 代わりに記録できるのは、エージェントだけ。人が別の人の代わりに記録しようとすれば `not_permitted` で断る。`why` が `hidden_high_impact` の変更案は、差し戻しと却下も代わりに記録できない（約束の3章。例は `proposal-reject.proxy-hidden`）。伏せたエージェントが、利用者への問いを消せないようにするため。人は、採用（元に戻す）か却下（伏せたまま）で終える。差し戻しは使えず、`blocked` で断る。待っているこの変更案は、知識ごとに一つだけで、決める前にまた伏せられたら、新しい版になる。決めた後に伏せられたら、別の変更案ができる。
- 変更案の更新番号は、対象の知識の公開範囲が緩んだときも1つ上がる。見た後に、狭まる所が増えることがあるため。古い番号を `--expect` に渡した採用と却下は `conflict` になる。
- `init`、`backup`、`export` の形は、WMHと同じ。`backup restore` の `--dry-run` も同じで、`position` と `previous_place` を `null` にし、`database` と `resync` を付ける（例は `backup-restore.tried`）。済んだ操作を試したときの返し方も、WMHと同じ。`backup` の `by` は作り手で、自動なら `null`。`export` は人だけが使える。
- 控えを作る間と、控えから戻す間は、ほかの変更を待たせ、上限を過ぎたら `busy` で断る（例は `capture.busy`）。

## 4　会話の値のファイル

- 読む相手がAIのときだけ、返す前に、値の付いた項目を1件1行で書き足す。`index` と `human` では書かない。
- **一覧（`search`、`links`、段4の根拠）では、会話の今の値より厳しくなるものを、参照と値だけの `restricted` に分け、ファイルには書かない。** 中身は、選んで `open` するか、`--show-restricted` で見る。会話が既に同じ制限なら、分けない。送れない相手には、あることも示さない。一覧の上限は、分けたものも合わせて、欄ごとに数える。
- **取り込み元も、公開範囲の値を持つものとして扱う。** どのパスも送れない相手には、取り込み元があることを示さない。`collection list`、`sync`、検索の知らせ（`collection_unreadable` など）、`indexed_at` に出さず、`search --collection` で名指しされても、ないときと同じ `not_found` で断る。名前と状態だけでも、何を扱っているかが分かるため。一部のパスでも送れる相手には、名前を見せる。
- `index` で読むときは、`warnings` と `note` の文に、取り込み元の名前が値なしで出る。何が読めないかを示すため。受け取った製品は、その文をエージェントに渡さない。
- `indexed_at` は、読む相手に送れる取り込み元を、最後に読んだ時刻。それより後の変更は、結果に入っていないことがある。
- `match` は分けない。見落とさないように見出しを返し、`conversation_stricter` で知らせる。
- ファイルの指定がないときは分けない。`cite_source` で知らせる。
- 書き足せないとき、`resolve` と `show` は、制限のあるものだけを `unavailable` にする。`open` は全体を断る。一覧では、制限のあるものをすべて `restricted` に分ける。
- 判断の理由と根拠の補足は、文章ごとに値を持つ。送れない相手には、その文章だけを `null` にし、`hidden` に項目の名前を並べる。
- 書き足しは、**追記専用の開き方で、1回の書き込みにまとめる。** ふつうの追記では、同時に書いた行が失われる。
- ファイルが読めない、形が違うときは、エージェントの書き込みを `unavailable` で断る。

## 5　断る例

| 記号 | 例 | 触れる決まり |
|---|---|---|
| `invalid_input` | `actor-automation.not-automation`、`match.empty`、`capture.no-actor`、`proposal-return.no-reason`、`proposal-accept.proxy-no-source` | KBP-31 |
| `not_found` | `actor-automation.unknown`、`open.not-found`、`open.lost-version`、`search.collection-hidden` | KBP-11、33 |
| `withheld` | `open.withheld`、`links.withheld`、`proposal-accept.withheld` | KBP-11 |
| `not_permitted` | `actor-automation.not-admin`、`proposal-accept.own`、`proposal-accept.proxy-for-agent`、`proposal-reject.persons`、`open.reader-changed` | KBP-6、7、31、35、42 |
| `needs_person` | `actor-automation.needs-person`、`proposal-accept.needs-person`、`proposal-accept.proxy-loosen`、`proposal-reject.proxy-hidden`、`visibility.loosen-agent`、`review.agent`、`review.by-proxy`、`redact.agent`、`backup-restore.agent`、`backup-create.to-by-agent`、`export.agent` | KBP-2、7、31、34、37 |
| `blocked` | `actor-automation.not-connected`、`capture.secret`、`proposal-accept.examples`、`proposal-accept.examples-hidden`、`visibility.loosen-knowledge`、`backup-restore.cannot-reapply`、`init.other-place`、`redact.count-needed` | KBP-7、14、21、30、34 |
| `conflict` | `proposal-accept.conflict`、`proposal-accept.stale` | KBP-3 |
| `op_mismatch` | `capture.op-mismatch`、`redact.op-mismatch` | KBP-5 |
| `resync` | `search.resync`、`changes.resync` | — |
| `busy`、`unavailable`、`internal`、`unsupported` | `capture.busy`、`capture.value-file-unreadable`、`open.reread-pending`、`open.value-file-failed`、`proposal-accept.source-unknown`、`resolve.internal`、`search.unsupported`、`capture.wmh-mismatch`、`init.wmh-mismatch` | KBP-8、28、29 |
