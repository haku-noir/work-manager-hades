"""check.py が誤りを見つけるかを、一時フォルダに作った架空のワークスペースで確かめる。
使い方: python -I -B tools/test_check.py"""
import contextlib
import io
import os
import sys
import tempfile
import unittest
from unittest import mock

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
sys.dont_write_bytecode = True
import check  # noqa: E402

WORKSPACE = '[workspace]\nmembers = ["crates/*"]\nresolver = "3"\n'
MANIFEST = '[package]\nname = "wmh-rules"\nversion = "0.1.0"\nedition = "2024"\nlicense = "Apache-2.0"\n'
LIB = "#![no_std]\nextern crate alloc;\n#[cfg(test)]\nextern crate std;\n"


class Workspace(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory(prefix="wmh-check-")
        self.addCleanup(folder.cleanup)
        self.root = folder.name
        self.write("Cargo.toml", WORKSPACE)
        self.write("crates/wmh-rules/Cargo.toml", MANIFEST)
        self.write("crates/wmh-rules/src/lib.rs", LIB)

    def write(self, path, text):
        path = os.path.join(self.root, path)
        os.makedirs(os.path.dirname(path), exist_ok=True)
        with open(path, "w", encoding="utf-8", newline="\n") as fh:
            fh.write(text)

    def found(self, word):
        """規則の部品の確かめが、word を含む誤りを一つだけ返す"""
        problems = check.rules_problems(self.root)
        self.assertEqual(len(problems), 1, problems)
        self.assertIn(word, problems[0])


class Rules(Workspace):
    def test_the_base_form_passes(self):
        self.assertEqual(check.rules_problems(self.root), [])
        self.assertEqual(check.license_problems(self.root), [])

    def test_the_repository_passes(self):
        self.assertEqual(check.rules_problems(check.ROOT), [])
        self.assertEqual(check.license_problems(check.ROOT), [])

    def test_no_std_is_required(self):
        for lib in [
            "",
            "// #![no_std]\n",
            "/*\n#![no_std]\n*/\n",
            'const A: &str = "\n#![no_std]\n";\n',
            "#![cfg_attr(not(test), no_std)]\n",
        ]:
            with self.subTest(lib=lib):
                self.write("crates/wmh-rules/src/lib.rs", lib)
                self.found("no_std")

    def test_std_is_only_for_tests(self):
        for path, text in [
            ("lib.rs", LIB + "extern crate std;\n"),
            ("lib.rs", LIB + 'const A: &str = "/*";\nextern crate std as s;\n'),
            ("lib.rs", LIB + "#[cfg(not(test))]\nextern crate std;\n"),
            ("inner/part.rs", "extern  crate\nstd;\n"),
        ]:
            with self.subTest(text=text):
                self.write("crates/wmh-rules/src/lib.rs", LIB)
                self.write("crates/wmh-rules/src/" + path, text)
                self.found("std を取り込んでいる")

    def test_dependencies_outside_the_list(self):
        for table in [
            "[dependencies]\nserde = \"1\"",
            "[dev-dependencies]\nserde = \"1\"",
            "[build-dependencies]\nserde = \"1\"",
            "[target.'cfg(windows)'.dependencies]\nother = { package = \"serde\", version = \"1\" }",
        ]:
            with self.subTest(table=table):
                self.write("crates/wmh-rules/Cargo.toml", MANIFEST + table + "\n")
                self.found("serde")

    def test_a_listed_dependency_passes(self):
        self.write("crates/wmh-rules/Cargo.toml", MANIFEST + '[dependencies]\nserde = "1"\n')
        with mock.patch.object(check, "RULES_DEPENDENCIES", frozenset({"serde"})):
            self.assertEqual(check.rules_problems(self.root), [])

    def test_a_build_script_is_refused(self):
        self.write("crates/wmh-rules/build.rs", "fn main() {}\n")
        self.found("ビルドスクリプト")


class Licenses(Workspace):
    def test_every_crate_states_the_license(self):
        for line in ["", 'license = "MIT"\n']:
            with self.subTest(line=line):
                self.write("crates/extra/Cargo.toml", '[package]\nname = "extra"\nedition = "2024"\n' + line)
                self.write("crates/extra/src/lib.rs", "")
                problems = check.license_problems(self.root)
                self.assertEqual(len(problems), 1, problems)
                self.assertIn("extra", problems[0])


class Steps(unittest.TestCase):
    def run_steps(self, *steps):
        with contextlib.redirect_stdout(io.StringIO()):
            return check.run(list(steps))

    def test_one_failure_gives_exit_code_1(self):
        later = []
        passes = ("通る", lambda: [])
        fails = ("落ちる", check.command(sys.executable, "-I", "-c", "raise SystemExit(3)"))
        missing = ("命令がない", check.command("wmh-no-such-command"))
        after = ("後", lambda: later.append(1) or [])
        self.assertEqual(self.run_steps(passes), 0)
        self.assertEqual(self.run_steps(fails, after), 1)
        self.assertEqual(self.run_steps(missing, passes), 1)
        self.assertEqual(later, [1])


if __name__ == "__main__":
    unittest.main()
