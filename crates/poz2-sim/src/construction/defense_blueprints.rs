//! Milestone 46: JD's playtest fixes for free field defenses.
//!
//! * **Lines get built end to end.** An engineer that finishes a sandbag, wire, tank-trap
//!   or slit-trench segment walks on to the nearest unfinished segment of its owner's
//!   blueprints within [`DEFENSE_SERIES_REACH_M`], so a dragged line is built whole
//!   (JD: "Engineers dont build the additional barbed wire laid, just 1 of a series").
//! * **Unbuilt free blueprints die.** A free blueprint (no manpower, munitions or fuel
//!   paid) that no friendly builder works on, walks to or has queued nearby collapses
//!   after [`ABANDONED_BLUEPRINT_GRACE_SECS`] ([`UNSTARTED_BLUEPRINT_GRACE_SECS`] when not
//!   a shovel has touched it). Segments of a line one engineer is still building are tended
//!   together ([`DEFENSE_SERIES_LINK_M`]), so they never die while he works on their line.
//! * **Unbuilt blueprints are fragile.** Their health grows from
//!   [`UNBUILT_DEFENSE_HP_FLOOR`] of full with build progress, enemies shoot them, and
//!   any vehicle crushes one below [`FRAGILE_BLUEPRINT_PROGRESS`].

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::protocol::FieldDefenseKind;
use crate::{OrderKind, PlayerId, SIM_DT, SimCommand, SimWorld, SquadId, TickerKind, dist_sq};

/// How far (m) from a finished segment an engineer looks for the next unfinished one.
pub const DEFENSE_SERIES_REACH_M: f32 = 14.0;
/// Two unfinished segments of one owner this close (m) belong to one line: a dragged
/// line's neighbours sit a segment length (3-5 m) apart.
pub const DEFENSE_SERIES_LINK_M: f32 = 8.0;
/// Seconds an abandoned, partly built free blueprint stands before it collapses.
pub const ABANDONED_BLUEPRINT_GRACE_SECS: f32 = 10.0;
/// Seconds an abandoned blueprint nobody has started stands before it goes.
pub const UNSTARTED_BLUEPRINT_GRACE_SECS: f32 = 3.0;
/// Share of full health an unbuilt free blueprint starts at; the rest comes with progress.
pub const UNBUILT_DEFENSE_HP_FLOOR: f32 = 0.02;
/// Below this build progress any vehicle (light ones too) crushes a blueprint, tank traps
/// included.
pub const FRAGILE_BLUEPRINT_PROGRESS: f32 = 0.10;

/// Milestone 46 bookkeeping.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct M46State {
    /// Seconds each unattended free blueprint has stood without a builder, by defense id.
    #[serde(default)]
    pub unattended_secs: BTreeMap<u32, f32>,
}

/// Free line defenses: sandbags, wire, tank traps and slit trenches (retail 0 / 0 / 0).
pub fn is_free_line_defense(kind: FieldDefenseKind) -> bool {
    matches!(
        kind,
        FieldDefenseKind::Sandbags
            | FieldDefenseKind::BarbedWire
            | FieldDefenseKind::TankTrap
            | FieldDefenseKind::SlitTrench
    )
}

/// Health a freshly placed defense of `kind` starts at: free line defenses at the
/// [`UNBUILT_DEFENSE_HP_FLOOR`] (one hit kills a fresh blueprint), the rest at 20%.
pub fn initial_defense_hp(kind: FieldDefenseKind, max_hp: f32) -> f32 {
    max_hp
        * if is_free_line_defense(kind) {
            UNBUILT_DEFENSE_HP_FLOOR
        } else {
            0.20
        }
}

/// Share of full health a defense of `kind` gains over its whole build.
pub fn defense_hp_growth(kind: FieldDefenseKind) -> f32 {
    if is_free_line_defense(kind) {
        1.0 - UNBUILT_DEFENSE_HP_FLOOR
    } else {
        0.80
    }
}

impl SimWorld {
    /// Whether the unfinished defense `did` is a free blueprint (no resources paid).
    fn m46_free_blueprint(&self, did: u32) -> bool {
        let Some(d) = self.field_defenses.iter().find(|d| d.id == did) else {
            return false;
        };
        if d.destroyed || d.build_progress >= 0.999 || !is_free_line_defense(d.kind) {
            return false;
        }
        self.retail_placed
            .get(&did)
            .is_none_or(|p| p.paid.0 + p.paid.1 + p.paid.2 <= 0.0)
    }

    /// Send `sid`, which just finished (or found finished) the line segment `done`, on to
    /// the nearest unfinished segment of its owner within [`DEFENSE_SERIES_REACH_M`].
    /// Segments nobody else is building come first. Squads with queued orders keep them.
    pub(crate) fn m46_continue_defense_line(&mut self, sid: SquadId, done: u32) {
        let Some((fx, fz, kind)) = self
            .field_defenses
            .iter()
            .find(|d| d.id == done)
            .map(|d| (d.x, d.z, d.kind))
        else {
            return;
        };
        if !is_free_line_defense(kind) {
            return;
        }
        let Some(sq) = self.squads.get(&sid) else {
            return;
        };
        if sq.models == 0
            || sq.retreating
            || !sq.order_queue.is_empty()
            || sq.order != OrderKind::None
            || sq.garrisoned_in.is_some()
        {
            return;
        }
        let (owner, sx, sz) = (sq.owner, sq.x, sq.z);
        let claimed: BTreeSet<u32> = self
            .squads
            .values()
            .filter(|s| s.id != sid && s.models > 0)
            .filter_map(|s| match s.order {
                OrderKind::ConstructDefense(id) => Some(id),
                _ => None,
            })
            .collect();
        let reach2 = DEFENSE_SERIES_REACH_M * DEFENSE_SERIES_REACH_M;
        let next = self
            .field_defenses
            .iter()
            .filter(|d| {
                d.id != done
                    && d.owner == owner
                    && !d.destroyed
                    && d.build_progress < 0.999
                    && is_free_line_defense(d.kind)
                    && dist_sq(fx, fz, d.x, d.z) <= reach2
            })
            .map(|d| (claimed.contains(&d.id), dist_sq(sx, sz, d.x, d.z), d.id))
            .min_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)).then(a.2.cmp(&b.2)))
            .map(|(_, _, id)| id);
        if let Some(next) = next
            && let Some(sq) = self.squads.get_mut(&sid)
        {
            sq.order = OrderKind::ConstructDefense(next);
            sq.capturing_point = None;
        }
    }

    /// Unbuilt free blueprints nobody tends collapse (see the module docs).
    pub(crate) fn step_m46_blueprint_decay(&mut self) {
        let blueprints: Vec<(u32, PlayerId, f32, f32, f32)> = self
            .field_defenses
            .iter()
            .filter(|d| self.m46_free_blueprint(d.id))
            .map(|d| (d.id, d.owner, d.x, d.z, d.build_progress))
            .collect();
        let live: BTreeSet<u32> = blueprints.iter().map(|b| b.0).collect();
        self.m46.unattended_secs.retain(|id, _| live.contains(id));
        if blueprints.is_empty() {
            return;
        }
        // Blueprints a live, non-retreating squad of the owner is building or walking to.
        let mut tended: BTreeSet<u32> = BTreeSet::new();
        // Where the owner's squads have defenses queued: those lines are tended too.
        let mut queued: Vec<(PlayerId, f32, f32)> = Vec::new();
        for sq in self.squads.values() {
            if sq.models == 0 || sq.retreating {
                continue;
            }
            if let OrderKind::ConstructDefense(id) = sq.order {
                tended.insert(id);
            }
            for cmd in &sq.order_queue {
                let mut cmd = cmd;
                while let SimCommand::Queued(inner) = cmd {
                    cmd = inner;
                }
                if let SimCommand::BuildFieldDefense { x, z, .. } = *cmd {
                    queued.push((sq.owner, x, z));
                }
            }
        }
        let link2 = DEFENSE_SERIES_LINK_M * DEFENSE_SERIES_LINK_M;
        // Spread "tended" over each connected line of one owner's blueprints.
        let mut changed = true;
        while changed {
            changed = false;
            for a in &blueprints {
                if tended.contains(&a.0) {
                    continue;
                }
                let linked = blueprints.iter().any(|b| {
                    b.0 != a.0
                        && b.1 == a.1
                        && tended.contains(&b.0)
                        && dist_sq(a.2, a.3, b.2, b.3) <= link2
                }) || queued
                    .iter()
                    .any(|&(o, qx, qz)| o == a.1 && dist_sq(a.2, a.3, qx, qz) <= link2);
                if linked {
                    tended.insert(a.0);
                    changed = true;
                }
            }
        }
        let mut dead = Vec::new();
        for &(id, _, x, z, progress) in &blueprints {
            if tended.contains(&id) {
                self.m46.unattended_secs.remove(&id);
                continue;
            }
            let t = self.m46.unattended_secs.entry(id).or_insert(0.0);
            *t += SIM_DT;
            let grace = if progress <= 0.0 {
                UNSTARTED_BLUEPRINT_GRACE_SECS
            } else {
                ABANDONED_BLUEPRINT_GRACE_SECS
            };
            if *t >= grace - 1e-4 {
                dead.push((id, x, z, progress));
            }
        }
        for (id, x, z, progress) in dead {
            self.m46.unattended_secs.remove(&id);
            if let Some(d) = self.field_defenses.iter_mut().find(|d| d.id == id) {
                d.destroyed = true;
                d.hp = 0.0;
            }
            self.retail_placed.remove(&id);
            self.restore_defense_cover(id);
            if progress > 0.0 {
                self.push_ticker(x, z, "ABANDONED", TickerKind::Bounce);
            }
        }
    }

    /// Any moving vehicle crushes a free blueprint below [`FRAGILE_BLUEPRINT_PROGRESS`]
    /// (tank traps included); medium and heavy tanks still crush sandbags and wire at any
    /// progress ([`crate::construction::construction_orders`]).
    pub(crate) fn step_m46_crush_fragile_blueprints(&mut self) {
        let crushers: Vec<(f32, f32)> = self
            .squads
            .values()
            .filter(|s| s.models > 0 && s.cur_speed > 0.05 && s.role.is_vehicle())
            .map(|s| (s.x, s.z))
            .collect();
        if crushers.is_empty() {
            return;
        }
        let mut crushed = Vec::new();
        for d in &mut self.field_defenses {
            if d.destroyed
                || !is_free_line_defense(d.kind)
                || d.build_progress >= FRAGILE_BLUEPRINT_PROGRESS
            {
                continue;
            }
            if crushers
                .iter()
                .any(|&(x, z)| dist_sq(x, z, d.x, d.z) <= 2.8 * 2.8)
            {
                d.destroyed = true;
                d.hp = 0.0;
                crushed.push((d.id, d.x, d.z));
            }
        }
        for (id, x, z) in crushed {
            self.retail_placed.remove(&id);
            self.m46.unattended_secs.remove(&id);
            self.restore_defense_cover(id);
            self.push_ticker(x, z, "CRUSHED!", TickerKind::Critical);
        }
    }
}
