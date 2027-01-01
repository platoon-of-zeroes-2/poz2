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
//! * **The Sd.Kfz. 251/20 "Uhu"** has the same sense for 30 s from its 15-munitions sweep
//!   (`detection_ir_half_track_mp`), within 90 m and for vehicles too.
//!
//! Every other extended sight shows its finds the same way ([`crate::visibility::sight_files`]).

use crate::combat::captured_weapons::is_raketenwerfer;
use crate::{PlayerId, SimWorld, Squad};

/// `rakten_camouflage_mp`.
pub(crate) const RAK_NET_STEM: &str = "rakten_camouflage_mp";

/// `kubelwagen_detection_mp`.
pub(crate) const KUBELWAGEN_DETECTION_STEM: &str = "kubelwagen_detection_mp";
/// Its `required_squad_veterancy/veterancy_rank`.
pub const KUBELWAGEN_DETECTION_VET: u8 = 1;

/// The infrared searchlight half-track.
#[cfg(test)]
pub(crate) const UHU_SBPS: &str = "sdkfz_251_20_ir_searchlight_halftrack_squad_mp";

/// An enemy an extended sight shows on its owner's minimap.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct MinimapContact {
    /// Whose minimap.
    pub owner: PlayerId,
    pub x: f32,
    pub z: f32,
    /// A vehicle, by the shape of its dot.
    #[serde(default)]
    pub vehicle: bool,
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

    /// The enemies on the minimap of `player`, by squad id: whoever his extended sight finds
    /// ([`Self::extended_eyes`]), camouflaged or not. Those who sit in a building or a vehicle
    /// do not show.
    pub fn minimap_contacts(&self, player: PlayerId) -> Vec<MinimapContact> {
        let Some(team) = self.players.get(player as usize).map(|p| p.team) else {
            return Vec::new();
        };
        let eyes = self.extended_eyes(player);
        if eyes.is_empty() {
            return Vec::new();
        }
        self.squads
            .values()
            .filter(|t| t.team != team && t.models > 0)
            .filter(|t| t.boarded_in.is_none() && t.garrisoned_in.is_none())
            .filter(|t| Self::found_by(&eyes, t))
            .map(|t| MinimapContact {
                owner: player,
                x: t.x,
                z: t.z,
                vehicle: t.role.is_vehicle(),
            })
            .collect()
    }
}
