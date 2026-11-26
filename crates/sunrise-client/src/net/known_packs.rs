//! The known packs of configuration: which of the server's packs the client names, and the
//! registry entries it then fills from its own copy of them.
use std::path::Path;
use sunrise_core::identifier::valid_resource_file_path;
use sunrise_protocol::packets::configuration as cfg;

/// `KnownPacksManager.trySelectingPacks`: the packs of the server's list the
/// client has too. Sunrise carries vanilla's core pack (the prepared
/// resources' `data/`), so it names that one when the server offers it, and
/// the server leaves that pack's entries' data out (`fill_known_entries`).
pub(super) fn select_known_packs(offered: Vec<cfg::KnownPack>) -> Vec<cfg::KnownPack> {
    let (namespace, id, version) = sunrise_client_core::core_pack::CORE_PACK;
    offered
        .into_iter()
        .filter(|p| p.namespace == namespace && p.id == id && p.version == version)
        .collect()
}

/// `RegistryDataCollector`: an entry of a pack both sides know comes without
/// its data, which the client reads from its own copy of the pack
/// (`data/<namespace>/<registry path>/<path>.json`, `Registries.elementsDirPath`).
pub(super) fn fill_known_entries(r: &mut cfg::RegistryData, resources: &Path) {
    let (registry_ns, registry_path) = r
        .registry
        .split_once(':')
        .unwrap_or(("minecraft", r.registry.as_str()));
    if !valid_resource_file_path(registry_ns, registry_path) {
        return;
    }
    let dir = if registry_ns == "minecraft" {
        registry_path.to_owned()
    } else {
        format!("{registry_ns}/{registry_path}")
    };
    for entry in r.entries.iter_mut().filter(|e| e.data.is_none()) {
        let (ns, path) = entry
            .id
            .split_once(':')
            .unwrap_or(("minecraft", entry.id.as_str()));
        if !valid_resource_file_path(ns, path) {
            continue;
        }
        let file = resources
            .join("data")
            .join(ns)
            .join(&dir)
            .join(format!("{path}.json"));
        let json = std::fs::read(&file)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok());
        if let Some(json) = json {
            entry.data = Some(sunrise_client_core::json_nbt::json_to_nbt(&json));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sunrise_core::nbt::Tag;

    #[test]
    fn known_entries_only_fill_from_valid_resource_paths() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("data/minecraft/fixture/nested");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("entry.json"), "7").unwrap();

        let mut registry = cfg::RegistryData {
            registry: "minecraft:fixture".into(),
            entries: [
                "minecraft:/nested/entry",
                "minecraft:nested//entry",
                "minecraft:nested/../nested/entry",
                "nested/entry",
            ]
            .into_iter()
            .map(|id| cfg::RegistryEntry {
                id: id.into(),
                data: None,
            })
            .collect(),
        };
        fill_known_entries(&mut registry, root.path());
        let (valid_entry, invalid_entries) = registry.entries.split_last().unwrap();
        for entry in invalid_entries {
            assert_eq!(entry.data, None, "{}", entry.id);
        }
        assert_eq!(valid_entry.data, Some(Tag::Int(7)));

        let mut invalid_registry = cfg::RegistryData {
            registry: "minecraft:fixture//nested".into(),
            entries: vec![cfg::RegistryEntry {
                id: "entry".into(),
                data: None,
            }],
        };
        fill_known_entries(&mut invalid_registry, root.path());
        assert_eq!(invalid_registry.entries[0].data, None);
    }
}
