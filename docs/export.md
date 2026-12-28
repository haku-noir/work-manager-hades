# 書き出したファイルの形

`wmh export` は、WMHの内容のすべてを、一つのファイルに書き出す。このファイルと、この文書だけで、WMHもDBも使わずに内容を読める。

- UTF-8で、1行に1件のJSON。改行は `\n`。どの行も、種類を `type` に持つ。
- 値がない項目は、省かずに `null` にする。
- 公開範囲によらず、すべての本文が入る。扱いに気を付ける。
- 本文を消しても、書き出したファイルからは消えない。場所と日時は `redact` の返事の `outside` に出るので、人が消す。

## 初めと終わりの行

初めの行は `export`、終わりの行は `end`。`end` がないか、`lines` が合わなければ、途中で切れている。

| 種類 | 項目 | 内容 |
|---|---|---|
| `export` | `format` | この形の版。今は1。項目の意味か名前が変わると増える |
| | `schema`、`position` | DBの形の版と、履歴の位置 |
| | `objects` | 対象（`actor`、`project`、`goal`、`question`、`task`、`run`、`report`、`artifact`、`doc`）の数 |
| | `at`、`by`、`op` | 書き出した時刻、人、操作のID |
| `end` | `lines` | 初めと終わりを含めた、行の数 |

## 項目の読み方

- **文章**：下の表で `*` を付けた項目は、文章のID。本文は、同じ `id` を持つ `text` の行にある。人が書いた文字は、題から理由まで、すべて `text` にある。
- **対象**：値が `wmh:種類/ID` の項目は、対象を指す。対象の行は、自分の参照を `ref` に持つ。
- **参照**：根拠、資料、発端などは `ref` の種類の行にあり、`to` に、指す先の全体が文字で入る。ほかの行の `ref`（対象の行を除く）、`source`、`integrated` は、その行の `id`。
- **操作**：`op`、`ended_op`、`made_op`、`updated_op`、`returned_op` は操作のID。誰が、いつ行ったかは、同じ `op` を持つ `op` の行にある。`ended_op` があれば、外したか、取り消したか、終えたもの。`updated_op` は、最後に内容を変えた操作。子が増えたか減っただけの親などは、`rev` だけが増え、`updated_op` は変わらない。
- **公開範囲**：`ai` は、`all`（初めの値）と `except`（プロバイダごとの値）で、値は `allow` か `deny`。`external` は `none`、`limited`、`public` のどれか。`text` の行では、文章だけの値があるときに入り、なければ、`of` の対象の値に従う。
- **版**：`version` は版の番号。目標と作業では、まだ版になっていない下書きを0とする。対象の行の `version` は今の版、`used` は、使った番号の上限。
- **並び**：`no` の順。条件は、IDと改訂（`revision`）の組で指す。
- 時刻は、UTCのRFC 3339で、ミリ秒まで書く。
- 状態と、決まった名前の意味は [detail.md](detail.md) の3章から7章にある。

履歴（`event`）の `from` と `to` は、値の種類を名前に持つ。

| 形 | 内容 |
|---|---|
| `{"state": …}` | 状態 |
| `{"version": …}` | 版 |
| `{"text": …}` | 文章のID |
| `{"ref": …}` | 対象への参照 |
| `{"ai": …, "external": …}` | 公開範囲 |
| `{"flag": …}` | 真偽 |
| `{"record": …}` | 権利、許可、参照の行のID |

## 種類

### 文章、参照、操作、履歴

| 種類 | 内容 | 項目 |
|---|---|---|
| `text` | 文章。`of` の対象の、`field` に書いたもの。`erasures` は、本文を消した回数。消した所は［消去］になっている | `id` `of` `field` `text` `ai` `external` `erasures` `op` |
| `ref` | 参照。`of` の対象から `to` を指す。`path`、`spot`、`whole` は、`to` の中の、人が書いた文字 | `id` `of` `role` `to` `path`\* `spot`\* `whole`\* `op` `ended_op` |
| `op` | 操作。`by` が行い、`decided_by` が判断した。`no` の順に記録した | `no` `op` `by` `decided_by` `channel` `source` `at` |
| `event` | 履歴。`of` の対象に起きたこと。`no` の順に記録した。本文を消した記録は、`kind` が `redacted`。控えから戻して対象が失われていれば、`of` の対象の行はない。そのときの `visibility` は、前後の値（`from`、`to`）も `null` | `no` `kind` `of` `version` `field` `from` `to` `reason`\* `op` |

### 人とProject

| 種類 | 内容 | 項目 |
|---|---|---|
| `actor` | 人、エージェント、自動処理 | `ref` `kind` `name`\* `admin` `state` `rev` `made_op` `updated_op` |
| `project` | Project | `ref` `title`\* `summary`\* `parent` `state` `rev` `ai` `external` `made_op` `updated_op` |
| `project_link` | Projectに入れた対象 | `project` `on` `op` |

### 目標

| 種類 | 内容 | 項目 |
|---|---|---|
| `goal` | 目標 | `ref` `state` `assignee` `title`\* `summary`\* `version` `used` `requester` `owner` `rev` `ai` `external` `made_op` `updated_op` |
| `goal_version` | 目標の版 | `goal` `version` `outcome`\* `scope`\* `out_of_scope`\* `op` |
| `goal_version_criterion` | 版の達成条件の並び | `goal` `version` `no` `criterion` `revision` |
| `criterion` | 達成条件の改訂 | `id` `revision` `goal` `text`\* `op` |
| `goal_requirement` | 条件に必要な、子の目標 | `goal` `criterion` `revision` `no` `child` |
| `assessment` | 条件の評価 | `no` `id` `goal` `criterion` `revision` `result` `note`\* `op` |
| `assessment_evidence` | 評価の根拠。報告なら、そのときの受入（`acceptance`）も持つ | `assessment` `goal` `no` `ref` `acceptance` |
| `assessment_child` | 評価したときの、子の目標の達成 | `assessment` `criterion` `revision` `no` `child` `achievement` |
| `achievement` | 達成 | `id` `goal` `version` `note`\* `op` `ended_op` `end_reason`\* |

### 問い

| 種類 | 内容 | 項目 |
|---|---|---|
| `question_group` | まとめて起票した問いの組 | `id` `title`\* `op` |
| `question` | 問い。`to` は宛先、`group` は組のID | `ref` `kind` `to` `group` `state` `person_only` `deferred_until`\* `title`\* `summary`\* `version` `used` `requester` `owner` `rev` `ai` `external` `made_op` `updated_op` |
| `question_version` | 問いの版。`recommended` は、選択肢の `no` | `question` `version` `text`\* `recommended` `recommended_reason`\* `op` |
| `question_option` | 選択肢 | `question` `version` `no` `label`\* `text`\* |
| `question_target` | 版の対象の並び | `question` `version` `no` `ref` |
| `question_link` | 問いを結んだ目標か作業 | `question` `on` `op` |
| `answer` | 回答か、質問返し | `no` `id` `question` `version` `kind` `text`\* `op` |
| `answer_evidence` | 回答の根拠 | `answer` `question` `no` `ref` |
| `conclusion` | 確定。`choice` は、選択肢の `no` | `id` `question` `version` `choice` `text`\* `scope`\* `for_old_target` `on_behalf_of` `op` |
| `conclusion_evidence` | 確定の根拠 | `conclusion` `question` `no` `ref` |

### 作業、実行、報告

| 種類 | 内容 | 項目 |
|---|---|---|
| `task` | 作業。`in_review` は、受入待ちの報告 | `ref` `state` `assignee` `parent` `in_review` `title`\* `summary`\* `version` `used` `requester` `owner` `rev` `ai` `external` `made_op` `updated_op` |
| `task_version` | 作業の版。下書きでない版で、`scope` がなければ、範囲は「目的のとおり」 | `task` `version` `purpose`\* `scope`\* `out_of_scope`\* `integrate_into`\* `op` |
| `condition` | 受入条件のIDと、初めて使った作業 | `id` `task` |
| `task_version_condition` | 版の受入条件の並び | `task` `version` `no` `condition` `text`\* |
| `task_input` | 版の、参照する資料の並び | `task` `version` `no` `ref` |
| `task_dependency` | 先に終える作業（`on`）と、その取り込み先 | `task` `on` `into`\* `op` |
| `task_goal` | 作業を結んだ目標 | `task` `goal` `op` |
| `task_wait` | 待つ理由。問いか、文章 | `id` `task` `question` `text`\* `blocks` `op` `ended_op` |
| `run` | 実行 | `ref` `task` `task_version` `executor` `state` `ended_at` `rev` `made_op` `updated_op` |
| `report` | 報告 | `ref` `task` `task_version` `run` `executor` `result` `summary`\* `body`\* `checked`\* `unchecked`\* `corrects` `state` `corrected_by` `rev` `ai` `external` `returned_op` `return_kind` `return_reason`\* `made_op` `updated_op` |
| `report_check` | 報告の、受入条件ごとの確かめ | `report` `task` `task_version` `condition` `result` `how`\* |
| `report_artifact` | 報告に挙げた、成果物の版 | `report` `no` `artifact` `version` |
| `acceptance` | 受入 | `id` `task` `task_version` `report` `report_version` `meets_current` `own_result` `by_entrusted` `note`\* `op` `ended_op` `end_reason`\* |

### 成果物と文書

| 種類 | 内容 | 項目 |
|---|---|---|
| `artifact` | 成果物 | `ref` `kind`\* `state` `title`\* `summary`\* `version` `used` `requester` `owner` `rev` `ai` `external` `made_op` `updated_op` |
| `artifact_version` | 成果物の版。`availability` は、足したときの値 | `artifact` `version` `place`\* `digest`\* `availability` `made_by` `op` |
| `artifact_made_from` | 版を作った元 | `artifact` `version` `no` `ref` |
| `integration` | 取り込みの記録。`integrated` は、取り込んだ後の版の参照 | `no` `artifact` `version` `into`\* `integrated` `op` |
| `doc` | 文書 | `ref` `state` `replaced_by` `title`\* `summary`\* `version` `used` `requester` `owner` `rev` `ai` `external` `made_op` `updated_op` |
| `doc_version` | 文書の版 | `doc` `version` `body`\* `note`\* `op` |

### 担当と権利

| 種類 | 内容 | 項目 |
|---|---|---|
| `assignment` | 担当の移り変わり。`on` は、目標か作業 | `no` `on` `to` `op` |
| `grant` | 任せた権利 | `id` `on` `power` `to` `may_delegate` `on_behalf_of` `op` `ended_op` `end_reason`\* |
| `own_result_permit` | 自分の結果を受け入れてよいという許可 | `id` `task` `to` `op` `ended_op` `end_reason`\* |
| `entrustment` | `from` が `to` に任せたことがある、という記録 | `no` `from` `to` `reason` `op` |
| `proxy_review` | 代わりに記録した判断と、本人の確かめ。`record` は、判断の行のID | `id` `decision` `of` `version` `record` `own_result` `op` `ended_op` `result` `end_reason`\* |

## 入らないもの

送り直しを見分けるための記録（操作IDごとの照合値と返事）と、控えと消去の片付けのための記録は、WMHの中だけで使うので入れない。
