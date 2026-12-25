//! Milestone 57 (BUG-133): level 15+ AI attack-moves and hurt rocket trucks.
//!
//! The level 20 AI walked past enemies on its way to flags (plain `Move` and `Capture`
//! orders) and sent wounded tanks to the HQ rather than to its engineers. These rules apply
//! from level 15 (`AiSkill::strict_front_armor`). When a squad breaks off a fight, and what
//! tanks do, is Milestone 85's (`ai_objectives.rs`): the early retreats that stood here gave up
//! fights that could still be won (BUG-552).

use crate::{ObservedSquad, PlayerObservation, SquadRole, dist_sq};

/// Enemies seen within this many ticks (5 s) count as contact.
const CONTACT_MAX_AGE_TICKS: u64 = 40;
/// An enemy this close to the route (m) is contact on the way.
pub const CONTACT_ROUTE_RADIUS_M: f32 = 40.0;
/// Routes shorter than this (m) are a hop into cover: a plain move.
pub const CONTACT_MIN_ROUTE_M: f32 = 12.0;
/// Below this hull fraction a level 15+ vehicle backs off to its engineers.
pub const WOUNDED_TANK_HP: f32 = 0.45;

fn point_segment_dist_sq(px: f32, pz: f32, ax: f32, az: f32, bx: f32, bz: f32) -> f32 {
    let (dx, dz) = (bx - ax, bz - az);
    let len2 = dx * dx + dz * dz;
    let t = if len2 > 1e-4 {
        (((px - ax) * dx + (pz - az) * dz) / len2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    dist_sq(px, pz, ax + dx * t, az + dz * t)
}

/// Whether a recently seen enemy stands near the walk from `(sx, sz)` to `(tx, tz)`.
pub(crate) fn contact_on_route(
    obs: &PlayerObservation,
    sx: f32,
    sz: f32,
    tx: f32,
    tz: f32,
) -> bool {
    if dist_sq(sx, sz, tx, tz) < CONTACT_MIN_ROUTE_M * CONTACT_MIN_ROUTE_M {
        return false;
    }
    let r2 = CONTACT_ROUTE_RADIUS_M * CONTACT_ROUTE_RADIUS_M;
    obs.enemies.iter().any(|e| {
        e.ticks_since_seen <= CONTACT_MAX_AGE_TICKS
            && point_segment_dist_sq(e.x, e.z, sx, sz, tx, tz) <= r2
    })
}

/// Where a level 15+ vehicle under [`WOUNDED_TANK_HP`] backs off to: just short of its nearest
/// engineers, else toward the HQ. `None` when it is healthy enough or already there.
pub(crate) fn wounded_tank_retreat_spot(
    sq: &ObservedSquad,
    obs: &PlayerObservation,
) -> Option<(f32, f32)> {
    if !sq.role.is_vehicle() || sq.hp_ratio >= WOUNDED_TANK_HP || sq.retreating {
        return None;
    }
    if dist_sq(sq.x, sq.z, obs.hq.0, obs.hq.1) <= 24.0 * 24.0 {
        return None;
    }
    let engineer = obs
        .own_squads
        .iter()
        .filter(|s| s.role == SquadRole::Pioneer && !s.retreating && s.models > 0)
        .min_by(|a, b| {
            dist_sq(a.x, a.z, sq.x, sq.z)
                .total_cmp(&dist_sq(b.x, b.z, sq.x, sq.z))
                .then(a.id.cmp(&b.id))
        });
    let (ex, ez) = engineer.map_or(obs.hq, |e| (e.x, e.z));
    let d = dist_sq(sq.x, sq.z, ex, ez).sqrt();
    if d <= 10.0 {
        return None;
    }
    let stop = (d - 6.0).min(30.0) / d;
    Some((sq.x + (ex - sq.x) * stop, sq.z + (ez - sq.z) * stop))
}
