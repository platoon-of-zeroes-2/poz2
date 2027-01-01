//! Milestone 85: structures stand as retail has them.
//!
//! One retail model holds all its structure can ever be: the whole tent and the burnt one,
//! an empty weapon rack and the same rack full of Brens, the crates a command post is built
//! from. Its animator says which parts belong to which state and holds them in place with a
//! clip; the model by itself lies as its artist left it. Drawn like that, the Company Post
//! was the heap of parts it is built from under three huts at once (the whole one, the
//! shot-up one and the burnt-out one), and the racks' Brens and PIATs lay two metres under
//! the ground.
//!
//! [`read`] sorts a model out: which parts each [`Look`] draws, and where they stand in it.
//! A [`Dressed`] entity draws a structure for something in the simulation, and [`keep_up`]
//! changes what it draws as that takes damage, is repaired or is fitted out. How a structure
//! comes to stand there is told in [`crate::construction`].

use std::collections::HashMap;

use bevy::prelude::*;
use poz2_art::{MeshPartKind, RgaArchive, RgaClip, RgmBone, RgmModel, RgmSubmesh, RgoAnimator, RgoRest};
use poz2_sim::{BaseModule, BaseModuleKind, BaseModuleState, BuildingId, BuildingKind, BunkerUpgrade, FieldDefense, PlacedBuilding, StructureId};
use poz2_vfs::Vfs;

use crate::scouted::Known;
use crate::units::{self, UnitArtKind, UnitRenderLibrary};
use crate::structure_flak::{self, Flak, FlakParts, Moves};
use crate::{SimResource, construction};

pub(crate) struct StructureLooksPlugin;

impl Plugin for StructureLooksPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(PostUpdate, keep_up.before(crate::seated::seat_parts));
    }
}

/// How much of a structure is left. Retail's structures look worse from two thirds of their
/// health down, and worse again from one third.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum Wear {
    #[default]
    Whole,
    Worn,
    Battered,
    Wrecked,
}

impl Wear {
    pub const ALL: [Self; 4] = [Self::Whole, Self::Worn, Self::Battered, Self::Wrecked];

    /// What has no health at all, as the weapon racks of the US Forces, cannot be harmed.
    pub fn of(hp: f32, max_hp: f32) -> Self {
        let left = if max_hp > 0.0 { hp / max_hp } else { 1.0 };
        match left {
            _ if left <= 0.0 => Self::Wrecked,
            _ if left <= 0.33 => Self::Battered,
            _ if left <= 0.66 => Self::Worn,
            _ => Self::Whole,
        }
    }

    /// How worn a house of the map is.
    pub fn of_house(b: &poz2_sim::WorldBuilding) -> Self {
        if b.destroyed { Self::Wrecked } else { Self::of(b.hp, b.max_hp) }
    }

    /// The health an animator is told.
    fn health(self) -> f32 {
        [1.0, 0.5, 0.2, 0.0][self as usize]
    }

    /// What the animators call it.
    fn states(self) -> &'static [&'static str] {
        match self {
            Self::Whole => &["green", "healthy"],
            Self::Worn => &["yellow", "dmg01", "dmg_01", "damage_01"],
            Self::Battered => &["red", "dmg02", "dmg_02", "damage_02"],
            Self::Wrecked => &["dead", "death", "destroyed", "wreck"],
        }
    }
}

/// What a structure is fitted out with.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) enum Fit {
    /// Open and at work, its racks full, without any upgrade.
    #[default]
    Stock,
    /// Not in use: an officer's post before its officer is called, an empty weapon rack.
    Closed,
    Mg,
    Medic,
    Command,
    /// Lying about as the kit it will be built from.
    Unbuilt,
    /// Being built.
    Rising,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) struct Look {
    pub wear: Wear,
    pub fit: Fit,
}

/// Each way `kind` can be fitted out, with the states of its machines that make it up.
fn fits(kind: UnitArtKind) -> &'static [(Fit, &'static [(&'static str, &'static str)])] {
    use UnitArtKind as K;
    match kind {
        K::UsfBuilding2 | K::UsfBuilding3 | K::UsfTankDepot => {
            &[(Fit::Stock, &[("physical_state", "active")]), (Fit::Closed, &[("physical_state", "inactive")])]
        }
        // Retail stands up a rack for each weapon. The one rack here hands out two, whose
        // displays fill the same space in the model: it shows its BARs.
        K::UsfWeaponRack => {
            &[(Fit::Stock, &[("physical_state", "bar")]), (Fit::Closed, &[("physical_state", "inactive")])]
        }
        K::BritishWeaponRackBren | K::BritishWeaponRackPiat => {
            &[(Fit::Stock, &[("upgrade", "on")]), (Fit::Closed, &[("upgrade", "off")])]
        }
        K::GermanBunker => &[
            (Fit::Stock, &[]),
            (Fit::Mg, &[("heavymachinegun_manned", "inuse")]),
            (Fit::Medic, &[("medic_upgrade", "medic_upgrade")]),
            (Fit::Command, &[("command_upgrade", "true")]),
        ],
        K::FightingPosition => &[(Fit::Stock, &[]), (Fit::Mg, &[("mg_upgrade", "on")])],
        // The gun of the nest is there from the start, that of the concrete bunker with its crew.
        K::SovietMgNest => &[(Fit::Stock, &[]), (Fit::Mg, &[])],
        K::GermanConcreteBunker => &[(Fit::Stock, &[]), (Fit::Mg, &[("_mg_nest_upgrade", "on")])],
        // Retail has the tarpaulin off the flak once the Schwerer Headquarters is set up. The
        // clip that takes it off ends under the ground and is no rest of the animator's.
        K::OkwBuilding2 => &[(Fit::Stock, &[("_hide_main_tarp", "invisible")])],
        // They are there from the start of a match (`british_building_1_unbuilt_mp`).
        K::BritishBuilding1 | K::BritishBuilding2 => &[(Fit::Stock, &[]), (Fit::Unbuilt, &[])],
        _ => &[(Fit::Stock, &[])],
    }
}

/// Every look `kind` has; the first is the whole, stock one.
fn looks_of(kind: UnitArtKind) -> Vec<Look> {
    let all = fits(kind).iter().flat_map(|&(fit, _)| Wear::ALL.map(|wear| Look { wear, fit }));
    all.filter(|look| look.fit != Fit::Unbuilt || look.wear == Wear::Whole).collect()
}

/// Puts the animator of a `kind` into `look`.
pub(crate) fn put(animator: &mut RgoAnimator, kind: UnitArtKind, look: Look) {
    let machines: Vec<(String, Vec<String>)> = animator.machines().map(|(m, s)| (m.into(), s.to_vec())).collect();
    for (machine, states) in &machines {
        let first_of = |names: &[&'static str]| names.iter().copied().find(|n| states.iter().any(|s| s == n));
        if first_of(Wear::Whole.states()).is_some() {
            if let Some(state) = first_of(look.wear.states()) {
                animator.set(machine, state);
            }
        } else if reached(machine).is_some_and(|wear| wear <= look.wear)
            && let Some(yes) = first_of(&["on", "true"])
        {
            animator.set(machine, yes);
        }
    }
    animator.set_number("health", look.wear.health());
    animator.set_number("build", if look.fit == Fit::Unbuilt { 0.0 } else { 1.0 });
    if look.wear == Wear::Wrecked {
        animator.happened("death");
    }
    let fitted = fits(kind).iter().find(|(fit, _)| *fit == look.fit);
    for (machine, state) in fitted.map_or(&[][..], |(_, states)| states) {
        animator.set(machine, state);
    }
}

/// The wear that `machine` remembers the structure to have come to once
/// (`damage_reached_red`, `achieved_dmg01`): the animator then rests in it instead of
/// playing how it got there.
fn reached(machine: &str) -> Option<Wear> {
    if !["reached", "achieved", "triggered"].iter().any(|w| machine.contains(w)) {
        return None;
    }
    let says = |words: &[&str]| words.iter().any(|w| machine.contains(w));
    match () {
        _ if says(&["yellow", "01"]) => Some(Wear::Worn),
        _ if says(&["red", "02"]) => Some(Wear::Battered),
        _ if says(&["dea"]) => Some(Wear::Wrecked),
        _ => None,
    }
}

/// How the submeshes of a structure's model share out among its looks.
pub(crate) struct Looks {
    /// At most 32, the whole and stock one first.
    pub looks: Vec<Look>,
    /// The looks that draw each submesh of the whole, stock model: bit `i` for `looks[i]`.
    pub stock: Vec<u32>,
    /// What only other looks draw, and which.
    pub others: Vec<(RgmSubmesh, u32)>,
    /// Where its machine gun hangs, if it has one ([`crate::gunners`]).
    pub pintle: Option<Mat4>,
    /// The gun it carries itself, if it has one ([`structure_flak`]).
    pub flak: Option<Flak>,
    /// How retail builds it, if it shows that.
    pub plan: Option<construction::Draft>,
}

/// Whether `kind`, whose model is `path`, is one of retail's structures. Mines lie in the
/// same folders but show only to those who may see them.
fn is_structure(kind: UnitArtKind, path: &str) -> bool {
    path.contains("/structures/") && !matches!(kind, UnitArtKind::LandMine | UnitArtKind::SovietPmdMine)
}

/// Reads the structure `kind` from `bytes`, its `.rgm` at `path`: the model of its whole,
/// stock look, every part where retail has it, and what its other looks draw besides or
/// instead. `None` for everything else and for a model whose animator lists no parts.
pub(crate) fn read(vfs: &Vfs, kind: UnitArtKind, path: &str, bytes: &[u8]) -> Option<(RgmModel, Looks)> {
    if !is_structure(kind, path) {
        return None;
    }
    let stem = path.strip_suffix(".rgm")?;
    let animator = RgoAnimator::parse(&vfs.read(&format!("{stem}.rgo")).ok()?)?;
    let looks = looks_of(kind);
    let (mut strips, mut rests) = (Vec::new(), Vec::new());
    for &look in &looks {
        let mut animator = animator.clone();
        put(&mut animator, kind, look);
        strips.push(animator.strips()?);
        rests.push(animator.rests());
    }
    if kind == UnitArtKind::BritishMortarPit {
        // Retail stands two 3-inch mortars with their crews in the pit. The engine draws
        // none there, so the two that the model shows while it is being placed stay.
        for (strips, look) in strips.iter_mut().zip(&looks).filter(|(_, look)| look.wear != Wear::Wrecked) {
            debug_assert!(look.fit == Fit::Stock);
            for mortar in ["geo_mortar_01", "geo_mortar_02"] {
                strips.hidden.remove(mortar);
                strips.shown.insert(mortar.into());
            }
        }
    }

    let (mut model, masks) = RgmModel::parse_looks(bytes, &strips).ok()?;
    let clips = clips(vfs, &format!("{stem}.rga"), &rests);
    // The looks that hold their parts alike share a pose.
    let mut poses: Vec<(&[RgoRest], u32)> = Vec::new();
    for (i, rest) in rests.iter().enumerate() {
        match poses.iter_mut().find(|(held, _)| held == rest) {
            Some((_, looks)) => *looks |= 1 << i,
            None => poses.push((rest, 1 << i)),
        }
    }
    let poses: Vec<(HashMap<String, Mat4>, u32)> =
        poses.into_iter().map(|(rest, looks)| (stand(&model.bones, rest, &clips), looks)).collect();

    let pintle = poses.first().and_then(|(bones, _)| bones.get(crate::gunners::PINTLE).copied());

    let mount = structure_flak::Mount::find(kind, &model.bones);
    // What is left of the gun on a ruin turns no more.
    let ruined = looks.iter().enumerate().filter(|(_, l)| l.wear == Wear::Wrecked).fold(0u32, |all, (i, _)| all | 1 << i);
    let pieces = std::mem::take(&mut model.submeshes).into_iter().zip(masks).flat_map(|(sub, mask)| {
        let Some(mount) = &mount else { return vec![(Moves::Not, sub, mask)] };
        let mut out: Vec<_> = mount.split(sub.clone()).into_iter().map(|(moves, sub)| (moves, sub, mask & !ruined)).collect();
        out.push((Moves::Not, sub, mask & ruined));
        out
    });
    // By how they move.
    let mut sorted: [Vec<(RgmSubmesh, u32)>; 3] = Default::default();
    for (moves, sub, mask) in pieces {
        let parts = &mut sorted[moves as usize];
        let first = parts.len();
        for (bones, held) in &poses {
            let looks = mask & held;
            if looks == 0 {
                continue;
            }
            let stood = in_place(&sub, bones);
            match parts[first..].iter_mut().find(|(other, _)| same_place(other, &stood)) {
                Some((_, all)) => *all |= looks,
                None => parts.push((stood, looks)),
            }
        }
    }
    // Clips put away under the ground what a look has no use for.
    for parts in &mut sorted {
        for (sub, _) in parts.iter_mut() {
            crate::seated::bury(sub, 0.0);
        }
        parts.retain(|(sub, _)| crate::seated::is_left(sub));
    }
    let [parts, turns, rises] = sorted.map(joined);
    let flak = poses.first().filter(|_| mount.is_some()).and_then(|(bones, _)| {
        let bone = |name: &str| bones.get(name).map(|at| at.w_axis.truncate());
        Flak::new(bone, turns, rises)
    });

    let plan = construction::read(vfs, kind, stem, bytes, &animator);
    let mut out = Looks { looks, stock: Vec::new(), others: Vec::new(), pintle, flak, plan };
    for (sub, looks) in parts {
        if looks & 1 == 0 {
            out.others.push((sub, looks));
        } else {
            model.submeshes.push(sub);
            out.stock.push(looks);
        }
    }
    // Whoever draws the model in one piece, as the one who picks a place for it, draws its gun
    // too. No look does.
    for (sub, _) in out.flak.iter().flat_map(|flak| flak.turns.iter().chain(&flak.rises)).filter(|(_, l)| l & 1 == 1) {
        model.submeshes.push(sub.clone());
        out.stock.push(0);
    }
    Some((model, out))
}

/// `parts` with those in one that share a material and their looks.
fn joined(parts: Vec<(RgmSubmesh, u32)>) -> Vec<(RgmSubmesh, u32)> {
    let mut out: Vec<(RgmSubmesh, u32)> = Vec::new();
    for (sub, looks) in parts {
        let alike = |(other, theirs): &&mut (RgmSubmesh, u32)| {
            *theirs == looks
                && other.material_name.eq_ignore_ascii_case(&sub.material_name)
                && other.own_share.is_empty() == sub.own_share.is_empty()
                && other.uvs1.is_empty() == sub.uvs1.is_empty()
        };
        let Some((whole, _)) = out.iter_mut().find(alike) else {
            out.push((sub, looks));
            continue;
        };
        append(whole, sub);
    }
    out
}

/// Makes `sub` a part of `whole`. The bones both hang on have to be the same.
pub(crate) fn append(whole: &mut RgmSubmesh, sub: RgmSubmesh) {
    let first = whole.positions.len() as u32;
    whole.indices.extend(sub.indices.iter().map(|i| i + first));
    whole.positions.extend(sub.positions);
    whole.normals.extend(sub.normals);
    whole.uvs.extend(sub.uvs);
    whole.uvs1.extend(sub.uvs1);
    whole.own_share.extend(sub.own_share);
    whole.joint_indices.extend(sub.joint_indices);
    whole.joint_weights.extend(sub.joint_weights);
}

/// The clips `rests` name, from the archive at `path`.
pub(crate) fn clips(vfs: &Vfs, path: &str, rests: &[Vec<RgoRest>]) -> HashMap<String, RgaClip> {
    let mut wanted: Vec<&str> = rests.iter().flatten().map(|r| r.clip.as_str()).collect();
    wanted.sort_unstable();
    wanted.dedup();
    if wanted.is_empty() {
        return HashMap::new();
    }
    let bytes = vfs.read(path).ok();
    bytes.and_then(|b| RgaArchive::parse_filtered(&b, &wanted).ok()).unwrap_or_default()
}

/// Where `rest` holds each bone, by its name in lower case. A bone several clips move goes
/// with the first, one that none moves stays where the model has it.
fn stand(bones: &[RgmBone], rest: &[RgoRest], clips: &HashMap<String, RgaClip>) -> HashMap<String, Mat4> {
    let names: Vec<String> = bones.iter().map(|b| b.name.to_ascii_lowercase()).collect();
    let places = posed(bones, |i| {
        rest.iter().find_map(|hold| {
            let clip = clips.get(&poz2_art::normalize_clip_name(&hold.clip))?;
            Some(clip.channels.get(&names[i])?.sample(hold.at))
        })
    });
    let mut out = HashMap::with_capacity(bones.len());
    for (name, place) in names.into_iter().zip(places) {
        out.entry(name).or_insert(place);
    }
    out
}

/// How a clip turns and places a bone in the frame of the bone it hangs on; without a place it
/// only turns it.
pub(crate) type Held = ([f32; 4], Option<[f32; 3]>);

/// Where each of `bones` is in the model when `held` tells what moves the i-th. One that
/// nothing moves stays where the model has it.
pub(crate) fn posed(bones: &[RgmBone], held: impl Fn(usize) -> Option<Held>) -> Vec<Mat4> {
    let mut out: Vec<Mat4> = Vec::with_capacity(bones.len());
    for (i, bone) in bones.iter().enumerate() {
        let (turn, at) = held(i).unwrap_or((bone.local_rot, None));
        let local = Mat4::from_rotation_translation(
            Quat::from_array(turn).normalize(),
            Vec3::from(at.unwrap_or(bone.local_pos)),
        );
        let parent = usize::try_from(bone.parent).ok().and_then(|p| out.get(p).copied());
        out.push(parent.unwrap_or(Mat4::IDENTITY) * local);
    }
    out
}

/// `sub` with every part where `bones` hold it, all one piece from then on.
fn in_place(sub: &RgmSubmesh, bones: &HashMap<String, Mat4>) -> RgmSubmesh {
    let skin: Vec<Mat4> = sub
        .bone_palette
        .iter()
        .map(|b| match bones.get(&b.name.to_ascii_lowercase()) {
            Some(at) if !b.name.eq_ignore_ascii_case("identity") => *at * Mat4::from_cols_array_2d(&b.inv_bind_cols),
            _ => Mat4::IDENTITY,
        })
        .collect();
    let mut out = sub.clone();
    let pivot = Vec3::from(sub.pivot);
    for (i, p) in out.positions.iter_mut().enumerate() {
        let by = sub.joint_indices.get(i).map(|&j| units::blended_skin_matrix(&skin, j, sub.joint_weights.get(i)));
        let by = by.unwrap_or(Mat4::IDENTITY);
        *p = by.transform_point3(Vec3::from(*p) + pivot).to_array();
        if let Some(n) = out.normals.get_mut(i) {
            *n = by.transform_vector3(Vec3::from(*n)).normalize_or_zero().to_array();
        }
    }
    out.pivot = [0.0; 3];
    out.part_kind = MeshPartKind::Body;
    out.joint_indices.clear();
    out.joint_weights.clear();
    out.bone_palette.clear();
    out
}

/// Whether two poses of a submesh put it in the same place, to a millimetre.
fn same_place(a: &RgmSubmesh, b: &RgmSubmesh) -> bool {
    a.positions.iter().zip(&b.positions).all(|(a, b)| Vec3::from(*a).distance_squared(Vec3::from(*b)) < 1e-6)
}

// --- Drawing ---------------------------------------------------------------------------------

pub(crate) type Part = (Handle<Mesh>, Handle<StandardMaterial>);

/// The parts of a structure on the graphics card.
#[derive(Default)]
pub(crate) struct LookParts {
    pub looks: Vec<Look>,
    /// Each part and the looks that draw it: bit `i` for `looks[i]`.
    pub parts: Vec<(Part, u32)>,
    /// Where its machine gun hangs in the model as it is drawn.
    pub pintle: Option<Transform>,
    /// The gun it carries itself.
    pub flak: Option<FlakParts>,
    /// How retail builds it, if it shows that.
    pub plan: Option<construction::Plan>,
}

impl LookParts {
    fn of(&self, look: Look) -> Option<Vec<&Part>> {
        let i = self.looks.iter().position(|l| *l == look)?;
        let drawn: Vec<&Part> = self.parts.iter().filter(|(_, looks)| looks >> i & 1 == 1).map(|(part, _)| part).collect();
        (!drawn.is_empty()).then_some(drawn)
    }
}

/// `look` and what stands in for it, the nearest first.
fn near(look: Look) -> [Look; 4] {
    let standing = Look { wear: Wear::Battered, ..look };
    [look, Look { fit: Fit::Stock, ..look }, standing, Look { fit: Fit::Stock, ..standing }]
}

impl UnitRenderLibrary {
    /// What `kind` draws in `look`, or in the nearest look that retail has of it; the one set
    /// of parts of everything that is no structure.
    pub(crate) fn parts_in(&self, kind: UnitArtKind, look: Look) -> Vec<&Part> {
        let Some(its) = self.looks.get(&kind) else {
            return self.parts.get(&kind).into_iter().flatten().collect();
        };
        near(look)
            .into_iter()
            .find_map(|look| its.of(look))
            .unwrap_or_default()
    }

    /// Whether retail has `kind` in `look`.
    pub(crate) fn has_look(&self, kind: UnitArtKind, look: Look) -> bool {
        self.looks.get(&kind).is_some_and(|its| its.of(look).is_some())
    }

    /// How retail builds `kind`. What it shows no building of rises to its height.
    pub(crate) fn plan(&self, kind: UnitArtKind) -> Option<&construction::Plan> {
        self.looks.get(&kind)?.plan.as_ref()
    }

    /// Whether retail models the ruin of `kind`.
    pub(crate) fn has_ruin(&self, kind: UnitArtKind) -> bool {
        self.has_look(kind, Look { wear: Wear::Wrecked, fit: Fit::Stock })
    }
}

/// What in the simulation a drawn structure stands for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum StandsFor {
    Building(BuildingId),
    Defense(u32),
    /// A base module that is no building of its own.
    Module(u32),
}

impl StandsFor {
    /// How it looks to the viewer; `None` if there is no such thing for all they know.
    pub(crate) fn look(self, known: Known) -> Option<Look> {
        Some(match self {
            Self::Building(id) => building_look(known, known.building(id)?),
            Self::Defense(id) => {
                let mut look = defense_look(known.defense(id)?);
                // Its machine gun comes with it.
                let nest = |placed: &poz2_sim::PlacedRetailConstruction| {
                    matches!(placed.runtime, poz2_sim::ConstructionRuntime::Bunker { mg: true, .. })
                };
                if look.fit == Fit::Stock && known.retail_construction(id).is_some_and(nest) {
                    look.fit = Fit::Mg;
                }
                look
            }
            Self::Module(id) => {
                let m = known.module(id)?;
                let mut look = module_look(m);
                // The commander's M1919A6 stands on a US Forces rack before Weapon Racks does.
                if look.fit == Fit::Closed
                    && m.kind == BaseModuleKind::UsfWeaponRack
                    && known.sees_plans_of(m.owner)
                    && crate::usf_rack::usf_rack(known.world, m.owner).is_some()
                {
                    look.fit = Fit::Stock;
                }
                look
            }
        })
    }

    /// Whether it is drawn as it was last seen, out of sight now.
    pub fn is_ghost(self, known: Known) -> bool {
        known.is_ghost(match self {
            Self::Building(id) => StructureId::Building(id),
            Self::Defense(id) => StructureId::Defense(id),
            Self::Module(id) => StructureId::Module(id),
        })
    }

    /// How much of the work on it is done, 0 to 1.
    pub fn done(self, known: Known) -> Option<f32> {
        let done = match self {
            Self::Building(id) => known.building(id)?.build_progress,
            Self::Defense(id) => known.defense(id)?.build_progress,
            Self::Module(id) => known.module(id)?.progress,
        };
        Some(done.clamp(0.0, 1.0))
    }
}

fn building_look(known: Known, b: &PlacedBuilding) -> Look {
    let is_ruin = |m: &&BaseModule| m.building_id == Some(b.id) && m.state == BaseModuleState::Wrecked;
    let wear = match b.is_complete() {
        _ if b.hp <= 0.0 => Wear::Wrecked,
        true => Wear::of(b.hp, b.max_hp),
        // What rises from its ruin is one until it is done.
        false if b.kind == BuildingKind::Hq || known.modules().iter().any(is_ruin) => Wear::Wrecked,
        false => Wear::Whole,
    };
    let fit = match () {
        _ if wear == Wear::Whole && !b.is_complete() => Fit::Rising,
        // The bunkers of a base have their machine gun from the start.
        _ if b.kind == BuildingKind::BaseBunker => Fit::Mg,
        _ => Fit::Stock,
    };
    Look { wear, fit }
}

fn defense_look(d: &FieldDefense) -> Look {
    if d.build_progress < 0.999 {
        return Look { wear: Wear::Whole, fit: Fit::Rising };
    }
    let fit = match d.bunker_upgrade {
        BunkerUpgrade::None => Fit::Stock,
        BunkerUpgrade::Mg => Fit::Mg,
        BunkerUpgrade::Medic => Fit::Medic,
        BunkerUpgrade::Command | BunkerUpgrade::MedicCommand => Fit::Command,
    };
    Look { wear: Wear::of(d.hp, d.max_hp), fit }
}

/// An officer's post before its officer is called stands closed, a rack before its weapons
/// come empty. The British have their command posts lying ready in the yard and put them up.
fn module_look(m: &BaseModule) -> Look {
    use BaseModuleKind as K;
    let put_up = matches!(m.kind, K::BritishPlatoonPost | K::BritishCompanyPost);
    let (wear, fit) = match m.state {
        BaseModuleState::Pad if put_up => (Wear::Whole, Fit::Unbuilt),
        BaseModuleState::Constructing if put_up => (Wear::Whole, Fit::Rising),
        BaseModuleState::Pad | BaseModuleState::Constructing => (Wear::Whole, Fit::Closed),
        BaseModuleState::Built => (Wear::of(m.hp, m.max_hp), Fit::Stock),
        BaseModuleState::Wrecked => (Wear::Wrecked, Fit::Stock),
    };
    Look { wear, fit }
}

/// A drawn structure. Its parts are children of its entity.
#[derive(Component)]
pub(crate) struct Dressed {
    pub stands_for: StandsFor,
    pub art: UnitArtKind,
    pub look: Look,
    /// Where the model's origin lies in the structure's frame.
    pub offset: Vec3,
    /// Whether retail models its ruin; others have to be made up from what stood there.
    pub has_ruin: bool,
    pub rises: Rises,
}

/// How a structure looks while it is being built.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Rises {
    /// It grows to its height: retail does not show how it is built, or not here.
    Stretched,
    /// Stage by stage, as retail builds it.
    Staged,
    /// Not at all: a gun that is brought up when its pit is done.
    Last,
}

impl Dressed {
    /// `art` as it looks for what it `stands_for`, the model's origin at `offset`. `None` when
    /// no such model is loaded.
    pub fn new(
        lib: &UnitRenderLibrary,
        known: Known,
        art: UnitArtKind,
        stands_for: StandsFor,
        offset: Vec3,
    ) -> Option<Self> {
        lib.parts.contains_key(&art).then(|| Self {
            stands_for,
            art,
            look: stands_for.look(known).unwrap_or_default(),
            offset,
            has_ruin: lib.has_ruin(art),
            rises: if lib.plan(art).is_some() { Rises::Staged } else { Rises::Stretched },
        })
    }

    pub fn is_ruin(&self) -> bool {
        self.has_ruin && self.look.wear == Wear::Wrecked
    }

    /// Whether it has to be drawn lower than it is while it is being built.
    pub fn is_stretched(&self) -> bool {
        self.rises == Rises::Stretched
    }

    /// Where the simulation has the machine gun of this structure, and the team it fires for,
    /// while it has one that can fire.
    pub fn machine_gun(&self, known: Known) -> Option<((f32, f32), u8)> {
        if self.look.fit != Fit::Mg || self.look.wear == Wear::Wrecked {
            return None;
        }
        match self.stands_for {
            StandsFor::Building(id) => {
                let b = known.building(id).filter(|b| b.is_complete())?;
                Some(((b.x, b.z), b.team))
            }
            StandsFor::Defense(id) => {
                let d = known.defense(id).filter(|d| d.build_progress >= 1.0 && !d.destroyed)?;
                Some(((d.x, d.z), d.team))
            }
            StandsFor::Module(_) => None,
        }
    }

    /// Where the simulation has the building this is, and its team.
    pub fn stands_at(&self, known: Known) -> Option<((f32, f32), u8)> {
        let StandsFor::Building(id) = self.stands_for else { return None };
        known.building(id).map(|b| ((b.x, b.z), b.team))
    }

    /// Draws it under `root`.
    pub fn draw(self, commands: &mut Commands, lib: &UnitRenderLibrary, root: Entity) {
        self.put_on(commands, lib, root);
        commands.entity(root).insert(self);
    }

    fn put_on(&self, commands: &mut Commands, lib: &UnitRenderLibrary, root: Entity) {
        if self.look.fit == Fit::Rising {
            match (self.rises, lib.plan(self.art)) {
                (Rises::Staged, Some(plan)) => {
                    return plan.begin(commands, root, self.stands_for, self.art, self.offset);
                }
                (Rises::Last, _) => return,
                _ => {}
            }
        }
        for (mesh, material) in lib.parts_in(self.art, self.look) {
            let part = commands.spawn((
                StructurePart,
                Mesh3d(mesh.clone()),
                MeshMaterial3d(material.clone()),
                Transform::from_translation(self.offset),
                Visibility::Inherited,
            ));
            let part = part.id();
            commands.entity(root).add_child(part);
        }
        let its = lib.looks.get(&self.art);
        if let Some((flak, its)) = its.and_then(|its| Some((its.flak.as_ref()?, its)))
            && let Some(look) = near(self.look).into_iter().find(|l| its.of(*l).is_some())
            && let Some(i) = its.looks.iter().position(|l| *l == look)
            && let Some(gun) = flak.mount(commands, i, self.offset)
        {
            commands.entity(gun).insert(StructurePart);
            commands.entity(root).add_child(gun);
        }
    }
}

#[derive(Component)]
pub(crate) struct StructurePart;

/// Structures look as the viewer sees them, or last saw them.
pub(crate) fn keep_up(
    mut commands: Commands,
    sim: Res<SimResource>,
    lib: Res<UnitRenderLibrary>,
    mut structures: Query<(Entity, &mut Dressed, Option<&Children>)>,
    parts: Query<(), With<StructurePart>>,
    mut seen: Local<Option<(u64, crate::FogPov)>>,
) {
    let now = (sim.world.tick, sim.fog_pov);
    if seen.replace(now) == Some(now) {
        return;
    }
    let known = Known::of(&sim);
    for (root, mut dressed, children) in &mut structures {
        let Some(look) = dressed.stands_for.look(known) else { continue };
        // A gun has one look, once it is there.
        let changes = lib.looks.contains_key(&dressed.art) || dressed.rises == Rises::Last;
        if look == dressed.look || !changes {
            continue;
        }
        dressed.look = look;
        for &part in children.into_iter().flatten().filter(|c| parts.contains(**c)) {
            commands.entity(part).despawn();
        }
        dressed.put_on(&mut commands, &lib, root);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::PreloadedUnitArt;

    fn mount() -> Option<Vfs> {
        let Ok(dir) = poz2_vfs::discover_coh2_install(None) else {
            eprintln!("skipping: Company of Heroes 2 is not installed");
            return None;
        };
        Some(Vfs::mount(&dir, "english").expect("mount"))
    }

    /// The triangles of a structure's look by their middles, to a centimetre.
    fn triangles(model: &RgmModel, looks: &Looks, look: Look) -> Vec<[Vec3; 3]> {
        let i = looks.looks.iter().position(|l| *l == look).expect("it has the look");
        let all = model.submeshes.iter().zip(&looks.stock).chain(looks.others.iter().map(|(s, m)| (s, m)));
        all.filter(|(_, mask)| **mask >> i & 1 == 1)
            .flat_map(|(sub, _)| {
                sub.indices.as_chunks::<3>().0.iter().map(|t| [t[0], t[1], t[2]].map(|v| Vec3::from(sub.positions[v as usize])))
            })
            .collect()
    }

    fn bounds(triangles: &[[Vec3; 3]]) -> (Vec3, Vec3) {
        triangles.iter().flatten().fold((Vec3::MAX, Vec3::MIN), |(lo, hi), p| (lo.min(*p), hi.max(*p)))
    }

    #[test]
    fn m85_structures_wear_at_two_thirds_and_one_third_of_their_health() {
        let wear = |hp: f32| Wear::of(hp, 400.0);
        assert_eq!([400.0, 270.0].map(wear), [Wear::Whole; 2]);
        assert_eq!([264.0, 140.0].map(wear), [Wear::Worn; 2]);
        assert_eq!([130.0, 1.0].map(wear), [Wear::Battered; 2]);
        assert_eq!([0.0, -20.0].map(wear), [Wear::Wrecked; 2]);
        assert_eq!(Wear::of(0.0, 0.0), Wear::Whole, "an indestructible one stays whole");
        // An animator is told a health that lies in the step it stands for.
        for wear in Wear::ALL {
            assert_eq!(Wear::of(wear.health(), 1.0), wear);
        }
    }

    /// One retail file holds every state of a structure: no look draws what belongs to
    /// another, and every part stands where the structure is.
    #[test]
    fn m85_every_structure_has_its_looks_and_nothing_twice() {
        use UnitArtKind as K;
        let Some(vfs) = mount() else { return };
        // The most triangles a whole structure has in retail, for those that used to show
        // more than one state at once.
        let at_most = [
            (K::SovietHq, 15_600),
            (K::SovietMotorPool, 8_500),
            (K::GermanHq, 11_900),
            (K::GermanBunker, 3_100),
            (K::UsfBuilding1, 10_300),
            (K::UsfBuilding2, 8_400),
            (K::BritishHq, 23_900),
            (K::BritishBuilding1, 13_200),
            (K::BritishBuilding2, 17_800),
            (K::BarbedWire, 220),
            (K::OkwReinforcedWire, 400),
            (K::MineFieldSign, 30),
        ];
        let no_ruin = [
            K::SovietMgNest,
            K::SovietMotorPool,
            K::GermanBuilding1,
            K::GermanMotorPool,
            K::GermanBunker,
            K::FightingPosition,
            K::BritishMgPit,
            K::Pak43Emplacement,
            K::OkwBaseFlak,
            K::OkwHqSandbagFence,
            K::FenceSandbagWall,
            K::FuelCache,
            K::MunitionsCache,
            K::BritishMortarPit,
            K::BritishForwardAssembly,
            K::BritishPitSmall,
            K::BritishPitLarge,
        ];
        let mut seen = 0;
        for (kind, path) in PreloadedUnitArt::retail_targets() {
            if !is_structure(kind, path) {
                continue;
            }
            let Some((model, looks)) = read(&vfs, kind, path, &vfs.read(path).unwrap()) else { continue };
            seen += 1;
            let whole = triangles(&model, &looks, Look::default());
            assert!(!whole.is_empty(), "{kind:?} is empty");
            let (lo, hi) = bounds(&whole);
            if let Some((_, most)) = at_most.iter().find(|(k, _)| *k == kind) {
                assert!(
                    (most * 3 / 4..=*most).contains(&whole.len()),
                    "{kind:?} draws {} triangles, retail at most {most}",
                    whole.len()
                );
            }
            for look in &looks.looks {
                let its = triangles(&model, &looks, *look);
                if look.wear == Wear::Wrecked {
                    let stock = look.fit == Fit::Stock;
                    assert!(!stock || its.is_empty() == no_ruin.contains(&kind), "{kind:?}: {} triangles of ruin", its.len());
                    continue;
                }
                let (low, high) = bounds(&its);
                // The Forward Assembly's flag and the like may stand a little out.
                assert!(
                    low.x > lo.x - 2.5 && low.z > lo.z - 2.5 && high.x < hi.x + 2.5 && high.z < hi.z + 2.5 && high.y < hi.y + 2.5,
                    "{kind:?} {look:?} reaches from {low} to {high}, the whole one from {lo} to {hi}"
                );
                // Retail hangs what a state has no use for metres under the ground.
                let buried = |t: &&[Vec3; 3]| t.iter().all(|p| p.y <= crate::seated::BURIED_FROM_M);
                assert_eq!(its.iter().filter(buried).count(), 0, "{kind:?} {look:?} draws under the ground");
            }
        }
        assert!(seen >= 45, "only {seen} structures have looks");
    }

    /// The Brens and the PIATs lay under the racks, 1.8 m down, and the US rack was an empty
    /// frame: whoever came for a weapon saw none.
    #[test]
    fn m85_weapon_racks_hold_their_weapons_up() {
        use UnitArtKind as K;
        let Some(vfs) = mount() else { return };
        for (kind, path) in PreloadedUnitArt::retail_targets() {
            if !matches!(kind, K::UsfWeaponRack | K::BritishWeaponRackBren | K::BritishWeaponRackPiat) {
                continue;
            }
            let (model, looks) = read(&vfs, kind, path, &vfs.read(path).unwrap()).expect("a structure");
            let key = |t: &[Vec3; 3]| ((t[0] + t[1] + t[2]) * 100.0 / 3.0).round().as_ivec3();
            let of = |fit| triangles(&model, &looks, Look { wear: Wear::Whole, fit });
            let empty: std::collections::HashSet<IVec3> = of(Fit::Closed).iter().map(key).collect();
            let weapons: Vec<[Vec3; 3]> = of(Fit::Stock).into_iter().filter(|t| !empty.contains(&key(t))).collect();
            assert!(weapons.len() > 1500, "{kind:?} shows {} triangles of weapons", weapons.len());
            let (lo, hi) = bounds(&weapons);
            assert!(lo.y > -0.2 && hi.y > 0.7, "{kind:?}: the weapons lie from {} to {}", lo.y, hi.y);
        }
    }

    /// Uploaded parts without tangents.
    #[test]
    #[ignore = "printer"]
    fn m85_print_flat_parts() {
        let Some(vfs) = mount() else { return };
        let mut art = PreloadedUnitArt::load(&vfs);
        let kinds: Vec<UnitArtKind> = art.looks.keys().copied().collect();
        art.models.retain(|k, _| kinds.contains(k));
        let (mut meshes, mut materials) = (Assets::<Mesh>::default(), Assets::<StandardMaterial>::default());
        let (mut images, mut ibp) = (Assets::<Image>::default(), Assets::default());
        let lib = UnitRenderLibrary::upload(&mut art, &mut meshes, &mut materials, &mut images, &mut ibp);
        for (kind, its) in &lib.looks {
            for (i, ((mesh_h, material), looks)) in its.parts.iter().enumerate() {
                let (mesh, material) = (meshes.get(mesh_h).unwrap(), materials.get(material).unwrap());
                if material.normal_map_texture.is_none() || mesh.attribute(Mesh::ATTRIBUTE_TANGENT).is_some() {
                    continue;
                }
                let of = |a| mesh.attribute(a).map_or(0, |v: &bevy::mesh::VertexAttributeValues| v.len());
                println!(
                    "{kind:?} part {i} looks {looks:b}: {} indices, {} points, {} normals, {} uvs, skirt {}, error {:?}",
                    mesh.indices().map_or(0, |i| i.len()),
                    of(Mesh::ATTRIBUTE_POSITION),
                    of(Mesh::ATTRIBUTE_NORMAL),
                    of(Mesh::ATTRIBUTE_UV_0),
                    lib.skirts.contains_key(&mesh_h.id()),
                    mesh.clone().generate_tangents().err(),
                );
            }
        }
    }

    /// Every look of every structure: its clips, its triangles and how far it reaches.
    /// `POZ2_M85_KIND` narrows it down.
    #[test]
    #[ignore = "printer"]
    fn m85_print_looks() {
        let Some(vfs) = mount() else { return };
        let only = std::env::var("POZ2_M85_KIND").unwrap_or_default();
        for (kind, path) in PreloadedUnitArt::retail_targets() {
            if !format!("{kind:?}").contains(&only) || !path.contains("/structures/") {
                continue;
            }
            let bytes = vfs.read(path).unwrap();
            let Some((model, looks)) = read(&vfs, kind, path, &bytes) else {
                println!("{kind:?}: as it lies ({path})");
                continue;
            };
            println!("{kind:?}: {} + {} submeshes", model.submeshes.len(), looks.others.len());
            let animator = RgoAnimator::parse(&vfs.read(&path.replace(".rgm", ".rgo")).unwrap()).unwrap();
            for (i, look) in looks.looks.iter().enumerate() {
                let mut a = animator.clone();
                put(&mut a, kind, *look);
                let held: Vec<String> = a
                    .rests()
                    .iter()
                    .map(|r| format!("{} at {}", r.clip, r.at))
                    .collect();
                let all = model.submeshes.iter().zip(&looks.stock).chain(looks.others.iter().map(|(s, m)| (s, m)));
                let (mut lo, mut hi, mut triangles, mut deep) = (Vec3::MAX, Vec3::MIN, 0, 0);
                for (sub, _) in all.filter(|(_, m)| **m >> i & 1 == 1) {
                    for t in sub.indices.as_chunks::<3>().0 {
                        let at = [t[0], t[1], t[2]].map(|v| Vec3::from(sub.positions[v as usize]));
                        triangles += 1;
                        deep += usize::from(at.iter().all(|p| p.y < -1.3));
                        for p in at {
                            (lo, hi) = (lo.min(p), hi.max(p));
                        }
                    }
                }
                println!(
                    "  {:9} {:8} {triangles:6} triangles, {deep:5} deep  x {:6.2}..{:5.2}  y {:6.2}..{:5.2}  z {:6.2}..{:5.2}  {}",
                    format!("{:?}", look.fit),
                    format!("{:?}", look.wear),
                    lo.x, hi.x, lo.y, hi.y, lo.z, hi.z,
                    held.join(", ")
                );
            }
        }
    }
}
