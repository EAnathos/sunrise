"""A `windows` row can leave Linux coverage only with proof from its Cargo target root."""
import os
import shutil
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from tools.ci import check_ignored_test_rows as check, ignored_inventory, ignored_shards, ignored_tests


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


def test(name, reason=None, target="test:lane"):
    return ignored_inventory.Test("game", target, "crates/game/tests/lane.rs", 1, name, reason, reason is not None)


def record(name, seed="boundary", kind="reaches", is_test=True, target="test:lane", **more):
    return {"kind": kind, "seed": seed, "package": "game", "target": target, "path": "crates/game/tests/lane.rs",
            "line": 1, "name": name, "test": is_test, "chain": "helper -> prepared_root", **more}


class PreparedRouting(unittest.TestCase):
    def test_a_daily_test_that_reaches_the_boundary_is_accepted(self):
        self.assertEqual(check.prepared_problems([test("routed", "daily")], [record("routed")]), [])

    def test_a_test_that_reaches_the_boundary_without_a_daily_mark_is_refused(self):
        for reason in (None, "needs a server"):
            with self.subTest(reason=reason):
                problems = check.prepared_problems([test("routed", reason)], [record("routed")])
                self.assertEqual(len(problems), 1)
                self.assertIn("helper -> prepared_root", problems[0])
                self.assertIn("not a daily test", problems[0])

    def test_the_identity_includes_the_target(self):
        problems = check.prepared_problems([test("routed", "daily", target="test:other")], [record("routed")])
        self.assertEqual(len(problems), 1)

    def test_a_helper_that_reaches_the_boundary_is_no_test(self):
        self.assertEqual(check.prepared_problems([], [record("with_root", is_test=False)]), [])

    def test_a_synthetic_test_has_no_record_and_needs_no_mark(self):
        self.assertEqual(check.prepared_problems([test("synthetic")], []), [])

    def test_a_path_the_tool_cannot_resolve_is_always_refused(self):
        unresolved = record("helper", kind="unresolved", is_test=False, reference="with_root")
        self.assertIn("cannot follow it", check.prepared_problems([], [unresolved])[0])

    def test_legacy_records_do_not_route(self):
        self.assertEqual(check.prepared_problems([test("old")], [record("old", seed="legacy")]), [])


class LegacyBaseline(unittest.TestCase):
    def test_debt_the_base_had_stays_and_new_debt_in_the_same_file_is_refused(self):
        base = [record("lane::old", seed="legacy")]
        head = [record("lane::old", seed="legacy", chain="another chain"), record("lane::new", seed="legacy")]
        problems = check.legacy_problems(head, base, {})
        self.assertEqual(len(problems), 1)
        self.assertIn("lane::new", problems[0])

    def test_a_renamed_file_keeps_its_debt_and_a_moved_reader_does_not(self):
        base = [record("lane::old", seed="legacy")]
        moved = dict(record("lane::old", seed="legacy"), path="crates/game/tests/renamed.rs")
        self.assertEqual(check.legacy_problems([moved], base, {"crates/game/tests/lane.rs": moved["path"]}), [])
        self.assertEqual(len(check.legacy_problems([moved], base, {})), 1)

    def test_deleted_debt_and_boundary_records_are_not_counted(self):
        self.assertEqual(check.legacy_problems([record("lane::routed")], [record("lane::gone", seed="legacy")], {}), [])

    def test_a_new_unresolved_reference_is_refused(self):
        head = [record("lane::new", seed="legacy", kind="unresolved", reference="with_game")]
        self.assertIn("calls `with_game`", check.legacy_problems(head, [], {})[0])


FIXTURE_CRATE = {
    "Cargo.toml": '[workspace]\nmembers = ["crates/sunrise-client"]\n',
    "crates/sunrise-client/Cargo.toml": '[package]\nname = "sunrise-client"\n',
    "crates/sunrise-client/src/lib.rs": "mod test_resources;\nmod refs;\nmod menu;\nmod synthetic;\n",
    "crates/sunrise-client/src/test_resources.rs":
        'pub fn prepared_root(needs: &[&str]) -> std::path::PathBuf {\n'
        '    std::env::var_os("SUNRISE_TEST_RESOURCES").map(Into::into).unwrap_or_default()\n}\n',
    "crates/sunrise-client/src/refs.rs":
        'pub mod tests {\n'
        '    pub fn with_game(run: impl FnOnce()) {\n'
        '        let _ = std::env::var_os("SUNRISE_TEST_RESOURCES");\n'
        '        run()\n'
        '    }\n}\n',
    "crates/sunrise-client/src/menu.rs":
        'use crate::refs::tests::with_game as with_base_game;\n'
        'fn with_game(run: impl FnOnce()) { with_base_game(|| run()) }\n'
        '#[test] fn a_menu_test() { with_game(|| ()) }\n',
    "crates/sunrise-client/src/synthetic.rs":
        'use crate::test_resources::prepared_root;\n'
        'fn with_game(run: impl FnOnce()) { run() }\n'
        '#[test] fn builds_its_own_data() { with_game(|| ()) }\n'
        '#[test] #[ignore = "daily"] fn reads_the_boundary() { prepared_root(&[]); }\n'
        '#[test] fn forgot_the_mark() { prepared_root(&[]); }\n',
}


@unittest.skipUnless(os.environ.get("SUNRISE_GAME_DISCOVERY") or shutil.which("cargo"),
                     "needs the discovery tool or cargo")
class ResolvedEndToEnd(unittest.TestCase):
    """The shape of tests/native_menu_places: a legacy wrapper imported under another name and wrapped by a local
    function of the first one's name, beside a synthetic wrapper of that name."""

    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        for relative, text in FIXTURE_CRATE.items():
            path = self.root / relative
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(text, encoding="utf-8")
        self.enterContext(patch.object(ignored_shards, "WORKSPACES", (".",)))

    def records(self, root=None):
        return ignored_inventory.references(root or self.root, check.BOUNDARY, check.LEGACY_LITERALS,
                                            check.LEGACY_FRAGMENTS)

    def test_the_wrapper_reaches_through_the_alias_and_the_decoy_does_not(self):
        legacy = {r["name"] for r in self.records() if r["seed"] == "legacy" and r["kind"] == "reaches"}
        self.assertEqual(legacy, {"menu::a_menu_test", "menu::with_game", "refs::tests::with_game"})

    def test_only_the_unmarked_boundary_test_is_refused(self):
        problems = check.prepared_problems(ignored_inventory.tests(self.root), self.records())
        self.assertEqual(len(problems), 1)
        self.assertIn("synthetic::forgot_the_mark", problems[0])

    def test_a_new_test_through_the_old_wrapper_is_refused_against_the_base(self):
        head = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve() / "head"
        shutil.copytree(self.root, head)
        with (head / "crates/sunrise-client/src/menu.rs").open("a", encoding="utf-8") as menu:
            menu.write("#[test] fn a_second_menu_test() { with_game(|| ()) }\n")
        problems = check.legacy_problems(self.records(head), self.records(), {})
        self.assertEqual(len(problems), 1)
        self.assertIn("menu::a_second_menu_test", problems[0])
