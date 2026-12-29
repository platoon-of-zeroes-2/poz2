//! Headless dedicated POZ2 session server.
//!
//! No GPU, no game data: it relays lockstep ticks, checks the hashes peers report, hands out
//! reconnect tokens, buffers ticks for catch-up, keeps the private Elo table and (optionally)
//! archives replays. Friends dial out to it, so only this box needs to be reachable.
//!
//! ```text
//! poz2-server --bind 0.0.0.0:7777 --data-dir /var/lib/poz2 --mode 4v4 --save-replays
//! ```
//!
//! Milestone 78: beside the session port it runs the matchmaker (by default on the session
//! port plus one): the match browser's list, the 1v1 to 4v4 automatch queues for players and
//! parties, the Rank 1-20 ladder in `<data-dir>/ladder.json` and the latest results in
//! `<data-dir>/match_history.json`. `<data-dir>/identities.json` holds the players who proved
//! their key; `poz2-web` writes it too, and changes take effect while the server runs. Automatch sessions get their own ports
//! (`--session-ports`, any free port by default).

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use anyhow::Context;
use clap::Parser;
use poz2_net::{
    ArmySides, AutomatchConfig, GameServer, GeoIp, MapSides, MatchmakerConfig, MatchmakerServer, PrivateEloStore, ServerEvent, SessionConfig,
    SessionPhase, TeamSize, matchmaker_addr_for,
};
use poz2_sim::stats_hash::{OFFICIAL_VANILLA_STATS_HASH, short_hash};

#[derive(Debug, Parser)]
#[command(
    name = "poz2-server",
    version = poz2_version::VERSION_WITH_SHA,
    about = "Headless POZ2 dedicated session server"
)]
struct Args {
    /// Address to listen on.
    #[arg(long, default_value = "0.0.0.0:7777")]
    bind: String,
    /// Where elo.json and replays/ live (default: /var/lib/poz2 on Linux, or an existing /var/lib/opencoh2;
    /// %APPDATA%\poz2\server on Windows).
    #[arg(long)]
    data_dir: Option<PathBuf>,
    /// Lobby size: 1v1, 2v2, 3v3 or 4v4.
    #[arg(long, default_value = "2v2", value_parser = parse_size)]
    mode: TeamSize,
    /// Archive every finished match to <data-dir>/replays/.
    #[arg(long)]
    save_replays: bool,
    /// Seconds a dropped player keeps their army before the AI takes over.
    #[arg(long, default_value_t = 5)]
    grace_secs: u64,
    /// Lockstep ticks per second (the sim runs at 8).
    #[arg(long, default_value_t = poz2_sim::SIM_TICK_HZ)]
    tick_hz: u32,
    /// Peers report a state hash every this many ticks.
    #[arg(long, default_value_t = 8)]
    hash_interval: u64,
    /// Spectator seats.
    #[arg(long, default_value_t = 8)]
    max_spectators: usize,
    /// Seconds spectators are kept behind the match, so that nobody can pass on what the
    /// enemy is doing. 0 shows them the match live.
    #[arg(long, default_value_t = 120)]
    spectator_delay_secs: u64,
    /// Let the lobby host switch the tactical pause alone. Without it the pause (on or
    /// off) needs half of each team to agree.
    #[arg(long)]
    host_pause_override: bool,
    /// Which side of the map each team starts from: `random` flips a coin for every new lobby,
    /// `standard` and `swapped` are always the same. The lobby host can still change it.
    #[arg(long, default_value = "random", value_parser = parse_map_sides)]
    map_sides: MapSides,
    /// Which team is the Allies until somebody picks an army: `random` flips a coin for every
    /// new lobby, `allies-first` and `axis-first` are always the same.
    #[arg(long, default_value = "random", value_parser = parse_army_sides)]
    army_sides: ArmySides,
    /// Milestone 78: the server's name in the match browser.
    #[arg(long, default_value = "POZ2 server")]
    name: String,
    /// Milestone 78: the custom lobby's title in the match browser.
    #[arg(long, default_value = "Custom match")]
    title: String,
    /// Milestone 78: where the matchmaker (browser, automatch, ladder) listens; default the
    /// session port plus one. `off` runs no matchmaker.
    #[arg(long)]
    matchmaker_bind: Option<String>,
    /// Milestone 78: ports automatch sessions may use, such as `7800-7899` (default: any free).
    #[arg(long, value_parser = parse_ports)]
    session_ports: Option<(u16, u16)>,
    /// Milestone 78: let players who waited this many seconds be matched against their own
    /// side (Allies vs Allies). Without it automatch is always Allies vs Axis.
    #[arg(long)]
    mirror_after_secs: Option<u64>,
    /// Seconds matched players have in the room before the start, to talk and to pick starts.
    /// 0 starts the match as soon as everybody has joined.
    #[arg(long, default_value_t = 30)]
    automatch_countdown_secs: u64,
    /// Seconds a team against the AI waits for more players.
    #[arg(long, default_value_t = 20)]
    vs_ai_fill_secs: u64,
    /// A CSV file of IPv4 and IPv6 ranges and countries (`first,last,CC` rows such as DB-IP's
    /// "IP to Country Lite", or `network/bits,CC`), for the flags on player cards. The country
    /// of a linked Steam account counts first. Without a file no other country is known.
    /// Addresses are never passed on.
    #[arg(long, value_name = "PATH")]
    geoip_csv: Option<PathBuf>,
    /// The stats hash automatch players need, as `poz2 stats --hash` prints it (default: that
    /// of the unmodified retail game). The custom lobby takes any stats, as long as all its
    /// players have the same.
    #[arg(long, value_name = "HEX", default_value = OFFICIAL_VANILLA_STATS_HASH, value_parser = parse_stats_hash)]
    expected_stats_hash: String,
    /// Let players with any stats into automatch; it still only matches equal ones.
    #[arg(long)]
    allow_any_stats: bool,
}

impl Args {
    /// What automatch asks for, or `None` when it takes everybody.
    fn ranked_stats(&self) -> Option<String> {
        (!self.allow_any_stats).then(|| self.expected_stats_hash.clone())
    }
}

fn parse_stats_hash(text: &str) -> Result<String, String> {
    let hash = text.trim().to_ascii_lowercase();
    if hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()) {
        Ok(hash)
    } else {
        Err("expected the 64 hex digits `poz2 stats --hash` prints".into())
    }
}

fn parse_ports(text: &str) -> Result<(u16, u16), String> {
    let (lo, hi) = text.split_once('-').ok_or("expected LOW-HIGH, such as 7800-7899")?;
    let lo: u16 = lo.trim().parse().map_err(|_| "bad low port")?;
    let hi: u16 = hi.trim().parse().map_err(|_| "bad high port")?;
    if lo == 0 || hi < lo {
        return Err("expected 1 <= LOW <= HIGH".into());
    }
    Ok((lo, hi))
}

fn parse_size(text: &str) -> Result<TeamSize, String> {
    TeamSize::parse(text).ok_or_else(|| format!("{text}: expected 1v1, 2v2, 3v3 or 4v4"))
}

fn parse_map_sides(text: &str) -> Result<MapSides, String> {
    match text.to_ascii_lowercase().as_str() {
        "random" => Ok(MapSides::Random),
        "standard" => Ok(MapSides::Standard),
        "swapped" => Ok(MapSides::Swapped),
        _ => Err("expected random, standard or swapped".into()),
    }
}

fn parse_army_sides(text: &str) -> Result<ArmySides, String> {
    match text.to_ascii_lowercase().as_str() {
        "random" => Ok(ArmySides::Random),
        "allies-first" => Ok(ArmySides::AlliesFirst),
        "axis-first" => Ok(ArmySides::AxisFirst),
        _ => Err("expected random, allies-first or axis-first".into()),
    }
}

/// The server's data folder when `--data-dir` is not given: `/var/lib/poz2` on Linux
/// (falling back to an existing legacy `/var/lib/opencoh2` while no `/var/lib/poz2`
/// exists), `<POZ2 data folder>\server` on Windows.
fn default_server_data_dir() -> PathBuf {
    if cfg!(windows) {
        if let Some(line) = poz2_vfs::migrate_legacy_data() {
            println!("poz2-server: {line}");
        }
        poz2_vfs::poz2_data_dir()
            .map(|dir| dir.join("server"))
            .unwrap_or_else(|| PathBuf::from("poz2-server-data"))
    } else {
        pick_server_data_dir(Path::new("/var/lib/poz2"), Path::new("/var/lib/opencoh2"))
    }
}

/// `new` unless only the legacy folder exists.
fn pick_server_data_dir(new: &Path, legacy: &Path) -> PathBuf {
    if !new.exists() && legacy.is_dir() { legacy.to_path_buf() } else { new.to_path_buf() }
}

fn main() -> anyhow::Result<()> {
    let args = Args::parse();
    let data_dir = args.data_dir.clone().unwrap_or_else(default_server_data_dir);
    std::fs::create_dir_all(&data_dir)
        .with_context(|| format!("create {}", data_dir.display()))?;
    let elo = PrivateEloStore::load(data_dir.join("elo.json"))?;
    let cfg = SessionConfig {
        team_size: args.mode,
        grace_ms: args.grace_secs * 1000,
        hash_interval: args.hash_interval.max(1),
        tick_hz: args.tick_hz.max(1),
        max_spectators: args.max_spectators,
        data_dir: Some(data_dir.clone()),
        save_replays: args.save_replays,
        host_pause_override: args.host_pause_override,
        map_sides: args.map_sides,
        army_sides: args.army_sides,
        spectator_delay_ticks: args.spectator_delay_secs.saturating_mul(u64::from(args.tick_hz.max(1))),
        ..SessionConfig::default()
    };
    let mut server = GameServer::bind(&args.bind, cfg.clone(), elo)?;
    let matchmaker = start_matchmaker(&args, &cfg, &data_dir)?;
    if let Some(mm) = &matchmaker {
        mm.set_custom_sessions(vec![server.watch()]);
    }
    println!(
        "poz2-server {} listening on {} ({} lobby, {} Hz, data in {})",
        poz2_version::build_version_label(),
        server.local_addr(),
        args.mode.label(),
        cfg.tick_hz,
        data_dir.display()
    );
    loop {
        thread::sleep(Duration::from_millis(250));
        let mut finished_and_empty = false;
        for event in server.poll_events() {
            log(&event);
        }
        if let Some(mm) = &matchmaker {
            for line in mm.poll_log() {
                println!("matchmaker: {line}");
            }
        }
        let lobby = server.lobby();
        if lobby.phase != SessionPhase::Lobby
            && lobby.occupied().all(|seat| {
                !matches!(
                    seat.status,
                    poz2_net::SeatStatus::Connected | poz2_net::SeatStatus::Resyncing
                )
            })
            && lobby.spectators.is_empty()
        {
            finished_and_empty = true;
        }
        if finished_and_empty {
            // Everyone left a running or finished match: archive it and open a fresh lobby
            // after the grace window so dropped players still had their chance to return.
            thread::sleep(Duration::from_millis(cfg.grace_ms));
            let lobby = server.lobby();
            let still_empty = lobby.occupied().all(|seat| {
                !matches!(
                    seat.status,
                    poz2_net::SeatStatus::Connected | poz2_net::SeatStatus::Resyncing
                )
            }) && lobby.spectators.is_empty();
            if still_empty && lobby.phase != SessionPhase::Lobby {
                if args.save_replays && server.current_tick() > 0 {
                    match server.save_replay(&data_dir) {
                        Ok(path) => println!("replay archived: {}", path.display()),
                        Err(err) => eprintln!("replay archive failed: {err:#}"),
                    }
                }
                println!(
                    "session {:016x} empty; opening a new lobby",
                    lobby.session_id
                );
                drop(server);
                let elo = PrivateEloStore::load(data_dir.join("elo.json"))?;
                server = GameServer::bind(&args.bind, cfg.clone(), elo)?;
                if let Some(mm) = &matchmaker {
                    mm.set_custom_sessions(vec![server.watch()]);
                }
            }
        }
    }
}

/// The matchmaker beside the session port, unless `--matchmaker-bind off`.
fn start_matchmaker(args: &Args, cfg: &SessionConfig, data_dir: &Path) -> anyhow::Result<Option<MatchmakerServer>> {
    let bind = match args.matchmaker_bind.as_deref() {
        Some(off) if off.eq_ignore_ascii_case("off") => return Ok(None),
        Some(bind) => bind.to_string(),
        None => matchmaker_addr_for(&args.bind),
    };
    let session_host = poz2_net::directory::split_host_port(&args.bind, 7777).0;
    let geoip = args.geoip_csv.as_deref().map(GeoIp::load).transpose()?;
    if let Some(geoip) = &geoip {
        println!("player countries from {} address ranges", geoip.len());
    }
    let mm = MatchmakerServer::bind(
        &bind,
        MatchmakerConfig {
            server_name: args.name.clone(),
            custom_title: args.title.clone(),
            data_dir: Some(data_dir.to_path_buf()),
            session_host,
            session_ports: args.session_ports,
            session_template: SessionConfig { automatch: None, ..cfg.clone() },
            automatch: AutomatchConfig {
                mirror_after_ms: args.mirror_after_secs.map(|s| s * 1000),
                vs_ai_fill_ms: args.vs_ai_fill_secs.saturating_mul(1000),
                ..AutomatchConfig::default()
            },
            automatch_countdown_ms: args.automatch_countdown_secs.saturating_mul(1000),
            geoip: geoip.map(Arc::new),
            expected_stats_hash: args.ranked_stats(),
            ..MatchmakerConfig::default()
        },
    )?;
    match args.ranked_stats() {
        Some(hash) => println!("automatch asks for the unit stats {}", short_hash(&hash)),
        None => println!("automatch takes any unit stats (--allow-any-stats)"),
    }
    println!(
        "matchmaker on {} (match browser, automatch 1v1-4v4, ladder in {})",
        mm.local_addr(),
        data_dir.join(poz2_net::ladder::LADDER_FILE).display()
    );
    Ok(Some(mm))
}

fn log(event: &ServerEvent) {
    match event {
        ServerEvent::PlayerJoined { player_id, name } => {
            println!("join: {name} (seat {player_id})")
        }
        ServerEvent::PlayerLeft { player_id, name } => println!("left: {name} (seat {player_id})"),
        ServerEvent::PlayerReconnected { player_id, name } => {
            println!("reconnect: {name} (seat {player_id})");
        }
        ServerEvent::SpectatorJoined { name } => println!("spectator: {name}"),
        ServerEvent::AiTakeover { player_id, enabled } => {
            let word = if *enabled { "takes over" } else { "hands back" };
            println!("ai {word} seat {player_id}");
        }
        ServerEvent::DesyncDetected {
            tick,
            player_id,
            expected,
            got,
        } => {
            println!("desync: seat {player_id} tick {tick} got {got:016x} expected {expected:016x}")
        }
        ServerEvent::Resynced {
            player_id,
            tick,
            reason,
        } => println!("resynced: {player_id:?} at tick {tick} ({reason:?})"),
        ServerEvent::DraftStarted { mode } => println!("draft started: {mode:?}"),
        ServerEvent::MatchStarted { match_id, map } => {
            println!(
                "match {match_id:016x} started on {}",
                map.as_deref().unwrap_or("?")
            );
        }
        ServerEvent::Paused { paused, by } => println!("pause={paused} by seat {by}"),
        ServerEvent::MatchFinished { winning_team } => {
            println!("match finished: team {winning_team} won")
        }
        ServerEvent::EloUpdated(changes) => println!("elo updated for {} players", changes.len()),
        ServerEvent::ReplaySaved(path) => println!("replay archived: {}", path.display()),
        ServerEvent::Rematch { swap_sides } => println!("rematch (swap sides: {swap_sides})"),
        ServerEvent::AutomatchDodged { dodgers, stayers } => {
            println!("automatch called off by [{}]; still there: [{}]", dodgers.join(", "), stayers.join(", "));
        }
        ServerEvent::Log(line) => println!("{line}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spectators_are_two_minutes_behind_unless_told_otherwise() {
        let delay = |args: &[&str]| Args::parse_from(std::iter::once(&"poz2-server").chain(args)).spectator_delay_secs;
        assert_eq!(delay(&[]) * u64::from(poz2_sim::SIM_TICK_HZ), poz2_net::SPECTATOR_DELAY_TICKS);
        assert_eq!(delay(&["--spectator-delay-secs", "30"]), 30);
    }

    #[test]
    fn a_coin_decides_the_map_sides_unless_told_otherwise() {
        let parse = |args: &[&str]| Args::try_parse_from(std::iter::once(&"poz2-server").chain(args));
        assert_eq!(parse(&[]).unwrap().map_sides, MapSides::Random);
        assert_eq!(parse(&["--map-sides", "standard"]).unwrap().map_sides, MapSides::Standard);
        assert!(parse(&["--map-sides", "north"]).is_err());
    }

    #[test]
    fn a_coin_decides_who_is_the_allies_unless_told_otherwise() {
        let parse = |args: &[&str]| Args::try_parse_from(std::iter::once(&"poz2-server").chain(args));
        assert_eq!(parse(&[]).unwrap().army_sides, ArmySides::Random);
        assert_eq!(parse(&["--army-sides", "axis-first"]).unwrap().army_sides, ArmySides::AxisFirst);
        assert_eq!(parse(&["--army-sides", "Allies-First"]).unwrap().army_sides, ArmySides::AlliesFirst);
        assert!(parse(&["--army-sides", "german"]).is_err());
    }

    #[test]
    fn matched_players_meet_for_thirty_seconds_unless_told_otherwise() {
        let parse = |args: &[&str]| Args::parse_from(std::iter::once(&"poz2-server").chain(args));
        assert_eq!(parse(&[]).automatch_countdown_secs * 1000, MatchmakerConfig::default().automatch_countdown_ms);
        assert_eq!(parse(&[]).vs_ai_fill_secs * 1000, AutomatchConfig::default().vs_ai_fill_ms);
        assert_eq!(parse(&["--automatch-countdown-secs", "0"]).automatch_countdown_secs, 0);
        assert_eq!(parse(&["--geoip-csv", "ranges.csv"]).geoip_csv, Some(PathBuf::from("ranges.csv")));
    }

    #[test]
    fn automatch_asks_for_the_retail_stats_unless_told_otherwise() {
        let parse = |args: &[&str]| Args::try_parse_from(std::iter::once(&"poz2-server").chain(args));
        assert_eq!(parse(&[]).unwrap().ranked_stats().as_deref(), Some(OFFICIAL_VANILLA_STATS_HASH));
        let own = "AB".repeat(32);
        let chosen = parse(&["--expected-stats-hash", &own]).unwrap();
        assert_eq!(chosen.ranked_stats(), Some(own.to_lowercase()));
        assert_eq!(parse(&["--allow-any-stats"]).unwrap().ranked_stats(), None);
        assert!(parse(&["--expected-stats-hash", "c9a646cd"]).is_err());
        assert!(parse(&["--expected-stats-hash", ""]).is_err());
    }

    #[test]
    fn m78_server_port_ranges_parse() {
        assert_eq!(parse_ports("7800-7899"), Ok((7800, 7899)));
        assert!(parse_ports("7899-7800").is_err());
        assert!(parse_ports("7800").is_err());
        assert_eq!(parse_size("1v1"), Ok(TeamSize::OneVOne));
    }

    #[test]
    fn m76_server_keeps_a_legacy_data_folder_until_a_new_one_exists() {
        let root = std::env::temp_dir().join(format!("poz2-server-dirs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (new, old) = (root.join("poz2"), root.join("opencoh2"));
        assert_eq!(pick_server_data_dir(&new, &old), new);
        std::fs::create_dir_all(&old).unwrap();
        assert_eq!(pick_server_data_dir(&new, &old), old);
        std::fs::create_dir_all(&new).unwrap();
        assert_eq!(pick_server_data_dir(&new, &old), new);
        let _ = std::fs::remove_dir_all(root);
    }
}
