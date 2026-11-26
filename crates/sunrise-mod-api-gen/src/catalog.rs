//! The hook catalog as typed data: the declaration files under `crates/sunrise-mod-vocab/src/hooks`, read once.
//!
//! The loader here is the only code that reads the declarations. Every generated output
//! (the `Hooks` dispatch, the Host traits, the game's entry points, the rustdoc, the mixin hook
//! names) reads these types.

#[cfg(test)]
mod collect_validation_tests;

use quote::ToTokens;
use serde::Deserialize;
use std::{collections::HashSet, fmt, fs, path::Path};

/// Which side of the connection a hook or helper runs on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    Server,
    Client,
    Both,
}

/// What a hook's listeners may do with its event.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Contract {
    /// Told about a moment; nothing comes back.
    Listen,
    /// May veto it; once cancelled, later listeners run only if they receive cancelled events,
    /// and those may undo it.
    Cancel,
    /// Every listener adds to, changes or removes from one output.
    Collect,
    /// The first listener to answer sets the output.
    Replace,
}

/// The host a hook takes when its receiver does not say which.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HostAccess {
    /// The shared read-only `Host`.
    Read,
    /// A level host, for a receiver that is a level but not `GameLevel`: read-only on `&self`,
    /// with the random host on `&mut self`.
    Level,
    /// A mutable random level on the server and a read-only level on the client.
    LevelRandomSide,
    /// A hit's host: a level host that can also play level sounds and draw from the
    /// random of the entities the hit lends (`HitHost`). Server hooks only.
    Hit,
}

/// A hook with a restricted phase context instead of a game or level host.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PhaseContext {
    Registration,
    DataLoad,
    /// A hook fired inside a menu, recipe or player-list loop of one side.
    Loop,
    /// A hook fired while a feature generates, on a worldgen worker or the server thread.
    Worldgen,
    /// A chunk disk job, with no live world authority.
    ChunkDisk,
    /// A configuration registration or loading hook.
    Config,
    /// A server or shared data-reload hook.
    Reload,
    /// A client resource-reload hook.
    ClientReload,
    /// The client reload-listener registration hook (`add_client_reload_listeners`).
    ClientReloadListener,
    /// The client setup hook after initial resources load.
    ClientSetup,
    /// Initial client configuration, with only the join target available.
    ClientIdentity,
    /// Repository discovery before any world is opened.
    PackDiscovery,
    /// An item ability check from gameplay (`Host` + tags) or a loot predicate (tags + `LootParamsView`).
    ItemAbility,
}

/// How a game hook borrows its receiver. Free dispatchers have no game receiver.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Receiver {
    Read,
    #[default]
    Write,
    Associated,
}

impl Receiver {
    pub(super) fn mutability(self) -> Option<bool> {
        match self {
            Self::Read => Some(false),
            Self::Write => Some(true),
            Self::Associated => None,
        }
    }
}

/// How a game target calls generated dispatch. This never changes the listener event.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DispatchStyle {
    /// The target takes the generated engine carrier.
    #[default]
    Carrier,
    /// The target already owns the converted values and takes the vocabulary carrier.
    ApiCarrier,
    /// The target takes individual engine parameters.
    Flat,
    /// The target owns the whole crossing and calls the vocabulary dispatcher itself.
    Direct,
}

pub(super) const EFFECT_TICK_TARGET: &str = "mod_api::parts::effects::dispatch_mob_effect_tick";

/// The kind of thing whose Parts a scoped hook calls.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PartKind {
    Block,
    BlockEntity,
    Item,
    Menu,
    Effect,
    Fluid,
    Entity,
}

/// A scoped hook: a Part method, called on the Parts attached to what `key` names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PartScope {
    pub kind: PartKind,
    /// The hook argument naming the thing whose Parts are called.
    pub key: String,
}

/// The names a hook has in other mod APIs, for the rustdoc and for finding gaps.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Counterparts {
    pub neoforge: Vec<String>,
    pub fabric: Vec<String>,
    pub paper: Vec<String>,
}

/// Count admission for stack-list outputs. Trimming is deferred to placement.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum StackCount {
    Trim,
}

/// How a collector exposes its append-only output.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RegistrationAppend {
    /// Generate an event method that stages one entry.
    Register,
    /// The vocabulary crate supplies the event methods in an inherent impl.
    Custom,
    /// The vocabulary crate supplies attributed append-only methods in an inherent impl;
    /// dispatch sets `pub(super) mod_id: &'static str` on the event before each listener.
    Attributed,
}

/// When an individual listener gets its own server journal.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ListenerTransaction {
    Always,
    WhenOpen,
}

/// A property of one hook argument (its event field), spelled as a bare attribute on the
/// parameter in the declaration: `#[checkpoint] registration: &mut T`.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum FieldMark {
    /// The field's type has `checkpoint()` and `rollback(saved)`: a failing listener's writes are
    /// undone through them, not by copying the field.
    Checkpoint,
    /// A mob registrar the owning sink publishes: a live callback surface, checkpointed like
    /// [`FieldMark::Checkpoint`] and never cloned.
    Registrar,
    /// Only the tail of the field's vector is writable: a failing listener's writes are undone by
    /// truncating to the saved length, and earlier entries are never cloned.
    AppendOnly,
    /// The field is `pub(super)` on the event: the vocabulary crate supplies the methods mods use.
    Sealed,
    /// The `&mut bool` a cancellable collect hook's listener returning `Flow::Cancel` sets: the
    /// event's `cancelled` is read from and written to it.
    Veto,
}

/// One hook point: a moment the game tells mods about.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hook {
    pub name: String,
    /// The rustdoc of its trait method.
    pub doc: String,
    /// The prose of `docs/modding/src/reference/hook-notes.md` for this hook, heading included.
    pub notes: Option<String>,
    pub side: Side,
    /// The game function that fires it.
    pub target: String,
    pub contract: Contract,
    /// The event field a cancel, collect or replace hook writes; `None` for a listener.
    pub out: Option<String>,
    /// A replace hook whose output also names the mod that answered, or a collect hook whose
    /// entries each name the mod that pushed it.
    pub answered_by_mod: bool,
    /// A listener about one mod's own things: the event field naming that mod, whose
    /// subscription alone is told.
    pub owner: Option<String>,
    /// Hide the output vector of a collector behind append-only methods.
    pub registration_append: Option<RegistrationAppend>,
    /// Mutable registrar field, or `host` for a direct listener whose owner journals its writes.
    pub staged_surface: Option<String>,
    /// The inert answer for a disabled content owner's subscribed block Part: Rust statements
    /// setting the answer, or `signal` to report engine inactivity separately from listener output.
    pub inert: Option<String>,
    /// A global cancel hook's per-listener check of the outputs it wrote: a path to
    /// `fn(&accepted, ..., &proposed, ...) -> Result<(), &'static str>` taking each set of
    /// vector/scalar outputs in declaration order and naming the first refused one. A refused
    /// result, including its cancellation, rolls back; later listeners still run.
    pub output_validator: Option<String>,
    pub scope: Option<PartScope>,
    /// Additional Part trait this global hook also dispatches to (same `HookId` and event).
    pub part: Option<PartKind>,
    pub host: Option<HostAccess>,
    pub context: Option<PhaseContext>,
    pub counterparts: Counterparts,
    /// The hook's contract version.
    pub version: u64,
    /// Whether the NeoForge counterpart event is cancellable, written by the
    /// stamper from the counterpart's javadoc; documentation metadata, not the
    /// contract (a hook that listens can still name a cancellable event).
    pub cancellable: Option<bool>,
    /// Dispatch parameters (name and vocabulary type in order), apart from the Host/phase context.
    pub call: Vec<(String, String)>,
    /// The marks the declaration puts on its `call` arguments, as (argument, mark) in order.
    pub marks: Vec<(String, FieldMark)>,
    pub receiver: Receiver,
    pub dispatch: DispatchStyle,
    /// The engine passes its tick queue to the level host, not to the listener.
    pub engine_ticks: bool,
    /// Whether dispatch signals an inactive content owner to the engine.
    pub engine_inert: bool,
    /// Admission policy for the mutable stack-list output; placement owns trimming.
    pub stack_count: Option<StackCount>,
    /// Rebuild a listener event from its original inputs for every subscriber.
    pub event_per_listener: bool,
    /// Undo a failing listener's writes before the dispatcher contains its unwind.
    pub listener_transaction: Option<ListenerTransaction>,
    /// A setter callback skips its own reentry. A fault quarantines that subscriber without
    /// aborting an enclosing action that called the setter.
    pub independent_listener: bool,
    /// A movement hook of a body a client controls (a player, or a vehicle a player is driving):
    /// its dispatch function takes a `client_controlled` flag and skips a `side = "server"` mod's
    /// listener when it is set.
    pub client_controlled_side_filter: bool,
    /// The dispatch function has a `_for` form that takes an `allow` filter over the mod ids it
    /// calls, beside the form that calls every subscriber.
    pub filtered_subscribers: bool,
    /// A scoped hook that calls the one Part the engine selects by a `(usize, usize)` slot parameter: its dispatch takes `__part_slot` and returns `Result<(), ()>`.
    pub single_part_slot: bool,
    /// A scoped replace hook whose dispatch returns the `(usize, usize)` slot of the Part that answered.
    pub returns_part_slot: bool,
    /// A hook whose dispatch takes a `panicked: &mut bool` that a listener's panic sets, and whose Part call runs in a transaction of the event's subject (a quick move).
    pub panic_signal: bool,
    /// A global hook whose dispatch takes the engine's consume-effect binding, calls it per listener and returns whether it ran.
    pub consume_effect_binding: bool,
    /// An effect tick hook (`EFFECT_TICK_TARGET`) whose declared arguments travel in a call carrier, with an action-only `tick_count` engine parameter.
    pub carrier_call: bool,
    /// An answered collect hook whose output is one `&mut dyn FnMut(Answered<T>)` sink: dispatch returns the single answer, and each mod is isolated from the others.
    pub answer_sink: bool,
    /// An answered collect hook whose output is the checked declaration sink of a registration (`blocks`, `items`).
    pub declaration_sink: bool,
    /// The engine owns the hook's value conversions: dispatch does not run the per-output admission of the checked crossing.
    pub unchecked_crossing: bool,
    /// The hook's two stack outputs are one proposal (swapping hands): admitted together or both refused.
    pub paired_hands: bool,
    /// A scoped hook whose registrar argument is told the owning Part before each call.
    pub registrar_owner: bool,
    /// The native method hands the listener a host that does not roll container loot.
    pub without_container_loot: bool,
    /// A block-scoped collect hook whose effects are staged per Part in the engine's inside-effects sink; its event is built per Part.
    pub staged_inside_effects: bool,
    /// A listener's panic fails only that invocation: the mod's callback for the hook is not disabled.
    pub invoke_without_disabling: bool,
    /// After each listener the tooltip payloads it left in the event's elements are retained for the client's tooltip components.
    pub retain_tooltip_payloads: bool,
    /// A both-side hook whose server-side listener writes are one journal; the client side's listener runs as it is.
    pub server_journal: bool,
    /// A scoped menu hook whose Parts each run isolated, with their own placement output.
    pub isolated_menu_place: bool,
    /// A scoped replace hook whose Part answer is a tooltip image kept by the client; a faulty registration is poisoned alone.
    pub retained_tooltip_image: bool,
    /// A cancel hook whose output is set when a listener panics, so the game's default does not run after a failure that may have committed edits.
    pub panic_blocks_default: bool,
    /// A scoped listen hook whose Parts may only refuse: a refusal by one Part is not turned back by a later one.
    pub refusals_stand: bool,
}

/// A drawing surface of the game's that drawing hooks get as a trait object (the catalog's
/// `draw_contexts`): a hook argument of the surface's type is the trait object, declared in
/// `host/draw.rs`, in the hook's event.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct DrawContext {
    /// The game's type (`crate::hud::HudBatch`).
    pub surface: String,
    /// The trait mods draw through.
    #[serde(rename = "trait")]
    pub trait_name: String,
}

/// Why the catalog was refused.
#[derive(Debug, PartialEq, Eq)]
pub enum CatalogError {
    Read { path: String, error: String },
    Declaration { path: String, error: String },
    NamelessHook,
    DuplicateHook(String),
    InvalidHook { hook: String, error: String },
    MissingDoc(String),
    Counterpart { hook: String, key: &'static str },
    InvalidContract(String),
    AnsweredNeedsGlobalOutput(String),
    OwnerNeedsGlobalListener(String),
    ScopeNeedsKey(String),
    NoHooks,
}

impl fmt::Display for CatalogError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Read { path, error } => write!(f, "{path}: {error}"),
            Self::Declaration { path, error } => write!(f, "{path}: {error}"),
            Self::NamelessHook => f.write_str("hook name missing"),
            Self::DuplicateHook(name) => write!(f, "duplicate hook {name}"),
            Self::InvalidHook { hook, error } => write!(f, "hook {hook}: {error}"),
            Self::MissingDoc(name) => write!(
                f,
                "hook {name}: doc missing: add `///` lines, the rustdoc of its trait method"
            ),
            Self::Counterpart { hook, key } => {
                write!(f, "hook {hook}: {key} must be a string or list of strings")
            }
            Self::InvalidContract(name) => write!(f, "invalid contract for {name}"),
            Self::AnsweredNeedsGlobalOutput(name) => {
                write!(
                    f,
                    "{name}: answered_by needs a global replace or collect hook"
                )
            }
            Self::OwnerNeedsGlobalListener(name) => {
                write!(f, "{name}: owner needs a global listener")
            }
            Self::ScopeNeedsKey(name) => write!(f, "{name} needs both scope and key, or neither"),
            Self::NoHooks => f.write_str("no native hooks"),
        }
    }
}

impl std::error::Error for CatalogError {}

impl From<CatalogError> for String {
    fn from(error: CatalogError) -> Self {
        error.to_string()
    }
}

/// A counterpart name or a list of them.
#[derive(Deserialize)]
#[serde(untagged)]
enum Names {
    One(String),
    Many(Vec<String>),
}

fn counterparts(
    hook: &str,
    key: &'static str,
    names: Option<serde_json::Value>,
) -> Result<Vec<String>, CatalogError> {
    let invalid = || CatalogError::Counterpart {
        hook: hook.to_owned(),
        key,
    };
    match names {
        None => Ok(Vec::new()),
        Some(value) => match serde_json::from_value(value).map_err(|_| invalid())? {
            Names::One(name) => Ok(vec![name]),
            Names::Many(names) => Ok(names),
        },
    }
}

/// A hook entry as the JSON spells it.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct HookEntry {
    #[serde(rename = "name")]
    _name: String,
    doc: Option<String>,
    notes: Option<String>,
    side: Side,
    target: String,
    mod_api: ModApiEntry,
    version: Option<u64>,
    cancellable: Option<bool>,
    host: Option<HostAccess>,
    context: Option<PhaseContext>,
    #[serde(default)]
    call: Vec<(String, String)>,
    #[serde(default)]
    marks: Vec<(String, FieldMark)>,
    #[serde(default)]
    receiver: Receiver,
    #[serde(default)]
    dispatch: DispatchStyle,
    #[serde(default)]
    engine: Vec<(String, String)>,
    stack_count: Option<StackCount>,
    #[serde(default)]
    event_per_listener: bool,
    listener_transaction: Option<ListenerTransaction>,
    #[serde(default)]
    independent_listener: bool,
    #[serde(default)]
    client_controlled_side_filter: bool,
    #[serde(default)]
    filtered_subscribers: bool,
    #[serde(default)]
    single_part_slot: bool,
    #[serde(default)]
    returns_part_slot: bool,
    #[serde(default)]
    panic_signal: bool,
    #[serde(default)]
    consume_effect_binding: bool,
    #[serde(default)]
    carrier_call: bool,
    #[serde(default)]
    answer_sink: bool,
    #[serde(default)]
    declaration_sink: bool,
    #[serde(default)]
    unchecked_crossing: bool,
    #[serde(default)]
    paired_hands: bool,
    #[serde(default)]
    registrar_owner: bool,
    #[serde(default)]
    without_container_loot: bool,
    #[serde(default)]
    staged_inside_effects: bool,
    #[serde(default)]
    invoke_without_disabling: bool,
    #[serde(default)]
    retain_tooltip_payloads: bool,
    #[serde(default)]
    server_journal: bool,
    #[serde(default)]
    isolated_menu_place: bool,
    #[serde(default)]
    retained_tooltip_image: bool,
    #[serde(default)]
    panic_blocks_default: bool,
    #[serde(default)]
    refusals_stand: bool,
    inert: Option<String>,
    neoforge: Option<serde_json::Value>,
    fabric: Option<serde_json::Value>,
    paper: Option<serde_json::Value>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ModApiEntry {
    contract: Contract,
    out: Option<String>,
    scope: Option<PartKind>,
    key: Option<String>,
    part: Option<PartKind>,
    answered_by: Option<AnsweredBy>,
    owner: Option<String>,
    registration_append: Option<RegistrationAppend>,
    staged_surface: Option<String>,
    output_validator: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum AnsweredBy {
    Mod,
}

impl Hook {
    /// Whether the declaration puts `mark` on the argument `field`.
    pub fn marked(&self, field: &str, mark: FieldMark) -> bool {
        self.marks
            .iter()
            .any(|(marked, found)| marked == field && *found == mark)
    }

    /// The argument the declaration puts `mark` on, for a mark only one argument carries.
    pub fn marked_field(&self, mark: FieldMark) -> Option<&str> {
        self.marks
            .iter()
            .find_map(|(field, found)| (*found == mark).then_some(field.as_str()))
    }

    fn parse(value: serde_json::Value) -> Result<Self, CatalogError> {
        let name = value
            .get("name")
            .and_then(serde_json::Value::as_str)
            .ok_or(CatalogError::NamelessHook)?
            .to_owned();
        let entry: HookEntry =
            serde_json::from_value(value).map_err(|error| CatalogError::InvalidHook {
                hook: name.clone(),
                error: error.to_string(),
            })?;
        let doc = entry
            .doc
            .filter(|doc| !doc.trim().is_empty())
            .ok_or_else(|| CatalogError::MissingDoc(name.clone()))?;
        let api = entry.mod_api;
        let scope = match (api.scope, api.key) {
            (None, None) => None,
            (Some(kind), Some(key)) => Some(PartScope { kind, key }),
            _ => return Err(CatalogError::ScopeNeedsKey(name)),
        };
        if let Some(part_kind) = api.part {
            if part_kind != PartKind::Item {
                let kind_name = match part_kind {
                    PartKind::Block => "block",
                    PartKind::BlockEntity => "block_entity",
                    PartKind::Item => "item",
                    PartKind::Menu => "menu",
                    PartKind::Effect => "effect",
                    PartKind::Fluid => "fluid",
                    PartKind::Entity => "entity",
                };
                return Err(CatalogError::InvalidHook {
                    hook: name,
                    error: format!(
                        "part = \"{kind_name}\" is not supported; only part = \"item\" is implemented"
                    ),
                });
            }
            if scope.is_some()
                || api.contract != Contract::Cancel
                || api.answered_by.is_some()
                || api.owner.is_some()
                || api.output_validator.is_some()
                || entry.context.is_some()
                || entry.event_per_listener
                || entry.independent_listener
            {
                return Err(CatalogError::InvalidHook {
                    hook: name,
                    error:
                        "part requires a plain global cancel hook without scope or phase context"
                            .into(),
                });
            }
        }
        if entry.client_controlled_side_filter
            && (api.contract != Contract::Cancel
                || scope.is_some()
                || api.owner.is_some()
                || api.part.is_some()
                || entry.filtered_subscribers)
        {
            return Err(CatalogError::InvalidHook {
                hook: name,
                error: "client_controlled_side_filter requires a plain global cancel hook".into(),
            });
        }
        if entry.filtered_subscribers
            && (api.contract != Contract::Listen
                || scope.is_some()
                || api.owner.is_some()
                || entry.independent_listener)
        {
            return Err(CatalogError::InvalidHook {
                hook: name,
                error: "filtered_subscribers requires a plain global listen hook".into(),
            });
        }
        if matches!(
            (api.contract, &api.out),
            (Contract::Listen, Some(_))
                | (
                    Contract::Cancel | Contract::Collect | Contract::Replace,
                    None
                )
        ) {
            return Err(CatalogError::InvalidContract(name));
        }
        if let Some(inert) = &entry.inert
            && (!scope
                .as_ref()
                .is_some_and(|scope| scope.kind == PartKind::Block)
                || !matches!(api.contract, Contract::Cancel | Contract::Replace)
                || (inert != "signal"
                    && syn::parse_str::<syn::Block>(&format!("{{ {inert} }}")).is_err()))
        {
            return Err(CatalogError::InvalidHook {
                hook: name,
                error:
                    "inert requires a block-scoped cancel/replace hook and Rust statements or `signal`"
                        .into(),
            });
        }
        if entry.stack_count.is_some() {
            if api.contract != Contract::Collect || api.out.is_none() || api.answered_by.is_some() {
                return Err(CatalogError::InvalidHook {
                    hook: name,
                    error: "stack_count requires a mutable Vec<ItemStack> collect output".into(),
                });
            }
            let output = entry
                .call
                .iter()
                .find(|(parameter, _)| Some(parameter) == api.out.as_ref())
                .and_then(|(_, ty)| syn::parse_str::<syn::Type>(ty).ok());
            validate_stack_count_output(&name, output.as_ref())?;
        }
        let effect = scope
            .as_ref()
            .is_some_and(|scope| scope.kind == PartKind::Effect);
        let is_effect_tick = entry.target == EFFECT_TICK_TARGET;
        if is_effect_tick != effect && (is_effect_tick || entry.carrier_call) {
            return Err(CatalogError::InvalidHook {
                hook: name,
                error: format!(
                    "effect tick hooks are effect-scoped hooks that target {EFFECT_TICK_TARGET}"
                ),
            });
        }
        if entry.carrier_call && !is_effect_tick {
            return Err(CatalogError::InvalidHook {
                hook: name,
                error: format!("carrier_call requires the target {EFFECT_TICK_TARGET}"),
            });
        }
        if (entry.answer_sink || entry.declaration_sink)
            && (api.contract != Contract::Collect || api.answered_by.is_none() || scope.is_some())
        {
            return Err(CatalogError::InvalidHook {
                hook: name,
                error: "answer_sink and declaration_sink require a global answered collect hook"
                    .into(),
            });
        }
        let mut engine_ticks = false;
        let mut engine_inert = false;
        let mut effect_factory = false;
        let mut effect_count = false;
        for (param, ty) in &entry.engine {
            match (param.as_str(), ty.as_str()) {
                ("ticks", "& mut Ticks") if !is_effect_tick => engine_ticks = true,
                ("inert", "& mut bool") if !is_effect_tick => engine_inert = true,
                ("tick_count", "i32") if entry.carrier_call && is_effect_tick => {
                    effect_count = true
                }
                ("make_call", "impl FnOnce (EffectKey , i32) -> ApplyEffectTickCall < '_ >")
                    if is_effect_tick =>
                {
                    effect_factory = true
                }
                _ => {
                    return Err(CatalogError::InvalidHook {
                        hook: name,
                        error: format!("unsupported #[engine] parameter: {param}: {ty}"),
                    });
                }
            }
        }
        if engine_inert != (entry.inert.as_deref() == Some("signal")) {
            return Err(CatalogError::InvalidHook {
                hook: name,
                error: "inert = \"signal\" requires #[engine] inert: &mut bool and vice versa"
                    .into(),
            });
        }
        if is_effect_tick && (!effect_factory || effect_count != entry.carrier_call) {
            return Err(CatalogError::InvalidHook {
                hook: name,
                error:
                    "effect dispatch requires the engine-only factory and an action-only tick count"
                        .into(),
            });
        }
        let answered_by_mod = api.answered_by.is_some();
        if answered_by_mod
            && (!matches!(api.contract, Contract::Replace | Contract::Collect) || scope.is_some())
        {
            return Err(CatalogError::AnsweredNeedsGlobalOutput(name));
        }
        if api.owner.is_some() && (api.contract != Contract::Listen || scope.is_some()) {
            return Err(CatalogError::OwnerNeedsGlobalListener(name));
        }
        if let Some(field) = &api.staged_surface
            && (api.contract != Contract::Listen
                || api.owner.as_ref() == Some(field)
                || scope.as_ref().is_some_and(|scope| scope.key == *field))
        {
            return Err(CatalogError::InvalidHook {
                hook: name,
                error:
                    "staged_surface requires a listener and cannot be its owner filter or Part key"
                        .into(),
            });
        }
        if api.registration_append == Some(RegistrationAppend::Attributed)
            && (api.contract != Contract::Collect || scope.is_some() || answered_by_mod)
        {
            return Err(CatalogError::InvalidHook {
                hook: name.clone(),
                error:
                    "registration_append = \"attributed\" requires a global non-answered collect hook"
                        .into(),
            });
        }
        if let Some(validator) = &api.output_validator
            && (!matches!(api.contract, Contract::Cancel | Contract::Listen)
                || scope.is_some()
                || entry.event_per_listener
                || (api.contract == Contract::Listen
                    && (api.staged_surface.is_some()
                        || api.owner.is_some()
                        || entry.context.is_some()))
                || syn::parse_str::<syn::Path>(validator).is_err())
        {
            return Err(CatalogError::InvalidHook {
                hook: name.clone(),
                error: "output_validator is a path on a global cancel or plain global listen hook with shared outputs"
                    .into(),
            });
        }
        for (field, mark) in &entry.marks {
            let error = if !entry.call.iter().any(|(argument, _)| argument == field) {
                Some(format!("{mark:?} marks {field}, which is not an argument"))
            } else if entry
                .marks
                .iter()
                .any(|(other, found)| other == field && *found == FieldMark::Registrar)
                && *mark == FieldMark::Checkpoint
            {
                Some(format!("{field} is a registrar or a checkpoint, not both"))
            } else if *mark == FieldMark::Veto
                && (api.contract != Contract::Collect
                    || entry.cancellable != Some(true)
                    || entry
                        .marks
                        .iter()
                        .filter(|(_, found)| *found == FieldMark::Veto)
                        .count()
                        > 1)
            {
                Some("one Veto argument needs a collect hook with a cancellable counterpart".into())
            } else {
                None
            };
            if let Some(error) = error {
                return Err(CatalogError::InvalidHook { hook: name, error });
            }
        }
        let counterparts = Counterparts {
            neoforge: counterparts(&name, "neoforge", entry.neoforge)?,
            fabric: counterparts(&name, "fabric", entry.fabric)?,
            paper: counterparts(&name, "paper", entry.paper)?,
        };
        Ok(Self {
            name,
            doc,
            notes: entry.notes,
            side: entry.side,
            target: entry.target,
            contract: api.contract,
            out: api.out,
            answered_by_mod,
            owner: api.owner,
            registration_append: api.registration_append,
            staged_surface: api.staged_surface,
            inert: entry.inert,
            output_validator: api.output_validator,
            scope,
            part: api.part,
            host: entry.host,
            context: entry.context,
            counterparts,
            version: entry.version.unwrap_or(1),
            cancellable: entry.cancellable,
            call: entry.call,
            marks: entry.marks,
            receiver: entry.receiver,
            dispatch: entry.dispatch,
            engine_ticks,
            engine_inert,
            stack_count: entry.stack_count,
            event_per_listener: entry.event_per_listener,
            listener_transaction: entry.listener_transaction,
            independent_listener: entry.independent_listener,
            client_controlled_side_filter: entry.client_controlled_side_filter,
            filtered_subscribers: entry.filtered_subscribers,
            single_part_slot: entry.single_part_slot,
            returns_part_slot: entry.returns_part_slot,
            panic_signal: entry.panic_signal,
            consume_effect_binding: entry.consume_effect_binding,
            carrier_call: entry.carrier_call,
            answer_sink: entry.answer_sink,
            declaration_sink: entry.declaration_sink,
            unchecked_crossing: entry.unchecked_crossing,
            paired_hands: entry.paired_hands,
            registrar_owner: entry.registrar_owner,
            without_container_loot: entry.without_container_loot,
            staged_inside_effects: entry.staged_inside_effects,
            invoke_without_disabling: entry.invoke_without_disabling,
            retain_tooltip_payloads: entry.retain_tooltip_payloads,
            server_journal: entry.server_journal,
            isolated_menu_place: entry.isolated_menu_place,
            retained_tooltip_image: entry.retained_tooltip_image,
            panic_blocks_default: entry.panic_blocks_default,
            refusals_stand: entry.refusals_stand,
        })
    }
}

/// Validate a declared or resolved native output at the catalog boundary.
pub(crate) fn validate_stack_count_output(
    name: &str,
    output: Option<&syn::Type>,
) -> Result<(), CatalogError> {
    let valid = (|| {
        let syn::Type::Reference(reference) = output? else {
            return None;
        };
        reference.mutability?;
        let syn::Type::Path(path) = &*reference.elem else {
            return None;
        };
        let vec = path.path.segments.last()?;
        if vec.ident != "Vec" {
            return None;
        }
        let syn::PathArguments::AngleBracketed(args) = &vec.arguments else {
            return None;
        };
        if args.args.len() != 1 {
            return None;
        }
        let syn::GenericArgument::Type(syn::Type::Path(item)) = args.args.first()? else {
            return None;
        };
        (item.path.segments.last()?.ident == "ItemStack").then_some(())
    })()
    .is_some();
    if valid {
        Ok(())
    } else {
        Err(CatalogError::InvalidHook {
            hook: name.into(),
            error: "stack_count requires a mutable Vec<ItemStack> collect output".into(),
        })
    }
}

/// Everything the generator reads from the catalog.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Catalog {
    /// In declaration order: files by name, each file's declarations in order.
    pub hooks: Vec<Hook>,
    pub draw_contexts: Vec<DrawContext>,
    /// Prose that belongs to no one hook, from the `Notes` trait's `#[notes]`.
    pub general_notes: Option<String>,
}

/// Where the declarations live, relative to the checkout root.
pub const DECLARATIONS: &str = "crates/sunrise-mod-vocab/src/hooks";

/// The default binding for a game hook in the same-named `native_hooks` module.
fn default_target(name: &str, area: &str) -> String {
    format!("sunrise_client::game::native_hooks::{area}::Game<'_>::native_{name}")
}

/// An attribute argument as the entry structs read it.
fn argument(expr: &syn::Expr) -> Result<serde_json::Value, String> {
    use serde_json::Value;
    match expr {
        syn::Expr::Lit(syn::ExprLit { lit, .. }) => match lit {
            syn::Lit::Str(text) => Ok(Value::String(text.value())),
            syn::Lit::Bool(flag) => Ok(Value::Bool(flag.value)),
            syn::Lit::Int(number) => number
                .base10_parse::<u64>()
                .map(Value::from)
                .map_err(|e| e.to_string()),
            _ => Err("expected a string, a bool or an integer".into()),
        },
        syn::Expr::Array(array) => array.elems.iter().map(argument).collect(),
        _ => Err("expected a literal or an array of literals".into()),
    }
}

/// The `key = value` arguments of the attribute named `attribute` on a declaration, as the JSON
/// object the entry structs deserialize; `None` when it carries no such attribute.
fn arguments(
    attrs: &[syn::Attribute],
    attribute: &str,
) -> Result<Option<serde_json::Map<String, serde_json::Value>>, String> {
    let Some(attr) = attrs.iter().find(|a| a.path().is_ident(attribute)) else {
        return Ok(None);
    };
    let mut map = serde_json::Map::new();
    attr.parse_nested_meta(|meta| {
        let key = meta
            .path
            .get_ident()
            .ok_or_else(|| meta.error("expected a key"))?
            .to_string();
        let value = argument(&meta.value()?.parse()?).map_err(|e| meta.error(e))?;
        if map.contains_key(&key) {
            return Err(meta.error(format!("duplicate key {key}")));
        }
        map.insert(key, value);
        Ok(())
    })
    .map_err(|e| e.to_string())?;
    Ok(Some(map))
}

/// The `#[name = "..."]` string attributes on a declaration, in order, joined by a blank line.
fn string_attribute(attrs: &[syn::Attribute], name: &str) -> Result<Option<String>, String> {
    let mut values = Vec::new();
    for attr in attrs.iter().filter(|a| a.path().is_ident(name)) {
        let syn::Meta::NameValue(syn::MetaNameValue {
            value:
                syn::Expr::Lit(syn::ExprLit {
                    lit: syn::Lit::Str(text),
                    ..
                }),
            ..
        }) = &attr.meta
        else {
            return Err(format!("#[{name}] takes a string"));
        };
        values.push(text.value());
    }
    Ok((!values.is_empty()).then(|| values.join("\n\n")))
}

/// The rustdoc of a declaration: its `///` lines, one leading space off each, joined by newlines.
fn doc(attrs: &[syn::Attribute]) -> Option<String> {
    let lines: Vec<String> = attrs
        .iter()
        .filter_map(|attr| match &attr.meta {
            syn::Meta::NameValue(syn::MetaNameValue {
                path,
                value:
                    syn::Expr::Lit(syn::ExprLit {
                        lit: syn::Lit::Str(text),
                        ..
                    }),
                ..
            }) if path.is_ident("doc") => {
                let text = text.value();
                Some(text.strip_prefix(' ').unwrap_or(&text).to_owned())
            }
            _ => None,
        })
        .collect();
    (!lines.is_empty()).then(|| lines.join("\n"))
}

/// The declarations of the three kinds the files hold, as entry objects in file order.
#[derive(Default)]
struct Declared {
    hooks: Vec<serde_json::Value>,
    draw_contexts: Vec<serde_json::Value>,
    general_notes: Vec<String>,
}

impl Declared {
    /// Reads one declaration file: its `Hooks`, `DrawContexts` and `Notes` traits.
    fn read(&mut self, path: &str, text: &str) -> Result<(), CatalogError> {
        let invalid = |error: String| CatalogError::Declaration {
            path: path.to_owned(),
            error,
        };
        let area = Path::new(path)
            .file_stem()
            .and_then(|name| name.to_str())
            .ok_or_else(|| invalid("declaration file has no area name".into()))?;
        let file = syn::parse_file(text).map_err(|e| invalid(e.to_string()))?;
        for item in file.items {
            let syn::Item::Trait(declarations) = item else {
                continue;
            };
            let kind = declarations.ident.to_string();
            if kind == "Helpers" {
                return Err(invalid(
                    "helpers are hand-written host traits now: declare the method in `crates/sunrise-mod-vocab/src/host/<area>.rs`"
                        .into(),
                ));
            }
            for member in declarations.items {
                let syn::TraitItem::Fn(function) = member else {
                    return Err(invalid(format!(
                        "{kind} holds only declarations: fn name();"
                    )));
                };
                let name = function.sig.ident.to_string();
                if kind == "Notes" {
                    if let Some(notes) = string_attribute(&function.attrs, "notes")
                        .map_err(|e| invalid(format!("{name}: {e}")))?
                    {
                        self.general_notes.push(notes);
                    }
                    continue;
                }
                let attribute = match kind.as_str() {
                    "Hooks" => "hook",
                    "DrawContexts" => "draw_context",
                    _ => continue,
                };
                let mut entry = arguments(&function.attrs, attribute)
                    .map_err(|e| invalid(format!("{name}: {e}")))?
                    .ok_or_else(|| {
                        invalid(format!("{name}: needs a #[{attribute}(...)] attribute"))
                    })?;
                entry
                    .entry("target")
                    .or_insert_with(|| default_target(&name, area).into());
                if let Some(notes) = string_attribute(&function.attrs, "notes")
                    .map_err(|e| invalid(format!("{name}: {e}")))?
                {
                    entry.insert("notes".into(), notes.into());
                }
                match kind.as_str() {
                    "Hooks" => {
                        entry.insert("name".into(), name.clone().into());
                        let mut call = Vec::new();
                        let mut engine = Vec::new();
                        let mut marks = Vec::new();
                        let mut names = HashSet::new();
                        for input in &function.sig.inputs {
                            let syn::FnArg::Typed(input) = input else {
                                return Err(invalid(format!(
                                    "{name}: a declaration has no receiver"
                                )));
                            };
                            let syn::Pat::Ident(pat) = &*input.pat else {
                                return Err(invalid(format!("{name}: expected a named parameter")));
                            };
                            if pat.by_ref.is_some()
                                || pat.mutability.is_some()
                                || pat.subpat.is_some()
                                || !names.insert(&pat.ident)
                            {
                                return Err(invalid(format!(
                                    "{name}: expected a unique parameter name"
                                )));
                            }
                            let mut engine_only = false;
                            let mut marked = Vec::new();
                            for attr in &input.attrs {
                                let Some(mark) = attr
                                    .meta
                                    .path()
                                    .get_ident()
                                    .filter(|_| matches!(attr.meta, syn::Meta::Path(_)))
                                else {
                                    return Err(invalid(format!(
                                        "{name}: a parameter takes only bare attributes such as #[engine] or #[sealed]"
                                    )));
                                };
                                if mark == "engine" {
                                    engine_only = true;
                                } else {
                                    marked.push(mark.to_string());
                                }
                            }
                            if engine_only && !marked.is_empty() {
                                return Err(invalid(format!(
                                    "{name}: an #[engine] parameter takes no other attribute"
                                )));
                            }
                            marks.extend(
                                marked
                                    .into_iter()
                                    .map(|mark| serde_json::json!([pat.ident.to_string(), mark])),
                            );
                            let params = if engine_only { &mut engine } else { &mut call };
                            params.push(serde_json::json!([
                                pat.ident.to_string(),
                                input.ty.to_token_stream().to_string()
                            ]));
                        }
                        entry.insert("call".into(), call.into());
                        entry.insert("engine".into(), engine.into());
                        entry.insert("marks".into(), marks.into());
                        if let Some(doc) = doc(&function.attrs) {
                            entry.insert("doc".into(), doc.into());
                        }
                        // The contract's arguments are the entry's `mod_api` object.
                        let mut api = serde_json::Map::new();
                        for key in [
                            "contract",
                            "out",
                            "scope",
                            "key",
                            "part",
                            "answered_by",
                            "owner",
                            "registration_append",
                            "staged_surface",
                            "output_validator",
                        ] {
                            if let Some(value) = entry.remove(key) {
                                api.insert(key.into(), value);
                            }
                        }
                        entry.insert("mod_api".into(), api.into());
                        self.hooks.push(entry.into());
                    }
                    _ => {
                        entry.remove("target");
                        if let Some(trait_name) = entry.remove("name") {
                            entry.insert("trait".into(), trait_name);
                        }
                        self.draw_contexts.push(entry.into());
                    }
                }
            }
        }
        Ok(())
    }
}

impl Catalog {
    /// The catalog of the checkout at `root`: every file of the declarations directory, sorted by
    /// name, so the order never depends on a list a PR edits.
    pub fn load(root: &Path) -> Result<Self, CatalogError> {
        let read_error = |path: &Path, error: String| CatalogError::Read {
            path: path.display().to_string(),
            error,
        };
        let dir = root.join(DECLARATIONS);
        let modules =
            sunrise_game_discovery::module_files(&dir).map_err(|error| read_error(&dir, error))?;
        let files = modules
            .iter()
            .map(|module| {
                let path = dir.join(format!("{module}.rs"));
                let text =
                    fs::read_to_string(&path).map_err(|e| read_error(&path, e.to_string()))?;
                Ok((path.display().to_string(), text))
            })
            .collect::<Result<Vec<_>, CatalogError>>()?;
        Self::parse(&files)
    }

    /// The catalog of declaration files given as (path, source), in the order given.
    pub fn parse(files: &[(String, String)]) -> Result<Self, CatalogError> {
        let mut declared = Declared::default();
        for (path, text) in files {
            declared.read(path, text)?;
        }
        let mut seen = HashSet::new();
        let hooks = declared
            .hooks
            .into_iter()
            .map(|raw| {
                let hook = Hook::parse(raw)?;
                if seen.insert(hook.name.clone()) {
                    Ok(hook)
                } else {
                    Err(CatalogError::DuplicateHook(hook.name))
                }
            })
            .collect::<Result<Vec<_>, _>>()?;
        let draw_contexts = declared
            .draw_contexts
            .into_iter()
            .map(|raw| {
                serde_json::from_value(raw).map_err(|e| CatalogError::Declaration {
                    path: "draw context".into(),
                    error: e.to_string(),
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Self {
            hooks,
            draw_contexts,
            general_notes: (!declared.general_notes.is_empty())
                .then(|| declared.general_notes.join("\n\n")),
        })
    }
}

#[cfg(test)]
impl Hook {
    /// A global listener with no counterparts, for tests of what reads a hook.
    pub(crate) fn sample(target: &str, side: Side) -> Self {
        Self {
            name: "test".into(),
            doc: "Test.".into(),
            notes: None,
            side,
            target: target.into(),
            contract: Contract::Listen,
            out: None,
            answered_by_mod: false,
            owner: None,
            registration_append: None,
            staged_surface: None,
            inert: None,
            output_validator: None,
            scope: None,
            part: None,
            host: None,
            context: None,
            counterparts: Counterparts::default(),
            version: 1,
            cancellable: None,
            call: Vec::new(),
            marks: Vec::new(),
            receiver: Receiver::default(),
            dispatch: DispatchStyle::default(),
            engine_ticks: false,
            engine_inert: false,
            stack_count: None,
            event_per_listener: false,
            listener_transaction: None,
            independent_listener: false,
            client_controlled_side_filter: false,
            filtered_subscribers: false,
            single_part_slot: false,
            returns_part_slot: false,
            panic_signal: false,
            consume_effect_binding: false,
            carrier_call: false,
            answer_sink: false,
            declaration_sink: false,
            unchecked_crossing: false,
            paired_hands: false,
            registrar_owner: false,
            without_container_loot: false,
            staged_inside_effects: false,
            invoke_without_disabling: false,
            retain_tooltip_payloads: false,
            server_journal: false,
            isolated_menu_place: false,
            retained_tooltip_image: false,
            panic_blocks_default: false,
            refusals_stand: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn hook(name: &str, extra: serde_json::Value) -> serde_json::Value {
        let mut hook = json!({
            "name": name, "doc": "Doc.", "side": "server",
            "target": "sunrise_client::game::native_hooks::Game<'_>::native_x",
            "mod_api": {"contract": "listen"}
        });
        hook.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        hook
    }

    #[test]
    fn a_helpers_trait_is_refused_for_the_host_traits() {
        let source = r#"pub trait Helpers { #[helper(side = "server")] fn example(); }"#;
        assert!(
            super::Catalog::parse(&[("test.rs".into(), source.into())])
                .unwrap_err()
                .to_string()
                .contains("host/<area>.rs")
        );
    }

    #[test]
    fn the_shipped_catalog_loads_with_typed_contracts() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let catalog = Catalog::load(&root).unwrap();
        let find = |name: &str| catalog.hooks.iter().find(|h| h.name == name).unwrap();
        let scoped = find("pre_remove_side_effects");
        assert_eq!(scoped.scope.as_ref().unwrap().kind, PartKind::BlockEntity);
        assert_eq!(find("recipes_received").contract, Contract::Listen);
        // `can_eat` changes Player.canEat's answer, so tools route an answer onto it.
        let can_eat = find("can_eat");
        assert_eq!(can_eat.contract, Contract::Replace);
        assert_eq!(can_eat.out.as_deref(), Some("can_eat"));
        assert!(
            catalog
                .hooks
                .iter()
                .any(|h| h.contract == Contract::Replace)
        );
        assert!(!catalog.draw_contexts.is_empty());
    }

    fn checkout(files: &[(&str, &str)]) -> std::path::PathBuf {
        let root = std::env::temp_dir().join(format!(
            "catalog-load-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = fs::remove_dir_all(&root);
        let dir = root.join(DECLARATIONS);
        fs::create_dir_all(&dir).unwrap();
        for (name, text) in files {
            let path = root.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
        root
    }

    const HOOK: &str = "pub trait Hooks { /// Doc.\n #[hook(side = \"server\", contract = \"listen\")] fn one(); }";

    #[test]
    fn metadata_generators_need_only_the_hook_declarations() {
        let root = checkout(&[(
            &format!("{DECLARATIONS}/base.rs"),
            r###"
            pub trait Hooks {
                /// Example hook.
                #[hook(side = "server", contract = "listen", neoforge = "ExampleEvent")]
                #[notes = "## Example\n\nA hook note."]
                fn example();
            }
        "###,
        )]);
        let json = crate::neoforge_catalog(&root);
        let notes = crate::generate_hook_notes(&root);
        fs::remove_dir_all(root).unwrap();

        let actual: serde_json::Value = serde_json::from_str(&json.unwrap()).unwrap();
        let expected: serde_json::Value =
            serde_json::from_str(r#"{"hooks":[{"name":"example","neoforge":"ExampleEvent"}]}"#)
                .unwrap();
        assert_eq!(actual, expected);
        assert_eq!(
            notes.unwrap(),
            "# Hook notes\n\n## Example\n\nA hook note.\n"
        );
    }

    #[test]
    fn the_order_comes_from_the_directory_without_a_shared_module_list() {
        let zeta = "pub trait Hooks { /// Doc.\n #[hook(side = \"server\", contract = \"listen\")] fn zeta(); }";
        let alpha = r#"
            pub trait Hooks {
                /// Doc.
                #[hook(side = "server", contract = "listen")]
                fn alpha_second();
                /// Doc.
                #[hook(side = "server", contract = "listen")]
                fn alpha_first();
            }
        "#;
        let ignored = "pub trait Hooks { /// Doc.\n #[hook(side = \"server\", contract = \"listen\")] fn ignored(); }";
        let index = format!("{DECLARATIONS}/mod.rs");
        let root = checkout(&[
            (&format!("{DECLARATIONS}/zeta.rs"), zeta),
            (&format!("{DECLARATIONS}/base.rs"), HOOK),
            (&format!("{DECLARATIONS}/alpha.rs"), alpha),
            (&index, ignored),
        ]);
        let names = |catalog: Catalog| {
            catalog
                .hooks
                .into_iter()
                .map(|h| h.name)
                .collect::<Vec<_>>()
        };
        let expected = ["alpha_second", "alpha_first", "one", "zeta"];
        assert_eq!(names(Catalog::load(&root).unwrap()), expected);
        fs::remove_file(root.join(&index)).unwrap();
        assert_eq!(names(Catalog::load(&root).unwrap()), expected);
        fs::write(root.join(DECLARATIONS).join("not-valid.rs"), HOOK).unwrap();
        let error = Catalog::load(&root).unwrap_err();
        let expected_dir = root.join(DECLARATIONS).display().to_string();
        assert!(
            matches!(&error, CatalogError::Read { path, .. } if path.as_str() == expected_dir.as_str()),
            "{error}"
        );
        assert!(
            error.to_string().contains("not a Rust identifier"),
            "{error}"
        );
        fs::remove_dir_all(root).unwrap();
    }

    fn file(name: &str, source: &str) -> (String, String) {
        (name.to_owned(), source.to_owned())
    }

    #[test]
    fn a_key_given_twice_in_one_attribute_is_refused() {
        let error = Catalog::parse(&[file(
            "a.rs",
            r#"
            pub trait Hooks {
                /// Twice.
                #[hook(side = "server", version = 2, contract = "listen", version = 3)]
                fn twice();
            }
            "#,
        )])
        .unwrap_err()
        .to_string();
        assert!(error.contains("duplicate key version"), "{error}");
    }

    #[test]
    fn declarations_become_entries_with_the_defaults_a_declaration_leaves_out() {
        let catalog = Catalog::parse(&[file(
            "a.rs",
            r#"
            pub trait Hooks {
                /// First line.
                ///
                ///  Indented.
                #[hook(side = "both", contract = "replace", out = "o", answered_by = "mod",
                       neoforge = ["One", "Two"], cancellable = true, version = 2)]
                fn thing();
                /// Scoped.
                #[hook(side = "server", contract = "listen", scope = "item", key = "stack",
                       target = "sunrise_world::loot::native_scoped")]
                fn scoped();
            }
            pub trait DrawContexts {
                /// Draws.
                #[draw_context(surface = "crate::s::S", name = "Draw")]
                fn draw();
            }
            "#,
        )])
        .unwrap();
        let thing = &catalog.hooks[0];
        assert_eq!(thing.doc, "First line.\n\n Indented.");
        assert_eq!(
            thing.target,
            "sunrise_client::game::native_hooks::a::Game<'_>::native_thing"
        );
        assert!(thing.answered_by_mod && thing.cancellable == Some(true));
        assert_eq!((thing.version, thing.counterparts.neoforge.len()), (2, 2));
        assert_eq!(
            catalog.hooks[1].target,
            "sunrise_world::loot::native_scoped"
        );
        assert_eq!(
            catalog.hooks[1].scope.as_ref().unwrap().kind,
            PartKind::Item
        );
        assert_eq!(catalog.draw_contexts[0].trait_name, "Draw");
    }

    #[test]
    fn a_declaration_repeating_a_hook_is_refused_even_across_files() {
        let declared = |name: &str| {
            format!(
                "pub trait Hooks {{ /// Doc.\n #[hook(side = \"server\", contract = \"listen\")] fn {name}(); }}"
            )
        };
        assert_eq!(
            Catalog::parse(&[
                file("a.rs", &declared("same")),
                file("b.rs", &declared("same"))
            ])
            .unwrap_err(),
            CatalogError::DuplicateHook("same".into())
        );
        assert_eq!(
            Catalog::parse(&[
                file("a.rs", &declared("one")),
                file("b.rs", &declared("two"))
            ])
            .unwrap()
            .hooks
            .len(),
            2
        );
    }

    #[test]
    fn a_declaration_needs_its_attribute_and_its_doc() {
        let parse = |source: &str| {
            Catalog::parse(&[file("a.rs", source)])
                .unwrap_err()
                .to_string()
        };
        assert!(
            parse("pub trait Hooks { fn bare(); }")
                .contains("bare: needs a #[hook(...)] attribute")
        );
        assert_eq!(
            parse(
                "pub trait Hooks { #[hook(side = \"server\", contract = \"listen\")] fn bare(); }"
            ),
            "hook bare: doc missing: add `///` lines, the rustdoc of its trait method"
        );
        assert!(
            parse("pub trait Hooks { /// Doc.\n #[hook(side = \"server\", contract = \"listen\", unknown = 1)] fn bare(); }")
                .contains("unknown field `unknown`")
        );
    }

    #[test]
    fn parameter_attributes_become_field_marks() {
        let parse = |parameters: &str, hook: &str| {
            Catalog::parse(&[file(
                "a.rs",
                &format!(
                    "pub trait Hooks {{ /// Doc.\n #[hook(side = \"server\", {hook})] fn marked({parameters}); }}"
                ),
            )])
        };
        let catalog = parse(
            "#[sealed] #[checkpoint] sink: &mut u8, #[engine] ticks: i32, plain: u8",
            "contract = \"listen\"",
        )
        .unwrap();
        let marked = &catalog.hooks[0];
        assert!(
            marked.marked("sink", FieldMark::Sealed)
                && marked.marked("sink", FieldMark::Checkpoint)
        );
        assert!(!marked.marked("plain", FieldMark::Sealed));
        assert_eq!(marked.call.len(), 2);
        for (parameters, hook, error) in [
            (
                "#[unknown] sink: u8",
                "contract = \"listen\"",
                "unknown variant",
            ),
            (
                "#[engine] #[sealed] sink: u8",
                "contract = \"listen\"",
                "no other attribute",
            ),
            (
                "#[veto] cancel: &mut bool",
                "contract = \"listen\"",
                "Veto argument",
            ),
            (
                "#[registrar] #[checkpoint] sink: &mut u8",
                "contract = \"listen\"",
                "not both",
            ),
        ] {
            let refused = parse(parameters, hook).unwrap_err().to_string();
            assert!(refused.contains(error), "{refused}");
        }
        let veto = parse(
            "out: &mut u8, #[veto] cancel: &mut bool",
            "contract = \"collect\", out = \"out\", cancellable = true",
        )
        .unwrap();
        assert_eq!(veto.hooks[0].marked_field(FieldMark::Veto), Some("cancel"));
    }

    #[test]
    fn a_hook_without_a_doc_is_refused() {
        for doc in [json!(null), json!("  ")] {
            assert_eq!(
                Hook::parse(hook("bare", json!({"doc": doc})))
                    .unwrap_err()
                    .to_string(),
                "hook bare: doc missing: add `///` lines, the rustdoc of its trait method"
            );
        }
    }

    #[test]
    fn counterparts_accept_strings_lists_and_absence() {
        let one = Hook::parse(hook(
            "one",
            json!({"fabric": "Event.ONE", "neoforge": "OneEvent"}),
        ))
        .unwrap();
        assert_eq!(one.counterparts.fabric, ["Event.ONE"]);
        assert_eq!(one.counterparts.neoforge, ["OneEvent"]);
        let two =
            Hook::parse(hook("two", json!({"fabric": ["Event.TWO", "Event.THREE"]}))).unwrap();
        assert_eq!(two.counterparts.fabric.len(), 2);
        assert_eq!(
            Hook::parse(hook("none", json!({}))).unwrap().counterparts,
            Counterparts::default()
        );
        for key in ["fabric", "neoforge", "paper"] {
            assert_eq!(
                Hook::parse(hook("bad", json!({key: ["ok", 4]})))
                    .unwrap_err()
                    .to_string(),
                format!("hook bad: {key} must be a string or list of strings")
            );
        }
    }

    #[test]
    fn a_hook_needs_a_side_a_target_and_a_contract() {
        for side in [json!(null), json!("invalid")] {
            assert!(Hook::parse(hook("bad", json!({"side": side}))).is_err());
        }
        for field in ["side", "target", "mod_api"] {
            let mut value = hook("bad", json!({}));
            value.as_object_mut().unwrap().remove(field);
            assert!(
                Hook::parse(value)
                    .unwrap_err()
                    .to_string()
                    .contains(&format!("missing field `{field}`"))
            );
        }
        assert_eq!(
            Hook::parse(json!({})).unwrap_err(),
            CatalogError::NamelessHook
        );
    }

    #[test]
    fn contracts_and_outputs_go_together() {
        let parse = |contract: &str, out: Option<&str>| {
            Hook::parse(hook(
                "c",
                json!({"mod_api": {"contract": contract, "out": out}}),
            ))
        };
        assert_eq!(parse("listen", None).unwrap().contract, Contract::Listen);
        for contract in ["cancel", "collect", "replace"] {
            assert_eq!(
                parse(contract, Some("o")).unwrap().out.as_deref(),
                Some("o")
            );
            assert_eq!(
                parse(contract, None).unwrap_err(),
                CatalogError::InvalidContract("c".into())
            );
        }
        assert_eq!(
            parse("listen", Some("o")).unwrap_err(),
            CatalogError::InvalidContract("c".into())
        );
        assert!(parse("unknown", None).is_err());
    }

    #[test]
    fn a_scope_and_its_key_go_together() {
        let scoped = |api: serde_json::Value| Hook::parse(hook("s", json!({"mod_api": api})));
        let hook_scope = scoped(json!({"contract": "listen", "scope": "item", "key": "stack"}))
            .unwrap()
            .scope
            .unwrap();
        assert_eq!(
            (hook_scope.kind, hook_scope.key.as_str()),
            (PartKind::Item, "stack")
        );
        for api in [
            json!({"contract": "listen", "scope": "item"}),
            json!({"contract": "listen", "key": "stack"}),
        ] {
            assert_eq!(
                scoped(api).unwrap_err(),
                CatalogError::ScopeNeedsKey("s".into())
            );
        }
        assert!(scoped(json!({"contract": "listen", "scope": "nothing", "key": "k"})).is_err());
    }

    #[test]
    fn owner_needs_a_global_listener() {
        let owned = |api: serde_json::Value| Hook::parse(hook("o", json!({"mod_api": api})));
        assert_eq!(
            owned(json!({"contract": "listen", "owner": "mod_id"}))
                .unwrap()
                .owner
                .as_deref(),
            Some("mod_id")
        );
        for api in [
            json!({"contract": "cancel", "out": "c", "owner": "mod_id"}),
            json!({"contract": "listen", "owner": "mod_id", "scope": "item", "key": "k"}),
        ] {
            assert_eq!(
                owned(api).unwrap_err(),
                CatalogError::OwnerNeedsGlobalListener("o".into())
            );
        }
    }

    #[test]
    fn answered_by_needs_a_global_replace_or_collect_hook() {
        let answered = |api: serde_json::Value| Hook::parse(hook("a", json!({"mod_api": api})));
        for contract in ["replace", "collect"] {
            assert!(
                answered(json!({"contract": contract, "out": "o", "answered_by": "mod"}))
                    .unwrap()
                    .answered_by_mod
            );
        }
        for api in [
            json!({"contract": "cancel", "out": "o", "answered_by": "mod"}),
            json!({"contract": "replace", "out": "o", "answered_by": "mod", "scope": "item", "key": "k"}),
            json!({"contract": "collect", "out": "o", "answered_by": "mod", "scope": "item", "key": "k"}),
        ] {
            assert_eq!(
                answered(api).unwrap_err(),
                CatalogError::AnsweredNeedsGlobalOutput("a".into())
            );
        }
    }

    #[test]
    fn part_option_requires_a_plain_global_cancel_hook() {
        let parsed = Hook::parse(hook(
            "stacked",
            json!({"mod_api": {"contract": "cancel", "out": "canceled", "part": "item"}}),
        ))
        .unwrap();
        assert_eq!(parsed.part, Some(PartKind::Item));
        assert!(parsed.scope.is_none());

        for bad in [
            json!({"mod_api": {"contract": "cancel", "out": "canceled", "part": "item", "scope": "item", "key": "stack"}}),
            json!({"mod_api": {"contract": "listen", "part": "item"}}),
            json!({"mod_api": {"contract": "collect", "out": "drops", "part": "item"}}),
            json!({"mod_api": {"contract": "cancel", "out": "canceled", "part": "item"}, "event_per_listener": true}),
            json!({"mod_api": {"contract": "cancel", "out": "canceled", "part": "item"}, "independent_listener": true}),
        ] {
            assert!(Hook::parse(hook("bad", bad)).is_err());
        }
        for kind in ["block", "block_entity", "menu", "effect", "fluid", "entity"] {
            let err = Hook::parse(hook(
                "bad_part_kind",
                json!({"mod_api": {"contract": "cancel", "out": "canceled", "part": kind}}),
            ))
            .unwrap_err()
            .to_string();
            assert!(
                err.contains(kind),
                "expected unsupported part kind {kind:?} to be named in error: {err}"
            );
        }
    }
}

#[cfg(test)]
mod stack_count_tests {
    use super::*;

    #[test]
    fn stack_count_requires_a_stack_collect_output_and_known_policy() {
        let parse = |declaration: &str| Catalog::parse(&[("test.rs".into(), declaration.into())]);
        assert!(
            parse(
                r#"trait Hooks { /// Doc.
            #[hook(side="server", contract="listen", stack_count="trim")]
            fn notice(); }"#
            )
            .is_err()
        );
        assert!(
            parse(
                r#"trait Hooks { /// Doc.
            #[hook(side="server", contract="collect", out="values", stack_count="trim")]
            fn numbers(values: &mut Vec<u32>); }"#
            )
            .is_err()
        );
        assert!(
            parse(
                r#"trait Hooks { /// Doc.
            #[hook(side="server", contract="collect", out="drops", stack_count="unknown")]
            fn fill(drops: &mut Vec<ItemStack>); }"#
            )
            .is_err()
        );
        let catalog = parse(
            r#"trait Hooks { /// Doc.
            #[hook(side="server", contract="collect", out="drops", stack_count="trim")]
            fn fill(drops: &mut Vec<ItemStack>); }"#,
        )
        .unwrap();
        assert_eq!(catalog.hooks[0].stack_count, Some(StackCount::Trim));
    }
}
