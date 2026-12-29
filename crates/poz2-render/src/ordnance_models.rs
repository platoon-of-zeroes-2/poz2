//! Smooth, crisp ordnance.
//!
//! JD's playtest: thrown grenades and falling mortar shells hopped eight times a second
//! and were drawn as fat, blurry stand-ins.
//!
//! * **Sub-tick lead.** The sim burns a projectile's fuse in whole 8 Hz ticks
//!   (`fuse_remaining -= SIM_DT`), and every flight pose (hand grenades, smoke, satchels,
//!   rifle grenades, mortar bombs, field-gun and howitzer shells, rocket salvos, off-map
//!   shells) is a function of that fuse. [`lead_grenade`] burns the fuse on by the
//!   render time since the last tick ([`ordnance_lead_secs`]), so each frame draws the
//!   point the round reaches at that moment; at the next tick the sim catches up with
//!   exactly the drawn point, so the flight is continuous at the display rate.
//! * **Retail bodies.** [`OrdnanceArt`] loads the retail projectile `.rgm` of each hand
//!   grenade, rifle grenade, Molotov bottle, mortar bomb and launcher rocket with its own
//!   diffuse and normal textures (mip-mapped, trilinear, anisotropic), at its true size
//!   times [`ORDNANCE_DRAWN_SCALE`], nose on `-Z` so a root that `look_to`s its flight
//!   tangent flies it nose first.

use std::collections::HashMap;

use bevy::prelude::*;
use bevy::render::mesh::{Indices, PrimitiveTopology};
use bevy::render::render_asset::RenderAssetUsages;
use poz2_sim::{ActiveGrenade, Faction, GrenadePayload, SIM_DT};
use poz2_vfs::Vfs;

/// Drawn size of a retail projectile against its true size: a quarter larger, so a
/// grenade still reads at RTS zoom without the old 0.6 m capsule's bulk.
pub(crate) const ORDNANCE_DRAWN_SCALE: f32 = 1.25;

/// Seconds the drawn ordnance runs ahead of the sim's last tick: the accumulator.
/// Never more than one tick, so a hitch never flings a round past where it lands.
pub(crate) fn ordnance_lead_secs(accumulator: f32) -> f32 {
    if accumulator.is_finite() { accumulator.clamp(0.0, SIM_DT) } else { 0.0 }
}

/// Seconds left on `g`'s fuse `lead` seconds after the last tick. The fuse never drops to
/// zero here (the sim detonates at zero), so the round is drawn right at its impact point
/// on the last frame before it bursts.
pub(crate) fn lead_fuse(g: &ActiveGrenade, lead: f32) -> f32 {
    if lead > 0.0 && g.fuse_remaining > 0.0 {
        (g.fuse_remaining - lead).max(1.0e-3_f32.min(g.fuse_remaining))
    } else {
        g.fuse_remaining
    }
}

/// `g` as it stands `lead` seconds after the last tick: its fuse burned on by `lead`.
pub(crate) fn lead_grenade(g: &ActiveGrenade, lead: f32) -> ActiveGrenade {
    let mut out = g.clone();
    out.fuse_remaining = lead_fuse(g, lead);
    out
}

/// A retail projectile body the renderer can fly.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum OrdnanceModel {
    /// US Mk 2 "pineapple" (US Forces and British frags).
    Mk2,
    /// Soviet RGD-33 stick frag.
    Rgd33,
    /// Shock Troops RG-42 can.
    Rg42,
    /// Soviet RPG-43 anti-tank grenade.
    Rpg43,
    /// German Stielhandgranate 24 (Wehrmacht and OKW frags).
    Stielgranate,
    /// Panzergrenadier bundle grenade.
    StielBundle,
    /// British No. 82 Gammon bomb.
    Gammon,
    /// Molotov cocktail bottle (`fx_props/molotov_bottle`; the projectile `.rgm` is empty).
    Molotov,
    /// Grenadier / Volksgrenadier rifle grenade.
    RifleGrenade,
    /// Finned mortar bomb (`shell_mortar_medium`).
    Mortar,
    /// BM-13 Katyusha M-13 rocket.
    Katyusha,
    /// Panzerwerfer / Nebelwerfer 15 cm rocket.
    Panzerwerfer,
    /// Stuka zu Fuss 28/32 cm rocket.
    StukaRocket,
    /// T34 Calliope 4.5 in rocket.
    Calliope,
    /// Land Mattress 3 in rocket.
    LandMattress,
    /// The warhead a Panzerfaust throws.
    PanzerfaustWarhead,
    /// Panzerschreck 88 mm rocket.
    PanzerschreckRocket,
    /// M9 Bazooka 2.36 in rocket.
    BazookaRocket,
    /// PIAT bomb.
    PiatBomb,
}

impl OrdnanceModel {
    /// Every body, in load order.
    pub(crate) const ALL: [OrdnanceModel; 19] = [
        Self::Mk2,
        Self::Rgd33,
        Self::Rg42,
        Self::Rpg43,
        Self::Stielgranate,
        Self::StielBundle,
        Self::Gammon,
        Self::Molotov,
        Self::RifleGrenade,
        Self::Mortar,
        Self::Katyusha,
        Self::Panzerwerfer,
        Self::StukaRocket,
        Self::Calliope,
        Self::LandMattress,
        Self::PanzerfaustWarhead,
        Self::PanzerschreckRocket,
        Self::BazookaRocket,
        Self::PiatBomb,
    ];

    /// The retail `.rgm` of this body.
    pub(crate) fn rgm(self) -> &'static str {
        match self {
            Self::Mk2 => "data/art/armies/aef/projectiles/aef_mk2_pineapple_grenade/aef_mk2_pineapple_grenade.rgm",
            Self::Rgd33 => "data/art/armies/soviet/projectiles/grenade_rgd/grenade_rgd.rgm",
            Self::Rg42 => "data/art/armies/soviet/projectiles/grenade_rg42/grenade_rg42.rgm",
            Self::Rpg43 => "data/art/armies/soviet/projectiles/grenade_rpg43/grenade_rpg43.rgm",
            Self::Stielgranate => "data/art/armies/german/projectiles/stielgranate/stielgranate.rgm",
            Self::StielBundle => "data/art/armies/german/projectiles/stielgranate_bundle/stielgranate_bundle.rgm",
            Self::Gammon => "data/art/armies/british/projectiles/gammon_bomb/gammon_bomb.rgm",
            Self::Molotov => "data/art/fx/fx_mesh/fx_props/molotov_bottle/molotov_bottle.rgm",
            Self::RifleGrenade => "data/art/armies/german/projectiles/rifle_grenade/rifle_grenade.rgm",
            Self::Mortar => "data/art/armies/common/projectiles/shell_mortar_medium/shell_mortar_medium.rgm",
            Self::Katyusha => "data/art/armies/soviet/projectiles/katyusha_rocket/katyusha_rocket.rgm",
            Self::Panzerwerfer => "data/art/armies/german/projectiles/panzerwerfer_rocket/panzerwerfer_rocket.rgm",
            // M85: the Walking Stuka's own 28 cm rocket. The German folder's `stuka_rocket` is
            // the dive bomber's.
            Self::StukaRocket => {
                "data/art/armies/west_german/projectiles/west_german_stuka_rocket/west_german_stuka_rocket.rgm"
            }
            Self::Calliope => "data/art/armies/aef/projectiles/aef_m8_calliope_rocket/aef_m8_calliope_rocket.rgm",
            Self::LandMattress => "data/art/armies/british/projectiles/3in_rocket/3in_rocket.rgm",
            Self::PanzerfaustWarhead => "data/art/armies/german/projectiles/panzerfaust_ammo/panzerfaust_ammo.rgm",
            Self::PanzerschreckRocket => "data/art/armies/german/projectiles/panzerschreck_ammo/panzerschreck_ammo.rgm",
            Self::BazookaRocket => "data/art/armies/aef/projectiles/aef_m9_bazooka_ammo/aef_m9_bazooka_ammo.rgm",
            Self::PiatBomb => "data/art/armies/british/projectiles/piat_rocket/piat_rocket.rgm",
        }
    }

    /// Whether the body flies its narrow end first (shells and rockets); a grenade, a
    /// bottle or a bundle flies its heavy head first.
    pub(crate) fn nose_narrow(self) -> bool {
        matches!(
            self,
            Self::RifleGrenade
                | Self::Mortar
                | Self::Katyusha
                | Self::Panzerwerfer
                | Self::StukaRocket
                | Self::Calliope
                | Self::LandMattress
                | Self::PanzerfaustWarhead
                | Self::PanzerschreckRocket
                | Self::BazookaRocket
                | Self::PiatBomb
        )
    }

    /// Whether this is a launcher rocket (exhaust flame on its tail).
    #[cfg(test)]
    pub(crate) fn is_rocket(self) -> bool {
        matches!(
            self,
            Self::Katyusha | Self::Panzerwerfer | Self::StukaRocket | Self::Calliope | Self::LandMattress
        )
    }

    /// True length (m) of the real munition, for the stand-in when the install is absent.
    #[cfg(test)]
    pub(crate) fn true_len_m(self) -> f32 {
        match self {
            Self::Mk2 => 0.17,
            Self::Rgd33 => 0.30,
            Self::Rg42 => 0.22,
            Self::Rpg43 => 0.32,
            Self::Stielgranate => 0.39,
            Self::StielBundle => 0.34,
            Self::Gammon => 0.17,
            Self::Molotov => 0.31,
            Self::RifleGrenade => 0.14,
            Self::Mortar => 0.37,
            Self::Katyusha => 1.68,
            Self::Panzerwerfer => 0.93,
            Self::StukaRocket => 1.41,
            Self::Calliope => 0.95,
            Self::LandMattress => 1.20,
            Self::PanzerfaustWarhead => 0.24,
            Self::PanzerschreckRocket => 0.66,
            Self::BazookaRocket => 0.63,
            Self::PiatBomb => 0.36,
        }
    }
}

/// The launcher rocket a salvo flies, from the firing squad's or ability's name, else
/// the firing army's own rocket.
pub(crate) fn rocket_model_for(source_name: &str, faction: Option<Faction>) -> OrdnanceModel {
    let name = source_name.to_ascii_lowercase();
    if name.contains("katyusha") || name.contains("bm-13") || name.contains("bm13") {
        OrdnanceModel::Katyusha
    } else if name.contains("panzerwerfer") || name.contains("nebelwerfer") {
        OrdnanceModel::Panzerwerfer
    } else if name.contains("stuka") || name.contains("walking") {
        OrdnanceModel::StukaRocket
    } else if name.contains("calliope") {
        OrdnanceModel::Calliope
    } else if name.contains("mattress") {
        OrdnanceModel::LandMattress
    } else {
        match faction {
            Some(Faction::Wehrmacht) => OrdnanceModel::Panzerwerfer,
            Some(Faction::Okw) => OrdnanceModel::StukaRocket,
            Some(Faction::UsForces) => OrdnanceModel::Calliope,
            Some(Faction::British) => OrdnanceModel::LandMattress,
            _ => OrdnanceModel::Katyusha,
        }
    }
}

/// The retail body of a hand-thrown or rifle-launched projectile: by payload, then the
/// thrower's army. `None` for a satchel (drawn by the satchel parts) and shells.
pub(crate) fn thrown_model_for(g: &ActiveGrenade, faction: Option<Faction>) -> Option<OrdnanceModel> {
    let name = g.source_name.to_ascii_lowercase();
    Some(match g.payload {
        GrenadePayload::Molotov | GrenadePayload::IncendiaryShell => OrdnanceModel::Molotov,
        GrenadePayload::RifleGrenade => OrdnanceModel::RifleGrenade,
        GrenadePayload::BundleGrenade => OrdnanceModel::StielBundle,
        GrenadePayload::SatchelCharge | GrenadePayload::Shell { .. } => return None,
        GrenadePayload::IncendiaryGrenade => OrdnanceModel::Stielgranate,
        GrenadePayload::Blast => {
            if g.is_rg42() {
                OrdnanceModel::Rg42
            } else if name.contains("rpg") || name.contains("anti_tank_grenade") || name.contains("at_grenade") {
                OrdnanceModel::Rpg43
            } else if name.contains("gammon") {
                OrdnanceModel::Gammon
            } else {
                match faction {
                    Some(Faction::Soviet) => OrdnanceModel::Rgd33,
                    Some(Faction::Wehrmacht | Faction::Okw) => OrdnanceModel::Stielgranate,
                    Some(Faction::UsForces | Faction::British) | None => OrdnanceModel::Mk2,
                }
            }
        }
    })
}

/// A retail projectile `.rgm` as one drawn mesh: every submesh merged around its centre,
/// its long axis turned onto local Z with the nose on `-Z`, at its true size times
/// `scale`. Returns the mesh and its drawn length. `None` for an empty model (retail's
/// Molotov projectile is one).
pub(crate) fn ordnance_mesh_from_rgm(model: &poz2_art::RgmModel, scale: f32, nose_narrow: bool) -> Option<(Mesh, f32)> {
    let mut pos: Vec<Vec3> = Vec::new();
    let mut nrm: Vec<Vec3> = Vec::new();
    let mut uvs: Vec<[f32; 2]> = Vec::new();
    let mut idx: Vec<u32> = Vec::new();
    for sub in &model.submeshes {
        if sub.indices.len() < 3 || sub.positions.is_empty() {
            continue;
        }
        let base = pos.len() as u32;
        let pivot = Vec3::from_array(sub.pivot);
        for (i, p) in sub.positions.iter().enumerate() {
            pos.push(Vec3::from_array(*p) + pivot);
            nrm.push(sub.normals.get(i).map_or(Vec3::Y, |n| Vec3::from_array(*n)));
            uvs.push(sub.uvs.get(i).copied().unwrap_or_default());
        }
        idx.extend(
            sub.indices
                .iter()
                .filter(|&&i| (i as usize) < sub.positions.len())
                .map(|i| i + base),
        );
    }
    if idx.len() < 3 {
        return None;
    }
    let (mut lo, mut hi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
    for p in &pos {
        lo = lo.min(*p);
        hi = hi.max(*p);
    }
    let size = hi - lo;
    let centre = (lo + hi) * 0.5;
    // Turn the long axis onto Z (proper rotations, so the winding holds).
    let to_z = if size.y >= size.x && size.y >= size.z {
        // +90 deg about X: y -> z.
        |v: Vec3| Vec3::new(v.x, -v.z, v.y)
    } else if size.x >= size.z {
        // -90 deg about Y: x -> z.
        |v: Vec3| Vec3::new(-v.z, v.y, v.x)
    } else {
        |v: Vec3| v
    };
    let local: Vec<Vec3> = pos.iter().map(|p| to_z(*p - centre)).collect();
    let len = local.iter().map(|p| p.z).fold(f32::MIN, f32::max) - local.iter().map(|p| p.z).fold(f32::MAX, f32::min);
    if len < 1.0e-3 {
        return None;
    }
    let end_radius = |front: bool| {
        local
            .iter()
            .filter(|p| if front { p.z >= len * 0.5 - len * 0.12 } else { p.z <= -len * 0.5 + len * 0.12 })
            .map(|p| Vec2::new(p.x, p.y).length())
            .fold(0.0f32, f32::max)
    };
    // The nose goes to -Z: turn 180 deg about Y when the +Z end is the nose. Retail lays its
    // rockets and bombs along Z, noses on +Z; by width alone a slim motor passed for the nose
    // of a fat rocket and it flew tail first.
    let lies_along_z = size.z > size.x && size.z > size.y;
    let flip = (nose_narrow && lies_along_z) || (end_radius(true) <= end_radius(false)) == nose_narrow;
    let turn = |v: Vec3| if flip { Vec3::new(-v.x, v.y, -v.z) } else { v };
    let positions: Vec<[f32; 3]> = local.iter().map(|p| (turn(*p) * scale).to_array()).collect();
    let normals: Vec<[f32; 3]> = nrm
        .iter()
        .map(|n| turn(to_z(*n)).normalize_or(Vec3::Y).to_array())
        .collect();
    let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default());
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs);
    mesh.insert_indices(Indices::U32(idx));
    let _ = mesh.generate_tangents();
    Some((mesh, len * scale))
}

/// One loaded projectile body.
#[derive(Clone, Debug)]
pub(crate) struct OrdnancePart {
    pub mesh: Handle<Mesh>,
    pub material: Handle<StandardMaterial>,
    /// Drawn length (m) along local Z.
    pub len_m: f32,
}

impl OrdnancePart {
    /// Where the exhaust flame sits behind a rocket body (local `+Z`, past its tail).
    pub(crate) fn tail_local(&self) -> Vec3 {
        Vec3::Z * (self.len_m * 0.5 + 0.08)
    }
}

/// Every retail projectile body the install has, and the textured shell materials the
/// shared lathe / retail shell meshes wear.
#[derive(Resource, Clone, Debug, Default)]
pub(crate) struct OrdnanceArt {
    pub parts: HashMap<OrdnanceModel, OrdnancePart>,
    /// `tex_mortar_shell` for the drawn mortar bomb.
    pub mortar_shell_material: Option<Handle<StandardMaterial>>,
    /// `aef_tex_shell` for drawn gun, howitzer and off-map shells.
    pub gun_shell_material: Option<Handle<StandardMaterial>>,
    /// The Panzerfaust a man fires, whole and spent ([`crate::handheld_at`]).
    pub panzerfaust: Option<([Handle<Mesh>; 2], Handle<StandardMaterial>)>,
}

/// Texture of a retail projectile material, mip-mapped and trilinear (`props::image_from_rgt`).
fn load_texture(vfs: &Vfs, tex_ref: &str, images: &mut Assets<Image>) -> Option<Handle<Image>> {
    let path = crate::props::resolve_prop_rgt(vfs, tex_ref)?;
    let rgt = poz2_art::RgtTexture::parse(&vfs.read(&path).ok()?).ok()?;
    if rgt.width == 0 || rgt.height == 0 || !crate::props::texture_is_gpu_safe(&rgt) {
        return None;
    }
    Some(images.add(crate::props::image_from_rgt(&path, rgt)))
}

/// A retail projectile's textured material: its own diffuse and normal map, a painted
/// steel or glass finish.
fn ordnance_material(
    vfs: &Vfs,
    mat: &poz2_art::RgmMaterial,
    glass: bool,
    images: &mut Assets<Image>,
) -> Option<StandardMaterial> {
    let base = load_texture(vfs, mat.diffuse_tex.as_deref()?, images)?;
    let normal = mat
        .normal_tex
        .as_deref()
        .and_then(|n| load_texture(vfs, n, images));
    Some(StandardMaterial {
        base_color_texture: Some(base),
        normal_map_texture: normal,
        flip_normal_map_y: true,
        perceptual_roughness: if glass { 0.25 } else { 0.55 },
        metallic: if glass { 0.0 } else { 0.35 },
        reflectance: 0.5,
        ..default()
    })
}

/// First material of a parsed model.
fn first_material(model: &poz2_art::RgmModel) -> Option<&poz2_art::RgmMaterial> {
    let name = model.submeshes.first()?.material_name.to_ascii_lowercase();
    model
        .materials
        .get(&name)
        .or_else(|| model.materials.values().next())
}

impl OrdnanceArt {
    /// Load every body of [`OrdnanceModel::ALL`] the install has.
    pub(crate) fn load(
        vfs: &Vfs,
        meshes: &mut Assets<Mesh>,
        materials: &mut Assets<StandardMaterial>,
        images: &mut Assets<Image>,
    ) -> Self {
        let mut art = Self::default();
        for model in OrdnanceModel::ALL {
            let Some(rgm) = vfs.read(model.rgm()).ok().and_then(|b| poz2_art::RgmModel::parse(&b).ok()) else {
                continue;
            };
            let Some((mesh, len_m)) = ordnance_mesh_from_rgm(&rgm, ORDNANCE_DRAWN_SCALE, model.nose_narrow()) else {
                continue;
            };
            let Some(mat) = first_material(&rgm).and_then(|m| ordnance_material(vfs, m, model == OrdnanceModel::Molotov, images)) else {
                continue;
            };
            let material = materials.add(mat);
            if model == OrdnanceModel::Mortar {
                art.mortar_shell_material = Some(material.clone());
            }
            art.parts.insert(model, OrdnancePart { mesh: meshes.add(mesh), material, len_m });
        }
        art.gun_shell_material = vfs
            .read(crate::munition_meshes::RETAIL_GUN_SHELL_RGM)
            .ok()
            .and_then(|b| poz2_art::RgmModel::parse(&b).ok())
            .and_then(|m| first_material(&m).cloned())
            .and_then(|m| ordnance_material(vfs, &m, false, images))
            .map(|m| materials.add(m));
        art.panzerfaust = vfs
            .read(crate::handheld_at::PANZERFAUST_RGM)
            .ok()
            .and_then(|b| poz2_art::RgmModel::parse(&b).ok())
            .and_then(|m| {
                let mat = ordnance_material(vfs, first_material(&m)?, false, images)?;
                let tubes = crate::handheld_at::panzerfaust_meshes(&m)?;
                Some((tubes.map(|t| meshes.add(t)), materials.add(mat)))
            });
        art
    }

    /// The loaded body of `model`, if the install has it.
    pub(crate) fn part(&self, model: OrdnanceModel) -> Option<&OrdnancePart> {
        self.parts.get(&model)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grenade(fuse_total: f32, fuse_remaining: f32) -> ActiveGrenade {
        ActiveGrenade {
            id: 1,
            owner_team: 0,
            start_x: 0.0,
            start_z: 0.0,
            target_x: 20.0,
            target_z: 0.0,
            fuse_total,
            fuse_remaining,
            payload: GrenadePayload::Blast,
            source_player: 0,
            source_name: String::new(),
            source_role: poz2_sim::SquadRole::LineInfantry,
            source_mortar: false,
            source_squad: None,
        }
    }

    #[test]
    fn lead_is_the_tick_remainder_and_never_more_than_a_tick() {
        assert_eq!(ordnance_lead_secs(0.05), 0.05);
        assert_eq!(ordnance_lead_secs(0.4), SIM_DT, "a hitch never flings a round");
        assert_eq!(ordnance_lead_secs(-1.0), 0.0);
        assert_eq!(ordnance_lead_secs(f32::NAN), 0.0);
    }

    #[test]
    fn a_led_fuse_meets_the_next_tick_exactly() {
        // Tick k: fuse 2.0. Just before tick k+1 (lead -> SIM_DT) the drawn fuse equals
        // the sim's fuse after tick k+1, so the drawn round never jumps at a tick.
        let g = grenade(3.0, 2.0);
        let before_tick = lead_grenade(&g, SIM_DT - 1.0e-6);
        let mut after = g.clone();
        after.fuse_remaining -= SIM_DT;
        let at_tick = lead_grenade(&after, 0.0);
        assert!((before_tick.fuse_remaining - at_tick.fuse_remaining).abs() < 1.0e-4);
        // Every 60 Hz frame advances the fuse by its frame time, not in 0.125 s steps.
        let frame = 1.0 / 60.0;
        let mut last = g.fuse_remaining;
        for k in 1..7 {
            let f = lead_grenade(&g, frame * k as f32).fuse_remaining;
            assert!((last - f - frame).abs() < 1.0e-4, "frame {k}: {last} -> {f}");
            last = f;
        }
    }

    /// Drawn ground-track positions of `g` over `frames` 60 Hz frames while the sim burns
    /// its fuse at 8 Hz, drawn with or without the M75 lead.
    fn drawn_track(mut g: ActiveGrenade, frames: usize, led: bool) -> Vec<Vec3> {
        let frame = 1.0 / 60.0;
        let mut acc = 0.0f32;
        let mut out = Vec::new();
        for _ in 0..frames {
            acc += frame;
            while acc >= SIM_DT {
                acc -= SIM_DT;
                g.fuse_remaining -= SIM_DT;
            }
            let lead = if led { ordnance_lead_secs(acc) } else { 0.0 };
            let (p, _, _) = crate::grenade_flight(&lead_grenade(&g, lead));
            out.push(Vec3::new(p.x, p.lift, p.z));
        }
        out
    }

    /// Largest frame-to-frame step against the mean step, and how many frames stood still.
    fn hop_stats(track: &[Vec3]) -> (f32, usize) {
        let steps: Vec<f32> = track.windows(2).map(|w| w[0].distance(w[1])).collect();
        let mean = steps.iter().sum::<f32>() / steps.len() as f32;
        let max = steps.iter().copied().fold(0.0, f32::max);
        (max / mean.max(1.0e-6), steps.iter().filter(|s| **s < 1.0e-5).count())
    }

    #[test]
    fn every_flying_round_moves_every_frame_not_every_tick() {
        // A thrown frag on its retail flight + ground fuse (12 m throw).
        let fuse = poz2_sim::FRAG_GRENADE_FUSE_SECS;
        let mut frag = grenade(fuse, fuse);
        frag.target_x = 12.0;
        // The sim's rocket flight over 90 m (52 m/s).
        let mut rocket = grenade(1.73, 1.73);
        rocket.source_role = poz2_sim::SquadRole::RocketArtillery;
        rocket.payload = GrenadePayload::Shell { radius_dm: 40, damage: 80 };
        rocket.target_x = 90.0;
        let mut rifle = grenade(1.14, 1.14);
        rifle.payload = GrenadePayload::RifleGrenade;
        // The mortar bomb's whole flight (M85: it used to hide for all but the last 14%).
        let mut mortar = grenade(2.1, 2.1);
        mortar.source_mortar = true;
        mortar.source_role = poz2_sim::SquadRole::Mortar;
        mortar.payload = GrenadePayload::Shell { radius_dm: 40, damage: 80 };
        for (name, g, frames) in [("frag", frag, 20), ("rocket", rocket, 100), ("rifle", rifle, 30), ("mortar", mortar, 120)] {
            let (ratio, still) = hop_stats(&drawn_track(g.clone(), frames, true));
            assert!(ratio < 2.0 && still == 0, "{name}: led track hops ({ratio:.2}x, {still} still frames)");
            // The old draw stood still on 6 of every 7.5 frames and leapt on the tick.
            let (ratio, still) = hop_stats(&drawn_track(g, frames, false));
            assert!(ratio > 4.0 && still > frames / 2, "{name}: unled {ratio:.2}x, {still}");
        }
    }

    #[test]
    fn a_led_fuse_stops_short_of_detonation() {
        let g = grenade(1.0, 0.05);
        let led = lead_grenade(&g, SIM_DT);
        assert!(led.fuse_remaining > 0.0 && led.fuse_remaining <= 1.0e-3);
        assert_eq!(lead_grenade(&g, 0.0).fuse_remaining, 0.05);
    }

    #[test]
    fn thrown_bodies_follow_payload_then_army() {
        let mut g = grenade(2.0, 2.0);
        assert_eq!(thrown_model_for(&g, Some(Faction::Soviet)), Some(OrdnanceModel::Rgd33));
        assert_eq!(thrown_model_for(&g, Some(Faction::Wehrmacht)), Some(OrdnanceModel::Stielgranate));
        assert_eq!(thrown_model_for(&g, Some(Faction::Okw)), Some(OrdnanceModel::Stielgranate));
        assert_eq!(thrown_model_for(&g, Some(Faction::UsForces)), Some(OrdnanceModel::Mk2));
        assert_eq!(thrown_model_for(&g, Some(Faction::British)), Some(OrdnanceModel::Mk2));
        g.payload = GrenadePayload::Molotov;
        assert_eq!(thrown_model_for(&g, Some(Faction::Soviet)), Some(OrdnanceModel::Molotov));
        g.payload = GrenadePayload::RifleGrenade;
        assert_eq!(thrown_model_for(&g, Some(Faction::Wehrmacht)), Some(OrdnanceModel::RifleGrenade));
        g.payload = GrenadePayload::BundleGrenade;
        assert_eq!(thrown_model_for(&g, Some(Faction::Wehrmacht)), Some(OrdnanceModel::StielBundle));
        g.payload = GrenadePayload::SatchelCharge;
        assert_eq!(thrown_model_for(&g, Some(Faction::Soviet)), None);
    }

    #[test]
    fn every_launcher_flies_its_own_rocket() {
        assert_eq!(rocket_model_for("katyusha_bm13_squad_mp", None), OrdnanceModel::Katyusha);
        assert_eq!(rocket_model_for("panzerwerfer_squad_mp", None), OrdnanceModel::Panzerwerfer);
        assert_eq!(rocket_model_for("nebelwerfer_42_mp", None), OrdnanceModel::Panzerwerfer);
        assert_eq!(rocket_model_for("stuka_zu_fuss_mp", None), OrdnanceModel::StukaRocket);
        assert_eq!(rocket_model_for("t34_calliope_squad_mp", None), OrdnanceModel::Calliope);
        assert_eq!(rocket_model_for("brit_land_mattress_launcher_squad_mp", None), OrdnanceModel::LandMattress);
        assert_eq!(rocket_model_for("", Some(Faction::UsForces)), OrdnanceModel::Calliope);
        for m in OrdnanceModel::ALL {
            assert_eq!(m.is_rocket(), m.true_len_m() > 0.9, "{m:?}");
        }
    }

    /// A hand-made "stick grenade" along Y: a 0.06 m head at +Y on a thin handle.
    fn stick_model() -> poz2_art::RgmModel {
        let mut positions = Vec::new();
        let ring = |y: f32, r: f32, out: &mut Vec<[f32; 3]>| {
            for k in 0..6 {
                let a = k as f32 / 6.0 * std::f32::consts::TAU;
                out.push([a.cos() * r, y, a.sin() * r]);
            }
        };
        ring(-0.2, 0.012, &mut positions);
        ring(0.1, 0.012, &mut positions);
        ring(0.12, 0.03, &mut positions);
        ring(0.2, 0.03, &mut positions);
        let mut indices = Vec::new();
        for r in 0..3u32 {
            for k in 0..6u32 {
                let (a, b) = (r * 6 + k, r * 6 + (k + 1) % 6);
                indices.extend_from_slice(&[a, b, a + 6, a + 6, b, b + 6]);
            }
        }
        let n = positions.len();
        poz2_art::RgmModel {
            materials: HashMap::new(),
            submeshes: vec![poz2_art::RgmSubmesh {
                name: "stick".into(),
                group_name: String::new(),
                material_name: String::new(),
                part_kind: poz2_art::MeshPartKind::Body,
                pivot: [0.0; 3],
                positions,
                normals: vec![[0.0, 1.0, 0.0]; n],
                uvs: vec![[0.0, 0.0]; n],
                uvs1: Vec::new(),
                own_share: Vec::new(),
                indices,
                joint_indices: Vec::new(),
                joint_weights: Vec::new(),
                bone_palette: Vec::new(),
            }],
            bones: Vec::new(),
            markers: Vec::new(),
        }
    }

    fn z_extent(mesh: &Mesh) -> (f32, f32, f32) {
        let Some(bevy::render::mesh::VertexAttributeValues::Float32x3(p)) = mesh.attribute(Mesh::ATTRIBUTE_POSITION) else {
            panic!("positions");
        };
        let lo = p.iter().map(|v| v[2]).fold(f32::MAX, f32::min);
        let hi = p.iter().map(|v| v[2]).fold(f32::MIN, f32::max);
        let r_front = p
            .iter()
            .filter(|v| v[2] < lo + 0.05)
            .map(|v| v[0].hypot(v[1]))
            .fold(0.0, f32::max);
        (lo, hi, r_front)
    }

    #[test]
    fn a_projectile_mesh_lies_on_z_at_true_size_nose_forward() {
        let model = stick_model();
        // Head first (a grenade): the wide head sits on -Z.
        let (mesh, len) = ordnance_mesh_from_rgm(&model, ORDNANCE_DRAWN_SCALE, false).unwrap();
        assert!((len - 0.4 * ORDNANCE_DRAWN_SCALE).abs() < 1.0e-4, "{len}");
        let (lo, hi, r_front) = z_extent(&mesh);
        assert!((hi - lo - len).abs() < 1.0e-4 && (lo + hi).abs() < 1.0e-4, "centred on Z");
        assert!(r_front > 0.03, "head forward: {r_front}");
        // Narrow end first (a rocket): the thin handle leads.
        let (mesh, _) = ordnance_mesh_from_rgm(&model, 1.0, true).unwrap();
        let (_, _, r_front) = z_extent(&mesh);
        assert!(r_front < 0.02, "nose forward: {r_front}");
    }

    /// A Panzerwerfer's, a Walking Stuka's and a Land Mattress' rocket flew tail first, their
    /// exhaust at the nose: a nose comes to a point, a motor ends in a flat disc.
    #[test]
    fn issue132_live_every_rocket_flies_its_nose_first() {
        let Some(vfs) = crate::ui_font::tests::retail_vfs() else {
            eprintln!("skip: no CoH2 install");
            return;
        };
        for model in OrdnanceModel::ALL.into_iter().filter(|m| m.is_rocket()) {
            let rgm = poz2_art::RgmModel::parse(&vfs.read(model.rgm()).unwrap()).unwrap();
            let raw = rgm.submeshes.iter().flat_map(|s| s.positions.iter().map(|p| p[2])).fold(f32::MIN, f32::max);
            let (mesh, _) = ordnance_mesh_from_rgm(&rgm, 1.0, model.nose_narrow()).unwrap();
            let Some(bevy::render::mesh::VertexAttributeValues::Float32x3(p)) = mesh.attribute(Mesh::ATTRIBUTE_POSITION) else {
                panic!("positions");
            };
            let first = (0..p.len()).min_by(|&a, &b| p[a][2].total_cmp(&p[b][2])).unwrap();
            let was: Vec<[f32; 3]> = rgm.submeshes.iter().flat_map(|s| s.positions.iter().copied()).collect();
            assert!((was[first][2] - raw).abs() < 1.0e-3, "{model:?}: its nose leads");
        }
        // The Walking Stuka's warhead is the fat half, and it is in front.
        let rgm = poz2_art::RgmModel::parse(&vfs.read(OrdnanceModel::StukaRocket.rgm()).unwrap()).unwrap();
        let (mesh, _) = ordnance_mesh_from_rgm(&rgm, 1.0, true).unwrap();
        let Some(bevy::render::mesh::VertexAttributeValues::Float32x3(p)) = mesh.attribute(Mesh::ATTRIBUTE_POSITION) else {
            panic!("positions");
        };
        let widest = |front: bool| p.iter().filter(|v| (v[2] < 0.0) == front).map(|v| v[0].hypot(v[1])).fold(0.0, f32::max);
        assert!(widest(true) > widest(false) * 1.2, "{} before, {} behind", widest(true), widest(false));
    }

    #[test]
    fn live_every_retail_projectile_body_is_true_sized_and_textured() {
        let Some(vfs) = poz2_vfs::discover_coh2_install(None).ok().and_then(|d| Vfs::mount(&d, "english").ok()) else {
            eprintln!("skip: no CoH2 install");
            return;
        };
        let mut meshes = Assets::<Mesh>::default();
        let mut materials = Assets::<StandardMaterial>::default();
        let mut images = Assets::<Image>::default();
        let art = OrdnanceArt::load(&vfs, &mut meshes, &mut materials, &mut images);
        for model in OrdnanceModel::ALL {
            let part = art.part(model).unwrap_or_else(|| panic!("{model:?} not loaded"));
            let want = model.true_len_m() * ORDNANCE_DRAWN_SCALE;
            assert!((part.len_m - want).abs() < want * 0.08, "{model:?}: drawn {} vs {}", part.len_m, want);
            let mat = materials.get(&part.material).unwrap();
            let tex = images.get(mat.base_color_texture.as_ref().unwrap()).unwrap();
            assert!(tex.texture_descriptor.mip_level_count > 1, "{model:?}: no mips");
            // Full retail resolution, never a downscaled mip (the retail mortar bomb's own
            // texture is a 32x8 strip; the Katyusha's 256x128).
            let rgm = poz2_art::RgmModel::parse(&vfs.read(model.rgm()).unwrap()).unwrap();
            let dif = first_material(&rgm).and_then(|m| m.diffuse_tex.clone()).unwrap();
            let path = crate::props::resolve_prop_rgt(&vfs, &dif).unwrap();
            let declared = poz2_art::RgtTexture::declared_size(&vfs.read(&path).unwrap()).unwrap();
            assert_eq!((tex.width(), tex.height()), declared, "{model:?}: {path}");
            let bevy::image::ImageSampler::Descriptor(s) = &tex.sampler else {
                panic!("{model:?}: default sampler");
            };
            assert!(matches!(s.mipmap_filter, bevy::image::ImageFilterMode::Linear), "{model:?}");
            assert!(matches!(s.min_filter, bevy::image::ImageFilterMode::Linear), "{model:?}");
        }
        // Nothing larger than the old stand-ins: a frag is under a quarter metre, a
        // mortar bomb under half a metre, a Katyusha rocket about 2 m.
        assert!(art.part(OrdnanceModel::Mk2).unwrap().len_m < 0.25);
        assert!(art.part(OrdnanceModel::Mortar).unwrap().len_m < 0.5);
        assert!(art.part(OrdnanceModel::Katyusha).unwrap().len_m < 2.2);
        assert!(art.mortar_shell_material.is_some() && art.gun_shell_material.is_some());
    }
}
