"""束の写しを作る（copy）、写しが原本と同じかを確かめる（verify）。使い方は README.md。"""
import argparse
import hashlib
import io
import json
import os
import shutil
import subprocess
import sys
import tarfile
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
MANIFEST = "copied.json"


class Stop(Exception):
    pass


def digest(data):
    """照合値。改行はLFにそろえて計算する。リンクは先を読まず、リンクであるとだけ記す。"""
    if data is None:
        return "link"
    return hashlib.sha256(data.replace(b"\r\n", b"\n")).hexdigest()


def linked(path):
    return os.path.islink(path) or os.path.isjunction(path)


def files(folder, caches=False):
    """フォルダの中のファイルとリンクを {相対の名前: 中身} で返す。リンクの中身は None。
    __pycache__ は caches のときだけ見る。読めないフォルダがあれば止まる。"""
    def fail(error):
        raise error

    found = {}
    for top, folders, names in os.walk(folder, onerror=fail):
        if not caches:
            folders[:] = [f for f in folders if f != "__pycache__"]
        links = [f for f in folders if linked(os.path.join(top, f))]
        folders[:] = [f for f in folders if f not in links]
        for name in names + links:
            path = os.path.join(top, name)
            data = None
            if not linked(path):
                with open(path, "rb") as fh:
                    data = fh.read()
            found[os.path.relpath(path, folder).replace(os.sep, "/")] = data
    return found


def differences(expected, actual):
    """{名前: 照合値} どうしを比べ、(違いの種類, 名前) を返す。"""
    return ([("変わった", n) for n in sorted(set(expected) & set(actual)) if expected[n] != actual[n]]
            + [("足りない", n) for n in sorted(set(expected) - set(actual))]
            + [("余分", n) for n in sorted(set(actual) - set(expected))])


def checked(folder, strict=False):
    """写しを copied.json と比べ、(番号, ファイル数, 違い) を返す。写しでなければ None。
    __pycache__ は見ない。strict のときは、その中の .pyc だけを見ない。"""
    actual = {n: b for n, b in files(folder, caches=strict).items()  # リンク（b が None）は、名前が .pyc でも残す
              if b is None or not (n.endswith(".pyc") and n.split("/")[-2:-1] == ["__pycache__"])}
    manifest = actual.pop(MANIFEST, None)
    if manifest is None:
        return None
    try:
        data = json.loads(manifest)
        number, expected = data["bundle"], dict(data["files"])
    except (ValueError, KeyError, TypeError):
        raise Stop("%s が読めません" % MANIFEST)
    found = differences(expected, {n: digest(b) for n, b in actual.items()})
    if "bundle.json" in actual:
        try:
            inside = json.loads(actual["bundle.json"])["bundle"]
        except (ValueError, KeyError, TypeError):
            inside = None
        if inside != number:
            found.append(("番号が違う", "copied.json は %s、bundle.json は %s" % (number, inside)))
    return number, len(expected), found


def git(*args):
    done = subprocess.run(["git", "-C", HERE, "-c", "core.autocrlf=false", *args], capture_output=True)
    if done.returncode:
        raise Stop("git %s が失敗しました: %s" % (args[0], done.stderr.decode("utf-8", "replace").strip()))
    return done.stdout


def tagged(number):
    """タグ contracts-<番号> の、このフォルダの中身。タグがなければ None。"""
    tag = "refs/tags/contracts-" + number
    if not git("for-each-ref", tag):
        return None
    listed = set(git("ls-tree", "-r", "-z", "--name-only", tag).decode("utf-8").split("\0")[:-1])
    with tarfile.open(fileobj=io.BytesIO(git("archive", "--format=tar", tag))) as tar:
        source = {m.name: tar.extractfile(m).read() for m in tar.getmembers() if m.isfile()}
    if set(source) != listed:  # export-ignore やリンクは、黙って抜ける
        raise Stop("%s の書き出しが、Gitの一覧と一致しません: %s" % (tag, "、".join(sorted(set(source) ^ listed))))
    return source


def release(number):
    source = tagged(number)
    if source is None:
        raise Stop("タグがありません: contracts-" + number)
    if MANIFEST in source:
        raise Stop("contracts-%s に %s という名前があるので、写せません" % (number, MANIFEST))
    if "bundle.py" not in source:
        raise Stop("contracts-%s には bundle.py がなく、写せません" % number)
    inside = json.loads(source["bundle.json"])["bundle"]
    if inside != number:
        raise Stop("タグ contracts-%s の中の番号が %s です。番号を上げてからタグを付けてください" % (number, inside))
    return source


def require_untouched(target):
    """置き換えてよいのは、手の入っていない写しと、空のフォルダだけ。"""
    if linked(target):
        raise Stop("写す先がリンクかジャンクションです")
    if not os.path.exists(target):
        return
    if not os.path.isdir(target):
        raise Stop("写す先がフォルダではありません")
    found = checked(target, strict=True)
    reason = "前の写しに手が入っている" if found else "写しではないファイルがある"
    bad = found[2] if found else [("余分", n) for n in sorted(files(target, caches=True))]
    if bad:
        raise Stop("\n".join([reason + "ので、何も書きません"] + ["%s: %s" % d for d in bad]))


def copy(number, to):
    source, target = release(number), os.path.abspath(to)
    require_untouched(target)
    parent = os.path.dirname(target)
    os.makedirs(parent, exist_ok=True)
    work = tempfile.mkdtemp(prefix=".bundle-", dir=parent)
    new, old = os.path.join(work, "new"), os.path.join(work, "old")
    aside = False  # 前の写しを old へよけて、まだ決着していない。この間は消さない
    try:
        manifest = {"bundle": number, "files": {n: digest(source[n]) for n in sorted(source)}}
        text = json.dumps(manifest, ensure_ascii=False, indent=1) + "\n"
        for name, data in {**source, MANIFEST: text.encode("utf-8")}.items():
            path = os.path.join(new, *name.split("/"))
            os.makedirs(os.path.dirname(path), exist_ok=True)
            with open(path, "wb") as fh:
                fh.write(data)
        bad = checked(new)[2]
        if bad:
            raise Stop("\n".join(["組み立てた写しが確かめを通りません"] + ["%s: %s" % d for d in bad]))
        # 組み立てて確かめてから入れ替える。置けなければ、前の写しを戻す。
        if os.path.exists(target):
            aside = True  # よけている途中で止められても、守る
            try:
                os.rename(target, old)
            except OSError:
                aside = False  # 動いていない
                raise
            require_untouched(old)  # 前に確かめた後で、足されたものがないか
        os.rename(new, target)
        aside = False
    except BaseException:
        if aside:
            os.rename(old, target)
            aside = False
        raise
    finally:
        if aside:
            print("前の写しを元の場所へ戻せていません。次の場所は消さずに残します:\n" + old, file=sys.stderr)
        else:
            shutil.rmtree(work, ignore_errors=True)
    print("写しました: %s（%d ファイル）" % (number, len(source)))


def verify():
    found = checked(HERE)
    if found is None:
        print("ここは写しではありません（%s がありません）" % MANIFEST)
        return 2
    number, count, bad = found
    for d in bad:
        print("%s: %s" % d)
    print("写し %s と違います" % number if bad else "写し %s のとおりです（%d ファイル）" % (number, count))
    return 1 if bad else 0


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    make = commands.add_parser("copy", help="タグの中身から写しを作る")
    make.add_argument("--bundle", required=True, help="束の番号")
    make.add_argument("--to", required=True, help="写す先のフォルダ")
    commands.add_parser("verify", help="この写しが原本と同じかを確かめる")
    args = parser.parse_args()
    try:
        if args.command == "verify":
            return verify()
        copy(args.bundle, args.to)
        return 0
    except (Stop, OSError) as error:
        print(error, file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())
