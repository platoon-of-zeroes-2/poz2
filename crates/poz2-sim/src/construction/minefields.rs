//! Teller mines and S-mine fields.
//!
//! - Teller mines (vehicles only) and S-mine fields (infantry only).
//! - One order lays one patch of four squares for [`SMINE_FIELD_COST_MUN`] in
//!   [`SMINE_FIELD_BUILD_SECS`], Pioneers and Sturmpioneers alike. The Pioneers used to pay
//!   for each square and take four times as long. Its mines arm and its signs go up when the
//!   whole patch is laid; one called off before that leaves nothing behind and is paid back.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use poz2_map::portable_math::PortableMath;
use crate::*;
use crate::protocol::{FieldDefenseKind, SquadRole};

/// Teller mine (`ebps/races/german/buildings/defensive_structure/teller_mine_mp`): 50 MU.
pub const TELLER_MINE_COST_MUN: f32 = 50.0;
/// `cost_ext/time_cost/time_seconds` 30.
pub const TELLER_MINE_BUILD_SECS: f32 = 30.0;
/// `health_ext/hitpoints` 20.
pub const TELLER_MINE_HP: f32 = 20.0;
/// `weapon/axis/explosive_weapons/mines/teller_mine_mp` damage 400 (penetration 1000).
pub const TELLER_MINE_DAMAGE: f32 = 400.0;
/// A vehicle hull within this distance of the mine sets it off (m); retail
/// `mine_ext/trigger_type vehicle`, `detonate_radius` 0.01 against the vehicle's footprint.
pub const TELLER_MINE_TRIGGER_M: f32 = 2.5;
/// `on_penetrated_actions` vs vehicle: 100% `vehicle_damage_engine` (lasts until repaired;
/// the sim's engine-damage timer is set this long).
pub const TELLER_MINE_ENGINE_SNARE_SECS: f32 = 600.0;
/// A land mine (Soviet, British and US Forces alike): `weapon_bag/damage`
/// 200 of `weapon/soviet/explosive_weapons/mines/tm-35_mine_mp` and of `usf_mine_mp`, on
/// infantry and vehicles alike.
pub const LAND_MINE_DAMAGE: f32 = 200.0;
/// `weapon_bag/area_effect/area_info/radius` 5 of the same two files.
pub const LAND_MINE_BLAST_RADIUS_M: f32 = 5.0;
/// `area_effect/damage_max_members_per_squad` 2 and `area_effect/distance` 1.5, 2 and 2.5 m,
/// all at full damage: a blast hurts at most two soldiers of a squad, within 2.5 m.
pub(crate) const LAND_MINE_BLAST: crate::stats::AoeProfile = crate::stats::AoeProfile {
    near_frac: 0.3,
    mid_frac: 0.4,
    far_frac: 0.5,
    near_mult: 1.0,
    mid_mult: 1.0,
    far_mult: 1.0,
    max_members: 2,
};
/// Every mine: `mine_ext/initial_delay_seconds` 2.5 before it is armed.
pub const MINE_ARM_SECS: f32 = 2.5;

/// Segments ("squares") one S-mine field order lays.
pub const SMINE_FIELD_SQUARES: u8 = 4;
/// Price of one patch: `mine_field_mp` and `mine_field_westgerman_mp` `cost_ext` 15 MU.
/// (Retail's field drag pays it for every segment. Here one order is one patch.)
pub const SMINE_FIELD_COST_MUN: f32 = 15.0;
/// Both blueprints' `cost_ext/time_cost/time_seconds` 10, for the patch as well.
pub const SMINE_FIELD_BUILD_SECS: f32 = 10.0;
/// `mine_field_mp` `cost_ext` munitions as retail lists them, per segment.
pub const SMINE_SQUARE_COST_MUN: f32 = 15.0;
/// `mine_field_mp` `cost_ext/time_cost/time_seconds` as retail lists it, per segment.
pub const SMINE_SQUARE_BUILD_SECS: f32 = 10.0;
/// `field_placement_info/replace_count` 4 `mine_field_mine_mp` per segment.
pub const SMINE_MINES_PER_SQUARE: u8 = 4;
/// `construction_ext/spacing_distance` 7 between segments along the field (m).
pub const SMINE_SQUARE_SPACING_M: f32 = 7.0;
/// Infantry within half a segment of its centre walks onto one of its four mines (m).
pub const SMINE_TRIGGER_M: f32 = 3.5;
/// One S-mine (`weapon/axis/explosive_weapons/mines/axis_mine_anti_personnel_mp`): damage 40,
/// `area_effect` radius 5 with distance 1.25 / 2.5 / 3.75 and damage x1 / 1 / 1,
/// `suppression/amount` 0.2 (penetration 5: infantry only in practice).
pub const SMINE_BLAST_RADIUS_M: f32 = 5.0;
pub const SMINE_DAMAGE: f32 = 40.0;
pub const SMINE_SUPPRESSION: f32 = 0.2;
/// `mine_field_mp` / `mine_field_mine_mp` `health_ext/hitpoints` 20.
pub const SMINE_FIELD_HP: f32 = 20.0;
/// One mine of a segment goes off per tick: each is its own entity.
pub const SMINE_REARM_SECS: f32 = SIM_DT;

/// Centre of S-mine square `i` of a field anchored at `(x, z)` with heading `yaw`:
/// the squares run along [`defense_axis`] from the anchor.
pub fn smine_square_center(x: f32, z: f32, yaw: f32, i: u8) -> (f32, f32) {
    let (ax, az) = defense_axis(yaw);
    let along = i as f32 * SMINE_SQUARE_SPACING_M;
    (x + ax * along, z + az * along)
}

/// Half a segment: the field reaches this far to each side of its middle line (m).
pub const SMINE_HALF_WIDTH_M: f32 = SMINE_SQUARE_SPACING_M * 0.5;
/// How far each mine of a segment lies from its middle, along the field and across it (m):
/// two rows of two, so the whole strip is a grid with a mine every 3.5 m.
const SMINE_GRID_M: f32 = SMINE_SQUARE_SPACING_M * 0.25;

/// Where mine `mine` (`0..`[`SMINE_MINES_PER_SQUARE`]) of square `square` lies.
pub fn smine_position(x: f32, z: f32, yaw: f32, square: u8, mine: u8) -> (f32, f32) {
    let (ax, az) = defense_axis(yaw);
    let (cx, cz) = smine_square_center(x, z, yaw, square);
    let along = if mine.is_multiple_of(2) { -SMINE_GRID_M } else { SMINE_GRID_M };
    let across = if mine % 4 < 2 { -SMINE_GRID_M } else { SMINE_GRID_M };
    (cx + ax * along - az * across, cz + az * along + ax * across)
}

/// One segment of an S-mine field.
#[derive(Debug, Clone, PartialEq)]
pub struct MinefieldSquare {
    pub x: f32,
    pub z: f32,
    /// The engineers have laid it.
    pub laid: bool,
    /// It is laid and its mines are armed.
    pub armed: bool,
    /// The mines still in the ground (for a segment not laid yet: where they will go).
    pub mines: Vec<(f32, f32)>,
}

/// The patch of an S-mine field on the ground: what the renderer draws its warning signs and,
/// for the owner's side, its mines and the ghost of the unlaid part from.
#[derive(Debug, Clone, PartialEq)]
pub struct MinefieldLayout {
    pub defense_id: u32,
    pub owner: PlayerId,
    pub team: TeamId,
    /// Heading of the order; the segments run along [`defense_axis`] of it.
    pub yaw: f32,
    pub squares: Vec<MinefieldSquare>,
    /// Corners of the laid and planned ground, in order round it.
    pub perimeter: [(f32, f32); 4],
    /// Warning signs (retail `border_entity mine_field_border_mp`) round the ground laid so
    /// far, `(x, z, yaw)`, each looking outward. Empty until the whole patch is laid.
    pub signs: Vec<(f32, f32, f32)>,
    /// Every segment is laid.
    pub complete: bool,
}

/// Corners of the ground segments `0..squares` cover.
fn smine_corners(d: &FieldDefense, squares: u8) -> [(f32, f32); 4] {
    let (ax, az) = defense_axis(d.yaw);
    let h = SMINE_HALF_WIDTH_M;
    let end = f32::from(squares.max(1) - 1) * SMINE_SQUARE_SPACING_M + h;
    [(-h, -h), (end, -h), (end, h), (-h, h)]
        .map(|(a, c)| (d.x + ax * a - az * c, d.z + az * a + ax * c))
}

impl SimWorld {
    /// The S-mine field `defense_id` as it lies on the ground. `None` for anything else.
    pub fn minefield_layout(&self, defense_id: u32) -> Option<MinefieldLayout> {
        let d = self
            .field_defenses
            .iter()
            .find(|d| d.id == defense_id && !d.destroyed && d.kind == FieldDefenseKind::SMineField)?;
        let laid = d.square_mines.len() as u8;
        let total = d.squares_target.max(laid).max(1);
        let squares = (0..total)
            .map(|i| {
                let (x, z) = smine_square_center(d.x, d.z, d.yaw, i);
                let cleared = d.square_mines.get(i as usize) == Some(&0);
                MinefieldSquare {
                    x,
                    z,
                    laid: i < laid,
                    armed: self.mine_armed(d.id, i),
                    mines: (0..SMINE_MINES_PER_SQUARE)
                        .filter(|&m| !cleared && !self.m22.smine_spent.contains(&(d.id, i, m)))
                        .map(|m| smine_position(d.x, d.z, d.yaw, i, m))
                        .collect(),
                }
            })
            .collect();
        let mut signs = Vec::new();
        let complete = d.build_progress >= 0.999 && laid >= total;
        if complete {
            // One at each corner, looking out over it.
            let corners = smine_corners(d, laid);
            let mid = (
                corners.iter().map(|c| c.0).sum::<f32>() * 0.25,
                corners.iter().map(|c| c.1).sum::<f32>() * 0.25,
            );
            signs = corners
                .iter()
                .map(|c| (c.0, c.1, (c.0 - mid.0).patan2(c.1 - mid.1)))
                .collect();
        }
        Some(MinefieldLayout {
            defense_id,
            owner: d.owner,
            team: d.team,
            yaw: d.yaw,
            squares,
            perimeter: smine_corners(d, total),
            signs,
            complete,
        })
    }

    /// The S-mine fields `team` knows of: its own, and those it has found
    /// ([`Self::is_mine_known_to_team`]).
    pub fn minefields_known_to(&self, team: TeamId) -> Vec<MinefieldLayout> {
        self.field_defenses
            .iter()
            .filter(|d| {
                d.kind == FieldDefenseKind::SMineField
                    && !d.destroyed
                    && (d.team == team || self.is_mine_known_to_team(team, d))
            })
            .filter_map(|d| self.minefield_layout(d.id))
            .collect()
    }

    // -----------------------------------------------------------------------------------
    // 2. Teller mines and S-mine fields
    // -----------------------------------------------------------------------------------

    /// Per tick: Teller mines under enemy vehicles go off; S-mine fields count their laid
    /// squares, settle a field its engineers walked away from, and fire at infantry.
    pub(crate) fn step_m22_mines(&mut self) {
        self.settle_smine_fields();
        self.arm_new_mines();
        self.trigger_teller_mines();
        self.trigger_smine_fields();
    }

    /// Every mine arms [`MINE_ARM_SECS`] after it is laid (`mine_ext/initial_delay_seconds`).
    fn arm_new_mines(&mut self) {
        let at = self.tick + (MINE_ARM_SECS * SIM_TICK_HZ as f32).round() as u64;
        for d in &self.field_defenses {
            if d.destroyed {
                continue;
            }
            match d.kind {
                FieldDefenseKind::TellerMine if d.build_progress >= 0.999 => {
                    self.m22.mine_armed_at.entry((d.id, 0)).or_insert(at);
                }
                FieldDefenseKind::SMineField if d.build_progress >= 0.999 => {
                    for i in 0..d.square_mines.len() as u8 {
                        self.m22.mine_armed_at.entry((d.id, i)).or_insert(at);
                    }
                }
                _ => {}
            }
        }
    }

    /// Whether mine `(defense_id, square)` has armed.
    pub fn mine_armed(&self, defense_id: u32, square: u8) -> bool {
        self.m22
            .mine_armed_at
            .get(&(defense_id, square))
            .is_some_and(|&t| self.tick >= t)
    }

    fn trigger_teller_mines(&mut self) {
        let hits: Vec<(u32, SquadId)> = self
            .field_defenses
            .iter()
            .filter(|d| {
                !d.destroyed && d.kind == FieldDefenseKind::TellerMine && d.build_progress >= 0.999
            })
            .filter(|d| self.mine_armed(d.id, 0))
            .filter_map(|d| {
                self.squads
                    .values()
                    .filter(|s| {
                        s.team != d.team
                            && s.models > 0
                            && s.role.is_vehicle()
                            && s.boarded_in.is_none()
                            && dist_sq(s.x, s.z, d.x, d.z)
                                <= TELLER_MINE_TRIGGER_M * TELLER_MINE_TRIGGER_M
                    })
                    .map(|s| s.id)
                    .next()
                    .map(|sid| (d.id, sid))
            })
            .collect();
        for (did, sid) in hits {
            self.detonate_teller_mine(did, sid);
        }
    }

    fn detonate_teller_mine(&mut self, defense_id: u32, victim: SquadId) {
        let Some((x, z, owner, label)) = self
            .field_defenses
            .iter_mut()
            .find(|d| d.id == defense_id && !d.destroyed)
            .map(|d| {
                d.destroyed = true;
                d.hp = 0.0;
                (
                    d.x,
                    d.z,
                    d.owner,
                    d.kind.display_name(d.faction).to_string(),
                )
            })
        else {
            return;
        };
        let source = DamageSource::labeled(owner, label, SquadRole::Pioneer, false);
        let wiped = self.hurt_and_record(victim, TELLER_MINE_DAMAGE, &source);
        let mut crits = Vec::new();
        if let Some(sq) = self.squads.get_mut(&victim) {
            let snare = (TELLER_MINE_ENGINE_SNARE_SECS * SIM_TICK_HZ as f32).round() as u32;
            sq.engine_damaged_ticks = sq.engine_damaged_ticks.max(snare);
            sq.engine_damaged = true;
            crits.push((sq.x, sq.z));
        }
        if wiped {
            self.cleanup_dead_squads(vec![victim]);
        }
        for (cx, cz) in crits {
            self.push_ticker(cx, cz, "ENGINE DAMAGED!", TickerKind::Critical);
        }
        let boom = ExplosionEvent {
            x,
            z,
            radius: 4.0,
            remaining_secs: 0.7,
        };
        self.explosions.push(boom);
        self.last_explosions.push(boom);
        self.push_ticker(x, z, "TELLER MINE!", TickerKind::Critical);
    }

    /// Squares laid so far follow the build progress. A field nobody is laying any more
    /// (its engineers took another order or died) is called off
    /// ([`Self::call_off_smine_field`]).
    fn settle_smine_fields(&mut self) {
        let mut abandoned: Vec<(PlayerId, u32)> = Vec::new();
        let builders: std::collections::BTreeSet<u32> = self
            .squads
            .values()
            .filter(|s| s.models > 0)
            .filter_map(|s| match s.order {
                OrderKind::ConstructDefense(id) => Some(id),
                _ => None,
            })
            .collect();
        for d in &mut self.field_defenses {
            if d.destroyed || d.kind != FieldDefenseKind::SMineField {
                continue;
            }
            let target = d.squares_target.max(1);
            let laid = ((d.build_progress * target as f32) + 1e-3)
                .floor()
                .min(target as f32) as u8;
            while d.square_mines.len() < laid as usize {
                d.square_mines.push(SMINE_MINES_PER_SQUARE);
            }
            d.squares_built = d.square_mines.len() as u8;
            if d.build_progress >= 0.999 || builders.contains(&d.id) {
                continue;
            }
            abandoned.push((d.owner, d.id));
        }
        for (owner, id) in abandoned {
            self.call_off_smine_field(owner, id);
        }
    }

    /// Take up the unfinished S-mine field `defense_id` of `player_id`, cancelled or left by
    /// its engineers: all of it goes at once, squares and markers, and the price comes back
    /// (retail `cancel_refund_percentage` 100). `false` when there is no such field.
    pub(crate) fn call_off_smine_field(&mut self, player_id: PlayerId, defense_id: u32) -> bool {
        let unfinished = self.field_defenses.iter().any(|d| {
            d.id == defense_id
                && d.owner == player_id
                && !d.destroyed
                && d.kind == FieldDefenseKind::SMineField
                && d.build_progress < 0.999
        });
        if !unfinished {
            return false;
        }
        self.m26_cancel_field_defense(player_id, defense_id);
        self.field_defenses.retain(|d| d.id != defense_id);
        self.m22.mine_armed_at.retain(|&(id, _), _| id != defense_id);
        self.m22.smine_spent.retain(|&(id, _, _)| id != defense_id);
        true
    }

    /// Enemy infantry on a laid square sets off one of its S-mines (vehicles never do).
    fn trigger_smine_fields(&mut self) {
        for v in self.m22.smine_rearm.values_mut() {
            *v -= SIM_DT;
        }
        self.m22.smine_rearm.retain(|_, v| *v > 0.0);
        let mut blasts: Vec<(u32, u8, u8, f32, f32, PlayerId, String)> = Vec::new();
        for d in &self.field_defenses {
            if d.destroyed || d.kind != FieldDefenseKind::SMineField {
                continue;
            }
            for (i, &left) in d.square_mines.iter().enumerate() {
                let i = i as u8;
                if left == 0
                    || self.m22.smine_rearm.contains_key(&(d.id, i))
                    || !self.mine_armed(d.id, i)
                {
                    continue;
                }
                let (cx, cz) = smine_square_center(d.x, d.z, d.yaw, i);
                let tripped = self.squads.values().find(|s| {
                    s.team != d.team
                        && s.models > 0
                        && s.role.is_infantry()
                        && !s.role.is_vehicle()
                        && s.boarded_in.is_none()
                        && s.garrisoned_in.is_none()
                        && dist_sq(s.x, s.z, cx, cz) <= SMINE_TRIGGER_M * SMINE_TRIGGER_M
                });
                if let Some(s) = tripped {
                    // The mine under his feet: the nearest of the segment's still there.
                    let spent = &self.m22.smine_spent;
                    let Some((mine, (mx, mz))) = (0..SMINE_MINES_PER_SQUARE)
                        .filter(|&m| !spent.contains(&(d.id, i, m)))
                        .map(|m| (m, smine_position(d.x, d.z, d.yaw, i, m)))
                        .min_by(|a, b| {
                            dist_sq(a.1.0, a.1.1, s.x, s.z)
                                .total_cmp(&dist_sq(b.1.0, b.1.1, s.x, s.z))
                        })
                    else {
                        continue;
                    };
                    blasts.push((
                        d.id,
                        i,
                        mine,
                        mx,
                        mz,
                        d.owner,
                        d.kind.display_name(d.faction).to_string(),
                    ));
                }
            }
        }
        for (did, square, mine, cx, cz, owner, label) in blasts {
            self.m22.smine_spent.insert((did, square, mine));
            if let Some(d) = self.field_defenses.iter_mut().find(|d| d.id == did) {
                if let Some(left) = d.square_mines.get_mut(square as usize) {
                    *left = left.saturating_sub(1);
                }
                if d.square_mines.iter().all(|&m| m == 0) && d.build_progress >= 0.999 {
                    d.destroyed = true;
                    d.hp = 0.0;
                }
            }
            self.m22.smine_rearm.insert((did, square), SMINE_REARM_SECS);
            self.detonate_smine(cx, cz, owner, label);
        }
    }

    fn detonate_smine(&mut self, x: f32, z: f32, owner: PlayerId, label: String) {
        let source = DamageSource::labeled(owner, label, SquadRole::Pioneer, false);
        let team = self.players.get(owner as usize).map(|p| p.team);
        let victims: Vec<SquadId> = self
            .squads
            .values()
            .filter(|s| {
                Some(s.team) != team
                    && s.models > 0
                    && s.role.is_infantry()
                    && !s.role.is_vehicle()
                    && s.boarded_in.is_none()
                    && dist_sq(s.x, s.z, x, z) <= (SMINE_BLAST_RADIUS_M + 2.0).powi(2)
            })
            .map(|s| s.id)
            .collect();
        let profile = stats::AoeProfile {
            near_frac: 0.25,
            mid_frac: 0.5,
            far_frac: 0.75,
            mid_mult: 0.6,
            far_mult: 0.3,
            max_members: -1,
            near_mult: 1.0,
        };
        let tick = self.tick;
        let mut dead = Vec::new();
        for sid in victims {
            if let Some(sq) = self.squads.get_mut(&sid) {
                sq.receive_suppression(SMINE_SUPPRESSION, tick);
            }
            if self.blast_and_record(
                sid,
                x,
                z,
                SMINE_BLAST_RADIUS_M,
                SMINE_DAMAGE,
                &profile,
                &source,
            ) {
                dead.push(sid);
            }
        }
        self.cleanup_dead_squads(dead);
        let boom = ExplosionEvent {
            x,
            z,
            radius: SMINE_BLAST_RADIUS_M,
            remaining_secs: 0.6,
        };
        self.explosions.push(boom);
        self.last_explosions.push(boom);
        self.push_ticker(x, z, "S-MINE!", TickerKind::Critical);
    }

    /// A minesweeper clears every S-mine of one square it walks over.
    pub(crate) fn sweep_smine_square(
        &mut self,
        team: TeamId,
        x: f32,
        z: f32,
        radius: f32,
    ) -> Option<(f32, f32)> {
        // The nearest live square in reach, so a sweeper standing on one segment clears that
        // segment and not a neighbour 7 m away.
        let mut best: Option<(usize, usize, f32, (f32, f32))> = None;
        for (di, d) in self.field_defenses.iter().enumerate() {
            if d.destroyed || d.team == team || d.kind != FieldDefenseKind::SMineField {
                continue;
            }
            for (i, &mines) in d.square_mines.iter().enumerate() {
                if mines == 0 {
                    continue;
                }
                let (cx, cz) = smine_square_center(d.x, d.z, d.yaw, i as u8);
                let d2 = dist_sq(cx, cz, x, z);
                if d2 <= radius * radius && best.is_none_or(|b| d2 < b.2) {
                    best = Some((di, i, d2, (cx, cz)));
                }
            }
        }
        let (di, i, _, at) = best?;
        let d = &mut self.field_defenses[di];
        d.square_mines[i] = 0;
        if d.square_mines.iter().all(|&m| m == 0) && d.build_progress >= 0.999 {
            d.destroyed = true;
            d.hp = 0.0;
        }
        Some(at)
    }
}
