<!-- chapter: Moving a player -->
<!-- separator: 1 -->

# Moving a player

`player.entity().move_by(host, delta, cause)` (`EntityRef::move_by`, the call that moves any other entity, on a
`&mut dyn ServerHost`) moves a player by `delta` through the level as `Entity.move` would: blocks, other entities' colliders and the player's
collision exclusions stop it, and a step up is taken. It returns the displacement made. As for every entity, a
`delta` that is not finite is refused; any finite one is swept. The `entity_move` hook hears it once, for
the player and with `cause`, and a listener may replace or cancel it as for any other entity (a cancelled move is
`Some([0.0; 3])` and the client is told nothing); `cause` changes only what the hook hears, not the physics.

The server's copy moves at once, and the player's client is sent a relative teleport: it adds the displacement to where
it is when the packet arrives and keeps its motion and look, so what it walked in the meantime is kept. Until it
confirms, which a client does at the start of its next frame, the server drops the position of the player's own reports
(their rotation is kept, and nothing is counted against the player).

So `move_by` is for a one-off move, a launch or a pull, and not for every tick: a development build logs a warning when
one player is moved on 20 ticks in a row. For a player carried on every tick (a conveyor, a current), use `player.entity().move_self(host, delta)`: the server's
copy moves in place, nothing is sent, and the client makes the same move on its own side (see below).

A player on a moving collider stays on it when the target is still over it, and lets go otherwise. The call is refused
(`None`, nothing moves) for a value that is not finite, a target outside the world, a player that is riding something,
a sleeper, a player without a connection, or a move the collision query cannot answer.

## Velocity, position and fall distance

One set of writes on `EntityRef` serves both sides; each takes any `&mut dyn Host` and returns
`Result<_, MoveWriteError>`:

- `entity.set_velocity(host, [x, y, z])` replaces the velocity, in blocks per tick (`Entity.setDeltaMovement`).
- `entity.push(host, delta)` adds to it as `Entity.push` does: any game mode, no clamp.
- `entity.set_on_ground(host, flag)` sets the on-ground flag (`Entity.setOnGround`), with no movement or fall processing.
- `entity.reset_fall_distance(host)` clears the accumulated fall distance (`Entity.resetFallDistance`).
- `entity.set_pos(host, [x, y, z])` is `Entity.setPos`: the body, its box and its section tracking move to the
  position, with no collision and no packet, and nothing else changes. A server player's copy is placed in place, its
  client is told nothing and its reports are not dropped.
- `entity.move_self(host, delta)` is `Entity.move(MoverType.SELF, delta)`: it collides, steps up and updates the
  ground flag and fall state, and returns the displacement made. On a server player it uses the player's own
  collisions, collision exclusions and mod colliders (a spectator goes through blocks), sends no packet and waits for
  no confirmation. The `entity_move` hook hears it with `MoveCause::SelfMovement`, and a listener's replacement or
  veto applies to the server copy only.

`entity.fall_distance(host)` reads the accumulated fall distance in blocks, or `None` for a stale handle.

The error says why nothing was written: `Stale` (the handle's body is gone), `NotSimulatedHere`
(see below), `Riding` and `Sleeping` (a `move_self` of a player held in place by its vehicle or bed), `NotFinite` (only a value
that is not finite is refused; vanilla bounds none of these) and `Unavailable` (the host cannot write here: a
callback that lends no writable host, such as `entity_entering_section`, or a player with no body).

On the server these work on any body it keeps, including simulated non-players, and a server player's
velocity reaches its own client by a motion packet. On a client they work on the bodies it simulates: its own
player and the vehicle it steers. Any other entity answers `NotSimulatedHere`; the server moves it, and
`interpolate_to` is the client's write for what it shows. The `entity_move` and `living_travel` hooks take no
host, so a write cannot arrive from inside one.

### Carrying a server player

The server's copy and the client make the same move, as vanilla block code does on both sides. The hub then measures the
player's next report from the moved position, as `handleMovePlayer` measures from the server player's current position,
so the carried distance does not count toward the speed check. A move the client did not predict is corrected by the
usual "moved wrongly" or "moved too quickly" path. Calls apply at once, in call order.

## Checking what blocks a move

On either side, `entity.piston_push_reaction(host)` reads vanilla's piston reaction, including
`PushReaction::IgnoreEntity` for marker armor stands. `entity.is_hanging(host)` reads the class:
paintings and frames qualify; leash knots do not. Both take `&dyn Host` and return `Ok(None)` for
a stale handle or `Err(LevelReadError::Unavailable)` if the host does not support that read.
A general type can supply a reaction to `declare_general_entity`; pass `None` to use
`PushReaction::PushPull`.

## The client half

The client moves its own player. Write a prediction (a conveyor moving a player, boots that hover) from
`player_tick_pre` on `HostSide::Client`, when `host.local_player() == Some(event.player)`, before the player's own
movement:

- `player.entity().move_self(host, [x, y, z])` applies a displacement as `Entity.move(MoverType.SELF, delta)`.
  It steps up and collides as the player's own move does, including moving colliders and collision exclusions,
  updates the ground flag and fall state, and has the usual effects on velocity. It returns the displacement
  actually made, `Err(Riding)` or `Err(Sleeping)` for a held player, and `Err(Unavailable)` for a dead player or
  a hook with no writable client world. Hooks such as `client_tick_pre` and `input_key` can also call it. The
  client does not fire the server's `entity_move` hook. A crossing notifies `entity_entering_section` at the
  position write, before the move updates the ground flag, even when another move returns the player to its
  starting section in the same tick.
- `set_velocity`, `push`, `set_on_ground`, `set_pos` and `reset_fall_distance` on the local player's `entity()`
  write as described above. `set_on_ground` sets the flag this tick's jump decision reads, and the move then
  sets it again from the collision. `reset_fall_distance` does not reset the server's copy.

None of these calls sends a packet. The normal position report carries the movement and ground flag, not the
fall-distance reset. The server checks the report as usual, correcting a move its speed or collision check refuses.
A server velocity write reaches that player's client by a motion packet, which replaces the
client's velocity outright.

On either side, `player.supporting_block(host)` returns the player's recorded support block,
which may be beside the column under their feet. `player.on_block(host)` reads vanilla's
`getOnPos()`: the support when present, otherwise the block at the feet with vanilla's small
downward offset. The client reads its own player's last move; other players return `Ok(None)`
there.

At `player_tick_pre` the player's input fields still hold the previous tick's applied values. To read or edit this
tick's input, use `movement_input_update`, which lends the sampled input before auto-jump and sprint decisions:

```rust,ignore
fn movement_input_update(
    &self,
    _host: &dyn mod_api::ClientHost,
    event: &mut mod_api::MovementInputUpdateEvent<'_>,
) {
    event.input.move_vector[1] *= 1.3; // Scale forward movement without changing the keys.
}
```

The vector is `[left, forward]`. `event.input.key_presses` holds `forward`, `backward`, `left`, `right`, `jump`,
`sneak` and `sprint` separately. Editing a direction key does not recalculate the vector; scaling the vector does
not change those keys. The server receives the final flags, including a jump press added by auto-jump, not the
vector. Sprint is a key press, not a sprint-state switch: vanilla eligibility, latched sprint and double-tap still
apply. A listener that only reads the input does not change sprinting.
