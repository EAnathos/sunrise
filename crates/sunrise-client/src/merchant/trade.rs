//! The `villager_trade` and `trade_set` codecs (`VillagerTrade.CODEC`, `TradeCost.CODEC`,
//! `TradeSet.CODEC` and what they nest), decoded once when a world loads. A file that fails
//! to decode refuses the load; offers are made from these typed values only.
use super::TradeContext;
use crate::{enchant::Enchantments, items::ItemStack};
use serde_json::{Map, Value};
use std::sync::Arc;
use sunrise_assets::item_model::DATA_COMPONENT_TYPES;
use sunrise_core::{identifier::Identifier, random::RandomSource};
use sunrise_world::loot::{ExplorationMap, number::int_value};

/// What a decode checks ids against: the loaded item and enchantment registries.
pub struct Known<'a> {
    pub item: &'a dyn Fn(&str) -> bool,
    pub enchantment: &'a dyn Fn(&str) -> bool,
}

fn object(value: &Value) -> Result<&Map<String, Value>, String> {
    value.as_object().ok_or_else(|| "expected a map".to_owned())
}

fn required<'a>(map: &'a Map<String, Value>, key: &str) -> Result<&'a Value, String> {
    map.get(key).ok_or_else(|| format!("{key}: missing field"))
}

fn at<T>(key: &str, result: Result<T, String>) -> Result<T, String> {
    result.map_err(|error| format!("{key}: {error}"))
}

fn flag(map: &Map<String, Value>, key: &str, default: bool) -> Result<bool, String> {
    match map.get(key) {
        None => Ok(default),
        Some(Value::Bool(flag)) => Ok(*flag),
        Some(_) => Err(format!("{key}: expected a boolean")),
    }
}

fn identifier(value: &Value) -> Result<String, String> {
    let text = value.as_str().ok_or("expected an identifier")?;
    Identifier::parse(text)
        .map(|id| id.to_string())
        .map_err(|error| error.to_string())
}

/// The `type` field of a dispatched codec (number providers, loot functions and conditions).
fn kind(map: &Map<String, Value>) -> Result<String, String> {
    at("type", identifier(required(map, "type")?))
}

/// A `Holder<ContextIntProvider>` defined inline: a number or one of the providers Sunrise
/// evaluates. The others, and references to the `context_int_provider` registry, refuse.
#[derive(Clone, Debug, PartialEq)]
pub enum IntProvider {
    Constant(i32),
    Uniform(Box<IntProvider>, Box<IntProvider>),
    Sum(Vec<IntProvider>),
    Binomial(Box<IntProvider>, FloatProvider),
}

impl IntProvider {
    fn decode(value: &Value) -> Result<Self, String> {
        match value {
            Value::Number(number) => Ok(Self::Constant(int_value(number) as i32)),
            Value::Object(map) => match kind(map)?.as_str() {
                "minecraft:constant" => match required(map, "value")? {
                    Value::Number(number) => Ok(Self::Constant(int_value(number) as i32)),
                    _ => Err("value: expected an int".into()),
                },
                "minecraft:uniform" => Ok(Self::Uniform(
                    Box::new(at("min", Self::decode(required(map, "min")?))?),
                    Box::new(at("max", Self::decode(required(map, "max")?))?),
                )),
                "minecraft:add" => {
                    let inputs = required(map, "inputs")?
                        .as_array()
                        .ok_or("inputs: expected a list")?;
                    inputs
                        .iter()
                        .enumerate()
                        .map(|(index, input)| at(&format!("inputs[{index}]"), Self::decode(input)))
                        .collect::<Result<_, _>>()
                        .map(Self::Sum)
                }
                "minecraft:binomial" => Ok(Self::Binomial(
                    Box::new(at("n", Self::decode(required(map, "n")?))?),
                    at("p", FloatProvider::decode(required(map, "p")?))?,
                )),
                other => Err(format!(
                    "number provider {other} is not supported in trades"
                )),
            },
            _ => Err("expected a number or a number provider".into()),
        }
    }

    /// `ContextIntProvider.getInt`, with the draws in the order the provider makes them.
    pub fn get<R: RandomSource>(&self, random: &mut R) -> i32 {
        match self {
            Self::Constant(value) => *value,
            Self::Uniform(min, max) => {
                let (min, max) = (min.get(random), max.get(random));
                if min >= max {
                    min
                } else {
                    min + random.next_int_bound(max - min + 1).unwrap_or(0)
                }
            }
            // Summed in a long and clamped.
            Self::Sum(inputs) => {
                let mut total = 0i64;
                for input in inputs {
                    total += i64::from(input.get(random));
                }
                total.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
            }
            Self::Binomial(n, p) => {
                let n = n.get(random);
                let p = p.get(random);
                (0..n).filter(|_| random.next_float() < p).count() as i32
            }
        }
    }
}

/// A `Holder<ContextFloatProvider>` defined inline.
#[derive(Clone, Debug, PartialEq)]
pub enum FloatProvider {
    Constant(f32),
    Uniform(Box<FloatProvider>, Box<FloatProvider>),
}

impl FloatProvider {
    fn decode(value: &Value) -> Result<Self, String> {
        match value {
            Value::Number(number) => Ok(Self::Constant(number.as_f64().unwrap_or(0.0) as f32)),
            Value::Object(map) => match kind(map)?.as_str() {
                "minecraft:constant" => match required(map, "value")? {
                    Value::Number(number) => {
                        Ok(Self::Constant(number.as_f64().unwrap_or(0.0) as f32))
                    }
                    _ => Err("value: expected a float".into()),
                },
                "minecraft:uniform" => Ok(Self::Uniform(
                    Box::new(at("min", Self::decode(required(map, "min")?))?),
                    Box::new(at("max", Self::decode(required(map, "max")?))?),
                )),
                other => Err(format!(
                    "number provider {other} is not supported in trades"
                )),
            },
            _ => Err("expected a number or a number provider".into()),
        }
    }

    pub fn get<R: RandomSource>(&self, random: &mut R) -> f32 {
        match self {
            Self::Constant(value) => *value,
            Self::Uniform(min, max) => {
                let min = min.get(random);
                let max = max.get(random);
                // Mth.randomBetween
                random.next_float() * (max - min) + min
            }
        }
    }
}

/// A `HolderSet` of enchantments or potions in a loot function or a trade.
#[derive(Clone, Debug, PartialEq)]
pub enum HolderSet {
    /// A tag, without the `#`.
    Tag(String),
    Ids(Vec<String>),
}

impl HolderSet {
    fn decode(value: &Value, known: &dyn Fn(&str) -> bool) -> Result<Self, String> {
        let entry = |value: &Value| -> Result<String, String> {
            let id = identifier(value)?;
            if known(&id) {
                Ok(id)
            } else {
                Err(format!("unknown entry {id}"))
            }
        };
        match value {
            Value::String(text) => match text.strip_prefix('#') {
                Some(tag) => Ok(Self::Tag(identifier(&Value::String(tag.to_owned()))?)),
                None => Ok(Self::Ids(vec![entry(value)?])),
            },
            Value::Array(list) => list
                .iter()
                .map(entry)
                .collect::<Result<_, _>>()
                .map(Self::Ids),
            _ => Err("expected an id, a list of ids or a #tag".into()),
        }
    }

    /// Whether `id` is in the set (`HolderSet.contains`), tags read from `enchantments`.
    pub(super) fn contains(&self, enchantments: &Enchantments, id: &str) -> bool {
        match self {
            Self::Tag(tag) => enchantments.in_tag(tag, id),
            Self::Ids(ids) => ids.iter().any(|entry| entry == id),
        }
    }

    /// An optional field; absent is every entry of the registry.
    fn optional(
        map: &Map<String, Value>,
        key: &str,
        known: &dyn Fn(&str) -> bool,
    ) -> Result<Option<Self>, String> {
        map.get(key)
            .map(|value| at(key, Self::decode(value, known)))
            .transpose()
    }
}

/// `TradeCost`: what a trade asks for.
#[derive(Clone, Debug, PartialEq)]
pub struct Cost {
    pub(super) item: String,
    pub(super) count: IntProvider,
    /// The `potion_contents` potion the paid stack must carry, the one component a cost tests.
    pub(super) potion: Option<String>,
}

impl Cost {
    fn decode(value: &Value, known: &Known<'_>) -> Result<Self, String> {
        let map = object(value)?;
        let item = at("id", identifier(required(map, "id")?))?;
        if !(known.item)(&item) {
            return Err(format!("id: unknown item {item}"));
        }
        let count = map
            .get("count")
            .map_or(Ok(IntProvider::Constant(1)), |count| {
                at("count", IntProvider::decode(count))
            })?;
        let potion = match map.get("components") {
            None => None,
            Some(components) => {
                let entries = at("components", component_map(components, false))?;
                // `PotionContents.CODEC`: a potion id, or a record that may name one.
                match entries
                    .iter()
                    .find(|(id, _)| id == "minecraft:potion_contents")
                    .map(|(_, contents)| *contents)
                {
                    Some(contents @ Value::String(_)) => {
                        Some(at("minecraft:potion_contents", identifier(contents))?)
                    }
                    Some(Value::Object(contents)) => contents
                        .get("potion")
                        .map(|potion| {
                            at(
                                "minecraft:potion_contents",
                                at("potion", identifier(potion)),
                            )
                        })
                        .transpose()?,
                    _ => None,
                }
            }
        };
        Ok(Self {
            item,
            count,
            potion,
        })
    }
}

/// A map of component types to values (`DataComponentExactPredicate.CODEC`), or with `patch`
/// a `DataComponentPatch` whose names may carry a `!` for a removal. Names are checked against
/// the component registry, the values by the component validators; the ids come back.
fn component_map(value: &Value, patch: bool) -> Result<Vec<(String, &Value)>, String> {
    let mut entries = Vec::new();
    for (key, payload) in object(value)? {
        let name = if patch {
            key.strip_prefix('!').unwrap_or(key)
        } else {
            key
        };
        let id = at(key, identifier(&Value::String(name.to_owned())))?;
        if !DATA_COMPONENT_TYPES.contains(&id.as_str()) {
            return Err(format!("{key}: unknown component {id}"));
        }
        entries.push((id, payload));
    }
    sunrise_world::item_defaults::validate_component_map(value)?;
    Ok(entries)
}

/// `MinMaxBounds.Ints`: a number, or a record of optional `min` and `max`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Bounds {
    min: Option<i32>,
    max: Option<i32>,
}

impl Bounds {
    fn decode(value: &Value) -> Result<Self, String> {
        match value {
            Value::Number(number) => {
                let exact = int_value(number) as i32;
                Ok(Self {
                    min: Some(exact),
                    max: Some(exact),
                })
            }
            Value::Object(map) => {
                let bound = |key: &str| -> Result<Option<i32>, String> {
                    map.get(key)
                        .map(|value| match value {
                            Value::Number(number) => Ok(int_value(number) as i32),
                            _ => Err(format!("{key}: expected an int")),
                        })
                        .transpose()
                };
                let (min, max) = (bound("min")?, bound("max")?);
                if let (Some(min), Some(max)) = (min, max)
                    && min > max
                {
                    return Err(format!(
                        "swapped bounds in range: {min} is higher than {max}"
                    ));
                }
                Ok(Self { min, max })
            }
            _ => Err("expected an int or a range".into()),
        }
    }

    fn is_any(&self) -> bool {
        self.min.is_none() && self.max.is_none()
    }

    fn matches(&self, value: i32) -> bool {
        self.min.is_none_or(|min| min <= value) && self.max.is_none_or(|max| max >= value)
    }
}

/// `EnchantmentPredicate`.
#[derive(Clone, Debug, PartialEq)]
struct EnchantmentPredicate {
    enchantments: Option<HolderSet>,
    levels: Bounds,
}

impl EnchantmentPredicate {
    /// `EnchantmentsPredicate.codec`: a list of them.
    fn decode_all(value: &Value, known: &Known<'_>) -> Result<Vec<Self>, String> {
        let list = value.as_array().ok_or("expected a list")?;
        list.iter()
            .enumerate()
            .map(|(index, entry)| {
                at(&format!("[{index}]"), {
                    let map = object(entry)?;
                    Ok(Self {
                        enchantments: HolderSet::optional(map, "enchantments", known.enchantment)?,
                        levels: map.get("levels").map_or(Ok(Bounds::default()), |value| {
                            at("levels", Bounds::decode(value))
                        })?,
                    })
                })
            })
            .collect()
    }

    /// `EnchantmentPredicate.containedIn` over the enchantments a stack carries.
    fn contained_in(&self, enchantments: &Enchantments, applied: &[(Arc<str>, u32)]) -> bool {
        match &self.enchantments {
            Some(set) => applied.iter().any(|(id, level)| {
                *level != 0 && set.contains(enchantments, id) && self.levels.matches(*level as i32)
            }),
            None if !self.levels.is_any() => applied
                .iter()
                .any(|(_, level)| self.levels.matches(*level as i32)),
            None => !applied.is_empty(),
        }
    }
}

/// The data component predicate types (`DataComponentPredicates`); any other name in
/// `predicates` is a data component type, tested for presence.
const PREDICATE_TYPES: [&str; 15] = [
    "minecraft:damage",
    "minecraft:enchantments",
    "minecraft:stored_enchantments",
    "minecraft:potion_contents",
    "minecraft:custom_data",
    "minecraft:container",
    "minecraft:bundle_contents",
    "minecraft:firework_explosion",
    "minecraft:fireworks",
    "minecraft:writable_book_content",
    "minecraft:written_book_content",
    "minecraft:attribute_modifiers",
    "minecraft:trim",
    "minecraft:jukebox_playable",
    "minecraft:villager/variant",
];

/// `ItemPredicate`, as far as a trade's `filtered` function tests it: items, count, the
/// enchantment predicates and the presence of a dyed colour or a map id. The other component
/// tests decode (their names are checked) but are not evaluated.
#[derive(Clone, Debug, PartialEq)]
pub struct ItemFilter {
    items: Option<HolderSet>,
    count: Bounds,
    enchantments: Option<Vec<EnchantmentPredicate>>,
    stored_enchantments: Option<Vec<EnchantmentPredicate>>,
    dyed_color: bool,
    map_id: bool,
}

impl ItemFilter {
    /// `ItemPredicate.CODEC`.
    fn decode(value: &Value, known: &Known<'_>) -> Result<Self, String> {
        let map = object(value)?;
        let mut filter = Self {
            items: HolderSet::optional(map, "items", known.item)?,
            count: map.get("count").map_or(Ok(Bounds::default()), |value| {
                at("count", Bounds::decode(value))
            })?,
            enchantments: None,
            stored_enchantments: None,
            dyed_color: false,
            map_id: false,
        };
        if let Some(components) = map.get("components") {
            at("components", component_map(components, false))?;
        }
        if let Some(predicates) = map.get("predicates") {
            for (key, payload) in at("predicates", object(predicates))? {
                let id = at("predicates", identifier(&Value::String(key.clone())))?;
                let entry = |result: Result<Vec<EnchantmentPredicate>, String>| {
                    at("predicates", at(key, result))
                };
                match id.as_str() {
                    "minecraft:enchantments" => {
                        filter.enchantments =
                            Some(entry(EnchantmentPredicate::decode_all(payload, known))?);
                    }
                    "minecraft:stored_enchantments" => {
                        filter.stored_enchantments =
                            Some(entry(EnchantmentPredicate::decode_all(payload, known))?);
                    }
                    other if PREDICATE_TYPES.contains(&other) => {}
                    other if DATA_COMPONENT_TYPES.contains(&other) => {
                        // `AnyValue`: a unit codec, so a map.
                        at("predicates", at(key, object(payload)))?;
                        filter.dyed_color |= other == "minecraft:dyed_color";
                        filter.map_id |= other == "minecraft:map_id";
                    }
                    other => {
                        return Err(format!("predicates: unknown predicate type {other}"));
                    }
                }
            }
        }
        Ok(filter)
    }

    /// `ItemPredicate.test`.
    pub(super) fn test(&self, ctx: &TradeContext<'_>, stack: &ItemStack) -> bool {
        self.items.as_ref().is_none_or(|set| match set {
            HolderSet::Tag(tag) => ctx.items.item_in_tag(tag, &stack.item),
            HolderSet::Ids(ids) => ids.iter().any(|id| id.as_str() == &*stack.item),
        }) && self.count.matches(stack.count as i32)
            && self.enchantments.as_ref().is_none_or(|list| {
                list.iter()
                    .all(|p| p.contained_in(ctx.enchantments, stack.enchantments()))
            })
            && self.stored_enchantments.as_ref().is_none_or(|list| {
                list.iter()
                    .all(|p| p.contained_in(ctx.enchantments, stack.stored_enchantments()))
            })
            && (!self.dyed_color || stack.data().is_some_and(|d| d.dyed_color.is_some()))
            && (!self.map_id || stack.data().is_some_and(|d| d.map_id.is_some()))
    }
}

/// `ItemStackTemplate.CODEC` for a trade's `gives`: an item id, or an id with a count of 1 to 99.
fn gives(value: &Value, known: &Known<'_>) -> Result<ItemStack, String> {
    let (id, count) = match value {
        Value::String(_) => (identifier(value)?, 1),
        Value::Object(map) => {
            let count = match map.get("count") {
                None => 1,
                Some(Value::Number(number)) => int_value(number),
                Some(_) => return Err("count: expected an int".into()),
            };
            if !(1..=99).contains(&count) {
                return Err(format!("count: {count} is not in the range 1 to 99"));
            }
            if let Some(components) = map.get("components") {
                at("components", component_map(components, true))?;
            }
            (at("id", identifier(required(map, "id")?))?, count as u32)
        }
        _ => return Err("expected an item id or a map".into()),
    };
    if !(known.item)(&id) {
        return Err(format!("unknown item {id}"));
    }
    Ok(ItemStack::new(&id, count))
}

/// `merchant_predicate`: the villager types an `entity_properties` condition on the merchant
/// admits, or None when it admits any.
fn merchant_variants(value: &Value) -> Result<Option<Vec<String>>, String> {
    let map = object(value)?;
    let kind = kind(map)?;
    if kind != "minecraft:entity_properties" {
        return Err(format!("condition {kind} is not supported in trades"));
    }
    if required(map, "entity")?.as_str() != Some("this") {
        return Err("entity: a trade condition reads only this".into());
    }
    let Some(predicate) = map.get("predicate") else {
        return Ok(None);
    };
    let predicate = at("predicate", object(predicate))?;
    let Some((name, predicates)) = predicate.iter().next() else {
        return Ok(None);
    };
    if predicate.len() != 1 || name != "minecraft:predicates" {
        return Err(format!("predicate: {name} is not supported in trades"));
    }
    let predicates = at(name, object(predicates))?;
    let Some((name, variants)) = predicates.iter().next() else {
        return Ok(None);
    };
    if predicates.len() != 1 || name != "minecraft:villager/variant" {
        return Err(format!("predicates: {name} is not supported in trades"));
    }
    match variants {
        Value::String(_) => Ok(Some(vec![at(name, identifier(variants))?])),
        Value::Array(list) => list
            .iter()
            .map(identifier)
            .collect::<Result<_, _>>()
            .map(Some)
            .map_err(|error| format!("{name}: {error}")),
        _ => Err(format!("{name}: expected an id or a list of ids")),
    }
}

/// One `SetStewEffectFunction.EffectEntry`.
fn stew_effect(value: &Value) -> Result<(String, IntProvider), String> {
    let entry = object(value)?;
    Ok((
        at("type", identifier(required(entry, "type")?))?,
        at(
            "duration",
            IntProvider::decode(required(entry, "duration")?),
        )?,
    ))
}

/// A loot function a trade applies to what it gives (`given_item_modifier`).
#[derive(Clone, Debug, PartialEq)]
pub enum Modifier {
    SetEnchantments {
        enchantments: Vec<(String, IntProvider)>,
        add: bool,
    },
    EnchantWithLevels {
        levels: IntProvider,
        options: Option<HolderSet>,
        additional_cost: bool,
    },
    EnchantRandomly {
        options: Option<HolderSet>,
        only_compatible: bool,
        additional_cost: bool,
    },
    /// `FilteredFunction`: `item_filter` picks which list of functions runs.
    Filtered {
        filter: ItemFilter,
        on_pass: Vec<Modifier>,
        on_fail: Vec<Modifier>,
    },
    SetPotion(String),
    Discard,
    SetRandomDyes(IntProvider),
    SetRandomPotion(HolderSet),
    SetStewEffect(Vec<(String, IntProvider)>),
    ExplorationMap(ExplorationMap),
}

impl Modifier {
    /// `LootItemFunctions.CODEC`: one function, or a list applied in order.
    fn decode_all(value: &Value, known: &Known<'_>) -> Result<Vec<Self>, String> {
        match value {
            Value::Array(list) => list
                .iter()
                .enumerate()
                .map(|(index, entry)| at(&format!("[{index}]"), Self::decode(entry, known)))
                .collect(),
            _ => Self::decode(value, known).map(|modifier| vec![modifier]),
        }
    }

    fn decode(value: &Value, known: &Known<'_>) -> Result<Self, String> {
        let map = object(value)?;
        let kind = kind(map)?;
        if map
            .get("conditions")
            .is_some_and(|conditions| conditions.as_array().is_none_or(|list| !list.is_empty()))
        {
            return Err(format!("{kind}: conditions are not supported in trades"));
        }
        let decoded = match kind.as_str() {
            "minecraft:set_enchantments" => {
                let mut enchantments = Vec::new();
                if let Some(entries) = map.get("enchantments") {
                    for (name, provider) in at("enchantments", object(entries))? {
                        let id = at("enchantments", identifier(&Value::String(name.clone())))?;
                        if !(known.enchantment)(&id) {
                            return Err(format!("enchantments: unknown enchantment {id}"));
                        }
                        let provider =
                            at(&format!("enchantments.{id}"), IntProvider::decode(provider))?;
                        enchantments.push((id, provider));
                    }
                }
                Self::SetEnchantments {
                    enchantments,
                    add: flag(map, "add", false)?,
                }
            }
            "minecraft:enchant_with_levels" => Self::EnchantWithLevels {
                levels: at("levels", IntProvider::decode(required(map, "levels")?))?,
                options: HolderSet::optional(map, "options", known.enchantment)?,
                additional_cost: flag(map, "include_additional_cost_component", false)?,
            },
            "minecraft:enchant_randomly" => Self::EnchantRandomly {
                options: HolderSet::optional(map, "options", known.enchantment)?,
                only_compatible: flag(map, "only_compatible", true)?,
                additional_cost: flag(map, "include_additional_cost_component", false)?,
            },
            "minecraft:filtered" => {
                let branch = |key: &str| {
                    map.get(key).map_or(Ok(Vec::new()), |value| {
                        at(key, Self::decode_all(value, known))
                    })
                };
                Self::Filtered {
                    filter: at(
                        "item_filter",
                        ItemFilter::decode(required(map, "item_filter")?, known),
                    )?,
                    on_pass: branch("on_pass")?,
                    on_fail: branch("on_fail")?,
                }
            }
            "minecraft:set_potion" => Self::SetPotion(at("id", identifier(required(map, "id")?))?),
            "minecraft:discard" => Self::Discard,
            "minecraft:set_random_dyes" => Self::SetRandomDyes(at(
                "number_of_dyes",
                IntProvider::decode(required(map, "number_of_dyes")?),
            )?),
            "minecraft:set_random_potion" => {
                let options = at(
                    "options",
                    HolderSet::decode(required(map, "options")?, &|_| true),
                )?;
                Self::SetRandomPotion(options)
            }
            "minecraft:set_stew_effect" => {
                let mut effects = Vec::new();
                if let Some(list) = map.get("effects") {
                    let list = at(
                        "effects",
                        list.as_array().ok_or("expected a list".to_owned()),
                    )?;
                    for (index, entry) in list.iter().enumerate() {
                        effects.push(at(&format!("effects[{index}]"), stew_effect(entry))?);
                    }
                }
                Self::SetStewEffect(effects)
            }
            "minecraft:exploration_map" => {
                required(map, "destination")?;
                Self::ExplorationMap(ExplorationMap::from_json(value))
            }
            other => return Err(format!("loot function {other} is not supported in trades")),
        };
        Ok(decoded)
    }
}

/// `VillagerTrade`, decoded.
#[derive(Clone, Debug, PartialEq)]
pub struct Trade {
    pub(super) wants: Cost,
    pub(super) additional_wants: Option<Cost>,
    pub(super) gives: ItemStack,
    pub(super) max_uses: IntProvider,
    pub(super) xp: IntProvider,
    pub(super) reputation_discount: FloatProvider,
    /// The villager types the merchant must be, when `merchant_predicate` names some.
    pub(super) merchant_variants: Option<Vec<String>>,
    pub(super) given_item_modifier: Vec<Modifier>,
    pub(super) double_trade_price_enchantments: Option<HolderSet>,
}

impl Trade {
    /// `VillagerTrade.CODEC`.
    pub fn decode(value: &Value, known: &Known<'_>) -> Result<Self, String> {
        let map = object(value)?;
        let optional = |key: &str, default: i32| -> Result<IntProvider, String> {
            map.get(key)
                .map_or(Ok(IntProvider::Constant(default)), |value| {
                    at(key, IntProvider::decode(value))
                })
        };
        Ok(Self {
            wants: at("wants", Cost::decode(required(map, "wants")?, known))?,
            additional_wants: map
                .get("additional_wants")
                .map(|value| at("additional_wants", Cost::decode(value, known)))
                .transpose()?,
            gives: at("gives", gives(required(map, "gives")?, known))?,
            max_uses: optional("max_uses", 4)?,
            xp: optional("xp", 1)?,
            reputation_discount: map
                .get("reputation_discount")
                .map_or(Ok(FloatProvider::Constant(0.0)), |value| {
                    at("reputation_discount", FloatProvider::decode(value))
                })?,
            merchant_variants: match map.get("merchant_predicate") {
                None => None,
                Some(value) => at("merchant_predicate", merchant_variants(value))?,
            },
            given_item_modifier: map
                .get("given_item_modifier")
                .map_or(Ok(Vec::new()), |value| {
                    at("given_item_modifier", Modifier::decode_all(value, known))
                })?,
            double_trade_price_enchantments: map
                .get("double_trade_price_enchantments")
                .map(|value| {
                    at(
                        "double_trade_price_enchantments",
                        HolderSet::decode(value, known.enchantment),
                    )
                })
                .transpose()?,
        })
    }
}

/// `TradeSet`, decoded.
#[derive(Clone, Debug, PartialEq)]
pub struct TradeSet {
    /// A `HolderSet<VillagerTrade>`.
    pub(super) trades: HolderSet,
    pub(super) amount: IntProvider,
    pub(super) allow_duplicates: bool,
    pub(super) random_sequence: Option<String>,
}

impl TradeSet {
    /// `TradeSet.CODEC`; `known_trade` says whether a `villager_trade` of this id is loaded.
    pub fn decode(value: &Value, known_trade: &dyn Fn(&str) -> bool) -> Result<Self, String> {
        let map = object(value)?;
        Ok(Self {
            trades: at(
                "trades",
                HolderSet::decode(required(map, "trades")?, known_trade),
            )?,
            amount: at("amount", IntProvider::decode(required(map, "amount")?))?,
            allow_duplicates: flag(map, "allow_duplicates", false)?,
            random_sequence: map
                .get("random_sequence")
                .map(|value| at("random_sequence", identifier(value)))
                .transpose()?,
        })
    }
}
