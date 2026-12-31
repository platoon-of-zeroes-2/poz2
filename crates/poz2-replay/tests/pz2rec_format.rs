//! Milestone 86: `.oc2rec` files and moving through a recorded match.

use std::sync::OnceLock;

use poz2_map::{CoverGrid, Heightfield, MapPoint, ScenarioInfo, ScenarioMap};
use poz2_replay::oc2rec::{
    MAX_REPLAY_TICKS, OC2REC_VERSION, Oc2RecError, Oc2Replay, ReplaySetup, recover,
};
use poz2_replay::scrub::Scrubber;
use poz2_sim::ai::TacticalAiController;
use poz2_sim::{
    ArmyStatsDb, Faction, MatchRules, MatchSetup, PlayerController, SIM_TICK_HZ, SimCommand,
    SimWorld,
};

const TICKS: u64 = 640;

fn tiny_2v2_map() -> ScenarioMap {
    let pt = |x: f32, y: f32, owner_id: i32, ebp: &str| MapPoint {
        x,
        y,
        owner_id,
        ebp_name: ebp.into(),
    };
    ScenarioMap {
        vfs_base: "replay-test".into(),
        info: ScenarioInfo {
            scenario_name: "replay-test".into(),
            max_players: 4,
            playable_width: 256.0,
            playable_height: 256.0,
            points: vec![
                pt(-90.0, -40.0, 0, "starting_position"),
                pt(-90.0, 40.0, 1, "starting_position"),
                pt(90.0, -40.0, 2, "starting_position"),
                pt(90.0, 40.0, 3, "starting_position"),
                pt(0.0, -50.0, -1, "victory_point"),
                pt(0.0, 0.0, -1, "victory_point"),
                pt(0.0, 50.0, -1, "victory_point"),
                pt(-40.0, 0.0, -1, "strategic_point"),
                pt(40.0, 0.0, -1, "strategic_point"),
            ],
        },
        heightfield: Heightfield {
            width: 2,
            height: 2,
            cell_size: 256.0,
            heights: vec![0.0; 4],
            min_height: 0.0,
            max_height: 0.0,
        },
        impass: None,
        territory: None,
        cover: CoverGrid {
            width: 64,
            height: 64,
            cells: vec![0; 64 * 64],
            objects: Vec::new(),
        },
        placed_entities: Vec::new(),
        terrain_layers: Vec::new(),
        terrain_decals: Vec::new(),
        terrain_splines: Vec::new(),
    }
}

/// An AI match and the live world's state hash at the start of every tick.
struct Recorded {
    replay: Oc2Replay,
    hashes: Vec<u64>,
}

fn recorded() -> &'static Recorded {
    static MATCH: OnceLock<Recorded> = OnceLock::new();
    MATCH.get_or_init(|| {
        let setup = MatchSetup {
            seed: 86,
            players: vec![
                (0, Faction::UsForces),
                (0, Faction::Soviet),
                (1, Faction::Wehrmacht),
                (1, Faction::Okw),
            ],
        };
        let mut replay = Oc2Replay {
            version: OC2REC_VERSION,
            name: "Sturm \"auf\" Köln \\ 2v2, ]}".into(),
            is_autosave: true,
            timestamp_unix: 1_798_000_000,
            map_path: "data:scenarios\\mp\\replay-test".into(),
            map_name: "replay-test".into(),
            setup: ReplaySetup::from(&setup),
            local_player_id: 2,
            total_ticks: TICKS,
            build: "0.86.0+abc1234".into(),
            player_names: vec!["Ana".into(), "Bjørn".into(), "陈".into(), "D, {[\"".into()],
            winner: Some(1),
            player_loadouts: vec![(1, [Some(7), None, Some(9)], [None, Some(4), None])],
            rules: MatchRules {
                allow_resource_transfer: true,
                resource_transfer_tax_pct: 12,
                ..MatchRules::default()
            },
            computer_players: vec![0, 1, 3],
            commands: Vec::new(),
        };
        let mut world = start_world(&replay);
        let mut ais: Vec<_> = (0..4)
            .map(|i| TacticalAiController::new(format!("ai{i}"), 0.6))
            .collect();
        let mut hashes = vec![world.state_hash()];
        for _ in 0..TICKS {
            if world.tick.is_multiple_of(4) {
                let given: Vec<_> = ais
                    .iter_mut()
                    .enumerate()
                    .map(|(pid, ai)| (pid as u8, ai.decide(&world.observe(pid as u8))))
                    .collect();
                for (pid, cmds) in given {
                    world.apply_commands(pid, &cmds);
                    let tick = world.tick;
                    replay
                        .commands
                        .extend(cmds.into_iter().map(|c| (tick, pid, c)));
                }
            }
            world.step();
            hashes.push(world.state_hash());
        }
        assert!(world.winner_team.is_none(), "the test match must not end early");
        assert!(replay.commands.len() > 30, "the AIs played");
        Recorded { replay, hashes }
    })
}

fn start_world(replay: &Oc2Replay) -> SimWorld {
    replay.start_world(tiny_2v2_map(), ArmyStatsDb::defaults())
}

fn scrubber(replay: &Oc2Replay, interval: u64, max: usize) -> Scrubber {
    Scrubber::with_checkpoints(
        start_world(replay),
        replay.commands.clone(),
        replay.total_ticks,
        interval,
        max,
    )
    .expect("a valid replay")
}

/// The client's own file: no extras, and the settings after the commands.
fn client_file(replay: &Oc2Replay) -> Vec<u8> {
    let mut v = serde_json::to_value(replay).unwrap();
    let o = v.as_object_mut().unwrap();
    let mut out = String::from("{\n");
    for key in [
        "version",
        "name",
        "is_autosave",
        "timestamp_unix",
        "map_path",
        "map_name",
        "setup",
        "local_player_id",
        "total_ticks",
        "commands",
        "player_loadouts",
        "rules",
        "computer_players",
    ] {
        let value = serde_json::to_string_pretty(&o.remove(key).unwrap()).unwrap();
        let comma = if key == "computer_players" { "" } else { "," };
        out.push_str(&format!("  \"{key}\": {value}{comma}\n"));
    }
    out.push('}');
    out.into_bytes()
}

fn temp_dir(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("poz2-replay-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

// ---- Scrubbing ----

#[test]
fn every_tick_matches_the_live_match_forwards_then_backwards() {
    let rec = recorded();
    let mut s = scrubber(&rec.replay, 80, 64);
    for tick in 0..=TICKS {
        assert_eq!(s.seek(tick), tick);
        assert_eq!(s.world().state_hash(), rec.hashes[tick as usize], "forward {tick}");
    }
    assert_eq!(
        s.checkpoint_ticks().collect::<Vec<_>>(),
        (0..=TICKS).step_by(80).collect::<Vec<_>>()
    );
    for tick in (0..=TICKS).rev() {
        assert_eq!(s.seek(tick), tick);
        assert_eq!(s.world().state_hash(), rec.hashes[tick as usize], "backward {tick}");
    }
}

#[test]
fn jumps_across_checkpoints_match_from_any_direction() {
    let rec = recorded();
    let mut s = scrubber(&rec.replay, 48, 64);
    // On, just before and just after checkpoints, and a pseudo-random walk between them.
    let mut targets = vec![TICKS, 0, 47, 48, 49, 480, 479, 481, 96, 95, 97, 639, 1, TICKS, 240];
    let mut x = 86u64;
    for _ in 0..60 {
        x = x.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        targets.push((x >> 33) % (TICKS + 1));
    }
    for tick in targets {
        s.seek(tick);
        assert_eq!(s.world().state_hash(), rec.hashes[tick as usize], "jump to {tick}");
    }
    assert_eq!(s.seek(u64::MAX), TICKS, "a seek past the end stops at the end");
}

#[test]
fn a_full_checkpoint_list_thins_out_and_stays_exact() {
    let rec = recorded();
    let mut s = scrubber(&rec.replay, 8, 6);
    s.seek(TICKS);
    let kept: Vec<u64> = s.checkpoint_ticks().collect();
    assert!(kept.len() <= 6 && kept.len() > 2, "{kept:?}");
    assert_eq!(kept[0], 0);
    for tick in (0..=TICKS).rev().step_by(37) {
        s.seek(tick);
        assert_eq!(s.world().state_hash(), rec.hashes[tick as usize], "tick {tick}");
        assert!(s.checkpoint_ticks().count() <= 6);
    }
}

#[test]
fn playback_stops_where_the_match_was_won() {
    let mut replay = recorded().replay.clone();
    replay.commands.retain(|c| c.0 < 100);
    for pid in [0, 1] {
        replay.commands.push((100, pid, SimCommand::VoteSurrender { agree: true }));
    }
    // Both teammates are human here, so both have to vote.
    replay.computer_players = vec![2, 3];
    let mut s = scrubber(&replay, 20, 64);
    s.seek(100);
    let before = s.world().state_hash();
    assert_eq!(s.seek(TICKS), 100, "the match ends on the vote");
    assert_eq!(s.world().winner_team, Some(1));
    let ended = s.world().state_hash();
    // The tick of the vote has a before and an after; the target decides which, not the route.
    for (target, winner, hash) in [
        (100, None, before),
        (101, Some(1), ended),
        (20, None, 0),
        (100, None, before),
        (TICKS, Some(1), ended),
    ] {
        s.seek(target);
        assert_eq!(s.world().winner_team, winner, "seek {target}");
        if hash != 0 {
            assert_eq!(s.world().state_hash(), hash, "seek {target}");
        }
    }

    // The client saves such a match with the vote's own tick as its length.
    replay.total_ticks = 100;
    let mut s = scrubber(&replay, 20, 64);
    for _ in 0..2 {
        assert_eq!(s.seek(100), 100);
        assert_eq!(s.world().state_hash(), ended, "the replay shows its ending");
        s.seek(99);
        assert_eq!(s.world().winner_team, None);
    }
    let resumed = s.resume_at(100);
    assert_eq!((resumed.played.len(), resumed.discarded), (replay.commands.len(), 0));
}

#[test]
fn resuming_hands_over_the_exact_world_and_its_history() {
    let rec = recorded();
    let cut = rec.replay.commands[rec.replay.commands.len() / 2].0;
    let mut s = scrubber(&rec.replay, 80, 64);
    s.seek(TICKS);
    let mut resumed = s.resume_at(cut);
    assert_eq!(resumed.tick, cut);
    assert_eq!(resumed.world.state_hash(), rec.hashes[cut as usize]);
    assert!(resumed.played.iter().all(|c| c.0 < cut));
    assert_eq!(resumed.played.len() + resumed.discarded, rec.replay.commands.len());
    assert!(resumed.discarded > 0, "the command at {cut} itself belongs to the old match");

    // Play on differently, save, and the new replay reproduces the new match.
    let mut played = resumed.played.clone();
    let order = SimCommand::SetAiTakeover { enabled: true };
    played.push((resumed.world.tick, 2, order.clone()));
    resumed.world.apply_commands(2, &[order]);
    for _ in 0..100 {
        resumed.world.step();
    }
    let mut saved = rec.replay.clone();
    saved.commands = played;
    saved.total_ticks = resumed.world.tick;
    let saved = Oc2Replay::from_bytes(&saved.to_bytes().unwrap()).unwrap();
    let mut again = scrubber(&saved, 80, 64);
    again.seek(saved.total_ticks);
    assert_eq!(again.world().state_hash(), resumed.world.state_hash());

    // Taking a branch does not disturb the replay being watched.
    s.seek(TICKS);
    assert_eq!(s.world().state_hash(), rec.hashes[TICKS as usize]);
}

#[test]
fn a_scrubber_refuses_commands_it_cannot_play() {
    let replay = &recorded().replay;
    let world = start_world(replay);
    let stop = SimCommand::VoteSurrender { agree: true };
    for bad in [
        vec![(9, 0, stop.clone()), (8, 0, stop.clone())],
        vec![(1, 4, stop.clone())],
        vec![(TICKS + 1, 0, stop.clone())],
    ] {
        assert!(matches!(
            Scrubber::new(world.clone(), bad, TICKS),
            Err(Oc2RecError::Invalid(_))
        ));
    }
}

// ---- Metadata and the file ----

#[test]
fn every_field_round_trips() {
    let replay = &recorded().replay;
    let back = Oc2Replay::from_bytes(&replay.to_bytes().unwrap()).unwrap();
    assert_eq!(back, *replay);
    assert_eq!(back.duration_secs(), TICKS / u64::from(SIM_TICK_HZ));
    assert_eq!(back.winner, Some(1));
    assert_eq!(back.build, "0.86.0+abc1234");
    assert_eq!(back.player_names[2], "陈");

    let dir = temp_dir("round-trip");
    let path = dir.join("match.oc2rec");
    std::fs::write(&path, b"an older file").unwrap();
    replay.write(&path).unwrap();
    assert_eq!(Oc2Replay::read(&path).unwrap(), *replay);
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1, "no temporary file stays");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn client_files_and_older_files_load() {
    let replay = &recorded().replay;
    let from_client = Oc2Replay::from_bytes(&client_file(replay)).unwrap();
    assert_eq!(from_client.commands, replay.commands);
    assert_eq!(from_client.rules, replay.rules);
    assert_eq!(from_client.computer_players, replay.computer_players);
    assert_eq!((from_client.winner, from_client.build.as_str()), (None, ""));
    assert!(from_client.player_names.is_empty());

    // Unknown extras stay out of a file that has none, so the client's layout is unchanged.
    let plain = String::from_utf8(from_client.to_bytes().unwrap()).unwrap();
    for extra in ["player_names", "winner", "\"build\""] {
        assert!(!plain.contains(extra), "{extra}");
    }

    let mut old = serde_json::to_value(replay).unwrap();
    for key in ["player_loadouts", "rules", "computer_players", "winner", "build"] {
        old.as_object_mut().unwrap().remove(key);
    }
    let bytes = serde_json::to_vec(&old).unwrap();
    let strict = Oc2Replay::from_bytes(&bytes).unwrap();
    assert_eq!(strict.rules, MatchRules::default());
    let (recovered, report) = recover(&bytes).unwrap();
    assert_eq!(recovered, strict);
    assert!(report.lost_settings.is_empty(), "an old file lost nothing: {report:?}");
}

#[test]
fn a_newer_format_says_so_even_when_its_layout_changed() {
    let newer = br#"{"version": 2, "timeline": {"a": 1}}"#;
    let both = [
        Oc2Replay::from_bytes(newer).unwrap_err(),
        recover(newer).unwrap_err(),
    ];
    for e in both {
        assert!(matches!(e, Oc2RecError::NewerFormat { found: 2 }), "{e}");
    }
}

#[test]
fn impossible_matches_are_refused_on_load_and_on_save() {
    let good = &recorded().replay;
    type Damage = (&'static str, fn(&mut Oc2Replay));
    let bad: Vec<Damage> = vec![
        ("no players", |r| r.setup.players.clear()),
        ("nine players", |r| r.setup.players = vec![(0, Faction::Soviet); 9]),
        ("a third team", |r| r.setup.players[0].0 = 2),
        ("endless", |r| r.total_ticks = MAX_REPLAY_TICKS + 1),
        ("unknown winner", |r| r.winner = Some(2)),
        ("too many names", |r| r.player_names = vec![String::new(); 5]),
        ("loadout of nobody", |r| r.player_loadouts[0].0 = 4),
        ("computer nobody", |r| r.computer_players.push(4)),
        ("order from nobody", |r| r.commands[0].1 = 200),
        ("order after the end", |r| r.commands.last_mut().unwrap().0 = TICKS + 1),
        ("orders out of order", |r| r.commands[0].0 = TICKS),
    ];
    for (what, change) in bad {
        let mut replay = good.clone();
        change(&mut replay);
        assert!(matches!(replay.to_bytes(), Err(Oc2RecError::Invalid(_))), "save: {what}");
        let bytes = serde_json::to_vec(&replay).unwrap();
        assert!(
            matches!(Oc2Replay::from_bytes(&bytes), Err(Oc2RecError::Invalid(_))),
            "load: {what}"
        );
    }
    let mut viewer = good.clone();
    viewer.local_player_id = 9;
    let bytes = serde_json::to_vec(&viewer).unwrap();
    assert_eq!(Oc2Replay::from_bytes(&bytes).unwrap().local_player_id, 0);
}

#[test]
fn an_order_json_cannot_hold_fails_the_save_not_the_next_load() {
    let mut replay = recorded().replay.clone();
    for bad in [f32::NAN, f32::INFINITY] {
        replay.commands = vec![(
            5,
            0,
            SimCommand::Move {
                squad_id: 1,
                x: bad,
                z: 0.0,
                facing: None,
            },
        )];
        assert!(matches!(replay.to_bytes(), Err(Oc2RecError::Encode(_))), "{bad}");
    }
}

// ---- Damaged files ----

/// A recovered replay is a true prefix of the match.
fn assert_prefix(cut: &Oc2Replay, whole: &Oc2Replay) {
    assert!(cut.total_ticks <= whole.total_ticks);
    let kept = whole.commands.iter().take_while(|c| c.0 < cut.total_ticks).count();
    if cut.total_ticks < whole.total_ticks {
        assert_eq!(cut.commands, whole.commands[..kept], "up to {}", cut.total_ticks);
    } else {
        assert_eq!(cut.commands, whole.commands);
    }
    assert_eq!(cut.setup, whole.setup);
}

#[test]
fn a_file_cut_at_any_byte_recovers_or_fails_cleanly() {
    let mut whole = recorded().replay.clone();
    whole.commands.truncate(40);
    for (layout, bytes) in [("own", whole.to_bytes().unwrap()), ("client", client_file(&whole))] {
        let mut best = 0;
        for cut in 0..bytes.len() {
            assert!(
                matches!(Oc2Replay::from_bytes(&bytes[..cut]), Err(Oc2RecError::Damaged(_))),
                "{layout}: a cut file never passes for a whole one ({cut})"
            );
            match recover(&bytes[..cut]) {
                Ok((replay, _)) => {
                    assert_prefix(&replay, &whole);
                    assert!(replay.total_ticks >= best, "{layout}: more bytes, less match");
                    best = replay.total_ticks;
                    Oc2Replay::from_bytes(&replay.to_bytes().unwrap()).unwrap();
                }
                Err(e) => {
                    assert!(matches!(e, Oc2RecError::Damaged(_)), "{e}");
                    assert_eq!(best, 0, "{layout}: recovery stopped working at {cut}");
                }
            }
        }
        assert!(best > 0, "{layout}");
    }
}

#[test]
fn a_recovered_match_plays_exactly_to_its_last_tick() {
    let rec = recorded();
    let bytes = rec.replay.to_bytes().unwrap();
    for share in [60, 75, 90, 99] {
        let cut = &bytes[..bytes.len() * share / 100];
        let (replay, report) = recover(cut).unwrap();
        assert_eq!(report.recorded_ticks, Some(TICKS));
        assert!(report.lost_settings.is_empty(), "own files store settings first");
        assert_eq!(replay.winner, None, "the ending is not in the file");
        assert_eq!(replay.player_names, rec.replay.player_names);
        let mut s = scrubber(&replay, 80, 64);
        let end = s.seek(u64::MAX);
        assert_eq!(end, replay.total_ticks);
        assert_eq!(s.world().state_hash(), rec.hashes[end as usize], "{share}%");
    }
}

#[test]
fn a_cut_client_file_names_the_settings_it_lost() {
    let bytes = client_file(&recorded().replay);
    let (_, report) = recover(&bytes[..bytes.len() / 2]).unwrap();
    assert_eq!(report.lost_settings, ["player_loadouts", "rules", "computer_players"]);
    // Only the closing brace missing: the last field could itself be cut short.
    let (replay, report) = recover(&bytes[..bytes.len() - 1]).unwrap();
    assert_eq!(report.lost_settings, ["computer_players"]);
    assert_eq!(replay.total_ticks, TICKS);
}

#[test]
fn a_tail_of_zeroes_is_cut_off() {
    let whole = &recorded().replay;
    let bytes = whole.to_bytes().unwrap();
    // A whole file with zeroes after it, then a lost second half.
    let mut padded = bytes.clone();
    padded.extend([0; 4096]);
    assert!(Oc2Replay::from_bytes(&padded).is_err());
    let (replay, _) = recover(&padded).unwrap();
    assert_eq!(replay, *whole);

    let mut holed = bytes.clone();
    let half = bytes.len() / 2;
    holed[half..].fill(0);
    let dir = temp_dir("zeroes");
    let path = dir.join("match.oc2rec");
    std::fs::write(&path, &holed).unwrap();
    assert!(Oc2Replay::read(&path).is_err());
    let (replay, report) = Oc2Replay::read_or_recover(&path).unwrap();
    assert!(report.is_some());
    assert_prefix(&replay, whole);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn garbled_bytes_never_panic() {
    let mut whole = recorded().replay.clone();
    whole.commands.truncate(30);
    let bytes = whole.to_bytes().unwrap();
    for at in 0..bytes.len() {
        for b in [0u8, b'"', b'}', b']', b'9', 0xff] {
            let mut bad = bytes.clone();
            bad[at] = b;
            let _ = Oc2Replay::from_bytes(&bad);
            if let Ok((replay, _)) = recover(&bad) {
                replay.validate().unwrap();
            }
        }
    }
    for junk in [&b""[..], b"{", b"[", b"null", b"{\"version\":1}", b"\"\\", b"}{", &[0xff; 64]] {
        assert!(Oc2Replay::from_bytes(junk).is_err());
        assert!(recover(junk).is_err());
    }
    let deep = [b"{\"commands\":".to_vec(), vec![b'['; 200_000]].concat();
    assert!(Oc2Replay::from_bytes(&deep).is_err());
    assert!(recover(&deep).is_err());
}

/// The stats a match was played with are noted in its file, where a reader that does not know
/// the note reads the same replay.
#[test]
fn the_stats_of_a_match_are_noted_in_its_file() {
    let whole = &recorded().replay;
    let dir = temp_dir("stamp");
    let path = dir.join("match.pz2rec");
    whole.write_stamped(&path, "0123abcd").unwrap();
    assert_eq!(poz2_replay::oc2rec::read_stats_hash(&path), "0123abcd");
    assert_eq!(Oc2Replay::read(&path).unwrap(), *whole);
    // Cut off, it still says so.
    let bytes = std::fs::read(&path).unwrap();
    std::fs::write(&path, &bytes[..bytes.len() / 2]).unwrap();
    assert_eq!(poz2_replay::oc2rec::read_stats_hash(&path), "0123abcd");
    assert!(Oc2Replay::read_or_recover(&path).unwrap().1.is_some());
    // A file from before the note, or none at all.
    whole.write(&path).unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), whole.to_bytes().unwrap());
    assert_eq!(poz2_replay::oc2rec::read_stats_hash(&path), "");
    assert_eq!(poz2_replay::oc2rec::read_stats_hash(&dir.join("none.pz2rec")), "");
    std::fs::remove_dir_all(dir).unwrap();
}
