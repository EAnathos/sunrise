//! Headless trade costs/modifiers: no game, window or server is started.
use serde_json::{Value, json};
use std::{fs, path::Path};
use sunrise_client::{
    items::{ItemStack, Items},
    merchant::{Registries, TradeContext, VillagerTrade},
    providers::Providers,
};
use sunrise_core::random::{LegacyRandom, RandomSource};
use sunrise_world::loot::{LootData, PackOverlay};

pub fn main() -> sunrise_client::Result<()> {
    let args: Vec<_> = crate::args().collect();
    let root = Path::new(&args[1]);
    let defaults = sunrise_world::item_defaults::read(root)?;
    let items = Items::catalog(root, &PackOverlay::NONE, &defaults)?;
    let providers = Providers::load(root);
    let loot = LootData::load(root, &PackOverlay::NONE, &defaults)?;
    let registries = Registries {
        items: &items,
        providers: &providers,
        types: sunrise_world::loot::types::Types::capture(),
        predicates: loot.predicates(),
        modifiers: loot.modifiers(),
    };
    let ctx = TradeContext::new(
        &items,
        &providers,
        &loot,
        Some("minecraft:plains"),
        [0.0; 3],
        None,
    );
    let mut output = String::new();
    for line in fs::read_to_string(&args[2])?.lines() {
        let v: Value = serde_json::from_str(line)?;
        let mut random = LegacyRandom::new(v["seed"].as_i64().unwrap());
        let o = VillagerTrade::parse(&registries, &v["trade"])
            .map_err(std::io::Error::other)?
            .offer(&ctx, &mut random);
        let result = if let Some(o) = o {
            let mut levels = o.result.crafting_enchantments().to_vec();
            levels.sort_by(|a, b| a.0.cmp(&b.0));
            let payments: Vec<_> = ["plain", "renamed", "wrong", "extra_potion"]
                .iter()
                .map(|kind| {
                    let mut p =
                        ItemStack::new("minecraft:potion", 2).with_potion(if *kind == "wrong" {
                            "minecraft:awkward"
                        } else {
                            "minecraft:water"
                        });
                    if *kind == "renamed" {
                        p.data_mut().set_loot_component(
                            "minecraft:custom_name",
                            &Some(sunrise_core::nbt::Tag::String("Bottle".into())),
                        );
                    }
                    if *kind == "extra_potion" {
                        p.data_mut()
                            .potion_extra
                            .push(("custom_color".into(), sunrise_core::nbt::Tag::Int(123)));
                    }
                    let mut a = Some(p);
                    let accepted = o.take(&items, &mut a, &mut None);
                    json!([accepted, a.map_or(0, |s| s.count)])
                })
                .collect();
            json!({"item": &*o.result.item, "count": o.result.count, "levels": levels.iter().map(|(id,l)| json!([&**id,l])).collect::<Vec<_>>(), "a": o.base_cost_a.stack.count, "b": o.cost_b.as_ref().map(|b| b.stack.count), "payments": payments})
        } else {
            Value::Null
        };
        output.push_str(&json!({"result": result, "next":random.next_long()}).to_string());
        output.push('\n');
    }
    fs::write(&args[3], output)?;
    Ok(())
}
