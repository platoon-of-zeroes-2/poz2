//! The Firefly's Tulip rockets, a paid upgrade.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use crate::Squad;

// ---- BUG-247: Firefly Tulip rockets are a paid upgrade --------------------------------------

/// The Firefly's retail Tulip upgrade (`upgrade/british/firefly_tulip_rocket`): 30
/// munitions, 10 s, in supply; it fits `brit_firefly_tulip_slot_item` and opens
/// `firefly_tulip_rocket_barrage_skill_shot_mp` (gate `squad:firefly_tulip_rocket`).
pub const FIREFLY_TULIP_UPGRADE: &str = "firefly_tulip_rocket";
/// Upgrades the hub put on a squad card against the archive, by JD's call: the Firefly's
/// Tulip rockets are a paid upgrade (BUG-247). Squad-kit audits treat them as intended.
pub const SIM_ADDED_UPGRADES: &[&str] = &[FIREFLY_TULIP_UPGRADE];
pub const FIREFLY_TULIP_COST_MUN: f32 = 30.0;
pub const FIREFLY_TULIP_SECS: f32 = 10.0;
/// `firefly_tulip_rocket_barrage_skill_shot_mp`: two `artillery_attack` actions
/// (hardpoints 3 and 4, one salvo each): a two-rocket volley. 80 munitions, 80 s recharge.
pub const FIREFLY_TULIP_ABILITY: &str = "firefly_tulip_rocket_barrage_skill_shot_mp";
pub const FIREFLY_TULIP_ROCKETS: u8 = 2;
pub const FIREFLY_TULIP_INTERVAL_SECS: f32 = 0.35;

/// Repair a retail kit the extractor cannot read whole (BUG-247): the Firefly's kit lists
/// only the Tank Commander upgrade, so its Tulip gate passed as an unmodeled marker and the
/// rockets were always on, one rocket a volley. This adds the Tulip upgrade and the
/// two-rocket volley. Other kits pass unchanged.
pub fn patch_retail_kit(kit: &mut crate::squad_kits::RetailSquadKit) {
    if !kit
        .abilities
        .iter()
        .any(|a| a.stem == FIREFLY_TULIP_ABILITY)
    {
        return;
    }
    if !kit.upgrades.iter().any(|u| u.stem == FIREFLY_TULIP_UPGRADE) {
        kit.upgrades
            .push(crate::squad_kits::RetailSquadUpgradeSpec {
                stem: FIREFLY_TULIP_UPGRADE.into(),
                display_name: "Tulip Rockets".into(),
                icon_name: "Icons_upgrades_icon_upgrade_british_tulip_rockets".into(),
                ui_pos_raw: 2,
                cost_mun: FIREFLY_TULIP_COST_MUN,
                time_secs: FIREFLY_TULIP_SECS,
                grants_slot_items: vec!["brit_firefly_tulip_slot_item".into()],
                ..Default::default()
            });
    }
    for a in &mut kit.abilities {
        if a.stem == FIREFLY_TULIP_ABILITY {
            a.shells = FIREFLY_TULIP_ROCKETS;
            a.shell_interval_secs = FIREFLY_TULIP_INTERVAL_SECS;
            if !a.gates.iter().any(|g| g == "squad:firefly_tulip_rocket") {
                a.gates.push("squad:firefly_tulip_rocket".into());
                a.requires.and(crate::requirements::Requirement::Squad("firefly_tulip_rocket".into()));
            }
        }
    }
}

impl Squad {
    /// Whether this Firefly has bought its Tulip rockets (BUG-247): render shows the
    /// rocket rails once it has.
    pub fn has_tulip_rockets(&self) -> bool {
        self.installed_upgrades
            .iter()
            .any(|u| u == FIREFLY_TULIP_UPGRADE)
    }
}
