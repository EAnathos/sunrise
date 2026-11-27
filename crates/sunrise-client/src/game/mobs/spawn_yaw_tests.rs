//! A new mob's yaw as its vanilla spawn path sets it (#12973): `/summon`
//! without NBT loads the mob from `{id:..}` and keeps yaw 0 with no
//! level-random draw (`SummonCommand.createEntity`), and `EntityType.create`
//! (spawn eggs, a dispenser's eggs, mob buckets) wraps its draw with
//! `Mth.wrapDegrees`.
use crate::game::creatures::SpawnReason;
use crate::game::creatures::SpawnSite;
use crate::game::*;
use std::sync::Arc;
use sunrise_client::chunk::Chunk;
use sunrise_core::position::ChunkPos;

fn game<'a>(resources: &'a mut Option<std::sync::Arc<crate::game::Resources>>) -> Game<'a> {
    let root = std::path::PathBuf::from(
        std::env::var_os("SUNRISE_TEST_RESOURCES")
            .expect("set SUNRISE_TEST_RESOURCES to prepared resources"),
    );
    let settings = Settings::default();
    let loaded = load_resources(
        sunrise_assets::resource_source::ResourceRoot::directory(root.clone()),
        Vec::new(),
        None,
        &root,
        &settings,
        std::time::Instant::now(),
        false,
        crate::game::execution_role::ExecutionRole::IntegratedServer,
        &Progress::new(),
        &mut |_, _| unreachable!(),
    )
    .unwrap();
    let mut options = Options::parse(std::iter::empty()).unwrap().unwrap();
    options.resources = root.clone();
    options.execution_role = crate::game::execution_role::ExecutionRole::IntegratedServer;
    let res = resources.insert(loaded.resources);
    let mut game = Game::new(
        res,
        loaded.pack,
        loaded.gui.unwrap(),
        options,
        settings,
        Audio::silent(&sunrise_assets::resource_source::ResourceSource::directory(
            root.clone(),
        )),
        None,
    )
    .unwrap();
    game.build_registries();
    game.set_allow_commands(true);
    game.world
        .chunks
        .insert((0, 0), Arc::new(Chunk::empty(0, 0)));
    game.block_ticks
        .add_empty_chunk(ChunkPos::new(0, 0))
        .unwrap();
    for command in [
        "forceload add 0 0",
        "fill 0 99 0 15 99 15 stone",
        "tick freeze",
    ] {
        assert!(game.run_command(command), "{command}");
    }
    game
}

fn yaw_of(game: &Game<'_>, id: u32) -> f32 {
    game.mobs.iter().find(|m| m.id == id).expect("spawned").yaw
}

#[test]
#[ignore = "daily"]
fn a_summoned_mob_without_nbt_faces_south() {
    let mut resources = None;
    let mut game = game(&mut resources);
    let before = game.mobs.len();
    assert!(game.run_command("summon pig 4.5 100 8.5"));
    let pig = &game.mobs[before];
    assert_eq!(pig.yaw, 0.0);
}

#[test]
#[ignore = "daily"]
fn a_spawn_eggs_yaw_is_the_wrapped_level_draw() {
    let mut resources = None;
    let mut game = game(&mut resources);
    // Draws until one lands in [180, 360), where wrapping changes the value.
    let mut checked = false;
    for _ in 0..32 {
        let mut level = game.world.random.clone();
        let draw = level.next_float() * 360.0;
        let id = game
            .spawn_mob_spawned(
                "pig",
                [4.5, 100.0, 8.5],
                SpawnSite::Finalizing(SpawnReason::SpawnItemUse),
            )
            .expect("pig");
        let yaw = yaw_of(&game, id);
        assert_eq!(yaw, sunrise_client::camera::wrap_degrees(draw));
        assert!((-180.0..180.0).contains(&yaw), "{yaw}");
        if draw >= 180.0 {
            checked = true;
            break;
        }
    }
    assert!(checked, "no draw of 180 or more in 32 spawns");
}

#[test]
#[ignore = "daily"]
fn a_dispensed_mob_takes_the_wrapped_draw_too() {
    let mut resources = None;
    let mut game = game(&mut resources);
    let mut level = game.world.random.clone();
    let draw = level.next_float() * 360.0;
    let id = game.spawn_mob_at("pig", (4, 100, 8), false).expect("pig");
    assert_eq!(
        yaw_of(&game, id),
        sunrise_client::camera::wrap_degrees(draw)
    );
}

/// `Entity.<init>` draws the UUID from the entity's own random and `LivingEntity.<init>` its
/// starting yaw from the same one; an armor stand an item places keeps that one live stream.
#[test]
#[ignore = "daily"]
fn a_placed_armor_stand_keeps_the_random_that_drew_its_uuid_and_yaw() {
    use sunrise_client::items::ItemStack;
    use sunrise_client::random_source::{record_seeds, replay_seeds, unique_seed};
    use sunrise_core::random::LegacyRandom;

    let mut resources = None;
    let mut game = game(&mut resources);
    game.creative = true;
    let (seed, replay) = record_seeds(unique_seed);
    let hit = crate::game::Hit {
        pos: [5, 99, 5],
        face: [0, 1, 0],
        point: [5.5, 100.0, 5.5],
        inside: false,
    };
    let stack = ItemStack::new("minecraft:armor_stand", 1);
    assert!(replay_seeds(replay, || game.place_armor_stand(&hit, &stack)));

    // The stand's random is seeded first: `Mth.createInsecureUUID`'s two longs, then the yaw float.
    let mut expected = LegacyRandom::new(seed);
    let most = expected.next_long() & -61441 | 16384;
    let least = expected.next_long() & 4_611_686_018_427_387_903 | i64::MIN;
    expected.next_float();
    let stand = game.armor_stands.last().expect("placed");
    assert_eq!(
        game.persist.uuids.get(&stand.id),
        Some(&[
            (most >> 32) as i32,
            most as i32,
            (least >> 32) as i32,
            least as i32
        ])
    );
    assert_eq!(stand.random.clone().next_long(), expected.next_long());
}
