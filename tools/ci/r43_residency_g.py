"""Replay the R43 noPhysics fixture changes from the pinned base."""
from pathlib import Path
import re

root = Path('crates/sunrise-client/src/game')
helper = 'crate::game::native_entity_refs::tests::fixture_resident_column'


def edit(file, fn, anchor=None, *, isolate=True, replacement=None):
    path = root / file
    text = path.read_text()
    matches = list(re.finditer(rf'^( *)fn {fn}\(', text, re.M))
    assert len(matches) == 1, (file, fn)
    indent = matches[0][1]
    start = text.index('\n', text.index(' {', matches[0].start())) + 1
    stop = text.index('\n' + indent + '}', start)
    body = text[start:stop]
    if anchor:
        pattern = rf'^( *)({re.escape(anchor)})'
        body, count = re.subn(pattern, lambda m: m[1] + replacement, body, flags=re.M)
        assert count == 1, (file, fn, anchor)
    if isolate:
        module = path.stem + ('::tests' if file.startswith('modding/') else '')
        body = (indent + f'    crate::game::in_own_process("game::{module}::{fn}", || {{\n'
                + body + '\n' + indent + '    });')
    body = body.replace('        use super::super::native_entity_refs::tests::with_game;\n', '')
    path.write_text(text[:start] + body + text[stop:])


def family(file, before, tests):
    column_helper = helper
    path = root / file
    text = path.read_text()
    assert text.count(before) == 1
    text = text.replace(before, f'''    fn with_fixture_column(test: impl FnOnce(&mut crate::game::Game<'_>)) {{
        super::super::native_entity_refs::tests::with_game(|game| {{
            {column_helper}(&mut game.world, (0, 0));
            test(game);
        }});
    }}

''' + before)
    path.write_text(text)
    for test in tests:
        edit(file, test, 'with_game(|game| {', replacement='with_fixture_column(|game| {')


family('modding/native_entity_physics.rs', '    use super::*;\n', (
    'no_physics_reads_supported_entities_and_refuses_others',
    'a_mod_cleared_no_physics_shulker_bullet_is_pushed_by_a_shulker_lid',
    'no_physics_entry_is_cleared_when_the_bullet_leaves_with_its_chunk',
    'no_physics_entry_is_cleared_when_a_command_kills_a_shulker_bullet',
    'no_physics_entry_is_cleared_when_a_players_blow_removes_a_shulker_bullet',
))
