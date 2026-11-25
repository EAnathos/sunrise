//! Trades load once and run on the loot evaluators. They read the prepared
//! resources, so they run in the daily.
use super::*;
use std::path::PathBuf;
use sunrise_world::item_defaults;

type Files = [(String, Vec<Vec<u8>>)];

fn file(key: &str, json: &str) -> (String, Vec<Vec<u8>>) {
    (key.to_owned(), vec![json.as_bytes().to_vec()])
}

struct Prepared {
    root: PathBuf,
    items: Items,
    providers: Providers,
    loot: LootData,
}

/// The prepared 26.3 resources with `files` as a data pack over them.
fn prepared(files: &Files) -> Prepared {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../.local/sunrise-client")
        .join(sunrise_core::VANILLA_VERSION);
    let overlay = PackOverlay::new(files);
    let defaults = item_defaults::read(&root).unwrap();
    let (registry, _) = sunrise_world::registry::BlockRegistry::from_facts_json_with_flags(
        std::fs::File::open(root.join("facts.json")).unwrap(),
    )
    .unwrap();
    let facts = crate::blocks::BlockFacts::load(&root, &registry).unwrap();
    let items = Items::load(&root, &registry, &facts, &overlay, &defaults).unwrap();
    let providers = Providers::load_with(&root, &overlay).unwrap();
    let loot = LootData::load(&root, &overlay, &defaults).unwrap();
    Prepared {
        root,
        items,
        providers,
        loot,
    }
}

impl Prepared {
    fn trades(&self, files: &Files) -> std::io::Result<Trades> {
        Trades::load(
            &self.root,
            &PackOverlay::new(files),
            &self.items,
            &self.providers,
            &self.loot,
        )
    }
}

/// Every game file of `villager_trade` and `trade_set` passes the load: 391 trades and 68 sets.
#[test]
#[ignore = "daily"]
fn every_vanilla_trade_and_set_loads() {
    let prepared = prepared(&[]);
    let trades = prepared.trades(&[]).unwrap();
    assert_eq!(trades.trades.len(), 391);
    assert_eq!(trades.sets.len(), 68);
}

/// A trade whose `given_item_modifier` names a function type nobody registered refuses the
/// whole data load, naming the entry.
#[test]
#[ignore = "daily"]
fn a_pack_trade_with_an_unknown_function_type_fails_the_load() {
    let files = [file(
        "villager_trade/test:bad",
        r#"{"wants":{"id":"minecraft:emerald"},"gives":{"id":"minecraft:stick"},
            "given_item_modifier":{"type":"test:nope"}}"#,
    )];
    let error = prepared(&files).trades(&files).err().unwrap();
    assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
    assert!(
        error.to_string().contains("villager_trade test:bad"),
        "{error}"
    );
}

/// A pack trade's offer: `max_uses` names a `context_int_provider`, the `merchant_predicate`
/// reads the villager's type, and the `given_item_modifier` has a condition of its own.
#[test]
#[ignore = "daily"]
fn a_pack_trade_offer_runs_its_providers_predicate_and_modifier() {
    let villager = r#"{"type":"minecraft:entity_properties","entity":"this","predicate":
        {"minecraft:predicates":{"minecraft:villager/variant":%s}}}"#;
    let files = [
        file(
            "context_int_provider/test:seven",
            r#"{"type":"minecraft:constant","value":7}"#,
        ),
        file(
            "villager_trade/test:stack",
            &format!(
                r#"{{"wants":{{"id":"minecraft:emerald","count":2}},"gives":{{"id":"minecraft:stick"}},
                "max_uses":"test:seven",
                "merchant_predicate":{},
                "given_item_modifier":{{"type":"minecraft:set_count","count":5,"conditions":[{}]}}}}"#,
                villager.replace("%s", r#"["minecraft:plains","minecraft:desert"]"#),
                villager.replace("%s", r#""minecraft:plains""#),
            ),
        ),
        file(
            "trade_set/test:set",
            r#"{"trades":["test:stack"],"amount":1}"#,
        ),
    ];
    let prepared = prepared(&files);
    let trades = prepared.trades(&files).unwrap();
    let offers = |variant: &str| {
        let ctx = TradeContext::new(
            &prepared.items,
            &prepared.providers,
            &prepared.loot,
            Some(variant),
            [0.0; 3],
            None,
        );
        trades.offers_from_set(&ctx, "test:set", &mut sequence_random(1, "test:set"))
    };
    let plains = offers("minecraft:plains");
    assert_eq!(plains.len(), 1);
    assert_eq!(plains[0].max_uses, 7);
    assert_eq!(plains[0].base_cost_a.stack.count, 2);
    assert_eq!(
        (&*plains[0].result.item, plains[0].result.count),
        ("minecraft:stick", 5)
    );
    // The function's own condition fails for a desert villager: the stack is left as `gives`.
    let desert = offers("minecraft:desert");
    assert_eq!(desert.len(), 1);
    assert_eq!(desert[0].result.count, 1);
    // The trade's predicate fails for a taiga villager: no offer.
    assert!(offers("minecraft:taiga").is_empty());
}

/// Potion and villager trade tags bind through `TagLoader`: a pack's layer removes and adds
/// entries, and a tag with a missing required member is dropped.
#[test]
#[ignore = "daily"]
fn pack_potion_and_trade_tags_bind_like_tag_loader() {
    let files = [
        file(
            "villager_trade/minecraft:offer",
            r#"{"wants":{"id":"minecraft:emerald"},"gives":{"id":"minecraft:stick"}}"#,
        ),
        (
            "tags/minecraft:potion/pool".to_owned(),
            vec![
                br#"{"values":["minecraft:swiftness","minecraft:strength"]}"#.to_vec(),
                br#"{"values":["minecraft:luck"],"remove":["minecraft:swiftness"]}"#.to_vec(),
            ],
        ),
        (
            "tags/minecraft:villager_trade/offers".to_owned(),
            vec![
                br#"{"values":["minecraft:offer"]}"#.to_vec(),
                br#"{"values":[{"id":"minecraft:absent","required":true}]}"#.to_vec(),
            ],
        ),
        file(
            "tags/minecraft:villager_trade/extra",
            r##"{"values":[{"id":"minecraft:absent","required":false},"#minecraft:offers"]}"##,
        ),
    ];
    let trades = prepared(&files).trades(&files).unwrap();
    assert_eq!(
        trades.potion_tags["minecraft:pool"],
        ["minecraft:strength", "minecraft:luck"]
    );
    assert!(!trades.tags.contains_key("minecraft:offers"));
    assert!(!trades.tags.contains_key("minecraft:extra"));
}
