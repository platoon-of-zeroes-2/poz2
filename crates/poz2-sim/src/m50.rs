//! Milestone 50: retail mechanics deep audit (veterancy and kill/damage experience,
//! sight and camouflage detection, smoke line of sight against attack-ground, healing,
//! reinforcement and forward retreat points), the fix for BUG-061 (smoke and
//! white-phosphorus waves of off-map strikes) and compact mapless world snapshots for
//! fast reconnects.
//!
//! Retail values read from the live `AttribArchive.sga` (patch 4.0.24336.0):
//!
//! * **Experience.** `tuning.rgd` `reward`: `deal_damage_xp_multiplier` 1.5,
//!   `take_damage_xp_multiplier` 0.5, `resource_multiplier` manpower 1 / fuel 5 /
//!   munitions 0. Every squad's rank thresholds are its own `squad_veterancy_ext`
//!   `experience_value` (Conscripts 480 / 960 / 1920, Grenadiers 560 / 1120 / 2240,
//!   Panzer IV 1950 / 3900 / 7800, Wehrmacht Sniper 720 / 1440 / 2880).
//! * **Camouflage detection (BUG-063).** `sight_ext/detect_camouflage/tp_global` is 10 m
//!   for infantry, snipers, team weapons and tanks, 25 m for scout vehicles, 15 m for the
//!   Bofors and Flak emplacements and 3 m for HQs and base buildings (the sim used 12 m,
//!   18 m for scouts, snipers and minesweepers, and 12 m at the HQ). The Kübelwagen's is 25
//!   m, 45 m in Detection Mode. Each camouflaged unit's own `camouflage_ext`
//!   `detection_radius` (sniper 1, commando 5, Kübelwagen 10, Luchs 15) shows it to any
//!   enemy that close.
//! * **Camouflage revert (BUG-064).** `camouflage_ext` `revert_time` after firing: snipers
//!   6 s, commandos 10 s, recon sniper 3 s, Kübelwagen 5 s, Luchs 15 s (the sim used 4 s and
//!   10 s), ×`revert_multiplier` 2 per new break within `combat_reset_time` 10 s, up to
//!   `revert_max` (20 / 30 / 3 / 10 / 45 s).
//! * **Sight.** `fog_of_war/attacker_reveal_time` 3 s matches the firing reveal. Retail
//!   `sight_package` carries `inner_height` 2.5 at 1 m and `outer_height` -3 at the sight
//!   radius; the sim has no terrain elevation in line of sight (BUG-067, open).
//! * **Smoke.** Direct fire and attack orders need sight, which smoke blocks; attack-ground
//!   fires at the ground through it (checked, no change).
//! * **Reinforcement (BUG-065).** `spawner_ext/reinforce_radius`: Soviet HQ and British HQ
//!   truck 30 m, Wehrmacht and OKW HQ 25 m, other base buildings 20 m (the USF HQ
//!   `rifle_command_mp` too), OKW trucks none; half-tracks 20 m, Sd.Kfz. 250 15 m, OKW
//!   Opel Blitz 25 m, ZiS-6 and WC51 ambulance 20 m. The sim used 24 m for every base
//!   building and 18 m for every half-track, and the reinforcement step ignored radio
//!   beacons, refunding a reinforcement bought there on the next tick.
//! * **Major retreat point (BUG-066).** `officer_retreat_point_mp` is a toggle: it holds
//!   the Major still (`move_enable_modifier` -1, a move interrupts it) and takes
//!   retreating squads after `initial_delay_time` 10 s. The sim fired it as a forced
//!   retreat on a target squad, which never happened, so no point was ever set.
//! * **Healing.** The WC54 heal area and USF medic auto-heal reach 20 m as in the sim; the
//!   heal rates are SCAR-scripted (`AE_MedicHeal`), not in the archive.
//! * **Off-map smoke and white phosphorus (BUG-061).** A smoke mortar round
//!   (`smoke_mortar_round_mp`) spawns `smoke_cloud_mortar` (8 m simbox, `tp_light` cover
//!   8 m), `smoke_shot_block` and `smoke_mortar_los_block` (6.5 m line-of-sight blocking
//!   box), each `duration` 20 s. The off-map white-phosphorus shell
//!   (`offmap_artillery_projectile_white_phosphorous`) spawns `smoke_shot_block` (12 s)
//!   and `smoke_mortar_los_block` (20 s); its weapon
//!   (`rifle_company_white_phosphorous_mp`) adds `damage_over_time` for 19 s over 6 m,
//!   one `pack_howitzer_75mm_white_phosphorous_dot_mp` shot every 0.2 s. That shot has no
//!   penetration, so it always deflects: 0.75 damage to each soldier
//!   (`on_deflected_actions` `damage` 0.75 for infantry, 3.75 per second) and
//!   `posture_speed_modifier` -2 for 1 s (the burn slow).
//! * **Compact snapshots.** On Langres the world snapshot is about 5.5 MB, 4.5 MB of it
//!   the static scenario. [`crate::SimWorld::snapshot_bytes_without_map`] writes a
//!   fingerprint of the static map and only the cover grid the match changes (crushed
//!   hedges, craters, sandbags), and packs the payload with a small LZ77 + range coder.

use std::cell::RefCell;
use std::collections::BTreeMap;

use poz2_map::{CoverGrid, ScenarioMap};
use serde::{Deserialize, Serialize};

use crate::m48::{LIVE_BARRAGE_SMOKE_DAMAGE, RetailSalvoGroup};
use crate::{
    PlayerId, SIM_DT, SIM_TICK_HZ, SimWorld, SmokeCloud, Squad, SquadId, SquadRole, TeamId,
};

// ---- off-map smoke and white-phosphorus waves (BUG-061) -----------------------------------

/// Lifetime of the smoke a smoke or white-phosphorus shell leaves: the retail
/// `smoke_mortar_los_block` `spawn_entity` `duration` (s).
pub const OFFMAP_SMOKE_SECS: f32 = 20.0;
/// Radius of the screen every smoke or white-phosphorus round leaves (m): the box that blocks
/// sight and shots (`smoke_mortar_los_block`, `smoke_shot_block`) reaches 6.5 m from its
/// middle. Milestone 85 (BUG-514): `scale` and `blocking_box` are half extents, as on every
/// wall and hull; the sim halved them again.
pub const SMOKE_ROUND_RADIUS_M: f32 = 6.5;
/// White phosphorus `damage_over_time`: radius (m) and duration (s).
pub const OFFMAP_WP_BURN_RADIUS_M: f32 = 6.0;
pub const OFFMAP_WP_BURN_SECS: f32 = 19.0;
/// White phosphorus burn per soldier: 0.75 every 0.2 s (HP/s).
pub const OFFMAP_WP_BURN_DPS: f32 = 0.75 / 0.2;
/// White phosphorus `posture_speed_modifier` on soldiers in the burn (m/s, added).
pub const OFFMAP_WP_SPEED_ADD: f32 = -2.0;
/// ...re-applied each burn tick for 1 s.
pub const OFFMAP_WP_SLOW_SECS: f32 = 1.0;
/// Seconds each white-phosphorus burn tick keeps a vehicle's weapons off (retail
/// `pack_howitzer_75mm_white_phosphorous_dot_mp` `enable_weapon_modifier`, BUG-070).
pub const OFFMAP_WP_GUNS_OFF_SECS: f32 = 1.0;
/// Slowest a burning soldier walks (fraction of his speed): the engine never stops a
/// squad outright with a speed modifier.
pub const OFFMAP_WP_MIN_SPEED_FRAC: f32 = 0.25;

/// What a non-lethal off-map shell leaves where it lands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum OffmapScreen {
    /// A smoke round: a line-of-sight blocking cloud.
    Smoke,
    /// White phosphorus: a smaller screen and a burn that slows and hurts infantry.
    WhitePhosphorus,
}

impl OffmapScreen {
    /// The screen a barrage action's shell leaves, from its weapon and projectile stems;
    /// `None` for HE (handled as shells), markers and propaganda leaflets.
    pub fn of(group: &RetailSalvoGroup) -> Option<Self> {
        if group.damage() >= LIVE_BARRAGE_SMOKE_DAMAGE {
            return None;
        }
        let projectile = group.shell.as_ref().map_or("", |s| s.projectile.as_str());
        let named = |needle: &str| group.weapon.contains(needle) || projectile.contains(needle);
        if named("white_phosph") {
            Some(Self::WhitePhosphorus)
        } else if named("smoke") {
            Some(Self::Smoke)
        } else {
            None
        }
    }

    pub fn smoke_radius(self) -> f32 {
        SMOKE_ROUND_RADIUS_M
    }
}

/// An off-map smoke or white-phosphorus shell in the air.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PendingScreenShell {
    pub x: f32,
    pub z: f32,
    /// Seconds until it lands (fire time plus incoming flight).
    pub secs: f32,
    pub kind: OffmapScreen,
    pub team: TeamId,
    pub player: PlayerId,
    pub source_name: String,
}

/// Milestone 50 per-match state.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct M50State {
    /// Off-map smoke and white-phosphorus shells still in the air (BUG-061).
    #[serde(default)]
    pub pending_screens: Vec<PendingScreenShell>,
    /// White-phosphorus burns still on the ground: (fire zone id, x, z, owning team).
    #[serde(default)]
    pub wp_burns: Vec<(u32, f32, f32, TeamId)>,
    /// Soldiers slowed by white phosphorus: squad -> seconds of slow left.
    #[serde(default)]
    pub wp_slowed: BTreeMap<SquadId, f32>,
    /// Vehicles whose weapons white phosphorus has switched off: squad -> seconds left
    /// (Milestone 58, BUG-070).
    #[serde(default)]
    pub wp_guns_off: BTreeMap<SquadId, f32>,
    /// Camouflage breaks: squad -> (tick of the last break, revert seconds it drew), for
    /// the retail `revert_multiplier` / `revert_max` escalation inside `combat_reset_time`.
    #[serde(default)]
    pub camo_breaks: BTreeMap<SquadId, (u64, f32)>,
    /// USF Major retreat points (`officer_retreat_point_mp`): Major squad -> point.
    #[serde(default)]
    pub retreat_points: BTreeMap<SquadId, OfficerRetreatPoint>,
}

impl M50State {
    pub fn is_empty(&self) -> bool {
        self.pending_screens.is_empty()
            && self.wp_burns.is_empty()
            && self.wp_slowed.is_empty()
            && self.wp_guns_off.is_empty()
            && self.camo_breaks.is_empty()
            && self.retreat_points.is_empty()
    }
}

/// Movement multiplier for a squad slowed by white phosphorus, `base_speed` its top speed.
pub fn wp_speed_mult(state: &M50State, id: SquadId, base_speed: f32) -> f32 {
    if !state.wp_slowed.contains_key(&id) || base_speed <= 0.0 {
        return 1.0;
    }
    ((base_speed + OFFMAP_WP_SPEED_ADD) / base_speed).max(OFFMAP_WP_MIN_SPEED_FRAC)
}

impl SimWorld {
    /// Queue the smoke or white-phosphorus shells of one off-map action: each lands at its
    /// retail fire time plus its incoming flight, scattered in the action's disc.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn m50_queue_screen_group(
        &mut self,
        kind: OffmapScreen,
        group: &RetailSalvoGroup,
        player: PlayerId,
        team: TeamId,
        name: &str,
        x: f32,
        z: f32,
        time_scale: f32,
        flight: f32,
    ) {
        for fire in self.m48_fire_times(group, time_scale) {
            let r = group.radius.max(0.0) * self.next_rand_f32().sqrt();
            let a = self.next_rand_f32() * std::f32::consts::TAU;
            self.m50.pending_screens.push(PendingScreenShell {
                x: x + r * a.sin(),
                z: z + r * a.cos(),
                secs: fire.max(SIM_DT) + flight,
                kind,
                team,
                player,
                source_name: name.to_string(),
            });
        }
    }

    /// White phosphorus burns at `(x, z)`, costing each soldier in it `dps` health a second.
    pub(crate) fn m50_light_phosphorus(
        &mut self,
        x: f32,
        z: f32,
        team: TeamId,
        dps: f32,
        source: &crate::DamageSource,
    ) {
        let zone = self.next_fx_id;
        let ticks = (OFFMAP_WP_BURN_SECS * SIM_TICK_HZ as f32).round() as u32;
        self.spawn_fire_zone(x, z, OFFMAP_WP_BURN_RADIUS_M, team, ticks, dps, source);
        self.m50.wp_burns.push((zone, x, z, team));
    }

    /// Land the smoke and white-phosphorus shells whose time has come, keep white
    /// phosphorus slowing the soldiers in its burn, and age the slows.
    pub(crate) fn step_m50(&mut self) {
        if self.m50.is_empty() {
            return;
        }
        self.m50_step_camo_breaks();
        self.m50_step_retreat_points();
        let mut landed = Vec::new();
        for s in &mut self.m50.pending_screens {
            s.secs -= SIM_DT;
            if s.secs <= 1e-4 {
                landed.push(s.clone());
            }
        }
        self.m50.pending_screens.retain(|s| s.secs > 1e-4);
        for s in landed {
            let id = self.next_fx_id;
            self.next_fx_id += 1;
            self.smoke_clouds.push(SmokeCloud {
                id,
                x: s.x,
                z: s.z,
                radius: s.kind.smoke_radius(),
                remaining_secs: OFFMAP_SMOKE_SECS,
            });
            if s.kind == OffmapScreen::WhitePhosphorus {
                let source = crate::DamageSource::labeled(
                    s.player,
                    s.source_name.clone(),
                    crate::SquadRole::LineInfantry,
                    true,
                );
                self.m50_light_phosphorus(s.x, s.z, s.team, OFFMAP_WP_BURN_DPS, &source);
            }
        }
        // Burns end with their fire zone.
        let live: std::collections::BTreeSet<u32> = self.fire_zones.iter().map(|f| f.id).collect();
        self.m50.wp_burns.retain(|b| live.contains(&b.0));
        for v in self.m50.wp_slowed.values_mut() {
            *v -= SIM_DT;
        }
        self.m50.wp_slowed.retain(|_, v| *v > 1e-4);
        for v in self.m50.wp_guns_off.values_mut() {
            *v -= SIM_DT;
        }
        self.m50.wp_guns_off.retain(|_, v| *v > 1e-4);
        let r2 = OFFMAP_WP_BURN_RADIUS_M * OFFMAP_WP_BURN_RADIUS_M;
        let burns = self.m50.wp_burns.clone();
        for sq in self.squads.values() {
            if sq.models == 0 || sq.boarded_in.is_some() || sq.garrisoned_in.is_some() {
                continue;
            }
            // Milestone 58 (BUG-070): the same burn tick switches a vehicle's weapons off
            // (`enable_weapon_modifier` -1 on `hardpoint_01`..`04` for 1 s, whatever its
            // state); it neither hurts nor slows the vehicle.
            if sq.role.is_vehicle() {
                if burns
                    .iter()
                    .any(|&(_, bx, bz, _)| crate::dist_sq(sq.x, sq.z, bx, bz) <= r2)
                {
                    self.m50.wp_guns_off.insert(sq.id, OFFMAP_WP_GUNS_OFF_SECS);
                }
                continue;
            }
            // `required_in_state not_retreating`: a retreating squad runs through.
            if sq.retreating {
                continue;
            }
            if burns
                .iter()
                .any(|&(_, bx, bz, _)| crate::dist_sq(sq.x, sq.z, bx, bz) <= r2)
            {
                self.m50.wp_slowed.insert(sq.id, OFFMAP_WP_SLOW_SECS);
            }
        }
    }

    /// Lockstep words of the Milestone 50 state; empty (hash unchanged) when idle.
    pub(crate) fn m50_hash_words(&self) -> Vec<u64> {
        let mut out = Vec::new();
        for s in &self.m50.pending_screens {
            out.push(u64::from(s.x.to_bits()) | u64::from(s.z.to_bits()) << 32);
            out.push(u64::from(s.secs.to_bits()) | (s.kind as u64) << 32 | u64::from(s.team) << 40);
        }
        for b in &self.m50.wp_burns {
            out.push(u64::from(b.0) | u64::from(b.3) << 32);
        }
        for (id, secs) in &self.m50.wp_slowed {
            out.push(u64::from(*id) << 32 | u64::from(secs.to_bits()));
        }
        for (id, secs) in &self.m50.wp_guns_off {
            out.push(u64::from(*id) << 32 | u64::from(secs.to_bits()) | 1 << 63);
        }
        for (id, (tick, secs)) in &self.m50.camo_breaks {
            out.push(u64::from(*id) << 32 | u64::from(secs.to_bits()));
            out.push(*tick);
        }
        for (id, p) in &self.m50.retreat_points {
            out.push(u64::from(*id) << 32 | u64::from(p.owner));
            out.push(u64::from(p.x.to_bits()) | u64::from(p.z.to_bits()) << 32);
            out.push(p.active_tick);
        }
        out
    }
}

// ---- 2. camouflage detection and revert ---------------------------------------------------

/// Retail `sight_ext/detect_camouflage/tp_global` of infantry, snipers, team weapons and
/// tanks alike (m). The sim used 12 m, and 18 m for snipers and minesweepers; retail
/// `detect_specific_camouflage_radius` on minesweepers (+25) is for mines only.
pub const DEFAULT_CAMO_DETECTION_M: f32 = 10.0;
/// ... of the scout vehicles (m): WC51 and WC51 .50 cal, M20, Universal Carrier, M3A1,
/// Sd.Kfz. 221 and 222, Sd.Kfz. 251/20, Kübelwagen and Luchs. The sim used 18 m.
pub const SCOUT_CAMO_DETECTION_M: f32 = 25.0;
/// ... of every army's HQ and base buildings (m). The sim used 12 m.
pub const BASE_CAMO_DETECTION_M: f32 = 3.0;

/// Squads whose first loadout entity detects camouflage farther than
/// [`DEFAULT_CAMO_DETECTION_M`], by `sbps` stem (live `sight_ext`).
pub const RETAIL_CAMO_DETECTION_BY_SBPS: &[(&str, f32)] = &[
    ("dodge_wc51_squad_mp", SCOUT_CAMO_DETECTION_M),
    ("dodge_wc51_50cal_squad_mp", SCOUT_CAMO_DETECTION_M),
    ("m20_utility_car_squad_mp", SCOUT_CAMO_DETECTION_M),
    ("universal_carrier_squad_mp", SCOUT_CAMO_DETECTION_M),
    ("universal_carrier_resupply", SCOUT_CAMO_DETECTION_M),
    ("m3a1_scout_car_squad_mp", SCOUT_CAMO_DETECTION_M),
    ("scout_car_sdkfz221_mp", SCOUT_CAMO_DETECTION_M),
    ("scoutcar_sdkfz222_mp", SCOUT_CAMO_DETECTION_M),
    (
        "sdkfz_251_20_ir_searchlight_halftrack_squad_mp",
        SCOUT_CAMO_DETECTION_M,
    ),
    ("kubelwagen_squad_mp", SCOUT_CAMO_DETECTION_M),
    ("panzer_ii_luchs_squad_mp", SCOUT_CAMO_DETECTION_M),
    ("panzer_ii_luchs_squad_dummy_mp", SCOUT_CAMO_DETECTION_M),
    ("brit_bofors_40mm_autocannon_squad_mp", 15.0),
    ("brit_bofors_40mm_autocannon_squad_commander_mp", 15.0),
    ("flak_emplacement", 15.0),
    ("flak_emplacement_base", 15.0),
];

/// Range at which `seer` sees camouflaged enemies (m): its retail `tp_global` radius, or
/// the Kübelwagen Detection Mode reach when that is on. A hand-built scout vehicle with no
/// retail squad counts as a scout.
pub fn squad_camo_detection_radius(seer: &Squad) -> f32 {
    let base = RETAIL_CAMO_DETECTION_BY_SBPS
        .iter()
        .find(|(s, _)| *s == seer.retail_squad)
        .map(|&(_, r)| r)
        .unwrap_or(
            if seer.retail_squad.is_empty() && seer.role == SquadRole::ScoutVehicle {
                SCOUT_CAMO_DETECTION_M
            } else {
                DEFAULT_CAMO_DETECTION_M
            },
        );
    // Milestone 63 (BUG-214): a rank's retail `detect_global_camouflage_radius` addition
    // (M20 Utility Car Vet 3: +10 m).
    let vet = if seer.vet_level > 0 || seer.upgrade_mods.is_some() {
        seer.vet_mods().detect_camo_add
    } else {
        0.0
    };
    seer.camo_detection_radius().map_or(base, |r| r.max(base)) + vet
}

/// Retail `camouflage_ext` of a camouflaged unit.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CamoProfile {
    /// `revert_time`: seconds before a unit whose camouflage broke may hide again.
    pub revert_secs: f32,
    /// `revert_multiplier`: each new break within `combat_reset_time` multiplies it...
    pub revert_multiplier: f32,
    /// ...up to `revert_max` (s).
    pub revert_max_secs: f32,
    /// `combat_reset_time` (s).
    pub combat_reset_secs: f32,
    /// `detection_radius`: enemies this close see through the camouflage whatever their
    /// own detection radius (m).
    pub detection_radius: f32,
}

const fn camo(
    revert_secs: f32,
    revert_max_secs: f32,
    combat_reset_secs: f32,
    detection_radius: f32,
) -> CamoProfile {
    CamoProfile {
        revert_secs,
        revert_multiplier: 2.0,
        revert_max_secs,
        combat_reset_secs,
        detection_radius,
    }
}

/// Soviet, Wehrmacht and British snipers (`sniper_mp`, `sniper_soldier_mp`,
/// `sniper_british_mp`). The sim held every sniper and commando out of camouflage 4 s.
pub const SNIPER_CAMO: CamoProfile = camo(6.0, 20.0, 10.0, 1.0);
/// Commandos (`commando_mp`).
pub const COMMANDO_CAMO: CamoProfile = camo(10.0, 20.0, 10.0, 5.0);
/// PIAT Commandos (`commando_piat_mp`).
pub const COMMANDO_PIAT_CAMO: CamoProfile = camo(10.0, 30.0, 10.0, 5.0);
/// Recon sniper (`proxy_sniper_recon_mp`, `sniper_recon_mp`).
pub const RECON_SNIPER_CAMO: CamoProfile = camo(3.0, 3.0, 16.0, 1.0);
/// Kübelwagen (`kubelwagen_type_82_mp`). The sim used 10 s from the Luchs gun's
/// `on_fire_actions`; the Kübelwagen MG34 has none.
pub const KUBELWAGEN_CAMO: CamoProfile = camo(5.0, 10.0, 10.0, 10.0);
/// Luchs (`panzer_ii_luchs_sdkfz_123_mp`); its 2 cm gun's `on_fire_actions` also switch
/// camouflage off 10 s, inside the 15 s revert.
pub const LUCHS_CAMO: CamoProfile = camo(15.0, 45.0, 10.0, 15.0);
/// Pathfinders (`pathfinder_recon_mp`, `pathfinder_ir_mp` `camouflage_ext`, BUG-262):
/// revert 3 s, x2 per break up to 30 s, combat reset 16 s, detection radius 1 m.
pub const PATHFINDER_CAMO: CamoProfile = camo(3.0, 30.0, 16.0, 1.0);
/// Longest `combat_reset_time` above: a break older than this escalates nothing.
const CAMO_BREAK_MEMORY_SECS: f32 = 16.0;

/// Camouflage profile by `sbps` stem.
pub const RETAIL_CAMO_BY_SBPS: &[(&str, CamoProfile)] = &[
    ("sniper_squad_mp", SNIPER_CAMO),
    ("sniper_team_mp", SNIPER_CAMO),
    ("sniper_british_squad_mp", SNIPER_CAMO),
    ("commando_squad_mp", COMMANDO_CAMO),
    ("infiltration_commando_squad_mp", COMMANDO_CAMO),
    ("commando_squad_piat_mp", COMMANDO_PIAT_CAMO),
    ("proxy_sniper_squad_mp", RECON_SNIPER_CAMO),
    ("kubelwagen_squad_mp", KUBELWAGEN_CAMO),
    ("panzer_ii_luchs_squad_mp", LUCHS_CAMO),
    ("panzer_ii_luchs_squad_dummy_mp", LUCHS_CAMO),
    (
        "raketenwerfer43_88mm_puppchen_antitank_gun_squad_mp",
        crate::okw_scouting::RAK_CAMO,
    ),
];

/// The camouflage the sim models for `sq` (snipers, commandos, Kübelwagen, Luchs).
pub fn squad_camo_profile(sq: &Squad) -> Option<CamoProfile> {
    if let Some(&(_, p)) = RETAIL_CAMO_BY_SBPS
        .iter()
        .find(|(s, _)| *s == sq.retail_squad)
    {
        return Some(p);
    }
    // BUG-262: Pathfinders ride the USF sniper role but carry their own camouflage.
    if crate::retail_mechanics::is_pathfinder(sq) && sq.role.is_infantry() {
        return Some(PATHFINDER_CAMO);
    }
    if sq.role == SquadRole::Sniper {
        Some(SNIPER_CAMO)
    } else if crate::is_commando_squad(sq) {
        Some(COMMANDO_CAMO)
    } else if sq.role.is_vehicle() && sq.is_kubelwagen() {
        Some(KUBELWAGEN_CAMO)
    } else if sq.role.is_vehicle() && sq.is_luchs() {
        Some(LUCHS_CAMO)
    } else {
        None
    }
}

/// How close `seer` must be to see the camouflaged `target` (m).
pub fn camo_detection_reach(seer: &Squad, target: &Squad) -> f32 {
    let own = squad_camo_profile(target).map_or(0.0, |p| p.detection_radius);
    squad_camo_detection_radius(seer).max(own)
}

impl SimWorld {
    /// Ticks the camouflaged squad `id` stays revealed after firing: its retail
    /// `revert_time`, multiplied by `revert_multiplier` for each break within
    /// `combat_reset_time` of the last one, up to `revert_max`. Firing again while already
    /// revealed restarts the current revert without escalating. `None` for squads with no
    /// modelled camouflage.
    pub(crate) fn m50_camo_break_ticks(&mut self, id: SquadId) -> Option<u32> {
        let sq = self.squads.get(&id)?;
        let p = squad_camo_profile(sq)?;
        let hidden = sq.stealthed;
        let tick = self.tick;
        let reset = (p.combat_reset_secs * SIM_TICK_HZ as f32).round() as u64;
        let secs = match self.m50.camo_breaks.get(&id) {
            Some(&(t, s)) if tick.saturating_sub(t) <= reset => {
                if hidden {
                    (s * p.revert_multiplier).min(p.revert_max_secs)
                } else {
                    s
                }
            }
            _ => p.revert_secs,
        };
        self.m50.camo_breaks.insert(id, (tick, secs));
        Some((secs * SIM_TICK_HZ as f32).round() as u32)
    }

    fn m50_step_camo_breaks(&mut self) {
        if self.m50.camo_breaks.is_empty() {
            return;
        }
        let tick = self.tick;
        let memory = (CAMO_BREAK_MEMORY_SECS * SIM_TICK_HZ as f32).round() as u64;
        let squads = &self.squads;
        self.m50
            .camo_breaks
            .retain(|id, (t, _)| squads.contains_key(id) && tick.saturating_sub(*t) <= memory);
    }
}

// ---- 3. reinforcement radii and the USF Major's retreat point -------------------------------

/// Distance a squad may drift past the retail reinforce radius before a queued
/// reinforcement is refunded (m): the squad centre shifts as each soldier joins.
pub const REINFORCE_STEP_SLACK_M: f32 = 2.0;

/// Retail `spawner_ext/reinforce_radius` of the base building `kind` of `faction` (m; 0:
/// none). Soviet HQ (`hq_mp`) and British HQ truck 30, Wehrmacht and OKW HQs 25, every
/// other base building 20 (the USF HQ is `rifle_command_mp`), the OKW trucks and base
/// bunkers 0. The sim used 24 m for every base building, OKW trucks included.
pub fn base_building_reinforce_radius(faction: crate::Faction, kind: crate::BuildingKind) -> f32 {
    use crate::BuildingKind as K;
    use crate::Faction as F;
    match (faction, kind) {
        (_, K::BaseBunker) => 0.0,
        (F::Soviet | F::British, K::Hq) => 30.0,
        (F::Wehrmacht | F::Okw, K::Hq) => 25.0,
        (F::Okw, _) => 0.0,
        _ => 20.0,
    }
}

/// Transports that reinforce, by `sbps` stem (live `spawner_ext/reinforce_radius` of the
/// hull): Sd.Kfz. 250 15 m, OKW Opel Blitz 25 m, every other 20 m. Half-tracks that do
/// not reinforce in retail are listed at 0 (M15A1, M21 mortar, 250/7 mortar, 251/17,
/// 251/20, Stuka zu Fuss, SWS, ZiS-6 supply truck). The sim used 18 m for every
/// half-track and none of the trucks, carriers or the ambulance.
pub const RETAIL_TRANSPORT_REINFORCE_BY_SBPS: &[(&str, f32)] = &[
    ("m3_halftrack_squad_mp", 20.0),
    ("m3_halftrack_assault_mp", 20.0),
    ("m3_halftrack_squad_assault_mp", 20.0),
    ("aef_halftrack_squad_mp", 20.0),
    ("dodge_wc51_ambulance_squad_mp", 20.0),
    ("m3_halftrack_squad__resupply_mp", 20.0),
    ("m5_halftrack_squad_brits_mp", 20.0),
    ("universal_carrier_resupply", 20.0),
    ("infantry_250_halftrack_mp", 15.0),
    ("mechanized_250_halftrack_mp", 15.0),
    ("mechanized_250_halftrack_grenadiers_mp", 15.0),
    ("sdkfz_251_halftrack_squad_mp", 20.0),
    ("sdkfz_251_halftrack_squad_mp_2", 20.0),
    ("m5_halftrack_squad_mp", 20.0),
    ("m5_halftrack__assault_squad_mp", 20.0),
    ("zis_6_transport_truck_mp", 20.0),
    ("opel_blitz_squad_mp", 25.0),
    ("m15a1_aa_halftrack_squad_mp", 0.0),
    ("m21_mortar_halftrack_squad_mp", 0.0),
    ("mortar_250_halftrack_squad_mp", 0.0),
    ("mortar_250_halftrack_squad_westgerman_mp", 0.0),
    ("sdkfz_251_17_flak_halftrack_squad_mp", 0.0),
    ("sdkfz_251_20_ir_searchlight_halftrack_squad_mp", 0.0),
    ("sdkfz_251_wurfrahmen_40_halftrack_squad_mp", 0.0),
    ("sws_halftrack_squad_mp", 0.0),
    ("zis_6_supply_truck_mp", 0.0),
];

/// Reinforce radius of the transport `sq` (m; 0: it does not reinforce). A half-track
/// with no listed retail squad keeps the standard 20 m; a Quad .50 conversion none.
pub fn transport_reinforce_radius(sq: &Squad) -> f32 {
    if sq.models == 0 || sq.has_quad_fifty || sq.boarded_in.is_some() {
        return 0.0;
    }
    if let Some(&(_, r)) = RETAIL_TRANSPORT_REINFORCE_BY_SBPS
        .iter()
        .find(|(s, _)| *s == sq.retail_squad)
    {
        return r;
    }
    if sq.role == SquadRole::Halftrack {
        20.0
    } else {
        0.0
    }
}

/// `officer_retreat_point_mp`, the USF Major's Establish Retreat Point toggle.
pub const OFFICER_RETREAT_POINT_STEM: &str = "officer_retreat_point_mp";
/// Its `initial_delay_time`: the point takes retreating squads 10 s after it is set (s).
pub const OFFICER_RETREAT_POINT_DELAY_SECS: f32 = 10.0;
/// The Major stands still while the point is up (`move_enable_modifier` -1); a move order
/// interrupts it (`can_interrupt`). Formation shuffle up to this far keeps it (m).
const OFFICER_RETREAT_POINT_DRIFT_M: f32 = 1.5;

/// A USF Major's retreat point.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OfficerRetreatPoint {
    pub owner: PlayerId,
    pub x: f32,
    pub z: f32,
    /// First tick it takes retreating squads.
    pub active_tick: u64,
}

impl SimWorld {
    /// Whether a friendly base building, transport or construction within its retail reach
    /// (plus `slack` m) reinforces a squad of `team` at `(x, z)`. `exclude` skips one squad
    /// (the reinforcing squad itself).
    pub(crate) fn m50_reinforce_anchor_reaches(
        &self,
        team: TeamId,
        x: f32,
        z: f32,
        slack: f32,
        exclude: Option<SquadId>,
    ) -> bool {
        let reach = |ax: f32, az: f32, r: f32| {
            r > 0.0 && crate::dist_sq(x, z, ax, az) <= (r + slack) * (r + slack)
        };
        let building = self.buildings.iter().any(|b| {
            b.team == team
                && b.is_complete()
                && b.hp > 0.0
                && self.players.get(b.owner as usize).is_some_and(|p| {
                    reach(b.x, b.z, base_building_reinforce_radius(p.faction, b.kind))
                })
        });
        building
            || self.squads.values().any(|s| {
                // Milestone 63 (BUG-214): retail `reinforce_radius_modifier` of a rank
                // (half-tracks Vet 2: x1.2).
                s.team == team
                    && Some(s.id) != exclude
                    && reach(s.x, s.z, {
                        let r = transport_reinforce_radius(s);
                        if r > 0.0 && s.vet_level > 0 {
                            r * s.vet_mods().reinforce_radius_mult
                        } else {
                            r
                        }
                    })
            })
            || self
                .retail_reinforce_anchors()
                .iter()
                .any(|&(t, ax, az, r2)| t == team && reach(ax, az, r2.sqrt()))
    }

    /// Whether the squad may keep reinforcing where it stands: an anchor in reach (with
    /// [`REINFORCE_STEP_SLACK_M`]), or, for airborne squads, their radio beacon. The
    /// reinforcement step used to ignore radio beacons, so a paid reinforcement at a beacon
    /// was refunded on the next tick.
    pub(crate) fn m50_squad_keeps_reinforcing(&self, sq: &Squad) -> bool {
        self.m50_reinforce_anchor_reaches(sq.team, sq.x, sq.z, REINFORCE_STEP_SLACK_M, Some(sq.id))
            || self.radio_beacon_reinforces(sq)
    }

    /// Set the Major's retreat point where he stands (Establish Retreat Point).
    pub(crate) fn m50_establish_retreat_point(&mut self, squad_id: SquadId) -> bool {
        let delay = (OFFICER_RETREAT_POINT_DELAY_SECS * SIM_TICK_HZ as f32).round() as u64;
        let tick = self.tick;
        let Some(sq) = self.squads.get_mut(&squad_id) else {
            return false;
        };
        sq.waypoints.clear();
        sq.target_pos = None;
        sq.cur_speed = 0.0;
        let point = OfficerRetreatPoint {
            owner: sq.owner,
            x: sq.x,
            z: sq.z,
            active_tick: tick + delay,
        };
        self.m50.retreat_points.insert(squad_id, point);
        true
    }

    /// Fold the Major's retreat point and switch his toggle off.
    pub(crate) fn m50_fold_retreat_point(&mut self, squad_id: SquadId) {
        if self.m50.retreat_points.remove(&squad_id).is_some()
            && let Some(s) = self.m23.squads.get_mut(&squad_id)
        {
            s.active_toggles.remove(OFFICER_RETREAT_POINT_STEM);
        }
    }

    fn m50_step_retreat_points(&mut self) {
        let r2 = OFFICER_RETREAT_POINT_DRIFT_M * OFFICER_RETREAT_POINT_DRIFT_M;
        let folded: Vec<SquadId> = self
            .m50
            .retreat_points
            .iter()
            .filter(|(id, p)| {
                let holds = self.squads.get(id).is_some_and(|s| {
                    s.models > 0
                        && !s.retreating
                        && s.boarded_in.is_none()
                        && s.target_pos.is_none()
                        && s.waypoints.is_empty()
                        && crate::dist_sq(s.x, s.z, p.x, p.z) <= r2
                });
                let toggled = self
                    .m23
                    .squads
                    .get(id)
                    .is_some_and(|k| k.active_toggles.contains(OFFICER_RETREAT_POINT_STEM));
                !(holds && toggled)
            })
            .map(|(id, _)| *id)
            .collect();
        for id in folded {
            self.m50_fold_retreat_point(id);
        }
    }

    /// `player_id`'s Major retreat points that take retreating squads now.
    pub fn officer_retreat_points(&self, player_id: PlayerId) -> Vec<(f32, f32)> {
        self.m50
            .retreat_points
            .values()
            .filter(|p| p.owner == player_id && self.tick >= p.active_tick)
            .map(|p| (p.x, p.z))
            .collect()
    }
}

// ---- compact mapless snapshots ------------------------------------------------------------

/// First bytes of a compact (mapless, packed) world snapshot.
pub const COMPACT_SNAPSHOT_MAGIC: &[u8; 8] = b"OC2SNAPM";
/// Compact snapshot layout version.
pub const COMPACT_SNAPSHOT_VERSION: u32 = 1;
/// Header: magic, version, payload FNV-1a, unpacked length.
const COMPACT_HEADER_LEN: usize = 8 + 4 + 8 + 8;
/// Largest unpacked payload a compact snapshot may claim (guards a damaged header).
const COMPACT_MAX_RAW_LEN: u64 = 1 << 31;

/// How the world's scenario map field is written and read.
#[allow(
    clippy::large_enum_variant,
    reason = "one per thread, in a thread_local RefCell"
)]
enum MapCodec {
    Full,
    /// Write a fingerprint of the static map and its live cover grid.
    Elide,
    /// Read a stub, rebuilding the map from this one.
    Restore(Option<ScenarioMap>),
}

thread_local! {
    static MAP_CODEC: RefCell<MapCodec> = const { RefCell::new(MapCodec::Full) };
}

/// Sets the map codec for the current thread until dropped.
struct MapCodecScope;

impl MapCodecScope {
    fn enter(mode: MapCodec) -> Self {
        MAP_CODEC.with(|c| *c.borrow_mut() = mode);
        Self
    }

    /// Whether the restore map is still unused (the payload carried no map field).
    fn restore_unused(&self) -> bool {
        MAP_CODEC.with(|c| matches!(&*c.borrow(), MapCodec::Restore(Some(_))))
    }
}

impl Drop for MapCodecScope {
    fn drop(&mut self) {
        MAP_CODEC.with(|c| *c.borrow_mut() = MapCodec::Full);
    }
}

#[derive(Serialize)]
struct MapStubRef<'a> {
    fingerprint: u64,
    cover: &'a CoverGrid,
}

#[derive(Deserialize)]
struct MapStub {
    fingerprint: u64,
    cover: CoverGrid,
}

/// FNV-1a over everything of `map` but its cover grid: the parts of a scenario a match
/// never changes. Two peers holding the same scenario file agree on it.
pub fn static_map_fingerprint(map: &ScenarioMap) -> Result<u64, String> {
    let parts = (
        &map.vfs_base,
        &map.info,
        &map.heightfield,
        &map.impass,
        &map.territory,
        &map.placed_entities,
        &map.terrain_layers,
        &map.terrain_decals,
        &map.terrain_splines,
    );
    crate::m40::codec::to_bytes(&parts)
        .map(|b| crate::fnv1a(&b))
        .map_err(|e| format!("map fingerprint: {e}"))
}

/// Serde for the world's `Arc<ScenarioMap>`: the whole map, unless a compact snapshot is
/// being written or read on this thread.
pub(crate) mod serde_world_map {
    use super::{MAP_CODEC, MapCodec, MapStub, MapStubRef, static_map_fingerprint};
    use poz2_map::ScenarioMap;
    use serde::{
        Deserialize, Deserializer, Serialize, Serializer, de::Error as _, ser::Error as _,
    };
    use std::sync::Arc;

    pub fn serialize<S: Serializer>(map: &Arc<ScenarioMap>, s: S) -> Result<S::Ok, S::Error> {
        let elide = MAP_CODEC.with(|c| matches!(&*c.borrow(), MapCodec::Elide));
        if elide {
            let fingerprint = static_map_fingerprint(map).map_err(S::Error::custom)?;
            MapStubRef {
                fingerprint,
                cover: &map.cover,
            }
            .serialize(s)
        } else {
            ScenarioMap::serialize(map, s)
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Arc<ScenarioMap>, D::Error> {
        let supplied = MAP_CODEC.with(|c| match &mut *c.borrow_mut() {
            MapCodec::Restore(slot) => Some(slot.take()),
            _ => None,
        });
        match supplied {
            None => ScenarioMap::deserialize(d).map(Arc::new),
            Some(None) => Err(D::Error::custom("compact snapshot: a second map field")),
            Some(Some(mut map)) => {
                let stub = MapStub::deserialize(d)?;
                let fingerprint = static_map_fingerprint(&map).map_err(D::Error::custom)?;
                if fingerprint != stub.fingerprint {
                    return Err(D::Error::custom(
                        "compact snapshot: the supplied map is not the snapshot's scenario",
                    ));
                }
                map.cover = stub.cover;
                Ok(Arc::new(map))
            }
        }
    }
}

impl SimWorld {
    /// The world snapshot without its static scenario map, packed: the bytes a host sends a
    /// reconnecting peer that already has the map. [`SimWorld::from_snapshot_bytes_with_map`]
    /// restores a world whose `state_hash` and every later step match this one's. The
    /// cover grid (the part of the map a match changes) travels in the snapshot; the rest is
    /// checked against the peer's map by fingerprint. The same world gives the same bytes.
    pub fn snapshot_bytes_without_map(&self) -> Result<Vec<u8>, String> {
        let raw = {
            let _scope = MapCodecScope::enter(MapCodec::Elide);
            let mut enc = crate::m40::codec::Encoder::with_capacity(1 << 20);
            self.serialize(&mut enc)
                .map_err(|e| format!("compact snapshot: {e}"))?;
            enc.out
        };
        let packed = lz::compress(&raw);
        let mut out = Vec::with_capacity(COMPACT_HEADER_LEN + packed.len());
        out.extend_from_slice(COMPACT_SNAPSHOT_MAGIC);
        out.extend_from_slice(&COMPACT_SNAPSHOT_VERSION.to_le_bytes());
        out.extend_from_slice(&crate::fnv1a(&raw).to_le_bytes());
        out.extend_from_slice(&(raw.len() as u64).to_le_bytes());
        out.extend_from_slice(&packed);
        Ok(out)
    }

    /// Rebuild a world from [`SimWorld::snapshot_bytes_without_map`] and the scenario `map`
    /// it was played on (as loaded from the archive). Fails when `map` is another scenario.
    pub fn from_snapshot_bytes_with_map(
        bytes: &[u8],
        map: ScenarioMap,
    ) -> Result<SimWorld, String> {
        if bytes.len() < COMPACT_HEADER_LEN || &bytes[..8] != COMPACT_SNAPSHOT_MAGIC {
            return Err("not an POZ2 compact world snapshot".into());
        }
        let word = |at: usize| u64::from_le_bytes(bytes[at..at + 8].try_into().unwrap_or_default());
        let version = u32::from_le_bytes(bytes[8..12].try_into().unwrap_or_default());
        if version != COMPACT_SNAPSHOT_VERSION {
            return Err(format!(
                "compact snapshot version {version}, expected {COMPACT_SNAPSHOT_VERSION}"
            ));
        }
        let (sum, raw_len) = (word(12), word(20));
        if raw_len > COMPACT_MAX_RAW_LEN {
            return Err("compact snapshot claims an impossible size".into());
        }
        let raw = lz::decompress(&bytes[COMPACT_HEADER_LEN..], raw_len as usize)?;
        if crate::fnv1a(&raw) != sum {
            return Err("compact snapshot checksum mismatch".into());
        }
        let scope = MapCodecScope::enter(MapCodec::Restore(Some(map)));
        let mut dec = crate::m40::codec::Decoder::new(&raw);
        let world =
            SimWorld::deserialize(&mut dec).map_err(|e| format!("compact snapshot: {e}"))?;
        if !dec.is_empty() {
            return Err("compact snapshot has trailing bytes".into());
        }
        if scope.restore_unused() {
            return Err("compact snapshot carries no map field".into());
        }
        Ok(world)
    }
}

/// A small LZ77 coder with an adaptive binary range coder (the LZMA scheme, cut down):
/// literals coded in the context of the byte before, matches as gamma-coded lengths and
/// distances, and a repeat-last-distance match for strided tables.
pub(crate) mod lz {
    const MIN_MATCH: usize = 4;
    const MAX_MATCH: usize = 1 << 16;
    const WINDOW: usize = 1 << 21;
    const HASH_BITS: u32 = 17;
    const CHAIN: usize = 24;
    const PROB_INIT: u16 = 1024;
    const TOP: u32 = 1 << 24;

    struct Enc {
        low: u64,
        range: u32,
        cache: u8,
        cache_size: u64,
        out: Vec<u8>,
    }

    impl Enc {
        fn new(cap: usize) -> Self {
            Self {
                low: 0,
                range: u32::MAX,
                cache: 0,
                cache_size: 1,
                out: Vec::with_capacity(cap),
            }
        }

        fn shift_low(&mut self) {
            if self.low < 0xFF00_0000 || self.low >= 1 << 32 {
                let carry = (self.low >> 32) as u8;
                let mut temp = self.cache;
                loop {
                    self.out.push(temp.wrapping_add(carry));
                    temp = 0xFF;
                    self.cache_size -= 1;
                    if self.cache_size == 0 {
                        break;
                    }
                }
                self.cache = ((self.low >> 24) & 0xFF) as u8;
            }
            self.cache_size += 1;
            self.low = (self.low & 0x00FF_FFFF) << 8;
        }

        fn bit(&mut self, p: &mut u16, b: u32) {
            let bound = (self.range >> 11) * u32::from(*p);
            if b == 0 {
                self.range = bound;
                *p += (2048 - *p) >> 5;
            } else {
                self.low += u64::from(bound);
                self.range -= bound;
                *p -= *p >> 5;
            }
            while self.range < TOP {
                self.range <<= 8;
                self.shift_low();
            }
        }

        fn direct(&mut self, v: u32, n: u32) {
            for i in (0..n).rev() {
                self.range >>= 1;
                if (v >> i) & 1 == 1 {
                    self.low += u64::from(self.range);
                }
                while self.range < TOP {
                    self.range <<= 8;
                    self.shift_low();
                }
            }
        }

        fn tree(&mut self, probs: &mut [u16], v: u32, bits: u32) {
            let mut m = 1usize;
            for i in (0..bits).rev() {
                let b = (v >> i) & 1;
                self.bit(&mut probs[m], b);
                m = (m << 1) | b as usize;
            }
        }

        fn finish(mut self) -> Vec<u8> {
            for _ in 0..5 {
                self.shift_low();
            }
            self.out
        }
    }

    struct Dec<'a> {
        src: &'a [u8],
        pos: usize,
        range: u32,
        code: u32,
    }

    impl<'a> Dec<'a> {
        fn new(src: &'a [u8]) -> Self {
            let mut d = Self {
                src,
                pos: 0,
                range: u32::MAX,
                code: 0,
            };
            for _ in 0..5 {
                d.code = (d.code << 8) | d.byte();
            }
            d
        }

        fn byte(&mut self) -> u32 {
            let b = self.src.get(self.pos).copied().unwrap_or(0);
            self.pos += 1;
            u32::from(b)
        }

        fn bit(&mut self, p: &mut u16) -> u32 {
            let bound = (self.range >> 11) * u32::from(*p);
            let b = if self.code < bound {
                self.range = bound;
                *p += (2048 - *p) >> 5;
                0
            } else {
                self.code -= bound;
                self.range -= bound;
                *p -= *p >> 5;
                1
            };
            while self.range < TOP {
                self.range <<= 8;
                self.code = (self.code << 8) | self.byte();
            }
            b
        }

        fn direct(&mut self, n: u32) -> u32 {
            let mut v = 0u32;
            for _ in 0..n {
                self.range >>= 1;
                let b = if self.code >= self.range {
                    self.code -= self.range;
                    1
                } else {
                    0
                };
                v = (v << 1) | b;
                while self.range < TOP {
                    self.range <<= 8;
                    self.code = (self.code << 8) | self.byte();
                }
            }
            v
        }

        fn tree(&mut self, probs: &mut [u16], bits: u32) -> u32 {
            let mut m = 1usize;
            for _ in 0..bits {
                m = (m << 1) | self.bit(&mut probs[m]) as usize;
            }
            (m - (1 << bits)) as u32
        }
    }

    /// Adaptive probabilities shared by the coder and the decoder.
    struct Model {
        is_match: [u16; 2],
        is_rep: [u16; 2],
        literal: Vec<u16>,
        len_slot: [u16; 32],
        len_bits: [[u16; 18]; 18],
        dist_slot: [[u16; 64]; 4],
        dist_low: [[u16; 4]; 33],
    }

    impl Model {
        fn new() -> Self {
            Self {
                is_match: [PROB_INIT; 2],
                is_rep: [PROB_INIT; 2],
                literal: vec![PROB_INIT; 256 * 256],
                len_slot: [PROB_INIT; 32],
                len_bits: [[PROB_INIT; 18]; 18],
                dist_slot: [[PROB_INIT; 64]; 4],
                dist_low: [[PROB_INIT; 4]; 33],
            }
        }
    }

    fn bit_len(v: u32) -> u32 {
        32 - v.leading_zeros()
    }

    fn len_ctx(len: usize) -> usize {
        (len - MIN_MATCH).min(3)
    }

    fn encode_len(e: &mut Enc, m: &mut Model, len: usize) {
        let v = (len - MIN_MATCH + 1) as u32;
        let n = bit_len(v);
        e.tree(&mut m.len_slot, n - 1, 4);
        for i in (0..n - 1).rev() {
            e.bit(&mut m.len_bits[n as usize][i as usize], (v >> i) & 1);
        }
    }

    fn decode_len(d: &mut Dec, m: &mut Model) -> usize {
        let n = d.tree(&mut m.len_slot, 4) + 1;
        let mut v = 1u32;
        for i in (0..n - 1).rev() {
            v = (v << 1) | d.bit(&mut m.len_bits[n as usize][i as usize]);
        }
        v as usize + MIN_MATCH - 1
    }

    fn encode_dist(e: &mut Enc, m: &mut Model, dist: usize, len: usize) {
        let v = dist as u32; // >= 1
        let n = bit_len(v);
        e.tree(&mut m.dist_slot[len_ctx(len)], n - 1, 5);
        let low_bits = (n - 1).min(4);
        let high_bits = n - 1 - low_bits;
        if high_bits > 0 {
            e.direct((v >> low_bits) & ((1 << high_bits) - 1), high_bits);
        }
        for i in (0..low_bits).rev() {
            e.bit(&mut m.dist_low[n as usize][i as usize], (v >> i) & 1);
        }
    }

    fn decode_dist(d: &mut Dec, m: &mut Model, len: usize) -> usize {
        let n = d.tree(&mut m.dist_slot[len_ctx(len)], 5) + 1;
        let low_bits = (n - 1).min(4);
        let high_bits = n - 1 - low_bits;
        let mut v = 1u32;
        if high_bits > 0 {
            v = (v << high_bits) | d.direct(high_bits);
        }
        for i in (0..low_bits).rev() {
            v = (v << 1) | d.bit(&mut m.dist_low[n as usize][i as usize]);
        }
        v as usize
    }

    fn hash4(s: &[u8], i: usize) -> usize {
        let w = u32::from_le_bytes([s[i], s[i + 1], s[i + 2], s[i + 3]]);
        (w.wrapping_mul(0x9E37_79B1) >> (32 - HASH_BITS)) as usize
    }

    fn match_len(s: &[u8], a: usize, b: usize, max: usize) -> usize {
        let mut n = 0;
        while n < max && s[a + n] == s[b + n] {
            n += 1;
        }
        n
    }

    /// Pack `src`.
    pub fn compress(src: &[u8]) -> Vec<u8> {
        let mut e = Enc::new(src.len() / 4 + 16);
        let mut m = Model::new();
        let mut head = vec![u32::MAX; 1 << HASH_BITS];
        let mut prev = vec![u32::MAX; src.len()];
        let mut state = 0usize;
        let mut rep = 0usize;
        let mut i = 0usize;
        let insert = |head: &mut [u32], prev: &mut [u32], at: usize| {
            if at + MIN_MATCH <= src.len() {
                let h = hash4(src, at);
                prev[at] = head[h];
                head[h] = at as u32;
            }
        };
        while i < src.len() {
            let max = (src.len() - i).min(MAX_MATCH);
            let (mut best_len, mut best_dist) = (0usize, 0usize);
            let mut rep_len = 0usize;
            if max >= MIN_MATCH {
                if rep > 0 && rep <= i {
                    rep_len = match_len(src, i - rep, i, max);
                }
                let mut cand = head[hash4(src, i)];
                let mut steps = 0;
                while cand != u32::MAX && steps < CHAIN {
                    let c = cand as usize;
                    if i - c > WINDOW {
                        break;
                    }
                    let l = match_len(src, c, i, max);
                    if l > best_len {
                        best_len = l;
                        best_dist = i - c;
                        if l == max {
                            break;
                        }
                    }
                    cand = prev[c];
                    steps += 1;
                }
            }
            // A repeat match is cheaper: take it unless a new distance is clearly longer.
            let take_rep = rep_len >= MIN_MATCH && rep_len + 2 >= best_len;
            if take_rep || best_len >= MIN_MATCH {
                let (len, dist) = if take_rep {
                    (rep_len, rep)
                } else {
                    (best_len, best_dist)
                };
                e.bit(&mut m.is_match[state], 1);
                e.bit(&mut m.is_rep[state], u32::from(take_rep));
                encode_len(&mut e, &mut m, len);
                if !take_rep {
                    encode_dist(&mut e, &mut m, dist, len);
                }
                rep = dist;
                state = 1;
                for k in i..i + len {
                    insert(&mut head, &mut prev, k);
                }
                i += len;
            } else {
                e.bit(&mut m.is_match[state], 0);
                let ctx = if i > 0 { usize::from(src[i - 1]) } else { 0 };
                e.tree(
                    &mut m.literal[ctx * 256..ctx * 256 + 256],
                    u32::from(src[i]),
                    8,
                );
                state = 0;
                insert(&mut head, &mut prev, i);
                i += 1;
            }
        }
        e.finish()
    }

    /// Unpack `raw_len` bytes from `src`.
    pub fn decompress(src: &[u8], raw_len: usize) -> Result<Vec<u8>, String> {
        let mut out: Vec<u8> = Vec::with_capacity(raw_len);
        let mut d = Dec::new(src);
        let mut m = Model::new();
        let mut state = 0usize;
        let mut rep = 0usize;
        while out.len() < raw_len {
            if d.pos > src.len() + 8 {
                return Err("compact snapshot: packed data ends early".into());
            }
            if d.bit(&mut m.is_match[state]) == 0 {
                let ctx = out.last().map_or(0, |&b| usize::from(b));
                let b = d.tree(&mut m.literal[ctx * 256..ctx * 256 + 256], 8);
                out.push(b as u8);
                state = 0;
                continue;
            }
            let is_rep = d.bit(&mut m.is_rep[state]) == 1;
            let len = decode_len(&mut d, &mut m);
            let dist = if is_rep {
                rep
            } else {
                decode_dist(&mut d, &mut m, len)
            };
            if dist == 0 || dist > out.len() || len > raw_len - out.len() {
                return Err("compact snapshot: damaged packed data".into());
            }
            let from = out.len() - dist;
            for k in 0..len {
                let b = out[from + k];
                out.push(b);
            }
            rep = dist;
            state = 1;
        }
        Ok(out)
    }
}
