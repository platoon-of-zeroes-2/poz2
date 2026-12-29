//! The planes of a call, run as the client runs them: they fly in, attack and leave
//! without a jolt, a patrol's rounds leave its planes, and a reconnaissance call puts one in
//! the sky.

use super::*;
use crate::m20_replay_tests::flat_world;
use crate::m21_render_clarity_tests::sim_with;
use bevy::gizmos::config::{DefaultGizmoConfigGroup, GizmoConfig, GizmoConfigStore};
use bevy::gizmos::gizmos::GizmoStorage;

pub(crate) fn client(w: SimWorld) -> World {
    let mut world = World::new();
    world.insert_resource(sim_with(w, FogPov::ObserverAll));
    world.insert_resource(SharedAssets::default());
    world.insert_resource(CombatVfxState::default());
    world.insert_resource(Time::<()>::default());
    world.insert_resource(Assets::<Mesh>::default());
    world.insert_resource(Assets::<StandardMaterial>::default());
    world.insert_resource(UnitRenderLibrary::default());
    world.insert_resource(SimPoseInterpolation::default());
    world.insert_resource(reticle::ReticleCanvas::default());
    let mut store = GizmoConfigStore::default();
    store.insert(GizmoConfig::default(), DefaultGizmoConfigGroup);
    world.insert_resource(store);
    world.insert_resource(GizmoStorage::<DefaultGizmoConfigGroup, ()>::default());
    world
}

pub(crate) fn card(key: &str) -> &'static poz2_sim::DoctrineAbility {
    let end = format!("/{key}.rgd");
    poz2_sim::RETAIL_DOCTRINE_ABILITIES.iter().find(|r| r.rgd_path.ends_with(&end)).unwrap_or_else(|| panic!("{key}"))
}

/// Three enemy squads in the middle of the flat map, for a patrol to find.
pub(crate) fn with_targets() -> SimWorld {
    let mut w = flat_world(85);
    for (k, role) in [SquadRole::LineInfantry, SquadRole::LightTank, SquadRole::LineInfantry].into_iter().enumerate() {
        let id = w.spawn_squad(1, role).unwrap();
        let sq = w.squads.get_mut(&id).unwrap();
        (sq.x, sq.z) = (6.0 * k as f32 - 6.0, 4.0);
    }
    w
}

/// The guns, rockets and bombs of the retail air plans fell as shells from off the map.
#[test]
fn m85_a_patrols_rounds_leave_its_planes() {
    for (key, bombers) in [
        ("straffing_run", false),
        ("il-2_sturmovik_attack", false),
        ("stuka_close_air_support", false),
        ("stuka_strafe", false),
        ("strategic_bombing", true),
    ] {
        let mut w = with_targets();
        w.execute_doctrine(0, card(key), 0.0, 0.0);
        let mut world = client(w);
        let mut each = Schedule::default();
        each.add_systems((sync_fire_grenades_and_drops, sync_shell_trails, battle_fx::sync_loiter_strikes).chain());
        let (mut laid, mut released) = (HashSet::new(), HashSet::new());
        let mut wingless = 0;
        for _ in 0..(SIM_TICK_HZ * 24) {
            world.resource_mut::<SimResource>().world.step();
            each.run(&mut world);
            let sim = &world.resource::<SimResource>().world;
            laid.extend(sim.grenades.iter().filter(|g| battle_fx::is_air_strike_round(sim, g)).map(|g| g.id));
            let shells: Vec<u32> = world
                .query::<(&GrenadeVisual, &Visibility)>()
                .iter(&world)
                .filter(|(_, v)| **v != Visibility::Hidden)
                .map(|(g, _)| g.grenade_id)
                .collect();
            assert!(shells.iter().all(|id| !laid.contains(id)), "{key}: a plane's round falls as a shell");
            let trails = world.query::<&rounds_in_flight::ShellTrailVisual>().iter(&world).filter(|t| laid.contains(&t.grenade_id)).count();
            assert_eq!(trails, 0, "{key}: a plane's round trails a shell's smoke");
            let planes: Vec<Vec3> =
                world.query::<(&battle_fx::LoiterPlaneVisual, &Transform)>().iter(&world).map(|(_, t)| t.translation).collect();
            for (ent, flight) in world.query::<(Entity, &battle_fx::StrikeOrdnanceFlight)>().iter(&world) {
                if released.insert(ent) && !planes.iter().any(|p| p.distance(flight.from) < 14.0) {
                    wingless += 1;
                }
            }
        }
        assert!(!laid.is_empty(), "{key}: the planes fired nothing");
        if key == "straffing_run" {
            assert!(!released.is_empty(), "{key}: no rocket left the Typhoon");
        }
        if bombers {
            // Bombs come down from a formation flying out of sight overhead.
            assert!(!released.is_empty(), "{key}: no bomb fell");
        } else {
            assert_eq!(wingless, 0, "{key}: {wingless} rockets started in the empty air");
        }
    }
}

/// One frame of the sky: every plane in it, its place and turn, and what it is of.
type Sky = HashMap<Entity, (Vec3, Quat)>;

const FPS: u32 = 64;

/// Every plane system of the client, over `secs` seconds of a match at [`FPS`] frames a second.
/// `each_tick` looks after the match.
fn film(w: SimWorld, secs: f32, mut each_tick: impl FnMut(&mut SimWorld)) -> (Vec<Sky>, World) {
    let mut world = client(w);
    world.resource_mut::<SimResource>().paused = false;
    let mut each = Schedule::default();
    each.add_systems(
        (
            battle_fx::sync_directional_strikes,
            battle_fx::sync_loiter_strikes,
            recon_planes::sync_recon_calls,
            sync_active_aircraft,
        )
            .chain(),
    );
    type Plane = Or<(
        With<battle_fx::StrikeAircraftVisual>,
        With<battle_fx::LoiterPlaneVisual>,
        With<recon_planes::ReconPlaneVisual>,
        With<AircraftVisual>,
    )>;
    let mut frames: Vec<Sky> = Vec::new();
    for frame in 1..=(secs * FPS as f32) as u32 {
        let into = frame % (FPS / SIM_TICK_HZ);
        if into == 0 {
            let w = &mut world.resource_mut::<SimResource>().world;
            w.step();
            each_tick(w);
        }
        let since = into as f32 / FPS as f32;
        world.resource_mut::<SimPoseInterpolation>().ordnance_lead = ordnance_models::ordnance_lead_secs(since);
        world.resource_mut::<Time>().advance_by(std::time::Duration::from_secs_f32(1.0 / FPS as f32));
        each.run(&mut world);
        let mut planes = world.query_filtered::<(Entity, &Transform), Plane>();
        frames.push(planes.iter(&world).map(|(e, t)| (e, (t.translation, t.rotation))).collect());
    }
    (frames, world)
}

/// How the planes of a film fly.
#[derive(Debug, Default)]
struct Flying {
    planes: usize,
    /// Frames with a plane, its speed (m/s) and the hardest change of it from frame to frame.
    frames: usize,
    slowest: f32,
    fastest: f32,
    hardest: f32,
    /// When (s) that was.
    hardest_at: f32,
    /// Hardest turn (rad/s) and how far (cosine) a nose points off the way it flies.
    spin: f32,
    slip: f32,
    /// Lowest and highest over the ground (m).
    low: f32,
    high: f32,
    /// How far (m) from `at` a plane comes into the sky, and leaves it, at the nearest.
    comes: f32,
    leaves: f32,
}

fn flying(frames: &[Sky], at: Vec2, ground: f32) -> Flying {
    let far = |p: Vec3| Vec2::new(p.x, p.z).distance(at);
    let mut f = Flying { slowest: f32::MAX, low: f32::MAX, slip: 1.0, comes: f32::MAX, leaves: f32::MAX, ..default() };
    let mut seen: HashSet<Entity> = HashSet::new();
    for (i, [a, b, c]) in frames.array_windows().enumerate() {
        for (plane, (now, rot)) in c {
            seen.insert(*plane);
            f.low = f.low.min(now.y - ground);
            f.high = f.high.max(now.y - ground);
            let Some((was, last)) = b.get(plane) else {
                f.comes = f.comes.min(far(*now));
                continue;
            };
            f.spin = f.spin.max(rot.angle_between(*last) * FPS as f32);
            let Some((before, _)) = a.get(plane) else { continue };
            let (v1, v0) = ((*now - *was) * FPS as f32, (*was - *before) * FPS as f32);
            f.slowest = f.slowest.min(v1.length());
            f.fastest = f.fastest.max(v1.length());
            if (v1 - v0).length() > f.hardest {
                (f.hardest, f.hardest_at) = ((v1 - v0).length(), (i + 3) as f32 / FPS as f32);
            }
            f.slip = f.slip.min((*rot * Vec3::Z).dot(v1.normalize_or_zero()));
            f.frames += 1;
        }
        for (plane, (was, _)) in b {
            if !c.contains_key(plane) {
                f.leaves = f.leaves.min(far(*was));
            }
        }
    }
    f.planes = seen.len();
    f
}

/// The planes of every kind of call fly on between the ticks of the match. Online they used to
/// hop eight times a second, a smoke plane six metres at a time.
#[test]
fn m85_planes_fly_evenly_between_the_ticks() {
    let strike = &poz2_sim::commanders::directional_air_strikes::DIRECTIONAL_AIR_STRIKES[0];
    type Call = Box<dyn Fn(&mut SimWorld)>;
    let mark = |w: &mut SimWorld| {
        let tank = w.squads.values().find(|s| s.role == SquadRole::LightTank).unwrap().id;
        w.m72.spotter_planes.insert(tank, 12.0);
    };
    let calls: [(&str, usize, Call); 5] = [
        ("a strike", 1, Box::new(move |w| {
            w.launch_directional_strike(0, strike, strike.ability, (0.0, 0.0), 0.6);
        })),
        ("a patrol", 2, Box::new(|w| w.execute_doctrine(0, card("straffing_run"), 0.0, 0.0))),
        // What the smoke plane sees on its way sent up ten reconnaissance planes.
        ("a smoke run", 1, Box::new(|w| {
            w.launch_smoke_run(0, (0.0, 0.0), (60.0, 20.0), "Stuka Smoke Run".into());
        })),
        ("reconnaissance", 1, Box::new(|w| w.execute_doctrine(0, card("aerial_superiority_recon_plane"), 20.0, 10.0))),
        ("a spotter", 1, Box::new(mark)),
    ];
    for (what, planes, call) in calls {
        let mut w = with_targets();
        call(&mut w);
        let ground = w.height_at(0.0, 0.0);
        let (frames, _) = film(w, 24.0, |_| {});
        let f = flying(&frames, Vec2::ZERO, ground);
        println!("{what}: {f:.2?}");
        assert_eq!(f.planes, planes, "{what}");
        assert!(f.frames > 300 && f.slowest > 28.0 && f.fastest < 80.0, "{what}: {f:?}");
        assert!(f.hardest < 0.06 * f.fastest, "{what}: {:.1} m/s from one frame to the next", f.hardest);
        assert!(f.slip > 0.995 && f.spin < 3.0, "{what}: {f:?}");
        assert!(f.low > 7.9 && f.high < 80.0, "{what}: {f:?}");
        // It is out of sight when it comes and when it goes. (A smoke plane is only there from
        // fifteen metres before its line.)
        assert!(f.leaves > 200.0 && (f.comes > 200.0 || what == "a smoke run"), "{what}: {f:?}");
    }
}

/// Every directional strike: at retail's speed and height straight over its target, with the
/// last of its rounds, and in sight long enough to be seen.
#[test]
fn m85_strike_planes_come_over_with_their_rounds() {
    for spec in poz2_sim::commanders::directional_air_strikes::DIRECTIONAL_AIR_STRIKES {
        let mut w = with_targets();
        w.launch_directional_strike(0, spec, spec.ability, (0.0, 0.0), 0.6);
        let ground = w.height_at(0.0, 0.0);
        let s = battle_fx::StrikeSnapshot::of(&w.active_directional_strikes()[0]);
        let (frames, _) = film(w, s.last + 12.0, |_| {});
        let f = flying(&frames, Vec2::ZERO, ground);
        let secs = |frame: usize| (frame + 1) as f32 / FPS as f32;
        // The frame nearest to the target, and how long it is within a screen of it.
        let far = |sky: &Sky| sky.values().map(|(p, _)| Vec2::new(p.x, p.z).length()).fold(f32::MAX, f32::min);
        let (near, over) = frames.iter().enumerate().map(|(i, sky)| (far(sky), i)).min_by(|a, b| a.0.total_cmp(&b.0)).unwrap();
        let seen = frames.iter().filter(|sky| far(sky) < 60.0).count() as f32 / FPS as f32;
        let up = frames[over].values().next().unwrap().0.y - ground;
        println!(
            "{}: {:.0} m/s, over the target {:.1} s after its last round, {up:.0} m up; {seen:.1} s within 60 m",
            spec.ability,
            f.fastest,
            secs(over) - s.last,
        );
        assert!(near < 1.0, "{}: passes {near} m beside its target", spec.ability);
        assert!((secs(over) - s.over_target_secs()).abs() < 0.05, "{}", spec.ability);
        assert!((-3.5..2.5).contains(&(secs(over) - s.last)), "{}: {} s after its last round", spec.ability, secs(over) - s.last);
        assert!((up - s.flight.dive).abs() < 2.0, "{}: {up} m up, not {} m", spec.ability, s.flight.dive);
        assert!((28.0..78.0).contains(&f.fastest) && seen > 1.4, "{}: {} m/s, {seen} s", spec.ability, f.fastest);
        assert!(f.hardest < 0.06 * f.fastest && f.slip > 0.995, "{}: {f:?}", spec.ability);
        assert!(f.leaves > 200.0, "{}: {f:?}", spec.ability);
    }
}

/// Keeps something to shoot at under a patrol.
fn restock(w: &mut SimWorld) {
    for (k, role) in [SquadRole::LineInfantry, SquadRole::LightTank, SquadRole::LineInfantry].into_iter().enumerate() {
        let at = (6.0 * k as f32 - 6.0, 4.0);
        let there = |s: &poz2_sim::Squad| s.team == 1 && s.role == role && s.models > 0 && (s.x - at.0).hypot(s.z - at.1) < 3.0;
        if !w.squads.values().any(there) {
            let id = w.spawn_squad(1, role).unwrap();
            let sq = w.squads.get_mut(&id).unwrap();
            (sq.x, sq.z) = at;
        }
    }
}

/// The planes of every patrol, from the call until the last is out of sight: each is its own
/// sortie's, comes and goes far off, and never jolts, swaps its place with another or meets it.
#[test]
fn m85_patrols_fly_in_attack_and_leave() {
    let plans = poz2_sim::commanders::commander_cards::AIR_PLANS.iter().map(|p| p.key).chain(["p47_rocket_attack"]);
    let mut wrong = Vec::new();
    for key in plans {
        for fed in [true, false] {
            let mut w = if fed { with_targets() } else { flat_world(85) };
            w.m57.loiters.clear();
            let ground = w.height_at(0.0, 0.0);
            call_patrol(&mut w, key);
            let l = w.m57.loiters[0].clone();
            let drawn: Vec<usize> = (0..l.planes.len())
                .filter(|k| units::RetailAircraftArt::for_kind(battle_fx::patrol_aircraft(&l, *k)).visible)
                .collect();
            let last = l.planes.iter().map(|p| p.leave_secs).fold(0.0, f32::max);
            // The bombers' own scout, which uncovers the ground for them.
            let scouts = usize::from(
                !w.recon_reveals.is_empty()
                    || w.active_aircraft.iter().any(|a| w.recon_flight(a.id).is_some()),
            );
            let (frames, _) = film(w, last + 12.0, |w| {
                if fed {
                    restock(w);
                }
            });
            let f = flying(&frames, Vec2::ZERO, ground);
            // How near two of them come to each other, and when.
            let (nearest, when) = frames
                .iter()
                .enumerate()
                .flat_map(|(i, sky)| {
                    let at: Vec<Vec3> = sky.values().map(|p| p.0).collect();
                    let pairs: Vec<f32> = (0..at.len()).flat_map(|a| (0..a).map(move |b| (a, b))).map(|(a, b)| at[a].distance(at[b])).collect();
                    pairs.into_iter().map(move |m| (m, i as f32 / FPS as f32))
                })
                .fold((f32::MAX, 0.0), |a, b| if b.0 < a.0 { b } else { a });
            let what = format!("{key}, {}", if fed { "with targets" } else { "nothing to attack" });
            println!("{what}: {f:.2?}, two planes no nearer than {nearest:.1} m at {when:.1} s");
            let ok = f.planes == drawn.len() + scouts
                && frames.last().unwrap().is_empty()
                && (drawn.is_empty()
                    || f.slowest > 25.0
                        && f.fastest < 75.0
                        && f.hardest < 0.07 * f.fastest
                        && f.slip > 0.99
                        && f.spin < 3.5
                        && f.low > 12.0
                        && f.high < 81.0 + crate::aircraft_flight::CRUISE_LIFT_M
                        && f.comes > 200.0
                        && f.leaves > 200.0
                        && nearest > 6.0);
            if !ok {
                wrong.push(format!("{what}: {} planes wanted, {f:.2?}, nearest {nearest:.1} m at {when:.1} s", drawn.len() + scouts));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Call patrol `key` for player 0 over the middle of the map.
fn call_patrol(w: &mut SimWorld, key: &str) {
    if key.ends_with("typhoons") {
        // Hold the Line!'s come by themselves.
        let plan = poz2_sim::commanders::commander_cards::air_plan(key).unwrap();
        let planes = plan.sorties.iter().enumerate().map(|(i, s)| poz2_sim::commanders::loiter_strikes::LoiterPlane {
            arrive_secs: s.arrive,
            leave_secs: s.arrive + s.loiter.max(s.gun.run[0] + 1.0),
            attacks_left: s.attacks,
            next_attack_secs: s.arrive,
            orbit: i as f32 * std::f32::consts::TAU / plan.sorties.len() as f32,
        });
        w.m57.loiters.push(poz2_sim::commanders::loiter_strikes::LoiterStrike {
            id: 900,
            owner: 0,
            team: 0,
            ability: key.into(),
            name: "Hold the Line!".into(),
            x: 0.0,
            z: 0.0,
            elapsed_secs: 0.0,
            planes: planes.collect(),
        });
    } else {
        w.execute_doctrine(0, card(key), 0.0, 0.0);
    }
    assert_eq!(w.m57.loiters.len(), 1, "{key}");
}

/// BUG-140: a loiter P-47 with nothing to attack flies its orbit at altitude where the sim has
/// it, nose along the tangent and banked into the turn.
#[test]
fn bug140_loiter_planes_orbit_banked_at_altitude() {
    let mut w = flat_world(85);
    call_patrol(&mut w, "p47_rocket_attack");
    let ground = w.height_at(0.0, 0.0);
    let (_, mut world) = film(w, 21.0, |_| {});
    let sim = world.resource::<SimResource>().world.clone();
    let lead = world.resource::<SimPoseInterpolation>().ordnance_lead;
    let planes: Vec<(usize, bool, Transform)> = world
        .query::<(&battle_fx::LoiterPlaneVisual, &Transform)>()
        .iter(&world)
        .map(|(v, t)| (v.index, v.pilot.circles(), *t))
        .collect();
    assert_eq!(planes.len(), 2);
    let r = poz2_sim::commanders::loiter_strikes::P47_ROCKET_LOITER.radius_m * 0.8;
    for (k, circles, tf) in planes {
        assert!(circles, "plane {k} circles");
        let p = Vec2::new(tf.translation.x, tf.translation.z);
        assert!((p.length() - r).abs() < 0.5, "plane {k} is on the orbit: {} m", p.length());
        let l = &sim.m57.loiters[0];
        let there = aircraft_flight::station(l, k, -lead).unwrap();
        assert!(p.distance(there) < 1.5, "plane {k} is where the sim has it, not {} m off", p.distance(there));
        let up = tf.translation.y - ground;
        // The second, on the tail of the first, a little above it.
        assert!((21.0..=39.0).contains(&up), "plane {k} is {up} m up");
        let (nose, wing) = (tf.rotation * Vec3::Z, tf.rotation * Vec3::X);
        assert!((nose.x * p.x + nose.z * p.y).abs() / p.length() < 0.05, "plane {k}: nose along the tangent, {nose}");
        // The wing on the inside is down.
        let inside = if (wing.x * p.x + wing.z * p.y) < 0.0 { wing.y } else { -wing.y };
        assert!(inside < -0.2 && inside > -0.6, "plane {k} is banked: {inside}");
    }
}

/// Every reconnaissance card uncovered the map under an empty sky.
#[test]
fn m85_a_recon_call_puts_a_plane_in_the_sky() {
    for (key, flies) in [("recon_loiter", true), ("il-2_recon", true), ("aerial_superiority_recon_plane", true), ("early_warning", false)] {
        let mut w = flat_world(85);
        w.execute_doctrine(0, card(key), 20.0, 10.0);
        if flies {
            assert_eq!(
                w.active_aircraft.iter().filter(|a| w.recon_flight(a.id).is_some()).count(),
                1,
                "{key}: recon flight launched"
            );
        } else {
            assert_eq!(w.recon_reveals.len(), 1, "{key}");
        }
        let mut world = client(w);
        let mut each = Schedule::default();
        each.add_systems((recon_planes::sync_recon_calls, sync_active_aircraft));
        each.run(&mut world);
        type ReconDrawn = Or<(With<recon_planes::ReconPlaneVisual>, With<AircraftVisual>)>;
        let drawn = |world: &mut World| {
            world
                .query_filtered::<&Transform, ReconDrawn>()
                .iter(world)
                .map(|t| t.translation)
                .collect::<Vec<_>>()
        };
        let planes = drawn(&mut world);
        assert_eq!(planes.len(), usize::from(flies), "{key}: {planes:?}");
        let flares = world.query::<&crate::parachute_flare::ParachuteFlare>().iter(&world).count();
        assert_eq!(flares, usize::from(!flies), "{key}: parachute flares");
        // It moves with the sim's clock, uncovers the ground under it, and never comes twice.
        let mut nearest = f32::MAX;
        let mut lit = false;
        for _ in 0..(SIM_TICK_HZ * 9) {
            {
                let sim = &mut world.resource_mut::<SimResource>().world;
                sim.step();
                if !sim.recon_reveals.is_empty() {
                    lit = true;
                }
            }
            each.run(&mut world);
            let now = drawn(&mut world);
            assert!(now.len() <= 1, "{key}: {} planes", now.len());
            for p in now {
                nearest = nearest.min((p.x - 20.0).hypot(p.z - 10.0));
            }
        }
        assert!(lit, "{key}: never lifted fog");
        assert!(!flies || nearest < 75.0, "{key}: never nearer than {nearest} m");
    }
}

/// The retail patrols of a card, and what each gun of its plan fires, are known by name: no
/// round of a plane falls back on a guess.
#[test]
fn m85_every_gun_of_an_air_plan_is_known() {
    use munitions::Munition as M;
    for plan in poz2_sim::commanders::commander_cards::AIR_PLANS {
        for s in plan.sorties {
            let m = munitions::munition_of_strike(s.gun.weapon);
            let want = match s.gun.weapon {
                g if g.contains("mg_17") => M::StrafeGun,
                g if g.contains("rocket") => M::AircraftRocket,
                g if g.contains("bomb") => {
                    if g.contains("strategic_bombing") { M::StrafeCannon } else { M::Bomb }
                }
                _ => M::StrafeCannon,
            };
            assert_eq!(m, want, "{}: {}", plan.key, s.gun.weapon);
        }
    }
}

fn transport(w: &SimWorld, id: u32, owner: poz2_sim::PlayerId, (x, z): (f32, f32)) -> poz2_sim::commanders::aircraft_in_flight::TroopPlane {
    let team = w.players[usize::from(owner)].team;
    poz2_sim::commanders::aircraft_in_flight::TroopPlane { id, owner, team, x, z, yaw: 0.7, plane_progress: 0.0, aboard: None, popcap: 0 }
}

/// Issue #34: paratroopers jumped out of an empty sky. Their transport flies over the drop point
/// without a jolt, in the airframe of its army, and is gone when it is away or shot down.
#[test]
fn a_transport_brings_the_paratroopers() {
    assert_eq!(transport_art(Faction::UsForces), UnitArtKind::UsfC47Plane);
    assert_eq!(transport_art(Faction::Okw), UnitArtKind::GermanJu52Plane);
    let mut w = flat_world(85);
    let mut plane = transport(&w, 900, 0, (30.0, -20.0));
    plane.owner = 1;
    plane.team = 1;
    w.m57.troop_planes = vec![plane, transport(&w, 901, 0, (-60.0, 0.0))];
    let mut world = client(w);
    world.insert_resource(RetailSetPieceAssets::default());
    world.resource_mut::<SimResource>().paused = false;
    let mut each = Schedule::default();
    each.add_systems(sync_paradrop_weapons);
    let mut last: Option<Vec3> = None;
    let mut nearest = f32::MAX;
    let mut frames = 0;
    let secs = poz2_sim::PARADROP_PLANE_SECS + 1.0;
    for frame in 1..=(secs * FPS as f32) as u32 {
        let into = frame % (FPS / SIM_TICK_HZ);
        if into == 0 {
            let w = &mut world.resource_mut::<SimResource>().world;
            w.step();
            // The guns got the other one.
            if w.tick == 16 {
                w.m57.troop_planes.retain(|t| t.id != 901);
            }
        }
        world.resource_mut::<SimPoseInterpolation>().ordnance_lead = into as f32 / FPS as f32;
        each.run(&mut world);
        let tick = world.resource::<SimResource>().world.tick;
        let drawn: HashMap<u32, (Vec3, u8)> = world
            .query::<(&ParadropPlaneVisual, &Transform, &minimap::PlaneOnMap)>()
            .iter(&world)
            .map(|(v, t, on)| (v.drop_id, (t.translation, on.team)))
            .collect();
        assert_eq!(drawn.contains_key(&901), tick < 16, "tick {tick}");
        let flies = world.resource::<SimResource>().world.troop_planes().iter().any(|t| t.id == 900);
        assert_eq!(drawn.contains_key(&900), flies, "tick {tick}");
        let Some((at, team)) = drawn.get(&900).copied() else { continue };
        assert_eq!(team, 1, "on the maps as its owner's");
        if let Some(last) = last {
            let speed = at.distance(last) * FPS as f32;
            assert!((speed - 40.0).abs() < 1.0, "{speed} m/s in frame {frame}");
        }
        last = Some(at);
        frames += 1;
        nearest = nearest.min((at.x - 30.0).hypot(at.z + 20.0));
    }
    assert!(frames > 7 * FPS && nearest < 1.0, "{frames} frames, {nearest} m from the drop point");
}

/// The guns of a structure look for planes among those on the maps: every plane the simulation
/// has in the air is there, for its own side, about where the simulation has it.
#[test]
fn every_plane_in_the_air_is_drawn_for_the_guns() {
    use poz2_sim::commanders::aircraft_in_flight::FlightMission as M;
    let strike = &poz2_sim::commanders::directional_air_strikes::DIRECTIONAL_AIR_STRIKES[0];
    let mut w = with_targets();
    w.launch_directional_strike(0, strike, strike.ability, (0.0, 0.0), 0.6);
    w.execute_doctrine(0, card("straffing_run"), 0.0, 0.0);
    w.launch_smoke_run(1, (0.0, 0.0), (60.0, 20.0), "Stuka Smoke Run".into());
    w.launch_recon_flight(0, (20.0, 10.0), 75.0, 60.0, "Recon".into());
    w.m57.troop_planes.push(transport(&w, 900, 1, (30.0, -20.0)));
    let mut world = client(w);
    world.insert_resource(RetailSetPieceAssets::default());
    world.resource_mut::<SimResource>().paused = false;
    let mut each = Schedule::default();
    each.add_systems(
        (
            battle_fx::sync_directional_strikes,
            battle_fx::sync_loiter_strikes,
            recon_planes::sync_recon_calls,
            sync_active_aircraft,
            sync_paradrop_weapons,
        )
            .chain(),
    );
    let mut met: HashSet<String> = HashSet::new();
    for _ in 0..(SIM_TICK_HZ * 12) {
        world.resource_mut::<SimResource>().world.step();
        world.resource_mut::<Time>().advance_by(std::time::Duration::from_secs_f32(SIM_DT));
        each.run(&mut world);
        let drawn: Vec<(u8, Vec2)> = world
            .query::<(&minimap::PlaneOnMap, &Transform)>()
            .iter(&world)
            .map(|(on, t)| (on.team, t.translation.xz()))
            .collect();
        for a in world.resource::<SimResource>().world.aircraft_in_flight() {
            let at = Vec2::new(a.x, a.z);
            // A strike is listed from the call on, long before anybody can see it.
            if at.length() > 150.0 {
                continue;
            }
            let off = drawn.iter().filter(|d| d.0 == a.team).map(|d| d.1.distance(at)).fold(f32::MAX, f32::min);
            // The picture times a strike by its rounds, up to a second from the simulation's own
            // spot, and gives a loitering plane a pilot who flies wide for his next pass.
            let near = if a.mission == M::Loiter { 200.0 } else { 40.0 };
            assert!(off < near, "{:?} {} is {off} m from any plane drawn", a.mission, a.name);
            met.insert(format!("{:?}", a.mission));
        }
    }
    for m in [M::ReconOrSmoke, M::Loiter, M::Strike, M::TroopDrop] {
        assert!(met.contains(&format!("{m:?}")), "no {m:?} in {met:?}");
    }
}
