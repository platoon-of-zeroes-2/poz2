//! Fighting positions and slit trenches a squad can occupy and leave.
//!
//! *  **USF Fighting Position** (`fighting_position_mp`, 400 hp, and the Riflemen's own
//!    `fighting_position_riflemen_mp`): `hold_ext/num_squad_slots`
//!    1 infantry squad (Heavy cover inside), `fighting_position_mg_addition_mp` .50 cal
//!    (60 munitions, the existing [`crate::SimCommand::UpgradeBunker`] MG upgrade). Retail
//!    offers no mortar upgrade on it.
//! * **Slit trenches (BUG-411).** `hold_ext` one squad (infantry, HMG, sniper),
//!   `tp_garrison_cover`: seated, a squad has heavy cover all round.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use poz2_map::portable_math::PortableMath;
use crate::{*, SimWorld, SquadId};

/// `fighting_position_mp` `hold_ext/num_squad_slots`.
pub const FIGHTING_POSITION_SQUAD_SLOTS: usize = 1;
/// An occupant this close to its fighting position sits inside it (m).
pub const FIGHTING_POSITION_SEAT_M: f32 = 2.5;
/// `fighting_position_mg_addition_mp` `time_cost/cost/munition`.
pub const FIGHTING_POSITION_MG_COST_MUN: f32 = 60.0;

impl SimWorld {
    /// Whether field defense `id` is a US Forces fighting position.
    pub fn is_fighting_position(&self, defense_id: u32) -> bool {
        self.retail_placed
            .get(&defense_id)
            .is_some_and(|p| matches!(p.ebp.as_str(), "fighting_position_mp" | "fighting_position_riflemen_mp"))
    }

    /// Whether a squad can sit in field defense `defense_id`: a US Forces fighting
    /// position or (M75, BUG-411) a slit trench.
    pub fn is_garrisonable_position(&self, defense_id: u32) -> bool {
        self.is_fighting_position(defense_id) || crate::garrison::fighting_positions::is_slit_trench(self, defense_id)
    }

    /// The squad holding fighting position `defense_id`.
    pub fn fighting_position_occupant(&self, defense_id: u32) -> Option<SquadId> {
        self.m42.fighting_positions.get(&defense_id).copied()
    }

    /// The fighting position `squad_id` holds.
    pub fn fighting_position_of(&self, squad_id: SquadId) -> Option<u32> {
        self.m42
            .fighting_positions
            .iter()
            .find(|(_, s)| **s == squad_id)
            .map(|(d, _)| *d)
    }

    /// [`SimCommand::GarrisonFightingPosition`]: an infantry squad walks into a complete
    /// friendly fighting position with room ([`FIGHTING_POSITION_SQUAD_SLOTS`]).
    pub fn order_garrison_fighting_position(
        &mut self,
        player_id: PlayerId,
        squad_id: SquadId,
        defense_id: u32,
    ) -> bool {
        let Some((dx, dz, team)) = self
            .field_defenses
            .iter()
            .find(|d| d.id == defense_id && !d.destroyed && d.build_progress >= 0.999)
            .filter(|_| self.is_garrisonable_position(defense_id))
            .map(|d| (d.x, d.z, d.team))
        else {
            return false;
        };
        // M75 (BUG-411): a slit trench's retail `hold_ext` also takes a machine gun team
        // (`hold_heavy_machine_gun`); a fighting position takes infantry only.
        let trench = crate::garrison::fighting_positions::is_slit_trench(self, defense_id);
        let Some((sx, sz, agent)) = self
            .squads
            .get(&squad_id)
            .filter(|s| {
                s.owner == player_id
                    && s.team == team
                    && s.models > 0
                    && !s.retreating
                    && s.role.is_infantry()
                    && (!s.role.is_team_weapon() || (trench && s.role == SquadRole::MachineGun))
            })
            .map(|s| (s.x, s.z, s.nav_agent()))
        else {
            return false;
        };
        if self
            .m42
            .fighting_positions
            .get(&defense_id)
            .is_some_and(|s| *s != squad_id && self.squads.contains_key(s))
        {
            self.push_ticker(dx, dz, "FIGHTING POSITION FULL", TickerKind::Bounce);
            return false;
        }
        self.m42.fighting_positions.retain(|_, s| *s != squad_id);
        self.m42.fighting_positions.insert(defense_id, squad_id);
        self.release_garrison_for_order(player_id, squad_id);
        let path = self.nav.find_path_for(sx, sz, dx, dz, agent);
        if let Some(sq) = self.squads.get_mut(&squad_id) {
            sq.order = OrderKind::None;
            sq.capturing_point = None;
            sq.waypoints = if path.is_empty() {
                vec![(dx, dz)]
            } else {
                path
            };
            sq.target_pos = sq.waypoints.first().copied();
        }
        true
    }

    /// Whether `squad_id` sits inside its fighting position now.
    pub fn in_fighting_position(&self, squad_id: SquadId) -> bool {
        let Some(did) = self.fighting_position_of(squad_id) else {
            return false;
        };
        let (Some(d), Some(s)) = (
            self.field_defenses.iter().find(|d| d.id == did),
            self.squads.get(&squad_id),
        ) else {
            return false;
        };
        dist_sq(d.x, d.z, s.x, s.z) <= FIGHTING_POSITION_SEAT_M * FIGHTING_POSITION_SEAT_M
    }

    pub(crate) fn m42_step_fighting_positions(&mut self) {
        let live: std::collections::BTreeSet<u32> = self
            .field_defenses
            .iter()
            .filter(|d| !d.destroyed && d.hp > 0.0)
            .map(|d| d.id)
            .collect();
        let squads = &self.squads;
        self.m42.fighting_positions.retain(|did, sid| {
            live.contains(did)
                && squads
                    .get(sid)
                    .is_some_and(|s| s.models > 0 && !s.retreating)
        });
        // An occupant that walked off of its own accord leaves the position.
        let mut left = Vec::new();
        for (&did, &sid) in &self.m42.fighting_positions {
            let (Some(d), Some(s)) = (
                self.field_defenses.iter().find(|d| d.id == did),
                self.squads.get(&sid),
            ) else {
                continue;
            };
            let far = dist_sq(d.x, d.z, s.x, s.z) > (FIGHTING_POSITION_SEAT_M * 4.0).powi(2);
            let heading_away = s.target_pos.is_some_and(|t| {
                dist_sq(t.0, t.1, d.x, d.z) > FIGHTING_POSITION_SEAT_M * FIGHTING_POSITION_SEAT_M
            });
            if far && heading_away {
                left.push(did);
            }
        }
        for did in left {
            self.m42.fighting_positions.remove(&did);
        }
        // Seated squads take the position's Heavy cover.
        let seated: Vec<SquadId> = self
            .m42
            .fighting_positions
            .values()
            .copied()
            .filter(|id| self.in_fighting_position(*id))
            .collect();
        for id in seated {
            if let Some(sq) = self.squads.get_mut(&id) {
                sq.cover = CoverLevel::Heavy;
                sq.negative_cover = false;
            }
        }
    }
}

/// BUG-411: whether field defense `defense_id` is a finished slit trench (retail
/// `slit_trench_german_mp` / `slit_trench_sapper_mp` `hold_ext`: one squad, 7 soldiers).
pub fn is_slit_trench(w: &SimWorld, defense_id: u32) -> bool {
    w.field_defenses.iter().any(|d| {
        d.id == defense_id
            && d.kind == crate::FieldDefenseKind::SlitTrench
            && !d.destroyed
            && d.build_progress >= 0.999
    })
}

/// Metres a squad steps out of the trench or fighting position it leaves.
const LEAVE_POSITION_STEP_M: f32 = 3.0;

impl SimWorld {
    /// BUG-411: `squad_id` (of `player_id`) climbs out of the slit trench or fighting
    /// position it holds, a few metres back from the side it faced. `false` if it holds none.
    pub(crate) fn m75_leave_position(&mut self, player_id: crate::PlayerId, squad_id: SquadId) -> bool {
        let Some(did) = self.fighting_position_of(squad_id) else {
            return false;
        };
        if self.squads.get(&squad_id).is_none_or(|s| s.owner != player_id) {
            return false;
        }
        self.m42.fighting_positions.remove(&did);
        if let Some(sq) = self.squads.get_mut(&squad_id) {
            let (sx, sz) = (sq.facing_yaw.psin(), sq.facing_yaw.pcos());
            let (x, z) = (sq.x - sx * LEAVE_POSITION_STEP_M, sq.z - sz * LEAVE_POSITION_STEP_M);
            sq.order = crate::OrderKind::None;
            sq.waypoints = vec![(x, z)];
            sq.target_pos = Some((x, z));
            sq.capturing_point = None;
        }
        true
    }
}
