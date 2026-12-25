//! Craters as cover: size, depth and merging.
//!
//! *  **Craters and plane crashes.** Blasts of [`HEAVY_CRATER_BLAST_RADIUS_M`] or more (B-4,
//!    Sturmtiger) dig deep Heavy-cover craters. Aircraft (`stuka_smoke_bomb_mp`
//!    `health_ext/hitpoints` 1000) take fire from flak emplacements and AA vehicles; one
//!    shot down crashes ahead of its track (`stuka_plane_crash_mp`: 240 damage, 6 m), digs a
//!    Heavy-cover impact pit and leaves a smoking [`PlaneCrashSite`].
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use crate::*;

/// Permanent craters kept on the battlefield. A new crater past the cap replaces the oldest.
pub const MAX_CRATERS: usize = 800;
/// A new crater within this distance (m) of an equal-or-larger crater is merged into it.
pub const CRATER_MERGE_DIST_M: f32 = 0.8;
/// Demolition-charge crater radius (m): a deep bowl that gives Heavy (green) cover.
pub const DEMO_CRATER_RADIUS_M: f32 = 5.0;
/// Demolition-charge crater depth (m).
pub const DEMO_CRATER_DEPTH_M: f32 = 1.1;
/// Shell craters: radius and depth bounds (m).
pub const SHELL_CRATER_MIN_RADIUS_M: f32 = 1.8;
pub const SHELL_CRATER_MAX_RADIUS_M: f32 = 3.5;
pub const SHELL_CRATER_MIN_DEPTH_M: f32 = 0.25;
pub const SHELL_CRATER_MAX_DEPTH_M: f32 = 0.55;

/// Crater floor (Milestone 32): how much deeper than a crater's sim `depth` the renderer
/// digs its terrain mesh (`poz2-render` `terrain::CRATER_DEPTH_SCALE`).
pub const CRATER_FLOOR_DEPTH_SCALE: f32 = 1.45;
/// Height of a crater's churned-dirt lip on the rim, as a fraction of the dug depth
/// (`terrain::CRATER_LIP_FRACTION`).
pub const CRATER_FLOOR_LIP_FRACTION: f32 = 0.22;
/// Half width of the lip ridge, as a fraction of the crater radius.
pub const CRATER_FLOOR_LIP_WIDTH: f32 = 0.14;
/// Stacked craters dig linearly to this depth (m), then level off softly...
pub const CRATER_FLOOR_STACK_KNEE_M: f32 = 1.4;
/// ...and never reach this one, however many shells land in one spot (no pits).
pub const CRATER_FLOOR_MAX_DEPTH_M: f32 = 2.3;
/// Piled-up rim dirt rises linearly to this height (m), then softly...
pub const CRATER_FLOOR_RAISE_KNEE_M: f32 = 0.35;
/// ...up to this one.
pub const CRATER_FLOOR_MAX_RAISE_M: f32 = 0.6;

/// Vertical ground offset `r` metres from the centre of a crater `radius` wide dug
/// `dug_depth` deep: a bowl `-dug_depth * (1 - (r/R)^2)^1.5` with a churned lip
/// `+0.22 * dug_depth` on the rim, the profile `poz2-render` digs into the terrain mesh.
pub fn crater_floor_profile(r: f32, radius: f32, dug_depth: f32) -> f32 {
    if radius <= 1e-3 || dug_depth <= 0.0 || !r.is_finite() {
        return 0.0;
    }
    let t = r / radius;
    let bowl = if t < 1.0 {
        -dug_depth * (1.0 - t * t).powf(1.5)
    } else {
        0.0
    };
    let u = (t - 1.0) / CRATER_FLOOR_LIP_WIDTH;
    let lip = if u.abs() < 3.0 {
        CRATER_FLOOR_LIP_FRACTION * dug_depth * (-u * u).exp()
    } else {
        0.0
    };
    bowl + lip
}

/// How far past its radius a crater still moves the ground (the outer edge of its lip).
pub fn crater_floor_reach(radius: f32) -> f32 {
    radius * (1.0 + 3.0 * CRATER_FLOOR_LIP_WIDTH)
}

/// Linear up to `knee`, then easing toward `cap` (never reached).
fn crater_floor_soft_cap(x: f32, knee: f32, cap: f32) -> f32 {
    if x <= knee {
        x
    } else {
        knee + (cap - knee) * ((x - knee) / (cap - knee)).tanh()
    }
}

/// The summed displacement of every crater over one spot, levelled off the way the
/// renderer levels stacked digs: never deeper than [`CRATER_FLOOR_MAX_DEPTH_M`], never
/// higher than [`CRATER_FLOOR_MAX_RAISE_M`].
pub fn crater_floor_stack(raw: f32) -> f32 {
    if !raw.is_finite() {
        return 0.0;
    }
    // `tanh` saturates to exactly 1 in `f32` deep in a stack: keep a hair above the cap.
    if raw < 0.0 {
        -crater_floor_soft_cap(-raw, CRATER_FLOOR_STACK_KNEE_M, CRATER_FLOOR_MAX_DEPTH_M)
            .min(CRATER_FLOOR_MAX_DEPTH_M - 0.01)
    } else {
        crater_floor_soft_cap(raw, CRATER_FLOOR_RAISE_KNEE_M, CRATER_FLOOR_MAX_RAISE_M)
            .min(CRATER_FLOOR_MAX_RAISE_M - 0.01)
    }
}

/// Depth (m) of a crater saved before Milestone 26 (`depth == 0`), from its radius
/// (`terrain::legacy_crater_depth`).
pub fn legacy_crater_depth(radius: f32) -> f32 {
    let t = ((radius - SHELL_CRATER_MIN_RADIUS_M)
        / (SHELL_CRATER_MAX_RADIUS_M - SHELL_CRATER_MIN_RADIUS_M))
        .clamp(0.0, 1.0);
    SHELL_CRATER_MIN_DEPTH_M + t * (SHELL_CRATER_MAX_DEPTH_M - SHELL_CRATER_MIN_DEPTH_M)
}

/// A crater blown inside a live incendiary fire within this distance (m) of its centre
/// only scorches the ground: the renderer never dents it (`incendiary_fire_under`).
pub const CRATER_SCORCH_ONLY_FIRE_DIST_M: f32 = 0.75;

/// Crater `(radius, depth)` a blast of `blast_radius` digs: 1.8-3.5 m wide, 0.25-0.55 m deep.
pub fn shell_crater_size(blast_radius: f32) -> (f32, f32) {
    let r = (blast_radius * 0.65).clamp(SHELL_CRATER_MIN_RADIUS_M, SHELL_CRATER_MAX_RADIUS_M);
    let t =
        (r - SHELL_CRATER_MIN_RADIUS_M) / (SHELL_CRATER_MAX_RADIUS_M - SHELL_CRATER_MIN_RADIUS_M);
    (
        r,
        SHELL_CRATER_MIN_DEPTH_M + t * (SHELL_CRATER_MAX_DEPTH_M - SHELL_CRATER_MIN_DEPTH_M),
    )
}

impl SimWorld {
    // ---------------------------------------------------------------- 11. craters

    /// Add a permanent crater (never heals). Within [`CRATER_MERGE_DIST_M`] of an
    /// equal-or-larger crater the new one merges into it (deepening a little); past
    /// [`MAX_CRATERS`] the oldest crater goes.
    pub fn add_crater(&mut self, x: f32, z: f32, radius: f32, depth: f32, heavy_cover: bool) {
        let merge2 = CRATER_MERGE_DIST_M * CRATER_MERGE_DIST_M;
        if let Some(c) = self
            .craters
            .iter_mut()
            .find(|c| dist_sq(c.x, c.z, x, z) <= merge2 && c.radius >= radius - 1e-3)
        {
            c.depth = c.depth.max(depth);
            c.heavy_cover |= heavy_cover;
            return;
        }
        // A bigger blast on top of a smaller crater swallows it.
        self.craters.retain(|c| {
            !(dist_sq(c.x, c.z, x, z) <= merge2 && c.radius < radius && !c.heavy_cover)
        });
        let live: std::collections::BTreeSet<u32> = self.craters.iter().map(|c| c.id).collect();
        self.scorch_only_craters.retain(|id| live.contains(id));
        while self.craters.len() >= MAX_CRATERS {
            let gone = self.craters.remove(0);
            self.scorch_only_craters.remove(&gone.id);
        }
        let id = self.next_fx_id;
        self.next_fx_id += 1;
        let fire2 = CRATER_SCORCH_ONLY_FIRE_DIST_M * CRATER_SCORCH_ONLY_FIRE_DIST_M;
        if self
            .fire_zones
            .iter()
            .any(|f| dist_sq(f.x, f.z, x, z) <= fire2)
        {
            self.scorch_only_craters.insert(id);
        }
        self.craters.push(ShellCrater {
            id,
            x,
            z,
            radius,
            heavy_cover,
            depth,
        });
    }

    /// A demolition charge's deep crater: Heavy cover, [`DEMO_CRATER_RADIUS_M`] wide.
    pub fn add_demolition_crater(&mut self, x: f32, z: f32) {
        self.add_crater(x, z, DEMO_CRATER_RADIUS_M, DEMO_CRATER_DEPTH_M, true);
    }
}

/// Blasts this wide or wider (B-4 203 mm 12 m, Sturmtiger 14 m, plane crashes) dig deep
/// Heavy-cover craters; smaller shells dig Light-cover ones (m).
pub const HEAVY_CRATER_BLAST_RADIUS_M: f32 = 10.0;
/// Radius and depth of a heavy shell crater (m).
pub const HEAVY_CRATER_RADIUS_M: f32 = 4.5;
pub const HEAVY_CRATER_DEPTH_M: f32 = 1.3;

impl SimWorld {
    /// A shell blast of `radius`: heavy shells ([`HEAVY_CRATER_BLAST_RADIUS_M`] and up) dig a
    /// deep Heavy-cover crater. Returns `false` for smaller blasts (the caller digs a Light
    /// one).
    pub(crate) fn m42_heavy_shell_crater(&mut self, x: f32, z: f32, radius: f32) -> bool {
        if radius < HEAVY_CRATER_BLAST_RADIUS_M {
            return false;
        }
        self.add_crater(x, z, HEAVY_CRATER_RADIUS_M, HEAVY_CRATER_DEPTH_M, true);
        true
    }
}
