//! Milestone 80 AI rules (BUG-457 and BUG-458).
//!
//! * **Takeover level** ([`AI_TAKEOVER_LEVEL`]). A human's army that the AI holds is played
//!   at the top level, whatever level its controller was built with.
//! * **A capture is finished** ([`hold_captures`]). The AI sent a squad into cover inside a
//!   point's circle with a plain move, so once there it counted as idle, and a half-taken
//!   neutral flag was worth *less* than an untouched one: it walked off its own capture at
//!   62%. A squad taking a point now gets no order that leads off it, unless it is about to
//!   die there, and it shoots the close-range squad that rushes it instead of stepping back.
//! * **No rifle duels in the road** ([`close_in_or_take_cover`]). Engineers and submachine
//!   gun squads caught in the open by riflemen go at them, get behind something, or break
//!   off; they do not stand there and trade shots at the range the riflemen picked.
//! * **Nobody stands idle in the open** ([`rouse_idlers`]). A squad on foot with nothing to
//!   do and no cover supports the nearest fight, takes a point, goes home to reinforce, or
//!   at least gets into cover on the point it guards.
//!
//! Everything is read from the [`PlayerObservation`] in id order: the same observation always
//! gives the same orders, and nothing hidden by the fog is used.

use poz2_map::portable_math::PortableMath;
use std::collections::BTreeMap;

use crate::ai::TacticalAiController;
use crate::ai_snares_and_mines::{clear_orders, retreats};
use crate::{
    CoverLevel, ObservedEnemy, ObservedPoint, ObservedSquad, OrderKind, PlayerObservation, PointKind,
    SIM_TICK_HZ, SimCommand, SquadRole, dist_sq,
};

/// The level an AI plays a human's army at: the highest there is, "Grandmaster".
pub const AI_TAKEOVER_LEVEL: u8 = crate::AiLevel::MAX;

/// A spot this near a point's centre (m) is still on it, with the whole squad in the circle.
pub const ON_POINT_M: f32 = 8.5;
/// Enemies this near a point (m) are worth a second squad on it.
const CONTESTED_M: f32 = 45.0;
/// A capturing squad under this much suppression, or with less health left, may leave.
const LETHAL_SUPPRESSION: f32 = 0.5;
const LETHAL_HP: f32 = 0.35;
/// A close-range squad this near (m) to a capturing squad rushes it.
pub const RUSHER_M: f32 = 25.0;
/// Riflemen on a point shoot at anybody this near (m) without taking a step.
const FIRE_FROM_POINT_M: f32 = 30.0;
/// Sightings older than this many ticks say nothing about where an enemy is now.
const FRESH_TICKS: u64 = 16;

/// Between these distances (m) a rifle squad outshoots engineers and submachine guns.
pub const RIFLE_RANGE_MIN_M: f32 = 16.0;
pub const RIFLE_RANGE_MAX_M: f32 = 42.0;
/// How far (m) such a squad goes for cover.
pub(crate) const COVER_REACH_M: f32 = 22.0;
/// A close-range squad this healthy and no more suppressed than this charges.
pub(crate) const CHARGE_HP: f32 = 0.5;
pub(crate) const CHARGE_SUPPRESSION: f32 = 0.4;
/// Breaking off, it walks to where riflemen no longer reach (m from them).
pub(crate) const BREAK_OFF_M: f32 = 48.0;
/// What it was told to do stands this long.
const RELOCATE_TICKS: u64 = 6 * SIM_TICK_HZ as u64;

/// A squad may stand idle in the open this long ...
pub const IDLE_PATIENCE_TICKS: u64 = 3 * SIM_TICK_HZ as u64;
/// ... and one another rule keeps where it is (a push forming up) this long.
const RESERVED_PATIENCE_TICKS: u64 = 12 * SIM_TICK_HZ as u64;
/// A friend's fight this near (m) is joined.
const SUPPORT_M: f32 = 70.0;
/// The same idle order is not given twice within this time.
const ROUSE_AGAIN_TICKS: u64 = 20 * SIM_TICK_HZ as u64;

/// A squad walking to guard a point is told again after this long.
const GUARD_AGAIN_TICKS: u64 = 15 * SIM_TICK_HZ as u64;
/// BUG-461: enemy infantry within this range (m) interrupts an en-route AI walk or capture
/// march so squads stop and fight (or close in) instead of walking past each other.
pub const CONTACT_ENGAGE_M: f32 = 30.0;

/// What the Milestone 80 rules remember between two thinks.
#[derive(Debug, Clone, Default)]
pub struct AiM80 {
    /// Since when, and where, a squad has been idle in the open.
    idle: BTreeMap<u32, (u64, f32, f32)>,
    /// The last order of [`rouse_idlers`] per squad: when, and the spot.
    roused: BTreeMap<u32, (u64, f32, f32)>,
    /// When [`close_in_or_take_cover`] last sent a squad somewhere.
    relocated: BTreeMap<u32, u64>,
    /// The held point a squad was last sent to guard ([`guard_held_points`]), and when.
    guarding: BTreeMap<u32, (u32, u64)>,
    /// Milestone 82 (BUG-469): close-range squads sheltering from riflemen.
    pub(crate) m82: crate::ai_fortify::AiM82,
}

/// Ticks from `then` to `now`.
fn age(now: u64, then: u64) -> u64 {
    now.saturating_sub(then)
}

pub(crate) fn own(obs: &PlayerObservation, id: u32) -> Option<&ObservedSquad> {
    obs.own_squads.iter().find(|s| s.id == id)
}

/// Enemy infantry in sight, crews included, not shooting out of a house.
pub(crate) fn on_foot(e: &&ObservedEnemy) -> bool {
    e.models > 0 && !e.role.is_vehicle() && !e.garrisoned && e.ticks_since_seen <= FRESH_TICKS
}

/// The nearest enemy `pick` accepts within `reach` of `(x, z)`.
pub(crate) fn nearest(
    obs: &PlayerObservation,
    (x, z): (f32, f32),
    reach: f32,
    pick: impl Fn(&&ObservedEnemy) -> bool,
) -> Option<(f32, &ObservedEnemy)> {
    obs.enemies
        .iter()
        .filter(pick)
        .map(|e| (dist_sq(x, z, e.x, e.z).sqrt(), e))
        .filter(|(d, _)| *d <= reach)
        .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.squad_id.cmp(&b.1.squad_id)))
}

/// A soldier's squad that fights: no crew, no sniper, no vehicle.
pub(crate) fn fights_on_foot(sq: &ObservedSquad) -> bool {
    sq.models > 0
        && !sq.retreating
        && !sq.garrisoned
        && matches!(
            sq.role,
            SquadRole::LineInfantry | SquadRole::Pioneer | SquadRole::EliteInfantry
        )
}

/// Run every rule on the orders of this think.
pub(crate) fn orders(
    st: &mut AiM80,
    ai: &TacticalAiController,
    obs: &PlayerObservation,
    busy: &[u32],
    cmds: &mut Vec<SimCommand>,
) {
    let alive = |id: &u32| own(obs, *id).is_some();
    st.idle.retain(|id, _| alive(id));
    st.roused.retain(|id, _| alive(id));
    st.relocated.retain(|id, _| alive(id));
    st.guarding.retain(|id, _| alive(id));
    let last_seconds = crate::ai_late_game::finish_decaps(ai, obs, cmds);
    let mut holders = hold_captures(obs, cmds, &last_seconds);
    guard_held_points(st, ai, obs, cmds);
    if ai.skill().seeks_cover {
        // BUG-541 (M85): engineers leave a rifle squad to the riflemen.
        holders.extend(crate::ai_infantry_contact::engineers_step_back(
            &mut st.relocated,
            obs,
            &holders,
            cmds,
        ));
    }
    engage_on_contact(st, ai, obs, &holders, cmds);
    if ai.skill().seeks_cover {
        close_in_or_take_cover(st, ai, obs, &holders, cmds);
        rouse_idlers(st, ai, obs, &holders, busy, cmds);
    }
    // BUG-469 (M82), every level: caught at rifle range, shelter until help comes, then go in.
    crate::ai_fortify::hold_or_push(&mut st.m82, ai, obs, &holders, cmds);
    if ai.skill().seeks_cover {
        // BUG-542 (M85): nobody runs after somebody who is leaving.
        crate::ai_infantry_contact::no_chase(obs, cmds);
        // BUG-558 (M85): the flamethrower goes at the house the riflemen are shooting at.
        crate::ai_infantry_contact::burn_them_out(obs, &holders, cmds);
    }
}

// ----------------------------------------------------------------- contact engagement

/// BUG-461: an AI infantry squad marching across the map (e.g. en route to a `Capture`
/// point or a plain `Move`) stops and shoots when it runs into enemy infantry instead of
/// walking straight past them. Close-range squads close distance and fire; rifle squads
/// engage at range on contact.
fn engage_on_contact(
    st: &mut AiM80,
    ai: &TacticalAiController,
    obs: &PlayerObservation,
    holders: &[u32],
    cmds: &mut Vec<SimCommand>,
) {
    let cover = ai.skill().seeks_cover;
    let mut taken: Vec<(f32, f32)> = Vec::new();
    for sq in &obs.own_squads {
        if !fights_on_foot(sq)
            || holders.contains(&sq.id)
            || retreats(cmds, sq.id)
            || matches!(
                sq.order,
                OrderKind::ConstructBuilding(_)
                    | OrderKind::ConstructDefense(_)
                    | OrderKind::RepairVehicle(_)
                    | OrderKind::RecrewWeapon(_)
                    | OrderKind::BoardTransport(_)
            )
        {
            continue;
        }
        // Only intercept squads that are actively marching past on a Capture/Move order
        // (or already locked in close contact <= 20 m), so an idle squad's initial distant
        // Capture order at low AI levels still starts out normally.
        let walking_past_cmd = !sq.idle
            && cmds.iter().any(|c| match c {
                SimCommand::Capture { squad_id, .. } | SimCommand::Move { squad_id, .. } => {
                    *squad_id == sq.id
                }
                _ => false,
            });
        let walking_past_now = !sq.idle
            && !matches!(
                sq.order,
                OrderKind::AttackMove { .. } | OrderKind::AttackSquad(_)
            );
        if !walking_past_cmd && !walking_past_now {
            continue;
        }
        if cover
            && (st.m82.sheltering(sq.id)
                || st
                    .relocated
                    .get(&sq.id)
                    .is_some_and(|t| age(obs.tick, *t) < RELOCATE_TICKS))
        {
            // BUG-540 (M85): on its way into cover already, by this rule or by Milestone 82's.
            clear_orders(cmds, sq.id);
            continue;
        }
        let reach = if cover {
            crate::ai_infantry_contact::contact_distance(ai.level().get())
        } else {
            CONTACT_ENGAGE_M
        };
        let Some((d, e)) = nearest(obs, (sq.x, sq.z), reach, on_foot) else {
            continue;
        };
        let close_range = obs.m60.close_range.iter().any(|c| c.0 == sq.id);
        let cmd = if close_range
            && e.role != SquadRole::MachineGun
            && sq.hp_ratio >= CHARGE_HP
            && sq.suppression < CHARGE_SUPPRESSION
            && !outnumbered(obs, sq)
        {
            SimCommand::AttackSquad {
                squad_id: sq.id,
                target_id: e.squad_id,
            }
        } else if cover {
            // BUG-540 (M85): not onto him through the open, but behind something.
            let (cmd, moves) = crate::ai_infantry_contact::contact_order(ai, sq, e, d, &mut taken);
            if moves {
                st.relocated.insert(sq.id, obs.tick);
            }
            cmd
        } else {
            SimCommand::AttackMove {
                squad_id: sq.id,
                x: e.x,
                z: e.z,
            }
        };
        clear_orders(cmds, sq.id);
        cmds.push(cmd);
    }
}

// ------------------------------------------------------------------------- captures

/// Whether a capturing squad had better go: it dies there, or something is about to land.
fn in_mortal_danger(sq: &ObservedSquad, obs: &PlayerObservation) -> bool {
    sq.hp_ratio < LETHAL_HP
        || sq.suppression >= LETHAL_SUPPRESSION
        || crate::ai::should_retreat(sq, obs, true)
        || obs.incoming_hazards.iter().any(|h| {
            let r = h.radius + 4.0;
            dist_sq(h.x, h.z, sq.x, sq.z) <= r * r
        })
}

/// Whether `cmd` (of a squad at `sq` taking `pt`) leads off the point.
fn leads_off(
    cmd: &SimCommand,
    sq: &ObservedSquad,
    pt: &ObservedPoint,
    obs: &PlayerObservation,
) -> bool {
    let off = |x: f32, z: f32| dist_sq(x, z, pt.x, pt.z) > ON_POINT_M * ON_POINT_M;
    match cmd {
        SimCommand::Move { x, z, .. }
        | SimCommand::AttackMove { x, z, .. }
        | SimCommand::ReverseMove { x, z, .. }
        | SimCommand::BuildFieldDefense { x, z, .. }
        | SimCommand::BuildRetailConstruction { x, z, .. } => off(*x, *z),
        SimCommand::Capture { point_id, .. } => *point_id != pt.id,
        SimCommand::ConstructBuilding { building_id, .. } => obs
            .build_sites
            .iter()
            .find(|b| b.id == *building_id)
            .is_none_or(|b| off(b.x, b.z)),
        SimCommand::ConstructDefense { defense_id, .. } => obs
            .defense_sites
            .iter()
            .find(|d| d.id == *defense_id)
            .is_none_or(|d| off(d.x, d.z)),
        SimCommand::RepairVehicle {
            target_squad_id, ..
        } => own(obs, *target_squad_id).is_none_or(|v| off(v.x, v.z)),
        SimCommand::RecrewWeapon { .. } | SimCommand::Garrison { .. } => true,
        SimCommand::AttackSquad { target_id, .. } => {
            let Some(e) = obs.enemies.iter().find(|e| e.squad_id == *target_id) else {
                return true;
            };
            if obs.m60.close_range.iter().any(|c| c.0 == sq.id) {
                // It walks up to its man: only as far as the edge of the circle.
                let reach = crate::POINT_CAPTURE_RADIUS_M + crate::combat::close_quarters::CLOSE_RANGE_STANDOFF_MIN_M;
                dist_sq(e.x, e.z, pt.x, pt.z) > reach * reach
            } else {
                dist_sq(e.x, e.z, sq.x, sq.z) > FIRE_FROM_POINT_M * FIRE_FROM_POINT_M
            }
        }
        _ => false,
    }
}

/// BUG-458: the squads that stay on the point they are taking, and the points. One squad on
/// each, two when enemies are about; more than that may go and do something else.
pub(crate) fn holders(obs: &PlayerObservation) -> Vec<(u32, u32)> {
    let mut on_point: BTreeMap<u32, usize> = BTreeMap::new();
    let mut out = Vec::new();
    for c in &obs.m80.capturing {
        let Some(sq) = own(obs, c.squad) else {
            continue;
        };
        let Some(pt) = obs.points.iter().find(|p| p.id == c.point) else {
            continue;
        };
        if sq.retreating || in_mortal_danger(sq, obs) {
            continue;
        }
        let contested = nearest(obs, (pt.x, pt.z), CONTESTED_M, on_foot).is_some();
        let held = on_point.entry(pt.id).or_default();
        if *held <= usize::from(contested) {
            *held += 1;
            out.push((sq.id, pt.id));
        }
    }
    out
}

/// BUG-458: whoever takes a point finishes ([`holders`]). Returns the squads kept there.
fn hold_captures(
    obs: &PlayerObservation,
    cmds: &mut Vec<SimCommand>,
    last_seconds: &[(u32, u32)],
) -> Vec<u32> {
    let mut kept = Vec::new();
    let mut all = holders(obs);
    let late: Vec<_> = last_seconds.iter().filter(|l| !all.contains(l)).collect();
    all.extend(late);
    for (squad, point) in all {
        let (Some(sq), Some(pt)) = (own(obs, squad), obs.points.iter().find(|p| p.id == point))
        else {
            continue;
        };
        if retreats(cmds, sq.id) {
            continue;
        }
        kept.push(sq.id);

        // Off go the orders that lead away, with what was queued behind them.
        let mut dropped = false;
        cmds.retain(|cmd| match cmd {
            SimCommand::Queued(inner) if inner.squad_id() == Some(sq.id) => !dropped,
            c if c.squad_id() == Some(sq.id) => {
                let off = leads_off(c, sq, pt, obs);
                dropped |= off;
                !off
            }
            _ => true,
        });

        let close_range = obs.m60.close_range.iter().any(|c| c.0 == sq.id);
        let rusher = nearest(obs, (sq.x, sq.z), RUSHER_M, |e| {
            on_foot(e)
                && (e.role == SquadRole::Pioneer
                    || obs.m60.close_range_enemies.contains(&e.squad_id))
        });
        match rusher {
            // Everybody shoots the squad that comes running, from where they stand.
            Some((_, e)) if !close_range && fights_on_foot(sq) => {
                clear_orders(cmds, sq.id);
                if sq.order != OrderKind::AttackSquad(e.squad_id) {
                    cmds.push(SimCommand::AttackSquad {
                        squad_id: sq.id,
                        target_id: e.squad_id,
                    });
                }
            }
            // Whoever it was after is gone or too far off: back to the flag, no chase.
            _ => {
                if let OrderKind::AttackSquad(t) = sq.order
                    && !cmds.iter().any(|c| c.squad_id() == Some(sq.id))
                    && leads_off(
                        &SimCommand::AttackSquad {
                            squad_id: sq.id,
                            target_id: t,
                        },
                        sq,
                        pt,
                        obs,
                    )
                {
                    cmds.push(SimCommand::Capture {
                        squad_id: sq.id,
                        point_id: pt.id,
                    });
                }
            }
        }
    }
    kept
}

/// BUG-458: a capture of a point the team already holds is over before the squad takes a
/// step. The AI sent one every think to guard its supply line, and the squad it sent stood
/// in the road all game. The squad walks there instead, into cover if there is any; one that
/// is there already needs no order.
fn guard_held_points(
    st: &mut AiM80,
    ai: &TacticalAiController,
    obs: &PlayerObservation,
    cmds: &mut Vec<SimCommand>,
) {
    let mut taken: Vec<(f32, f32)> = Vec::new();
    cmds.retain_mut(|cmd| {
        let SimCommand::Capture { squad_id, point_id } = *cmd else {
            return true;
        };
        let held = |p: &&ObservedPoint| {
            p.id == point_id && p.owner_team == Some(obs.team) && p.capture_progress >= 0.999
        };
        let (Some(sq), Some(p)) = (own(obs, squad_id), obs.points.iter().find(held)) else {
            return true;
        };
        if dist_sq(sq.x, sq.z, p.x, p.z) <= ON_POINT_M * ON_POINT_M {
            return false;
        }
        // On its way there already: the same order again would only re-plan its walk.
        if !sq.idle
            && st
                .guarding
                .get(&squad_id)
                .is_some_and(|g| g.0 == point_id && age(obs.tick, g.1) < GUARD_AGAIN_TICKS)
        {
            return false;
        }
        st.guarding.insert(squad_id, (point_id, obs.tick));
        let spot = ai
            .best_cover(p.x, p.z, ON_POINT_M, None, None, &taken)
            .map_or_else(
                || crate::fan_out_slot(p.x, p.z, squad_id, crate::CAPTURE_FAN_RADIUS_M),
                |(x, z, _)| (x, z),
            );
        taken.push(spot);
        *cmd = SimCommand::Move {
            squad_id,
            x: spot.0,
            z: spot.1,
            facing: None,
        };
        true
    });
}

// ------------------------------------------------------------- close range in the open

/// BUG-458: an engineer or close-range squad in the open with riflemen at their range.
fn close_in_or_take_cover(
    st: &mut AiM80,
    ai: &TacticalAiController,
    obs: &PlayerObservation,
    holders: &[u32],
    cmds: &mut Vec<SimCommand>,
) {
    let mut taken: Vec<(f32, f32)> = Vec::new();
    for sq in &obs.own_squads {
        let close_range = obs.m60.close_range.iter().any(|c| c.0 == sq.id);
        if !(close_range || sq.role == SquadRole::Pioneer)
            || !fights_on_foot(sq)
            || sq.cover != CoverLevel::Open
            || holders.contains(&sq.id)
            || retreats(cmds, sq.id)
            || !matches!(
                sq.order,
                OrderKind::None | OrderKind::AttackMove { .. } | OrderKind::AttackSquad(_)
            )
        {
            continue;
        }
        // Walking somewhere out of any fight is no duel; nor is a fresh order it just got.
        if !sq.idle && !sq.in_combat {
            continue;
        }
        if st
            .relocated
            .get(&sq.id)
            .is_some_and(|t| age(obs.tick, *t) < RELOCATE_TICKS)
            && !sq.idle
        {
            // Still on its way there: nobody turns it round half-way.
            clear_orders(cmds, sq.id);
            continue;
        }
        let Some((d, e)) = nearest(obs, (sq.x, sq.z), RIFLE_RANGE_MAX_M, |e| {
            on_foot(e) && !obs.m60.close_range_enemies.contains(&e.squad_id)
        }) else {
            continue;
        };
        if d <= RIFLE_RANGE_MIN_M {
            continue;
        }
        // What the think ordered already closes in or leaves the open.
        let answered = cmds.iter().any(|c| match c {
            SimCommand::AttackSquad { squad_id, .. } => *squad_id == sq.id && close_range,
            SimCommand::Move { squad_id, x, z, .. } => {
                *squad_id == sq.id && dist_sq(*x, *z, sq.x, sq.z) > 9.0
            }
            SimCommand::Garrison { squad_id, .. } => *squad_id == sq.id,
            _ => false,
        });
        if answered || (close_range && sq.order == OrderKind::AttackSquad(e.squad_id)) {
            continue;
        }
        let charge = close_range
            && e.role != SquadRole::MachineGun
            && sq.hp_ratio >= CHARGE_HP
            && sq.suppression < CHARGE_SUPPRESSION
            && !outnumbered(obs, sq);
        let cmd = if charge {
            SimCommand::AttackSquad {
                squad_id: sq.id,
                target_id: e.squad_id,
            }
        } else {
            let (x, z) = ai
                .best_cover(sq.x, sq.z, COVER_REACH_M, Some((e.x, e.z)), None, &taken)
                .map(|(x, z, _)| (x, z))
                .or_else(|| ai.m80_behind_sight_blocker(sq, (e.x, e.z), COVER_REACH_M))
                .unwrap_or_else(|| {
                    let (ux, uz) = ((sq.x - e.x) / d, (sq.z - e.z) / d);
                    obs.kept_on_map((e.x + ux * BREAK_OFF_M, e.z + uz * BREAK_OFF_M), 5.0)
                });
            if dist_sq(x, z, sq.x, sq.z) < 4.0 {
                continue;
            }
            taken.push((x, z));
            SimCommand::Move {
                squad_id: sq.id,
                x,
                z,
                facing: Some((e.x - x).patan2(e.z - z)),
            }
        };
        clear_orders(cmds, sq.id);
        cmds.push(cmd);
        st.relocated.insert(sq.id, obs.tick);
    }
}

/// More than one enemy rifle squad more than friends at hand: a charge would be shot down.
pub(crate) fn outnumbered(obs: &PlayerObservation, sq: &ObservedSquad) -> bool {
    let near = |x: f32, z: f32, r: f32| dist_sq(x, z, sq.x, sq.z) <= r * r;
    let foes = obs
        .enemies
        .iter()
        .filter(on_foot)
        .filter(|e| near(e.x, e.z, RIFLE_RANGE_MAX_M))
        .count();
    let friends = obs
        .own_squads
        .iter()
        .filter(|s| s.models > 0 && !s.retreating && near(s.x, s.z, 35.0))
        .count()
        + obs
            .m71
            .allies
            .iter()
            .filter(|a| near(a.x, a.z, 35.0))
            .count();
    foes > friends + 1
}

// ------------------------------------------------------------------------- idle squads

/// BUG-458: a fighting squad on foot that has stood idle in the open for
/// [`IDLE_PATIENCE_TICKS`] gets something to do.
fn rouse_idlers(
    st: &mut AiM80,
    ai: &TacticalAiController,
    obs: &PlayerObservation,
    holders: &[u32],
    busy: &[u32],
    cmds: &mut Vec<SimCommand>,
) {
    let mut taken: Vec<(f32, f32)> = Vec::new();
    for sq in &obs.own_squads {
        let ordered = cmds.iter().any(|c| c.squad_id() == Some(sq.id));
        let mending = sq.hp_ratio < 0.88 && dist_sq(sq.x, sq.z, obs.hq.0, obs.hq.1) <= 24.0 * 24.0;
        if !sq.idle
            || ordered
            || !fights_on_foot(sq)
            || sq.cover != CoverLevel::Open
            || holders.contains(&sq.id)
            || mending
        {
            st.idle.remove(&sq.id);
            continue;
        }
        let since = st.idle.entry(sq.id).or_insert((obs.tick, sq.x, sq.z));
        if dist_sq(since.1, since.2, sq.x, sq.z) > 9.0 {
            *since = (obs.tick, sq.x, sq.z);
        }
        let patience = if busy.contains(&sq.id) {
            RESERVED_PATIENCE_TICKS
        } else {
            IDLE_PATIENCE_TICKS
        };
        if age(obs.tick, since.0) < patience {
            continue;
        }
        let Some((cmd, at)) = something_to_do(ai, obs, sq, &taken) else {
            continue;
        };
        if st.roused.get(&sq.id).is_some_and(|r| {
            age(obs.tick, r.0) < ROUSE_AGAIN_TICKS && dist_sq(r.1, r.2, at.0, at.1) < 16.0
        }) {
            continue;
        }
        st.roused.insert(sq.id, (obs.tick, at.0, at.1));
        st.idle.remove(&sq.id);
        taken.push(at);
        cmds.push(cmd);
    }
}

/// What an idle squad does, best first, and where.
pub(crate) fn something_to_do(
    ai: &TacticalAiController,
    obs: &PlayerObservation,
    sq: &ObservedSquad,
    taken: &[(f32, f32)],
) -> Option<(SimCommand, (f32, f32))> {
    let go = |x: f32, z: f32, face: (f32, f32)| {
        let cmd = SimCommand::Move {
            squad_id: sq.id,
            x,
            z,
            facing: Some((face.0 - x).patan2(face.1 - z)),
        };
        (dist_sq(x, z, sq.x, sq.z) > 4.0).then_some((cmd, (x, z)))
    };
    // In a fight: the nearest cover, further off than the think looks for it.
    if let Some((_, e)) = nearest(obs, (sq.x, sq.z), RIFLE_RANGE_MAX_M, |e| {
        e.models > 0 && e.ticks_since_seen <= FRESH_TICKS
    }) {
        let (x, z, _) = ai.best_cover(sq.x, sq.z, 26.0, Some((e.x, e.z)), None, taken)?;
        return go(x, z, (e.x, e.z));
    }
    // Half the squad is gone: home, where it reinforces.
    if sq.models * 2 <= sq.max_models
        && dist_sq(sq.x, sq.z, obs.hq.0, obs.hq.1) > 24.0 * 24.0
        && obs.resources.manpower >= 100.0
    {
        return Some((SimCommand::Retreat { squad_id: sq.id }, obs.hq));
    }
    // A friend in a fight close by.
    let fight = obs
        .own_squads
        .iter()
        .filter(|f| f.id != sq.id && f.in_combat && !f.retreating && f.models > 0)
        .filter_map(|f| nearest(obs, (f.x, f.z), 45.0, |e| e.ticks_since_seen <= FRESH_TICKS))
        .map(|(_, e)| (dist_sq(sq.x, sq.z, e.x, e.z), e))
        .filter(|(d2, _)| *d2 <= SUPPORT_M * SUPPORT_M)
        .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.squad_id.cmp(&b.1.squad_id)));
    if let Some((d2, e)) = fight {
        // Into range of it, under cover if there is any.
        let d = d2.sqrt().max(0.1);
        let k = 26.0f32.min(d) / d;
        let (x, z) = (e.x + (sq.x - e.x) * k, e.z + (sq.z - e.z) * k);
        let (x, z) = ai
            .best_cover(x, z, 14.0, Some((e.x, e.z)), Some((14.0, 34.0)), taken)
            .map_or((x, z), |(x, z, _)| (x, z));
        let cmd = SimCommand::AttackMove {
            squad_id: sq.id,
            x,
            z,
        };
        return Some((cmd, (x, z)));
    }
    // A point that is not ours, even one another squad is on its way to.
    if let Some(p) = ai.m80_point_to_take(obs, sq) {
        let cmd = SimCommand::Capture {
            squad_id: sq.id,
            point_id: p.id,
        };
        return Some((cmd, (p.x, p.z)));
    }
    // Everything is taken: guard the nearest point from cover, facing the enemy; the nearest
    // victory point if the army closes out its matches, for a quiet flag at home wins nothing.
    let foe = obs
        .m71
        .seats
        .iter()
        .filter(|s| s.team != obs.team)
        .map(|s| (s.x, s.z))
        .next()
        .unwrap_or((-obs.hq.0, -obs.hq.1));
    let wins = |p: &ObservedPoint| p.kind == PointKind::Victory && p.owner_team == Some(obs.team);
    let first = ai.m86.has(crate::ai_ladder::Rule::CloseOut);
    let guard = obs.points.iter().min_by(|a, b| {
        let later = |p: &ObservedPoint| first && !wins(p);
        (later(a).cmp(&later(b)))
            .then(dist_sq(sq.x, sq.z, a.x, a.z).total_cmp(&dist_sq(sq.x, sq.z, b.x, b.z)))
            .then(a.id.cmp(&b.id))
    });
    let (cx, cz) = guard.map_or((sq.x, sq.z), |p| (p.x, p.z));
    ai.best_cover(cx, cz, 18.0, Some(foe), None, taken)
        .or_else(|| ai.best_cover(sq.x, sq.z, 26.0, Some(foe), None, taken))
        .and_then(|(x, z, _)| go(x, z, foe))
}
