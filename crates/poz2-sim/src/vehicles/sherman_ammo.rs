//! The Sherman's HE and AP shells.
//!
//! *  **Vehicles.** `sherman_ammo_switch_he_shell_mp` / `_ap_shell_mp`: `change_weapon`
//!    to `sherman_m3_75mm_he_shell_mp` / `sherman_m3_75mm_mp`, the main gun disabled for
//!    `duration_time` 6 s, `recharge_time` 10 s. AP: penetration 140/120/100, AoE 2 m;
//!    HE: penetration 25, AoE 4 m (distance 0.5 / 1.25 / 2.25, damage 1 / 0.35 / 0.1).
//!    Vehicle smoke uses the squad's own retail kit ability (`panzer_defensive_smoke`
//!    30 munitions / 38 s, `aec_defensive_smoke` 30 / 40 s, `puma_smoke_screen`, `m20_smoke`
//!    ...) when the card has one, else the legacy Panzer Tactician pop. Minesweepers disarm
//!    an enemy mine within [`MINE_DISARM_RANGE_M`] over the mine's own `defuse_seconds` while
//!    standing or walking slowly; the mine is removed without going off.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use serde::{Deserialize, Serialize};
use crate::*;

/// `sherman_ammo_switch_*_shell_mp` `duration_time`: the main gun is down this long.
pub const SHERMAN_AMMO_SWITCH_SECS: f32 = 6.0;
/// `sherman_ammo_switch_*_shell_mp` `recharge_time`.
pub const SHERMAN_AMMO_RECHARGE_SECS: f32 = 10.0;
/// The M4A3 Sherman squad that carries the switch.
pub const SHERMAN_SQUAD: &str = "m4a3_sherman_squad_mp";
/// `sherman_m3_75mm_he_shell_mp` `weapon_bag/name`.
pub const SHERMAN_HE_NAME: &str = "M3 75mm HE Shells";
/// HE `penetration` near/mid/far.
pub const SHERMAN_HE_PENETRATION: f32 = 25.0;
/// HE `area_effect/area_info/radius`.
pub const SHERMAN_HE_AOE_RADIUS_M: f32 = 4.0;
/// HE `area_effect/distance` near/mid/far.
pub const SHERMAN_HE_AOE_DISTANCE: [f32; 3] = [0.5, 1.25, 2.25];
/// HE `area_effect/damage` near/mid/far.
pub const SHERMAN_HE_AOE_DAMAGE: [f32; 3] = [1.0, 0.35, 0.1];
/// HE `cover_table/tp_garrison_cover/damage_multiplier`.
pub const SHERMAN_HE_GARRISON_DAMAGE_MULT: f32 = 0.35;
/// AP (`sherman_m3_75mm_mp`) `penetration` near/mid/far.
pub const SHERMAN_AP_PENETRATION: [f32; 3] = [140.0, 120.0, 100.0];
/// AP `area_effect/area_info/radius`.
pub const SHERMAN_AP_AOE_RADIUS_M: f32 = 2.0;

/// The Sherman's loaded shell ([`crate::SimCommand::ToggleShermanAmmo`]).
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ShermanAmmoState {
    pub he: bool,
    pub switch_remaining_secs: f32,
    pub recharge_remaining_secs: f32,
    /// The AP gun to put back.
    pub ap_weapon: Option<WeaponStats>,
}

fn is_sherman(sq: &Squad) -> bool {
    if !sq.retail_squad.is_empty() {
        return sq.retail_squad == SHERMAN_SQUAD;
    }
    let n = sq.display_name.to_ascii_lowercase();
    n.contains("sherman") && !n.contains("76") && !n.contains("easy") && !n.contains("firefly")
}

/// The Sherman's HE gun built from its AP gun.
pub fn sherman_he_weapon(ap: &WeaponStats) -> WeaponStats {
    let mut w = ap.clone();
    w.name = SHERMAN_HE_NAME.to_string();
    w.weapon_stem = "sherman_m3_75mm_he_shell_mp".to_string();
    w.pen_near = SHERMAN_HE_PENETRATION;
    w.pen_mid = SHERMAN_HE_PENETRATION;
    w.pen_far = SHERMAN_HE_PENETRATION;
    w.aoe_radius = SHERMAN_HE_AOE_RADIUS_M;
    w.aoe.near_frac = SHERMAN_HE_AOE_DISTANCE[0] / SHERMAN_HE_AOE_RADIUS_M;
    w.aoe.mid_frac = SHERMAN_HE_AOE_DISTANCE[1] / SHERMAN_HE_AOE_RADIUS_M;
    w.aoe.far_frac = SHERMAN_HE_AOE_DISTANCE[2] / SHERMAN_HE_AOE_RADIUS_M;
    w.aoe.mid_mult = SHERMAN_HE_AOE_DAMAGE[1] / SHERMAN_HE_AOE_DAMAGE[0];
    w.aoe.far_mult = SHERMAN_HE_AOE_DAMAGE[2] / SHERMAN_HE_AOE_DAMAGE[0];
    w.cover_table.garrison.damage_multiplier = SHERMAN_HE_GARRISON_DAMAGE_MULT;
    w
}

impl SimWorld {
    // ------------------------------------------------------------- 4. vehicles

    /// The Sherman's shell state: `(HE loaded, switch seconds left, recharge seconds left)`.
    pub fn sherman_ammo(&self, squad_id: SquadId) -> Option<(bool, f32, f32)> {
        let sq = self.squads.get(&squad_id).filter(|s| is_sherman(s))?;
        let st = self.m44.sherman_ammo.get(&sq.id);
        Some(
            st.map(|s| (s.he, s.switch_remaining_secs, s.recharge_remaining_secs))
                .unwrap_or((false, 0.0, 0.0)),
        )
    }

    /// Whether `squad_id` carries the Sherman HE/AP switch.
    pub fn has_sherman_ammo_switch(&self, squad_id: SquadId) -> bool {
        self.squads
            .get(&squad_id)
            .is_some_and(|s| s.models > 0 && is_sherman(s))
    }

    /// The kit card's two shell buttons on a 75 mm Sherman (Milestone 72): load the other
    /// rounds through [`Self::toggle_sherman_ammo`]. `None` for any other tank.
    pub(crate) fn m72_switch_sherman_shells(
        &mut self,
        player_id: PlayerId,
        squad_id: SquadId,
        he: bool,
    ) -> Option<bool> {
        if !self.squads.get(&squad_id).is_some_and(is_sherman) {
            return None;
        }
        let loaded_he = self.m44.sherman_ammo.get(&squad_id).is_some_and(|s| s.he);
        Some(loaded_he != he && self.toggle_sherman_ammo(player_id, squad_id))
    }

    pub(crate) fn toggle_sherman_ammo(&mut self, player_id: PlayerId, squad_id: SquadId) -> bool {
        let Some(sq) = self.squads.get(&squad_id).filter(|s| {
            s.owner == player_id && s.models > 0 && is_sherman(s) && !s.abandoned_vehicle
        }) else {
            return false;
        };
        let mut st = self
            .m44
            .sherman_ammo
            .get(&squad_id)
            .cloned()
            .unwrap_or_default();
        if st.recharge_remaining_secs > 0.0 || st.switch_remaining_secs > 0.0 {
            return false;
        }
        let (x, z) = (sq.x, sq.z);
        let weapon = if st.he {
            st.he = false;
            st.ap_weapon.take().unwrap_or_else(|| sq.weapon.clone())
        } else {
            st.he = true;
            st.ap_weapon = Some(sq.weapon.clone());
            sherman_he_weapon(&sq.weapon)
        };
        st.switch_remaining_secs = SHERMAN_AMMO_SWITCH_SECS;
        st.recharge_remaining_secs = SHERMAN_AMMO_RECHARGE_SECS;
        let he = st.he;
        self.m44.sherman_ammo.insert(squad_id, st);
        if let Some(sq) = self.squads.get_mut(&squad_id) {
            sq.weapon = weapon;
            sq.mag_remaining = sq.weapon.mag_size.max(1);
            sq.shot_cooldown = sq.shot_cooldown.max(SHERMAN_AMMO_SWITCH_SECS);
        }
        self.push_ticker(
            x,
            z,
            if he {
                "HE SHELLS LOADING"
            } else {
                "AP SHELLS LOADING"
            },
            TickerKind::Bounce,
        );
        true
    }

    pub(crate) fn step_sherman_ammo(&mut self) {
        self.m44
            .sherman_ammo
            .retain(|id, _| self.squads.contains_key(id));
        for (id, st) in self.m44.sherman_ammo.iter_mut() {
            st.recharge_remaining_secs = (st.recharge_remaining_secs - SIM_DT).max(0.0);
            if st.switch_remaining_secs > 0.0 {
                st.switch_remaining_secs = (st.switch_remaining_secs - SIM_DT).max(0.0);
                if let Some(sq) = self.squads.get_mut(id) {
                    sq.shot_cooldown = sq.shot_cooldown.max(st.switch_remaining_secs);
                }
            }
        }
    }
}
