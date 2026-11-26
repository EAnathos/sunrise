//! The `block_landing` hooks and helpers: declarations the mod API generator reads (see `hooks/mod.rs`).

pub trait Hooks {
    /// An entity landed on a block state this part is attached to (`Block.fallOn`), after falling `event.distance` blocks. Writable `event.distance` and `event.damage_multiplier` feed the fall calculation before hurt and sounds. The multiplier starts at the block's vanilla value (normally 1.0). Damage is `floor((distance + 1e-6 - safe_fall_distance) * damage_multiplier * fall_damage_multiplier_attribute)`, with safe fall distance 3 by default. Halving distance is not halving damage. Zero multiplier or a distance within the safe fall prevents damage and generic fall sounds. An entity that cannot be hurt by the fall (creative, fall immune) is told with zero multiplier and keeps its immunity, and a cancelled fall still lands. It runs inside the entity's move, on the level random host: it reads blocks and draws the level's random in vanilla's order, and cannot write. A write the override makes (farmland turning to dirt, a turtle egg breaking) is asked with `event.request(LandingWrite::SetBlock(state))` or `LandingWrite::DestroyBlock { drop }` and lands at the block the entity landed on once the entity's batch has ticked, in the order asked, if the block is still the state it landed on. SetBlock takes an API BlockState. The complete requested batch is checked before queuing: an invalid key or ordinal refuses all writes and sibling outputs from that callback, including distance and multiplier. The original landed-state guard is checked once per batch, not between its ordered writes. Players, mobs and dropped items land here (an item as an `EntityRef` of kind `minecraft:item`, with zero multiplier: items take none); projectiles and the other entities do not.
    #[hook(
        side = "server",
        contract = "collect",
        out = "damage_multiplier",
        scope = "block",
        key = "state",
        host = "level",
        target = "sunrise_client::game::native_hooks::block_landing::HitLevel<'_>::native_fall_on",
        neoforge = "LivingFallEvent",
        version = 2
    )]
    fn fall_on(
        dimension: &str,
        entity: i32,
        kind: &str,
        state: BlockState,
        pos: BlockPos,
        distance: &mut f64,
        damage_multiplier: &mut f32,
        writes: &mut Vec<LandingWrite>,
    );
    /// An entity bounced off a block state this part is attached to (`Block.bounceOn`). `event.fall_distance` is the distance stored after fall handling, so a grounded boat can report zero. It fires only when the entity bounced, just before vanilla sets its movement. `event.movement` is the movement the bounce leaves it (`x`, `y`, `z`): change it to change what the entity keeps. It runs inside the entity's move, on the level random host: it reads blocks and draws the level's random in vanilla's order, but writes nothing. Runs on the server for players, mobs and other bodies that bounce in the base move.
    #[hook(
        side = "server",
        contract = "collect",
        out = "movement",
        scope = "block",
        key = "state",
        host = "level",
        target = "sunrise_client::game::native_hooks::block_landing::HitLevel<'_>::native_bounce_on",
        neoforge = "none (vanilla Block.bounceOn; IBlockExtension.getBounceRestitution only returns a factor)",
        version = 2
    )]
    fn bounce_on(
        dimension: &str,
        entity: i32,
        kind: &str,
        state: BlockState,
        pos: BlockPos,
        fall_distance: f64,
        movement: &mut [f64; 3],
    );
    /// An entity ended a move with a downward vertical collision on the block state this part is attached to (`Block.updateEntityMovementAfterFallOn`, the moment vanilla's `Entity.move` reaches after `restituteMovementAfterCollisions`). It runs on both sides: on the server for every body it simulates, and on a client (`event.side` is `ContactSide::Predicting`) for the body that client moves itself, the window's player and a vehicle it drives, replayed ticks included. A client interpolating packets runs no contact.
    ///
    /// It runs after every move with a downward vertical collision, whether the entity bounced or not, and for a body that suppresses bounce. `state` is the block at `getOnPos`, the cell `PlayerRef::on_block` reads, and `pos` is that cell. `event.velocity_before` is the velocity before restitution. `event.movement` is the result after restitution and `bounce_on`; set it to replace that result. With no part attached, the result is vanilla's, bit for bit. A non-finite `movement` discards only that part's output: the next part sees the last accepted movement.
    ///
    /// It runs inside the entity's move on the level random host (`LevelRandomSide`), as `step_on` does: it reads blocks and draws the level's random in vanilla's order, so keep the movement answer a pure function of the event and the level, the same on both sides and on replay. For a dropped item the server also lends the stack as `event.item` and a `event.discard` flag: set `discard`, or set the stack to `None`, to consume the item without loot or pickup; both are `None` and `false` for every other body and on a client. The stack is lent after restitution and before block effects, merging and pickup. A movement skipped by the item's normal tick sends no notification.
    ///
    /// A `side = "server"` mod's part is not called for a body a client controls (a player, or a vehicle a player is driving) and runs normally for every other body.
    ///
    /// This replaces `item_after_vertical_collision`: move the part to `after_fall_on`, read `event.item`, and check `event.side` instead of `client`.
    #[hook(
        side = "both",
        contract = "collect",
        out = "movement",
        scope = "block",
        key = "state",
        host = "level_random_side",
        dispatch = "direct",
        target = "sunrise_client::game::native_hooks::block_landing::AfterFallOnView<'_>::native_after_fall_on",
        neoforge = "none (vanilla Block.updateEntityMovementAfterFallOn)",
        version = 1
    )]
    fn after_fall_on(
        entity: EntityRef,
        kind: &str,
        state: BlockState,
        pos: BlockPos,
        side: ContactSide,
        velocity_before: [f64; 3],
        movement: &mut [f64; 3],
        item: &mut Option<ItemStack>,
        discard: &mut bool,
    );
}
