//! A gun with its trails down packs up before it moves, and vehicles drive round it.
//!
//! * **AT guns (BUG-447).** Every AT gun squad (PaK 40, PaK 43, ZiS-3, 45 mm, M1 57 mm,
//!   6-pounder, 17-pounder, Raketenwerfer) authors
//!   `squad_combat_behaviour_ext/suppression/can_be_suppressed` false. A gun with its trails
//!   even partly down, or a machine gun or mortar whose deployment is under way or done,
//!   lifts them all the way before it moves
//!   ([`begin_team_weapon_pack_up`], [`team_weapon_holds_for_pack_up`]).
//! * **Vehicles and team weapons (BUG-451).** A vehicle's route bends round every stationary
//!   friendly team weapon (and, for a vehicle that cannot crush them, every enemy one) with
//!   the same turning detours it takes round buildings; a deployed gun is never shoved aside
//!   by a vehicle's separation.

use crate::{OrderKind, SIM_DT, SimWorld, Squad, SquadId};

/// BUG-451: footprint radius (m) of a stationary team weapon a vehicle routes round.
pub const TEAM_WEAPON_VEHICLE_DISC_M: f32 = 1.6;

/// BUG-451: a team weapon standing still (set up, or idle with nowhere to go).
pub fn team_weapon_is_stationary(sq: &Squad) -> bool {
    sq.role.is_team_weapon()
        && sq.models > 0
        && sq.target_pos.is_none()
        && sq.waypoints.is_empty()
        && sq.garrisoned_in.is_none()
        && sq.boarded_in.is_none()
        && (sq.setup_progress > 0.0 || sq.cur_speed < 0.1)
}

/// BUG-447: start a team weapon's pack-up before it moves. A gun with its trails (or
/// tripod) even partly down lifts them for the retail teardown time scaled by how far down
/// they are; one already packing up keeps its timer. Always leaves `setup_progress` at 0.
pub fn begin_team_weapon_pack_up(sq: &mut Squad) {
    if !sq.role.is_team_weapon() {
        return;
    }
    if sq.packup_timer_secs <= 0.0 && sq.setup_progress > 0.0 {
        let teardown = crate::combat::team_weapon_crews::team_weapon_teardown_secs(sq);
        if teardown > 0.0 {
            // A tripod half down comes up from half way: an interrupted deployment is no
            // free turn.
            sq.packup_timer_secs = (teardown * sq.setup_progress.min(1.0)).max(SIM_DT);
        }
    }
    sq.setup_progress = 0.0;
}

/// A team weapon this close (m) to where it is sent is there already.
const STANDS_THERE_M: f32 = 0.05;

/// BUG-447: a team weapon with somewhere to go but its trails or tripod still (partly) down
/// starts lifting them now and holds this tick, whatever order sent it. `true` while it must
/// not translate.
pub fn team_weapon_holds_for_pack_up(sq: &mut Squad) -> bool {
    if !sq.role.is_team_weapon() {
        return false;
    }
    // A way that ends where it stands is none: an attack-move held up beside its flag was
    // sent there anew each time, and the gun would go up and down for ever.
    let wants_to_move = sq
        .waypoints
        .last()
        .copied()
        .or(sq.target_pos)
        .is_some_and(|g| crate::dist_sq(g.0, g.1, sq.x, sq.z) > STANDS_THERE_M * STANDS_THERE_M);
    if wants_to_move && sq.setup_progress > 0.0 && sq.packup_timer_secs <= 0.0 {
        begin_team_weapon_pack_up(sq);
    }
    sq.packup_timer_secs > 0.0
}

/// How long (ticks) the squad a set-up gun was told to shoot has to be out of its range before
/// the crew packs up and goes after it.
pub const CHASE_AFTER_TICKS: u64 = 4 * crate::SIM_TICK_HZ as u64;
/// A crew takes its gun up again for a target that has left its arc no sooner than this (ticks)
/// after the last time: up, round and down again takes most of that.
pub const TURN_AGAIN_TICKS: u64 = 12 * crate::SIM_TICK_HZ as u64;
/// Told to shoot another squad than the one it last turned for, it turns at once if the order
/// before had stood for [`ORDER_STANDS_TICKS`]. Otherwise it waits this long (ticks), long
/// enough to have been down, ...
pub const TURN_TO_NEXT_TICKS: u64 = 6 * crate::SIM_TICK_HZ as u64;
/// ... and until that order has stood this long (ticks): of two orders given by turns, it
/// carries out the one it is laid for.
pub const ORDER_STANDS_TICKS: u64 = 2 * crate::SIM_TICK_HZ as u64;
/// A crew on its way round to one squad turns to another it is told to shoot instead this
/// often before it has to have its gun down.
pub const CHANGES_OF_MIND: u8 = 2;
/// How long (ticks) a gun that went down on an attack-move stays there after its last enemy.
pub const GUN_HOLD_TICKS: u64 = 6 * crate::SIM_TICK_HZ as u64;

/// A team weapon standing with its weapon down, or going down.
pub fn gun_is_down(sq: &Squad) -> bool {
    team_weapon_is_stationary(sq) && sq.setup_progress > 0.0 && sq.packup_timer_secs <= 0.0
}

/// A crew that was sent round to one squad after another carries its gun all the way round
/// to the last one it took on, whomever it is told to shoot meanwhile.
pub(crate) fn gun_finishes_its_turn(sq: &Squad) -> bool {
    sq.role.is_team_weapon()
        && sq.setup_progress <= 0.0
        && sq.gun_crew.changes >= CHANGES_OF_MIND
}

/// Whether the crew of `sq` was plainly told to shoot `target` and has not turned to it yet.
fn new_order(sq: &Squad, target: SquadId) -> bool {
    let crew = &sq.gun_crew;
    crew.told_plainly
        && crew.turned_for != Some(target)
        && crew.told.is_some_and(|(id, _)| id == target)
}

impl SimWorld {
    /// The order gun `id` already carries out from where it is down, given once more: nothing
    /// changes. The AI repeats its orders every second and players click twice, and each time
    /// the crew began to pack up.
    pub(crate) fn gun_has_that_order(&self, id: SquadId, order: OrderKind) -> bool {
        self.squads
            .get(&id)
            .is_some_and(|s| s.order == order && !s.retreating && gun_is_down(s))
    }

    /// A gun that is down and is sent less than [`crate::movement::infantry_gait::CREW_HOLDS_M`]
    /// away is there already, as for a move order. A way to a place it cannot reach ended a
    /// hand's breadth from it, and it was taken up and put down again for that.
    pub(crate) fn guns_skip_tiny_moves(&mut self) {
        const NEAR: f32 = crate::movement::infantry_gait::CREW_HOLDS_M;
        for sq in self.squads.values_mut() {
            let fights = matches!(
                sq.order,
                OrderKind::None
                    | OrderKind::AttackMove { .. }
                    | OrderKind::AttackSquad(_)
                    | OrderKind::AttackBuilding(_)
                    | OrderKind::AttackGround { .. }
            );
            if !fights
                || !sq.role.is_team_weapon()
                || sq.retreating
                || sq.setup_progress <= 0.0
                || self.pending_garrison.contains_key(&sq.id)
            {
                continue;
            }
            let goal = sq.waypoints.last().copied().or(sq.target_pos);
            if goal.is_some_and(|g| crate::dist_sq(g.0, g.1, sq.x, sq.z) <= NEAR * NEAR) {
                sq.waypoints.clear();
                sq.target_pos = None;
            }
        }
    }

    /// The gun of `id`, in range of what it was told to shoot at bearing `yaw`, is not down
    /// yet: it goes down looking there, wherever it was turning to. Sent to and fro between
    /// two of them it would turn for ever: after [`CHANGES_OF_MIND`] it finishes its turn.
    pub(crate) fn lay_gun_on_target(&mut self, id: SquadId, target: SquadId, yaw: f32) {
        let tick = self.tick;
        let Some(sq) = self.squads.get_mut(&id) else {
            return;
        };
        // One that is down takes itself up for a new target at once, loaded or not.
        if gun_is_down(sq)
            && sq.setup_progress >= 1.0
            && sq.target_pos.is_none()
            && !crate::combat::at_gun_handling::lobs_its_shells(sq)
            && new_order(sq, target)
            && crate::wrap_angle(yaw - sq.facing_yaw).abs() > crate::crewed_weapon_half_arc(sq)
        {
            sq.desired_facing = Some(yaw);
            sq.gun_crew.turned_tick = Some(tick);
            sq.gun_crew.turned_for = Some(target);
            return;
        }
        if sq.setup_progress >= 1.0 {
            sq.gun_crew.changes = 0;
        }
        let turns = sq.role.is_team_weapon()
            && sq.setup_progress <= 0.0
            && !crate::combat::at_gun_handling::lobs_its_shells(sq);
        if turns
            && (sq.desired_facing.is_some()
                || crate::wrap_angle(yaw - sq.facing_yaw).abs() > crate::crewed_weapon_half_arc(sq))
        {
            let gun_finishes = gun_finishes_its_turn(sq);
            let crew = &mut sq.gun_crew;
            if crew.turned_for.is_some_and(|t| t != target) {
                if gun_finishes {
                    return;
                }
                crew.changes += 1;
            }
            crew.turned_for = Some(target);
            sq.desired_facing = Some(yaw);
        }
    }

    /// Whether the crew of `sq` may take its gun up again to turn it to `target`, `told` to
    /// shoot it or because it is there to be shot.
    pub(crate) fn gun_may_turn_to(&self, sq: &Squad, target: SquadId, told: bool) -> bool {
        let crew = &sq.gun_crew;
        let since = |t: u64| self.tick.saturating_sub(t);
        let stands = |(id, t): (SquadId, u64)| id == target && since(t) >= ORDER_STANDS_TICKS;
        let next = told && crew.turned_for != Some(target) && crew.told.is_none_or(stands);
        let wait = if told && new_order(sq, target) {
            0
        } else if next {
            TURN_TO_NEXT_TICKS
        } else {
            TURN_AGAIN_TICKS
        };
        sq.target_pos.is_none() && crew.turned_tick.is_none_or(|t| since(t) >= wait)
    }

    /// Whether gun `id`, down, waits before it goes after a target that is out of its range.
    pub(crate) fn gun_waits_for_target(&mut self, id: SquadId) -> bool {
        let tick = self.tick;
        self.squads.get_mut(&id).is_some_and(|sq| {
            gun_is_down(sq)
                && tick.saturating_sub(*sq.gun_crew.out_of_range_tick.get_or_insert(tick))
                    < CHASE_AFTER_TICKS
        })
    }

    /// BUG-451: discs `(x, z, r)` of the stationary team weapons a vehicle of `team` routes
    /// round: friendly ones always, enemy ones unless it is a crusher that runs them over.
    pub(crate) fn m79_team_weapon_discs(
        &self,
        team: crate::TeamId,
        crusher: bool,
    ) -> Vec<(f32, f32, f32)> {
        self.squads
            .values()
            .filter(|s| team_weapon_is_stationary(s) && (s.team == team || !crusher))
            .map(|s| (s.x, s.z, TEAM_WEAPON_VEHICLE_DISC_M))
            .collect()
    }

    /// BUG-451: bend every moving vehicle's route round the stationary team weapons in its
    /// way, with the same turning detours it takes round a building.
    pub(crate) fn m79_route_vehicles_around_team_weapons(&mut self) {
        let (pw, ph) = (self.playable_width, self.playable_height);
        let movers: Vec<(SquadId, crate::TeamId, bool)> = self
            .squads
            .values()
            .filter(|s| {
                s.role.is_vehicle()
                    && s.models > 0
                    && s.target_pos.is_some()
                    && s.garrisoned_in.is_none()
                    && s.boarded_in.is_none()
            })
            .map(|s| (s.id, s.team, s.can_crush_infantry()))
            .collect();
        if movers.is_empty() {
            return;
        }
        let solid = self.m85_solid();
        for (id, team, crusher) in movers {
            let discs = self.m79_team_weapon_discs(team, crusher);
            if discs.is_empty() {
                continue;
            }
            if let Some(sq) = self.squads.get_mut(&id) {
                // The goal itself on a gun (a tow, a crew order) is left alone.
                let goal = sq.waypoints.last().copied().or(sq.target_pos);
                let discs: Vec<(f32, f32, f32)> = discs
                    .into_iter()
                    .filter(|&(cx, cz, r)| {
                        goal.is_none_or(|g| crate::dist_sq(g.0, g.1, cx, cz) > (r + 3.0).powi(2))
                    })
                    .collect();
                // Milestone 85 (BUG-594): where there is room. A light tank on Crossing in the
                // Woods was led round two machine guns into the hedge beside them, for 74 s.
                crate::vehicles::vehicle_drive::route_round(sq, &self.nav, &discs, &solid, (pw, ph), false);
            }
        }
    }
}
