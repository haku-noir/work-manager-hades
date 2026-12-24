# ビルド、試験、検査

## 要るもの

- rustup。Rustの版と、足すターゲットは `rust-toolchain.toml` で決まる。
- Cのコンパイラ。SQLiteは同梱のものをビルドする（WindowsではMSVCのビルドツール）。
- Python 3。標準のライブラリだけを使う。

## 流し方

どれも、リポジトリの根元で流す。

| すること | 命令 |
|---|---|
| ビルド | `cargo build` |
| 試験 | `cargo test` |
| 長く流す試験 | `cargo test -p wmh-rules --lib -- --ignored everything`、`cargo test -p wmh-store --test same_as_rules -- --ignored everything` |
| 同時の操作を長く流す試験 | `cargo test -p wmh --test together -- --ignored --nocapture`。環境変数 `WMH_TOGETHER_ROUNDS`（回数）、`WMH_TOGETHER_AT_ONCE`（同時に動かす数）、`WMH_TOGETHER_SEED`（種）で変えられる |
| 検査の全部 | `python -I -B tools/check.py` |

`tools/check.py` は次を順に流し、一つでも失敗したら終了コード1で終わる。

1. `cargo fmt --check`
2. `cargo clippy --all-targets -- -D warnings`
3. `cargo test`
4. 約束の写しが変わっていないかの確かめ（`contracts/bundle.py verify`）と、入出力の例の確かめ（`contracts/wmh-io/check.py`、`test_check.py`）。`contracts/` は `integration-guardian-kronos` の写しなので、ここでは直さない
5. `wmh-rules` の文字と依存の確かめ
6. `wmh-rules` を、`std` のない `x86_64-unknown-none` でビルド
7. `docs/detail.md` の9章の決まりごとに、確かめたもの（モデルの性質、試験、前提）が付いているか
8. 全部のcrateのライセンスの記載
9. 検査の道具の試験（`tools/test_check.py`）

どの決まりを何で確かめたかの表は、`python -I -B tools/check.py rules` で見られる。試験は、名前の先頭に決まりの番号を付けると、表に載る（`wmh_1_11_…` はWMH-1とWMH-11）。

すべての操作を混ぜた無作為の列は、短いものを `cargo test` で、長いものを上の命令で流す。`tools/check.py` は、長いものを流さない。状態、権利、公開範囲の決まりか、表を変えたときは、長いものも流す。

本物の `wmh` を、別々のプロセスとして同時に動かす試験（`crates/wmh/tests/together.rs`）も、同じに分ける。鍵、控え、戻す操作、消す操作の作りを変えたときは、長いものも流す。終わりには、`tests/common/always.rs` が、DBの行だけから、9章の決まりを番号ごとに確かめる。

## 部品

| crate | 内容 |
|---|---|
| `wmh-rules` | 判断の規則 |
| `wmh-store` | 保存と読み出し、控えと復元 |
| `wmh` | コマンド `wmh` |

- `wmh-rules` の `lib.rs` の先頭には、`#![no_std]` と `#![forbid(unsafe_code)]` を条件なしで置く。
- `wmh-rules` で `std` を取り込めるのは試験のときだけで、書き方は `#[cfg(test)] extern crate std;` に限る。`env!`、`option_env!`、`include!`、`include_str!`、`include_bytes!`、`#[path` は使わない。ただし、試験データを読む `include_str!` は、`#[cfg(test)] mod tests;` で取り込む `tests.rs` と `tests/` の下でだけ使える。
- `wmh-rules` の `src/tests/world.rs` は、メモリの上の世界と、無作為の操作の列。公開している名前だけを使い、`use wmh_rules::…` で書く。ほかのcrateの試験は、`#[path]` でこのファイルを読み込み、同じ列を流して比べる（例は `crates/wmh-rules/tests/shared_world.rs`）。そのための `#[cfg(test)] extern crate self as wmh_rules;` は、`lib.rs` にだけ置く。
- `src/tests/always.rs` は、`docs/detail.md` の9章のうち、いつも成り立つはずの決まりを、当てた後の行だけから番号ごとに確かめる。どの無作為の列でも、通った操作のたびに呼ぶ。
- 文字の検査とビルドは、うっかり入る形を止めるもので、わざと抜ける書き方のすべては防がない。
- `wmh-rules` で対象を読むときは、必ず `view::find` を通す。頼んだものと違う対象が返ったら、そこで止めるため。`View::object` を直接呼ぶ書き方は、`crates/wmh-rules/clippy.toml` で禁じている。
- `wmh-rules` の依存を足すときは、DB、時刻、ファイル、環境変数に触れないことを確かめ、`tools/check.py` の `RULES_DEPENDENCIES` に足す。試験だけで使うものは `[dev-dependencies]` に書き、`RULES_TEST_DEPENDENCIES` に足す。
- 同梱するSQLiteの作り方は、`.cargo/config.toml` で決める。リポジトリの外からビルドすると、この設定は効かない。
- crateや依存を足すときは、ライセンスがApache-2.0と両立することを確かめる。
- 最初の配布までは、開発中のDBを引き継がない。表を変えても、DBの形の版は1のままにする。
- 試験のデータは架空にし、一時フォルダにだけ作って、終わりに消す。

## コミットしてはいけないものの検査

絶対パス、鍵、メールアドレスなどを、コミットの前に `repo-guard` で調べる。使い始めに、一度だけ入れる。

```sh
cargo run --manifest-path tools/repo-guard/Cargo.toml -- install --words <語の一覧>
```

`main` に取り込む前には、必ず全部の履歴を調べる。

```sh
cargo run --manifest-path tools/repo-guard/Cargo.toml -- history
```

命令と設定の意味は [tools/repo-guard/README.md](../tools/repo-guard/README.md) にある。
