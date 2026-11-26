"""Descriptive ignores cannot vanish between normal and exact-selected daily tests."""
import os
import shutil
import tempfile
import unittest
from pathlib import Path

from tools.ci import ignored_inventory, ignored_tests


class IgnoredInventory(unittest.TestCase):
    @unittest.skipUnless(shutil.which("cargo") or os.environ.get("SUNRISE_GAME_DISCOVERY"),
                         "needs cargo, or SUNRISE_GAME_DISCOVERY, to run sunrise-game-discovery")
    def test_unselected_descriptive_ignore_and_flattened_daily_selection(self):
        with tempfile.TemporaryDirectory() as scratch:
            root = Path(scratch)

            def put(path, text):
                file = root / path
                file.parent.mkdir(parents=True, exist_ok=True)
                file.write_text(text)

            put("Cargo.toml", '[workspace]\nmembers = ["crates/sunrise-client", "crates/sunrise-relay"]\n')
            put("launcher/Cargo.toml", '[package]\nname = "sunrise-launcher"\n[workspace]\nmembers = []\n')
            put("crates/sunrise-client/Cargo.toml", '[package]\nname = "sunrise-client"\n')
            put("crates/sunrise-client/src/lib.rs", "mod game;\n")
            put("crates/sunrise-client/src/game.rs", '#[path = "game/blocks/widget.rs"]\nmod widget;\n')
            put("crates/sunrise-client/src/game/blocks/widget.rs",
                'mod tests { include!("widget_parts/tests.rs"); }\n')
            put("crates/sunrise-client/src/game/blocks/widget_parts/tests.rs",
                '#[test] #[ignore = "daily"] fn daily_test() { assert_eq!(1, 1); }\n')
            put("crates/sunrise-relay/Cargo.toml",
                '[package]\nname = "sunrise-relay"\n[lib]\npath = "../relay-shared/lib.rs"\n')
            put("crates/relay-shared/lib.rs",
                'const EXAMPLE: &str = r#"#[test] #[ignore = "example"] fn not_a_test() {}"#;\n'
                '/* #[test] #[ignore = "comment"] fn also_not_a_test() {} */\n'
                'mod tests { include!(concat!(env!("CARGO_MANIFEST_DIR"), "/src/ignored_case.rs")); }\n')
            put("crates/sunrise-relay/src/ignored_case.rs",
                '#[test] #[ignore = "needs prepared resources"] fn otherwise_unselected() {}\n')
            functions = ignored_inventory.tests(root)
            self.assertEqual(len(functions), 2)
            daily = ignored_tests.Row("sunrise-client", "game::widget::tests::daily_test", "lib", "daily",
                                      "daily-sunrise-client.txt", "resources")
            failures = ignored_inventory.problems([daily], functions, {})
            self.assertEqual(len(failures), 1)
            self.assertIn("sunrise-relay tests::otherwise_unselected", failures[0])
            wrong = daily._replace(test="game::blocks::widget::tests::daily_test")
            self.assertEqual(len(ignored_inventory.problems([wrong], functions, {})), 3)
            allowed = {("sunrise-relay", "lib", "tests::otherwise_unselected", "needs prepared resources"): {
                "rationale": "An external runner supplies this private fixture."}}
            self.assertEqual(ignored_inventory.problems([daily], functions, allowed), [])
            changed = [function._replace(reason="new descriptive ignore")
                       if function.package == "sunrise-relay" else function for function in functions]
            self.assertEqual(len(ignored_inventory.problems([daily], changed, allowed)), 1)
            empty = [function._replace(reason="") if function.package == "sunrise-relay" else function
                     for function in functions]
            self.assertEqual(len(ignored_inventory.problems([daily], empty, allowed)), 1)

    @unittest.skipUnless(shutil.which("cargo") or os.environ.get("SUNRISE_GAME_DISCOVERY"),
                         "needs cargo, or SUNRISE_GAME_DISCOVERY, to run sunrise-game-discovery")
    def test_generated_exports_and_ordinary_lookalike_includes(self):
        with tempfile.TemporaryDirectory() as scratch:
            root = Path(scratch)
            source = "crates/sunrise-mod-vocab/src"
            literal = f"{source}/fixtures/mod_api_exports_root.rs"
            manifest = f"{source}/mod_api_exports_private.rs"
            generated = f"{source}/generated.rs"
            files = {
                "Cargo.toml": '[workspace]\nmembers = ["crates/sunrise-mod-vocab"]\n',
                "launcher/Cargo.toml": '[workspace]\nmembers = []\n',
                "crates/sunrise-mod-vocab/Cargo.toml": '[package]\nname = "sunrise-mod-vocab"\n',
                f"{source}/lib.rs": (
                    'mod literal { include!("fixtures/mod_api_exports_root.rs"); }\n'
                    'mod manifest { include!(concat!(env!("CARGO_MANIFEST_DIR"), '
                    '"/src/mod_api_exports_private.rs")); }\n'
                    'include!(concat!(env!("OUT_DIR"), "/mod_api_exports_root.rs"));\n'
                ),
                f"{source}/exports/sample.rs": "mod generated;\n",
                literal: '// The line number belongs to this file.\n#[test] #[ignore = "daily"]\nfn literal_test() {}\n',
                manifest: '#[test] fn manifest_test() {}\n',
                generated: '#[test] fn generated_test() {}\n',
            }
            for relative, text in files.items():
                path = root / relative
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text(text, encoding="utf-8")
            self.assertCountEqual(
                [(Path(test.path).as_posix(), test.line, test.name, test.reason)
                 for test in ignored_inventory.tests(root)],
                [(literal, 3, "literal::literal_test", "daily"),
                 (manifest, 1, "manifest::manifest_test", None),
                 (generated, 1, "generated::generated_test", None)],
            )


if __name__ == "__main__":
    unittest.main()
