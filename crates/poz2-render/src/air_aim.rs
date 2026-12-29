//! What a called-in ability shows of the ground it means (#130): its border and nothing else.
//! The battlefield, the minimap and the tactical map draw the same [`CalledAim`].

use bevy::prelude::*;
use poz2_sim::commanders::commander_cards::air_plan;
use poz2_sim::commanders::loiter_strikes::ability_loiter_radius;
use poz2_sim::doctrine::DoctrineEffect;
use poz2_sim::{CommanderAbilityKind, PlayerId, SimWorld};

use crate::input::{self, PlacementMode, PlayerControlState};
use crate::reticle::ReticleTone;
use crate::{AirStrikeCorridor, KitAimPreview, KitAimShape, KitAimTint, gui};

/// Dashes of a border on the ground (m): how long one is, how long the gap after it, how wide.
// data-driven-ok: POZ2's own line style; retail draws these circles as sprites
pub(crate) const DASH_M: f32 = 2.4;
pub(crate) const DASH_GAP_M: f32 = 1.5;
pub(crate) const DASH_WIDTH_M: f32 = 0.3;

/// One border line.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Border {
    Ring { at: Vec2, radius: f32 },
    Lane([Vec2; 4]),
}

/// What is aimed: its borders, and the way a plane flies over them.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct CalledAim {
    pub borders: Vec<Border>,
    pub way: Option<(Vec2, Vec2)>,
    pub tone: ReticleTone,
}

/// Whether the ability `stem` (or its `.rgd` path) sends a plane that attacks.
pub(crate) fn is_air_attack(stem: &str) -> bool {
    air_plan(stem).is_some() || ability_loiter_radius(stem).is_some()
}

/// Whether commander slot `slot` fires guns from off the map, whose circle retail draws with
/// arrows and ticks.
pub(crate) fn slot_is_shelling(world: &SimWorld, pid: PlayerId, slot: u8) -> bool {
    let row = world.active_retail_commander(pid).and_then(|c| c.doctrine().get(slot as usize).copied());
    row.is_some_and(|row| matches!(row.effect(), DoctrineEffect::Barrage { .. }) && !is_air_attack(row.rgd_path))
        && input::loiter_slot_radius(world, pid, slot).is_none()
}

/// Radius (m) and colour of the circle of a commander ability older than the retail ones.
pub(crate) fn plain_ability_reticle(ability: CommanderAbilityKind) -> (f32, Color) {
    match ability {
        CommanderAbilityKind::IncendiaryBarrage | CommanderAbilityKind::Il2SturmovikRun => {
            (16.0, Color::srgb(1.0, 0.22, 0.15))
        }
        CommanderAbilityKind::HeavyMortarBarrage => (crate::BARRAGE_BLAST_M, Color::srgb(1.0, 0.45, 0.15)),
        CommanderAbilityKind::Il2ReconSmoke => (poz2_sim::SMOKE_ZONE_RADIUS, Color::srgb(0.88, 0.94, 1.0)),
        CommanderAbilityKind::MarkVehicle => (18.0, Color::srgb(1.0, 0.72, 0.15)),
        _ => (9.0, Color::srgb(1.0, 0.88, 0.25)),
    }
}

/// Red for what strikes and what is refused, green for everything that helps.
pub(crate) fn tone_of(colour: Color, refused: bool) -> ReticleTone {
    let c = colour.to_srgba();
    match (refused, c.blue + 0.05 >= c.red) {
        (true, _) => ReticleTone::Refused,
        (false, true) => ReticleTone::Support,
        (false, false) => ReticleTone::Strike,
    }
}

/// The lane of commander slot `slot`, a strike or a reconnaissance that is given its bearing,
/// with the pointer at `hit`; and the nose of the arrow being laid.
pub(crate) fn aimed_corridor(
    world: &SimWorld,
    pid: PlayerId,
    ctrl: &PlayerControlState,
    slot: u8,
    hit: (f32, f32),
) -> Option<(AirStrikeCorridor, Option<(f32, f32)>)> {
    let from = ctrl.air_strike_drag_start.unwrap_or(hit);
    let to = ctrl.air_strike_drag_start.map(|_| ctrl.air_strike_drag_end.unwrap_or(hit));
    if let Some(spec) = world.ability_is_directional_air_strike(pid, slot) {
        // A plain click flies in from the caster's base, like the sim.
        let lane = AirStrikeCorridor {
            target: from,
            heading: input::air_strike_heading(world, pid, from, to),
            lead_in: spec.lead_in_m,
            lead_out: spec.lead_out_m,
            half_width: spec.corridor_half_width_m(),
        };
        return Some((lane, to));
    }
    world.ability_is_directional_recon(pid, slot).then(|| {
        let (half_width, _) = gui::doctrine_reticle(world, pid, slot);
        (crate::recon_lane(world, pid, from, to, half_width), to)
    })
}

/// The line a smoke run aimed with the pointer at `hit` flies.
pub(crate) fn aimed_smoke_run(
    world: &SimWorld,
    pid: PlayerId,
    ctrl: &PlayerControlState,
    hit: (f32, f32),
) -> ((f32, f32), (f32, f32)) {
    let hq = world.players.get(pid as usize).map_or((0.0, 0.0), |p| (p.hq_x, p.hq_z));
    crate::smoke_run_preview_line(ctrl.smoke_run_drag_start, ctrl.smoke_run_drag_end.unwrap_or(hit), hq)
}

/// Where the bombs of a smoke run from `start` to `end` fall.
pub(crate) fn smoke_drops(start: (f32, f32), end: (f32, f32)) -> impl Iterator<Item = Vec2> {
    let (a, b) = (Vec2::from(start), Vec2::from(end));
    let n = poz2_sim::SMOKE_RUN_DROPS.max(1);
    (0..n).map(move |i| a.lerp(b, if n <= 1 { 0.5 } else { i as f32 / (n - 1) as f32 }))
}

/// What the armed commander or squad ability would be called on, wherever the pointer aims it.
pub(crate) fn called_aim(world: &SimWorld, pid: PlayerId, ctrl: &PlayerControlState) -> Option<CalledAim> {
    let hover = input::aim_ground(world, ctrl).map(|at| (at.x, at.z));
    if ctrl.arm_kit_ability.is_some() {
        return kit_aim(&crate::kit_aim_preview(world, pid, ctrl, hover)?);
    }
    let hit = hover?;
    let refused = gui::placement_refusal_text(ctrl).is_some();
    let ring = |(radius, colour): (f32, Color)| CalledAim {
        borders: vec![Border::Ring { at: hit.into(), radius }],
        way: None,
        tone: tone_of(colour, refused),
    };
    match ctrl.mode {
        PlacementMode::CommanderAbility(ability) => Some(ring(plain_ability_reticle(ability))),
        PlacementMode::RetailCommanderAbility(slot) => {
            if let Some((lane, _)) = aimed_corridor(world, pid, ctrl, slot, hit) {
                let recon = world.ability_is_directional_recon(pid, slot);
                return Some(lane_aim(&lane, if recon { ReticleTone::Support } else { ReticleTone::Strike }, refused));
            }
            if input::is_smoke_run_slot(world, pid, slot) {
                let (start, end) = aimed_smoke_run(world, pid, ctrl, hit);
                let radius = poz2_sim::SMOKE_RUN_RADIUS_M;
                return Some(CalledAim {
                    borders: smoke_drops(start, end).map(|at| Border::Ring { at, radius }).collect(),
                    way: Some((start.into(), end.into())),
                    tone: if refused { ReticleTone::Refused } else { ReticleTone::Support },
                });
            }
            Some(ring(gui::doctrine_reticle(world, pid, slot)))
        }
        _ => None,
    }
}

fn lane_aim(lane: &AirStrikeCorridor, tone: ReticleTone, refused: bool) -> CalledAim {
    CalledAim {
        borders: vec![Border::Lane(lane.outline())],
        way: Some(lane.start_end()),
        tone: if refused { ReticleTone::Refused } else { tone },
    }
}

fn kit_aim(aim: &KitAimPreview) -> Option<CalledAim> {
    match aim.shape {
        KitAimShape::Ground { x, z, radius, tint, in_range } => Some(CalledAim {
            borders: vec![Border::Ring { at: Vec2::new(x, z), radius }],
            way: None,
            tone: match (in_range, tint) {
                (false, _) => ReticleTone::Refused,
                (true, KitAimTint::Blast | KitAimTint::Plane) => ReticleTone::Strike,
                (true, _) => ReticleTone::Support,
            },
        }),
        KitAimShape::Line { start, end, half_width, in_range } => {
            let (start, end) = (start.into(), end.into());
            Some(CalledAim {
                borders: vec![Border::Lane(crate::strike_lane_corners(start, end, half_width)?)],
                way: Some((start, end)),
                tone: if in_range { ReticleTone::Strike } else { ReticleTone::Refused },
            })
        }
        KitAimShape::Recon { ref lane, in_range, .. } => Some(lane_aim(lane, ReticleTone::Support, !in_range)),
        KitAimShape::Unit { .. } => None,
    }
}

/// `pts` cut into dashes, each a run of points no further than `step` apart. The line starts
/// and, unless it is `closed`, ends with a dash.
pub(crate) fn dashes(pts: &[Vec2], closed: bool, dash: f32, gap: f32, step: f32) -> Vec<Vec<Vec2>> {
    let len: f32 = pts.windows(2).map(|w| w[0].distance(w[1])).sum();
    if len <= 0.0 {
        return Vec::new();
    }
    let n = if closed { len / (dash + gap) } else { (len + gap) / (dash + gap) }.round().max(1.0);
    // Stretched to a whole number of them.
    let k = len / if closed { n * (dash + gap) } else { n * (dash + gap) - gap };
    (0..n as usize)
        .map(|i| {
            let from = i as f32 * (dash + gap) * k;
            let parts = (dash * k / step).ceil().max(1.0) as usize;
            (0..=parts).map(|j| point_along(pts, from + dash * k * j as f32 / parts as f32)).collect()
        })
        .collect()
}

fn point_along(pts: &[Vec2], mut at: f32) -> Vec2 {
    for w in pts.windows(2) {
        let len = w[0].distance(w[1]);
        if at <= len {
            return w[0].lerp(w[1], if len > 0.0 { at / len } else { 0.0 });
        }
        at -= len;
    }
    pts.last().copied().unwrap_or_default()
}

impl Border {
    /// Its lines, and whether each closes on itself.
    pub(crate) fn lines(&self) -> Vec<(Vec<Vec2>, bool)> {
        match *self {
            Border::Ring { at, radius } => {
                let n = ((radius * 3.0) as usize).clamp(32, 240);
                let on = |i: usize| at + Vec2::from_angle(i as f32 / n as f32 * std::f32::consts::TAU) * radius;
                vec![((0..=n).map(on).collect(), true)]
            }
            // A dash into every corner.
            Border::Lane(c) => (0..4).map(|i| (vec![c[i], c[(i + 1) % 4]], false)).collect(),
        }
    }
}

#[cfg(test)]
#[path = "air_aim_tests.rs"]
mod tests;
