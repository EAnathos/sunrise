//! The `rider_position` hook: declarations the mod API generator reads (see `hooks/mod.rs`).

pub trait Hooks {
    /// Where a mod's vehicle puts one of its passengers: vanilla's `Entity.positionRider(Entity,
    /// MoveFunction)`, which a vehicle class overrides to place its riders (Create's contraption
    /// and seat entities do). The part is attached to the vehicle's own entity type, and only
    /// the mod that declares that type may attach it: a `rider_position` part on another mod's
    /// type, or on a vanilla type, refuses the load, so each type has one answer.
    ///
    /// Asked where Sunrise seats a passenger of a mod-declared general entity (`vehicle`) on
    /// both sides: the server's tick, and the client's own simulation of the ride. `passenger`
    /// is any rider (a mob, a general entity or a player); read its kind, position and
    /// attachments through `host`, which says nothing it could not tell on both sides. `partial_tick` is
    /// `1.0` for the position the tick ends on and `0.0` for the one it began at, as a
    /// renderer interpolates between them. `Some(position)` is where the passenger's own
    /// position (its feet, `Entity.position`) goes: the answer in place of the vehicle's
    /// default passenger attachment, turned by the vehicle's yaw, less the passenger's own
    /// vehicle attachment. `None` keeps vanilla's placement, which is what a vehicle type with
    /// no part gets, and a vanilla vehicle is never asked. A component that is not finite is
    /// refused, and vanilla's placement stands for that call. The answer is never sent: both
    /// sides compute it, so a mod that places a player needs the mod on both sides and answers
    /// from what both know that tick; the server keeps vanilla's movement checks and its
    /// position wins. The host is the read-only one: a listener runs on replayed ticks and must
    /// be a pure function of its inputs.
    #[hook(
        target = "sunrise_client::game::native_hooks::rider_position::Game<'_>::native_rider_position",
        receiver = "read",
        dispatch = "api_carrier",
        side = "both",
        host = "read",
        contract = "replace",
        out = "position",
        scope = "entity",
        key = "vehicle",
        neoforge = "none (vanilla Entity.positionRider; IEntityExtension has no counterpart)"
    )]
    fn rider_position(
        vehicle: EntityRef,
        passenger: EntityRef,
        partial_tick: f32,
        position: &mut Option<[f64; 3]>,
    );
}
