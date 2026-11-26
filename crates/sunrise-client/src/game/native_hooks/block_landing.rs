use super::*;

impl HitLevel<'_> {
    /// `Block.fallOn`: entity `entity` of type `kind` landed on `state` at `pos` after falling
    /// `distance` blocks. Writable distance and multiplier feed `causeFallDamage` before
    /// sounds and hurt. A zero multiplier prevents both. A creative or
    /// fall-immune entity keeps its immunity. Players and mobs
    /// land here; dropped items also land with zero multiplier. Generated dispatch stages
    /// every requested API LandingWrite before committing the fall inputs or the engine write
    /// queue; an invalid state refuses the whole callback's output.
    pub(in crate::game) fn native_fall_on(&mut self, call: super::fire::FallOnCall<'_>) {
        self.fire_fall_on(call);
    }
    /// `Block.bounceOn`: entity `entity` of type `kind` bounced off `state` at `pos` and fell
    /// `fall_distance` blocks. `movement` is the movement the bounce leaves it, before
    /// vanilla sets it: change it to change what the entity keeps. The entity types that simulate a
    /// bounce on the server use this path.
    pub(in crate::game) fn native_bounce_on(&mut self, call: super::fire::BounceOnCall<'_>) {
        self.fire_bounce_on(call);
    }
}

pub(super) struct AfterFallOnView<'a>(pub(super) mod_api::LevelRandomSide<'a>);

impl AfterFallOnView<'_> {
    /// `Block.updateEntityMovementAfterFallOn`: the body of `fall` ended its move with a downward
    /// collision. `movement` is the velocity the move leaves; a part's non-finite answer is
    /// dropped and the next part sees the last accepted one. A dropped item on the server lends
    /// its stack and `discard`.
    pub(super) fn native_after_fall_on(
        &mut self,
        fall: sunrise_client::block_contact::AfterFall<'_>,
        movement: &mut [f64; 3],
        loan: Option<(&mut ItemStack, &sunrise_client::items::Items)>,
        discard: &mut bool,
    ) {
        use crate::game::api_values::{TryIntoApi, TryIntoEngine};
        let c = fall.contact;
        let (Ok(state), Some(epoch), Ok(id)) =
            (c.state.try_into_api(), fall.epoch, u32::try_from(c.entity))
        else {
            return;
        };
        let side = match &mut self.0 {
            mod_api::LevelRandomSide::Server(level) => mod_api::LevelRandomSide::Server(*level),
            mod_api::LevelRandomSide::Client(level) => mod_api::LevelRandomSide::Client(*level),
        };
        let mut item = loan
            .as_ref()
            .and_then(|(stack, _)| stack.try_into_api().ok());
        let mut loan = loan.filter(|_| item.is_some());
        mod_api::dispatch_after_fall_on(
            side,
            mod_api::EntityRef::new(epoch, id),
            c.kind,
            state,
            mod_api::BlockPos::new(c.position.x, c.position.y, c.position.z),
            fall.side,
            fall.velocity_before.components(),
            &mut item,
            discard,
            movement,
            fall.client_controlled,
            |part, level, event| {
                let kept_movement = *event.movement;
                let kept_item = event.item.clone();
                part.after_fall_on(level, event);
                if !event.movement.iter().all(|v| v.is_finite()) {
                    *event.movement = kept_movement;
                }
                if let Some((resident, items)) = &mut loan {
                    // Only a changed, nonempty answer is a stack write. A refused write
                    // leaves the resident stack and the next Part's input alone.
                    if *event.item != kept_item
                        && let Some(reply) = event.item.as_ref()
                    {
                        match reply.try_into_engine(*items) {
                            Ok(stack) => **resident = stack,
                            Err(error) => {
                                *event.item = kept_item;
                                log::warn!("mod after_fall_on item write refused: {error:?}");
                            }
                        }
                    }
                } else {
                    *event.item = None;
                    event.discard = false;
                }
            },
        );
        *discard = loan.is_some() && (*discard || item.is_none());
    }
}

#[cfg(test)]
mod landing_crossing_tests {
    use super::*;
    use crate::game::api_values::TryIntoApi;
    use mod_api::{BlockPart, FallOnEvent, Hooks, LevelRandomHost, ModEntry, Registrar};
    use std::sync::{Arc, Mutex};

    #[derive(Clone, Default)]
    struct LandingPart(Arc<Mutex<Option<(mod_api::BlockState, bool)>>>);
    #[mod_api::sunrise_part]
    impl BlockPart for LandingPart {
        fn fall_on(&self, _: &mut dyn LevelRandomHost, event: &mut FallOnEvent<'_>) {
            let (state, invalid) = self.0.lock().unwrap().unwrap();
            event.distance = 99.0;
            event.damage_multiplier = 2.0;
            event.request(mod_api::LandingWrite::SetBlock(state));
            if invalid {
                event.request(mod_api::LandingWrite::SetBlock(
                    mod_api::__private::block_state_from_ordinal(state.block(), u16::MAX),
                ));
            }
        }
    }
    struct LandingMod(LandingPart);
    #[mod_api::__subscriptions]
    impl Hooks for LandingMod {
        fn register(&self, r: &mut dyn Registrar, _: &mod_api::RegistrationContext) {
            let stone = r.block_key("minecraft:stone");
            r.block_part(stone, self.0.clone());
        }
    }

    #[test]
    #[ignore = "daily"]
    fn landing_crossing_refuses_invalid_writes_and_sibling_damage() {
        let part = LandingPart::default();
        let mods: mod_api::Mods = vec![ModEntry::new(
            "landing_atomic",
            Box::new(LandingMod(part.clone())),
        )]
        .into();
        crate::game::api_values::install_parts(&mods).unwrap();
        mod_platform::testing::with_mods(mods, || {
            crate::game::native_entity_refs::tests::with_game(|game| {
                let stone = game
                    .pack
                    .assets
                    .registry
                    .default_state("minecraft:stone")
                    .unwrap();
                let state = stone.try_into_api().unwrap();
                let original =
                    vec![sunrise_world::level::LandingWrite::DestroyBlock { drop: false }];
                for invalid in [false, true] {
                    *part.0.lock().unwrap() = Some((state, invalid));
                    let mut distance = 5.0;
                    let mut multiplier = 1.0;
                    let mut writes = original.clone();
                    let mut level = sunrise_client::health::TestLevel::new(0);
                    HitLevel(level.level()).native_fall_on(super::super::fire::FallOnCall {
                        dimension: "minecraft:overworld",
                        entity: 1,
                        kind: "minecraft:player",
                        state: stone,
                        pos: BlockPos::new(1, 64, 1),
                        distance: &mut distance,
                        damage_multiplier: &mut multiplier,
                        writes: &mut writes,
                    });
                    if invalid {
                        assert_eq!(
                            (distance, multiplier),
                            (5.0, 1.0),
                            "invalid write must not commit sibling inputs"
                        );
                        assert_eq!(writes, original, "valid prefix must not reach engine queue");
                    } else {
                        assert_eq!(
                            (distance, multiplier),
                            (99.0, 2.0),
                            "the real registered callback fired"
                        );
                        assert_eq!(
                            writes,
                            vec![
                                original[0],
                                sunrise_world::level::LandingWrite::SetBlock(stone)
                            ]
                        );
                    }
                }
            });
        });
    }
}
