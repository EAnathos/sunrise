//! Villager trading: the data-driven `trade_set` / `villager_trade` registries,
//! offer generation (`AbstractVillager.addOffersFromTradeSet` with each
//! set's `RandomSequence`), `MerchantOffer` pricing, demand and stock, and the
//! `VillagerData` level thresholds. The villager entity itself is not part of
//! this module; anything that can trade calls [`Merchant`].
use crate::{
    enchant::Enchantments,
    items::{ItemStack, Items},
};
use sunrise_core::random::{RandomSource, XoroshiroRandom, mix_stafford13, seed_from_hash};
use sunrise_world::loot::PackOverlay;
mod offer;
mod trade;
pub use offer::{ItemCost, MerchantOffer};
use serde_json::Value;
use std::{
    collections::{BTreeMap, HashMap},
    path::Path,
    sync::Arc,
};
use trade::{Cost, HolderSet, Modifier};
pub use trade::{Known, Trade, TradeSet};

/// `VillagerData.NEXT_LEVEL_XP_THRESHOLDS`.
pub const LEVEL_XP: [i32; 5] = [0, 10, 70, 150, 250];
pub fn can_level_up(level: i32) -> bool {
    (1..5).contains(&level)
}
pub fn min_xp(level: i32) -> i32 {
    if can_level_up(level) {
        LEVEL_XP[level as usize - 1]
    } else {
        0
    }
}
pub fn max_xp(level: i32) -> i32 {
    if can_level_up(level) {
        LEVEL_XP[level as usize]
    } else {
        0
    }
}
/// A villager's or wandering trader's trading state (`AbstractVillager.offers`
/// and `Villager.villagerXp`); `None` on the mob until its offers are first asked for.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Trader {
    pub xp: i32,
    pub offers: Vec<MerchantOffer>,
    /// `lastRestockGameTime`, `numberOfRestocksToday` and `lastRestockCheckDay`.
    pub last_restock: i64,
    pub restocks_today: i32,
    pub check_day: i64,
    /// The offers are not made yet (vanilla's `offers` is null): they are
    /// generated when first asked for, keeping the experience.
    pub unset: bool,
}
/// What a restock step does to the offers (`Villager.restock`, and the
/// `catchUpDemand` of `shouldRestock` with the restocks it missed).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RestockStep {
    CatchUp(i32),
    Restock,
}
impl RestockStep {
    pub fn apply(self, offers: &mut [MerchantOffer]) {
        match self {
            Self::CatchUp(missed) => {
                if missed > 0 {
                    offers.iter_mut().for_each(MerchantOffer::reset_uses);
                }
                for _ in 0..missed {
                    offers.iter_mut().for_each(MerchantOffer::update_demand);
                }
            }
            Self::Restock => {
                offers.iter_mut().for_each(MerchantOffer::update_demand);
                offers.iter_mut().for_each(MerchantOffer::reset_uses);
            }
        }
    }
}
impl Trader {
    /// `Villager.shouldRestock`.
    pub fn should_restock(&mut self, game_time: i64, day: i64) -> bool {
        let _ = self.catch_up(game_time, day);
        self.restock_due(game_time)
    }
    /// The new-day half of `Villager.shouldRestock` (`resetNumberOfRestocks` /
    /// `catchUpDemand`). Returns the step applied to the offers on a new day.
    pub fn catch_up(&mut self, game_time: i64, day: i64) -> Option<RestockStep> {
        let mut new_day = game_time > self.last_restock + 12000;
        new_day |= self.check_day > 0 && day > self.check_day;
        self.check_day = day;
        if !new_day {
            return None;
        }
        self.last_restock = game_time;
        let step = RestockStep::CatchUp(2_i32.wrapping_sub(self.restocks_today));
        step.apply(&mut self.offers);
        self.restocks_today = 0;
        Some(step)
    }
    /// `allowedToRestock && needsToRestock`.
    pub fn restock_due(&self, game_time: i64) -> bool {
        let allowed = self.restocks_today == 0
            || self.restocks_today < 2 && game_time > self.last_restock + 2400;
        allowed && self.offers.iter().any(|o| o.uses > 0)
    }
    /// `Villager.restock`.
    pub fn restock(&mut self, game_time: i64) {
        RestockStep::Restock.apply(&mut self.offers);
        self.last_restock = game_time;
        self.restocks_today += 1;
    }
}

/// `Villager.updateSpecialPrices`: the reputation and Hero of the Village
/// discounts of a player, from scratch.
pub fn update_special_prices(offers: &mut [MerchantOffer], reputation: i32, hero: Option<i32>) {
    // 0.3F + 0.0625F * amplifier, widened from float.
    let hero_modifier = hero.map_or(0.0, |a| f64::from(0.3f32 + 0.0625f32 * a as f32));
    for offer in offers {
        offer.special_price_diff = 0;
        if reputation != 0 {
            let change = (reputation as f32 * offer.price_multiplier).floor() as i32;
            offer.add_special_price_diff(change.wrapping_neg());
        }
        if hero_modifier > 0.0 {
            let reduction =
                (hero_modifier * f64::from(offer.base_cost_a.stack.count)).floor() as i32;
            offer.add_special_price_diff(-reduction.max(1));
        }
    }
}
/// `MerchantOffers.getRecipeFor`: a hint past the first offer names the only
/// offer that may match; otherwise the first offer that fits.
pub fn recipe_for(
    offers: &[MerchantOffer],
    items: &Items,
    a: Option<&ItemStack>,
    b: Option<&ItemStack>,
    hint: Option<usize>,
) -> Option<usize> {
    if let Some(h) = hint
        && h > 0
        && h < offers.len()
    {
        return offers[h].satisfied_by(items, a, b).then_some(h);
    }
    offers.iter().position(|o| o.satisfied_by(items, a, b))
}
/// `MerchantContainer.updateSellItem`: (active offer, result).
pub fn sell_item(
    offers: &[MerchantOffer],
    items: &Items,
    a: Option<&ItemStack>,
    b: Option<&ItemStack>,
    hint: Option<usize>,
) -> (Option<usize>, Option<ItemStack>) {
    let (a, b) = if a.is_none() { (b, None) } else { (a, b) };
    if a.is_none() {
        return (None, None);
    }
    let mut found = recipe_for(offers, items, a, b, hint);
    let mut active = found;
    if found.is_none_or(|i| offers[i].out_of_stock()) {
        active = found;
        found = recipe_for(offers, items, b, a, hint);
    }
    match found {
        Some(i) if !offers[i].out_of_stock() => (Some(i), Some(offers[i].result.clone())),
        _ => (active, None),
    }
}

/// `RandomSequence(worldSeed ^ salt, id)` with the default salt 0.
pub fn sequence_random(world_seed: i64, id: &str) -> XoroshiroRandom {
    const SILVER: u64 = 0x6a09_e667_f3bc_c909;
    const GOLDEN: u64 = 0x9e37_79b9_7f4a_7c15;
    let lo = world_seed as u64 ^ SILVER;
    let hi = lo.wrapping_add(GOLDEN);
    let key = seed_from_hash(id);
    XoroshiroRandom::from_state(mix_stafford13(lo ^ key[0]), mix_stafford13(hi ^ key[1]))
}

/// What a trade screen's session changes besides the menu, for the caller.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// An experience orb of this value at the merchant (`rewardTradeXp`).
    Orb(i32),
    /// The villager reached this level (regeneration for 200 ticks).
    LevelUp(i32),
    /// A level-up recomputed the trading player's special prices.
    OffersRefreshed,
    /// `notifyTradeUpdated`: the merchant says yes (a result) or no, at
    /// this pitch.
    TradeUpdated(bool, f32),
    /// `MerchantMenu.playTradeSound` (a shift-clicked trade).
    TradeSound,
    /// A trade of this offer was made (`notifyTrade`), with the offer as
    /// it was right after that trade's use (before a level-up's prices).
    Traded(usize, Box<MerchantOffer>),
}
/// What the world lends a trading session for offers made while it is open.
#[derive(Clone, Copy)]
pub struct TradeEnv<'a> {
    pub trades: &'a Trades,
    pub enchantments: &'a Enchantments,
    pub maps: Option<&'a dyn MapMaker>,
}
/// The merchant side of an open trading screen: `AbstractVillager` /
/// `Villager` / `WanderingTrader` as `MerchantMenu` sees it (offers,
/// experience, level-ups, special prices for the trading player) and the
/// `MerchantContainer` state (selection hint, active offer, future xp).
#[derive(Clone, Debug)]
pub struct Session {
    pub offers: Vec<MerchantOffer>,
    pub xp: i32,
    pub level: i32,
    /// A villager (progress bar, restocks, level-ups), not a wandering trader.
    pub villager: bool,
    /// `minecraft:` ids of the profession and villager type.
    pub profession: String,
    pub variant: String,
    /// The merchant's own random (`rewardTradeXp`).
    pub random: sunrise_core::random::LegacyRandom,
    pub origin: [f64; 3],
    /// The trading player's reputation and Hero of the Village amplifier.
    pub reputation: i32,
    pub hero: Option<i32>,
    /// Trade set sequences the session may draw from (the next levels'), lent
    /// by the world's `RandomSequences` and given back when it closes.
    pub sequences: std::collections::BTreeMap<String, XoroshiroRandom>,
    pub selection_hint: usize,
    pub active: Option<usize>,
    pub future_xp: i32,
    /// `Mob.ambientSoundTime`.
    pub ambient_sound_time: i32,
    /// The merchant's `Mob.getAmbientSoundInterval` (80 unless a content type declares one).
    pub ambient_interval: i32,
    /// `Villager.lastTradedPlayer` is set: the TRADE reputation event is due.
    pub last_traded: bool,
    /// A server's merchant on its client (`ClientSideMerchant`): a trade only counts the
    /// offer's use, and the merchant says and gives nothing; the server does that.
    pub client_side: bool,
    pub events: Vec<Event>,
}
impl Session {
    pub fn new(offers: Vec<MerchantOffer>, villager: bool) -> Self {
        Self {
            offers,
            xp: 0,
            level: 1,
            villager,
            profession: String::new(),
            variant: "minecraft:plains".into(),
            random: sunrise_core::random::LegacyRandom::new(0),
            origin: [0.0; 3],
            reputation: 0,
            hero: None,
            sequences: Default::default(),
            selection_hint: 0,
            active: None,
            future_xp: 0,
            ambient_sound_time: 0,
            ambient_interval: 80,
            last_traded: false,
            client_side: false,
            events: Vec::new(),
        }
    }
    /// The trading mob's random and ambient sound clock, which the session draws
    /// from and resets while it trades (the mob ticks meanwhile).
    pub fn take_mob_clock(&mut self, m: &crate::mobs::Mob) {
        self.random.clone_from(&m.random);
        self.ambient_sound_time = m.ambient_timer;
        self.ambient_interval = m.ambient_interval();
    }
    /// The random and ambient sound clock back to the mob after a trade.
    pub fn give_mob_clock(&self, m: &mut crate::mobs::Mob) {
        m.random = self.random.clone();
        m.ambient_timer = self.ambient_sound_time;
    }
    /// `Merchant.showProgressBar` / `canRestock`.
    pub fn show_progress(&self) -> bool {
        self.villager
    }
    /// The trade sets whose sequences a villager of `profession` at `level`
    /// may draw while trading: those of the levels above it.
    pub fn sequences_needed(trades: &Trades, profession: &str, level: i32) -> Vec<String> {
        (level.saturating_add(1)..=5)
            .filter_map(|l| trades.sequence(&trades.set_for(profession, l)))
            .collect()
    }
    /// `Villager.updateSpecialPrices` for the trading player.
    pub fn update_special_prices(&mut self) {
        if self.villager {
            update_special_prices(&mut self.offers, self.reputation, self.hero);
        }
    }
    /// `AbstractVillager.notifyTrade`: the offer's use, then `rewardTradeXp`
    /// (and a level-up with its offers). True when the special prices were
    /// recomputed (the menu then updates its result).
    pub fn notify_trade(
        &mut self,
        index: usize,
        env: Option<&TradeEnv<'_>>,
        items: &Items,
    ) -> bool {
        let Some(offer) = self.offers.get_mut(index) else {
            return false;
        };
        offer.uses = offer.uses.wrapping_add(1);
        // ClientSideMerchant.notifyTrade: increaseUses alone.
        if self.client_side {
            return false;
        }
        let offer = offer.clone();
        self.ambient_sound_time = self.ambient_interval.wrapping_neg();
        self.events
            .push(Event::Traded(index, Box::new(offer.clone())));
        let mut prices = false;
        if self.villager {
            let mut pop = 3 + self.random.next_int_bound(4).unwrap_or(0);
            self.xp = self.xp.wrapping_add(offer.xp);
            self.last_traded = true;
            if can_level_up(self.level) && self.xp >= max_xp(self.level) {
                self.level += 1;
                if let Some(env) = env {
                    let set = env.trades.set_for(&self.profession, self.level);
                    if env.trades.sets.contains_key(&set) {
                        let more = self.offers_from_set(env, items, &set);
                        self.offers.extend(more);
                        self.update_special_prices();
                        self.events.push(Event::OffersRefreshed);
                        prices = true;
                    }
                }
                self.events.push(Event::LevelUp(self.level));
                pop += 5;
            }
            if offer.reward_exp {
                self.events.push(Event::Orb(pop));
            }
        } else if offer.reward_exp {
            let pop = 3 + self.random.next_int_bound(4).unwrap_or(0);
            self.events.push(Event::Orb(pop));
        }
        prices
    }
    fn offers_from_set(
        &mut self,
        env: &TradeEnv<'_>,
        items: &Items,
        set: &str,
    ) -> Vec<MerchantOffer> {
        let Some(sequence) = env.trades.sequence(set) else {
            return Vec::new();
        };
        let Some(mut random) = self.sequences.remove(&sequence) else {
            return Vec::new();
        };
        let ctx = TradeContext {
            items,
            enchantments: env.enchantments,
            variant: &self.variant,
            origin: self.origin,
            maps: env.maps,
        };
        let out = env.trades.offers_from_set(&ctx, set, &mut random);
        self.sequences.insert(sequence, random);
        out
    }
    /// `MerchantContainer.updateSellItem` with only its payment and result slots.
    /// Returns the optional feedback so the owner can play it after publishing the menu.
    pub fn update_sell_item(
        &mut self,
        items: &Items,
        a: Option<&ItemStack>,
        b: Option<&ItemStack>,
        result: &mut Option<ItemStack>,
        feedback: TradeFeedback,
    ) -> Option<(bool, f32)> {
        let (a, b) = if a.is_none() { (b, None) } else { (a, b) };
        self.active = None;
        if a.is_none() {
            *result = None;
            self.future_xp = 0;
            return None;
        }
        if !self.offers.is_empty() {
            (self.active, *result) =
                sell_item(&self.offers, items, a, b, Some(self.selection_hint));
            self.future_xp = if result.is_some() {
                self.active.map_or(0, |i| self.offers[i].xp)
            } else {
                0
            };
        }
        // ClientSideMerchant.notifyTradeUpdated does nothing.
        if self.client_side {
            return None;
        }
        let pitch = match feedback {
            TradeFeedback::Current => trade_update_pitch(
                &mut self.ambient_sound_time,
                self.ambient_interval,
                &mut self.random,
            ),
            TradeFeedback::AtHurt(pitch) | TradeFeedback::AtWork(pitch) => pitch,
        };
        pitch.map(|pitch| (result.is_some(), pitch))
    }
}

/// Which tick owns `AbstractVillager.notifyTradeUpdated`'s voice draw.
#[derive(Clone, Copy)]
pub enum TradeFeedback {
    Current,
    /// An accepted player hit already settled the living villager's timer and RNG.
    AtHurt(Option<f32>),
    /// A work-step restock already settled the living villager's timer and RNG.
    AtWork(Option<f32>),
}

/// `AbstractVillager.notifyTradeUpdated`: a reply resets the clock to the negated interval.
pub(crate) fn reset_trade_update_clock(ambient_time: &mut i32, interval: i32) -> bool {
    let reset = interval.wrapping_neg();
    if *ambient_time <= reset.wrapping_add(20) {
        return false;
    }
    *ambient_time = reset;
    true
}

/// The reply pitch at a trade update if `AbstractVillager.notifyTradeUpdated` makes a sound.
pub fn trade_update_pitch(
    ambient_time: &mut i32,
    interval: i32,
    random: &mut sunrise_core::random::LegacyRandom,
) -> Option<f32> {
    reset_trade_update_clock(ambient_time, interval)
        .then(|| (random.next_float() - random.next_float()) * 0.2 + 1.0)
}

/// The trade registries, decoded when the world loads.
pub struct Trades {
    pub professions: std::sync::Arc<crate::mobs::villager::ResolvedProfessions>,
    pub trades: BTreeMap<String, Trade>,
    /// villager_trade tags, ordered.
    pub tags: HashMap<String, Vec<String>>,
    pub sets: BTreeMap<String, TradeSet>,
    /// potion tags, ordered (`set_random_potion` options).
    pub potion_tags: HashMap<String, Vec<String>>,
}
/// The file an entry of a registry kind is read from, for an error.
fn file_of(kind: &str, id: &str) -> String {
    let (namespace, path) = id.split_once(':').unwrap_or(("minecraft", id));
    format!("data/{namespace}/{kind}/{path}.json")
}
impl Trades {
    /// Load from a resource root; `overlay` (the world's data packs'
    /// content files) merges over it, the way a pack stack layers
    /// (`SimpleJsonResourceReloadListener`, `TagLoader`). Every winning
    /// `villager_trade` and `trade_set` is decoded here, and one that fails
    /// refuses the load with its file named (`RegistryDataLoader.load`).
    pub fn load(
        root: &Path,
        overlay: &sunrise_world::loot::PackOverlay,
        known: &Known<'_>,
    ) -> crate::Result<Self> {
        let data = root.join("data/minecraft");
        let mut errors = BTreeMap::<&'static str, BTreeMap<String, String>>::new();
        let mut winners = [BTreeMap::new(), BTreeMap::new()];
        let kinds = [
            ("minecraft:villager_trade", "villager_trade"),
            ("minecraft:trade_set", "trade_set"),
        ];
        for (winners, (registry, kind)) in winners.iter_mut().zip(kinds) {
            let failed = errors.entry(registry).or_default();
            if let Ok(folder) = sunrise_world::json_folder::read(&data.join(kind)) {
                for file in folder.files.iter().filter(|file| {
                    sunrise_world::json_folder::valid_resource_path("minecraft", &file.name)
                }) {
                    let id = format!("minecraft:{}", file.name);
                    match serde_json::from_slice(file.bytes().unwrap_or_default()) {
                        Ok(value) => {
                            winners.insert(id, value);
                        }
                        Err(error) => {
                            failed.insert(id.clone(), format!("{}: {error}", file_of(kind, &id)));
                        }
                    }
                }
            }
            // The packs' files: an id's top pack file replaces the game's own
            // (`SimpleJsonResourceReloadListener` sees one resource per id), and
            // one whose load conditions fail hides it without defining anything.
            for (id, files) in overlay.kind(kind) {
                let file = file_of(kind, id);
                let read = serde_json::from_slice::<Value>(PackOverlay::top(files))
                    .map_err(|error| error.to_string())
                    .and_then(|value| {
                        overlay
                            .conditions
                            .allows_file_isolated(&value, &file)
                            .map(|allowed| allowed.then_some(value))
                    });
                winners.remove(id);
                failed.remove(id);
                match read {
                    Ok(Some(value)) => {
                        winners.insert(id.to_owned(), value);
                    }
                    Ok(None) => {}
                    Err(error) => {
                        failed.insert(id.to_owned(), format!("{file}: {error}"));
                    }
                }
            }
        }
        let [trade_files, set_files] = winners;
        let mut trades = BTreeMap::new();
        for (id, value) in trade_files {
            match Trade::decode(&value, known) {
                Ok(trade) => {
                    trades.insert(id, trade);
                }
                Err(error) => {
                    errors
                        .entry("minecraft:villager_trade")
                        .or_default()
                        .insert(
                            id.clone(),
                            format!("{}: {error}", file_of("villager_trade", &id)),
                        );
                }
            }
        }
        let mut sets = BTreeMap::new();
        for (id, value) in set_files {
            match TradeSet::decode(&value, &|trade| trades.contains_key(trade)) {
                Ok(set) => {
                    sets.insert(id, set);
                }
                Err(error) => {
                    errors.entry("minecraft:trade_set").or_default().insert(
                        id.clone(),
                        format!("{}: {error}", file_of("trade_set", &id)),
                    );
                }
            }
        }
        errors.retain(|_, failed| !failed.is_empty());
        if !errors.is_empty() {
            return Err(crate::lan::data::refusal_report(errors).into());
        }
        // Their tags bind through the one tag loader (`TagLoader.load` and `build`).
        let registries = sunrise_world::tag_layers::builtin_ids(root)?;
        let potions = registries.get("potion");
        let tags = sunrise_world::tag_layers::load(root, "villager_trade", overlay, |id| {
            trades.contains_key(id)
        })?;
        let potion_tags = sunrise_world::tag_layers::load(root, "potion", overlay, |id| {
            potions.is_some_and(|ids| ids.contains(id))
        })?;
        Ok(Self {
            trades,
            tags,
            professions: std::sync::Arc::new(crate::mobs::villager::ResolvedProfessions::vanilla()),
            sets,
            potion_tags,
        })
    }
    /// The random sequence of a trade set (`TradeSet.randomSequence`).
    pub fn sequence(&self, set_id: &str) -> Option<String> {
        self.sets.get(set_id)?.random_sequence.clone()
    }
    /// Every trade set's random sequence, sorted.
    pub fn sequences(&self) -> Vec<String> {
        let mut v: Vec<String> = self.sets.keys().filter_map(|k| self.sequence(k)).collect();
        v.sort();
        v
    }
    /// `VillagerProfession.getTrades(level)`.
    pub fn set_for(&self, profession: &str, level: i32) -> String {
        self.professions
            .trade_key(profession, level)
            .unwrap_or("")
            .to_owned()
    }
    /// `AbstractVillager.addOffersFromTradeSet`.
    pub fn offers_from_set<R: RandomSource>(
        &self,
        ctx: &TradeContext<'_>,
        set_id: &str,
        random: &mut R,
    ) -> Vec<MerchantOffer> {
        let Some(set) = self.sets.get(set_id) else {
            return vec![];
        };
        let mut potential = match &set.trades {
            HolderSet::Tag(tag) => self.tags.get(tag).cloned().unwrap_or_default(),
            HolderSet::Ids(ids) => ids.clone(),
        };
        let amount = set.amount.get(random);
        let mut out = Vec::new();
        while (out.len() as i32) < amount && !potential.is_empty() {
            let roll = random.next_int_bound(potential.len() as i32).unwrap_or(0) as usize;
            let id = if set.allow_duplicates {
                potential[roll].clone()
            } else {
                potential.remove(roll)
            };
            match self
                .trades
                .get(&id)
                .and_then(|t| self.offer_from(ctx, t, random))
            {
                Some(o) => out.push(o),
                None if set.allow_duplicates => {
                    potential.remove(roll);
                }
                None => {}
            }
        }
        out
    }
}
/// What a villager trade's loot context provides.
pub struct TradeContext<'a> {
    pub items: &'a Items,
    pub enchantments: &'a Enchantments,
    /// Villager type (`minecraft:plains`, ...), for `merchant_predicate`.
    pub variant: &'a str,
    /// The merchant's position (the loot context's origin).
    pub origin: [f64; 3],
    /// Finds structures for exploration maps; None finds nothing.
    pub maps: Option<&'a dyn MapMaker>,
}
/// `ExplorationMapFunction`: `ServerLevel.findNearestMapStructure` and the
/// map it makes, for the world the merchant is in.
pub trait MapMaker {
    /// Stage maps and id reservations with a menu edit.
    fn with_staged(&self, edit: &mut dyn FnMut(&dyn MapMaker) -> bool) -> bool;
    /// The map for the nearest structure in `destination` (a structure tag)
    /// within `radius` chunks of `origin`, or the stack unchanged when none is
    /// found.
    fn exploration_map(
        &self,
        stack: ItemStack,
        map: &ExplorationMap,
        origin: [f64; 3],
    ) -> ItemStack;
}
/// An `exploration_map` function's settings.
pub use sunrise_world::loot::ExplorationMap;
/// `MobEffect.isInstantaneous`.
fn instantaneous(effect: &str) -> bool {
    matches!(
        effect,
        "minecraft:saturation" | "minecraft:instant_health" | "minecraft:instant_damage"
    )
}
fn cost<R: RandomSource>(items: &Items, c: &Cost, additional: i32, random: &mut R) -> ItemCost {
    let max = items.get(&c.item).map_or(64, |i| i.max_stack) as i32;
    // TradeCost.toItemCost evaluates the provider before adding the modifier's
    // price, including its random draws, then clamps to the item's stack size.
    let count = c.count.get(random).wrapping_add(additional).clamp(0, max);
    let mut stack = ItemStack::new(&c.item, count as u32);
    if let Some(potion) = &c.potion {
        stack = stack.with_potion(potion);
    }
    ItemCost { stack }
}
impl Trades {
    /// `VillagerTrade.getOffer`.
    pub fn offer_from<R: RandomSource>(
        &self,
        ctx: &TradeContext<'_>,
        t: &Trade,
        random: &mut R,
    ) -> Option<MerchantOffer> {
        if let Some(variants) = &t.merchant_variants
            && !variants.iter().any(|v| v == ctx.variant)
        {
            return None;
        }
        let (result, mut additional) =
            self.apply_modifiers(ctx, &t.given_item_modifier, t.gives.clone(), random)?;
        if let Some(set) = &t.double_trade_price_enchantments
            && result
                .stored_enchantments()
                .iter()
                .any(|(e, _)| set.contains(ctx.enchantments, e))
        {
            additional *= 2;
        }
        let a = cost(ctx.items, &t.wants, additional, random);
        if a.stack.count < 1 {
            return None;
        }
        let b = t
            .additional_wants
            .as_ref()
            .map(|w| cost(ctx.items, w, 0, random));
        if b.as_ref().is_some_and(|b| b.stack.count < 1) {
            return None;
        }
        let max_uses = t.max_uses.get(random);
        let xp = t.xp.get(random);
        let discount = t.reputation_discount.get(random);
        Some(MerchantOffer {
            base_cost_a: a,
            cost_b: b,
            result,
            uses: 0,
            max_uses: max_uses.max(1),
            reward_exp: true,
            special_price_diff: 0,
            demand: 0,
            price_multiplier: discount.max(0.0),
            xp: xp.max(0),
        })
    }
    /// Loot functions in order, summing their additional trade cost; None discards the offer.
    fn apply_modifiers<R: RandomSource>(
        &self,
        ctx: &TradeContext<'_>,
        modifiers: &[Modifier],
        mut stack: ItemStack,
        random: &mut R,
    ) -> Option<(ItemStack, i32)> {
        let mut additional = 0;
        for modifier in modifiers {
            let (next, extra) = self.apply_modifier(ctx, modifier, stack, random)?;
            stack = next;
            additional += extra;
        }
        Some((stack, additional))
    }
    /// One loot function a trade uses; None discards the offer.
    fn apply_modifier<R: RandomSource>(
        &self,
        ctx: &TradeContext<'_>,
        m: &Modifier,
        stack: ItemStack,
        random: &mut R,
    ) -> Option<(ItemStack, i32)> {
        let e = ctx.enchantments;
        let pool = |options: &Option<HolderSet>| -> Vec<Arc<str>> {
            match options {
                Some(HolderSet::Tag(tag)) => e.tag(tag).to_vec(),
                Some(HolderSet::Ids(ids)) => ids.iter().map(|id| Arc::from(id.as_str())).collect(),
                None => e.list.iter().map(|x| x.id.clone()).collect(),
            }
        };
        match m {
            Modifier::SetEnchantments { enchantments, add } => {
                // SetEnchantmentsFunction.run: transmute books with their
                // count/components intact, then set (rather than upgrade) levels.
                let mut out = if &*stack.item == "minecraft:book" {
                    stack.transmute("minecraft:enchanted_book", stack.count)
                } else {
                    stack
                };
                let mut levels = out.crafting_enchantments().to_vec();
                for (id, provider) in enchantments {
                    let level = provider.get(random);
                    let previous = if *add {
                        levels
                            .iter()
                            .find(|(e, _)| &**e == id)
                            .map_or(0, |(_, l)| *l as i32)
                    } else {
                        0
                    };
                    crate::item_data::set_level(
                        &mut levels,
                        id,
                        previous.wrapping_add(level).clamp(0, 255) as u32,
                    );
                }
                out.set_crafting_enchantments(levels);
                Some((out, 0))
            }
            Modifier::EnchantWithLevels {
                levels,
                options,
                additional_cost,
            } => {
                let levels = levels.get(random);
                // EnchantmentHelper.enchantItem on the loot context's random.
                let chosen = e.select(ctx.items, random, &stack, levels, &pool(options));
                let mut out = if &*stack.item == "minecraft:book" {
                    ItemStack::new("minecraft:enchanted_book", stack.count)
                } else {
                    stack
                };
                for (id, l) in chosen {
                    out.enchant(&id, l);
                }
                let extra = if *additional_cost && levels > 0 {
                    levels
                } else {
                    0
                };
                Some((out, extra))
            }
            Modifier::EnchantRandomly {
                options,
                only_compatible,
                additional_cost,
            } => {
                let book = &*stack.item == "minecraft:book";
                let options: Vec<Arc<str>> = pool(options)
                    .into_iter()
                    .filter(|id| {
                        book || !*only_compatible || e.can_enchant(ctx.items, id, &stack.item)
                    })
                    .collect();
                if options.is_empty() {
                    return Some((stack, 0));
                }
                let id = options[random.next_int_bound(options.len() as i32).unwrap_or(0) as usize]
                    .clone();
                let max = e.get(&id).map_or(1, |d| d.max_level) as i32;
                let level = if max <= 1 {
                    1
                } else {
                    1 + random.next_int_bound(max).unwrap_or(0)
                };
                let mut out = if book {
                    ItemStack::new("minecraft:enchanted_book", 1)
                } else {
                    stack
                };
                out.enchant(&id, level as u32);
                let extra = if *additional_cost {
                    2 + random.next_int_bound(5 + level * 10).unwrap_or(0) + 3 * level
                } else {
                    0
                };
                Some((out, extra))
            }
            Modifier::Filtered {
                filter,
                on_pass,
                on_fail,
            } => {
                let ok = filter.test(ctx, &stack);
                self.apply_modifiers(ctx, if ok { on_pass } else { on_fail }, stack, random)
            }
            Modifier::SetPotion(potion) => Some((stack.with_potion(potion), 0)),
            Modifier::Discard => None,
            Modifier::SetRandomDyes(number_of_dyes) => {
                let rolls = number_of_dyes.get(random);
                if rolls <= 0 {
                    return Some((stack, 0));
                }
                let dyes: Vec<usize> = (0..rolls)
                    .map(|_| random.next_int_bound(16).unwrap_or(0) as usize)
                    .collect();
                // DyedItemColor.applyDyes: one item, the colours mixed in.
                let current = stack.data().and_then(|d| d.dyed_color);
                let mut out = ItemStack { count: 1, ..stack };
                out.data_mut().dyed_color = Some(crate::crafting::apply_dyes(current, &dyes));
                Some((out, 0))
            }
            Modifier::SetRandomPotion(options) => {
                let options: &[String] = match options {
                    HolderSet::Tag(tag) => self.potion_tags.get(tag).map_or(&[], Vec::as_slice),
                    HolderSet::Ids(ids) => ids,
                };
                if options.is_empty() {
                    return Some((stack, 0));
                }
                let pick = random.next_int_bound(options.len() as i32).unwrap_or(0) as usize;
                Some((stack.with_potion(&options[pick]), 0))
            }
            Modifier::SetStewEffect(effects) => {
                if &*stack.item != "minecraft:suspicious_stew" || effects.is_empty() {
                    return Some((stack, 0));
                }
                let (effect, duration) =
                    &effects[random.next_int_bound(effects.len() as i32).unwrap_or(0) as usize];
                let mut duration = duration.get(random);
                if !instantaneous(effect) {
                    duration *= 20;
                }
                let mut out = stack;
                let d = out.data_mut();
                // SuspiciousStewEffects.withEffectAdded
                d.stew_effects.push((Arc::from(effect.as_str()), duration));
                Some((out, 0))
            }
            Modifier::ExplorationMap(map) => {
                let Some(maps) = ctx.maps else {
                    return Some((stack, 0));
                };
                Some((maps.exploration_map(stack, map, ctx.origin), 0))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn items() -> Items {
        Items::for_tests(HashMap::new())
    }
    fn yes(_: &str) -> bool {
        true
    }
    /// A registry view in which every item and enchantment exists.
    pub(super) fn any() -> Known<'static> {
        Known {
            item: &yes,
            enchantment: &yes,
        }
    }
    fn offer(cost: u32, b: Option<u32>) -> MerchantOffer {
        MerchantOffer {
            base_cost_a: ItemCost {
                stack: ItemStack::new("minecraft:emerald", cost),
            },
            cost_b: b.map(|n| ItemCost {
                stack: ItemStack::new("minecraft:book", n),
            }),
            result: ItemStack::new("minecraft:iron_boots", 1),
            uses: 0,
            max_uses: 12,
            reward_exp: true,
            special_price_diff: 0,
            demand: 0,
            price_multiplier: 0.2,
            xp: 1,
        }
    }

    /// `AbstractVillager.notifyTrade` and `notifyTradeUpdated` reset the clock to
    /// `-getAmbientSoundInterval()`: a content merchant's declared interval reaches
    /// the mob's clock after a trade.
    #[test]
    fn a_trade_resets_the_mobs_ambient_clock_to_its_interval() {
        let items = items();
        let mut kind = (*crate::mobs::sensor_scan_tests::kind()).clone();
        kind.ambient_interval = 200;
        let mut m = crate::mobs::Mob::new(
            1,
            std::sync::Arc::new(kind),
            sunrise_core::geometry::Vec3::ZERO,
            0.0,
        );
        m.ambient_timer = 37;
        let mut s = Session::new(vec![offer(4, None)], true);
        s.take_mob_clock(&m);
        s.notify_trade(0, None, &items);
        s.give_mob_clock(&mut m);
        assert_eq!(m.ambient_timer, -200);
        // The yes/no voice waits until the clock is past `-interval + 20`.
        let payment = ItemStack::new("minecraft:emerald", 4);
        let recalculate = |s: &mut Session| {
            s.update_sell_item(
                &items,
                Some(&payment),
                None,
                &mut None,
                TradeFeedback::Current,
            )
            .map(|(yes, _)| yes)
        };
        s.ambient_sound_time = -180;
        assert_eq!(recalculate(&mut s), None);
        assert_eq!(s.ambient_sound_time, -180);
        s.ambient_sound_time = -179;
        assert_eq!(recalculate(&mut s), Some(true));
        assert_eq!(s.ambient_sound_time, -200);
    }
    /// A shift-click trades several times in one session: each `Traded`
    /// event keeps the offer as it was right after its own trade, which is
    /// what the mods hear (`TradeWithVillagerEvent` per `onTake`).
    #[test]
    fn each_trade_event_keeps_its_own_offer() {
        let items = items();
        let mut s = Session::new(vec![offer(4, None), offer(2, None)], false);
        s.notify_trade(1, None, &items);
        s.notify_trade(1, None, &items);
        s.notify_trade(0, None, &items);
        let seen: Vec<_> = s
            .events
            .iter()
            .filter_map(|e| match e {
                Event::Traded(i, o) => Some((*i, o.uses, o.base_cost_a.stack.count)),
                _ => None,
            })
            .collect();
        assert_eq!(seen, [(1, 1, 2), (1, 2, 2), (0, 1, 4)]);
        assert_eq!((s.offers[0].uses, s.offers[1].uses), (1, 2));
    }

    #[test]
    fn demand_raises_prices() {
        let items = items();
        let mut o = offer(4, None);
        assert_eq!(o.cost_a_count(&items), 4);
        o.uses = 12;
        o.update_demand();
        assert_eq!(o.demand, 12);
        // 4 + floor(4 * 12 * 0.2) = 13.
        assert_eq!(o.cost_a_count(&items), 13);
        o.special_price_diff = -20;
        assert_eq!(o.cost_a_count(&items), 1);
    }

    #[test]
    fn extreme_offer_arithmetic_matches_vanilla_26_3() {
        // Values observed from offer_int i0..i3 in VanillaTradingOracle on 26.3.
        let items = items();
        for (base, uses, max, demand, multiplier, special, delta, xp, start, expected) in [
            (
                3,
                i32::MAX,
                i32::MIN,
                i32::MAX,
                1.0,
                i32::MAX,
                1,
                i32::MAX,
                1,
                [1, -3, i32::MIN, 1, i32::MIN, 0, i32::MAX, i32::MIN],
            ),
            (
                1,
                i32::MIN,
                i32::MAX,
                i32::MIN,
                -1.0,
                i32::MIN,
                -1,
                i32::MIN,
                -1,
                [1, 1, i32::MAX, 1, i32::MIN + 1, 0, i32::MIN, i32::MAX],
            ),
            (
                7,
                i32::MAX,
                i32::MAX,
                i32::MIN,
                f32::MAX,
                100,
                i32::MIN,
                i32::MAX,
                i32::MAX,
                [64, -1, i32::MIN + 100, 1, i32::MIN, 0, i32::MAX, -2],
            ),
            (
                12,
                5,
                3,
                i32::MAX,
                1.0,
                0,
                -i32::MAX,
                i32::MIN,
                i32::MIN,
                [12, i32::MIN + 6, -i32::MAX, 1, 6, 0, i32::MIN, 0],
            ),
        ] {
            let mut o = offer(base, None);
            o.uses = uses;
            o.max_uses = max;
            o.demand = demand;
            o.price_multiplier = multiplier;
            o.special_price_diff = special;
            o.xp = xp;
            let before = o.cost_a_count(&items);
            o.update_demand();
            o.add_special_price_diff(delta);
            let mut session = Session::new(vec![o], true);
            session.level = 5;
            session.xp = start;
            session.notify_trade(0, None, &items);
            let o = &mut session.offers[0];
            let used = o.uses;
            o.reset_uses();
            assert_eq!(
                [
                    before as i32,
                    o.demand,
                    o.special_price_diff,
                    o.cost_a_count(&items) as i32,
                    used,
                    o.uses,
                    o.xp,
                    session.xp
                ],
                expected,
            );
        }
    }

    #[test]
    fn restocks_twice_a_day() {
        let mut t = Trader {
            offers: vec![offer(4, None)],
            ..Default::default()
        };
        assert!(!t.should_restock(100, 0), "nothing used yet");
        t.offers[0].uses = 12;
        assert!(t.should_restock(100, 0));
        t.restock(100);
        assert_eq!(
            (t.offers[0].uses, t.offers[0].demand, t.restocks_today),
            (0, 12, 1)
        );
        t.offers[0].uses = 1;
        // The second restock needs 2400 ticks since the first.
        assert!(!t.should_restock(2000, 0));
        assert!(t.should_restock(2600, 0));
        t.restock(2600);
        t.offers[0].uses = 1;
        assert!(!t.should_restock(6000, 0), "two a day");
        // A new day resets the count and catches up on demand.
        assert!(t.should_restock(30000, 1));
        assert_eq!(t.restocks_today, 0);
    }

    #[test]
    fn payment_and_selection() {
        let items = items();
        let offers = vec![offer(5, None), offer(1, Some(1))];
        let mut a = Some(ItemStack::new("minecraft:emerald", 6));
        let mut b = None;
        assert_eq!(
            sell_item(&offers, &items, a.as_ref(), b.as_ref(), None).0,
            Some(0)
        );
        assert!(offers[0].take(&items, &mut a, &mut b));
        assert_eq!(a.as_ref().unwrap().count, 1);
        // Payment in the second slot only still matches (A and B swap).
        let book = Some(ItemStack::new("minecraft:book", 1));
        let (i, r) = sell_item(
            &offers,
            &items,
            None,
            Some(&ItemStack::new("minecraft:emerald", 5)),
            None,
        );
        assert_eq!(
            (i, r.map(|r| r.item)),
            (Some(0), Some(Arc::from("minecraft:iron_boots")))
        );
        assert_eq!(
            sell_item(&offers, &items, a.as_ref(), book.as_ref(), Some(1)).0,
            Some(1)
        );
        let mut out = offers[0].clone();
        out.uses = 12;
        assert_eq!(
            sell_item(
                &[out],
                &items,
                Some(&ItemStack::new("minecraft:emerald", 5)),
                None,
                None
            )
            .1,
            None
        );
    }

    #[test]
    fn sequence_random_is_stable() {
        let mut a = sequence_random(12345, "minecraft:trade_set/armorer/level_1");
        let mut b = sequence_random(12345, "minecraft:trade_set/armorer/level_1");
        let mut c = sequence_random(12345, "minecraft:trade_set/butcher/level_1");
        let (x, y, z) = (a.next_long(), b.next_long(), c.next_long());
        assert_eq!(x, y);
        assert_ne!(x, z);
        assert_eq!(min_xp(2), 10);
        assert_eq!(max_xp(2), 70);
        assert!(!can_level_up(5));
    }

    #[test]
    fn reputation_and_heroes_lower_prices() {
        let items = items();
        let mut offers = vec![offer(10, None), offer(1, None)];
        // Reputation 50 with a 0.2 multiplier: 10 off, floored per offer.
        update_special_prices(&mut offers, 50, None);
        assert_eq!(offers[0].special_price_diff, -10);
        assert_eq!(offers[0].cost_a_count(&items), 1);
        assert_eq!(offers[1].special_price_diff, -10);
        // Bad reputation raises the price (-30 * 0.2 = -6 floors to -6).
        update_special_prices(&mut offers, -30, None);
        assert_eq!(offers[0].special_price_diff, 6);
        assert_eq!(offers[0].cost_a_count(&items), 16);
        // Hero of the Village I: 0.3 * 10 = 3 off, at least 1.
        update_special_prices(&mut offers, 0, Some(0));
        assert_eq!(offers[0].special_price_diff, -3);
        assert_eq!(offers[1].special_price_diff, -1);
        // Level III: 0.3 + 0.125 = 0.425 -> 4 off a ten emerald price.
        update_special_prices(&mut offers, 0, Some(2));
        assert_eq!(offers[0].special_price_diff, -4);
        // Both stack, from scratch each time.
        update_special_prices(&mut offers, 25, Some(0));
        assert_eq!(offers[0].special_price_diff, -5 - 3);
        update_special_prices(&mut offers, 0, None);
        assert_eq!(offers[0].special_price_diff, 0);
    }
    #[test]
    fn offers_follow_the_trade_data() {
        let items = items();
        let e = crate::enchant::tests::sample();
        let mut trades = BTreeMap::new();
        let mut decoded = BTreeMap::new();
        trades.insert("minecraft:t/boots".into(), json!({"gives":{"id":"minecraft:iron_boots"},"max_uses":12,"reputation_discount":0.2,"wants":{"count":4,"id":"minecraft:emerald"}}));
        trades.insert("minecraft:t/helmet".into(), json!({"gives":{"id":"minecraft:iron_helmet"},"max_uses":12,"reputation_discount":0.2,"wants":{"count":5,"id":"minecraft:emerald"}}));
        trades.insert("minecraft:t/desert".into(), json!({"gives":{"id":"minecraft:sand"},"wants":{"id":"minecraft:emerald"},"merchant_predicate":{"entity":"this","predicate":{"minecraft:predicates":{"minecraft:villager/variant":"minecraft:desert"}},"type":"minecraft:entity_properties"}}));
        let mut tags = HashMap::new();
        tags.insert(
            "minecraft:t/level_1".into(),
            vec![
                "minecraft:t/boots".into(),
                "minecraft:t/helmet".into(),
                "minecraft:t/desert".into(),
            ],
        );
        for (id, trade) in trades {
            decoded.insert(id, Trade::decode(&trade, &any()).unwrap());
        }
        let mut sets = BTreeMap::new();
        sets.insert(
            "minecraft:t/level_1".into(),
            TradeSet::decode(
                &json!({"amount": 5, "trades": "#minecraft:t/level_1"}),
                &|_| true,
            )
            .unwrap(),
        );
        let t = Trades {
            trades: decoded,
            tags,
            professions: std::sync::Arc::new(crate::mobs::villager::ResolvedProfessions::vanilla()),
            sets,
            potion_tags: HashMap::new(),
        };
        let ctx = TradeContext {
            items: &items,
            enchantments: &e,
            variant: "minecraft:plains",
            origin: [0.0; 3],
            maps: None,
        };
        let offers = t.offers_from_set(&ctx, "minecraft:t/level_1", &mut sequence_random(1, "x"));
        // The desert-only trade is skipped for a plains villager; no duplicates.
        assert_eq!(offers.len(), 2);
        assert_ne!(offers[0].result.item, offers[1].result.item);
        assert!(
            offers
                .iter()
                .all(|o| o.max_uses == 12 && (o.price_multiplier - 0.2).abs() < 1e-6)
        );
    }

    #[test]
    fn renamed_water_bottle_pays_but_changed_potion_contents_do_not() {
        let items = items();
        let mut o = offer(1, None);
        o.base_cost_a.stack = ItemStack::new("minecraft:potion", 1).with_potion("minecraft:water");
        let mut bottle = ItemStack::new("minecraft:potion", 2).with_potion("minecraft:water");
        bottle
            .data_mut()
            .set_loot_name("minecraft:custom_name", &json!("Bottle"));
        let mut payment = Some(bottle.clone());
        assert!(o.take(&items, &mut payment, &mut None));
        assert_eq!(payment.unwrap().count, 1);
        assert!(
            !o.base_cost_a
                .test(&bottle.clone().with_potion("minecraft:awkward"))
        );
        bottle
            .data_mut()
            .potion_extra
            .push(("custom_color".into(), sunrise_core::nbt::Tag::Int(123)));
        assert!(!o.base_cost_a.test(&bottle));
    }

    #[test]
    fn generated_books_set_and_add_levels_and_evaluate_both_cost_providers() {
        let items = items();
        let e = crate::enchant::tests::sample();
        let t = Trades {
            trades: BTreeMap::new(),
            tags: HashMap::new(),
            professions: std::sync::Arc::new(crate::mobs::villager::ResolvedProfessions::vanilla()),
            sets: BTreeMap::new(),
            potion_tags: HashMap::new(),
        };
        let ctx = TradeContext {
            items: &items,
            enchantments: &e,
            variant: "minecraft:plains",
            origin: [0.0; 3],
            maps: None,
        };
        let trade = json!({"gives":{"id":"minecraft:book", "count":2}, "wants":{"id":"minecraft:emerald", "count":{"type":"minecraft:constant", "value":7}}, "additional_wants":{"id":"minecraft:book", "count":{"type":"minecraft:constant", "value":2}}, "given_item_modifier":[{"type":"minecraft:set_enchantments", "enchantments":{"minecraft:sharpness":3}}, {"type":"minecraft:set_enchantments", "enchantments":{"minecraft:sharpness":2}, "add":true}]});
        let trade = Trade::decode(&trade, &any()).unwrap();
        let o = t
            .offer_from(&ctx, &trade, &mut sequence_random(1, "x"))
            .unwrap();
        assert_eq!(
            (&*o.result.item, o.result.count),
            ("minecraft:enchanted_book", 2)
        );
        assert_eq!(
            o.result.stored_enchantments(),
            &[(Arc::from("minecraft:sharpness"), 5)]
        );
        assert_eq!(o.base_cost_a.stack.count, 7);
        assert_eq!(o.cost_b.unwrap().stack.count, 2);
    }

    #[test]
    fn a_filter_with_item_levels_keeps_one_level_and_discards_the_rest() {
        let items = items();
        let e = crate::enchant::tests::sample();
        let t = Trades {
            trades: BTreeMap::new(),
            tags: HashMap::new(),
            professions: std::sync::Arc::new(crate::mobs::villager::ResolvedProfessions::vanilla()),
            sets: BTreeMap::new(),
            potion_tags: HashMap::new(),
        };
        let ctx = TradeContext {
            items: &items,
            enchantments: &e,
            variant: "minecraft:plains",
            origin: [0.0; 3],
            maps: None,
        };
        let trade = |level: i32| {
            Trade::decode(
                &json!({"gives":{"id":"minecraft:iron_boots"}, "wants":{"id":"minecraft:emerald"},
                "given_item_modifier":[
                    {"type":"minecraft:set_enchantments", "enchantments":{"minecraft:sharpness":level}},
                    {"type":"minecraft:filtered",
                     "item_filter":{"items":"minecraft:iron_boots",
                        "predicates":{"minecraft:enchantments":[{"levels":1}]}},
                     "on_fail":{"type":"minecraft:discard"}}]}),
                &any(),
            )
            .unwrap()
        };
        let offer = |level| t.offer_from(&ctx, &trade(level), &mut sequence_random(1, "x"));
        assert!(offer(1).is_some());
        assert!(offer(2).is_none());
    }
}

#[cfg(test)]
mod enchant_select_tests {
    use super::tests;
    use super::*;
    use serde_json::json;
    use sunrise_core::random::{LegacyRandom, RandomSource};

    #[test]
    fn trade_removed_enchantable_preserves_random() {
        let items = crate::enchant::tests::sample_items();
        let e = crate::enchant::tests::sample();
        let trades = Trades {
            trades: BTreeMap::new(),
            tags: HashMap::new(),
            sets: BTreeMap::new(),
            professions: std::sync::Arc::new(crate::mobs::villager::ResolvedProfessions::vanilla()),
            potion_tags: HashMap::new(),
        };
        let ctx = TradeContext {
            items: &items,
            enchantments: &e,
            variant: "minecraft:plains",
            origin: [0.0; 3],
            maps: None,
        };
        let mut random = LegacyRandom::new(11);
        let mut expected = random.clone();
        let mut stack = ItemStack::new("minecraft:diamond_sword", 1);
        stack.data_mut().set_other(
            "!minecraft:enchantable",
            Some(sunrise_core::nbt::Tag::Compound(Default::default())),
        );
        let trade = Trade::decode(
            &json!({"wants":{"id":"minecraft:emerald"},"gives":{"id":"minecraft:book"},"given_item_modifier":{"type":"minecraft:enchant_with_levels","levels":30}}),
            &tests::any(),
        )
        .unwrap();
        let (stack, _) = trades
            .apply_modifiers(&ctx, &trade.given_item_modifier, stack, &mut random)
            .unwrap();
        assert!(stack.enchantments().is_empty());
        assert_eq!(random.next_long(), expected.next_long());
    }

    /// Potion and villager trade tags bind through `TagLoader`: a pack's file removes and adds
    /// entries, and a tag with a missing required member is dropped.
    #[test]
    fn pack_potion_and_trade_tags_bind_like_tag_loader() {
        let root = tempfile::tempdir().unwrap();
        let write = |path: &str, text: &str| {
            let path = root.path().join("data/minecraft").join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        };
        std::fs::write(
            root.path().join("registries.json"),
            r#"{"minecraft:potion":{"entries":{"minecraft:swiftness":{},"minecraft:strength":{},"minecraft:luck":{}}}}"#,
        )
        .unwrap();
        write(
            "villager_trade/offer.json",
            r#"{"wants":{"id":"minecraft:emerald"},"gives":{"id":"minecraft:diamond"}}"#,
        );
        write(
            "tags/potion/pool.json",
            r#"{"values":["minecraft:swiftness","minecraft:strength"]}"#,
        );
        write(
            "tags/villager_trade/offers.json",
            r#"{"values":["minecraft:offer"]}"#,
        );
        let files = [
            (
                "tags/minecraft:potion/pool".to_owned(),
                vec![br#"{"values":["minecraft:luck"],"remove":["minecraft:swiftness"]}"#.to_vec()],
            ),
            (
                "tags/minecraft:villager_trade/offers".to_owned(),
                vec![br#"{"values":[{"id":"minecraft:absent","required":true}]}"#.to_vec()],
            ),
            (
                "tags/minecraft:villager_trade/extra".to_owned(),
                vec![br##"{"values":[{"id":"minecraft:absent","required":false},"#minecraft:offers"]}"##.to_vec()],
            ),
        ];
        let trades = Trades::load(root.path(), &PackOverlay::new(&files), &tests::any())
            .ok()
            .unwrap();
        assert_eq!(
            trades.potion_tags["minecraft:pool"],
            ["minecraft:strength", "minecraft:luck"]
        );
        assert!(!trades.tags.contains_key("minecraft:offers"));
        assert!(!trades.tags.contains_key("minecraft:extra"));
    }

    /// Files of a world's data packs, as the overlay holds them.
    fn pack(files: &[(&str, &str)]) -> Vec<(String, Vec<Vec<u8>>)> {
        files
            .iter()
            .map(|(key, text)| ((*key).to_owned(), vec![text.as_bytes().to_vec()]))
            .collect()
    }

    fn empty_root() -> tempfile::TempDir {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(
            root.path().join("registries.json"),
            r#"{"minecraft:potion":{"entries":{}}}"#,
        )
        .unwrap();
        root
    }

    /// A world pack's new trade and set decode at load and a villager is offered the trade.
    #[test]
    fn a_world_packs_new_trade_is_offered() {
        let root = empty_root();
        let files = pack(&[
            (
                "villager_trade/test:gem",
                r#"{"wants":{"id":"minecraft:emerald","count":2},"gives":{"id":"minecraft:diamond","count":3},"max_uses":9}"#,
            ),
            (
                "trade_set/test:gems",
                r#"{"trades":["test:gem"],"amount":1,"random_sequence":"test:gems"}"#,
            ),
        ]);
        let trades = Trades::load(root.path(), &PackOverlay::new(&files), &tests::any())
            .ok()
            .unwrap();
        let items = Items::for_tests(HashMap::new());
        let enchantments = crate::enchant::tests::sample();
        let ctx = TradeContext {
            items: &items,
            enchantments: &enchantments,
            variant: "minecraft:plains",
            origin: [0.0; 3],
            maps: None,
        };
        let offers = trades.offers_from_set(&ctx, "test:gems", &mut LegacyRandom::new(5));
        assert_eq!(offers.len(), 1);
        assert_eq!(
            (&*offers[0].result.item, offers[0].result.count),
            ("minecraft:diamond", 3)
        );
        assert_eq!(offers[0].base_cost_a.stack.count, 2);
        assert_eq!(offers[0].max_uses, 9);
        assert_eq!(trades.sequence("test:gems").as_deref(), Some("test:gems"));
    }

    /// A bad trade or set refuses the whole load, every bad file named once.
    #[test]
    fn a_bad_trade_file_refuses_the_load_naming_it() {
        let root = empty_root();
        let files = pack(&[
            (
                "villager_trade/test:no_result",
                r#"{"wants":{"id":"minecraft:emerald"}}"#,
            ),
            (
                "villager_trade/test:odd_provider",
                r#"{"wants":{"id":"minecraft:emerald"},"gives":{"id":"minecraft:stick"},"xp":"nope"}"#,
            ),
            (
                "villager_trade/test:fine",
                r#"{"wants":{"id":"minecraft:emerald"},"gives":{"id":"minecraft:stick"}}"#,
            ),
            (
                "trade_set/test:dangling",
                r#"{"trades":["test:missing"],"amount":1}"#,
            ),
        ]);
        let error = Trades::load(root.path(), &PackOverlay::new(&files), &tests::any())
            .err()
            .unwrap()
            .to_string();
        assert_eq!(
            error,
            "failed to load world registry definitions:\n\
             minecraft:trade_set:\n  \
             test:dangling: data/test/trade_set/dangling.json: trades: unknown entry test:missing\n\
             minecraft:villager_trade:\n  \
             test:no_result: data/test/villager_trade/no_result.json: gives: missing field\n  \
             test:odd_provider: data/test/villager_trade/odd_provider.json: xp: expected a number or a number provider"
        );
    }
}
