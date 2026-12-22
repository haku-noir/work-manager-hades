# repo-guard

コミットしてはいけないものを調べる道具です。調べるだけで、リポジトリは変えません（`install` を除く）。

## 使い方の決まり

**`main` に取り込む前と push の前に、必ず `history` を流します。** フックは飛ばせるため、フックだけに頼りません。

## 使い始め

```sh
cargo run --manifest-path tools/repo-guard/Cargo.toml -- install --words <語の一覧>
```

道具を共通の `.git` の中へ写し、`core.hooksPath=.githooks` と語の一覧の場所を Git の設定に書きます。
道具のソースを変えたら、同じ命令で入れ直します。写しと索引のソースが違う間、フックは止まります。

語の一覧はリポジトリの外に置きます（中は `install` が断ります）。UTF-8、1行に1語、`#` で始まる行は
注記です。NUL などの制御文字があるもの、UTF-8 でないもの、使える語がないものは、2で止まります。
`install` は、書いた設定が実際に効くことを読み返し、違えば2で止まります。

## 命令

| 命令 | 調べるもの |
|---|---|
| `staged` | 索引の全ファイルと、これからのコミットの作者・記録者 |
| `message <ファイル>` | コミット文の全部の行。`#` の行や区切り線の後ろも調べる |
| `tree [<コミット>]` | その時点の全ファイル（省くと `HEAD`） |
| `history` | すべての参照からたどれる全コミットのファイル、文、作者・記録者、タグ、参照名。親がたどれなければ2 |

終了コードは、0＝問題なし、1＝見つかった、2＝調べられなかった。

`git commit -v` の差分や、エディタの `#` の行に当たって止まったときは、`-v` を外すか文を直します。

`--without-words` は語の検査を、`--without-identity` は作者のアドレスの照合を省きます（CI 向け）。
省いたことは必ず表示します。

```sh
cargo run --manifest-path tools/repo-guard/Cargo.toml -- history --without-words --without-identity
```

`history` には、浅くない複製が必要です（GitHub Actions では `fetch-depth: 0`）。

## 設定（根の `repo-guard.toml`）

| 項目 | 意味 |
|---|---|
| `max_bytes` | 1ファイルの大きさの上限 |
| `extensions` / `files` | 入れてよい拡張子と、決まったファイル名 |
| `authors` | 作者・記録者に使ってよい名前 |
| `automation_emails` | 本文やコミット文で通す自動処理のアドレス（作者・記録者には使えない） |
| `[[exceptions]]` | `path` と `sha256` が合う1件だけ、種類・大きさ・UTF-8・NUL を免除する |

例外の1件も、パス、鍵、メール、語は読める範囲で調べます。リンク、サブモジュール、会話の記録、
SQLite の DB は免除しません。

`staged` と `message` は索引の設定、`tree` はそのコミットの設定、`history` は `HEAD` の設定を使います。
作者・記録者のアドレスは、Git の `user.email` と同じである必要があります。
`git@ホスト:組/名前` と `ssh://git@ホスト/…` の形の接続先は、メールとみなしません。

## ほかのリポジトリへ写す

1. `tools/repo-guard/` と `.githooks/` を、同じ場所へ写す。
2. 根に Cargo の workspace があれば `members` に足す。なければそのまま単独でビルドでき、
   `.gitignore` に `/tools/repo-guard/target/` を足す。
3. 根の `repo-guard.toml` を、そのリポジトリの種類と作者に合わせて作る。`Cargo.lock` と `guard.sh` も入れてよい名前に足す。
4. `.gitattributes` に `.githooks/* text eol=lf` を足す（`* text=auto eol=lf` があれば不要）。
5. `git add --chmod=+x .githooks/pre-commit .githooks/commit-msg` で実行権を付けて加える。
   Unix では作業ファイルにも `chmod +x .githooks/pre-commit .githooks/commit-msg` が要る。
6. 上の「使い始め」を行い、最初のコミットのあとに `tree` と `history` が 0 になることを確かめる。

## 調べないもの

- フックは `git commit --no-verify` で飛ばせます。`merge`、`rebase`、`cherry-pick` では
  一部か全部が動きません。
- `.githooks/` のないブランチや、`core.hooksPath` を別にした worktree では、フックは何も動きません。
- 圧縮や符号化（Base64、URL の `%` など）の中、複数の行にまたがる語は見つけません。
- 直前が英数字の Unix 形のパス（`-I` の直後、UNC の中など）は拾いません。
- ワ行の濁点（`ヷ` など）は、半角の形と合わせません。

## 誤って止まることがあるもの

- 高解像度の画像の名前（`@2x.png` が付くもの）は、メールとみなします。
- `/users` や `/home` で始まる Web の経路は、絶対パスとみなします。
- 引用符付きの `sessionId` キーと文字の値を持つだけの普通の JSON は、会話の記録とみなします。
- `history` は stash と notes も調べます。

とても大きいファイルは、上限を超えていても全部を読むため、メモリを使います。
