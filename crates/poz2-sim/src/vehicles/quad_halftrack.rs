//! The M5 half-track's quad .50 upgrade.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use crate::{PlayerId, SimWorld, Squad, SquadId};
use crate::abilities::squad_kit_card::{RetailUpgradeView, UpgradeLockReason};
use crate::protocol::{SimCommand, SquadUpgrade};
use crate::squad_kits::{RetailSquadUpgradeSpec, UpgradeArchetype};

/// Retail M5 Quad .50 entity upgrades, one per army
/// (`attrib/upgrade/{soviet,aef,british}/items/…`): 90 munitions, 30 s, in supply, ui
/// position 1, hotkey F. Their actions switch the hold off (`enable_hold_action
/// switch_on false`) and put `m5_halftrack_quad_50_cal_m2hb_mp` on hardpoint 1; the
/// spawner's `reinforce_radius 20` requires the upgrade absent.
pub const M5_QUAD_STEM_SOVIET: &str = "m5_halftrack_72k_aa_gun_package_mp";
pub const M5_QUAD_STEM_USF: &str = "usf_m5_halftrack_72k_aa_gun_package_mp";
pub const M5_QUAD_STEM_BRITISH: &str = "m5_halftrack_72k_aa_gun_package_british_mp";
/// `ui_info/screen_name` 11007601 in `RelicCoH2.English.ucs`.
pub const M5_QUAD_DISPLAY_NAME: &str = "Anti-air Package";
pub const M5_QUAD_ICON: &str = "Icons_upgrades_icon_upgrade_soviet_quad_50_cal";
pub const M5_QUAD_UI_POSITION: u32 = 1;

/// Whether `stem` is one of the three M5 Quad .50 packages.
pub fn is_m5_quad_stem(stem: &str) -> bool {
    [M5_QUAD_STEM_SOVIET, M5_QUAD_STEM_USF, M5_QUAD_STEM_BRITISH].contains(&stem)
}

/// The Quad .50 package of an M5 squad blueprint (`aef_halftrack_squad_mp`,
/// `m5_halftrack_squad_brits_mp`, `m5_halftrack_squad_mp`).
pub fn m5_quad_stem_for(retail_squad: &str) -> &'static str {
    let s = retail_squad.to_ascii_lowercase();
    if s.contains("aef") || s.contains("usf") {
        M5_QUAD_STEM_USF
    } else if s.contains("brit") {
        M5_QUAD_STEM_BRITISH
    } else {
        M5_QUAD_STEM_SOVIET
    }
}

impl SimWorld {
    /// Upgrade buttons retail lists on the squad's vehicle blueprint (`ebps`
    /// `upgrade_ext/standard_upgrades`) rather than its squad card, so they are not in
    /// [`SimWorld::squad_retail_upgrades`]: the M5's Quad .50 "Anti-air Package" (BUG-086).
    /// The HUD shows them beside the kit upgrades; [`SimCommand::PurchaseSquadKitUpgrade`]
    /// with the view's stem buys one.
    pub fn squad_entity_upgrades(&self, squad_id: SquadId) -> Vec<RetailUpgradeView> {
        self.squads.get(&squad_id).map_or_else(Vec::new, |sq| {
            let mut views = self.m53_entity_upgrade_views(sq);
            views.extend(self.m56_uc_upgrade_views(sq));
            views
        })
    }

    fn m53_entity_upgrade_views(&self, sq: &Squad) -> Vec<RetailUpgradeView> {
        if !sq.is_m5_halftrack() {
            return Vec::new();
        }
        let stem = m5_quad_stem_for(&sq.retail_squad);
        if self
            .squad_kit(sq)
            .is_some_and(|k| k.upgrade(stem).is_some())
        {
            return Vec::new();
        }
        let installed = sq.has_quad_fifty;
        let in_progress = !installed && sq.pending_upgrade == Some(SquadUpgrade::QuadFifty);
        let progress = if installed {
            1.0
        } else if in_progress {
            (1.0 - sq.upgrade_remaining_secs / sq.upgrade_total_secs.max(1e-3)).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let cost_mun = crate::stats::QUAD_FIFTY_COST_MUN;
        let locked_reason = if installed || in_progress {
            None
        } else if sq.pending_upgrade.is_some() || sq.pending_commander_upgrade.is_some() {
            Some(UpgradeLockReason::MutuallyExclusive)
        } else if self
            .players
            .get(sq.owner as usize)
            .is_none_or(|p| p.resources.munitions < cost_mun)
        {
            Some(UpgradeLockReason::Resources)
        } else {
            None
        };
        vec![RetailUpgradeView {
            spec: RetailSquadUpgradeSpec {
                stem: stem.to_string(),
                display_name: M5_QUAD_DISPLAY_NAME.to_string(),
                icon_name: M5_QUAD_ICON.to_string(),
                ui_pos_raw: M5_QUAD_UI_POSITION,
                cost_mun,
                time_secs: crate::stats::QUAD_FIFTY_INSTALL_SECS,
                archetype: UpgradeArchetype::Other,
                weapon_stem: "m5_halftrack_quad_50_cal_m2hb_mp".to_string(),
                ..RetailSquadUpgradeSpec::default()
            },
            installed,
            in_progress,
            progress,
            locked_reason,
        }]
    }

    /// Buy the M5's Quad .50 through its kit button: the legacy upgrade does the work
    /// (passengers climb out, 90 munitions, 30 s). Returns whether it started.
    pub(crate) fn m53_buy_m5_quad(&mut self, player_id: PlayerId, squad_id: SquadId) -> bool {
        // BUG-151 (M58): the package needs supplied territory.
        if self
            .squads
            .get(&squad_id)
            .is_some_and(|s| self.upgrade_out_of_supply(s, m5_quad_stem_for(&s.retail_squad)))
        {
            return false;
        }
        let cmd = SimCommand::UpgradeSquad {
            squad_id,
            upgrade: SquadUpgrade::QuadFifty,
        };
        self.apply_command_now_inner(player_id, &cmd);
        self.squads
            .get(&squad_id)
            .is_some_and(|s| s.pending_upgrade == Some(SquadUpgrade::QuadFifty))
    }
}
