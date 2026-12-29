//! The Raketenwerfer of a garrison, at the window it fires from.
//!
//! A house swallowed the gun whole: its crew stood at the windows with their rifles while
//! rockets came out of a bare wall. The gun now stands on the sill of its window, shield in
//! the opening and tube out in the open, turns onto what it shoots at, kicks, and is drawn
//! back inside while its crew carries it to another window
//! ([`SimWorld::garrison_weapon_window`]).

use super::*;
use poz2_sim::{GarrisonWindow, WorldBuilding};

/// Points of the retail Raketenwerfer (`raketenwerfer.rgm`, metres, muzzle along `+Z`):
/// where its tube turns, the end of the tube, and the plane its shield stands in.
pub(crate) const PIVOT: Vec3 = Vec3::new(0.0, 0.77, 0.69);
pub(crate) const MUZZLE: Vec3 = Vec3::new(0.0, 1.10, 2.05);
const SHIELD_Z: f32 = 0.52;
/// How far up (rad) the tube of the model points; at a window it lies level.
const TUBE_RISE_RAD: f32 = 0.24;
/// How far (m) over the floor the gun's wheels would stand: its shield fills the window over
/// the sill.
const SILL_M: f32 = 0.55;
/// How far (m) the shield stands out of the wall.
const SHIELD_OUT_M: f32 = 0.10;
/// How far (m) back into the room the gun goes when it is carried off.
const DRAWN_BACK_M: f32 = 2.4;
/// How far (rad) the tube turns either way inside the frame.
const TURN_RAD: f32 = 0.6;
/// How far (m) a shot throws it back.
const KICK_M: f32 = 0.22;
/// Two windows that face within this (rad) of each other face the same way.
const SAME_WAY_RAD: f32 = 0.2;

/// A garrisoned gun as it is drawn.
#[derive(Component, Debug)]
pub(crate) struct GarrisonGun {
    pub squad_id: SquadId,
    pub building_id: u32,
    /// The window it stands at.
    pub slot: u8,
    /// 0 back in the room, 1 out of the window.
    out: f32,
    /// How far the tube is turned off the window's facing, and where it is turning to.
    pub aim: f32,
    aim_target: f32,
    kick: f32,
    shot_tick: u64,
    /// The joint the tube hangs on.
    tube: Entity,
}

/// Whether `sq` has a gun that shows at a window: any anti-tank gun a house takes in.
fn garrisoned_gun(sq: &poz2_sim::Squad) -> Option<u32> {
    sq.garrisoned_in.filter(|_| sq.role == SquadRole::AtGun && sq.models > 0)
}

/// Whether cannon `shot` came from the gun of `sq`: a house may hold two, or a launcher beside
/// one.
fn fired_by(shot: &poz2_sim::ShotEvent, sq: &poz2_sim::Squad) -> bool {
    shot.is_cannon && shot.team == sq.team && shot.shooter_id.is_none_or(|id| id == sq.id)
}

/// The window the gun of `sq` in house `b` stands at, and whether its crew is on the way to
/// another. A window it fires from this tick wins, then the one it stands `at` already as
/// long as that looks the way the sim aims it, then the first of its crew's that does.
/// Without an enemy in sight it waits at its first man's window.
pub(crate) fn gun_window(
    world: &SimWorld,
    b: &WorldBuilding,
    sq: &poz2_sim::Squad,
    at: Option<u8>,
) -> Option<(GarrisonWindow, bool)> {
    let slots = b.window_slots();
    let fired = world.last_shots.iter().filter(|s| fired_by(s, sq));
    if let Some(w) = fired.filter_map(|s| slots.iter().find(|w| shot_from_window(s, w))).next() {
        return Some((*w, false));
    }
    let own: Vec<GarrisonWindow> = world
        .garrison_window_occupants(b.id)
        .into_iter()
        .filter_map(|(id, w, _)| (id == sq.id).then_some(w))
        .collect();
    let stands = at.and_then(|slot| slots.iter().find(|w| w.slot == slot));
    let Some((yaw, moving)) = world.garrison_weapon_window(sq.id) else {
        return stands.or(own.first()).map(|w| (*w, false));
    };
    let that_way = |w: &&GarrisonWindow| wrap_pi(w.yaw - yaw).abs() < SAME_WAY_RAD;
    let w = stands.filter(that_way).or_else(|| own.iter().chain(&slots).find(that_way)).or(stands).or(own.first())?;
    Some((*w, moving))
}

/// Where the gun's model stands at `wall` (a window on the wall plane,
/// [`garrison_wall_window`]), facing straight out of it.
pub(crate) fn gun_pose(wall: &GarrisonWindow, ground: f32, out: f32, kick: f32) -> Transform {
    let (nx, nz) = wall.normal();
    // The window's spot is inside the wall by the inset; the shield stands just outside it.
    let along = GARRISON_WINDOW_INSET_M + SHIELD_OUT_M - SHIELD_Z - DRAWN_BACK_M * (1.0 - out) - KICK_M * kick;
    Transform::from_xyz(wall.x + nx * along, ground + wall.y_offset + SILL_M, wall.z + nz * along)
        .with_rotation(Quat::from_rotation_y(wall.yaw))
}

/// How the tube lies on its joint, turned `aim` off the window's facing.
fn tube_turn(aim: f32) -> Quat {
    Quat::from_rotation_y(aim.clamp(-TURN_RAD, TURN_RAD)) * Quat::from_rotation_x(TUBE_RISE_RAD)
}

/// The end of the tube, and the way it points.
pub(crate) fn gun_muzzle(wall: &GarrisonWindow, ground: f32, aim: f32) -> (Vec3, f32) {
    let muzzle = PIVOT + tube_turn(aim) * (MUZZLE - PIVOT);
    (gun_pose(wall, ground, 1.0, 0.0).transform_point(muzzle), wall.yaw + aim.clamp(-TURN_RAD, TURN_RAD))
}

/// Where cannon `shot` leaves the garrisoned gun that fired it, and the way the tube points.
pub(crate) fn shot_muzzle(
    world: &SimWorld,
    shot: &poz2_sim::ShotEvent,
    bounds: Option<&props::PropMeshBounds>,
) -> Option<(Vec3, f32)> {
    world.squads.values().filter(|sq| fired_by(shot, sq)).find_map(|sq| {
        let bid = garrisoned_gun(sq)?;
        let b = world.world_buildings.iter().find(|b| b.id == bid)?;
        let w = b.window_slots().into_iter().find(|w| shot_from_window(shot, w))?;
        let wall = garrison_wall_window(b, w, house_bounds(bounds, b));
        Some(gun_muzzle(&wall, house_floor_y(world, b, bounds), garrison_aim_off(&wall, shot.to)))
    })
}

/// Draw the gun of every garrisoned anti-tank crew at its window. The enemy sees it where he
/// sees the window ([`garrison_window_seen`]).
#[allow(clippy::too_many_arguments)]
pub(crate) fn sync_garrison_guns(
    mut commands: Commands,
    time: Res<Time>,
    sim: Res<SimResource>,
    unit_lib: Option<Res<UnitRenderLibrary>>,
    house_mesh: Option<Res<props::PropMeshBounds>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut boxes: Local<Option<GarrisonFigureAssets>>,
    mut guns: Query<(Entity, &mut GarrisonGun, &mut Transform, &mut Visibility)>,
    mut tubes: Query<&mut Transform, Without<GarrisonGun>>,
) {
    let world = &sim.world;
    let dt = time.delta_secs().clamp(0.0, 0.1);
    let viewer = pov_team(sim.fog_pov);
    let house_of = |bid: u32| world.world_buildings.iter().find(|b| b.id == bid && !b.destroyed);
    let mut have: HashSet<SquadId> = HashSet::new();
    for (ent, mut gun, mut tf, mut vis) in &mut guns {
        let crew = world.squads.get(&gun.squad_id).filter(|sq| garrisoned_gun(sq) == Some(gun.building_id));
        let stand = crew.and_then(|sq| {
            let b = house_of(gun.building_id)?;
            Some((sq, b, gun_window(world, b, sq, Some(gun.slot))?))
        });
        let Some((sq, b, (w, moving))) = stand else {
            commands.entity(ent).despawn_recursive();
            continue;
        };
        have.insert(gun.squad_id);
        if w.slot != gun.slot {
            // Set up afresh: it comes out of the new window from inside.
            (gun.slot, gun.out, gun.aim, gun.aim_target, gun.kick) = (w.slot, 0.0, 0.0, 0.0, 0.0);
        }
        let wall = garrison_wall_window(b, w, house_bounds(house_mesh.as_deref(), b));
        let shot = world.last_shots.iter().find(|s| fired_by(s, sq) && shot_from_window(s, &w));
        if let Some(shot) = shot.filter(|_| gun.shot_tick != world.tick) {
            gun.shot_tick = world.tick;
            gun.aim_target = garrison_aim_off(&wall, shot.to).clamp(-TURN_RAD, TURN_RAD);
            gun.aim = gun.aim_target;
            (gun.kick, gun.out) = (1.0, 1.0);
        } else if let Some(foe) = sq.focus_target.and_then(|id| world.squads.get(&id)) {
            gun.aim_target = garrison_aim_off(&wall, (foe.x, foe.z)).clamp(-TURN_RAD, TURN_RAD);
        }
        let to = if moving { 0.0 } else { 1.0 };
        gun.out += (to - gun.out) * (1.0 - (-5.0 * dt).exp());
        gun.aim += (gun.aim_target - gun.aim) * (1.0 - (-4.0 * dt).exp());
        *tf = gun_pose(&wall, house_floor_y(world, b, house_mesh.as_deref()), gun.out, gun.kick);
        gun.kick = (gun.kick - dt * 3.0).max(0.0);
        if let Ok(mut tube) = tubes.get_mut(gun.tube) {
            tube.rotation = tube_turn(gun.aim);
        }
        let seen = gun.out > 0.05 && garrison_window_seen(world, viewer, sq.team, &w);
        vis.set_if_neq(if seen { Visibility::Visible } else { Visibility::Hidden });
    }
    for sq in world.squads.values().filter(|sq| !have.contains(&sq.id)) {
        let Some((b, bid)) = garrisoned_gun(sq).and_then(|bid| Some((house_of(bid)?, bid))) else { continue };
        let Some((w, _)) = gun_window(world, b, sq, None) else { continue };
        let art = unit_lib.as_deref().zip(units::squad_crew_weapon_kind(sq)).and_then(|(lib, kind)| {
            let metas = lib.part_meta.get(&kind)?;
            let pivot = metas.iter().find_map(|m| m.traverse_pivot).map(Vec3::from_array)?;
            Some((lib.parts.get(&kind)?, metas, pivot))
        });
        let wall = garrison_wall_window(b, w, house_bounds(house_mesh.as_deref(), b));
        let pose = gun_pose(&wall, house_floor_y(world, b, house_mesh.as_deref()), 0.0, 0.0);
        let root = commands.spawn((pose, Visibility::Hidden, MapScopedEntity)).id();
        let pivot = art.map_or(PIVOT, |(_, _, pivot)| pivot);
        let tube = commands
            .spawn((Transform::from_translation(pivot).with_rotation(tube_turn(0.0)), Visibility::Inherited))
            .id();
        commands.entity(root).add_child(tube);
        if let Some((parts, metas, _)) = art {
            let in_tube = commands.spawn((Transform::from_translation(-pivot), Visibility::Inherited)).id();
            commands.entity(tube).add_child(in_tube);
            for (k, (mesh, mat)) in parts.iter().enumerate() {
                let meta = metas.get(k);
                // Its wheels are under the sill, inside the wall.
                if meta.is_some_and(|m| m.wheel.is_some()) {
                    continue;
                }
                let on = if meta.is_some_and(|m| m.traverse_pivot.is_some()) { in_tube } else { root };
                spawn_vehicle_part(&mut commands, on, (mesh, mat), None, sq.id, None);
            }
        } else {
            // No install: a plain tube and shield in the same places.
            let a = boxes.get_or_insert_with(|| GarrisonFigureAssets::build(&mut meshes, &mut materials));
            let side = GarrisonFigureAssets::side_of(world, sq);
            let along = (MUZZLE - PIVOT).normalize();
            let len = (MUZZLE - PIVOT).length();
            let barrel = Transform::from_translation(along * len * 0.5)
                .with_rotation(Quat::from_rotation_arc(Vec3::Z, along))
                .with_scale(Vec3::new(2.4, 2.4, len / 0.9));
            let shield = Transform::from_xyz(0.0, 0.6, SHIELD_Z).with_scale(Vec3::splat(2.0));
            for (on, mesh, mat, at) in [
                (tube, &a.hmg_barrel, &a.mat_gun, barrel),
                (root, &a.hmg_shield, &a.mat_helmet[side], shield),
            ] {
                let piece = commands.spawn((Mesh3d(mesh.clone()), MeshMaterial3d(mat.clone()), at)).id();
                commands.entity(on).add_child(piece);
            }
        }
        commands.entity(root).insert(GarrisonGun {
            squad_id: sq.id,
            building_id: bid,
            slot: w.slot,
            out: 0.0,
            aim: 0.0,
            aim_target: 0.0,
            kick: 0.0,
            shot_tick: 0,
            tube,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::battlefield_damage_tests::ecs;
    use crate::m52_lane_c_garrison_tests::house;

    const RAK: &str = "raketenwerfer43_88mm_puppchen_antitank_gun_squad_mp";

    /// A Raketenwerfer crew in a house, and an enemy tank `ahead` metres out of its window
    /// `k`, a little to one side.
    fn garrison(k: usize, ahead: f32) -> (SimWorld, SquadId, GarrisonWindow) {
        let mut w = crate::m20_replay_tests::flat_world(5);
        let b = house();
        let window = b.window_slots()[k];
        w.squads.clear();
        w.world_buildings.push(b.clone());
        let id = w.spawn_squad(0, SquadRole::AtGun).unwrap();
        let sq = w.squads.get_mut(&id).unwrap();
        (sq.x, sq.z, sq.garrisoned_in, sq.retail_squad) = (b.x, b.z, Some(b.id), RAK.into());
        let tank = w.spawn_squad(1, SquadRole::LightTank).unwrap();
        let (nx, nz) = window.normal();
        let foe = w.squads.get_mut(&tank).unwrap();
        (foe.x, foe.z) = (window.x + nx * ahead + nz * 4.0, window.z + nz * ahead - nx * 4.0);
        w.squads.get_mut(&id).unwrap().focus_target = Some(tank);
        (w, id, window)
    }

    fn app(w: SimWorld, pov: FogPov) -> World {
        let mut ecs = ecs(w, pov);
        ecs.insert_resource(Assets::<Mesh>::default());
        ecs.insert_resource(Assets::<StandardMaterial>::default());
        ecs
    }

    fn roll(ecs: &mut World, frames: usize) {
        let mut frame = Schedule::default();
        frame.add_systems((sync_garrison_guns, sync_garrison_window_shooters).chain());
        for _ in 0..frames {
            ecs.resource_mut::<Time>().advance_by(std::time::Duration::from_millis(33));
            frame.run(ecs);
        }
    }

    fn gun(ecs: &mut World) -> (u8, f32, Transform, Visibility) {
        let (g, tf, vis) = ecs.query::<(&GarrisonGun, &Transform, &Visibility)>().single(ecs);
        (g.slot, g.aim, *tf, *vis)
    }

    /// The shot the crew fires at its tank from window `w`, as the sim tells it.
    fn fire(world: &mut SimWorld, id: SquadId, w: &GarrisonWindow) {
        let foe = world.squads[&id].focus_target.unwrap();
        let to = (world.squads[&foe].x, world.squads[&foe].z);
        world.tick += 1;
        world.last_shots = vec![poz2_sim::ShotEvent {
            shooter_id: Some(id),
            from: (w.x, w.z),
            to,
            team: 0,
            is_cannon: true,
            hit: true,
            penetrated: true,
            is_sniper: false,
            sniper_kill: false,
            weapon_stem: poz2_sim::combat::weapon_stem::WeaponStem::EMPTY,
            ..Default::default()
        }];
    }

    #[test]
    fn a_garrisoned_rak_looks_out_of_the_window_it_fires_from() {
        let sides = house().window_slots().len();
        assert!(sides >= 4, "{sides}");
        for k in 0..sides {
            let (mut w, id, window) = garrison(k, 25.0);
            fire(&mut w, id, &window);
            let b = house();
            let wall = garrison_wall_window(&b, window, None);
            let shot = w.last_shots[0];
            let (muzzle, yaw) = shot_muzzle(&w, &shot, None).expect("its gun fired it");
            let mut ecs = app(w, FogPov::ObserverAll);
            roll(&mut ecs, 60);
            let (slot, aim, at, vis) = gun(&mut ecs);
            assert_eq!((slot, vis), (window.slot, Visibility::Visible));
            let n = Vec3::new(wall.normal().0, 0.0, wall.normal().1);
            assert!((at.rotation * Vec3::Z).dot(n) > 0.9999, "square in its window");
            // The shield stands just out of the wall face and the tube well out of it, both
            // between the floor and the ceiling of the storey.
            let face = Vec3::new(wall.x, 0.0, wall.z) + n * GARRISON_WINDOW_INSET_M;
            let out = |p: Vec3| (p - face).dot(n);
            let shield = out(at.transform_point(Vec3::new(0.0, 0.6, SHIELD_Z)));
            assert!((0.05..0.2).contains(&shield), "{shield}");
            assert!((1.0..1.9).contains(&out(muzzle)), "{}", out(muzzle));
            let up = muzzle.y - wall.y_offset;
            assert!((0.8..1.6).contains(&up), "{up}");
            // The tube is laid on the tank, and the flash is at its end.
            assert!(aim.abs() > 0.05 && wrap_pi(wall.yaw + aim - yaw).abs() < 0.02, "{aim}");
            assert!((shot.to.0 - muzzle.x).atan2(shot.to.1 - muzzle.z) - yaw < 0.1);
            // No rifleman stands in the breech; the rest of the crew keeps its windows.
            let men: Vec<(u8, Visibility)> =
                ecs.query::<(&GarrisonWindowFigure, &Visibility)>().iter(&ecs).map(|(f, v)| (f.slot, *v)).collect();
            assert!(men.len() > 1, "{men:?}");
            for (slot, vis) in men {
                assert_eq!(vis == Visibility::Hidden, slot == window.slot);
            }
        }
    }

    /// Two guns share a house: the shot of one used to pull the other to its window and kick it.
    #[test]
    fn a_shot_moves_only_the_gun_that_fired_it() {
        let (mut w, id, _) = garrison(2, 25.0);
        let mate = w.spawn_squad(0, SquadRole::AtGun).unwrap();
        let b = house();
        let sq = w.squads.get_mut(&mate).unwrap();
        (sq.x, sq.z, sq.garrisoned_in, sq.retail_squad) = (b.x, b.z, Some(b.id), RAK.into());
        w.world_buildings[0].occupants = vec![mate, id];
        let own = gun_window(&w, &b, &w.squads[&mate], None).unwrap().0;
        let window = b.window_slots().into_iter().find(|w| w.slot != own.slot).unwrap();
        fire(&mut w, id, &window);
        assert_eq!(gun_window(&w, &b, &w.squads[&id], None).unwrap().0.slot, window.slot);
        assert_eq!(gun_window(&w, &b, &w.squads[&mate], None).unwrap().0.slot, own.slot);
        assert!(shot_muzzle(&w, &w.last_shots[0], None).is_some());
        let mut ecs = app(w, FogPov::ObserverAll);
        roll(&mut ecs, 1);
        for g in ecs.query::<&GarrisonGun>().iter(&ecs) {
            assert_eq!(g.slot == window.slot, g.squad_id == id);
        }
        // A launcher's shot from the same house is no gun's.
        let world = &mut ecs.resource_mut::<SimResource>().world;
        world.last_shots[0].shooter_id = Some(9999);
        assert!(shot_muzzle(world, &world.last_shots[0], None).is_none());
    }

    #[test]
    fn the_gun_goes_to_the_window_the_sim_aims_it_from_and_leaves_with_its_crew() {
        // The real sim turns it onto the tank, without a shot.
        let (w, id, window) = garrison(0, 25.0);
        let mut ecs = app(w, FogPov::ObserverAll);
        for _ in 0..3 * poz2_sim::SIM_TICK_HZ {
            ecs.resource_mut::<SimResource>().world.step();
            roll(&mut ecs, 4);
        }
        let world = &ecs.resource::<SimResource>().world;
        let (yaw, moving) = world.garrison_weapon_window(id).expect("aimed");
        assert!(!moving && wrap_pi(yaw - window.yaw).abs() < 0.3, "{yaw} {window:?}");
        let (slot, _, at, vis) = gun(&mut ecs);
        let stands = house().window_slots().into_iter().find(|w| w.slot == slot).unwrap();
        assert!(wrap_pi(stands.yaw - yaw).abs() < SAME_WAY_RAD && vis == Visibility::Visible);
        assert!((at.rotation * Vec3::Z).dot(Vec3::new(yaw.sin(), 0.0, yaw.cos())) > 0.97);
        // Out of the house, no gun is left in the window.
        ecs.resource_mut::<SimResource>().world.squads.get_mut(&id).unwrap().garrisoned_in = None;
        roll(&mut ecs, 1);
        assert_eq!(ecs.query::<&GarrisonGun>().iter(&ecs).count(), 0);
    }

    /// Without the game's art the men and the shield wear their army's colour, not that of the
    /// team it happens to be on: the sides of a map can be swapped.
    #[test]
    fn a_plain_garrison_wears_its_armys_cloth_on_either_team() {
        use poz2_sim::Faction;
        let worn = |army: Faction| {
            let (mut w, id, _) = garrison(0, 25.0);
            w.players[0].faction = army;
            assert_eq!(w.squads[&id].team, 0);
            GarrisonFigureAssets::side_of(&w, &w.squads[&id])
        };
        assert_eq!([Faction::Soviet, Faction::UsForces, Faction::British].map(worn), [0; 3]);
        assert_eq!([Faction::Wehrmacht, Faction::Okw].map(worn), [1; 2]);
        // An owner who left the game: the army the squad was raised in.
        let (mut w, id, _) = garrison(0, 25.0);
        let squad = w.squads.get_mut(&id).unwrap();
        (squad.owner, squad.origin_faction) = (99, Faction::Okw);
        assert_eq!(GarrisonFigureAssets::side_of(&w, &w.squads[&id]), 1);
    }

    #[test]
    fn the_enemy_sees_the_gun_only_where_he_sees_the_window() {
        let (mut w, id, window) = garrison(0, 25.0);
        fire(&mut w, id, &window);
        let tank = w.squads[&id].focus_target.unwrap();
        // No enemy anywhere near.
        w.squads.remove(&tank);
        for (pov, want) in [
            (FogPov::Team0Blue, Visibility::Visible),
            (FogPov::Team1Red, Visibility::Hidden),
            (FogPov::ObserverAll, Visibility::Visible),
        ] {
            let mut ecs = app(w.clone(), pov);
            roll(&mut ecs, 30);
            assert_eq!(gun(&mut ecs).3, want, "{pov:?}");
        }
    }

    /// The points this file has of the retail gun are where its mesh has them.
    #[test]
    fn live_the_raks_pivot_tube_and_shield_are_where_its_model_has_them() {
        let Some(vfs) = crate::building_texture_audit::modded_vfs() else { return };
        let path = "data/art/armies/west_german/weapons/raketenwerfer/raketenwerfer.rgm";
        let bytes = vfs.read(path).expect("raketenwerfer");
        let mut model = poz2_art::RgmModel::parse_with_strip_filter(&bytes, |n| {
            let n = n.to_ascii_lowercase();
            !["carried", "abandon", "orphan", "wreck", "destroy"].iter().any(|k| n.contains(k))
        })
        .expect("parsed");
        let pivot = at_gun::split_towed_gun_traverse(&mut model).expect("a traverse");
        assert!(pivot.distance(PIVOT) < 0.06, "{pivot}");
        let (tube, body): (Vec<_>, Vec<_>) =
            model.submeshes.iter().partition(|s| s.name.starts_with(at_gun::AT_GUN_TRAVERSE_PART_PREFIX));
        // The traverse part's points are in the gun's own space already; its pivot is only the
        // axis it turns about.
        let points = |subs: &[&poz2_art::RgmSubmesh], axis_only: bool| -> Vec<Vec3> {
            let of = |s: &&poz2_art::RgmSubmesh| {
                let at = if axis_only { Vec3::ZERO } else { Vec3::from_array(s.pivot) };
                s.indices.iter().map(|&i| Vec3::from_array(s.positions[i as usize]) + at).collect::<Vec<_>>()
            };
            subs.iter().flat_map(of).collect()
        };
        let tube = points(&tube, true);
        let tip = tube.iter().map(|p| p.z).fold(f32::MIN, f32::max);
        let rim: Vec<&Vec3> = tube.iter().filter(|p| p.z > tip - 0.12).collect();
        let middle = rim.iter().map(|p| **p).sum::<Vec3>() / rim.len() as f32;
        assert!((tip - MUZZLE.z).abs() < 0.06 && middle.xy().distance(MUZZLE.xy()) < 0.08, "{middle} {tip}");
        let level = tube_turn(0.0) * (middle - pivot).normalize();
        assert!(level.y.abs() < 0.16, "the tube lies level: {level}");
        // The highest part of the carriage is its shield.
        let body = points(&body, false);
        let top: Vec<f32> = body.iter().filter(|p| p.y > 0.85).map(|p| p.z).collect();
        let shield = top.iter().sum::<f32>() / top.len() as f32;
        assert!((shield - SHIELD_Z).abs() < 0.15, "{shield}");
    }
}
