"""A `windows` row can leave Linux coverage only with proof from its Cargo target root."""
import subprocess
import tempfile
import textwrap
import unittest
from collections import namedtuple
from pathlib import Path
from unittest.mock import patch

from tools.ci import check_ignored_test_rows as check, ignored_shards, ignored_tests


class WindowsTargetCoverage(unittest.TestCase):
    def setUp(self):
        scratch = self.enterContext(tempfile.TemporaryDirectory())
        self.root = Path(scratch)
        self.write("Cargo.toml", '[workspace]\nmembers = ["crates/game"]\n')
        self.write("crates/game/Cargo.toml", '[package]\nname = "game"\n')
        self.enterContext(patch.object(ignored_shards, "WORKSPACES", (".",)))
        self.enterContext(patch.object(ignored_shards, "workspace_members", return_value={
            "game": ("crates/game", "."), "launcher": ("launcher", "launcher"),
        }))

    def write(self, relative, text):
        path = self.root / relative
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text, encoding="utf-8")

    def problems(self, package="game", target="test:exporters"):
        row = ignored_tests.Row(package, "check_exporters", target, "daily", "daily.txt", "windows")
        return check.windows_target_problems([row], self.root)

    def test_a_windows_only_test_root_is_accepted(self):
        self.write("crates/game/tests/exporters.rs", '//! Check the exporters.\n#![cfg(windows)]\n'
                   '#[test]\n#[ignore = "daily"]\nfn check_exporters() {}\n')
        self.assertEqual(self.problems(), [])

    def test_a_linux_capable_test_cannot_leave_linux_coverage(self):
        self.write("crates/game/tests/exporters.rs", '// #![cfg(windows)] for a different target\n'
                   '#[test]\n#[ignore = "daily"]\nfn check_exporters() { #[cfg(unix)] unix_check(); }\n')
        self.assertIn("tests/exporters.rs to start with #![cfg(windows)]", self.problems()[0])

    def test_an_explicit_cargo_target_cannot_borrow_an_unrelated_files_gate(self):
        self.write("crates/game/Cargo.toml", '[package]\nname = "game"\n'
                   '[[test]]\nname = "exporters"\npath = "tests/alternate.rs"\n')
        self.write("crates/game/tests/exporters.rs", '#![cfg(windows)]\n')
        self.write("crates/game/tests/alternate.rs", '#[test]\nfn check_exporters() {}\n')
        self.assertIn("requires the Cargo target root to be crates/game/tests/exporters.rs", self.problems()[0])

    def test_only_integration_test_targets_are_supported(self):
        for target in ("lib", "bin:game"):
            with self.subTest(target=target):
                self.assertIn("requires a Cargo integration test target (test:NAME)", self.problems(target=target)[0])

    def test_the_launcher_workspace_is_not_supported(self):
        self.assertIn("only supported in the game workspace, not launcher", self.problems(package="launcher")[0])


Inventoried = namedtuple("Inventoried", "path name reason")


class PreparedBoundary(unittest.TestCase):
    """Tests that take prepared data through `prepared_root` are daily; new legacy acquisition is refused."""

    def setUp(self):
        scratch = self.enterContext(tempfile.TemporaryDirectory())
        self.root = Path(scratch)
        self.git("init", "-q")
        self.git("config", "user.email", "ci@example.invalid")
        self.git("config", "user.name", "ci")

    def git(self, *arguments):
        subprocess.run(["git", "-C", str(self.root), *arguments], check=True, capture_output=True)

    def write(self, relative, text):
        path = self.root / relative
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(textwrap.dedent(text), encoding="utf-8")

    def commit(self):
        self.git("add", "-A")
        self.git("commit", "-q", "-m", "state")
        return subprocess.run(["git", "-C", str(self.root), "rev-parse", "HEAD"], check=True, capture_output=True,
                              text=True).stdout.strip()

    def prepared(self, *marked):
        tests = [Inventoried("crates/a/tests/t.rs", name, "daily") for name in marked]
        return check.prepared_problems(tests, self.root, ["prepared_root"])

    def test_an_unrouted_caller_is_named_and_a_routed_one_is_not(self):
        self.write("crates/a/tests/t.rs", """\
            fn needs() -> std::path::PathBuf { test_resources::prepared_root(&[]) }
            #[test]
            #[ignore = "daily"]
            fn routed() { let root = test_resources::prepared_root(&[]); }
            #[test]
            fn through_a_helper() { needs(); }
            #[test]
            fn synthetic() { let text = "prepared_root(x)"; }
            """)
        self.commit()
        with patch.object(check, "crate_sources", return_value=["crates/a/tests/t.rs"]):
            problems = self.prepared("routed")
        self.assertEqual(len(problems), 1)
        self.assertIn("test `through_a_helper` takes prepared data (needs -> prepared_root)", problems[0])

    def test_a_marked_test_must_be_the_inventorys_daily_one(self):
        self.write("crates/a/tests/t.rs", """\
            #[test]
            #[ignore = "manual"]
            fn marked_otherwise() { test_resources::prepared_root(&[]); }
            """)
        self.commit()
        with patch.object(check, "crate_sources", return_value=["crates/a/tests/t.rs"]):
            self.assertIn("`marked_otherwise` takes prepared data", self.prepared()[0])

    def legacy(self, base):
        with patch.object(check, "crate_sources", return_value=sorted(
                str(path.relative_to(self.root)) for path in self.root.glob("crates/**/*.rs"))):
            return check.legacy_problems(base, self.root)

    DEBT = """\
        fn resources() -> Option<std::path::PathBuf> {
            std::env::var_os("SUNRISE_TEST_RESOURCES").map(Into::into)
        }
        #[test]
        fn old() { let Some(root) = resources() else { return; }; }
        """

    def test_a_caller_added_to_a_file_with_existing_debt_is_refused(self):
        self.write("crates/a/src/lib.rs", self.DEBT)
        base = self.commit()
        self.assertEqual(self.legacy(base), [])
        self.write("crates/a/src/lib.rs", self.DEBT + """\
            #[test]
            fn new() { let Some(root) = resources() else { return; }; }
            #[test]
            fn direct() { let root = std::env::var_os("SUNRISE_TEST_RESOURCES"); }
            #[test]
            fn at_the_checkout() { let root = std::path::Path::new(".").join("../../.local/sunrise-client/26.3"); }
            """)
        problems = self.legacy(base)
        self.assertEqual(len(problems), 3, problems)
        self.assertTrue(all("legacy prepared-root acquisition" in problem for problem in problems))
        self.assertIn("`new` calls resources", "".join(problems))

    def test_deleting_debt_and_moving_a_file_are_not_additions(self):
        self.write("crates/a/src/lib.rs", self.DEBT)
        base = self.commit()
        (self.root / "crates/a/src/lib.rs").rename(self.root / "crates/a/src/moved.rs")
        self.git("add", "-A")
        self.assertEqual(self.legacy(base), [])
        self.write("crates/a/src/moved.rs", "#[test]\nfn old() {}\n")
        self.assertEqual(self.legacy(base), [])

    def test_a_fixture_writing_its_own_input_and_the_boundary_are_not_legacy_callers(self):
        self.write("crates/a/src/lib.rs", "#[test]\nfn plain() {}\n")
        base = self.commit()
        self.write("crates/a/src/lib.rs", """\
            #[test]
            fn own_input() {
                let root = std::env::temp_dir().join("own");
                std::fs::write(root.join("items.json"), "{}").unwrap();
                let message = "set SUNRISE_TEST_RESOURCES to the prepared root";
            }
            #[test]
            #[ignore = "daily"]
            fn required() { let root = test_resources::prepared_root(&[]); }
            """)
        self.assertEqual(self.legacy(base), [])
