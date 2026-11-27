//! Platform callbacks for engine fixtures shared by the gameplay and shell tests.

use crate::{__private::RuleSchema, DimensionSettings, ModEntry, Mods};
use std::sync::OnceLock;

pub type RegisterGameKeys =
    fn(Vec<String>, &[&str], &RuleSchema<'_>, fn(&DimensionSettings) -> bool);

pub type InstallPartsFixture = fn(&[ModEntry]) -> Result<(), Vec<String>>;
pub type WithMods = fn(Mods, Box<dyn FnOnce() + '_>);

// exhaustive: the platform test support supplies every callback when it installs the engine test socket.
pub struct EngineTestPlatform {
    pub register_game_keys: RegisterGameKeys,
    pub install_parts_fixture: InstallPartsFixture,
    pub with_mods: WithMods,
}

impl EngineTestPlatform {
    pub fn new(
        register_game_keys: RegisterGameKeys,
        install_parts_fixture: InstallPartsFixture,
        with_mods: WithMods,
    ) -> Self {
        Self {
            register_game_keys,
            install_parts_fixture,
            with_mods,
        }
    }
}

#[cfg(feature = "testing")]
static PLATFORM: OnceLock<EngineTestPlatform> = OnceLock::new();

pub fn install(platform: EngineTestPlatform) {
    assert!(
        PLATFORM.set(platform).is_ok(),
        "engine test platform installed twice"
    );
}

fn platform() -> &'static EngineTestPlatform {
    PLATFORM
        .get()
        .expect("engine test platform is not installed")
}

pub fn register_game_keys(
    ids: Vec<String>,
    mod_fluids: &[&str],
    schema: &RuleSchema<'_>,
    dimension_shape: fn(&DimensionSettings) -> bool,
) {
    (platform().register_game_keys)(ids, mod_fluids, schema, dimension_shape);
}

pub fn install_parts_fixture(mods: &[ModEntry]) -> Result<(), Vec<String>> {
    (platform().install_parts_fixture)(mods)
}

pub fn with_mods(mods: Mods, run: impl FnOnce()) {
    (platform().with_mods)(mods, Box::new(run));
}
