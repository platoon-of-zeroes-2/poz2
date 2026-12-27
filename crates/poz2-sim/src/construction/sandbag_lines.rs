//! Sandbag walls: their size, build time and the men who stand behind one.
//!
//! * **Wire is built from beside each segment (BUG-073).** A squad on one segment of a
//!   dragged wire, sandbag or tank-trap line used to count as "there" anywhere within 3 m
//!   of the segment's rim, so it stayed by the previous segment and stretched its men up
//!   to 6 m out, and a man brushing over his marker while walking added progress. It now
//!   walks to each segment's own stand spot ([`LINE_STAND_REACH_M`]) and works only once
//!   it holds there ([`SimWorld::m52_line_builder_settled`]).
//! * **Cover seats hold (BUG-077).** The AI re-ordered squads that already held cover
//!   onto their own spot with a facing every time it thought, and each such order
//!   re-solved the squad's formation, so the men walked between seats mid-fight. The AI
//!   now leaves a squad in cover alone, a move onto the spot a settled squad already
//!   holds keeps its seats ([`SimWorld::m52_hold_seats`]), and when separation or a
//!   structure push nudges an idle squad's centre its men stay where they stand
//!   ([`keep_men_in_place`]).
//! * **Retail sandbag walls (BUG-079).** Each wall is as long and as deep as the simbox
//!   of the blueprint it stands for ([`retail_sandbag_half_extents`]): the German,
//!   OKW and British fence piece 4.92 m by 1.44 m, the US wall 9.6 m by 1.8 m, and the
//!   heavy cover it lays runs the whole wall instead of a 2.8 m disc.
//! * **The Soviet wall fits one squad.** It is [`SOVIET_SANDBAG_LEN_M`] long, not the 9.6 m of
//!   its retail simbox: six men side by side, a seventh in the second rank.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use crate::{dist_sq, wrap_angle, *, CoverLevel, SimWorld, Squad, SquadId};
use crate::protocol::{FieldDefense, FieldDefenseKind};

/// Retail German, OKW and British sandbag fence simbox half extents (m):
/// `german_sandbag_fence__construction__`, `german_sandbag_fence_cmd__construction__mp`,
/// `wg_sandbag_fence__construction__mp`, `truppen_sandbag_fence__construction__` and
/// `brit_sandbag_fence_sapper__construction__` `entity_blueprint_ext/simbox/scale`
/// `x 2.46, y 1.00284, z 0.72243` (offset `x -0.04, z -0.09171`), placement `tp_fence`.
/// The fence mesh (`infantry_sandbag_fence.rgm`, `sandbag_fence.rgm`) is 5.70 m long and
/// 1.445 m deep, so the simbox is a half extent.
pub const FENCE_SANDBAG_HALF_LEN_M: f32 = 2.46;
pub const FENCE_SANDBAG_HALF_DEPTH_M: f32 = 0.722_43;
pub const FENCE_SANDBAG_HALF_HEIGHT_M: f32 = 1.002_84;
/// Retail Soviet and US Forces sandbag wall simbox half extents (m; the Soviet wall is built
/// shorter, [`SOVIET_SANDBAG_LEN_M`]):
/// `sand_bag_soviet__construction__mp` and `aef_sandbagwall_cover_specialization__construction__`
/// `x 4.8, y 0.45, z 0.9` (offset `x -0.07, z -0.06`), placement `tp_structure`; mesh
/// `sandbag_dirtwall_long_01.rgm`.
pub const WALL_SANDBAG_HALF_LEN_M: f32 = 4.8;
pub const WALL_SANDBAG_HALF_DEPTH_M: f32 = 0.9;
pub const WALL_SANDBAG_HALF_HEIGHT_M: f32 = 0.45;
/// Length (m) of one Soviet sandbag wall segment, whoever lays it (Conscripts or engineers):
/// room for six men [`crate::COVER_LINE_SPACING_M`] apart. The cover line, the footprint and
/// the drawn wall all take this length. A choice of this game: the retail simbox is
/// [`WALL_SANDBAG_HALF_LEN_M`]. Its depth is the retail [`WALL_SANDBAG_HALF_DEPTH_M`].
pub const SOVIET_SANDBAG_LEN_M: f32 = 6.0;
/// Half of [`SOVIET_SANDBAG_LEN_M`].
pub const SOVIET_SANDBAG_HALF_LEN_M: f32 = SOVIET_SANDBAG_LEN_M * 0.5;

impl SimWorld {
    /// A move order onto the spot squad `id` already holds: an idle infantry squad settled
    /// in cover keeps its seats (only a facing that turns it to the far side of the cover
    /// re-seats it). Returns `true` when the order is spent on that.
    pub(crate) fn m52_hold_seats(
        &mut self,
        id: SquadId,
        x: f32,
        z: f32,
        facing: Option<f32>,
    ) -> bool {
        // BUG-642 (M87): its gun was shoved aside there, clear of a building's wall.
        let beside = self
            .squads
            .get(&id)
            .is_some_and(|sq| self.m87_gun_waits_beside(sq, (x, z), facing));
        let Some(sq) = self.squads.get_mut(&id) else {
            return false;
        };
        let (x, z) = if beside { (sq.x, sq.z) } else { (x, z) };
        if crate::movement::infantry_gait::crew_stays_put(sq, (x, z), facing) {
            return true;
        }
        let settled = !sq.role.is_vehicle()
            && !crate::is_crewed_weapon(sq.role)
            && sq.target_pos.is_none()
            && sq.waypoints.is_empty()
            && !sq.retreating
            && sq.garrisoned_in.is_none()
            && sq.boarded_in.is_none()
            && sq.cover != CoverLevel::Open
            && sq.models > 0;
        if !settled || dist_sq(sq.x, sq.z, x, z) > HOLD_SEATS_RADIUS_M * HOLD_SEATS_RADIUS_M {
            return false;
        }
        let held_face = sq
            .cover_facing
            .or(sq.desired_facing)
            .unwrap_or(sq.facing_yaw);
        if facing.is_some_and(|f| wrap_angle(f - held_face).abs() > std::f32::consts::FRAC_PI_2) {
            return false;
        }
        sq.capturing_point = None;
        sq.order = crate::OrderKind::None;
        sq.focus_target = None;
        sq.focus_building = None;
        if sq.cover_facing.is_none()
            && let Some(f) = facing
        {
            sq.desired_facing = Some(f);
        }
        true
    }

    /// Whether `site` is one segment of a dragged defense line.
    pub(crate) fn m52_line_site(&self, site: crate::construction::construction_markers::WorkSite) -> bool {
        let crate::construction::construction_markers::WorkSite::Defense(did) = site else {
            return false;
        };
        self.field_defenses.iter().any(|d| {
            d.id == did
                && matches!(
                    d.kind,
                    FieldDefenseKind::BarbedWire
                        | FieldDefenseKind::Sandbags
                        | FieldDefenseKind::TankTrap
                )
        })
    }

    /// BUG-073: a squad on a line segment works only once it holds beside that segment
    /// (no walk order left). A man brushing over his marker on the way past no longer
    /// adds progress from metres away.
    pub(crate) fn m52_line_builder_settled(&self, sid: SquadId, did: u32) -> bool {
        if !self.m52_line_site(crate::construction::construction_markers::WorkSite::Defense(did)) {
            return true;
        }
        self.squads
            .get(&sid)
            .is_some_and(|sq| sq.target_pos.is_none() && sq.waypoints.is_empty())
    }

    /// Half extents `(length, depth)` of sandbag wall `d`: the retail simbox of the blueprint
    /// it stands for, and [`SOVIET_SANDBAG_HALF_LEN_M`] for the Soviet wall (Conscript walls
    /// are that one).
    pub fn retail_sandbag_half_extents(&self, d: &FieldDefense) -> (f32, f32) {
        let ebp = self.defense_marker_ebp(d);
        if self.sandbag_is_conscript_wall(d.id) || is_soviet_sandbag(&ebp) {
            return (SOVIET_SANDBAG_HALF_LEN_M, WALL_SANDBAG_HALF_DEPTH_M);
        }
        match self.stats.build_markers.get(&ebp) {
            Some(set) if set.half_x > 0.5 && set.half_z > 0.1 => {
                let (len, depth) = if set.half_x >= set.half_z {
                    (set.half_x, set.half_z)
                } else {
                    (set.half_z, set.half_x)
                };
                (len, depth)
            }
            _ => sandbag_half_extents_for(&ebp),
        }
    }
}

/// Whether blueprint `ebp` is the Soviet sandbag wall.
pub fn is_soviet_sandbag(ebp: &str) -> bool {
    ebp.starts_with("sand_bag_soviet")
}

/// Offline half extents `(length, depth)` of a sandbag blueprint (see the constants).
pub fn sandbag_half_extents_for(ebp: &str) -> (f32, f32) {
    if is_soviet_sandbag(ebp) {
        (SOVIET_SANDBAG_HALF_LEN_M, WALL_SANDBAG_HALF_DEPTH_M)
    } else if ebp.starts_with("aef_sandbagwall") {
        (WALL_SANDBAG_HALF_LEN_M, WALL_SANDBAG_HALF_DEPTH_M)
    } else {
        (FENCE_SANDBAG_HALF_LEN_M, FENCE_SANDBAG_HALF_DEPTH_M)
    }
}

/// How far (m) past a sandbag wall's face its heavy cover strip reaches: the men hug the
/// face [`crate::COVER_HUG_GAP_M`] out and a second rank kneels
/// [`crate::COVER_SECOND_RANK_M`] behind them.
pub const SANDBAG_COVER_REACH_M: f32 = 1.8;

/// A squad working a line segment (wire, sandbags, tank trap) holds once its centre is
/// this close (m) to the segment's stand spot, beside the segment.
pub const LINE_STAND_REACH_M: f32 = 1.25;

/// A move order lands within this (m) of an idle squad's centre counts as "stay here".
pub const HOLD_SEATS_RADIUS_M: f32 = 1.0;

/// Move squad `sq`'s centre to `(nx, nz)` without moving its men: separation and structure
/// push-outs shift the centre, and the men used to slide with it and then walk back to their
/// cover seats, tick after tick. The seats of a standing squad stay where they are as well.
///
/// Milestone 85: the men of a marching squad keep their ground too and walk after it. Royal
/// Engineers ordered away from the bunker they had just raised jumped 3.7 m out of it with
/// their centre in one tick.
pub fn keep_men_in_place(sq: &mut Squad, nx: f32, nz: f32) {
    let (dx, dz) = (nx - sq.x, nz - sq.z);
    if !sq.role.is_vehicle() && (dx != 0.0 || dz != 0.0) {
        let seats: &mut [(f32, f32)] = if sq.target_pos.is_none() {
            &mut sq.slot_goal_offsets
        } else {
            &mut []
        };
        for o in sq.slot_offsets.iter_mut().chain(seats) {
            o.0 -= dx;
            o.1 -= dz;
        }
    }
    sq.x = nx;
    sq.z = nz;
}

/// Whether `kind` is a sandbag wall.
pub fn is_sandbag(kind: FieldDefenseKind) -> bool {
    kind == FieldDefenseKind::Sandbags
}

// ---------------------------------------------------------------------------------------
// BUG-472: sandbags
// ---------------------------------------------------------------------------------------

/// `german_sandbag_fence__construction__` `time_seconds` (the Pioneers'), for a builder whose
/// menu has no sandbags of its own.
pub const SANDBAG_FALLBACK_BUILDER_SECS: f32 = 45.0;

impl SimWorld {
    /// BUG-472: the builder-seconds of the sandbag wall `squad_id` raises: its own retail
    /// menu's row, else its army's engineers', with the owner's bulletins.
    pub(crate) fn m84_sandbag_builder_secs(&self, player_id: PlayerId, squad_id: SquadId) -> f32 {
        use crate::construction::retail_constructions::{
            construction_runtime, ConstructionRuntime as R,
        };
        let is_sandbag = |ebp: &str| construction_runtime(ebp) == R::Field(FieldDefenseKind::Sandbags);
        let own = self
            .squad_retail_constructions(squad_id)
            .into_iter()
            .find(|v| is_sandbag(&v.spec.ebp))
            .map(|v| v.build_secs);
        if let Some(secs) = own {
            return secs;
        }
        let Some(faction) = self.players.get(player_id as usize).map(|p| p.faction) else {
            return SANDBAG_FALLBACK_BUILDER_SECS;
        };
        let builder = crate::construction::retail_constructions::retail_builder_sbps(faction);
        self.stats
            .retail_constructions
            .iter()
            .find(|r| r.builder_sbps == builder && is_sandbag(&r.spec.ebp))
            .map(|r| self.retail_construction_terms(player_id, &r.spec).3)
            .unwrap_or_else(|| self.field_defense_terms(player_id, FieldDefenseKind::Sandbags).1)
    }
}
