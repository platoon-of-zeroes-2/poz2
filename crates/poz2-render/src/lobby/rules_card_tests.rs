//! What the Match Rules card says; its place in the lobby is tested with the pane
//! ([`super::super::match_pane`]).

use poz2_net::{SessionLobby, SessionPhase, TeamSize};

use super::*;

const STANDARD: &str = "Match Rules: Standard (All Default)";

fn lobby() -> LobbyState {
    LobbyState::new(Vec::new(), "maps/test.sgb", true)
}

/// `Name: value` of everything that is not standard.
fn told(state: &LobbyState) -> Vec<String> {
    lobby_changes(state).iter().map(|c| format!("{}: {}", c.name, c.value)).collect()
}

fn mod_record(id: &str, kind: ModKind, tuning: Option<ModTuningPatch>) -> poz2_vfs::ModRecord {
    poz2_vfs::ModRecord {
        manifest: poz2_vfs::ModManifest {
            id: id.into(),
            name: format!("Mod {id}"),
            version: "1.0.0".into(),
            author: String::new(),
            description: String::new(),
            priority: 100,
            enabled: true,
            mod_type: kind,
        },
        origin: poz2_vfs::ModOrigin::Native,
        root: PathBuf::from(id),
        tuning,
        sga_paths: Vec::new(),
        loose_overlay: false,
    }
}

/// A room on a server that plays by `rules`, its sides swapped.
pub(in crate::lobby) fn room(rules: MatchRules) -> SessionLobby {
    SessionLobby {
        session_id: 9,
        team_size: TeamSize::TwoVTwo,
        phase: SessionPhase::Lobby,
        map: None,
        seats: Vec::new(),
        lobby_host: Some(1),
        spectators: Vec::new(),
        draft: None,
        sides_swapped: true,
        sides_randomized: false,
        match_id: 1,
        seed: 7,
        paused: false,
        tick_hz: 0,
        hash_interval: 8,
        rules,
        automatch_countdown_ms: None,
        launch_countdown_ms: None,
        is_automatch: false,
        server_build: String::new(),
        listed: true,
    }
}

#[test]
fn a_new_lobby_is_one_line() {
    let state = lobby();
    assert_eq!(told(&state), [""; 0]);
    assert_eq!((title(0).as_str(), lines(&[], FEWEST_LINES)), (STANDARD, Vec::new()));
    assert!(hint(&state, &[]).body.starts_with("Every rule"));
}

/// Every rule of the sheet, clicked to its next value, is a line with the words of the sheet,
/// and Reset takes it off the card again.
#[test]
fn every_rule_of_the_sheet_is_listed_once_it_differs() {
    for field in MatchRuleField::ALL {
        let mut state = lobby();
        if field == MatchRuleField::Extra(ExtraRule::WavesToWin) {
            state.cycle_match_rule(MatchRuleField::Extra(ExtraRule::CoopWaves));
        }
        state.cycle_match_rule(field);
        let line = format!("{}: {}", field.label(), match_rule_value_text(&state.shown_rules(), field));
        assert!(told(&state).contains(&line), "{field:?}: {line} in {:?}", told(&state));
        apply_button(&mut state, LobbyButton::ResetRules);
        assert_eq!(told(&state), [""; 0], "{field:?}");
    }
}

#[test]
fn what_the_lobby_itself_sets_is_listed_too() {
    let mut state = lobby();
    state.apply_m41_button(M41LobbyButton::Fog);
    state.apply_m41_button(M41LobbyButton::MapSides);
    match_rules_sheet::cycle_watch_policy(&mut state);
    let told_now = told(&state);
    assert_eq!(told_now[0], "Fog of War: Off (map revealed)");
    assert!(told_now[1].starts_with("Map Sides: "), "{told_now:?}");
    assert!(told_now[2].starts_with(WATCH_LABEL), "{told_now:?}");
    apply_button(&mut state, LobbyButton::ResetRules);
    assert_eq!(told(&state), [""; 0]);
}

/// Mods that change numbers say which; maps and looks are no rules.
#[test]
fn mods_are_named_with_what_they_change_for_everybody() {
    let patch = ModTuningPatch {
        popcap_override: Some(150.0),
        vp_start_override: Some(750.0),
        fuel_income_mult: Some(1.5),
        damage_mult: Some(1.0),
        ..Default::default()
    };
    let mods = vec![
        mod_record("big", ModKind::TuningPack, Some(patch)),
        mod_record("isle", ModKind::MapPack, None),
        mod_record("paint", ModKind::AssetOverride, None),
    ];
    let mut state = lobby().with_mod_registry(poz2_vfs::ModRegistry { mods });
    state.lobby.active_mods = vec!["pack@1.0.0".into()];
    let told_now = told(&state);
    for line in ["Population Cap: 150", "Starting Victory Points: 750", "Fuel Income: 1.5x", "Active Mods: pack@1.0.0, Mod big"] {
        assert!(told_now.iter().any(|l| l == line), "{line} in {told_now:?}");
    }
    assert!(!told_now.iter().any(|l| l.starts_with("Damage")), "{told_now:?}");
    state.toggle_mod("big");
    assert!(told(&state).contains(&"Active Mods: pack@1.0.0".to_string()));
}

#[test]
fn computers_that_are_not_standard_are_told_by_skill() {
    let mut state = lobby();
    resize_slots(&mut state.lobby, 4, "Player");
    add_cpu(&mut state, 0);
    let skill = |state: &LobbyState| told(state).into_iter().find(|l| l.starts_with("AI Skill"));
    assert_eq!(skill(&state), None, "{:?}", told(&state));
    let cpus: Vec<PlayerId> =
        state.lobby.slots.iter().filter(|s| s.controller == SlotController::TacticalAi).map(|s| s.player_id).collect();
    assert_eq!(cpus.len(), 2);
    let level = AiLevel::new(AiLevel::DEFAULT + 1).get();
    state.profiles.set_seat_ai_level(cpus[1], AiLevel::DEFAULT);
    state.profiles.set_seat_ai_level(cpus[0], level);
    let both = skill(&state).expect("one of two is stronger");
    assert!(both.contains(&format!("1 x Lvl {} (", AiLevel::DEFAULT)) && both.contains(&format!("1 x Lvl {level} (")), "{both}");
    state.profiles.set_seat_ai_level(cpus[1], level);
    assert_eq!(skill(&state), Some(format!("AI Skill: Lvl {level} ({})", ai_level_tier(level))));
}

/// A guest used to read nothing of the mods on the host's list, and their own ones instead.
#[test]
fn a_guest_reads_the_hosts_mods_and_not_their_own() {
    let tuned = |id: &str, patch: ModTuningPatch| {
        lobby().with_mod_registry(poz2_vfs::ModRegistry { mods: vec![mod_record(id, ModKind::TuningPack, Some(patch))] })
    };
    let big = ModTuningPatch { popcap_override: Some(150.0), fuel_income_mult: Some(1.5), ..Default::default() };
    let mut host = tuned("big", big);
    host.lobby.tuning_mods = announced_tuning(&host);
    assert_eq!(host.lobby.tuning_mods.names, ["Mod big 1.0.0"]);
    let listener = NetHost::bind("127.0.0.1:0", host.lobby.clone()).unwrap();
    let client = poz2_net::NetClient::connect(&listener.local_addr().unwrap().to_string(), "Bob", None).unwrap();

    let mut guest = tuned("mine", ModTuningPatch { popcap_override: Some(60.0), ..Default::default() });
    guest.lobby = listener.lobby();
    guest.net = NetMode::Client { client, assigned_player_id: Some(2), rejoin_token: None };
    let told_now = told(&guest);
    for line in ["Population Cap: 150", "Fuel Income: 1.5x", "Active Mods: Mod big 1.0.0"] {
        assert!(told_now.iter().any(|l| l == line), "{line} in {told_now:?}");
    }
    // Any number may come from another machine, but not at any length.
    let endless = ModTuningPatch { popcap_override: Some(f64::MAX), damage_mult: Some(f64::MIN_POSITIVE), ..Default::default() };
    guest.lobby.tuning_mods = TuningMods::new([], endless);
    assert!(told(&guest).iter().all(|line| line.len() < 80), "{:?}", told(&guest));
}

/// A guest reads the host's rules, not the ones saved for matches of their own.
#[test]
fn a_guest_sees_the_rules_of_the_host() {
    let mut host = lobby();
    host.cycle_match_rule(MatchRuleField::VictoryMode);
    host.cycle_match_rule(MatchRuleField::TransferTax);
    host.host_bind_addr = "127.0.0.1:0".into();
    host_match(&mut host);
    let NetMode::Host(net) = &host.net else { panic!("{}", host.status_text) };
    let mut guest = lobby();
    guest.cycle_match_rule(MatchRuleField::Resources);
    guest.lobby = net.lobby();
    let client = poz2_net::NetClient::connect(&net.local_addr().unwrap().to_string(), "Bob", None).unwrap();
    guest.net = NetMode::Client { client, assigned_player_id: Some(2), rejoin_token: None };
    let rules = |state: &LobbyState| {
        let named = |l: &String| MatchRuleField::ALL.iter().any(|f| l.starts_with(f.label()));
        told(state).into_iter().filter(named).collect::<Vec<_>>()
    };
    assert_eq!(rules(&host).len(), 2, "{:?}", told(&host));
    assert_eq!(rules(&guest), rules(&host));
}

/// A room on a server: its own rules, and none of this player's packs, which stay out of it.
#[test]
fn a_server_room_shows_its_own_rules() {
    let mut rules = MatchRules::lobby_default();
    rules.allow_unit_transfer = !rules.allow_unit_transfer;
    let mut session = room(rules);
    let mut state = lobby();
    session_view::project(&mut state, &session, Some(2));
    state.lobby.active_mods = vec!["mine@1.0.0".into()];
    let changes = lobby_changes(&state);
    assert_eq!(changes.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), [MatchRuleField::UnitTransfers.label()]);
    assert!(hint(&state, &changes).body.contains("by the host or by the server's coin"), "an older server does not say");
    session.server_build = poz2_version::wire_version();
    let mut whose = |randomized: bool, automatch: bool| {
        (session.sides_randomized, session.is_automatch) = (randomized, automatch);
        session_view::project(&mut state, &session, Some(2));
        hint(&state, &[]).body.lines().last().unwrap().to_string()
    };
    assert_eq!(whose(true, true), "Map sides are swapped, by the server.");
    assert_eq!(whose(true, false), "Map sides are swapped, by the server's coin.");
    assert_eq!(whose(false, false), "Map sides are swapped, by the host.");
    session.sides_swapped = false;
    session.rules = MatchRules::lobby_default();
    session_view::project(&mut state, &session, Some(2));
    assert_eq!(told(&state), [""; 0]);
}

#[test]
fn a_long_list_ends_in_how_many_more() {
    let changes: Vec<Change> = (0..6).map(|n| Change::new(format!("Rule {n}"), "x")).collect();
    let names = |n: usize| lines(&changes[..n], FEWEST_LINES).into_iter().map(|c| c.name).collect::<Vec<_>>();
    assert_eq!(names(1), ["Rule 0", REST]);
    assert_eq!(names(FEWEST_LINES), ["Rule 0", "Rule 1", "Rule 2", "Rule 3", REST]);
    assert_eq!(names(6), ["Rule 0", "Rule 1", "Rule 2", "+3 more", REST]);
    assert_eq!(lines(&changes, 6).len(), 7, "a taller window has room for all of them");
}
