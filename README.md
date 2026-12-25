# Work Manager Hades（WMH）

[English](README.en.md)

目標、問い、作業、実行、判断と、その経緯を管理するコマンドのツールです。人だけでも、AIエージェントと一緒でも使えます。担当や方法が替わっても、今の約束と、そこに至った理由をたどれるようにします。

配布しているものはありません。ビルドして使います。

## できること

- 目標、問い、作業を起票し、依頼、実行、報告、受入、達成までを管理する。
- 誰が決められるかを、対象ごとに任せる。任されていない操作は止まる。
- 決定、報告、検討の文書を、すべての版と一緒に残し、日本語で探す。
- 「どのAIのプロバイダに送ってよいか」を記録ごとに持ち、それを元にした記録へ引き継ぐ。
- 誤って書いた秘密を、控えの中まで消す。

## ビルド

要るもの：

- [rustup](https://rustup.rs/)。Rustの版は、`rust-toolchain.toml` で決まり、足りなければビルドのときに入ります。
- Cのコンパイラ。WindowsではVisual Studioのビルドツール（C++）、macOSではXcodeのコマンドラインツール、Linuxではgccかclang。

リポジトリの根元で流します。

```sh
cargo build
```

`target/debug/wmh`（Windowsでは `wmh.exe`）ができます。`PATH` の通った場所に写すか、そのパスで呼びます。下では `wmh` と書きます。

## 使い始める

### 記録を置く場所

決めなければ、OSごとの決まった場所に置きます。設定ファイル `cosmos.toml` には、記録の場所が書かれます。

| OS | 記録 | 設定ファイル |
|---|---|---|
| Windows | `%LOCALAPPDATA%\cosmos` | `%APPDATA%\cosmos` |
| macOS | `~/Library/Application Support/cosmos` | 同じ |
| Linux | `~/.local/share/cosmos` | `~/.config/cosmos` |

試すだけなら、環境変数で、記録と設定の**両方**を別の場所にします。どちらも絶対パスで書きます。`WMH_DATA` か `--data` だけでは、設定ファイルは決まった場所に作られます。作った場所は、`wmh init` の返事の「設定ファイル」に出ます。

```sh
export WMH_DATA="$HOME/wmh-try/data" WMH_CONFIG="$HOME/wmh-try/config"
```

PowerShellでは、次のように書きます。

```powershell
$env:WMH_DATA = "$HOME\wmh-try\data"; $env:WMH_CONFIG = "$HOME\wmh-try\config"
```

試し終えたら、このフォルダを消せば元に戻ります。

### 領域を作る

```sh
wmh init --admin-name 佐藤
```

`admin:` の後に出る `wmh:actor/…` が、自分のIDです。操作するときに `--as` で渡します。下の `<自分>` は、このIDに置き換えてください。忘れたら `wmh actor list` で見られます。

### 最初の作業

次の内容を、`task.json` という名前で、UTF-8で保存します。

```json
{
  "title": "使い方をつかむ",
  "purpose": "最初の作業を、受け入れるまで進める",
  "conditions": ["報告を受け入れた"],
  "assignee": "<自分>"
}
```

起票し、そのまま始めます。返事の `ref:` の後の `wmh:task/…` が、作業のIDです。

```sh
wmh task add --input task.json --start --as <自分>
wmh next --as <自分>
```

終わったら、報告します。

```sh
wmh run report <作業> --result succeeded --summary 一通り動かした --body 作業を起票し、始めて、報告した --as <自分>
```

報告は、受け入れを決める人の番になります。`inbox` で自分の番のものを見て、作業を開き、`report_in_review` の報告と、更新番号 `rev` を読んで、受け入れます。

```sh
wmh inbox --as <自分>
wmh show <作業> --as <自分>
wmh task accept <作業> --report <報告> --expect <更新番号> --as <自分>
```

作業が `done` になります。

### 控えを作る

```sh
wmh backup create --as <自分>
wmh backup verify <控え> --as <自分>
```

`<控え>` は、返事の `id` です。`wmh backup restore --backup <控え> --as <自分>` で、その時の内容に戻せます。`--dry-run` を付けると、戻さずに、何が変わるかだけを見られます。控えは、その日の最初の変更の前にも、自動で作られます。別の装置に置くときは、`backup create` に `--to <フォルダ>` を付けます。

## 使い方の調べ方

- `wmh --help` で、操作の一覧、作業と目標の流れ、共通の指定を、`wmh <操作> --help` で、渡せる項目、必ず要る項目、選べる値、JSONの形を見られます。
- 断られたときは、理由と、足りない項目の渡し方と、次にできることが出ます。引数の書き方が違うときは、どの指定が悪いかが、名前で出ます。
- 返事は、空の項目や細かい項目を省いた、読むための文です。すべての項目を見るには、`--json` を付けます。
- 何が変わるかを先に見るには、`--dry-run` を付けます。`init`、`backup create`、`export` では使えません。
- 一部のAIに送れないようにした記録は、読む相手を示さないと出ません。自分が読むときは、`--for human` を付けます。
- 日々の出発点は、`wmh next`（自分の作業）、`wmh inbox`（自分が答えるか、決めるもの）、`wmh list goal --assignee <自分>`（自分が進める目標）です。

## AIエージェントと使う

エージェントを、人と分けて登録します。

```sh
wmh actor add --name 実装担当 --kind agent --as <自分>
```

エージェントを動かす端末では、そのIDと、プロバイダの名前を環境変数で渡します。人のIDは、環境変数では渡せません。

```sh
export WMH_ACTOR=<エージェント> WMH_FOR=ai:claude
```

`--json` を付けると、決まった形のJSONが返ります。形は [contracts/WMH-IO.md](contracts/WMH-IO.md) にあります。

エージェントは、任された権利の範囲で操作します。権利は `wmh grant give` で任せます。自分の結果は、許しがなければ受け入れられません。

## 文書

| 場所 | 内容 |
|---|---|
| [docs/design.md](docs/design.md) | 考え方と範囲 |
| [docs/detail.md](docs/detail.md) | 詳細設計。状態、権利、公開範囲、守る決まり |
| [docs/export.md](docs/export.md) | 書き出したファイルの形 |
| [contracts/WMH-IO.md](contracts/WMH-IO.md) | コマンドの入出力の形。例は `contracts/wmh-io/examples/` |
| [contracts/COMMON-CONTRACT.md](contracts/COMMON-CONTRACT.md) | 3製品の間の約束 |
| [docs/reasons.md](docs/reasons.md) | 決めた理由 |
| [model/README.md](model/README.md) | 状態の決まりのモデル（TLA+） |
| [docs/develop.md](docs/develop.md) | 試験、検査の流し方 |

## ほかの製品

単独で使えます。エージェントを動かす Agent Commander Zeus、知識を管理する Knowledge Broker Poseidon とつなぐこともできます。

## ライセンス

Apache License 2.0。著作権者は haku-noir です。
