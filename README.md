# Work Manager Hades（WMH）

[English](README.en.md)

目標、問い、作業、実行、判断と、その経緯を管理するコマンドのツールです。人だけでも、AIエージェントと一緒でも使えます。担当や方法が替わっても、今の約束と、そこに至った理由をたどれるようにします。

**開発中です。まだ使えません。**

## できるようにすること

- 目標、問い、作業を起票し、依頼、実行、報告、受入、達成までを管理する。
- 誰が決められるかを、対象ごとに任せる。任されていない操作は止まる。
- 決定、報告、検討の文書を、すべての版と一緒に残し、日本語で探す。
- 「どのAIのプロバイダに送ってよいか」を記録ごとに持ち、それを元にした記録へ引き継ぐ。
- 誤って書いた秘密を、控えの中まで消す。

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
| [docs/develop.md](docs/develop.md) | ビルド、試験、検査の流し方 |

## ほかの製品

単独で使えます。エージェントを動かす Agent Commander Zeus、知識を管理する Knowledge Broker Poseidon とつなぐこともできます。

## ライセンス

Apache License 2.0。著作権者は haku-noir です。
