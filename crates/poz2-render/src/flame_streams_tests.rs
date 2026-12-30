use super::*;
use crate::FogPov;
use crate::m21_render_clarity_tests::sim_with;
use bevy::ecs::system::SystemId;
use std::time::Duration;

/// Fuel leaves the nozzle, rises over the straight line and comes down where it was aimed.
#[test]
fn fuel_flies_a_shallow_arc_to_its_target() {
    for reach in [4.0, 12.0, 25.0] {
        let (from, to) = (Vec3::Y * 1.4, Vec3::new(0.0, 0.2, reach));
        let (vel, secs) = fuel_flight(from, to);
        let at = |t: f32| fuel_at(from, vel, t);
        assert!(at(secs).distance(to) < 1e-3, "{reach} m");
        assert!(at(secs * 0.5).y > from.lerp(to, 0.5).y, "{reach} m: it arcs");
        assert!(at(secs * 0.5).y < from.y + 1.5, "{reach} m: but shallow");
    }
    assert!(stream_size(true) < stream_size(false), "a man's jet is smaller than a tank's");
}

/// A KV-8 with a three-second burst, and one frame of the client at a time.
struct Range {
    ecs: World,
    open: SystemId,
    frame: Schedule,
    tank: SquadId,
}

const FRAME_MS: u64 = 25;

impl Range {
    fn new() -> Self {
        let mut world = SimWorld::from_map(crate::fog::tests::flat_map(), 7);
        world.tick = 400;
        let tank = world.spawn_squad(0, poz2_sim::SquadRole::LightTank).expect("a tank");
        let sq = world.squads.get_mut(&tank).unwrap();
        sq.retail_squad = "kv-8_mp".into();
        sq.weapon.name = poz2_sim::vehicles::kv8_weapons::KV8_FLAME_WEAPON_NAME.into();
        sq.weapon.burst_duration_secs = 3.0;
        let from = (sq.x, sq.z);
        let shot = ShotEvent {
            from,
            to: (from.0, from.1 + 18.0),
            team: 0,
            is_cannon: false,
            hit: true,
            penetrated: false,
            is_sniper: false,
            sniper_kill: false,
            weapon_stem: poz2_sim::combat::weapon_stem::WeaponStem::EMPTY,
            ..Default::default()
        };
        let mut ecs = World::new();
        ecs.insert_resource(SimResource { paused: false, ..sim_with(world, FogPov::ObserverAll) });
        ecs.init_resource::<SimPoseInterpolation>();
        ecs.init_resource::<SharedAssets>();
        ecs.init_resource::<CombatVfxState>();
        ecs.init_resource::<FxCanvas>();
        ecs.init_resource::<LooseFire>();
        ecs.init_resource::<Time>();
        let open = ecs.register_system(
            move |mut commands: Commands, sim: Res<SimResource>, mut streams: Query<&mut FlameStream>| {
                open_stream(&mut commands, &mut streams, &sim.world, tank, None, &shot);
            },
        );
        let mut frame = Schedule::default();
        frame.add_systems(pour_flame_streams);
        ecs.run_system(open).unwrap();
        Self { ecs, open, frame, tank }
    }

    fn quality(&mut self, quality: GraphicsQuality) {
        self.ecs.insert_resource(GameOptions { graphics_quality: quality, ..default() });
    }

    /// Runs one frame; what of the core, of loose fire and of lights is on the canvas.
    fn step(&mut self, sim_runs: bool) -> (usize, usize, usize) {
        self.ecs.resource_mut::<FxCanvas>().wipe();
        self.ecs.resource_mut::<Time>().advance_by(Duration::from_millis(FRAME_MS));
        if sim_runs {
            let secs = self.ecs.resource::<Time>().elapsed_secs();
            self.ecs.resource_mut::<SimResource>().world.tick = 400 + (secs / poz2_sim::SIM_DT) as u64;
        }
        self.frame.run(&mut self.ecs);
        let canvas = self.ecs.resource::<FxCanvas>();
        (canvas.quads(Sheet::Core), canvas.quads(Sheet::Billow) + canvas.quads(Sheet::Lick), canvas.lights().len())
    }

    fn run(&mut self, secs: f32) -> (usize, usize, usize) {
        (0..(secs * 1000.0) as u64 / FRAME_MS).map(|_| self.step(true)).last().unwrap_or_default()
    }

    fn streams(&mut self) -> usize {
        self.ecs.query::<&FlameStream>().iter(&self.ecs).count()
    }
}

/// One shot of a KV-8: an unbroken, lit jet for the whole burst; a second shot keeps it going
/// without a second jet beside it; and when it is over the fire burns out and nothing is left.
#[test]
fn one_shot_pours_for_the_whole_burst_and_leaves_nothing() {
    let mut r = Range::new();
    r.run(0.8);
    for frame in 0..80 {
        let (core, loose, lights) = r.step(true);
        assert!(core > 0 && lights == 1, "frame {frame}: a gap in the jet");
        assert!(loose > 12, "frame {frame}: only {loose} billows and licks");
    }
    r.ecs.run_system(r.open).unwrap();
    r.step(true);
    assert_eq!(r.streams(), 1, "one jet a nozzle");
    assert!(r.run(2.0).0 > 0, "the second shot keeps it burning");
    let (core, _, lights) = r.run(2.6);
    assert_eq!((core, lights, r.streams()), (0, 0, 0), "the burst is over");
    let crust = r.ecs.resource::<FxCanvas>().quads(Sheet::Crust);
    assert!(crust > 0, "the ground still glows");
    assert_eq!(r.run(6.0), (0, 0, 0));
    assert_eq!(r.ecs.resource::<FxCanvas>().quads(Sheet::Crust), 0, "and has cooled");
    assert_eq!(r.ecs.resource::<CombatVfxState>().burn_marks.len(), 1, "one burn mark for one spot");
}

/// The jet has no beads: its core is one band from the nozzle to where it lands.
#[test]
fn the_core_runs_unbroken_from_the_nozzle_to_the_ground() {
    let mut canvas = FxCanvas::default();
    let (nozzle, land) = (Vec3::new(0.0, 1.5, 0.0), Vec3::new(0.0, 0.2, 20.0));
    for quality in GraphicsQuality::ALL {
        let (_, _, pieces) = fire_budget(quality);
        canvas.wipe();
        Jet { nozzle, land, size: 1.0, age: 1.0, from: 0.0, to: 1.0, seed: 0.3 }.draw(&mut canvas, pieces);
        assert_eq!(canvas.quads(Sheet::Core), pieces, "{quality:?}");
    }
    canvas.wipe();
    Jet { nozzle, land, size: 1.0, age: 1.0, from: 0.5, to: 0.5, seed: 0.3 }.draw(&mut canvas, 10);
    assert_eq!(canvas.quads(Sheet::Core), 0, "an empty jet draws nothing");
}

/// A dead tank pours no more; the fuel already in the air lands.
#[test]
fn a_dead_shooter_shuts_the_nozzle() {
    let mut r = Range::new();
    r.run(1.0);
    let tank = r.tank;
    r.ecs.resource_mut::<SimResource>().world.squads.remove(&tank);
    assert!(r.step(true).0 > 0, "what is in the air flies on");
    assert_eq!((r.run(1.0).0, r.streams()), (0, 0));
}

/// A jump in a replay, back or forth, and a new match take the fire with them.
#[test]
fn a_jump_in_time_leaves_no_fire() {
    for tick in [0, 4000] {
        let mut r = Range::new();
        assert!(r.run(1.5).1 > 0);
        r.ecs.resource_mut::<SimResource>().world.tick = tick;
        assert_eq!(r.step(false), (0, 0, 0), "to tick {tick}");
        assert_eq!(r.ecs.resource::<FxCanvas>().quads(Sheet::Crust), 0, "to tick {tick}");
        assert_eq!(r.streams(), 0, "to tick {tick}");
    }
}

/// A paused match shows the same fire, frame after frame.
#[test]
fn a_pause_freezes_the_fire() {
    let mut r = Range::new();
    r.run(1.0);
    r.ecs.resource_mut::<SimResource>().paused = true;
    let still = r.step(false);
    assert!(still.0 > 0 && still.1 > 0);
    for _ in 0..200 {
        assert_eq!(r.step(false), still);
    }
}

/// However many burn, the sprites stay inside the quality's number.
#[test]
fn a_quality_never_has_more_fire_than_its_budget() {
    for quality in GraphicsQuality::ALL {
        let (_, most, _) = fire_budget(quality);
        let mut r = Range::new();
        r.quality(quality);
        r.run(0.1);
        let one = r.ecs.query::<&FlameStream>().single(&r.ecs).unwrap().clone();
        for _ in 0..30 {
            r.ecs.spawn(one.clone());
        }
        for _ in 0..80 {
            r.step(true);
            assert!(r.ecs.resource::<LooseFire>().bits.len() <= most, "{quality:?}");
        }
    }
    let [low, mid, high] = GraphicsQuality::ALL.map(fire_budget);
    assert!(low.1 < mid.1 && mid.1 < high.1);
}

#[test]
fn fire_cools_from_white_to_red() {
    let red = |c: [f32; 3]| c[0] / c[2];
    let mut last = fire_tint(0.0);
    assert!(red(last) < 3.0, "white-hot");
    for i in 1..=20 {
        let now = fire_tint(i as f32 / 20.0);
        assert!(now[0] <= last[0] && red(now) >= red(last) - 1e-3, "at {i}");
        last = now;
    }
    assert!(red(last) > 8.0, "a dull red");
}
