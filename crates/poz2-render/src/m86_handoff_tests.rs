//! Milestone 86: what the simulation of M85 left for the renderer to show: delayed fuses, the
//! creeping barrages' own boxes, and sites that a wall, a fence or a tree closes.
use super::*;
use crate::m21_render_clarity_tests::sim_with;
use crate::m69_integration_tests::split_world_with;
use bevy::ecs::system::RunSystemOnce;
use poz2_sim::{ArmyStatsDb, BuildingKind, MatchSetup, SimCommand, SquadRole};

fn match_on(map: poz2_map::ScenarioMap, us: Faction, them: Faction) -> SimWorld {
    let setup = MatchSetup { seed: 86, players: vec![(0, us), (1, them)] };
    let mut w = SimWorld::from_map_with_setup(map, ArmyStatsDb::defaults(), &setup);
    for p in &mut w.players {
        p.resources.manpower = 5000.0;
        p.resources.munitions = 2000.0;
        p.resources.fuel = 2000.0;
        p.popcap_max = 500;
    }
    w
}

/// A squad of player 0 in the retail kit `sbps`, a veteran standing at `(x, z)`.
fn veteran(w: &mut SimWorld, role: SquadRole, sbps: &str, x: f32, z: f32) -> SquadId {
    let id = w.spawn_squad(0, role).expect("spawned");
    let sq = w.squads.get_mut(&id).unwrap();
    sq.retail_squad = sbps.to_string();
    sq.vet_level = 3;
    (sq.x, sq.z) = (x, z);
    sq.waypoints.clear();
    sq.target_pos = None;
    id
}

// ---- delayed fuses ----------------------------------------------------------------------

/// The HM-38's delayed-fuse bombs lie on the ground for the three seconds their weapon has them
/// lie there, in sight and nose down, without the glow and streak of their flight. They used to
/// be drawn in the air for two of the three, and then to vanish.
#[test]
fn m86_a_delayed_fuse_round_lies_in_sight_until_it_bursts() {
    let mut w = match_on(crate::fog::tests::flat_map(), Faction::Soviet, Faction::Wehrmacht);
    w.squads.clear();
    let id = veteran(&mut w, SquadRole::Mortar, "hm-120_38_mortar_squad_mp", -40.0, 0.0);
    w.apply_commands(
        0,
        &[SimCommand::ActivateSquadAbility {
            squad_id: id,
            ability_stem: "mortar_delayed_barrage_120mm_vet_mp".into(),
            target_x: 20.0,
            target_z: 0.0,
            target_squad: None,
            end_x: None,
            end_z: None,
        }],
    );
    let mut world = World::new();
    world.insert_resource(sim_with(w, FogPov::ObserverAll));
    world.insert_resource(SharedAssets::default());
    world.insert_resource(Time::<()>::default());
    let mut round = None;
    let (mut flew, mut lay) = (0u32, 0u32);
    for _ in 0..40 * poz2_sim::SIM_TICK_HZ {
        world.resource_mut::<SimResource>().world.step();
        world.resource_mut::<Time>().advance_by(std::time::Duration::from_secs_f32(SIM_DT));
        let sim = world.resource::<SimResource>();
        let g = match round {
            None => sim.world.grenades.first().cloned(),
            Some(id) => sim.world.grenades.iter().find(|g| g.id == id).cloned(),
        };
        let Some(g) = g else {
            if round.is_some() {
                break;
            }
            continue;
        };
        round = Some(g.id);
        let rest = sim.world.shell_ground_secs(g.id);
        assert_eq!(rest, 3.0, "{:?}", sim.world.shell_weapon(g.id));
        let ground = sim.world.height_at(g.target_x, g.target_z);
        let cue = crate::audio::m85::incoming_cue(sim, &g).expect("it is heard coming down");
        assert!((cue.lands - (g.fuse_total - rest)).abs() < 1.0e-4, "heard to land when it lands: {cue:?}");
        world.run_system_once(sync_shell_trails).unwrap();
        // Again, as it is built in one frame and flown from the next on.
        world.run_system_once(sync_shell_trails).unwrap();
        let (at, seen, parts) = world
            .query::<(&m85_rounds::ShellTrailVisual, &Transform, &Visibility, &Children)>()
            .iter(&world)
            .find(|(v, ..)| v.grenade_id == g.id)
            .map(|(_, t, v, c)| (*t, *v, c.len()))
            .expect("drawn");
        assert_eq!(seen, Visibility::Inherited, "{} s to go", g.fuse_remaining);
        if g.fuse_remaining > rest + 0.05 {
            flew += 1;
            assert!(at.translation.y > ground + 0.3, "in the air: {at:?}");
            assert!(parts > 1, "with its glow");
        } else if g.fuse_remaining < rest - 0.05 {
            lay += 1;
            let to = Vec3::new(g.target_x, ground, g.target_z);
            assert!(at.translation.distance(to) < 0.02, "where it fell: {at:?}, {to}");
            let nose = at.rotation * Vec3::NEG_Z;
            assert!(nose.y < -0.4 && nose.x > 0.1, "on the heading it came down on: {nose}");
            assert_eq!(parts, 1, "the steel alone");
        }
    }
    assert!(flew > 8, "{flew} ticks in the air");
    assert!((22..=24).contains(&lay), "three seconds on the ground: {lay} ticks");
}

// ---- creeping barrages ------------------------------------------------------------------

/// The lane drawn for a creeping barrage is the box the simulation walks it along, for the
/// launcher button and the kit's own aim alike: 30 by 8 m for the Katyusha, 40 by 8 m for the
/// Walking Stuka. Every launcher's was drawn 28 m long.
#[test]
fn m86_the_creeping_preview_is_the_box_of_the_barrage() {
    for (us, them, sbps, stem, (length, width)) in [
        (Faction::Soviet, Faction::Wehrmacht, "katyusha_bm-13n_squad_mp", "katushya_creeping_barrage_mp", (30.0, 8.0)),
        (
            Faction::Okw,
            Faction::Soviet,
            "sdkfz_251_wurfrahmen_40_halftrack_squad_mp",
            "walking_stuka_rocket_barrage_creeping_mp",
            (40.0, 8.0),
        ),
    ] {
        let mut w = match_on(crate::fog::tests::flat_map(), us, them);
        w.squads.clear();
        let id = veteran(&mut w, SquadRole::RocketArtillery, sbps, -60.0, 0.0);
        let sq = &w.squads[&id];
        assert_eq!(w.creep_box(sq, stem), Some((length, width)), "{sbps}");
        assert_eq!(input::creeping_barrage_box(&w, sq), (length, width), "{sbps}");

        // The preview and the order end on the same spot ...
        let (from, drag) = ((10.0, 0.0), (10.0, 6.0));
        let (sx, sz, ex, ez) =
            input::creeping_barrage_endpoints(sq.x, sq.z, sq.facing_yaw, from.0, from.1, Some(drag), length);
        assert_eq!((sx, sz), from);
        assert!((ex - 10.0).abs() < 1.0e-4 && (ez - length).abs() < 1.0e-4, "{sbps}: {ex}, {ez}");
        // ... and so does the aim of the kit's button, however short or long the drag.
        for reach in [6.0, 90.0] {
            let mut ctrl = PlayerControlState::default();
            ctrl.selected.insert(id);
            let mode = poz2_sim::AbilityTargetMode::DirectionalLine;
            input::arm_kit_ability(&mut ctrl, id, stem.into(), mode, 200.0, 6.0);
            ctrl.kit_drag_start = Some(from);
            ctrl.kit_drag_end = Some((from.0, reach));
            match kit_aim_preview(&w, 0, &ctrl, Some((from.0, reach))).expect("armed").shape {
                KitAimShape::Line { start, end, half_width, .. } => {
                    assert_eq!(start, from);
                    assert!((end.0 - ex).abs() < 1.0e-3 && (end.1 - ez).abs() < 1.0e-3, "{sbps}: {end:?}");
                    assert_eq!(half_width, width * 0.5);
                }
                other => panic!("{other:?}"),
            }
        }

        // The barrage itself, once ordered, walks to that very spot.
        let cmd = input::creeping_barrage_command(id, sq.x, sq.z, sq.facing_yaw, from.0, from.1, Some(drag), length);
        w.apply_commands(0, &[cmd]);
        let end = (0..20 * poz2_sim::SIM_TICK_HZ)
            .find_map(|_| {
                w.step();
                w.squads[&id].active_barrage.and_then(|b| b.creep_end)
            })
            .unwrap_or_else(|| panic!("{sbps} never began its barrage"));
        assert!((end.0 - ex).hypot(end.1 - ez) < 0.01, "{sbps}: the sim ends at {end:?}, the preview at ({ex}, {ez})");
    }
}

// ---- building sites ---------------------------------------------------------------------

/// BUG-549: the ghost of a base building is red over a wall, a fence or a grove, where the
/// simulation founds nothing, and green again beside it.
#[test]
fn m86_bug549_the_building_ghost_is_red_on_walls_fences_and_trees() {
    let kind = BuildingKind::Barracks;
    let open = split_world_with(Faction::Soviet, Vec::new());
    let site = (0..40)
        .map(|i| (open.players[0].hq_x - 20.0, -78.0 + i as f32 * 4.0))
        .find(|&(x, z)| open.base_building_placement_ok(0, kind, x, z))
        .expect("a clear base site");
    let (ok, bad) = (Handle::weak_from_u128(0x86_01), Handle::weak_from_u128(0x86_02));
    // What the ghost at `site` looks like in `w`, drawn from the frame before on.
    let look = |w: SimWorld, before: SimWorld| {
        let mut world = World::new();
        world.insert_resource(sim_with(before, FogPov::Team0Blue));
        let mut shared = SharedAssets::default();
        (shared.mat_placement_ok, shared.mat_placement_bad) = (ok.clone(), bad.clone());
        world.insert_resource(shared);
        world.insert_resource(UnitRenderLibrary::default());
        world.insert_resource(Assets::<Mesh>::default());
        world.insert_resource(ReticleCanvas::default());
        world.insert_resource(PlayerControlState {
            mode: PlacementMode::Build(kind),
            hover_world: Some(Vec3::new(site.0, 0.0, site.1)),
            ..Default::default()
        });
        world.run_system_once(sync_placement_ghost).unwrap();
        world.resource_mut::<SimResource>().world = w;
        world.run_system_once(sync_placement_ghost).unwrap();
        let mats: Vec<Handle<StandardMaterial>> = world
            .query_filtered::<&MeshMaterial3d<StandardMaterial>, With<PlacementGhostPart>>()
            .iter(&world)
            .map(|m| m.0.clone())
            .collect();
        assert!(!mats.is_empty(), "a ghost is drawn");
        let red = mats[0] == bad;
        assert!(mats.iter().all(|m| *m == if red { bad.clone() } else { ok.clone() }));
        red
    };
    assert!(!look(open.clone(), open.clone()), "green on open ground");
    // Player 0 orders the building there, engineers at hand: is it founded?
    let founded = |mut w: SimWorld| {
        let engineers = w.squads.values().find(|s| s.owner == 0 && s.role == SquadRole::Pioneer).expect("engineers").id;
        let sq = w.squads.get_mut(&engineers).unwrap();
        (sq.x, sq.z) = (site.0, site.1 + 8.0);
        let had = w.buildings.len();
        w.apply_commands(0, &[SimCommand::BuildStructure { kind, x: site.0, z: site.1 }]);
        w.buildings.len() > had
    };
    assert!(founded(open.clone()));
    for ebp in [
        "environment/art_ambient/objects/walls/wood/wooden_log_trench_wall_01",
        "environment/art_ambient/objects/walls/wood/fence_long_01",
        "environment/art_ambient/vegetation/trees/grove_l_01",
    ] {
        let with_it = |dx: f32| {
            let prop = poz2_map::PlacedEntity {
                id: 8600,
                ebp_name: ebp.into(),
                basis_x: [1.0, 0.0, 0.0],
                basis_y: [0.0, 1.0, 0.0],
                basis_z: [0.0, 0.0, 1.0],
                pos: [site.0 + dx, 0.0, site.1],
            };
            let w = split_world_with(Faction::Soviet, vec![prop]);
            assert!(!w.nav_grid().foot_walls().is_empty(), "{ebp} stands");
            w
        };
        let shut = with_it(0.0);
        assert!(shut.build_site_obstructed(site.0, site.1, kind), "{ebp}");
        assert!(!founded(shut.clone()), "the simulation founds nothing on {ebp}");
        assert!(look(shut.clone(), open.clone()), "the ghost turns red on {ebp}");
        assert!(look(shut, with_it(0.0)), "and is red from its first frame on");
        assert!(!look(with_it(60.0), open.clone()), "green with {ebp} 60 m off");
    }
}

// ---- how long the AIs hold a frame up ---------------------------------------------------

/// How long the thinking of eight level 20 AIs holds the frames of a match on Red Ball Express
/// up: asked by [`ai_turns`], asked every fourth tick as before M86, and all of them whenever
/// they are due, as the headless tournament does it.
/// `cargo test --release -p poz2-render m86_what_the_ais_cost -- --ignored --nocapture`.
#[test]
#[ignore]
fn m86_what_the_ais_cost_a_frame() {
    let Some(vfs) = crate::m85_building_textures::modded_vfs() else { return };
    let map = poz2_map::ScenarioMap::load_from_vfs(&vfs, "8p_redball_express").expect("Red Ball Express");
    const MATCH_TICKS: u64 = 10 * 60 * poz2_sim::SIM_TICK_HZ as u64;
    for (name, asks) in [
        ("M86", ai_turns as fn(&SimResource, bool) -> Vec<usize>),
        ("every fourth tick", |s, _| (0..8).filter(|&p| is_ai_turn(s.world.tick, p)).collect()),
        ("whenever due", |s, _| (0..8).filter(|&p| s.ais[p].thinks_at(s.world.tick)).collect()),
    ] {
        let army = |p: u8| [Faction::Soviet, Faction::Wehrmacht, Faction::UsForces, Faction::Okw][p as usize % 4];
        let setup = MatchSetup { seed: 86, players: (0..8).map(|p| (p % 2, army(p))).collect() };
        let mut s = sim_with(SimWorld::from_map_with_setup(map.clone(), ArmyStatsDb::defaults(), &setup), FogPov::ObserverAll);
        let (cover, w, h) = (map.cover.clone(), map.info.playable_width, map.info.playable_height);
        s.ais = (0..8)
            .map(|p| TacticalAiController::new_with_level(p, poz2_sim::AiLevel(20)).with_map_cover(cover.clone(), w, h))
            .collect();
        let mut ms = Vec::new();
        let (mut thoughts, mut crowd) = (0usize, 0usize);
        for _ in 0..MATCH_TICKS {
            let start = std::time::Instant::now();
            let mut thought = 0;
            for p in asks(&s, false) {
                thought += usize::from(s.ais[p].thinks_at(s.world.tick));
                let obs = s.world.observe(p as u8);
                let cmds = s.ais[p].decide(&obs);
                s.world.apply_commands(p as u8, &cmds);
            }
            ms.push(start.elapsed().as_secs_f32() * 1000.0);
            thoughts += thought;
            crowd = crowd.max(thought);
            s.world.step();
        }
        ms.sort_by(f32::total_cmp);
        let at = |share: f32| ms[((ms.len() - 1) as f32 * share) as usize];
        println!(
            "{name}: {:.2} thoughts a second each, {crowd} at most in a tick; a tick's thinking takes {:.1} ms at the median, {:.1} at 99%, {:.1} at most",
            thoughts as f32 / 8.0 / (MATCH_TICKS as f32 * SIM_DT),
            at(0.5),
            at(0.99),
            at(1.0)
        );
    }
}
