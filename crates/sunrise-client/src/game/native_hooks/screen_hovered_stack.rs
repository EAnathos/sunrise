use super::*;
use sunrise_client::creative::Creative;

/// Helpers for native mods, kept as stable as the hook points.
// Native mods use these; nothing in Sunrise does.
impl Game<'_> {
    /// The full stack in the slot under the pointer on the open container or creative screen
    /// (`AbstractContainerScreen.getHoveredSlot().getItem()`), None over no slot, an empty one,
    /// or with no such screen open.
    pub(in crate::game) fn screen_hovered_stack(&self) -> Option<ItemStack> {
        if !self.screen_hooks_open() {
            return None;
        }
        let size = self
            .renderer
            .as_ref()
            .map(|r| [r.config.width, r.config.height])?;
        let batch = HudBatch::new(size, self.settings.gui_scale_inputs());
        self.hovered_stack_at(&batch, self.cursor.0, self.cursor.1)
    }

    /// `screen_hovered_stack` at `(x, y)` in `batch`'s GUI pixels. A creative item tab's display
    /// slot shows the tab's list (`ItemPickerMenu`), scrolled to its first visible row.
    pub(in crate::game) fn hovered_stack_at(
        &self,
        batch: &HudBatch,
        x: f32,
        y: f32,
    ) -> Option<ItemStack> {
        if !matches!(self.screen, Screen::Inventory | Screen::Creative) {
            return None;
        }
        let slot = self.slot_at(batch, x, y)?;
        if self.creative_tab_open() && slot >= Creative::DISPLAY {
            return self.creative_display_stack(slot);
        }
        self.slot_view(slot).filter(|stack| stack.count > 0)
    }
}

#[cfg(test)]
mod tests {
    use crate::game::{
        RenderSnapshot, Screen, in_own_process, native_entity_refs::tests::with_client_game,
    };
    use mod_api::prelude::ScreensClientHost;
    use sunrise_client::{hud::HudBatch, items::ItemStack, motion::PlayerMotion};
    use sunrise_core::geometry::Vec3;

    /// Frame callbacks can still read the stack under the pointer while the renderer is out.
    #[test]
    #[ignore = "daily"]
    fn screen_hovered_stack_is_read_during_a_frame() {
        in_own_process(
            "game::native_hooks::screen_hovered_stack::tests::screen_hovered_stack_is_read_during_a_frame",
            || {
                with_client_game(|game| {
                    game.player =
                        Some(PlayerMotion::new(game.motion, Vec3::new(0.5, 64.0, 0.5)).unwrap());
                    game.screen = Screen::Inventory;
                    let slot = 10;
                    game.inventory[slot] = Some(ItemStack::new("minecraft:stone", 17));

                    let framebuffer = [800, 600];
                    let batch = HudBatch::new(framebuffer, game.settings.gui_scale_inputs());
                    let (ox, oy) = game.inventory_origin(&batch);
                    let (x, y) = game.slot_position(slot);
                    game.cursor = (ox + x + 8.0, oy + y + 8.0);
                    assert!(game.renderer.is_none());
                    game.render_snapshot.set(Some(RenderSnapshot {
                        framebuffer,
                        prepared_generation: None,
                        staged_prepared_draws: 0,
                    }));

                    let stack = ScreensClientHost::screen_hovered_stack(game)
                        .expect("the hovered stack is readable during the frame");
                    assert_eq!(
                        stack.item(),
                        mod_api::__private::item_key("minecraft:stone").unwrap()
                    );
                    assert_eq!(stack.count(), 17);
                });
            },
        );
    }
}
