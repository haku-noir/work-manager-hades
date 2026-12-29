# ACZの入出力の形と例

`COMMON-CONTRACT.md`（0.9）6章にある、ほかの製品に使わせるACZの操作について、渡すものと返すものを決める。作りは、WMHの `wmh-io/` とそろえる。

## 1　ファイル

| 場所 | 内容 |
|---|---|
| `acz-io/acz.schema.json` | 形の定義（JSON Schema） |
| `acz-io/ops.json` | 操作の一覧と、断る記号と終了コードの対応 |
| `acz-io/examples/*.json` | 例60件。一つのファイルに一回の呼び出し |
| `acz-io/check.py` | 例が形と約束に合うかを確かめる。標準のPythonだけで動く |
| `acz-io/make.py` | 上の3つを作る |

例は、WMHの例と同じ架空の「写真整理アプリ」の場面から作り、Thread、Actor、Taskの番号もそろえた。どの例も、同じ状態から一回だけ呼んだ結果を表す。

## 2　操作

読むだけの操作は、サーバーが止まっていても答える。変えるのは `redact`、`backup create`、`backup restore`、`export`。読む相手は `--for` か `ACZ_FOR` で示す。省くと `ai`（すべてのプロバイダに送れるものだけ）になる。`ACZ_FOR` で渡された相手を、`--for` で別の相手に替える呼び出しは断る（例 `thread-read.reader-changed`）。`ai` に狭めることはできる。

| 操作 | 引数と主な指定 | `data` |
|---|---|---|
| `resolve` | 参照を50件まで | `items` |
| `thread read <参照>` | `#turn=12`、`#turn=12-15`、箇所なし。`--limit`（Turnの数）、`--after` | `ref`、`status`、`title`、`turns` |
| `changes` | `--after`、`--type`、`--wait`、`--limit`（初めは200件）。`--after` を省くと、今の位置だけを返す | `position`、`items` |
| `backup list`、`backup verify <控え>` | — | `backups`・`unusable`、`backup`・`good`・`problems` |
| `backup create` | `--as` | `backup` |
| `backup restore <控え>` | `--place`（ほかの場所へ写した控え）、`--dry-run`、`--accept-loss`、`--only`（`wmh` `kbp` `acz` を `,` で並べる）、`--as` | `backup`、`position`、`numbers`、`reapplied`、`previous_place`、`complete` と、下の項目 |
| `export` | `--to`（まだないフォルダ）、`--as` | `place`、`at`、`schema`、`objects`、`bytes`、`sha256` と、下の項目 |
| `redact` | `--match -`（文字列は標準入力から）、`--dry-run`、`--count`、`--reason`、`--as`、`--accept-unreachable`、`--continues`。`--everywhere`（3製品で消す）と、そのときだけの `--accept-unread` | `found`、`erased`、`pending`、`backups_erased`、`outside` |

### 決め足したこと

- **値**：`#turn` を付けた参照の値は、そのTurnの値。Threadだけの参照の値は、全部のTurnを合わせた値で、最も厳しい。題と要点も同じ値に従う。
- **題だけを送れないとき**（Turnは送れるが、会話には送れないTurnがある）は、題を伏せ、`hidden` に `title` を示す。`resolve` では、題を種類の名前（「会話」）に替える。`thread read` では、`title` を `null` にする。`warnings` の `title_withheld` も付ける。`index` でも、題の値が、一緒に返すTurnの値のどれかより厳しければ、同じにする。例は `resolve.title-hidden`、`thread-read.index-title-hidden`、`resolve.index-source-pending`、`thread-read.ai-source-pending`。
- **`hidden` を置く所**は、`resolve` の1件、`thread read` の `data`（題）、Turnの直下（発言の中の参照）。伏せたものがなければ、項目ごと省く。会話に題がないだけのときも、`thread read` の `title` は `null` になり、`hidden` は付かない。
- **送れないTurn**は、番号と `withheld` だけを返す。前後の番号がずれないようにするため。全部が送れなければ `withheld` で断る。まだ送っていないTurnも同じ。利用者が「届けない」と決めた依頼や返信の番号は、中身のない `interrupted` として残る（約束の4章の、残る限界）。
- **発言**は、利用者、エージェント、ほかのThread、ACZの4種。ほかのThreadからの依頼には、送り手のTurnとメッセージの参照を付ける。ツールの呼び出しと結果は含まない。送り手のTurnの値が、届いたTurnの値より厳しければ、送り手のTurnの参照を省き、届いたTurnの `hidden` に `utterances.0.speaker.thread` の形で示す。数字は、`utterances` の中の並び（0から）。例は `thread-read.sender-hidden`。
- **伏せた文字列**は `[伏せた値]` に置き換え、数を `masked` に示す。人が読むときも同じ。
- **取り消したTurn**は、読めるが `undone` と示す。範囲に一つでもあれば、全体も `undone` とする。
- **削除したThreadと、控えから戻して失われたTurn**は `lost`。題と文は返さない。
  - **利用者が削除したThreadでは、`resolve` に、削除した時の値を `ai` と `external` で付ける。** 送れなくしてすぐ削除すると、使う側が新しい値を読む前に会話がなくなり、送れない相手に、写した文が出るため。どのプロバイダにも送れない値も、そのまま付ける。付けるのは `index` と `human` で読むときだけで、AIには付けない。送れない相手がいたことを、AIに知らせないため。例は `resolve.erased`。
  - **控えから戻して失われたTurnには、値を付けない。** 値も一緒に失われ、今の値を返すと、送れなかったものが「送ってよい」に見えるため。範囲の中に一つでもあるときと、削除した時の値を確かめられないときも、付けない。削除したThreadでは、まだない番号を含む範囲も `lost` とし、値を付けない。
  - `ai` と `external` は、付けるなら両方。**使う側は、付いてきた値と、前に確かめた値の、厳しい方を使う。** 削除した後は、読んだものが後から厳しくなっても、ACZは値を直せないため。どちらもなければ、前に確かめた値を使う。
- 範囲の中に、失われたTurnが一つでもあれば、`resolve` は全体を `lost` とする。残りだけでは、範囲の値を決められないため。まだない番号を含む範囲は `not_found`。
- 番号は使い回さず、戻した後のTurnは、前の番号より大きくなる。戻す前のDBが読めないときは、大きく飛ぶことがある。
- `version` と `current_version` は、いつも `null`。`changed` は、いつも `false`。
- `actor` は、そのThreadの担当。担当がなければ `null`。
- `workspace` は、名前だけを返す。フォルダの場所は返さない。
- 一度に返すのは、Turnの単位で256 KBまで。一つのTurnだけで超えるときは、そのTurnだけを返す。
- `thread read` に箇所を渡さないときは、失われた番号を並べない。戻すと番号が大きく飛ぶことがあり、並びが終わらないため。
- Turnの参照の `rev` は、いつも1。Turnには更新番号がない。
- 続きを読むときは、`next` の値を、中を読まずに `--after` へ渡す。形と意味は操作ごとに違う。

### 控え、復元、書き出し

項目の意味は、WMHの `backup`・`export` と同じ。違うのは次の所。

- **WMHにつないでいなければ、`--as` を省ける。** 利用者の担当（`user_actor`）がまだ決まっていないACZに限り、`backup create`、`backup restore`、`export`、`redact` で省ける。書ける担当がないため。省くと、控えの `by` は `null` になる。担当が決まっていれば、必ず要り、省くと `invalid_input` で断る。つなぎを解いた後も、担当が決まったままなら同じ。どちらでも、利用者の端末からだけ行える。例は `backup-create.without-wmh`。
- **どの操作も、利用者だけが行える。** `list` と `verify` も、エージェントには `needs_person` で断る。会話の数と、使っていた時期が分かるため。例は `backup-list.by-agent`。
- `backup` の1件には、作った訳（`reason`）、会話の数（`threads`）、応答の数（`turns`）を足す。
- **使えない控えは、`backups` に混ぜず `unusable` に分ける。** 必ず返す項目の多くが読めないため。`verify` では、その控えの `backup` は `id` と `place` だけになる。例は `backup-list.ok`、`backup-verify.broken`。
- `reapplicable` と `troubles` は返さない。当て直せるかは、`backup restore --dry-run` の `complete` と `unsure`（分からない訳。なければ `null`）で分かる。
- **戻すのは、サーバーを止めてから行う。** 動いていれば `busy` で断る。
- **ACZは、つないだWMHとKBPの控えも一緒に取り、組にする。** 組の番号は、ACZの控えの番号。WMHとKBPの分は、省ける項目 `products` に、WMH、KBP、ACZの順に並べる。ACZの控えしかない組では、`products` は付かず、ほかの項目も今までと同じ。形は、下の「控えの組」。
- **組にWMHかKBPの控えがあれば、`backup restore` に `--only` が要る。** なければ、何も戻さずに `invalid_input` で断り、`next` で選び方を示す（`--dry-run` でも同じ）。黙って3製品を戻すと、戻すつもりのなかった製品の、控えの後の分が失われるため。例は `backup-restore.only-needed`。
- `backup restore` には、次も付く。
  - `lost_threads`：控えの後に作った会話。なくなる。
  - `lost_turns`：なくなる応答の番号の範囲（`thread`、`first`、`last`）。`lost_results` は、全文が欠けているツールの結果の数。
  - `changed`：控えの後に変わっていた、設定の表の名前。控えの時点に戻るので、利用者が見直す。`repositories` は、公開の区分とpushの方針を選び直すリポジトリ。
  - `reapplied`：当て直した数。`visibility` と `redacted` のほかに、`frozen`、`push_denied`、`browsers`、`settings`、`actors`、`rewound`（取り消したTurn）。書き直した記録の数で、対象の数とは限らない（会話を1つ厳しくすると、会話、Turn、入力で3になる）。製品どうしで比べない。
  - `processes_left`：止めきれずに残ったプロセスの番号。試したときは付かない。
- **`export` は、フォルダに書く。** `bytes` と `sha256` は、その中の `acz.jsonl` のもの。種類ごとの件数を `counts` に、横に写した結果と添付の数を `results` と `attachments` に、失われていて写せなかったものを `lost` に示す。`notice` は、後の消去が届かないことの知らせ。

### 控えの組

| 所 | `products` の1件 |
|---|---|
| `backup`（`create`・`list`・`verify`・`restore`） | `product`、相手の控えの `id` `at` `position` `version`、`minutes_apart`（ACZの控えから何分後に取ったか）、`missing`（取れなかったわけ。取れていれば `null`） |
| `backup verify` の `data` | `product`、`good`、`problems`、`nearest`（組の分が使えないときに代わりになる、それより前の控え。`id` `at` `minutes_apart`。なければ `null`） |
| `backup restore` の `data` | `product`、`state`（`tried` か `restored`）、使う控えの `backup`、`in_set`、`minutes_apart`、相手の返事の `position` `numbers` `reapplied` `previous_place` `complete`、`relink`、`accept_loss` |

- `missing` は、`unavailable`（届かない）、`product_mismatch`（約束の版が合わない）、`unknown`（返事がなく、分からない）、`no_data`、`busy`、`refused`、`no_actor`（自動処理の担当がない）、`unreadable`。つないでいなかった製品は、並べない。一つが取れなくても `backup create` は成功し、`warnings` の `backup_failed` で示す。
- **`good` が `null` なら、確かめられていない。「よい」と読まない。** `data.good` と `data.problems` は、ACZの控えのもの。
- `in_set` が偽なら、組の分がなく、それより前の、最も近い控えで戻す。ただし、**前の控えBへ時刻Rに戻したことがあれば、Rより後に取った組を戻すときは、Bより後、Rまでに取った控えを候補から外す**（Rの後の控えがなければBそのものを使う）。捨てた期間（BからRまで）の中の組を意図的に選んだときは、その期間の控えを使える。ACZが知らない単体での戻しによって、選んだ控えの世代が今の世代と違うと分かったときは、捨てた内容が戻ることがある旨の警告文を示す。`relink` が真なら、使う控えの中に、今の利用者か自動処理の担当がいないので、戻した後につなぎ直す。`accept_loss` が真なら、その製品を戻すのに `--accept-loss` が要る。
- 組の分が取れていない製品も、つないであれば `--only` で選べる。断る文に、前の控えで戻すことと、その時刻を示す。つないでいなかった製品、知らない名前、重なり、空は `invalid_input`。
- 書いた順によらず、WMH、KBP、ACZの順に戻す。初めに全部を試し、一つでも通らなければ、何も戻さない。
- 途中で止まれば `ok` は偽で、文に、戻し終えた製品と、まだの製品を示す。**同じ指定と同じ操作IDで、続きから戻す。**
- `acz` を選ばなければ、ACZの項目は `null` になる。`backup` は、いつも組のACZの控えを示す。
- `--place`（ほかの場所の控え）から戻せるのは、ACZだけ。組の記録があれば同じに `--only` が要り、`wmh` か `kbp` を選べば `unsupported` で断る。

### `state` の値

| 種類 | 値 |
|---|---|
| `thread`（箇所なし） | `active` `archived` |
| `thread`（`#turn`） | `waiting` `sent` `completed` `interrupted` `unknown`。範囲では最後のTurnのもの。Turnごとの値は `turns` にある |
| `message` | `open`（受け手の番） `asked`（送り手の番） `accepted`（作業中） `closed` |
| `profile`、`workspace` | `active` `archived` |

### `changes` の種類

| `type` | いつ |
|---|---|
| `visibility` | 値が変わった。`first_turn` に、変わった最初のTurnの番号を示す。それより前のTurnは変わっていない。控えから戻した会話に、そのTurnがもうないときと、会話ごとないときは `null`。**`null` なら、会話の全部** |
| `redacted` | 利用者が文章を消した。`first_turn` に、消した最初のTurnの番号を示す。同じ文章は後のTurnにもあり得るので、写しを持つ側は、`first_turn` 以降のTurnから写したものを見直す。題だけを消したときと、控えから戻した会話に、消したTurnがもうないときと、会話ごとないときは `null`。**`null` なら、会話の全部を見直す** |
| `lost` | Threadを削除した。その前に消した文章があれば、控えから戻した後も、`redacted` が出る |

元の資料が厳しくなって自動で変わったものの `actor` は、WMHにつないでいるときはACZの自動処理の担当、つないでいないときは `null`。人かエージェントが変えたものには、その人を入れる。担当は、名前ではなく、参照と種別（`automation`）で見分ける。

Threadには発端がないので、`source` はいつも `null`。

`position` は、返した所までの位置。上限で切れたら、`more.limited` が0になるまで、`more.next` を `--after` に渡して続ける。

### `redact`

- 形はWMHとそろえる。`outside` は、消去が届かない所。**`--dry-run` でも、消した後と同じに並べる。** 何が残るかを知ってから、決められるようにするため。

| `kind` | 所 | `place` | `at` |
|---|---|---|---|
| `provider_history` | プロバイダ側に残った会話 | プロバイダの名前 | 見つかった会話を、そのプロバイダへ最後に送った時刻 |
| `workspace_file` | 作業フォルダのファイル | 作業場所の名前とファイルの名前 | `null` |
| `export` | 前に書き出したもの | 書き出した場所 | 書き出した時刻 |
| `unusable_backup` | 使えないので、中を調べられない控え | 控えの番号 | 控えを作った時刻 |
| `broken` | 壊れて、戻すときに移したDB | 移した先の名前 | `null` |

- 作業フォルダは、見つかった会話のTurnで変わったファイルだけを調べる。会話に見つからなければ、調べない。調べていないときと、調べ残しがあるときは、`warnings` の `not_checked` で示す。**知らせがないときだけ、`workspace_file` がないことを「残っていない」と読める。**
- `unusable_backup` か `broken` があれば、`blocked` で断る。残ることを承知で続けるときは、`--accept-unreachable` を付ける。それらがなくなるまで `pending` が真になる。
- 途中で止まった消去は、同じ操作IDで送り直すと続きを行う。同じ文字列かを確かめられずに `op_mismatch` になれば、新しい操作IDに `--continues <止まった操作ID>` を付ける。
- `found` の `field` は、見つけた所。会話の中は `title` `input` `utterance` `tool_call`（道具の呼び出しと、その許可の記録） `tool_result` `file_name`（Turnで変わったファイルの名前） `note` `message` `handover` `attachment`。ほかに、`approval`（許可で尋ねた内容と答え）、`outside`（WMHとKBPへ送った操作の内容と結果）、`notice`（知らせ）、`instructions`（Profileと共通の指示）、`setting`（設定）、`reason`（終わった理由、消した理由）。会話に属さないものでも、開ける参照があれば（Profile、作業場所）、`ref` に入れる。設定のように、参照がないものは `null` になる。
- 利用者本人だけが行える。エージェントからは `needs_person` で断る。
- 短い文字列では、一覧で見た件数を `--count` で渡す（約束の3章）。渡さなければ `blocked` で断る。例は `redact.count-needed`。
- `pending` が真なら、まだ消し切れていない所がある。次の操作のときにやり直す。

**`redact --everywhere`** は、つないだWMHとKBPからも消す。付けなければ、ACZの中だけを消し、返事も今までと同じ。

- 順番は、WMH、KBP、ACZ。操作IDは3製品で同じ。文字列は、相手にも標準入力だけで渡し、引数、環境変数、記録、DBに残さない。
- 返事の `products` に、製品ごとの様子を並べる。ほかの項目はACZの分だけで、**`pending` は、一つの製品でも終わっていなければ真。** 終わっていない製品は、`warnings` の `erasure_unfinished` でも示す。
- `state` は、消したときは `done`（終わった）、`pending`（途中）、`changed`（件数が変わったので止めた）、`refused`（相手が断った）、`unknown`（返事がない）、`waiting`（まだ始めていない）。`--dry-run` では `read`、`unavailable`（読めない）、`unlinked`（つないでいない）。
- `shown` は初めに見た件数、`count` は今の件数。`why` は、終わらないか読めないわけ。続きの `--dry-run` では、前の様子を `before` に示す。
- `--reason` が必ず要る（WMHが求めるため）。`--count` は、`wmh=3,kbp=1,acz=5` のように製品ごとに書く。`--dry-run` の `needs_count` が真なら要る。渡せば、いつも比べる。
- 読めない製品があれば断る。残して先に進めるなら `--accept-unread wmh,kbp` を付ける。`--dry-run` の `needs` に、要る承知（`accept_unreachable` `wmh_unread` `kbp_unread`）を並べる。
- 続きは、同じ文字列と同じ操作IDで行う（約束の3章）。`--continues` は使えない。`outside` で前に示した場所は、落とさない。今の返事で確かめられていないものには、`earlier`（真だけ）を付ける。
- **初めにあったものが続きで見つからなければ、終わったことにしない。** 消えたのか、文字列が違うのか、分からないため。初めに見られなかった製品も同じ。`state` を `done` にせず、`why` と `unsure`（真だけ）を付ける。`--count` を渡しても同じ。
  - 前が `waiting`・`changed`・`refused` なら、呼ばずに `waiting` とする。操作IDを使わないので、正しい文字列で続ければ消える。
  - 前が `unknown`（返事が届かなかった）なら、同じ操作IDで呼ぶ。消えていれば、相手は最初の結果を返す（約束の3章）ので、`found` が1件以上なら `done` とする。空なら `unknown` のままで、その操作IDは使われた。その後は、どの文字列でも相手を呼ばず、新しい消去として始めるように示す。
  - 前が `pending` なら、相手が同じ文字列かを確かめるので、呼ぶ。`found` が空なら、`pending` のまま `unsure` を付ける。例は `redact.everywhere-unsure`。
  - ACZの分は、様子ではなく自分の記録で決める。行っていないと分かれば、前が `unknown` でも、呼ばずに `waiting` とする。
  - 同じ回の中で、先の製品を消したために0件になったものは、これに当たらない。
  - 続きの `--dry-run` では、続けても呼ばない製品に `unsure` を付ける。
- **相手が `op_mismatch` で断れば、`refused` とする。** `done` にはせず、`again` も付けない。消した後にまた書かれたのか、違う文字列で使われたのかを区別できないため、新しい消去として始めるように示す。
- 見てから消すまでに写しが減ったときは、数え直して消す。増えたか、違う所にあれば、消さずに `changed` とする。短い文字列では、減っていても `changed` とする。
  - 本当に消えていて見つからないときは、利用者が、残っているかもしれないと知ったうえで、画面で閉じる。`state` は変えず、`closed`（真だけ）を付け、`erasure_unfinished` を止める。確かめられたことにはならないので、`data.pending` は真のまま。
- 消した後に見直せなければ `unchecked`（真だけ）、また書かれていれば、その件数を `again` に示す。

### `warnings` の記号

`backup_failed`、`backup_note_failed`、`backup_note_restarted`、`restore_may_miss`、`revoke_secret`、`value_file_failed` は、WMHと同じ意味で使う。ACZだけのものは次のとおり。

| 記号 | 意味 | 受けた側がすること |
|---|---|---|
| `title_withheld` | 題を伏せた。`hidden` にもある | — |
| `erasure_unfinished` | `redact --everywhere` で、消し終えていない製品がある | 同じ文字列と同じ操作IDで続ける |
| `not_checked` | `redact` で、確かめられていない所がある。作業フォルダ、読めないファイル、答えない会話、前と同じ文字列かなど | 「残っていない」と読まない |
| `not_erased` | `redact` で、文字列があるのに消していない所がある。消した後にまた書かれた所、一時ファイル、文章ではない添付、ACZの決めた言葉と重なる所 | 文にある所を、自分で消すか、もう一度行う |
| `still_answering` | `ref` の会話は応答中で、この後にも同じ文字列を書くことがある | 応答が終わってから、もう一度見る |
| `unusable_backup` | 使えない控えがある。`outside` にもある | 直すか消す |
| `guard_removed` | 消すと、探す語か、送らない場所の守りがなくなる | 設定を見直す |
| `newline_trimmed` | 渡された文字列の、終わりの改行を取り除いて探した | — |
| `result_lost` | 送り直しだが、控えから戻したときに、最初の結果が失われた（約束の3章）。`ref` は、消した会話 | `found` と `outside` を「なかった」と読まない |

### 使う側へのお願い

- 自分の仕事で読むときは、エージェントから引き継いだ `ACZ_FOR`、`ACZ_AI`、`ACZ_TOKEN` を外してから呼ぶ。
- 値は、Turnごとに覚える。Threadだけの参照の値を、中身の値の代わりにしない。
- 始めに全体を読むときは、先に `changes` で位置を取り、その位置から続ける。
