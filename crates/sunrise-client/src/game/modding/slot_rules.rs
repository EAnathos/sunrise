//! `menu_slot_rules` on the game's side. A menu click cannot reach the game, so the game lends
//! itself to the click as its [`SlotRules`] (`Env::slot_rules`), with the read-only `Host`
//! behind it: each live slot check asks the parts directly. A menu type no part answers is never
//! asked, and nothing is converted for it.
use super::*;
use crate::game::api_values::{StackReadError, TryIntoApi};
use std::cell::RefCell;
use sunrise_client::menu::{SlotContext, SlotRules};

thread_local! {
    static ASKING_SLOT_RULES: RefCell<()> = const { RefCell::new(()) };
}

/// Lend a live stack to the Parts. A count-0 stack is an empty slot (`Ok(None)`), as
/// `collect_slot_changes` reads one. `Err` is a stack the API cannot carry: an item no registry
/// names, which a save keeps from a mod that is gone (`item_from_nbt` does not check the
/// registry). Its components always convert: the live patch is encoded without damage, the only
/// component `set_components` validates.
fn lend(stack: &ItemStack) -> Result<Option<mod_api::ItemStack>, StackReadError> {
    match stack.try_into_api() {
        Ok(stack) => Ok(Some(stack)),
        Err(StackReadError::Empty) => Ok(None),
        Err(reason) => Err(reason),
    }
}

impl SlotRules for Game<'_> {
    fn listens(&self, menu: &str) -> bool {
        mod_api::__private::has_part_hook(mod_api::HookId::MenuSlotRules)
            && mod_api::__private::menu_listens(mod_api::HookId::MenuSlotRules, menu)
    }

    fn rule(
        &self,
        menu: &str,
        slot: usize,
        stack: &ItemStack,
        context: SlotContext<'_>,
        may_place: &mut bool,
        may_pickup: &mut bool,
        max_stack: &mut u32,
    ) {
        ASKING_SLOT_RULES.with(|active| {
            // A Part can query another slot or menu through its Host. Leave the slot's own
            // answers in place rather than dispatching menu Parts again on that same thread.
            let Ok(_asking) = active.try_borrow_mut() else {
                return;
            };
            // An empty stack is no placement to ask about. A stack that cannot cross to the API
            // cannot be asked about either: the slot's answers stand, and the log says so.
            let stack = match lend(stack) {
                Ok(Some(stack)) => stack,
                Ok(None) => return,
                Err(reason) => {
                    log::warn!(
                        "menu_slot_rules: parts not asked about slot {slot} of {menu}: the stack cannot cross the API: {reason:?}"
                    );
                    return;
                }
            };
            // Lend the live menu and player slots. Convert only what the part reads; a stack that
            // cannot cross the API boundary shows empty, as an absent slot does, and the log says so.
            let read = |container, index| {
                match lend(context.slot(container, index)?) {
                    Ok(stack) => stack,
                    Err(reason) => {
                        log::warn!(
                            "menu_slot_rules: {container:?} slot {index} of {menu} reads as empty: the stack cannot cross the API: {reason:?}"
                        );
                        None
                    }
                }
            };
            let view = mod_api::MenuSlotContext::new(context.player, context.pos, &read);
            // The shared dispatcher discards only a failed callback's answers, reports the
            // failure, and continues the live slot check with the other parts.
            self.native_menu_slot_rules(mod_api::__private::MenuSlotRulesCall {
                menu,
                slot,
                container: context.container,
                stack: &stack,
                context: &view,
                may_place,
                may_pickup,
                max_stack,
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stack_the_api_cannot_carry_is_reported_and_an_empty_one_is_not() {
        let mods = mod_api::Mods::default();
        mod_platform::testing::with_mods(mods.clone(), || {
            crate::game::api_values::install_parts(&mods).unwrap();
            mod_api::__private::resolve_items(["minecraft:stick"]).unwrap();
            let stick = mod_api::__private::item_key("minecraft:stick").unwrap();
            assert_eq!(
                lend(&ItemStack::new("minecraft:stick", 3)),
                Ok(Some(mod_api::ItemStack::new(stick, 3).unwrap()))
            );
            // A save from a removed mod keeps its item: no key, so no Part can be asked.
            assert_eq!(
                lend(&ItemStack::new("gone:widget", 1)),
                Err(StackReadError::UnknownItem)
            );
            // A count-0 stack is an empty slot, not a refusal to report.
            assert_eq!(lend(&ItemStack::new("minecraft:stick", 0)), Ok(None));
        });
    }
}
