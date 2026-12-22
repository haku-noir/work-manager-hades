# repo-guard: 道具を探して動かす。pre-commit と commit-msg が読み込む。道具がなければ通さない。
common=$(git rev-parse --git-common-dir 2>/dev/null) || {
    echo "repo-guard: 調べられない: git rev-parse が失敗した" >&2
    exit 2
}
tool="$common/repo-guard/repo-guard"
if [ ! -x "$tool" ] && [ ! -x "$tool.exe" ]; then
    echo "repo-guard がありません。使い始め: cargo run --manifest-path tools/repo-guard/Cargo.toml -- install --words <語の一覧>" >&2
    exit 2
fi
exec "$tool" "$@" --installed
