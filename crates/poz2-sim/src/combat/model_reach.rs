//! Which soldiers of a squad a shot, a blast or a capture circle reaches.
//!
//! - **Grenades into houses (BUG-466).** Garrisoned soldiers stood on the squad's centre
//!   for blasts, so one frag at the house took every man at its `near` 80 damage. Each
//!   now takes the blast at his own place in the hold ([`blast_model_pos`]).
//! - **Stragglers (BUG-468).** Weapons reach a squad through its nearest soldier
//!   ([`engage_d2`]); a shot at a squad whose centre is out of range lands only on the
//!   men in range. A squad caps only with a soldier inside the circle.

use poz2_map::portable_math::PortableMath;
use crate::*;

// ---------------------------------------------------------------------------------------
// BUG-466: soldiers in a house take a blast at their own places
// ---------------------------------------------------------------------------------------

/// Nearest place in the hold (m from the squad's centre) a garrisoned soldier stands for a
/// blast; each further man is [`GARRISON_BLAST_STEP_M`] further out, repeating every four.
pub const GARRISON_BLAST_NEAR_M: f32 = 0.9;
pub const GARRISON_BLAST_STEP_M: f32 = 0.5;

/// Where soldier `i` of `sq` takes a blast. Outside a house it is his own place
/// (`slot_offsets`); in a house too, the places he held in the squad's formation, and when
/// those are bunched (under [`GARRISON_BLAST_NEAR_M`] from the centre for every man) a ring
/// round the hold at 0.9 to 2.4 m from its centre. Before, every man stood on the centre
/// (BUG-466: one frag at the house took every man at full `near` damage); a frag on the
/// hold's centre now kills at most the nearest men and wounds the rest.
pub(crate) fn blast_model_pos(sq: &Squad, i: usize) -> (f32, f32) {
    if sq.garrisoned_in.is_some() && sq.boarded_in.is_none() {
        let spread = sq
            .slot_offsets
            .iter()
            .take(sq.model_hps.len())
            .any(|&(ox, oz)| ox.phypot(oz) >= GARRISON_BLAST_NEAR_M);
        if spread && sq.slot_offsets.len() >= sq.model_hps.len() {
            let (ox, oz) = sq.slot_offsets[i];
            return (sq.x + ox, sq.z + oz);
        }
        let n = sq.model_hps.len().max(1) as f32;
        let a = i as f32 * std::f32::consts::TAU / n + 0.37;
        let r = GARRISON_BLAST_NEAR_M + GARRISON_BLAST_STEP_M * (i % 4) as f32;
        return (sq.x + a.psin() * r, sq.z + a.pcos() * r);
    }
    crate::model_world_pos(sq, i)
}

// ---------------------------------------------------------------------------------------
// BUG-468: stragglers and capture circles
// ---------------------------------------------------------------------------------------

/// Whether `sq`'s soldiers stand at their own places (infantry and teams on foot, out of
/// houses and vehicles, with a place for every man) and there is more than one.
pub(crate) fn models_spread(sq: &Squad) -> bool {
    sq.models > 1 && men_have_places(sq)
}

/// As [`models_spread`], for a lone survivor too: his place is not the squad's middle.
fn men_have_places(sq: &Squad) -> bool {
    sq.models > 0
        && !sq.role.is_vehicle()
        && sq.garrisoned_in.is_none()
        && sq.boarded_in.is_none()
        && sq.slot_offsets.len() >= sq.models as usize
}

/// Squared distance from `(x, z)` at which a weapon reaches `target`: its centre or its
/// nearest living soldier, whichever is closer (BUG-468).
pub(crate) fn engage_d2(x: f32, z: f32, target: &Squad) -> f32 {
    let centre = dist_sq(x, z, target.x, target.z);
    if !models_spread(target) {
        return centre;
    }
    (0..target.models as usize)
        .map(|i| {
            let (mx, mz) = crate::model_world_pos(target, i);
            dist_sq(x, z, mx, mz)
        })
        .fold(centre, f32::min)
}

/// Squared distance a weapon of range `max_range` at `(x, z)` fights `target` at: its centre
/// when that is in range (accuracy and target choice as before), else its nearest soldier
/// (BUG-468: a straggler in range can be shot while the rest of his squad stands beyond).
pub(crate) fn reach_d2(x: f32, z: f32, target: &Squad, max_range: f32) -> f32 {
    let centre = dist_sq(x, z, target.x, target.z);
    if centre <= max_range * max_range {
        centre
    } else {
        engage_d2(x, z, target)
    }
}

/// Soldiers of `sq` within `reach` of `(x, z)`.
pub(crate) fn models_within(sq: &Squad, x: f32, z: f32, reach: f32) -> Vec<usize> {
    let r2 = reach * reach;
    (0..sq.model_hps.len())
        .filter(|&i| {
            let (mx, mz) = crate::model_world_pos(sq, i);
            dist_sq(x, z, mx, mz) <= r2
        })
        .collect()
}

/// BUG-468: hits of a shot that reaches `sq` only through soldiers within `reach` of the
/// shooter at `(ax, az)` land on those soldiers only (the most wounded of them first, as
/// [`crate::focused_hit_model_index`] picks); `snipe_health_frac` as in
/// [`crate::snipe_kills`]. Returns the health removed.
pub(crate) fn apply_hits_to_reachable_models(
    sq: &mut Squad,
    hits: &[f32],
    rolls: &[f32],
    (ax, az, reach): (f32, f32, f32),
    snipe_health_frac: f32,
) -> f32 {
    let mut removed = 0.0;
    for (&dmg, &roll) in hits.iter().zip(rolls) {
        let near = models_within(sq, ax, az, reach + 0.5);
        if near.is_empty() || dmg <= 0.0 {
            continue;
        }
        let hps: Vec<f32> = near.iter().map(|&i| sq.model_hps[i]).collect();
        let i = near[crate::focused_hit_model_index(&hps, roll).min(near.len() - 1)];
        let hp = sq.model_hps[i];
        if dmg >= hp || crate::snipe_kills(sq, i, snipe_health_frac) {
            removed += hp;
            crate::kill_model_at(sq, i);
        } else {
            removed += dmg;
            sq.model_hps[i] = hp - dmg;
        }
    }
    sq.models = sq.model_hps.len() as u32;
    sq.current_model_hp = sq.model_hps.last().copied().unwrap_or(0.0);
    removed
}

/// BUG-468: whether `sq` stands in the capture circle of radius `radius` round `(px, pz)`:
/// a squad of soldiers needs one of its men inside, never only its centre (a squad split
/// across a sandbag wall used to cap with nobody on the point); a vehicle or a squad
/// without places for its men counts by its centre.
pub(crate) fn squad_in_circle(sq: &Squad, px: f32, pz: f32, radius: f32) -> bool {
    let r2 = radius * radius;
    if !men_have_places(sq) {
        return dist_sq(sq.x, sq.z, px, pz) <= r2;
    }
    (0..sq.models as usize).any(|i| {
        let (mx, mz) = crate::model_world_pos(sq, i);
        dist_sq(mx, mz, px, pz) <= r2
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The last man of a squad stands at his own place, and not where its middle was: he
    /// counts where he stands (issue #142).
    #[test]
    fn a_lone_survivor_captures_from_where_he_stands() {
        let mut w = SimWorld::from_map_with_setup(
            gameplay_tests::test_map(false),
            ArmyStatsDb::defaults(),
            &MatchSetup {
                seed: 142,
                players: vec![(0, Faction::Soviet), (1, Faction::Wehrmacht)],
            },
        );
        let id = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
        let sq = w.squads.get_mut(&id).unwrap();
        for left in [2, 1] {
            sq.model_hps.truncate(left);
            sq.models = left as u32;
            sq.slot_offsets.iter_mut().for_each(|o| *o = (2.0, 0.0));
            // The point at the origin; the squad's middle `x` metres east of it.
            for (x, counts) in [(-11.0, true), (-13.0, false), (7.0, true), (9.0, false)] {
                (sq.x, sq.z) = (x, 0.0);
                assert_eq!(
                    squad_in_circle(sq, 0.0, 0.0, 10.0),
                    counts,
                    "{left} men at {x}"
                );
            }
        }
        // In a house, or aboard, there is only the squad's place.
        sq.garrisoned_in = Some(1);
        (sq.x, sq.z) = (9.0, 0.0);
        assert!(squad_in_circle(sq, 0.0, 0.0, 10.0));
    }
}
