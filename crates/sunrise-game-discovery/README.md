# Game source helpers

Source-only helpers that the mod API generator and CI's ignored-test inventory share. They read source with `syn`
and never build it. No game feature names, platform dependencies or unsafe code.

- `native_hook_files`: the hand-written files of `game/native_hooks/`, in path order.
- `module_files`: a folder's Rust file stems, sorted and checked to be identifiers.
- `exports`: the vocabulary's export fragments.
- The `sunrise-game-discovery` binary: the ignored-test inventory (`tools/ci/ignored_inventory.py`). It follows each
  crate's `mod` items, `#[path]` included, as the compiler does. With `--references --boundary FILE::NAME
  [--literal TEXT]... [--fragment TEXT]...` it writes instead which functions, constants and macros of each target
  reach a seed (`references.rs`): the boundary function, a function that spells a string literal, a string that
  contains a fragment. It approximates names within one crate (modules, `use` with renames, groups and
  re-exports, `super::*` globs, `Self::`, `self.method()`, `macro_rules!`). Some unresolved paths are reported
  when their names match known fixture readers. It does not follow dependencies or model lexical shadowing,
  macro expansion, receiver types or `cfg`. `tools/ci/check_ignored_test_rows.py` applies the policy.

The game's modules are ordinary `mod` items: `game.rs` names each module of `game/<area>/` with a `#[path]`, so an area
folder groups files without becoming a module.
