"""Replay the R43 handle, riding and equipment-selector fixture changes from the pinned base."""
from pathlib import Path
import re

root = Path('crates/sunrise-client/src/game')
helper = 'crate::game::native_entity_refs::tests::fixture_resident_column'


def edit(file, fn, anchor=None, *, isolate=True, column=(0, 0), remove=None):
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
        body, count = re.subn(pattern, rf'\1{helper}(&mut game.world, {column});\n\1\2', body, flags=re.M)
        assert count == 1, (file, fn, anchor)
    if remove:
        assert body.count(remove) == 1
        body = body.replace(remove, '')
    if isolate:
        module = path.stem + ('::tests' if file.startswith('modding/') else '')
        body = (indent + f'    crate::game::in_own_process("game::{module}::{fn}", || {{\n'
                + body + '\n' + indent + '    });')
    path.write_text(text[:start] + body + text[stop:])


for test, anchor, isolate in [
    ('a_furnace_carts_push_is_read_and_set_through_its_handle', 'let furnace = spawn(', True),
    ('a_carts_display_block_and_offset_round_trip_through_its_handle', 'let cart = spawn(', True),
    ('minecart_handles_narrow_read_and_write_by_kind', 'let kinds = [', False),
]:
    edit('modding/native_minecart_refs.rs', test, anchor, isolate=isolate)
for test in ('a_supplied_path_refusal_names_its_cause', 'navigation_speed_is_the_paths_speed_modifier'):
    edit('modding/native_mob_navigation.rs', test, 'let kind = game')
ride = 'modding/native_ride_player.rs'
edit(ride, 'ejected', 'let pig = game.res', isolate=False)
for test in ('a_save_ejects_a_mob_riding_a_player', 'a_level_save_ejects_a_mob_riding_a_player',
             'an_autosave_ejects_a_mob_riding_a_player', 'a_staged_save_ejects_a_mob_riding_a_player',
             'an_unload_save_ejects_a_mob_riding_a_player', 'a_logout_ejects_a_mob_riding_the_player',
             'a_death_ejects_a_mob_riding_the_player', 'a_dimension_change_ejects_a_mob_riding_the_player'):
    remove = None
    if test == 'a_staged_save_ejects_a_mob_riding_a_player':
        remove = '''            // The entity stage runs once per loaded chunk, as the unload save's fixture has one.
            game.world.chunks.insert(
                (0, 0),
                std::sync::Arc::new(sunrise_client::chunk::Chunk::empty(0, 0)),
            );
'''
    edit(ride, test, remove=remove)
edit('modding/native_player_reach.rs', 'reach_runs_from_the_eyes_to_the_closest_point_and_flight_follows_the_ability', 'let kind = game')
edit('interface/item_slot_command_tests.rs', 'item_replace_asks_the_slot_predicate_of_a_stand_and_the_dragon', 'game.build_registries();')
