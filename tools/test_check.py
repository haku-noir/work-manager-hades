"""check.py が誤りを見つけるかを、一時フォルダに作った架空のワークスペースで確かめる。
使い方: python -I -B tools/test_check.py"""
import contextlib
import io
import os
import shutil
import sys
import tempfile
import unittest
from unittest import mock

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
sys.dont_write_bytecode = True
import check  # noqa: E402

WORKSPACE = '[workspace]\nmembers = ["crates/*"]\nresolver = "3"\n'
MANIFEST = '[package]\nname = "wmh-rules"\nversion = "0.1.0"\nedition = "2024"\nlicense = "Apache-2.0"\n'
FORBID = "#![forbid(unsafe_code)]\n"
LIB = "#![no_std]\n" + FORBID + "extern crate alloc;\n#[cfg(test)]\nextern crate std;\n"
NOW = "pub fn now() -> std::time::SystemTime {\n    std::time::SystemTime::now()\n}\n"

# うっかり隔離が破れる書き方。どれも普通のビルドは通る。
# (lib.rs, src の外の extra.rs, 文字の検査が指す語, std がないとビルドできないか)
LEAKS = [
    (LIB + "#[cfg(not(test))]\nextern crate std;\n" + NOW, None, "std を取り込んでいる", True),
    (LIB + 'pub const A: &str = env!("CARGO_PKG_NAME");\n', None, "env!", False),
    (LIB + 'pub const A: Option<&str> = option_env!("HOME");\n', None, "option_env!", False),
    (LIB + 'pub const A: &str = include_str!("../Cargo.toml");\n', None, "include_str!", False),
    (LIB + 'pub const A: &[u8] = include_bytes!("../Cargo.toml");\n', None, "include_bytes!", False),
    (LIB + '#[cfg(not(test))]\ninclude!("../extra.rs");\n', "extern crate std;\n" + NOW, "include!", True),
    (LIB + '#[path = "../extra.rs"]\nmod extra;\n', "extern crate std;\n" + NOW, "#[path", True),
    (LIB + "macro_rules! take {\n    ($n:ident) => {\n        extern crate $n;\n"
     "        pub fn now() -> $n::time::SystemTime {\n            $n::time::SystemTime::now()\n"
     "        }\n    };\n}\ntake!(std);\n", None, None, True),
    (FORBID + "#[cfg(any())]\nmod off {\n    #![no_std]\n}\n" + NOW, None, "#![no_std]", True),
    ("#![no_std]\npub fn read(p: *const u8) -> u8 {\n    unsafe { *p }\n}\n",
     None, "#![forbid(unsafe_code)]", False),
]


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

    def write_only(self, files):
        """wmh-rules の src を、files だけにする"""
        shutil.rmtree(os.path.join(self.root, "crates/wmh-rules/src"))
        for path, text in files.items():
            self.write("crates/wmh-rules/src/" + path, text)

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
            "extern crate alloc;\n#![no_std]\n",
        ]:
            with self.subTest(lib=lib):
                self.write("crates/wmh-rules/src/lib.rs", FORBID + lib)
                self.found("no_std")

    def test_unsafe_code_is_forbidden_at_the_head(self):
        for lib in [
            "",
            "#![cfg_attr(not(test), forbid(unsafe_code))]\n",
            "extern crate alloc;\n#![forbid(unsafe_code)]\n",
        ]:
            with self.subTest(lib=lib):
                self.write("crates/wmh-rules/src/lib.rs", "#![no_std]\n" + lib)
                self.found("#![forbid(unsafe_code)]")

    def test_ordinary_code_passes(self):
        self.write("crates/wmh-rules/src/lib.rs", "//! include_str! は使わない\n" + LIB
                   + 'const A: &str = "env!(";\nconst B: &str = r#"a " include!("#;\n'
                   + "pub fn differs(env: u8) -> bool {\n    env != 0\n}\n")
        self.assertEqual(check.rules_problems(self.root), [])

    def test_the_own_name_is_only_for_tests(self):
        good = "#[cfg(test)]\nextern crate self as wmh_rules;\n"
        self.write_only({"lib.rs": LIB + good + "#[cfg(test)]\nmod tests;\n", "tests.rs": "use wmh_rules as _;\n"})
        self.assertEqual(check.rules_problems(self.root), [])
        for files in [
            {"lib.rs": LIB + "extern crate self as wmh_rules;\n"},
            {"lib.rs": LIB + "// #[cfg(test)]\nextern crate self as wmh_rules;\n"},
            {"lib.rs": LIB + "#[cfg(any(test, windows))]\nextern crate self as wmh_rules;\n"},
            {"lib.rs": LIB + "#[cfg(test)]\npub extern crate self as wmh_rules;\n"},
            {"lib.rs": LIB + "#[cfg(test)]\nextern crate self as other;\n"},
            {"lib.rs": LIB + good + "extern crate self as again;\n"},
            {"lib.rs": LIB + "mod part;\n", "part.rs": good},
            {"lib.rs": LIB + "#[cfg(test)]\nmod tests;\n", "tests.rs": good},
        ]:
            with self.subTest(files=files):
                self.write_only(files)
                self.found("自分の名前")

    def test_test_files_may_include_text(self):
        read = 'const A: &str = include_str!("../Cargo.toml");\n'
        declare = "#[cfg(test)]\nmod tests;\n"
        for files in [
            {"lib.rs": LIB + declare, "tests.rs": read},
            {"lib.rs": LIB + "mod part;\n", "part.rs": declare, "part/tests.rs": "mod deep;\n", "part/tests/deep.rs": read},
            {"lib.rs": LIB + "mod part;\n", "part/mod.rs": declare, "part/tests.rs": read},
        ]:
            with self.subTest(files=files):
                self.write_only(files)
                self.assertEqual(check.rules_problems(self.root), [])

    def test_text_is_included_only_below_the_tests_module(self):
        read = 'const A: &str = include_str!("../Cargo.toml");\n'
        declare = "#[cfg(test)]\nmod tests;\n"
        for files in [
            {"lib.rs": LIB + declare + read, "tests.rs": ""},
            {"lib.rs": LIB + "#[cfg(test)]\nmod tests {\n    " + read + "}\n"},
            {"lib.rs": LIB + "#[cfg(test)]\nmod checks;\n", "checks.rs": read},
            {"lib.rs": LIB + declare + "mod part;\n", "tests.rs": "", "part.rs": "mod tests;\n", "part/tests.rs": read},
            {"lib.rs": LIB, "tests.rs": read},
            {"lib.rs": LIB + "// #[cfg(test)] mod tests;\nmod tests;\n", "tests.rs": read},
            {"lib.rs": LIB + "pub mod tests;\n", "tests.rs": read},
            {"lib.rs": LIB + "#[cfg(any(test, windows))]\nmod tests;\n", "tests.rs": read},
            {"lib.rs": LIB + declare + "#[cfg(not(test))]\nmod tests;\n", "tests.rs": read},
            {"lib.rs": LIB + declare + "#[cfg(not(test))]\nmod r#tests;\n", "tests.rs": read},
            {"lib.rs": LIB + declare + "#[cfg(not(test))]\nmod tests {\n    mod deep;\n}\n", "tests/deep.rs": read},
        ]:
            with self.subTest(files=files):
                self.write_only(files)
                self.found("include_str!")

    def test_other_reads_stay_refused_in_test_files(self):
        for text, word in [
            ('const A: &str = env!("CARGO_PKG_NAME");\n', "env!"),
            ('const A: &[u8] = include_bytes!("../Cargo.toml");\n', "include_bytes!"),
            ('include!("../extra.rs");\n', "include!"),
            ('#[path = "../extra.rs"]\nmod extra;\n', "#[path"),
        ]:
            with self.subTest(text=text):
                self.write_only({"lib.rs": LIB + "#[cfg(test)]\nmod tests;\n", "tests.rs": text})
                self.found(word)

    def test_std_is_only_for_tests(self):
        for path, text in [
            ("lib.rs", LIB + "extern crate std;\n"),
            ("lib.rs", LIB + 'const A: &str = "/*";\nextern crate std as s;\n'),
            ("lib.rs", LIB + "#[cfg(not(test))]\nextern crate std;\n"),
            ("lib.rs", LIB + "#[cfg(test)]\nextern crate std as s;\n"),
            ("lib.rs", LIB + "#[cfg(test)]\n#[macro_use]\nextern crate std;\n"),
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
            "[dependencies]\nother = { package = \"serde\", version = \"1\", optional = true }",
        ]:
            with self.subTest(table=table):
                self.write("crates/wmh-rules/Cargo.toml", MANIFEST + table + "\n")
                self.found("serde")

    def test_a_listed_dependency_passes(self):
        self.write("crates/wmh-rules/Cargo.toml", MANIFEST + '[dependencies]\nserde = "1"\n')
        with mock.patch.object(check, "RULES_DEPENDENCIES", frozenset({"serde"})):
            self.assertEqual(check.rules_problems(self.root), [])

    def test_a_test_dependency_passes_only_for_tests(self):
        with mock.patch.object(check, "RULES_TEST_DEPENDENCIES", frozenset({"serde"})):
            self.write("crates/wmh-rules/Cargo.toml", MANIFEST + '[dev-dependencies]\nserde = "1"\n')
            self.assertEqual(check.rules_problems(self.root), [])
            for table in ["[dependencies]", "[build-dependencies]"]:
                with self.subTest(table=table):
                    self.write("crates/wmh-rules/Cargo.toml", MANIFEST + table + '\nserde = "1"\n')
                    self.found("serde")

    def test_a_build_script_is_refused(self):
        self.write("crates/wmh-rules/build.rs", "fn main() {}\n")
        self.found("ビルドスクリプト")


class Isolation(Workspace):
    """実際にビルドして、隔離が破れる書き方を、検査かビルドが止めることを確かめる"""

    def setUp(self):
        super().setUp()
        target = mock.patch.dict(os.environ, {"CARGO_TARGET_DIR": os.path.join(self.root, "target")})
        target.start()
        self.addCleanup(target.stop)

    def build(self, *extra):
        return check.rules_build(self.root, *extra, capture_output=True, encoding="utf-8")

    def test_every_leak_is_stopped(self):
        for lib, extra, word, needs_std in LEAKS:
            with self.subTest(lib=lib):
                self.write("crates/wmh-rules/src/lib.rs", lib)
                self.write("crates/wmh-rules/extra.rs", extra or "")
                normal = self.build()
                self.assertEqual(normal.returncode, 0, normal.stderr)
                problems = check.rules_problems(self.root)
                if word is None:
                    self.assertEqual(problems, [])
                else:
                    self.assertTrue(any(word in p for p in problems), problems)
                without_std = self.build("--target", check.NO_STD_TARGET)
                self.assertEqual(without_std.returncode != 0, needs_std, without_std.stderr)
                if needs_std:
                    self.assertIn("`std`", without_std.stderr)

    def test_the_std_free_build_step(self):
        self.assertEqual(check.std_free_build_problems(self.root, capture_output=True), [])
        self.write("crates/wmh-rules/src/lib.rs", LIB + "#[cfg(not(test))]\nextern crate std;\n")
        self.assertEqual(len(check.std_free_build_problems(self.root, capture_output=True)), 1)


class Evidence(Workspace):
    """9章の決まりごとに、確かめたものが付いているか"""
    TEST = "#[test]\nfn wmh_1_works() {}\n"

    def setUp(self):
        super().setUp()
        self.rules("モデル（作業）、試験", "前提")
        self.write("model/WmhWork.tla", "WMH1_Holds == TRUE\n")
        self.write("model/checks.json", '{"configs": {"Work_one": {"spec": "WmhWork", "status": "holds"}}}')
        self.write("model/results.json", '{"Work_one": {}}')
        self.write("crates/wmh/tests/one.rs", self.TEST)

    def rules(self, *hows):
        rows = "".join("| WMH-%d | 決まり | %s |\n" % (no, how) for no, how in enumerate(hows, 1))
        self.write("docs/detail.md", "\n## 9　守る決まり\n\n" + rows + "\n## 10　表\n")

    def problem(self, *words):
        found = check.evidence(self.root)[1]
        self.assertEqual(len(found), 1, found)
        for word in words:
            self.assertIn(word, found[0])

    def test_the_base_form_passes(self):
        rows, bad = check.evidence(self.root)
        self.assertEqual(bad, [])
        self.assertEqual(rows[0][2:], (["WMH1_Holds"], [("wmh", "wmh_1_works")], False))
        self.assertTrue(rows[1][4])

    def test_the_repository_passes(self):
        rows, bad = check.evidence(check.ROOT)
        self.assertEqual(bad, [])
        self.assertGreater(len(rows), 40)

    def test_a_rule_without_a_test_is_found(self):
        for source in ["", "// " + self.TEST.replace("\n", " "), "fn wmh_1_works() {}\n",
                       self.TEST.replace("fn", '#[ignore = "長い"]\nfn'), self.TEST.replace("wmh_1", "one")]:
            with self.subTest(source=source):
                self.write("crates/wmh/tests/one.rs", source)
                self.problem("WMH-1", "試験がない")

    def test_a_name_listed_in_a_macro_is_a_test(self):
        self.write("crates/wmh/tests/one.rs", 'macro_rules! all {\n    ($n:ident) => {\n        #[test]\n'
                   '        fn $n() {}\n    };\n}\nall! {\n    wmh_1_works: "場面",\n}\n')
        self.assertEqual(check.evidence(self.root)[1], [])

    def test_a_model_without_the_property_is_found(self):
        for path, text in [("model/WmhWork.tla", "WMH2_Holds == TRUE\n"), ("model/results.json", "{}")]:
            with self.subTest(path=path):
                self.setUp()
                self.write(path, text)
                self.problem("WMH-1", "調べた性質がない")

    def test_an_unknown_number_is_found(self):
        self.write("crates/wmh/tests/two.rs", self.TEST.replace("wmh_1", "wmh_1_7"))
        self.problem("9章にない", "WMH-7")

    def test_a_rule_without_a_way_is_found(self):
        self.rules("モデル（作業）、試験", "未定")
        self.problem("WMH-2", "確かめたものがない")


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
