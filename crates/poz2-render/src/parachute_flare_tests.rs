use super::*;
use crate::FogPov;
use crate::m20_replay_tests::flat_world;
use crate::m21_render_clarity_tests::sim_with;
use bevy::ecs::system::RunSystemOnce;
use poz2_sim::{KIT_FLARE_REVEAL_RADIUS_M, KIT_FLARE_REVEAL_SECS, ReconReveal, SIM_DT, TRIPWIRE_FLARE_REVEAL_SECS, TripwireFlare};
use std::time::Duration;

fn lit(team: u8, x: f32, left: f32) -> ReconReveal {
    ReconReveal { team, x, z: 0.0, radius: KIT_FLARE_REVEAL_RADIUS_M, remaining_secs: left }
}

struct Sky {
    ecs: World,
    frame: Schedule,
}

impl Sky {
    fn over(world: SimWorld, pov: FogPov) -> Self {
        let mut ecs = World::new();
        ecs.insert_resource(sim_with(world, pov));
        ecs.init_resource::<SharedAssets>();
        ecs.init_resource::<CombatVfxState>();
        ecs.init_resource::<FxCanvas>();
        ecs.init_resource::<Time>();
        let mut frame = Schedule::default();
        frame.add_systems(sync_parachute_flares);
        Self { ecs, frame }
    }

    fn world(&mut self) -> &mut SimWorld {
        self.ecs.resource_mut::<SimResource>().into_inner().world_mut()
    }

    fn draw(&mut self) -> usize {
        self.ecs.resource_mut::<FxCanvas>().wipe();
        self.ecs.resource_mut::<Time>().advance_by(Duration::from_millis(125));
        self.frame.run(&mut self.ecs);
        self.flares().len()
    }

    /// `ticks` ticks of the sim's clock over its lit circles, a frame each.
    fn run(&mut self, ticks: usize) {
        for _ in 0..ticks {
            let w = self.world();
            w.tick += 1;
            w.recon_reveals.iter_mut().for_each(|r| r.remaining_secs -= SIM_DT);
            w.recon_reveals.retain(|r| r.remaining_secs > 0.0);
            self.draw();
        }
    }

    fn flares(&mut self) -> Vec<(FlareKind, Vec3)> {
        let mut q = self.ecs.query::<(&ParachuteFlare, &Transform)>();
        q.iter(&self.ecs).map(|(f, t)| (f.kind, t.translation)).collect()
    }

    fn lamps(&self) -> Vec<FxLight> {
        self.ecs.resource::<FxCanvas>().lights().to_vec()
    }
}

trait WorldMut {
    fn world_mut(&mut self) -> &mut SimWorld;
}

impl WorldMut for SimResource {
    fn world_mut(&mut self) -> &mut SimWorld {
        &mut self.world
    }
}

/// A mortar's flare hangs a canopy, its lines and a canister over the ground it lights, sinks
/// slowly, gutters and is gone with its light when the ground goes dark.
#[test]
fn a_flare_lives_as_long_as_the_ground_it_lights() {
    let mut w = flat_world(31);
    w.tick = 1000;
    w.recon_reveals.push(lit(0, 10.0, KIT_FLARE_REVEAL_SECS));
    let mut sky = Sky::over(w, FogPov::Team0Blue);
    assert_eq!(sky.draw(), 1);
    sky.draw();
    let parts: Vec<FlarePart> = sky.ecs.query::<&FlarePart>().iter(&sky.ecs).copied().collect();
    assert_eq!(parts, [FlarePart::Canopy, FlarePart::Lines, FlarePart::Canister]);
    sky.run(8);
    let ground = sky.world().height_at(10.0, 0.0);
    let (kind, first) = sky.flares()[0];
    assert_eq!(kind, FlareKind::Mortar);
    assert!((first.y - ground) < KIT_FLARE_POP_M && (first.y - ground) > KIT_FLARE_POP_M - 5.0, "{first}");
    let lamp = sky.lamps()[0];
    assert!(lamp.needed && lamp.lumens > 1.0e6, "{lamp:?}");
    assert!(lamp.at.y < first.y, "it shines down");
    sky.run(8 * 16);
    let late = sky.flares()[0].1;
    assert!(late.y < first.y - 5.0 && late.y > ground + 3.0, "sinks: {late}");
    assert!(Vec2::new(late.x - 10.0, late.z).length() < 4.0, "and stays over its ground: {late}");
    sky.run(8 * 7);
    let dying = sky.lamps()[0].lumens;
    assert!(dying < lamp.lumens * 0.5, "gutters: {dying}");
    sky.run(8 * 2);
    assert!(sky.lamps().is_empty(), "burnt out");
    sky.run(8 * 3);
    assert!(sky.flares().is_empty(), "and down");
    assert_eq!(sky.ecs.query::<&FlarePart>().iter(&sky.ecs).count(), 0, "with every part of it");
}

/// A replay that jumps, and a player who joins late: the flares of the moment shown, no others.
#[test]
fn a_jump_or_a_late_join_finds_the_flares_of_that_moment() {
    let mut w = flat_world(31);
    w.tick = 1000;
    w.recon_reveals.push(lit(0, 10.0, 9.0));
    let mut sky = Sky::over(w, FogPov::ObserverAll);
    sky.draw();
    sky.draw();
    let ground = sky.world().height_at(10.0, 0.0);
    let height = sky.flares()[0].1.y - ground;
    assert!(height < KIT_FLARE_POP_M * 0.65, "burning for sixteen seconds, it hangs low: {height}");
    // Wound back to before it was fired: gone in the same frame, light and all.
    sky.world().tick = 700;
    sky.world().recon_reveals.clear();
    assert_eq!(sky.draw(), 0);
    assert!(sky.lamps().is_empty());
    // On to another one, just fired.
    sky.world().tick = 2000;
    sky.world().recon_reveals.push(lit(1, -30.0, KIT_FLARE_REVEAL_SECS - 1.0));
    sky.draw();
    sky.draw();
    let [(_, at)] = sky.flares()[..] else { panic!("one flare") };
    assert!((at.x + 30.0).abs() < 4.0 && at.y - ground > KIT_FLARE_POP_M * 0.8, "{at}");
}

/// A paused match holds the flare still, however long the player looks.
#[test]
fn a_pause_holds_the_flare() {
    let mut w = flat_world(31);
    w.tick = 1000;
    w.recon_reveals.push(lit(0, 10.0, 20.0));
    let mut sky = Sky::over(w, FogPov::ObserverAll);
    sky.ecs.resource_mut::<SimResource>().paused = true;
    sky.draw();
    sky.draw();
    let was = sky.flares();
    (0..300).for_each(|_| {
        sky.draw();
    });
    assert_eq!(sky.flares(), was);
    let puffs = sky.ecs.query::<&crate::VolumetricPuff>().iter(&sky.ecs).count();
    assert!(puffs < 6, "nor does it smoke: {puffs}");
}

/// Lit circles that are no flare: a marked vehicle's, a recon plane's, and the one a tripped
/// wire has beside its own flare.
#[test]
fn a_marked_vehicle_hangs_no_flare_and_a_tripped_wire_only_one() {
    let mut w = flat_world(31);
    w.tick = 1000;
    w.recon_reveals.push(lit(0, 10.0, 60.0));
    w.recon_reveals.push(ReconReveal { radius: 75.0, ..lit(0, 40.0, 20.0) });
    w.m23.marked.insert(3, 12.0);
    w.recon_reveals.push(lit(0, 70.0, 12.0));
    let mut sky = Sky::over(w, FogPov::ObserverAll);
    assert_eq!(sky.draw(), 0);
    let wire = TripwireFlare { id: 4, owner: 1, team: 1, x: -20.0, z: 0.0, burning_secs: Some(TRIPWIRE_FLARE_REVEAL_SECS), arming_secs: 0.0 };
    sky.world().tripwire_flares.push(wire);
    sky.world().recon_reveals.push(lit(1, -20.0, TRIPWIRE_FLARE_REVEAL_SECS));
    sky.draw();
    sky.draw();
    assert_eq!(sky.flares().iter().map(|f| f.0).collect::<Vec<_>>(), [FlareKind::Trip]);
    // A flare trap has the circle alone.
    sky.world().tripwire_flares.clear();
    sky.world().recon_reveals.retain(|r| r.team == 0);
    sky.world().recon_reveals.push(lit(1, -60.0, TRIPWIRE_FLARE_REVEAL_SECS));
    sky.draw();
    sky.draw();
    let [(kind, at)] = sky.flares()[..] else { panic!("one flare") };
    assert_eq!(kind, FlareKind::Trip);
    let ground = sky.world().height_at(-60.0, 0.0);
    assert!(at.y - ground > 8.0, "it opens now, it is not an old one: {at}");
}

/// An enemy's flare in the fog is not told to the player.
#[test]
fn an_enemy_flare_in_the_fog_is_not_drawn() {
    let mut w = flat_world(31);
    w.tick = 1000;
    w.recon_reveals.push(lit(1, 60.0, 20.0));
    let mut sky = Sky::over(w, FogPov::Team0Blue);
    assert_eq!(sky.draw(), 0);
    sky.ecs.resource_mut::<SimResource>().fog_pov = FogPov::Team1Red;
    assert_eq!(sky.draw(), 1);
}

/// The swing is a pendulum's: no jump at sixty frames a second, a tilt that shows, and the
/// canopy above the star all the while.
#[test]
fn a_flare_swings_gently_under_its_canopy() {
    let flare = ParachuteFlare {
        kind: FlareKind::Mortar,
        x: 0.0,
        z: 0.0,
        opened: 0.0,
        life: KIT_FLARE_REVEAL_SECS,
        seed: 0.37,
        smoke_owed: 0.0,
        by_sim: true,
    };
    let (mut last, mut most) = (flare.hangs(0.0), 0.0f32);
    for i in 1..(60.0 * KIT_FLARE_REVEAL_SECS) as usize {
        let now = flare.hangs(i as f32 / 60.0);
        assert!(now.0.distance(last.0) * 60.0 < 3.0, "at frame {i}: {} m/s", now.0.distance(last.0) * 60.0);
        assert!(now.1.angle_between(last.1) < 0.02, "at frame {i}");
        let crown = now.1 * Vec3::Y;
        most = most.max(crown.angle_between(Vec3::Y));
        assert!(crown.y > 0.93, "at frame {i}: hangs askew");
        last = now;
    }
    assert!(most > 0.08, "it hardly swings: {most}");
}

fn points(mesh: &Mesh) -> Vec<Vec3> {
    mesh.attribute(Mesh::ATTRIBUTE_POSITION).unwrap().as_float3().unwrap().iter().map(|p| Vec3::from_array(*p)).collect()
}

/// A ribbed dome: its hem is scalloped between the seams, and a line hangs from every seam.
#[test]
fn the_canopy_is_a_ribbed_dome_on_shroud_lines() {
    let dome = points(&canopy_mesh());
    let round = PANELS * PANEL_CUTS + 1;
    let hem = &dome[RINGS * round..];
    let out = |p: &Vec3| Vec2::new(p.x, p.z).length();
    for panel in 0..PANELS {
        let (seam, middle) = (hem[panel * PANEL_CUTS], hem[panel * PANEL_CUTS + PANEL_CUTS / 2]);
        assert!(out(&middle) > out(&seam) * 1.05, "panel {panel} bellies out");
        assert!(middle.y > seam.y + 0.05, "panel {panel} is drawn up at the hem");
    }
    assert!(dome[0].y > hem[0].y + 0.6, "a dome, not a disc");
    let lines = points(&lines_mesh());
    for panel in 0..PANELS {
        let seam = canopy_point(RINGS, panel * PANEL_CUTS);
        assert!(lines.iter().any(|p| p.distance(seam) < 0.03), "a line at seam {panel}");
    }
    let can = points(&canister_mesh());
    assert!(can.iter().all(|p| p.y > 0.0 && p.y < HARNESS_M), "the canister hangs under the harness, over the star");
}

/// Early Warning's flares are the same flare, without a circle of their own.
#[test]
fn a_called_flare_burns_out_by_itself() {
    let mut w = flat_world(31);
    w.tick = 1000;
    let mut sky = Sky::over(w, FogPov::ObserverAll);
    sky.ecs.run_system_once(|mut commands: Commands, sim: Res<SimResource>| open_called_flare(&mut commands, &sim.world, 5.0, 5.0)).unwrap();
    sky.run(8);
    assert_eq!((sky.flares().len(), sky.lamps().len()), (1, 1));
    sky.run(8 * 29);
    assert!(sky.flares().is_empty() && sky.lamps().is_empty());
}

/// Retail opens its flare within sight of the command camera, and so does this one.
#[test]
fn live_a_flare_opens_about_as_high_as_retails() {
    let Some(vfs) = poz2_vfs::discover_coh2_install(None).ok().and_then(|d| poz2_vfs::Vfs::mount(&d, "english").ok()) else {
        return;
    };
    let path = "attrib/ebps/props/mortar_flare_marker_ability_mp.rgd";
    let root = poz2_rgd::RgdFile::parse(&vfs.read(path).expect(path)).expect(path).root;
    let drop = root.get_path(&["action_apply_ext", "actions", "delay", "delayed_actions", "paradrop_action", "drop_height"]);
    let drop = drop.and_then(|v| v.as_f32()).expect("drop_height");
    assert!((KIT_FLARE_POP_M - drop).abs() < 3.0, "retail {drop} m");
}
