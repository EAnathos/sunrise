//! PURPOSE: damage to a general entity row (#5084): `Entity.hurtServer` for a type a mod declares.
//! WHY: every damage route ends in one answer per kind, the one a Java class gives in its own
//! `hurtServer` override. The engine runs vanilla's guards, then the type's hurt part, and the part's
//! `accepted` is the hit's result.
//! REFS: vanilla `Entity.isInvulnerableToBase` (removed; `Invulnerable` unless the source
//! `#bypasses_invulnerability` or is a creative player's; `#is_fire` against fire immunity; `#is_fall`
//! against `#fall_damage_immune`), `Entity.isInvulnerableTo` (the guard, then NeoForge's
//! `EntityInvulnerabilityCheckEvent`), `Entity.hurtServer`, `Entity.markHurt`, `Entity.gameEvent`.
//! LOGS: none. READS-BY: `hurt_target` (`EntityRef::hurt`, `/damage`), a player's attack, projectile
//! hits, explosions, and a burning row's fire tick. ENDS-WHEN: never.

use super::super::Game;
use super::super::commands::Target;
use super::general_type_catalog;
use mod_api::EntityRef;
use sunrise_client::health::{BodyImmunity, HurtSource, Hurting};

impl Game<'_> {
    /// `Entity.hurtServer` of the general row `id` for a hit between the entities `direct` and
    /// `causing` (`Target`s of the hit's direct and causing entity).
    pub(in crate::game) fn hurt_general_row(
        &mut self,
        id: u32,
        amount: f32,
        damage_type: &str,
        direct: Option<Target>,
        causing: Option<Target>,
        position: Option<[f64; 3]>,
    ) -> bool {
        let entity_id = |target| match target {
            Some(Target::Player) => self.own_entity_id(),
            Some(Target::Guest(conn)) => self.command_guest(conn).map_or(0, |g| g.entity_id),
            Some(target) => {
                crate::game::native_entities::target_id(target).map_or(0, |id| id as i32)
            }
            None => 0,
        };
        let (direct, causing_id) = (entity_id(direct), entity_id(causing));
        let creative = self.creative_source_of(causing);
        let source = HurtSource {
            damage_type,
            causing: causing_id,
            direct,
            position,
            direct_type: None,
        };
        self.hurt_general_row_by(id, amount, source, creative)
    }

    /// `Entity.hurtServer` of the general row `id`: the engine's guards, then the part of its type.
    /// `source` names the hit's damage type and the entity ids of its direct and causing entity
    /// (0 for none), and `creative` says the causing entity is a creative player. False for a row
    /// that is gone, a hit a guard refuses, a type with no hurt part, and a part that does not accept.
    pub(in crate::game) fn hurt_general_row_by(
        &mut self,
        id: u32,
        amount: f32,
        source: HurtSource<'_>,
        creative: bool,
    ) -> bool {
        if !self.is_logical_server() || !amount.is_finite() || amount < 0.0 {
            return false;
        }
        let Some(damage) = self.health_resources.damage.id(source.damage_type) else {
            return false;
        };
        let Some(row) = self.resident_entities.general.row(id) else {
            return false;
        };
        let (slot, invulnerable, at) = (
            row.type_slot,
            row.base.invulnerable,
            [row.position.x, row.position.y, row.position.z],
        );
        let catalog = general_type_catalog();
        let kind = catalog.key(slot);
        // `Entity.isInvulnerableToBase`, whole and in vanilla's order.
        let vanilla = BodyImmunity {
            removed: self.persist.removals.contains(&Target::General(id)),
            invulnerable,
            creative_source: creative,
            fire_immune: catalog.fire_immune(slot),
            fall_immune: world_items!(self).entity_type_tags.has_flag(
                kind,
                sunrise_client::items::EntityTypeTags::FALL_DAMAGE_IMMUNE,
            ),
            source_has_tag: |tag| self.health_resources.damage.immunity_tag(damage, tag),
        }
        .vanilla();
        // `Entity.isInvulnerableTo`: that, as `entity_invulnerability_check` answers it.
        if crate::game::entity::damage_level_of!(self, self.combat.attack(), no_push, None)
            .invulnerability_check(Hurting::Entity(id as i32, kind, source), vanilla)
        {
            return false;
        }
        if !mod_api::__private::entity_part_hooked(
            mod_api::HookId::GeneralEntityHurt,
            "general_entity_hurt",
            kind,
        ) {
            return false;
        }
        let Some(epoch) = self.native_lifecycle.epoch() else {
            return false;
        };
        // The part's writes and its answer stand or fall together: a panic aborts both.
        let failures = mod_api::runtime::isolated_failures();
        let mut answer = Default::default();
        let settled = self.storage_transaction(|game, _| {
            answer = game.hurt_general_row_scoped(kind, EntityRef::new(epoch, id), &source, amount);
            if mod_api::runtime::isolated_failures() == failures {
                Ok(())
            } else {
                Err(())
            }
        });
        if settled.is_err() {
            return false;
        }
        if answer.mark_hurt {
            // `Entity.markHurt`: `syncVelocity`.
            self.persist.sync_body_velocity.insert(id);
        }
        if answer.damage_event {
            // `Entity.gameEvent(ENTITY_DAMAGE)`, from the row's own place.
            self.sculk_prepare();
            let context = self.who_context(None, None);
            self.post_game_event("minecraft:entity_damage", at, context);
        }
        answer.accepted
    }
}
