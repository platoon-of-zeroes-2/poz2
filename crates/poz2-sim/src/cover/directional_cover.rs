//! Walls and sandbags shelter from one side only, and the formation cover preview.
//!
//! No cover but a house, a trench or a fighting position helps at point-blank range
//! ([`MatchTuning::point_blank_range_m`](crate::match_tuning::MatchTuning)) against small arms; most cannons have no such rule
//! (`WeaponStats::point_blank`). A set-up anti-tank gun's shield is heavy cover for its crew
//! against fire from the front ([`SimWorld::behind_gun_shield`]).
//!
//! Flanking a sandbag or wall negates its cover; the HUD draws the per-model preview while the
//! player right-click-drags.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use poz2_map::portable_math::PortableMath;
use crate::construction::sandbag_lines::SANDBAG_COVER_REACH_M;
use crate::formation::{LINE_END_SLACK_M, MERGE_GAP_M};
use crate::vehicles::vehicle_wrecks::segment_hits_box;
use crate::squad_kits::GunCover;
use crate::{
    CoverLevel, SimWorld, Squad, SquadId, SquadRole, cover_from_u8, cover_max, dist_sq, wrap_angle,
};
use crate::protocol::{self, FieldDefenseKind};

/// Lopsided area cover (one side open) protects only toward shooters past this dot.
pub const AREA_COVER_DIRECTION_DOT: f32 = 0.2;
/// A soldier counts as behind a sandbag line within this distance of its centre line (m):
/// the heavy-cover disc the finished bags stamp into the cover grid (2.8 m) plus a margin.
const SANDBAG_COVER_BAND_M: f32 = 3.0;
/// A soldier counts as behind a map wall, fence or hedge within this distance of its face (m).
const MAP_LINEAR_COVER_BAND_M: f32 = 1.6;
/// Extra reach past either end of a linear cover object (m).
const LINEAR_COVER_END_PAD_M: f32 = 0.6;
/// The disc of cover a finished slit trench or tank trap stamps into the grid (m). The trench
/// shelters its men from every side; the trap only from the side it stands on.
const AREA_DEFENSE_RADIUS_M: f32 = 2.8;
/// Linear cover objects farther than this from the squad centre are skipped (m).
const COVER_SCAN_RADIUS_M: f32 = 16.0;
/// The rest of the wall a man stands behind shelters him no farther from him than this along
/// the shot (m): a shot 75 degrees off, for a man at the back of the band. One that runs along
/// the wall for longer is flanking fire.
const WALL_LINE_REACH_M: f32 = 6.0;
/// Pieces of one wall turn no more than this from the piece the man stands behind: cos 30.
const WALL_LINE_COS: f32 = 0.866;
/// Ring radius sampled to tell area cover (all round) from a wall edge (one side) (m).
const AREA_PROBE_RADIUS_M: f32 = 1.6;

/// A squad just outside its cover's band still belongs to a wall this much farther off (m).
const NEAR_COVER_SLACK_M: f32 = 1.5;
/// Half the front a gun shield covers (rad). Retail marks the gun's cover
/// `is_cover_directional` and leaves the angle to the engine; +-50 degrees is a sim estimate.
pub const GUN_SHIELD_HALF_ARC_RAD: f32 = 50.0 * std::f32::consts::PI / 180.0;

impl SimWorld {
    /// The cover the gun of `sq` gives its crew: its own file's ([`GunCover`]), or a shield
    /// to the front for an offline AT gun without one. The wheeled AT guns and the leIG 18
    /// have a shield, the leFH 18, ML-20 and B-4 cover all round; the Raketenwerfer, the pack
    /// howitzer, mortars and machine guns cover nobody.
    fn gun_cover(&self, sq: &Squad) -> Option<GunCover> {
        match self.squad_kit(sq) {
            Some(kit) => kit.gun_cover,
            None => (sq.role == SquadRole::AtGun
                && !sq.weapon.is_mortar
                && !crate::combat::captured_weapons::is_raketenwerfer(sq))
            .then_some(GunCover { directional: true }),
        }
    }

    /// Whether the crew of `gun` has the gun between itself and `(ax, az)`. On the move or
    /// packing up, the crew is not behind it.
    pub fn behind_gun_shield(&self, gun: &Squad, ax: f32, az: f32) -> bool {
        gun.setup_progress >= 1.0
            && gun.models > 0
            && !gun.retreating
            && self.gun_cover(gun).is_some_and(|cover| {
                !cover.directional
                    || wrap_angle((ax - gun.x).patan2(az - gun.z) - gun.facing_yaw).abs()
                        <= GUN_SHIELD_HALF_ARC_RAD
            })
    }
}

/// A box of cover near a defender: a sandbag line, a tank trap or a map prop.
struct LinearCover {
    x: f32,
    z: f32,
    tx: f32,
    tz: f32,
    nx: f32,
    nz: f32,
    half_len: f32,
    half_depth: f32,
    /// A man this near its centre line is behind it (m).
    band: f32,
    /// How far past the box its cover cells reach (m).
    halo: f32,
    /// Retail `is_cover_directional`; without it the cover is all round.
    directional: bool,
    level: CoverLevel,
}

impl LinearCover {
    fn of_prop(o: &poz2_map::CoverObject, cell_reach: f32) -> Self {
        Self {
            x: o.x,
            z: o.z,
            tx: o.tangent_x,
            tz: o.tangent_z,
            nx: o.normal_x,
            nz: o.normal_z,
            half_len: o.half_len,
            half_depth: o.half_depth,
            band: o.half_depth + MAP_LINEAR_COVER_BAND_M,
            halo: o.halo_m + cell_reach,
            directional: o.directional,
            level: cover_from_u8(o.level),
        }
    }

    /// `(along, across)` of a world point from the middle of the box.
    fn local(&self, (x, z): (f32, f32)) -> (f32, f32) {
        let (dx, dz) = (x - self.x, z - self.z);
        (dx * self.tx + dz * self.tz, dx * self.nx + dz * self.nz)
    }

    /// Whether it shelters a man at `man` from a shooter at `shooter`: retail asks if the line
    /// between them meets the box. The box is as long here as the places beside it.
    fn shelters(&self, man: (f32, f32), shooter: (f32, f32)) -> bool {
        let half_len = self.half_len + LINE_END_SLACK_M;
        !self.directional
            || segment_hits_box(
                self.local(man),
                self.local(shooter),
                half_len,
                self.half_depth,
            )
    }

    fn crossed(&self, a: (f32, f32), b: (f32, f32)) -> bool {
        segment_hits_box(self.local(a), self.local(b), self.half_len, self.half_depth)
    }

    /// Whether `next` carries this piece of wall on: it runs much the same way, and one of them
    /// ends where the other is.
    fn joins(&self, next: &LinearCover) -> bool {
        let ends_at = |a: &LinearCover, b: &LinearCover| {
            [a.half_len, -a.half_len].into_iter().any(|d| {
                let (along, across) = b.local((a.x + a.tx * d, a.z + a.tz * d));
                along.abs() <= b.half_len + MERGE_GAP_M
                    && across.abs() <= b.half_depth + MERGE_GAP_M
            })
        };
        self.runs_like(next) && (ends_at(self, next) || ends_at(next, self))
    }

    fn runs_like(&self, other: &LinearCover) -> bool {
        (self.tx * other.tx + self.tz * other.tz).abs() >= WALL_LINE_COS
    }

    /// The cover this piece of `walls` gives a man behind it against `shooter`, by itself or
    /// with the pieces that carry it on: the pieces of a long fence are one fence. Those count
    /// only for a shooter on its far side, so never for one behind the man or on his flank.
    fn covers(
        &self,
        walls: &[LinearCover],
        man: (f32, f32),
        shooter: (f32, f32),
    ) -> Option<CoverLevel> {
        if self.shelters(man, shooter) {
            return Some(self.level);
        }
        let (his, theirs) = (self.local(man).1, self.local(shooter).1);
        if his * theirs >= 0.0 || theirs.abs() <= self.half_depth {
            return None;
        }
        let (dx, dz) = (shooter.0 - man.0, shooter.1 - man.1);
        let near = WALL_LINE_REACH_M / dx.phypot(dz).max(WALL_LINE_REACH_M);
        let near = (man.0 + dx * near, man.1 + dz * near);
        let met = |l: &LinearCover| l.directional && self.runs_like(l) && l.crossed(man, near);
        if !walls.iter().any(met) {
            return None;
        }
        // Follow the wall from this piece to the ones the shot meets.
        let mut line: Vec<&LinearCover> = vec![self];
        let mut apart: Vec<&LinearCover> = walls
            .iter()
            .filter(|l| l.directional && self.runs_like(l))
            .collect();
        let mut at = 0;
        while at < line.len() {
            let piece = line[at];
            apart.retain(|l| {
                let joined = piece.joins(l);
                if joined {
                    line.push(l);
                }
                !joined
            });
            at += 1;
        }
        line.into_iter()
            .filter(|l| met(l))
            .map(|l| l.level)
            .reduce(cover_max)
    }

    /// Whether `man` is behind this cover, or up to `slack` metres outside that.
    fn holds(&self, man: (f32, f32), slack: f32) -> bool {
        let (along, across) = self.local(man);
        along.abs() <= self.half_len + LINEAR_COVER_END_PAD_M + slack
            && across.abs() <= self.band + slack
    }

    /// Whether the cover cell under `man` may be one this cover stamped.
    fn stamped_under(&self, man: (f32, f32)) -> bool {
        let (along, across) = self.local(man);
        along.abs() <= self.half_len + self.halo && across.abs() <= self.half_depth + self.halo
    }
}

impl SimWorld {
    /// Cover against a small-arms shot from `(attacker_x, attacker_z)`, worth nothing at
    /// point-blank range. A shot of a known weapon asks [`Self::cover_against_shot`].
    pub fn effective_cover_against(
        &self,
        defender: &Squad,
        attacker_x: f32,
        attacker_z: f32,
    ) -> (CoverLevel, bool) {
        self.cover_against_shot(defender, attacker_x, attacker_z, true)
    }

    /// Cover `defender` really has against a shot from `(attacker_x, attacker_z)`, plus the
    /// Negative (open road) flag.
    ///
    /// - Craters, slit trenches, broad area cover and props without a side (retail
    ///   `is_cover_directional` false: bushes, rubble) shelter from all 360 deg.
    /// - Everything else (sandbags, tank traps, map walls, fences) shelters a soldier only
    ///   while its box, or a piece that carries the same wall on, lies on the line between him
    ///   and the shooter.
    /// - A soldier on a cover cell that such cover stamped is judged by that cover. Grid cover
    ///   with one open side and no object near protects toward shooters on its covered side
    ///   (`dot > 0.2`); grid cover all round is area cover.
    /// - A shot through a bush or wire fence (`is_shoot_through`) meets its cover wherever the
    ///   squad stands.
    /// - A set-up gun's shield is Heavy cover from the front ([`Self::behind_gun_shield`]).
    /// - None of these helps within the game's point-blank range against a weapon with
    ///   `point_blank` (`WeaponStats::point_blank`). Negative ground hurts all the same.
    ///
    /// The best soldier decides, as for [`Squad::cover`], but a wall the squad straddles
    /// counts only for the side most of its men are on. Garrisoned, boarded and dug-in squads
    /// keep their own cover at any range; vehicles and retreating squads have none. Where no
    /// cover source lies under any soldier (a snap just outside a cover cell) the wall beside
    /// the squad decides, and failing that `defender.cover` within +-88 deg of `cover_facing`.
    pub fn cover_against_shot(
        &self,
        defender: &Squad,
        attacker_x: f32,
        attacker_z: f32,
        point_blank: bool,
    ) -> (CoverLevel, bool) {
        if defender.garrisoned_in.is_some() || defender.boarded_in.is_some() {
            return (defender.cover, defender.negative_cover);
        }
        // A squad seated in a US Forces fighting position has its Heavy cover all round
        // (`obj_cover_ext` `tp_garrison_cover`, Milestone 42).
        if self.in_fighting_position(defender.id) {
            return (CoverLevel::Heavy, false);
        }
        if defender.role.is_vehicle() || defender.retreating || defender.models == 0 {
            return (CoverLevel::Open, false);
        }
        if point_blank
            && dist_sq(defender.x, defender.z, attacker_x, attacker_z)
                <= self.stats.tuning.point_blank_range_m.powi(2)
            && !self.in_dug_trench(defender)
        {
            return (CoverLevel::Open, defender.negative_cover);
        }
        if self.behind_gun_shield(defender, attacker_x, attacker_z) {
            return (CoverLevel::Heavy, false);
        }
        if let Some(level) = self.staged_cover(defender) {
            return (level, false);
        }
        let shooter = (attacker_x, attacker_z);
        let (pw, ph) = (self.playable_width, self.playable_height);
        // A man may stand this far from the middle of the cover cell under him (m).
        let cell_reach = {
            let grid = &self.map.cover;
            (pw / grid.width.max(1) as f32).phypot(ph / grid.height.max(1) as f32) * 0.5
        };
        let mut linear: Vec<LinearCover> = Vec::new();
        let mut area_defenses: Vec<(f32, f32)> = Vec::new();
        let scan2 = COVER_SCAN_RADIUS_M * COVER_SCAN_RADIUS_M;
        for d in &self.field_defenses {
            if d.destroyed || d.build_progress < 0.999 {
                continue;
            }
            if dist_sq(d.x, d.z, defender.x, defender.z) > scan2 {
                continue;
            }
            match d.kind {
                FieldDefenseKind::Sandbags => {
                    let (tx, tz) = protocol::defense_axis(d.yaw);
                    let (nx, nz) = protocol::defense_normal(d.yaw);
                    linear.push(LinearCover {
                        x: d.x,
                        z: d.z,
                        tx,
                        tz,
                        nx,
                        nz,
                        half_len: self.sandbag_half_len(d.id),
                        half_depth: self.sandbag_half_depth(d.id),
                        band: SANDBAG_COVER_BAND_M,
                        // Built cover stamps every cell it touches, not only those whose
                        // middle it reaches.
                        halo: SANDBAG_COVER_REACH_M + 2.0 * cell_reach,
                        directional: true,
                        level: CoverLevel::Heavy,
                    });
                }
                FieldDefenseKind::TankTrap => {
                    let trap = self.built_defense_box(d);
                    linear.push(LinearCover {
                        x: d.x,
                        z: d.z,
                        tx: trap.ax,
                        tz: trap.az,
                        nx: -trap.az,
                        nz: trap.ax,
                        half_len: trap.half_len,
                        half_depth: trap.half_width,
                        band: AREA_DEFENSE_RADIUS_M,
                        halo: AREA_DEFENSE_RADIUS_M - trap.half_len + 2.0 * cell_reach,
                        directional: true,
                        level: CoverLevel::Heavy,
                    });
                }
                FieldDefenseKind::SlitTrench => area_defenses.push((d.x, d.z)),
                _ => {}
            }
        }
        // The best bush or wire fence the shot goes through on its way.
        let mut through = CoverLevel::Open;
        for o in self.map.cover.objects.iter().filter(|o| o.level > 0) {
            if o.shoot_through
                && LinearCover::of_prop(o, 0.0).crossed((defender.x, defender.z), shooter)
            {
                through = cover_max(through, cover_from_u8(o.level));
            }
            let reach = COVER_SCAN_RADIUS_M + o.half_len;
            if dist_sq(o.x, o.z, defender.x, defender.z) <= reach * reach {
                linear.push(LinearCover::of_prop(o, cell_reach));
            }
        }

        let n = defender.models as usize;
        let mut positions: Vec<(f32, f32)> = defender
            .slot_offsets
            .iter()
            .take(n)
            .map(|&(ox, oz)| (defender.x + ox, defender.z + oz))
            .collect();
        if positions.is_empty() {
            positions.push((defender.x, defender.z));
        }

        let grid_level = |x: f32, z: f32| self.map.cover.cover_at_world(x, z, pw, ph);
        let mut found = false;
        let mut best = CoverLevel::Open;
        // Men a wall or hull stands in front of, men it does not, and the best such cover.
        let (mut sheltered, mut turned, mut wall) = (0u32, 0u32, CoverLevel::Open);
        for &(px, pz) in &positions {
            // Omnidirectional: craters, slit trenches.
            for c in &self.craters {
                if dist_sq(px, pz, c.x, c.z) <= c.radius * c.radius {
                    found = true;
                    let lvl = if c.heavy_cover {
                        CoverLevel::Heavy
                    } else {
                        CoverLevel::Light
                    };
                    best = cover_max(best, lvl);
                }
            }
            if area_defenses.iter().any(|&(x, z)| {
                dist_sq(px, pz, x, z) <= AREA_DEFENSE_RADIUS_M * AREA_DEFENSE_RADIUS_M
            }) {
                found = true;
                best = CoverLevel::Heavy;
            }
            // Directional: a tank wreck's hull between the shooter and the soldier
            // (Milestone 44).
            if let Some(shelters) = self.m44_wreck_shelter(px, pz, attacker_x, attacker_z) {
                found = true;
                if shelters {
                    sheltered += 1;
                    wall = cover_max(wall, CoverLevel::Heavy);
                } else {
                    turned += 1;
                }
                continue;
            }
            // Directional: sandbags, tank traps, walls, fences, hedges.
            let mut judge = |by: &dyn Fn(&LinearCover) -> bool| {
                let mut verdict = None;
                for l in linear.iter().filter(|l| by(l)) {
                    let cover = l.covers(&linear, (px, pz), shooter);
                    if let Some(level) = cover {
                        wall = cover_max(wall, level);
                    }
                    verdict = Some(verdict.unwrap_or(false) || cover.is_some());
                }
                verdict
            };
            // On a cover cell with no cover at hand, it is that of the wall whose cell it is:
            // the cells round a wall reach farther than the men behind it stand.
            let g = grid_level(px, pz);
            let on_cover = g == 1 || g == 2;
            let verdict = judge(&|l| l.holds((px, pz), 0.0))
                .or_else(|| judge(&|l| on_cover && l.stamped_under((px, pz))));
            if let Some(behind) = verdict {
                found = true;
                if behind {
                    sheltered += 1;
                } else {
                    turned += 1;
                }
                continue;
            }
            // Painted ground: area cover, unless one side is open.
            if !on_cover {
                continue;
            }
            found = true;
            let lvl = cover_from_u8(g);
            let (mut sx, mut sz, mut covered) = (0.0f32, 0.0f32, 0u32);
            for k in 0..8 {
                let ang = k as f32 * std::f32::consts::FRAC_PI_4;
                let (dx, dz) = (ang.psin(), ang.pcos());
                let q = grid_level(px + dx * AREA_PROBE_RADIUS_M, pz + dz * AREA_PROBE_RADIUS_M);
                if q == 1 || q == 2 {
                    sx += dx;
                    sz += dz;
                    covered += 1;
                }
            }
            let mag = (sx * sx + sz * sz).sqrt();
            if covered >= 7 || mag < 1.2 {
                best = cover_max(best, lvl);
            } else {
                let (dx, dz) = (attacker_x - px, attacker_z - pz);
                let len = (dx * dx + dz * dz).sqrt().max(1e-3);
                if (sx * dx + sz * dz) / (mag * len) > AREA_COVER_DIRECTION_DOT {
                    best = cover_max(best, lvl);
                }
            }
        }

        if sheltered >= turned {
            best = cover_max(best, wall);
        }
        best = cover_max(best, through);

        if !found {
            // The cover it snapped to lies a step off: its own side of that wall decides, not
            // the way the men happen to look (they turn to whoever shoots at them).
            let beside: Vec<bool> = linear
                .iter()
                .filter(|l| l.holds((defender.x, defender.z), NEAR_COVER_SLACK_M))
                .map(|l| {
                    l.covers(&linear, (defender.x, defender.z), shooter)
                        .is_some()
                })
                .collect();
            let protects = match defender.cover_facing {
                _ if !beside.is_empty() => beside.contains(&true),
                Some(face) => {
                    let incoming = (attacker_x - defender.x).patan2(attacker_z - defender.z);
                    wrap_angle(incoming - face).abs() <= 1.54
                }
                None => true,
            };
            let level = if protects {
                cover_max(defender.cover, through)
            } else {
                through
            };
            return (level, level == CoverLevel::Open && defender.negative_cover);
        }
        let negative = best == CoverLevel::Open
            && (defender.negative_cover
                || positions.iter().any(|&(x, z)| self.negative_cover_at(x, z)));
        (best, negative)
    }

    /// Whether a finished slit trench is under any of `sq`'s men: a hold in the ground, not a
    /// thing to crouch behind, so it shelters at point-blank range too.
    pub(crate) fn in_dug_trench(&self, sq: &Squad) -> bool {
        self.field_defenses.iter().any(|d| {
            d.kind == FieldDefenseKind::SlitTrench
                && !d.destroyed
                && d.build_progress >= 0.999
                && (0..sq.model_hps.len().max(1)).any(|i| {
                    let (x, z) = if i < sq.model_hps.len() {
                        crate::model_world_pos(sq, i)
                    } else {
                        (sq.x, sq.z)
                    };
                    dist_sq(x, z, d.x, d.z) <= AREA_DEFENSE_RADIUS_M * AREA_DEFENSE_RADIUS_M
                })
        })
    }

    /// Per-model destinations a [`crate::SimCommand::Move`] of `squad_id` to
    /// `(dest_x, dest_z)` would give, from the same cover-hugging / open-ground formation
    /// solve the order runs: `(x, z, cover level, on negative road cover)` for each living
    /// soldier. The HUD paints them green (Heavy), yellow (Light), white (Open) or red
    /// (Open on a road) while the player right-click-drags. `facing_yaw` is a dragged
    /// facing; `None` faces along the path as the order does. Vehicles get one point.
    pub fn preview_formation_cover_slots(
        &self,
        squad_id: SquadId,
        dest_x: f32,
        dest_z: f32,
        facing_yaw: Option<f32>,
    ) -> Vec<(f32, f32, CoverLevel, bool)> {
        let Some(sq) = self.squads.get(&squad_id).filter(|s| s.models > 0) else {
            return Vec::new();
        };
        // The same clamp the command gate applies to a Move.
        let (x, z) = self.clamp_to_playable(dest_x, dest_z);
        if sq.role.is_vehicle() {
            return vec![(x, z, CoverLevel::Open, false)];
        }
        let yaw = facing_yaw.unwrap_or_else(|| {
            let (dx, dz) = (x - sq.x, z - sq.z);
            if dx * dx + dz * dz > 0.1 {
                dx.patan2(dz)
            } else {
                sq.facing_yaw
            }
        });
        self.preview_formation(x, z, yaw, facing_yaw.is_some(), sq.max_models as usize)
            .into_iter()
            .take(sq.models as usize)
            .map(|s| {
                let level = cover_from_u8(s.level);
                let negative = level == CoverLevel::Open && self.negative_cover_at(s.x, s.z);
                (s.x, s.z, level, negative)
            })
            .collect()
    }
}
