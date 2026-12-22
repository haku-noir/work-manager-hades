# ビルド、試験、検査

## 要るもの

- rustup。Rustの版は `rust-toolchain.toml` で決まる。
- Cのコンパイラ。SQLiteは同梱のものをビルドする（WindowsではMSVCのビルドツール）。
- Python 3。標準のライブラリだけを使う。

## 流し方

どれも、リポジトリの根元で流す。

| すること | 命令 |
|---|---|
| ビルド | `cargo build` |
| 試験 | `cargo test` |
| 検査の全部 | `python -I -B tools/check.py` |

`tools/check.py` は次を順に流し、一つでも失敗したら終了コード1で終わる。

1. `cargo fmt --check`
2. `cargo clippy --all-targets -- -D warnings`
3. `cargo test`
4. 入出力の例の確かめ（`contracts/check.py`、`contracts/test_check.py`）
5. `wmh-rules` の確かめ
6. 全部のcrateのライセンスの記載
7. 検査の道具の試験（`tools/test_check.py`）

## 部品

| crate | 内容 |
|---|---|
| `wmh-rules` | 判断の規則 |
| `wmh-store` | 保存と読み出し、控えと復元 |
| `wmh` | コマンド `wmh` |

- `wmh-rules` は `no_std` で、`std` を取り込めるのは試験のときだけ。依存を足すときは、DB、時刻、ファイル、環境変数に触れないことを確かめ、`tools/check.py` の `RULES_DEPENDENCIES` に足す。
- crateや依存を足すときは、ライセンスがApache-2.0と両立することを確かめる。
- 試験のデータは架空にし、一時フォルダにだけ作って、終わりに消す。
