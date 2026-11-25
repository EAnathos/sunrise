//! A cat or wolf with no variant holder (a world with no variant table) sends no
//! variant or sound variant ids: the client keeps its own unbound default.
use super::super::lan;
use super::pet_pose_meta_tests::meta_hub;
use super::tests::fixture_mob;
use sunrise_client::lan::data::RegistryRef;
use sunrise_protocol::entity_data::{Value, serializer};

fn variant_entries(
    m: &sunrise_client::mobs::Mob,
    hub: &sunrise_client::lan::hub::Hub,
) -> Vec<(u8, i32, Value)> {
    let (mut meta, mut defaults) = (Vec::new(), Vec::new());
    lan::mob_meta(m, hub, None, 0, &mut meta, &mut defaults);
    let variant_types = [
        serializer::CAT_VARIANT,
        serializer::CAT_SOUND_VARIANT,
        serializer::WOLF_VARIANT,
        serializer::WOLF_SOUND_VARIANT,
    ];
    meta.into_iter()
        .chain(defaults)
        .filter(|(_, ty, _)| variant_types.contains(ty))
        .collect()
}

#[test]
fn a_cat_without_a_variant_sends_no_default_variant_ids() {
    let hub = meta_hub();
    let mut cat = fixture_mob("minecraft:cat");
    assert!(variant_entries(&cat, &hub).is_empty());
    cat.extra.cat_variant = Some(RegistryRef::new(2));
    cat.extra.cat_sound_variant = Some(RegistryRef::new(1));
    assert_eq!(
        variant_entries(&cat, &hub),
        vec![
            (20, serializer::CAT_VARIANT, Value::Id(2)),
            (24, serializer::CAT_SOUND_VARIANT, Value::Id(1)),
        ]
    );
}

#[test]
fn a_wolf_without_a_variant_sends_no_default_variant_ids() {
    let hub = meta_hub();
    let mut wolf = fixture_mob("minecraft:wolf");
    assert!(variant_entries(&wolf, &hub).is_empty());
    wolf.extra.wolf_variant = Some(RegistryRef::new(3));
    wolf.extra.wolf_sound_variant = Some(RegistryRef::new(1));
    assert_eq!(
        variant_entries(&wolf, &hub),
        vec![
            (23, serializer::WOLF_VARIANT, Value::Id(3)),
            (24, serializer::WOLF_SOUND_VARIANT, Value::Id(1)),
        ]
    );
}
