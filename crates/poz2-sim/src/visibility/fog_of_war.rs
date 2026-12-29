//! One source of truth for what each team sees.
//!
//! * **Sight.** `fog_of_war/attacker_reveal_time` 3 s matches the firing reveal. Retail
//!   `sight_package` carries `inner_height` 2.5 at 1 m and `outer_height` -3 at the sight
//!   radius; the sim has no terrain elevation in line of sight (BUG-067, open).
//! * **Smoke.** Direct fire and attack orders need sight, which smoke blocks; attack-ground
//!   fires at the ground through it (checked, no change).
//! * **No direct fire into the fog (BUG-075 audit).** Base bunkers, the OKW HQ flak and the
//!   field emplacements that pick their own targets (MG bunker, mortar pit, Pak 43, Bofors,
//!   17-pounder, flak emplacement) only checked sight against camouflaged targets: they
//!   fired at anything in range, seen or not. They now need the target revealed to their
//!   team, like every squad, team weapon and vehicle already did. An attack order on a
//!   squad that slips into the fog walks to its last-known spot instead of tracking it
//!   blind; attack-ground and barrages still fire into the fog on purpose.
//! * **BUG-100** one source of truth for fog of war ([`SimWorld::is_point_revealed_to_team`],
//!   [`SimWorld::team_sight_circles`]).
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use poz2_map::portable_math::PortableMath;
use serde::{Deserialize, Serialize};
use crate::{SimWorld, TeamId};

// =======================================================================================
// BUG-100: fog of war, one source of truth
// =======================================================================================

/// What lifts the fog in a [`SightCircle`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SightSource {
    Squad,
    Headquarters,
    Building,
    Point,
    Defense,
    Recon,
    Linger,
    RadioBeacon,
    Aircraft,
    Flare,
}

/// One circle of a team's sight (what the client's fog shroud clears). Ground circles stop
/// at intact heavy hedgerows and smoke ([`SimWorld::is_point_revealed_to_team`] is exact).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SightCircle {
    pub x: f32,
    pub z: f32,
    pub radius: f32,
    pub source: SightSource,
    /// Ground sight (hedgerows and smoke stop it); aircraft, recon and flares see from above.
    pub ground: bool,
}

impl SimWorld {
    // -----------------------------------------------------------------------------------
    // BUG-100
    // -----------------------------------------------------------------------------------

    /// Whether `team` sees the ground at `(x, z)`: the single test the sim's targeting and
    /// [`SimWorld::is_squad_visible_to_team`] use for any non-camouflaged unit (same as
    /// [`SimWorld::is_point_visible_to_team`]). Drive the fog shroud from this.
    pub fn is_point_revealed_to_team(&self, team: TeamId, x: f32, z: f32) -> bool {
        self.is_point_visible_to_team(team, x, z)
    }

    /// Every sight circle of `team`: squads (their effective sight), HQs, base buildings,
    /// owned points, caches and emplacements, recon, linger bubbles, fleeing gun crews, radio
    /// beacons, aircraft and burning flares. The fog shroud clears these; hedgerows and smoke still cut ground
    /// sight ([`Self::is_point_revealed_to_team`] is exact).
    pub fn team_sight_circles(&self, team: TeamId) -> Vec<SightCircle> {
        let mut out = Vec::new();
        let mut push = |x: f32, z: f32, radius: f32, source: SightSource, ground: bool| {
            if radius > 0.0 {
                out.push(SightCircle {
                    x,
                    z,
                    radius,
                    source,
                    ground,
                });
            }
        };
        for s in self.squads.values() {
            if s.team == team && s.models > 0 && s.boarded_in.is_none() {
                push(
                    s.x,
                    s.z,
                    self.effective_sight_radius(s),
                    SightSource::Squad,
                    true,
                );
            }
        }
        for p in &self.players {
            if p.team == team {
                push(
                    p.hq_x,
                    p.hq_z,
                    crate::HQ_VISION_M,
                    SightSource::Headquarters,
                    true,
                );
            }
        }
        for b in &self.buildings {
            if b.team == team && b.hp > 0.0 {
                push(
                    b.x,
                    b.z,
                    crate::visibility::static_vision::building_vision_m(b.kind),
                    SightSource::Building,
                    true,
                );
            }
        }
        for p in &self.points {
            if p.owner_team == Some(team) {
                push(
                    p.x,
                    p.z,
                    crate::visibility::static_vision::POINT_VISION_M,
                    SightSource::Point,
                    true,
                );
            }
        }
        for d in &self.field_defenses {
            if d.team == team
                && !d.destroyed
                && d.build_progress >= 0.999
                && let Some(r) = crate::base::bunker_upgrades::defense_vision_m(d)
            {
                push(d.x, d.z, r, SightSource::Defense, true);
            }
        }
        for r in &self.recon_reveals {
            if r.team == team {
                push(r.x, r.z, r.radius, SightSource::Recon, false);
            }
        }
        for l in &self.fow_lingers {
            if l.team == team {
                push(l.x, l.z, l.radius, SightSource::Linger, true);
            }
        }
        for c in &self.fleeing_crew {
            if c.team == team {
                push(
                    c.x,
                    c.z,
                    crate::combat::fleeing_crew::FLEEING_CREW_SIGHT_M,
                    SightSource::Squad,
                    true,
                );
            }
        }
        for b in &self.radio_beacons {
            if b.team == team && b.is_built() {
                push(
                    b.x,
                    b.z,
                    crate::retail_mechanics::RADIO_BEACON_SIGHT_RADIUS_M,
                    SightSource::RadioBeacon,
                    true,
                );
            }
        }
        for a in &self.active_aircraft {
            if a.team == team && a.sight_radius_m > 0.0 {
                let ahead = crate::SMOKE_PLANE_SIGHT_AHEAD_M;
                push(
                    a.x + a.yaw.psin() * ahead,
                    a.z + a.yaw.pcos() * ahead,
                    a.sight_radius_m,
                    SightSource::Aircraft,
                    false,
                );
            }
        }
        for f in &self.tripwire_flares {
            if f.team == team && f.burning_secs.is_some_and(|left| left > 0.0) {
                push(
                    f.x,
                    f.z,
                    crate::TRIPWIRE_FLARE_REVEAL_RADIUS_M,
                    SightSource::Flare,
                    false,
                );
            }
        }
        out
    }
}
