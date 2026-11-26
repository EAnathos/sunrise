//! Shape queries for a supplied state without replacing the block in the world.
use super::{Game, perspective};
use mod_api::BlockShapeKind;
use std::ops::ControlFlow;
use sunrise_client::{
    block_entity_anim::BlockEntityAnims, blocks::VisualShape, collisions::SceneCollisions,
    world::World,
};
use sunrise_core::{geometry::VoxelShape, position::BlockPos};
use sunrise_world::{
    block_collision::BlockCollisionRegistry,
    collision::ShapeChannel,
    collision_context::{CollisionContext, EntityContextKind},
    registry::BlockStateId,
};

/// Common empty-context `BlockStateBase.getCollisionShape` query, including contextual
/// and block-entity-published shapes. The returned grid shares its backing storage.
pub(super) fn collision_shape(
    collision: &BlockCollisionRegistry<'_>,
    world: &World,
    state: BlockStateId,
    pos: [i32; 3],
) -> VoxelShape {
    let mut scene = SceneCollisions {
        world,
        binding: collision,
        subject: None,
    };
    collision
        .collision_shape_with_context(
            &mut scene,
            state,
            BlockPos::new(pos[0], pos[1], pos[2]),
            &CollisionContext::empty(false),
        )
        .unwrap_or_else(|_| VoxelShape::empty())
}

/// The geometry chosen by selection, before its column offset is applied.
#[derive(Clone, Copy)]
pub(super) enum Outline<'a> {
    Published(&'a VoxelShape),
    Declared(&'a VoxelShape, EntityContextKind),
    Dynamic([f64; 6]),
    Default(&'a sunrise_client::blocks::StateFacts),
}

impl Game<'_> {
    pub(super) fn selected_outline<'a>(
        &'a self,
        world: &'a World,
        state: BlockStateId,
        anims: &BlockEntityAnims,
        pos: [i32; 3],
        player_context: bool,
    ) -> (Outline<'a>, [f64; 3]) {
        let facts = self.res.facts().get(state);
        let default_offset = || {
            perspective::outline_offset(
                &self.pack.context.tables,
                state,
                pos[0],
                pos[2],
                facts.outline_offset,
            )
        };
        if let Some(shape) =
            sunrise_client::collisions::published_outline(world, self.collision, state, pos)
        {
            // Published outlines already followed the template's outline offset before
            // declarations added their own channels.
            return (Outline::Published(shape), default_offset());
        }
        let cached = self.collision.cached_shapes();
        let kind = if player_context {
            self.outline_context_kind()
        } else {
            EntityContextKind::Other
        };
        if let Some(shape) = cached.context_outline_shape(state, kind) {
            return (
                Outline::Declared(shape, kind),
                cached.shape_offset(state, ShapeChannel::ContextOutline, pos),
            );
        }
        if let Some(bounds) = self.context_outline(pos, state, player_context, anims) {
            return (Outline::Dynamic(bounds), [0.0; 3]);
        }
        (Outline::Default(facts), default_offset())
    }

    pub(super) fn outline_edges_iter(
        &self,
        state: BlockStateId,
        pos: [i32; 3],
    ) -> impl Iterator<Item = [f64; 6]> + '_ {
        let (outline, offset) =
            self.selected_outline(&self.world, state, &self.be_anims, pos, true);
        let (owned, cached) = match outline {
            Outline::Published(shape) => (shape.edges(), &[][..]),
            Outline::Declared(_, kind) => (
                Vec::new(),
                self.collision
                    .cached_shapes()
                    .context_outline_edges(state, kind)
                    .unwrap_or_default(),
            ),
            Outline::Dynamic(_) => (sunrise_client::blocks::cube_edges(), &[][..]),
            Outline::Default(facts) => (Vec::new(), facts.outline_edges.as_ref()),
        };
        owned
            .into_iter()
            .chain(cached.iter().copied())
            .map(move |edge| {
                std::array::from_fn(|i| {
                    let axis = i % 3;
                    let local = match outline {
                        Outline::Dynamic(b) => b[axis] + edge[i] * (b[axis + 3] - b[axis]),
                        _ => edge[i],
                    };
                    f64::from(pos[axis]) + offset[axis] + local
                })
            })
    }

    /// The same outline traversal without allocating a box list.
    pub(super) fn outline_boxes_iter<'a>(
        &'a self,
        world: &'a World,
        state: BlockStateId,
        anims: &BlockEntityAnims,
        pos: [i32; 3],
        player_context: bool,
    ) -> impl Iterator<Item = [f64; 6]> + 'a {
        let (outline, offset) = self.selected_outline(world, state, anims, pos, player_context);
        let base = std::array::from_fn(|i| f64::from(pos[i]) + offset[i]);
        outline_boxes(outline, base)
    }

    /// `LevelReader.isUnobstructed(state, pos, CollisionContext.empty())` in a server level:
    /// whether no `blocksBuilding` entity is in the supplied state's collision shape at `pos`.
    pub(super) fn level_is_unobstructed(
        &self,
        level: mod_api::LevelRef,
        pos: [i32; 3],
        state: BlockStateId,
    ) -> Result<bool, mod_api::LevelReadError> {
        let world = self.native_level_world_result(level)?;
        let shape = collision_shape(self.collision, world, state, pos).moved(
            sunrise_core::geometry::Vec3::new(
                f64::from(pos[0]),
                f64::from(pos[1]),
                f64::from(pos[2]),
            ),
        );
        self.is_shape_unobstructed(level, world, &shape)
            .map_err(|_| mod_api::LevelReadError::Unavailable)
    }

    pub(super) fn visit_state_shape(
        &self,
        world: &World,
        anims: &BlockEntityAnims,
        state: BlockStateId,
        pos: [i32; 3],
        kind: BlockShapeKind,
        visit: &mut dyn FnMut([f64; 6]) -> ControlFlow<()>,
    ) -> ControlFlow<()> {
        match kind {
            BlockShapeKind::Outline => {
                let (outline, offset) = self.selected_outline(world, state, anims, pos, false);
                // Stay block-local; translating to world space and back loses precision.
                outline_boxes(outline, offset).try_for_each(visit)
            }
            BlockShapeKind::Collision => mod_api::__private::voxel_shape_from_core(
                collision_shape(self.collision, world, state, pos),
            )
            .boxes()
            .try_for_each(visit),
            // `BlockStateBase.getVisualShape`, from the same table `ClipBlock::Visual` reads.
            BlockShapeKind::Visual => {
                let kind = match self.res.facts().get(state).visual_shape() {
                    VisualShape::Collision => BlockShapeKind::Collision,
                    VisualShape::Outline => BlockShapeKind::Outline,
                    VisualShape::Empty => return ControlFlow::Continue(()),
                    VisualShape::Block => return visit([0.0, 0.0, 0.0, 1.0, 1.0, 1.0]),
                };
                self.visit_state_shape(world, anims, state, pos, kind, visit)
            }
            _ => unreachable!("BlockShapeKind: unhandled variant"),
        }
    }
}

fn outline_boxes(outline: Outline<'_>, base: [f64; 3]) -> impl Iterator<Item = [f64; 6]> + '_ {
    let (voxel, dynamic, defaults) = match outline {
        Outline::Published(shape) | Outline::Declared(shape, _) => (shape.boxes(), None, &[][..]),
        Outline::Dynamic(bounds) => (&[][..], Some(bounds), &[][..]),
        Outline::Default(facts) => (&[][..], None, &facts.outline[..]),
    };
    voxel
        .iter()
        .map(|b| {
            let min = b.min_position();
            let max = b.max_position();
            [min.x, min.y, min.z, max.x, max.y, max.z]
        })
        .chain(dynamic)
        .chain(defaults.iter().copied())
        .map(move |b| std::array::from_fn(|i| base[i % 3] + b[i]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::api_values::TryIntoApi;

    /// `BlockState.getVisualShape`: nothing for glass, iron bars and powder snow, a full
    /// block for soul sand and mud, the outline for a snow layer and a fence, the collision
    /// shape for any other block.
    #[test]
    #[ignore = "daily"]
    fn visual_shape_follows_vanilla_overrides() {
        crate::game::native_entity_refs::tests::with_game(|game| {
            let level = game.level("minecraft:overworld").unwrap();
            for (block, expected) in [
                ("minecraft:glass", Vec::new()),
                ("minecraft:iron_bars", Vec::new()),
                ("minecraft:powder_snow", Vec::new()),
                ("minecraft:soul_sand", vec![[0.0, 0.0, 0.0, 1.0, 1.0, 1.0]]),
                ("minecraft:mud", vec![[0.0, 0.0, 0.0, 1.0, 1.0, 1.0]]),
                ("minecraft:snow", vec![[0.0, 0.0, 0.0, 1.0, 0.125, 1.0]]),
                (
                    "minecraft:oak_fence",
                    vec![[0.375, 0.0, 0.375, 0.625, 1.0, 0.625]],
                ),
                ("minecraft:stone_slab", vec![[0.0, 0.0, 0.0, 1.0, 0.5, 1.0]]),
            ] {
                let state = game.pack.assets.registry.default_state(block).unwrap();
                let mut boxes = Vec::new();
                assert_eq!(
                    level.visit_block_shape(
                        game,
                        state.try_into_api().unwrap(),
                        [0, 64, 0],
                        BlockShapeKind::Visual,
                        &mut |bounds| {
                            boxes.push(bounds);
                            ControlFlow::Continue(())
                        }
                    ),
                    Some(ControlFlow::Continue(())),
                    "{block}"
                );
                assert_eq!(boxes, expected, "{block}");
            }
        });
    }

    #[test]
    #[ignore = "daily"]
    fn supplied_shape_state_does_not_replace_world_state() {
        crate::game::native_entity_refs::tests::with_game(|game| {
            let level = game.level("minecraft:overworld").unwrap();
            let pos = [0, 64, 0];
            let stone = game
                .pack
                .assets
                .registry
                .default_state("minecraft:stone")
                .unwrap();
            let slab = game
                .pack
                .assets
                .registry
                .default_state("minecraft:stone_slab")
                .unwrap();
            let before = game.world.block(pos[0], pos[1], pos[2]);
            assert_ne!(before, stone);
            for kind in [BlockShapeKind::Outline, BlockShapeKind::Collision] {
                for (state, expected) in [
                    (stone, vec![[0.0, 0.0, 0.0, 1.0, 1.0, 1.0]]),
                    (slab, vec![[0.0, 0.0, 0.0, 1.0, 0.5, 1.0]]),
                    (before, Vec::new()),
                ] {
                    let mut boxes = Vec::new();
                    assert_eq!(
                        level.visit_block_shape(
                            game,
                            state.try_into_api().unwrap(),
                            pos,
                            kind,
                            &mut |bounds| {
                                boxes.push(bounds);
                                ControlFlow::Continue(())
                            }
                        ),
                        Some(ControlFlow::Continue(()))
                    );
                    assert_eq!(boxes, expected);
                }
            }
            assert_eq!(game.world.block(pos[0], pos[1], pos[2]), before);
        });
    }

    /// `LevelReader.isUnobstructed(state, pos, CollisionContext.empty())`: a standing armor stand
    /// blocks a full block, does not block a slab whose top is below the stand's feet, a marker
    /// stand blocks nothing, and a state with no collision shape is never obstructed.
    #[test]
    #[ignore = "daily"]
    fn is_unobstructed_tests_the_supplied_states_shape_against_building_entities() {
        use sunrise_core::geometry::Vec3;
        crate::game::native_entity_refs::tests::with_game(|game| {
            let level = game.level("minecraft:overworld").unwrap();
            let pos = [0, 64, 0];
            let state = |name: &str| {
                let id = game.pack.assets.registry.default_state(name).unwrap();
                id.try_into_api().unwrap()
            };
            let (stone, slab, air) = (
                state("minecraft:stone"),
                state("minecraft:stone_slab"),
                state("minecraft:air"),
            );
            for state in [stone, slab, air] {
                assert_eq!(level.is_unobstructed(game, pos, state), Ok(true));
            }
            // Feet at y 64.6: above the slab's top (64.5), inside the full block.
            game.armor_stands
                .push(sunrise_client::entities::ArmorStand::new(
                    9101,
                    Vec3::new(0.5, 64.6, 0.5),
                    0.0,
                ));
            assert_eq!(level.is_unobstructed(game, pos, stone), Ok(false));
            assert_eq!(level.is_unobstructed(game, pos, slab), Ok(true));
            assert_eq!(level.is_unobstructed(game, pos, air), Ok(true));
            assert_eq!(level.is_unobstructed(game, [4, 64, 0], stone), Ok(true));
            // Feet at y 64.4: inside the slab's shape too.
            game.armor_stands.clear();
            game.armor_stands
                .push(sunrise_client::entities::ArmorStand::new(
                    9102,
                    Vec3::new(0.5, 64.4, 0.5),
                    0.0,
                ));
            assert_eq!(level.is_unobstructed(game, pos, slab), Ok(false));
            // `Entity.blocksBuilding` is false for a marker armor stand.
            game.armor_stands.clear();
            let mut marker =
                sunrise_client::entities::ArmorStand::new(9103, Vec3::new(0.5, 64.4, 0.5), 0.0);
            marker.marker = true;
            game.armor_stands.push(marker);
            assert_eq!(level.is_unobstructed(game, pos, stone), Ok(true));
        });
    }
}
