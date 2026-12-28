//! Call-ins that walk or drive on from outside the map.
//!
//! - Walk-on call-ins enter from outside the playable rect and take no orders until in.
//! * **Soldier movement.** `moving_ext` on every soldier: `speed_max` 3, `acceleration` and
//!   `deceleration` -1 (engine default), `rotation_rate` 150 deg/s on the move.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use poz2_map::portable_math::PortableMath;
use crate::{dist_sq, SIM_DT, SimWorld, Squad, SquadId};

/// Walk-on call-ins appear `speed * WALK_ON_LEAD_SECS` (3 s, Milestone 39; 4.5 s and up
/// to 16 m before) metres outside the playable edge, within these.
pub const WALK_ON_MIN_OUTSIDE_M: f32 = 6.0;
pub const WALK_ON_MAX_OUTSIDE_M: f32 = 10.0;

/// One walk-on squad still outside the playable rect.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub(crate) struct WalkOn {
    pub(crate) entry: (f32, f32),
    pub(crate) waypoints: Vec<(f32, f32)>,
    /// Ticks the squad has waited at its entry for the last of its men.
    #[serde(default)]
    waited: u32,
    /// It came to its entry this tick; its own way begins with the next.
    #[serde(default)]
    done: bool,
}

/// How far (m) a unit comes in a tick on its way in from off the map.
fn walk_on_step(sq: &Squad) -> f32 {
    sq.speed.max(2.0) * SIM_DT
}

/// Longest a squad waits where it comes onto the map for its men to be in too (ticks).
const WALK_ON_WAIT_TICKS: u32 = 3 * crate::SIM_TICK_HZ;

impl SimWorld {
    // ---------------------------------------------------------------- queries

    /// A walk-on call-in still outside the playable rect. It takes no orders until in.
    pub fn is_entering_battlefield(&self, squad: &Squad) -> bool {
        // PT-05: a squad in a house has arrived. It stands at the middle of the house, which
        // may lie past the border, and would refuse the order that lets it out.
        squad.garrisoned_in.is_none()
            && (self.m21.walk_ons.contains_key(&squad.id)
                || squad.x.abs() > self.playable_width * 0.5
                || squad.z.abs() > self.playable_height * 0.5)
    }

    /// Put a just-routed walk-on squad outside the playable edge nearest its entry point,
    /// [`crate::movement::battlefield_arrivals::walk_on_outside_m`] metres out (`(speed * 3).clamp(6, 10)`: it crosses
    /// in within about 3 s), and hold its route until it is in.
    ///
    /// Milestone 85 (BUG-601): it comes in on ground that leads to where it is going from the
    /// start, in whole steps. It found that out at its entry, stood there for a tick, and made
    /// what was left of the way and its first step into the map in one: 12 m/s.
    pub(crate) fn begin_walk_on(&mut self, sid: SquadId) {
        let (hw, hh) = (self.playable_width * 0.5, self.playable_height * 0.5);
        // Milestone 40: a retail `map_entry_point` inside the border (City 17, eastern
        // Langres) is where retail units appear: walk on from just behind it instead of
        // from beyond the border.
        let authored = self
            .squads
            .get(&sid)
            .is_some_and(|sq| self.is_authored_entry_point(sq.x, sq.z));
        let Some(sq) = self.squads.get(&sid) else {
            return;
        };
        let goal = sq.waypoints.last().copied().or(sq.target_pos);
        let (ex, ez) = self.open_entry(sq, (sq.x, sq.z), goal);
        let Some(sq) = self.squads.get_mut(&sid) else {
            return;
        };
        let out = crate::movement::battlefield_arrivals::walk_on_outside_m(sq.speed);
        // Nearest edge of the playable rect and its outward normal.
        let edges = [
            (hw - ex, (1.0, 0.0)),
            (ex + hw, (-1.0, 0.0)),
            (hh - ez, (0.0, 1.0)),
            (ez + hh, (0.0, -1.0)),
        ];
        let (gap, (nx, nz)) = edges
            .into_iter()
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .unwrap_or((0.0, (1.0, 0.0)));
        let push = if authored { out } else { gap.max(0.0) + out };
        let step = walk_on_step(sq);
        let push = (push / step).round() * step;
        sq.x = ex + nx * push;
        sq.z = ez + nz * push;
        sq.facing_yaw = (-nx).patan2(-nz);
        sq.turret_yaw = sq.facing_yaw;
        let mut waypoints = std::mem::take(&mut sq.waypoints);
        if waypoints.is_empty()
            && let Some(t) = sq.target_pos
        {
            waypoints.push(t);
        }
        // The order stays visible (entry, then the destination); `step_walk_ons` drives it.
        sq.waypoints = std::iter::once((ex, ez))
            .chain(waypoints.iter().copied())
            .collect();
        sq.target_pos = Some((ex, ez));
        sq.cur_speed = 0.0;
        self.m21.walk_ons.insert(
            sid,
            WalkOn {
                entry: (ex, ez),
                waypoints,
                waited: 0,
                done: false,
            },
        );
    }

    /// `entry`, or the spot nearest to it from where `sq` gets to its `goal` (or its base).
    ///
    /// Milestone 29: an entry on a blocked map-edge strip would leave the squad unable to take
    /// a single legal step (and, as a walk-on, deaf to orders). A free entry cell can still be
    /// a walled-off pocket (the soak caught Guards Rifles entering Red Ball's east edge into
    /// one and running in place for the rest of the match), so the entry must be connected to
    /// the goal, not merely unblocked. The flood keeps an entry that already is.
    fn open_entry(&self, sq: &Squad, entry: (f32, f32), goal: Option<(f32, f32)>) -> (f32, f32) {
        let base = || {
            let owner = self.players.get(sq.owner as usize);
            owner.map_or((0.0, 0.0), |p| (p.hq_x, p.hq_z))
        };
        let goal = goal.unwrap_or_else(base);
        self.nav
            .nearest_reachable_world(entry, goal, sq.nav_agent(), 24)
            .filter(|s| dist_sq(s.0, s.1, entry.0, entry.1) > 0.25)
            .unwrap_or(entry)
    }

    pub(crate) fn step_walk_ons(&mut self) {
        let ids: Vec<SquadId> = self.m21.walk_ons.keys().copied().collect();
        for id in ids {
            let Some(w) = self.m21.walk_ons.get(&id).cloned() else {
                continue;
            };
            let Some(sq) = self.squads.get(&id).filter(|_| !w.done) else {
                self.m21.walk_ons.remove(&id);
                continue;
            };
            let from = (sq.x, sq.z);
            let step = walk_on_step(sq);
            let gap = |to: (f32, f32)| dist_sq(from.0, from.1, to.0, to.1).sqrt();
            let there = |entry: (f32, f32)| gap(entry) <= step + 0.01;
            let last = w.waypoints.last().copied();
            let mut entry = w.entry;
            if there(entry) {
                entry = self.open_entry(sq, entry, last);
            }
            let Some(sq) = self.squads.get_mut(&id) else {
                continue;
            };
            if let Some(walk) = self.m21.walk_ons.get_mut(&id) {
                walk.entry = entry;
            }
            if there(entry) {
                let agent = sq.nav_agent();
                (sq.x, sq.z) = entry;
                // BUG-499: its men come in beside it, through whatever stands along the edge.
                // It sets off when the last of them is on ground he can walk on from.
                let men = sq.slot_offsets.iter().take(sq.models as usize);
                let nav = &self.nav;
                let all_in = !agent.is_infantry()
                    || w.waited >= WALK_ON_WAIT_TICKS
                    || men.map(|o| (entry.0 + o.0, entry.1 + o.1)).all(|p| {
                        !nav.is_blocked_world_for(p.0, p.1, agent)
                            && nav.leg_clear_for(entry, p, agent)
                    });
                if !all_in {
                    sq.cur_speed = 0.0;
                    if let Some(walk) = self.m21.walk_ons.get_mut(&id) {
                        walk.waited += 1;
                    }
                    continue;
                }
                let path = last.map_or_else(Vec::new, |goal| {
                    self.nav.find_path_for(sq.x, sq.z, goal.0, goal.1, agent)
                });
                sq.waypoints = if path.is_empty() { w.waypoints } else { path };
                sq.target_pos = sq.waypoints.first().copied();
                if gap(entry) < 0.05 {
                    self.m21.walk_ons.remove(&id);
                } else if let Some(walk) = self.m21.walk_ons.get_mut(&id) {
                    walk.done = true;
                }
            } else {
                let d = gap(entry);
                let (dx, dz) = (entry.0 - from.0, entry.1 - from.1);
                sq.x += dx / d * step;
                sq.z += dz / d * step;
                crate::vehicles::vehicle_facing::face_or_turn(sq, dx.patan2(dz));
                sq.turret_yaw = sq.facing_yaw;
                sq.cur_speed = sq.speed;
                sq.waypoints = std::iter::once(entry)
                    .chain(w.waypoints.iter().copied())
                    .collect();
                sq.target_pos = Some(entry);
            }
        }
    }
}

// ---------------------------------------------------------------------------------------
// 4. Off-map walk-ons
// ---------------------------------------------------------------------------------------

/// A walk-on starts this many seconds of its own speed outside the playable edge (clamped
/// to [`crate::movement::battlefield_arrivals::WALK_ON_MIN_OUTSIDE_M`]..[`crate::movement::battlefield_arrivals::WALK_ON_MAX_OUTSIDE_M`]).
/// Milestone 39: 3 s (was 4.5 s, and up to 16 m out): JD found call-ins slow to arrive.
pub const WALK_ON_LEAD_SECS: f32 = 3.0;

/// Metres outside the playable edge a walk-on of `speed` m/s starts.
pub fn walk_on_outside_m(speed: f32) -> f32 {
    (speed * WALK_ON_LEAD_SECS).clamp(
        crate::movement::battlefield_arrivals::WALK_ON_MIN_OUTSIDE_M,
        crate::movement::battlefield_arrivals::WALK_ON_MAX_OUTSIDE_M,
    )
}
