//! Indirect fire is heard when it happens, from where it happens, and as what it is.

use super::*;
use crate::m21_render_clarity_tests::sim_with;
use bevy::ecs::world::CommandQueue;
use poz2_sim::SIM_DT;
use poz2_sim::commanders::directional_air_strikes::DIRECTIONAL_AIR_STRIKES;

/// One sound begun.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Heard {
    /// Seconds since the listener started.
    pub at: f32,
    /// The playlist it came from.
    pub from: String,
    pub gain: f32,
}

/// A player of the ordnance sounds of a world, who can tell which playlist each came from.
pub(crate) struct Listener {
    director: AudioDirector,
    bank: std::sync::Arc<LabelledBank>,
    ear: CameraEar,
    clock: f32,
    pub(crate) heard: Vec<Heard>,
}

/// An uploaded bank whose every clip knows its playlist.
pub(crate) struct LabelledBank {
    bank: AudioBank,
    names: HashMap<AssetId<AudioSource>, String>,
    assets: Assets<AudioSource>,
}

impl LabelledBank {
    fn label(bank: AudioBank, assets: Assets<AudioSource>) -> Self {
        let mut names = HashMap::new();
        let mut name = |label: &str, pool: &[Handle<AudioSource>]| {
            for h in pool {
                names.insert(h.id(), label.to_string());
            }
        };
        for (label, pool) in [
            ("Howitzer25PdrBody", &bank.m66.howitzer_25pdr_body),
            ("Howitzer25PdrDistant", &bank.m66.howitzer_25pdr_distant),
            ("CromwellBody", &bank.m66.cromwell_body),
        ] {
            name(label, pool);
        }
        for (label, buckets) in
            [("AtGunBody", &bank.m21.at_body), ("AtGunCrack", &bank.m21.at_crack), ("AtGunDistant", &bank.m21.at_distant)]
        {
            for pool in buckets {
                name(label, pool);
            }
        }
        for (key, pool) in &bank.m38.clips {
            name(&format!("{key:?}"), pool);
        }
        for clip in OrdClip::ALL {
            name(&format!("{clip:?}"), clip_pool(&bank, clip));
        }
        for (label, pool) in [
            ("MortarLaunch", &bank.mortar_launch),
            ("MortarIncoming", &bank.mortar_incoming),
            ("ArtilleryIncoming", &bank.artillery_incoming),
            ("RocketLaunch", &bank.m21.rocket_launch),
            ("RocketLaunchUs", &bank.m21.rocket_launch_us),
            ("FieldGunIncoming", &bank.m21.field_gun_incoming),
            ("Il2Flyby", &bank.il2_flyby),
        ] {
            name(label, pool);
        }
        Self { bank, names, assets }
    }

    /// The installed game's own clips.
    pub(crate) fn live(vfs: &Vfs) -> Self {
        let mut pre = PreloadedAudioBank::load(vfs);
        let mut assets = Assets::<AudioSource>::default();
        let bank = AudioBank::upload(&mut pre, &mut assets);
        Self::label(bank, assets)
    }

    /// One stand-in clip in every playlist this module can ask for.
    fn stand_in() -> Self {
        let mut pre = PreloadedAudioBank::default();
        let mut assets = Assets::<AudioSource>::default();
        let mut bank = AudioBank::upload(&mut pre, &mut assets);
        let mut clip = || vec![assets.add(AudioSource { bytes: vec![0u8; 64].into() })];
        bank.ordnance.0 = OrdClip::ALL.iter().map(|_| clip()).collect();
        bank.explosion_grenade = clip();
        bank.explosion_artillery = clip();
        bank.m66.mine_at_impact = clip();
        bank.mortar_launch = clip();
        bank.mortar_incoming = clip();
        bank.artillery_incoming = clip();
        bank.il2_flyby = clip();
        bank.m21.rocket_launch = clip();
        bank.m21.rocket_launch_us = clip();
        use Scape as S;
        for s in [
            S::BombImpact,
            S::SeismicRumble,
            S::BombWhistle,
            S::StukaDive,
            S::StukaFlyby,
            S::P47Flyby,
            S::TyphoonFlyby,
            S::TransportFlyby,
            S::StrafeMg42,
            S::Strafe50cal,
            S::Strafe20mm,
            S::StrafeDshk,
            S::OffmapBoom,
            S::RailwayBoom,
            S::NebelLaunch,
            S::WalkingStukaLaunch,
            S::WalkingStukaScream,
            S::RocketTrail,
            S::ParachuteOpen,
            S::CrateLand,
            S::FlareLaunch,
            S::FlareBurn,
            S::SmokePop,
            S::SmokeHiss,
        ] {
            let pool = clip();
            bank.m38.clips.insert(M38Key::Scape(s), pool);
        }
        for w in [
            WeaponSound::Mortar82,
            WeaponSound::MortarGrw34,
            WeaponSound::Mortar3Inch,
            WeaponSound::Mortar120,
            WeaponSound::How105German,
            WeaponSound::Mortar380Sturmtiger,
            WeaponSound::Gun75LeIg,
            WeaponSound::Gun57Pack,
            WeaponSound::Gun75Scott,
            WeaponSound::Gun75Stug,
        ] {
            let pool = clip();
            bank.m38.clips.insert(M38Key::Weapon(w), pool);
        }
        Self::label(bank, assets)
    }

    /// Whether the playlist `from` holds decoded audio, not an empty stand-in.
    pub(crate) fn holds_audio(&self, from: &str) -> bool {
        self.names
            .iter()
            .filter(|(_, n)| *n == from)
            .all(|(id, _)| self.assets.get(*id).is_some_and(|a| a.bytes.len() > 4_000 && is_playable(&a.bytes)))
    }
}

/// A RIFF/WAVE or Ogg file, what the decoder hands to the mixer.
fn is_playable(bytes: &[u8]) -> bool {
    bytes.starts_with(b"RIFF") || bytes.starts_with(b"OggS")
}

impl Listener {
    pub(crate) fn new(bank: std::sync::Arc<LabelledBank>, focus: (f32, f32)) -> Self {
        Self {
            director: AudioDirector::default(),
            bank,
            ear: CameraEar::at(Vec3::new(focus.0, 0.0, focus.1)),
            clock: 0.0,
            heard: Vec::new(),
        }
    }

    /// The game was muted until now.
    fn learn(&mut self, sim: &SimResource) {
        self.director.seen_grenade_ids = sim.world.grenades.iter().map(|g| g.id).collect();
        self.director.ordnance.learn(&sim.world, self.clock);
    }

    /// Hear one frame, `dt` seconds after the last.
    pub(crate) fn hear(&mut self, sim: &SimResource, dt: f32) {
        self.clock += dt;
        let d = &mut self.director;
        d.clock = self.clock;
        d.rocket_cd = (d.rocket_cd - dt).max(0.0);
        d.explosion_cd = (d.explosion_cd - dt).max(0.0);
        d.molotov_cd = (d.molotov_cd - dt).max(0.0);
        d.at_gun_left.retain(|_, left| {
            *left -= dt;
            *left > 0.0
        });
        self.play(|c, d, bank, ear| {
            voice_launches(c, d, bank, sim, ear);
            voice_incoming(c, d, bank, sim, ear);
            voice_aircraft(c, d, bank, sim, ear);
            voice_field_guns(c, d, bank, sim, ear);
            voice_blasts(c, d, bank, sim, ear, 0, &[]);
        });
    }

    /// Hear what `sounds` plays, and for how long each of it lasts if that is set.
    fn play(&mut self, sounds: impl FnOnce(&mut Commands, &mut AudioDirector, &AudioBank, CameraEar)) -> Vec<Option<f32>> {
        let mut world = World::new();
        let mut queue = CommandQueue::default();
        sounds(&mut Commands::new(&mut queue, &world), &mut self.director, &self.bank.bank, self.ear);
        queue.apply(&mut world);
        let mut q = world.query::<(&AudioPlayer, &PlaybackSettings, Option<&SpatialEmitter>, Option<&TimedSfx>)>();
        let mut lasts = Vec::new();
        for (p, s, e, timed) in q.iter(&world) {
            let from = self.bank.names.get(&p.0.id()).cloned().unwrap_or_else(|| "?".into());
            self.heard.push(Heard { at: self.clock, from, gain: e.map_or(s.volume.to_linear(), |e| e.gain) });
            lasts.push(timed.map(|t| t.life));
        }
        lasts
    }

    /// Step `sim` for `secs` and hear every tick of it.
    fn sit_through(&mut self, sim: &mut SimResource, secs: f32) {
        for _ in 0..(secs / SIM_DT).ceil() as u32 {
            sim.world.step();
            self.hear(sim, SIM_DT);
        }
    }

    pub(crate) fn times_of(&self, from: &str) -> Vec<f32> {
        self.heard.iter().filter(|h| h.from == from).map(|h| h.at).collect()
    }
}

fn stand_in() -> std::sync::Arc<LabelledBank> {
    std::sync::Arc::new(LabelledBank::stand_in())
}

fn flat() -> SimWorld {
    crate::m20_replay_tests::flat_world(85)
}

fn listen(world: SimWorld) -> (SimResource, Listener) {
    (sim_with(world, crate::FogPov::ObserverAll), Listener::new(stand_in(), (0.0, 0.0)))
}

fn blast(world: &mut SimWorld, x: f32, z: f32, radius: f32) {
    world.explosions.push(ExplosionEvent { x, z, radius, remaining_secs: 0.65 });
}

/// The close parts lead near the camera and the distant boom takes over, with no gap where a
/// barrage goes quiet between them.
#[test]
fn m85_a_burst_turns_into_its_distant_boom_without_going_quiet() {
    for m in Munition::ALL {
        let b = burst_sound(m);
        assert_eq!(burst_gains(&b, 0.0).1, 0.0, "{m:?}: no distant boom at the camera");
        let mut last = f32::MAX;
        for d in 0..=240 {
            let (close, distant) = burst_gains(&b, d as f32);
            assert!(close <= last + 1.0e-5, "{m:?}: louder at {d} m");
            last = close;
            assert!((0.0..=1.0).contains(&close) && (0.0..=1.0).contains(&distant));
        }
        if b.range == SoundRange::Far {
            let (close, distant) = burst_gains(&b, 120.0);
            assert!(distant > close, "{m:?}: at 120 m the boom leads ({close} / {distant})");
            for d in 0..=130 {
                let (close, distant) = burst_gains(&b, d as f32);
                assert!(close + distant > 0.12, "{m:?}: silent at {d} m");
            }
        }
    }
}

/// Blasts of one tick each sound; a storm of them is capped, not smeared.
#[test]
fn m85_every_blast_of_a_ripple_is_heard_and_a_storm_is_capped() {
    let (mut sim, mut l) = listen(flat());
    l.hear(&sim, SIM_DT);
    // Four rounds down in one tick at the camera: the old rule played one.
    sim.world.tick += 1;
    for k in 0..3 {
        blast(&mut sim.world, k as f32 * 6.0, 0.0, 3.0);
    }
    l.clock += 1.0;
    l.hear(&sim, SIM_DT);
    let bodies = l.times_of("GrenadeBody").len();
    assert_eq!(bodies, 3, "{:?}", l.heard);
    // The same blasts, still fading in the list, are not heard again.
    l.hear(&sim, SIM_DT);
    assert_eq!(l.times_of("GrenadeBody").len(), 3);
    // Forty a tick for a second: no more than the allowance and the refill.
    let before = l.heard.len();
    for t in 0..8 {
        sim.world.tick += 1;
        sim.world.explosions.clear();
        for k in 0..40 {
            blast(&mut sim.world, k as f32, t as f32, 3.0);
        }
        l.hear(&sim, SIM_DT);
    }
    let storm = l.heard[before..].iter().filter(|h| h.from == "GrenadeBody").count();
    assert!((6..=15).contains(&storm), "{storm} bursts in a second");
}

fn mortar_round(id: u32, fuse: f32, squad: Option<u32>) -> ActiveGrenade {
    ActiveGrenade {
        id,
        owner_team: 0,
        start_x: -20.0,
        start_z: 0.0,
        target_x: 25.0,
        target_z: 0.0,
        fuse_total: fuse,
        fuse_remaining: fuse,
        payload: GrenadePayload::Shell { radius_dm: 40, damage: 80 },
        source_player: 0,
        source_name: "Mortar Team".into(),
        source_role: SquadRole::Mortar,
        source_mortar: true,
        source_squad: squad,
    }
}

/// Run the fuses of hand-made rounds down with no sim behind them.
fn burn(sim: &mut SimResource, l: &mut Listener, secs: f32) {
    for _ in 0..(secs / SIM_DT).ceil() as u32 {
        for g in &mut sim.world.grenades {
            g.fuse_remaining -= SIM_DT;
        }
        sim.world.grenades.retain(|g| g.fuse_remaining > 1.0e-4);
        l.hear(sim, SIM_DT);
    }
}

/// Rounds queued by one order leave one after another, and are heard so.
#[test]
fn m85_rounds_queued_by_one_order_are_heard_leaving_one_by_one() {
    let mut w = flat();
    let id = w.spawn_squad(0, SquadRole::Mortar).unwrap();
    // The older ground barrage: every bomb queued at the order, their fuses staggered.
    w.grenades = (0..4).map(|k| mortar_round(900 + k, 2.0 + k as f32 * 1.5, Some(id))).collect();
    let (mut sim, mut l) = listen(w);
    l.hear(&sim, SIM_DT);
    burn(&mut sim, &mut l, 8.0);
    let tubes: Vec<f32> = l
        .heard
        .iter()
        .filter(|h| h.from.contains("Mortar") && !h.from.contains("Incoming"))
        .map(|h| h.at)
        .collect();
    assert_eq!(tubes.len(), 4, "{:?}", l.heard);
    for pair in tubes.windows(2) {
        assert!((1.2..=1.8).contains(&(pair[1] - pair[0])), "one every 1.5 s: {tubes:?}");
    }
    // Each whines in just before it lands.
    let whines = l.times_of("MortarIncoming");
    assert_eq!(whines.len(), 4, "{:?}", l.heard);
    for (k, at) in whines.iter().enumerate() {
        let lands = SIM_DT + 2.0 + k as f32 * 1.5;
        let lead = lands - at;
        assert!((0.8..=INCOMING_WHISTLE_LEAD_SECS + SIM_DT + 0.01).contains(&lead), "whine {lead} s before it lands");
    }
}

/// A Katyusha's rockets had no launch at all: a barrage makes no shot event.
#[test]
fn m85_every_rocket_of_a_ripple_is_heard_off_its_rail() {
    let mut w = flat();
    let id = w.spawn_squad(0, SquadRole::RocketArtillery).unwrap();
    let (mut sim, mut l) = listen(w);
    // One off the rails every quarter second, as the sim's barrage fires them.
    for k in 0..8 {
        sim.world.grenades.push(ActiveGrenade {
            source_name: "BM-13 Katyusha".into(),
            source_role: SquadRole::RocketArtillery,
            source_mortar: false,
            target_x: 60.0,
            payload: GrenadePayload::Shell { radius_dm: 60, damage: 80 },
            ..mortar_round(700 + k, 1.6, Some(id))
        });
        burn(&mut sim, &mut l, 0.25);
    }
    let launches = l.times_of("RocketLaunch");
    assert_eq!(launches.len(), 8, "{launches:?}");
    for pair in launches.windows(2) {
        assert!((pair[1] - pair[0] - 0.25).abs() < 0.01, "{launches:?}");
    }
}

/// The Sturmtiger has a launch of its own in the install.
#[test]
fn m85_the_sturmtiger_fires_with_its_own_blast() {
    let mut w = flat();
    let id = w.spawn_squad(0, SquadRole::RocketArtillery).unwrap();
    w.grenades = vec![ActiveGrenade {
        source_name: "Sturmtiger".into(),
        source_role: SquadRole::RocketArtillery,
        source_mortar: false,
        payload: GrenadePayload::Shell { radius_dm: 80, damage: 320 },
        ..mortar_round(77, 1.2, Some(id))
    }];
    let (sim, mut l) = listen(w);
    l.hear(&sim, SIM_DT);
    assert_eq!(l.times_of("Weapon(Mortar380Sturmtiger)").len(), 1, "{:?}", l.heard);
}

/// The guns beyond the map: a report for each shell, then its shriek, then the burst.
#[test]
fn m85_offmap_guns_report_shell_by_shell_before_each_lands() {
    let mut w = flat();
    w.grenades = (0..5)
        .map(|k| ActiveGrenade {
            start_x: 5.0,
            source_name: "Railway Artillery".into(),
            source_role: SquadRole::LineInfantry,
            payload: GrenadePayload::Shell { radius_dm: 150, damage: 400 },
            ..mortar_round(500 + k, 6.0 + k as f32 * 1.0, None)
        })
        .collect();
    let (mut sim, mut l) = listen(w);
    l.hear(&sim, SIM_DT);
    burn(&mut sim, &mut l, 11.0);
    let guns = l.times_of("Scape(RailwayBoom)");
    let rush = l.times_of("RailwayIncoming");
    assert_eq!((guns.len(), rush.len()), (5, 5), "{:?}", l.heard);
    for k in 0..5 {
        let lands = SIM_DT + 6.0 + k as f32;
        assert!((lands - guns[k] - OFFMAP_REPORT_LEAD_SECS).abs() <= SIM_DT + 0.01, "gun {k}: {} s ahead", lands - guns[k]);
        assert!(rush[k] < lands && rush[k] <= guns[k] + 0.2, "the rush is heard before it lands");
    }
}

/// The le.IG 18, the pack howitzer and the tanks that lob smoke fire with their own guns;
/// they all thumped like a Soviet 120 mm mortar.
#[test]
fn m85_light_howitzers_and_tank_smoke_leave_their_own_guns() {
    let cases = [
        ("le_ig_18_75mm_barrage_mp", "le_ig_18_inf_support_gun_squad_mp", Tube::Gun(WeaponSound::Gun75LeIg)),
        ("m1_75mm_pack_howitzer_mp", "m1_75mm_pack_howitzer_squad_mp", Tube::Gun(WeaponSound::Gun57Pack)),
        ("m8a1_hmc_75mm_mp", "m8a1_hmc_squad_mp", Tube::Gun(WeaponSound::Gun75Scott)),
        ("stug_iii_e_75mm_mp", "stug_iii_e_commander_squad_mp", Tube::Gun(WeaponSound::Gun75Stug)),
        ("grw34_81mm_mortar_mp", "mortar_team_81mm_mp", Tube::Mortar(WeaponSound::MortarGrw34)),
        ("pm41_82mm_mortar_mp", "pm-82_41_mortar_squad_mp", Tube::Mortar(WeaponSound::Mortar82)),
    ];
    for (stem, squad, want) in cases {
        let mut w = flat();
        let id = w.spawn_squad(0, SquadRole::Mortar).unwrap();
        let sq = w.squads.get_mut(&id).unwrap();
        sq.weapon.weapon_stem = stem.into();
        sq.retail_squad = squad.into();
        assert_eq!(tube_of(&w, &mortar_round(1, 3.0, Some(id)), Faction::Wehrmacht), want, "{squad}");
    }
    // A Sherman's smoke comes out of the 2-inch mortar in its roof, its shells from its gun.
    let mut w = flat();
    let id = w.spawn_squad(0, SquadRole::LightTank).unwrap();
    let sq = w.squads.get_mut(&id).unwrap();
    sq.weapon.weapon_stem = "m4a3_75mm_sherman_mp".into();
    sq.retail_squad = "m4a3_sherman_squad_mp".into();
    let smoke = ActiveGrenade { id: STAND_IN_ROUND, ..mortar_round(1, 3.0, Some(id)) };
    assert_eq!(tube_of(&w, &smoke, Faction::UsForces), Tube::SmokeMortar);
    assert_eq!(tube_of(&w, &mortar_round(1, 3.0, Some(id)), Faction::UsForces), Tube::Gun(WeaponSound::Gun75Sherman));
}

fn kit_impact(squad_id: u32, x: f32, secs: f32, archetype: poz2_sim::AbilityArchetype) -> KitImpact {
    KitImpact { x, z: 0.0, secs, team: 0, owner: 0, archetype, squad_id }
}

/// A flare pistol pops; nothing shrieks down after it, and its light sends for no plane.
#[test]
fn m85_a_flare_is_fired_and_burns_without_a_gun_or_a_plane() {
    use poz2_sim::AbilityArchetype as A;
    let mut w = flat();
    let id = w.spawn_squad(0, SquadRole::EliteInfantry).unwrap();
    w.m23.impacts.push(kit_impact(id, 30.0, 2.0, A::BarrageFlare));
    let (mut sim, mut l) = listen(w);
    l.hear(&sim, SIM_DT);
    assert_eq!(l.times_of("Scape(FlareLaunch)").len(), 1, "{:?}", l.heard);
    // It opens: the sim swaps the shell for the light it throws.
    sim.world.m23.impacts.clear();
    sim.world.recon_reveals.push(poz2_sim::ReconReveal { team: 0, x: 30.0, z: 0.0, radius: 35.0, remaining_secs: 20.0 });
    l.hear(&sim, SIM_DT);
    assert_eq!(l.times_of("Scape(FlareBurn)").len(), 1, "{:?}", l.heard);
    for _ in 0..20 {
        l.hear(&sim, SIM_DT);
    }
    let wrong: Vec<_> = l
        .heard
        .iter()
        .filter(|h| h.from.contains("Flyby") || h.from.contains("Incoming") || h.from.contains("OffmapBoom"))
        .collect();
    assert!(wrong.is_empty(), "{wrong:?}");
    // A commander's flight over the same ground is one, and is heard as it comes.
    sim.world.recon_reveals.push(poz2_sim::ReconReveal { team: 0, x: 0.0, z: 5.0, radius: 50.0, remaining_secs: 20.0 });
    for tick in 0..20 {
        l.hear(&sim, SIM_DT);
        let engines = l.heard.iter().filter(|h| h.from.contains("Flyby")).count();
        assert_eq!(engines, usize::from(tick as f32 * SIM_DT >= 2.0), "{} s: {:?}", tick as f32 * SIM_DT, l.heard);
        sim.world.recon_reveals.last_mut().unwrap().remaining_secs -= SIM_DT;
    }
}

/// Propaganda was silent and unseen: enemy infantry broke for no reason anyone could tell.
#[test]
fn m85_propaganda_shells_are_heard_from_the_guns_to_the_leaflets() {
    let mut w = flat();
    w.m72.acts = (0..3)
        .map(|k| poz2_sim::abilities::ability_orders::DelayedAct {
            act: poz2_sim::abilities::ability_orders::Act::Propaganda { first: k == 0 },
            owner: 0,
            team: 0,
            x: 10.0 + k as f32 * 7.0,
            z: 4.0,
            secs: 4.0 + k as f32 * 2.8,
            by: None,
        })
        .collect();
    let (mut sim, mut l) = listen(w);
    l.hear(&sim, SIM_DT);
    for _ in 0..(11.0 / SIM_DT) as u32 {
        for a in &mut sim.world.m72.acts {
            a.secs -= SIM_DT;
        }
        sim.world.m72.acts.retain(|a| a.secs > 1.0e-4);
        l.hear(&sim, SIM_DT);
    }
    let (guns, shrieks, bursts) = (l.times_of("Scape(OffmapBoom)"), l.times_of("ArtilleryIncoming"), l.times_of("Leaflets"));
    assert_eq!((guns.len(), shrieks.len(), bursts.len()), (3, 3, 3), "{:?}", l.heard);
    for k in 0..3 {
        assert!(guns[k] < shrieks[k] && shrieks[k] < bursts[k], "{:?}", l.heard);
        let lands = SIM_DT + 4.0 + k as f32 * 2.8;
        assert!((bursts[k] - lands).abs() <= SIM_DT + 0.01, "opens at {} s, due {lands} s", bursts[k]);
    }
}

/// #54: a called-in phosphorus shell is heard bursting where it lands, and a smoke shell, which
/// flies as plain artillery, does not sound like high explosive.
#[test]
fn called_in_phosphorus_is_heard_landing_and_smoke_is_not() {
    use poz2_sim::commanders::offmap_screens::{OffmapScreen, PendingScreenShell};
    for (kind, bursts) in [(OffmapScreen::WhitePhosphorus, 1), (OffmapScreen::Smoke, 0)] {
        let mut w = flat();
        w.m50.pending_screens.push(PendingScreenShell {
            x: 10.0,
            z: 4.0,
            secs: 4.0,
            kind,
            team: 0,
            player: 0,
            source_name: String::new(),
        });
        let (mut sim, mut l) = listen(w);
        l.hear(&sim, SIM_DT);
        l.sit_through(&mut sim, 5.0);
        let heard = l.times_of("Phosphorus");
        assert_eq!(heard.len(), bursts, "{kind:?}: {:?}", l.heard);
        assert!(heard.iter().all(|t| (t - 4.0).abs() < 0.5), "{heard:?}");
        assert!(l.heard.iter().all(|h| !h.from.contains("Explosion")), "{kind:?}: {:?}", l.heard);
    }
}

/// #54: a mortar pit's shells are heard coming down. A phosphorus one has no blast, so its burst
/// is played as it lands; a high-explosive one bursts with its blast alone, and what is still in
/// the tube is not heard.
#[test]
fn pit_rounds_are_heard_coming_down() {
    use crate::british_emplacement_tests::{emplacement, grant_improved_fortification};
    use poz2_sim::construction::emplacement_abilities::EmplacementAbility as E;
    for (ability, bursts) in [(E::MortarPhosphorusBarrage, 4), (E::MortarSmokeBarrage, 0), (E::MortarBarrage, 0)] {
        let mut w = flat();
        w.squads.clear();
        w.players[0].resources.munitions = 500.0;
        grant_improved_fortification(&mut w);
        let pit = emplacement(&mut w, poz2_sim::FieldDefenseKind::MortarPit, -60.0, 0.0);
        w.apply_commands(
            0,
            &[
                poz2_sim::SimCommand::ToggleEmplacementHoldFire { defense_id: pit },
                poz2_sim::SimCommand::EmplacementAbility { defense_id: pit, ability, x: 0.0, z: 0.0 },
            ],
        );
        let (mut sim, mut l) = listen(w);
        l.hear(&sim, SIM_DT);
        // When each shell comes down, by its landing point.
        let mut lands: std::collections::BTreeMap<(u32, u32), f32> = std::collections::BTreeMap::new();
        for _ in 0..(40.0 / SIM_DT) as u32 {
            sim.world.step();
            l.hear(&sim, SIM_DT);
            for r in sim.world.emplacement_rounds_in_flight() {
                lands.insert((r.at.0.to_bits(), r.at.1.to_bits()), l.clock + r.secs_left);
            }
        }
        let mut lands: Vec<f32> = lands.into_values().collect();
        lands.sort_by(f32::total_cmp);
        assert!(lands.len() >= 3, "{ability:?}: {lands:?}");
        let whines = l.times_of("MortarIncoming");
        assert_eq!(whines.len(), lands.len(), "{ability:?}: a whine for each shell: {:?}", l.heard);
        for (whine, land) in whines.iter().zip(&lands) {
            let lead = land - whine;
            assert!(lead > 0.0 && lead <= INCOMING_WHISTLE_LEAD_SECS + 0.01, "{ability:?}: {lead} s ahead");
        }
        let heard = l.times_of("Phosphorus");
        assert_eq!(heard.len(), bursts, "{ability:?}: {:?}", l.heard);
        // A bomb's own blast, once for each of the barrage's three.
        let bombs = if ability == E::MortarBarrage { 3 } else { 0 };
        assert_eq!(l.times_of("MediumBlast").len(), bombs, "{ability:?}: {:?}", l.heard);
        assert!(heard.iter().zip(&lands).all(|(h, land)| (h - land).abs() <= 2.0 * SIM_DT + 0.01), "{heard:?} {lands:?}");
    }
}

/// Unmuting, or skipping ahead, in the middle of a pit's barrage plays nothing back.
#[test]
fn a_pit_barrage_missed_is_not_heard_later() {
    use crate::british_emplacement_tests::{emplacement, grant_improved_fortification};
    use poz2_sim::construction::emplacement_abilities::EmplacementAbility as E;
    let mut w = flat();
    w.squads.clear();
    w.players[0].resources.munitions = 500.0;
    grant_improved_fortification(&mut w);
    let pit = emplacement(&mut w, poz2_sim::FieldDefenseKind::MortarPit, -60.0, 0.0);
    let ability = E::MortarPhosphorusBarrage;
    w.apply_commands(0, &[poz2_sim::SimCommand::EmplacementAbility { defense_id: pit, ability, x: 0.0, z: 0.0 }]);
    let left = |w: &SimWorld| w.emplacement_rounds_in_flight().map(|r| r.secs_left).fold(f32::MAX, f32::min);
    while left(&w) > LANDED_WITHIN_SECS + 1.0 {
        w.step();
    }
    let (mut sim, mut l) = listen(w);
    // Skipped over with seconds still to fly.
    l.hear(&sim, SIM_DT);
    let flying = sim.world.clone();
    for _ in 0..(20.0 / SIM_DT) as u32 {
        sim.world.step();
    }
    l.hear(&sim, SIM_DT);
    assert!(l.times_of("Phosphorus").is_empty(), "{:?}", l.heard);
    // Muted until just before it lands: its whine is over.
    sim.world = flying;
    while left(&sim.world) > 0.3 {
        sim.world.step();
    }
    let (sim, mut l) = listen(sim.world);
    l.learn(&sim);
    l.hear(&sim, SIM_DT);
    assert!(l.heard.is_empty(), "{:?}", l.heard);
}

/// Skipping over a barrage in a replay does not set all its shells off at once.
#[test]
fn phosphorus_skipped_over_is_not_heard_landing() {
    use poz2_sim::commanders::offmap_screens::{OffmapScreen, PendingScreenShell};
    let mut w = flat();
    w.m50.pending_screens.push(PendingScreenShell {
        x: 10.0,
        z: 4.0,
        secs: 9.0,
        kind: OffmapScreen::WhitePhosphorus,
        team: 0,
        player: 0,
        source_name: String::new(),
    });
    let (mut sim, mut l) = listen(w);
    l.hear(&sim, SIM_DT);
    sim.world.m50.pending_screens.clear();
    l.hear(&sim, SIM_DT);
    assert!(l.times_of("Phosphorus").is_empty(), "{:?}", l.heard);
}

/// A patrol is heard coming in, not from the moment it is overhead, and a bomber's stick is
/// heard falling before it hits.
#[test]
fn m85_a_patrol_is_heard_coming_and_its_bombs_falling() {
    let mut flown = 0;
    for plan in poz2_sim::commanders::commander_cards::AIR_PLANS {
        // Hold the Line!'s Typhoons come by themselves, not from a card of their own.
        let Some(row) = poz2_sim::RETAIL_DOCTRINE_ABILITIES
            .iter()
            .find(|r| r.rgd_path.ends_with(&format!("/{}.rgd", plan.key)))
        else {
            continue;
        };
        flown += 1;
        let mut w = flat();
        w.step();
        w.execute_doctrine(0, row, 0.0, 0.0);
        assert_eq!(w.m57.loiters.len(), 1, "{}", plan.key);
        let first = plan.sorties.iter().map(|s| s.arrive).fold(f32::MAX, f32::min);
        // Its first plane opens fire as it arrives, and is over its target some seconds later.
        let patrol = &w.m57.loiters[0];
        let (over, kind) = (0..patrol.planes.len())
            .map(|k| (patrol.planes[k].arrive_secs + crate::aircraft_flight::secs_to_target(patrol, k), battle_fx::patrol_aircraft(patrol, k)))
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .unwrap();
        let (mut sim, mut l) = listen(w);
        l.sit_through(&mut sim, over + 1.0);
        let engines: Vec<(f32, f32)> = l.heard.iter().filter(|h| h.from.contains("Flyby")).map(|h| (h.at, h.gain)).collect();
        assert!(!engines.is_empty(), "{}: no engine: {:?}", plan.key, l.heard);
        let lead = first - engines[0].0;
        let want = if engines[0].0 <= SIM_DT + 0.01 { 0.0 } else { 2.5 };
        assert!(lead >= want, "{}: the engine starts {lead} s before it arrives", plan.key);
        // Far off at first (the bombers have a scout ahead of them), and loud as it comes over.
        let peak = if plane_of(kind) == PlaneKind::Transport { TRANSPORT_PEAK_SECS } else { PASS_PEAK_SECS };
        let on_time = |e: &(f32, f32)| e.1 > 0.5 && (e.0 + peak - over).abs() < 0.5;
        assert!(engines.iter().any(on_time), "{}: over its target at {over} s: {engines:?}", plan.key);
        assert!(engines[0].1 < 0.2 || drops_bombs(plan.key), "{}: {engines:?}", plan.key);
        let whistles = l.times_of("Scape(BombWhistle)");
        assert_eq!(!whistles.is_empty(), drops_bombs(plan.key), "{}: {:?}", plan.key, l.heard);
    }
    assert!(flown >= 8, "{flown} plans have a card");
}

/// What a plane drops or fires is never voiced as a gun beyond the map.
#[test]
fn m85_a_strike_is_heard_as_its_plane() {
    for spec in DIRECTIONAL_AIR_STRIKES {
        let mut w = flat();
        let id = w.launch_directional_strike(0, spec, spec.ability, (0.0, 0.0), 0.6);
        let s = w.active_directional_strikes().iter().find(|s| s.id == id).expect(spec.ability).clone();
        let (first, last) = (s.first_impact_secs, s.last_impact_secs);
        for (at, cue) in strike_cues(&s) {
            assert!(at >= 0.0 && at < last + 0.5, "{}: {cue:?} at {at}", spec.ability);
            match cue {
                StrikeCue::Guns { secs } => {
                    // They open some 200 m out.
                    assert!(first - at < 1.0 && first > at, "{}: guns {} s before the first round", spec.ability, first - at);
                    assert!((at + secs - last).abs() < 0.5, "{}: guns stop {} s after the last", spec.ability, at + secs - last);
                }
                StrikeCue::Whistle { secs } => assert!((at + secs - first).abs() < 1.0e-3, "{}", spec.ability),
                StrikeCue::Siren => assert!(first - at >= 7.0, "{}", spec.ability),
                StrikeCue::Coming { from } => assert!(from.length() > 150.0, "{}: heard coming at {from}", spec.ability),
                StrikeCue::Pass => {}
            }
        }
        let (mut sim, mut l) = listen(w);
        l.sit_through(&mut sim, last + 1.5);
        let gun_or_tube: Vec<_> = l
            .heard
            .iter()
            .filter(|h| {
                h.from.contains("OffmapBoom")
                    || h.from.contains("RailwayBoom")
                    || h.from == "MortarLaunch"
                    || h.from.ends_with("Incoming")
            })
            .collect();
        assert!(gun_or_tube.is_empty(), "{}: {gun_or_tube:?}", spec.ability);
        assert!(l.heard.iter().any(|h| h.from.contains("Flyby")), "{}: no engine: {:?}", spec.ability, l.heard);
        assert!(l.heard.iter().any(|h| h.at >= first - 0.01), "{}: nothing at the impacts", spec.ability);
    }
}

/// The canister of a call pops and hisses until the call is over, and under the red smoke of a
/// strike a flare is struck and burns as long.
#[test]
fn m85_the_signal_smoke_pops_hisses_and_burns() {
    let played = |bank: std::sync::Arc<LabelledBank>, flare: bool, secs: f32| {
        let mut l = Listener::new(bank, (0.0, 0.0));
        let lasts = l.play(|c, d, bank, ear| play_signal_smoke(c, d, bank, ear, (12.0, 5.0), flare, secs));
        assert!(l.heard.iter().all(|h| h.gain > 0.05), "{:?}", l.heard);
        let mut out: Vec<(String, Option<f32>)> = l.heard.into_iter().map(|h| h.from).zip(lasts).collect();
        out.sort_by(|a, b| a.0.cmp(&b.0));
        out
    };
    let label = |s: Scape| format!("{:?}", M38Key::Scape(s));
    let smoke = |secs: f32| [(label(Scape::SmokeHiss), Some(secs)), (label(Scape::SmokePop), None)];
    let flare = |secs: f32| [(label(Scape::FlareBurn), Some(secs)), (label(Scape::FlareLaunch), None)];
    assert_eq!(played(stand_in(), false, 11.0), smoke(11.0));
    assert_eq!(played(stand_in(), true, 11.0), [flare(11.0), smoke(11.0)].concat());
    assert_eq!(played(stand_in(), false, 0.5), smoke(3.2), "a canister burns for a while");
    // The installed game has a recording for each of them.
    let Some(live) = crate::ordnance_audit::live_bank() else { return };
    let red = played(live.clone(), true, 11.0);
    assert_eq!(red, [flare(11.0), smoke(11.0)].concat());
    assert!(red.iter().all(|(from, _)| live.holds_audio(from)), "{red:?}");
}

/// Unmuting in the middle of a barrage does not play back what was missed.
#[test]
fn m85_a_muted_game_catches_up_in_silence() {
    let mut w = flat();
    let id = w.spawn_squad(0, SquadRole::Mortar).unwrap();
    w.launch_directional_strike(0, &DIRECTIONAL_AIR_STRIKES[0], "strike", (0.0, 0.0), 0.0);
    w.grenades.push(mortar_round(901, 2.4, Some(id)));
    blast(&mut w, 0.0, 0.0, 6.0);
    let (sim, mut l) = listen(w);
    l.learn(&sim);
    l.hear(&sim, SIM_DT);
    assert!(l.heard.is_empty(), "{:?}", l.heard);
}

// ---------------------------------------------------------------------------------------
// Against the installed game
// ---------------------------------------------------------------------------------------

/// The retail scripts each munition's impact effect plays, read off the `.bfx` files its
/// `fx_munition_name` names.
fn retail_scripts(m: Munition) -> &'static [&'static str] {
    use Munition as M;
    const DIRT_S: &str = "explosions/explosion_materials/small_explosion_material/small_explosion_dirt";
    const DIRT_L: &str = "explosions/explosion_materials/large_explosion_material/large_explosion_dirt";
    const DIRT_A: &str = "explosions/explosion_materials/artillery_explosion_material/artillery_explosion_dirt";
    const DIRT_R: &str = "explosions/explosion_materials/rocket_explosion_material/rocket_explosion_dirt";
    const SHELL_S: &str = "impact/shell_impacts/small_shell_impacts/small_shell_impacts_dirt";
    const AUTO: &str = "impact/shell_impacts/small_shell_autocannon_impacts/shell_autocannon_impact_dirt";
    const SHELL_M: &str = "impact/shell_impacts/medium_shell_impacts/medium_shell_impacts_dirt";
    const SHELL_L: &str = "impact/shell_impacts/large_shell_impacts/large_shell_impact_dirt";
    const HE: &str = "impact/shell_impacts/he_shell_impacts";
    const WP: &str = "impact/shell_impacts/white_phosphorous_shell_impact";
    const SML: &str = "explosions/mortar/mortar_sml";
    const LRG: &str = "explosions/mortar/mortar_lrg";
    const INC: &str = "explosions/mortar/mortar_incediary";
    const ART_S: &str = "explosions/artillery/artillery_impact_small";
    const ART_M: &str = "explosions/artillery/artillery_impact_medium";
    const ART: &str = "explosions/artillery/artillery_impact";
    const ART_I: &str = "explosions/artillery/artillery_impact_incendiary";
    const RAIL: &str = "explosions/artillery/artillery_railway_impact";
    const AIR: &str = "explosions/artillery/airburst";
    const LEAF: &str = "explosions/artillery/propaganda_explosion";
    const PW: &str = "explosions/rocket/panzerwerfer_impact";
    match m {
        M::StrafeGun | M::StrafeCannon => &[AUTO],
        M::Bomblet => &[SHELL_S],
        M::Propaganda => &[LEAF],
        M::WhitePhosphorus => &[WP, SHELL_M],
        M::Mortar => &[SML, DIRT_S],
        M::MortarHeavy => &[LRG, DIRT_L],
        M::Shell75 => &[SHELL_M],
        M::Incendiary => &[INC, ART_I],
        M::LightArtillery => &[ART_S, SHELL_M],
        M::Artillery => &[ART_M, DIRT_L],
        M::HeavyArtillery => &[ART, DIRT_A],
        M::HeavyHe | M::AircraftRocket => &[SHELL_L, DIRT_L, HE],
        M::Rocket => &[PW, DIRT_L],
        M::Rocket280 => &[RAIL, DIRT_A],
        M::Rocket380 => &[RAIL, DIRT_R, DIRT_A],
        M::Bomb | M::BombHeavy => &[RAIL, DIRT_L, ART_M],
        M::Railway => &[RAIL, DIRT_A],
        M::Airburst => &[AIR],
    }
}

/// The `.smf` paths a `.bsc` names.
fn script_clips(vfs: &Vfs, script: &str) -> std::collections::BTreeSet<String> {
    let raw = vfs.read(&format!("data/sound/{script}.bsc")).unwrap_or_else(|e| panic!("{script}.bsc: {e:?}"));
    crate::audio::tests::retail_strings(&raw)
        .into_iter()
        .map(|s| format!("data/sound/wav/{}.smf", s.to_ascii_lowercase().replace('\\', "/")))
        .collect()
}

/// Every clip named here is in the install, decodes, and belongs to the retail script of a
/// munition that uses it.
#[test]
fn m85_every_burst_clip_is_in_the_retail_script_of_its_munition() {
    let Some(live) = crate::ordnance_audit::live_game() else {
        eprintln!("skip: no CoH2 install");
        return;
    };
    for clip in OrdClip::ALL {
        for p in clip.clips().0 {
            let raw = live.vfs.read(p).unwrap_or_else(|e| panic!("{clip:?}: {p}: {e:?}"));
            let wav = decode_smf(&raw).unwrap_or_else(|| panic!("{p} does not decode"));
            assert!(is_playable(&wav) && wav.len() > 4_000, "{p}: {} bytes", wav.len());
        }
    }
    let mut loose = Vec::new();
    for m in Munition::ALL {
        let mut named = std::collections::BTreeSet::new();
        for s in retail_scripts(m) {
            named.extend(script_clips(&live.vfs, s));
        }
        assert!(named.len() >= 2, "{m:?}: {named:?}");
        for (clip, _) in burst_sound(m).near {
            let own = clip.clips().0;
            if !own.is_empty() && !own.iter().any(|p| named.contains(*p)) {
                loose.push(format!("{m:?}: {clip:?}"));
            }
        }
    }
    assert!(loose.is_empty(), "not in their retail scripts: {loose:#?}");
}

/// RMS (linear) of the loudest 0.4 s of a 16-bit clip.
fn loudest(wav: &[u8]) -> f32 {
    let (mut i, mut rate, mut channels, mut data) = (12usize, 44_100usize, 1usize, &wav[..0]);
    while i + 8 <= wav.len() {
        let size = u32::from_le_bytes(wav[i + 4..i + 8].try_into().unwrap()) as usize;
        let body = &wav[i + 8..(i + 8 + size).min(wav.len())];
        match &wav[i..i + 4] {
            b"fmt " => {
                channels = usize::from(u16::from_le_bytes([body[2], body[3]])).max(1);
                rate = u32::from_le_bytes(body[4..8].try_into().unwrap()) as usize;
            }
            b"data" => data = body,
            _ => {}
        }
        i += 8 + size + (size & 1);
    }
    let pcm: Vec<f32> = data.as_chunks::<2>().0.iter().map(|b| f32::from(i16::from_le_bytes(*b)) / 32768.0).collect();
    let win = (rate * channels * 2 / 5).clamp(1, pcm.len().max(1));
    let mut best = 0.0f32;
    let mut at = 0;
    while at < pcm.len() {
        let part = &pcm[at..(at + win).min(pcm.len())];
        best = best.max((part.iter().map(|v| v * v).sum::<f32>() / win as f32).sqrt());
        at += win / 4 + 1;
    }
    best
}

/// JD: "sound right". Each step up in calibre is heard as one, measured on the clips.
#[test]
fn m85_every_burst_is_louder_than_the_calibre_below_it() {
    let Some(live) = crate::ordnance_audit::live_bank() else {
        eprintln!("skip: no CoH2 install");
        return;
    };
    let mut levels: HashMap<OrdClip, f32> = HashMap::new();
    for clip in OrdClip::ALL {
        let pool = clip_pool(&live.bank, clip);
        assert!(!pool.is_empty(), "{clip:?}: no clips loaded");
        let sum: f32 = pool.iter().map(|h| loudest(&live.assets.get(h.id()).unwrap().bytes)).sum();
        levels.insert(clip, sum / pool.len() as f32);
    }
    let db = |m: Munition| {
        let power: f32 = burst_sound(m).near.iter().map(|(c, g)| (levels[c] * g).powi(2)).sum();
        10.0 * power.log10()
    };
    use Munition as M;
    let ladders: [&[Munition]; 4] = [
        // Tubes, up to the railway gun.
        &[M::Mortar, M::MortarHeavy, M::Artillery, M::HeavyArtillery, M::Railway],
        &[M::Shell75, M::LightArtillery, M::Artillery],
        // Rockets.
        &[M::AircraftRocket, M::Rocket, M::Rocket280, M::Rocket380],
        // Aircraft.
        &[M::StrafeGun, M::StrafeCannon, M::Bomblet, M::Bomb, M::BombHeavy],
    ];
    for ladder in ladders {
        for pair in ladder.windows(2) {
            let (lo, hi) = (db(pair[0]), db(pair[1]));
            assert!(hi >= lo + 0.7, "{:?} {lo:.1} dB, {:?} {hi:.1} dB", pair[0], pair[1]);
        }
    }
    for m in Munition::ALL {
        assert!((-32.0..=-1.0).contains(&db(m)), "{m:?}: {:.1} dBFS", db(m));
    }
}
