//! #144: bunkers, gun positions and walls are picked where they are drawn, from a camera that
//! looks at them from the side.

use bevy::input::ButtonInput;
use bevy::window::PrimaryWindow;
use poz2_sim::{ArmyStatsDb, BunkerUpgrade, Faction, MatchSetup, SquadId, SquadRole};

use super::*;
use crate::qol_tests::{input_app, squad};
use crate::units::{PreloadedUnitArt, UnitArtKind};
use crate::{FogPov, SimResource};

const ARMIES: [Faction; 5] =
    [Faction::Soviet, Faction::Wehrmacht, Faction::UsForces, Faction::Okw, Faction::British];
const GUNS: [FieldDefenseKind; 5] = [
    FieldDefenseKind::Bunker,
    FieldDefenseKind::MortarPit,
    FieldDefenseKind::Pak43,
    FieldDefenseKind::Bofors,
    FieldDefenseKind::SeventeenPounder,
];

/// `army` against another, with nobody and nothing on the field.
fn field(army: Faction) -> SimWorld {
    let foe = if army == Faction::Wehrmacht { Faction::Soviet } else { Faction::Wehrmacht };
    let setup = MatchSetup { seed: 144, players: vec![(0, army), (1, foe)] };
    let mut w = SimWorld::from_map_with_setup(crate::fog::tests::flat_map(), ArmyStatsDb::defaults(), &setup);
    w.squads.clear();
    w.buildings.retain(|b| b.kind == BuildingKind::Hq);
    w
}

fn defense(w: &mut SimWorld, pid: PlayerId, kind: FieldDefenseKind, (x, z): (f32, f32), yaw: f32) -> StructureId {
    let id = 8800 + w.field_defenses.len() as u32;
    let (team, faction) = (w.players[pid as usize].team, w.players[pid as usize].faction);
    w.field_defenses.push(FieldDefense {
        id,
        owner: pid,
        team,
        faction,
        kind,
        x,
        z,
        yaw,
        hp: kind.max_hp(),
        max_hp: kind.max_hp(),
        build_progress: 1.0,
        build_time_secs: 30.0,
        fire_cd: 0.0,
        destroyed: false,
        bunker_upgrade: BunkerUpgrade::None,
        point_index: None,
        squares_built: 0,
        squares_target: 0,
        square_mines: Vec::new(),
    });
    StructureId::Defense(id)
}

fn base_bunker(w: &mut SimWorld, pid: PlayerId, (x, z): (f32, f32), yaw: f32) -> StructureId {
    let mut b = w.buildings.iter().find(|b| b.owner == pid).expect("its headquarters").clone();
    b.id = 900 + w.buildings.len() as u32;
    (b.kind, b.x, b.z, b.yaw) = (BuildingKind::BaseBunker, x, z, yaw);
    let id = StructureId::Building(b.id);
    w.buildings.push(b);
    id
}

/// The game's window with a camera 45 degrees over the horizon, `far` metres off `(0, 0)`,
/// looking along `yaw`.
fn desk(w: SimWorld, yaw: f32, far: f32) -> App {
    let mut app = input_app(w, PlayerControlState::default(), (0.0, 0.0));
    app.world_mut().resource_mut::<SimResource>().fog_pov = FogPov::ObserverAll;
    let world = app.world_mut();
    let mut camera = world.query::<(&mut Transform, &mut crate::camera::RtsCamera)>();
    let (mut at, mut rts) = camera.single_mut(world).unwrap();
    (rts.yaw, rts.pitch, rts.distance) = (yaw, 0.8, far);
    *at = rts.compute_transform();
    app.update();
    app
}

fn on_screen(app: &mut App, at: Vec3) -> Vec2 {
    let world = app.world_mut();
    let (camera, tf) = world.query::<(&Camera, &GlobalTransform)>().single(world).unwrap();
    camera.world_to_viewport(tf, at).expect("in view")
}

fn point(app: &mut App, at: Vec2) {
    let world = app.world_mut();
    world.query_filtered::<&mut Window, With<PrimaryWindow>>().single_mut(world).unwrap().set_cursor_position(Some(at));
}

/// Down at `from`, up at `to`.
fn stroke(app: &mut App, button: MouseButton, from: Vec2, to: Vec2) {
    point(app, from);
    app.world_mut().resource_mut::<ButtonInput<MouseButton>>().press(button);
    app.update();
    app.world_mut().resource_mut::<ButtonInput<MouseButton>>().clear();
    point(app, to);
    app.update();
    app.world_mut().resource_mut::<ButtonInput<MouseButton>>().release(button);
    app.update();
    app.world_mut().resource_mut::<ButtonInput<MouseButton>>().clear();
    app.update();
}

fn click(app: &mut App, at: Vec3) {
    let at = on_screen(app, at);
    stroke(app, MouseButton::Left, at, at);
}

fn ctrl(app: &App) -> &PlayerControlState {
    app.world().resource::<PlayerControlState>()
}

fn picked(app: &App) -> Option<StructureId> {
    let ctrl = ctrl(app);
    ctrl.selected_building.map(StructureId::Building).or(ctrl.selected_defense.map(StructureId::Defense))
}

/// The top of the wall that faces away from the camera is over ground metres behind it, where
/// the wire strung round a bunker lies: that wire took the click.
#[test]
fn a_click_on_the_roof_of_a_bunker_is_not_the_wire_behind_it() {
    let mut taken_by_wire = 0;
    for army in ARMIES {
        for turn in 0..8 {
            let yaw = turn as f32 * std::f32::consts::FRAC_PI_4;
            let mut w = field(army);
            let bunker = defense(&mut w, 0, FieldDefenseKind::Bunker, (0.0, 0.0), 0.7);
            // Wire on every side, 4.5 m from the middle.
            for side in 0..8 {
                let a = side as f32 * std::f32::consts::FRAC_PI_4;
                defense(&mut w, 0, FieldDefenseKind::BarbedWire, (a.sin() * 5.0, a.cos() * 5.0), a);
            }
            let hull = defense_hull(Known::to_all(&w), None, &w.field_defenses[0]);
            let ground = w.clone();
            let mut app = desk(w, yaw, 40.0);
            // The far edge of the roof.
            let view = app.world_mut().query_filtered::<&Transform, With<Camera>>().single(app.world()).unwrap().forward().with_y(0.0);
            let roof = |f: f32| hull.middle().with_y(1.5) + view.normalize() * f;
            let eye = app.world_mut().query_filtered::<&Transform, With<Camera>>().single(app.world()).unwrap().translation;
            for at in [roof(0.0), roof(1.5), roof(2.4)] {
                let behind = eye + (at - eye) * (eye.y / (eye.y - at.y));
                let by_ground = input::own_defense_at(&ground, 0, behind.x, behind.z).map(|d| StructureId::Defense(d.id));
                taken_by_wire += usize::from(by_ground != Some(bunker));
                ctrl_mut(&mut app).selected_defense = None;
                click(&mut app, at);
                assert_eq!(picked(&app), Some(bunker), "{army:?} seen along {yaw}: {at}");
            }
        }
    }
    assert!(taken_by_wire > 20, "the ground behind it says otherwise: {taken_by_wire}");
}

fn ctrl_mut(app: &mut App) -> Mut<'_, PlayerControlState> {
    app.world_mut().resource_mut::<PlayerControlState>()
}

/// Soldiers beside a bunker, before it and behind it stay theirs to click, and the bunker is
/// what is clicked between them.
#[test]
fn soldiers_round_a_bunker_keep_their_clicks() {
    for base in [false, true] {
        let mut w = field(Faction::Wehrmacht);
        let bunker = if base {
            base_bunker(&mut w, 0, (0.0, 0.0), 0.0)
        } else {
            defense(&mut w, 0, FieldDefenseKind::Bunker, (0.0, 0.0), 0.0)
        };
        let men: Vec<SquadId> = [(6.0, 0.0), (-6.0, 1.0), (0.0, 7.0), (0.0, -7.0)]
            .map(|(x, z)| squad(&mut w, 0, SquadRole::LineInfantry, x, z))
            .to_vec();
        let mut app = desk(w, 0.4, 45.0);
        for id in &men {
            let sq = &app.world().resource::<SimResource>().world.squads[id];
            let (dx, dz) = sq.slot_offsets.first().copied().unwrap_or_default();
            let at = Vec3::new(sq.x + dx, 0.9, sq.z + dz);
            click(&mut app, at);
            let ctrl = ctrl(&app);
            assert!(ctrl.selected.contains(id) && picked(&app).is_none(), "base {base}: squad {id} at {at}");
        }
        click(&mut app, Vec3::new(0.0, 1.2, 0.0));
        assert_eq!(picked(&app), Some(bunker), "base {base}");
        assert!(ctrl(&app).selected.is_empty());
    }
}

/// A box takes the squads in it; with none of one's own there, the bunker or the gun it is drawn
/// over, and never an enemy's or a wall.
#[test]
fn a_box_over_a_lone_bunker_takes_it() {
    for (what, own) in [("bunker", true), ("base bunker", true), ("enemy's", false), ("wire", false)] {
        for with_squad in [false, true] {
            let mut w = field(Faction::Okw);
            let id = match what {
                "bunker" => defense(&mut w, 0, FieldDefenseKind::Bunker, (0.0, 0.0), 0.0),
                "base bunker" => base_bunker(&mut w, 0, (0.0, 0.0), 0.0),
                "enemy's" => defense(&mut w, 1, FieldDefenseKind::Bunker, (0.0, 0.0), 0.0),
                _ => defense(&mut w, 0, FieldDefenseKind::BarbedWire, (0.0, 0.0), 0.0),
            };
            let man = with_squad.then(|| squad(&mut w, 0, SquadRole::LineInfantry, 5.0, 0.0));
            let mut app = desk(w, 0.0, 45.0);
            let mid = on_screen(&mut app, Vec3::ZERO);
            stroke(&mut app, MouseButton::Left, mid - Vec2::splat(160.0), mid + Vec2::splat(160.0));
            let ctrl = ctrl(&app);
            assert_eq!(ctrl.selected.iter().copied().collect::<Vec<_>>(), Vec::from_iter(man), "{what}");
            assert_eq!(picked(&app), (own && !with_squad).then_some(id), "{what}, squad {with_squad}");
            if let Some(man) = man {
                // The squad lets go of the bunker that was selected before it.
                select_own(&app.world().resource::<SimResource>().world.clone(), 0, &mut ctrl_mut(&mut app), id);
                stroke(&mut app, MouseButton::Left, mid - Vec2::splat(160.0), mid + Vec2::splat(160.0));
                assert_eq!(picked(&app), None, "{what} and squad {man}");
            }
            // One drawn across a corner of it does too, an empty one takes nothing.
            if !with_squad {
                stroke(&mut app, MouseButton::Left, mid - Vec2::splat(60.0), mid - Vec2::splat(4.0));
                assert_eq!(picked(&app), own.then_some(id), "{what}: across its corner");
                ctrl_mut(&mut app).selected_defense = None;
                ctrl_mut(&mut app).selected_building = None;
                let far = mid + Vec2::new(300.0, 200.0);
                stroke(&mut app, MouseButton::Left, far, far + Vec2::splat(80.0));
                assert_eq!(picked(&app), None, "{what}: beside it");
            }
        }
    }
}

/// The pointer on the roof is on the bunker, for its health bar and for the squad sent in.
#[test]
fn pointing_at_the_roof_is_pointing_at_the_bunker() {
    let mut w = field(Faction::British);
    let post = defense(&mut w, 0, FieldDefenseKind::MortarPit, (0.0, 0.0), 0.0);
    defense(&mut w, 0, FieldDefenseKind::Sandbags, (0.0, 9.0), 0.0);
    let mut app = desk(w, 0.0, 40.0);
    let at = on_screen(&mut app, Vec3::new(0.0, 1.5, 0.5));
    point(&mut app, at);
    app.update();
    assert_eq!(ctrl(&app).hover_low.map(|low| low.id), Some(post));
    let away = on_screen(&mut app, Vec3::new(14.0, 0.0, 0.0));
    point(&mut app, away);
    app.update();
    assert_eq!(ctrl(&app).hover_low, None);
}

/// An enemy's base bunker opens its card, a teammate's too, and neither is selected.
#[test]
fn an_enemy_bunker_is_inspected_where_it_is_drawn() {
    let mut w = field(Faction::Soviet);
    let StructureId::Building(id) = base_bunker(&mut w, 1, (0.0, 0.0), 0.0) else { unreachable!() };
    let ray = |to: Vec3| {
        let from = Vec3::new(0.0, 28.0, -28.0);
        (from, to - from)
    };
    let sim = crate::qol_tests::sim_resource(w);
    let ray = ray(Vec3::new(1.0, 2.8, 2.5));
    let low = under_ray(Known::to_all(&sim.world), None, ray);
    assert_eq!(low.map(|low| low.id), Some(StructureId::Building(id)));
    let mut ctrl = PlayerControlState::default();
    assert!(!select_own(&sim.world, 0, &mut ctrl, StructureId::Building(id)));
    assert!(ctrl.selected_building.is_none());
}

/// A headquarters in front of a bunker hides it.
#[test]
fn a_bunker_behind_the_headquarters_is_not_picked_through_it() {
    let mut w = field(Faction::Wehrmacht);
    let (hx, hz) = w.buildings.iter().find(|b| b.owner == 0).map(|b| (b.x, b.z)).unwrap();
    defense(&mut w, 0, FieldDefenseKind::Bunker, (hx, hz + 14.0), 0.0);
    let aim = Vec3::new(hx, 1.0, hz + 14.0);
    let from = |back: f32| aim + Vec3::new(0.0, 14.0, back);
    let known = Known::to_all(&w);
    assert!(under_ray(known, None, (from(-40.0), aim - from(-40.0))).is_none(), "through the headquarters");
    assert!(under_ray(known, None, (from(40.0), aim - from(40.0))).is_some(), "from its own side");
}

/// What lies close by the line of sight is only picked when that meets nothing else: a click on
/// the wall of the headquarters is not one on the sandbags at its foot.
#[test]
fn sandbags_at_the_foot_of_the_headquarters_leave_it_its_clicks() {
    let mut w = field(Faction::Wehrmacht);
    let hq = w.buildings.iter().find(|b| b.owner == 0).unwrap().clone();
    let front = hq.z - poz2_sim::building_obstacle_radius(hq.kind) - 4.0;
    let bags = defense(&mut w, 0, FieldDefenseKind::Sandbags, (hq.x, front), 0.0);
    let (known, hull) = (Known::to_all(&w), defense_hull(Known::to_all(&w), None, &w.field_defenses[0]));
    // Just over the top of the sandbags, at the wall behind them, and at the sandbags.
    let top = hull.corners().iter().map(|c| c.y).fold(f32::MIN, f32::max);
    let from = Vec3::new(hq.x, 20.0, front - 40.0);
    let past = |y: f32| (from, Vec3::new(hq.x, y, hull.middle().z) - from);
    let clear = past(top + 0.6);
    let wall = |ray: (Vec3, Vec3)| input::building_body_t(&w, &hq, ray.0, ray.1.normalize());
    assert!(hull.ray_t(clear.0, clear.1.normalize(), 0.0).is_none(), "beside them");
    assert!(hull.ray_t(clear.0, clear.1.normalize(), MARGIN_M).is_some(), "but near");
    assert!(wall(clear).is_some());
    assert_eq!(under_ray(known, None, clear), None);
    assert_eq!(under_ray(known, None, past(top - 0.3)).map(|low| low.id), Some(bags));
}

/// Nor is anything picked through a house of the map: a squad sent into the house used to be sent
/// to the bunker behind it.
#[test]
fn a_bunker_behind_a_house_is_not_picked_through_it() {
    let mut w = field(Faction::Wehrmacht);
    let bunker = defense(&mut w, 0, FieldDefenseKind::Bunker, (0.0, 0.0), 0.0);
    let house = poz2_sim::WorldBuilding { id: 5, z: -9.0, radius: 4.0, hp: 900.0, max_hp: 900.0, ..Default::default() };
    w.world_buildings.push(house);
    let ray = |z: f32| (Vec3::new(0.0, 16.0, z), Vec3::new(0.0, 1.0, 0.0) - Vec3::new(0.0, 16.0, z));
    let pick = |w: &SimWorld, z: f32| under_ray(Known::to_all(w), None, ray(z)).map(|low| low.id);
    assert_eq!(pick(&w, -60.0), None, "through its walls");
    assert_eq!(pick(&w, -12.0), Some(bunker), "over its roof");
    assert_eq!(pick(&w, 40.0), Some(bunker), "from its own side");
    w.world_buildings[0].destroyed = true;
    assert_eq!(pick(&w, -60.0), Some(bunker), "over the rubble");
}

/// With the retail models: every army's bunkers and gun positions, clicked on every part of the
/// mesh, from all round and at two heights of the camera.
#[test]
fn every_retail_bunker_is_picked_all_over_its_model() {
    let Some(vfs) = crate::garrison_render_tests::live_vfs() else { return };
    let mut bases: Vec<UnitArtKind> = Vec::new();
    for army in ARMIES {
        let guns = GUNS.map(|kind| (kind, army));
        bases.extend(guns.map(|(kind, army)| crate::defense_art_kind(kind, army, &everything())));
        bases.extend([crate::UnitArtKind::for_faction_building(army.code(), BuildingKind::BaseBunker)]);
        bases.push(crate::base_defense_art(poz2_sim::BaseDefenseKind::for_faction(army), army));
    }
    bases.extend(GUNS.into_iter().filter_map(crate::units::emplacement_pit_art));
    let mut targets = PreloadedUnitArt::retail_targets();
    targets.retain(|(kind, _)| bases.contains(kind));
    targets.sort_by_key(|(kind, _)| format!("{kind:?}"));
    targets.dedup_by_key(|(kind, _)| *kind);
    let mut art = PreloadedUnitArt::load_targets(&vfs, targets);
    let models: std::collections::HashMap<UnitArtKind, Vec<Vec3>> = art
        .models
        .iter()
        .map(|(kind, m)| {
            let used = m.submeshes.iter().flat_map(|s| s.indices.iter().map(|i| Vec3::from_array(s.positions[*i as usize])));
            (*kind, used.step_by(97).collect())
        })
        .collect();
    let (mut meshes, mut materials) = (Assets::<Mesh>::default(), Assets::<StandardMaterial>::default());
    let (mut images, mut ibp) = (Assets::<Image>::default(), Assets::default());
    let lib = UnitRenderLibrary::upload(&mut art, &mut meshes, &mut materials, &mut images, &mut ibp);
    let (mut clicks, mut lost_before) = (0, 0);
    for army in ARMIES {
        let mut w = field(army);
        let mut stand: Vec<StructureId> = GUNS.map(|kind| defense(&mut w, 0, kind, (0.0, 0.0), 0.6)).to_vec();
        stand.push(base_bunker(&mut w, 0, (0.0, 0.0), 0.6));
        for id in stand {
            let mut w = w.clone();
            w.field_defenses.retain(|d| StructureId::Defense(d.id) == id);
            w.buildings.retain(|b| b.kind == BuildingKind::Hq || StructureId::Building(b.id) == id);
            let known = Known::to_all(&w);
            let (art, hull) = match id {
                StructureId::Defense(_) => {
                    let d = &w.field_defenses[0];
                    (crate::field_defense_art(d, known, &lib), defense_hull(known, Some(&lib), d))
                }
                _ => {
                    let b = w.buildings.last().unwrap();
                    (crate::building_art_kind(b, army, &lib), bunker_hull(&w, Some(&lib), b))
                }
            };
            let size = hull.hi - hull.lo;
            eprintln!("{army:?} {id:?} {art:?}: {:.1} x {:.1} m, {:.1} high, {}", size.x, size.z, size.y, hull.lo);
            assert!(size.x.max(size.z) < 24.0 && size.y < 9.0, "{art:?}: a hull of {size} takes its neighbours' clicks");
            let Some(points) = models.get(&art) else {
                panic!("{army:?} {id:?}: no model of {art:?}");
            };
            for turn in 0..8 {
                let a = turn as f32 * std::f32::consts::TAU / 8.0;
                for up in [18.0, 40.0] {
                    let from = Vec3::new(a.sin() * 32.0, up, a.cos() * 32.0);
                    for p in points.iter().map(|p| hull.seat.transform_point(*p)).filter(|p| p.y > 0.2) {
                        let ray = (from, p - from);
                        clicks += 1;
                        assert_eq!(
                            under_ray(known, Some(&lib), ray).map(|low| low.id),
                            Some(id),
                            "{army:?} {art:?} at {p} from {from}"
                        );
                        // What the ground behind it used to give.
                        let on = from + ray.1 * (from.y / -ray.1.y);
                        let before = match id {
                            StructureId::Defense(_) => input::own_defense_at(&w, 0, on.x, on.z).is_some(),
                            // The part of a base bunker that no building beside it could take.
                            _ => input::building_body_t(&w, w.buildings.last().unwrap(), from, ray.1).is_some(),
                        };
                        lost_before += usize::from(!before);
                    }
                }
            }
        }
    }
    eprintln!("{clicks} clicks, {lost_before} of them missed by their ground");
}

/// A library that says it has every model, for the kinds an army would use with an install.
fn everything() -> UnitRenderLibrary {
    let mut lib = UnitRenderLibrary::default();
    for (kind, _) in PreloadedUnitArt::retail_targets() {
        lib.parts.insert(kind, Vec::new());
    }
    lib
}
