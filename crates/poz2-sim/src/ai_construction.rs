//! What the AI's engineers do with half-built caches and sandbags.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use poz2_map::portable_math::PortableMath;
// ---------------------------------------------------------------------------------------
// BUG-263: the AI finishes or cancels half-built caches
// ---------------------------------------------------------------------------------------

/// A half-built cache nobody has worked on for this long (s) is cancelled for its refund.
pub const AI_CACHE_ABANDON_SECS: u64 = 120;
/// A cache builder this far off (m) or nearer walks over to finish a stalled cache.
pub const AI_CACHE_FINISH_REACH_M: f32 = 120.0;

/// Milestone 68 AI memory (not saved: the controller is rebuilt from the replay).
#[derive(Debug, Clone, Default)]
pub struct AiM68 {
    /// Own cache site id -> first think tick it was seen with no builder on it.
    pub cache_unworked_since: std::collections::BTreeMap<u32, u64>,
}

/// BUG-263: every own half-built resource cache gets a builder (the nearest free squad of
/// the army that builds caches) or, after [`AI_CACHE_ABANDON_SECS`] with nobody on it, is
/// cancelled for the refund, so a stalled site never blocks the next cache for good.
pub fn ai_finish_or_cancel_caches(
    state: &mut AiM68,
    obs: &crate::PlayerObservation,
    cmds: &mut Vec<crate::SimCommand>,
    reserved: &mut Vec<u32>,
) {
    use crate::{FieldDefenseKind, OrderKind, SimCommand};
    let sites: Vec<&crate::ObservedDefenseSite> = obs
        .defense_sites
        .iter()
        .filter(|d| d.kind.is_resource_cache())
        .collect();
    state
        .cache_unworked_since
        .retain(|id, _| sites.iter().any(|s| s.id == *id));
    let Some(faction) = obs.faction else {
        return;
    };
    for site in sites {
        let worked = obs
            .own_squads
            .iter()
            .any(|s| s.order == OrderKind::ConstructDefense(site.id) && !s.retreating)
            || cmds.iter().any(|c| {
                matches!(c, SimCommand::ConstructDefense { defense_id, .. } if *defense_id == site.id)
            });
        if worked {
            state.cache_unworked_since.remove(&site.id);
            continue;
        }
        let since = *state
            .cache_unworked_since
            .entry(site.id)
            .or_insert(obs.tick);
        if obs.tick.saturating_sub(since) >= AI_CACHE_ABANDON_SECS * u64::from(crate::SIM_TICK_HZ) {
            cmds.push(SimCommand::CancelFieldDefense {
                defense_id: site.id,
            });
            state.cache_unworked_since.remove(&site.id);
            continue;
        }
        let reach2 = AI_CACHE_FINISH_REACH_M * AI_CACHE_FINISH_REACH_M;
        let builder = obs
            .own_squads
            .iter()
            .filter(|s| {
                FieldDefenseKind::builds_resource_caches(faction, s.role)
                    && !s.retreating
                    && !s.garrisoned
                    && !s.in_combat
                    && s.hp_ratio > 0.4
                    && !reserved.contains(&s.id)
                    && (s.idle || matches!(s.order, OrderKind::None))
                    && crate::dist_sq(s.x, s.z, site.x, site.z) <= reach2
            })
            .min_by(|a, b| {
                crate::dist_sq(a.x, a.z, site.x, site.z)
                    .total_cmp(&crate::dist_sq(b.x, b.z, site.x, site.z))
                    .then(a.id.cmp(&b.id))
            });
        if let Some(b) = builder {
            reserved.push(b.id);
            cmds.push(SimCommand::ConstructDefense {
                squad_id: b.id,
                defense_id: site.id,
            });
        }
    }
}

// ---------------------------------------------------------------------------------------
// BUG-268: AI sandbags face the front, wire first, never under fire
// ---------------------------------------------------------------------------------------

/// Enemies seen this recently (ticks, 30 s) and this close to a point (m) are its front.
pub const AI_SANDBAG_FRONT_TICKS: u64 = 240;
pub const AI_SANDBAG_FRONT_M: f32 = 80.0;
/// No digging with an enemy seen this recently (ticks, 5 s) within this of the wall (m).
pub const AI_SANDBAG_FIRE_TICKS: u64 = 40;
pub const AI_SANDBAG_FIRE_M: f32 = 50.0;

/// BUG-268: the unit direction a sandbag wall at `(x, z)` must face: the recently seen
/// enemies near the point (within [`AI_SANDBAG_FRONT_M`]), else the enemy HQ (the mirror of
/// the own HQ on these point-symmetric maps). Far-off enemies on another flank no longer
/// turn the wall sideways.
pub fn ai_sandbag_axis(obs: &crate::PlayerObservation, x: f32, z: f32) -> (f32, f32) {
    let r2 = AI_SANDBAG_FRONT_M * AI_SANDBAG_FRONT_M;
    let front: Vec<&crate::ObservedEnemy> = obs
        .enemies
        .iter()
        .filter(|e| {
            e.ticks_since_seen <= AI_SANDBAG_FRONT_TICKS && crate::dist_sq(e.x, e.z, x, z) <= r2
        })
        .collect();
    let (tx, tz) = if front.is_empty() {
        (-obs.hq.0, -obs.hq.1)
    } else {
        let n = front.len() as f32;
        (
            front.iter().map(|e| e.x).sum::<f32>() / n,
            front.iter().map(|e| e.z).sum::<f32>() / n,
        )
    };
    let (dx, dz) = (tx - x, tz - z);
    let l = dx.phypot(dz);
    if l < 1.0 {
        // Standing on the enemy HQ estimate: face away from our own HQ.
        let (hx, hz) = (x - obs.hq.0, z - obs.hq.1);
        let hl = hx.phypot(hz).max(1e-3);
        (hx / hl, hz / hl)
    } else {
        (dx / l, dz / l)
    }
}

/// BUG-268: whether squad `s` may start a sandbag wall at `(x, z)`: not fighting or
/// suppressed, and no enemy seen in the last 5 s within 50 m of the wall or of the squad.
pub fn ai_safe_to_dig(
    obs: &crate::PlayerObservation,
    s: &crate::ObservedSquad,
    x: f32,
    z: f32,
) -> bool {
    let r2 = AI_SANDBAG_FIRE_M * AI_SANDBAG_FIRE_M;
    !s.in_combat
        && s.suppression < 0.05
        && !obs.enemies.iter().any(|e| {
            e.ticks_since_seen <= AI_SANDBAG_FIRE_TICKS
                && (crate::dist_sq(e.x, e.z, x, z) <= r2
                    || crate::dist_sq(e.x, e.z, s.x, s.z) <= r2)
        })
}
