use super::*;

impl Game<'_> {
    /// A block entity of `state` built the way a client builds the one it receives, standing at
    /// `pos` but not in the level: `EntityBlock.newBlockEntity(pos, state)` and then
    /// `handleUpdateTag(update_tag)`. A mod's block entity starts with the data of its
    /// `block_entity` hook, fired here exactly as for a placed block, and `update_tag` is merged
    /// in as a client's copy merges a sent tag. A vanilla block entity keeps `update_tag` as
    /// given, under its own type id. `None` for a state or a block without a block entity.
    pub(in crate::game) fn new_block_entity(
        &mut self,
        pos: mod_api::BlockPos,
        state: mod_api::BlockState,
        update_tag: &Compound,
    ) -> Option<mod_api::SceneBlockEntity> {
        use crate::game::api_values::{TryIntoApi, TryIntoEngine};
        let state = state.try_into_engine(&()).ok()?;
        let made = self.new_block_entity_for_state(state, [pos.x, pos.y, pos.z])?;
        let (id, fields) = match made {
            BlockEntity::Mod(mut entity) => {
                entity.merge_update_tag(update_tag);
                (entity.id().to_owned(), (**entity).try_into_api().ok()?)
            }
            vanilla => (
                vanilla.id().to_owned(),
                mod_api::item::containers::ModBlockEntityFields {
                    nbt: update_tag.clone(),
                    ..Default::default()
                },
            ),
        };
        Some(mod_api::SceneBlockEntity::new(Identifier::parse(&id).ok()?, fields).at(pos))
    }
}
