# WMHの入出力の形と例

`COMMON-CONTRACT.md`（0.9）の6章にあるWMHの操作について、渡すものと返すものを決める。代役のWMHは、ここにある形と例から作る。

## 1　ファイル

| 場所 | 内容 |
|---|---|
| `wmh-io/wmh.schema.json` | 形の定義（JSON Schema）。返事の外側、操作ごとの `data`、操作ごとの入力 |
| `wmh-io/ops.json` | 操作の一覧。読む・変えるの別、引数、使う形、`--expect` の要否、断る記号と終了コードの対応 |
| `wmh-io/examples/*.json` | 例。一つのファイルに一回の呼び出し。名前は `操作.場面.json` |
| `wmh-io/check.py` | 例が形と約束に合うかを確かめる。標準のPythonだけで動く |

例は、架空の「写真整理アプリ」の一つの状態から作った。**どの例も、同じ状態から一回だけ呼んだ結果を表す。** 続けて呼んだ結果ではない。元の状態は `wmh-io/world.py` にある。

例のファイルの中身：

| 項目 | 意味 |
|---|---|
| `op`、`about` | 操作の名前と、何の例か |
| `env`、`argv`、`input` | 環境変数、引数、標準入力に渡すJSON |
| `exit`、`stdout` | 終了コードと、標準出力 |
| `ai_file` | 会話の値のファイルの、呼ぶ前と後の行。使う例だけにある |

## 2　返す形で、約束のほかに決めること

- `data.items` には、元になった対象を先に書く。一緒に変わったものを返すとき（`visibility` など）の、2件目からの順には決まりがない。比べる側は、順を見ない。
- 参照の版は、版を持つ対象にだけ付く。下書きは版を持たず、`version` は `null` になる。
- 対象は送れるが、添えた文章だけが送れないときは、その文章を `null` にし、`hidden` に項目の名前を並べる。確定した答えの本文を送れない相手には、`choice` も `null` にする。選択肢が見えていれば、番号だけで中身が分かるため。例は `show.question-conclusion-hidden`。
- `hidden` は、`show` と一覧のほかに、`brief` と `diff` では `data` の直下に、`next` の `tasks`、`inbox`・`changes` の `items`、`history` の `events` では1件ごとに付く。伏せたものがなければ、項目ごと付かない。
- `error` と `warnings` の文には、対象の題や中身を入れない。参照だけを示す（例は `task-depend.withheld`）。

`warnings` の記号：

| 記号 | 意味 |
|---|---|
| `older_version` | 報告が、今より古い版で行われている |
| `used_by` | 取り消した受入や、直した文書を使っている対象がある |
| `not_accepted` | 受け入れていない版を取り込んだ |
| `stricter_applied` | 会話の値や元に合わせて、公開範囲を厳しくした |
| `cite_source` | 制限のある内容を返した。元にして書くときは挙げてほしい |
| `value_file_failed` | 会話の値のファイルに書き足せなかった |
| `backup_note_failed` | 厳しくしたことか消したことを、控えの場所の記録に書けなかった。次の操作で足す |
| `backup_failed` | その日の自動の控えを作れなかった。変更は保存した。次の変更でまた試す |
| `backup_note_restarted` | 控えの後の記録が、消えたか壊れていたので、新しく始めた。これより前の控えから戻すとき、今のDBも読めなければ、当て直せないものがある |
| `restore_may_miss` | 今のDBが読めないまま、控えから戻した。控えの場所の記録に書けなかったことがあれば、当て直せていない |
| `result_lost` | `redact` の送り直しだが、控えから戻したときに、最初の結果が失われた（約束の3章）。`found` と `outside` を「なかった」と読まない |
| `revoke_secret` | 消しても届かない所がある。秘密そのものを無効にしてほしい |
| `proxy_unreviewed` | 代理の記録として残した。判断した人が `review` で確かめるまで「未確認」と示す（例は `question-ask.decided`） |
| `not_undone` | `review` で取り消したが、今の状態は戻さず、「認めない」と印だけを付けた。直す操作の名前を、知らせの `next` に入れる（例：`link remove`）。もう直してあれば出さない |

知らない記号は、`message` をそのまま示せばよい。同じ操作IDの再送では、知らせが最初と違うことがある（約束の3章）。

## 3　読む操作

| 操作 | 引数と主な指定 | `data` |
|---|---|---|
| `resolve`、`show` | 参照を50件まで | `items`。`show` は `detail` に全体を入れる。控えから戻して失われた版は、題を返し、`status` を `lost` にする |
| `list <種類>` | `--state` `--project` `--goal` `--depth` `--assignee` `--limit` `--after`。`--state accepted,recorded` のように、複数を渡せる。`--show-restricted` | `items`、`restricted`。`--goal` のときは、見つけた道を `via` に示す |
| `find <語>` | `--kind decision,report,doc` `--all` `--show-restricted` | `items`、`restricted`。当たった項目と前後の文を `hit` に示す。`more.withheld` は `null` |
| `history <参照>` | `--limit` `--after` | `events` |
| `diff <参照> <参照>` | 同じ対象の二つの版 | `changes`。長い本文は `unified` に行ごとの差分を入れる |
| `brief <goal か task>` | 版を省ける | `ai`、`external`、`sections`。項目ごとに `bytes` と、`text` か `items` |
| `inbox` | `--as` が要る | `items` |
| `next` | `--as` が要る | `tasks`、`goals` |
| `task check <task>` | — | `can_ready`、`missing`、`notes` |
| `links <参照>` | 箇所を省くと、その対象の全部。`--same-version` `--show-restricted` | `items`、`restricted`。使い方を `role`、結んだ先を `to`、合い方を `match`、違う版なら `other_version` に示す。1行ごとに、使っている対象の `ai` と `external` を付ける |
| `changes` | `--after` `--type` `--wait`。`--limit`。`--after` を省くと、今の位置だけを返す | `position`、`items` |
| `project list`、`actor list`、`grant list` | `project list` は `--show-restricted` | `items`（`project list` は `restricted` も。`actor list` は、分けるものがあるときだけ `restricted` も）、`grants` |
| `backup list`、`backup verify <控え>` | — | `backups`（起きたままのことがあれば `troubles` も）、`good` と `problems` |

- `task check` の `notes` の記号は、`no_assignee`（担当がいない）、`not_for_all_providers`（送れないプロバイダがある）、`input_changed`（参照する資料に新しい版がある）、`input_not_current`（参照する資料が、今の指示として使えない。採用の前、やめた、置き換えた、失われた、のどれか）、`dependency_open`（先のTaskを待っている）、`question_open`（答えを待っている）。
- `input_not_current` は、資料の今の状態で決める。文書の `draft`・`replaced`・`rejected`、成果物の `lost`、問いの `open`・`deferred`・`withdrawn`、報告の `pending`・`returned`・`corrected`、目標の `candidate`・`abandoned`、作業の `draft`・`cancelled` が当たる。成果物の `unverified` と、報告の `recorded` は当たらない。知らせるだけで、依頼は止めない。
- `brief` と、作業の `show` の `inputs` は、1件ごとに `ref`、`title`、`changed`、`state` を返す。`title` と `state` は資料の今の題と状態。ほかの製品の資料のように、WMHが題も状態も持たないものは、どちらも `null`。題を送れないときは、1件ごとの `hidden` に `title` を示す（作業を送れない報告の題は、`show` と同じに種類の名前にする）。版が進まないまま置き換えられた資料は `changed` が `false` なので、使ってよいかは `state` で見る。
- `brief` の `related` には、その対象に直接結んだ、答えの確定した問い（`resolved`）を、`role` を `question` として入れる。引き継いだ担当が、決まったことをたどれるようにするため。`ref`、`title`、`state` のほかに、`choice`（選んだ案の `no` と `label`。案を選んでいなければ `null`）、`answer`（答えの文。なければ `null`）を返す。答えに適用範囲があれば `scope` も付く。なければ、項目ごと付かない。根拠や、誰が決めたかは `show` で読む。答えの本文を送れない相手には、`choice`・`answer`・`scope` をどれも `null` にし、その1件の `hidden` に三つの名前を示す。取り下げた問いは入れない。送れない問いは、あることも示さない。例は `brief.task`、`brief.task-answer-hidden`。
- `find` の `--all` は、置き換えや却下などで終わった対象も探す。前の版の文と、取り消した答えは、付けても当たらない。下書きの文書は、付けなくても、`state` を付けて返す。
- 古い版を `show` で開いたときも、`state` は今の状態を示す。古い版かどうかは `changed` で見る。
- 絞り込みを付けた一覧では、`more.withheld` を、読む相手が誰でも、0件でも `null` にする（約束の1章）。絞り込みに当たるのは、`list` の `--state`・`--project`・`--goal`・`--depth`・`--assignee`、`grant list` の `--to`、`changes` の `--type`。`null` は、送れないものがあるかもしれないことを表す。例は `list.paged`、`grant-list.ok`、`changes.acceptance`。
- `bytes` はUTF-8での大きさ。`items` の項目では、空白を入れないJSONの大きさ。
- 一覧は50件まで返す。`--limit` で200件まで増やせる。`show` は、合わせて4 MBで切る。
- 問いの `group_title` は、一つの組にして尋ねた問いにだけ付く、組の題。組のどの問いも送れる相手にだけ示し、ほかの相手には `null` にする。
- 問いの版を指定すると、`answers` はその版へのものだけになる。版を省けば、全部の版の分を返す。例は `show.question-version`。
- 答えの `evidence` は、根拠を付けたときだけある。答えを代理で記録したときは、`proxy` と `recorded_by` が付く。目標の `criteria` にも、代理で評価したときだけ、`proxy`、`recorded_by`、`op` が付く。例は `show.goal-assessed-by-proxy`。
- `history` の `type` が `link` のとき、`field` で何の結び付きかを見分ける。依存は `dependency`、内容の元は `derived_from`、`link add・remove` で結ぶ参照は `reference`、待つ理由は `wait`。親、目標、Projectには付かない。
- `history` の `type` が `rights` で、権利を任せたか取り消したときは、その中身を `grant` に示す。項目は `grant list` と同じ `id` `right` `to` `may_delegate` `on_behalf_of`（`answer` のほかは `null`）。**取り消した後でも同じ中身を返す。** `grant list` は今ある権利しか返さず、代理の記録を確かめる人が、何をだれに任せたかを読めないため。今も効いているかは入れない。管理者の引き取り（`grant take-over`）は、権利の番号を持たないので付かない。例は `history.rights`。
- `changes` と `history` の、一つの操作の中での順には、決まりがない。
- `changes` の `position` は、返した所までの位置。`more.limited` が0になるまで、その位置を `--after` に渡して読む。例は `changes.more`。
- `links` の `match` は、`overlap`（範囲が重なる）、`whole`（箇所を付けずに全体へ結んだ）、`object`（箇所を指定せずに引いた）、`unclear`（行と見出しのように、書き方が違って比べられない）。例は `links.range`、`links.unclear`。
- `backup` の `by` は、作り手。自動で作ったものは `null`。各月の最初の1個は、作り手ごとに残る。
- `backup list` の `reapplicable` は、その控えより後に厳しくした公開範囲と消した本文の記録が、途切れずにそろっているか。`false` の控えから戻すと、`--accept-loss` が要ることがある。`troubles` は、控えの場所で起きて、まだ続いていること。記号は `warnings` の `backup_failed` と `backup_note_restarted` で、`at` は起きた日時。
- 差し戻しと受入の取り消しの理由は、報告の `detail.returned` にある。判断、回答、差し戻しには、操作IDの `op` が付く。代理で記録した差し戻しと、代理の操作の `history` には、本人が確かめたかを示す `proxy`（`unreviewed`、`confirmed`、`rejected`）も付く。
- `changes` の `source` は、対象の発端。`history` の `source` は、その操作の発端。
- `next` の `goals` には、取り組み中の目標のうち、結んだTaskがすべて終わったものと、結んだTaskがまだないものが入る。どちらかは `message` で分かる。例は `next.lead`。
- `next` の `tasks` の `returned` は、差し戻されたまま、まだ報告し直していない報告。ないときは、項目ごと付かない。例は `next.returned`。
- 目標の `achievement` の `goal_version` は、達成を確定したときの目標の版。`note` は、`goal achieve` に添えた注記。例は `show.goal-achieved`。
- 位置は「世代:通し番号」。控えから戻すと世代が変わり、通し番号は控えの続きになる。当て直した公開範囲と消去も、1件ずつ変化として続きに記録する。
- 控えから戻して、対象ごと失われたものの消去は、参照だけの `redacted` として `changes` に出る。公開範囲を厳しくしたことも、参照だけの `visibility` として出る。`ref` に版は付かず、同じ対象は1つにまとめる。発端の `source` は `null` で、`history` は開けない。例は `changes.after-restore`。
- 始めに全体を読むときは、先に `changes` で位置を取り、一覧を読み、その位置から続ける。読んでいる間の変化を落とさない。

### 会話の値のファイル

- 読む相手がAIのときだけ、返すものの参照と値を1行ずつ書き足す。`index` と `human` では書かない（例は `show.index-keeps-value-file`）。
- 一覧と検索では、会話の今の値より厳しくなるものを、`{"ref","ai"}` だけの `restricted` に分け、ファイルには書かない。例は `list.restricted`、`find.restricted`、`links.restricted`。
- `--show-restricted` を付けると、題も返し、書き足す。例は `list.show-restricted`。会話が既に同じ制限のときは、分けずに返す。例は `list.already-limited`。
- `restricted` は、送ってよい相手にだけ示す。送れない相手には、あることも示さない。一覧の上限は、`items` と合わせて数える。
- ファイルの指定がないときは分けない。題を返し、`warnings` の `cite_source` で知らせる。

### `state` の値

| 種類 | 値 |
|---|---|
| `goal` | `candidate` `active` `achieved` `abandoned` |
| `question` | `open` `deferred` `resolved` `withdrawn` |
| `task` | `draft` `ready` `in_progress` `in_review` `done` `cancelled` |
| `run` | `running` `succeeded` `failed` `interrupted` `unknown` |
| `report` | `pending` `accepted` `returned` `corrected` `recorded` |
| `artifact` | `available` `unverified` `lost` |
| `doc` | `draft` `current` `replaced` `rejected` |
| `project`、`actor` | `active` `retired` |

### KBPが索引のために読むとき

- `--for index` と、自動処理のActorを使う。エージェントから受け継いだ `WMH_ACTOR`、`WMH_FOR`、`WMH_AI` は外して呼ぶ。残したままでは、値の替えとして断る。例は `show.report-for-index`、`show.report-title-for-index`、`show.doc-replaced`、`changes.acceptance`、`changes.visibility`。
- 件の中のものは、約束の4章の、`index` に返すときの決まりで伏せる。WMHで当たるのは、作業から題を借りる報告、条件の文、理由と注記、確定した答え、発端の文字、結んだ対象の題と参照。`links` では、行ごとの値で決める。値の付かない `changes`・`history`・`diff` では、参照する対象の値で決める。
- 入れるものは、`report` の `accepted` と、`detail.result` が `failed` か `interrupted` の `recorded`、`doc` の `current`。
- `redacted` を受けたら、その版の写しと抜粋を消し、`show` で読み直す。一部だけを消した場合は、残りの本文が返る。全部を消した場合は `lost` になる。
- どのプロバイダにも送れなくなったものは、`show` では `withheld` になる。`changes` の `visibility` で知る。

### `inbox` の種類

| `kind` | 何をする番か | 片付ける操作 |
|---|---|---|
| `question_decide` | 決める問いの答えを確定する | `question conclude・defer・answer` |
| `question_answer` | 確かめる問いに答える | `question answer` |
| `question_judge` | 届いた答えで足りるかを決める | `question conclude` |
| `task_review` | 報告を受け入れるか、差し戻す | `task accept・return` |
| `goal_judge` | 条件がそろった目標の達成を確定する | `goal achieve` |
| `proxy_review` | 自分の判断として代わりに記録されたものを確かめる | `review` |

- `task_review` の `own_result` が真なら、自分の結果のため、許可がなければ受け入れられない。`old_version` が真なら、報告は古い版で行われている。
- `proxy_review` には、発端の `source`（なければ `null`）と、記録した操作の `op` が、いつも付く。`op` は、`history` の同じ操作の `op` と同じ値で、`review` に渡す `record` とは別。`source` の指す先を送れなければ `null` にし、その1件の `hidden` に示す。例は `inbox.person`。
- `proxy_review` の `own_result` が真なら、実行した本人、報告を記録した人、本人が任せた相手のどれかが、その結果の受入を代理で記録している。

### `changes` の種類

| `type` | いつ |
|---|---|
| `created` | 作られた |
| `version` | 新しい版ができた |
| `state` | 状態が変わった |
| `edited` | 題、要点、名前が変わった。版は増えない |
| `run` | 実行が始まった、終わった |
| `answer` | 問いに回答か質問返しが届いた |
| `acceptance` | 受け入れた、差し戻した、受入を取り消した。対象は報告。Taskの状態は、別に `state` で出る |
| `assessment` | 条件を評価した |
| `assignment`、`rights` | 担当、任せた権利が変わった |
| `link` | 結び付き、依存、待つ理由が変わった |
| `integration` | 取り込みを記録した |
| `visibility` | 公開範囲が変わった。変わった対象を1件ずつ出す。どのプロバイダにも送れなくなったものも、参照を出す |
| `replaced` | 置き換えられた、報告が訂正された |
| `redacted` | 人が本文を消した。版を付けて示す。写しも消してほしい。`visibility` と同じに、どのプロバイダにも送れないものも、参照を出す |
| `lost` | 成果物の実体が失われた。写しは残してよい |

`visibility` と `redacted` は、読む相手がAIでも、送れない対象の参照を返す。会話が、前に読んだ写しを持っていることがあるため。題も文も含まず、開けば `withheld` になる。

`visibility` の読み方：
- **実行（`wmh:run`）は出ない。** 自分の公開範囲を持たず、作業の値に従うため。作業が出たら、その実行も同じ値に変わったと読む。実行の参照だけを持つ側は、`resolve` で確かめる。
- 版を持つ対象は、いちばん新しい版の参照で1件だけ出る。公開範囲は版ごとに分かれないので、版を外して比べ、前の版にも当てる。

`index` では、どのプロバイダにも送れない対象でも、`visibility`・`redacted`・`state`・`answer`・`acceptance` の件は、参照だけで返す。ほかの種類は件数だけになる（約束の5章）。例は `changes.denied-for-index`。

## 4　変更の操作

### 共通の指定

| 指定 | 内容 |
|---|---|
| `--as` `--decided-by` `--channel` `--source` `--expect` `--op` `--space` `--for` | 約束の3章と4章のとおり。環境変数で渡された操作する人と読む相手を、別の値に替えると `not_permitted` で断る（例は `task-add.other-actor`、`show.other-reader`）。`--for ai` に狭めることはできる（例は `show.narrower-reader`） |
| `--input <ファイル>`、`--input -` | 下の表の項目をJSONで渡す。短いものは `--reason` のように引数でも渡せる |
| `--dry-run` | 何が変わるかを返し、保存しない。`init`・`backup create`・`export` では使えない（約束の1章） |
| `--secret-checked` | 秘密らしい文字列を、秘密ではないと確かめた |

### 操作ごとの入力

| 操作 | 必ず要るもの | 省けるもの |
|---|---|---|
| `init` | `admin_name` | `--data` |
| `project add` | `title` | `summary` `parent` 公開範囲 |
| `project edit <project>` | — | `title` `summary` `parent` `state`（`active` か `retired`） |
| `actor add` | `name` `kind` | `admin` |
| `actor edit <actor>` | — | `name` `admin` `state` |
| `visibility <参照>...` | `ai` か `external` | `linked` `reason` |
| `goal add` | `title` | `summary` `outcome` `scope` `out_of_scope` `criteria` `assignee` `requester` `projects` 公開範囲 |
| `goal edit <goal>` | — | `ai`・`external` を除く上と同じもの。`reason` |
| `goal start <goal>` | — | — |
| `goal require <goal>` | `criterion` `child` | `remove` |
| `goal assess <goal>` | `criterion` `result` | `evidence`（`met` なら要る。必要な子の目標がある条件では省ける） `note` |
| `goal achieve <goal>` | `--expect` | `note` |
| `goal abandon・reopen <goal>` | `reason` | — |
| `question ask` | `kind` `title` `text`。決める問いは `to` も | `summary` `options` `recommended` `recommended_reason` `targets` `links` `person_only` `requester` `conclusion` 公開範囲。組で出すときは `group_title` と `questions` |
| `question edit <question>` | — | `kind`・`to`・`conclusion`・`ai`・`external` を除く上と同じもの |
| `question answer <question>` | `kind`（`answer` か `counter`） `text` | `evidence` |
| `question conclude <question>` | `--expect`。`choice` か `text` | `scope` `evidence` `for_old_target`。まとめて行うときは `items` に、問いごとの `question` と `expect` を付けて並べる |
| `question defer <question>` | `condition` | `reason` |
| `question withdraw・reopen <question>` | `reason` | — |
| `task add` | `title` | `summary` `purpose` `scope` `out_of_scope` `conditions` `inputs` `integrate_into` `parent` `goals` `projects` `requester` `assignee` `ready` `start` 公開範囲 |
| `task edit <task>` | — | `ready`・`start`・`ai`・`external` を除く上と同じもの。親から外すときは `parent` を `null` にし、`reason` を付ける |
| `task ready・take <task>` | — | — |
| `task wait <task>` | `kind`（`question` か `external`） `blocks`。外すときは `clear` だけ | `on` `text` |
| `task depend <task>` | `on` `kind`（`done` か `integrated`） | `remove` `reason` |
| `task accept <task>` | `report` `--expect` | `meets_current` `note` |
| `task return <task>` | `reason` `--expect` | — |
| `task correct <task>` | `reason` | — |
| `task cancel <task>` | `reason` | `keep`（残すTask） `end_runs`（動いている実行を不明にする） |
| `task reopen <task>` | `reason` | `detach`（親から外す） |
| `run start <task>` | — | — |
| `run report <run か task[@版]>` | `result` `summary` `body` | `checked` `unchecked` `checks` `artifacts` `corrects` `executor` 公開範囲 |
| `run settle <run>` | `to` `reason` | — |
| `artifact add` | `title` `kind` | `summary` `place` `digest` `made_from` `availability` 公開範囲 |
| `artifact version <artifact>` | `place` | `digest` `made_from` `availability` |
| `artifact integrated <artifact@版>` | `into` `as`（取り込んだ先のコミットなどの参照。操作する人の `--as` と重なるので、`--input` のJSONでだけ渡せる） | — |
| `doc add` | `title` `body` | `summary` `state` `projects` 公開範囲 |
| `doc revise <doc>` | `--expect` | `title` `body` `summary` `state` `projects` `replaced_by` `note` `derived_from`。`title`、`summary`、`projects` だけなら、版は増えない。`state` を `replaced` にするときは、`replaced_by` が必ず要る |
| `grant give <goal・task・doc>` | `right` `to` | `may_delegate` `on_behalf_of`（`right` が `answer` のときだけ。誰宛ての問いか。省くと任せる本人） |
| `grant take-over <goal・task・doc>` | — | — |
| `grant revoke` | `grant` | `reason` |
| `link add・remove <参照>` | `to` `role`（`reflected_in` か `related`） | — |
| `review` | `items` に `record` と `action`（`confirm` か `cancel`）。まだ有効な判断を取り消す（`cancel`）ときは `reason` も | `reason` |
| `redact --match -`、`redact --target <参照@版>` | `--reason`。文字列は標準入力から。短い文字列では `--count`（約束の3章。例は `redact.count-needed`） | `--dry-run` `--count` |
| `backup create` | — | `to`（ほかの場所。人だけが使える） |
| `backup restore` | `backup`（控えの番号）か `place` | `accept_loss` |
| `export` | `to`（書き出すファイル） | — |

- 親、目標、結ぶ相手、待つ相手、受け入れる報告、置き換える文書のように、対象の全体を指す項目には、箇所を付けられない。付ければ `invalid_input` で断る。版は省ける。付けたときは、今の版なら通し、違えば `conflict` で読み直しを求める。
- `run report` に作業を渡すときは、版（`<作業>@<版>`）を付けて、どの版の報告かを示せる。
  - 動いている実行がなく、版を省いたとき、その `in_progress` に入った時点（引き受け、`task add` の `start`、差し戻し、受入の取り消し）から作業の版が変わっていれば、`conflict` で断る。変わっていなければ、今の版の報告になる。担当が読んでいない版の報告として残さないため。作業中のまま担当を替えても、時点は変わらない。例は `run-report.version-changed`。
  - 過去の版を付けたときは、その版の報告として記録し、`older_version` を付ける。ない版は `not_found`。例は `run-report.old-version`。
  - 動いている実行があるときは、その実行の版の報告になる。付けた版が、実行の版と違えば `conflict`。
  - 前の報告を直すとき（`corrects`）は、元の報告の版の報告になる。付けた版が、元の報告の版と違えば `conflict`。
- `run report` の `checks` には、受入条件ごとに、条件のID（`condition`）、結果（`result`：`met`、`unmet`、`unknown`）、どう確かめたか（`how`。省ける）を書く。例は `run-report.checks`。
  - 書けるのは、報告する版の作業の受入条件だけ。ほかのものか、同じ条件を2回書けば、`invalid_input` で断り、`missing` に `checks` を示す（例は `run-report.other-condition`）。全部の条件を書かなくてもよい。
  - 受入の決まりは変わらない。`unmet` があっても報告でき、受け入れるかは、人か、任された相手が決める。
  - 前の報告を直すとき（`corrects`）も、引き継がない。要るものを、もう一度書く。
  - 報告の `detail.checks` には、作業の条件の並びの順に、`condition`、`text`（条件の文）、`result`、`how` を返す。なければ空の並び。作業を送れない相手には、`text` を `null` にし、1件ごとの `hidden` に示す。例は `show.report`。
- `run report` の `artifacts` に挙げる `ref` は、成果物の版まで。版の全体を挙げるので、箇所（`#line=5` など）を付ければ `invalid_input` で断る。
- `run report` の `artifacts` で、前からある成果物（`artifact`）に新しい版を足すときは、`kind` を渡せない。種類は変えられないため、渡せば `invalid_input` で断る。
- `init` に、操作する人の指定は要らない。
- `grant take-over` は、管理者が権利を引き取る、WMHだけの操作。
- `backup restore` の返事の `numbers` は、すべての対象で番号を引き継げたら `carried`、一つでも飛ばしたら `skipped`。`previous_place` は、戻す前の内容の控え。読めなかったときは、移したファイルのフォルダ。DBのファイルがなければ `null`。`complete` は、控えの後に厳しくした公開範囲と、消した本文を当て直すのに要る記録が、そろっていたか。偽になるのは、`accept_loss` を付けたときだけ。
- `backup restore` の `--dry-run` では、戻すまで決まらない `position` と `previous_place` を `null` にする。今のDBが読めるかを `database`（`readable`、`broken`、`missing`）に示し、戻すと前の位置が使えなくなるので `resync` を真にする。この二つは、試したときだけ付く。例は `backup-restore.tried`、`backup-restore.tried-broken`。もう済んだ操作のIDを、そのときと同じ入力で渡して試すと、最初の返事を返す。`position` が入っていれば、済んでいる。入力が違えば（`accept_loss` だけでも）`op_mismatch` で断る。
- `redact` で消せるのは、管理者と、その文章を書いた人。
- `redact` の返事の `outside` の `kind` は、`backup_copy`（ほかの場所の控え）、`export`（書き出したファイル）、`broken`（壊れて移したDB）。
- 「公開範囲」は `ai`、`external`、`derived_from`。後から変えるときは `visibility` を使う。`derived_from` には内容の元を並べ、ほかの製品の参照には、その値も一緒に渡す。
- `visibility` の `linked` は、結んだ記録にも当てはめるか。省くと、人の判断で厳しくするときは真、ほかは偽。エージェントが自分の判断で真にすると、`needs_person` で断る。省いたときは、新しく送れなくなった分だけを当てはめ、真と書いたときは、指定した値で送れない分のすべてを当てはめる。緩めるときに真と書くと、緩められない対象が一つでもあれば、全体を断る。元にした記録には、`linked` に関係なく、新しく送れなくなった分が伝わる。
- `visibility` で、操作の前から自分に送れなかったものも一緒に変わったときは、参照を示さず、件数だけを `more.withheld` に示す。この操作で新しく送れなくなったものは、参照を返す。`--dry-run` でも、同じ操作IDの再送でも、同じ数になる。ほかの変更の操作では示さない。
- `export` の書き出し先に、もうファイルかフォルダがあるときは、`invalid_input` で断り、`missing` に `to` を示す。別の名前を渡せば通る。ほかの場所に書く控えは、名前に番号が入るので、重ならない。
- `evidence`、`targets`、`inputs` に使う参照は、約束の2章のとおり版が要る。報告はIDだけでよい。
- `right` の `own-results` は、「自分の結果を受け入れてよい」という許可。ほかの権利と違い、さらに任せることはできない。

### 権利

任せる権利は、対象ごとに効く。親子や関連の先には広がらない。広がるのは、親と一緒に子も中止することと、`answer` だけ。

| 権利 | 対象 | できること |
|---|---|---|
| `manage` | 目標 | 定義、題、Projectを直す。`goal start`、`goal require`、`goal abandon`、中止からの `goal reopen`。公開範囲を厳しくする。`link` |
| `manage` | 作業 | 定義、題、Projectを直す。`task ready`、`task cancel`、`task reopen`。公開範囲を厳しくする。`link` |
| `manage` | 文書 | `doc revise`（状態とProjectも）。公開範囲を厳しくする。`link` |
| `plan` | 目標 | 作業を結んで起票する。担当を決める。`goal assess` |
| `plan` | 作業 | 子を結んで起票する。担当を決める。`task depend`、`task wait`、`run settle`、`artifact integrated` |
| `accept` | 作業 | `task accept`、`task return`、`task correct`、`artifact integrated` |
| `achieve` | 目標 | `goal assess`、`goal achieve`、達成からの `goal reopen` |
| `answer` | 目標、作業 | 任せた人に宛てられた、その対象か下の作業に結んだ「決める問い」の確定、保留、再開。その問いの `link` |

決定権者（初めは依頼者）は、`manage`、`plan`、`accept`、`achieve` をすべて持つ。`answer` は、問いの宛先が任せる。

| 迷う所 | 答え |
|---|---|
| 目標の担当は、目標に結んで起票できるか | できない。目標の `plan` が要る。担当としてできるのは `goal assess` だけ。結ばない起票は、自動処理のほかは誰でもできる |
| 目標の `plan` があれば、作業を依頼できる状態にできるか | できない。その作業の `manage` が要る |
| 起票と一緒に `ready` か `start` にできるのは | 依頼者本人か、依頼者の判断を代理で記録するエージェント |
| 起票した人は、何もできないのか | 下書きと候補の間は、内容と担当を直し、中止できる |
| 作業の担当ができることは | 引き受け、実行、報告、`run settle`、`task wait`、`artifact integrated`、自分が担当から外れること |
| 今ある作業を目標に結ぶ、外すには | 作業と目標の、両方の `plan` |
| 親に結ぶ、親から外すには | 結ぶには、作業の `manage` と親の `plan`。外すには、親の `plan` |
| 担当を替えるには | `plan`。`manage` だけではできない |
| `accept` があれば、自分の結果を受け入れられるか | エージェントは、別に許可（`own-results`）が要る |
| 任された権利を、さらに任せられるか | `may_delegate` を付けて任されたときだけ |

## 5　断る例

- `refs` には、断る原因になった対象を示す。原因が渡された対象そのもので、一つに決まるなら、それを示す。対象がないとき、読む相手に送れないときも、渡された参照を示す。送れないときは、版を省く。
- 空になるのは、次のとき。対象を渡さない操作と `redact`。入力の形、秘密らしい文字列、操作する人と読む相手の渡し方のために、対象を見る前に断るとき。妨げになっている別の対象が、すべて読む相手に送れないとき。


| 記号 | 例 | 触れる決まり |
|---|---|---|
| `invalid_input` | `grant-give.on-behalf-misplaced`、`task-add.no-title`、`task-add.person-by-env`、`task-add.no-actor` | — |
| `not_found` | `task-take.unknown` | — |
| `withheld` | `task-take.withheld`、`task-depend.withheld` | WMH-17 |
| `not_permitted` | `task-accept.not-permitted`、`task-accept.own-result`、`grant-give.own-results-refused`、`goal-achieve.automation`、`question-conclude.asker`、`task-add.other-actor`、`show.other-reader` | WMH-8、21、22、23、40 |
| `needs_person` | `grant-take-over.by-agent`、`visibility.agent-reaches-links`、`question-conclude.person-only`、`visibility.agent-loosens`、`export.by-agent`、`backup-create.to-by-agent`、`backup-restore.by-agent`、`review.by-proxy` | WMH-25、26、41 |
| `blocked` | `task-ready.missing`、`task-accept.old-version`、`task-accept.children`、`task-cancel.running`、`run-start.waiting`、`task-depend.cancelled`、`task-edit.cycle`、`goal-achieve.unmet`、`doc-add.secret`、`actor-edit.last-admin`、`backup-restore.cannot-reapply`、`init.other-place`、`redact.count-needed` | WMH-1、2、4、5、6、15、16、18、24、27、28、37 |
| `conflict` | `task-accept.conflict`、`question-conclude.target-changed`、`run-report.version-changed` | WMH-1、11 |
| `op_mismatch` | `run-start.op-mismatch`、`redact.op-mismatch` | WMH-10 |
| `resync` | `changes.resync` | — |
| `busy`、`unavailable`、`internal`、`unsupported` | `task-add.busy`、`resolve.unavailable`、`task-add.value-file-unreadable`、`resolve.internal`、`list.unsupported`、`resolve.newer-database` | WMH-33、38 |
