//! Two Vet 1 tricks of the Oberkommando West, from `AttribArchive.sga` (patch 4.0.24336.0):
//!
//! * **The Raketenwerfer's net** (`rakten_camouflage_mp`, a toggle). Hidden 5.5 s after the
//!   last shot, wherever it stands, and as long as it is hidden it cannot move
//!   (`speed_maximum_modifier 0`): the net comes off before the gun goes anywhere. It shoots
//!   out of hiding by itself. From Vet 3 the first shot after ten quiet seconds does 25% more
//!   damage and always penetrates (`camouflage_ext/first_strike_actions`).
//! * **The Kubelwagen's Detection Mode** (`kubelwagen_detection_mp`, a toggle) switches its
//!   `extended_sight` on: "Enemy units, even while camouflaged, are visible on the mini-map",
//!   infantry within 80 m. A dot on the owner's minimap, not a view of the ground: nobody can
//!   shoot at it for that, and his team mates do not see it.
//! * **The Sd.Kfz. 251/20 "Uhu"** has the same sense switched on for good, within 90 m and for
//!   vehicles too. Its 15-munitions sweep (`detection_ir_half_track_mp`) shows them on the
//!   ground as well ([`crate::abilities::ability_orders::DETECTORS`]).

use crate::visibility::camouflage::CamoProfile;
use crate::combat::captured_weapons::is_raketenwerfer;
use crate::{PlayerId, SIM_TICK_HZ, SimWorld, Squad, SquadId, dist_sq};

/// `rakten_camouflage_mp`.
pub(crate) const RAK_NET_STEM: &str = "rakten_camouflage_mp";
/// Its `required_in_state/in_combat_since` (s).
const RAK_NET_CALM_SECS: f32 = 5.5;
/// `first_strike_actions`: from this rank on, after so many quiet seconds.
const RAK_STRIKE_VET: u8 = 3;
const RAK_STRIKE_CALM_SECS: f32 = 10.0;
/// `damage_weapon_modifier` of the first strike.
pub(crate) const RAK_STRIKE_DAMAGE_MULT: f32 = 1.25;
/// Its `weapon_penetration_modifier` adds 100,000: no armour stops that.
pub(crate) const RAK_STRIKE_PENETRATION: f32 = 100_000.0;
/// `camouflage_ext` of `raketenwerfer43_88mm_puppchen_antitank_gun_mp`.
pub const RAK_CAMO: CamoProfile = CamoProfile {
    revert_secs: 1.5,
    revert_multiplier: 8.0,
    revert_max_secs: 25.0,
    combat_reset_secs: 8.0,
    detection_radius: 10.0,
};

/// `kubelwagen_detection_mp`.
pub(crate) const KUBELWAGEN_DETECTION_STEM: &str = "kubelwagen_detection_mp";
/// Its `required_squad_veterancy/veterancy_rank`.
pub const KUBELWAGEN_DETECTION_VET: u8 = 1;
/// `kubelwagen_type_82_mp` `sight_ext/extended_sight_radius` (m).
pub const KUBELWAGEN_CONTACT_RADIUS_M: f32 = 80.0;

/// The infrared searchlight half-track.
pub const UHU_SBPS: &str = "sdkfz_251_20_ir_searchlight_halftrack_squad_mp";
/// `halftrack_sdkfz_251_20_ir_searchlight_mp` `sight_ext/extended_sight_radius` (m).
pub const UHU_CONTACT_RADIUS_M: f32 = 90.0;

/// An enemy a Kubelwagen in Detection Mode or an infrared half-track shows on its owner's
/// minimap.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct MinimapContact {
    /// Whose minimap.
    pub owner: PlayerId,
    pub x: f32,
    pub z: f32,
}

fn ticks(secs: f32) -> u64 {
    (secs * SIM_TICK_HZ as f32).round() as u64
}

impl SimWorld {
    /// Whether the net of Raketenwerfer `sq` is switched on.
    pub fn rak_net_on(&self, sq: &Squad) -> bool {
        is_raketenwerfer(sq)
            && self
                .m23
                .squads
                .get(&sq.id)
                .is_some_and(|s| s.active_toggles.contains(RAK_NET_STEM))
    }

    /// Per tick after the stealth pass: who is hidden under a net.
    pub(crate) fn step_rak_nets(&mut self) {
        let netted: Vec<SquadId> = self
            .squads
            .values()
            .filter(|s| self.rak_net_on(s))
            .map(|s| s.id)
            .collect();
        let tick = self.tick;
        for id in netted {
            let Some(sq) = self.squads.get_mut(&id) else {
                continue;
            };
            let calm = sq
                .last_combat_tick
                .is_none_or(|t| tick.saturating_sub(t) >= ticks(RAK_NET_CALM_SECS));
            sq.stealthed = sq.models > 0
                && !sq.retreating
                && sq.boarded_in.is_none()
                && sq.garrisoned_in.is_none()
                && calm
                && sq.stealth_reveal_ticks == 0;
        }
    }

    /// Whether the shot `sq` is about to fire is a first strike out from under the net.
    pub(crate) fn rak_first_strike(&self, sq: &Squad) -> bool {
        sq.stealthed
            && sq.vet_level >= RAK_STRIKE_VET
            && self.rak_net_on(sq)
            && sq
                .last_combat_tick
                .is_none_or(|t| self.tick.saturating_sub(t) >= ticks(RAK_STRIKE_CALM_SECS))
    }

    /// Whether Kubelwagen `sq` looks for enemies now, by either of its two orders.
    pub(crate) fn detects(&self, sq: &Squad) -> bool {
        sq.models > 0
            && sq.is_kubelwagen()
            && sq.vet_level >= KUBELWAGEN_DETECTION_VET
            && (sq.vehicle_detection
                || self.m23.squads.get(&sq.id).is_some_and(|s| {
                    s.active_toggles.contains(KUBELWAGEN_DETECTION_STEM)
                        || s.active_buffs.contains_key(KUBELWAGEN_DETECTION_STEM)
                }))
    }

    /// The enemies on the minimap of `player`, by squad id: the infantry his Kubelwagens in
    /// Detection Mode find within 80 m and everything his infrared half-tracks find within
    /// 90 m, camouflaged or not. Those who sit in a building or a vehicle do not show.
    pub fn minimap_contacts(&self, player: PlayerId) -> Vec<MinimapContact> {
        // Where each looks from, how far, and whether it finds vehicles.
        let cars: Vec<(f32, f32, f32, bool)> = self
            .squads
            .values()
            .filter(|s| s.owner == player && s.models > 0)
            .filter_map(|s| {
                if s.retail_squad == UHU_SBPS {
                    Some((s.x, s.z, UHU_CONTACT_RADIUS_M, true))
                } else {
                    self.detects(s)
                        .then_some((s.x, s.z, KUBELWAGEN_CONTACT_RADIUS_M, false))
                }
            })
            .collect();
        let Some(team) = self.players.get(player as usize).map(|p| p.team) else {
            return Vec::new();
        };
        if cars.is_empty() {
            return Vec::new();
        }
        self.squads
            .values()
            .filter(|t| t.team != team && t.models > 0)
            .filter(|t| t.boarded_in.is_none() && t.garrisoned_in.is_none())
            .filter(|t| {
                cars.iter().any(|&(x, z, reach, vehicles)| {
                    (vehicles || !t.role.is_vehicle())
                        && dist_sq(x, z, t.x, t.z) <= reach * reach
                })
            })
            .map(|t| MinimapContact {
                owner: player,
                x: t.x,
                z: t.z,
            })
            .collect()
    }
}
