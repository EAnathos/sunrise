//! The `level_tick_pre` hook: declarations the mod API generator reads (see `hooks/mod.rs`).

pub trait Hooks {
    /// Before a level's tick pass on either logical side. `level` identifies the level.
    /// The server ticks eligible levels in its loaded creation order.
    /// `host.server_has_time()` says whether optional work still fits in the tick
    /// (`LevelTickEvent.hasTime`); always true on a client.
    /// As in NeoForge, the listener's work is the tick's own: its writes land as it makes them
    /// (a panic disables the callback and keeps what it already wrote), and it may drive a
    /// fake player (`PlayerRef::perform_action`).
    #[hook(
        target = "sunrise_client::game::native_hooks::base::Game<'_>::native_level_tick_pre",
        dispatch = "flat",
        side = "both",
        contract = "listen",
        neoforge = "LevelTickEvent.Pre",
        version = 3
    )]
    fn level_tick_pre(level: LevelRef);
}
