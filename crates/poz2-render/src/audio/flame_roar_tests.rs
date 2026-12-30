use super::*;

/// Noise with body, as a retail loop is: different at every `seed`, and no loop by itself.
fn rush(secs: f32, seed: u32) -> Vec<f32> {
    let mut s = seed.wrapping_mul(2_654_435_761) | 1;
    let mut low = 0.0;
    (0..(secs * 44_100.0) as usize)
        .map(|_| {
            s ^= s << 13;
            s ^= s >> 17;
            s ^= s << 5;
            low += 0.06 * (s as f32 / u32::MAX as f32 * 2.0 - 1.0 - low);
            low * 2.5
        })
        .collect()
}

fn rms(v: &[f32]) -> f32 {
    (v.iter().map(|s| s * s).sum::<f32>() / v.len() as f32).sqrt()
}

/// The step over the end of the bed is no bigger than those inside it, it is never louder or
/// quieter there, and it does not clip.
fn assert_seamless(what: &str, bed: &[f32], rate: usize) {
    let steps: Vec<f32> = bed.windows(2).map(|w| (w[1] - w[0]).abs()).collect();
    let mut sorted = steps.clone();
    sorted.sort_by(f32::total_cmp);
    let usual = sorted[sorted.len() * 999 / 1000];
    let seam = (bed[0] - bed[bed.len() - 1]).abs();
    assert!(seam <= usual, "{what}: a click of {seam} where steps are up to {usual}");
    let peak = bed.iter().fold(0.0f32, |a, v| a.max(v.abs()));
    assert!((0.5..=BED_PEAK + 1e-3).contains(&peak), "{what}: peak {peak}");
    let all = rms(bed);
    let mut round: Vec<f32> = bed[bed.len() - rate / 2..].to_vec();
    round.extend(&bed[..rate / 2]);
    for (i, part) in round.chunks(rate / 5).enumerate() {
        assert!((0.55..1.6).contains(&(rms(part) / all)), "{what}: a dip or a bump at the seam, part {i}: {}", rms(part) / all);
    }
}

#[test]
fn a_bed_of_uneven_loops_runs_round_without_a_click() {
    let layers = [(rush(2.3, 1), 1.0), (rush(3.8, 2), 0.8), (rush(4.3, 3), 0.35)];
    let bed = mix_bed(&layers, 44_100);
    assert_eq!(bed.len(), (BED_SECS * 44_100.0) as usize);
    assert_seamless("made up", &bed, 44_100);
    assert!(mix_bed(&[], 44_100).iter().all(|v| *v == 0.0));
}

/// Up in a sixth of a second and held; down over half a second, without a step either way.
#[test]
fn a_roar_swells_holds_and_dies_away() {
    let dt = 1.0 / 60.0;
    let (mut level, mut t) = (SWELL_FROM, 0.0);
    while level < 1.0 {
        let next = swell(level, true, dt);
        assert!(next > level && next - level < 0.12, "{level} to {next}");
        (level, t) = (next, t + dt);
    }
    assert!(t < 0.2, "{t} s to swell");
    assert_eq!(swell(level, true, dt), 1.0, "it holds");
    t = 0.0;
    while level > 0.0 {
        let next = swell(level, false, dt);
        assert!(next < level && level - next < 0.12, "{level} to {next}");
        (level, t) = (next, t + dt);
    }
    assert!((0.3..0.9).contains(&t), "{t} s to die away");
}

mod played {
    use super::*;
    use crate::FogPov;
    use crate::m21_render_clarity_tests::sim_with;
    use std::time::Duration;

    struct Battle {
        ecs: World,
        frame: Schedule,
    }

    impl Battle {
        /// A flat field with `n` flame tanks round the camera.
        fn new(n: usize) -> (Self, Vec<SquadId>) {
            let mut world = SimWorld::from_map(crate::fog::tests::flat_map(), 7);
            world.tick = 100;
            let tank = world.spawn_squad(0, SquadRole::LightTank).expect("a tank");
            let tank = world.squads.remove(&tank).unwrap();
            let ids: Vec<SquadId> = (0..n as SquadId).map(|i| tank.id + i).collect();
            for (i, id) in ids.iter().enumerate() {
                let mut sq = tank.clone();
                (sq.id, sq.x, sq.z) = (*id, i as f32 * 3.0, 0.0);
                sq.weapon.burst_duration_secs = 3.0;
                world.squads.insert(*id, sq);
            }
            let mut ecs = World::new();
            ecs.insert_resource(SimResource { paused: false, ..sim_with(world, FogPov::ObserverAll) });
            ecs.init_resource::<Time>();
            ecs.init_resource::<AudioDirector>();
            let clip = |n: u128| vec![crate::handle_from_u128(n)];
            let clips = |n: u128| RoarClips { bed: clip(n), starts: clip(n + 1), sweeps: clip(n + 2) };
            let mut bank = AudioBank::upload(&mut PreloadedAudioBank::default(), &mut Assets::<AudioSource>::default());
            bank.flames = FlameBank([clips(10), clips(20), clips(30)]);
            ecs.insert_resource(bank);
            let mut frame = Schedule::default();
            frame.add_systems(voice_flames);
            (Self { ecs, frame }, ids)
        }

        fn fire(&mut self, id: SquadId) {
            let sim = self.ecs.resource::<SimResource>();
            let sq = &sim.world.squads[&id];
            let shot = ShotEvent { from: (sq.x, sq.z), to: (sq.x, sq.z + 15.0), shooter_id: Some(id), ..Default::default() };
            let mut ear = std::mem::take(&mut self.ecs.resource_mut::<AudioDirector>().flames);
            let world = &self.ecs.resource::<SimResource>().world;
            hear_flame(&mut ear, world, &shot, 0, Some(id), id, WeaponSound::FlameVehicle);
            self.ecs.resource_mut::<AudioDirector>().flames = ear;
        }

        /// Runs `secs`; `(loops, other clips started, loudest loop)`.
        fn run(&mut self, secs: f32, sim_runs: bool) -> (usize, usize, f32) {
            let frames = (secs / 0.025).round() as usize;
            for i in 0..frames {
                self.ecs.resource_mut::<Time>().advance_by(Duration::from_millis(25));
                if sim_runs && i % 5 == 0 {
                    self.ecs.resource_mut::<SimResource>().world.tick += 1;
                }
                self.frame.run(&mut self.ecs);
            }
            let loops: Vec<f32> =
                self.ecs.query_filtered::<&SpatialEmitter, With<RoarVoice>>().iter(&self.ecs).map(|e| e.gain).collect();
            let others = self.ecs.query_filtered::<(), (With<SpatialEmitter>, Without<RoarVoice>)>().iter(&self.ecs).count();
            (loops.len(), others, loops.iter().copied().fold(0.0, f32::max))
        }
    }

    /// One shot: a start and a whoosh at once, one loop for the length of the burst, nothing
    /// after it.
    #[test]
    fn a_burst_lights_roars_and_dies() {
        let (mut b, ids) = Battle::new(1);
        assert_eq!(b.run(0.2, true), (0, 0, 0.0));
        b.fire(ids[0]);
        let (loops, others, first) = b.run(0.05, true);
        assert_eq!((loops, others), (1, 2), "the ignition and the bed under it");
        let (loops, _, held) = b.run(1.0, true);
        assert_eq!(loops, 1);
        assert!(held > first, "it swells");
        // The next shot of the same gun carries it on.
        b.fire(ids[0]);
        let (loops, _, on) = b.run(2.0, true);
        assert_eq!((loops, on), (1, held), "one voice, as loud as before");
        let (_, others, _) = b.run(0.1, true);
        assert!(others <= 4, "not lit a second time: {others}");
        let (_, _, falling) = b.run(1.1, true);
        assert!(falling < held, "the burst is over");
        assert_eq!(b.run(1.0, true).0, 0);
    }

    #[test]
    fn a_pause_a_stall_and_a_dead_shooter_silence_it() {
        let (mut b, ids) = Battle::new(1);
        b.fire(ids[0]);
        b.run(0.5, true);
        b.ecs.resource_mut::<SimResource>().paused = true;
        assert_eq!(b.run(1.2, false).0, 0, "paused");
        b.ecs.resource_mut::<SimResource>().paused = false;
        assert_eq!(b.run(0.3, true).0, 1, "and on again");
        assert_eq!(b.run(2.5, false).0, 0, "the host has gone quiet");
        assert_eq!(b.run(0.3, true).0, 1);
        b.ecs.resource_mut::<SimResource>().world.squads.remove(&ids[0]);
        assert_eq!(b.run(1.2, true).0, 0, "nobody is left to pour");
    }

    /// Ten at once take a few voices, and together stay under the point where the mix clips.
    #[test]
    fn many_at_once_share_a_few_voices() {
        let (mut b, ids) = Battle::new(10);
        ids.iter().for_each(|id| b.fire(*id));
        let (loops, ..) = b.run(1.0, true);
        assert_eq!(loops, MAX_ROARS);
        let power: f32 =
            b.ecs.query_filtered::<&SpatialEmitter, With<RoarVoice>>().iter(&b.ecs).map(|e| e.gain * e.gain).sum::<f32>().sqrt();
        assert!(power * BED_PEAK < 0.9, "{power}");
        let (mut one, id) = Battle::new(1);
        one.fire(id[0]);
        let alone = one.run(1.0, true).2;
        assert!(power > alone, "more of them are louder: {power} against {alone}");
    }

    /// A voice taken for something louder comes back, but not every frame.
    #[test]
    fn a_voice_the_budget_took_is_not_fought_over() {
        let (mut b, ids) = Battle::new(1);
        b.fire(ids[0]);
        let mut started = 0;
        for _ in 0..40 {
            let voices: Vec<Entity> = b.ecs.query_filtered::<Entity, With<RoarVoice>>().iter(&b.ecs).collect();
            started += voices.len();
            for v in voices {
                b.ecs.despawn(v);
            }
            b.run(0.025, true);
        }
        assert!((1..=2).contains(&started), "{started} in a second");
    }
}

/// Retail names every one of these clips in the script of its flamethrower, they decode, and
/// their beds are clean, full and do not clip.
#[test]
fn live_every_flame_sound_is_retails_and_its_bed_is_clean() {
    let Some(vfs) = poz2_vfs::discover_coh2_install(None).ok().and_then(|d| Vfs::mount(&d, "english").ok()) else {
        return;
    };
    // The scripts of each, and a model that names one of them.
    let scripts = |sound| match sound {
        WeaponSound::FlamePack => (
            &["rok-2_flamethrower/rok_2_flamethrower_fire", "german/flamethrower/flamethrower_fire", "aef/aef_m2_flamethrower/aef_m2_flamethrower_fire"][..],
            "armies/german/weapons/flamethrower/flamethrower",
        ),
        WeaponSound::FlameVehicle => {
            (&["vehicle_weapons/flammenwerfer/halftrack_flamethrower_fire"][..], "armies/german/vehicles/halftrack/halftrack")
        }
        _ => (
            &[
                "vehicle_weapons/uk_churchill_croc_flamethrower/uk_churchill_croc_flamethrower_fire",
                "vehicle_weapons/uk_univeral_wasp_flamethrower/uk_univeral_wasp_flamethrower_fire",
            ][..],
            "armies/british/vehicles/churchill/churchill",
        ),
    };
    for script in &SCRIPTS {
        let (files, model) = scripts(script.sound);
        let mine = script.beds.iter().map(|b| b.0).chain(script.starts.iter().copied()).chain(script.sweeps.iter().copied());
        for file in files {
            let raw = vfs.read(&format!("data/sound/weapons/{file}.bsc")).expect(file);
            let named: Vec<String> = crate::audio::tests::retail_strings(&raw)
                .into_iter()
                .map(|s| format!("data/sound/wav/{}.smf", s.to_ascii_lowercase().replace('\\', "/")))
                .collect();
            for clip in mine.clone() {
                assert!(named.iter().any(|n| n == clip), "{file} does not play {clip}: {named:#?}");
            }
        }
        let rgo = vfs.read(&format!("data/art/{model}.rgo")).expect(model);
        let text = String::from_utf8_lossy(&rgo).to_ascii_lowercase().replace('\\', "/");
        assert!(files.iter().any(|f| text.contains(f)), "{model} fires none of {files:?}");
    }
    let raw = RawFlameRoars::load(&vfs);
    let mut banks = Vec::new();
    for (script, roar) in SCRIPTS.iter().zip(&raw.0) {
        let what = format!("{:?}", script.sound);
        assert_eq!(roar.starts.len(), script.starts.len(), "{what}: starts");
        assert_eq!(roar.sweeps.len(), script.sweeps.len(), "{what}: whooshes");
        for (path, _) in script.beds {
            assert!(vfs.read(path).is_ok_and(|b| decode_smf(&b).is_some()), "{path}");
        }
        let (rate, bed) = pcm16_mono(&roar.bed[0]).expect("a bed");
        assert_seamless(&what, &bed, rate as usize);
        // Tinny is a roar with nothing under 200 Hz.
        let a = 1.0 - (-std::f32::consts::TAU * 200.0 / rate as f32).exp();
        let (mut p, mut q) = (0.0, 0.0);
        let deep: Vec<f32> = bed
            .iter()
            .map(|v| {
                p += a * (v - p);
                q += a * (p - q);
                q
            })
            .collect();
        let share = (rms(&deep) / rms(&bed)).powi(2);
        assert!(share > 0.12, "{what}: only {share} of it is body");
        for clip in roar.starts.iter().chain(&roar.sweeps) {
            let (rate, wav) = pcm16_mono(clip).expect("a clip");
            assert!(rms(&wav[wav.len() - rate as usize / 50..]) < 0.05, "{what}: a one-shot is cut off at its end");
        }
        banks.push(roar.bed[0].clone());
    }
    assert!(banks[0] != banks[1] && banks[1] != banks[2], "each has a roar of its own");
}

/// A pack on a man's back, a vehicle's gun and the British projector each have their own.
#[test]
fn each_flamethrower_has_the_bank_its_model_names() {
    use WeaponSound as W;
    for (stem, faction, want) in [
        ("flamethrower_roks3_mp", Faction::Soviet, W::FlamePack),
        ("pioneer_flamethrower_mp", Faction::Wehrmacht, W::FlamePack),
        ("assault_engineer_flamethrower_mp", Faction::UsForces, W::FlamePack),
        ("tommy_flamethrower_mp", Faction::British, W::FlamePack),
        ("volks_flamethrower_mp", Faction::Okw, W::FlamePack),
        ("kv8_ato-41_flamethrower_mp", Faction::Soviet, W::FlameVehicle),
        ("halftrack_flammenwerfer_mp", Faction::Wehrmacht, W::FlameVehicle),
        ("halftrack_flammenwerfer_right_mp", Faction::Wehrmacht, W::FlameVehicle),
        ("hetzer_flamethrower_mp", Faction::Okw, W::FlameVehicle),
        ("churchill_flamethrower_mp", Faction::British, W::FlameCroc),
        ("universal_carrier_flamethrower_mp", Faction::British, W::FlameCroc),
    ] {
        let route = weapon_route_for_stem(stem, faction, "").unwrap_or_else(|| panic!("{stem}"));
        assert_eq!((route.sound, route.family), (want, WeaponFamily::Flame), "{stem}");
    }
}
