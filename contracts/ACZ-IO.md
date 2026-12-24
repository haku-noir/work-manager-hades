# ACZの入出力の形と例

`COMMON-CONTRACT.md`（0.9）6章にある、ほかの製品に使わせるACZの操作について、渡すものと返すものを決める。作りは、WMHの `wmh-io/` とそろえる。

## 1　ファイル

| 場所 | 内容 |
|---|---|
| `acz-io/acz.schema.json` | 形の定義（JSON Schema） |
| `acz-io/ops.json` | 操作の一覧と、断る記号と終了コードの対応 |
| `acz-io/examples/*.json` | 例33件。一つのファイルに一回の呼び出し |
| `acz-io/check.py` | 例が形と約束に合うかを確かめる。標準のPythonだけで動く |
| `acz-io/make.py` | 上の3つを作る |

例は、WMHの例と同じ架空の「写真整理アプリ」の場面から作り、Thread、Actor、Taskの番号もそろえた。どの例も、同じ状態から一回だけ呼んだ結果を表す。

## 2　操作

`redact` のほかは読むだけで、サーバーが止まっていても答える。読む相手は `--for` か `ACZ_FOR` で示す。省くと `ai`（すべてのプロバイダに送れるものだけ）になる。`ACZ_FOR` で渡された相手を、`--for` で別の相手に替える呼び出しは断る（例 `thread-read.reader-changed`）。`ai` に狭めることはできる。

| 操作 | 引数と主な指定 | `data` |
|---|---|---|
| `resolve` | 参照を50件まで | `items` |
| `thread read <参照>` | `#turn=12`、`#turn=12-15`、箇所なし。`--limit`（Turnの数）、`--after` | `ref`、`status`、`title`、`turns` |
| `changes` | `--after`、`--type`、`--wait`、`--limit`（初めは200件）。`--after` を省くと、今の位置だけを返す | `position`、`items` |
| `redact` | `--match -`（文字列は標準入力から）、`--dry-run`、`--count`、`--reason`、`--as` | `found`、`erased`、`pending`、`backups_erased`、`outside` |

### 決め足したこと

- **値**：`#turn` を付けた参照の値は、そのTurnの値。Threadだけの参照の値は、全部のTurnを合わせた値で、最も厳しい。題と要点も同じ値に従う。
- **送れないTurn**は、番号と `withheld` だけを返す。前後の番号がずれないようにするため。全部が送れなければ `withheld` で断る。
- **発言**は、利用者、エージェント、ほかのThread、ACZの4種。ほかのThreadからの依頼には、送り手のTurnとメッセージの参照を付ける。ツールの呼び出しと結果は含まない。
- **伏せた文字列**は `[伏せた値]` に置き換え、数を `masked` に示す。人が読むときも同じ。
- **取り消したTurn**は、読めるが `undone` と示す。範囲に一つでもあれば、全体も `undone` とする。
- **削除したThreadと、控えから戻して失われたTurn**は `lost`。題と値を返さない。値も一緒に失われ、今の値を返すと、送れなかったものが「送ってよい」に見えるため。使う側は、前に確かめた値を使う。
- 番号は使い回さず、戻した後のTurnは、前の番号より大きくなる。戻す前のDBが読めないときは、大きく飛ぶことがある。
- `version` と `current_version` は、いつも `null`。`changed` は、いつも `false`。
- `actor` は、そのThreadの担当。担当がなければ `null`。
- `workspace` は、名前だけを返す。フォルダの場所は返さない。
- 一度に返すのは、Turnの単位で256 KBまで。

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
| `visibility` | 値が変わった。`first_turn` に、変わった最初のTurnの番号を示す。それより前のTurnは変わっていない |
| `redacted` | 利用者が文章を消した。`first_turn` に、消した最初のTurnの番号を示す。同じ文章は後のTurnにもあり得るので、写しを持つ側は、`first_turn` 以降のTurnから写したものを見直す |
| `lost` | Threadを削除した |

元の資料が厳しくなって自動で変わったものの `actor` は、WMHにつないでいるときはACZの自動処理の担当、つないでいないときは `null`。人かエージェントが変えたものには、その人を入れる。担当は、名前ではなく、参照と種別（`automation`）で見分ける。

Threadには発端がないので、`source` はいつも `null`。

`position` は、返した所までの位置。上限で切れたら、`more.limited` が0になるまで、`more.next` を `--after` に渡して続ける。

### `redact`

- 形はWMHとそろえる。`outside` の種類に、プロバイダ側に残った会話（`provider_history`）と、作業フォルダのファイル（`workspace_file`）を加えた。
- `found` の `field` は、見つけた所。会話の中は `title` `input` `utterance` `tool_result` `note` `message` `handover` `attachment`。ほかに、`approval`（許可で尋ねた内容と答え）、`outside`（WMHとKBPへ送った操作の内容と結果）、`notice`（知らせ）、`instructions`（Profileと共通の指示）、`setting`（設定）、`reason`（終わった理由、消した理由）。会話に属さないものは、`ref` が `null` になる。
- 利用者本人だけが行える。エージェントからは `needs_person` で断る。
- 短い文字列では、一覧で見た件数を `--count` で渡す（約束の3章）。渡さなければ `blocked` で断る。例は `redact.count-needed`。
- `pending` が真なら、まだ消し切れていない所がある。次の操作のときにやり直す。

### `warnings` の記号

`backup_failed`、`backup_note_failed`、`backup_note_restarted`、`restore_may_miss`、`revoke_secret`、`value_file_failed` は、WMHと同じ意味で使う。

### 使う側へのお願い

- 自分の仕事で読むときは、エージェントから引き継いだ `ACZ_FOR`、`ACZ_AI`、`ACZ_TOKEN` を外してから呼ぶ。
- 値は、Turnごとに覚える。Threadだけの参照の値を、中身の値の代わりにしない。
- 始めに全体を読むときは、先に `changes` で位置を取り、その位置から続ける。
