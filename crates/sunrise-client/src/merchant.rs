//! Villager trading: the data-driven `trade_set` / `villager_trade` registries,
//! offer generation (`AbstractVillager.addOffersFromTradeSet` with each
//! set's `RandomSequence`), `MerchantOffer` pricing, demand and stock, and the
//! `VillagerData` level thresholds. The villager entity itself is not part of
//! this module; anything that can trade calls [`Merchant`].
use crate::{
    items::{ItemStack, Items},
    providers::Providers,
};
use sunrise_core::random::{RandomSource, XoroshiroRandom, mix_stafford13, seed_from_hash};
use sunrise_world::loot::{LootData, PackOverlay};
mod offer;
mod trade;
pub use offer::{ItemCost, MerchantOffer};
use serde_json::Value;
use std::{
    collections::{BTreeMap, HashMap},
    path::Path,
};
pub use trade::{Registries, TradeContext, TradeSet, VillagerTrade};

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
    pub providers: &'a Providers,
    /// The server's loot data; a client holds none and makes no offers.
    pub loot: Option<&'a LootData>,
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
        let Some(loot) = env.loot else {
            return Vec::new();
        };
        let ctx = TradeContext::new(
            items,
            env.providers,
            loot,
            self.villager.then_some(self.variant.as_str()),
            self.origin,
            env.maps,
        );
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

/// The trade registries: every entry is checked once, by [`Trades::load`].
pub struct Trades {
    pub professions: std::sync::Arc<crate::mobs::villager::ResolvedProfessions>,
    pub trades: BTreeMap<String, VillagerTrade>,
    /// villager_trade tags, ordered.
    pub tags: HashMap<String, Vec<String>>,
    pub sets: BTreeMap<String, TradeSet>,
    /// potion tags, ordered (`tags/potion`, read by `PotionContents.is`).
    pub potion_tags: HashMap<String, Vec<String>>,
}
/// The `.json` files under `dir` as `minecraft:<path>` ids, through `json_folder` (from the
/// prepared data file when there is one), each with the reason it did not parse.
fn walk(dir: &Path) -> BTreeMap<String, Result<Value, String>> {
    let Ok(folder) = sunrise_world::json_folder::read(dir) else {
        return BTreeMap::new();
    };
    folder
        .files
        .iter()
        .filter(|file| sunrise_world::json_folder::valid_resource_path("minecraft", &file.name))
        .map(|file| {
            let value = serde_json::from_slice(file.bytes().unwrap_or_default())
                .map_err(|error| error.to_string());
            (format!("minecraft:{}", file.name), value)
        })
        .collect()
}
impl Trades {
    /// Load from a resource root; `overlay` (the world's data packs'
    /// content files) merges over it, the way a pack stack layers
    /// (`SimpleJsonResourceReloadListener`, `TagLoader`). An entry the codecs refuse fails
    /// the load, with every refused entry named.
    pub fn load(
        root: &Path,
        overlay: &sunrise_world::loot::PackOverlay,
        items: &Items,
        providers: &Providers,
        loot: &LootData,
    ) -> std::io::Result<Self> {
        let data = root.join("data/minecraft");
        let mut raw_trades = walk(&data.join("villager_trade"));
        let mut raw_sets = walk(&data.join("trade_set"));
        // The packs' trade files: a trade or set's top pack file replaces
        // the game's own (`SimpleJsonResourceReloadListener` sees one
        // resource per id).
        for (id, files) in overlay.kind("villager_trade") {
            raw_trades.insert(
                id.to_owned(),
                serde_json::from_slice(PackOverlay::top(files)).map_err(|error| error.to_string()),
            );
        }
        for (id, files) in overlay.kind("trade_set") {
            raw_sets.insert(
                id.to_owned(),
                serde_json::from_slice(PackOverlay::top(files)).map_err(|error| error.to_string()),
            );
        }
        // Their tags bind through the one tag loader (`TagLoader.load` and `build`).
        let registries = sunrise_world::tag_layers::builtin_ids(root)?;
        let potions = registries.get("potion");
        let tags = sunrise_world::tag_layers::load(root, "villager_trade", overlay, |id| {
            raw_trades.contains_key(id)
        })?;
        let potion_tags = sunrise_world::tag_layers::load(root, "potion", overlay, |id| {
            potions.is_some_and(|ids| ids.contains(id))
        })?;
        let registries = Registries {
            items,
            providers,
            types: sunrise_world::loot::types::Types::capture(),
            predicates: loot.predicates(),
            modifiers: loot.modifiers(),
        };
        let mut refused = Vec::new();
        let mut trades = BTreeMap::new();
        for (id, value) in raw_trades {
            match value.and_then(|value| VillagerTrade::parse(&registries, &value)) {
                Ok(trade) => {
                    trades.insert(id, trade);
                }
                Err(error) => refused.push(format!("villager_trade {id}: {error}")),
            }
        }
        let mut sets = BTreeMap::new();
        for (id, value) in raw_sets {
            match value.and_then(|value| {
                TradeSet::parse(&registries, &|id| trades.contains_key(id), &tags, &value)
            }) {
                Ok(set) => {
                    sets.insert(id, set);
                }
                Err(error) => refused.push(format!("trade_set {id}: {error}")),
            }
        }
        if !refused.is_empty() {
            refused.sort();
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                refused.join("\n"),
            ));
        }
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
    pub fn offers_from_set<R: RandomSource + Clone>(
        &self,
        ctx: &TradeContext<'_>,
        set_id: &str,
        random: &mut R,
    ) -> Vec<MerchantOffer> {
        self.sets
            .get(set_id)
            .map_or_else(Vec::new, |set| set.offers(&self.trades, ctx, random))
    }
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::Arc;

    fn items() -> Items {
        Items::for_tests(HashMap::new())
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
}

#[cfg(test)]
mod trade_tests;
