//! The `villager_trade` and `trade_set` registry entries, checked once at load
//! (`VillagerTrade.CODEC`, `TradeCost.CODEC`, `TradeSet.CODEC`) and evaluated
//! through the loot evaluators: `Providers` for the context number providers,
//! `LootData` for `merchant_predicate` and `given_item_modifier`.
use super::{MapMaker, MerchantOffer, offer::ItemCost};
use crate::providers::{Evaluation, Providers};
use crate::{
    crafting::Template,
    items::{ItemStack, Items},
};
use serde_json::Value;
use std::{collections::HashMap, sync::Arc};
use sunrise_core::{identifier::Identifier, nbt::Tag, random::RandomSource};
use sunrise_world::loot::{LootData, LootEntity, LootPlace, types::Types};

const INT: &str = "minecraft:context_int_provider";
const FLOAT: &str = "minecraft:context_float_provider";

/// What the data load checks entries against.
pub struct Registries<'a> {
    pub items: &'a Items,
    pub providers: &'a Providers,
    pub types: Types,
    pub predicates: &'a HashMap<String, Value>,
    pub modifiers: &'a HashMap<String, Value>,
}

/// `TradeCost`: an item, a count provider and the components the payment must carry.
#[derive(Clone, Debug)]
pub struct TradeCost {
    /// The item with the required components, at count 1.
    prototype: ItemStack,
    /// `Item.getDefaultMaxStackSize`.
    max_stack: i32,
    /// The `count` field; absent is the constant 1.
    count: Option<Value>,
}

/// `VillagerTrade`.
#[derive(Clone, Debug)]
pub struct VillagerTrade {
    wants: TradeCost,
    additional_wants: Option<TradeCost>,
    gives: ItemStack,
    max_uses: Option<Value>,
    xp: Option<Value>,
    reputation_discount: Option<Value>,
    merchant_predicate: Option<Value>,
    given_item_modifier: Option<Value>,
    /// The enchantments (resolved from the holder set) that double the price.
    double_trade_price: Vec<String>,
}

/// `TradeSet`.
#[derive(Clone, Debug)]
pub struct TradeSet {
    /// The `villager_trade` ids of the holder set, in its order.
    trades: Vec<String>,
    amount: Value,
    allow_duplicates: bool,
    /// `random_sequence`.
    pub random_sequence: Option<String>,
}

/// What a villager trade's loot context provides.
pub struct TradeContext<'a> {
    pub items: &'a Items,
    pub providers: &'a Providers,
    pub loot: &'a LootData,
    /// The merchant as `this_entity`.
    merchant: LootEntity,
    /// The merchant's position (the loot context's origin).
    pub origin: [f64; 3],
    /// Finds structures for exploration maps; None finds nothing.
    pub maps: Option<&'a dyn MapMaker>,
}

impl<'a> TradeContext<'a> {
    /// `variant` is a villager's type (`minecraft:plains`); None is a wandering trader.
    pub fn new(
        items: &'a Items,
        providers: &'a Providers,
        loot: &'a LootData,
        variant: Option<&str>,
        origin: [f64; 3],
        maps: Option<&'a dyn MapMaker>,
    ) -> Self {
        let mut merchant = LootEntity::new(if variant.is_some() {
            "minecraft:villager"
        } else {
            "minecraft:wandering_trader"
        });
        merchant.villager_variant = variant.map(str::to_owned);
        Self {
            items,
            providers,
            loot,
            merchant,
            origin,
            maps,
        }
    }
    fn place(&self) -> LootPlace {
        LootPlace {
            origin: Some(self.origin),
            ..LootPlace::default()
        }
    }
    /// `ContextIntProvider.getInt`; None when the arithmetic is invalid.
    fn int<R: RandomSource + Clone>(&self, value: &Value, random: &mut R) -> Option<i32> {
        // A condition inside a provider draws from its own copy of the sequence.
        let mut leaf = random.clone();
        Evaluation::new(self.providers, random)
            .int(value, &mut |condition: &Value| {
                self.loot
                    .condition_holds(condition, Some(&self.merchant), self.place(), &mut leaf)
            })
            .ok()
    }
    /// `ContextFloatProvider.getFloat`; None when the arithmetic is invalid.
    fn float<R: RandomSource + Clone>(&self, value: &Value, random: &mut R) -> Option<f32> {
        let mut leaf = random.clone();
        Evaluation::new(self.providers, random)
            .float(value, &mut |condition: &Value| {
                self.loot
                    .condition_holds(condition, Some(&self.merchant), self.place(), &mut leaf)
            })
            .ok()
    }
}

fn field<'v>(entry: &'v Value, name: &str) -> Option<&'v Value> {
    entry.get(name).filter(|value| !value.is_null())
}

/// `Item.CODEC`: the item's id and `Item.getDefaultMaxStackSize`.
fn item(items: &Items, id: &str) -> Result<(String, i32), String> {
    let id = Identifier::parse(id)
        .map_err(|error| format!("{id:?}: {error}"))?
        .to_string();
    let max_stack = items
        .get(&id)
        .ok_or(format!("unknown item {id}"))?
        .max_stack as i32;
    Ok((id, max_stack))
}

impl TradeCost {
    fn parse(registries: &Registries<'_>, entry: &Value) -> Result<Self, String> {
        let (id, max_stack) = field(entry, "id")
            .and_then(Value::as_str)
            .ok_or("missing id".to_owned())
            .and_then(|id| item(registries.items, id))?;
        if let Some(count) = field(entry, "count") {
            registries
                .providers
                .validate_holder(INT, count)
                .map_err(|error| format!("count: {error}"))?;
        }
        let components = field(entry, "components")
            .cloned()
            .unwrap_or_else(|| Value::Object(Default::default()));
        sunrise_world::item_defaults::validate_component_map(&components)
            .map_err(|error| format!("components: {error}"))?;
        let prototype = Template::parse(&serde_json::json!({"id": id, "components": components}))
            .ok_or("components: refused")?
            .create();
        Ok(Self {
            max_stack,
            prototype,
            count: field(entry, "count").cloned(),
        })
    }

    /// `TradeCost.toItemCost`: the count provider, plus `additional`, clamped to a stack.
    fn item_cost<R: RandomSource + Clone>(
        &self,
        ctx: &TradeContext<'_>,
        additional: i32,
        random: &mut R,
    ) -> Option<ItemCost> {
        let count = match &self.count {
            Some(count) => ctx.int(count, random)?,
            None => 1,
        };
        let count = count.wrapping_add(additional).clamp(0, self.max_stack);
        Some(ItemCost {
            stack: ItemStack {
                count: count as u32,
                ..self.prototype.clone()
            },
        })
    }
}

impl VillagerTrade {
    /// Decode one `villager_trade` file; the reason names the first refused field.
    pub fn parse(registries: &Registries<'_>, entry: &Value) -> Result<Self, String> {
        let wants = TradeCost::parse(registries, field(entry, "wants").ok_or("missing wants")?)
            .map_err(|error| format!("wants: {error}"))?;
        let additional_wants = field(entry, "additional_wants")
            .map(|cost| TradeCost::parse(registries, cost))
            .transpose()
            .map_err(|error| format!("additional_wants: {error}"))?;
        let gives = field(entry, "gives").ok_or("missing gives")?;
        let template = Template::parse(gives).ok_or("gives: not an item stack template")?;
        item(
            registries.items,
            template.item.as_deref().unwrap_or_default(),
        )
        .map_err(|error| format!("gives: {error}"))?;
        let provider = |name: &str, registry: &str| -> Result<Option<Value>, String> {
            field(entry, name)
                .map(|value| {
                    registries
                        .providers
                        .validate_holder(registry, value)
                        .map(|()| value.clone())
                        .map_err(|error| format!("{name}: {error}"))
                })
                .transpose()
        };
        let max_uses = provider("max_uses", INT)?;
        let xp = provider("xp", INT)?;
        let reputation_discount = provider("reputation_discount", FLOAT)?;
        let merchant_predicate = field(entry, "merchant_predicate");
        if let Some(condition) = merchant_predicate {
            sunrise_world::loot::validate_loot_condition(condition)
                .map_err(|error| format!("merchant_predicate: {error}"))?;
            registries
                .types
                .validate_field(
                    condition,
                    false,
                    registries.predicates,
                    registries.modifiers,
                    "minecraft:villager_trade",
                    "merchant_predicate",
                )
                .map_err(|error| error.to_string())?;
        }
        let given_item_modifier = field(entry, "given_item_modifier");
        if let Some(modifier) = given_item_modifier {
            sunrise_world::loot::validate_item_modifier(modifier)
                .map_err(|error| format!("given_item_modifier: {error}"))?;
            registries
                .types
                .validate_field(
                    modifier,
                    true,
                    registries.predicates,
                    registries.modifiers,
                    "minecraft:villager_trade",
                    "given_item_modifier",
                )
                .map_err(|error| error.to_string())?;
        }
        let double_trade_price = match field(entry, "double_trade_price_enchantments") {
            Some(set) => enchantment_set(registries.items, set)
                .map_err(|error| format!("double_trade_price_enchantments: {error}"))?,
            None => Vec::new(),
        };
        Ok(Self {
            wants,
            additional_wants,
            gives: template.create(),
            max_uses,
            xp,
            reputation_discount,
            merchant_predicate: merchant_predicate.cloned(),
            given_item_modifier: given_item_modifier.cloned(),
            double_trade_price,
        })
    }

    /// `VillagerTrade.getOffer`, in vanilla's order of random draws.
    pub fn offer<R: RandomSource + Clone>(
        &self,
        ctx: &TradeContext<'_>,
        random: &mut R,
    ) -> Option<MerchantOffer> {
        if let Some(condition) = &self.merchant_predicate
            && !ctx
                .loot
                .condition_holds(condition, Some(&ctx.merchant), ctx.place(), random)
        {
            return None;
        }
        let mut result = self.gives.to_loot();
        if let Some(modifier) = &self.given_item_modifier {
            result = ctx.loot.apply_trade_item_modifier(
                modifier,
                result,
                &ctx.merchant,
                ctx.place(),
                random,
            );
            if result.is_empty() {
                return None;
            }
        }
        // `ItemStack.remove(ADDITIONAL_TRADE_COST)`.
        const ADDITIONAL: &str = "minecraft:additional_trade_cost";
        let mut additional = match result
            .components
            .iter()
            .rev()
            .find(|(id, _)| id == ADDITIONAL)
        {
            Some((_, Some(Tag::Int(cost)))) => *cost,
            _ => 0,
        };
        result.components.retain(|(id, _)| id != ADDITIONAL);
        let mut item = ItemStack::from_loot(&result);
        if item
            .stored_enchantments()
            .iter()
            .any(|(id, _)| self.double_trade_price.iter().any(|double| double == &**id))
        {
            additional = additional.wrapping_mul(2);
        }
        if let (Some(map), Some(maps)) = (&result.exploration, ctx.maps) {
            item = maps.exploration_map(item, map, ctx.origin);
        }
        let cost_a = self.wants.item_cost(ctx, additional, random)?;
        if cost_a.stack.count < 1 {
            return None;
        }
        let cost_b = match &self.additional_wants {
            Some(wants) => {
                let cost = wants.item_cost(ctx, 0, random)?;
                if cost.stack.count < 1 {
                    return None;
                }
                Some(cost)
            }
            None => None,
        };
        let max_uses = match &self.max_uses {
            Some(provider) => ctx.int(provider, random)?,
            None => 4,
        };
        let xp = match &self.xp {
            Some(provider) => ctx.int(provider, random)?,
            None => 1,
        };
        let discount = match &self.reputation_discount {
            Some(provider) => ctx.float(provider, random)?,
            None => 0.0,
        };
        Some(MerchantOffer {
            base_cost_a: cost_a,
            cost_b,
            result: item,
            uses: 0,
            max_uses: max_uses.max(1),
            reward_exp: true,
            special_price_diff: 0,
            demand: 0,
            price_multiplier: discount.max(0.0),
            xp: xp.max(0),
        })
    }
}

/// `RegistryCodecs.holderSet(Registries.ENCHANTMENT)`: a tag, one id or a list of ids.
fn enchantment_set(items: &Items, set: &Value) -> Result<Vec<String>, String> {
    let one = |id: &str| -> Result<String, String> {
        let id = Identifier::parse(id).map_err(|error| format!("{id:?}: {error}"))?;
        let id = id.to_string();
        items
            .enchantments
            .get(&id)
            .map(|_| id.clone())
            .ok_or(format!("unknown enchantment {id}"))
    };
    match set {
        Value::String(name) => match name.strip_prefix('#') {
            Some(tag) => Ok(items
                .enchantments
                .tag(tag)
                .iter()
                .map(|id| id.to_string())
                .collect()),
            None => Ok(vec![one(name)?]),
        },
        Value::Array(ids) => ids
            .iter()
            .map(|id| one(id.as_str().ok_or("expected an enchantment id")?))
            .collect(),
        _ => Err("expected a tag, an id or a list of ids".into()),
    }
}

impl TradeSet {
    /// Decode one `trade_set` file. `trades` holds the loaded `villager_trade` ids and `tags`
    /// their tags.
    pub fn parse(
        registries: &Registries<'_>,
        trades: &impl Fn(&str) -> bool,
        tags: &HashMap<String, Vec<String>>,
        entry: &Value,
    ) -> Result<Self, String> {
        let one = |id: &str| -> Result<String, String> {
            let id = Identifier::parse(id)
                .map_err(|error| format!("{id:?}: {error}"))?
                .to_string();
            if trades(&id) {
                Ok(id)
            } else {
                Err(format!("unknown villager_trade {id}"))
            }
        };
        let list = match field(entry, "trades").ok_or("missing trades")? {
            Value::String(name) => match name.strip_prefix('#') {
                Some(tag) => tags.get(tag).cloned().unwrap_or_default(),
                None => vec![one(name).map_err(|error| format!("trades: {error}"))?],
            },
            Value::Array(ids) => ids
                .iter()
                .map(|id| one(id.as_str().ok_or("expected a villager_trade id")?))
                .collect::<Result<_, _>>()
                .map_err(|error| format!("trades: {error}"))?,
            _ => return Err("trades: expected a tag, an id or a list of ids".into()),
        };
        let amount = field(entry, "amount").ok_or("missing amount")?;
        registries
            .providers
            .validate_holder(INT, amount)
            .map_err(|error| format!("amount: {error}"))?;
        let allow_duplicates = match field(entry, "allow_duplicates") {
            None => false,
            Some(value) => value
                .as_bool()
                .ok_or("allow_duplicates: expected a boolean")?,
        };
        let random_sequence = match field(entry, "random_sequence") {
            None => None,
            Some(value) => {
                let text = value
                    .as_str()
                    .ok_or("random_sequence: expected an identifier")?;
                Some(
                    Identifier::parse(text)
                        .map_err(|error| format!("random_sequence: {text:?}: {error}"))?
                        .to_string(),
                )
            }
        };
        Ok(Self {
            trades: list,
            amount: amount.clone(),
            allow_duplicates,
            random_sequence,
        })
    }

    /// `AbstractVillager.addOffersFromTradeSet`, with the set's own random.
    pub fn offers<R: RandomSource + Clone>(
        &self,
        trades: &std::collections::BTreeMap<String, VillagerTrade>,
        ctx: &TradeContext<'_>,
        random: &mut R,
    ) -> Vec<MerchantOffer> {
        let Some(amount) = ctx.int(&self.amount, random) else {
            return Vec::new();
        };
        let mut potential: Vec<&str> = self.trades.iter().map(String::as_str).collect();
        let mut found = Vec::new();
        while (found.len() as i32) < amount && !potential.is_empty() {
            let roll = random.next_int_bound(potential.len() as i32).unwrap_or(0) as usize;
            let offer = trades
                .get(potential[roll])
                .and_then(|trade| trade.offer(ctx, random));
            if self.allow_duplicates {
                if offer.is_none() {
                    potential.remove(roll);
                }
            } else {
                potential.remove(roll);
            }
            found.extend(offer);
        }
        found
    }
}
