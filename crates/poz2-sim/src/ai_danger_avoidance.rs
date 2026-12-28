//! Milestone 66 AI rules, applied to every level after the Milestone 60 rules.
//!
//! * **BUG-241, artillery.** A squad standing in an enemy artillery strike its team can
//!   see (`M66Observation::artillery`: off-map barrages, kit and emplacement barrages,
//!   rocket salvos, strafing runs) walks out of it by the shortest way that is clear of
//!   every other strike, and no squad is sent into one.
//! * **BUG-246, tanks.** Infantry with nothing that hurts armour (no launcher, AT rifle or
//!   ready snare, see `M66Observation::anti_tank` and `M60Observation::snares`) no longer
//!   charge enemy tanks: inside [`TANK_DANGER_M`] of a seen tank they step back to
//!   [`TANK_WITHDRAW_TO_M`], toward their own lines, and they are not sent back in. The AT
//!   guns, launcher squads, tanks and snare throwers keep their orders and take the fight.
//!
//! The AI reads only [`crate::PlayerObservation`].

use poz2_map::portable_math::PortableMath;
use crate::ai_snares_and_mines::{clear_orders, inner, retreats};
use crate::ai_observed_dangers::{is_tank_role, ArtilleryZone};
use crate::{ObservedEnemy, ObservedSquad, PlayerObservation, SIM_TICK_HZ, SimCommand, dist_sq};

/// A squad this near a strike's edge walks out of it (m).
pub const ARTILLERY_MARGIN_M: f32 = 3.0;
/// ... to this far outside the strike's edge (m).
pub const ARTILLERY_CLEAR_M: f32 = 8.0;
/// A wheeled car's way out is at least this long (m): an AEC sent 5 m to its side made a
/// three-point turn of 4 s among the shells; this far it drives round in an arc (BUG-322).
pub const WHEELED_EXIT_M: f32 = 20.0;
/// A squad this near its exit has walked out (m).
const ARTILLERY_ARRIVED_M: f32 = 2.0;
/// A squad keeps its exit at least this long, and at most this long (s).
const ARTILLERY_HOLD_MIN_SECS: f32 = 3.0;
const ARTILLERY_HOLD_MAX_SECS: f32 = 12.0;
/// A squad caught again this soon after it last walked out (s) was led back in by its own
/// order: this time it waits outside until the strike is over.
pub const ARTILLERY_CAUGHT_AGAIN_SECS: u64 = 15;

/// A squad this suppressed at its exit waits the strike out there (BUG-316): at under half
/// pace it got a few steps on its way before the next shells turned it round again.
pub const ARTILLERY_SHAKEN: f32 = 0.20;

/// Bare infantry this near a seen enemy tank step back (m): inside a tank's coaxial and
/// hull machine guns' reach, where its main gun and crush finish a squad that cannot answer.
pub const TANK_DANGER_M: f32 = 35.0;
/// ... until the tank is this far away (m).
pub const TANK_WITHDRAW_TO_M: f32 = 42.0;
/// Seconds a withdrawing squad keeps walking before the think may send it forward again.
pub const TANK_WITHDRAW_SECS: u64 = 6;
/// How much farther (m) from the nearest of the tanks a spot must be for a squad to step
/// back to it.
const WITHDRAW_GAIN_M: f32 = 0.5;
/// How far (m) from the middle of a building a withdrawing squad's spot lies.
const WITHDRAW_BUILDING_CLEAR_M: f32 = 8.0;
/// Enemy tanks seen within this many ticks count.
const TANK_FRESH_TICKS: u64 = 16;

/// What the Milestone 66 rules remember between thinks.
#[derive(Debug, Clone, Default)]
pub struct AiM66 {
    /// Bare squads stepping back from a tank, the tick of the order and where they go.
    withdrawals: Vec<(u32, u64, (f32, f32))>,
    /// Squads walking out of a strike: `(squad, exit, last tick of the strike)`. Shells
    /// land and new ones fly, so the strike's outline flickers from think to think; the
    /// squad keeps its exit until it is there or the strike is over, rather than turning
    /// back each time the outline misses it.
    evasions: Vec<(u32, (f32, f32), u64)>,
    /// The tick each squad was last caught in a strike (BUG-285).
    caught: Vec<(u32, u64)>,
    /// Squads caught twice in a row: they stay at their exit until the strike is over
    /// (BUG-285). The route of a repair, build or attack order is not known here, and one
    /// that crossed the strike walked its squad in and out of it for as long as it lasted.
    waiting: Vec<u32>,
}

impl AiM66 {
    /// Squad `id` is on its way out of a strike.
    pub(crate) fn evading(&self, id: u32) -> bool {
        self.evasions.iter().any(|e| e.0 == id)
    }
}

/// The Milestone 66 orders for this think, added to (and replacing some of) `cmds`.
/// Squads that are `escaping` a strafing run already keep that way out (BUG-321).
pub(crate) fn orders(
    st: &mut AiM66,
    obs: &PlayerObservation,
    cmds: &mut Vec<SimCommand>,
    escaping: impl Fn(u32) -> bool,
) {
    let mut taken: Vec<u32> = obs
        .own_squads
        .iter()
        .map(|s| s.id)
        .filter(|&id| escaping(id))
        .collect();
    st.evasions.retain(|e| !taken.contains(&e.0));
    artillery_orders(st, obs, cmds, &mut taken);
    tank_orders(st, obs, cmds, &taken);
}

/// Where `cmd` sends its squad, when it is a walk to a spot or an attack on a squad.
fn destination(obs: &PlayerObservation, cmd: &SimCommand) -> Option<(f32, f32)> {
    match inner(cmd) {
        SimCommand::Move { x, z, .. }
        | SimCommand::AttackMove { x, z, .. }
        | SimCommand::ReverseMove { x, z, .. } => Some((*x, *z)),
        SimCommand::Capture { point_id, .. } => obs
            .points
            .iter()
            .find(|p| p.id == *point_id)
            .map(|p| (p.x, p.z)),
        SimCommand::AttackSquad { target_id, .. } => obs
            .enemies
            .iter()
            .find(|e| e.squad_id == *target_id)
            .map(|e| (e.x, e.z)),
        _ => None,
    }
}

/// Drop `squad`'s orders of this think whose destination `bad` rejects. Returns whether one went.
pub(crate) fn drop_orders_into(
    obs: &PlayerObservation,
    cmds: &mut Vec<SimCommand>,
    squad: u32,
    bad: impl Fn(f32, f32) -> bool,
) -> bool {
    let before = cmds.len();
    cmds.retain(|c| {
        inner(c).squad_id() != Some(squad) || !destination(obs, c).is_some_and(|(x, z)| bad(x, z))
    });
    cmds.len() != before
}

/// Keep `(x, z)` on the map (2 m inside its edge), when the map size is known.
fn on_map(obs: &PlayerObservation, x: f32, z: f32) -> (f32, f32) {
    let (hw, hh) = obs.map_half_extent;
    if hw <= 2.0 || hh <= 2.0 {
        return (x, z);
    }
    (x.clamp(-hw + 2.0, hw - 2.0), z.clamp(-hh + 2.0, hh - 2.0))
}

// ---------------------------------------------------------------------------- BUG-241

/// The nearest spot clear of every zone, leaving `zone` from `sq`: straight out, else up to
/// 135 degrees either side of it, else toward the HQ.
fn artillery_exit(obs: &PlayerObservation, sq: &ObservedSquad, zone: &ArtilleryZone) -> (f32, f32) {
    let zones = &obs.m66.artillery;
    let (mut ux, mut uz) = (sq.x - zone.x, sq.z - zone.z);
    let d = (ux * ux + uz * uz).sqrt();
    if d < 0.5 {
        (ux, uz) = (obs.hq.0 - sq.x, obs.hq.1 - sq.z);
    }
    let len = (ux * ux + uz * uz).sqrt().max(0.01);
    (ux, uz) = (ux / len, uz / len);
    let least = if obs.m71.wheeled.contains(&sq.id) {
        WHEELED_EXIT_M
    } else {
        4.0
    };
    let step = (zone.radius + ARTILLERY_CLEAR_M - d).max(least);
    for deg in [0.0f32, 45.0, -45.0, 90.0, -90.0, 135.0, -135.0] {
        let (s, c) = deg.to_radians().psin_cos();
        let (dx, dz) = (ux * c - uz * s, ux * s + uz * c);
        // Leaving sideways or back past the centre is a longer walk.
        let reach = if deg.abs() > 1.0 {
            step.max(zone.radius + ARTILLERY_CLEAR_M)
        } else {
            step
        };
        let (x, z) = on_map(obs, sq.x + dx * reach, sq.z + dz * reach);
        if !zones.iter().any(|zn| zn.covers(x, z, ARTILLERY_MARGIN_M)) {
            return (x, z);
        }
    }
    let (hx, hz) = (obs.hq.0 - sq.x, obs.hq.1 - sq.z);
    let hl = (hx * hx + hz * hz).sqrt().max(0.01);
    let reach = (zone.radius * 2.0 + ARTILLERY_CLEAR_M).min(hl);
    on_map(obs, sq.x + hx / hl * reach, sq.z + hz / hl * reach)
}

/// Whether the straight way from `a` to `b` leads through `zone`.
fn crosses(zone: &ArtilleryZone, a: (f32, f32), b: (f32, f32)) -> bool {
    let (dx, dz) = (b.0 - a.0, b.1 - a.1);
    let len2 = dx * dx + dz * dz;
    let t = if len2 > 1e-4 {
        (((zone.x - a.0) * dx + (zone.z - a.1) * dz) / len2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    zone.covers(a.0 + dx * t, a.1 + dz * t, ARTILLERY_MARGIN_M)
}

fn artillery_orders(
    st: &mut AiM66,
    obs: &PlayerObservation,
    cmds: &mut Vec<SimCommand>,
    taken: &mut Vec<u32>,
) {
    let tick = obs.tick;
    let arrived = |s: &ObservedSquad, (x, z): (f32, f32)| {
        dist_sq(s.x, s.z, x, z) <= ARTILLERY_ARRIVED_M * ARTILLERY_ARRIVED_M
    };
    let zones = &obs.m66.artillery;
    let waiting = std::mem::take(&mut st.waiting);
    st.evasions.retain(|e| {
        tick <= e.2
            && obs.own_squads.iter().any(|s| {
                s.id == e.0
                    && !s.retreating
                    && (!arrived(s, e.1)
                        || (waiting.contains(&s.id) || s.suppression >= ARTILLERY_SHAKEN)
                            && !zones
                                .iter()
                                .any(|zn| zn.covers(s.x, s.z, ARTILLERY_MARGIN_M)))
            })
    });
    st.waiting = waiting
        .into_iter()
        .filter(|id| st.evasions.iter().any(|e| e.0 == *id))
        .collect();
    let again = u64::from(SIM_TICK_HZ) * ARTILLERY_CAUGHT_AGAIN_SECS;
    st.caught.retain(|c| tick.saturating_sub(c.1) <= again);
    for sq in &obs.own_squads {
        let id = sq.id;
        if sq.models == 0
            || sq.retreating
            || sq.garrisoned
            || taken.contains(&id)
            || retreats(cmds, id)
        {
            continue;
        }
        if let Some(&(_, (x, z), _)) = st.evasions.iter().find(|e| e.0 == id) {
            // Still walking out: keep the exit. Out already and waiting: stay there.
            clear_orders(cmds, id);
            if !arrived(sq, (x, z)) {
                cmds.push(SimCommand::Move {
                    squad_id: id,
                    x,
                    z,
                    facing: None,
                });
            }
            taken.push(id);
            continue;
        }
        let inside = zones
            .iter()
            .filter(|zn| zn.covers(sq.x, sq.z, ARTILLERY_MARGIN_M))
            .min_by(|a, b| dist_sq(sq.x, sq.z, a.x, a.z).total_cmp(&dist_sq(sq.x, sq.z, b.x, b.z)));
        match inside {
            Some(zone) => {
                let (x, z) = artillery_exit(obs, sq, zone);
                clear_orders(cmds, id);
                cmds.push(SimCommand::Move {
                    squad_id: id,
                    x,
                    z,
                    facing: None,
                });
                taken.push(id);
                let secs = zone
                    .secs_left
                    .clamp(ARTILLERY_HOLD_MIN_SECS, ARTILLERY_HOLD_MAX_SECS);
                st.evasions
                    .push((id, (x, z), tick + (secs * SIM_TICK_HZ as f32) as u64));
                if st.caught.iter().any(|c| c.0 == id) {
                    st.waiting.push(id);
                    st.caught.retain(|c| c.0 != id);
                }
                st.caught.push((id, tick));
            }
            None => {
                // BUG-316: one that just walked out is not led back across the strike either.
                let just_out = st.caught.iter().any(|c| c.0 == id);
                let bad = |x: f32, z: f32| {
                    zones.iter().any(|zn| {
                        zn.covers(x, z, ARTILLERY_MARGIN_M)
                            || just_out && crosses(zn, (sq.x, sq.z), (x, z))
                    })
                };
                if drop_orders_into(obs, cmds, id, bad) {
                    taken.push(id);
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------- BUG-246

/// Whether `sq` is infantry with nothing that hurts armour.
fn bare(obs: &PlayerObservation, sq: &ObservedSquad) -> bool {
    !sq.role.is_vehicle()
        && !sq.role.is_team_weapon()
        && !obs.m66.anti_tank.contains(&sq.id)
        && !obs.m60.snares.iter().any(|s| s.0 == sq.id)
}

/// `step` metres from `sq` along `(ux, uz)`, or turned up to 120 degrees either way when a base
/// building or a house stands there (M70), or when `good` turns the spot down (M71).
fn withdraw_spot(
    obs: &PlayerObservation,
    sq: &ObservedSquad,
    (ux, uz): (f32, f32),
    step: f32,
    good: impl Fn(f32, f32) -> bool,
) -> Option<(f32, f32)> {
    [
        0.0_f32, 30.0, -30.0, 60.0, -60.0, 90.0, -90.0, 120.0, -120.0,
    ]
    .into_iter()
    .find_map(|deg| {
        let (s, c) = deg.to_radians().psin_cos();
        let (x, z) = on_map(
            obs,
            sq.x + (ux * c - uz * s) * step,
            sq.z + (ux * s + uz * c) * step,
        );
        obs.placement_obstacles
            .iter()
            .all(|o| {
                dist_sq(x, z, o.x, o.z) >= WITHDRAW_BUILDING_CLEAR_M * WITHDRAW_BUILDING_CLEAR_M
            })
            .then_some((x, z))
            .filter(|&(x, z)| good(x, z))
    })
}

fn tank_orders(st: &mut AiM66, obs: &PlayerObservation, cmds: &mut Vec<SimCommand>, taken: &[u32]) {
    let tick = obs.tick;
    st.withdrawals
        .retain(|w| obs.own_squads.iter().any(|s| s.id == w.0));
    let tanks: Vec<&ObservedEnemy> = obs
        .enemies
        .iter()
        .filter(|e| is_tank_role(e.role) && e.models > 0 && e.ticks_since_seen <= TANK_FRESH_TICKS)
        .collect();
    if tanks.is_empty() {
        st.withdrawals.clear();
        return;
    }
    let near_tank = |x: f32, z: f32, r: f32| tanks.iter().any(|t| dist_sq(x, z, t.x, t.z) <= r * r);
    // BUG-314: how far a spot is from the nearest of all the tanks. Judged by one tank alone,
    // a squad between two stepped back from either toward the other, every think.
    let gap = |x: f32, z: f32| {
        tanks
            .iter()
            .map(|t| dist_sq(x, z, t.x, t.z))
            .fold(f32::INFINITY, f32::min)
            .sqrt()
    };
    let hold = u64::from(SIM_TICK_HZ) * TANK_WITHDRAW_SECS;
    for sq in &obs.own_squads {
        let id = sq.id;
        if sq.models == 0
            || sq.retreating
            || sq.garrisoned
            || taken.contains(&id)
            || retreats(cmds, id)
            || !bare(obs, sq)
        {
            continue;
        }
        let Some((d, t)) = tanks
            .iter()
            .map(|t| (dist_sq(sq.x, sq.z, t.x, t.z).sqrt(), *t))
            .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.squad_id.cmp(&b.1.squad_id)))
        else {
            continue;
        };
        // No order of this think walks a bare squad up to a tank, or at one.
        let tank_ids: Vec<u32> = tanks.iter().map(|t| t.squad_id).collect();
        cmds.retain(|c| {
            !matches!(inner(c), SimCommand::AttackSquad { squad_id, target_id } if *squad_id == id && tank_ids.contains(target_id))
        });
        drop_orders_into(obs, cmds, id, |x, z| near_tank(x, z, TANK_DANGER_M));

        let walking = st
            .withdrawals
            .iter()
            .any(|w| w.0 == id && tick.saturating_sub(w.1) < hold);
        if d > TANK_DANGER_M {
            if walking && d < TANK_WITHDRAW_TO_M {
                // Still stepping back: the think's other orders would turn it round again.
                clear_orders(cmds, id);
            }
            continue;
        }
        // Still on its way to a spot no nearer to any tank: let it walk (M70, M71). A spot
        // picked afresh every think swung round with the tank, and the squad ran on the spot.
        if walking
            && !sq.idle
            && st.withdrawals.iter().any(|w| {
                w.0 == id && dist_sq(sq.x, sq.z, w.2.0, w.2.1) > 2.0 * 2.0 && gap(w.2.0, w.2.1) >= d
            })
        {
            clear_orders(cmds, id);
            continue;
        }
        // Straight away from the tank, leaning toward the HQ.
        let (mut ux, mut uz) = (sq.x - t.x, sq.z - t.z);
        let l = (ux * ux + uz * uz).sqrt();
        if l > 0.01 {
            (ux, uz) = (ux / l, uz / l);
        }
        let (hx, hz) = (obs.hq.0 - sq.x, obs.hq.1 - sq.z);
        let hl = (hx * hx + hz * hz).sqrt();
        if hl > 0.01 {
            (ux, uz) = (ux + 0.5 * hx / hl, uz + 0.5 * hz / hl);
        }
        let len = (ux * ux + uz * uz).sqrt();
        if len < 0.01 {
            continue;
        }
        let step = (TANK_WITHDRAW_TO_M - d).max(6.0);
        let Some((x, z)) = withdraw_spot(obs, sq, (ux / len, uz / len), step, |x, z| {
            gap(x, z) >= d + WITHDRAW_GAIN_M
        }) else {
            // Walled in by its own base, or by tanks on every side: it holds where it is.
            clear_orders(cmds, id);
            continue;
        };
        if obs
            .m66
            .artillery
            .iter()
            .any(|zn| zn.covers(x, z, ARTILLERY_MARGIN_M))
        {
            // Not back into a strike: it holds where it is instead.
            clear_orders(cmds, id);
            continue;
        }
        clear_orders(cmds, id);
        cmds.push(SimCommand::Move {
            squad_id: id,
            x,
            z,
            facing: Some((t.x - x).patan2(t.z - z)),
        });
        st.withdrawals.retain(|w| w.0 != id);
        st.withdrawals.push((id, tick, (x, z)));
    }
}
