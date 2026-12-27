//! `poz2 audit-replay`: hold every order of a recorded match against what its player could see.

use std::fmt::Write as _;
use std::path::Path;

use anyhow::{Context, Result};
use poz2_map::ScenarioMap;
use poz2_replay::fair_play::{FairPlayReport, audit_replay};
use poz2_replay::oc2rec::Oc2Replay;
use poz2_sim::ArmyStatsDb;
use poz2_vfs::Vfs;

/// Audit the replay at `path` with the installed game `vfs`, and print the report: as text, or
/// with `json` as JSON and nothing else.
pub fn run(path: &Path, vfs: &Vfs, json: bool) -> Result<()> {
    let report = audit(path, vfs)?;
    if json {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        print!("{}", text(&report));
    }
    Ok(())
}

fn audit(path: &Path, vfs: &Vfs) -> Result<FairPlayReport> {
    let (replay, recovery) =
        Oc2Replay::read_or_recover(path).with_context(|| format!("read {}", path.display()))?;
    let map = ScenarioMap::load_from_vfs(vfs, &replay.map_path)
        .with_context(|| format!("load the map {}", shown(&replay.map_path)))?;
    let stats = ArmyStatsDb::load_from_vfs(vfs);
    let mut report = audit_replay(&replay, map, stats, Some(vfs))?;
    let here = poz2_version::wire_version();
    if replay.build.is_empty() {
        report.distrust_playback("the replay does not say which build recorded it, so its playback may differ from the real match");
    } else if !poz2_version::builds_match(&replay.build, &here) {
        report.distrust_playback(format!(
            "recorded by {}, audited by {}: the playback may differ from the real match. Use the build that recorded it",
            shown(&poz2_version::display_wire(&replay.build)),
            poz2_version::display_wire(&here)
        ));
    }
    if let Some(recovery) = recovery {
        report.distrust_playback(match recovery.recorded_ticks {
            Some(ticks) => format!("the file is damaged: only {} of {ticks} ticks could be read", replay.total_ticks),
            None => "the file is damaged: only a part of the match could be read".into(),
        });
    }
    Ok(report)
}

/// Text out of a replay file, without the control characters that could rewrite a terminal.
fn shown(text: &str) -> String {
    text.chars().filter(|c| !c.is_control()).collect()
}

fn clock(secs: f64) -> String {
    let secs = secs as u64;
    format!("{}:{:02}", secs / 60, secs % 60)
}

fn text(report: &FairPlayReport) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "Fair-play audit: {}, {}", shown(&report.map_name), clock(report.duration_secs));
    for warning in &report.warnings {
        let _ = writeln!(out, "WARNING: {warning}.");
    }
    for p in &report.players {
        let _ = writeln!(
            out,
            "\n{:<10}  {}  (seat {}, team {}{})",
            p.verdict.label(),
            shown(&p.name),
            p.player_id + 1,
            p.team + 1,
            if p.computer { ", computer" } else { "" }
        );
        let _ = write!(
            out,
            "  orders on unseen enemies: {}   blind shots: {}, on target: {}",
            p.direct_fog_orders, p.blind_shots, p.blind_hits
        );
        if p.blind_hits > 0 {
            let _ = write!(out, " (chance of that by luck: {:.2}%)", p.blind_luck * 100.0);
        }
        out.push('\n');
        for f in report.findings_of(p.player_id) {
            let _ = writeln!(out, "  {:>6}  tick {:<6}  {}: {}", clock(f.time_secs), f.tick, f.kind.label(), shown(&f.detail));
        }
    }
    let s = report.summary;
    let _ = writeln!(out, "\n{} clean, {} advisory, {} suspicious", s.clean, s.advisory, s.suspicious);
    if s.advisory + s.suspicious > 0 {
        out.push_str("The audit points at moments to watch in the replay. It proves nothing by itself.\n");
    }
    out
}

#[cfg(test)]
mod tests {
    use poz2_replay::fair_play::{FairPlayFinding, FairPlayKind, FairPlaySummary, FairPlayVerdict, PlayerFairPlay};
    use poz2_sim::Faction;

    use super::*;

    #[test]
    fn the_text_says_who_did_what_and_when() {
        let report = FairPlayReport {
            map_name: "Lang\u{1b}[2Jres".into(),
            build: String::new(),
            total_ticks: 4_800,
            duration_secs: 600.0,
            summary: FairPlaySummary { clean: 0, advisory: 1, suspicious: 0, findings: 1 },
            players: vec![PlayerFairPlay {
                player_id: 1,
                name: "Ann".into(),
                team: 0,
                faction: Faction::Soviet,
                computer: false,
                verdict: FairPlayVerdict::Advisory,
                direct_fog_orders: 1,
                blind_shots: 4,
                blind_hits: 1,
                blind_luck: 0.185,
            }],
            findings: vec![FairPlayFinding {
                tick: 1_000,
                time_secs: 125.0,
                player_id: 1,
                kind: FairPlayKind::FogAttack,
                detail: "ordered against Grenadiers".into(),
            }],
            warnings: vec!["another build".into()],
        };
        let text = text(&report);
        for part in [
            "Fair-play audit: Lang[2Jres, 10:00",
            "WARNING: another build.",
            "Advisory    Ann  (seat 2, team 1)",
            "on target: 1 (chance of that by luck: 18.50%)",
            "2:05  tick 1000    attack order into the fog: ordered against Grenadiers",
            "0 clean, 1 advisory, 0 suspicious",
        ] {
            assert!(text.contains(part), "{part:?} is not in:\n{text}");
        }
        assert!(!text.contains('\u{1b}'));
    }

    /// Whole matches between AIs, which play by what they see, on the game's own maps and stats:
    /// nobody may be accused. Run it after a change of the thresholds.
    #[test]
    #[ignore = "ten 20-minute matches; needs the installed game"]
    fn real_matches_accuse_nobody() {
        use poz2_replay::oc2rec::{OC2REC_VERSION, ReplaySetup};
        use poz2_sim::tactical_lab::ReplayCheckpoint;
        use poz2_sim::{MatchRules, MatchSetup, PlayerController};

        let Ok(dir) = poz2_vfs::discover_coh2_install(None) else {
            return;
        };
        let vfs = Vfs::mount(&dir, "english").unwrap();
        let stats = ArmyStatsDb::load_from_vfs(&vfs);
        let armies = [Faction::Soviet, Faction::Wehrmacht, Faction::UsForces, Faction::Okw, Faction::British, Faction::Wehrmacht];
        let maps = [
            ("data/scenarios/mp/4p_rails_and_metal/4p_rails_and_metal.sgb", 4),
            ("data/scenarios/mp/2p_crossing_in_the_woods/2p_crossing_in_the_woods.sgb", 2),
        ];
        let mut accused = Vec::new();
        for (n, level) in [None, Some([10, 10]), Some([14, 18]), Some([18, 18]), Some([20, 20])].into_iter().enumerate() {
            for (map_path, seats) in maps {
                let map = ScenarioMap::load_from_vfs(&vfs, map_path).unwrap();
                // The seats take turns: Allies on one side, Axis on the other.
                let players = (0..seats).map(|i| ((i % 2) as u8, armies[(i + 2 * n) % 6])).collect();
                let mut replay = Oc2Replay {
                    version: OC2REC_VERSION,
                    name: "audit".into(),
                    is_autosave: false,
                    timestamp_unix: 0,
                    map_path: map_path.into(),
                    map_name: map_path.into(),
                    setup: ReplaySetup::from(&MatchSetup { seed: 7 + n as u64, players }),
                    local_player_id: 0,
                    total_ticks: 0,
                    build: poz2_version::wire_version(),
                    player_names: Vec::new(),
                    winner: None,
                    player_loadouts: Vec::new(),
                    rules: MatchRules::default(),
                    computer_players: Vec::new(),
                    commands: Vec::new(),
                };
                let start = ReplayCheckpoint::from_bytes(&replay.to_bytes().unwrap()).unwrap();
                let mut world = start.world_at(0, map.clone(), stats.clone(), Some(&vfs));
                let mut ais = crate::soak_test::soak_ais(&world, level);
                while world.tick < 9_600 && world.winner_team.is_none() {
                    let tick = world.tick;
                    if level.is_some() || tick.is_multiple_of(4) {
                        let given: Vec<_> = (0u8..)
                            .zip(&mut ais)
                            .filter(|(_, ai)| ai.thinks_at(tick))
                            .map(|(pid, ai)| (pid, ai.decide(&world.observe(pid))))
                            .collect();
                        for (pid, commands) in given {
                            world.apply_commands(pid, &commands);
                            replay.commands.extend(commands.into_iter().map(|c| (tick, pid, c)));
                        }
                    }
                    world.step();
                }
                replay.total_ticks = world.tick;
                replay.winner = world.winner_team;
                let report = audit_replay(&replay, map, stats.clone(), Some(&vfs)).unwrap();
                println!("{map_path} at {level:?}\n{}", text(&report));
                assert!(report.warnings.is_empty(), "{:?}", report.warnings);
                accused.extend(report.players.into_iter().filter(|p| p.verdict != FairPlayVerdict::Clean));
            }
        }
        assert!(accused.is_empty(), "{accused:#?}");
    }
}
