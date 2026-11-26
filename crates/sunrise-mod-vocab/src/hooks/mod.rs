//! Declarations of the mod API's hooks and draw contexts: the catalog.
//!
//! This module is never compiled (`#[cfg(any())]` in `lib.rs`): `sunrise-mod-api-gen` reads these
//! files with `syn` and builds the `Hooks` trait, its dispatch, the game's entry points and the
//! rustdoc from them. Lint checks these files directly with `rustfmt`. What the game does for a mod, the host
//! methods and the handles', is not declared here but written by hand, one file per area, in `../host/<area>.rs`.
//! Each host method's default and the game's forwarder are generated. Implement the same-named
//! inherent `Game` method, without a `native_` prefix. Hook entry points keep their `native_` names.
//!
//! Each hook has its own file: a bodiless `fn name(parameters);` with its rustdoc. List the
//! parameters in vocabulary types, before they become event fields, a reply, or a cancellation.
//! Do not repeat the receiver or a phase context in the parameter list. Only a parameter used by
//! the engine but not by the listener is marked `#[engine]`, such as a level hook's tick queue.
//! Separate files hold draw contexts and general notes. The declaration traits are:
//!
//! - `Hooks`: `#[hook(side = "...", contract = "...", ...)]`, one per moment the game tells mods about.
//! - `DrawContexts`: `#[draw_context(surface = "...", name = "...")]`, a drawing surface hooks draw on.
//! - `Notes`: `#[notes = "..."]`, prose for the hook-notes page that belongs to no one hook.
//!   A hook's own prose is a `#[notes]` beside its declaration; a host method's, a `Notes` entry.
//!
//! A hook's arguments:
//!
//! | Argument | Meaning |
//! |---|---|
//! | `side` | `"server"`, `"client"` or `"both"`; required |
//! | `contract` | `"listen"`, `"cancel"`, `"collect"` or `"replace"`; required |
//! | `out` | the event field a cancel, collect or replace hook writes; not for `"listen"` |
//! | `staged_surface` | Engine-only marker naming a flat listen hook's mutable surface, such as a registrar, a GUI draw context or a Part's effect sink. The fire adapter hands its owner one listener thunk at a time, under that listener's mod scope. Only an accepted callback publishes its contributions. This marker is not a mod-facing parameter. |
//! | `scope`, `key` | a Part method: the kind of Part (`"block"`, `"block_entity"`, `"item"`, `"menu"`, `"fluid"`, `"entity"`) and the hook argument naming what it is attached to |
//! | `part` | an additional Part method on a plain global `"cancel"` hook (e.g. `"item"`): keeps `Hooks::<name>` and also emits `<Kind>Part::<name>` plus `dispatch_<name>_part(host, part_key, ...)` sharing the same `HookId`. Prefer `scope` + `key` unless one `HookId` must combine a global event with per-part overrides whose dispatch key varies by phase (such as `item_stacked_on_other` dispatching on carried and clicked stacks). Cannot be combined with `scope`, per-listener event construction such as `event_per_listener` or `independent_listener`, `answered_by`, `owner`, `output_validator`, or a phase `context` |
//! | `answered_by` | `"mod"`: a global replace hook whose output also names the mod that answered, or a global collect hook whose output is `Vec<Answered<T>>`: each mod pushes `T`s into its own empty batch and dispatch names that mod on each entry |
//! | `output_validator` | A path on a global cancel or plain global listen hook with shared `Copy` outputs. `fn(&accepted, ..., &proposed, ...) -> Result<(), &'static str>` takes both sets in declaration order. It checks only completed proposals. A refusal rejects the whole proposal, including any cancellation, reports the mod and field every time, and does not disable the callback. Later eligible listeners see the accepted outputs; validated cancel hooks do not clear an accepted cancellation. |
//! | `client_controlled_side_filter` | `true` on a plain global cancel hook about a body that may be client-controlled (`entity_move`, `living_travel`): its one dispatch function takes a trailing `client_controlled` flag, and a `side = "server"` mod's listener is skipped when it is set |
//! | `filtered_subscribers` | `true` on a plain global listen hook whose fire adapter takes an `allow` filter over the mod ids to call (`add_pack_finders`): the dispatch also has a `_for` form taking it, beside the form that calls every subscriber |
//! | `listener_transaction` | `"always"` or `"when_open"`: each listener's writes through a mutable `ServerHost` (or the server side of a `HostSide`) are one journal that a panic undoes before the dispatcher contains it; `"when_open"` only when no transaction is already open |
//! | `single_part_slot` | `true`: a scoped hook that calls the one Part the engine selects by a `(usize, usize)` slot parameter: its dispatch takes `__part_slot` and returns `Result<(), ()>`. |
//! | `returns_part_slot` | `true`: a scoped replace hook whose dispatch returns the `(usize, usize)` slot of the Part that answered. |
//! | `panic_signal` | `true`: a hook whose dispatch takes a `panicked: &mut bool` that a listener's panic sets, and whose Part call runs in a transaction of the event's subject (a quick move). |
//! | `consume_effect_binding` | `true`: a global hook whose dispatch takes the engine's consume-effect binding, calls it per listener and returns whether it ran. |
//! | `carrier_call` | `true`: an effect tick hook (`EFFECT_TICK_TARGET`) whose declared arguments travel in a call carrier, with an action-only `tick_count` engine parameter. |
//! | `answer_sink` | `true`: an answered collect hook whose output is one `&mut dyn FnMut(Answered<T>)` sink: dispatch returns the single answer, and each mod is isolated from the others. |
//! | `declaration_sink` | `true`: an answered collect hook whose output is the checked declaration sink of a registration (`blocks`, `items`). |
//! | `unchecked_crossing` | `true`: the engine owns the hook's value conversions: dispatch does not run the per-output admission of the checked crossing. |
//! | `paired_hands` | `true`: the hook's two stack outputs are one proposal (swapping hands): admitted together or both refused. |
//! | `registrar_owner` | `true`: a scoped hook whose registrar argument is told the owning Part before each call. |
//! | `without_container_loot` | `true`: the native method hands the listener a host that does not roll container loot. |
//! | `staged_inside_effects` | `true`: a block-scoped collect hook whose effects are staged per Part in the engine's inside-effects sink; its event is built per Part. |
//! | `invoke_without_disabling` | `true`: a listener's panic fails only that invocation: the mod's callback for the hook is not disabled. |
//! | `retain_tooltip_payloads` | `true`: after each listener the tooltip payloads it left in the event's elements are retained for the client's tooltip components. |
//! | `server_journal` | `true`: a both-side hook whose server-side listener writes are one journal; the client side's listener runs as it is. |
//! | `isolated_menu_place` | `true`: a scoped menu hook whose Parts each run isolated, with their own placement output. |
//! | `retained_tooltip_image` | `true`: a scoped replace hook whose Part answer is a tooltip image kept by the client; a faulty registration is poisoned alone. |
//! | `panic_blocks_default` | `true`: a cancel hook whose output is set when a listener panics, so the game's default does not run after a failure that may have committed edits. |
//! | `refusals_stand` | `true`: a scoped listen hook whose Parts may only refuse: a refusal by one Part is not turned back by a later one. |
//! | `host`, `context` | `"read"` or `"level"`; `"registration"`, `"data_load"`, `"loop"` or `"worldgen"` |
//! | `neoforge`, `fabric`, `paper` | the counterpart's name, or a list of them, for the rustdoc and the gap lists |
//! | `cancellable` | whether the NeoForge counterpart event is cancellable (documentation, not the contract) |
//! | `version` | the hook's contract version; left out when it is 1 |
//! | `target` | the function that fires the hook; defaults to `Game::native_<name>` in the `native_hooks` module with the same filename as the declaration |
//! | `receiver` | a game target borrows `&mut self` by default; `"read"` borrows `&self`, `"associated"` has no receiver |
//! | `dispatch` | a game target takes the generated engine carrier by default; existing flat, already-converted (`"api_carrier"`), and direct bindings name their shape explicitly |
//!
//! A parameter's attributes, bare names on the parameter (`#[sealed] effects: &mut T`) that state a
//! property of that event field for the generator:
//!
//! | Attribute | Meaning |
//! |---|---|
//! | `#[engine]` | the engine uses the parameter and the listener does not; it takes no other attribute |
//! | `#[checkpoint]` | the field's type has `checkpoint()` and `rollback(saved)`: a failing listener's writes are undone through them, and the field is never cloned |
//! | `#[registrar]` | a mob registrar the owning sink publishes: a live callback surface, checkpointed like `#[checkpoint]` (not both) |
//! | `#[append_only]` | only the tail of the field's vector is writable: a failing listener's writes are undone by truncating to the saved length |
//! | `#[sealed]` | the event field is `pub(super)`: the vocabulary crate supplies the methods mods use |
//! | `#[veto]` | on a collect hook with a cancellable counterpart, the one `&mut bool` argument a listener's `Flow::Cancel` sets; the event's `cancelled` reads and writes it |
//!
//! Every hook needs `///` lines: they are the rustdoc of its trait method, and a hook without them
//! is refused. `HookId` values are process-local dispatch indexes, not serialized or persistent
//! API identities (SDK records identify hooks by name as `hook:<name>`).
//! Native binaries rebuild for the selected game build. The generator discovers `*.rs` declaration
//! files (other than `mod.rs`) in lexical file-name order, and each file's declarations in in-file
//! order, without a shared list or ordinal pins.
//! Each new hook goes in a file of its own.
//!
//! A new game hook takes its generated `fire::<Name>Call` carrier, built from these declarations
//! and the generator's engine value and draw mappings. A hook with no event parameters needs no
//! carrier. Start the method body with `let _ = call;` (or `let _ = (every, parameter);` with
//! additional inputs); `cargo run -p xtask -- mod-api` fills in the call to the typed `fire_*`
//! adapter. A mismatch fails to compile at that call.
