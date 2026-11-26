//! `EntityRef::move_self` on a server player (#5073): the server copy moves in place, no packet
//! goes out, and the hub measures the player's next report from the moved position, as
//! `ServerGamePacketListenerImpl.handleMovePlayer` measures from the server player's position.
//! Built on the real hub: a hosted guest on a stone floor and a `MovePlayerPos` in its inbox.
use crate::game::game_tests::tests::server_game;
use std::sync::Arc;
use std::sync::atomic::AtomicI32;
use sunrise_client::lan::guest::InboxItem;
use sunrise_client::lan::{Joined, NetConfig, PlayerSender, guest::Guest, hub::HubConfig};
use sunrise_core::position::ChunkPos;
use sunrise_protocol::packets::configuration::ClientInformation;
use sunrise_protocol::packets::play::{MovePlayerPos, Serverbound as S};

/// A hosted guest (connection and uuid 1) standing at `[0.5, 100.0, 0.5]` on a stone floor, its
/// first turn taken so it has a body.
fn with_hosted_guest(test: impl FnOnce(&mut crate::game::Game<'_>)) {
    let mut resources = None;
    let mut game = server_game(&mut resources);
    game.build_registries();
    game.set_allow_commands(true);
    let stone = game
        .pack
        .assets
        .registry
        .default_state("minecraft:stone")
        .unwrap()
        .0;
    let mut chunk = sunrise_client::chunk::Chunk::empty(0, 0);
    for x in 0..16 {
        for z in 0..16 {
            chunk.set(x, 99, z, stone);
        }
    }
    game.world.chunks.insert((0, 0), Arc::new(chunk));
    game.block_ticks
        .add_empty_chunk(ChunkPos::new(0, 0))
        .unwrap();
    assert!(game.run_command("forceload add 0 0"));
    game.lan_host(
        crate::game::lan::LanSettings {
            port: 0,
            guest_commands: false,
            force_game_mode: false,
        },
        NetConfig {
            listen: false,
            announce: false,
            ..NetConfig::loopback(0, "move-self-unit".into(), 2)
        },
        HubConfig {
            default_game_mode: 0,
            guest_commands: false,
            force_game_mode: false,
            hardcore: false,
            view_distance: 2,
            simulation_distance: 2,
            dimension: "minecraft:overworld".into(),
            allow_flight: false,
            seed: 0,
            max_players: 2,
            integrated: false,
            levels: Default::default(),
            level_seeds: Default::default(),
        },
    )
    .unwrap();
    let (tx, _rx) = std::sync::mpsc::channel();
    let guest_entity_id = game.take_entity_id() as i32;
    let mut guest = Guest::new(
        Joined {
            conn: 1,
            uuid: 1,
            name: "Mover".into(),
            properties: Vec::new(),
            info: ClientInformation::new(2),
            brand: "unit".into(),
            sender: PlayerSender::new(tx, Arc::default()),
            latency: Arc::new(AtomicI32::new(0)),
            address: "127.0.0.1:1".parse().unwrap(),
            expected: false,
        },
        guest_entity_id,
        [0.5, 100.0, 0.5],
        2,
    );
    guest.placed = true;
    guest.loaded = true;
    guest.load_timeout = 0;
    guest.dimension = "minecraft:overworld".into();
    game.lan.as_mut().unwrap().hub.guests.push(guest);
    game.sync_tick_chunks();
    game.ticked_entities_through = game.next_entity;
    game.as_guest(1, |_| {}).unwrap();
    test(&mut game);
}

/// Queues the guest's report of `x` on the floor and has the hub handle it.
fn report(game: &mut crate::game::Game<'_>, x: f64) {
    game.lan.as_mut().unwrap().hub.guests.update(0, |g| {
        g.inbox.push_back(InboxItem::Packet(
            S::MovePlayerPos(MovePlayerPos {
                x,
                y: 100.0,
                z: 0.5,
                flags: 1,
            }),
            None,
        ));
    });
    game.tick_lan_packets();
}

/// A player carried 12 blocks by `move_self` (a distance the speed check would refuse as one
/// report) whose client made the same move reports the matching position: accepted, with no
/// correction, and the player stands there.
#[test]
#[ignore = "daily"]
fn a_report_matching_a_move_self_is_accepted_without_a_correction() {
    with_hosted_guest(|game| {
        let entity = game.player(1).unwrap().entity();
        assert_eq!(
            entity.move_self(game, [12.0, 0.0, 0.0]),
            Ok([12.0, 0.0, 0.0])
        );
        let g = &game.lan.as_ref().unwrap().hub.guests[0];
        assert_eq!(g.position, [12.5, 100.0, 0.5], "the hub's copy follows");
        assert!(
            g.awaiting_teleport.is_none(),
            "the move told the client nothing"
        );
        report(game, 12.5);
        let g = &game.lan.as_ref().unwrap().hub.guests[0];
        assert!(
            g.awaiting_teleport.is_none(),
            "the matching report needed no correction"
        );
        assert_eq!(g.position, [12.5, 100.0, 0.5]);
    });
}

/// The same move whose client did not make it reports the old position: measured from the moved
/// server copy it is a move too far, and the usual path puts the player back with a teleport.
#[test]
#[ignore = "daily"]
fn a_report_that_missed_a_move_self_is_corrected_by_the_normal_path() {
    with_hosted_guest(|game| {
        let entity = game.player(1).unwrap().entity();
        assert_eq!(
            entity.move_self(game, [12.0, 0.0, 0.0]),
            Ok([12.0, 0.0, 0.0])
        );
        report(game, 0.5);
        let g = &game.lan.as_ref().unwrap().hub.guests[0];
        assert!(
            g.awaiting_teleport.is_some(),
            "the unpredicted move is corrected"
        );
        assert_eq!(g.position, [12.5, 100.0, 0.5], "the server copy stays");
    });
}
