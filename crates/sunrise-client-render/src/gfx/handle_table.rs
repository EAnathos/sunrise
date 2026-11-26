//! The owner and generation table behind the retained mesh, uniform buffer and storage buffer
//! handles.
//!
//! A handle names a slot and the generation the slot held when the handle was made. A slot that
//! was freed answers [`HandleError::Stale`] even after it is reused, and an entry made for one mod
//! answers [`HandleError::NotOwned`] to any other caller.

use mod_api::HandleError;
use std::collections::BTreeSet;

struct Entry<T> {
    generation: u64,
    owner: Option<&'static str>,
    value: T,
}

/// Generational, owner-checked slots of `T`.
pub struct HandleTable<T> {
    next_generation: u64,
    slots: Vec<Option<Entry<T>>>,
}

impl<T> Default for HandleTable<T> {
    fn default() -> Self {
        Self {
            next_generation: 0,
            slots: Vec::new(),
        }
    }
}

impl<T> HandleTable<T> {
    /// Store `value` for `owner` in the first free slot and return its `(generation, slot)`, or
    /// `None` once every generation has been used.
    pub fn insert(&mut self, owner: Option<&'static str>, value: T) -> Option<(u64, u32)> {
        let generation = self.next_generation.checked_add(1)?;
        self.next_generation = generation;
        let entry = Some(Entry {
            generation,
            owner,
            value,
        });
        let slot = self
            .slots
            .iter()
            .position(Option::is_none)
            .unwrap_or(self.slots.len());
        if slot == self.slots.len() {
            self.slots.push(entry);
        } else {
            self.slots[slot] = entry;
        }
        Some((generation, slot as u32))
    }

    /// The value in `slot` while it still holds `generation`, whoever owns it.
    pub fn live(&self, slot: usize, generation: u64) -> Option<&T> {
        self.slots
            .get(slot)
            .and_then(Option::as_ref)
            .filter(|entry| entry.generation == generation)
            .map(|entry| &entry.value)
    }

    /// The value the handle `(generation, slot)` names, if it is live and `owner` made it.
    pub fn get(
        &self,
        owner: Option<&'static str>,
        generation: u64,
        slot: u32,
    ) -> Result<&T, HandleError> {
        let entry = self
            .slots
            .get(slot as usize)
            .and_then(Option::as_ref)
            .filter(|entry| entry.generation == generation)
            .ok_or(HandleError::Stale)?;
        if entry.owner != owner {
            return Err(HandleError::NotOwned);
        }
        Ok(&entry.value)
    }

    /// The value the handle `(generation, slot)` names, mutably, if it is live and `owner` made
    /// it.
    pub fn get_mut(
        &mut self,
        owner: Option<&'static str>,
        generation: u64,
        slot: u32,
    ) -> Result<&mut T, HandleError> {
        self.get(owner, generation, slot)?;
        Ok(&mut self.slots[slot as usize]
            .as_mut()
            .expect("validated live slot")
            .value)
    }

    /// Free the slot the handle `(generation, slot)` names, if it is live and `owner` made it.
    pub fn remove(
        &mut self,
        owner: Option<&'static str>,
        generation: u64,
        slot: u32,
    ) -> Result<T, HandleError> {
        self.get(owner, generation, slot)?;
        let entry = self.slots[slot as usize]
            .take()
            .expect("validated live slot");
        Ok(entry.value)
    }

    /// Free every slot.
    pub fn clear(&mut self) {
        self.slots.clear();
    }

    /// Free every slot made for a mod in `mods` and return the generations freed.
    pub fn retire_owned_by(&mut self, mods: &BTreeSet<String>) -> Vec<u64> {
        let mut retired = Vec::new();
        for slot in &mut self.slots {
            if slot
                .as_ref()
                .is_some_and(|entry| entry.owner.is_some_and(|id| mods.contains(id)))
                && let Some(entry) = slot.take()
            {
                retired.push(entry.generation);
            }
        }
        retired
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_freed_slot_is_stale_to_its_old_handle_and_another_mod_does_not_own_a_live_one() {
        let mut table = HandleTable::default();
        let (generation, slot) = table.insert(Some("a"), 7).unwrap();
        assert_eq!(table.get(Some("a"), generation, slot), Ok(&7));
        assert_eq!(
            table.get(Some("b"), generation, slot),
            Err(HandleError::NotOwned)
        );
        assert_eq!(
            table.get(None, generation, slot),
            Err(HandleError::NotOwned)
        );
        assert_eq!(
            table.remove(Some("b"), generation, slot),
            Err(HandleError::NotOwned)
        );
        assert_eq!(table.remove(Some("a"), generation, slot), Ok(7));
        assert_eq!(
            table.get(Some("a"), generation, slot),
            Err(HandleError::Stale)
        );
        // The slot is reused under a new generation; the old handle stays stale.
        let (next, reused) = table.insert(Some("a"), 8).unwrap();
        assert_eq!((reused, next > generation), (slot, true));
        assert_eq!(
            table.get(Some("a"), generation, slot),
            Err(HandleError::Stale)
        );
        assert_eq!(table.get(Some("a"), next, 9), Err(HandleError::Stale));
    }

    #[test]
    fn retiring_a_mod_frees_only_its_slots_and_reports_their_generations() {
        let mut table = HandleTable::default();
        let (gone, gone_slot) = table.insert(Some("a"), 1).unwrap();
        let (kept, kept_slot) = table.insert(Some("b"), 2).unwrap();
        let (engine, engine_slot) = table.insert(None, 3).unwrap();
        let retired = table.retire_owned_by(&BTreeSet::from(["a".to_owned()]));
        assert_eq!(retired, vec![gone]);
        assert_eq!(
            table.get(Some("a"), gone, gone_slot),
            Err(HandleError::Stale)
        );
        assert_eq!(table.get(Some("b"), kept, kept_slot), Ok(&2));
        assert_eq!(table.live(engine_slot as usize, engine), Some(&3));
    }
}
