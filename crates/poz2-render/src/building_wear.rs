//! Buildings come apart a step at a time.
//!
//! JD: a house, a barracks or a bunker looked whole until the shot that brought it down. Retail
//! draws its structures in three states, whole over two thirds of their health, worn down to
//! one third, battered below ([`Wear`]). Base structures and bunkers whose model has those
//! states go through them in [`crate::structure_looks`]. Map houses have none (their panels
//! are only ever whole or gone), and neither do a few structures: here those darken, crack and
//! scorch instead, a house wall in its own shader (`house_wall.wesl`).
//!
//! Crossing a step throws a burst of masonry and dust, and a battered building smoulders: a
//! thin pale wisp now and then, nothing like the soot of a house that is on fire (BUG-302,
//! which only flame starts).

use std::collections::HashMap;

use bevy::prelude::*;
use poz2_sim::{SimWorld, WorldBuilding};

use crate::battlefield_jump::{BattleTime, Jumped};
use crate::house_walls::HouseWallMaterial;
use crate::props::{self, MapPropVisual};
use crate::scouted::Known;
use crate::structure_looks::{Dressed, Fit, Look, StandsFor, StructurePart, Wear};
use crate::units::UnitRenderLibrary;
use crate::{
    CombatVfxState, DebrisChunk, MapScopedEntity, PuffSpec, SharedAssets, SimResource, SmokeTone, house_fire_vents, house_floor_y,
    pov_team, spawn_volumetric_puff,
};

pub(crate) struct BuildingWearPlugin;

impl Plugin for BuildingWearPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<BuildingWear>()
            .add_systems(Update, (note_wear, wear_houses).chain().after(crate::battlefield_jump::keep_razed_props))
            .add_systems(
                PostUpdate,
                wear_structures.after(crate::structure_looks::keep_up).before(bevy::asset::AssetEventSystems),
            );
    }
}

/// A building whose wear is watched.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Watched {
    House(u32),
    Structure(StandsFor),
}

/// How worn each building was when the viewer last saw it.
#[derive(Resource, Default)]
pub(crate) struct BuildingWear {
    last: HashMap<Watched, Wear>,
    /// Seconds to the next wisp of each battered building.
    wisps: HashMap<Watched, f32>,
    /// Houses, by their map entity, that have to be redrawn as worn as this.
    redraw: HashMap<u32, Wear>,
}

/// Pieces a building throws as it goes from `last` to `now`: a handful when it is worn, more
/// when it is battered. Nothing at first sight, on repair, or when it falls (its collapse has a
/// burst of its own).
pub(crate) fn burst_pieces(last: Option<Wear>, now: Wear) -> u32 {
    match (last, now) {
        (Some(last), Wear::Worn) if last < now => 9,
        (Some(last), Wear::Battered) if last < now => 16,
        _ => 0,
    }
}

/// Seconds between the wisps of a battered building.
const WISP_SECS: f32 = 0.55;
/// Farther from the middle of a building than this no piece of a structure starts, metres.
const STRUCTURE_REACH_M: f32 = 2.2;

/// How much a building of this wear is darkened, 0 to 1: `wear` of the wall shader.
pub(crate) fn wear_amount(wear: Wear) -> f32 {
    match wear {
        Wear::Whole => 0.0,
        Wear::Worn => 0.5,
        Wear::Battered | Wear::Wrecked => 1.0,
    }
}

fn sees(world: &SimWorld, viewer: Option<u8>, x: f32, z: f32) -> bool {
    viewer.is_none_or(|team| world.is_point_revealed_to_team(team, x, z))
}

/// What comes off a building: where from, how wide it is, and whether it is of brick.
struct Hull {
    at: Vec3,
    reach: Vec2,
    brick: bool,
}

fn hull_of(world: &SimWorld, b: &WorldBuilding, bounds: Option<&props::PropMeshBounds>) -> Hull {
    let (hw, hd) = b.footprint_half_extents();
    let reach = Vec2::new(hw.max(1.0), hd.max(1.0));
    Hull { at: Vec3::new(b.x, house_floor_y(world, b, bounds) + 2.4, b.z), reach, brick: true }
}

/// Masonry and dust thrown off all round the building.
fn throw_burst(commands: &mut Commands, shared: &SharedAssets, vfx: &mut CombatVfxState, hull: &Hull, pieces: u32) {
    for k in 0..pieces {
        let a = (k as f32 + vfx.next_f32()) / pieces as f32 * std::f32::consts::TAU;
        let out = Vec3::new(a.cos(), 0.0, a.sin());
        let from = hull.at + out * Vec3::new(hull.reach.x, 0.0, hull.reach.y) + Vec3::Y * (vfx.next_f32() * 2.0 - 0.6);
        let material = match k % 4 {
            0 => &shared.mat_debris_wood,
            1 => &shared.mat_dirt_clod,
            _ if hull.brick => &shared.mat_neutral,
            _ => &shared.mat_debris_wood,
        };
        commands.spawn((
            Mesh3d(shared.debris_mesh.clone()),
            MeshMaterial3d(material.clone()),
            Transform::from_translation(from).with_scale(Vec3::splat(0.35 + 0.65 * vfx.next_f32())),
            DebrisChunk {
                vel: out * (1.8 + 3.4 * vfx.next_f32()) + Vec3::Y * (1.5 + 3.0 * vfx.next_f32()),
                spin: Vec3::new(4.0 + k as f32 * 0.4, 3.1, 2.7),
                ttl: 1.9,
            },
            MapScopedEntity,
        ));
        if k % 2 == 0 {
            let spec = PuffSpec::new(SmokeTone::Dust, 1.8 + 1.2 * vfx.next_f32(), 0.9, 3.4)
                .vel(out * 1.6 + Vec3::Y * 0.5)
                .buoyancy(0.12)
                .drag(1.1)
                .fade_in(0.05)
                .opacity(0.6);
            spawn_volumetric_puff(commands, shared, from, spec, vfx.next_f32());
        }
    }
}

/// One thin wisp of a battered building.
fn throw_wisp(commands: &mut Commands, shared: &SharedAssets, vfx: &mut CombatVfxState, at: Vec3) {
    let spec = PuffSpec::new(SmokeTone::WarmGray, 3.2 + 1.4 * vfx.next_f32(), 0.25, 1.5)
        .vel(Vec3::new(0.35, 0.75, 0.2))
        .buoyancy(0.3)
        .drag(0.3)
        .fade_in(0.3)
        .opacity(0.2)
        .turbulence(0.6);
    spawn_volumetric_puff(commands, shared, at, spec, vfx.next_f32());
}

/// Watch every building the viewer sees: a burst as it crosses a step, wisps while battered.
#[allow(clippy::too_many_arguments)]
pub(crate) fn note_wear(
    mut commands: Commands,
    time: BattleTime,
    sim: Res<SimResource>,
    shared: Option<Res<SharedAssets>>,
    bounds: Option<Res<props::PropMeshBounds>>,
    mut vfx: ResMut<CombatVfxState>,
    mut seen: ResMut<BuildingWear>,
    structures: Query<(&Dressed, &GlobalTransform)>,
    mut jumped: Jumped,
) {
    let Some(shared) = shared else { return };
    let world = &sim.world;
    let viewer = pov_team(sim.fog_pov);
    let known = Known::of(&sim);
    let dt = if sim.paused { 0.0 } else { time.frame_secs(0.1) };
    let BuildingWear { last, wisps, redraw } = &mut *seen;
    if jumped.take() {
        // Another moment of the match: every house as worn as it is then, and none of it news.
        last.clear();
        wisps.clear();
        for b in &world.world_buildings {
            let wear = Wear::of_house(b);
            last.insert(Watched::House(b.id), wear);
            redraw.insert(b.entity_id, wear);
        }
    }

    let mut now: Vec<(Watched, Wear, Hull)> = Vec::new();
    for b in &world.world_buildings {
        let wear = Wear::of_house(b);
        let key = Watched::House(b.id);
        // Most houses of a map are never touched.
        if (wear == Wear::Whole && last.get(&key).is_none_or(|w| *w == wear)) || !sees(world, viewer, b.x, b.z) {
            if wear == Wear::Whole {
                last.insert(key, wear);
            }
            continue;
        }
        if last.get(&key) != Some(&wear) {
            redraw.insert(b.entity_id, wear);
        }
        now.push((key, wear, hull_of(world, b, bounds.as_deref())));
    }
    for (dressed, at) in &structures {
        let Some(look) = dressed.stands_for.look(known).filter(|look| look.fit != Fit::Rising) else { continue };
        let at = at.translation();
        if dressed.stands_for.is_ghost(known) || !sees(world, viewer, at.x, at.z) {
            continue;
        }
        let hull = Hull { at: at + Vec3::Y * 1.4, reach: Vec2::splat(STRUCTURE_REACH_M), brick: false };
        now.push((Watched::Structure(dressed.stands_for), look.wear, hull));
    }

    for (key, wear, hull) in now {
        let pieces = burst_pieces(last.insert(key, wear), wear);
        if pieces > 0 {
            throw_burst(&mut commands, &shared, &mut vfx, &hull, pieces);
        }
        if wear != Wear::Battered {
            wisps.remove(&key);
            continue;
        }
        let wait = wisps.entry(key).or_insert(0.0);
        *wait -= dt;
        if *wait > 0.0 || dt == 0.0 {
            continue;
        }
        *wait = WISP_SECS * (0.7 + 0.6 * vfx.next_f32());
        let roll = vfx.next_f32();
        let vent = match key {
            Watched::House(id) => world.world_buildings.iter().find(|b| b.id == id).and_then(|b| {
                let vents = house_fire_vents(b, hull.at.y - 2.4);
                vents.get((roll * vents.len() as f32) as usize).map(|v| v.pos)
            }),
            Watched::Structure(_) => None,
        };
        let turn = roll * std::f32::consts::TAU;
        let at = vent.unwrap_or(hull.at + Vec3::new(turn.cos(), 0.3, turn.sin()) * 1.2);
        throw_wisp(&mut commands, &shared, &mut vfx, at);
    }
}

/// What a part was drawn with before it was worn.
#[derive(Component, Clone)]
pub(crate) struct Unworn<M: Asset>(Handle<M>);

impl<M: Asset> Unworn<M> {
    pub(crate) fn whole(&self) -> &Handle<M> {
        &self.0
    }
}

/// The worn copies of the materials in use, by the whole one and the wear. The parts drawn
/// with a copy keep it; it goes with the last of them.
type WornCopies<M> = HashMap<(AssetId<M>, Wear), AssetId<M>>;

/// A plain material, darkened and dulled: soot and lost paint.
pub(crate) fn worn_plain(whole: &StandardMaterial, wear: Wear) -> StandardMaterial {
    let k = wear_amount(wear);
    let (c, keep) = (whole.base_color.to_linear(), 1.0 - 0.52 * k);
    // Soot takes the colour out a little too.
    let grey = (c.red + c.green + c.blue) / 3.0;
    let sooted = |v: f32| (v + (grey - v) * 0.3 * k) * keep;
    StandardMaterial {
        base_color: LinearRgba::new(sooted(c.red), sooted(c.green), sooted(c.blue), c.alpha).into(),
        perceptual_roughness: whole.perceptual_roughness + (1.0 - whole.perceptual_roughness) * 0.6 * k,
        reflectance: whole.reflectance * (1.0 - 0.4 * k),
        ..whole.clone()
    }
}

/// The same wall with its shader's `wear` set: scorched, cracked and chipped.
pub(crate) fn worn_wall(whole: &HouseWallMaterial, wear: Wear) -> HouseWallMaterial {
    let mut worn = whole.clone();
    worn.extension.params.w = wear_amount(wear);
    worn
}

fn worn_copy<M: Asset>(
    copies: &mut WornCopies<M>,
    materials: &mut Assets<M>,
    whole: &Handle<M>,
    wear: Wear,
    make: impl Fn(&M, Wear) -> M,
) -> Option<Handle<M>> {
    if let Some(copy) = copies.get(&(whole.id(), wear)).and_then(|id| materials.get_strong_handle(*id)) {
        return Some(copy);
    }
    let worn = make(materials.get(whole)?, wear);
    let copy = materials.add(worn);
    copies.insert((whole.id(), wear), copy.id());
    Some(copy)
}

/// Draw the parts of every house whose wear changed as worn as it is.
#[allow(clippy::type_complexity)]
pub(crate) fn wear_houses(
    mut commands: Commands,
    mut seen: ResMut<BuildingWear>,
    plain: Option<ResMut<Assets<StandardMaterial>>>,
    walls: Option<ResMut<Assets<HouseWallMaterial>>>,
    mut copies: Local<(WornCopies<StandardMaterial>, WornCopies<HouseWallMaterial>)>,
    mut parts: Query<(
        Entity,
        &MapPropVisual,
        Option<&mut MeshMaterial3d<StandardMaterial>>,
        Option<&Unworn<StandardMaterial>>,
        Option<&mut MeshMaterial3d<HouseWallMaterial>>,
        Option<&Unworn<HouseWallMaterial>>,
    )>,
) {
    if seen.redraw.is_empty() {
        return;
    }
    let (Some(mut plain), Some(mut walls)) = (plain, walls) else { return };
    let redraw = std::mem::take(&mut seen.redraw);
    let (plain_copies, wall_copies) = &mut *copies;
    for (part, prop, on_plain, was_plain, on_wall, was_wall) in &mut parts {
        let Some(&wear) = redraw.get(&prop.entity_id) else { continue };
        if let Some(mut on) = on_plain {
            let whole = was_plain.map_or_else(|| on.0.clone(), |w| w.0.clone());
            let worn = if wear == Wear::Whole { Some(whole.clone()) } else { worn_copy(plain_copies, &mut plain, &whole, wear, worn_plain) };
            if let Some(worn) = worn {
                on.0 = worn;
                commands.entity(part).try_insert(Unworn(whole));
            }
        }
        if let Some(mut on) = on_wall {
            let whole = was_wall.map_or_else(|| on.0.clone(), |w| w.0.clone());
            let worn = if wear == Wear::Whole { Some(whole.clone()) } else { worn_copy(wall_copies, &mut walls, &whole, wear, worn_wall) };
            if let Some(worn) = worn {
                on.0 = worn;
                commands.entity(part).try_insert(Unworn(whole));
            }
        }
    }
}

/// Whether retail's model of this structure shows `look` some other way than whole.
fn has_own_wear(lib: &UnitRenderLibrary, dressed: &Dressed, look: Look) -> bool {
    lib.parts_in(dressed.art, look) != lib.parts_in(dressed.art, Look { wear: Wear::Whole, ..look })
}

/// Darken the parts of worn structures that retail has only one look of.
#[allow(clippy::type_complexity)]
pub(crate) fn wear_structures(
    mut commands: Commands,
    sim: Res<SimResource>,
    lib: Option<Res<UnitRenderLibrary>>,
    materials: Option<ResMut<Assets<StandardMaterial>>>,
    mut copies: Local<WornCopies<StandardMaterial>>,
    structures: Query<(&Dressed, &Children)>,
    mut parts: Query<(&mut MeshMaterial3d<StandardMaterial>, Option<&Unworn<StandardMaterial>>), With<StructurePart>>,
) {
    let (Some(lib), Some(mut materials)) = (lib, materials) else { return };
    let known = Known::of(&sim);
    for (dressed, children) in &structures {
        let Some(look) = dressed.stands_for.look(known) else { continue };
        let worn = matches!(look.wear, Wear::Worn | Wear::Battered) && !has_own_wear(&lib, dressed, look);
        for &child in children {
            let Ok((mut on, was)) = parts.get_mut(child) else { continue };
            let whole = match was {
                Some(was) => was.0.clone(),
                None if worn => on.0.clone(),
                None => continue,
            };
            let want = if worn { worn_copy(&mut copies, &mut materials, &whole, look.wear, worn_plain) } else { Some(whole.clone()) };
            if let Some(want) = want.filter(|want| *want != on.0) {
                on.0 = want;
                commands.entity(child).try_insert(Unworn(whole));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FogPov;
    use bevy::ecs::system::RunSystemOnce;

    #[test]
    fn a_building_goes_from_whole_to_worn_to_battered_at_two_thirds_and_one_third() {
        for (hp, wear) in [(1000.0, Wear::Whole), (670.0, Wear::Whole), (650.0, Wear::Worn), (340.0, Wear::Worn), (320.0, Wear::Battered), (0.0, Wear::Wrecked)] {
            assert_eq!(Wear::of(hp, 1000.0), wear, "{hp}");
        }
        assert!(wear_amount(Wear::Whole) < wear_amount(Wear::Worn) && wear_amount(Wear::Worn) < wear_amount(Wear::Battered));
    }

    #[test]
    fn only_a_step_down_throws_a_burst_and_the_second_is_the_bigger() {
        use Wear::*;
        assert!(burst_pieces(Some(Whole), Worn) > 0);
        assert!(burst_pieces(Some(Worn), Battered) > burst_pieces(Some(Whole), Worn));
        assert!(burst_pieces(Some(Whole), Battered) > 0, "one shell through both steps");
        for (last, now) in [(None, Battered), (Some(Worn), Worn), (Some(Battered), Worn), (Some(Worn), Whole), (Some(Battered), Wrecked)] {
            assert_eq!(burst_pieces(last, now), 0, "{last:?} to {now:?}");
        }
    }

    const HOUSE: u32 = 9;
    const HOUSE_PROP: u32 = 90_009;

    /// A house at the origin, drawn as one plain part, with a man of team 0 beside it.
    fn street() -> (World, Entity, Handle<StandardMaterial>) {
        let mut w = crate::m20_replay_tests::flat_world(12);
        w.squads.clear();
        let id = w.spawn_squad(0, poz2_sim::SquadRole::LineInfantry).expect("squad");
        let sq = w.squads.get_mut(&id).unwrap();
        (sq.x, sq.z) = (9.0, 0.0);
        w.world_buildings.push(WorldBuilding {
            id: HOUSE,
            entity_id: HOUSE_PROP,
            radius: 6.0,
            hp: 1000.0,
            max_hp: 1000.0,
            half_w: 5.0,
            half_d: 5.0,
            num_slots: 6,
            num_squad_slots: 1,
            ..Default::default()
        });
        let mut world = World::new();
        world.insert_resource(crate::m21_render_clarity_tests::sim_with(w, FogPov::Team0Blue));
        world.resource_mut::<SimResource>().paused = false;
        world.init_resource::<Time>();
        world.insert_resource(SharedAssets::default());
        world.init_resource::<CombatVfxState>();
        world.init_resource::<BuildingWear>();
        let mut plain = Assets::<StandardMaterial>::default();
        let whole = plain.add(StandardMaterial { base_color: Color::srgb(0.7, 0.6, 0.5), ..default() });
        world.insert_resource(plain);
        world.insert_resource(Assets::<HouseWallMaterial>::default());
        let part = world.spawn((MapPropVisual { entity_id: HOUSE_PROP }, MeshMaterial3d(whole.clone()))).id();
        (world, part, whole)
    }

    /// One frame with the house at `hp`: the chunks and the puffs it threw.
    fn frame(world: &mut World, hp: f32) -> (usize, usize) {
        world.resource_mut::<SimResource>().world.world_buildings.last_mut().unwrap().hp = hp;
        for ent in world.query_filtered::<Entity, Or<(With<DebrisChunk>, With<crate::VolumetricPuff>)>>().iter(world).collect::<Vec<_>>() {
            world.despawn(ent);
        }
        world.resource_mut::<Time>().advance_by(std::time::Duration::from_millis(50));
        world.run_system_once(note_wear).unwrap();
        world.run_system_once(wear_houses).unwrap();
        (world.query::<&DebrisChunk>().iter(world).count(), world.query::<&crate::VolumetricPuff>().iter(world).count())
    }

    #[test]
    fn a_shelled_house_sheds_masonry_at_each_step_and_smoulders_when_battered() {
        let (mut world, part, whole) = street();
        let drawn = |world: &World| world.get::<MeshMaterial3d<StandardMaterial>>(part).unwrap().0.clone();
        let light = |world: &World, h: &Handle<StandardMaterial>| world.resource::<Assets<StandardMaterial>>().get(h).unwrap().base_color.to_linear().green;
        assert_eq!(frame(&mut world, 1000.0), (0, 0));
        assert_eq!(frame(&mut world, 700.0), (0, 0), "still green");
        assert_eq!(drawn(&world), whole);

        let (chunks, dust) = frame(&mut world, 600.0);
        assert!(chunks > 0 && dust > 0, "through two thirds");
        let worn = drawn(&world);
        assert!(light(&world, &worn) < light(&world, &whole), "darker");
        assert_eq!(frame(&mut world, 500.0), (0, 0), "once, and a worn house does not smoulder");

        assert!(frame(&mut world, 300.0).0 > chunks, "through one third");
        assert!(light(&world, &drawn(&world)) < light(&world, &worn), "darker yet");
        let wisps: usize = (0..40).map(|_| frame(&mut world, 280.0)).map(|(chunks, wisps)| { assert_eq!(chunks, 0); wisps }).sum();
        assert!((2..=6).contains(&wisps), "a wisp now and then in two seconds, not a fire: {wisps}");

        assert_eq!(frame(&mut world, 1000.0), (0, 0), "repaired without a sound");
        assert_eq!(drawn(&world), whole, "and drawn as it was");
    }

    #[test]
    fn a_house_in_the_fog_gives_nothing_away() {
        let (mut world, part, whole) = street();
        frame(&mut world, 1000.0);
        let far = |world: &mut World, x: f32| {
            let mut sim = world.resource_mut::<SimResource>();
            sim.world.squads.values_mut().for_each(|s| s.x = x);
        };
        far(&mut world, 115.0);
        assert!(!world.resource::<SimResource>().world.is_point_revealed_to_team(0, 0.0, 0.0), "out of sight");
        assert_eq!(frame(&mut world, 300.0), (0, 0));
        assert_eq!(world.get::<MeshMaterial3d<StandardMaterial>>(part).unwrap().0, whole, "drawn as last seen");
        far(&mut world, 9.0);
        frame(&mut world, 300.0);
        assert_ne!(world.get::<MeshMaterial3d<StandardMaterial>>(part).unwrap().0, whole, "seen again");
    }

    #[test]
    fn a_worn_wall_keeps_its_sheet_and_sets_only_its_wear() {
        let whole = HouseWallMaterial {
            base: StandardMaterial::default(),
            extension: crate::house_walls::HouseWallExt { params: Vec4::new(1.0, 0.25, 0.85, 0.0), sheet: crate::handle_from_u128(3), normals: crate::handle_from_u128(4) },
        };
        let worn = worn_wall(&whole, Wear::Worn).extension;
        assert_eq!((worn.params, worn.sheet.id()), (Vec4::new(1.0, 0.25, 0.85, 0.5), whole.extension.sheet.id()));
    }
}
