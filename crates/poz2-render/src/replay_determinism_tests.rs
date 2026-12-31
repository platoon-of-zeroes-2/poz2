//! Issue 165: a recorded match, written to a file and read again, plays back tick for tick as it
//! was fought, whoever watches it and wherever they take it over.

use poz2_map::ScenarioMap;
use poz2_replay::scrub::Scrubber;
use poz2_sim::protocol::RETAIL_BULLETINS;
use poz2_sim::{ArmyStatsDb, MatchRules, PlayerController, ResourceRate, SimWorld};

use super::*;

/// A minute of play, in ticks.
const MINUTE: u64 = 60 * SIM_TICK_HZ as u64;

/// Everything on the field that a player sees move or change.
#[derive(Debug, PartialEq)]
struct Moment {
    hash: u64,
    squads: Vec<(SquadId, u32, u32, u32, u32)>,
    craters: usize,
    props: usize,
    ruins: usize,
}

impl Moment {
    fn of(world: &SimWorld) -> Self {
        let mut squads: Vec<_> =
            world.squads.values().map(|s| (s.id, s.x.to_bits(), s.z.to_bits(), s.facing_yaw.to_bits(), s.models)).collect();
        squads.sort_unstable();
        Self {
            hash: world.state_hash(),
            squads,
            craters: world.craters.len(),
            props: world.destroyed_props.len(),
            ruins: world.building_rubbles.len(),
        }
    }
}

/// Three bulletins `army` can carry, from the `skip`th of its list on.
fn bulletins(army: Faction, skip: usize) -> [Option<u32>; 3] {
    let mut fit = RETAIL_BULLETINS.iter().filter(|b| b.support(army).is_equippable()).skip(skip).map(|b| b.server_id);
    std::array::from_fn(|_| fit.next())
}

/// The map and the stats a launch reads.
struct Battlefield {
    path: String,
    vfs: poz2_vfs::Vfs,
    map: ScenarioMap,
    stats: ArmyStatsDb,
}

impl Battlefield {
    fn read(name: &str) -> Option<Self> {
        let vfs = crate::british_model_tests::live_vfs()?;
        let map = ScenarioMap::load_from_vfs(&vfs, name).unwrap_or_else(|e| panic!("{name}: {e}"));
        let stats = ArmyStatsDb::load_from_vfs(&vfs);
        Some(Self { path: name.into(), vfs, map, stats })
    }

    /// The bare world of a launch, before anybody's loadout.
    fn world(&self, saved: &lobby::SavedReplay) -> SimWorld {
        let rules = m41_launch_rules(Some(&saved.rules), None, None);
        let mut world = SimWorld::from_map_with_rules(self.map.clone(), self.stats.clone(), &saved.setup.to_setup(), &rules);
        world.enrich_world_buildings_from_vfs(&self.vfs);
        world.set_computer_players(saved.computer_players.iter().copied());
        world
    }
}

/// Fight `ticks` of a match with the computer in every seat, as a launch and `step_simulation`
/// do, and record it.
fn fight(field: &Battlefield, per_side: usize, ticks: u64) -> (lobby::SavedReplay, Vec<Moment>) {
    let armies = [Faction::Soviet, Faction::Wehrmacht, Faction::UsForces, Faction::Okw, Faction::British];
    let players: Vec<(u8, Faction)> = (0..per_side)
        .map(|i| (0, [armies[0], armies[2], armies[4]][i % 3]))
        .chain((0..per_side).map(|i| (1, [armies[1], armies[3]][i % 2])))
        .collect();
    let mut saved = lobby::SavedReplay {
        version: lobby::REPLAY_FORMAT_VERSION,
        name: String::new(),
        is_autosave: true,
        timestamp_unix: 1,
        map_path: field.path.clone(),
        map_name: String::new(),
        setup: poz2_replay::oc2rec::ReplaySetup { seed: 165, players: players.clone() },
        build: poz2_version::wire_version(),
        player_names: Vec::new(),
        winner: None,
        local_player_id: 0,
        total_ticks: ticks,
        commands: Vec::new(),
        player_loadouts: Vec::new(),
        rules: MatchRules { resource_rate: ResourceRate::High, ..MatchRules::default() },
        computer_players: (1..players.len() as u8).collect(),
    };
    let mut world = field.world(&saved);
    for (pid, (_, army)) in players.iter().enumerate().skip(1) {
        world.set_player_retail_bulletins(pid as u8, bulletins(*army, pid));
    }
    let own = lobby::LaunchMatchRequest {
        local_retail_bulletins: bulletins(players[0].1, 2),
        ..replay_launch_request(&saved, &LobbyState::new(Vec::new(), &saved.map_path, false))
    };
    apply_local_loadout(&mut world, 0, &own);
    saved.player_loadouts = replay_player_loadouts(&world);

    let mut tape = ReplayTape::new();
    tape.begin();
    let mut give = |world: &mut SimWorld, pid: u8, orders: &[SimCommand]| {
        tape.record(world.tick, pid, orders);
        world.apply_commands(pid, orders);
    };
    give(&mut world, 0, &[session_loadout::retail_loadout_command(&own)]);
    let mut ais: Vec<TacticalAiController> = (0..players.len() as u8)
        .map(|pid| {
            launch_ai_controller(pid, 0.9, None, Some(AiLevel::new(10))).with_map_cover(
                field.map.cover.clone(),
                field.map.info.playable_width,
                field.map.info.playable_height,
            )
        })
        .collect();
    let mut moments = vec![];
    for _ in 0..ticks {
        for (pid, ai) in ais.iter_mut().enumerate() {
            let orders = ai.decide(&world.observe(pid as u8));
            if !orders.is_empty() {
                give(&mut world, pid as u8, &orders);
            }
        }
        // As the playback sees it: the orders of a tick belong to its step.
        world.step();
        moments.push(Moment::of(&world));
    }
    assert!(world.winner_team.is_none(), "a match that is still on");
    saved.commands = tape.finish();
    (saved, moments)
}

/// Squads the orders of `saved` name that are not there when the order comes.
fn orphans(saved: &lobby::SavedReplay, from: &mut usize, world: &SimWorld) -> usize {
    let mut lost = 0;
    while let Some((tick, _, order)) = saved.commands.get(*from).filter(|c| c.0 <= world.tick) {
        let json = serde_json::to_value(order).unwrap();
        let named = json.as_object().and_then(|o| o.values().next()).and_then(|v| v.get("squad_ids")).and_then(|v| v.as_array());
        lost += named.into_iter().flatten().filter_map(|id| id.as_u64()).filter(|id| !world.squads.contains_key(&(*id as SquadId))).count();
        assert_eq!(*tick, world.tick, "an order that was skipped");
        *from += 1;
    }
    lost
}

fn plays_back(name: &str, per_side: usize, ticks: u64) {
    let Some(field) = Battlefield::read(name) else { return };
    let began = std::time::Instant::now();
    let (fought, moments) = fight(&field, per_side, ticks);
    let end = moments.last().unwrap();
    println!(
        "{name}: {ticks} ticks, {} orders, {} squads, {} craters, {} props, {} ruins, fought in {:.1?}",
        fought.commands.len(),
        end.squads.len(),
        end.craters,
        end.props,
        end.ruins,
        began.elapsed(),
    );
    let mut kinds = std::collections::BTreeMap::<String, usize>::new();
    for (.., order) in &fought.commands {
        let name = format!("{order:?}");
        *kinds.entry(name.split([' ', '{', '(']).next().unwrap_or_default().into()).or_default() += 1;
    }
    println!("{kinds:?}");
    assert!(fought.commands.len() > 200 && end.craters > 0 && end.props > 0, "too quiet to prove anything");
    assert!(moments[0].squads.len() < end.squads.len(), "nobody was called up");

    // Through a file, as the player's own replays go.
    let dir = std::env::temp_dir().join(format!("poz2-determinism-{per_side}-{}", std::process::id()));
    let file = lobby::save_autosave_replay_in(&dir, &fought, &known_stats_hash(&field.stats)).unwrap();
    let saved = lobby::load_saved_replay(&file).unwrap();
    assert_eq!(poz2_replay::oc2rec::read_stats_hash(&file), known_stats_hash(&field.stats));
    std::fs::remove_dir_all(&dir).unwrap();

    let mut start = field.world(&saved);
    apply_replay_loadouts(&mut start, saved.local_player_id, &saved.player_loadouts);

    // Watched, at one tick a frame.
    let watch = || {
        let mut state = lobby::ReplayPlaybackState::default();
        state.start(saved.clone());
        let mut snapshots = ReplaySnapshotCache::default();
        snapshots.reset(&start);
        let mut sim = crate::m21_render_clarity_tests::sim_with(start.clone(), FogPov::ObserverAll);
        sim.paused = false;
        let mut interp = SimPoseInterpolation::default();
        let mut order = 0;
        for want in &moments {
            assert_eq!(orphans(&saved, &mut order, &sim.world), 0, "tick {}", sim.world.tick);
            drive_replay_playback(SIM_DT, &mut sim, &mut state, &mut snapshots, &mut interp);
            assert_eq!(&Moment::of(&sim.world), want, "watched, at tick {}", sim.world.tick);
        }
        assert_eq!((sim.world.tick, state.next_cmd_idx), (ticks, saved.commands.len()), "every order was given");
        // Back, and on again, over the keyframes.
        for tick in [ticks / 3, ticks * 3 / 4, 1, ticks / 2] {
            assert!(seek_replay_to_tick(&mut sim.world, &mut state, &mut snapshots, tick));
            assert_eq!(&Moment::of(&sim.world), &moments[tick as usize - 1], "sought to {tick}");
        }
    };
    // Taken over in the middle, the match goes on from exactly there.
    let resume = || {
        let mut scrubber = Scrubber::new(start.clone(), saved.commands.clone(), saved.total_ticks).unwrap();
        for tick in [ticks / 2, ticks / 4, ticks * 5 / 6] {
            let point = scrubber.resume_at(tick);
            assert_eq!(point.tick, tick);
            assert_eq!(&Moment::of(&point.world), &moments[tick as usize - 1], "taken over at {tick}");
            assert_eq!(point.played.len() + point.discarded, saved.commands.len());
        }
        let point = scrubber.resume_at(ticks / 2);
        let (mut world, mut next) = (point.world, point.played.len());
        for want in &moments[(ticks / 2) as usize..] {
            replay_step_once(&mut world, &saved.commands, &mut next);
            assert_eq!(&Moment::of(&world), want, "played on, at tick {}", world.tick);
        }
    };
    std::thread::scope(|s| {
        s.spawn(watch);
        s.spawn(resume);
    });

}

#[test]
fn live_a_four_on_four_plays_back_tick_for_tick() {
    plays_back("8p_port_of_hamburg", 4, 3 * MINUTE);
}

#[test]
fn live_a_duel_plays_back_tick_for_tick() {
    plays_back("(2-4)_langres/langres", 1, 6 * MINUTE);
}

/// What went wrong in issue 165: the bulletins of whoever watches stay on the squads a match
/// starts with, though the recorded ones are equipped after them. So nobody's may be equipped
/// before the recorded ones ([`replay_launch_request`] brings none).
#[test]
fn live_a_viewers_bulletins_would_stay_on_a_replays_squads() {
    let Some(field) = Battlefield::read("(2-4)_langres/langres") else { return };
    let players = vec![(0, Faction::Soviet), (1, Faction::Wehrmacht)];
    let setup = poz2_replay::oc2rec::ReplaySetup { seed: 165, players };
    let bare = SimWorld::from_map_with_rules(field.map, field.stats, &setup.to_setup(), &MatchRules::default());
    let recorded: Vec<lobby::PlayerLoadout> = replay_player_loadouts(&bare);
    let equipped = |viewers: Option<u32>| {
        let mut world = bare.clone();
        if let Some(id) = viewers {
            world.set_player_retail_bulletins(0, [Some(id), None, None]);
        }
        apply_replay_loadouts(&mut world, 0, &recorded);
        serde_json::to_string(&world.squads).unwrap()
    };
    let clean = equipped(None);
    assert_eq!(clean, serde_json::to_string(&bare.squads).unwrap());
    let stay = RETAIL_BULLETINS.iter().filter(|b| b.support(Faction::Soviet).is_equippable()).filter(|b| equipped(Some(b.server_id)) != clean);
    assert!(stay.count() > 0, "then a viewer's bulletins would do no harm");
}
