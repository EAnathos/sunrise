use super::*;
use mod_api::{
    ClientHost, Flow, Hooks, InteractionKeyMappingTriggeredEvent, KeyMappingPreEvent, ModEntry,
    ScreenClosingEvent, ScreenOpeningEvent,
};
use mod_platform::testing::with_mods;
use std::sync::{Arc, Mutex};

/// A mod that hears `screen_opening` and passes.
struct Passer;
#[mod_api::__subscriptions]
impl Hooks for Passer {
    fn screen_opening(
        &self,
        _host: &dyn ClientHost,
        _event: &mut ScreenOpeningEvent<'_>,
    ) -> Option<ScreenOpening> {
        None
    }
}
/// A mod with no screen hook.
struct Idle;
#[mod_api::__subscriptions]
impl Hooks for Idle {}

/// The creative screen keeps its two tab rows clear: one strip above the window
/// and one below it, each as wide as the window and a tab row deep (vanilla's
/// `CreativeModeInventoryScreen` tab buttons, 28 px outside the 195x136 window).
#[test]
#[ignore = "daily"]
fn the_creative_screen_excludes_its_two_tab_rows() {
    with_mods(Vec::new().into(), || {
        crate::game::native_entity_refs::tests::with_game(|game| {
            game.screen = Screen::Creative;
            let batch = HudBatch::scratch([854, 480]);
            let image = game.container_image(&batch);
            let (x, y) = (image.left as f32, image.top as f32);
            let areas = game.screen_own_exclusion(&batch);
            assert_eq!(areas[0], [x, y - 28.0, 195.0, 28.0]);
            assert_eq!(areas[1], [x, y + 136.0, 195.0, 28.0]);
        });
    });
}

struct KeyProbe(Arc<Mutex<Vec<String>>>);
#[mod_api::__subscriptions]
impl Hooks for KeyProbe {
    fn interaction_key_mapping_triggered(
        &self,
        _host: &mut dyn ClientHost,
        event: &mut InteractionKeyMappingTriggeredEvent,
    ) -> Flow {
        self.0
            .lock()
            .unwrap()
            .push(format!("{:?}:{:?}", event.key, event.attempt));
        match event.key {
            InteractionKey::Attack => {
                event.swing_hand = false;
                Flow::Cancel
            }
            InteractionKey::Use => Flow::Cancel,
            _ => Flow::Continue,
        }
    }
}

/// Each key reaches a listener as its own kind; a cancelled attack that clears
/// `swing_hand` reports no swing, a cancelled use keeps its swing, and an
/// uncancelled pick goes on.
#[test]
#[ignore = "daily"]
fn an_interaction_key_reaches_a_mod_as_its_kind_and_can_be_cancelled() {
    let log = Arc::new(Mutex::new(Vec::new()));
    let mods = vec![ModEntry::new("keys", Box::new(KeyProbe(log.clone())))].into();
    with_mods(mods, || {
        crate::game::native_entity_refs::tests::with_game(|game| {
            let hand = Hand::Main;
            assert_eq!(
                game.native_interaction(InteractionKey::Attack, hand, InteractionAttempt::Held)
                    .canceled_swing(),
                Some(false)
            );
            assert_eq!(
                game.native_interaction(InteractionKey::Use, hand, InteractionAttempt::Press)
                    .canceled_swing(),
                Some(true)
            );
            assert_eq!(
                game.native_interaction(InteractionKey::PickBlock, hand, InteractionAttempt::Press)
                    .canceled_swing(),
                None
            );
        });
    });
    assert_eq!(take(&log), ["Attack:Held", "Use:Press", "PickBlock:Press"]);
}

struct MappingProbe(Arc<Mutex<Vec<String>>>);
#[mod_api::__subscriptions]
impl Hooks for MappingProbe {
    fn key_mapping_pre(&self, _host: &mut dyn ClientHost, event: &mut KeyMappingPreEvent) -> Flow {
        self.0
            .lock()
            .unwrap()
            .push(format!("{}:{}", event.mapping, event.pressed));
        Flow::Cancel
    }
}

/// Cancels the second press it hears and no other: an allowed down, then a cancelled repeat.
struct CancelSecondPress(Arc<Mutex<usize>>);
#[mod_api::__subscriptions]
impl Hooks for CancelSecondPress {
    fn key_mapping_pre(&self, _host: &mut dyn ClientHost, event: &mut KeyMappingPreEvent) -> Flow {
        let mut heard = self.0.lock().unwrap();
        if event.pressed {
            *heard += 1;
            if *heard == 2 {
                return Flow::Cancel;
            }
        }
        Flow::Continue
    }
}

/// A cancelled repeat keeps the hold an accepted press made, while a cancelled first press
/// is never held, nor are its repeats.
#[test]
#[ignore = "daily"]
fn a_cancelled_repeat_keeps_the_hold_and_a_cancelled_first_press_is_never_held() {
    use winit::keyboard::KeyCode;
    let heard = Arc::new(Mutex::new(0));
    let mods = vec![ModEntry::new(
        "second",
        Box::new(CancelSecondPress(heard.clone())),
    )]
    .into();
    with_mods(mods, || {
        crate::game::native_entity_refs::tests::with_game(|game| {
            game.title = None;
            game.screen = Screen::Playing;
            let space = KeyCode::Space;
            // The first down is allowed and held; its repeat is cancelled but the hold stays.
            game.physical_keys.insert(space);
            assert!(!game.key_press_canceled(space, true, false));
            game.physical_keys.insert(space);
            assert!(game.key_press_canceled(space, true, true));
            assert!(game.physical_keys.contains(&space));
            assert!(!game.rejected_keys.contains(&space));
        });
    });
    let mods = vec![ModEntry::new(
        "mapping",
        Box::new(MappingProbe(Arc::new(Mutex::new(Vec::new())))),
    )]
    .into();
    with_mods(mods, || {
        crate::game::native_entity_refs::tests::with_game(|game| {
            game.title = None;
            game.screen = Screen::Playing;
            let space = KeyCode::Space;
            // A cancelled first press is not held, and neither is its repeat.
            game.physical_keys.insert(space);
            assert!(game.key_press_canceled(space, true, false));
            assert!(!game.physical_keys.contains(&space));
            game.physical_keys.insert(space);
            assert!(game.key_press_canceled(space, true, true));
            assert!(!game.physical_keys.contains(&space));
            // Its release clears the rejection.
            assert!(!game.key_press_canceled(space, false, false));
            assert!(!game.rejected_keys.contains(&space));
        });
    });
}

/// A cancelled press of a mapping is dropped while playing, and only then asked; the
/// release of the same key is asked too but never canceled, so nothing stays held.
#[test]
#[ignore = "daily"]
fn a_cancelled_mapping_press_is_dropped_and_its_release_is_not() {
    let log = Arc::new(Mutex::new(Vec::new()));
    let mods = vec![ModEntry::new(
        "mapping",
        Box::new(MappingProbe(log.clone())),
    )]
    .into();
    with_mods(mods, || {
        crate::game::native_entity_refs::tests::with_game(|game| {
            game.title = None;
            game.screen = Screen::Playing;
            assert!(game.key_mapping_canceled(Some("key.keyboard.space"), true));
            assert!(!game.key_mapping_canceled(Some("key.keyboard.space"), false));
            game.screen = Screen::Inventory;
            assert!(!game.key_mapping_canceled(Some("key.keyboard.space"), true));
        });
    });
    assert_eq!(take(&log), ["key.jump:true", "key.jump:false"]);
}

struct Probe {
    log: Arc<Mutex<Vec<String>>>,
    answer: Arc<Mutex<Option<ScreenOpening>>>,
}
#[mod_api::__subscriptions]
impl Hooks for Probe {
    fn screen_opening(
        &self,
        _host: &dyn ClientHost,
        event: &mut ScreenOpeningEvent<'_>,
    ) -> Option<ScreenOpening> {
        self.log
            .lock()
            .unwrap()
            .push(format!("opening {}->{}", event.current.id, event.new.id));
        self.answer.lock().unwrap().clone()
    }
    fn screen_closing(&self, _host: &dyn ClientHost, event: &mut ScreenClosingEvent<'_>) {
        self.log
            .lock()
            .unwrap()
            .push(format!("closing {}", event.screen.id));
    }
}

/// Runs `test` on a client game with one probe mod; the probe's log and answer.
fn run(
    test: impl FnOnce(&mut Game<'_>, &Arc<Mutex<Vec<String>>>, &Arc<Mutex<Option<ScreenOpening>>>),
) {
    let log = Arc::new(Mutex::new(Vec::new()));
    let answer = Arc::new(Mutex::new(None));
    let mods = vec![
        ModEntry::new("passer", Box::new(Passer)),
        ModEntry::new(
            "screens",
            Box::new(Probe {
                log: log.clone(),
                answer: answer.clone(),
            }),
        ),
    ]
    .into();
    with_game_of(mods, |game| test(game, &log, &answer));
}
/// A client game with a player, under `mods`.
fn with_game_of(mods: Arc<[ModEntry]>, test: impl FnOnce(&mut Game<'_>)) {
    with_mods(mods, || {
        crate::game::native_entity_refs::tests::with_game(|game| {
            game.options.execution_role = ExecutionRole::Client;
            game.player = Some(
                sunrise_client::motion::PlayerMotion::new(
                    game.motion,
                    sunrise_core::geometry::Vec3::ZERO,
                )
                .unwrap(),
            );
            test(game);
        });
    });
}

/// Only a mod that listens to `screen_opening` or `screen_closing` makes a screen
/// change a hook call; a mod with neither leaves it a plain assignment, and a mod
/// screen's entry still releases the keys.
#[test]
#[ignore = "daily"]
fn a_mod_with_no_screen_hook_leaves_set_screen_plain() {
    with_game_of(vec![ModEntry::new("idle", Box::new(Idle))].into(), |game| {
        game.insert_device_key(KeyCode::KeyW);
        game.set_screen(Screen::Mod);
        assert_eq!(game.screen, Screen::Mod);
        assert!(game.keys.is_empty());
    });
}
fn take(log: &Arc<Mutex<Vec<String>>>) -> Vec<String> {
    std::mem::take(&mut *log.lock().unwrap())
}

/// Opening fires once, before the change, and the old screen's closing
/// follows it (`ScreenEvent.Opening`, then `.Closing`): none for the null
/// screen the game plays on, one for each screen it leaves.
#[test]
#[ignore = "daily"]
fn a_new_screen_fires_opening_then_closing_of_the_old_one() {
    run(|game, log, _| {
        game.set_screen(Screen::Inventory);
        assert_eq!(game.screen, Screen::Inventory);
        assert_eq!(take(log), ["opening playing->inventory"]);
        game.set_screen(Screen::Playing);
        assert_eq!(game.screen, Screen::Playing);
        assert_eq!(
            take(log),
            ["opening inventory->playing", "closing inventory"]
        );
    });
}

#[test]
#[ignore = "daily"]
fn cancelling_opening_keeps_the_current_screen() {
    run(|game, log, answer| {
        game.set_screen(Screen::Paused);
        take(log);
        *answer.lock().unwrap() = Some(ScreenOpening::Cancel);
        game.set_screen(Screen::Options);
        assert_eq!(game.screen, Screen::Paused);
        assert_eq!(take(log), ["opening paused->options"]);
    });
}

#[test]
#[ignore = "daily"]
fn replacing_opening_opens_the_mods_screen_instead() {
    run(|game, log, answer| {
        game.set_screen(Screen::Paused);
        take(log);
        *answer.lock().unwrap() = Some(ScreenOpening::ModScreen);
        game.set_screen(Screen::Options);
        assert_eq!(game.screen, Screen::Mod);
        // The second mod answered: the screen is its own, not the passer's.
        assert_eq!(game.mod_screen(), Some("screens"));
        // One Opening, for the screen asked for: the replacement does not fire it again.
        assert_eq!(take(log), ["opening paused->options", "closing paused"]);
        *answer.lock().unwrap() = None;
        game.close_mod_screen();
        assert_eq!(game.screen, Screen::Playing);
        assert_eq!(game.mod_screen(), None);
        assert_eq!(take(log), ["opening mod->playing", "closing mod"]);
    });
}

#[test]
#[ignore = "daily"]
fn the_same_screen_again_fires_nothing() {
    run(|game, log, _| {
        game.set_screen(Screen::Playing);
        assert!(take(log).is_empty());
        game.set_screen(Screen::Inventory);
        take(log);
        game.set_screen(Screen::Inventory);
        assert!(take(log).is_empty());
    });
}

fn observed(id: &'static str, overlay: bool) -> Option<ObservedScreen> {
    Some(ObservedScreen {
        id,
        overlay,
        mod_screen: None,
        menu: None,
        menu_generation: None,
        dialog_key: None,
        title: None,
        rect: [0.0; 4],
        screen_size: [0.0; 2],
        slots: 0,
        mouse: [0.0; 2],
        partial_tick: 0.0,
        regions: Vec::new(),
    })
}

/// An overlay (here a sign editor) is announced as a screen is: Opening
/// when it shows, Opening back to `playing` and Closing when it goes. A
/// `Screen` the observer sees change was announced by `set_screen`, so it
/// is not announced twice.
#[test]
#[ignore = "daily"]
fn an_overlay_fires_opening_then_closing_through_the_observer() {
    run(|game, log, _| {
        game.observe_change(observed("sign_editor", true));
        assert_eq!(take(log), ["opening playing->sign_editor"]);
        game.observe_change(observed("sign_editor", true));
        assert!(take(log).is_empty());
        game.observe_change(None);
        assert_eq!(
            take(log),
            ["opening sign_editor->playing", "closing sign_editor"]
        );
        game.observe_change(observed("inventory", false));
        game.observe_change(None);
        assert!(take(log).is_empty());
        game.observe_change(observed("inventory", false));
        game.observe_change(observed("sign_editor", true));
        assert_eq!(take(log), ["opening playing->sign_editor"]);
    });
}

/// An overlay opens through `open_screen_overlay`: Opening fires before it is
/// set, once, and the frame's observer does not announce it again.
#[test]
#[ignore = "daily"]
fn an_overlay_fires_opening_before_it_opens() {
    run(|game, log, _| {
        game.open_sign_editor((0, 64, 0), true);
        assert!(game.sign_edit.is_some());
        assert_eq!(take(log), ["opening playing->sign_editor"]);
        game.observe_screen();
        assert!(take(log).is_empty());
    });
}

/// A title screen asked for through `Title::set_mode` opens once the game
/// fired `screen_opening` (then `screen_closing` for the one it leaves),
/// and `Cancel` keeps the title screen shown.
#[test]
#[ignore = "daily"]
fn a_title_screen_opens_through_screen_opening() {
    use sunrise_client::title::Mode;
    run(|game, log, answer| {
        // No saves: Singleplayer opens Create New World.
        let saves = std::env::temp_dir().join("sunrise-title-gate-test-no-saves");
        game.title = Some(game.new_title(saves));
        game.settle_title_mode();
        assert!(game.title.as_ref().unwrap().gated);
        *answer.lock().unwrap() = Some(ScreenOpening::Cancel);
        game.title.as_mut().unwrap().enter_singleplayer();
        assert!(matches!(game.title.as_ref().unwrap().mode, Mode::Main));
        game.settle_title_mode();
        assert!(matches!(game.title.as_ref().unwrap().mode, Mode::Main));
        assert_eq!(take(log), ["opening title->world_create"]);
        *answer.lock().unwrap() = None;
        game.title.as_mut().unwrap().enter_singleplayer();
        game.settle_title_mode();
        assert!(matches!(
            game.title.as_ref().unwrap().mode,
            Mode::Create { .. }
        ));
        assert_eq!(take(log), ["opening title->world_create", "closing title"]);
        game.settle_title_mode();
        assert!(take(log).is_empty());
    });
}

#[test]
#[ignore = "daily"]
fn title_hook_requests_one_orderly_quit() {
    use crate::game::EventLoopCtl;
    use crate::game::native_entity_refs::tests::{run_fresh_cases, with_client_game};
    use mod_api::{ClientStoppingEvent, ScreenKeyPressedPreEvent};
    use std::cell::Cell;
    use winit::event_loop::ControlFlow;

    if run_fresh_cases(
        "game::native_hooks::base::screen_open_tests::title_hook_requests_one_orderly_quit",
        "SUNRISE_CLIENT_QUIT_CHILD",
        &["title"],
    ) {
        return;
    }

    struct QuitProbe(Arc<Mutex<Vec<(&'static str, bool)>>>);
    #[mod_api::__subscriptions]
    impl Hooks for QuitProbe {
        fn screen_key_pressed_pre(
            &self,
            host: &dyn ClientHost,
            event: &mut ScreenKeyPressedPreEvent<'_>,
        ) -> Flow {
            if event.screen.id != "title" {
                return Flow::Continue;
            }
            let accepted = host.request_client_quit();
            let duplicate = host.request_client_quit();
            self.0
                .lock()
                .unwrap()
                .extend([("request", accepted), ("request", duplicate)]);
            Flow::Cancel
        }

        fn client_stopping(&self, host: &mut dyn ClientHost, _: &mut ClientStoppingEvent) {
            let accepted = host.request_client_quit();
            self.0.lock().unwrap().push(("stopping", accepted));
        }
    }

    struct QuitLoop(Cell<usize>);
    impl EventLoopCtl for QuitLoop {
        fn exit(&self) {
            self.0.set(self.0.get() + 1);
        }

        fn set_control_flow(&self, _: ControlFlow) {}
    }

    let log = Arc::new(Mutex::new(Vec::new()));
    let mods = vec![ModEntry::new("quit", Box::new(QuitProbe(log.clone())))].into();
    with_mods(mods, || {
        with_client_game(|game| {
            game.title = Some(game.new_title(game.save.root.clone()));
            let event_loop = QuitLoop(Cell::new(0));
            let batch = HudBatch::scratch([854, 480]);
            let screen = game.title_screen_view(&batch).unwrap();
            let mut canceled = false;
            game.native_screen_key_pressed_pre(&screen, "key.keyboard.q", false, 0, &mut canceled);
            let requests = [("request", true), ("request", false)];
            assert_eq!(*log.lock().unwrap(), requests);
            assert_eq!(event_loop.0.get(), 0);

            game.idle(&event_loop);
            assert_eq!(event_loop.0.get(), 1);
            assert!(game.error.is_none(), "quit failed: {:?}", game.error);
            assert_eq!(*log.lock().unwrap(), requests);

            game.shut_down();
            assert_eq!(
                *log.lock().unwrap(),
                [("request", true), ("request", false), ("stopping", false)]
            );
        });
    });
}

/// `Vanilla` opens another vanilla screen where it can: the death screen's
/// way to the title ends on the server list, while the same title target
/// asked for in the world keeps the screen asked for.
#[test]
#[ignore = "daily"]
fn replacing_opening_opens_another_vanilla_screen_where_it_can() {
    use mod_api::ScreenTarget;
    run(|game, log, answer| {
        let saves = std::env::temp_dir().join("sunrise-title-gate-test-no-saves");
        game.title = None;
        game.set_screen(Screen::Dead);
        take(log);
        *answer.lock().unwrap() = Some(ScreenOpening::Vanilla(ScreenTarget::Multiplayer));
        // Leaving the world: no title screen opens in it.
        game.set_screen(Screen::Playing);
        assert_eq!(game.screen, Screen::Playing);
        game.show_title(game.new_title(saves));
        assert_eq!(game.title.as_ref().unwrap().mode.id(), "multiplayer");
        // The replacement fires nothing again.
        assert_eq!(
            take(log),
            [
                "opening dead->playing",
                "closing dead",
                "opening playing->title"
            ]
        );
    });
}

/// `ModScreen` opens the mod's screen over the title's screens with no world,
/// and Escape or the controller's Back returns to the title screen.
#[test]
#[ignore = "daily"]
fn replacing_a_title_screen_opens_the_mods_screen_over_the_title() {
    use sunrise_client::title::Mode;
    run(|game, log, answer| {
        let saves = std::env::temp_dir().join("sunrise-title-gate-test-no-saves");
        game.player = None;
        game.title = Some(game.new_title(saves));
        game.settle_title_mode();
        let back: [fn(&mut Game<'_>); 2] = [
            |game| game.key_pressed(KeyCode::Escape, KeyCode::Escape).unwrap(),
            |game| game.pad_back().unwrap(),
        ];
        for back in back {
            *answer.lock().unwrap() = Some(ScreenOpening::ModScreen);
            game.title.as_mut().unwrap().set_mode(Mode::Select {
                worlds: Vec::new(),
                selected: None,
            });
            game.settle_title_mode();
            assert_eq!(game.screen, Screen::Mod);
            assert_eq!(game.mod_screen(), Some("screens"));
            assert!(matches!(game.title.as_ref().unwrap().mode, Mode::Main));
            assert_eq!(take(log), ["opening title->world_select", "closing title"]);
            *answer.lock().unwrap() = None;
            back(game);
            assert_eq!(game.screen, Screen::Playing);
            assert!(matches!(game.title.as_ref().unwrap().mode, Mode::Main));
            assert_eq!(take(log), ["opening mod->title", "closing mod"]);
        }
    });
}

/// The title appearing (a world closed) and going (a world opened) fires
/// `screen_opening`, then `screen_closing` for what it leaves, before the
/// change, so the frame's observer has nothing left to announce. With no
/// world, `Cancel` doesn't keep the title shut.
#[test]
#[ignore = "daily"]
fn the_title_appears_and_goes_through_screen_opening() {
    run(|game, log, answer| {
        let saves = std::env::temp_dir().join("sunrise-title-gate-test-no-saves");
        game.title = None;
        *answer.lock().unwrap() = Some(ScreenOpening::Cancel);
        game.show_title(game.new_title(saves));
        assert!(game.title.is_some());
        assert_eq!(take(log), ["opening playing->title"]);
        game.observe_screen();
        assert!(take(log).is_empty());
        *answer.lock().unwrap() = None;
        game.hide_title();
        assert!(game.title.is_none());
        assert_eq!(take(log), ["opening title->playing", "closing title"]);
        game.observe_screen();
        assert!(take(log).is_empty());
    });
}

/// `screen_init_post` follows an overlay that opened, after its Opening.
#[test]
#[ignore = "daily"]
fn an_overlay_fires_init_post_after_it_opens() {
    use mod_api::ScreenInitPostEvent;
    /// Hears Opening and Init.Post, in one log.
    struct Ordered(Arc<Mutex<Vec<String>>>);
    #[mod_api::__subscriptions]
    impl Hooks for Ordered {
        fn screen_opening(
            &self,
            _host: &dyn ClientHost,
            event: &mut ScreenOpeningEvent<'_>,
        ) -> Option<ScreenOpening> {
            self.0
                .lock()
                .unwrap()
                .push(format!("opening {}", event.new.id));
            None
        }
        fn screen_init_post(&self, _host: &dyn ClientHost, event: &mut ScreenInitPostEvent<'_>) {
            self.0
                .lock()
                .unwrap()
                .push(format!("init {}", event.screen.id));
        }
    }
    let log = Arc::new(Mutex::new(Vec::new()));
    let mods = vec![ModEntry::new("ordered", Box::new(Ordered(log.clone())))].into();
    with_game_of(mods, |game| {
        game.open_sign_editor((0, 64, 0), true);
        assert_eq!(take(&log), ["opening sign_editor", "init sign_editor"]);
    });
}

/// An overlay a mod's `Vanilla` answer replaced is followed by the screen
/// that opened's `screen_init_post`, once, with no second Opening.
#[test]
#[ignore = "daily"]
fn an_overlay_replaced_by_a_vanilla_screen_fires_its_init_post() {
    use mod_api::{ScreenInitPostEvent, ScreenTarget};
    /// Answers the pause screen for every opening; logs Opening and Init.Post.
    struct ToPause(Arc<Mutex<Vec<String>>>);
    #[mod_api::__subscriptions]
    impl Hooks for ToPause {
        fn screen_opening(
            &self,
            _host: &dyn ClientHost,
            event: &mut ScreenOpeningEvent<'_>,
        ) -> Option<ScreenOpening> {
            self.0
                .lock()
                .unwrap()
                .push(format!("opening {}", event.new.id));
            Some(ScreenOpening::Vanilla(ScreenTarget::Pause))
        }
        fn screen_init_post(&self, _host: &dyn ClientHost, event: &mut ScreenInitPostEvent<'_>) {
            self.0
                .lock()
                .unwrap()
                .push(format!("init {}", event.screen.id));
        }
    }
    let log = Arc::new(Mutex::new(Vec::new()));
    let mods = vec![ModEntry::new("pause", Box::new(ToPause(log.clone())))].into();
    with_game_of(mods, |game| {
        game.title = None;
        game.open_sign_editor((0, 64, 0), true);
        assert!(game.sign_edit.is_none());
        assert_eq!(game.screen, Screen::Paused);
        assert_eq!(take(&log), ["opening sign_editor", "init paused"]);
    });
}

/// The read and the hook see the same live screen, including overlays.
#[test]
#[ignore = "daily"]
fn client_gui_state_matches_screen_init_hook() {
    // Winit permits only one event loop per process, even after it is dropped.
    if crate::game::native_entity_refs::tests::run_fresh_cases(
        "game::native_hooks::base::screen_open_tests::client_gui_state_matches_screen_init_hook",
        "SUNRISE_SCREEN_STATE_CHILD",
        &["window"],
    ) {
        return;
    }
    use mod_api::ScreenInitPostEvent;
    struct Observe(Arc<Mutex<Vec<(String, Option<String>)>>>);
    #[mod_api::__subscriptions]
    impl Hooks for Observe {
        fn screen_opening(
            &self,
            _host: &dyn ClientHost,
            _event: &mut ScreenOpeningEvent<'_>,
        ) -> Option<ScreenOpening> {
            None
        }
        fn screen_init_post(&self, host: &dyn ClientHost, event: &mut ScreenInitPostEvent<'_>) {
            self.0.lock().unwrap().push((
                event.screen.id.to_owned(),
                host.observed_screen_id().map(|id| id.id),
            ));
        }
    }
    let seen = Arc::new(Mutex::new(Vec::new()));
    let mods = vec![ModEntry::new("observe", Box::new(Observe(seen.clone())))].into();
    with_mods(mods, || {
        crate::game::native_entity_refs::tests::with_client_game(|game| {
            game.focused = false;
            assert!(!mod_api::prelude::ScreensClientHost::window_focused(game));
            game.focused = true;
            assert!(mod_api::prelude::ScreensClientHost::window_focused(game));
            game.title = None;
            game.screen = Screen::Playing;
            assert!(mod_api::prelude::ScreensClientHost::observed_screen_id(game).is_none());
            game.screen = Screen::Inventory;
            assert!(mod_api::prelude::ScreensClientHost::observed_screen_id(game).is_none());
            let mut builder = winit::event_loop::EventLoop::builder();
            #[cfg(target_os = "linux")]
            {
                use winit::platform::x11::EventLoopBuilderExtX11;
                builder.with_x11().with_any_thread(true);
            }
            let event_loop = builder.build().unwrap();
            #[allow(deprecated)]
            let window = Arc::new(
                event_loop
                    .create_window(
                        winit::window::Window::default_attributes()
                            .with_visible(false)
                            .with_inner_size(winit::dpi::PhysicalSize::new(320, 240)),
                    )
                    .unwrap(),
            );
            game.options.offscreen = true;
            {
                let renderer = game.new_renderer(window).unwrap();
                game.set_renderer(renderer);
            }
            game.screen = Screen::Playing;
            assert!(mod_api::prelude::ScreensClientHost::observed_screen_id(game).is_none());
            game.set_screen(Screen::Inventory);
            game.observe_screen();
            assert_eq!(
                mod_api::prelude::ScreensClientHost::observed_screen_id(game)
                    .unwrap()
                    .id,
                "inventory"
            );
            game.open_screen_overlay("link_prompt", |game| {
                game.link_prompt = Some("https://example.com".into());
            });
            assert_eq!(
                mod_api::prelude::ScreensClientHost::observed_screen_id(game)
                    .unwrap()
                    .id,
                "link_prompt"
            );
            let seen = seen.lock().unwrap();
            assert!(
                seen.iter()
                    .any(|(event, read)| event == "inventory"
                        && read.as_deref() == Some("inventory"))
            );
            assert!(
                seen.iter().any(|(event, read)| event == "link_prompt"
                    && read.as_deref() == Some("link_prompt"))
            );
        });
    });
}

/// `Cancel` keeps an overlay shut, as it keeps a `Screen` shut.
#[test]
#[ignore = "daily"]
fn cancelling_opening_keeps_an_overlay_shut() {
    run(|game, log, answer| {
        *answer.lock().unwrap() = Some(ScreenOpening::Cancel);
        game.open_sign_editor((0, 64, 0), true);
        assert!(game.sign_edit.is_none());
        assert_eq!(take(log), ["opening playing->sign_editor"]);
        let opened = game.open_screen_overlay("link_prompt", |game| {
            game.link_prompt = Some("https://example.com".into())
        });
        assert!(!opened);
        assert!(game.link_prompt.is_none());
        assert_eq!(take(log), ["opening playing->link_prompt"]);
    });
}

/// `ModScreen` opens the answering mod's screen in place of the overlay.
#[test]
#[ignore = "daily"]
fn replacing_opening_of_an_overlay_opens_the_mods_screen() {
    run(|game, log, answer| {
        *answer.lock().unwrap() = Some(ScreenOpening::ModScreen);
        game.open_book(crate::game::books::BookScreen::View {
            pages: Vec::new(),
            page: 0,
            lectern: None,
        });
        assert!(game.book.is_none());
        assert_eq!(game.screen, Screen::Mod);
        assert_eq!(game.mod_screen(), Some("screens"));
        assert_eq!(take(log), ["opening playing->book_view"]);
    });
}

#[test]
#[ignore = "daily"]
fn no_mods_is_a_plain_assignment() {
    with_mods(Vec::new().into(), || {
        crate::game::native_entity_refs::tests::with_game(|game| {
            game.options.execution_role = ExecutionRole::Client;
            game.set_screen(Screen::Inventory);
            assert_eq!(game.screen, Screen::Inventory);
        });
    });
}

/// Audit [85]: `mod_screen_open` opens over `Paused`, `Inventory` (running container close
/// cleanup), `Creative`, the title screen (reporting `"title"`), active overlays (`book_view`,
/// `sign_editor`, `dialog`, `link_prompt` — reporting each overlay's id and clearing
/// `screen_over_playing()` so `screen_hooks_open()` is true), and another mod's `Screen::Mod`
/// (firing `screen_opening`/`screen_closing` and switching `native_mod_screen`); fires
/// `screen_init_post`; is idempotent (`true`) for the same mod; respects `ScreenOpening::Cancel`;
/// and returns `false` when headless (`renderer.is_none()`), acting for a guest
/// (`lan_acting.is_some()`), or while `remote_loading()`.
#[test]
#[ignore = "daily"]
fn mod_screen_open_replaces_vanilla_screens_overlays_and_mod_screens() {
    if crate::game::native_entity_refs::tests::run_fresh_cases(
        "game::native_hooks::base::screen_open_tests::mod_screen_open_replaces_vanilla_screens_overlays_and_mod_screens",
        "SUNRISE_MOD_SCREEN_OPEN_CHILD",
        &["window"],
    ) {
        return;
    }
    use mod_api::ScreenInitPostEvent;
    use sunrise_core::nbt::{Compound, Tag};

    struct OpenAuditMod {
        log: Arc<Mutex<Vec<String>>>,
        answer: Arc<Mutex<Option<ScreenOpening>>>,
    }
    #[mod_api::__subscriptions]
    impl Hooks for OpenAuditMod {
        fn screen_opening(
            &self,
            _host: &dyn ClientHost,
            event: &mut ScreenOpeningEvent<'_>,
        ) -> Option<ScreenOpening> {
            self.log
                .lock()
                .unwrap()
                .push(format!("opening {}->{}", event.current.id, event.new.id));
            self.answer.lock().unwrap().clone()
        }
        fn screen_closing(&self, _host: &dyn ClientHost, event: &mut ScreenClosingEvent<'_>) {
            self.log
                .lock()
                .unwrap()
                .push(format!("closing {}", event.screen.id));
        }
        fn screen_init_post(&self, host: &dyn ClientHost, event: &mut ScreenInitPostEvent<'_>) {
            self.log.lock().unwrap().push(format!(
                "init {}:{:?}",
                event.screen.id,
                host.mod_screen()
            ));
        }
    }

    let log = Arc::new(Mutex::new(Vec::new()));
    let answer = Arc::new(Mutex::new(None));
    let mods: Arc<[ModEntry]> = vec![ModEntry::new(
        "audit",
        Box::new(OpenAuditMod {
            log: log.clone(),
            answer: answer.clone(),
        }),
    )]
    .into();

    with_mods(mods, || {
        crate::game::native_entity_refs::tests::with_client_game(|game| {
            // 1) Refused when headless (`renderer.is_none()`).
            assert!(game.renderer.is_none());
            assert!(!game.mod_screen_open("mod_a"));
            assert_eq!(game.screen, Screen::Playing);
            assert!(take(&log).is_empty());

            // Attach an offscreen window + renderer for live screen transitions.
            let mut builder = winit::event_loop::EventLoop::builder();
            #[cfg(target_os = "linux")]
            {
                use winit::platform::x11::EventLoopBuilderExtX11;
                builder.with_x11().with_any_thread(true);
            }
            let event_loop = builder.build().unwrap();
            #[allow(deprecated)]
            let window = Arc::new(
                event_loop
                    .create_window(
                        winit::window::Window::default_attributes()
                            .with_visible(false)
                            .with_inner_size(winit::dpi::PhysicalSize::new(320, 240)),
                    )
                    .unwrap(),
            );
            game.options.offscreen = true;
            game.window = Some(window.clone());
            {
                let renderer = game.new_renderer(window).unwrap();
                game.set_renderer(renderer);
            }
            game.title = None;
            game.player = Some(
                sunrise_client::motion::PlayerMotion::new(
                    game.motion,
                    sunrise_core::geometry::Vec3::ZERO,
                )
                .unwrap(),
            );
            game.focused = true;

            // 2) Refused when acting on a guest's behalf (`lan_acting.is_some()`).
            game.lan_acting = Some(1);
            assert!(!game.mod_screen_open("mod_a"));
            game.lan_acting = None;
            assert!(take(&log).is_empty());

            // 3) Opens over `Screen::Paused`, fires opening/closing/init_post.
            game.set_screen(Screen::Paused);
            take(&log);
            assert!(game.mod_screen_open("mod_a"));
            assert_eq!(game.screen, Screen::Mod);
            assert_eq!(game.mod_screen(), Some("mod_a"));
            assert!(game.screen_hooks_open());
            assert_eq!(
                take(&log),
                vec![
                    "opening paused->mod",
                    "closing paused",
                    "init mod:Some(\"mod_a\")",
                ]
            );

            // 4) Idempotent `true` for the same mod with no re-fire.
            assert!(game.mod_screen_open("mod_a"));
            assert!(take(&log).is_empty());

            // 5) Switches from `mod_a` to another mod `mod_b`, firing opening/closing/init_post.
            assert!(game.mod_screen_open("mod_b"));
            assert_eq!(game.screen, Screen::Mod);
            assert_eq!(game.mod_screen(), Some("mod_b"));
            assert_eq!(
                take(&log),
                vec![
                    "opening mod->mod",
                    "closing mod",
                    "init mod:Some(\"mod_b\")",
                ]
            );

            // 6) `ScreenOpening::Cancel` keeps `mod_b` open and returns `false`.
            *answer.lock().unwrap() = Some(ScreenOpening::Cancel);
            assert!(!game.mod_screen_open("mod_c"));
            assert_eq!(game.screen, Screen::Mod);
            assert_eq!(game.mod_screen(), Some("mod_b"));
            assert_eq!(take(&log), vec!["opening mod->mod"]);
            *answer.lock().unwrap() = None;

            // 7) Opens over `Screen::Creative`.
            game.set_screen(Screen::Creative);
            take(&log);
            assert!(game.mod_screen_open("mod_a"));
            assert_eq!(game.screen, Screen::Mod);
            assert_eq!(game.mod_screen(), Some("mod_a"));
            assert_eq!(
                take(&log),
                vec![
                    "opening creative->mod",
                    "closing creative",
                    "init mod:Some(\"mod_a\")",
                ]
            );

            // 8) Opens over `Screen::Inventory` with an open remote chest menu, sending
            //    `ServerboundContainerClosePacket` during close cleanup.
            let (mut reader, _writer) = crate::game::remote::tests::connect_menu_test(game);
            use sunrise_protocol::packets::play::{self, Clientbound as C, Serverbound as S};
            game.handle_packet(C::Login(play::Login {
                player_id: 7,
                hardcore: false,
                levels: vec!["minecraft:overworld".into()],
                max_players: 20,
                chunk_radius: 8,
                simulation_distance: 8,
                reduced_debug_info: false,
                show_death_screen: true,
                limited_crafting: false,
                spawn: play::SpawnInfo {
                    dimension_type: 0,
                    dimension: "minecraft:overworld".into(),
                    seed: 1,
                    game_type: 0,
                    previous_game_type: None,
                    debug: false,
                    flat: false,
                    last_death: None,
                    portal_cooldown: 0,
                    sea_level: 63,
                },
                online_mode: false,
                enforces_secure_chat: false,
            }))
            .unwrap();
            game.handle_packet(C::PlayerPosition(play::PlayerPosition {
                teleport: 1,
                position: [0.5, 65.0, 0.5],
                delta: [0.0; 3],
                yaw: 0.0,
                pitch: 0.0,
                relatives: 0,
            }))
            .unwrap();
            game.remote.as_mut().unwrap().level_load.finish();
            let root = std::path::PathBuf::from(
                std::env::var_os("SUNRISE_TEST_RESOURCES")
                    .expect("set SUNRISE_TEST_RESOURCES to prepared resources"),
            );
            let report = sunrise_protocol::registry::Builtin::find(&root)
                .expect("the prepared resources carry registries.json");
            let builtin = sunrise_protocol::registry::Builtin::load(&report).unwrap();
            let chest_menu = builtin
                .get("minecraft:menu")
                .unwrap()
                .id("minecraft:generic_9x3")
                .unwrap();
            game.handle_packet(C::OpenScreen(play::OpenScreen {
                container: 5,
                menu: chest_menu,
                title: Tag::String("Chest".into()),
            }))
            .unwrap();
            assert_eq!(game.screen, Screen::Inventory);
            reader
                .set_read_timeout(Some(std::time::Duration::from_millis(100)))
                .unwrap();
            while reader.recv().is_ok() {}
            take(&log);

            assert!(game.mod_screen_open("mod_a"));
            assert_eq!(game.screen, Screen::Mod);
            assert_eq!(game.mod_screen(), Some("mod_a"));
            assert!(game.remote.as_ref().unwrap().menu.as_ref().is_none());
            let mut closed_container = None;
            while let Ok((id, body)) = reader.recv() {
                if let Ok(S::ContainerClose(close)) = S::decode(id, &body) {
                    closed_container = Some(close.container);
                }
            }
            assert_eq!(closed_container, Some(5));
            assert_eq!(
                take(&log),
                vec![
                    "opening inventory->mod",
                    "closing inventory",
                    "init mod:Some(\"mod_a\")",
                ]
            );

            // 9) Opens over active overlays (`book_view`, `sign_editor`, `dialog`, `link_prompt`):
            //    reports each overlay's id in `opening`/`closing`, clears `screen_over_playing()`,
            //    and leaves `screen_hooks_open() == true`.
            game.set_screen(Screen::Playing);
            game.open_book(crate::game::books::BookScreen::View {
                pages: Vec::new(),
                page: 0,
                lectern: None,
            });
            assert!(game.screen_over_playing());
            take(&log);
            assert!(game.mod_screen_open("mod_a"));
            assert!(game.book.is_none());
            assert!(!game.screen_over_playing());
            assert!(game.screen_hooks_open());
            assert_eq!(
                take(&log),
                vec![
                    "opening book_view->mod",
                    "closing book_view",
                    "init mod:Some(\"mod_a\")",
                ]
            );

            game.set_screen(Screen::Playing);
            game.open_sign_editor((0, 64, 0), true);
            assert!(game.screen_over_playing());
            take(&log);
            assert!(game.mod_screen_open("mod_a"));
            assert!(game.sign_edit.is_none());
            assert!(!game.screen_over_playing());
            assert!(game.screen_hooks_open());
            assert_eq!(
                take(&log),
                vec![
                    "opening sign_editor->mod",
                    "closing sign_editor",
                    "init mod:Some(\"mod_a\")",
                ]
            );

            game.set_screen(Screen::Playing);
            let mut dialog = Compound::new();
            dialog.insert("type".into(), Tag::String("minecraft:notice".into()));
            dialog.insert("title".into(), Tag::String("Notice".into()));
            game.show_dialog(&Tag::Compound(dialog));
            assert!(game.dialog_open());
            assert!(game.screen_over_playing());
            take(&log);
            assert!(game.mod_screen_open("mod_a"));
            assert!(!game.dialog_open());
            assert!(!game.screen_over_playing());
            assert!(game.screen_hooks_open());
            assert_eq!(
                take(&log),
                vec![
                    "opening dialog->mod",
                    "closing dialog",
                    "init mod:Some(\"mod_a\")",
                ]
            );

            game.set_screen(Screen::Playing);
            game.open_screen_overlay("link_prompt", |game| {
                game.link_prompt = Some("https://example.com".into());
            });
            assert!(game.screen_over_playing());
            take(&log);
            assert!(game.mod_screen_open("mod_a"));
            assert!(game.link_prompt.is_none());
            assert!(!game.screen_over_playing());
            assert!(game.screen_hooks_open());
            assert_eq!(
                take(&log),
                vec![
                    "opening link_prompt->mod",
                    "closing link_prompt",
                    "init mod:Some(\"mod_a\")",
                ]
            );

            // 10) Opens over the title screen, reporting `"title"`.
            game.set_screen(Screen::Playing);
            game.remote = None;
            game.player = None;
            let saves = tempfile::tempdir().unwrap();
            game.title = Some(game.new_title(saves.path().to_path_buf()));
            take(&log);
            assert!(game.mod_screen_open("mod_a"));
            assert_eq!(game.screen, Screen::Mod);
            assert_eq!(game.mod_screen(), Some("mod_a"));
            assert_eq!(
                take(&log),
                vec![
                    "opening title->mod",
                    "closing title",
                    "init mod:Some(\"mod_a\")",
                ]
            );

            // 11) Refused while `remote_loading()` (connected with `player.is_none()`).
            game.set_screen(Screen::Playing);
            let (_peer, _w) = crate::game::remote::tests::connect_menu_test(game);
            game.player = None;
            assert!(game.remote_loading());
            take(&log);
            assert!(!game.mod_screen_open("mod_a"));
            assert_eq!(game.screen, Screen::Playing);
            assert!(take(&log).is_empty());

            drop(event_loop);
        });
    });
}

/// Logs the screen hooks a sub-screen's transitions fire, as `kind id`, and answers
/// `screen_opening` with the second field.
struct SubScreenProbe(Arc<Mutex<Vec<String>>>, Arc<Mutex<Option<ScreenOpening>>>);
#[mod_api::__subscriptions]
impl Hooks for SubScreenProbe {
    fn screen_opening(
        &self,
        _host: &dyn ClientHost,
        event: &mut ScreenOpeningEvent<'_>,
    ) -> Option<ScreenOpening> {
        self.0
            .lock()
            .unwrap()
            .push(format!("opening {}->{}", event.current.id, event.new.id));
        self.1.lock().unwrap().clone()
    }
    fn screen_closing(&self, _host: &dyn ClientHost, event: &mut ScreenClosingEvent<'_>) {
        self.0
            .lock()
            .unwrap()
            .push(format!("closing {}", event.screen.id));
    }
    fn screen_init_post(
        &self,
        _host: &dyn ClientHost,
        event: &mut mod_api::ScreenInitPostEvent<'_>,
    ) {
        self.0.lock().unwrap().push(format!(
            "init {}:{}",
            event.screen.id,
            event.screen.mod_screen.unwrap_or("-")
        ));
    }
}

/// A headless client logged in to the overworld with the `SubScreenProbe` mod, the reader of
/// what it sends, the probe's log and the answer it gives `screen_opening`.
fn with_sub_screen_game(
    test: impl FnOnce(
        &mut Game<'_>,
        &mut sunrise_protocol::connection::ConnReader,
        &Arc<Mutex<Vec<String>>>,
        &Arc<Mutex<Option<ScreenOpening>>>,
    ),
) {
    use sunrise_protocol::packets::play::{self, Clientbound as C};
    let log = Arc::new(Mutex::new(Vec::new()));
    let answer = Arc::new(Mutex::new(None));
    let mods: Arc<[ModEntry]> = vec![ModEntry::new(
        "probe",
        Box::new(SubScreenProbe(log.clone(), answer.clone())),
    )]
    .into();
    with_mods(mods, || {
        crate::game::native_entity_refs::tests::with_client_game(|game| {
            let (mut reader, _writer) = crate::game::remote::tests::connect_menu_test(game);
            game.handle_packet(C::Login(play::Login {
                player_id: 7,
                hardcore: false,
                levels: vec!["minecraft:overworld".into()],
                max_players: 20,
                chunk_radius: 8,
                simulation_distance: 8,
                reduced_debug_info: false,
                show_death_screen: true,
                limited_crafting: false,
                spawn: play::SpawnInfo {
                    dimension_type: 0,
                    dimension: "minecraft:overworld".into(),
                    seed: 1,
                    game_type: 0,
                    previous_game_type: None,
                    debug: false,
                    flat: false,
                    last_death: None,
                    portal_cooldown: 0,
                    sea_level: 63,
                },
                online_mode: false,
                enforces_secure_chat: false,
            }))
            .unwrap();
            game.handle_packet(C::PlayerPosition(play::PlayerPosition {
                teleport: 1,
                position: [0.5, 65.0, 0.5],
                delta: [0.0; 3],
                yaw: 0.0,
                pitch: 0.0,
                relatives: 0,
            }))
            .unwrap();
            game.remote.as_mut().unwrap().level_load.finish();
            sent_packets(&mut reader);
            take(&log);
            test(game, &mut reader, &log, &answer);
        });
    });
}

/// What the client sent since the last call.
fn sent_packets(
    reader: &mut sunrise_protocol::connection::ConnReader,
) -> Vec<sunrise_protocol::packets::play::Serverbound> {
    reader
        .set_read_timeout(Some(std::time::Duration::from_millis(100)))
        .unwrap();
    let mut packets = Vec::new();
    while let Ok((id, body)) = reader.recv() {
        packets.extend(sunrise_protocol::packets::play::Serverbound::decode(id, &body).ok());
    }
    packets
}

/// The server opens a chest menu in window `container`; its container screen shows.
fn open_chest(game: &mut Game<'_>, container: i32) {
    use sunrise_protocol::packets::play::{self, Clientbound as C};
    let root = std::path::PathBuf::from(
        std::env::var_os("SUNRISE_TEST_RESOURCES")
            .expect("set SUNRISE_TEST_RESOURCES to prepared resources"),
    );
    let report = sunrise_protocol::registry::Builtin::find(&root)
        .expect("the prepared resources carry registries.json");
    let builtin = sunrise_protocol::registry::Builtin::load(&report).unwrap();
    let menu = builtin
        .get("minecraft:menu")
        .unwrap()
        .id("minecraft:generic_9x3")
        .unwrap();
    game.handle_packet(C::OpenScreen(play::OpenScreen {
        container,
        menu,
        title: sunrise_core::nbt::Tag::String("Chest".into()),
    }))
    .unwrap();
    assert_eq!(game.screen, Screen::Inventory);
}

/// #4264: `mod_screen_open_over_menu` opens a mod's screen over a chest's container screen and
/// keeps the chest menu (`setScreen(new Screen(..))` with `containerMenu` untouched): nothing is
/// sent, the window, its generation and the carried stack stay, and the covered container screen
/// hears no `screen_closing`. A second open replaces the sub-screen, one level deep. Escape
/// returns to the chest's container screen (`setScreen(parent)`) with nothing sent: opening for
/// the container screen, closing for the sub-screen, and the container screen's init again.
#[test]
#[ignore = "daily"]
fn a_mod_screen_over_a_menu_keeps_it_and_escape_returns_to_its_screen() {
    with_sub_screen_game(|game, reader, log, answer| {
        // No window: refused as `mod_screen_open` is.
        open_chest(game, 5);
        assert!(!game.mod_screen_open_over_menu("mod_a"));
        assert_eq!(game.screen, Screen::Inventory);
        assert!(game.close_screen());
        sent_packets(reader);
        take(log);

        // No menu the server opened: the world, then the player's own inventory.
        assert!(!game.open_mod_screen_over_menu("mod_a"));
        assert!(game.open_inventory());
        assert_eq!(game.screen, Screen::Inventory);
        take(log);
        assert!(!game.open_mod_screen_over_menu("mod_a"));
        assert_eq!(game.screen, Screen::Inventory);
        assert!(take(log).is_empty());
        assert!(game.close_screen());

        open_chest(game, 5);
        let kept = game.open_menu_key().expect("the chest menu is open");
        assert_eq!(kept.0, 5);
        let carried = Some(sunrise_client::items::ItemStack::new("minecraft:stone", 3));
        game.carried = carried.clone();
        sent_packets(reader);
        take(log);

        // A prompt over the container screen refuses.
        game.link_prompt = Some("https://example.com".into());
        assert!(!game.open_mod_screen_over_menu("mod_a"));
        assert_eq!(game.screen, Screen::Inventory);
        assert!(take(log).is_empty());
        game.link_prompt = None;

        // The covered container screen's focus does not stay under the sub-screen.
        let focus = sunrise_client::widgets::Target {
            rect: [10.0, 10.0, 18.0, 18.0],
            kind: sunrise_client::widgets::Kind::Button,
        };
        game.pad.menu.focus = Some(focus);
        assert!(game.open_mod_screen_over_menu("mod_a"));
        assert!(game.pad.menu.focus.is_none());
        assert_eq!(game.screen, Screen::Mod);
        assert_eq!(game.mod_screen(), Some("mod_a"));
        assert_eq!(game.mod_screen_menu(), Some(kept));
        assert_eq!(game.open_menu_key(), Some(kept), "the menu stays open");
        assert_eq!(game.carried, carried);
        assert_eq!(
            game.screen_view_at(Screen::Mod, [0.0; 4]).slots,
            0,
            "the sub-screen shows none of the covered screen's slots"
        );
        assert_eq!(take(log), ["opening inventory->mod", "init mod:mod_a"]);
        assert!(
            sent_packets(reader).is_empty(),
            "no container close goes out"
        );

        // The same mod's again: nothing changes.
        assert!(game.open_mod_screen_over_menu("mod_a"));
        assert!(take(log).is_empty());

        // Another one replaces it, over the same menu.
        assert!(game.open_mod_screen_over_menu("mod_b"));
        assert_eq!(game.mod_screen(), Some("mod_b"));
        assert_eq!(game.mod_screen_menu(), Some(kept));
        assert_eq!(
            take(log),
            ["opening mod->mod", "closing mod", "init mod:mod_b"]
        );

        // A vetoed return keeps the sub-screen, and what it has focused stays focused.
        game.pad.menu.focus = Some(focus);
        *answer.lock().unwrap() = Some(ScreenOpening::Cancel);
        game.close_screen();
        assert_eq!(game.screen, Screen::Mod);
        assert_eq!(game.mod_screen(), Some("mod_b"));
        assert_eq!(game.mod_screen_menu(), Some(kept));
        assert_eq!(game.pad.menu.focus, Some(focus));
        assert_eq!(take(log), ["opening mod->inventory"]);
        *answer.lock().unwrap() = None;

        // Escape goes back to the chest's screen, the menu as it was, and what the sub-screen had
        // focused does not carry over.
        assert!(game.close_screen());
        assert!(game.pad.menu.focus.is_none());
        assert_eq!(game.screen, Screen::Inventory);
        assert_eq!(game.mod_screen(), None);
        assert_eq!(game.mod_screen_menu(), None);
        assert_eq!(game.open_menu_key(), Some(kept));
        assert_eq!(game.carried, carried);
        assert_eq!(
            take(log),
            ["opening mod->inventory", "closing mod", "init inventory:-"]
        );
        assert!(sent_packets(reader).is_empty(), "returning sends nothing");

        // `mod_screen_close` returns the same way.
        assert!(game.open_mod_screen_over_menu("mod_a"));
        game.mod_screen_close("mod_a");
        assert_eq!(game.screen, Screen::Inventory);
        assert_eq!(game.open_menu_key(), Some(kept));
        assert!(sent_packets(reader).is_empty());

        // The chest's own Escape still closes the menu.
        assert!(game.close_screen());
        assert_eq!(game.open_menu_key(), None);
        assert!(sent_packets(reader).iter().any(|p| matches!(
            p,
            sunrise_protocol::packets::play::Serverbound::ContainerClose(c) if c.container == 5
        )));
    });
}

/// #4264: a mod's screen over a menu ends with the menu. The server's container close closes it
/// to the game with nothing sent back, and the player's death closes it to the death screen;
/// neither leaves the kept menu behind.
#[test]
#[ignore = "daily"]
fn the_menu_closing_closes_a_mod_screen_over_it() {
    use sunrise_protocol::packets::play::{self, Clientbound as C};
    with_sub_screen_game(|game, reader, log, _answer| {
        open_chest(game, 5);
        assert!(game.open_mod_screen_over_menu("mod_a"));
        sent_packets(reader);
        take(log);

        game.handle_packet(C::ContainerClose(play::ContainerClose { container: 5 }))
            .unwrap();
        assert_eq!(game.screen, Screen::Playing);
        assert_eq!(game.mod_screen(), None);
        assert_eq!(game.mod_screen_menu(), None);
        assert_eq!(game.open_menu_key(), None);
        assert!(game.native_mod_screen_menu.is_none());
        assert_eq!(take(log), ["closing mod"]);
        assert!(
            !sent_packets(reader)
                .iter()
                .any(|p| matches!(p, play::Serverbound::ContainerClose(_))),
            "the server's close is not answered with another"
        );

        open_chest(game, 6);
        assert!(game.open_mod_screen_over_menu("mod_a"));
        game.handle_packet(C::SetHealth(play::SetHealth {
            health: 0.0,
            food: 20,
            saturation: 5.0,
        }))
        .unwrap();
        assert_eq!(game.screen, Screen::Dead);
        assert_eq!(game.mod_screen(), None);
        assert!(game.native_mod_screen_menu.is_none());
    });
}

/// Whether the client sent the container close of window `container` since the last call.
fn sent_container_close(
    reader: &mut sunrise_protocol::connection::ConnReader,
    container: i32,
) -> bool {
    sent_packets(reader).iter().any(|p| {
        matches!(
            p,
            sunrise_protocol::packets::play::Serverbound::ContainerClose(c)
                if c.container == container
        )
    })
}

/// #4264: a mod's `screen_opening` answer decides what opens over a menu. `Cancel` keeps the
/// container screen; `ModScreen` opens the answering mod's own screen over the menu instead; and
/// `Vanilla` opens that screen in place of the container screen (or of the sub-screen), which
/// closes the menu as `mod_screen_open`'s redirect does, with `screen_closing` for the screen left.
#[test]
#[ignore = "daily"]
fn a_screen_opening_answer_decides_what_opens_over_a_menu() {
    with_sub_screen_game(|game, reader, log, answer| {
        open_chest(game, 5);
        let kept = game.open_menu_key().expect("the chest menu is open");
        sent_packets(reader);
        take(log);

        // Cancel: nothing opens, nothing closes.
        *answer.lock().unwrap() = Some(ScreenOpening::Cancel);
        assert!(!game.open_mod_screen_over_menu("mod_a"));
        assert_eq!(game.screen, Screen::Inventory);
        assert_eq!(game.mod_screen_menu(), None);
        assert_eq!(game.open_menu_key(), Some(kept));
        assert_eq!(take(log), ["opening inventory->mod"]);
        assert!(sent_packets(reader).is_empty());

        // ModScreen: the answering mod's own screen opens over the menu instead.
        *answer.lock().unwrap() = Some(ScreenOpening::ModScreen);
        assert!(!game.open_mod_screen_over_menu("mod_a"));
        assert_eq!(game.screen, Screen::Mod);
        assert_eq!(game.mod_screen(), Some("probe"));
        assert_eq!(game.mod_screen_menu(), Some(kept));
        assert_eq!(game.open_menu_key(), Some(kept));
        assert!(!sent_container_close(reader, 5));
        assert_eq!(take(log), ["opening inventory->mod", "init mod:probe"]);
        *answer.lock().unwrap() = None;
        assert!(game.close_screen());
        assert_eq!(game.screen, Screen::Inventory);
        take(log);

        // Vanilla over the container screen: the pause screen replaces it, and the menu closes.
        *answer.lock().unwrap() = Some(ScreenOpening::Vanilla(mod_api::ScreenTarget::Pause));
        assert!(!game.open_mod_screen_over_menu("mod_a"));
        assert_eq!(game.screen, Screen::Paused);
        assert_eq!(game.mod_screen_menu(), None);
        assert_eq!(
            game.open_menu_key(),
            None,
            "the menu closed with its screen"
        );
        assert!(sent_container_close(reader, 5));
        let fired = take(log);
        assert_eq!(fired[..2], ["opening inventory->mod", "closing inventory"]);

        // Vanilla over a sub-screen: the sub-screen's `screen_closing` fires with the decision,
        // and the menu under it closes too.
        *answer.lock().unwrap() = None;
        game.pause_menu = false;
        game.set_screen(Screen::Playing);
        open_chest(game, 6);
        assert!(game.open_mod_screen_over_menu("mod_a"));
        sent_packets(reader);
        take(log);
        *answer.lock().unwrap() = Some(ScreenOpening::Vanilla(mod_api::ScreenTarget::Pause));
        assert!(!game.open_mod_screen_over_menu("mod_b"));
        assert_eq!(game.screen, Screen::Paused);
        assert_eq!(game.mod_screen(), None);
        assert_eq!(game.mod_screen_menu(), None);
        assert_eq!(game.open_menu_key(), None);
        assert!(sent_container_close(reader, 6));
        let fired = take(log);
        assert_eq!(fired[..2], ["opening mod->mod", "closing mod"]);
    });
}

/// #4264: the server opening another menu while the sub-screen shows replaces it with that menu's
/// screen: the marker for the old window is stale and leaves nothing behind.
#[test]
#[ignore = "daily"]
fn a_server_opening_another_menu_replaces_the_sub_screen() {
    with_sub_screen_game(|game, _reader, _log, _answer| {
        open_chest(game, 5);
        assert!(game.open_mod_screen_over_menu("mod_a"));
        assert_eq!(game.screen, Screen::Mod);
        open_chest(game, 8);
        assert_eq!(game.screen, Screen::Inventory);
        assert_eq!(game.mod_screen(), None);
        assert_eq!(game.mod_screen_menu(), None);
        assert!(game.native_mod_screen_menu.is_none());
        assert_eq!(game.open_menu_key().map(|key| key.0), Some(8));
    });
}

/// #4264: the container screen is a mod's menu screen (AE2's case, a menu type the mod presents).
/// Covering it keeps the menu and its screen, which only stops being shown: it is not closed or
/// detached, its slots answer as with none open while covered, the sub-screen reports none, and
/// on return everything is as it was with no container close sent.
#[test]
#[ignore = "daily"]
fn a_mod_screen_over_a_mod_menus_screen_keeps_the_menu_and_its_screen() {
    with_sub_screen_game(|game, reader, _log, _answer| {
        open_chest(game, 5);
        let kept = game.open_menu_key().expect("the chest menu is open");
        let key = (i32::MIN, 0, 0);
        game.container = Some(key);
        game.mod_screen = Some(OpenNativeScreen::shown_for_test(
            "probe:menu",
            kept.0,
            kept.1,
            key,
        ));
        assert!(game.shown_native_screen().is_some());
        assert_eq!(game.screen_slot("probe:menu", 0), Some([8.0, 18.0]));
        let slots = game.screen_view_at(Screen::Inventory, [0.0; 4]).slots;
        sent_packets(reader);

        assert!(game.open_mod_screen_over_menu("mod_a"));
        assert_eq!(game.screen, Screen::Mod);
        assert!(game.shown_native_screen().is_none(), "covered, not shown");
        assert!(game.active_native_screen().is_some(), "still the menu's");
        assert!(game.mod_screen.as_ref().is_some_and(|s| !s.detached));
        assert_eq!(game.screen_slot("probe:menu", 0), None);
        assert_eq!(game.screen_view_at(Screen::Mod, [0.0; 4]).slots, 0);
        assert_eq!(
            game.hovered_stack_at(&HudBatch::scratch([854, 480]), 10.0, 10.0),
            None
        );
        assert_eq!(game.open_menu_key(), Some(kept));
        assert!(!sent_container_close(reader, 5));

        assert!(game.close_screen());
        assert_eq!(game.screen, Screen::Inventory);
        assert!(game.shown_native_screen().is_some());
        assert_eq!(game.screen_slot("probe:menu", 0), Some([8.0, 18.0]));
        assert_eq!(
            game.screen_view_at(Screen::Inventory, [0.0; 4]).slots,
            slots
        );
        assert_eq!(game.open_menu_key(), Some(kept));
        assert!(!sent_container_close(reader, 5));
    });
}

/// #4264: with a window, `mod_screen_open_over_menu` goes through its public guard (a guest's
/// context, no player, a world loading and an overlay over the container screen refuse), and
/// `mod_screen_open` replacing a sub-screen closes the menu under it, as it closes a container
/// screen it replaces.
#[test]
#[ignore = "daily"]
fn a_mod_screen_over_a_menu_goes_through_the_public_guard_and_mod_screen_open_replaces_it() {
    if crate::game::native_entity_refs::tests::run_fresh_cases(
        "game::native_hooks::base::screen_open_tests::a_mod_screen_over_a_menu_goes_through_the_public_guard_and_mod_screen_open_replaces_it",
        "SUNRISE_SUB_SCREEN_GUARD_CHILD",
        &["window"],
    ) {
        return;
    }
    with_sub_screen_game(|game, reader, log, _answer| {
        // Headless: refused.
        assert!(game.renderer.is_none());
        assert!(!game.mod_screen_open_over_menu("mod_a"));

        // Attach an offscreen window and renderer, as `mod_screen_open`'s test does.
        let mut builder = winit::event_loop::EventLoop::builder();
        #[cfg(target_os = "linux")]
        {
            use winit::platform::x11::EventLoopBuilderExtX11;
            builder.with_x11().with_any_thread(true);
        }
        let event_loop = builder.build().unwrap();
        #[allow(deprecated)]
        let window = Arc::new(
            event_loop
                .create_window(
                    winit::window::Window::default_attributes()
                        .with_visible(false)
                        .with_inner_size(winit::dpi::PhysicalSize::new(320, 240)),
                )
                .unwrap(),
        );
        game.options.offscreen = true;
        game.window = Some(window.clone());
        {
            let renderer = game.new_renderer(window).unwrap();
            game.set_renderer(renderer);
        }
        game.focused = true;

        open_chest(game, 5);
        let kept = game.open_menu_key().expect("the chest menu is open");
        sent_packets(reader);
        take(log);

        // A guest's context, no player (a world loading) and a prompt over the screen refuse.
        game.lan_acting = Some(1);
        assert!(!game.mod_screen_open_over_menu("mod_a"));
        game.lan_acting = None;
        let player = game.player.take();
        assert!(game.remote_loading());
        assert!(!game.mod_screen_open_over_menu("mod_a"));
        game.player = player;
        game.link_prompt = Some("https://example.com".into());
        assert!(!game.mod_screen_open_over_menu("mod_a"));
        game.link_prompt = None;
        assert_eq!(game.screen, Screen::Inventory);
        assert!(take(log).is_empty());

        // Through the guard it opens, and `mod_screen_open` replacing it closes the menu.
        assert!(game.mod_screen_open_over_menu("mod_a"));
        assert_eq!(game.mod_screen_menu(), Some(kept));
        sent_packets(reader);
        take(log);
        assert!(game.mod_screen_open("mod_b"));
        assert_eq!(game.screen, Screen::Mod);
        assert_eq!(game.mod_screen(), Some("mod_b"));
        assert_eq!(game.mod_screen_menu(), None);
        assert_eq!(game.open_menu_key(), None, "the menu closed");
        assert!(sent_container_close(reader, 5));
        assert_eq!(
            take(log),
            ["opening mod->mod", "closing mod", "init mod:mod_b"]
        );
        drop(event_loop);
    });
}
