use super::{connect_menu_test, spawn_menu_test};
use crate::game::{
    Game, RenderSnapshot, Screen, in_own_process,
    mount_menu::CHEST,
    native_entity_refs::tests::{with_client_game, with_game},
    native_hotbar_slot::hotbar_slot_tests::logged_in,
};
use std::time::{Duration, Instant};
use sunrise_client::{hud::HudBatch, items::ItemStack, menu::Input, mobs::Mob};
use sunrise_core::{geometry::Vec3, nbt::Tag};
use sunrise_protocol::{
    connection::ConnReader,
    item::Stack,
    packets::{
        configuration::Ping,
        play::{
            Clientbound as C, ContainerSetSlot, MountScreenOpen, OpenScreen, PlayerPosition,
            Serverbound as S,
        },
    },
};

fn packets_through_pong(game: &mut Game<'_>, reader: &mut ConnReader) -> Vec<S> {
    game.handle_packet(C::Ping(Ping { id: 26 })).unwrap();
    // Pong follows everything the handler queued, including an erroneous close.
    std::iter::from_fn(|| {
        let (id, body) = reader.recv().unwrap();
        match S::decode(id, &body).unwrap() {
            S::Pong(p) if p.id == 26 => None,
            packet => Some(packet),
        }
    })
    .collect()
}

fn open_packet(game: &mut Game<'_>, container: i32, name: &str) {
    let menu = game
        .remote
        .as_ref()
        .unwrap()
        .builtin
        .get("minecraft:menu")
        .unwrap()
        .id(name)
        .unwrap();
    game.handle_packet(C::OpenScreen(OpenScreen {
        container,
        menu,
        title: Tag::String("Test container".into()),
    }))
    .unwrap();
}

#[test]
#[ignore = "daily"]
fn redirect_to_pause_dismisses_the_received_container_once() {
    use mod_api::{
        ClientHost, Hooks, ModEntry, ScreenInitPostEvent, ScreenOpening, ScreenOpeningEvent,
        ScreenTarget,
    };
    use std::sync::{Arc, Mutex};
    use sunrise_client::{chunk::Chunk, containers::BlockEntity};

    struct RedirectChest(Arc<Mutex<Vec<usize>>>);
    #[mod_api::__subscriptions]
    impl Hooks for RedirectChest {
        fn screen_opening(
            &self,
            _: &dyn ClientHost,
            event: &mut ScreenOpeningEvent<'_>,
        ) -> Option<ScreenOpening> {
            (event.new.menu == Some("minecraft:generic_9x3"))
                .then_some(ScreenOpening::Vanilla(ScreenTarget::Pause))
        }

        fn screen_init_post(&self, _: &dyn ClientHost, event: &mut ScreenInitPostEvent<'_>) {
            if event.screen.id == "paused" {
                self.0.lock().unwrap().push(event.screen.slots);
            }
        }
    }

    in_own_process(
        "game::remote::tests::menu_packets_tests::redirect_to_pause_dismisses_the_received_container_once",
        || {
            let pause_slots = Arc::new(Mutex::new(Vec::new()));
            let mods = vec![ModEntry::new(
                "redirect_chest",
                Box::new(RedirectChest(pause_slots.clone())),
            )];
            mod_platform::testing::with_mods(mods.into(), || {
                with_client_game(|game| {
                    let mut reader = logged_in(game);
                    game.remote.as_mut().unwrap().level_load.finish();
                    assert_eq!(game.screen, Screen::Playing);
                    let key = (1, 64, 1);
                    let chest = game
                        .pack
                        .assets
                        .registry
                        .default_state("minecraft:chest")
                        .unwrap();
                    game.world
                        .chunks
                        .insert((0, 0), std::sync::Arc::new(Chunk::empty(0, 0)));
                    game.world.set(key.0, key.1, key.2, chest).unwrap();
                    let mut block_slots = vec![None; 27];
                    block_slots[0] = Some(ItemStack::new("minecraft:dirt", 2));
                    game.world
                        .block_entities
                        .insert(key, BlockEntity::Chest(block_slots.clone()));
                    game.inventory[9] = Some(ItemStack::new("minecraft:dirt", 3));
                    let player_slots = game.inventory.clone();
                    game.remote.as_mut().unwrap().use_target = Some([key.0, key.1, key.2]);

                    let window = 18;
                    open_packet(game, window, "minecraft:generic_9x3");
                    assert!(game.remote.as_ref().unwrap().menu.as_ref().is_none());
                    assert_eq!(game.screen, Screen::Paused);
                    assert!(game.container.is_none());
                    assert!(game.remote_menu_title().is_none());
                    // Pause initializes once, with only the player's inventory.
                    assert_eq!(*pause_slots.lock().unwrap(), [46]);
                    let closes: Vec<_> = packets_through_pong(game, &mut reader)
                        .into_iter()
                        .filter_map(|packet| match packet {
                            S::ContainerClose(close) => Some(close.container),
                            _ => None,
                        })
                        .collect();
                    assert_eq!(closes, [window]);

                    let stone = game.item_id("minecraft:stone");
                    assert_ne!(stone, 0);
                    // A chest slot and the first player slot of this received menu.
                    for slot in [0, 27] {
                        game.handle_packet(C::ContainerSetSlot(ContainerSetSlot {
                            container: window,
                            slot,
                            state: 1,
                            item: Some(Stack::new(stone, 4)),
                        }))
                        .unwrap();
                    }
                    assert_eq!(game.inventory, player_slots);
                    assert_eq!(
                        game.world.block_entities.get(&key).unwrap().slots(),
                        block_slots
                    );
                });
            });
        },
    );
}

#[test]
#[ignore = "daily"]
fn redirect_to_pause_dismisses_the_received_lectern_before_init() {
    use mod_api::{
        ClientHost, Hooks, ModEntry, ScreenInitPostEvent, ScreenOpening, ScreenOpeningEvent,
        ScreenTarget,
    };
    use std::sync::{Arc, Mutex};

    struct RedirectLectern(Arc<Mutex<Vec<Option<usize>>>>);
    #[mod_api::__subscriptions]
    impl Hooks for RedirectLectern {
        fn screen_opening(
            &self,
            host: &dyn ClientHost,
            event: &mut ScreenOpeningEvent<'_>,
        ) -> Option<ScreenOpening> {
            if event.new.id != "lectern" {
                return None;
            }
            let menu = host.local_player().unwrap().container_menu(host).unwrap();
            assert_eq!(menu.slot(host, 0).unwrap().unwrap().count(), 2);
            Some(ScreenOpening::Vanilla(ScreenTarget::Pause))
        }

        fn screen_init_post(&self, host: &dyn ClientHost, event: &mut ScreenInitPostEvent<'_>) {
            if event.screen.id == "paused" {
                let slots = host
                    .local_player()
                    .and_then(|player| player.container_menu(host))
                    .and_then(|menu| menu.slot_count(host));
                self.0.lock().unwrap().push(slots);
            }
        }
    }

    in_own_process(
        "game::remote::tests::menu_packets_tests::redirect_to_pause_dismisses_the_received_lectern_before_init",
        || {
            let pause_banks = Arc::new(Mutex::new(Vec::new()));
            let mods = vec![ModEntry::new(
                "redirect_lectern",
                Box::new(RedirectLectern(pause_banks.clone())),
            )];
            mod_platform::testing::with_mods(mods.into(), || {
                with_client_game(|game| {
                    let mut reader = logged_in(game);
                    game.remote.as_mut().unwrap().level_load.finish();
                    open_packet(game, 7, "minecraft:generic_9x3");
                    let copy = game.container.unwrap();
                    let stone = game.item_id("minecraft:stone");
                    assert_ne!(stone, 0);
                    game.handle_packet(C::ContainerSetSlot(ContainerSetSlot {
                        container: 7,
                        slot: 0,
                        state: 1,
                        item: Some(Stack::new(stone, 2)),
                    }))
                    .unwrap();

                    let lectern = 8;
                    open_packet(game, lectern, "minecraft:lectern");
                    // The listener sees the restored player bank, not the old chest or
                    // an installed lectern (whose menu isn't exposed by ClientHost).
                    assert_eq!(*pause_banks.lock().unwrap(), [Some(46)]);
                    assert_eq!(game.screen, Screen::Paused);
                    assert_eq!(game.remote_menu_id(), 0);
                    assert!(game.book.is_none());
                    assert!(game.container.is_none());
                    assert!(game.world.block_entities[&copy].slots()[0].is_none());
                    let closes: Vec<_> = packets_through_pong(game, &mut reader)
                        .into_iter()
                        .filter_map(|packet| match packet {
                            S::ContainerClose(close) => Some(close.container),
                            _ => None,
                        })
                        .collect();
                    assert_eq!(closes, [lectern]);
                });
            });
        },
    );
}

#[test]
#[ignore = "daily"]
fn a_new_window_opens_and_closes_even_with_inventory_already_showing() {
    use mod_api::{
        ClientHost, Hooks, ModEntry, ScreenClosingEvent, ScreenInitPostEvent, ScreenOpening,
        ScreenOpeningEvent, client::widgets::TextField,
    };
    use std::sync::{Arc, Mutex};

    const OLD: &str = "minecraft:generic_9x3";
    const NEW: &str = "minecraft:generic_9x6";
    struct Observe(Arc<Mutex<Vec<&'static str>>>);
    #[mod_api::__subscriptions]
    impl Hooks for Observe {
        fn screen_opening(
            &self,
            _: &dyn ClientHost,
            event: &mut ScreenOpeningEvent<'_>,
        ) -> Option<ScreenOpening> {
            if event.new.menu == Some(NEW) {
                assert_eq!(event.current.menu, Some(OLD));
                assert_eq!(event.current.rect[2..], [176.0, 168.0]);
                assert_eq!(event.current.slots, 63);
                assert_eq!(event.new.rect[2..], [176.0, 222.0]);
                assert_eq!(event.new.slots, 90);
                self.0.lock().unwrap().push("opening");
            }
            None
        }

        fn screen_closing(&self, _: &dyn ClientHost, event: &mut ScreenClosingEvent<'_>) {
            if event.screen.id == "inventory" {
                assert_eq!(event.screen.menu, Some(OLD));
                assert_eq!(event.screen.rect[2..], [176.0, 168.0]);
                assert_eq!(event.screen.slots, 63);
                self.0.lock().unwrap().push("closing");
            }
        }

        fn screen_init_post(&self, _: &dyn ClientHost, event: &mut ScreenInitPostEvent<'_>) {
            match event.screen.menu {
                Some(OLD) => {
                    let field = event
                        .widgets
                        .add_text_field(TextField::new([10.0, 20.0, 80.0, 20.0], 32));
                    assert!(event.widgets.set_initial_focus(field));
                }
                Some(NEW) => {
                    assert_eq!(event.screen.rect[2..], [176.0, 222.0]);
                    assert_eq!(event.screen.slots, 90);
                    self.0.lock().unwrap().push("init");
                }
                _ => {}
            }
        }
    }

    in_own_process(
        "game::remote::tests::menu_packets_tests::a_new_window_opens_and_closes_even_with_inventory_already_showing",
        || {
            let events = Arc::new(Mutex::new(Vec::new()));
            let mods = vec![ModEntry::new(
                "observe_replaced_window",
                Box::new(Observe(events.clone())),
            )];
            mod_platform::testing::with_mods(mods.into(), || {
                with_client_game(|game| {
                    let mut reader = logged_in(game);
                    game.remote.as_mut().unwrap().level_load.finish();
                    game.render_snapshot.set(Some(RenderSnapshot {
                        framebuffer: game.gui_frame_now().0,
                        prepared_generation: None,
                        staged_prepared_draws: 0,
                    }));
                    game.pad.menu.keyboard = true;
                    open_packet(game, 7, OLD);
                    assert_eq!(game.remote_menu_id(), 7);
                    assert!(game.screen_state.widgets.focused_id().is_some());
                    assert!(game.pad.menu.focus.is_some());
                    let generation = game.remote.as_ref().unwrap().menu.generation;
                    assert_eq!(
                        game.screen_state.observed.as_ref().unwrap().menu_generation,
                        Some(generation)
                    );

                    open_packet(game, 8, NEW);
                    assert_eq!(*events.lock().unwrap(), ["opening", "closing", "init"]);
                    assert_eq!(game.remote_menu_id(), 8);
                    let new_generation = game.remote.as_ref().unwrap().menu.generation;
                    assert_ne!(new_generation, generation);
                    assert_eq!(
                        game.screen_state.observed.as_ref().unwrap().menu_generation,
                        Some(new_generation)
                    );
                    assert!(game.screen_state.widgets.focused_id().is_none());
                    assert!(game.pad.menu.focus.is_none());
                    assert!(
                        !packets_through_pong(game, &mut reader)
                            .into_iter()
                            .any(|p| matches!(p, S::ContainerClose(_)))
                    );
                });
            });
        },
    );
}

#[test]
#[ignore = "daily"]
fn rejected_menu_packets_retire_the_previous_client_menu() {
    use crate::game::{RenderSnapshot, native_hotbar_slot::hotbar_slot_tests::logged_in};
    use mod_api::{ClientHost, Hooks, ModEntry, ScreenOpening, ScreenOpeningEvent};
    use std::sync::{Arc, Mutex};

    struct ObserveShulker(Arc<Mutex<Option<[f32; 4]>>>);
    #[mod_api::__subscriptions]
    impl Hooks for ObserveShulker {
        fn screen_opening(
            &self,
            _: &dyn ClientHost,
            event: &mut ScreenOpeningEvent<'_>,
        ) -> Option<ScreenOpening> {
            if event.new.menu == Some("minecraft:shulker_box") {
                *self.0.lock().unwrap() = Some(event.new.rect);
            }
            None
        }
    }

    in_own_process(
        "game::remote::tests::menu_packets_tests::rejected_menu_packets_retire_the_previous_client_menu",
        || {
            with_game(|game| {
                let mut reader = logged_in(game);
                game.remote.as_mut().unwrap().level_load.finish();
                let remote = game.remote.as_mut().unwrap();
                remote.menu.set(Some((7, "minecraft:generic_9x3".into())));
                let generation = remote.menu.generation;
                game.set_screen(Screen::Inventory);
                game.carried = Some(ItemStack::new("minecraft:stone", 1));
                game.handle_packet(C::OpenScreen(OpenScreen {
                    container: 7,
                    menu: -1,
                    title: Tag::String("unsupported".into()),
                }))
                .unwrap();
                let remote = game.remote.as_ref().unwrap();
                assert!(remote.menu.as_ref().is_none());
                assert_ne!(remote.menu.generation, generation);
                assert!(game.carried.is_none());
                assert_eq!(game.screen, Screen::Playing);
                assert!(
                    packets_through_pong(game, &mut reader)
                        .into_iter()
                        .any(|p| { matches!(p, S::ContainerClose(close) if close.container == 7) })
                );

                // A subsequent valid packet can open a shulker menu without a backing block.
                game.title = None;
                game.render_snapshot.set(Some(RenderSnapshot {
                    framebuffer: game.gui_frame_now().0,
                    prepared_generation: None,
                    staged_prepared_draws: 0,
                }));
                let menu = game
                    .remote
                    .as_ref()
                    .unwrap()
                    .builtin
                    .get("minecraft:menu")
                    .unwrap()
                    .id("minecraft:shulker_box")
                    .unwrap();
                let opening = Arc::new(Mutex::new(None));
                let mods = vec![ModEntry::new(
                    "shulker_observer",
                    Box::new(ObserveShulker(opening.clone())),
                )];
                mod_platform::testing::with_mods(mods.into(), || {
                    let packet = C::OpenScreen(OpenScreen {
                        container: 8,
                        menu,
                        title: Tag::String("Shulker".into()),
                    })
                    .encode();
                    let mut reader = sunrise_protocol::buf::Reader::new(&packet);
                    game.handle_packet(C::decode(reader.varint().unwrap(), reader.rest()).unwrap())
                        .unwrap();
                    assert_eq!(game.remote_menu().0, 8);
                    let accepted = game.screen_state.observed.as_ref().unwrap();
                    assert_eq!(accepted.menu.as_deref(), Some("minecraft:shulker_box"));
                    assert_eq!(accepted.rect[2..], [176.0, 166.0]);
                    assert_eq!(*opening.lock().unwrap(), Some(accepted.rect));
                });
            });
        },
    );
}

#[test]
#[ignore = "daily"]
fn rejected_mounts_preserve_the_previous_client_menu_without_sending_close() {
    in_own_process(
        "game::remote::tests::menu_packets_tests::rejected_mounts_preserve_the_previous_client_menu_without_sending_close",
        || {
            with_game(|game| {
                let (mut reader, _writer) = connect_menu_test(game);
                spawn_menu_test(game);
                let zombie = game
                    .res
                    .mob_types()
                    .get("minecraft:zombie")
                    .unwrap()
                    .clone();
                game.mobs.push(Mob::new(41, zombie, Vec3::ZERO, 0.0));
                let previous = (7, "minecraft:generic_9x3".to_owned());
                let remote = game.remote.as_mut().unwrap();
                remote.menu.set(Some(previous.clone()));
                let generation = remote.menu.generation;
                game.set_screen(Screen::Inventory);
                let carried = ItemStack::new("minecraft:stone", 3);
                game.carried = Some(carried.clone());
                for entity in [i32::MAX, 41] {
                    game.handle_packet(C::MountScreenOpen(MountScreenOpen {
                        container: 8,
                        columns: 6,
                        entity,
                    }))
                    .unwrap();
                    let remote = game.remote.as_ref().unwrap();
                    assert_eq!(remote.menu.as_ref(), Some(&previous));
                    assert_eq!(remote.menu.generation, generation);
                    assert_eq!(game.carried.as_ref(), Some(&carried));
                    assert_eq!(game.screen, Screen::Inventory);
                    assert!(
                        !packets_through_pong(game, &mut reader)
                            .into_iter()
                            .any(|p| matches!(p, S::ContainerClose(_)))
                    );
                }
            });
        },
    );
}

#[test]
#[ignore = "daily"]
fn a_mount_chest_beyond_the_slot_range_ends_the_connection() {
    in_own_process(
        "game::remote::tests::menu_packets_tests::a_mount_chest_beyond_the_slot_range_ends_the_connection",
        || {
            // `new SimpleContainer(getInventorySize(inventoryColumns))` is built
            // before the entity is looked at: a chest that cannot be built ends the
            // connection for a horse, a nautilus and a missing entity alike.
            for (species, columns) in [
                (Some("minecraft:horse"), i32::MAX),
                (Some("minecraft:horse"), -1),
                (Some("minecraft:nautilus"), -1),
                (None, i32::MAX),
            ] {
                with_game(|game| {
                    let (_reader, _writer) = connect_menu_test(game);
                    spawn_menu_test(game);
                    if let Some(species) = species {
                        let kind = game.res.mob_types().get(species).unwrap().clone();
                        game.mobs.push(Mob::new(41, kind, Vec3::ZERO, 0.0));
                    }
                    game.handle_packet(C::MountScreenOpen(MountScreenOpen {
                        container: 8,
                        columns,
                        entity: 41,
                    }))
                    .unwrap();
                    assert!(game.mount_menu.opened_mob().is_none());
                    let deadline = Instant::now() + Duration::from_secs(5);
                    while game.remote.is_some() && Instant::now() < deadline {
                        game.poll_remote().unwrap();
                        std::thread::yield_now();
                    }
                    assert!(
                        game.remote.is_none(),
                        "a mount chest of {columns} columns for {species:?} must disconnect"
                    );
                });
            }
        },
    );
}

#[test]
#[ignore = "daily"]
fn remote_mount_is_installed_before_screen_init_and_keeps_all_columns() {
    use mod_api::{ClientHost, Hooks, ModEntry, ScreenInitPostEvent, client::widgets::TextField};
    use std::sync::{Arc, Mutex};
    use sunrise_client::widgets::{Kind, Target};

    const FOCUS_RECT: [f32; 4] = [10.0, 20.0, 80.0, 20.0];

    // Listening only to Init.Post leaves screen_opening disabled. The menu
    // must still be installed when Gui.setScreen publishes the new view.
    struct ObserveMenu(Arc<Mutex<Vec<Option<String>>>>);
    #[mod_api::__subscriptions]
    impl Hooks for ObserveMenu {
        fn screen_init_post(&self, _: &dyn ClientHost, event: &mut ScreenInitPostEvent<'_>) {
            if event.screen.id == "inventory" {
                self.0
                    .lock()
                    .unwrap()
                    .push(event.screen.menu.map(str::to_owned));
                let widget = event.widgets.add_text_field(TextField::new(FOCUS_RECT, 32));
                assert!(event.widgets.set_initial_focus(widget));
            }
        }
    }

    in_own_process(
        "game::remote::tests::menu_packets_tests::remote_mount_is_installed_before_screen_init_and_keeps_all_columns",
        || {
            let observed = Arc::new(Mutex::new(Vec::new()));
            let mods = vec![ModEntry::new(
                "mount_observer",
                Box::new(ObserveMenu(observed.clone())),
            )]
            .into();
            mod_platform::testing::with_mods(mods, || {
                with_game(|game| {
                    let (mut reader, _writer) = connect_menu_test(game);
                    spawn_menu_test(game);
                    game.handle_packet(C::PlayerPosition(PlayerPosition {
                        teleport: 1,
                        position: [0.5, 65.0, 0.5],
                        delta: [0.0; 3],
                        yaw: 0.0,
                        pitch: 0.0,
                        relatives: 0,
                    }))
                    .unwrap();
                    game.remote.as_mut().unwrap().level_load.finish();
                    game.pad.menu.keyboard = true;
                    let open = |game: &mut Game<'_>, container, entity, species, columns| {
                        let ty = game.res.mob_types().get(species).unwrap().clone();
                        game.mobs.push(Mob::new(entity as u32, ty, Vec3::ZERO, 0.0));
                        game.handle_packet(C::MountScreenOpen(MountScreenOpen {
                            container,
                            columns,
                            entity,
                        }))
                        .unwrap();
                        assert_eq!(game.screen, Screen::Inventory);
                        assert_eq!(game.mount_menu.opened_mob(), Some(entity as u32));
                    };
                    open(game, 8, 41, "minecraft:horse", 6);
                    assert_eq!(
                        *observed.lock().unwrap(),
                        [Some("sunrise:mount6".to_owned())]
                    );
                    assert_eq!(game.mount_menu_columns(), Some(6));
                    assert_eq!(game.slot_count(), 56);
                    let last = CHEST + 17;
                    assert_eq!(game.mount_slot_position(last), Some((170.0, 54.0)));
                    let batch = HudBatch::scratch([854, 480]);
                    let (ox, oy) = game.inventory_origin(&batch);
                    let hovered = game.slot_at(&batch, ox + 171.0, oy + 55.0);
                    assert_eq!(hovered, Some(last));
                    game.handle_packet(C::ContainerSetSlot(ContainerSetSlot {
                        container: 8,
                        slot: 19,
                        state: 5,
                        item: Some(Stack::new(game.item_id("minecraft:stone"), 3)),
                    }))
                    .unwrap();
                    assert_eq!(game.slot_view(last).unwrap().count, 3);
                    assert!(game.remote_menu_ops(&[(hovered, 0, Input::Pickup)]));
                    assert!(game.slot_view(last).is_none());
                    assert_eq!(game.carried.as_ref().unwrap().count, 3);
                    let packets = packets_through_pong(game, &mut reader);
                    assert!(packets.into_iter().any(|p| matches!(p,
                    S::ContainerClick(click) if (click.container, click.state, click.slot) == (8, 5, 19))));

                    let previous = game.screen_state.widgets.focused_id().unwrap();
                    assert_eq!(game.remote_menu().0, 8);
                    // Replace window 8 in place. `HorseInventoryMenu` lays out no
                    // chest for negative columns, even when its backing size wraps positive.
                    open(game, 10, 43, "minecraft:horse", -1431655764);
                    assert_eq!(
                        *observed.lock().unwrap(),
                        [
                            Some("sunrise:mount6".to_owned()),
                            Some("sunrise:mount0".to_owned())
                        ]
                    );
                    let current = game.screen_state.widgets.focused_id().unwrap();
                    assert_ne!(current, previous);
                    assert_eq!(
                        game.pad.menu.focus,
                        Some(Target {
                            rect: FOCUS_RECT,
                            kind: Kind::Mounted {
                                id: current.raw(),
                                field: true
                            },
                        })
                    );
                    assert_eq!(game.pad.menu.origin, Some(FOCUS_RECT));
                    assert_eq!(game.mount_menu_columns(), Some(0));
                    assert_eq!(game.slot_count(), 38);
                    assert_eq!(game.mount_slot_position(CHEST), None);
                    game.set_screen(Screen::Playing);
                    open(game, 9, 42, "minecraft:zombie_nautilus", 6);
                    assert_eq!(game.mount_menu_columns(), Some(0));
                    assert_eq!(game.slot_count(), 38);
                    assert_eq!(game.mount_slot_position(CHEST), None);
                    game.handle_packet(C::ContainerSetSlot(ContainerSetSlot {
                        container: 9,
                        slot: 2,
                        state: 1,
                        item: Some(Stack::new(game.item_id("minecraft:stone"), 1)),
                    }))
                    .unwrap();
                    assert_eq!(game.slot_view(9).unwrap().count, 1);
                });
            });
        },
    );
}
