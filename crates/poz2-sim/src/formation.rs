//! Milestone 24 lane A: how a squad's soldiers spread out and move.
//!
//! - Open ground: a loose skirmish wedge about 2 m between neighbours, at rest and on the
//!   move, for squads of one to eight men ([`skirmish_offsets`]).
//! - Linear cover (walls, fences, hedges, sandbags, cottage walls): a crisp line about
//!   1.2 m between men, 0.62 m behind the cover face, on the side the squad holds
//!   ([`SimWorld::cover_hug_candidates`]). The right-drag preview and the move order use
//!   the same solve, so the dots are where the men stand.
//! - No soldier slot sits inside a building, an impassable prop or across a hedgerow from
//!   the squad centre ([`SimWorld::clamp_to_reachable`]).
//! - Soldiers walk as small collision-aware agents that follow the squad centre and slide
//!   along walls ([`ease_slots_collision_aware`]); a moving squad steers sideways around
//!   other squads and vehicles in its way ([`sidestep_dir`]). Nothing snaps or warps.

use poz2_map::portable_math::PortableMath;
use std::cell::Cell;

use crate::*;

/// Open-ground (idle or arrived) lateral spacing between neighbouring soldiers (m).
pub const OPEN_SKIRMISH_LATERAL_M: f32 = 1.9;
/// How far each wing step trails the point man in the open (m). Neighbours sit
/// `hypot(1.9, 0.85) = 2.08 m` apart.
pub const OPEN_SKIRMISH_TRAIL_M: f32 = 0.85;
/// Lateral spacing of the moving wedge (m).
pub const MOVING_SKIRMISH_LATERAL_M: f32 = 1.55;
/// Trail per wing step of the moving wedge (m). Neighbours sit `hypot(1.55, 1.2) = 1.96 m`
/// apart.
pub const MOVING_SKIRMISH_TRAIL_M: f32 = 1.2;
/// Shoulder-to-shoulder spacing of a squad lined up behind linear cover (m).
pub const COVER_LINE_SPACING_M: f32 = 1.2;
/// Gap between the cover face and the men hugging it (m).
pub const COVER_HUG_GAP_M: f32 = 0.62;
/// Men who find no room on the cover line kneel this far behind it (m).
pub const COVER_SECOND_RANK_M: f32 = 1.1;
/// Half thickness of a sandbag fence piece (m): the retail German, OKW and British fence
/// simbox `z 0.72243` (Milestone 52, BUG-079; was 0.45). Each wall takes its own
/// blueprint's depth ([`SimWorld::sandbag_half_depth`]); the Soviet and US wall is 0.9.
pub const FIELD_SANDBAG_HALF_DEPTH_M: f32 = crate::construction::sandbag_lines::FENCE_SANDBAG_HALF_DEPTH_M;
/// Largest squad a formation is solved for.
pub const MAX_FORMATION_MODELS: usize = 8;
/// Sampling step along a cover face; [`COVER_LINE_SPACING_M`] is a whole multiple of it.
const LINE_SAMPLE_STEP_M: f32 = 0.3;
/// Added to the pick order of a sample between the spots of a line that is just long enough
/// for its men: such a sample is taken only when the spots are gone.
const OFF_SPOT_ORDER: f32 = 20.0;
/// Sampling step when walking a ray for blocked ground (m).
const RAY_STEP_M: f32 = 0.25;
/// Distance a clamped slot keeps from the first blocked sample (m).
const RAY_MARGIN_M: f32 = 0.35;
/// A man this near (m) to his place who can get no nearer stays where he is.
const IN_PLACE_M: f32 = 0.1;
/// BUG-222 (Milestone 66): a man this far from his slot is a straggler (m). He walks his
/// own way to it, faster than his squad ([`crate::movement::infantry_gait::RUN_STRIDES`]), round whatever
/// fence or wall stands between (it was 6 m, and at the squad's own pace: a man
/// a fence snagged trailed a walking squad by up to 20 m for 10 s or more).
pub const STRAGGLER_LAG_M: f32 = 3.5;
/// ... and so is a man who has made no headway toward his slot for this long (s), however
/// near it he is: he stood sliding against a fence with his slot just beyond it.
pub const STRAGGLER_STUCK_SECS: f32 = 1.0;
/// Stuck this long (s) he walks the next leg of his route whatever prop corner it brushes.
const STRAGGLER_PUSH_ON_SECS: f32 = 2.0;
/// So long (s) in all he lets vehicles hold him up, then he pushes past them for so long: one
/// that turned in the only gap, on and on, held men for good.
const PATIENCE_SECS: f32 = 8.0;
const PUSH_PAST_SECS: f32 = 2.0;
/// Milestone 85 (BUG-571): a man who finds no way round the battle wreck on his route climbs
/// over it, and has this long (s) to do it. The route planner knows nothing of these wrecks:
/// one that filled the gap in a wall held men until their squad came back.
const WRECK_CLIMB_SECS: f32 = 4.0;
/// How far ahead a moving squad looks for other units to step around (m).
const SIDESTEP_LOOKAHEAD_M: f32 = 4.5;
/// Strength of the sideways steer at full weight.
const SIDESTEP_GAIN: f32 = 1.25;

/// A loose skirmish wedge of `count` men in the squad's local frame (`x` right, `z`
/// forward): the point man in front, then one man left and one right per wing step, each
/// step `lateral` m out and `trail` m back. The centroid sits on the origin, so the squad
/// centre stays on the ordered point.
pub fn skirmish_offsets(count: usize, lateral: f32, trail: f32) -> Vec<(f32, f32)> {
    let count = count.min(MAX_FORMATION_MODELS);
    let mut out: Vec<(f32, f32)> = (0..count)
        .map(|i| {
            // 0, -1, +1, -2, +2, ...
            let step = i.div_ceil(2) as f32;
            let sign = if i % 2 == 1 { -1.0 } else { 1.0 };
            (sign * step * lateral, -step * trail)
        })
        .collect();
    if out.is_empty() {
        return out;
    }
    let n = out.len() as f32;
    let mx = out.iter().map(|o| o.0).sum::<f32>() / n;
    let mz = out.iter().map(|o| o.1).sum::<f32>() / n;
    for o in &mut out {
        o.0 -= mx;
        o.1 -= mz;
    }
    out
}

/// The open-ground wedge rotated to `yaw` (`atan2(dx, dz)` convention), world-frame offsets.
pub fn open_skirmish_world(count: usize, yaw: f32) -> Vec<(f32, f32)> {
    skirmish_offsets(count, OPEN_SKIRMISH_LATERAL_M, OPEN_SKIRMISH_TRAIL_M)
        .into_iter()
        .map(|o| rotate_local(o, yaw))
        .collect()
}

/// Local `(right, forward)` offset to world `(dx, dz)` for a squad facing `yaw`.
pub fn rotate_local(off: (f32, f32), yaw: f32) -> (f32, f32) {
    let (s, c) = yaw.psin_cos();
    (off.0 * c + off.1 * s, -off.0 * s + off.1 * c)
}

/// One standing spot on a cover-hugging line.
#[derive(Debug, Clone, Copy)]
pub(crate) struct HugCandidate {
    pub x: f32,
    pub z: f32,
    pub level: CoverLevel,
    /// Facing over the cover (`atan2(dx, dz)`).
    pub over_yaw: f32,
    /// Distance from the click.
    pub dist: f32,
    /// Pick order: distance from the click to this face's line window, plus how far along
    /// the face this spot is from the window centre. Lowest first fills the nearest face
    /// from its centre outward, so the line comes out evenly spaced and centred.
    pub order: f32,
}

/// One face of a linear cover element.
struct CoverFace {
    /// Centre of the face line on the cover surface.
    cx: f32,
    cz: f32,
    /// Unit vector along the face.
    tx: f32,
    tz: f32,
    /// Unit outward normal (the side the men stand on).
    ox: f32,
    oz: f32,
    half_extent: f32,
    level: CoverLevel,
}

/// A rectangle men cannot stand inside: `(x, z, tangent, normal, half_len, half_depth)`.
type CoverBox = (f32, f32, (f32, f32), (f32, f32), f32, f32);

fn inside_box(x: f32, z: f32, b: &CoverBox, pad_len: f32, pad_depth: f32) -> bool {
    let (bx, bz, (tx, tz), (nx, nz), hl, hd) = *b;
    let dx = x - bx;
    let dz = z - bz;
    (dx * tx + dz * tz).abs() <= hl + pad_len && (dx * nx + dz * nz).abs() <= hd + pad_depth
}

/// A standing line beside cover: origin on the line, unit tangent `t` and outward normal
/// `o`, and the covered stretches `(from, to, level)` along `t` from the origin.
struct HugLine {
    cx: f32,
    cz: f32,
    tx: f32,
    tz: f32,
    ox: f32,
    oz: f32,
    spans: Vec<(f32, f32, CoverLevel)>,
    /// A sandbag wall.
    bags: bool,
}

impl HugLine {
    /// Cover level at `a` along the line: the best span holding it, else the weaker of
    /// the spans either side of a small join gap.
    fn level_at(&self, a: f32) -> CoverLevel {
        let mut best = CoverLevel::Open;
        for &(lo, hi, level) in &self.spans {
            if a >= lo - LINE_END_SLACK_M && a <= hi + LINE_END_SLACK_M {
                best = cover_max(best, level);
            }
        }
        if best == CoverLevel::Open {
            best = self
                .spans
                .iter()
                .map(|s| s.2)
                .fold(CoverLevel::Heavy, |acc, l| {
                    if cover_max(acc, l) == acc { l } else { acc }
                });
        }
        best
    }
}

/// Join gap (m) along a wall up to which two collinear pieces count as one line.
pub(crate) const MERGE_GAP_M: f32 = 0.8;
/// A man this far past the end of a line of cover (m) still counts as behind it. He is seated
/// up to 0.15 m past it.
pub(crate) const LINE_END_SLACK_M: f32 = 0.2;

/// Merge lines that lie on one straight wall: parallel, facing the same way, on the same
/// standing line, and touching or overlapping along it. Deterministic: lines merge into the
/// earliest one.
fn merge_collinear(lines: &mut Vec<HugLine>) {
    let mut i = 0;
    while i < lines.len() {
        let mut merged = false;
        let mut j = i + 1;
        while j < lines.len() {
            let (a, b) = (&lines[i], &lines[j]);
            let same_dir = a.ox * b.ox + a.oz * b.oz > 0.98;
            let coplanar = ((b.cx - a.cx) * a.ox + (b.cz - a.cz) * a.oz).abs() < 0.3;
            if same_dir && coplanar {
                let b0 = (b.cx - a.cx) * a.tx + (b.cz - a.cz) * a.tz;
                let sign = if a.tx * b.tx + a.tz * b.tz >= 0.0 {
                    1.0
                } else {
                    -1.0
                };
                let moved: Vec<(f32, f32, CoverLevel)> = b
                    .spans
                    .iter()
                    .map(|&(lo, hi, l)| {
                        let (p, q) = (b0 + sign * lo, b0 + sign * hi);
                        (p.min(q), p.max(q), l)
                    })
                    .collect();
                let a_lo = a.spans.iter().map(|s| s.0).fold(f32::MAX, f32::min);
                let a_hi = a.spans.iter().map(|s| s.1).fold(f32::MIN, f32::max);
                let b_lo = moved.iter().map(|s| s.0).fold(f32::MAX, f32::min);
                let b_hi = moved.iter().map(|s| s.1).fold(f32::MIN, f32::max);
                if b_lo <= a_hi + MERGE_GAP_M && a_lo <= b_hi + MERGE_GAP_M {
                    let b = lines.remove(j);
                    let _ = b;
                    lines[i].spans.extend(moved);
                    merged = true;
                    continue;
                }
            }
            j += 1;
        }
        if !merged {
            i += 1;
        }
    }
}

impl SimWorld {
    /// A soldier cannot stand at `(x, z)`: off the map, a building, cliff, water hole or
    /// hedgerow cell, or inside a base structure footprint.
    pub(crate) fn soldier_spot_blocked(&self, x: f32, z: f32, discs: &[(f32, f32, f32)]) -> bool {
        crate::movement::infantry_gait::off_the_map(&self.playable_bounds(), x, z)
            || soldier_motion_blocked(&self.nav, discs, x, z)
    }

    /// The farthest point toward `to` a soldier reaches walking straight from `from`
    /// without crossing blocked ground, kept [`RAY_MARGIN_M`] short of the obstacle. A
    /// `from` that is itself blocked (a click on a roof) returns `to` unchanged.
    pub(crate) fn clamp_to_reachable(
        &self,
        from: (f32, f32),
        to: (f32, f32),
        discs: &[(f32, f32, f32)],
    ) -> (f32, f32) {
        clamp_ray(from, to, |x, z| self.soldier_spot_blocked(x, z, discs))
    }

    /// Standing spots along every linear cover element near `(x, z)`, on the side the
    /// squad holds. Returns `(candidates, any linear cover was near)`.
    ///
    /// The side: with an explicit drag facing `yaw`, the men stand where they look over the
    /// cover along `yaw`. Otherwise they stand on the side `side_ref` is on (the click, or
    /// the squad's own line when it re-seats), and a click on the cover itself falls back
    /// to the facing.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn cover_hug_candidates(
        &self,
        x: f32,
        z: f32,
        count: usize,
        yaw: f32,
        explicit_facing: bool,
        side_ref: (f32, f32),
        objects: &[CoverObject],
        defenses: &[CoverDefense],
        discs: &[(f32, f32, f32)],
    ) -> Vec<HugCandidate> {
        let (fx, fz) = (yaw.psin(), yaw.pcos());
        // BUG-229 (M66): standing barbed wire nearby; no man is lined up in it.
        let wires: Vec<(f32, f32, f32)> = self
            .field_defenses
            .iter()
            .filter(|d| {
                !d.destroyed && d.build_progress >= 0.999 && d.kind == FieldDefenseKind::BarbedWire
            })
            .filter(|d| dist_sq(d.x, d.z, x, z) <= 24.0 * 24.0)
            .map(|d| (d.x, d.z, d.yaw))
            .collect();
        let mut boxes: Vec<CoverBox> = Vec::new();
        // Each element offers its faces; one face per element is chosen.
        let mut elements: Vec<Vec<CoverFace>> = Vec::new();
        for obj in objects {
            let level = cover_from_u8(obj.level);
            if level == CoverLevel::Open {
                continue;
            }
            let t = (obj.tangent_x, obj.tangent_z);
            let n = (obj.normal_x, obj.normal_z);
            boxes.push((obj.x, obj.z, t, n, obj.half_len, obj.half_depth));
            let mut faces = Vec::new();
            for s in [1.0f32, -1.0] {
                faces.push(CoverFace {
                    cx: obj.x + n.0 * obj.half_depth * s,
                    cz: obj.z + n.1 * obj.half_depth * s,
                    tx: t.0,
                    tz: t.1,
                    ox: n.0 * s,
                    oz: n.1 * s,
                    half_extent: obj.half_len,
                    level,
                });
            }
            // Deep props (cottages, wrecks) are hugged on their ends too.
            if obj.half_depth >= 1.2 {
                for s in [1.0f32, -1.0] {
                    faces.push(CoverFace {
                        cx: obj.x + t.0 * obj.half_len * s,
                        cz: obj.z + t.1 * obj.half_len * s,
                        tx: n.0,
                        tz: n.1,
                        ox: t.0 * s,
                        oz: t.1 * s,
                        half_extent: obj.half_depth,
                        level,
                    });
                }
            }
            elements.push(faces);
        }
        let first_bags = elements.len();
        for def in defenses {
            if def.kind != FieldDefenseKind::Sandbags {
                continue;
            }
            let t = protocol::defense_axis(def.yaw);
            let n = protocol::defense_normal(def.yaw);
            boxes.push((def.x, def.z, t, n, def.half_len, def.half_depth));
            let faces = [1.0f32, -1.0]
                .into_iter()
                .map(|s| CoverFace {
                    cx: def.x + n.0 * def.half_depth * s,
                    cz: def.z + n.1 * def.half_depth * s,
                    tx: t.0,
                    tz: t.1,
                    ox: n.0 * s,
                    oz: n.1 * s,
                    half_extent: def.half_len,
                    level: CoverLevel::Heavy,
                })
                .collect();
            elements.push(faces);
        }

        // 1. One face per element: the side the squad holds.
        let mut lines: Vec<HugLine> = Vec::new();
        for (e, faces) in elements.iter().enumerate() {
            // Signed distance of the side reference outside each face plane.
            let outside: Vec<f32> = faces
                .iter()
                .map(|f| (side_ref.0 - f.cx) * f.ox + (side_ref.1 - f.cz) * f.oz)
                .collect();
            let max_out = outside.iter().copied().fold(f32::MIN, f32::max);
            let pick = faces
                .iter()
                .enumerate()
                .map(|(i, f)| {
                    let look = f.ox * fx + f.oz * fz;
                    let score = if explicit_facing || max_out <= 0.1 {
                        look
                    } else {
                        -outside[i]
                    };
                    (i, score)
                })
                .min_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)));
            let Some((fi, _)) = pick else {
                continue;
            };
            let face = &faces[fi];
            // An explicit facing that runs along the cover is no reason to hug it.
            if explicit_facing && face.ox * fx + face.oz * fz > -0.25 {
                continue;
            }
            lines.push(HugLine {
                cx: face.cx + face.ox * COVER_HUG_GAP_M,
                cz: face.cz + face.oz * COVER_HUG_GAP_M,
                tx: face.tx,
                tz: face.tz,
                ox: face.ox,
                oz: face.oz,
                spans: vec![(-face.half_extent, face.half_extent, face.level)],
                bags: e >= first_bags,
            });
        }
        // 2. Collinear pieces of one wall (stone wall sections, a bocage row, two sandbag
        //    drags end to end) become one line, so the men space evenly across the joins.
        merge_collinear(&mut lines);

        // 3. Sample each line on the spots its window of men would take.
        let mut out = Vec::new();
        for line in &lines {
            let lo = line.spans.iter().map(|s| s.0).fold(f32::MAX, f32::min) - 0.15;
            let hi = line.spans.iter().map(|s| s.1).fold(f32::MIN, f32::max) + 0.15;
            let over_yaw = (-line.ox).patan2(-line.oz);
            // The men this line holds, and the centre of their window: on the click, slid
            // just enough that the whole window stays on the cover.
            let fit = ((hi - lo) / COVER_LINE_SPACING_M + 1e-3).floor() as usize + 1;
            let m = count.clamp(1, fit);
            let half_window = (m as f32 - 1.0) * 0.5 * COVER_LINE_SPACING_M;
            let a_click = (x - line.cx) * line.tx + (z - line.cz) * line.tz;
            let a_c = if 2.0 * half_window >= hi - lo {
                (lo + hi) * 0.5
            } else {
                a_click.clamp(lo + half_window, hi - half_window)
            };
            let (wx, wz) = (line.cx + line.tx * a_c, line.cz + line.tz * a_c);
            let window_dist = dist_sq(wx, wz, x, z).sqrt();
            // Samples land on the window's own spots (an even line sits half a gap off centre).
            let anchor = if m.is_multiple_of(2) {
                a_c + COVER_LINE_SPACING_M * 0.5
            } else {
                a_c
            };
            // Filled from the centre outward (0, one gap, two gaps ...) a line can seat one man
            // less than it holds: five on a 6 m sandbag wall with room for six. Behind bags the
            // window's own spots then come first.
            let beside = |room: f32| (room / COVER_LINE_SPACING_M + 1e-3).floor() as usize;
            let snug = line.bags && beside(hi - a_c) + beside(a_c - lo) + 1 < m;
            let on_spot = |a: f32| {
                let k = (a - (a_c - half_window)) / COVER_LINE_SPACING_M;
                (k - k.round()).abs() < 0.05
            };
            let k_lo = ((lo - anchor) / LINE_SAMPLE_STEP_M).floor() as i32 - 1;
            let k_hi = ((hi - anchor) / LINE_SAMPLE_STEP_M).ceil() as i32 + 1;
            for k in k_lo..=k_hi {
                let a = anchor + k as f32 * LINE_SAMPLE_STEP_M;
                if a < lo - 1e-3 || a > hi + 1e-3 {
                    continue;
                }
                let px = line.cx + line.tx * a;
                let pz = line.cz + line.tz * a;
                if boxes.iter().any(|b| inside_box(px, pz, b, 0.1, 0.25)) {
                    continue;
                }
                if wires
                    .iter()
                    .any(|&(wx, wz, wyaw)| crate::construction::wire_placement::wire_denies_cover(wx, wz, wyaw, px, pz))
                {
                    continue;
                }
                if self.soldier_spot_blocked(px, pz, discs) {
                    continue;
                }
                // Never across a building or hedgerow from where the squad comes from.
                if ray_crosses_blocked(side_ref, (px, pz), |bx, bz| {
                    self.soldier_spot_blocked(bx, bz, discs)
                }) {
                    continue;
                }
                let level = cover_max(line.level_at(a), self.cover_at(px, pz));
                out.push(HugCandidate {
                    x: px,
                    z: pz,
                    level,
                    over_yaw,
                    dist: dist_sq(px, pz, x, z).sqrt(),
                    order: window_dist
                        + (a - a_c).abs()
                        + if snug && !on_spot(a) {
                            OFF_SPOT_ORDER
                        } else {
                            0.0
                        },
                });
            }
        }
        out
    }
}

/// Walk `from → to` in [`RAY_STEP_M`] steps; return the last free point before the first
/// blocked one, pulled back by [`RAY_MARGIN_M`]. Blocked samples at the very start (the
/// origin inside an obstacle) are skipped.
pub(crate) fn clamp_ray(
    from: (f32, f32),
    to: (f32, f32),
    blocked: impl Fn(f32, f32) -> bool,
) -> (f32, f32) {
    let dx = to.0 - from.0;
    let dz = to.1 - from.1;
    let len = (dx * dx + dz * dz).sqrt();
    if len < 1e-4 || blocked(from.0, from.1) {
        return to;
    }
    let steps = (len / RAY_STEP_M).ceil() as i32;
    for k in 1..=steps {
        let t = (k as f32 * RAY_STEP_M).min(len);
        if blocked(from.0 + dx / len * t, from.1 + dz / len * t) {
            let keep = (t - RAY_STEP_M - RAY_MARGIN_M).max(0.0);
            return (from.0 + dx / len * keep, from.1 + dz / len * keep);
        }
    }
    to
}

/// The straight walk `from → to` crosses blocked ground, ignoring blocked samples at
/// the start (the origin inside an obstacle).
pub(crate) fn ray_crosses_blocked(
    from: (f32, f32),
    to: (f32, f32),
    blocked: impl Fn(f32, f32) -> bool,
) -> bool {
    let dx = to.0 - from.0;
    let dz = to.1 - from.1;
    let len = (dx * dx + dz * dz).sqrt();
    if len < 1e-4 {
        return false;
    }
    let steps = (len / RAY_STEP_M).ceil() as i32;
    let mut started = !blocked(from.0, from.1);
    for k in 1..=steps {
        let t = (k as f32 * RAY_STEP_M).min(len);
        let b = blocked(from.0 + dx / len * t, from.1 + dz / len * t);
        if !started {
            started = !b;
            continue;
        }
        if b {
            return true;
        }
    }
    false
}

/// Moving wedge goals, heading `yaw`, for a squad still walking to a far destination,
/// world-frame offsets.
pub(crate) fn moving_skirmish(sq: &Squad, yaw: f32) -> Vec<(f32, f32)> {
    let n = sq.slot_goal_offsets.len().min(MAX_FORMATION_MODELS);
    skirmish_offsets(n, MOVING_SKIRMISH_LATERAL_M, MOVING_SKIRMISH_TRAIL_M)
        .into_iter()
        .map(|o| rotate_local(o, yaw))
        .collect()
}

/// How much a soldier sliding along a wall prefers to go on the way he was going, against
/// a metre made good toward his slot.
const SLIDE_KEEP_GAIN: f32 = 0.6;
/// A slide that gains less than this share of his stride toward his slot is no way on.
const SLIDE_HEADWAY: f32 = 0.12;

/// One soldier steps from `from` toward `to`. A step that would cross blocked ground slides
/// along it instead: on one axis (walls are cells) or turned up to 75 degrees either way at
/// the same stride (building discs). `None` when no such step brings him on. A soldier who
/// stands on blocked ground (spawned there) walks out freely.
///
/// Milestone 85 (BUG-485): of the slides he takes the one that gains most toward his slot,
/// and of two alike the one that goes on the way he was going (`last`, his last step). It
/// used to be the first that was free, always trying the same side first, and full side
/// steps that gain nothing: a man whose slot lay straight behind a wall hopped to and fro
/// along it.
pub(crate) fn soldier_step(
    from: (f32, f32),
    to: (f32, f32),
    last: (f32, f32),
    blocked: &dyn Fn(f32, f32) -> bool,
) -> Option<(f32, f32)> {
    if blocked(from.0, from.1) {
        return Some(to);
    }
    let clear = |b: (f32, f32)| !ray_crosses_blocked(from, b, blocked) && !blocked(b.0, b.1);
    if clear(to) {
        return Some(to);
    }
    let (dx, dz) = (to.0 - from.0, to.1 - from.1);
    let len = dx.phypot(dz);
    if len < 1e-4 {
        return None;
    }
    let was = last.0.phypot(last.1).max(1e-4);
    let turned = |deg: f32| {
        let (s, c) = deg.to_radians().psin_cos();
        (from.0 + dx * c - dz * s, from.1 + dx * s + dz * c)
    };
    let mut ways = [
        (to.0, from.1),
        (from.0, to.1),
        turned(25.0),
        turned(-25.0),
        turned(50.0),
        turned(-50.0),
        turned(75.0),
        turned(-75.0),
    ]
    .map(|way| {
        let (sx, sz) = (way.0 - from.0, way.1 - from.1);
        let gain = (sx * dx + sz * dz) / len;
        let keep = (sx * last.0 + sz * last.1) / was;
        (gain + SLIDE_KEEP_GAIN * keep, gain, way)
    });
    // Stable: equal ways keep the order above.
    ways.sort_by(|a, b| b.0.total_cmp(&a.0));
    ways.into_iter()
        .find(|&(_, gain, way)| gain >= SLIDE_HEADWAY * len && clear(way))
        .map(|(_, _, way)| way)
}

/// The next point of a route from the first spot to the second for a man whose last step was
/// the third, over the wrecks in between when the flag is set.
pub(crate) type AskDetour<'a> =
    &'a dyn Fn((f32, f32), (f32, f32), (f32, f32), bool) -> crate::movement::infantry_gait::Detour;

/// What a soldier on foot has to ask of the ground under him, for one squad and tick.
pub(crate) struct Footing<'a> {
    /// Nobody can stand here.
    pub blocked: &'a dyn Fn(f32, f32) -> bool,
    /// ... for a formation slot: base structures do not count, a man rounds those.
    pub goal_blocked: &'a dyn Fn(f32, f32) -> bool,
    /// ... for the place where a man stands: on his squad's side of every wall, whether it
    /// may climb walls at the moment or not (BUG-561).
    pub seat_blocked: &'a dyn Fn(f32, f32) -> bool,
    /// The step crosses a fence or wall.
    pub crosses_wall: &'a dyn Fn((f32, f32), (f32, f32)) -> bool,
    /// A fence, a wall or a house lies between two spots, however far apart (BUG-578).
    pub wall_between: &'a dyn Fn((f32, f32), (f32, f32)) -> bool,
    /// The step a man makes to keep clear of a vehicle, if it changes what he does (BUG-586).
    pub make_way: &'a dyn Fn(&crate::movement::giving_way::Man) -> Option<(f32, f32)>,
    /// The straight leg is open to a man on foot, as the route planner sees it.
    pub lane_open: &'a dyn Fn((f32, f32), (f32, f32)) -> bool,
    /// The way round what lies between two spots.
    pub detour: AskDetour<'a>,
    /// The way out of the wall piece or battle wreck a man stands in, if he does and is not
    /// climbing over it (the flag).
    pub exit: &'a dyn Fn((f32, f32), bool) -> Option<(f32, f32)>,
    /// A battle wreck lies here.
    pub on_wreck: &'a dyn Fn(f32, f32) -> bool,
    /// Where a man stands whose place would be in a house, a structure or a vehicle hull, or
    /// against it.
    pub stand: &'a dyn Fn((f32, f32)) -> (f32, f32),
    /// The second spot is only round a corner from the first.
    pub round_corner: &'a dyn Fn((f32, f32), (f32, f32)) -> bool,
    /// The share of their pace the men make: less than 1 under fire or in wire.
    pub pace: f32,
    /// How far their wedge is to march off the squad's middle, behind friends on the same route
    /// ([`SimWorld::wedges_apart`](crate::SimWorld)).
    pub behind: (f32, f32),
}

/// Walk every soldier toward his place as a collision-aware agent.
///
/// Milestone 85 (BUG-484, BUG-486): each soldier walks by a gait of his own
/// ([`crate::movement::infantry_gait::step`]): he gathers pace and stops like a man on foot. While the
/// squad marches (its centre just stepped from `prev_centre`) he keeps up with his place in
/// the wedge, which narrows to a file on the squad's own track where the way ahead asks for
/// it ([`crate::movement::infantry_gait::march_places`]); over the last metres he walks straight to where
/// he will stand; and when the squad stands he walks to his slot round its centre.
///
/// Slots are first pulled back onto ground he can reach ([`clamp_ray`]). The step itself
/// never crosses a building, cliff or hedgerow: it slides along it.
///
/// Milestone 60 (BUG-165): a man more than 6 m (now [`STRAGGLER_LAG_M`]) from his slot used to
/// walk straight through whatever stood between. He now heads for `detour(from, slot)`, the
/// next point of a route round it, and no step carries anyone through a wall piece
/// (`crosses_wall`): a man a fence cuts off from his squad walks his own route to the gap
/// it used. (Past 24 m he used to run through everything else at 9 m/s: BUG-591.)
///
/// Milestone 64c (BUG-219): a squad that never formed up (fresh from its building, no goal
/// slots yet) used to carry its men along rigidly, through anything. A man carried across
/// a fence or solid prop was put back by the wall backstop every tick and stayed there for
/// the rest of the match, counted on whatever point he stood on. Such a squad now holds
/// the formation it has as its goal, so its men walk like everyone else's; and a man who
/// stands inside a piece's box anyway first walks out of it by `exit`, the nearest face on
/// his own side.
pub(crate) fn ease_slots_collision_aware(
    sq: &mut Squad,
    prev_centre: (f32, f32),
    ground: &Footing<'_>,
) {
    use crate::movement::infantry_flow::Drill;
    use crate::movement::infantry_gait as gait;

    let blocked = ground.blocked;
    let crosses_wall = ground.crosses_wall;
    if sq.slot_goal_offsets.is_empty() && !sq.slot_offsets.is_empty() {
        sq.slot_goal_offsets = sq.slot_offsets.clone();
    }
    // A man who has just joined has no seat yet: the formation was solved without him.
    if !sq.slot_goal_offsets.is_empty() {
        for i in sq.slot_goal_offsets.len()..sq.models as usize {
            sq.slot_goal_offsets.push(gait::vacant_place(i, None));
        }
    }
    let drill = crate::movement::infantry_flow::drill(sq);
    if sq.slot_goal_offsets.is_empty() {
        return;
    }
    let c = (sq.x, sq.z);
    let round = |sq: &Squad, at: (f32, f32)| -> Vec<(f32, f32)> {
        // A seat behind a wall is pulled back to this side of it, one round a corner is not.
        let reach = |seat: (f32, f32)| {
            let near = clamp_ray(at, seat, ground.seat_blocked);
            if near != seat && !blocked(seat.0, seat.1) && (ground.round_corner)(at, seat) {
                seat
            } else {
                near
            }
        };
        let mut places: Vec<(f32, f32)> = sq
            .slot_goal_offsets
            .iter()
            .map(|g| (ground.stand)(reach((at.0 + g.0, at.1 + g.1))))
            .map(|p| gait::open_ground(p, at, blocked, ground.wall_between))
            .collect();
        gait::elbow_room(&mut places, sq.models as usize, &|mate, p| {
            // BUG-677: the squad's middle came to stand in a gap between two props where no
            // man fits, and all of them were put on one spot behind it. Where the middle
            // does not reach the mate either, the ground beside him will do.
            let on_his_ground = || reach(mate) != mate && !(ground.wall_between)(mate, p);
            !blocked(p.0, p.1) && (ground.stand)(p) == p && (reach(p) == p || on_his_ground())
        });
        places
    };
    let places = match &drill {
        Drill::Form => round(sq, c),
        Drill::Arrive(end) => round(sq, *end),
        Drill::March(offs) => {
            let (x, z) = sq.gait.fall_back(ground.behind);
            let offs: Vec<(f32, f32)> = offs.iter().map(|o| (o.0 + x, o.1 + z)).collect();
            gait::march_places(sq, &offs, ground.lane_open, ground.goal_blocked)
        }
    };
    sq.gait.places = match &drill {
        // Shaped round a middle that is still on its way, they are no places yet.
        Drill::Form if sq.target_pos.is_some() => Vec::new(),
        Drill::Form | Drill::Arrive(_) => {
            places.iter().map(|p| (p.0 - c.0, p.1 - c.1)).collect()
        }
        Drill::March(_) => Vec::new(),
    };
    // One walking stride this tick (m), and what is left of it under fire. (BUG-572: the men
    // of a pinned squad ran on to where they were to stand, six metres ahead of it.)
    let stride = sq.speed.max(1.0) * SIM_DT;
    let crawl = stride * ground.pace;
    while sq.slot_offsets.len() < places.len() {
        let i = sq.slot_offsets.len();
        sq.slot_offsets.push((places[i].0 - c.0, places[i].1 - c.1));
    }
    let dc = (c.0 - prev_centre.0, c.1 - prev_centre.1);
    let marched = dc.0.phypot(dc.1);
    // What the men keep up with: a slot that moves with the squad, or a spot on the ground.
    let (carry, left) = match drill {
        Drill::Arrive(_) => ((0.0, 0.0), gait::route_left(sq)),
        _ => (dc, 0.0),
    };
    let arriving = matches!(drill, Drill::Arrive(_));
    sq.slot_stuck_secs.resize(sq.slot_offsets.len(), 0.0);
    sq.gait.steps.resize(sq.slot_offsets.len(), (0.0, 0.0));
    sq.gait.waits.resize(sq.slot_offsets.len(), 0.0);
    let men = sq.models as usize;
    // How far most of the men have to go: a squad walks in together, and only a man with a
    // longer way than his mates runs.
    let most = gait::middle(
        sq.slot_offsets
            .iter()
            .zip(&places)
            .take(men)
            .map(|(o, p)| {
                let at = (prev_centre.0 + o.0 + carry.0, prev_centre.1 + o.1 + carry.1);
                (p.0 - at.0).phypot(p.1 - at.1)
            })
            .collect(),
    );
    let stuck_secs = &mut sq.slot_stuck_secs;
    let steps = &mut sq.gait.steps;
    let waits = &mut sq.gait.waits;
    for (i, (slot, &goal_w)) in sq
        .slot_offsets
        .iter_mut()
        .zip(places.iter())
        .take(men)
        .enumerate()
    {
        let old_w = (prev_centre.0 + slot.0, prev_centre.1 + slot.1);
        let last = steps[i];
        let stuck = stuck_secs[i];
        let off = (goal_w.0 - old_w.0 - carry.0, goal_w.1 - old_w.1 - carry.1);
        let d = off.0.phypot(off.1);
        // The longest step he may make: he hurries when he is behind his place, and when his
        // way to where he will stand is longer than what is left of the squad's.
        let top = if arriving {
            let behind = d - left.max(most);
            crawl
                * if behind > 0.5 {
                    gait::hurry(behind)
                } else {
                    1.0
                }
        } else if marched > 0.05 * stride {
            (crawl * gait::hurry(d - most)).max(marched * gait::HURRY_STRIDES)
        } else {
            crawl
        };
        // A man on a way of his own gathers pace like everyone else.
        let run = |most: f32| {
            let gathered = last.0.phypot(last.1) + gait::GATHER_STRIDES * stride.max(marched);
            most.min(gathered)
        };
        // Milestone 85 (BUG-571): he climbs over a wreck that shuts the only way on.
        let climbs = stuck < 0.0;
        let (shut, over) = (Cell::new(false), Cell::new(false));
        // The step he means to make, and how far he has to go like that.
        let means = Cell::new(((0.0, 0.0), f32::MAX));
        let detour = || {
            let way = (ground.detour)(old_w, goal_w, last, climbs);
            shut.set(way.shut);
            over.set(way.over);
            way
        };
        // His own route to the slot: he is cut off from the squad by a wall, or far behind.
        // Never through a wall piece, unless he is wedged behind it.
        let own_route = |pace: f32| {
            let way = detour();
            let via = way.to;
            let (vx, vz) = (via.0 - old_w.0, via.1 - old_w.1);
            let vd = (vx * vx + vz * vz).sqrt();
            if vd < 1e-4 {
                return old_w;
            }
            let k = pace.min(vd) / vd;
            means.set(((vx * k, vz * k), f32::MAX));
            let to = (old_w.0 + vx * k, old_w.1 + vz * k);
            // BUG-456 (M80): hung up on a corner of his own planned route (it keeps a body's
            // width less off a prop than his steps do), he walks the leg as planned. Not
            // when there is no route and `via` is only the slot itself.
            let step = if climbs || way.over || (stuck >= STRAGGLER_PUSH_ON_SECS && via != goal_w) {
                to
            } else {
                soldier_step(old_w, to, last, blocked).unwrap_or(old_w)
            };
            if !way.over && crosses_wall(old_w, step) {
                old_w
            } else {
                step
            }
        };
        let new_w = if let Some(out) = (ground.exit)(old_w, climbs) {
            let (vx, vz) = (out.0 - old_w.0, out.1 - old_w.1);
            let vd = (vx * vx + vz * vz).sqrt();
            let pace = run(stride * gait::HURRY_STRIDES + marched);
            stuck_secs[i] = 0.0;
            if vd <= pace {
                out
            } else {
                (old_w.0 + vx / vd * pace, old_w.1 + vz / vd * pace)
            }
        } else {
            // BUG-222 (M66): a man far from his slot, or hung up, finds his own way to it as
            // soon as anything lies between (a fence, a wall, a prop he slides against).
            // Milestone 85: and so does a man on his way to where he will stand, from the
            // first step, and one a wall stops dead.
            let alone = arriving || climbs || d > STRAGGLER_LAG_M || stuck >= STRAGGLER_STUCK_SECS;
            // BUG-578: a wire fence half way to his slot used to be missed: the step's own
            // test knows the walls at its two ends only, and the samples of the ray pass on
            // both sides of it. He walked up to it, took his own way round, and a few steps
            // on saw nothing between him and his slot again.
            //
            // BUG-591: a wall between him and his place on the march sends him round it at
            // once, too. He kept step with his squad on the wrong side of it, to where it
            // ended against something, and had all the way back to go.
            let clear = !(ground.wall_between)(old_w, goal_w)
                && (!alone || !ray_crosses_blocked(old_w, goal_w, blocked));
            let new_w = clear
                .then(|| {
                    let marches = marched > 0.05 * stride && !arriving;
                    let rest = if marches { f32::MAX } else { d };
                    means.set((gait::wanted(carry, off, stride, top), rest));
                    let free = gait::step(last, carry, off, stride, top);
                    let to = (old_w.0 + free.0, old_w.1 + free.1);
                    soldier_step(old_w, to, last, blocked)
                })
                .flatten()
                .filter(|&step| !crosses_wall(old_w, step))
                // A hair from a place against a wall he is there.
                .or_else(|| (d < IN_PLACE_M).then_some(old_w))
                .unwrap_or_else(|| own_route(run(top.max(crawl))));
            // Milestone 85 (BUG-586): he keeps clear of the vehicles that drive about, while
            // his patience lasts.
            let (want, rest) = means.get();
            let man = crate::movement::giving_way::Man {
                at: old_w,
                want,
                rest,
                last,
                stride: crawl,
            };
            let waited = waits[i];
            let aside = (waited >= 0.0).then(|| (ground.make_way)(&man)).flatten();
            waits[i] = if aside.is_none() && waited > 0.0 {
                (waited - 0.5 * SIM_DT).max(0.0)
            } else if aside.is_none() {
                (waited + SIM_DT).min(0.0)
            } else if waited < PATIENCE_SECS {
                waited + SIM_DT
            } else {
                -PUSH_PAST_SECS
            };
            let new_w = aside.map_or(new_w, |step| {
                let step = gait::ease_into(last, step, stride);
                let to = (old_w.0 + step.0, old_w.1 + step.1);
                soldier_step(old_w, to, last, blocked)
                    .filter(|&to| !crosses_wall(old_w, to))
                    .unwrap_or(old_w)
            });
            // Headway: nearer his slot by a fifth of a stride, or in it.
            let before = (goal_w.0 - old_w.0).phypot(goal_w.1 - old_w.1);
            let after = (goal_w.0 - new_w.0).phypot(goal_w.1 - new_w.1);
            let on_wreck = |p: (f32, f32)| (ground.on_wreck)(p.0, p.1);
            if aside.is_some() {
                // Held up, not hung up.
                stuck_secs[i] = if climbs { stuck + SIM_DT } else { stuck };
            } else if over.get() {
                stuck_secs[i] = -2.0 * SIM_DT;
            } else if shut.get() {
                stuck_secs[i] = -WRECK_CLIMB_SECS;
            } else if climbs {
                let over = on_wreck(old_w) && !on_wreck(new_w);
                stuck_secs[i] = if over { 0.0 } else { stuck + SIM_DT };
            } else if after <= 0.6 {
                stuck_secs[i] = 0.0;
            } else if after < before - 0.18 * crawl {
                // Hopping to and fro is no headway either: the time wears off, half as fast.
                stuck_secs[i] = (stuck_secs[i] - 0.5 * SIM_DT).max(0.0);
            } else {
                stuck_secs[i] += SIM_DT;
            }
            new_w
        };
        *slot = (new_w.0 - c.0, new_w.1 - c.1);
        steps[i] = (new_w.0 - old_w.0, new_w.1 - old_w.1);
    }
    // Milestone 85 (BUG-488): the places of men who fell. They used to walk along like
    // living soldiers, and hang on fences like them: the replacement joined the squad where
    // the ghost had got to, once 112 m from it. They stay with the squad, on ground a man
    // can reach from its middle.
    for i in men..sq.slot_offsets.len() {
        let o = gait::vacant_place(i, sq.slot_goal_offsets.get(i).copied());
        let at = clamp_ray(c, (c.0 + o.0, c.1 + o.1), ground.seat_blocked);
        sq.slot_offsets[i] = (at.0 - c.0, at.1 - c.1);
        sq.gait.steps[i] = (0.0, 0.0);
        sq.gait.waits[i] = 0.0;
        sq.slot_stuck_secs[i] = 0.0;
    }
}

/// A unit a moving squad may need to step around.
#[derive(Debug, Clone, Copy)]
pub(crate) struct SteerObstacle {
    pub id: SquadId,
    pub x: f32,
    pub z: f32,
    pub radius: f32,
}

/// Radius a squad occupies for sidestep steering: vehicles by hull, infantry by how far
/// their soldiers spread (at least 1.15 m, at most 3.5 m).
pub(crate) fn steer_radius(sq: &Squad) -> f32 {
    if sq.can_crush_infantry() {
        2.6
    } else if sq.role.is_vehicle() {
        2.0
    } else {
        let spread = sq
            .slot_offsets
            .iter()
            .take(sq.models as usize)
            .map(|o| (o.0 * o.0 + o.1 * o.1).sqrt())
            .fold(0.0f32, f32::max);
        (spread * 0.6).clamp(1.15, 3.5)
    }
}

/// A unit closer to abeam than this (m ahead) steers less and less.
const SIDESTEP_FADE_M: f32 = 1.2;
/// A unit is stepped around in full when it stands this far (m) short of the squad's goal,
/// and not at all when it stands at the goal.
const SIDESTEP_SHORT_M: f32 = 1.5;
/// Milestone 85 (BUG-485): a squad that has begun to pass a unit on one side keeps to that
/// side until the unit lies this far (m) over on it. Without it a squad on its way to a unit
/// dead ahead changed sides as its line swung across the unit, and its centre with it.
const SIDESTEP_COMMIT_M: f32 = 0.8;
/// A heading this little (as a share of the full sidestep) off the line commits to nothing.
const SIDESTEP_UNDECIDED: f32 = 0.05;

/// Steer the unit travel direction `dir` of a moving squad sideways around units ahead.
///
/// Every unit whose centre lies within [`SIDESTEP_LOOKAHEAD_M`] ahead and within the summed
/// radii of the travel line pushes the heading toward the side away from it, weighted by
/// how close and how central it is; a unit dead ahead is passed on the right. The weight is
/// a continuous function of position, so the squad curves around instead of snapping, and
/// it fades out within 1.5 m of the squad's destination so arrival is unchanged.
///
/// `veer` is the side the squad kept to so far (1 right, -1 left, 0 neither); the new one
/// comes back with the heading.
pub(crate) fn sidestep_dir(
    sq_id: SquadId,
    pos: (f32, f32),
    own_radius: f32,
    dir: (f32, f32),
    dist_to_goal: f32,
    obstacles: &[SteerObstacle],
    veer: f32,
) -> ((f32, f32), f32) {
    let right = (dir.1, -dir.0);
    let mut lat = 0.0f32;
    for ob in obstacles {
        if ob.id == sq_id {
            continue;
        }
        let rx = ob.x - pos.0;
        let rz = ob.z - pos.1;
        let ahead = rx * dir.0 + rz * dir.1;
        if ahead <= 0.0 || ahead > SIDESTEP_LOOKAHEAD_M + ob.radius {
            continue;
        }
        let clear = own_radius + ob.radius;
        // Bias so a unit dead ahead counts as slightly left: pass it on the right.
        let side = rx * right.0 + rz * right.1 - 0.3;
        if side.abs() >= clear {
            continue;
        }
        // BUG-456 (M80): and it fades out again as the unit comes abeam. It was strongest
        // there and dropped to nothing one step later, which snapped the squad's heading.
        let w_ahead = (1.0 - (ahead / (SIDESTEP_LOOKAHEAD_M + ob.radius)).clamp(0.0, 1.0))
            * (ahead / SIDESTEP_FADE_M).clamp(0.0, 1.0);
        // A unit standing beyond the goal is not in the way, and stepping round it swings the
        // goal line across it: the squad weaved left and right every tick on its way up to a
        // tank it was to repair. Nor is one standing right at the goal (BUG-563): the last of
        // four squads sent to one spot swung two metres out round the other three, then back.
        let w_short = ((dist_to_goal - ahead) / SIDESTEP_SHORT_M).clamp(0.0, 1.0);
        let w_side = 1.0 - side.abs() / clear;
        let sign = if side > veer * SIDESTEP_COMMIT_M {
            -1.0
        } else {
            1.0
        };
        lat += sign * w_ahead * w_side * w_short;
    }
    let veer = if lat.abs() < SIDESTEP_UNDECIDED {
        0.0
    } else {
        lat.signum()
    };
    let fade = (dist_to_goal / 1.5).clamp(0.0, 1.0);
    let lat = lat.clamp(-1.0, 1.0) * SIDESTEP_GAIN * fade;
    if lat.abs() < 1e-4 {
        return (dir, veer);
    }
    let sx = dir.0 + right.0 * lat;
    let sz = dir.1 + right.1 * lat;
    let len = (sx * sx + sz * sz).sqrt();
    if len < 1e-4 {
        (dir, veer)
    } else {
        ((sx / len, sz / len), veer)
    }
}
