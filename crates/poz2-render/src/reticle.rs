//! Targeting circles, range rings and strike corridors drawn the
//! way the base game draws them (BUG-297).
//!
//! Retail describes every ability reticle in `attrib/ui_reticule/*.rgd` and draws it with
//! the sprites of `data/art/ui_visuals/targeting`:
//!
//! - a barrage circle (`ability_target_*_barrage`) is a pattern repeated round the rim: one
//!   `target_arrow_red` pointing in, then four or five `target_rectangle_red` ticks, with 8
//!   repeats on an 81 mm mortar, 16 on field artillery and 22 on a 152 mm;
//! - a range circle (`ability_range_default`) is a sparse row of the same ticks, 0.6 to the
//!   metre, crawling round at 1.5 degrees a second;
//! - a grenade circle (`ability_target_grenade_positive` / `_negative`) is a soft
//!   `target_aoe_grenade` disc inside a `target_ring` rim, green in range and red out of it;
//! - a directional ability (`ability_target_directional_skill_shot`) is a line of
//!   `directional_arrow_03` chevrons ending in a `directional_arrow_02` head.
//!
//! [`ReticleCanvas`] collects those sprites as ground-hugging quads while the aim systems
//! run; [`flush_reticle_canvas`] turns them into one mesh per sprite. Without an install the
//! sprites are drawn procedurally in the same shapes.

use std::collections::{BTreeMap, HashMap};
use std::f32::consts::TAU;

use bevy::prelude::*;
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::asset::RenderAssetUsages;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use bevy::camera::visibility::NoFrustumCulling;

use crate::air_aim::{self, Border, DASH_GAP_M, DASH_M, DASH_WIDTH_M};

/// Height over the ground (m): above the fog sheet, so a strike into the fog still shows.
pub(crate) const RETICLE_LIFT: f32 = 0.58;
/// Retail's territory border lines.
/// PT-13: widths of a firing cone's side lines and of its range-marked far arc.
pub(crate) const CONE_SIDE_WIDTH_M: f32 = 0.35;
pub(crate) const CONE_ARC_DEPTH_M: f32 = 0.75;
/// How strongly a cone's outline is drawn: a guide on the ground, not a wall.
pub(crate) const CONE_LINE_ALPHA: f32 = 0.55;
const TERRITORY_ART: &str = "data/art/ui_visuals/territory";
/// Where the solid line runs across the border sprites (`V`), how wide the sprite is laid
/// and how often it repeats: retail's `uv_scale` of 0.15 is one sprite every 6.7 m.
pub(crate) const CAPTURE_LINE_V: f32 = 0.30;
pub(crate) const CAPTURE_LINE_WIDTH_M: f32 = 1.4;
const CAPTURE_LINE_REPEAT_M: f32 = 1.0 / 0.15;
/// Ticks between two arrows of a barrage circle (`ability_target_artillery_barrage`).
pub(crate) const TICKS_PER_ARROW: usize = 5;
/// Retail `ability_range_default`: ticks per metre of circumference.
pub(crate) const RANGE_TICKS_PER_M: f32 = 0.6;
/// Retail `ability_range_default` `rotation_rate`, degrees a second.
pub(crate) const RANGE_CRAWL_DEG_PER_SEC: f32 = 1.5;
/// Retail `ability_target_grenade_*`: the rim takes the outer tenth of the circle.
pub(crate) const GRENADE_RIM_INNER: f32 = 0.9;

/// A sprite of `data/art/ui_visuals/targeting`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) enum ReticleSprite {
    TickRed,
    TickGreen,
    TickAmber,
    ArrowRed,
    ArrowGreen,
    DotRed,
    DotWhite,
    /// The soft disc inside a grenade circle (white: tinted by its vertices).
    AoeDisc,
    RingRed,
    RingGreen,
    ChevronRed,
    HeadRed,
    ChevronGreen,
    /// Edge line of a firing cone, and its far arc with range marks.
    ConeSide,
    ConeArc,
    /// M71: the edge of a capture circle, white for tinting, and its soft inner falloff.
    TerritoryLine,
    TerritoryGlow,
}

impl ReticleSprite {
    pub(crate) const ALL: [Self; 17] = [
        Self::TickRed,
        Self::TickGreen,
        Self::TickAmber,
        Self::ArrowRed,
        Self::ArrowGreen,
        Self::DotRed,
        Self::DotWhite,
        Self::AoeDisc,
        Self::RingRed,
        Self::RingGreen,
        Self::ChevronRed,
        Self::HeadRed,
        Self::ChevronGreen,
        Self::ConeSide,
        Self::ConeArc,
        Self::TerritoryLine,
        Self::TerritoryGlow,
    ];

    /// The retail sprite.
    pub(crate) fn retail_path(self) -> String {
        let stem = match self {
            Self::TickRed => "target_rectangle_red",
            Self::TickGreen => "target_rectangle_green",
            Self::TickAmber => "target_rectangle_orange",
            Self::ArrowRed => "target_arrow_red",
            Self::ArrowGreen => "target_arrow_green",
            Self::DotRed => "target_circle_red",
            Self::DotWhite => "target_circle_white",
            Self::AoeDisc => "target_aoe_grenade",
            Self::RingRed => "target_ring_red",
            Self::RingGreen => "target_ring",
            Self::ChevronRed => "directional_arrow_03_red",
            Self::HeadRed => "directional_arrow_02_red",
            Self::ChevronGreen => "directional_arrow_green",
            Self::ConeSide => "target_cone_of_fire_line_yellow",
            Self::ConeArc => "target_cone_of_fire_line_yellow_artillery",
            Self::TerritoryLine => return format!("{TERRITORY_ART}/territory_line_dashed_alternate.rgt"),
            Self::TerritoryGlow => return format!("{TERRITORY_ART}/territory_line_dashed.rgt"),
        };
        format!("data/art/ui_visuals/targeting/{stem}.rgt")
    }

    /// Strips repeat along `U`.
    fn repeats(self) -> bool {
        matches!(
            self,
            Self::RingRed
                | Self::RingGreen
                | Self::ConeSide
                | Self::ConeArc
                | Self::TerritoryLine
                | Self::TerritoryGlow
        )
    }

    /// Stand-in colour and coverage at `(u, v)` when no install is mounted, in the shape of
    /// the retail sprite.
    fn procedural(self, u: f32, v: f32) -> ([u8; 3], f32) {
        let soft = |d: f32| (0.5 - d * 24.0).clamp(0.0, 1.0);
        let rect = |hw: f32, hh: f32| soft(((u - 0.5).abs() - hw).max((v - 0.5).abs() - hh));
        // A triangle whose tip is at `u = 0.2` and base at `u = 0.8`.
        let arrow = soft(((v - 0.5).abs() - (u - 0.2) * 0.38).max(u - 0.8));
        let chevron = |tip: f32, depth: f32| {
            let back = (v - 0.5).abs() * 1.1;
            soft((tip + back - u).max(u - tip - back - depth).max((v - 0.5).abs() - 0.42))
        };
        let rim = ((v - 0.2) * 0.8).clamp(0.0, 0.5) + 0.5 * (1.0 - ((v - 0.82).abs() * 14.0).min(1.0));
        let red = [246, 84, 50];
        let green = [130, 206, 70];
        match self {
            Self::TickRed => (red, rect(0.14, 0.07)),
            Self::TickGreen => (green, rect(0.14, 0.07)),
            Self::TickAmber => ([255, 176, 70], rect(0.14, 0.07)),
            Self::ArrowRed => (red, arrow),
            Self::ArrowGreen => (green, arrow),
            Self::DotRed => (red, soft((u - 0.5).hypot(v - 0.5) - 0.12)),
            Self::DotWhite => ([255; 3], soft((u - 0.5).hypot(v - 0.5) - 0.12)),
            Self::AoeDisc => ([255; 3], 0.73 * (1.0 - (u - 0.5).hypot(v - 0.5) / 0.38).clamp(0.0, 1.0)),
            Self::RingRed => (red, rim),
            Self::RingGreen => (green, rim),
            Self::ChevronRed => (red, chevron(0.2, 0.3)),
            Self::HeadRed => (red, chevron(0.1, 0.5)),
            Self::ChevronGreen => (green, chevron(0.1, 0.4)),
            Self::ConeSide => ([235, 196, 40], soft((v - 0.5).abs() - 0.22)),
            Self::ConeArc => {
                let mark = if (u * 4.0).fract() < 0.06 { 0.85 } else { 0.4 };
                ([255, 178, 50], soft((v - mark * 0.5 - 0.12).abs() - mark * 0.5))
            }
            Self::TerritoryLine => {
                let line = soft((v - CAPTURE_LINE_V).abs() - 0.05);
                let tick = if (u * 12.0).fract() < 0.45 { soft((v - 0.48).abs() - 0.16) } else { 0.0 };
                ([255; 3], line.max(tick))
            }
            Self::TerritoryGlow => {
                let inward = ((v - CAPTURE_LINE_V) / 0.6).clamp(0.0, 1.0);
                ([255; 3], if v < CAPTURE_LINE_V { 0.0 } else { 0.6 * (1.0 - inward) })
            }
        }
    }

    fn procedural_rgba(self, size: u32) -> Vec<u8> {
        (0..size * size)
            .flat_map(|i| {
                let at = |p: u32| (p as f32 + 0.5) / size as f32;
                let ([r, g, b], a) = self.procedural(at(i % size), at(i / size));
                [r, g, b, (a * 255.0) as u8]
            })
            .collect()
    }

    /// The sprite, and whether it came from the live archives.
    fn image(self, vfs: Option<&poz2_vfs::Vfs>) -> (Image, bool) {
        let retail = vfs.and_then(|v| {
            let rgt = poz2_art::RgtTexture::parse(&v.read(&self.retail_path()).ok()?).ok()?;
            (rgt.width > 0 && rgt.height > 0).then(|| (rgt.width, rgt.height, rgt.decode_rgba8()))
        });
        let live = retail.is_some();
        let (width, height, rgba) = retail.unwrap_or_else(|| (64, 64, self.procedural_rgba(64)));
        let mut image = Image::new(
            Extent3d { width, height, depth_or_array_layers: 1 },
            TextureDimension::D2,
            rgba,
            TextureFormat::Rgba8UnormSrgb,
            RenderAssetUsages::RENDER_WORLD,
        );
        crate::props::attach_mip_chain(&mut image, crate::props::MipMode::Color);
        let u = if self.repeats() {
            bevy::image::ImageAddressMode::Repeat
        } else {
            bevy::image::ImageAddressMode::ClampToEdge
        };
        image.sampler = bevy::image::ImageSampler::Descriptor(bevy::image::ImageSamplerDescriptor {
            address_mode_u: u,
            address_mode_v: bevy::image::ImageAddressMode::ClampToEdge,
            mag_filter: bevy::image::ImageFilterMode::Linear,
            min_filter: bevy::image::ImageFilterMode::Linear,
            mipmap_filter: bevy::image::ImageFilterMode::Linear,
            anisotropy_clamp: 16,
            ..default()
        });
        (image, live)
    }
}

/// What a circle or corridor means, in the base game's two colours.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ReticleTone {
    /// Shells, bombs and bullets: red.
    Strike,
    /// Throws, smoke, recon, repairs and call-ins: green.
    Support,
    /// The order would be refused here: red, with a crossed centre.
    Refused,
}

impl ReticleTone {
    fn tick(self) -> ReticleSprite {
        if self == Self::Support { ReticleSprite::TickGreen } else { ReticleSprite::TickRed }
    }

    fn arrow(self) -> ReticleSprite {
        if self == Self::Support { ReticleSprite::ArrowGreen } else { ReticleSprite::ArrowRed }
    }

    fn rim(self) -> ReticleSprite {
        if self == Self::Support { ReticleSprite::RingGreen } else { ReticleSprite::RingRed }
    }

    /// The colour of its dashed borders (linear).
    pub(crate) fn rgb(self) -> [f32; 3] {
        // data-driven-ok: the hues of retail's red and green targeting sprites, for POZ2's dashes
        if self == Self::Support { [0.22, 0.85, 0.12] } else { [1.0, 0.09, 0.03] }
    }

    /// The same on a map.
    pub(crate) fn map_rgb(self) -> [u8; 3] {
        // data-driven-ok: as above
        if self == Self::Support { [120, 240, 96] } else { [255, 84, 60] }
    }

    fn chevron(self) -> ReticleSprite {
        if self == Self::Support { ReticleSprite::ChevronGreen } else { ReticleSprite::ChevronRed }
    }

    fn head(self) -> ReticleSprite {
        if self == Self::Support { ReticleSprite::ChevronGreen } else { ReticleSprite::HeadRed }
    }
}

/// Repeats of the arrow-and-ticks pattern round a circle of `radius` metres. Retail gives
/// each weapon its own count (6 m mortar 8, 12 m artillery 16, 16 m 152 mm 22), which is one
/// arrow every 4.7 m of rim.
pub(crate) fn barrage_ring_repeats(radius: f32) -> usize {
    const ARROW_EVERY_M: f32 = 4.7;
    ((TAU * radius / ARROW_EVERY_M).round() as usize).clamp(4, 60)
}

/// Ticks round a range circle of `radius` metres.
pub(crate) fn range_ring_ticks(radius: f32) -> usize {
    ((TAU * radius * RANGE_TICKS_PER_M).round() as usize).clamp(12, 360)
}

#[derive(Debug, Default, Clone)]
pub(crate) struct ReticleBatch {
    pub positions: Vec<[f32; 3]>,
    pub uvs: Vec<[f32; 2]>,
    pub colors: Vec<[f32; 4]>,
    pub indices: Vec<u32>,
}

/// The reticle sprites drawn this frame.
#[derive(Resource, Debug, Default)]
pub(crate) struct ReticleCanvas {
    pub batches: BTreeMap<ReticleSprite, ReticleBatch>,
    /// Seconds, for the crawl of a range circle and the march of chevrons.
    pub clock: f32,
    /// The local player's colour (linear): the faint fill of his circles.
    pub team: [f32; 3],
    /// Range circles already drawn this frame (two systems may ask for the same one).
    rings: std::collections::HashSet<[i32; 3]>,
}

/// Ground height at `(x, z)`.
type Ground<'a> = &'a dyn Fn(f32, f32) -> f32;

impl ReticleCanvas {
    fn push(&mut self, sprite: ReticleSprite, ground: Ground<'_>, verts: &[(Vec2, [f32; 2])], rgba: [f32; 4], idx: &[u32]) {
        let batch = self.batches.entry(sprite).or_default();
        let base = batch.positions.len() as u32;
        for (p, uv) in verts {
            batch.positions.push([p.x, ground(p.x, p.y) + RETICLE_LIFT, p.y]);
            batch.uvs.push(*uv);
            batch.colors.push(rgba);
        }
        batch.indices.extend(idx.iter().map(|i| base + i));
    }

    /// One sprite centred on `at`, its `-U` side (where retail's arrows point) toward
    /// `dir`, `len` metres along `dir` and `across` wide.
    pub(crate) fn sprite(&mut self, s: ReticleSprite, ground: Ground<'_>, at: Vec2, dir: Vec2, len: f32, across: f32, alpha: f32) {
        let (f, r) = (dir * len * 0.5, dir.perp() * across * 0.5);
        let verts = [
            (at + f - r, [0.0, 0.0]),
            (at + f + r, [0.0, 1.0]),
            (at - f + r, [1.0, 1.0]),
            (at - f - r, [1.0, 0.0]),
        ];
        self.push(s, ground, &verts, [1.0, 1.0, 1.0, alpha], &[0, 1, 2, 0, 2, 3]);
    }

    /// A band along `line` between the offsets `inner` (`V` 0) and `outer` (`V` 1) to its
    /// left, the sprite repeating every `tile` metres.
    fn band(&mut self, s: ReticleSprite, ground: Ground<'_>, line: &[(Vec2, Vec2)], tile: f32, alpha: f32) {
        let mut verts = Vec::with_capacity(line.len() * 2);
        let mut along = 0.0;
        for (i, (inner, outer)) in line.iter().enumerate() {
            if i > 0 {
                along += outer.distance(line[i - 1].1);
            }
            let u = along / tile.max(0.1);
            verts.push((*inner, [u, 0.0]));
            verts.push((*outer, [u, 1.0]));
        }
        let idx: Vec<u32> = (0..line.len().saturating_sub(1) as u32)
            .flat_map(|i| [2 * i, 2 * i + 1, 2 * i + 3, 2 * i, 2 * i + 3, 2 * i + 2])
            .collect();
        self.push(s, ground, &verts, [1.0, 1.0, 1.0, alpha], &idx);
    }

    /// A `target_ring` rim between `inner` and `outer` metres.
    pub(crate) fn rim(&mut self, s: ReticleSprite, ground: Ground<'_>, c: Vec2, inner: f32, outer: f32, alpha: f32) {
        let n = ((outer * 4.0) as usize).clamp(32, 160);
        let line: Vec<(Vec2, Vec2)> = (0..=n)
            .map(|i| {
                let d = Vec2::from_angle(i as f32 / n as f32 * TAU);
                (c + d * inner, c + d * outer)
            })
            .collect();
        self.band(s, ground, &line, 3.0, alpha);
    }

    /// The share `from..to` (0..1, clockwise from `+Z`) of a capture circle whose solid line
    /// runs at `radii`, one radius per heading. A whole number of sprites goes round, so the
    /// ring has no seam.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn capture_arc(
        &mut self,
        s: ReticleSprite,
        ground: Ground<'_>,
        c: Vec2,
        radii: &[f32],
        from: f32,
        to: f32,
        rgba: [f32; 4],
    ) {
        let n = radii.len();
        if n < 3 || to <= from {
            return;
        }
        let outer = CAPTURE_LINE_V * CAPTURE_LINE_WIDTH_M;
        let widest = radii.iter().copied().fold(0.0, f32::max);
        let repeats = (TAU * widest / CAPTURE_LINE_REPEAT_M).round().max(1.0);
        // Both ends, and every heading between them.
        let (a, b) = (from * n as f32, to * n as f32);
        let mut stops = vec![a];
        stops.extend((a.floor() as usize + 1..b.ceil() as usize).map(|i| i as f32));
        stops.push(b);
        let mut verts = Vec::with_capacity(stops.len() * 2);
        for at in stops {
            let i = at.floor() as usize;
            let r = radii[i % n].lerp(radii[(i + 1) % n], at.fract());
            let (sin, cos) = (at / n as f32 * TAU).sin_cos();
            let out = Vec2::new(sin, cos);
            let u = at / n as f32 * repeats;
            verts.push((c + out * (r + outer), [u, 0.0]));
            verts.push((c + out * (r + outer - CAPTURE_LINE_WIDTH_M).max(0.1), [u, 1.0]));
        }
        let idx: Vec<u32> = (0..(verts.len() / 2 - 1) as u32)
            .flat_map(|i| [2 * i, 2 * i + 1, 2 * i + 3, 2 * i, 2 * i + 3, 2 * i + 2])
            .collect();
        self.push(s, ground, &verts, rgba, &idx);
    }

    /// The faint fill of a circle: `target_aoe_grenade` in `rgb`, laid on the ground in
    /// rings so it follows every rise.
    pub(crate) fn fill(&mut self, ground: Ground<'_>, c: Vec2, radius: f32, rgb: [f32; 3], alpha: f32) {
        /// The sprite's disc reaches this far from its centre (pixels 51 to 204 of 256).
        const SPRITE_REACH: f32 = 0.3;
        let rings = ((radius / 2.0).ceil() as usize).clamp(2, 12);
        let segs = 36usize;
        let mut verts = vec![(c, [0.5, 0.5])];
        for ring in 1..=rings {
            let f = ring as f32 / rings as f32;
            for i in 0..segs {
                let d = Vec2::from_angle(i as f32 / segs as f32 * TAU);
                let uv = Vec2::splat(0.5) + d * SPRITE_REACH * f;
                verts.push((c + d * radius * f, uv.to_array()));
            }
        }
        let at = |ring: usize, i: usize| (1 + (ring - 1) * segs + i % segs) as u32;
        let mut idx = Vec::new();
        for i in 0..segs {
            idx.extend([0, at(1, i), at(1, i + 1)]);
            for ring in 1..rings {
                idx.extend([at(ring, i), at(ring + 1, i), at(ring + 1, i + 1)]);
                idx.extend([at(ring, i), at(ring + 1, i + 1), at(ring, i + 1)]);
            }
        }
        self.push(ReticleSprite::AoeDisc, ground, &verts, [rgb[0], rgb[1], rgb[2], alpha], &idx);
    }

    /// Retail's barrage circle: arrows pointing in, ticks between them.
    pub(crate) fn barrage_ring(&mut self, ground: Ground<'_>, c: Vec2, radius: f32, tone: ReticleTone, alpha: f32) {
        let cells = barrage_ring_repeats(radius) * (TICKS_PER_ARROW + 1);
        // Retail's quads are 0.40 wide (along the radius) by 0.35; the sprite fills about
        // half of one, so two cells of rim make an arrow as wide as its gap.
        let across = TAU * radius / cells as f32 * 2.0;
        let len = across * 0.40 / 0.35;
        for i in 0..cells {
            let out = Vec2::from_angle(i as f32 / cells as f32 * TAU);
            let sprite = if i % (TICKS_PER_ARROW + 1) == 0 { tone.arrow() } else { tone.tick() };
            self.sprite(sprite, ground, c + out * radius, -out, len, across, alpha);
        }
    }

    /// Retail's range circle: a sparse crawling row of ticks.
    pub(crate) fn range_ring(&mut self, ground: Ground<'_>, c: Vec2, radius: f32, sprite: ReticleSprite, alpha: f32) {
        let key = [c.x, c.y, radius].map(|v| (v * 10.0).round() as i32);
        if radius <= 1.0 || !self.rings.insert(key) {
            return;
        }
        let n = range_ring_ticks(radius);
        let turn = (self.clock * RANGE_CRAWL_DEG_PER_SEC).to_radians();
        for i in 0..n {
            let out = Vec2::from_angle(turn + i as f32 / n as f32 * TAU);
            self.sprite(sprite, ground, c + out * radius, -out, 1.35, 3.6, alpha);
        }
    }

    /// The inner edge of a dead zone: a red rim facing in over a second ring of ticks.
    pub(crate) fn dead_zone(&mut self, ground: Ground<'_>, c: Vec2, radius: f32) {
        if radius <= 0.5 {
            return;
        }
        self.rim(ReticleSprite::RingRed, ground, c, (radius - 1.6).max(0.0), radius, 0.8);
        self.range_ring(ground, c, radius + 0.7, ReticleSprite::TickRed, 0.95);
    }

    /// The centre mark: a dot with four ticks pointing at it, or a cross when refused.
    pub(crate) fn crosshair(&mut self, ground: Ground<'_>, c: Vec2, size: f32, tone: ReticleTone) {
        let refused = tone == ReticleTone::Refused;
        let turn = if refused { TAU / 8.0 } else { 0.0 };
        let reach = if refused { 0.45 } else { 1.0 };
        for q in 0..4 {
            let out = Vec2::from_angle(turn + q as f32 * TAU / 4.0);
            self.sprite(tone.tick(), ground, c + out * size * reach, -out, size * 3.2, size * 2.6, 1.0);
        }
        if !refused {
            self.sprite(ReticleSprite::DotWhite, ground, c, Vec2::X, size * 1.6, size * 1.6, 0.95);
        }
    }

    /// The whole blast circle at the cursor: team-tinted fill, the retail rim pattern, a
    /// dashed inner ring where the blast is deadliest, and the centre mark.
    pub(crate) fn blast(&mut self, ground: Ground<'_>, c: Vec2, radius: f32, tone: ReticleTone) {
        let rgb = if tone == ReticleTone::Refused { [1.0, 0.1, 0.05] } else { self.team };
        self.fill(ground, c, radius, rgb, 0.5);
        self.barrage_ring(ground, c, radius, tone, 1.0);
        self.inner_ring(ground, c, radius * 0.5, tone);
        self.centre_mark(ground, c, radius, tone);
    }

    /// A border in crisp dashes of one colour (linear). Nothing beside the line itself is
    /// touched: no glow, no fill (#130).
    pub(crate) fn dashed(&mut self, ground: Ground<'_>, border: &Border, rgb: [f32; 3], alpha: f32) {
        let rgba = [rgb[0], rgb[1], rgb[2], alpha];
        for (line, closed) in border.lines() {
            for dash in air_aim::dashes(&line, closed, DASH_M, DASH_GAP_M, 0.8) {
                let mut verts = Vec::with_capacity(dash.len() * 2);
                for (i, p) in dash.iter().enumerate() {
                    let (before, after) = (dash[i.saturating_sub(1)], dash[(i + 1).min(dash.len() - 1)]);
                    let side = (after - before).normalize_or_zero().perp() * DASH_WIDTH_M * 0.5;
                    // The middle of the white dot: solid, so the edges of the dash are the mesh's.
                    verts.push((*p + side, [0.5, 0.5]));
                    verts.push((*p - side, [0.5, 0.5]));
                }
                let idx: Vec<u32> = (0..dash.len() as u32 - 1)
                    .flat_map(|i| [2 * i, 2 * i + 1, 2 * i + 3, 2 * i, 2 * i + 3, 2 * i + 2])
                    .collect();
                self.push(ReticleSprite::DotWhite, ground, &verts, rgba, &idx);
            }
        }
    }

    /// The circle something is called on: its dashed border and the mark in the middle.
    pub(crate) fn called(&mut self, ground: Ground<'_>, c: Vec2, radius: f32, tone: ReticleTone) {
        self.dashed(ground, &Border::Ring { at: c, radius }, tone.rgb(), 1.0);
        self.centre_mark(ground, c, radius, tone);
    }

    /// The mark in the middle of a circle.
    pub(crate) fn centre_mark(&mut self, ground: Ground<'_>, c: Vec2, radius: f32, tone: ReticleTone) {
        self.crosshair(ground, c, (radius * 0.09).clamp(0.35, 0.9), tone);
    }

    /// The dashed ring inside a circle.
    fn inner_ring(&mut self, ground: Ground<'_>, c: Vec2, radius: f32, tone: ReticleTone) {
        let n = ((TAU * radius / 1.1).round() as usize).clamp(10, 48);
        let turn = -(self.clock * 6.0).to_radians();
        for i in 0..n {
            let out = Vec2::from_angle(turn + i as f32 / n as f32 * TAU);
            // A tick turned along the ring is a dash.
            self.sprite(tone.tick(), ground, c + out * radius, out.perp(), 1.9, 1.5, 0.6);
        }
    }

    /// Retail's throw circle (`ability_target_grenade_positive` / `_negative`): the soft
    /// disc, the `target_ring` rim, and the centre mark.
    pub(crate) fn throw(&mut self, ground: Ground<'_>, c: Vec2, radius: f32, tone: ReticleTone) {
        let rgb = if tone == ReticleTone::Support { [0.0, 0.87, 0.0] } else { [0.87, 0.02, 0.0] };
        self.fill(ground, c, radius, rgb, 0.49);
        self.rim(tone.rim(), ground, c, radius * GRENADE_RIM_INNER, radius, 0.85);
        self.inner_ring(ground, c, radius * 0.5, tone);
        self.crosshair(ground, c, (radius * 0.09).clamp(0.3, 0.7), tone);
    }

    /// A straight row of chevrons from `a` to `b`, marching toward `b`, with the arrowhead
    /// at the end.
    pub(crate) fn chevrons(&mut self, ground: Ground<'_>, a: Vec2, b: Vec2, width: f32, tone: ReticleTone) {
        let Some(dir) = (b - a).try_normalize() else {
            return;
        };
        let len = a.distance(b);
        let pitch = width * 1.15;
        let march = (self.clock * 2.0).rem_euclid(pitch);
        // Centres run from half a sprite in, so no chevron sticks out of the lane's start.
        let first = width * 0.375;
        let mut d = first + march;
        while d < len - width * 0.9 {
            // Fade in at the start, so marching chevrons do not pop.
            let alpha = ((d - first) / pitch).clamp(0.0, 1.0) * 0.8;
            self.sprite(tone.chevron(), ground, a + dir * d, dir, width * 0.75, width * 1.1, alpha);
            d += pitch;
        }
        self.sprite(tone.head(), ground, b - dir * width * 0.5, dir, width * 1.1, width * 1.7, 1.0);
    }

    /// The edge of a straight strike lane: glowing rims facing in along all four sides of
    /// `corners` (in order round the lane).
    pub(crate) fn lane(&mut self, ground: Ground<'_>, corners: [Vec2; 4], tone: ReticleTone) {
        let glow = (corners[0].distance(corners[1]) * 0.2).clamp(0.6, 2.0);
        let mid = corners.iter().sum::<Vec2>() / 4.0;
        for i in 0..4 {
            let (p, q) = (corners[i], corners[(i + 1) % 4]);
            let n = ((p.distance(q) / 2.0).ceil() as usize).max(1);
            let edge = (q - p).normalize_or_zero();
            let into = if edge.perp().dot(mid - p) > 0.0 { edge.perp() } else { -edge.perp() };
            let line: Vec<(Vec2, Vec2)> = (0..=n)
                .map(|k| {
                    let at = p.lerp(q, k as f32 / n as f32);
                    (at + into * glow, at)
                })
                .collect();
            self.band(tone.rim(), ground, &line, 3.0, 0.9);
        }
    }

    /// A firing cone's edges: `target_cone_of_fire_line_yellow` down both sides and the
    /// range-marked line along the far arc.
    pub(crate) fn cone(&mut self, ground: Ground<'_>, apex: Vec2, yaw: f32, range: f32, half_arc: f32, alpha: f32) {
        // PT-13: thin lines; at 0.7 m and 1.4 m they read as painted stripes.
        const WIDTH_M: f32 = CONE_SIDE_WIDTH_M;
        let at = |ang: f32, r: f32| apex + Vec2::new(ang.sin(), ang.cos()) * r;
        for ang in [yaw - half_arc, yaw + half_arc] {
            let across = Vec2::new(ang.cos(), -ang.sin()) * WIDTH_M * 0.5;
            let n = ((range / 2.0).ceil() as usize).max(1);
            let line: Vec<(Vec2, Vec2)> = (0..=n)
                .map(|k| {
                    let p = at(ang, range * k as f32 / n as f32);
                    (p - across, p + across)
                })
                .collect();
            self.band(ReticleSprite::ConeSide, ground, &line, 8.0, alpha);
        }
        let n = ((2.0 * half_arc * range / 1.5).ceil() as usize).max(8);
        // The sprite's solid line is at `V` 0.2 and its marks hang below: marks inward.
        let line: Vec<(Vec2, Vec2)> = (0..=n)
            .map(|k| {
                let ang = yaw - half_arc + 2.0 * half_arc * k as f32 / n as f32;
                (at(ang, range + CONE_ARC_DEPTH_M * 0.2), at(ang, range - CONE_ARC_DEPTH_M * 0.8))
            })
            .collect();
        self.band(ReticleSprite::ConeArc, ground, &line, 12.0, alpha);
    }

    /// Sprites of `s` drawn this frame (quads, not strips).
    #[cfg(test)]
    pub(crate) fn quads(&self, s: ReticleSprite) -> usize {
        self.batches.get(&s).map_or(0, |b| b.indices.len() / 6)
    }
}

/// One ground mesh and material per sprite.
#[derive(Resource)]
pub(crate) struct ReticleAssets {
    slots: HashMap<ReticleSprite, (Entity, Handle<Mesh>)>,
}

/// Startup: load the targeting sprites and spawn their (hidden) ground meshes.
pub(crate) fn setup_reticle_assets(
    mut commands: Commands,
    vfs_res: Option<Res<crate::VfsResource>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
) {
    let vfs = vfs_res.as_ref().map(|v| v.vfs.as_ref());
    let mut slots = HashMap::new();
    let mut retail = 0;
    for (order, sprite) in ReticleSprite::ALL.into_iter().enumerate() {
        let (image, live) = sprite.image(vfs);
        retail += usize::from(live);
        let material = materials.add(StandardMaterial {
            base_color: Color::WHITE,
            base_color_texture: Some(images.add(image)),
            alpha_mode: AlphaMode::Blend,
            unlit: true,
            cull_mode: None,
            double_sided: true,
            // The fill lies under the rims, rims under ticks and arrows.
            // Capture circles lie under them all.
            depth_bias: match sprite {
                ReticleSprite::TerritoryGlow => 4.0,
                ReticleSprite::TerritoryLine => 4.5,
                ReticleSprite::AoeDisc => 5.0,
                _ => 6.0 + order as f32 * 0.1,
            },
            fog_enabled: false,
            ..default()
        });
        let mesh = meshes.add(batch_mesh(ReticleBatch::default()));
        let entity = commands
            .spawn((
                Mesh3d(mesh.clone()),
                MeshMaterial3d(material),
                Transform::IDENTITY,
                Visibility::Hidden,
                // The mesh moves with the cursor; its first bounds would cull it.
                NoFrustumCulling,
                bevy::light::NotShadowCaster,
                bevy::light::NotShadowReceiver,
            ))
            .id();
        slots.insert(sprite, (entity, mesh));
    }
    info!("M70 reticles: {retail} of {} targeting sprites from the retail archive", ReticleSprite::ALL.len());
    commands.insert_resource(ReticleAssets { slots });
}

fn batch_mesh(b: ReticleBatch) -> Mesh {
    let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default());
    let b = if b.positions.is_empty() {
        // An empty vertex buffer is not a valid mesh: one triangle of no size.
        ReticleBatch {
            positions: vec![[0.0, -80.0, 0.0]; 3],
            uvs: vec![[0.0; 2]; 3],
            colors: vec![[0.0; 4]; 3],
            indices: vec![0, 1, 2],
        }
    } else {
        b
    };
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0.0f32, 1.0, 0.0]; b.positions.len()]);
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, b.positions);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, b.uvs);
    mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, b.colors);
    mesh.insert_indices(Indices::U32(b.indices));
    mesh
}

/// After every aim system: upload the sprites drawn this frame, hide the rest, and start the
/// next frame with an empty canvas.
pub(crate) fn flush_reticle_canvas(
    time: Res<Time>,
    mut canvas: ResMut<ReticleCanvas>,
    assets: Option<Res<ReticleAssets>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut shown: Query<&mut Visibility>,
) {
    let mut batches = std::mem::take(&mut canvas.batches);
    canvas.rings.clear();
    canvas.clock = time.elapsed_secs_wrapped();
    let Some(assets) = assets else {
        return;
    };
    for (sprite, (entity, mesh)) in &assets.slots {
        let batch = batches.remove(sprite).filter(|b| !b.indices.is_empty());
        if let Ok(mut vis) = shown.get_mut(*entity) {
            vis.set_if_neq(if batch.is_some() { Visibility::Visible } else { Visibility::Hidden });
        }
        if let Some(batch) = batch {
            crate::engine_helpers::put(&mut meshes, mesh, batch_mesh(batch));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flat(_: f32, _: f32) -> f32 {
        2.0
    }

    /// The pattern counts of `attrib/ui_reticule` for circles of the same size.
    #[test]
    fn bug297_barrage_circles_repeat_like_retail() {
        for (radius, retail) in [(6.0, 8), (12.0, 16), (16.5, 22)] {
            assert_eq!(barrage_ring_repeats(radius), retail, "{radius} m");
        }
        let mut ink = ReticleCanvas::default();
        ink.barrage_ring(&flat, Vec2::new(10.0, -4.0), 12.0, ReticleTone::Strike, 1.0);
        assert_eq!(ink.quads(ReticleSprite::ArrowRed), 16);
        assert_eq!(ink.quads(ReticleSprite::TickRed), 16 * TICKS_PER_ARROW);
        // Every arrow points at the centre: its `U` 0 side is the nearer one.
        let b = &ink.batches[&ReticleSprite::ArrowRed];
        for quad in b.positions.chunks(4).zip(b.uvs.chunks(4)) {
            let d = |i: usize| (quad.0[i][0] - 10.0).hypot(quad.0[i][2] + 4.0);
            assert_eq!((quad.1[0][0], quad.1[2][0]), (0.0, 1.0));
            assert!(d(0) < d(2), "{quad:?}");
        }
    }

    #[test]
    fn bug297_blast_circle_has_fill_rim_inner_ring_and_crosshair() {
        let mut ink = ReticleCanvas { team: [0.1, 0.3, 0.9], ..default() };
        ink.blast(&flat, Vec2::ZERO, 10.0, ReticleTone::Strike);
        let fill = &ink.batches[&ReticleSprite::AoeDisc];
        assert!(fill.colors.iter().all(|c| c[..3] == [0.1, 0.3, 0.9] && c[3] <= 0.5), "a faint team fill");
        assert!(fill.positions.iter().all(|p| p[0].hypot(p[2]) <= 10.01 && p[1] == 2.0 + RETICLE_LIFT));
        assert_eq!(ink.quads(ReticleSprite::DotWhite), 1, "centre dot");
        let rim = barrage_ring_repeats(10.0) * TICKS_PER_ARROW;
        assert!(ink.quads(ReticleSprite::TickRed) > rim + 4, "rim ticks, inner dashes and crosshair");
        // Support is green, a refused point red with a cross and no dot.
        let mut ok = ReticleCanvas::default();
        ok.throw(&flat, Vec2::ZERO, 5.0, ReticleTone::Support);
        assert!(ok.quads(ReticleSprite::RingGreen) > 0 && ok.quads(ReticleSprite::RingRed) == 0);
        let mut no = ReticleCanvas::default();
        no.throw(&flat, Vec2::ZERO, 5.0, ReticleTone::Refused);
        assert!(no.quads(ReticleSprite::RingRed) > 0 && no.quads(ReticleSprite::RingGreen) == 0);
        assert_eq!(no.quads(ReticleSprite::DotWhite), 0);
    }

    #[test]
    fn bug297_range_circle_is_retail_spaced_crawls_and_draws_once() {
        let first = |clock: f32| {
            let mut ink = ReticleCanvas { clock, ..default() };
            ink.range_ring(&flat, Vec2::ZERO, 80.0, ReticleSprite::TickRed, 1.0);
            ink.range_ring(&flat, Vec2::ZERO, 80.0, ReticleSprite::TickRed, 1.0);
            let b = &ink.batches[&ReticleSprite::TickRed];
            (b.indices.len() / 6, Vec2::new(b.positions[0][0], b.positions[0][2]))
        };
        let (n, p0) = first(0.0);
        assert_eq!(n, (TAU * 80.0 * 0.6).round() as usize, "0.6 ticks a metre, one ring");
        let (_, p1) = first(1.0);
        let turned = p0.angle_to(p1).to_degrees();
        assert!((turned - RANGE_CRAWL_DEG_PER_SEC).abs() < 0.01, "{turned} degrees in a second");
        let mut none = ReticleCanvas::default();
        none.range_ring(&flat, Vec2::ZERO, 0.0, ReticleSprite::TickRed, 1.0);
        assert!(none.batches.is_empty());
    }

    #[test]
    fn bug297_firing_cone_lines_follow_the_arc() {
        let mut ink = ReticleCanvas::default();
        ink.cone(&flat, Vec2::ZERO, 0.0, 40.0, 0.5, 1.0);
        let arc = &ink.batches[&ReticleSprite::ConeArc];
        for p in &arc.positions {
            let (r, a) = (p[0].hypot(p[2]), p[0].atan2(p[2]));
            assert!((38.8..=40.4).contains(&r) && a.abs() <= 0.501, "r {r} a {a}");
        }
        let side = &ink.batches[&ReticleSprite::ConeSide];
        assert!(side.positions.iter().all(|p| p[2] > -0.3 && p[0].hypot(p[2]) <= 40.1));
    }

    /// Every sprite has a visible stand-in, and the live archives hold every retail one.
    #[test]
    fn bug297_every_targeting_sprite_is_in_the_live_archives() {
        for s in ReticleSprite::ALL {
            let px = s.procedural_rgba(64);
            assert!(px.chunks(4).any(|p| p[3] > 150), "{s:?} stand-in shows");
        }
        let Some(vfs) = poz2_vfs::discover_coh2_install(None)
            .ok()
            .and_then(|dir| poz2_vfs::Vfs::mount(&dir, "english").ok())
        else {
            return;
        };
        for s in ReticleSprite::ALL {
            let (image, live) = s.image(Some(&vfs));
            assert!(live, "{} is read", s.retail_path());
            assert!(image.texture_descriptor.size.width >= 32);
        }
    }

    /// The canvas empties every frame; only drawn sprites show.
    #[test]
    fn bug297_flush_shows_drawn_sprites_and_clears_the_canvas() {
        let mut app = App::new();
        app.init_resource::<Time>()
            .init_resource::<Assets<Mesh>>()
            .init_resource::<Assets<Image>>()
            .init_resource::<Assets<StandardMaterial>>()
            .init_resource::<ReticleCanvas>()
            .add_systems(Startup, setup_reticle_assets)
            .add_systems(PostUpdate, flush_reticle_canvas);
        app.update();
        app.world_mut().resource_mut::<ReticleCanvas>().blast(&flat, Vec2::ZERO, 6.0, ReticleTone::Strike);
        app.update();
        let slot = |app: &App, s| app.world().resource::<ReticleAssets>().slots[&s].clone();
        let vis = |app: &App, s| *app.world().get::<Visibility>(slot(app, s).0).unwrap();
        assert_eq!(vis(&app, ReticleSprite::ArrowRed), Visibility::Visible);
        assert_eq!(vis(&app, ReticleSprite::ArrowGreen), Visibility::Hidden);
        let mesh = slot(&app, ReticleSprite::ArrowRed).1;
        assert!(app.world().resource::<Assets<Mesh>>().get(&mesh).unwrap().count_vertices() >= 4 * 8);
        assert!(app.world().get::<NoFrustumCulling>(slot(&app, ReticleSprite::ArrowRed).0).is_some());
        app.update();
        assert_eq!(vis(&app, ReticleSprite::ArrowRed), Visibility::Hidden, "gone once the aim is");
    }
}
