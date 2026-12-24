//! Milestone 68 lane A (BUG-250 .. BUG-270): JD's 2026-12-14 playtest, sim, map and AI side.
//!
//! Every number here was read from the live retail archive (`AttribArchive.sga`, patch
//! 4.0.24336.0) or the retail art archive; the doc comment of each constant names its source.
//!
//! - BUG-254 / BUG-260 / BUG-265: towed AT guns lift their trails before they move or pivot
//!   their carriage, and drop them again before they fire ([`at_gun_trail_secs`]). While set
//!   up the carriage stays put and only the barrel traverses inside the retail cone
//!   ([`AT_GUN_RETAIL`]); [`crate::Squad::at_gun_motion_state`] tells the renderer which.
//! - BUG-267: shot-blocking props and wall pieces stop direct fire; the PaK 43
//!   (`ignore_shot_blocking`) fires straight through them ([`ignores_shot_blocking`]).

use serde::{Deserialize, Serialize};

use crate::{SIM_DT, SimWorld, Squad, SquadRole, wrap_angle};

// ---------------------------------------------------------------------------------------
// BUG-254 / BUG-260 / BUG-265: towed AT guns
// ---------------------------------------------------------------------------------------

/// Retail `data/art/armies/common/vehicles/antitank_guns/antitank_guns.rga`
/// `unhitch\positioning\transitions\ready_setup_trans` (s): the crew lifts the trails off the
/// ground before the carriage moves or pivots. Every AT gun model that hangs this animation
/// set (`antitank_75mm_pak40`, `m1_57mm_antitank_gun` and the 6-pounder that shares it,
/// `antitank_45mm_m1942`, `artillery_76mm_zis3`) plays it. The guns' `weapon_bag/teardown/
/// duration` is 0: retail times the trail lift by this animation, not by the weapon.
pub const AT_GUN_TRAIL_LIFT_SECS: f32 = 1.3;
/// Same set, `unhitch\positioning\transitions\setup_ready_trans` (s): the trails drop and the
/// gun braces before it can fire (`weapon_bag/setup/duration` 0).
pub const AT_GUN_TRAIL_DROP_SECS: f32 = 1.5;
/// `antitank_guns_big.rga` `pickup` (s): the PaK 43's crew lifts its cruciform trails.
pub const PAK43_TRAIL_LIFT_SECS: f32 = 2.033;
/// `antitank_guns_big.rga` `drop` (s).
pub const PAK43_TRAIL_DROP_SECS: f32 = 2.033;
/// A set-up gun turns its carriage only for a facing change larger than this (rad); a
/// smaller one is laid by the barrel alone.
pub const AT_GUN_CARRIAGE_EPS_RAD: f32 = 0.02;

/// One towed gun's live retail numbers: the gun entity's `moving_ext` and its main
/// weapon's `weapon_bag`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AtGunRetail {
    /// Display name.
    pub name: &'static str,
    /// Substrings of the squad's retail `sbps` stem that select this gun.
    pub keys: &'static [&'static str],
    /// `ebps` gun entity.
    pub ebps: &'static str,
    /// Main weapon `weapon` blueprint.
    pub weapon: &'static str,
    /// `moving_ext/speed_max` (m/s).
    pub speed: f32,
    /// `moving_ext/acceleration`, `deceleration` (m/s²); -1 is the engine default.
    pub acceleration: f32,
    pub deceleration: f32,
    /// `moving_ext/rotation_rate` (deg/s): the carriage pivot.
    pub rotation_rate: f32,
    /// `weapon_bag/tracking/normal/speed_horizontal` (deg/s): the barrel traverse.
    pub traverse_speed: f32,
    /// `tracking/normal/max_right` (= -`max_left`, deg): half the firing cone.
    pub cone_half_deg: f32,
    /// `weapon_bag/range/max`, `min` (m).
    pub range_max: f32,
    pub range_min: f32,
    /// Seconds to drop the trails and brace (setup) and to lift them (teardown).
    pub setup_secs: f32,
    pub teardown_secs: f32,
    /// `weapon_bag/behaviour/ignore_shot_blocking`.
    pub ignores_shot_blocking: bool,
}

/// Every towed AT gun of the five armies, as `AttribArchive.sga` 4.0.24336.0 authors it.
pub const AT_GUN_RETAIL: [AtGunRetail; 7] = [
    AtGunRetail {
        name: "PaK 40 75 mm",
        keys: &["pak40", "pak_40"],
        ebps: "pak40_75mm_at_gun_mp",
        weapon: "75mm_pak_40_mp",
        speed: 3.6,
        acceleration: 3.0,
        deceleration: 4.0,
        rotation_rate: 75.0,
        traverse_speed: 14.0,
        cone_half_deg: 30.0,
        range_max: 60.0,
        range_min: 0.0,
        setup_secs: AT_GUN_TRAIL_DROP_SECS,
        teardown_secs: AT_GUN_TRAIL_LIFT_SECS,
        ignores_shot_blocking: false,
    },
    AtGunRetail {
        name: "M1 57 mm",
        keys: &["57mm"],
        ebps: "m1_57mm_antitank_gun_mp",
        weapon: "m1_57mm_at_gun__mp",
        speed: 3.6,
        acceleration: -1.0,
        deceleration: -1.0,
        rotation_rate: 75.0,
        traverse_speed: 18.0,
        cone_half_deg: 40.0,
        range_max: 60.0,
        range_min: 0.0,
        setup_secs: AT_GUN_TRAIL_DROP_SECS,
        teardown_secs: AT_GUN_TRAIL_LIFT_SECS,
        ignores_shot_blocking: false,
    },
    AtGunRetail {
        name: "QF 6-pounder",
        keys: &["6_pounder", "6-pounder", "6pounder", "6lb"],
        ebps: "brit_6_pounder_at_gun_mp",
        weapon: "brit_6_pounder_at_gun_mp",
        speed: 3.6,
        acceleration: 3.0,
        deceleration: 4.0,
        rotation_rate: 75.0,
        traverse_speed: 12.0,
        cone_half_deg: 30.0,
        range_max: 60.0,
        range_min: 0.0,
        setup_secs: AT_GUN_TRAIL_DROP_SECS,
        teardown_secs: AT_GUN_TRAIL_LIFT_SECS,
        ignores_shot_blocking: false,
    },
    AtGunRetail {
        name: "M-42 45 mm",
        keys: &["45mm", "53-k", "53k"],
        ebps: "m1937_53-k_45mm_at_gun_mp",
        weapon: "53k_45mm_m1937_at_gun_mp",
        speed: 3.6,
        acceleration: -1.0,
        deceleration: -1.0,
        rotation_rate: 135.0,
        traverse_speed: 20.0,
        cone_half_deg: 40.0,
        range_max: 60.0,
        range_min: 0.0,
        setup_secs: AT_GUN_TRAIL_DROP_SECS,
        teardown_secs: AT_GUN_TRAIL_LIFT_SECS,
        ignores_shot_blocking: false,
    },
    AtGunRetail {
        name: "ZiS-3 76 mm",
        keys: &["zis"],
        ebps: "m1942_76mm_divisional_gun_zis-3_mp",
        weapon: "zis3_76mm_m1942__at_gun_mp",
        speed: 3.6,
        acceleration: -1.0,
        deceleration: -1.0,
        rotation_rate: 75.0,
        traverse_speed: 12.0,
        cone_half_deg: 30.0,
        range_max: 60.0,
        range_min: 0.0,
        setup_secs: AT_GUN_TRAIL_DROP_SECS,
        teardown_secs: AT_GUN_TRAIL_LIFT_SECS,
        ignores_shot_blocking: false,
    },
    AtGunRetail {
        name: "Raketenwerfer 43",
        keys: &["raketenwerfer", "puppchen"],
        ebps: "raketenwerfer43_88mm_puppchen_antitank_gun_mp",
        weapon: "raketenwerfer43_88mm_wg_mp",
        speed: 3.6,
        acceleration: 2.5,
        deceleration: 3.5,
        rotation_rate: 75.0,
        traverse_speed: 12.0,
        cone_half_deg: 35.0,
        range_max: 55.0,
        range_min: 0.0,
        // No trails: `weapon_bag/setup/duration` 0.75, teardown 0 (it runs off at once).
        setup_secs: 0.75,
        teardown_secs: 0.0,
        ignores_shot_blocking: false,
    },
    AtGunRetail {
        name: "PaK 43 88 mm",
        keys: &["pak43", "pak_43"],
        ebps: "pak43_88mm_at_gun_mp",
        weapon: "pak43_88mm_atg_mp",
        // `speed_max` 0: an emplacement that only pivots.
        speed: 0.0,
        acceleration: 1.875,
        deceleration: 5.5,
        rotation_rate: 20.0,
        traverse_speed: 25.0,
        cone_half_deg: 20.0,
        range_max: 80.0,
        range_min: 5.0,
        setup_secs: PAK43_TRAIL_DROP_SECS,
        teardown_secs: PAK43_TRAIL_LIFT_SECS,
        ignores_shot_blocking: true,
    },
];

/// The retail row of the towed gun a squad of retail stem `stem` serves.
pub fn at_gun_retail(stem: &str) -> Option<&'static AtGunRetail> {
    let s = stem.to_ascii_lowercase();
    if s.is_empty() {
        return None;
    }
    // PaK 43 before PaK 40 is moot (distinct keys), Raketenwerfer before nothing.
    AT_GUN_RETAIL
        .iter()
        .find(|g| g.keys.iter().any(|k| s.contains(k)))
}

/// The retail row of `sq`'s gun when it is an AT gun squad (a default AT gun squad with no
/// known stem counts as a PaK 40-class towed gun).
pub fn squad_at_gun_retail(sq: &Squad) -> Option<&'static AtGunRetail> {
    if sq.role != SquadRole::AtGun {
        return None;
    }
    at_gun_retail(&sq.retail_squad)
        .or_else(|| at_gun_retail(&sq.weapon.weapon_stem))
        .or_else(|| at_gun_retail(&sq.display_name.replace(' ', "")))
        .or(Some(&AT_GUN_RETAIL[0]))
}

/// `(setup, teardown)` seconds of an AT gun squad: drop and lift its trails.
pub fn at_gun_trail_secs(sq: &Squad) -> Option<(f32, f32)> {
    squad_at_gun_retail(sq).map(|g| (g.setup_secs, g.teardown_secs))
}

/// Half the firing cone (deg) of an AT gun squad (`tracking/normal/max_right`).
pub fn at_gun_cone_half_deg(sq: &Squad) -> Option<f32> {
    squad_at_gun_retail(sq).map(|g| g.cone_half_deg)
}

/// Barrel traverse (deg/s) of an AT gun: the loaded weapon's `speed_horizontal`, else the
/// retail table.
pub fn at_gun_traverse_deg(sq: &Squad) -> f32 {
    if sq.weapon.traverse_deg_per_sec > 0.0 {
        sq.weapon.traverse_deg_per_sec
    } else {
        squad_at_gun_retail(sq).map_or(crate::m57::AT_GUN_DEFAULT_TRAVERSE_DEG, |g| {
            g.traverse_speed
        })
    }
}

/// Where a towed gun's trails are.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AtGunPhase {
    /// Trails down and braced: the carriage is fixed, only the barrel traverses.
    SetUp,
    /// The crew is lifting the trails (`teardown_progress` 0 .. 1).
    TearingDown,
    /// Trails up: the carriage moves or pivots.
    Mobile,
    /// The crew is dropping the trails (`setup_progress` 0 .. 1).
    SettingUp,
}

/// What the renderer needs to pose a towed AT gun ([`Squad::at_gun_motion_state`]).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct AtGunMotionState {
    pub phase: AtGunPhase,
    /// Carriage heading (rad, `atan2(dx, dz)`): the firing cone is anchored to it.
    pub carriage_yaw: f32,
    /// Barrel heading (rad): inside `carriage_yaw ± cone_half_angle_rad` while set up.
    pub barrel_yaw: f32,
    /// Half the retail firing cone (rad).
    pub cone_half_angle_rad: f32,
    /// The trails are off the ground (mobile, or more than half lifted or not yet half down).
    pub trails_lifted: bool,
    /// 0 = trails on the ground, 1 = trails fully lifted, blended through the transitions.
    pub trail_lift: f32,
    /// Trail drop / brace progress, 0 .. 1 (1 = set up).
    pub setup_progress: f32,
    /// Trail lift progress, 0 .. 1 (1 = lifted, or not tearing down).
    pub teardown_progress: f32,
    /// The carriage is turning to a new facing (trails up).
    pub carriage_pivoting: bool,
    /// Retail trail drop and lift times (s).
    pub setup_secs: f32,
    pub teardown_secs: f32,
}

impl Squad {
    /// BUG-254 / BUG-260 / BUG-265: the trails, carriage and barrel of a towed AT gun, for
    /// the renderer. `None` for every other squad.
    pub fn at_gun_motion_state(&self) -> Option<AtGunMotionState> {
        let g = squad_at_gun_retail(self)?;
        let teardown_secs = g.teardown_secs;
        let setup_secs = g.setup_secs;
        let moving = self.target_pos.is_some() || self.cur_speed > 0.05;
        let pivoting = !moving && self.desired_facing.is_some() && self.packup_timer_secs <= 0.0;
        let teardown_progress = if self.packup_timer_secs > 0.0 && teardown_secs > 0.0 {
            (1.0 - self.packup_timer_secs / teardown_secs.max(self.packup_timer_secs))
                .clamp(0.0, 1.0)
        } else {
            1.0
        };
        let setup = self.setup_progress.clamp(0.0, 1.0);
        let phase = if self.packup_timer_secs > 0.0 {
            AtGunPhase::TearingDown
        } else if setup >= 1.0 {
            AtGunPhase::SetUp
        } else if moving || pivoting || setup <= 0.0 {
            AtGunPhase::Mobile
        } else {
            AtGunPhase::SettingUp
        };
        let trail_lift = match phase {
            AtGunPhase::SetUp => 0.0,
            AtGunPhase::TearingDown => teardown_progress,
            AtGunPhase::Mobile => 1.0,
            AtGunPhase::SettingUp => 1.0 - setup,
        };
        Some(AtGunMotionState {
            phase,
            carriage_yaw: self.facing_yaw,
            barrel_yaw: self.turret_yaw,
            cone_half_angle_rad: g.cone_half_deg.to_radians(),
            trails_lifted: trail_lift >= 0.5,
            trail_lift,
            setup_progress: setup,
            teardown_progress,
            carriage_pivoting: pivoting,
            setup_secs,
            teardown_secs,
        })
    }
}

/// Lay a set-up AT gun's barrel toward `to_target_yaw` at its retail traverse, inside its
/// cone round the fixed carriage. Returns whether it points within the retail
/// `fire_cone_angle` of the target. The carriage never turns here.
pub fn traverse_at_gun_barrel(sq: &mut Squad, to_target_yaw: f32, half_arc: f32) -> bool {
    let rate = at_gun_traverse_deg(sq);
    let rel_want = wrap_angle(to_target_yaw - sq.facing_yaw).clamp(-half_arc, half_arc);
    let rel_now = wrap_angle(sq.turret_yaw - sq.facing_yaw).clamp(-half_arc, half_arc);
    let max_t = rate.to_radians() * SIM_DT;
    let rel_next = rel_now + (rel_want - rel_now).clamp(-max_t, max_t);
    sq.turret_yaw = wrap_angle(sq.facing_yaw + rel_next);
    wrap_angle(to_target_yaw - sq.turret_yaw).abs() <= crate::m57::AT_GUN_FIRE_CONE_DEG.to_radians()
}

/// Whether a towed gun asked to face `yaw_delta` (rad) off its carriage must lift its trails
/// first: they are (partly) down and the turn is more than [`AT_GUN_CARRIAGE_EPS_RAD`].
pub fn at_gun_must_lift_trails_to_pivot(sq: &Squad, yaw_delta: f32) -> bool {
    sq.role == SquadRole::AtGun
        && sq.setup_progress > 0.0
        && sq.packup_timer_secs <= 0.0
        && yaw_delta.abs() > AT_GUN_CARRIAGE_EPS_RAD
}

/// While the trails come up the barrel swings back over them at its traverse rate.
pub fn center_at_gun_barrel(sq: &mut Squad) {
    if sq.role != SquadRole::AtGun {
        return;
    }
    let rel = wrap_angle(sq.turret_yaw - sq.facing_yaw);
    let max_t = at_gun_traverse_deg(sq).to_radians() * SIM_DT;
    sq.turret_yaw = wrap_angle(sq.facing_yaw + rel - rel.clamp(-max_t, max_t));
}

// ---------------------------------------------------------------------------------------
// BUG-267: shot blockers
// ---------------------------------------------------------------------------------------

/// Whether `sq`'s gun fires through shot-blocking props, walls and hedgerows: retail
/// `weapon_bag/behaviour/ignore_shot_blocking`, true only for the PaK 43
/// (`pak43_88mm_atg_mp`) among direct-fire guns. Kept on purpose (JD): the PaK 43 shoots
/// through hedgerows and buildings in range.
pub fn ignores_shot_blocking(sq: &Squad) -> bool {
    let w = sq.weapon.weapon_stem.to_ascii_lowercase();
    w.starts_with("pak43") || squad_at_gun_retail(sq).is_some_and(|g| g.ignores_shot_blocking)
}

/// One placed prop or wall piece that stops shots (`line_of_sight_ext/is_shot_blocking`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ShotBlocker {
    pub entity_id: u32,
    pub x: f32,
    pub z: f32,
    pub tangent_x: f32,
    pub tangent_z: f32,
    pub half_len: f32,
    pub half_depth: f32,
}

impl ShotBlocker {
    /// Whether the segment `(x0, z0) -> (x1, z1)` passes through the box. A shooter or
    /// target standing inside the box itself is not blocked by it.
    pub fn crosses(&self, x0: f32, z0: f32, x1: f32, z1: f32) -> bool {
        // Broad phase: the box's bounding circle against the segment's bounding box.
        let r = self.half_len.hypot(self.half_depth);
        if self.x + r < x0.min(x1)
            || self.x - r > x0.max(x1)
            || self.z + r < z0.min(z1)
            || self.z - r > z0.max(z1)
        {
            return false;
        }
        let local = |x: f32, z: f32| {
            let (dx, dz) = (x - self.x, z - self.z);
            (
                dx * self.tangent_x + dz * self.tangent_z,
                -dx * self.tangent_z + dz * self.tangent_x,
            )
        };
        let (a0, c0) = local(x0, z0);
        let (a1, c1) = local(x1, z1);
        let inside = |a: f32, c: f32| a.abs() <= self.half_len && c.abs() <= self.half_depth;
        if inside(a0, c0) || inside(a1, c1) {
            return false;
        }
        // Slab test in the box frame.
        let (mut t0, mut t1) = (0.0f32, 1.0f32);
        for (p, d, h) in [(a0, a1 - a0, self.half_len), (c0, c1 - c0, self.half_depth)] {
            if d.abs() < 1e-6 {
                if p.abs() > h {
                    return false;
                }
                continue;
            }
            let (mut ta, mut tb) = ((-h - p) / d, (h - p) / d);
            if ta > tb {
                std::mem::swap(&mut ta, &mut tb);
            }
            t0 = t0.max(ta);
            t1 = t1.min(tb);
            if t0 > t1 {
                return false;
            }
        }
        true
    }
}

/// Retail `pak43_88mm_atg_mp` `range/max` (m).
pub const PAK43_RANGE_MAX_M: f32 = 80.0;
/// Retail `pak43_88mm_atg_mp` `range/min` (m).
pub const PAK43_RANGE_MIN_M: f32 = 5.0;

/// Cached shot blockers of the map, rebuilt when the map or its destroyed props change.
#[derive(Debug, Clone, Default)]
pub(crate) struct ShotBlockCache {
    blockers: Vec<ShotBlocker>,
    fingerprint: Option<(usize, usize, usize)>,
}

/// Whether a wall piece's stem marks it shot-blocking (`1x3_sight_shot_blocking_*`).
fn wall_stem_blocks_shots(stem: &str) -> bool {
    stem.contains("shot_block")
}

impl SimWorld {
    fn shot_block_fingerprint(&self) -> (usize, usize, usize) {
        (
            std::sync::Arc::as_ptr(&self.map) as usize,
            self.map.placed_entities.len(),
            self.destroyed_props.len(),
        )
    }

    fn build_shot_blockers(&self) -> Vec<ShotBlocker> {
        let mut out = Vec::new();
        for ent in &self.map.placed_entities {
            if self.destroyed_props.contains(&ent.id) {
                continue;
            }
            let prop = match poz2_map::standing_solid_prop(&ent.ebp_name) {
                Some(p) if p.shot_blocking => Some(p),
                Some(_) => None,
                None => poz2_map::retail_wall_prop(&ent.ebp_name)
                    .filter(|w| wall_stem_blocks_shots(w.stem))
                    .map(|w| poz2_map::RetailSolidProp {
                        stem: w.stem,
                        half_x: w.half_len,
                        half_z: w.half_depth,
                        off_x: 0.0,
                        off_z: 0.0,
                        half_height: w.half_height,
                        tier: poz2_map::CrushTier::Uncrushable,
                        hp: 0.0,
                        shot_blocking: true,
                        sight_blocking: true,
                    }),
            };
            let Some(prop) = prop else { continue };
            let f = prop.footprint(ent);
            out.push(ShotBlocker {
                entity_id: ent.id,
                x: f.x,
                z: f.z,
                tangent_x: f.tangent_x,
                tangent_z: f.tangent_z,
                half_len: f.half_len,
                half_depth: f.half_depth,
            });
        }
        out
    }

    /// Rebuild the shot-blocker cache when the map or its destroyed props changed (once a
    /// tick, beside the hedgerow sight cache).
    pub(crate) fn refresh_shot_block_cache(&mut self) {
        let fp = self.shot_block_fingerprint();
        if self.m68_shot_blocks.fingerprint == Some(fp) {
            return;
        }
        let blockers = self.build_shot_blockers();
        self.m68_shot_blocks = ShotBlockCache {
            blockers,
            fingerprint: Some(fp),
        };
    }

    /// The intact shot-blocking props and wall pieces of the map.
    pub fn shot_blockers(&self) -> Vec<ShotBlocker> {
        if self.m68_shot_blocks.fingerprint == Some(self.shot_block_fingerprint()) {
            return self.m68_shot_blocks.blockers.clone();
        }
        self.build_shot_blockers()
    }

    /// BUG-267: whether an intact shot-blocking prop or wall piece
    /// (`movement_blocker_shot_block_only`, `movement_blocker_sight_shot_block`,
    /// `1x3_sight_shot_blocking_*`, ...) stands between `(x0, z0)` and `(x1, z1)`.
    pub fn shot_blocker_between(&self, x0: f32, z0: f32, x1: f32, z1: f32) -> bool {
        if self.m68_shot_blocks.fingerprint == Some(self.shot_block_fingerprint()) {
            return self
                .m68_shot_blocks
                .blockers
                .iter()
                .any(|b| b.crosses(x0, z0, x1, z1));
        }
        self.build_shot_blockers()
            .iter()
            .any(|b| b.crosses(x0, z0, x1, z1))
    }
}

// ---------------------------------------------------------------------------------------
// BUG-259 / BUG-264: Pathfinder radio beacons
// ---------------------------------------------------------------------------------------

/// Retail `abilities/aef/.../pathfinder_plant_beacon` `requirements/required_not` on
/// `required_structure airborne_beacon_mp`, `count 3`: an army holds at most three beacons
/// (building or working) at once.
pub const MAX_BEACONS_PER_PLAYER: usize = 3;
/// The refusal a fourth beacon order shows.
pub const BEACON_LIMIT_MESSAGE: &str = "Beacon limit reached (3/3)";
/// Seconds between a scuttle order and the beacon's removal; a cancel inside the window
/// keeps it. Retail `airborne_beacon_mp` carries `ui_can_scuttle` and a 5 s
/// `combat_reset`; the scuttle countdown runs that long.
pub const BEACON_SCUTTLE_SECS: f32 = 5.0;

/// Milestone 68 saved state.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct M68State {
    /// Beacon id -> seconds left until a scuttle order removes it.
    #[serde(default)]
    pub beacon_scuttles: std::collections::BTreeMap<u32, f32>,
    /// The last beacon order refused at the cap: (player, tick).
    #[serde(default)]
    pub last_beacon_refusal: Option<(crate::PlayerId, u64)>,
}

impl SimWorld {
    /// Beacons `player_id` holds, building or working.
    pub fn beacon_count(&self, player_id: crate::PlayerId) -> usize {
        self.radio_beacons
            .iter()
            .filter(|b| b.owner == player_id && b.hp > 0.0)
            .count()
    }

    /// Whether `player_id` is at [`MAX_BEACONS_PER_PLAYER`].
    pub fn beacon_limit_reached(&self, player_id: crate::PlayerId) -> bool {
        self.beacon_count(player_id) >= MAX_BEACONS_PER_PLAYER
    }

    /// Refuse a beacon order at the cap: a ticker over the squad and the saved refusal.
    /// Returns true when it refused.
    pub(crate) fn refuse_beacon_at_cap(
        &mut self,
        player_id: crate::PlayerId,
        squad_id: crate::SquadId,
    ) -> bool {
        if !self.beacon_limit_reached(player_id) {
            return false;
        }
        let pos = self.squads.get(&squad_id).map(|s| (s.x, s.z));
        if let Some((x, z)) = pos {
            self.push_ticker(x, z, BEACON_LIMIT_MESSAGE, crate::TickerKind::Critical);
        }
        self.m68.last_beacon_refusal = Some((player_id, self.tick));
        true
    }

    /// Start the scuttle countdown of `player_id`'s beacon `beacon_id`.
    pub(crate) fn scuttle_beacon(&mut self, player_id: crate::PlayerId, beacon_id: u32) {
        let owned = self
            .radio_beacons
            .iter()
            .any(|b| b.id == beacon_id && b.owner == player_id && b.hp > 0.0);
        if owned {
            self.m68
                .beacon_scuttles
                .entry(beacon_id)
                .or_insert(BEACON_SCUTTLE_SECS);
        }
    }

    /// Cancel a running scuttle countdown of `player_id`'s beacon `beacon_id`.
    pub(crate) fn cancel_scuttle_beacon(&mut self, player_id: crate::PlayerId, beacon_id: u32) {
        let owned = self
            .radio_beacons
            .iter()
            .any(|b| b.id == beacon_id && b.owner == player_id);
        if owned {
            self.m68.beacon_scuttles.remove(&beacon_id);
        }
    }

    /// Seconds left on beacon `beacon_id`'s scuttle countdown, if one runs.
    pub fn beacon_scuttle_remaining(&self, beacon_id: u32) -> Option<f32> {
        self.m68.beacon_scuttles.get(&beacon_id).copied()
    }

    /// Run the scuttle countdowns; a finished one removes its beacon and frees the slot.
    pub(crate) fn step_beacon_scuttles(&mut self) {
        if self.m68.beacon_scuttles.is_empty() {
            return;
        }
        let live: std::collections::BTreeSet<u32> = self
            .radio_beacons
            .iter()
            .filter(|b| b.hp > 0.0)
            .map(|b| b.id)
            .collect();
        self.m68.beacon_scuttles.retain(|id, _| live.contains(id));
        let mut done = Vec::new();
        for (&id, left) in self.m68.beacon_scuttles.iter_mut() {
            *left -= SIM_DT;
            if *left <= 1e-4 {
                done.push(id);
            }
        }
        for id in done {
            self.m68.beacon_scuttles.remove(&id);
            if let Some(pos) = self.radio_beacons.iter().position(|b| b.id == id) {
                let b = self.radio_beacons.remove(pos);
                self.push_ticker(
                    b.x,
                    b.z,
                    "RADIO BEACON SCUTTLED",
                    crate::TickerKind::Critical,
                );
            }
        }
    }

    /// Whether an enemy of beacon `b`'s team uncovers it: a soldier within the retail
    /// detection radius (15 m) or a working mine sweeper within its sweep radius (the
    /// beacon's camouflage is `tp_mine`).
    pub(crate) fn beacon_revealed_by_enemy(
        &self,
        b: &crate::retail_mechanics::RadioBeacon,
    ) -> bool {
        let r2 = crate::retail_mechanics::RADIO_BEACON_DETECTION_RADIUS_M.powi(2);
        let sweep =
            crate::MINE_SWEEP_RADIUS.max(crate::retail_mechanics::RADIO_BEACON_DETECTION_RADIUS_M);
        self.squads.values().any(|s| {
            s.team != b.team && s.models > 0 && s.boarded_in.is_none() && {
                let d2 = crate::dist_sq(s.x, s.z, b.x, b.z);
                d2 <= r2 || (s.has_minesweeper && d2 <= sweep * sweep)
            }
        })
    }

    /// BUG-264: whether beacon `beacon_id` is camouflaged (hidden from enemies) now. Retail
    /// `airborne_beacon_mp` `camouflage_ext` (`tp_mine`, detection radius 15 m): hidden until
    /// an enemy or a mine sweeper comes that close.
    pub fn is_beacon_camouflaged(&self, beacon_id: u32) -> bool {
        self.radio_beacons
            .iter()
            .find(|b| b.id == beacon_id)
            .is_some_and(|b| b.hp > 0.0 && !b.revealed && !self.beacon_revealed_by_enemy(b))
    }

    /// Whether beacon `beacon_id` shows for `team`: always for its own team, for enemies
    /// only while it is uncovered ([`Self::is_beacon_camouflaged`]).
    pub fn is_beacon_visible_to_team(&self, beacon_id: u32, team: crate::TeamId) -> bool {
        self.radio_beacons
            .iter()
            .find(|b| b.id == beacon_id)
            .is_some_and(|b| {
                b.hp > 0.0 && (b.team == team || !self.is_beacon_camouflaged(beacon_id))
            })
    }
}

// ---------------------------------------------------------------------------------------
// BUG-261: the AI fires its rocket artillery
// ---------------------------------------------------------------------------------------

/// Retail minimum range the AI keeps for a barrage (m): the Walking Stuka's
/// `walking_stuka_rocket_barrage_creeping_mp` refuses targets inside 20 m (m58 fire rule).
pub fn ai_barrage_min_range(role: SquadRole) -> f32 {
    if role == SquadRole::RocketArtillery {
        22.0
    } else {
        0.0
    }
}

impl SimWorld {
    /// BUG-261: whether `squad_id` is walking to, winding up or firing a barrage (plain or
    /// kit). Such a squad is not idle: an AI move order would cancel the barrage.
    pub fn is_squad_barraging(&self, squad_id: crate::SquadId) -> bool {
        self.squads
            .get(&squad_id)
            .is_some_and(|s| s.pending_barrage.is_some() || s.active_barrage.is_some())
            || self.m23.pending_kit_barrage.contains_key(&squad_id)
            || self.m23.barrages.iter().any(|b| b.squad_id == squad_id)
    }
}

// ---------------------------------------------------------------------------------------
// BUG-262: Pathfinder camouflage
// ---------------------------------------------------------------------------------------

/// Retail `pathfinder_in_cover_stationary_camouflage_mp`: no combat for this long (s).
pub const PATHFINDER_CAMO_OUT_OF_COMBAT_SECS: f32 = 4.0;

/// Whether `sq` is a Pathfinder squad on foot (the retail always-on cover camouflage).
pub fn pathfinder_camo_applies(sq: &Squad) -> bool {
    sq.role.is_infantry() && crate::retail_mechanics::is_pathfinder(sq)
}

/// Retail `pathfinder_in_cover_stationary_camouflage_mp` (and `_improved_mp`): camouflaged
/// while in light or heavy cover (`tp_light`, `tp_heavy`; a garrisoned building is not
/// among them), standing still and out of combat for 4 s. Enemies within the seer's
/// camouflage detection radius (10 m, `tp_global`) still see them.
pub fn pathfinder_camouflaged_now(sq: &Squad, tick: u64) -> bool {
    let stationary = sq.cur_speed < 0.25 && sq.target_pos.is_none();
    let in_cover = sq.garrisoned_in.is_none()
        && matches!(
            sq.cover,
            crate::CoverLevel::Light | crate::CoverLevel::Heavy
        );
    let quiet = (PATHFINDER_CAMO_OUT_OF_COMBAT_SECS * crate::SIM_TICK_HZ as f32) as u64;
    let out_of_combat = sq
        .last_combat_tick
        .is_none_or(|t| tick.saturating_sub(t) >= quiet);
    stationary && in_cover && out_of_combat
}

// ---------------------------------------------------------------------------------------
// BUG-253: cover behind tank traps
// ---------------------------------------------------------------------------------------

/// Nobody's slot lies closer than this to a tank trap's centre (m): the steel is there.
pub const TANK_TRAP_STAND_OFF_M: f32 = 0.9;
/// A squad within this of a finished tank trap (m) seats itself against the threat.
pub const TANK_TRAP_SEAT_RADIUS_M: f32 = 10.0;
/// Enemies this close (m) set the threat side.
pub const TANK_TRAP_THREAT_RANGE_M: f32 = 60.0;

impl SimWorld {
    /// BUG-253: the heading from idle squad `sq` to the nearest enemy its team sees within
    /// [`TANK_TRAP_THREAT_RANGE_M`], when a finished tank trap stands within
    /// [`TANK_TRAP_SEAT_RADIUS_M`]. The formation solver then puts the trap between the
    /// soldiers and that enemy.
    pub(crate) fn m68_tank_trap_threat_yaw(&self, sq: &Squad) -> Option<f32> {
        let r2 = TANK_TRAP_SEAT_RADIUS_M * TANK_TRAP_SEAT_RADIUS_M;
        let near_trap = self.field_defenses.iter().any(|d| {
            !d.destroyed
                && d.build_progress >= 0.999
                && d.kind == crate::FieldDefenseKind::TankTrap
                && crate::dist_sq(d.x, d.z, sq.x, sq.z) <= r2
        });
        if !near_trap {
            return None;
        }
        let t2 = TANK_TRAP_THREAT_RANGE_M * TANK_TRAP_THREAT_RANGE_M;
        self.squads
            .values()
            .filter(|e| e.team != sq.team && e.models > 0 && e.boarded_in.is_none())
            .map(|e| (crate::dist_sq(e.x, e.z, sq.x, sq.z), e))
            .filter(|(d2, _)| *d2 <= t2)
            .filter(|(_, e)| self.is_squad_visible_to_team(e.id, sq.team))
            .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.id.cmp(&b.1.id)))
            .map(|(_, e)| (e.x - sq.x).atan2(e.z - sq.z))
    }
}

// ---------------------------------------------------------------------------------------
// BUG-251: US Forces posts inside the base sandbag ring
// ---------------------------------------------------------------------------------------

/// Radius of the sandbag ring the renderer draws round a US Forces HQ (m).
pub const USF_BASE_RING_RADIUS_M: f32 = 17.0;
/// Clear ground the renderer keeps between a pad and the ring (m).
pub const USF_BASE_RING_CLEARANCE_M: f32 = 2.4;
/// The renderer's pad half size is the post's footprint radius times this.
pub const USF_PAD_HALF_FRACTION: f32 = 0.85;
/// Clear ground between two US Forces base footprints (m): a soldier walks between them.
pub const USF_PAD_GAP_M: f32 = 1.0;
/// Footprint radius of the weapon rack pad (m): half the diagonal of its 3.6 x 3.0 m box.
pub const USF_WEAPON_RACK_RADIUS_M: f32 = 2.4;
/// Pad offsets `(side, forward)` from the HQ in its frame (forward looks out of the base).
///
/// BUG-522 (M85): each stands on the side of the yard where retail
/// `data/art/stamps/aefbasestamp.stamp` has it, as near its place there as the HQ allows,
/// which retail stands in the ring's left front corner and the sim in its middle. Retail
/// `(side, forward)` from the ring's middle: `armored_rifle_command_mp` (Lieutenant)
/// `(-3.8, -4.8)`, `company_weapons_pool_mp` (Captain) `(5.5, 3.0)`, `armor_command_mp`
/// (Major) `(5.6, -5.1)`, the BAR and bazooka racks `(-14.2, 4.3)` and `(-8.9, 11.9)`.
pub const USF_PLATOON_PAD: (f32, f32) = (-6.3, -8.0);
pub const USF_COMPANY_PAD: (f32, f32) = (7.58, 6.36);
pub const USF_BATTALION_PAD: (f32, f32) = (7.45, -6.95);
pub const USF_WEAPON_RACK_PAD: (f32, f32) = (-10.24, 7.17);

/// BUG-522 (M85): how far a US Forces structure is turned from the front of its base
/// (radians), as `aefbasestamp.stamp` has it; the rack halfway between its BAR and bazooka
/// racks, which stand side by side.
pub fn usf_pad_turn(kind: crate::m22::BaseModuleKind) -> f32 {
    use crate::m22::BaseModuleKind as K;
    let degrees: f32 = match kind {
        K::UsfPlatoonPost => -41.3,
        K::UsfCompanyPost => -89.7,
        K::UsfBattalionPost => 3.7,
        K::UsfWeaponRack => -54.7,
        _ => 0.0,
    };
    degrees.to_radians()
}

/// Radius of the inner fallback pads round the HQ (m).
pub const USF_INNER_PAD_RADIUS_M: f32 = 10.2;

/// Footprint radius (m) of a US Forces base module.
pub fn usf_module_radius(kind: crate::m22::BaseModuleKind) -> f32 {
    kind.building()
        .map_or(USF_WEAPON_RACK_RADIUS_M, crate::building_obstacle_radius)
}

/// Inner-ring fallback pads `(side, forward)`, every 30 degrees from the HQ's right.
pub fn usf_inner_pad_alternates() -> impl Iterator<Item = (f32, f32)> {
    (0..12).map(|k| {
        let a = k as f32 * std::f32::consts::PI / 6.0;
        (
            USF_INNER_PAD_RADIUS_M * a.cos(),
            USF_INNER_PAD_RADIUS_M * a.sin(),
        )
    })
}

/// Whether a pad of footprint radius `radius` centred `d` m from the HQ sits inside the ring
/// with the renderer's clearance.
pub fn usf_pad_inside_ring(d: f32, radius: f32) -> bool {
    d + radius * USF_PAD_HALF_FRACTION + USF_BASE_RING_CLEARANCE_M <= USF_BASE_RING_RADIUS_M + 1e-3
}

impl SimWorld {
    /// BUG-251: whether a US Forces post or rack of footprint radius `r` (`footprint` for
    /// the ground check) fits at `(x, z)`: on the map, on clear passable ground, and
    /// [`USF_PAD_GAP_M`] clear of every base building, rubble, world building, the pads in
    /// `taken` and (raising, `exclude` its own pad) every other module pad.
    pub(crate) fn usf_pad_clear(
        &self,
        x: f32,
        z: f32,
        footprint: crate::BuildingKind,
        r: f32,
        taken: &[(f32, f32, f32)],
        exclude: Option<u32>,
    ) -> bool {
        let (hw, hh) = (self.playable_width * 0.5, self.playable_height * 0.5);
        let margin = r + crate::protocol::BUILDING_EDGE_MARGIN_M;
        if !x.is_finite() || !z.is_finite() || x.abs() > hw - margin || z.abs() > hh - margin {
            return false;
        }
        // A post stands on its pad from the start (BUG-524): the ground it is raised on was
        // looked at when the pad was laid.
        if exclude.is_none()
            && (self.nav.is_blocked_world(x, z) || !self.build_site_ground_clear(x, z, footprint))
        {
            return false;
        }
        let clear = |ox: f32, oz: f32, or: f32| {
            let min = or + r + USF_PAD_GAP_M;
            crate::dist_sq(x, z, ox, oz) >= min * min
        };
        self.buildings
            .iter()
            .filter(|b| b.hp > 0.0 || b.kind == crate::BuildingKind::Hq)
            .all(|b| clear(b.x, b.z, crate::building_obstacle_radius(b.kind)))
            && self
                .building_rubbles
                .iter()
                .all(|rb| clear(rb.x, rb.z, rb.radius))
            && self
                .world_buildings
                .iter()
                .filter(|wb| !wb.destroyed)
                .all(|wb| clear(wb.x, wb.z, wb.radius - USF_PAD_GAP_M + 0.5))
            && taken.iter().all(|&(tx, tz, tr)| clear(tx, tz, tr))
            && exclude.is_none_or(|own| {
                self.base_modules
                    .iter()
                    .filter(|m| m.id != own && m.building_id.is_none())
                    .all(|m| clear(m.x, m.z, usf_module_radius(m.kind)))
            })
    }
}

// ---------------------------------------------------------------------------------------
// BUG-263: the AI finishes or cancels half-built caches
// ---------------------------------------------------------------------------------------

/// A half-built cache nobody has worked on for this long (s) is cancelled for its refund.
pub const AI_CACHE_ABANDON_SECS: u64 = 120;
/// A cache builder this far off (m) or nearer walks over to finish a stalled cache.
pub const AI_CACHE_FINISH_REACH_M: f32 = 120.0;

/// Milestone 68 AI memory (not saved: the controller is rebuilt from the replay).
#[derive(Debug, Clone, Default)]
pub struct AiM68 {
    /// Own cache site id -> first think tick it was seen with no builder on it.
    pub cache_unworked_since: std::collections::BTreeMap<u32, u64>,
}

/// BUG-263: every own half-built resource cache gets a builder (the nearest free squad of
/// the army that builds caches) or, after [`AI_CACHE_ABANDON_SECS`] with nobody on it, is
/// cancelled for the refund, so a stalled site never blocks the next cache for good.
pub fn ai_finish_or_cancel_caches(
    state: &mut AiM68,
    obs: &crate::PlayerObservation,
    cmds: &mut Vec<crate::SimCommand>,
    reserved: &mut Vec<u32>,
) {
    use crate::{FieldDefenseKind, OrderKind, SimCommand};
    let sites: Vec<&crate::ObservedDefenseSite> = obs
        .defense_sites
        .iter()
        .filter(|d| d.kind.is_resource_cache())
        .collect();
    state
        .cache_unworked_since
        .retain(|id, _| sites.iter().any(|s| s.id == *id));
    let Some(faction) = obs.faction else {
        return;
    };
    for site in sites {
        let worked = obs
            .own_squads
            .iter()
            .any(|s| s.order == OrderKind::ConstructDefense(site.id) && !s.retreating)
            || cmds.iter().any(|c| {
                matches!(c, SimCommand::ConstructDefense { defense_id, .. } if *defense_id == site.id)
            });
        if worked {
            state.cache_unworked_since.remove(&site.id);
            continue;
        }
        let since = *state
            .cache_unworked_since
            .entry(site.id)
            .or_insert(obs.tick);
        if obs.tick.saturating_sub(since) >= AI_CACHE_ABANDON_SECS * u64::from(crate::SIM_TICK_HZ) {
            cmds.push(SimCommand::CancelFieldDefense {
                defense_id: site.id,
            });
            state.cache_unworked_since.remove(&site.id);
            continue;
        }
        let reach2 = AI_CACHE_FINISH_REACH_M * AI_CACHE_FINISH_REACH_M;
        let builder = obs
            .own_squads
            .iter()
            .filter(|s| {
                FieldDefenseKind::builds_resource_caches(faction, s.role)
                    && !s.retreating
                    && !s.garrisoned
                    && !s.in_combat
                    && s.hp_ratio > 0.4
                    && !reserved.contains(&s.id)
                    && (s.idle || matches!(s.order, OrderKind::None))
                    && crate::dist_sq(s.x, s.z, site.x, site.z) <= reach2
            })
            .min_by(|a, b| {
                crate::dist_sq(a.x, a.z, site.x, site.z)
                    .total_cmp(&crate::dist_sq(b.x, b.z, site.x, site.z))
                    .then(a.id.cmp(&b.id))
            });
        if let Some(b) = builder {
            reserved.push(b.id);
            cmds.push(SimCommand::ConstructDefense {
                squad_id: b.id,
                defense_id: site.id,
            });
        }
    }
}

// ---------------------------------------------------------------------------------------
// BUG-268: AI sandbags face the front, wire first, never under fire
// ---------------------------------------------------------------------------------------

/// Enemies seen this recently (ticks, 30 s) and this close to a point (m) are its front.
pub const AI_SANDBAG_FRONT_TICKS: u64 = 240;
pub const AI_SANDBAG_FRONT_M: f32 = 80.0;
/// No digging with an enemy seen this recently (ticks, 5 s) within this of the wall (m).
pub const AI_SANDBAG_FIRE_TICKS: u64 = 40;
pub const AI_SANDBAG_FIRE_M: f32 = 50.0;

/// BUG-268: the unit direction a sandbag wall at `(x, z)` must face: the recently seen
/// enemies near the point (within [`AI_SANDBAG_FRONT_M`]), else the enemy HQ (the mirror of
/// the own HQ on these point-symmetric maps). Far-off enemies on another flank no longer
/// turn the wall sideways.
pub fn ai_sandbag_axis(obs: &crate::PlayerObservation, x: f32, z: f32) -> (f32, f32) {
    let r2 = AI_SANDBAG_FRONT_M * AI_SANDBAG_FRONT_M;
    let front: Vec<&crate::ObservedEnemy> = obs
        .enemies
        .iter()
        .filter(|e| {
            e.ticks_since_seen <= AI_SANDBAG_FRONT_TICKS && crate::dist_sq(e.x, e.z, x, z) <= r2
        })
        .collect();
    let (tx, tz) = if front.is_empty() {
        (-obs.hq.0, -obs.hq.1)
    } else {
        let n = front.len() as f32;
        (
            front.iter().map(|e| e.x).sum::<f32>() / n,
            front.iter().map(|e| e.z).sum::<f32>() / n,
        )
    };
    let (dx, dz) = (tx - x, tz - z);
    let l = dx.hypot(dz);
    if l < 1.0 {
        // Standing on the enemy HQ estimate: face away from our own HQ.
        let (hx, hz) = (x - obs.hq.0, z - obs.hq.1);
        let hl = hx.hypot(hz).max(1e-3);
        (hx / hl, hz / hl)
    } else {
        (dx / l, dz / l)
    }
}

/// BUG-268: whether squad `s` may start a sandbag wall at `(x, z)`: not fighting or
/// suppressed, and no enemy seen in the last 5 s within 50 m of the wall or of the squad.
pub fn ai_safe_to_dig(
    obs: &crate::PlayerObservation,
    s: &crate::ObservedSquad,
    x: f32,
    z: f32,
) -> bool {
    let r2 = AI_SANDBAG_FIRE_M * AI_SANDBAG_FIRE_M;
    !s.in_combat
        && s.suppression < 0.05
        && !obs.enemies.iter().any(|e| {
            e.ticks_since_seen <= AI_SANDBAG_FIRE_TICKS
                && (crate::dist_sq(e.x, e.z, x, z) <= r2
                    || crate::dist_sq(e.x, e.z, s.x, s.z) <= r2)
        })
}
