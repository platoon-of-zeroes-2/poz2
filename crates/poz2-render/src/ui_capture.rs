//! `--capture-ui <dir>`, an unattended tour of every menu and HUD screen.
//!
//! Each [`UiShot`] puts the client into one state, waits for layout and textures to settle,
//! then writes `<name>.png` and `<name>.layout.json`. The JSON lists every visible UI box
//! with its rectangle, clip, text and chrome plate, so overlaps, clipped captions and flat
//! boxes can be checked by a program as well as by eye.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};

use crate::engine_helpers::{clip_box, font_px};
use crate::ice_surface::SurfaceHeight;
use bevy::input::keyboard::Key;
use bevy::prelude::*;
use bevy::render::view::screenshot::{Screenshot, ScreenshotCaptured};
use bevy::text::TextLayoutInfo;
use bevy::ui::widget::NodeImageMode;
use bevy::ui::{CalculatedClip, UiStack};
use poz2_sim::{BuildingKind, CapturePoint, Faction, PointKind, SimCommand, SquadRole};
use serde::Serialize;

use crate::gui::{GuiAction, OptionsModalState, PauseMenuState};
use crate::input::{BuildSubmenu, PlayerControlState};
use crate::keybinds::KeybindConfig;
use crate::lobby::host_mode::{HostMode, stage_host_mode_demo};
use crate::lobby::{LobbyState, OptionsTab};
use crate::ui_chrome::{Chrome, ChromePaint, Plate};
use crate::encyclopedia::LoadChange;
use crate::ui_theme::UiThemeId;
use crate::postgame::PostgameState;
use crate::ui_button::Button;
use crate::{FogPov, RtsCamera, SimResource};

/// One screen of the tour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UiShot {
    Lobby,
    MatchHud,
    PauseMenu,
    CommanderPicker,
    BulletinPicker,
    MapPicker,
    Mods,
    Replays,
    FactionPicker,
    RankedDraft,
    Options,
    Hotkeys,
    SquadCard,
    BuildMenu,
    CommanderChoice,
    Tooltip,
    MatchStats,
    Loading,
    CapturePoint,
    /// Milestone 77: the dossier's other four tabs, on a staged match.
    MatchStatsOverview,
    MatchStatsGraphs,
    MatchStatsUnits,
    MatchStatsConstruction,
    /// Milestone 78: the online lobby (P2P room code), Browse Matches and Automatch.
    LobbyOnlineRoom,
    BrowseMatches,
    Automatch,
    /// The Encyclopedia with its search in use.
    EncyclopediaSearch,
    /// The tab of the Options with the most rows on it.
    OptionsGraphics,
    /// The War Room before a search, in each theme of the menus, and the maps to veto over it.
    WarRoomSmoked,
    WarRoomVetoes,
    WarRoomParchment,
    WarRoomGunmetal,
    /// The page of a unit with veterancy in each theme, and two units side by side.
    EncyclopediaSmoked,
    EncyclopediaParchment,
    EncyclopediaGunmetal,
    EncyclopediaCompare,
    /// What a friend wrote, in the drawer over the War Room.
    FriendsMessages,
    /// The list of the friends, in the same place.
    FriendsDrawer,
    /// A new version on its way over the War Room, and the one that waits for a restart.
    UpdateDownload,
    UpdateReady,
    /// The lobby with its seats taken, what its players bring, and the options of the screens.
    CustomLobbySmoked,
    CustomLobbyParchment,
    LoadoutsSmoked,
    LoadoutsParchment,
    LoadoutsBulletins,
    OptionsUi,
    /// The encyclopedia beside the teams of a match lobby.
    CustomLobbyBook,
    /// The title screen over the frontline wallpaper.
    MainMenu,
    /// The same seats against the AI, in a room for friends and in one of a server.
    CustomMatchAi,
    CustomMatchPrivate,
    CustomMatchPublic,
    /// The maps to veto in the size that has the fewest.
    VetoesFewMaps,
    /// A search set up by a squad with everything on.
    SquadSearch,
    /// Packs that are on, in their load order; an army and a pack that cannot be read; nothing on.
    ModsLight,
    ModsPacks,
    ModsAllOff,
    /// The saved replays, with one chosen.
    ReplaysSaved,
    /// The party of its leader, the way into one, and what a member sees.
    Party,
    PartyNone,
    PartyMember,
    Ladder,
    WatchLive,
    AiGeneral,
    MatchRules,
    /// The hotkeys over the lobby, with changed keys and one that waits for its key.
    HotkeysEdited,
    /// The friends drawer with the player's own tag, and with a name that several players have.
    FriendsOwnTag,
    FriendsWhich,
    /// The name and the tag in the options, and a lobby where two players have one name.
    OptionsProfile,
    LobbyNamesakes,
    /// What a player opens during a match, and what he sees at its end.
    TeamStatus,
    BattleLog,
    PlayersInMatch,
    MatchStatsCoach,
    MatchResult,
    BuildTooltip,
    /// What a new player is asked for.
    ProfileSetup,
    /// The weapons a squad can pick up, listed over its page and over the comparison.
    EncyclopediaPickups,
    /// A Penal Battalion that has earned To the Last Man, whole and with two men left.
    EncyclopediaLastManFull,
    EncyclopediaLastManTwo,
    EncyclopediaCompareParchment,
    EncyclopediaComparePickups,
    /// The layout with the most letters.
    HotkeysClassic,
    /// The chat with its eight lines, being typed in: how far up the left it reaches.
    MatchChat,
    /// Both teams side by side for whoever watches. The last, for it empties the player's seat.
    CasterHud,
    OptionsGameplay,
    /// What a unit brings along itself, and what others give it.
    EncyclopediaStandard,
    EncyclopediaAdvanced,
    /// Two units that have fought it out, in every theme.
    EncyclopediaDuel,
    EncyclopediaDuelParchment,
    EncyclopediaDuelGunmetal,
    /// The profile with a device code on the screen in the other themes, and the field for one.
    OptionsProfileParchment,
    OptionsProfileGunmetal,
    OptionsEnterDeviceCode,
}

impl UiShot {
    pub const ALL: [UiShot; 93] = [
        UiShot::Lobby,
        UiShot::MatchHud,
        UiShot::PauseMenu,
        UiShot::CommanderPicker,
        UiShot::BulletinPicker,
        UiShot::MapPicker,
        UiShot::Mods,
        UiShot::Replays,
        UiShot::FactionPicker,
        UiShot::RankedDraft,
        UiShot::Options,
        UiShot::Hotkeys,
        UiShot::SquadCard,
        UiShot::BuildMenu,
        UiShot::CommanderChoice,
        UiShot::Tooltip,
        UiShot::MatchStats,
        UiShot::Loading,
        UiShot::CapturePoint,
        UiShot::MatchStatsOverview,
        UiShot::MatchStatsGraphs,
        UiShot::MatchStatsUnits,
        UiShot::MatchStatsConstruction,
        UiShot::LobbyOnlineRoom,
        UiShot::BrowseMatches,
        UiShot::Automatch,
        UiShot::EncyclopediaSearch,
        UiShot::OptionsGraphics,
        UiShot::WarRoomSmoked,
        UiShot::WarRoomVetoes,
        UiShot::WarRoomParchment,
        UiShot::WarRoomGunmetal,
        UiShot::EncyclopediaSmoked,
        UiShot::EncyclopediaParchment,
        UiShot::EncyclopediaGunmetal,
        UiShot::EncyclopediaCompare,
        UiShot::FriendsMessages,
        UiShot::FriendsDrawer,
        UiShot::UpdateDownload,
        UiShot::UpdateReady,
        UiShot::CustomLobbySmoked,
        UiShot::CustomLobbyParchment,
        UiShot::LoadoutsSmoked,
        UiShot::LoadoutsParchment,
        UiShot::LoadoutsBulletins,
        UiShot::OptionsUi,
        UiShot::CustomLobbyBook,
        UiShot::MainMenu,
        UiShot::CustomMatchAi,
        UiShot::CustomMatchPrivate,
        UiShot::CustomMatchPublic,
        UiShot::VetoesFewMaps,
        UiShot::SquadSearch,
        UiShot::ModsLight,
        UiShot::ModsPacks,
        UiShot::ModsAllOff,
        UiShot::ReplaysSaved,
        UiShot::Party,
        UiShot::PartyNone,
        UiShot::PartyMember,
        UiShot::Ladder,
        UiShot::WatchLive,
        UiShot::AiGeneral,
        UiShot::MatchRules,
        UiShot::HotkeysEdited,
        UiShot::FriendsOwnTag,
        UiShot::FriendsWhich,
        UiShot::OptionsProfile,
        UiShot::LobbyNamesakes,
        UiShot::TeamStatus,
        UiShot::BattleLog,
        UiShot::PlayersInMatch,
        UiShot::MatchStatsCoach,
        UiShot::MatchResult,
        UiShot::BuildTooltip,
        UiShot::ProfileSetup,
        UiShot::EncyclopediaPickups,
        UiShot::EncyclopediaLastManFull,
        UiShot::EncyclopediaLastManTwo,
        UiShot::EncyclopediaCompareParchment,
        UiShot::EncyclopediaComparePickups,
        UiShot::HotkeysClassic,
        UiShot::MatchChat,
        UiShot::CasterHud,
        UiShot::OptionsGameplay,
        UiShot::EncyclopediaStandard,
        UiShot::EncyclopediaAdvanced,
        UiShot::EncyclopediaDuel,
        UiShot::EncyclopediaDuelParchment,
        UiShot::EncyclopediaDuelGunmetal,
        UiShot::OptionsProfileParchment,
        UiShot::OptionsProfileGunmetal,
        UiShot::OptionsEnterDeviceCode,
    ];

    /// Whether the pointer should rest on `action`'s tile in this shot.
    fn hovers(self, action: &GuiAction) -> bool {
        match self {
            UiShot::CommanderChoice => *action == GuiAction::PickRetailCommander(0),
            UiShot::Tooltip => matches!(action, GuiAction::Produce(_)),
            UiShot::BuildTooltip => matches!(action, GuiAction::BuildStructure(_)),
            _ => false,
        }
    }

    /// File stem of the shot.
    pub const fn name(self) -> &'static str {
        match self {
            UiShot::Lobby => "01_lobby",
            UiShot::MatchHud => "02_match_hud",
            UiShot::PauseMenu => "03_pause_menu",
            UiShot::CommanderPicker => "04_commander_picker",
            UiShot::BulletinPicker => "05_bulletin_picker",
            UiShot::MapPicker => "06_map_picker",
            UiShot::Mods => "07_mods",
            UiShot::Replays => "08_replays",
            UiShot::FactionPicker => "09_faction_picker",
            UiShot::RankedDraft => "10_ranked_draft",
            UiShot::Options => "11_options",
            UiShot::Hotkeys => "12_hotkeys",
            UiShot::SquadCard => "13_squad_card",
            UiShot::BuildMenu => "14_build_menu",
            UiShot::CommanderChoice => "15_commander_choice",
            UiShot::Tooltip => "16_tooltip",
            UiShot::MatchStats => "17_match_stats",
            UiShot::Loading => "18_loading",
            UiShot::CapturePoint => "19_capture_point",
            UiShot::MatchStatsOverview => "20_match_stats_overview",
            UiShot::MatchStatsGraphs => "21_match_stats_graphs",
            UiShot::MatchStatsUnits => "22_match_stats_units",
            UiShot::MatchStatsConstruction => "23_match_stats_construction",
            UiShot::LobbyOnlineRoom => "24_lobby_online_room",
            UiShot::BrowseMatches => "25_browse_matches",
            UiShot::Automatch => "26_automatch",
            UiShot::EncyclopediaSearch => "27_encyclopedia_search",
            UiShot::OptionsGraphics => "28_options_graphics",
            UiShot::WarRoomSmoked => "29_war_room_smoked",
            UiShot::WarRoomVetoes => "30_war_room_veto_modal",
            UiShot::WarRoomParchment => "31_war_room_parchment",
            UiShot::WarRoomGunmetal => "32_war_room_gunmetal",
            UiShot::EncyclopediaSmoked => "33_encyclopedia_smoked",
            UiShot::EncyclopediaParchment => "34_encyclopedia_parchment",
            UiShot::EncyclopediaGunmetal => "35_encyclopedia_gunmetal",
            UiShot::EncyclopediaCompare => "36_encyclopedia_compare",
            UiShot::FriendsMessages => "37_friends_messages",
            UiShot::FriendsDrawer => "38_friends_drawer",
            UiShot::UpdateDownload => "39_update_download",
            UiShot::UpdateReady => "40_update_ready",
            UiShot::CustomLobbySmoked => "41_custom_lobby_smoked",
            UiShot::CustomLobbyParchment => "42_custom_lobby_parchment",
            UiShot::LoadoutsSmoked => "43_loadouts_smoked",
            UiShot::LoadoutsParchment => "44_loadouts_parchment",
            UiShot::LoadoutsBulletins => "45_loadouts_bulletins",
            UiShot::OptionsUi => "46_options_ui",
            UiShot::CustomLobbyBook => "47_custom_lobby_encyclopedia",
            UiShot::MainMenu => "48_main_menu",
            UiShot::CustomMatchAi => "49_custom_match_ai",
            UiShot::CustomMatchPrivate => "50_custom_match_private",
            UiShot::CustomMatchPublic => "51_custom_match_public",
            UiShot::VetoesFewMaps => "52_vetoes_of_few_maps",
            UiShot::SquadSearch => "53_squad_search",
            UiShot::ModsLight => "54_mods_light",
            UiShot::ModsPacks => "55_mods_packs",
            UiShot::ModsAllOff => "56_mods_all_off",
            UiShot::ReplaysSaved => "57_replays_saved",
            UiShot::Party => "58_party",
            UiShot::PartyNone => "59_party_none",
            UiShot::PartyMember => "60_party_member",
            UiShot::Ladder => "61_ladder",
            UiShot::WatchLive => "62_watch_live",
            UiShot::AiGeneral => "63_ai_general",
            UiShot::MatchRules => "64_match_rules",
            UiShot::HotkeysEdited => "65_hotkeys_edited",
            UiShot::FriendsOwnTag => "66_friends_own_tag",
            UiShot::FriendsWhich => "67_friends_which_player",
            UiShot::OptionsProfile => "68_options_profile",
            UiShot::LobbyNamesakes => "69_lobby_namesakes",
            UiShot::TeamStatus => "70_team_status",
            UiShot::BattleLog => "71_battle_log",
            UiShot::PlayersInMatch => "72_players_in_match",
            UiShot::MatchStatsCoach => "73_match_stats_coach",
            UiShot::MatchResult => "74_match_result",
            UiShot::BuildTooltip => "75_build_tooltip",
            UiShot::ProfileSetup => "76_profile_setup",
            UiShot::EncyclopediaPickups => "77_encyclopedia_pickups",
            UiShot::EncyclopediaLastManFull => "78_encyclopedia_last_man_6_of_6",
            UiShot::EncyclopediaLastManTwo => "79_encyclopedia_last_man_2_of_6",
            UiShot::EncyclopediaCompareParchment => "80_encyclopedia_compare_parchment",
            UiShot::EncyclopediaComparePickups => "81_encyclopedia_compare_pickups",
            UiShot::HotkeysClassic => "82_hotkeys_classic",
            UiShot::MatchChat => "83_match_chat",
            UiShot::CasterHud => "84_caster_hud",
            UiShot::OptionsGameplay => "85_options_gameplay",
            UiShot::EncyclopediaStandard => "86_encyclopedia_standard",
            UiShot::EncyclopediaAdvanced => "87_encyclopedia_advanced",
            UiShot::EncyclopediaDuel => "88_encyclopedia_duel",
            UiShot::EncyclopediaDuelParchment => "89_encyclopedia_duel_parchment",
            UiShot::EncyclopediaDuelGunmetal => "90_encyclopedia_duel_gunmetal",
            UiShot::OptionsProfileParchment => "91_options_profile_parchment",
            UiShot::OptionsProfileGunmetal => "92_options_profile_gunmetal",
            UiShot::OptionsEnterDeviceCode => "93_options_enter_device_code",
        }
    }

    /// The Encyclopedia open on one unit.
    fn is_dossier(self) -> bool {
        matches!(
            self,
            UiShot::EncyclopediaSmoked
                | UiShot::EncyclopediaParchment
                | UiShot::EncyclopediaGunmetal
                | UiShot::EncyclopediaCompare
                | UiShot::EncyclopediaPickups
                | UiShot::EncyclopediaLastManFull
                | UiShot::EncyclopediaLastManTwo
                | UiShot::EncyclopediaCompareParchment
                | UiShot::EncyclopediaComparePickups
                | UiShot::EncyclopediaStandard
                | UiShot::EncyclopediaAdvanced
                | UiShot::EncyclopediaDuel
                | UiShot::EncyclopediaDuelParchment
                | UiShot::EncyclopediaDuelGunmetal
        )
    }

    /// The theme a shot is about; the others show the player's own.
    fn theme(self) -> Option<UiThemeId> {
        match self {
            UiShot::WarRoomSmoked
            | UiShot::WarRoomVetoes
            | UiShot::EncyclopediaSmoked
            | UiShot::EncyclopediaCompare
            | UiShot::EncyclopediaPickups
            | UiShot::EncyclopediaLastManFull
            | UiShot::EncyclopediaLastManTwo
            | UiShot::EncyclopediaComparePickups
            | UiShot::EncyclopediaStandard
            | UiShot::EncyclopediaAdvanced
            | UiShot::EncyclopediaDuel
            | UiShot::FriendsMessages
            | UiShot::FriendsDrawer
            | UiShot::UpdateDownload
            | UiShot::UpdateReady
            | UiShot::CustomLobbySmoked
            | UiShot::LoadoutsSmoked
            | UiShot::LoadoutsBulletins
            | UiShot::OptionsUi
            | UiShot::OptionsProfile
            | UiShot::OptionsEnterDeviceCode
            | UiShot::CustomLobbyBook => Some(UiThemeId::SmokedMinimal),
            UiShot::WarRoomParchment
            | UiShot::EncyclopediaParchment
            | UiShot::EncyclopediaCompareParchment
            | UiShot::EncyclopediaDuelParchment
            | UiShot::CustomLobbyParchment
            | UiShot::OptionsProfileParchment
            | UiShot::LoadoutsParchment => Some(UiThemeId::FieldManualParchment),
            UiShot::WarRoomGunmetal
            | UiShot::EncyclopediaGunmetal
            | UiShot::EncyclopediaDuelGunmetal
            | UiShot::OptionsProfileGunmetal => Some(UiThemeId::ClassicGunmetal),
            _ => None,
        }
    }
}

/// Frames each screen settles for: layout, `Added` chrome, texture upload, camera easing.
const SETTLE_FRAMES: u32 = 40;
/// The first screen also waits for the lobby painting.
const FIRST_SETTLE_FRAMES: u32 = 150;
const SAVE_TIMEOUT_FRAMES: u32 = 600;

const SAVING: u8 = 0;
const SAVED: u8 = 1;
const FAILED: u8 = 2;

#[derive(Resource)]
pub struct UiCapture {
    out_dir: PathBuf,
    /// The shots to take.
    shots: Vec<UiShot>,
    /// The player's theme, for the shots that are not about one.
    theme: Option<UiThemeId>,
    /// The player's keys, for the shots that are not about changing them.
    keys: Option<KeybindConfig>,
    shot: usize,
    frames: u32,
    /// Set while a screenshot is being written.
    saving: Option<Arc<AtomicU8>>,
    failed: bool,
    squad: Option<u32>,
}

impl UiCapture {
    /// The names of the shots there are, when a part of `only` is in none of them.
    pub fn unknown(only: &str) -> Option<String> {
        let names = UiShot::ALL.map(UiShot::name);
        (!only.split(',').all(|part| names.iter().any(|name| name.contains(part)))).then(|| names.join(", "))
    }

    /// `only` keeps the shots with that in their name, or with one of several, set apart by commas.
    pub fn new(out_dir: PathBuf, only: Option<&str>) -> Self {
        let kept = |shot: &UiShot| only.is_none_or(|only| only.split(',').any(|part| shot.name().contains(part)));
        let shots = UiShot::ALL.into_iter().filter(kept).collect();
        Self { out_dir, shots, theme: None, keys: None, shot: 0, frames: 0, saving: None, failed: false, squad: None }
    }
}

/// One visible box of the layout dump, in logical pixels.
#[derive(Debug, Serialize)]
struct BoxRecord {
    id: u32,
    parent: Option<u32>,
    /// Position in draw order.
    z: usize,
    rect: [f32; 4],
    clip: Option<[f32; 4]>,
    button: bool,
    image: bool,
    /// Pixel size of the part of the sprite this box shows.
    sprite: Option<[f32; 2]>,
    plate: Option<String>,
    fill: [f32; 4],
    edge: [f32; 4],
    border: [f32; 4],
    text: Option<String>,
    font: Option<f32>,
    /// Size the text needs, against the size its node has.
    text_size: Option<[f32; 2]>,
}

#[derive(bevy::ecs::system::SystemParam)]
pub struct UiStates<'w, 's> {
    lobby: ResMut<'w, LobbyState>,
    pause: ResMut<'w, PauseMenuState>,
    options: ResMut<'w, OptionsModalState>,
    keybinds: ResMut<'w, KeybindConfig>,
    setup: ResMut<'w, crate::lobby::profile_setup::ProfileSetup>,
    postgame: ResMut<'w, PostgameState>,
    sim: ResMut<'w, SimResource>,
    ctrl: ResMut<'w, PlayerControlState>,
    camera: Query<'w, 's, (&'static mut RtsCamera, &'static mut Transform)>,
    online: ResMut<'w, crate::lobby::online::OnlineState>,
    book: ResMut<'w, crate::encyclopedia::Encyclopedia>,
    shelf: Res<'w, crate::encyclopedia::Shelf>,
    settings: ResMut<'w, crate::lobby::GameOptions>,
    updater: ResMut<'w, crate::updater::Updater>,
    main_menu: ResMut<'w, crate::main_menu::MainMenu>,
    log: ResMut<'w, crate::callout_log::CalloutLog>,
    chat: ResMut<'w, crate::chat_ping::ChatState>,
    players: ResMut<'w, crate::player_loadouts_tab::LoadoutsTab>,
}

type BoxItems = (
    Entity,
    &'static ComputedNode,
    &'static UiGlobalTransform,
    &'static InheritedVisibility,
    Option<&'static ChildOf>,
    Option<&'static CalculatedClip>,
    Has<Button>,
    Option<&'static ImageNode>,
    Option<(&'static Chrome, &'static ChromePaint)>,
    (&'static BackgroundColor, &'static BorderColor),
    Option<(&'static Text, &'static TextFont, &'static TextLayoutInfo)>,
);

/// Put every screen away, then open the one `shot` shows.
fn stage_shot(shot: UiShot, ui: &mut UiStates, squad: &mut Option<u32>, own_keys: &KeybindConfig) {
    let lobby = &mut *ui.lobby;
    lobby.open = false;
    ui.main_menu.shown = false;
    // It would open by itself over the main menu, and stay.
    crate::lobby::profile_setup::stage_profile_setup(lobby, &mut ui.setup, shot == UiShot::ProfileSetup);
    lobby.loadout_open = false;
    lobby.map_modal_open = false;
    lobby.mods_modal_open = false;
    lobby.replays_modal_open = false;
    lobby.faction_picker_slot = None;
    lobby.loading_visible = false;
    lobby.loading_progress = None;
    lobby.ranked.open = false;
    ui.pause.open = false;
    ui.options.open = false;
    ui.options.tab = OptionsTab::default();
    ui.book.set_open(false);
    // The hotkey shots change keys, and every label names its key.
    *ui.keybinds = own_keys.clone();
    ui.keybinds.modal_open = false;
    ui.postgame.stats_open = false;
    ui.ctrl.selected.clear();
    ui.ctrl.selected_building = None;
    ui.ctrl.subselection_focus = None;
    ui.ctrl.build_submenu = BuildSubmenu::None;
    ui.ctrl.human_playing_team0 = true;
    ui.ctrl.show_tactical_map = false;
    ui.sim.local_player_id = 0;
    ui.sim.fog_pov = FogPov::Team0Blue;
    ui.sim.paused = true;
    ui.sim.world.winner_team = None;
    ui.log.open = false;
    ui.chat.stop_typing();
    ui.chat.messages.clear();
    ui.players.open = false;
    (ui.ctrl.team_overlay.pinned, ui.ctrl.team_overlay.visible) = (false, false);
    crate::lobby::online::close_online_sheets(&mut ui.online);
    crate::lobby::match_rules_sheet::close(lobby);
    crate::lobby::general_picker::close(lobby);
    *ui.updater = default();

    match shot {
        UiShot::Lobby => lobby.open = true,
        UiShot::MainMenu | UiShot::ProfileSetup => {
            lobby.open = true;
            ui.main_menu.shown = true;
        }
        UiShot::CustomLobbySmoked | UiShot::CustomLobbyParchment | UiShot::CustomLobbyBook => {
            lobby.open = true;
            crate::lobby::stage_lobby_demo(lobby);
            if shot == UiShot::CustomLobbyBook {
                ui.book.open(true);
            }
        }
        UiShot::CustomMatchAi | UiShot::CustomMatchPrivate | UiShot::CustomMatchPublic => {
            lobby.open = true;
            crate::lobby::stage_lobby_demo(lobby);
            stage_host_mode_demo(&mut ui.online, lobby, match shot {
                UiShot::CustomMatchPrivate => HostMode::Private,
                UiShot::CustomMatchPublic => HostMode::Public,
                _ => HostMode::VsAi,
            });
        }
        UiShot::CommanderPicker
        | UiShot::BulletinPicker
        | UiShot::LoadoutsSmoked
        | UiShot::LoadoutsParchment
        | UiShot::LoadoutsBulletins => {
            lobby.open = true;
            lobby.loadout_open = true;
            let bulletins = matches!(shot, UiShot::BulletinPicker | UiShot::LoadoutsBulletins);
            lobby.loadout_tab = u8::from(bulletins);
            lobby.loadout_focus = if bulletins { 3 } else { 0 };
        }
        UiShot::MapPicker => {
            lobby.open = true;
            lobby.map_modal_open = true;
        }
        UiShot::Mods => {
            lobby.open = true;
            lobby.mods_modal_open = true;
        }
        UiShot::ModsLight | UiShot::ModsPacks | UiShot::ModsAllOff => {
            lobby.open = true;
            lobby.mods_modal_open = true;
            crate::mod_manager::stage_mods_demo(lobby, shot == UiShot::ModsPacks, shot == UiShot::ModsAllOff);
        }
        UiShot::ReplaysSaved => {
            lobby.open = true;
            crate::lobby::replays_window::stage_replays_demo(lobby);
        }
        UiShot::Replays => {
            lobby.open = true;
            lobby.replays_modal_open = true;
        }
        UiShot::FactionPicker => {
            lobby.open = true;
            lobby.faction_picker_slot = Some(0);
        }
        UiShot::RankedDraft => {
            use crate::lobby::M41LobbyButton as B;
            lobby.open = true;
            lobby.ranked.open = true;
            // Rolled, with a map struck out: an empty draft shows little of the window.
            if lobby.ranked.draft.is_none() {
                [B::DraftSize, B::DraftRoll, B::DraftMap(1)].into_iter().for_each(|b| lobby.apply_m41_button(b));
            }
        }
        UiShot::Loading => {
            lobby.loading_visible = true;
            lobby.loading_progress = Some(("Langreskaya".to_string(), 0.6));
        }
        UiShot::MatchHud => {
            stage_match(ui);
            select_hq(ui);
        }
        UiShot::PauseMenu => {
            select_hq(ui);
            ui.pause.open = true;
        }
        UiShot::OptionsUi => {
            lobby.open = true;
            ui.options.open = true;
        }
        UiShot::Options | UiShot::OptionsGraphics | UiShot::OptionsGameplay => {
            ui.pause.open = true;
            ui.options.open = true;
            match shot {
                UiShot::OptionsGraphics => ui.options.tab = OptionsTab::Graphics,
                UiShot::OptionsGameplay => ui.options.tab = OptionsTab::Gameplay,
                _ => {}
            }
        }
        UiShot::EncyclopediaSearch
        | UiShot::EncyclopediaSmoked
        | UiShot::EncyclopediaParchment
        | UiShot::EncyclopediaGunmetal
        | UiShot::EncyclopediaCompare
        | UiShot::EncyclopediaPickups
        | UiShot::EncyclopediaLastManFull
        | UiShot::EncyclopediaLastManTwo
        | UiShot::EncyclopediaCompareParchment
        | UiShot::EncyclopediaComparePickups
        | UiShot::EncyclopediaStandard
        | UiShot::EncyclopediaAdvanced
        | UiShot::EncyclopediaDuel
        | UiShot::EncyclopediaDuelParchment
        | UiShot::EncyclopediaDuelGunmetal => {
            lobby.open = true;
            ui.book.open(false);
        }
        UiShot::Hotkeys => ui.keybinds.modal_open = true,
        UiShot::HotkeysClassic => {
            ui.keybinds.set_preset(crate::keybinds::HotkeyPreset::Classic);
            ui.keybinds.modal_open = true;
        }
        UiShot::SquadCard | UiShot::BuildMenu | UiShot::BuildTooltip => {
            let role = if shot == UiShot::SquadCard { SquadRole::LineInfantry } else { SquadRole::Pioneer };
            let world = &ui.sim.world;
            let found = world.squads.values().find(|s| s.owner == 0 && s.role == role).map(|s| s.id);
            let id = found.or_else(|| ui.sim.world.spawn_squad(0, role));
            if let Some(id) = id {
                ui.ctrl.selected.insert(id);
                ui.ctrl.subselection_focus = Some(id);
                *squad = Some(id);
            }
            if shot != UiShot::SquadCard {
                ui.ctrl.build_submenu = BuildSubmenu::Primary;
            }
        }
        UiShot::CommanderChoice => {}
        UiShot::Tooltip => select_hq(ui),
        UiShot::MatchStats => {
            stage_match_stats(ui);
            ui.postgame.active_tab = 0;
        }
        UiShot::CapturePoint => stage_capture(ui),
        UiShot::MatchStatsOverview => {
            stage_match_stats(ui);
            ui.postgame.active_tab = 1;
        }
        UiShot::MatchStatsGraphs => {
            stage_match_stats(ui);
            ui.postgame.active_tab = 2;
            ui.postgame.graph_metric = 0;
            ui.postgame.graph_key = None;
        }
        UiShot::MatchStatsUnits => {
            stage_match_stats(ui);
            ui.postgame.active_tab = 3;
        }
        UiShot::MatchStatsConstruction => {
            stage_match_stats(ui);
            ui.postgame.active_tab = 4;
            ui.postgame.build_compare = true;
        }
        UiShot::TeamStatus => {
            stage_match(ui);
            ui.sim.world.rules = poz2_sim::MatchRules::allied_logistics();
            // The computer plays every seat but the player's own, so a teammate shows its stance.
            let computers = ui.sim.world.players.iter().map(|p| p.id).filter(|id| *id != 0).collect::<Vec<_>>();
            ui.sim.world.set_computer_players(computers);
            (ui.ctrl.team_overlay.pinned, ui.ctrl.team_overlay.visible) = (true, true);
        }
        UiShot::BattleLog => {
            stage_match(ui);
            select_hq(ui);
            ui.log.open = true;
            ui.log.stage_demo(ui.sim.world.tick);
        }
        UiShot::MatchChat => {
            stage_match(ui);
            for n in 1..=8 {
                ui.chat.push_incoming(format!("Player {n}"), "They are coming over the bridge on the left".into(), n % 2 == 0);
            }
            (ui.chat.typing, ui.chat.team_only, ui.chat.input_buf) = (true, true, "Hold the".into());
        }
        UiShot::PlayersInMatch => ui.players.open = true,
        UiShot::MatchStatsCoach => {
            stage_match_stats(ui);
            ui.postgame.active_tab = crate::postgame::COACH_TAB;
        }
        UiShot::MatchResult => {
            stage_match_stats(ui);
            ui.postgame.stats_open = false;
            ui.sim.world.winner_team = Some(0);
        }
        UiShot::CasterHud => {
            stage_match(ui);
            ui.ctrl.human_playing_team0 = false;
            ui.sim.slot_controllers = vec![poz2_net::SlotController::TacticalAi; ui.sim.world.players.len()];
        }
        UiShot::LobbyOnlineRoom => {
            lobby.open = true;
            crate::lobby::online::stage_room_demo(&mut ui.online);
        }
        UiShot::BrowseMatches => {
            lobby.open = true;
            crate::lobby::online::stage_browser_demo(&mut ui.online);
        }
        UiShot::Automatch => {
            lobby.open = true;
            crate::lobby::online::stage_automatch_demo(&mut ui.online);
        }
        UiShot::WarRoomSmoked | UiShot::WarRoomVetoes | UiShot::WarRoomParchment | UiShot::WarRoomGunmetal => {
            lobby.open = true;
            crate::lobby::online::stage_war_room_demo(&mut ui.online);
            ui.online.veto_modal_open = shot == UiShot::WarRoomVetoes;
        }
        UiShot::VetoesFewMaps => {
            lobby.open = true;
            crate::lobby::online::stage_war_room_demo(&mut ui.online);
            ui.online.veto_tab = poz2_net::TeamSize::ThreeVThree;
            ui.online.veto_modal_open = true;
        }
        UiShot::SquadSearch => {
            lobby.open = true;
            crate::lobby::online::stage_war_room_demo(&mut ui.online);
            // A bracket, and a few ranks of another.
            ui.online.am_ai_levels = poz2_net::AiLevels::bracket(0).with(poz2_net::AiLevels::span(18, 20));
            crate::lobby::friends_ui::stage_squad_demo(&mut ui.online, &lobby.player_name);
        }
        UiShot::UpdateDownload | UiShot::UpdateReady => {
            lobby.open = true;
            crate::lobby::online::stage_war_room_demo(&mut ui.online);
            crate::updater::stage_update_demo(&mut ui.updater, shot == UiShot::UpdateReady);
        }
        UiShot::FriendsOwnTag | UiShot::FriendsWhich => {
            lobby.open = true;
            crate::lobby::own_tag::stage_own_tag_demo(lobby);
            crate::lobby::online::stage_war_room_demo(&mut ui.online);
            crate::lobby::friends_ui::stage_messages_demo(&mut ui.online);
            ui.online.social.open_drawer(crate::lobby::friends_ui::DrawerTab::Friends);
            ui.online.social.typing = None;
            if shot == UiShot::FriendsWhich {
                crate::lobby::friends_ui::stage_namesakes_demo(&mut ui.online);
            }
        }
        UiShot::OptionsProfile
        | UiShot::OptionsProfileParchment
        | UiShot::OptionsProfileGunmetal
        | UiShot::OptionsEnterDeviceCode => {
            lobby.open = true;
            crate::lobby::own_tag::stage_own_tag_demo(lobby);
            let typing = shot == UiShot::OptionsEnterDeviceCode;
            crate::lobby::devices::stage_devices_demo(&mut ui.online, !typing);
            if typing {
                crate::lobby::devices::stage_code_entry_demo(lobby);
            }
            ui.options.open = true;
            ui.options.tab = OptionsTab::Profile;
        }
        UiShot::LobbyNamesakes => {
            lobby.open = true;
            crate::lobby::own_tag::stage_own_tag_demo(lobby);
            crate::lobby::stage_lobby_demo(lobby);
            crate::lobby::own_tag::stage_namesakes_in_lobby(lobby);
        }
        UiShot::FriendsMessages | UiShot::FriendsDrawer => {
            lobby.open = true;
            crate::lobby::online::stage_war_room_demo(&mut ui.online);
            crate::lobby::friends_ui::stage_messages_demo(&mut ui.online);
            if shot == UiShot::FriendsDrawer {
                ui.online.social.drawer_tab = crate::lobby::friends_ui::DrawerTab::Friends;
            }
        }
        UiShot::Party | UiShot::PartyNone | UiShot::PartyMember | UiShot::Ladder | UiShot::WatchLive => {
            use crate::party_and_ladder::{Sheet, stage_party_demo, stage_sheet_demo};
            lobby.open = true;
            crate::lobby::online::stage_war_room_demo(&mut ui.online);
            let sheet = match shot {
                UiShot::Ladder => Sheet::Ladder,
                UiShot::WatchLive => Sheet::Watch,
                _ => Sheet::Party,
            };
            stage_sheet_demo(&mut ui.online, sheet);
            if matches!(shot, UiShot::Party | UiShot::PartyMember) {
                stage_party_demo(&mut ui.online, usize::from(shot == UiShot::PartyMember));
            }
        }
        UiShot::AiGeneral => {
            lobby.open = true;
            crate::lobby::stage_lobby_demo(lobby);
            crate::lobby::general_picker::stage_picker_demo(lobby);
        }
        UiShot::MatchRules => {
            lobby.open = true;
            crate::lobby::stage_lobby_demo(lobby);
            crate::lobby::match_rules_sheet::stage_rules_demo(lobby);
        }
        UiShot::HotkeysEdited => {
            lobby.open = true;
            crate::keybinds::stage_hotkeys_demo(&mut ui.keybinds);
        }
    }
}

/// The unit, or the two, that a dossier shot is about.
fn stage_dossier(shot: UiShot, ui: &mut UiStates) {
    let penals = |book: &mut crate::encyclopedia::Encyclopedia, shelf: &_, changes: &[LoadChange], listed| {
        book.stage_squad(shelf, Faction::Soviet, "penal_battalion_mp", changes, listed);
    };
    let (book, shelf) = (&mut *ui.book, &*ui.shelf);
    match shot {
        UiShot::EncyclopediaPickups => penals(book, shelf, &[LoadChange::Vet(1), LoadChange::Pickup(0)], true),
        UiShot::EncyclopediaLastManFull => penals(book, shelf, &[LoadChange::Vet(1)], false),
        UiShot::EncyclopediaLastManTwo => {
            let lost = [LoadChange::FewerModels; 4];
            penals(book, shelf, &[&[LoadChange::Vet(1)][..], &lost].concat(), false);
        }
        UiShot::EncyclopediaCompare | UiShot::EncyclopediaCompareParchment | UiShot::EncyclopediaComparePickups => {
            // The parchment pages compare squads, which have more to set than tanks.
            let role = if shot == UiShot::EncyclopediaCompare { SquadRole::LightTank } else { SquadRole::LineInfantry };
            book.stage(shelf, (Faction::Wehrmacht, role, 2), Some((Faction::Soviet, role)));
            if shot == UiShot::EncyclopediaComparePickups {
                book.list_pickups(shelf);
            }
        }
        UiShot::EncyclopediaStandard | UiShot::EncyclopediaAdvanced => {
            book.stage_buffed(shelf, Faction::UsForces, "paratrooper_squad_mp");
            if shot == UiShot::EncyclopediaAdvanced {
                book.stage_advanced(shelf, 1);
            }
        }
        UiShot::EncyclopediaDuel | UiShot::EncyclopediaDuelParchment | UiShot::EncyclopediaDuelGunmetal => book.stage_rivals(shelf),
        _ => book.stage(shelf, (Faction::Wehrmacht, SquadRole::LineInfantry, 2), None), // data-driven-ok: which page is photographed
    }
}

/// The victory point nearest the player's base, half taken by a squad standing on it.
fn stage_capture(ui: &mut UiStates) {
    let world = &mut ui.sim.world;
    let (hq_x, hq_z) = (world.players[0].hq_x, world.players[0].hq_z);
    let away = |p: &CapturePoint| (p.x - hq_x).hypot(p.z - hq_z);
    let victory_points = world.points.iter_mut().filter(|p| p.kind == PointKind::Victory);
    let Some(point) = victory_points.min_by(|a, b| away(a).total_cmp(&away(b))) else { return };
    point.owner_team = None;
    point.capturing_team = Some(0);
    point.contested = false;
    point.capture_progress = 0.5;
    let (id, x, z) = (point.id, point.x, point.z);
    if let Some(squad) = world.squads.values_mut().find(|s| s.owner == 0 && s.role == SquadRole::LineInfantry) {
        (squad.x, squad.z, squad.target_pos) = (x + 4.0, z - 3.0, None);
        squad.capturing_point = Some(id);
    }
    let y = world.surface_at(x, z);
    if let Ok((mut cam, mut transform)) = ui.camera.single_mut() {
        (cam.focus, cam.distance, cam.yaw, cam.pitch) = (Vec3::new(x, y, z), 44.0, 0.0, 0.78);
        *transform = cam.compute_transform();
    }
}

/// A base with money, a busy production queue and a few squads for the roster.
fn stage_match(ui: &mut UiStates) {
    let world = &mut ui.sim.world;
    let player = &mut world.players[0];
    player.resources.manpower = 1840.0;
    player.resources.munitions = 265.0;
    player.resources.fuel = 142.0;
    player.popcap_max = 100;
    let (x, z) = (player.hq_x, player.hq_z);
    for role in [SquadRole::Pioneer, SquadRole::LineInfantry, SquadRole::MachineGun] {
        let _ = world.spawn_squad(0, role);
    }
    let queue = [SquadRole::LineInfantry, SquadRole::Pioneer].map(|role| SimCommand::Produce { role });
    world.apply_commands(0, &queue);
    for _ in 0..40 {
        world.step();
    }
    let y = world.surface_at(x, z);
    if let Ok((mut cam, mut transform)) = ui.camera.single_mut() {
        (cam.focus, cam.distance, cam.yaw, cam.pitch) = (Vec3::new(x, y, z), 44.0, 0.0, 0.78);
        *transform = cam.compute_transform();
    }
}

/// The dossier open on a match that has run a few minutes: purchases in the build order
/// and graph samples to draw (Milestone 77).
fn stage_match_stats(ui: &mut UiStates) {
    ui.postgame.stats_open = true;
    crate::lobby::online::stage_ladder_result_demo(&mut ui.online);
    let world = &mut ui.sim.world;
    if world.match_stats.graph_samples.len() < 4 {
        for pid in 0..world.players.len().min(2) as u8 {
            let queue = [SquadRole::LineInfantry, SquadRole::MachineGun, SquadRole::Pioneer]
                .map(|role| SimCommand::Produce { role });
            world.apply_commands(pid, &queue);
        }
        for _ in 0..8 * 90 {
            world.step();
        }
    }
}

fn select_hq(ui: &mut UiStates) {
    ui.ctrl.selected_building =
        ui.sim.world.buildings.iter().find(|b| b.owner == 0 && b.kind == BuildingKind::Hq).map(|b| b.id);
}

/// Drive the tour, one screen at a time, then exit with an error code if any shot failed.
pub fn run_ui_capture(
    mut commands: Commands,
    capture: Option<ResMut<UiCapture>>,
    mut ui: UiStates,
    boxes: Query<BoxItems>,
    tiles: Query<(&GuiAction, &ComputedNode, &UiGlobalTransform, &InheritedVisibility)>,
    stack: Res<UiStack>,
    ui_scale: Res<UiScale>,
    images: Res<Assets<Image>>,
    mut windows: Query<&mut Window, With<bevy::window::PrimaryWindow>>,
    shaders: Res<crate::shaders_ready::ShadersWaiting>,
    mut exit: MessageWriter<AppExit>,
) {
    let Some(mut capture) = capture else { return };
    let Some(&shot) = capture.shots.get(capture.shot) else {
        // Nothing by that name.
        exit.write(AppExit::error());
        return;
    };
    // Keep the pointer over the map, away from every button, unless the shot hovers one.
    if let Ok(mut window) = windows.single_mut() {
        let rest = Vec2::new(window.width() * 0.5, window.height() * 0.36);
        let hovered = tiles
            .iter()
            .find(|(action, node, _, visible)| shot.hovers(action) && visible.get() && !node.is_empty())
            .map(|(_, node, transform, _)| transform.translation * node.inverse_scale_factor() * ui_scale.0);
        window.set_cursor_position(Some(hovered.unwrap_or(rest)));
    }
    if capture.frames == 0 {
        let own = *capture.theme.get_or_insert(ui.settings.ui_theme);
        ui.settings.ui_theme = shot.theme().unwrap_or(own);
        let own_keys = capture.keys.get_or_insert_with(|| ui.keybinds.clone()).clone();
        stage_shot(shot, &mut ui, &mut capture.squad, &own_keys);
    }
    // These two advance by themselves.
    ui.sim.paused = true;
    if shot == UiShot::Loading {
        ui.lobby.loading_visible = true;
        ui.lobby.loading_progress = Some(("Langreskaya".to_string(), 0.6));
        ui.lobby.loading_timer = 0.5;
    }
    capture.frames += 1;
    // The caret stands lit for a moment after a letter.
    if shot == UiShot::EncyclopediaSearch && capture.saving.is_none() && capture.frames == SETTLE_FRAMES - 6 {
        "tank".chars().for_each(|c| ui.book.type_key(&Key::Character(c.to_string().into())));
    }

    // Its entries are read once it is open.
    if shot.is_dossier() && capture.saving.is_none() && capture.frames == SETTLE_FRAMES / 2 {
        stage_dossier(shot, &mut ui);
    }

    if let Some(state) = capture.saving.clone() {
        let state = state.load(Ordering::Acquire);
        if state == SAVING && capture.frames < SAVE_TIMEOUT_FRAMES {
            return;
        }
        println!("Captured {}.png{}", shot.name(), if state == SAVED { "" } else { " FAILED" });
        capture.failed |= state != SAVED;
        capture.saving = None;
        capture.frames = 0;
        capture.shot += 1;
        if capture.shot == capture.shots.len() {
            exit.write(if capture.failed { AppExit::error() } else { AppExit::Success });
        }
        return;
    }
    let settle = if capture.shot == 0 { FIRST_SETTLE_FRAMES } else { SETTLE_FRAMES };
    // Two that still fight have no result to show, and its page is laid out after that.
    if ui.book.duel_runs() {
        capture.frames = capture.frames.min(settle - 10);
    }
    // A room is not there at once.
    let settle = if ui.online.changes_host_mode() { SAVE_TIMEOUT_FRAMES } else { settle };
    if capture.frames < settle || (shaders.count() > 0 && capture.frames < settle + crate::CAPTURE_SHADER_FRAMES) {
        return;
    }
    capture.frames = 0;
    let records = layout_records(&boxes, &stack, &images);
    let json = serde_json::to_string(&records).unwrap_or_default();
    let layout = capture.out_dir.join(format!("{}.layout.json", shot.name()));
    if let Err(err) = std::fs::create_dir_all(&capture.out_dir).and_then(|()| std::fs::write(&layout, json)) {
        eprintln!("Could not write {}: {err}", layout.display());
        capture.failed = true;
    }
    let path = capture.out_dir.join(format!("{}.png", shot.name()));
    let state = Arc::new(AtomicU8::new(SAVING));
    capture.saving = Some(Arc::clone(&state));
    commands.spawn(Screenshot::primary_window()).observe(move |shot: On<ScreenshotCaptured>| {
        let saved = crate::write_screenshot_png(&shot.image, &path);
        if let Err(err) = &saved {
            eprintln!("Could not write {}: {err}", path.display());
        }
        state.store(if saved.is_ok() { SAVED } else { FAILED }, Ordering::Release);
    });
}

fn layout_records(boxes: &Query<BoxItems>, stack: &UiStack, images: &Assets<Image>) -> Vec<BoxRecord> {
    let rgba = |c: Color| c.to_srgba().to_f32_array();
    let mut out = Vec::new();
    for (z, &entity) in stack.uinodes.iter().enumerate() {
        let Ok((id, node, transform, visible, parent, clip, button, image, chrome, colors, text)) = boxes.get(entity)
        else {
            continue;
        };
        let k = node.inverse_scale_factor();
        let size = node.size() * k;
        if !visible.get() || size.min_element() <= 0.0 {
            continue;
        }
        let center = transform.translation * k;
        let (min, max) = (center - size / 2.0, center + size / 2.0);
        let border = node.border();
        let (fill, edge) = chrome.map_or((colors.0.0, colors.1.top), |(_, paint)| (paint.fill, paint.edge));
        out.push(BoxRecord {
            id: id.index_u32(),
            parent: parent.map(|p| p.parent().index_u32()),
            z,
            rect: [min.x, min.y, max.x, max.y],
            clip: clip.map(clip_box).map(|cut| [cut.min.x * k, cut.min.y * k, cut.max.x * k, cut.max.y * k]),
            button,
            image: image.is_some() && chrome.is_none(),
            sprite: image.filter(|node| chrome.is_none() && !matches!(node.image_mode, NodeImageMode::Sliced(_))).and_then(|node| {
                let whole = images.get(&node.image)?.size_f32();
                Some(node.rect.map_or(whole, |part| part.size()).to_array())
            }),
            plate: chrome.and_then(|(_, paint)| paint.plate).map(|p: Plate| format!("{p:?}")),
            fill: rgba(fill),
            edge: rgba(edge),
            border: [border.min_inset.x * k, border.min_inset.y * k, border.max_inset.x * k, border.max_inset.y * k],
            text: text.map(|(t, _, _)| t.0.clone()),
            font: text.map(|(_, f, _)| font_px(f)),
            text_size: text.map(|(_, _, l)| [l.size.x * k, l.size.y * k]),
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn m71_every_screen_has_its_own_numbered_file() {
        for (i, shot) in UiShot::ALL.iter().enumerate() {
            assert!(shot.name().starts_with(&format!("{:02}_", i + 1)), "{}", shot.name());
        }
        assert_eq!(UiShot::ALL[..3].iter().map(|s| s.name()).collect::<Vec<_>>(), ["01_lobby", "02_match_hud", "03_pause_menu"]);
    }

    #[test]
    fn a_tour_can_be_kept_to_some_of_its_screens() {
        let shots = |only| UiCapture::new(PathBuf::new(), only).shots;
        assert_eq!(shots(None), UiShot::ALL);
        let war_room = shots(Some("war_room"));
        assert_eq!(war_room.len(), 4);
        for theme in UiThemeId::ALL {
            assert!(war_room.iter().any(|shot| shot.theme() == Some(theme)), "{theme:?}");
        }
        assert_eq!(shots(Some("02_,16_")), [UiShot::MatchHud, UiShot::Tooltip]);
        assert!(shots(Some("no such screen")).is_empty());
        // Which is said before the game loads, with the names there are.
        assert_eq!(UiCapture::unknown("war_room"), None);
        assert_eq!(UiCapture::unknown("war_room,02_"), None);
        assert!(UiCapture::unknown("war_room,warroom").is_some());
        assert!(UiCapture::unknown("warroom").is_some_and(|names| names.contains("29_war_room_smoked")));
    }
}
