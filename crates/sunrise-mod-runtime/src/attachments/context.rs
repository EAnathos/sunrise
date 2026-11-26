//! The read-only registry lookups an attachment codec receives.
//!
//! NeoForge's `IAttachmentSerializer` reads and writes through a `HolderLookup.Provider`
//! (`AttachmentHolder.serializeAttachments`, `IAttachmentSerializer.read`/`write`). A codec here
//! gets the same: the installed, resolved registry tables, turned into namespaced ids and back.
//! A context offers no world reads, no writes and no host.

use std::sync::OnceLock;

use crate::registry_keys::Names;

/// Which resolved registry a lookup reads.
// hidden: the typed lookups are inherent methods on the key types; this names their table.
#[doc(hidden)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
// no wire: selects a process-local table.
pub enum RegistryTable {
    Blocks,
    Items,
    Fluids,
    EntityTypes,
}

/// Shared handles to the installed resolved registry tables, read-only.
// hidden: built by the owner of the installed tables and read by the typed key lookups.
#[doc(hidden)]
#[derive(Clone, Default)]
// no wire: process-local table handles.
pub struct RegistryTables {
    pub blocks: Option<Names>,
    pub items: Option<Names>,
    pub fluids: Option<Names>,
    pub entity_types: Option<Names>,
}

impl RegistryTables {
    fn names(&self, table: RegistryTable) -> Option<&Names> {
        match table {
            RegistryTable::Blocks => self.blocks.as_ref(),
            RegistryTable::Items => self.items.as_ref(),
            RegistryTable::Fluids => self.fluids.as_ref(),
            RegistryTable::EntityTypes => self.entity_types.as_ref(),
        }
    }

    /// The tables the installed registry holds on this thread, or none before one is installed.
    fn installed() -> Self {
        SOURCE.get().map_or_else(Self::default, |source| source())
    }
}

static SOURCE: OnceLock<fn() -> RegistryTables> = OnceLock::new();

/// Tell the attachment codecs where the installed registry tables are read from. The function
/// is the same for every installation, so setting it again changes nothing; what it returns is
/// read at each encode and decode, never cached.
// hidden: called once by the owner of the installed tables.
#[doc(hidden)]
pub fn install_registry_tables_source(source: fn() -> RegistryTables) {
    let _ = SOURCE.set(source);
}

/// What an attachment encoder may look up while it writes a value (NeoForge's
/// `HolderLookup.Provider` on `IAttachmentSerializer.write`).
///
/// It converts engine holders (`ItemKey`, `BlockKey`, `FluidKey`, `EntityTypeKey`) into
/// namespaced ids with their `to_identifier(&EncodeContext)` methods, and nothing else.
///
/// # What a value may hold
///
/// Registries are fixed for a server's lifetime: `/reload` changes tags and reloadable data,
/// never the registries themselves. Between saves a value therefore keeps engine holders or
/// ids, and the encoder turns holders into ids when it runs. A value must never hold a
/// name-to-index mapping built from these lookups and kept across a restart: the numbers behind
/// a key belong to one run, the ids are what the save file keeps.
///
/// # When it runs
///
/// An encoder runs on the server thread: at the holder's save snapshot (never on a region
/// writer thread), when a copy is made for a respawn, and when a synced value is sent. It does
/// not run when a value is set.
// no wire: process-local lookup handles, never serialized.
pub struct EncodeContext {
    tables: RegistryTables,
    initial: bool,
}

impl EncodeContext {
    /// A context with no registry tables: every lookup answers `None`. For the engine's own
    /// attachment types and for tests that have no installed registry.
    pub fn empty() -> Self {
        Self {
            tables: RegistryTables::default(),
            initial: false,
        }
    }

    /// The installed tables, as a save or copy encoder sees them.
    pub(crate) fn installed() -> Self {
        Self {
            tables: RegistryTables::installed(),
            initial: false,
        }
    }

    /// The installed tables, as a sync encoder sees them. `initial` is true while a client's
    /// first snapshot of the holder is built (NeoForge's `initialSync`).
    pub(crate) fn installed_sync(initial: bool) -> Self {
        Self {
            tables: RegistryTables::installed(),
            initial,
        }
    }

    /// Whether this is the first snapshot a client receives of the holder. Always false for a
    /// save or copy encoder and for a later sync of a changed value.
    pub fn initial_sync(&self) -> bool {
        self.initial
    }

    /// The resolved table behind a typed lookup.
    // hidden: read by the typed key lookups, which own their meaning.
    #[doc(hidden)]
    pub fn names(&self, table: RegistryTable) -> Option<&Names> {
        self.tables.names(table)
    }
}

/// What an attachment decoder may look up while it reads a value (NeoForge's
/// `HolderLookup.Provider` on `IAttachmentSerializer.read`).
///
/// It converts namespaced ids back into engine holders with the key types'
/// `from_identifier(&DecodeContext, &Identifier)`, and nothing else. An id the registry does not
/// hold answers `None`; a decoder decides whether that refuses the value or drops the entry.
/// See [`EncodeContext`] for what a value may hold between saves.
// no wire: process-local lookup handles, never serialized.
pub struct DecodeContext {
    tables: RegistryTables,
}

impl DecodeContext {
    /// A context with no registry tables: every lookup answers `None`.
    pub fn empty() -> Self {
        Self {
            tables: RegistryTables::default(),
        }
    }

    /// The installed tables, as a decoder sees them.
    pub(crate) fn installed() -> Self {
        Self {
            tables: RegistryTables::installed(),
        }
    }

    /// The resolved table behind a typed lookup.
    // hidden: read by the typed key lookups, which own their meaning.
    #[doc(hidden)]
    pub fn names(&self, table: RegistryTable) -> Option<&Names> {
        self.tables.names(table)
    }
}
