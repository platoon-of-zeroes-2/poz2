//! The Custom Match lobby remembers its last setup.
//!
//! `last_lobby.json` holds the map, every seat (team, army, who plays it, CPU skill and
//! personality), the match rules and the local player's equipped commanders and intel
//! bulletins. The lobby writes it whenever one of those changes
//! ([`LobbyState::save_last_lobby_if_changed`]) and reads it back on the next start
//! ([`LobbyState::with_last_lobby_file`]), so the player opens the game on the match they
//! last set up.
//!
//! The file lives in the per-user config folder, never in the repository:
//!
//! | OS | File |
//! | --- | --- |
//! | Windows | `%APPDATA%\poz2\last_lobby.json` |
//! | Linux and other Unix | `$XDG_CONFIG_HOME/poz2/last_lobby.json`, else `~/.config/poz2/last_lobby.json` |
//!
//! `$POZ2_LAST_LOBBY_PATH` names the file outright; a portable install (`$POZ2_DATA_DIR`)
//! keeps it in its data folder with everything else.
//!
//! A missing, unreadable or damaged file is the default lobby. A saved map that this
//! install no longer lists, an unknown army or a seat the map has no room for is dropped
//! on its own; the rest of the setup still loads.

use std::path::{Path, PathBuf};

use poz2_vfs::paths::HostOs;
use serde::{Deserialize, Serialize};

use super::*;

/// Environment override for `last_lobby.json` (tests and portable installs).
pub const LAST_LOBBY_PATH_ENV: &str = "POZ2_LAST_LOBBY_PATH";
/// The file's name in the config folder.
pub const LAST_LOBBY_FILE: &str = "last_lobby.json";
/// Schema version written into the file.
pub const LAST_LOBBY_VERSION: u32 = 1;

/// Who plays a saved seat.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SavedSeatKind {
    /// The local player. Other people's seats are saved [`SavedSeatKind::Open`]: they are
    /// not there on the next start.
    Human,
    /// A Tactical AI.
    Cpu,
    /// An LLM-driven AI ([`SavedSeat::llm_model`]).
    Llm,
    /// Nobody: an open seat.
    #[default]
    Open,
}

/// One seat of the saved lobby, in seat order.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedSeat {
    pub player_id: u8,
    pub team: u8,
    /// Army code (`soviet`, `german`, `aef`, `west_german`, `british`).
    pub faction: String,
    pub controller: SavedSeatKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub llm_model: Option<String>,
    /// CPU skill, 1-20.
    pub ai_level: u8,
    /// CPU personality (a replay playstyle id); `None` is the Standard AI.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub personality: Option<String>,
}

/// The lobby setup `last_lobby.json` holds.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedLobbySetup {
    pub version: u32,
    /// Catalog path of the selected map.
    pub map_path: String,
    pub seats: Vec<SavedSeat>,
    /// Victory, Resources, Start Positions, Resource / Unit Transfers, Transfer Tax,
    /// Orders While Paused and Walk-in Trenches.
    pub rules: poz2_sim::MatchRules,
    /// The local player's equipped commanders (retail `server_id`).
    pub commanders: [u32; 3],
    /// The local player's equipped intel bulletins (retail `server_id`).
    pub bulletins: [Option<u32>; 3],
}

impl Default for SavedLobbySetup {
    fn default() -> Self {
        Self {
            version: LAST_LOBBY_VERSION,
            map_path: String::new(),
            seats: Vec::new(),
            rules: poz2_sim::MatchRules::default(),
            commanders: [0; 3],
            bulletins: [None; 3],
        }
    }
}

impl SavedLobbySetup {
    /// The setup `state`'s lobby shows now.
    pub fn capture(state: &LobbyState) -> Self {
        let local = local_slot_index(state);
        let seats = state
            .lobby
            .slots
            .iter()
            .enumerate()
            .map(|(idx, slot)| {
                let (controller, llm_model) = match &slot.controller {
                    SlotController::Human { .. } if idx == local => (SavedSeatKind::Human, None),
                    SlotController::Human { .. } | SlotController::Empty => (SavedSeatKind::Open, None),
                    SlotController::TacticalAi => (SavedSeatKind::Cpu, None),
                    SlotController::LlmAi { model } => (SavedSeatKind::Llm, Some(model.clone())),
                };
                SavedSeat {
                    player_id: slot.player_id,
                    team: slot.team,
                    faction: slot.faction_code.clone(),
                    controller,
                    llm_model,
                    // Only a CPU seat has a skill of its own.
                    ai_level: if seat_is_ai(&slot.controller) {
                        state.seat_ai_level_shown(slot)
                    } else {
                        poz2_net::default_ai_level()
                    },
                    personality: state.seat_archetypes.get(&slot.player_id).cloned(),
                }
            })
            .collect();
        let mut rules = state.active_match_rules();
        // Filled per launch from the Team Pick claims; never part of the setup.
        rules.team_start_assignments.clear();
        Self {
            version: LAST_LOBBY_VERSION,
            map_path: state.selected_map_path.clone(),
            seats,
            rules,
            commanders: state.local_retail_commanders,
            bulletins: state.local_retail_bulletins,
        }
    }

    /// Read `path`. `None` for a missing, unreadable or damaged file, or one that names no
    /// map and no seat.
    pub fn load_from(path: &Path) -> Option<Self> {
        let bytes = std::fs::read(path).ok()?;
        let mut setup = serde_json::from_slice::<Self>(&bytes).ok()?;
        if setup.map_path.trim().is_empty() && setup.seats.is_empty() {
            return None;
        }
        setup.rules = setup.rules.sanitized();
        setup.rules.team_start_assignments.clear();
        Some(setup)
    }

    /// Pretty JSON, written to a sibling temp file and renamed over `path`, so a crash
    /// mid-write never leaves half a file.
    pub fn save_to(&self, path: &Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)?;
        }
        let json = serde_json::to_vec_pretty(self)
            .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidData, err))?;
        let mut tmp = path.as_os_str().to_owned();
        tmp.push(".tmp");
        let tmp = PathBuf::from(tmp);
        std::fs::write(&tmp, json)?;
        std::fs::rename(&tmp, path)
    }
}

/// The environment values `last_lobby.json`'s place depends on.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LastLobbyEnv {
    /// `$POZ2_LAST_LOBBY_PATH`.
    pub explicit: Option<std::ffi::OsString>,
    /// `$POZ2_DATA_DIR` (or the pre-rebrand `$OPENCOH2_DATA_DIR`): a portable install.
    pub data_dir: Option<std::ffi::OsString>,
    pub xdg_config_home: Option<std::ffi::OsString>,
    pub home: Option<std::ffi::OsString>,
    pub appdata: Option<std::ffi::OsString>,
    pub userprofile: Option<std::ffi::OsString>,
}

impl LastLobbyEnv {
    /// Read the live process environment.
    pub fn from_process() -> Self {
        let var = |name: &str| std::env::var_os(name);
        Self {
            explicit: var(LAST_LOBBY_PATH_ENV),
            data_dir: var(poz2_vfs::paths::DATA_DIR_ENV).or_else(|| var(poz2_vfs::paths::LEGACY_DATA_DIR_ENV)),
            xdg_config_home: var("XDG_CONFIG_HOME"),
            home: var("HOME"),
            appdata: var("APPDATA"),
            userprofile: var("USERPROFILE"),
        }
    }
}

/// Where `last_lobby.json` lives for `os` and `vars` (the table in the module docs).
/// `None` when no home folder is known.
pub fn last_lobby_path_from(os: HostOs, vars: &LastLobbyEnv) -> Option<PathBuf> {
    let set = |value: &Option<std::ffi::OsString>| value.as_ref().filter(|v| !v.is_empty()).map(PathBuf::from);
    if let Some(path) = set(&vars.explicit) {
        return Some(path);
    }
    if let Some(dir) = set(&vars.data_dir) {
        return Some(dir.join(LAST_LOBBY_FILE));
    }
    let dir = match os {
        HostOs::Windows => set(&vars.appdata)
            .or_else(|| set(&vars.userprofile).map(|p| p.join("AppData").join("Roaming")))
            .or_else(|| set(&vars.home))?,
        // The XDG spec ignores relative values.
        HostOs::Unix => set(&vars.xdg_config_home)
            .filter(|p| p.is_absolute())
            .or_else(|| set(&vars.home).or_else(|| set(&vars.userprofile)).map(|home| home.join(".config")))?,
    };
    Some(dir.join(poz2_vfs::paths::DATA_DIR_NAME).join(LAST_LOBBY_FILE))
}

/// Where the running client keeps `last_lobby.json`. Unit-test builds return `None`, so
/// tests never read or write the player's real setup.
pub fn default_last_lobby_path() -> Option<PathBuf> {
    if cfg!(test) {
        return None;
    }
    last_lobby_path_from(HostOs::current(), &LastLobbyEnv::from_process())
}

/// `loadout` when it is one `faction` can field as saved: three different commanders of
/// that army, and bulletins the army can equip, none twice.
fn valid_saved_loadout(loadout: FactionLoadout, faction: Faction) -> Option<FactionLoadout> {
    let commanders_ok = (0..3).all(|slot| {
        let id = loadout.commanders[slot];
        RetailCommander::by_server_id(id).is_some_and(|row| row.faction == faction)
            && !loadout.commanders[..slot].contains(&id)
    });
    let bulletins_ok = (0..3).all(|slot| match loadout.bulletins[slot] {
        None => true,
        id => bulletin_equippable(id, faction) && !loadout.bulletins[..slot].contains(&id),
    });
    (commanders_ok && bulletins_ok).then_some(loadout)
}

/// Put `saved` on `state`'s lobby: the map (when `restore_map` and this install lists
/// it), the seats the map has room for, the CPU skills and personalities, the match rules
/// and, when the profile has no loadout for the local army, the saved commanders and
/// bulletins. Only an offline lobby is restored. Returns whether anything was applied.
pub fn apply_saved_setup(state: &mut LobbyState, saved: &SavedLobbySetup, restore_map: bool) -> bool {
    if !matches!(state.net, NetMode::Offline) {
        return false;
    }
    // The map: only one this install lists. Its size sets how many seats there are.
    let listed = |state: &LobbyState, path: &str| {
        state.catalog.iter().find(|e| e.scenario_path == path).map(|e| e.max_players as usize)
    };
    if restore_map
        && !saved.map_path.is_empty()
        && let Some(_) = listed(state, &saved.map_path)
    {
        state.selected_map_path.clone_from(&saved.map_path);
        state.draft_map_path.clone_from(&saved.map_path);
        state.lobby.map_path.clone_from(&saved.map_path);
    }
    let same_map = saved.map_path == state.selected_map_path;
    let max_players = listed(state, &state.selected_map_path)
        .unwrap_or(state.lobby.slots.len())
        .clamp(2, MAX_SLOTS);
    // Seats are saved for their map: another map keeps its own default seats.
    if same_map && !saved.seats.is_empty() {
        let mut slots: Vec<LobbySlot> = Vec::new();
        let mut human_seated = false;
        for (index, seat) in saved.seats.iter().take(max_players).enumerate() {
            // `resize_slots`'s rule: seats alternate teams, so each side owns four.
            let team = (index as u8) % 2;
            let player_id = if seat.player_id != 0 && slots.iter().all(|s| s.player_id != seat.player_id) {
                seat.player_id
            } else {
                fresh_player_id(&slots)
            };
            let faction_code = match Faction::from_code(&seat.faction) {
                Some(faction) => faction.code().to_string(),
                None => default_faction(team).to_string(),
            };
            let controller = match seat.controller {
                SavedSeatKind::Human if !human_seated => {
                    human_seated = true;
                    SlotController::Human { name: state.player_name.clone(), connected: true }
                }
                SavedSeatKind::Human | SavedSeatKind::Open => SlotController::Empty,
                SavedSeatKind::Cpu => SlotController::TacticalAi,
                SavedSeatKind::Llm => match seat.llm_model.as_deref().filter(|m| !m.trim().is_empty()) {
                    Some(model) => SlotController::LlmAi { model: model.to_string() },
                    None => SlotController::TacticalAi,
                },
            };
            let ai_seat = seat_is_ai(&controller);
            slots.push(LobbySlot {
                player_id,
                team,
                faction_code,
                controller,
                ready: false,
                ai_level: if ai_seat {
                    AiLevel::new(seat.ai_level).get()
                } else {
                    poz2_net::default_ai_level()
                },
                client_version: String::new(),
                ai_persona: String::new(),
                commanders: Vec::new(),
                bulletins: Vec::new(),
            });
        }
        // The local commander always has a seat: the first one when the file names none.
        if !human_seated && let Some(first) = slots.first_mut() {
            first.controller = SlotController::Human { name: state.player_name.clone(), connected: true };
        }
        state.lobby.slots = slots;
        resize_slots(&mut state.lobby, max_players, &state.player_name);
        // CPU skills and personalities, by the seat they were saved on.
        state.seat_archetypes.clear();
        for (index, seat) in saved.seats.iter().take(max_players).enumerate() {
            let slot = &state.lobby.slots[index];
            if !seat_is_ai(&slot.controller) {
                continue;
            }
            let player_id = slot.player_id;
            state.profiles.seat_ai_levels.insert(player_id, AiLevel::new(seat.ai_level).get());
            if let Some(id) = seat.personality.as_ref().filter(|id| !id.is_empty()) {
                state.seat_archetypes.insert(player_id, id.clone());
                clear_incompatible_archetype(state, index);
            }
        }
    } else {
        resize_slots(&mut state.lobby, max_players, &state.player_name);
    }
    state.profiles.match_rules = saved.rules.sanitized();
    state.profiles.match_rules.team_start_assignments.clear();
    // The loadout: the profile's own copy for this army wins; the saved one fills in
    // when the profile has none (a new or lost `profiles.json`).
    let faction = local_faction(state);
    let from_file = state
        .profiles
        .loadout(faction)
        .is_none()
        .then(|| valid_saved_loadout(FactionLoadout { commanders: saved.commanders, bulletins: saved.bulletins }, faction))
        .flatten();
    state.loadout_faction = None;
    reconcile_loadout(state);
    if let Some(loadout) = from_file {
        state.local_retail_commanders = loadout.commanders;
        state.local_retail_bulletins = loadout.bulletins;
        sync_legacy_commanders(state);
        remember_loadout(state, faction);
    }
    state.team_start_picks.clear();
    reveal_selected(state);
    true
}

impl LobbyState {
    /// Keep the lobby's setup in `path` from now on, and first put the setup saved there
    /// (if any) back on the lobby. `restore_map` is off when the player named a map on
    /// the command line: that map stays, the rest of the setup still loads. `None` keeps
    /// the setup in memory only.
    pub fn with_last_lobby_file(mut self, path: Option<PathBuf>, restore_map: bool) -> Self {
        if let Some(saved) = path.as_deref().and_then(SavedLobbySetup::load_from)
            && apply_saved_setup(&mut self, &saved, restore_map)
        {
            self.status_text = format!("Restored your last match setup on {}.", selected_title(&self));
        }
        // The lobby as it opens is the baseline: the file is written at the player's
        // first change, never at start (a damaged file stays as it was until then).
        self.last_lobby_saved = path.is_some().then(|| SavedLobbySetup::capture(&self));
        self.last_lobby_path = path;
        self
    }

    /// Whether the lobby is showing a setup of the player's own to remember: the open
    /// Custom Match menu, offline or hosting, with no launch or replay on its way.
    fn last_lobby_is_live(&self) -> bool {
        self.open
            && matches!(self.net, NetMode::Offline | NetMode::Host(_))
            && self.pending_launch.is_none()
            && self.pending_replay.is_none()
            && self.pending_server_session.is_none()
            && self.session_draft.is_none()
            && self.session_view.is_none()
            && !self.loading_visible
    }

    /// Write `last_lobby.json` when the map, a seat, a rule or the loadout changed since
    /// the last write. Returns whether the file was written.
    pub fn save_last_lobby_if_changed(&mut self) -> bool {
        let Some(path) = self.last_lobby_path.clone() else {
            return false;
        };
        if !self.last_lobby_is_live() {
            return false;
        }
        let now = SavedLobbySetup::capture(self);
        if self.last_lobby_saved.as_ref() == Some(&now) {
            return false;
        }
        let written = now.save_to(&path);
        // Remembered either way, so a read-only folder is reported once, not every frame.
        self.last_lobby_saved = Some(now);
        match written {
            Ok(()) => true,
            Err(err) => {
                self.status_text = format!("Could not save the match setup ({err}).");
                false
            }
        }
    }
}

/// Keep `last_lobby.json` in step with the lobby (see [`LobbyState::save_last_lobby_if_changed`]).
pub fn persist_last_lobby_setup(lobby: Option<ResMut<LobbyState>>) {
    let Some(mut lobby) = lobby else { return };
    // Read through `bypass_change_detection`: an unchanged lobby stays unchanged.
    let state = lobby.bypass_change_detection();
    if state.last_lobby_path.is_none() || !state.last_lobby_is_live() {
        return;
    }
    if state.last_lobby_saved.as_ref() == Some(&SavedLobbySetup::capture(state)) {
        return;
    }
    lobby.save_last_lobby_if_changed();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(path: &str, name: &str, players: u32) -> MapCatalogEntry {
        MapCatalogEntry {
            scenario_path: path.to_string(),
            display_name: name.to_string(),
            max_players: players,
            is_winter: false,
            lobby_visible: true,
            vp_count: 3,
            fuel_count: 2,
            mun_count: 1,
            minimap_path: None,
        }
    }

    fn catalog() -> Vec<MapCatalogEntry> {
        vec![entry("maps/duel.sgb", "Duel", 2), entry("maps/big.sgb", "Big Field", 6), entry("maps/huge.sgb", "Huge", 8)]
    }

    /// A scratch file of this test's own, in a folder that goes away with the test run.
    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("poz2-m81-last-lobby-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir.join("config").join("poz2").join(LAST_LOBBY_FILE)
    }

    fn open_lobby(path: &Path) -> LobbyState {
        LobbyState::new(catalog(), "maps/duel.sgb", true).with_last_lobby_file(Some(path.to_path_buf()), true)
    }

    /// The whole setup survives a restart: the map, each seat's team, army, controller,
    /// CPU skill and personality, and every match rule.
    #[test]
    fn m81_last_lobby_round_trips_map_roster_and_rules() {
        let path = scratch("round-trip");
        let mut state = open_lobby(&path);
        assert!(!path.exists(), "nothing is written before the player changes something");
        assert!(!state.save_last_lobby_if_changed());

        // The player picks a 6-seat map, fills seats, swaps an army and sets every rule.
        select_map(&mut state, "maps/big.sgb".into(), 6, "Big Field");
        assert_eq!(state.lobby.slots.len(), 6);
        add_cpu(&mut state, 0);
        add_cpu(&mut state, 1);
        edit_slot(&mut state, 0, SlotEdit::Faction(Faction::UsForces));
        edit_slot(&mut state, 1, SlotEdit::Faction(Faction::Okw));
        let cpu = state.lobby.slots[1].player_id;
        state.profiles.set_seat_ai_level(cpu, 17);
        let ally = state.lobby.slots[2].player_id;
        state.profiles.set_seat_ai_level(ally, 4);
        let rules = poz2_sim::MatchRules {
            victory_mode: poz2_sim::VictoryMode::VictoryPoints(1000),
            resource_rate: poz2_sim::ResourceRate::High,
            starting_positions: poz2_sim::StartingPositions::Random,
            allow_resource_transfer: true,
            resource_transfer_tax_pct: 30,
            allow_unit_transfer: true,
            allow_orders_while_paused: true,
            walk_in_trenches: true,
            ..poz2_sim::MatchRules::default()
        };
        assert!(state.set_match_rules(rules.clone()));
        assert!(state.save_last_lobby_if_changed(), "a changed setup is written");
        assert!(path.exists());
        assert!(!state.save_last_lobby_if_changed(), "and not written again while it stands");
        let wanted = SavedLobbySetup::capture(&state);
        let seats_before = state.lobby.slots.clone();

        // Next start: the default lobby (a 1v1 on the command line's map) takes it all back.
        let restored = open_lobby(&path);
        assert_eq!(restored.selected_map_path, "maps/big.sgb");
        assert_eq!(restored.lobby.map_path, "maps/big.sgb");
        assert_eq!(restored.draft_map_path, "maps/big.sgb");
        assert_eq!(restored.active_match_rules(), rules);
        assert_eq!(restored.lobby.slots.len(), 6);
        for (was, now) in seats_before.iter().zip(&restored.lobby.slots) {
            assert_eq!((was.player_id, was.team, &was.faction_code), (now.player_id, now.team, &now.faction_code));
            assert_eq!(
                std::mem::discriminant(&was.controller),
                std::mem::discriminant(&now.controller),
                "seat {}",
                was.player_id
            );
        }
        assert_eq!(restored.lobby.slots[0].faction_code, Faction::UsForces.code());
        assert_eq!(restored.lobby.slots[1].faction_code, Faction::Okw.code());
        assert!(matches!(restored.lobby.slots[0].controller, SlotController::Human { connected: true, .. }));
        assert!(matches!(restored.lobby.slots[2].controller, SlotController::TacticalAi));
        assert!(matches!(restored.lobby.slots[4].controller, SlotController::Empty));
        assert_eq!(restored.seat_ai_level_shown(&restored.lobby.slots[1]), 17);
        assert_eq!(restored.seat_ai_level_shown(&restored.lobby.slots[2]), 4);
        assert_eq!(SavedLobbySetup::capture(&restored), wanted, "the restored lobby is the saved one");
        assert!(restored.status_text.to_lowercase().contains("big field"), "{}", restored.status_text);

        // A later change is written too: the file always holds the lobby on screen.
        let mut restored = restored;
        assert!(!restored.save_last_lobby_if_changed(), "restoring alone rewrites nothing");
        assert!(restored.cycle_match_rule(MatchRuleField::WalkInTrenches));
        assert!(restored.save_last_lobby_if_changed());
        assert!(!SavedLobbySetup::load_from(&path).unwrap().rules.walk_in_trenches);
        let _ = std::fs::remove_dir_all(path.parent().unwrap().parent().unwrap().parent().unwrap());
    }

    /// A CPU personality and an LLM seat come back on their seats; a personality of an
    /// army the seat no longer fields is dropped.
    #[test]
    fn m81_last_lobby_restores_cpu_personalities_and_llm_seats() {
        let path = scratch("personality");
        let mut state = open_lobby(&path);
        let cpu = state.lobby.slots[1].player_id;
        let faction = Faction::from_code(&state.lobby.slots[1].faction_code).unwrap();
        let arch = AiArchetype {
            id: "replay-wolf".into(),
            player_name: "Wolf".into(),
            faction,
            games: 9,
            steps: Vec::new(),
            commander: None,
            bulletins: Vec::new(),
        };
        state.archetype_catalog = vec![arch.clone()];
        state.seat_archetypes.insert(cpu, "replay-wolf".into());
        assert!(state.save_last_lobby_if_changed());
        let saved = SavedLobbySetup::load_from(&path).unwrap();
        assert_eq!(saved.seats[1].personality.as_deref(), Some("replay-wolf"));
        assert_eq!(saved.seats[1].controller, SavedSeatKind::Cpu);

        let mut next = LobbyState::new(catalog(), "maps/duel.sgb", true);
        next.archetype_catalog = vec![arch];
        assert!(apply_saved_setup(&mut next, &saved, true));
        assert_eq!(next.seat_archetypes.get(&cpu).map(String::as_str), Some("replay-wolf"));

        // The same file on an install without that playstyle: Standard AI, seat kept.
        let mut bare = LobbyState::new(catalog(), "maps/duel.sgb", true);
        bare.archetype_catalog.clear();
        assert!(apply_saved_setup(&mut bare, &saved, true));
        assert!(bare.seat_archetypes.is_empty());
        assert!(matches!(bare.lobby.slots[1].controller, SlotController::TacticalAi));

        let mut llm = saved.clone();
        llm.seats[1].controller = SavedSeatKind::Llm;
        llm.seats[1].llm_model = Some("qwen2.5:7b".into());
        let mut next = LobbyState::new(catalog(), "maps/duel.sgb", true);
        assert!(apply_saved_setup(&mut next, &llm, true));
        assert_eq!(next.lobby.slots[1].controller, SlotController::LlmAi { model: "qwen2.5:7b".into() });
        let _ = std::fs::remove_dir_all(path.parent().unwrap().parent().unwrap().parent().unwrap());
    }

    /// A missing file, an empty one, half a file and plain rubbish all open the default
    /// lobby, are left as they are, and are replaced by the first real change.
    #[test]
    fn m81_missing_or_corrupt_last_lobby_file_is_safe() {
        let path = scratch("corrupt");
        let fresh = LobbyState::new(catalog(), "maps/duel.sgb", true);
        let default_setup = SavedLobbySetup::capture(&fresh);

        assert!(SavedLobbySetup::load_from(&path).is_none(), "missing file");
        let state = open_lobby(&path);
        assert_eq!(SavedLobbySetup::capture(&state), default_setup);
        assert!(!path.exists(), "opening the lobby creates no file");

        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        for junk in [&b""[..], b"{", b"not json at all", b"[1,2,3]", b"{\"map_path\": 7}", b"{}", b"\xff\xfe\x00"] {
            std::fs::write(&path, junk).unwrap();
            assert!(SavedLobbySetup::load_from(&path).is_none(), "{junk:?}");
            let mut state = open_lobby(&path);
            assert_eq!(SavedLobbySetup::capture(&state), default_setup, "{junk:?}");
            assert_eq!(std::fs::read(&path).unwrap(), junk, "a damaged file is not touched at start");
            // The first change replaces it with a good one.
            select_map(&mut state, "maps/huge.sgb".into(), 8, "Huge");
            assert!(state.save_last_lobby_if_changed());
            assert_eq!(SavedLobbySetup::load_from(&path).unwrap().map_path, "maps/huge.sgb");
        }

        // Well-formed but wrong: unknown fields are ignored, wrong values repaired.
        let odd = serde_json::json!({
            "version": 99,
            "map_path": "maps/gone.sgb",
            "future_field": {"x": 1},
            "seats": [
                {"player_id": 1, "team": 7, "faction": "martians", "controller": "human"},
                {"player_id": 1, "team": 0, "faction": "british", "controller": "cpu", "ai_level": 200},
                {"player_id": 0, "controller": "human"},
                {"player_id": 9, "faction": "soviet", "controller": "cpu"}
            ],
            "rules": {"resource_transfer_tax_pct": 250, "victory_mode": {"VictoryPoints": 0}}
        });
        std::fs::write(&path, serde_json::to_vec(&odd).unwrap()).unwrap();
        let saved = SavedLobbySetup::load_from(&path).expect("well-formed");
        assert!(saved.rules.resource_transfer_tax_pct <= 50);
        let state = open_lobby(&path);
        // The map is not in this install: the lobby keeps its own map and default seats.
        assert_eq!(state.selected_map_path, "maps/duel.sgb");
        assert_eq!(state.lobby.slots.len(), 2);
        assert_eq!(state.lobby.slots, fresh_slots_like(&fresh, &state));
        assert_eq!(state.active_match_rules(), saved.rules, "the rules still load");

        // The same seats on a map that is listed: repaired one by one.
        let mut on_map = saved.clone();
        on_map.map_path = "maps/big.sgb".into();
        let mut state = LobbyState::new(catalog(), "maps/duel.sgb", true);
        assert!(apply_saved_setup(&mut state, &on_map, true));
        let slots = &state.lobby.slots;
        assert_eq!(slots.len(), 6, "the map's own seat count");
        assert_eq!(slots.iter().map(|s| s.team).collect::<Vec<_>>(), vec![0, 1, 0, 1, 0, 1]);
        let mut ids: Vec<u8> = slots.iter().map(|s| s.player_id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), 6, "seat ids are unique and non-zero");
        assert!(!ids.contains(&0));
        assert!(Faction::from_code(&slots[0].faction_code).is_some(), "an unknown army falls back");
        assert_eq!(slots[1].faction_code, Faction::British.code());
        assert_eq!(slots[1].ai_level, AiLevel::new(200).get(), "skill clamped to 1-20");
        let humans = slots.iter().filter(|s| matches!(s.controller, SlotController::Human { .. })).count();
        assert_eq!(humans, 1, "exactly one local commander");
        assert!(matches!(slots[2].controller, SlotController::Empty), "a second human seat is open");

        // `restore_map` off (a map named on the command line): the map stays.
        let mut state = LobbyState::new(catalog(), "maps/duel.sgb", true);
        on_map.rules.walk_in_trenches = true;
        assert!(apply_saved_setup(&mut state, &on_map, false));
        assert_eq!(state.selected_map_path, "maps/duel.sgb");
        assert_eq!(state.lobby.slots.len(), 2);
        assert!(state.active_match_rules().walk_in_trenches);
        let _ = std::fs::remove_dir_all(path.parent().unwrap().parent().unwrap().parent().unwrap());
    }

    /// The default seats of `state`'s map, with `fresh`'s ids (both lobbies are new).
    fn fresh_slots_like(fresh: &LobbyState, state: &LobbyState) -> Vec<LobbySlot> {
        assert_eq!(fresh.lobby.slots.len(), state.lobby.slots.len());
        fresh.lobby.slots.clone()
    }

    /// A joined client's lobby is the host's: it is never saved over the player's own,
    /// and nothing is saved while the menu is closed or a launch is under way.
    #[test]
    fn m81_last_lobby_is_only_saved_from_the_players_own_open_lobby() {
        let path = scratch("own-lobby");
        let mut state = open_lobby(&path);
        select_map(&mut state, "maps/big.sgb".into(), 6, "Big Field");
        state.open = false;
        assert!(!state.save_last_lobby_if_changed(), "menu closed");
        state.open = true;
        state.loading_visible = true;
        assert!(!state.save_last_lobby_if_changed(), "a launch is loading");
        state.loading_visible = false;
        assert!(state.save_last_lobby_if_changed());
        // No file path (unit tests, captures): nothing is ever written.
        let mut memory_only = LobbyState::new(catalog(), "maps/duel.sgb", true);
        select_map(&mut memory_only, "maps/huge.sgb".into(), 8, "Huge");
        assert!(!memory_only.save_last_lobby_if_changed());
        assert!(default_last_lobby_path().is_none(), "tests never see the player's real file");
        let _ = std::fs::remove_dir_all(path.parent().unwrap().parent().unwrap().parent().unwrap());
    }

    /// `~/.config/poz2/last_lobby.json` on Linux, `%APPDATA%\poz2\last_lobby.json` on
    /// Windows, the override first, and a portable install's own folder.
    #[test]
    fn m81_last_lobby_path_follows_the_platform_config_folder() {
        let os = |s: &str| Some(std::ffi::OsString::from(s));
        let linux = LastLobbyEnv { home: os("/var/tmp/pat"), ..Default::default() };
        assert_eq!(
            last_lobby_path_from(HostOs::Unix, &linux),
            Some(PathBuf::from("/var/tmp/pat/.config/poz2/last_lobby.json"))
        );
        let xdg = LastLobbyEnv { xdg_config_home: os("/cfg"), ..linux.clone() };
        assert_eq!(last_lobby_path_from(HostOs::Unix, &xdg), Some(PathBuf::from("/cfg/poz2/last_lobby.json")));
        let relative = LastLobbyEnv { xdg_config_home: os("cfg"), ..linux.clone() };
        assert_eq!(last_lobby_path_from(HostOs::Unix, &relative), last_lobby_path_from(HostOs::Unix, &linux));
        let windows = LastLobbyEnv { appdata: os("C:/Users/pat/AppData/Roaming"), home: os("/ignored"), ..Default::default() };
        assert_eq!(
            last_lobby_path_from(HostOs::Windows, &windows),
            Some(PathBuf::from("C:/Users/pat/AppData/Roaming").join("poz2").join("last_lobby.json"))
        );
        let profile_only = LastLobbyEnv { userprofile: os("C:/Users/pat"), ..Default::default() };
        assert_eq!(
            last_lobby_path_from(HostOs::Windows, &profile_only),
            Some(PathBuf::from("C:/Users/pat").join("AppData").join("Roaming").join("poz2").join("last_lobby.json"))
        );
        let explicit = LastLobbyEnv { explicit: os("/tmp/mine.json"), data_dir: os("/portable"), ..linux.clone() };
        assert_eq!(last_lobby_path_from(HostOs::Unix, &explicit), Some(PathBuf::from("/tmp/mine.json")));
        let portable = LastLobbyEnv { data_dir: os("/portable"), ..linux.clone() };
        assert_eq!(last_lobby_path_from(HostOs::Unix, &portable), Some(PathBuf::from("/portable/last_lobby.json")));
        assert_eq!(last_lobby_path_from(HostOs::Unix, &LastLobbyEnv::default()), None, "no home, no file");
        assert_eq!(last_lobby_path_from(HostOs::Windows, &LastLobbyEnv::default()), None);
        // Never inside the repository: the folder comes from the environment alone.
        let repo = env!("CARGO_MANIFEST_DIR");
        for path in [last_lobby_path_from(HostOs::Unix, &linux), last_lobby_path_from(HostOs::Windows, &windows)] {
            assert!(!path.unwrap().starts_with(repo));
        }
    }
}
