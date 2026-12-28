//! Milestone 68b: JD's elite AI micro for ranks 16-20 (BUG-271 .. BUG-274).
//!
//! * **BUG-271, finish the wipe.** Squads that have a retreating enemy squad with few
//!   models or little health in reach shoot it (`AttackSquad`) instead of spreading their
//!   fire over healthy squads, and let it go before they chase it home. A squad with a
//!   kill grenade ready leads the throw along the retreater's line home by its wind-up,
//!   flight and fuse, so the blast meets the squad where it will be.
//! * **BUG-272, tank crush.** A fast medium or heavy tank (T-34/76, T-34/85, Cromwell,
//!   Sherman, Panzer IV, Panther, Comet) drives over a set-up HMG or mortar, a pinned or
//!   suppressed squad or an isolated squad that carries no snare: it aims 6-8 m past the
//!   target so it keeps full crush speed, never at retreating infantry, never into a seen
//!   AT gun, tank destroyer or a knot of snare infantry, and it backs out the moment AT
//!   answers.
//! * **BUG-273, artillery.** Katyusha, Walking Stuka, Panzerwerfer, Priest, Sexton and
//!   Calliope back off toward their base while the barrage recharges (more than 10 s left)
//!   and roll back to their firing spot about 8-10 s before it is ready. Two or more seen
//!   enemy squads retreating to one place draw a barrage on their arrival zone (the HQ
//!   medics or a seen forward retreat point); a Vet 1 Katyusha sweeps from the retreaters
//!   into it. The Walking Stuka goes first for ambulances, Forward Assemblies, OKW medical
//!   trucks, forward retreat points and clustered team weapons; the Priest for OKW trucks
//!   and enemy artillery.
//! * **BUG-274, close air support.** With a recon and a strafe call both ready, the AI
//!   flies the recon over a seen enemy rocket or self-propelled gun or a badly hurt tank and
//!   strafes it. Its own artillery and hurt tanks leave a seen strafing corridor, or the
//!   line a seen enemy recon plane flies, sideways: the shortest way out of a lane.
//!
//! Zero cheats: everything is read from [`PlayerObservation::m68b`], which holds only what
//! the team sees now and the public map, and every loop runs in id order, so the same
//! observation always gives the same orders.

use poz2_map::portable_math::PortableMath;
use crate::ai_snares_and_mines::{clear_orders, retreats};
use crate::ai_observed_enemies::{RetreatPointKind, SeenEnemy, StrafeLane, StructureTag, UnitTag};
use crate::{ObservedSquad, PlayerObservation, SIM_TICK_HZ, SimCommand, SquadRole, dist_sq};

/// First rank these rules play at.
pub const M68B_MIN_LEVEL: u8 = 16;

// ---- BUG-271 ---------------------------------------------------------------------------

/// A retreating enemy with this many models or fewer is a wipe to finish.
pub const WIPE_MAX_MODELS: u32 = 2;
/// ... or with this little health left (rank 16; +0.02 a rank).
pub const WIPE_MAX_HP: f32 = 0.35;
/// Let a retreater go once it is this near its retreat point (m): no chasing into the base.
pub const WIPE_LEASH_M: f32 = 40.0;
/// Speed (m/s) assumed for a retreater seen standing (retail retreat adds 2 m/s to 3).
pub const RETREAT_SPEED_FALLBACK: f32 = 5.0;

// ---- BUG-272 ---------------------------------------------------------------------------

/// How far past the target the tank drives (m): it keeps crush speed through the squad.
pub const CRUSH_OVERSHOOT_M: f32 = 7.0;
/// A tank goes for targets this near (m).
pub const CRUSH_REACH_M: f32 = 55.0;
/// A target is isolated with no other enemy squad this near (m).
pub const CRUSH_ISOLATED_M: f32 = 18.0;
/// No crush with a seen AT gun, tank destroyer or assault gun this near the target (m).
pub const CRUSH_AT_SCREEN_M: f32 = 55.0;
/// ... or two snare squads this near it (m).
pub const CRUSH_SNARE_SCREEN_M: f32 = 22.0;
/// The tank backs out once it lost this much hull since the run began.
pub const CRUSH_ABORT_HP_DROP: f32 = 0.12;
/// A run lasts at most this long (s).
pub const CRUSH_RUN_SECS: f32 = 9.0;

// ---- BUG-273 ---------------------------------------------------------------------------

/// Barrage recharge above which the gun backs off (s).
pub const SCOOT_AWAY_ABOVE_SECS: f32 = 10.0;
/// Barrage recharge at or below which it rolls back up (s): 8-10 s before it is ready.
pub const SCOOT_RETURN_AT_SECS: f32 = 9.0;
/// How far toward its HQ the gun backs off (m).
pub const SCOOT_BACK_M: f32 = 25.0;
/// Rocket artillery reach the AI plans with (m), self-propelled guns a little more.
pub const ROCKET_REACH_M: f32 = 110.0;
pub const SPG_REACH_M: f32 = 140.0;
/// Squads count as one group within this (m).
pub const CLUSTER_M: f32 = 15.0;
/// The arrival zone sits this far in front of the retreat point, toward the retreaters.
pub const ARRIVAL_OFFSET_M: f32 = 8.0;

// ---- BUG-274 ---------------------------------------------------------------------------

/// A tank under this hull is "wounded": a strafe target, and a strafe evader.
pub const CAS_WOUNDED_HP: f32 = 0.45;
/// Seconds between two recon + strafe combos.
pub const CAS_GAP_SECS: f32 = 30.0;
/// A squad this near a lane's edge (m) is in it...
pub const STRAFE_MARGIN_M: f32 = 6.0;
/// ... and leaves it this far past its edge (m).
pub const STRAFE_CLEAR_M: f32 = 10.0;
/// For this long (s) after leaving a lane a squad is not led back across it (BUG-327).
pub const STRAFE_DODGED_SECS: f32 = 15.0;
/// A recon sweep is taken as a lane this wide either side (m).
pub const RECON_LANE_HALF_WIDTH_M: f32 = 12.0;

/// A crush run under way.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CrushRun {
    pub tank: u32,
    pub target: u32,
    /// Where the tank started: it backs out to here.
    pub from: (f32, f32),
    pub hp: f32,
    pub tick: u64,
    pub backing: bool,
}

/// What the Milestone 68b rules remember between thinks.
#[derive(Debug, Clone, Default)]
pub struct AiM68b {
    /// Wipe focus orders: `(own squad, enemy squad)`.
    pub focus: Vec<(u32, u32)>,
    /// Lead grenade throws: `(squad, tick)`.
    pub leads: Vec<(u32, u64)>,
    pub crush: Vec<CrushRun>,
    /// Artillery backing off: `(squad, firing spot, returning)`.
    pub scoot: Vec<(u32, (f32, f32), bool)>,
    /// Last barrage order per gun: `(squad, tick)`.
    pub fired: Vec<(u32, u64)>,
    /// Tick of the last recon + strafe combo.
    pub last_cas: Option<u64>,
    /// Milestone 86: recon beside the target, the strafe along its hull ([`cas_lines`]).
    pub cas_beside: bool,
    /// Squads leaving a strafe lane: `(squad, exit, until tick)`.
    pub escapes: Vec<(u32, (f32, f32), u64)>,
    /// BUG-327: when each squad last left one, kept for [`STRAFE_DODGED_SECS`].
    pub dodged: Vec<(u32, u64)>,
}

fn ticks(secs: f32) -> u64 {
    (secs * SIM_TICK_HZ as f32).round() as u64
}

fn dist(ax: f32, az: f32, bx: f32, bz: f32) -> f32 {
    dist_sq(ax, az, bx, bz).sqrt()
}

fn unit(dx: f32, dz: f32) -> Option<(f32, f32)> {
    let l = (dx * dx + dz * dz).sqrt();
    (l > 0.01).then(|| (dx / l, dz / l))
}

/// Keep `(x, z)` 4 m inside the playable map.
fn on_map(obs: &PlayerObservation, x: f32, z: f32) -> (f32, f32) {
    let (hw, hh) = obs.map_half_extent;
    if hw <= 4.0 || hh <= 4.0 {
        return (x, z);
    }
    (x.clamp(-hw + 4.0, hw - 4.0), z.clamp(-hh + 4.0, hh - 4.0))
}

/// Infantry that may carry an AT snare or satchel (a player cannot tell the research).
fn snare_role(role: SquadRole) -> bool {
    matches!(role, SquadRole::LineInfantry | SquadRole::EliteInfantry)
}

// =========================================================================================
// BUG-271: finish the wipe
// =========================================================================================

/// Whether seen enemy `e` is a retreating squad close to being wiped at rank `level`.
pub fn is_wipe_candidate(e: &SeenEnemy, level: u8) -> bool {
    let hp = WIPE_MAX_HP + 0.02 * f32::from(level.saturating_sub(M68B_MIN_LEVEL));
    e.retreating
        && e.role.is_infantry()
        && e.models > 0
        && (e.models <= WIPE_MAX_MODELS || e.hp_ratio <= hp)
}

/// The wipe `sq` should finish: a retreating candidate within `reach`, fewest models, then
/// least health, then nearest, then lowest id. One still near enough its retreat point to
/// be let go is never picked.
pub fn wipe_target<'a>(
    obs: &'a PlayerObservation,
    sq: &ObservedSquad,
    reach: f32,
    level: u8,
) -> Option<&'a SeenEnemy> {
    obs.m68b
        .enemies
        .iter()
        .filter(|e| is_wipe_candidate(e, level) && dist_sq(sq.x, sq.z, e.x, e.z) <= reach * reach)
        .filter(|e| {
            obs.m68b
                .retreat_point_for(e.owner, e.x, e.z)
                .is_none_or(|(rx, rz)| dist_sq(e.x, e.z, rx, rz) > WIPE_LEASH_M * WIPE_LEASH_M)
        })
        .min_by(|a, b| {
            a.models
                .cmp(&b.models)
                .then(a.hp_ratio.total_cmp(&b.hp_ratio))
                .then(dist_sq(sq.x, sq.z, a.x, a.z).total_cmp(&dist_sq(sq.x, sq.z, b.x, b.z)))
                .then(a.squad_id.cmp(&b.squad_id))
        })
}

/// Where a retreating `e` will be `lead_secs` from now: along the line to its known retreat
/// point (else its heading) at its seen speed, never past the point.
pub fn retreat_lead_point(obs: &PlayerObservation, e: &SeenEnemy, lead_secs: f32) -> (f32, f32) {
    let dest = obs.m68b.retreat_point_for(e.owner, e.x, e.z);
    let (dir, room) = match dest
        .and_then(|(rx, rz)| unit(rx - e.x, rz - e.z).map(|u| (u, dist(e.x, e.z, rx, rz))))
    {
        Some(d) => d,
        None => ((e.heading.psin(), e.heading.pcos()), f32::MAX),
    };
    let speed = if e.speed > 0.5 {
        e.speed
    } else {
        RETREAT_SPEED_FALLBACK
    };
    let travel = (speed * lead_secs.max(0.0)).min(room);
    on_map(obs, e.x + dir.0 * travel, e.z + dir.1 * travel)
}

/// Reach (m) a squad plans its wipe fire with.
fn fire_reach(obs: &PlayerObservation, sq: &ObservedSquad) -> f32 {
    let weapon = obs.m68b.kit(sq.id).map_or(30.0, |k| k.range);
    weapon.clamp(20.0, 45.0)
}

/// Squads that shoot wipes: foot infantry and gun vehicles (no team weapons, no artillery).
fn shoots_wipes(sq: &ObservedSquad) -> bool {
    !sq.role.is_team_weapon() && sq.role != SquadRole::RocketArtillery
}

pub(crate) fn finish_wipes(
    st: &mut AiM68b,
    obs: &PlayerObservation,
    level: u8,
    cmds: &mut Vec<SimCommand>,
    handled: &mut Vec<u32>,
    reserved: &[u32],
) {
    let tick = obs.tick;
    // Let a focus go once its target is out of sight, out of reach, or home.
    let mut stops = Vec::new();
    st.focus.retain(|&(own, target)| {
        let Some(sq) = obs.own_squads.iter().find(|s| s.id == own && !s.retreating) else {
            return false;
        };
        let keep = obs.m68b.enemy(target).is_some_and(|e| {
            e.retreating
                && dist_sq(sq.x, sq.z, e.x, e.z) <= (fire_reach(obs, sq) * 1.25).powi(2)
                && obs
                    .m68b
                    .retreat_point_for(e.owner, e.x, e.z)
                    .is_none_or(|(rx, rz)| dist_sq(e.x, e.z, rx, rz) > WIPE_LEASH_M * WIPE_LEASH_M)
        });
        if !keep {
            stops.push(own);
        }
        keep
    });
    for own in stops {
        if !handled.contains(&own) && !reserved.contains(&own) {
            cmds.push(SimCommand::Stop { squad_id: own });
            handled.push(own);
        }
    }
    st.leads.retain(|l| tick.saturating_sub(l.1) < ticks(6.0));
    // Milestone 85 (BUG-620): `obs` holds the bank as the orders so far leave it.
    let mut mun = obs.resources.munitions;
    let mut squads: Vec<&ObservedSquad> = obs.own_squads.iter().collect();
    squads.sort_by_key(|s| s.id);
    for sq in squads {
        if sq.retreating
            || sq.garrisoned
            || handled.contains(&sq.id)
            || reserved.contains(&sq.id)
            || !shoots_wipes(sq)
        {
            continue;
        }
        // Lead grenade: aimed where the retreater will be when it goes off.
        if let Some((range, lead)) = obs.m68b.kit(sq.id).and_then(|k| k.grenade)
            && mun >= 30.0
            && !st.leads.iter().any(|l| l.0 == sq.id)
            && let Some(e) = wipe_target(obs, sq, range + 6.0, level)
        {
            let (x, z) = retreat_lead_point(obs, e, lead);
            if dist_sq(sq.x, sq.z, x, z) <= range * range
                && !obs
                    .own_squads
                    .iter()
                    .any(|o| dist_sq(o.x, o.z, x, z) <= 6.0 * 6.0)
            {
                cmds.push(SimCommand::ThrowGrenade {
                    squad_id: sq.id,
                    x,
                    z,
                });
                st.leads.push((sq.id, tick));
                handled.push(sq.id);
                mun -= 30.0;
                continue;
            }
        }
        // Focus fire on the wipe in reach.
        let Some(e) = wipe_target(obs, sq, fire_reach(obs, sq), level) else {
            continue;
        };
        if st.focus.iter().any(|f| f.0 == sq.id && f.1 == e.squad_id) {
            handled.push(sq.id);
            continue;
        }
        st.focus.retain(|f| f.0 != sq.id);
        st.focus.push((sq.id, e.squad_id));
        cmds.push(SimCommand::AttackSquad {
            squad_id: sq.id,
            target_id: e.squad_id,
        });
        handled.push(sq.id);
    }
}

// =========================================================================================
// BUG-272: tank crush
// =========================================================================================

/// Whether a seen AT screen guards `(x, z)`: an AT gun, tank destroyer or assault gun
/// within [`CRUSH_AT_SCREEN_M`], or two snare squads within [`CRUSH_SNARE_SCREEN_M`].
pub fn at_screen_near(obs: &PlayerObservation, x: f32, z: f32) -> bool {
    let guns = obs.m68b.enemies.iter().any(|e| {
        matches!(
            e.role,
            SquadRole::AtGun | SquadRole::TankDestroyer | SquadRole::AssaultGun
        ) && dist_sq(x, z, e.x, e.z) <= CRUSH_AT_SCREEN_M * CRUSH_AT_SCREEN_M
    });
    let snares = obs
        .m68b
        .enemies
        .iter()
        .filter(|e| {
            snare_role(e.role)
                && !e.retreating
                && dist_sq(x, z, e.x, e.z) <= CRUSH_SNARE_SCREEN_M.powi(2)
        })
        .count();
    guns || snares >= 2
}

/// Whether a seen enemy is a prime crush target: a set-up HMG or mortar, a pinned or
/// suppressed foot squad, or an isolated foot squad without a snare. Never a retreating one.
pub fn is_crush_target(obs: &PlayerObservation, e: &SeenEnemy) -> bool {
    if e.retreating || !e.role.is_infantry() || e.models == 0 {
        return false;
    }
    let team_weapon = matches!(e.role, SquadRole::MachineGun | SquadRole::Mortar) && e.set_up;
    let held = e.pinned || e.suppressed;
    let isolated = !snare_role(e.role)
        && !obs.m68b.enemies.iter().any(|o| {
            o.squad_id != e.squad_id
                && dist_sq(o.x, o.z, e.x, e.z) <= CRUSH_ISOLATED_M * CRUSH_ISOLATED_M
        });
    team_weapon || held || isolated
}

/// The crush target of tank `sq`: the nearest prime target in reach with no AT screen
/// near it or on the way, set-up team weapons first.
pub fn crush_target<'a>(obs: &'a PlayerObservation, sq: &ObservedSquad) -> Option<&'a SeenEnemy> {
    obs.m68b
        .enemies
        .iter()
        .filter(|e| {
            dist_sq(sq.x, sq.z, e.x, e.z) <= CRUSH_REACH_M * CRUSH_REACH_M
                && is_crush_target(obs, e)
        })
        .filter(|e| {
            let (px, pz) = crush_waypoint(obs, sq, e);
            !at_screen_near(obs, e.x, e.z) && !at_screen_near(obs, px, pz)
        })
        .min_by(|a, b| {
            let rank = |e: &SeenEnemy| u8::from(!(e.set_up && e.role.is_team_weapon()));
            rank(a)
                .cmp(&rank(b))
                .then(dist_sq(sq.x, sq.z, a.x, a.z).total_cmp(&dist_sq(sq.x, sq.z, b.x, b.z)))
                .then(a.squad_id.cmp(&b.squad_id))
        })
}

/// The point [`CRUSH_OVERSHOOT_M`] past `e` on the line from tank `sq`: the tank keeps
/// crush speed through the squad instead of braking on top of it.
pub fn crush_waypoint(obs: &PlayerObservation, sq: &ObservedSquad, e: &SeenEnemy) -> (f32, f32) {
    let (ux, uz) = unit(e.x - sq.x, e.z - sq.z).unwrap_or((e.heading.psin(), e.heading.pcos()));
    on_map(
        obs,
        e.x + ux * CRUSH_OVERSHOOT_M,
        e.z + uz * CRUSH_OVERSHOOT_M,
    )
}

/// Whether enemy AT answers a crush run of the tank at `(x, z)`: a seen AT gun, tank
/// destroyer or assault gun within [`CRUSH_AT_SCREEN_M`] of it, or snare squads close in.
fn at_answers(obs: &PlayerObservation, x: f32, z: f32) -> bool {
    at_screen_near(obs, x, z)
}

pub(crate) fn tank_crush(
    st: &mut AiM68b,
    obs: &PlayerObservation,
    cmds: &mut Vec<SimCommand>,
    handled: &mut Vec<u32>,
    reserved: &mut Vec<u32>,
) {
    let tick = obs.tick;
    // Runs under way: back out when AT answers or the hull drops; end when done.
    let mut runs = std::mem::take(&mut st.crush);
    runs.retain_mut(|run| {
        let Some(sq) = obs
            .own_squads
            .iter()
            .find(|s| s.id == run.tank && !s.retreating)
        else {
            return false;
        };
        if retreats(cmds, sq.id) {
            return false;
        }
        let age = tick.saturating_sub(run.tick);
        if run.backing {
            let home = dist_sq(sq.x, sq.z, run.from.0, run.from.1) <= 4.0 * 4.0;
            if home || age > ticks(CRUSH_RUN_SECS * 2.0) {
                return false;
            }
            handled.push(sq.id);
            reserved.push(sq.id);
            return true;
        }
        if at_answers(obs, sq.x, sq.z) || sq.hp_ratio <= run.hp - CRUSH_ABORT_HP_DROP {
            clear_orders(cmds, sq.id);
            cmds.push(SimCommand::ReverseMove {
                squad_id: sq.id,
                x: run.from.0,
                z: run.from.1,
            });
            run.backing = true;
            handled.push(sq.id);
            reserved.push(sq.id);
            return true;
        }
        let target_live = obs.m68b.enemy(run.target).is_some_and(|e| !e.retreating);
        if !target_live || age > ticks(CRUSH_RUN_SECS) || sq.idle && age > ticks(1.0) {
            return false;
        }
        handled.push(sq.id);
        reserved.push(sq.id);
        true
    });
    st.crush = runs;
    let mut tanks: Vec<&ObservedSquad> = obs
        .own_squads
        .iter()
        .filter(|s| {
            !s.retreating
                && s.hp_ratio >= 0.5
                && !handled.contains(&s.id)
                && !reserved.contains(&s.id)
                && obs
                    .m68b
                    .kit(s.id)
                    .is_some_and(|k| k.can_crush && k.tag == UnitTag::FastCrusher)
        })
        .collect();
    tanks.sort_by_key(|s| s.id);
    for sq in tanks {
        if at_screen_near(obs, sq.x, sq.z) {
            continue;
        }
        let Some(e) = crush_target(obs, sq) else {
            continue;
        };
        if st.crush.iter().any(|r| r.target == e.squad_id) {
            continue;
        }
        let (x, z) = crush_waypoint(obs, sq, e);
        clear_orders(cmds, sq.id);
        cmds.push(SimCommand::Move {
            squad_id: sq.id,
            x,
            z,
            facing: None,
        });
        st.crush.push(CrushRun {
            tank: sq.id,
            target: e.squad_id,
            from: (sq.x, sq.z),
            hp: sq.hp_ratio,
            tick,
            backing: false,
        });
        handled.push(sq.id);
        reserved.push(sq.id);
    }
}

// =========================================================================================
// BUG-273: artillery
// =========================================================================================

fn reach_of(tag: UnitTag) -> f32 {
    if matches!(tag, UnitTag::Priest | UnitTag::Sexton) {
        SPG_REACH_M
    } else {
        ROCKET_REACH_M
    }
}

/// A mass retreat's `(arrival zone, retreaters' centre, retreating squads)`.
pub type RetreatZone = ((f32, f32), (f32, f32), usize);

/// The arrival zone of a mass retreat: the known retreat point two or more seen retreating
/// enemy squads head for, stepped [`ARRIVAL_OFFSET_M`] toward them, with the retreaters'
/// centre. Most retreaters first, then the nearer zone to `(x, z)`.
pub fn mass_retreat_zone(obs: &PlayerObservation, x: f32, z: f32) -> Option<RetreatZone> {
    let mut groups: Vec<((f32, f32), Vec<&SeenEnemy>)> = Vec::new();
    let mut retreaters: Vec<&SeenEnemy> = obs
        .m68b
        .enemies
        .iter()
        .filter(|e| e.retreating && e.role.is_infantry())
        .collect();
    retreaters.sort_by_key(|e| e.squad_id);
    for e in retreaters {
        let Some(p) = obs.m68b.retreat_point_for(e.owner, e.x, e.z) else {
            continue;
        };
        match groups
            .iter_mut()
            .find(|g| dist_sq(g.0.0, g.0.1, p.0, p.1) <= 4.0)
        {
            Some(g) => g.1.push(e),
            None => groups.push((p, vec![e])),
        }
    }
    groups
        .into_iter()
        .filter(|g| g.1.len() >= 2)
        .map(|(p, es)| {
            let n = es.len() as f32;
            let c = (
                es.iter().map(|e| e.x).sum::<f32>() / n,
                es.iter().map(|e| e.z).sum::<f32>() / n,
            );
            let zone = match unit(c.0 - p.0, c.1 - p.1) {
                Some((ux, uz)) => (p.0 + ux * ARRIVAL_OFFSET_M, p.1 + uz * ARRIVAL_OFFSET_M),
                None => p,
            };
            (zone, c, es.len())
        })
        .max_by(|a, b| {
            a.2.cmp(&b.2)
                .then(dist_sq(x, z, b.0.0, b.0.1).total_cmp(&dist_sq(x, z, a.0.0, a.0.1)))
        })
}

/// Walking Stuka priorities: an ambulance, a Forward Assembly or OKW medical truck, a seen
/// forward retreat point, then clustered team weapons (two or more within [`CLUSTER_M`]);
/// the nearest to `from` of the first kind that `ok` accepts.
pub fn stuka_priority_target(
    obs: &PlayerObservation,
    from: (f32, f32),
    ok: impl Fn(f32, f32) -> bool,
) -> Option<(f32, f32)> {
    let near = |a: &(f32, f32), b: &(f32, f32)| {
        dist_sq(from.0, from.1, a.0, a.1)
            .total_cmp(&dist_sq(from.0, from.1, b.0, b.1))
            .then(a.0.total_cmp(&b.0))
            .then(a.1.total_cmp(&b.1))
    };
    let pick = |mut v: Vec<(f32, f32)>| {
        v.retain(|p| ok(p.0, p.1));
        v.sort_by(near);
        v.first().copied()
    };
    let mut ambulances: Vec<&SeenEnemy> = obs
        .m68b
        .enemies
        .iter()
        .filter(|e| e.tag == UnitTag::Ambulance)
        .collect();
    ambulances.sort_by_key(|e| e.squad_id);
    if let Some(p) = pick(ambulances.iter().map(|e| (e.x, e.z)).collect()) {
        return Some(p);
    }
    let medical = obs
        .m68b
        .structures
        .iter()
        .filter(|s| {
            matches!(
                s.tag,
                StructureTag::ForwardAssembly | StructureTag::OkwMedicalTruck
            )
        })
        .map(|s| (s.x, s.z))
        .collect();
    if let Some(p) = pick(medical) {
        return Some(p);
    }
    let points = obs
        .m68b
        .retreat_points
        .iter()
        .filter(|p| p.kind == RetreatPointKind::Forward)
        .map(|p| (p.x, p.z))
        .collect();
    if let Some(p) = pick(points) {
        return Some(p);
    }
    let weapons: Vec<&SeenEnemy> = obs
        .m68b
        .enemies
        .iter()
        .filter(|e| e.role.is_team_weapon() && !e.retreating)
        .collect();
    let clustered = weapons
        .iter()
        .filter(|e| {
            weapons
                .iter()
                .filter(|o| dist_sq(o.x, o.z, e.x, e.z) <= CLUSTER_M * CLUSTER_M)
                .count()
                >= 2
        })
        .map(|e| (e.x, e.z))
        .collect();
    pick(clustered)
}

/// Priest priorities: OKW trucks (any sWS headquarters), then enemy artillery (rocket and
/// self-propelled guns, mortars).
pub fn priest_priority_target(
    obs: &PlayerObservation,
    ok: impl Fn(f32, f32) -> bool,
) -> Option<(f32, f32)> {
    let mut trucks: Vec<(f32, f32)> = obs
        .m68b
        .structures
        .iter()
        .filter(|s| {
            matches!(
                s.tag,
                StructureTag::OkwTruck | StructureTag::OkwMedicalTruck
            )
        })
        .map(|s| (s.x, s.z))
        .filter(|p| ok(p.0, p.1))
        .collect();
    trucks.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    if let Some(p) = trucks.first() {
        return Some(*p);
    }
    obs.m68b
        .enemies
        .iter()
        .filter(|e| {
            (e.tag.is_artillery()
                || matches!(e.role, SquadRole::RocketArtillery | SquadRole::Mortar))
                && ok(e.x, e.z)
        })
        .min_by_key(|e| e.squad_id)
        .map(|e| (e.x, e.z))
}

/// Whether a barrage centred on `(x, z)` would land on own men.
fn friendly_near(obs: &PlayerObservation, x: f32, z: f32, r: f32) -> bool {
    obs.own_squads
        .iter()
        .any(|o| dist_sq(o.x, o.z, x, z) <= r * r)
}

pub(crate) fn artillery(
    st: &mut AiM68b,
    obs: &PlayerObservation,
    cmds: &mut Vec<SimCommand>,
    handled: &[u32],
    reserved: &mut Vec<u32>,
) {
    let tick = obs.tick;
    st.fired.retain(|f| tick.saturating_sub(f.1) < ticks(60.0));
    st.scoot
        .retain(|s| obs.own_squads.iter().any(|o| o.id == s.0 && !o.retreating));
    let mut guns: Vec<&ObservedSquad> =
        obs.own_squads
            .iter()
            .filter(|s| {
                !s.retreating
                    && obs.m68b.kit(s.id).is_some_and(|k| {
                        k.tag.is_artillery() || s.role == SquadRole::RocketArtillery
                    })
            })
            .collect();
    guns.sort_by_key(|s| s.id);
    for sq in guns {
        if handled.contains(&sq.id) || reserved.contains(&sq.id) || retreats(cmds, sq.id) {
            continue;
        }
        let Some(kit) = obs.m68b.kit(sq.id).copied() else {
            continue;
        };
        // Shoot and scoot.
        if let Some(i) = st.scoot.iter().position(|s| s.0 == sq.id) {
            let (_, spot, returning) = st.scoot[i];
            if kit.barrage_cd <= 0.0 && dist_sq(sq.x, sq.z, spot.0, spot.1) <= 6.0 * 6.0 {
                st.scoot.remove(i);
            } else if kit.barrage_cd <= SCOOT_RETURN_AT_SECS {
                if !returning {
                    cmds.push(SimCommand::Move {
                        squad_id: sq.id,
                        x: spot.0,
                        z: spot.1,
                        facing: None,
                    });
                    st.scoot[i].2 = true;
                }
                reserved.push(sq.id);
                // A ready gun on its way back may still fire below.
                if kit.barrage_cd > 0.0 {
                    continue;
                }
            } else {
                reserved.push(sq.id);
                continue;
            }
        } else if kit.barrage_cd > SCOOT_AWAY_ABOVE_SECS && st.fired.iter().any(|f| f.0 == sq.id) {
            let (hx, hz) = obs.hq;
            if let Some((ux, uz)) = unit(hx - sq.x, hz - sq.z) {
                let back = SCOOT_BACK_M.min(dist(sq.x, sq.z, hx, hz));
                let (x, z) = on_map(obs, sq.x + ux * back, sq.z + uz * back);
                cmds.push(SimCommand::ReverseMove {
                    squad_id: sq.id,
                    x,
                    z,
                });
                st.scoot.push((sq.id, (sq.x, sq.z), false));
                reserved.push(sq.id);
                continue;
            }
        }
        if kit.barrage_cd > 0.0
            || st
                .fired
                .iter()
                .any(|f| f.0 == sq.id && tick.saturating_sub(f.1) < ticks(6.0))
        {
            continue;
        }
        let reach = reach_of(kit.tag);
        let min = crate::combat::minimum_range::ai_barrage_min_range(sq.role).max(15.0);
        let in_reach = |x: f32, z: f32| {
            let d2 = dist_sq(sq.x, sq.z, x, z);
            d2 <= reach * reach && d2 >= min * min && !friendly_near(obs, x, z, 12.0)
        };
        let priority = match kit.tag {
            UnitTag::WalkingStuka => stuka_priority_target(obs, (sq.x, sq.z), in_reach),
            UnitTag::Priest => priest_priority_target(obs, in_reach),
            _ => None,
        };
        let cmd = if let Some((x, z)) = priority {
            // The Priest's barrage creeps over a truck or a gun line; the Stuka saturates.
            if kit.tag == UnitTag::Priest && sq.role == SquadRole::RocketArtillery {
                let (ux, uz) = unit(x - sq.x, z - sq.z).unwrap_or((0.0, 1.0));
                Some(SimCommand::CreepingBarrage {
                    squad_id: sq.id,
                    start_x: x - ux * 6.0,
                    start_z: z - uz * 6.0,
                    end_x: x + ux * 20.0,
                    end_z: z + uz * 20.0,
                })
            } else {
                Some(SimCommand::Barrage {
                    squad_id: sq.id,
                    x,
                    z,
                })
            }
        } else if let Some((zone, centre, _)) = mass_retreat_zone(obs, sq.x, sq.z) {
            let katyusha_line = kit.tag == UnitTag::Katyusha
                && kit.vet_level >= 1
                && sq.role == SquadRole::RocketArtillery;
            if katyusha_line
                && in_reach(centre.0, centre.1)
                && !friendly_near(obs, zone.0, zone.1, 12.0)
            {
                // Vet 1 line barrage: from the retreaters into their base or medics.
                Some(SimCommand::CreepingBarrage {
                    squad_id: sq.id,
                    start_x: centre.0,
                    start_z: centre.1,
                    end_x: zone.0,
                    end_z: zone.1,
                })
            } else if in_reach(zone.0, zone.1) {
                Some(SimCommand::Barrage {
                    squad_id: sq.id,
                    x: zone.0,
                    z: zone.1,
                })
            } else {
                None
            }
        } else {
            None
        };
        if let Some(cmd) = cmd {
            cmds.push(cmd);
            st.fired.retain(|f| f.0 != sq.id);
            st.fired.push((sq.id, tick));
            reserved.push(sq.id);
        }
    }
}

// =========================================================================================
// BUG-274: close air support
// =========================================================================================

/// The strafe target: a seen enemy rocket or self-propelled gun, else a tank under
/// [`CAS_WOUNDED_HP`]; lowest health, then lowest id.
pub fn cas_target(obs: &PlayerObservation) -> Option<&SeenEnemy> {
    let arty = |e: &&SeenEnemy| e.tag.is_artillery() || e.role == SquadRole::RocketArtillery;
    obs.m68b
        .enemies
        .iter()
        .filter(arty)
        .min_by(|a, b| {
            a.hp_ratio
                .total_cmp(&b.hp_ratio)
                .then(a.squad_id.cmp(&b.squad_id))
        })
        .or_else(|| {
            obs.m68b
                .enemies
                .iter()
                .filter(|e| e.role.is_vehicle() && e.hp_ratio < CAS_WOUNDED_HP && !e.retreating)
                .min_by(|a, b| {
                    a.hp_ratio
                        .total_cmp(&b.hp_ratio)
                        .then(a.squad_id.cmp(&b.squad_id))
                })
        })
}

/// How far beside its target the recon plane is sent (Milestone 86, `cas-offset`).
pub const RECON_BESIDE_M: f32 = 22.0;

/// Milestone 86: the recon beside `target` instead of over it, and the heading of the strafe.
///
/// A recon plane straight over a Katyusha tells its owner what comes next, and he drives out
/// of the lane from the nearest enemy base over the plane. Beside him, on the far side of that
/// lane, it still sees him. The strafe runs along the hull (a tank driving or standing across
/// the lane is hit by one burst, along it by all of them), coming in from the map edge that is
/// nearer.
pub fn cas_lines(obs: &PlayerObservation, target: &SeenEnemy) -> ((f32, f32), f32) {
    let from_base = unit(target.x - obs.hq.0, target.z - obs.hq.1).unwrap_or((0.0, 1.0));
    let side = if target.x * from_base.1 - target.z * from_base.0 > 0.0 {
        -1.0
    } else {
        1.0
    };
    let recon = on_map(
        obs,
        target.x + from_base.1 * side * RECON_BESIDE_M,
        target.z - from_base.0 * side * RECON_BESIDE_M,
    );
    let (hw, hh) = obs.map_half_extent;
    let room = |heading: f32| {
        // How far back along the heading the map ends.
        let (dx, dz) = (-heading.psin(), -heading.pcos());
        let x = if dx.abs() > 0.01 {
            (hw * dx.signum() - target.x) / dx
        } else {
            f32::MAX
        };
        let z = if dz.abs() > 0.01 {
            (hh * dz.signum() - target.z) / dz
        } else {
            f32::MAX
        };
        x.min(z)
    };
    let along = target.heading;
    let back = crate::wrap_angle(along + std::f32::consts::PI);
    let heading = if room(back) < room(along) {
        back
    } else {
        along
    };
    (recon, heading)
}

pub(crate) fn cas_combo(st: &mut AiM68b, obs: &PlayerObservation, cmds: &mut Vec<SimCommand>) {
    if st
        .last_cas
        .is_some_and(|t| obs.tick.saturating_sub(t) < ticks(CAS_GAP_SECS))
    {
        return;
    }
    let recon = obs.m68b.cas.iter().find(|c| c.recon && c.ready);
    let strafe = obs
        .m68b
        .cas
        .iter()
        .find(|c| c.strafe && c.ready && !c.recon);
    let (Some(recon), Some(strafe)) = (recon, strafe) else {
        return;
    };
    // Each is ready by itself; the bank has to pay for both.
    if recon.munitions + strafe.munitions > obs.resources.munitions {
        return;
    }
    let Some(target) = cas_target(obs) else {
        return;
    };
    if friendly_near(obs, target.x, target.z, 15.0) {
        return;
    }
    if st.cas_beside {
        let ((x, z), heading_rad) = cas_lines(obs, target);
        cmds.push(SimCommand::UseRetailCommanderAbility {
            slot: recon.slot,
            x,
            z,
        });
        cmds.push(SimCommand::CallOffMapDirectional {
            slot: strafe.slot,
            x: target.x,
            z: target.z,
            heading_rad,
        });
        st.last_cas = Some(obs.tick);
        return;
    }
    cmds.push(SimCommand::UseRetailCommanderAbility {
        slot: recon.slot,
        x: target.x,
        z: target.z,
    });
    cmds.push(SimCommand::UseRetailCommanderAbility {
        slot: strafe.slot,
        x: target.x,
        z: target.z,
    });
    st.last_cas = Some(obs.tick);
}

/// Whether own squad `sq` dreads strafes: artillery and wounded tanks.
fn strafe_shy(obs: &PlayerObservation, sq: &ObservedSquad) -> bool {
    let arty = obs.m68b.kit(sq.id).is_some_and(|k| k.tag.is_artillery())
        || sq.role == SquadRole::RocketArtillery;
    arty || (sq.role.is_vehicle() && sq.hp_ratio < CAS_WOUNDED_HP + 0.1)
}

/// The lanes threatening the team now: seen strafe corridors, and a seen recon plane's
/// sweep taken as a lane flown from the nearest enemy HQ over it.
pub fn threat_lanes(obs: &PlayerObservation) -> Vec<StrafeLane> {
    let mut lanes = obs.m68b.strafe_lanes.clone();
    for r in &obs.m68b.recon {
        let hq = obs
            .m68b
            .retreat_points
            .iter()
            .filter(|p| p.kind == RetreatPointKind::Hq)
            .min_by(|a, b| dist_sq(r.x, r.z, a.x, a.z).total_cmp(&dist_sq(r.x, r.z, b.x, b.z)));
        let Some(hq) = hq else {
            continue;
        };
        let Some((ux, uz)) = unit(r.x - hq.x, r.z - hq.z) else {
            continue;
        };
        let reach = r.radius + 20.0;
        lanes.push(StrafeLane {
            a: (r.x - ux * reach, r.z - uz * reach),
            b: (r.x + ux * reach, r.z + uz * reach),
            half_width: RECON_LANE_HALF_WIDTH_M.max(r.radius * 0.5),
            secs_left: 6.0,
        });
    }
    lanes
}

/// The exit straight out of `lane`'s side for a squad at `(x, z)`: perpendicular to the
/// lane, to the side it already stands on, [`STRAFE_CLEAR_M`] past the edge.
pub fn strafe_exit(obs: &PlayerObservation, lane: &StrafeLane, x: f32, z: f32) -> (f32, f32) {
    let (off, side, dir) = lane.offset(x, z);
    let n = (dir.1 * side, -dir.0 * side);
    let step = (lane.half_width + STRAFE_CLEAR_M - off).max(4.0);
    on_map(obs, x + n.0 * step, z + n.1 * step)
}

/// BUG-321 (M71): [`strafe_exit`], or the one on the other side, whichever lies clear of
/// every strike; `None` leaves the squad to the strike rule. A Walking Stuka on the Steppes
/// drove out of a strafe into a barrage and out of that into the strafe until both ended.
fn clear_strafe_exit(
    obs: &PlayerObservation,
    lane: &StrafeLane,
    x: f32,
    z: f32,
) -> Option<(f32, f32)> {
    let (off, side, dir) = lane.offset(x, z);
    let across = lane.half_width + STRAFE_CLEAR_M + off;
    let far = on_map(obs, x - dir.1 * side * across, z + dir.0 * side * across);
    let clear = |p: (f32, f32)| {
        !obs.m66
            .artillery
            .iter()
            .any(|zn| zn.covers(p.0, p.1, crate::ai_danger_avoidance::ARTILLERY_MARGIN_M))
    };
    [strafe_exit(obs, lane, x, z), far]
        .into_iter()
        .find(|&p| clear(p))
}

impl AiM68b {
    /// Whether squad `id` is on its way out of a strafing run's lane.
    pub(crate) fn escaping(&self, id: u32) -> bool {
        self.escapes.iter().any(|e| e.0 == id)
    }
}

/// After every other rule (and the Milestone 66 strike evasion): own artillery and hurt
/// tanks leave a threatening lane sideways.
pub(crate) fn strafe_escape(st: &mut AiM68b, obs: &PlayerObservation, cmds: &mut Vec<SimCommand>) {
    let tick = obs.tick;
    st.escapes.retain(|e| {
        tick <= e.2
            && obs.own_squads.iter().any(|s| {
                s.id == e.0 && !s.retreating && dist_sq(s.x, s.z, e.1.0, e.1.1) > 2.0 * 2.0
            })
            && !obs
                .m66
                .artillery
                .iter()
                .any(|zn| zn.covers(e.1.0, e.1.1, crate::ai_danger_avoidance::ARTILLERY_MARGIN_M))
    });
    st.dodged
        .retain(|d| tick.saturating_sub(d.1) <= ticks(STRAFE_DODGED_SECS));
    let lanes = threat_lanes(obs);
    let mut squads: Vec<&ObservedSquad> = obs.own_squads.iter().collect();
    squads.sort_by_key(|s| s.id);
    for sq in squads {
        if sq.retreating || sq.garrisoned || retreats(cmds, sq.id) || !strafe_shy(obs, sq) {
            continue;
        }
        if let Some(&(_, (x, z), _)) = st.escapes.iter().find(|e| e.0 == sq.id) {
            clear_orders(cmds, sq.id);
            cmds.push(SimCommand::Move {
                squad_id: sq.id,
                x,
                z,
                facing: None,
            });
            continue;
        }
        let Some(lane) = lanes.iter().find(|l| l.covers(sq.x, sq.z, STRAFE_MARGIN_M)) else {
            // BUG-327: a wounded Katyusha's way home led back across the lane it had just
            // left, so it drove in and out of it until the plane was gone.
            if st.dodged.iter().any(|d| d.0 == sq.id) {
                let across = |x: f32, z: f32| {
                    let steps = (dist(sq.x, sq.z, x, z) / 2.0).ceil().max(1.0);
                    (1..=steps as u32).map(|i| i as f32 / steps).any(|t| {
                        let (px, pz) = (sq.x + (x - sq.x) * t, sq.z + (z - sq.z) * t);
                        lanes.iter().any(|l| l.covers(px, pz, STRAFE_MARGIN_M))
                    })
                };
                crate::ai_danger_avoidance::drop_orders_into(obs, cmds, sq.id, across);
            }
            continue;
        };
        let Some((x, z)) = clear_strafe_exit(obs, lane, sq.x, sq.z) else {
            continue;
        };
        clear_orders(cmds, sq.id);
        cmds.push(SimCommand::Move {
            squad_id: sq.id,
            x,
            z,
            facing: None,
        });
        st.escapes
            .push((sq.id, (x, z), tick + ticks(lane.secs_left.clamp(3.0, 12.0))));
        st.dodged.retain(|d| d.0 != sq.id);
        st.dodged.push((sq.id, tick));
    }
}

/// The Milestone 68b micro of this think (ranks 16-20), before the barrages and the idle
/// squads' orders: wipes, crush runs, artillery and the CAS combo.
pub(crate) fn micro(
    st: &mut AiM68b,
    obs: &PlayerObservation,
    level: u8,
    cmds: &mut Vec<SimCommand>,
    handled: &mut Vec<u32>,
    reserved: &mut Vec<u32>,
) {
    if level < M68B_MIN_LEVEL {
        return;
    }
    finish_wipes(st, obs, level, cmds, handled, reserved);
    tank_crush(st, obs, cmds, handled, reserved);
    artillery(st, obs, cmds, handled, reserved);
    cas_combo(st, obs, cmds);
}

/// The Milestone 68b orders that must win over every other rule (ranks 16-20).
pub(crate) fn late_orders(
    st: &mut AiM68b,
    obs: &PlayerObservation,
    level: u8,
    cmds: &mut Vec<SimCommand>,
) {
    if level < M68B_MIN_LEVEL {
        return;
    }
    strafe_escape(st, obs, cmds);
}
