//! A little more light on the shaded walls of buildings, and on uniforms.
//!
//! The light of v0.94 has deep shade, which suits ground and armour. A tall dark wall
//! turned from the sun has nothing else to show itself by: the timbers and canvas of a US base
//! on a snow map were one dark shape. The walls alone therefore give back a small share of
//! their own colour whatever light falls on them. In the sun it is lost in what is there
//! already; in the shade it is what the boards and windows are read by. It is colour times a
//! constant, so black stays black and no wall turns milky.
//!
//! A soldier is a few dozen pixels of dark cloth seen from above, mostly with the sun behind
//! him: field grey and olive alike were black figures on snow and wet cobbles (v0.98). The men
//! get the same light, more of it.
//!
//! Neither the ground banked up against a building ([`crate::seated`]) nor anything that is no
//! structure takes any of it.

use bevy::prelude::*;

use crate::house_walls::HouseWallMaterial;
use crate::structure_looks::Part;
use crate::units::UnitRenderLibrary;
use crate::{MapAtmosphere, RetailAtmosphere};

/// What a wall gives back of its colour on a snow map, in units of the picture before its tone
/// curve. Under Langres' flat ambient a shaded wall gets 0.057 of it from that alone.
const SNOW_FILL: f32 = 0.018;
/// The same on a map without snow, whose ground throws more light on the walls.
const SUMMER_FILL: f32 = 0.007;
/// What a uniform gives back of its colour on a snow map, in the same units.
// data-driven-ok: calibrated against our own tone curve, no retail field
const SNOW_FILL_ON_MEN: f32 = 0.14;
/// The same on a map without snow.
// data-driven-ok: calibrated against our own tone curve, no retail field
const SUMMER_FILL_ON_MEN: f32 = 0.05;

pub(crate) struct FacadeFillPlugin;

impl Plugin for FacadeFillPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(PostUpdate, fill_facades.before(bevy::asset::AssetEventSystems));
    }
}

/// The fill of a map's walls.
fn facade_fill(atmo: &RetailAtmosphere) -> f32 {
    if atmo.is_winter() { SNOW_FILL } else { SUMMER_FILL }
}

/// The fill of the men on it.
fn uniform_fill(atmo: &RetailAtmosphere) -> f32 {
    if atmo.is_winter() { SNOW_FILL_ON_MEN } else { SUMMER_FILL_ON_MEN }
}

/// Give `material` the `fill`; whether that changed it. What glows by itself keeps its glow.
fn fill(material: &StandardMaterial, fill: f32) -> Option<StandardMaterial> {
    let own_glow = material.emissive != LinearRgba::BLACK && material.emissive_texture != material.base_color_texture;
    let tint = material.base_color.to_linear();
    let want = LinearRgba::rgb(tint.red * fill, tint.green * fill, tint.blue * fill);
    if own_glow || material.unlit || material.base_color_texture.is_none() || material.emissive == want {
        return None;
    }
    Some(StandardMaterial { emissive: want, emissive_texture: material.base_color_texture.clone(), ..material.clone() })
}

/// Fill the structures of the bases, the men and the walls of the map's houses for the map that is
/// loaded, and houses that are loaded later.
fn fill_facades(
    atmo: Option<Res<MapAtmosphere>>,
    lib: Option<Res<UnitRenderLibrary>>,
    materials: Option<ResMut<Assets<StandardMaterial>>>,
    walls: Option<ResMut<Assets<HouseWallMaterial>>>,
    mut filled_walls: Local<usize>,
) {
    let Some(atmo) = atmo else { return };
    let share = facade_fill(&atmo.0);
    if let (Some(lib), Some(mut materials)) = (lib, materials)
        && (atmo.is_changed() || lib.is_changed())
    {
        let whole = lib.looks.keys().filter_map(|kind| lib.parts.get(kind)).flatten();
        let others = lib.looks.values().flat_map(|l| l.parts.iter().map(|(part, _): &(Part, u32)| part));
        let men = lib.parts.iter().filter(|(kind, _)| kind.is_infantry() || crate::gunners::is_crew(**kind));
        let men = men.flat_map(|(_, parts)| parts).map(|(_, handle)| (handle, uniform_fill(&atmo.0)));
        for (handle, share) in whole.chain(others).map(|(_, handle)| (handle, share)).chain(men) {
            if let Some(lit) = materials.get(handle).and_then(|m| fill(m, share)) {
                crate::engine_helpers::put(&mut materials, handle, lit);
            }
        }
    }
    if let Some(mut walls) = walls
        && (atmo.is_changed() || walls.len() != *filled_walls)
    {
        *filled_walls = walls.len();
        let lit: Vec<_> = walls.iter().filter_map(|(id, wall)| Some((id, fill(&wall.base, share)?))).collect();
        for (id, base) in lit {
            if let Some(mut wall) = walls.get_mut(id) {
                wall.base = base;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::structure_looks::LookParts;
    use crate::units::UnitArtKind;

    fn winter() -> RetailAtmosphere {
        RetailAtmosphere { snow_depth: 0.3, ..RetailAtmosphere::LANGRES }
    }

    /// A US barracks, a tank and a rifleman, painted alike.
    #[test]
    fn structures_and_men_are_lifted_and_most_on_snow_maps() {
        let mut world = World::new();
        let mut materials = Assets::<StandardMaterial>::default();
        let picture: Handle<Image> = crate::handle_from_u128(7);
        let painted = || StandardMaterial { base_color_texture: Some(picture.clone()), ..default() };
        let mut lib = UnitRenderLibrary::default();
        let kinds = [UnitArtKind::for_building(0, poz2_sim::BuildingKind::Hq), UnitArtKind::SovietTank, UnitArtKind::SovietInfantry];
        let [building, tank, man] = kinds.map(|kind| {
            let handle = materials.add(painted());
            lib.parts.insert(kind, vec![(Handle::default(), handle.clone())]);
            handle
        });
        let ruin = materials.add(painted());
        let look = LookParts { parts: vec![((Handle::default(), ruin.clone()), 1)], ..default() };
        lib.looks.insert(kinds[0], look);
        world.insert_resource(materials);
        world.insert_resource(lib);
        world.insert_resource(MapAtmosphere(winter()));
        let mut lift = Schedule::default();
        lift.add_systems(fill_facades);
        lift.run(&mut world);
        let glow = |world: &World, h: &Handle<StandardMaterial>| {
            let m = world.resource::<Assets<StandardMaterial>>().get(h).unwrap();
            assert!(m.emissive == LinearRgba::BLACK || m.emissive_texture == m.base_color_texture, "its own colours");
            m.emissive.green
        };
        assert!((glow(&world, &building) - SNOW_FILL).abs() < 1e-6 && (glow(&world, &ruin) - SNOW_FILL).abs() < 1e-6);
        assert_eq!(glow(&world, &tank), 0.0, "armour stays as it is");
        assert!((glow(&world, &man) - SNOW_FILL_ON_MEN).abs() < 1e-6);
        // The next map has no snow.
        world.insert_resource(MapAtmosphere(RetailAtmosphere::LANGRES));
        lift.run(&mut world);
        assert!((glow(&world, &building) - SUMMER_FILL).abs() < 1e-6);
        assert!((glow(&world, &man) - SUMMER_FILL_ON_MEN).abs() < 1e-6);
    }

    #[test]
    fn the_fill_is_a_touch_and_never_a_glow() {
        // A third of the flat ambient alone, itself less than half of what reaches a shaded wall.
        let ambient = crate::RETAIL_AMBIENT_PER_SCALE * RetailAtmosphere::LANGRES.ambient_scale
            * crate::sky_ibl::FLAT_AMBIENT_SHARE_WITH_IBL
            * bevy::camera::Exposure::default().exposure();
        assert!(SNOW_FILL < ambient * 0.4 && SNOW_FILL > ambient * 0.15, "{SNOW_FILL} beside {ambient}");
        const { assert!(SUMMER_FILL < SNOW_FILL && SUMMER_FILL_ON_MEN < SNOW_FILL_ON_MEN) };
        // On men it is no more than the whole light of the shade: the sun still shapes them.
        assert!(SNOW_FILL_ON_MEN < ambient * 2.0, "{SNOW_FILL_ON_MEN} beside {ambient}");
        let lamp = StandardMaterial { emissive: LinearRgba::rgb(3.0, 2.0, 1.0), base_color_texture: Some(Handle::default()), ..default() };
        assert!(fill(&lamp, SNOW_FILL).is_none(), "a lamp keeps its own light");
        assert!(fill(&StandardMaterial::default(), SNOW_FILL).is_none(), "nothing without a picture");
    }
}
