//! Craters as cover: which shells dig them, size, depth and merging.
//!
//! *  **Two kinds.** Grenades, mortars, tank and anti-tank guns, howitzers (including ML-20 and
//!    B-4), rockets, railway artillery, Sturmtiger, and AVRE dig Light-cover (yellow) craters.
//!    Only heavy air-dropped bombs, demolition charges, and crashed aircraft dig rare Heavy-cover
//!    (green) craters. Bullets and autocannons only scratch the ground, and nothing digs into ice,
//!    water or a building.
//! *  **Plane crashes.** Aircraft (`stuka_smoke_bomb_mp`
//!    `health_ext/hitpoints` 1000) take fire from flak emplacements and AA vehicles; one
//!    shot down crashes ahead of its track (`stuka_plane_crash_mp`: 240 damage, 6 m), digs a
//!    Heavy-cover impact pit and leaves a smoking [`PlaneCrashSite`].
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use poz2_map::portable_math::PortableMath;
use crate::combat::ordnance_classes::OrdnanceClass;
use crate::*;

/// Permanent craters kept on the battlefield. A new crater past the cap replaces the oldest
/// Light one, or the oldest of all when every crater is Heavy cover.
pub const MAX_CRATERS: usize = 800;
/// How far (m) a crater may stick out of another and still be one with it: two of the same
/// size merge within this distance of each other.
pub const CRATER_MERGE_DIST_M: f32 = 0.8;
/// Demolition-charge crater radius (m): a deep bowl that gives Heavy (green) cover.
pub const DEMO_CRATER_RADIUS_M: f32 = 5.0;
/// Demolition-charge crater depth (m): `explosion_ext/terrain_hit/deformation/vertical_scale`
/// 0.005 of the commando, assault engineer and AVRE charges, times the lowest red level of
/// `simulation/deformdata/mortar_crater.tga` under its neutral 128. (`demo_charge_mp` alone digs
/// less, 0.0015; the sim has one depth for them all.)
pub const DEMO_CRATER_DEPTH_M: f32 = 0.615;
/// Shell craters: radius and depth bounds (m). The depths run from a mortar bomb's
/// (`vertical_scale` 0.0015 on `mortar_crater.tga`) to a satchel charge's (0.004).
pub const SHELL_CRATER_MIN_RADIUS_M: f32 = 2.0;
pub const SHELL_CRATER_MAX_RADIUS_M: f32 = 3.2;
pub const SHELL_CRATER_MIN_DEPTH_M: f32 = 0.18;
pub const SHELL_CRATER_MAX_DEPTH_M: f32 = 0.45;

/// How much deeper than a crater's sim `depth` the ground is dug, here and in the terrain
/// mesh (`poz2-render` `terrain::CRATER_DEPTH_SCALE` is this one). The depths above are the
/// game's own, so nothing is added.
pub const CRATER_FLOOR_DEPTH_SCALE: f32 = 1.0;
/// Height of a crater's churned-dirt lip on the rim, as a fraction of the dug depth
/// (`terrain::CRATER_LIP_FRACTION`).
pub const CRATER_FLOOR_LIP_FRACTION: f32 = 0.22;
/// Half width of the lip ridge, as a fraction of the crater radius.
pub const CRATER_FLOOR_LIP_WIDTH: f32 = 0.14;
/// Stacked craters dig linearly to this depth (m), just past the deepest single one, then
/// level off softly...
pub const CRATER_FLOOR_STACK_KNEE_M: f32 = 0.64;
/// ...and never reach this one, however many shells land in one spot (no pits). The game
/// limits its stacking too (`terrain_hit/deformation/limited` true on every crater) but its
/// limit is in no file: 0.9 is chosen, half as deep again as the deepest single crater.
pub const CRATER_FLOOR_MAX_DEPTH_M: f32 = 0.9;
/// Piled-up rim dirt rises linearly to this height (m), then softly...
pub const CRATER_FLOOR_RAISE_KNEE_M: f32 = 0.2;
/// ...up to this one, knee-high to a soldier. Chosen like the depth above.
pub const CRATER_FLOOR_MAX_RAISE_M: f32 = 0.3;

/// Vertical ground offset `r` metres from the centre of a crater `radius` wide dug
/// `dug_depth` deep: a bowl `-dug_depth * (1 - (r/R)^2)^1.5` with a churned lip
/// `+0.22 * dug_depth` on the rim, the profile `poz2-render` digs into the terrain mesh.
pub fn crater_floor_profile(r: f32, radius: f32, dug_depth: f32) -> f32 {
    if radius <= 1e-3 || dug_depth <= 0.0 || !r.is_finite() {
        return 0.0;
    }
    let t = r / radius;
    let bowl = if t < 1.0 {
        -dug_depth * (1.0 - t * t).ppowf(1.5)
    } else {
        0.0
    };
    let u = (t - 1.0) / CRATER_FLOOR_LIP_WIDTH;
    let lip = if u.abs() < 3.0 {
        CRATER_FLOOR_LIP_FRACTION * dug_depth * (-u * u).pexp()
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
        knee + (cap - knee) * ((x - knee) / (cap - knee)).ptanh()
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

/// Ground a capture point's pedestal stands on: craters fade out toward it, so no bomb leaves
/// the pedestal hanging over a hole.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FlatGround {
    pub x: f32,
    pub z: f32,
    pub radius: f32,
}

/// How far (m) past a pedestal the ground takes to give way to a crater in full.
const PEDESTAL_EASE_M: f32 = 1.5;

/// Half width (m) of a capture point's pedestal: `entity_blueprint_ext/simbox/scale` of
/// `victory_point`, `territory_fuel_point_mp`, `territory_munitions_point_mp` and
/// `territory_point_mp`.
pub(crate) fn pedestal_radius_m(kind: PointKind) -> f32 {
    match kind {
        PointKind::Victory => 2.0,
        PointKind::Fuel | PointKind::Munition => 1.4,
        PointKind::Strategic => 1.3,
    }
}

/// The ground under every capture point of the match.
pub fn point_pedestals(world: &SimWorld) -> Vec<FlatGround> {
    world.points.iter().map(FlatGround::under).collect()
}

impl FlatGround {
    fn under(point: &CapturePoint) -> Self {
        Self {
            x: point.x,
            z: point.z,
            radius: pedestal_radius_m(point.kind),
        }
    }
}

/// The share of a crater's dig and rim the ground at `(x, z)` takes: none on a pedestal, all
/// of it from [`PEDESTAL_EASE_M`] past one.
pub fn crater_ground_share(flat: &[FlatGround], x: f32, z: f32) -> f32 {
    flat.iter()
        .map(|f| share_beside(f, x, z))
        .fold(1.0, f32::min)
}

fn share_beside(f: &FlatGround, x: f32, z: f32) -> f32 {
    let reach = f.radius + PEDESTAL_EASE_M;
    let d2 = dist_sq(x, z, f.x, f.z);
    if d2 >= reach * reach {
        return 1.0;
    }
    let t = ((d2.sqrt() - f.radius) / PEDESTAL_EASE_M).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Radii (m) of the shallowest and the deepest shell crater of those saves.
const LEGACY_CRATER_RADII_M: (f32, f32) = (1.8, 3.5);

/// Depth (m) of a crater saved before Milestone 26 (`depth == 0`), from its radius.
pub fn legacy_crater_depth(radius: f32) -> f32 {
    let (min, max) = LEGACY_CRATER_RADII_M;
    let t = ((radius - min) / (max - min)).clamp(0.0, 1.0);
    SHELL_CRATER_MIN_DEPTH_M + t * (SHELL_CRATER_MAX_DEPTH_M - SHELL_CRATER_MIN_DEPTH_M)
}

/// A crater blown inside a live incendiary fire within this distance (m) of its centre
/// only scorches the ground: the renderer never dents it (`incendiary_fire_under`).
pub const CRATER_SCORCH_ONLY_FIRE_DIST_M: f32 = 0.75;

/// Light crater `(radius, depth)` a blast of `blast_radius` digs: 2.0-3.2 m in radius,
/// [`SHELL_CRATER_MIN_DEPTH_M`] to [`SHELL_CRATER_MAX_DEPTH_M`] deep.
pub fn shell_crater_size(blast_radius: f32) -> (f32, f32) {
    let r = (blast_radius * 0.65).clamp(SHELL_CRATER_MIN_RADIUS_M, SHELL_CRATER_MAX_RADIUS_M);
    let t =
        (r - SHELL_CRATER_MIN_RADIUS_M) / (SHELL_CRATER_MAX_RADIUS_M - SHELL_CRATER_MIN_RADIUS_M);
    (
        r,
        SHELL_CRATER_MIN_DEPTH_M + t * (SHELL_CRATER_MAX_DEPTH_M - SHELL_CRATER_MIN_DEPTH_M),
    )
}

/// Blasts this wide or wider (B-4 203 mm 12 m, Sturmtiger 14 m, plane crashes) dig deep
/// Heavy-cover craters whatever fired them (m).
pub const HEAVY_CRATER_BLAST_RADIUS_M: f32 = 10.0;
/// Radius of the crater a 12 m blast (B-4) digs (m).
pub const HEAVY_CRATER_RADIUS_M: f32 = 4.5;
/// Depth of a heavy air-dropped bomb's crater (m): `stuka_airstrike_bomb`, `vertical_scale`
/// 0.004 on `offmap_artillery_crater.tga`, the full 128 levels deep.
pub const HEAVY_CRATER_DEPTH_M: f32 = 0.51;
/// Heavy craters: radius bounds (m).
pub const HEAVY_CRATER_MIN_RADIUS_M: f32 = 3.5;
pub const HEAVY_CRATER_MAX_RADIUS_M: f32 = 5.5;
/// Crater radius per metre of a heavy shell's blast.
const HEAVY_CRATER_PER_BLAST_M: f32 = HEAVY_CRATER_RADIUS_M / 12.0;

/// A shell or charge of this much damage digs a crater however narrow its blast is: an
/// armour-piercing 75 mm shell reaches half a metre. The Luchs and the SdKfz 222 deal 16 to 20.
const CRATER_SHELL_DAMAGE: f32 = 80.0;
/// A weaker one digs when its blast is this wide (m) ...
const CRATER_BLAST_RADIUS_M: f32 = 2.2;
/// ... and no mere spray of bullets (a strafing run deals 17 over 4 m) or fire (an incendiary
/// grenade 10).
const CRATER_BLAST_DAMAGE: f32 = 30.0;

/// What a crater gives ([`SimWorld::dynamic_craters`]): a hole blown in the ground during the
/// match, cover for whoever stands in it against fire from every side.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct DynamicCrater {
    /// Never used again, and new when a heavier shell digs an old crater deeper.
    pub id: u32,
    pub x: f32,
    pub z: f32,
    pub radius: f32,
    /// [`CoverLevel::Light`] (yellow) or [`CoverLevel::Heavy`] (green).
    pub cover: CoverLevel,
    /// The [`SimWorld::tick`] it was dug.
    pub created_tick: u32,
    /// A plane shot down lies in it.
    pub is_aircraft_wreck: bool,
}

/// What the match remembers of a crater beside its [`ShellCrater`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct CraterRecord {
    pub created_tick: u32,
    pub is_aircraft_wreck: bool,
}

/// The cover inside `c`.
pub fn crater_cover(c: &ShellCrater) -> CoverLevel {
    if c.heavy_cover {
        CoverLevel::Heavy
    } else {
        CoverLevel::Light
    }
}

/// The best cover `craters` give a man at `(x, z)`.
pub fn cover_in_craters(craters: &[ShellCrater], x: f32, z: f32) -> CoverLevel {
    let mut best = CoverLevel::Open;
    for c in craters {
        if dist_sq(x, z, c.x, c.z) <= c.radius * c.radius {
            if c.heavy_cover {
                return CoverLevel::Heavy;
            }
            best = CoverLevel::Light;
        }
    }
    best
}

/// Whether a blast throws up enough ground for a crater.
pub fn blast_digs_crater(radius: f32, damage: f32) -> bool {
    radius > 0.0
        && (damage >= CRATER_SHELL_DAMAGE
            || radius >= CRATER_BLAST_RADIUS_M && damage >= CRATER_BLAST_DAMAGE)
}

/// Whether what `source_name` fired digs a rare Heavy-cover (green) crater: only heavy
/// air-dropped bombs and demolition charges (crashed aircraft dig green cover explicitly on
/// impact). Howitzers (ML-20, B-4), railway artillery, Sturmtiger, AVRE, and rockets all dig
/// Light-cover (yellow) craters, matching retail CoH2.
pub fn digs_heavy_crater(_class: OrdnanceClass, source_name: &str) -> bool {
    let lower = source_name.to_ascii_lowercase();
    const EXCLUDED: [&str; 5] = [
        "smoke",
        "incendiary",
        "fragmentation",
        "anti_tank_bomb",
        "anti-tank bomb",
    ];
    if crate::combat::ordnance_classes::has_any(&lower, &EXCLUDED) {
        return false;
    }
    const HEAVY: [&str; 12] = [
        "demolition",
        "demo charge",
        "demo_charge",
        "heavy bomb",
        "strategic bomb",
        "strategic_bomb",
        "bombing run",
        "precision bomb",
        "dive bomb",
        "tactical_bomber_bombs",
        "250kg",
        "500kg",
    ];
    crate::combat::ordnance_classes::has_any(&lower, &HEAVY)
}

/// Heavy crater `(radius, depth)` a blast of `blast_radius` digs: 3.5-5.5 m in radius.
pub fn heavy_crater_size(blast_radius: f32) -> (f32, f32) {
    let r = blast_radius * HEAVY_CRATER_PER_BLAST_M;
    let r = r.clamp(HEAVY_CRATER_MIN_RADIUS_M, HEAVY_CRATER_MAX_RADIUS_M);
    (r, HEAVY_CRATER_DEPTH_M)
}

impl SimWorld {
    /// Every crater dug so far and still on the field, oldest first: what gives cover, for the
    /// renderer and the interface.
    pub fn dynamic_craters(&self) -> Vec<DynamicCrater> {
        let craters = self.craters.iter();
        craters
            .map(|c| {
                let known = self.crater_records.get(&c.id);
                DynamicCrater {
                    id: c.id,
                    x: c.x,
                    z: c.z,
                    radius: c.radius,
                    cover: crater_cover(c),
                    created_tick: known.map_or(0, |r| r.created_tick),
                    is_aircraft_wreck: known.is_some_and(|r| r.is_aircraft_wreck),
                }
            })
            .collect()
    }

    /// Open, dry ground a man can stand on: a shell digs a crater there. Ice cracks instead,
    /// water closes over, and houses and rock stay as they are.
    pub fn ground_takes_craters(&self, x: f32, z: f32) -> bool {
        !self.nav.is_blocked_world(x, z)
            && !self.site_on_ice(x, z, 0.0)
            && self.map.water_class_at(x, z) == poz2_map::WaterDepthClass::Dry
    }

    /// The crater a blast of `radius` and `damage` at `(x, z)` leaves, if any, by what fired it.
    pub(crate) fn blast_crater(&mut self, x: f32, z: f32, radius: f32, damage: f32, source: &str) {
        use crate::indirect::base_artillery::BaseShellKind;
        if !blast_digs_crater(radius, damage) || self.m22.blast_base_shell == Some(BaseShellKind::Airburst) {
            return;
        }
        // BUG-238: the base 25-pounders never dig green cover.
        let class = self.m55.blast_class.unwrap_or_else(|| {
            crate::combat::ordnance_classes::classify_ordnance(source, None, damage, radius)
        });
        if self.m22.blast_base_shell.is_none() && digs_heavy_crater(class, source) {
            let (r, depth) = heavy_crater_size(radius);
            self.add_crater(x, z, r, depth, true);
        } else {
            let (r, depth) = shell_crater_size(radius);
            self.add_crater(x, z, r, depth, false);
        }
    }

    /// A shell, mortar, rocket or satchel blast of `radius` leaves a permanent crater, by its
    /// width alone: Heavy cover from [`HEAVY_CRATER_BLAST_RADIUS_M`] up, else Light.
    #[cfg(test)]
    pub(crate) fn spawn_crater(&mut self, x: f32, z: f32, radius: f32) {
        use crate::indirect::base_artillery::BaseShellKind;
        // BUG-238 (M66): an Anvil airburst bursts in the air and leaves no crater; a base
        // 25-pounder shell leaves at most a Light (yellow) one, never green cover.
        let base = self.m22.blast_base_shell;
        if base == Some(BaseShellKind::Airburst) {
            return;
        }
        let heavy = base.is_none() && radius >= HEAVY_CRATER_BLAST_RADIUS_M;
        let (r, depth) = if heavy {
            heavy_crater_size(radius)
        } else {
            shell_crater_size(radius)
        };
        self.add_crater(x, z, r, depth, heavy);
    }

    /// Dig a permanent crater (never heals) where the ground takes one
    /// ([`Self::ground_takes_craters`]). Returns the crater now there.
    pub fn add_crater(
        &mut self,
        x: f32,
        z: f32,
        radius: f32,
        depth: f32,
        heavy_cover: bool,
    ) -> Option<u32> {
        self.ground_takes_craters(x, z)
            .then(|| self.dig_crater(x, z, radius, depth, heavy_cover))
    }

    /// [`Self::add_crater`] on any ground.
    ///
    /// One that lies in an older crater, but for [`CRATER_MERGE_DIST_M`], is one with it, and
    /// one that covers older craters no better than itself takes their place, so shells on one
    /// spot leave one crater. Past [`MAX_CRATERS`] the oldest Light crater goes.
    pub(crate) fn dig_crater(
        &mut self,
        x: f32,
        z: f32,
        radius: f32,
        depth: f32,
        heavy_cover: bool,
    ) -> u32 {
        // How far a crater of radius `r` sticks out of one of radius `of`, their middles that
        // far apart.
        let within = |c: &ShellCrater, r: f32, of: f32| {
            let slack = of - r + CRATER_MERGE_DIST_M;
            slack >= 0.0 && dist_sq(c.x, c.z, x, z) <= slack * slack
        };
        let covers = |c: &&mut ShellCrater| {
            c.radius >= radius - 1e-3 && c.heavy_cover >= heavy_cover && within(c, radius, c.radius)
        };
        if let Some(c) = self.craters.iter_mut().find(covers) {
            c.depth = c.depth.max(depth);
            return c.id;
        }
        // A bigger blast on top of a smaller crater swallows it, a heavy one a Light crater of
        // any size on the same spot.
        self.craters.retain(|c| {
            let same_spot = dist_sq(c.x, c.z, x, z) <= CRATER_MERGE_DIST_M * CRATER_MERGE_DIST_M;
            let gone = heavy_cover >= c.heavy_cover
                && (within(c, c.radius, radius) || same_spot && heavy_cover && !c.heavy_cover);
            !gone
        });
        while self.craters.len() >= MAX_CRATERS {
            let oldest = self.craters.iter().position(|c| !c.heavy_cover);
            self.craters.remove(oldest.unwrap_or(0));
        }
        let live: std::collections::BTreeSet<u32> = self.craters.iter().map(|c| c.id).collect();
        self.scorch_only_craters.retain(|id| live.contains(id));
        self.crater_records.retain(|id, _| live.contains(id));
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
        let record = CraterRecord {
            created_tick: self.tick as u32,
            is_aircraft_wreck: false,
        };
        self.crater_records.insert(id, record);
        self.craters.push(ShellCrater {
            id,
            x,
            z,
            radius,
            heavy_cover,
            depth,
        });
        id
    }

    /// A demolition charge's deep crater: Heavy cover, [`DEMO_CRATER_RADIUS_M`] wide.
    pub fn add_demolition_crater(&mut self, x: f32, z: f32) {
        self.add_crater(x, z, DEMO_CRATER_RADIUS_M, DEMO_CRATER_DEPTH_M, true);
    }

    /// The pit a shot-down plane digs and lies in: Heavy cover. `None` where it goes down on
    /// ice, in water or on a building.
    pub(crate) fn add_plane_crash_pit(&mut self, x: f32, z: f32, radius: f32, depth: f32) -> Option<u32> {
        let id = self.add_crater(x, z, radius, depth, true)?;
        if let Some(r) = self.crater_records.get_mut(&id) {
            r.is_aircraft_wreck = true;
        }
        Some(id)
    }

    /// A signature of the craters that changes with each one dug, deepened or gone.
    pub(crate) fn crater_epoch(&self) -> u64 {
        self.craters.iter().fold(0, |h, c| {
            let one = u64::from(c.id) << 1 | u64::from(c.heavy_cover);
            (h ^ one).wrapping_mul(0x0000_0100_0000_01b3)
        })
    }

    pub(crate) fn hash_craters(&self, h: &mut u64) {
        use crate::match_play::queued_orders::mix_u64;
        for c in self.dynamic_craters() {
            mix_u64(h, u64::from(c.x.to_bits()) << 32 | u64::from(c.z.to_bits()));
            let kind = u64::from(c.cover == CoverLevel::Heavy) << 1 | u64::from(c.is_aircraft_wreck);
            mix_u64(h, u64::from(c.radius.to_bits()) << 32 | u64::from(c.id));
            mix_u64(h, u64::from(c.created_tick) << 2 | kind);
        }
    }
}
