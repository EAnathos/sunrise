#[cfg(test)]
mod tests {
    use crate::game::{
        Game,
        native_entity_refs::tests::{run_fresh_cases, with_game_role},
    };
    use mod_api::prelude::BlockEntitiesClientHost;
    use mod_api::*;
    use sunrise_world::registry::BlockStateId;

    struct Holder;
    #[mod_api::sunrise_part]
    impl BlockPart for Holder {}
    #[mod_api::sunrise_part]
    impl BlockEntityPart for Holder {
        fn block_entity(
            &self,
            _: LevelSide<'_>,
            event: &mut BlockEntityEvent<'_>,
        ) -> Option<Compound> {
            Some(Compound::from([
                ("count".into(), Tag::Int(7)),
                ("seen_y".into(), Tag::Int(event.pos[1])),
            ]))
        }
    }

    struct User;
    #[mod_api::__subscriptions]
    impl Hooks for User {
        fn register(&self, r: &mut dyn Registrar, _: &RegistrationContext) {
            let key = r.block_entity_type("holder").blocks(&["test:a"]).build();
            r.block_entity_part(&key, Holder).unwrap();
        }
        fn blocks(&self, _: &RegistrationContext, e: &mut BlocksEvent<'_>) {
            e.register(Block::new("test:a", "minecraft:white_banner"))
                .unwrap();
        }
    }

    fn api_state(game: &Game<'_>, name: &str) -> BlockState {
        use crate::game::api_values::TryIntoApi;
        let id: BlockStateId = game.pack.assets.registry.default_state(name).unwrap();
        id.try_into_api().unwrap()
    }

    /// A mod's block entity is made by its `block_entity` hook at the given position with the
    /// update tag merged over it; a block with none gives `None`; a vanilla one keeps the tag.
    #[test]
    #[ignore = "daily"]
    fn a_client_builds_a_detached_block_entity_from_a_state_and_an_update_tag() {
        const NAME: &str = "game::native_hooks::client_new_block_entity_tests::tests::a_client_builds_a_detached_block_entity_from_a_state_and_an_update_tag";
        if run_fresh_cases(NAME, "SUNRISE_NEW_BLOCK_ENTITY", &["run"]) {
            return;
        }
        let mods: Mods = vec![ModEntry::new("test", Box::new(User))].into();
        mod_platform::__private::install(mods.clone());
        crate::game::api_values::install_parts(&mods).unwrap();
        let base = std::path::PathBuf::from(std::env::var_os("SUNRISE_TEST_RESOURCES").unwrap());
        let root = crate::game::mods::content_root(&base, &Default::default()).unwrap();
        with_game_role(
            root.prepared().to_path_buf(),
            crate::game::execution_role::ExecutionRole::Client,
            |game| {
                let tag =
                    Compound::from([("count".into(), Tag::Int(9)), ("extra".into(), Tag::Int(5))]);
                let pos = BlockPos::new(3, 64, 4);
                let state = api_state(game, "test:a");
                let entity = BlockEntitiesClientHost::new_block_entity(game, pos, state, &tag)
                    .expect("test:a has a block entity");
                assert_eq!(entity.pos, pos);
                let view = entity.view();
                assert_eq!(view.id(), "test:holder");
                assert_eq!(view.item_slots(), 0);
                assert!(view.item_slot(0).is_none());
                let nbt = view.nbt();
                // The tag replaces the hook's `count`, adds `extra`, and the hook saw the y given.
                assert_eq!(nbt.get(&"count".into()), Some(&Tag::Int(9)));
                assert_eq!(nbt.get(&"extra".into()), Some(&Tag::Int(5)));
                assert_eq!(nbt.get(&"seen_y".into()), Some(&Tag::Int(64)));

                let stone = api_state(game, "minecraft:stone");
                assert!(
                    BlockEntitiesClientHost::new_block_entity(game, pos, stone, &tag).is_none()
                );

                let chest = api_state(game, "minecraft:chest");
                let vanilla = BlockEntitiesClientHost::new_block_entity(game, pos, chest, &tag)
                    .expect("a chest has a block entity");
                assert_eq!(vanilla.view().id(), "minecraft:chest");
                assert_eq!(vanilla.view().nbt(), &tag);
            },
        );
    }
}
