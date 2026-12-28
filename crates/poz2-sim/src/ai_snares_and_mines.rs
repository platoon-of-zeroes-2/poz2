//! Milestone 60 AI rules, applied to every level after the think's other orders.
//!
//! * **BUG-175, AT snares.** The level 5+ rule threw a snare only at a vehicle already
//!   inside a flat 18 m, with the AI's own long ability cooldown on top of the sim's, and
//!   never for US Forces or the British. Now every squad the sim says can throw one
//!   (`M60Observation::snares`: unlocked, recharged, paid for) throws at a vehicle inside
//!   its own retail range, and walks into range of one that comes within
//!   [`SNARE_CHASE_M`] of it.
//! * **BUG-169, remembered mines.** Orders that would walk a squad over an enemy mine its
//!   team remembers go round it; a mine sweeper walks up and disarms it, else a mortar or
//!   a cannon shells it from outside its trigger distance.
//! * **BUG-174, wire.** Every own sandbag wall gets barbed wire on its enemy side: tried
//!   again every [`WIRE_RETRY_SECS`] until the wire is there, and never under fire. The
//!   Milestone 47 rule tried once, in the think that ordered the sandbags.
//! * **BUG-170, fighting distance.** Submachine-gun, assault-rifle and flamethrower squads
//!   (`M60Observation::close_range`) attack the enemy infantry they are fighting, and the
//!   sim walks them to 6-12 m; rifle squads rushed by such a squad step back to
//!   [`FALL_BACK_TO_M`] instead of trading shots at the range the enemy picked.
//!
//! The AI reads only [`crate::PlayerObservation`]: remembered mines, never hidden ones.

use poz2_map::portable_math::PortableMath;
use crate::ai_observed_field::{ObservedMine, ObservedSandbag};
use crate::{
    FieldDefenseKind, ObservedSquad, OrderKind, PlayerObservation, SIM_TICK_HZ, SimCommand, dist_sq,
};

/// A snare is thrown this far inside its range, since the vehicle is moving (m).
pub const SNARE_MARGIN_M: f32 = 0.75;
/// A squad walks at a vehicle that is at most this far beyond its snare range (m).
pub const SNARE_CHASE_M: f32 = 14.0;
/// A squad at this much suppression or more throws at a vehicle in range but follows none,
/// and goes off to clear no mine.
pub const ERRAND_SUPPRESSION: f32 = 0.20;
/// The chase aims this far inside the snare range (m).
pub const SNARE_CLOSE_INSIDE_M: f32 = 4.0;
/// Enemy vehicles seen within this many ticks may be snared, or chased.
const SNARE_FRESH_TICKS: u64 = 8;
const SNARE_CHASE_FRESH_TICKS: u64 = 24;

/// Squads keep this far outside a remembered mine's trigger distance (m).
pub const MINE_AVOID_MARGIN_M: f32 = 3.0;
/// A detour passes this far outside the avoided circle (m).
pub const MINE_DETOUR_EXTRA_M: f32 = 4.0;
/// A sweeper stops this far from the mine: inside its 6 m disarm reach, outside the trigger.
pub const MINE_SWEEP_STANDOFF_M: f32 = 4.5;
/// A gun or mortar shells a mine from at least this far outside its trigger distance (m).
pub const MINE_SHELL_STANDOFF_M: f32 = 8.0;
/// A clearing order is repeated after this long if the mine is still there (s).
pub const MINE_JOB_RETRY_SECS: u64 = 12;
/// Clearers further than this from a mine are not sent (m).
const MINE_CLEARER_REACH_M: f32 = 110.0;

/// Seconds between two tries to wire the same sandbag wall.
pub const WIRE_RETRY_SECS: u64 = 20;
/// No wire is laid with a recently seen enemy this close to the spot (m).
pub const WIRE_SAFE_RADIUS_M: f32 = 38.0;
/// Wire within this distance of the wanted spot counts as done (m).
pub const WIRE_DONE_M: f32 = 3.0;
/// Builders further than this from the wall are not sent (m).
const WIRE_BUILDER_REACH_M: f32 = 80.0;

/// A close-range squad attacks enemy infantry seen within this distance (m): its
/// weapon's whole 35 m far band and a little beyond. BUG-226 (M66): it was 30 m, so
/// Pioneers that met riflemen at 30-35 m stood and traded shots at the band where an
/// MP40 hits one shot in nine.
pub const CLOSE_ASSAULT_REACH_M: f32 = 38.0;
/// ... and always when the enemy is this near, fight or no fight (m).
pub const CLOSE_ASSAULT_SURE_M: f32 = 20.0;
/// A machine-gun team is rushed only from this near (m): further out its arc pins the
/// squad before it arrives.
pub const CLOSE_ASSAULT_MG_M: f32 = 15.0;
/// A rifle squad with a close-range enemy squad this near has been rushed (m).
pub const RUSHED_M: f32 = 12.0;
/// A rushed rifle squad steps back until the enemy is this far away (m): inside the
/// rifles' 25 m mid band, far outside a submachine gun's 15-20 m.
pub const FALL_BACK_TO_M: f32 = 26.0;
/// Seconds before the same squad is told to step back again.
pub const FALL_BACK_RETRY_SECS: u64 = 6;
/// Enemies seen within this many ticks count for the two rules above.
const RANGE_FRESH_TICKS: u64 = 8;

/// What the Milestone 60 rules remember between thinks.
#[derive(Debug, Clone, Default)]
pub struct AiM60 {
    /// Mines being cleared: `(mine, squad, tick ordered, shelled rather than swept)`.
    mine_jobs: Vec<(u32, u32, u64, bool)>,
    /// Sandbag walls and the tick their wire was last ordered.
    wire_tries: Vec<(u32, u64)>,
    /// Rifle squads told to step back from a rush, and the tick of the order.
    fall_backs: Vec<(u32, u64)>,
}

fn own(obs: &PlayerObservation, id: u32) -> Option<&ObservedSquad> {
    obs.own_squads.iter().find(|s| s.id == id)
}

/// The inner order of a shift-queued command, else the command itself.
pub(crate) fn inner(cmd: &SimCommand) -> &SimCommand {
    match cmd {
        SimCommand::Queued(c) => inner(c),
        c => c,
    }
}

pub(crate) fn retreats(cmds: &[SimCommand], squad: u32) -> bool {
    cmds.iter()
        .any(|c| matches!(c, SimCommand::Retreat { squad_id } if *squad_id == squad))
}

/// Drop `squad`'s movement and work orders of this think (it is given another one); the
/// grenades, smoke, Oorah, reinforcements and weapons it was told to use or buy stay, and so
/// do hold fire and the buttons that leave an order running (camouflage, special rounds).
pub(crate) fn clear_orders(cmds: &mut Vec<SimCommand>, squad: u32) {
    cmds.retain(|c| {
        let c = inner(c);
        c.squad_id() != Some(squad)
            || matches!(
                c,
                SimCommand::ThrowGrenade { .. }
                    | SimCommand::ThrowAtGrenade { .. }
                    | SimCommand::ThrowSmoke { .. }
                    | SimCommand::Reinforce { .. }
                    | SimCommand::UpgradeSquad { .. }
                    | SimCommand::ActivateOorah { .. }
                    | SimCommand::PopVehicleSmoke { .. }
                    | SimCommand::ToggleHoldFire { .. }
                    | SimCommand::Retreat { .. }
            )
            || (matches!(c, SimCommand::ActivateSquadAbility { .. }) && !c.replaces_squad_order())
    });
}

/// The Milestone 60 orders for this think, added to (and replacing some of) `cmds`.
/// `chase` lets squads walk into snare range; the controller passes `true` at every level
/// (a level 1 AI that only threw at tanks already on top of it never threw at all).
pub(crate) fn orders(
    st: &mut AiM60,
    obs: &PlayerObservation,
    chase: bool,
    cmds: &mut Vec<SimCommand>,
) {
    let mut taken: Vec<u32> = Vec::new();
    snare_orders(obs, chase, cmds, &mut taken);
    mine_orders(st, obs, cmds, &mut taken);
    wire_orders(st, obs, cmds, &mut taken);
    range_orders(st, obs, cmds, &mut taken);
}

// ---------------------------------------------------------------------------- BUG-175

fn snare_orders(
    obs: &PlayerObservation,
    chase: bool,
    cmds: &mut Vec<SimCommand>,
    taken: &mut Vec<u32>,
) {
    let mut mun = obs.resources.munitions;
    for &(id, range, cost) in &obs.m60.snares {
        let Some(sq) = own(obs, id) else { continue };
        // A pinned squad cannot throw (retail `required_not pinned`).
        if sq.retreating || sq.models == 0 || sq.suppression >= 0.70 || retreats(cmds, id) {
            continue;
        }
        let vehicle = obs
            .enemies
            .iter()
            .filter(|e| {
                e.role.is_vehicle() && e.models > 0 && e.ticks_since_seen <= SNARE_CHASE_FRESH_TICKS
            })
            .min_by(|a, b| {
                dist_sq(sq.x, sq.z, a.x, a.z)
                    .total_cmp(&dist_sq(sq.x, sq.z, b.x, b.z))
                    .then(a.squad_id.cmp(&b.squad_id))
            });
        let Some(v) = vehicle else { continue };
        let d = dist_sq(sq.x, sq.z, v.x, v.z).sqrt();
        let thrown = cmds
            .iter()
            .any(|c| matches!(c, SimCommand::ThrowAtGrenade { squad_id, .. } if *squad_id == id));
        if d <= range - SNARE_MARGIN_M && v.ticks_since_seen <= SNARE_FRESH_TICKS {
            if thrown {
                mun -= cost;
            } else if mun >= cost {
                cmds.push(SimCommand::ThrowAtGrenade {
                    squad_id: id,
                    x: v.x,
                    z: v.z,
                });
                mun -= cost;
            }
            taken.push(id);
        } else if chase
            && !thrown
            && mun >= cost
            && d <= range + SNARE_CHASE_M
            && !sq.garrisoned
            && sq.hp_ratio >= 0.5
            // Milestone 71 (BUG-315): a suppressed squad walks at under half pace. One went
            // after each tank that drove by, this way and that, and never left the spot.
            && sq.suppression < ERRAND_SUPPRESSION
        {
            let stop = (range - SNARE_CLOSE_INSIDE_M).max(4.0);
            let t = ((d - stop) / d.max(0.01)).clamp(0.0, 1.0);
            clear_orders(cmds, id);
            cmds.push(SimCommand::Move {
                squad_id: id,
                x: sq.x + (v.x - sq.x) * t,
                z: sq.z + (v.z - sq.z) * t,
                facing: None,
            });
            taken.push(id);
        }
    }
}

// ---------------------------------------------------------------------------- BUG-169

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

fn danger(m: &ObservedMine) -> f32 {
    m.trigger_radius + MINE_AVOID_MARGIN_M
}

/// The ground point a movement order sends its squad to.
pub(crate) fn walk_target(obs: &PlayerObservation, cmd: &SimCommand) -> Option<(f32, f32)> {
    match cmd {
        SimCommand::Move { x, z, .. }
        | SimCommand::AttackMove { x, z, .. }
        | SimCommand::ReverseMove { x, z, .. } => Some((*x, *z)),
        SimCommand::Capture { point_id, .. } => obs
            .points
            .iter()
            .find(|p| p.id == *point_id)
            .map(|p| (p.x, p.z)),
        _ => None,
    }
}

/// Where a squad at `(sx, sz)` walking to `(tx, tz)` should pass mine `m`: beside it, on
/// the side the straight line already leans to.
fn detour_point(m: &ObservedMine, sx: f32, sz: f32, tx: f32, tz: f32) -> (f32, f32) {
    let (dx, dz) = (tx - sx, tz - sz);
    let len = (dx * dx + dz * dz).sqrt().max(0.01);
    let (nx, nz) = (-dz / len, dx / len);
    let side = (m.x - sx) * nx + (m.z - sz) * nz;
    let sign = if side > 0.0 { -1.0 } else { 1.0 };
    let off = danger(m) + MINE_DETOUR_EXTRA_M;
    (m.x + nx * sign * off, m.z + nz * sign * off)
}

fn mine_orders(
    st: &mut AiM60,
    obs: &PlayerObservation,
    cmds: &mut Vec<SimCommand>,
    taken: &mut Vec<u32>,
) {
    let mines = &obs.m60.known_mines;
    let tick = obs.tick;
    // A gun still shelling the spot of a mine that is gone stops.
    for &(mine, squad, _, shelled) in &st.mine_jobs {
        let gone = !mines.iter().any(|m| m.id == mine);
        let shelling =
            own(obs, squad).is_some_and(|s| matches!(s.order, OrderKind::AttackGround { .. }));
        if gone && shelled && shelling && !retreats(cmds, squad) {
            cmds.push(SimCommand::Stop { squad_id: squad });
        }
    }
    st.mine_jobs.retain(|j| {
        mines.iter().any(|m| m.id == j.0) && own(obs, j.1).is_some_and(|s| !s.retreating)
    });
    if mines.is_empty() {
        return;
    }
    let retry = u64::from(SIM_TICK_HZ) * MINE_JOB_RETRY_SECS;
    let fit = |s: &ObservedSquad, taken: &[u32], cmds: &[SimCommand]| {
        // Nobody under fire goes off to clear one (BUG-315).
        !s.retreating
            && s.models > 0
            && !s.garrisoned
            && !s.in_combat
            && s.suppression < ERRAND_SUPPRESSION
            && !taken.contains(&s.id)
            && !retreats(cmds, s.id)
    };

    // 1. Clear: a sweeper walks up, else a mortar or gun shells the spot from a distance.
    for m in mines {
        let job = st.mine_jobs.iter().position(|j| j.0 == m.id);
        if let Some(i) = job {
            let (_, squad, since, _) = st.mine_jobs[i];
            taken.push(squad);
            clear_orders(cmds, squad);
            if tick.saturating_sub(since) < retry {
                continue;
            }
            st.mine_jobs.remove(i);
            taken.retain(|&t| t != squad);
        }
        let near = |a: &&ObservedSquad, b: &&ObservedSquad| {
            dist_sq(a.x, a.z, m.x, m.z)
                .total_cmp(&dist_sq(b.x, b.z, m.x, m.z))
                .then(a.id.cmp(&b.id))
        };
        let reach2 = MINE_CLEARER_REACH_M * MINE_CLEARER_REACH_M;
        let sweeper = obs
            .m60
            .sweepers
            .iter()
            .filter_map(|&id| own(obs, id))
            .filter(|s| fit(s, taken, cmds) && dist_sq(s.x, s.z, m.x, m.z) <= reach2)
            .min_by(near);
        if let Some(s) = sweeper {
            let d = dist_sq(s.x, s.z, m.x, m.z).sqrt();
            let stand = MINE_SWEEP_STANDOFF_M.max(m.trigger_radius + 1.0);
            clear_orders(cmds, s.id);
            if d > stand + 1.0 {
                let t = stand / d;
                cmds.push(SimCommand::Move {
                    squad_id: s.id,
                    x: m.x + (s.x - m.x) * t,
                    z: m.z + (s.z - m.z) * t,
                    facing: None,
                });
            }
            taken.push(s.id);
            st.mine_jobs.push((m.id, s.id, tick, false));
            continue;
        }
        let gun = obs
            .m60
            .ground_attackers
            .iter()
            .filter_map(|&(id, range)| own(obs, id).map(|s| (s, range)))
            .filter(|(s, _)| fit(s, taken, cmds) && dist_sq(s.x, s.z, m.x, m.z) <= reach2)
            .min_by(|a, b| near(&a.0, &b.0));
        if let Some((s, range)) = gun {
            let d = dist_sq(s.x, s.z, m.x, m.z).sqrt();
            let closest = m.trigger_radius + MINE_SHELL_STANDOFF_M;
            clear_orders(cmds, s.id);
            if d <= range - 2.0 && d >= closest {
                cmds.push(SimCommand::AttackGround {
                    squad_id: s.id,
                    x: m.x,
                    z: m.z,
                });
                st.mine_jobs.push((m.id, s.id, tick, true));
            } else {
                // Walk to a firing spot on the line to the mine, well outside its trigger.
                let want = (range * 0.8)
                    .max(closest + 2.0)
                    .min(range - 3.0)
                    .max(closest);
                let t = want / d.max(0.01);
                cmds.push(SimCommand::Move {
                    squad_id: s.id,
                    x: m.x + (s.x - m.x) * t,
                    z: m.z + (s.z - m.z) * t,
                    facing: None,
                });
            }
            taken.push(s.id);
        }
    }

    // 2. Avoid: no order of this think walks a squad through a remembered mine.
    let can_clear = !obs.m60.sweepers.is_empty() || !obs.m60.ground_attackers.is_empty();
    let old = std::mem::take(cmds);
    for cmd in old {
        let (Some(squad), Some((tx, tz))) = (cmd.squad_id(), walk_target(obs, &cmd)) else {
            cmds.push(cmd);
            continue;
        };
        let Some(sq) = own(obs, squad).filter(|s| !st.mine_jobs.iter().any(|j| j.1 == s.id)) else {
            cmds.push(cmd);
            continue;
        };
        // A squad already inside a mine's circle is left to walk out.
        let outside = |m: &&ObservedMine| dist_sq(sq.x, sq.z, m.x, m.z) > danger(m).powi(2);
        let on_target = mines
            .iter()
            .filter(outside)
            .find(|m| dist_sq(tx, tz, m.x, m.z) <= danger(m).powi(2));
        if let Some(m) = on_target {
            if !can_clear {
                // Nothing can clear it: the order stands (the point is not given up).
                cmds.push(cmd);
                continue;
            }
            // Wait beside the mine until it is cleared.
            let d = dist_sq(sq.x, sq.z, m.x, m.z).sqrt();
            let hold = danger(m) + MINE_DETOUR_EXTRA_M;
            if d > hold + 2.0 {
                let t = hold / d;
                cmds.push(SimCommand::Move {
                    squad_id: squad,
                    x: m.x + (sq.x - m.x) * t,
                    z: m.z + (sq.z - m.z) * t,
                    facing: None,
                });
            }
            continue;
        }
        let in_way = mines
            .iter()
            .filter(outside)
            .filter(|m| point_segment_dist_sq(m.x, m.z, sq.x, sq.z, tx, tz) <= danger(m).powi(2))
            .min_by(|a, b| {
                dist_sq(sq.x, sq.z, a.x, a.z)
                    .total_cmp(&dist_sq(sq.x, sq.z, b.x, b.z))
                    .then(a.id.cmp(&b.id))
            });
        match in_way {
            Some(m) if !matches!(cmd, SimCommand::Queued(_)) => {
                let (wx, wz) = detour_point(m, sq.x, sq.z, tx, tz);
                cmds.push(SimCommand::Move {
                    squad_id: squad,
                    x: wx,
                    z: wz,
                    facing: None,
                });
                cmds.push(SimCommand::Queued(Box::new(cmd)));
            }
            _ => cmds.push(cmd),
        }
    }
}

// ---------------------------------------------------------------------------- BUG-174

/// Unit vector from sandbag wall `sb` toward the enemy: the wall's facing, turned away
/// from the observer's own HQ if a wall was laid facing home.
pub(crate) fn sandbag_enemy_side(obs: &PlayerObservation, sb: &ObservedSandbag) -> (f32, f32) {
    let (ax, az) = (sb.yaw.psin(), -sb.yaw.pcos());
    if ax * (sb.x - obs.hq.0) + az * (sb.z - obs.hq.1) < 0.0 {
        (-ax, -az)
    } else {
        (ax, az)
    }
}

fn wire_orders(
    st: &mut AiM60,
    obs: &PlayerObservation,
    cmds: &mut Vec<SimCommand>,
    taken: &mut Vec<u32>,
) {
    let tick = obs.tick;
    st.wire_tries
        .retain(|t| obs.m60.sandbags.iter().any(|s| s.id == t.0));
    if obs.m60.sandbags.is_empty() || obs.m60.wire_builders.is_empty() {
        return;
    }
    let retry = u64::from(SIM_TICK_HZ) * WIRE_RETRY_SECS;
    for sb in &obs.m60.sandbags {
        let (ax, az) = sandbag_enemy_side(obs, sb);
        let (wx, wz) = crate::construction::wire_placement::ai_wire_spot(sb.x, sb.z, ax, az);
        if obs
            .m60
            .team_wire
            .iter()
            .any(|w| dist_sq(w.0, w.1, wx, wz) <= WIRE_DONE_M * WIRE_DONE_M)
        {
            continue;
        }
        if st
            .wire_tries
            .iter()
            .any(|t| t.0 == sb.id && tick.saturating_sub(t.1) < retry)
        {
            continue;
        }
        // Combat safety: nobody strings wire in front of the enemy's guns.
        let safe2 = WIRE_SAFE_RADIUS_M * WIRE_SAFE_RADIUS_M;
        if obs
            .enemies
            .iter()
            .any(|e| e.ticks_since_seen <= 80 && dist_sq(e.x, e.z, wx, wz) <= safe2)
        {
            continue;
        }
        if obs
            .m60
            .known_mines
            .iter()
            .any(|m| dist_sq(m.x, m.z, wx, wz) <= danger(m).powi(2))
        {
            continue;
        }
        let building = |s: &ObservedSquad| {
            matches!(
                s.order,
                OrderKind::ConstructBuilding(_)
                    | OrderKind::ConstructDefense(_)
                    | OrderKind::RepairVehicle(_)
            ) || cmds.iter().any(|c| {
                let c = inner(c);
                c.squad_id() == Some(s.id)
                    && matches!(
                        c,
                        SimCommand::BuildStructure { .. }
                            | SimCommand::BuildFieldDefense { .. }
                            | SimCommand::ConstructBuilding { .. }
                            | SimCommand::ConstructDefense { .. }
                    )
            })
        };
        let reach2 = WIRE_BUILDER_REACH_M * WIRE_BUILDER_REACH_M;
        let builder = obs
            .m60
            .wire_builders
            .iter()
            .filter_map(|&id| own(obs, id))
            .filter(|s| {
                !s.retreating
                    && s.models > 0
                    && !s.garrisoned
                    && !s.in_combat
                    && s.suppression < 0.20
                    && s.hp_ratio > 0.5
                    && !taken.contains(&s.id)
                    && !retreats(cmds, s.id)
                    && !building(s)
                    && dist_sq(s.x, s.z, wx, wz) <= reach2
            })
            .min_by(|a, b| {
                // Idle builders first, then the nearest.
                (!a.idle)
                    .cmp(&!b.idle)
                    .then(dist_sq(a.x, a.z, wx, wz).total_cmp(&dist_sq(b.x, b.z, wx, wz)))
                    .then(a.id.cmp(&b.id))
            })
            .map(|s| s.id);
        let Some(id) = builder else { continue };
        clear_orders(cmds, id);
        cmds.push(SimCommand::BuildFieldDefense {
            squad_id: id,
            kind: FieldDefenseKind::BarbedWire,
            x: wx,
            z: wz,
            yaw: ax.patan2(-az),
        });
        taken.push(id);
        st.wire_tries.retain(|t| t.0 != sb.id);
        st.wire_tries.push((sb.id, tick));
    }
}

// ---------------------------------------------------------------------------- BUG-170

/// Whether every order `squad` got this think is a plain movement or attack order, and
/// whether one of them is an attack.
fn movement_only(cmds: &[SimCommand], squad: u32) -> (bool, bool) {
    let mut attack = false;
    for c in cmds
        .iter()
        .map(inner)
        .filter(|c| c.squad_id() == Some(squad))
    {
        match c {
            SimCommand::AttackMove { .. } | SimCommand::AttackSquad { .. } => attack = true,
            SimCommand::Move { .. } | SimCommand::Stop { .. } => {}
            SimCommand::ThrowGrenade { .. }
            | SimCommand::ThrowAtGrenade { .. }
            | SimCommand::ThrowSmoke { .. }
            | SimCommand::Reinforce { .. } => {}
            _ => return (false, attack),
        }
    }
    (true, attack)
}

fn range_orders(
    st: &mut AiM60,
    obs: &PlayerObservation,
    cmds: &mut Vec<SimCommand>,
    taken: &mut Vec<u32>,
) {
    let tick = obs.tick;
    st.fall_backs.retain(|f| own(obs, f.0).is_some());
    let fit = |sq: &ObservedSquad| {
        sq.models > 0
            && !sq.retreating
            && !sq.garrisoned
            && !sq.role.is_vehicle()
            && !sq.role.is_team_weapon()
    };
    let foot = |e: &&crate::ObservedEnemy| {
        e.models > 0
            && !e.role.is_vehicle()
            && !e.garrisoned
            && e.ticks_since_seen <= RANGE_FRESH_TICKS
    };

    // Close-range squads go at the infantry they are fighting; the sim stops them at
    // their stand-off (`combat::close_quarters::close_range_standoff`).
    for &(id, standoff) in &obs.m60.close_range {
        let Some(sq) = own(obs, id) else { continue };
        if taken.contains(&id)
            || retreats(cmds, id)
            || !fit(sq)
            || sq.hp_ratio < 0.5
            || sq.suppression >= 0.40
        {
            continue;
        }
        if !matches!(
            sq.order,
            OrderKind::None | OrderKind::AttackMove { .. } | OrderKind::AttackSquad(_)
        ) {
            continue;
        }
        let (plain, ordered_attack) = movement_only(cmds, id);
        if !plain {
            continue;
        }
        let target = obs
            .enemies
            .iter()
            .filter(foot)
            .map(|e| (dist_sq(sq.x, sq.z, e.x, e.z).sqrt(), e))
            .filter(|(d, e)| {
                *d <= if e.role == crate::SquadRole::MachineGun {
                    CLOSE_ASSAULT_MG_M
                } else {
                    CLOSE_ASSAULT_REACH_M
                }
            })
            .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.squad_id.cmp(&b.1.squad_id)));
        let Some((d, e)) = target else { continue };
        let fighting = sq.in_combat
            || ordered_attack
            || matches!(
                sq.order,
                OrderKind::AttackMove { .. } | OrderKind::AttackSquad(_)
            );
        if !fighting && d > CLOSE_ASSAULT_SURE_M {
            continue;
        }
        taken.push(id);
        if d <= standoff + 1.0 {
            // Already on top of them: stand and shoot, whatever cover the think wanted.
            clear_orders(cmds, id);
            continue;
        }
        if sq.order == OrderKind::AttackSquad(e.squad_id) {
            clear_orders(cmds, id);
            continue;
        }
        clear_orders(cmds, id);
        cmds.push(SimCommand::AttackSquad {
            squad_id: id,
            target_id: e.squad_id,
        });
    }

    // Rifle squads rushed by a close-range squad step back to their own distance.
    let retry = u64::from(SIM_TICK_HZ) * FALL_BACK_RETRY_SECS;
    for sq in &obs.own_squads {
        let id = sq.id;
        if taken.contains(&id)
            || retreats(cmds, id)
            || !fit(sq)
            || sq.suppression >= 0.40
            || sq.cover == crate::CoverLevel::Heavy
            || obs.m60.close_range.iter().any(|c| c.0 == id)
            || !matches!(
                sq.order,
                OrderKind::None | OrderKind::AttackMove { .. } | OrderKind::AttackSquad(_)
            )
        {
            continue;
        }
        let rusher = obs
            .enemies
            .iter()
            .filter(foot)
            .filter(|e| obs.m60.close_range_enemies.contains(&e.squad_id))
            .map(|e| (dist_sq(sq.x, sq.z, e.x, e.z).sqrt(), e))
            .filter(|(d, _)| *d <= RUSHED_M)
            .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.squad_id.cmp(&b.1.squad_id)));
        let Some((d, e)) = rusher else { continue };
        if st
            .fall_backs
            .iter()
            .any(|f| f.0 == id && tick.saturating_sub(f.1) < retry)
        {
            // Still walking back: the think's other orders would turn it round again.
            clear_orders(cmds, id);
            taken.push(id);
            continue;
        }
        // Straight away from the rush; with the enemy on top of the squad, toward the HQ.
        let (mut ux, mut uz) = (sq.x - e.x, sq.z - e.z);
        if d < 0.5 {
            (ux, uz) = (obs.hq.0 - sq.x, obs.hq.1 - sq.z);
        }
        let len = (ux * ux + uz * uz).sqrt();
        if len < 0.01 {
            continue;
        }
        let step = (FALL_BACK_TO_M - d).max(4.0);
        let (x, z) = (sq.x + ux / len * step, sq.z + uz / len * step);
        clear_orders(cmds, id);
        cmds.push(SimCommand::Move {
            squad_id: id,
            x,
            z,
            facing: Some((e.x - x).patan2(e.z - z)),
        });
        st.fall_backs.retain(|f| f.0 != id);
        st.fall_backs.push((id, tick));
        taken.push(id);
    }
}
