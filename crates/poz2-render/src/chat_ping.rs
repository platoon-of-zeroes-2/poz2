//! Chat (in a match, on the loading screen and in a session's room), its moderation, and
//! tactical map pings.
//!
//! [`ChatContext`] says where the player is and so whether the chat bar may open. Text from
//! other players goes through [`ChatState::push_incoming_moderated`], which applies the
//! player's own [`ChatModeration`]: a mute list and an optional profanity filter.
//!
//! Run [`handle_chat_and_pings`] after the command-card UI writes
//! `PlayerControlState::ui_pointer_busy`, and before [`crate::input::handle_player_rts_input`],
//! so an open chat bar and an Alt-click ping swallow RTS clicks for that frame.
//! [`spawn_chat_ui`] inserts [`ChatState`] and [`TacticalPingState`] once, before the
//! first update.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use bevy::input::keyboard::Key;
use bevy::prelude::*;
use serde::{Deserialize, Serialize};

use poz2_net::split_tag;
use poz2_sim::{SimCommand, TacticalPingKind};

use crate::SimResource;
use crate::audio::GameSfx;
use crate::hud_scale::MinimapPlace;
use crate::input::{PingKeyPresses, PlacementMode, PlayerControlState};
use crate::player_names::ChatSender;

const VISIBLE_MESSAGES: usize = 8;
const MESSAGE_LIFE_SECS: f32 = 24.0;
const MESSAGE_FADE_SECS: f32 = 8.0;
const MAX_CHAT_CHARS: usize = 140;
const PING_SECS: f32 = 6.0;
const HISTORY_LINES: u8 = 8;
/// The chat bar's foot in a match, over the event feed of a minimap of 1, and its height.
const CHAT_BAR_BOTTOM_PX: f32 = 356.0;
const CHAT_BAR_H: f32 = 28.0;

/// The file [`ChatModeration`] is kept in, next to `options.json`.
const SETTINGS_FILE: &str = "chat_settings.json";
/// Over the lobby (200), its room (204) and its sheets; under the pause menu (215), Options
/// (236) and the loading screen (240), which has a chat box of its own.
const LOBBY_CHAT_Z: i32 = 214;

/// `[TEAM]` lines.
const TEAM_BLUE: Color = Color::srgb(0.45, 0.82, 1.0);
/// `[ALL]` lines.
const ALL_PARCHMENT: Color = Color::srgb(0.94, 0.86, 0.68);
/// `[SYSTEM]` lines.
const SYSTEM_GOLD: Color = Color::srgb(0.95, 0.76, 0.24);
const PING_GOLD: Color = Color::srgb(1.0, 0.84, 0.32);
const BODY_WHITE: Color = Color::srgb(0.96, 0.97, 0.98);

// ---------------------------------------------------------------------------------------
// Moderation
// ---------------------------------------------------------------------------------------

/// What this player wants to read, and the other opt-ins kept with it in
/// `chat_settings.json`. Nobody else learns of it. [`persist_chat_settings`] saves every
/// change, so callers only change the fields.
#[derive(Resource, Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ChatModeration {
    /// Options -> Profanity Filter. Off until the player asks for it.
    pub profanity_filter: bool,
    /// Whose lines are not shown, as [`mute_key`]s.
    pub muted_players: BTreeSet<String>,
    /// Options -> Export Match Stats JSON ([`crate::player_cards`]). Off by default.
    pub export_match_stats: bool,
}

/// `name` as the mute list spells it: case and outer spaces do not matter.
pub fn mute_key(name: &str) -> String {
    name.trim().to_lowercase()
}

/// The senders of this client's own lines, which no mute touches.
fn is_local_sender(sender: &str) -> bool {
    sender.eq_ignore_ascii_case("You") || is_system_sender(sender)
}

fn is_system_sender(sender: &str) -> bool {
    sender.eq_ignore_ascii_case("System")
}

/// Whether `entry` of the mute list can be about `name`: the same name, and no other tag.
fn is_entry_of(entry: &str, name: &str) -> bool {
    let name = mute_key(name);
    match (split_tag(entry), split_tag(&name)) {
        (Some(_), Some(_)) | (None, None) => entry == name,
        (Some((bare, _)), None) => bare == name,
        (None, Some((bare, _))) => entry == bare || entry == name,
    }
}

impl ChatModeration {
    /// The settings of somebody who never changed any.
    pub fn untouched() -> &'static Self {
        static UNTOUCHED: ChatModeration =
            ChatModeration { profanity_filter: false, muted_players: BTreeSet::new(), export_match_stats: false };
        &UNTOUCHED
    }

    /// `name` with the tag where it is known: `Ann#1234` is somebody else than `Ann#5678`. An
    /// entry without a tag, from `/mute Ann` or an older list, is about every Ann; an Ann whose
    /// tag nobody knows may be any of those muted.
    pub fn is_muted(&self, name: &str) -> bool {
        !is_local_sender(name.trim()) && self.muted_players.iter().any(|entry| is_entry_of(entry, name))
    }

    /// Hide `name`'s lines from now on. `false` when they already were, or for a name that is
    /// not another player's.
    pub fn mute(&mut self, name: &str) -> bool {
        let key = mute_key(name);
        !key.is_empty() && !is_local_sender(&key) && self.muted_players.insert(key)
    }

    /// Hear `name` again, whichever entry hid them. `false` when `name` was not muted.
    pub fn unmute(&mut self, name: &str) -> bool {
        let before = self.muted_players.len();
        self.muted_players.retain(|entry| !is_entry_of(entry, name));
        self.muted_players.len() < before
    }

    /// The settings in `path`. A missing or damaged file gives the defaults.
    pub fn load_from(path: &Path) -> Self {
        let mut read: Self =
            std::fs::read(path).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default();
        // A list edited by hand may hold capitals.
        read.muted_players = read.muted_players.iter().map(|n| mute_key(n)).filter(|n| !n.is_empty()).collect();
        read
    }

    fn load_or_default() -> Self {
        settings_path().map(|path| Self::load_from(&path)).unwrap_or_default()
    }
}

/// `chat_settings.json` beside `options.json`. Unit tests have none.
fn settings_path() -> Option<PathBuf> {
    crate::lobby::default_options_path().map(|options| options.with_file_name(SETTINGS_FILE))
}

/// Write `value` to `path` as JSON. It is renamed into place, so a reader (or a crash) never
/// meets half a file.
pub(crate) fn write_json_atomically(path: &Path, value: &impl Serialize) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(value)?)?;
    std::fs::rename(&tmp, path)
}

/// Save [`ChatModeration`] whenever it differs from what the file holds. The switches being
/// changed in the Options window wait until it saves them; the mute list does not.
pub(crate) fn persist_chat_settings(
    moderation: Res<ChatModeration>,
    options_window: Option<Res<crate::gui::OptionsModalState>>,
    mut saved: Local<Option<ChatModeration>>,
) {
    let Some(on_disk) = saved.as_ref() else {
        *saved = Some(moderation.clone());
        return;
    };
    if !moderation.is_changed() && !options_window.as_ref().is_some_and(|w| w.is_changed()) {
        return;
    }
    let before = options_window.and_then(|w| w.before);
    let keep = before.map_or_else(|| moderation.clone(), |before| before.chat_on_file(&moderation));
    if on_disk == &keep {
        return;
    }
    if let Some(path) = settings_path()
        && let Err(e) = write_json_atomically(&path, &keep)
    {
        warn!("the chat settings could not be saved: {e}");
    }
    *saved = Some(keep);
}

/// Words the filter hides, besides every word with "fuck" in it (no other English word has).
/// They are matched whole, so "assault", "cockpit" and "Scunthorpe" stay as they are.
const HIDDEN_WORDS: [&str; 72] = [
    "asshole", "assholes", "beaner", "beaners", "bitch", "bitches", "bitching", "bullshit", "chink", "chinks",
    "cocksucker", "cocksuckers", "cocksucking", "coon", "coons", "cunt", "cunts", "dipshit", "dipshits", "fag",
    "faggot", "faggots", "faggy", "fags", "gook", "gooks", "horseshit", "kike", "kikes", "nigga", "niggas", "niggaz",
    "nigger", "niggers", "paki", "pakis", "pussies", "pussy", "raghead", "ragheads", "retard", "retarded", "retards",
    "shit", "shits", "shithead", "shitheads", "shithole", "shitter", "shitting", "shitty", "slut", "sluts", "slutty",
    "spic", "spics", "towelhead", "towelheads", "trannies", "tranny", "twat", "twats", "wanker", "wankers", "wetback",
    "wetbacks", "whore", "whores", "whoring", "bullshitting", "bullshitter", "shite",
];

/// `word` with every run of three or more equal letters cut to `keep` of them.
fn squeeze(word: &str, keep: usize) -> String {
    let chars: Vec<char> = word.chars().collect();
    let runs = chars.chunk_by(|a, b| a == b);
    runs.flat_map(|run| run.iter().take(if run.len() >= 3 { keep } else { run.len() })).collect()
}

fn is_hidden_word(word: &str) -> bool {
    if !word.chars().any(char::is_alphabetic) {
        return false;
    }
    let plain = word.to_lowercase();
    // The common disguises, as in "sh1t".
    let undisguised: String = plain
        .chars()
        .map(|c| match c {
            '0' => 'o',
            '1' => 'i',
            '3' => 'e',
            '4' | '@' => 'a',
            '5' | '$' => 's',
            '7' => 't',
            c => c,
        })
        .collect();
    let bare = plain.trim_end_matches(|c: char| c.is_ascii_digit());
    [plain.as_str(), bare, undisguised.as_str()].into_iter().any(|word| {
        [word.to_string(), squeeze(word, 1), squeeze(word, 2)]
            .iter()
            .any(|w| w.contains("fuck") || HIDDEN_WORDS.contains(&w.as_str()))
    })
}

/// `text` with severe profanity and slurs replaced by `****` when `enabled`, whole words
/// only; untouched otherwise.
pub fn filter_chat_text(text: &str, enabled: bool) -> String {
    if !enabled {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut word = String::new();
    let close = |word: &mut String, out: &mut String| {
        out.push_str(if is_hidden_word(word) { "****" } else { word });
        word.clear();
    };
    for c in text.chars() {
        // "@name" opens a mention; inside a word the sign stands for a letter.
        if c.is_alphanumeric() || c == '$' || (c == '@' && !word.is_empty()) {
            word.push(c);
        } else {
            close(&mut word, &mut out);
            out.push(c);
        }
    }
    close(&mut word, &mut out);
    out
}

/// Carry out `/mute <name>`, `/unmute <name>` or `/muted` and return the answer. `None` for
/// any other text, which is sent as chat.
fn run_chat_command(text: &str, moderation: &mut ChatModeration) -> Option<String> {
    let (command, rest) = text.split_once(char::is_whitespace).unwrap_or((text, ""));
    let name = rest.trim().trim_matches('"').trim();
    let command = command.to_lowercase();
    Some(match command.as_str() {
        "/mute" | "/unmute" if name.is_empty() => format!("Usage: {command} <player name>"),
        "/mute" if is_local_sender(name) => format!("{name} cannot be muted."),
        "/mute" if moderation.mute(name) => format!("Muted {name}. /unmute {name} brings their chat back."),
        "/mute" => format!("{name} is already muted."),
        "/unmute" if moderation.unmute(name) => format!("Unmuted {name}."),
        "/unmute" => format!("{name} is not muted."),
        "/muted" if moderation.muted_players.is_empty() => "Nobody is muted.".to_string(),
        "/muted" => {
            let names: Vec<&str> = moderation.muted_players.iter().map(String::as_str).collect();
            format!("Muted: {}", names.join(", "))
        }
        _ => return None,
    })
}

// ---------------------------------------------------------------------------------------
// Where chat works
// ---------------------------------------------------------------------------------------

/// Where the player is, as far as chat is concerned.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ChatContext {
    /// The main menu, or a window that needs the keys.
    Closed,
    #[default]
    InMatch,
    LoadingScreen,
    /// The lobby with [`ChatState::allow_in_lobby`] set: a session's room.
    Lobby,
}

impl ChatContext {
    pub fn of(
        lobby: Option<&crate::lobby::LobbyState>,
        keybinds: Option<&crate::keybinds::KeybindConfig>,
        options: Option<&crate::gui::OptionsModalState>,
        allow_in_lobby: bool,
    ) -> Self {
        if lobby.is_some_and(|l| l.loading_visible) {
            Self::LoadingScreen
        } else if keybinds.is_some_and(|k| k.modal_open) || options.is_some_and(|o| o.open) {
            Self::Closed
        } else if lobby.is_some_and(|l| l.open) {
            if allow_in_lobby { Self::Lobby } else { Self::Closed }
        } else {
            Self::InMatch
        }
    }
}

/// One line in the chat log.
#[derive(Debug, Clone)]
pub struct ChatEntry {
    pub sender: String,
    pub text: String,
    pub team_only: bool,
    pub age_secs: f32,
    /// Milestone 41: the ping this line reports (its color and icon), if it is one.
    pub ping_kind: Option<TacticalPingKind>,
}

/// Who the player's own lines in the log are from.
const OWN_NAME: &str = "You";

/// Local chat bar, the fading log, and messages waiting for `poz2-net`.
///
/// [`ChatState::outgoing_queue`] entries are `(team_only, text)`. The match loop
/// drains them onto the multiplayer socket. Other players' lines arrive through
/// [`ChatState::push_incoming_moderated`], this client's own through
/// [`ChatState::push_incoming`].
#[derive(Resource, Default, Debug)]
pub struct ChatState {
    pub typing: bool,
    pub team_only: bool,
    pub input_buf: String,
    pub messages: Vec<ChatEntry>,
    pub outgoing_queue: Vec<(bool, String)>,
    /// Chat works in the lobby too. Set it while a session's room is up and clear it on the
    /// way out; the main menu keeps its keys.
    pub allow_in_lobby: bool,
    /// Where the player was last frame.
    pub(crate) context: ChatContext,
    /// A text field of the menus had the keyboard when this frame began: the Enter that
    /// leaves it must not open the chat bar.
    pub(crate) field_focused: bool,
}

impl ChatState {
    /// Stop typing and drop the unsent text.
    pub(crate) fn stop_typing(&mut self) {
        self.typing = false;
        self.input_buf.clear();
    }

    /// Append another player's line, unless they are muted, through the profanity filter.
    pub fn push_incoming_moderated(
        &mut self,
        sender: String,
        text: String,
        team_only: bool,
        moderation: &ChatModeration,
    ) {
        self.push_incoming_from(ChatSender { full: sender.clone(), name: sender }, &text, team_only, moderation);
    }

    /// [`Self::push_incoming_moderated`] for a sender the match knows more of than the name.
    pub(crate) fn push_incoming_from(&mut self, sender: ChatSender, text: &str, team_only: bool, moderation: &ChatModeration) {
        if !moderation.is_muted(&sender.full) {
            self.push_incoming(sender.name, filter_chat_text(text, moderation.profanity_filter), team_only);
        }
    }

    /// Append a line of this client: the local player's own, or a system note.
    ///
    /// The log keeps the newest 8 lines. Lines older than 24s stay only while the
    /// bar is open; [`handle_chat_and_pings`] drops them otherwise.
    pub fn push_incoming(&mut self, sender: String, text: String, team_only: bool) {
        self.messages.push(ChatEntry {
            sender,
            text,
            team_only,
            age_secs: 0.0,
            ping_kind: None,
        });
        trim_messages(self);
    }

    /// Whether the log already has this line as the player's own: a server sends everybody's
    /// lines to everybody, their author included.
    pub fn shows_own_line(&self, text: &str, team_only: bool) -> bool {
        let words = |line: &str| line.split_whitespace().map(str::to_string).collect::<Vec<_>>();
        let said = words(text);
        self.messages.iter().any(|m| m.sender == OWN_NAME && m.team_only == team_only && words(&m.text) == said)
    }

    /// Append a team ping line, colored and tagged by its `kind`.
    pub fn push_ping_line(&mut self, kind: TacticalPingKind, text: String) {
        self.messages.push(ChatEntry {
            sender: String::new(),
            text,
            team_only: true,
            age_secs: 0.0,
            ping_kind: Some(kind),
        });
        trim_messages(self);
    }
}

/// A local ping and a lockstep ping beacon closer than this (metres, per axis) are the
/// same ping (the sim clamps pings into the playable map, so the points may differ a little).
pub const PING_MIRROR_M: f32 = 0.5;

/// A gold/cyan beacon on the battlefield.
#[derive(Debug, Clone)]
pub struct TacticalPing {
    pub x: f32,
    pub z: f32,
    pub team_only: bool,
    pub remaining_secs: f32,
    pub max_secs: f32,
}

/// Live pings. Expired ones are removed by [`handle_chat_and_pings`].
#[derive(Resource, Default, Debug)]
pub struct TacticalPingState {
    pub pings: Vec<TacticalPing>,
    /// Milestone 41: the kind of each typed ping in [`Self::pings`] (keyed by its
    /// position); pings without an entry are classic.
    pub typed: Vec<TypedPingMark>,
    /// Newest sim tick whose teammate pings were shown.
    pub last_sim_ping_tick: Option<u64>,
    /// The tick of the last answer of an AI teammate the chat has shown.
    pub last_answer_tick: Option<u64>,
}

/// The kind of one typed ping in [`TacticalPingState::pings`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TypedPingMark {
    pub x: f32,
    pub z: f32,
    pub kind: TacticalPingKind,
}

impl TacticalPingState {
    /// Add a beacon at `(x, z)` of `kind` lasting `secs`.
    pub fn push_kind(&mut self, kind: TacticalPingKind, x: f32, z: f32, secs: f32) {
        self.pings.push(TacticalPing {
            x,
            z,
            team_only: true,
            remaining_secs: secs,
            max_secs: secs,
        });
        if kind != TacticalPingKind::Default {
            self.typed.push(TypedPingMark { x, z, kind });
        }
    }

    /// Drop the pings a lockstep beacon now shows (within [`PING_MIRROR_M`] of a point in
    /// `shown`), with their typed marks. Returns how many went.
    pub fn retire_mirrored(&mut self, shown: &[(f32, f32)]) -> usize {
        let near = |x: f32, z: f32| {
            shown
                .iter()
                .any(|&(bx, bz)| (bx - x).abs() <= PING_MIRROR_M && (bz - z).abs() <= PING_MIRROR_M)
        };
        let before = self.pings.len();
        self.pings.retain(|p| !near(p.x, p.z));
        let pings = &self.pings;
        self.typed.retain(|m| pings.iter().any(|p| p.x == m.x && p.z == m.z));
        before - self.pings.len()
    }

    /// The kind of `ping` (classic when it carries no typed mark).
    pub fn kind_of(&self, ping: &TacticalPing) -> TacticalPingKind {
        self.typed
            .iter()
            .rev()
            .find(|m| m.x == ping.x && m.z == ping.z)
            .map_or(TacticalPingKind::Default, |m| m.kind)
    }
}

/// Beacon color of a ping kind: classic gold, Attack red, Defend blue, Need Help green,
/// Danger orange, Capture violet.
pub fn ping_kind_color(kind: TacticalPingKind) -> Color {
    match kind {
        TacticalPingKind::Default => PING_GOLD,
        TacticalPingKind::Attack => Color::srgb(1.0, 0.30, 0.24),
        TacticalPingKind::Defend => Color::srgb(0.36, 0.62, 1.0),
        TacticalPingKind::NeedHelp => Color::srgb(0.42, 0.95, 0.46),
        TacticalPingKind::Danger => Color::srgb(1.0, 0.58, 0.12),
        TacticalPingKind::Capture => Color::srgb(0.80, 0.58, 1.0),
    }
}

/// Short icon of a ping kind in chat (the HUD fonts are ASCII).
pub fn ping_kind_icon(kind: TacticalPingKind) -> &'static str {
    match kind {
        TacticalPingKind::Default => "(o)",
        TacticalPingKind::Attack => ">>",
        TacticalPingKind::Defend => "[#]",
        TacticalPingKind::NeedHelp => "(+)",
        TacticalPingKind::Danger => "/!\\",
        TacticalPingKind::Capture => "|>",
    }
}

/// The chat line of a ping: `[TEAM] >> ATTACK ping at (12, -40)`, with the sender's name
/// for a teammate's ping. An empty `label` is the classic "Pinged position".
pub fn ping_chat_line(kind: TacticalPingKind, label: &str, x: f32, z: f32, sender: Option<&str>) -> String {
    let who = sender.map(|s| format!("{s}: ")).unwrap_or_default();
    let label = if label.is_empty() {
        crate::input::typed_ping_label(kind)
    } else {
        label
    };
    if label.is_empty() {
        format!("[TEAM] {who}Pinged position ({x:.0}, {z:.0})")
    } else if kind == TacticalPingKind::Default {
        format!("[TEAM] {who}{label} ping at ({x:.0}, {z:.0})")
    } else {
        format!("[TEAM] {who}{} {label} ping at ({x:.0}, {z:.0})", ping_kind_icon(kind))
    }
}

/// Place a ping from the local player: the beacon and chat line here, and
/// [`SimCommand::TacticalPing`] so teammates see it (lockstep carries it).
pub fn place_local_ping(
    chat: &mut ChatState,
    pings: &mut TacticalPingState,
    sim: Option<&mut SimResource>,
    kind: TacticalPingKind,
    label: &str,
    x: f32,
    z: f32,
) {
    pings.push_kind(kind, x, z, PING_SECS);
    chat.push_ping_line(kind, ping_chat_line(kind, label, x, z, None));
    if let Some(sim) = sim {
        sim.issue_player_commands(&[SimCommand::TacticalPing { kind, x, z }]);
    }
}

/// Show teammates' pings the sim accepted since the last call ([`poz2_sim::SimWorld::last_tactical_pings`]).
/// The local player's own pings already showed when they were placed.
pub fn ingest_sim_pings(
    chat: &mut ChatState,
    pings: &mut TacticalPingState,
    world: &poz2_sim::SimWorld,
    local_pid: poz2_sim::PlayerId,
    sender_name: impl Fn(poz2_sim::PlayerId) -> String,
) -> usize {
    if pings.last_sim_ping_tick.is_some_and(|t| world.tick < t) {
        // A new match or a rewind: start over.
        pings.last_sim_ping_tick = None;
    }
    let Some(team) = world.players.get(usize::from(local_pid)).map(|p| p.team) else {
        return 0;
    };
    let since = pings.last_sim_ping_tick;
    let mut shown = 0;
    let mut newest = since;
    for ev in &world.last_tactical_pings {
        if since.is_some_and(|t| ev.tick <= t) {
            continue;
        }
        newest = Some(newest.map_or(ev.tick, |t| t.max(ev.tick)));
        if ev.team != team || ev.player == local_pid {
            continue;
        }
        pings.push_kind(ev.kind, ev.x, ev.z, PING_SECS);
        let name = sender_name(ev.player);
        chat.push_ping_line(ev.kind, ping_chat_line(ev.kind, "", ev.x, ev.z, Some(&name)));
        shown += 1;
    }
    pings.last_sim_ping_tick = newest;
    shown
}

/// More inputs of [`handle_chat_and_pings`]: the sim (to send and receive pings), the options
/// (classic or typed pings), the mute list the slash commands change, and the minimap the chat
/// stands on.
#[derive(bevy::ecs::system::SystemParam)]
pub struct PingContext<'w, 's> {
    sim: Option<ResMut<'w, SimResource>>,
    options: Option<Res<'w, crate::lobby::GameOptions>>,
    moderation: Option<ResMut<'w, ChatModeration>>,
    options_window: Option<Res<'w, crate::gui::OptionsModalState>>,
    minimap: MinimapPlace<'w, 's>,
    names: crate::player_names::NameSource<'w>,
}

#[derive(Component)]
pub struct ChatHistoryRoot;

#[derive(Component, Clone, Copy)]
pub struct ChatLineSlot(u8);

#[derive(Component)]
pub struct ChatInputRoot;

#[derive(Component)]
pub struct ChatInputPrefix;

#[derive(Component)]
pub struct ChatInputBody;

/// The chat settings, and the keys chat takes from the menus. The chat widgets themselves come
/// from [`spawn_chat_ui`].
pub(crate) struct ChatPlugin;

impl Plugin for ChatPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(ChatModeration::load_or_default())
            .add_systems(PreUpdate, shield_chat_keys.after(bevy::input::InputSystems))
            .add_systems(Last, persist_chat_settings);
    }
}

/// Before anything reads the frame's keys: note whether a text field of the menus has the
/// keyboard, and while the player types chat over a menu or the loading screen keep the keys
/// from the hotkeys behind it. The chat bar itself reads key events, which stay.
pub(crate) fn shield_chat_keys(
    chat: Option<ResMut<ChatState>>,
    lobby: Option<Res<crate::lobby::LobbyState>>,
    online: Option<Res<crate::lobby::online::OnlineState>>,
    keybinds: Option<Res<crate::keybinds::KeybindConfig>>,
    options: Option<Res<crate::gui::OptionsModalState>>,
    mut keys: ResMut<ButtonInput<KeyCode>>,
) {
    let Some(mut chat) = chat else { return };
    let focused = lobby.as_deref().is_some_and(|l| l.open && l.text_field_focused())
        || online.is_some_and(|o| o.editing_search || o.social.typing.is_some());
    if chat.field_focused != focused {
        chat.field_focused = focused;
    }
    let context = ChatContext::of(lobby.as_deref(), keybinds.as_deref(), options.as_deref(), chat.allow_in_lobby);
    if chat.typing && matches!(context, ChatContext::Lobby | ChatContext::LoadingScreen) {
        let fresh: Vec<KeyCode> = keys.get_just_pressed().copied().collect();
        for key in fresh {
            keys.clear_just_pressed(key);
        }
    }
}

/// The dark-steel entry bar above the event feed, and over it the translucent log.
///
/// The bar stays `Display::None` until Enter opens it. Safe to call once at startup.
pub fn spawn_chat_ui(commands: &mut Commands) {
    commands.init_resource::<ChatState>();
    commands.init_resource::<TacticalPingState>();

    commands
        .spawn((
            ChatHistoryRoot,
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(10.0),
                bottom: Val::Px(CHAT_BAR_BOTTOM_PX + CHAT_BAR_H + 4.0),
                width: Val::Px(420.0),
                flex_direction: FlexDirection::Column,
                // The newest lines stay when there is no room for all of them.
                justify_content: JustifyContent::FlexEnd,
                overflow: Overflow::clip(),
                row_gap: Val::Px(3.0),
                ..default()
            },
            Pickable::IGNORE,
            ZIndex(30),
            GlobalZIndex(0),
        ))
        .with_children(|stack| {
            for slot in 0..HISTORY_LINES {
                stack.spawn((
                    ChatLineSlot(slot),
                    Node {
                        width: Val::Percent(100.0),
                        flex_shrink: 0.0,
                        padding: UiRect::axes(Val::Px(8.0), Val::Px(2.0)),
                        display: Display::None,
                        ..default()
                    },
                    BackgroundColor(Color::srgba(0.03, 0.035, 0.045, 0.0)),
                    Text::new(""),
                    TextFont {
                        font_size: FontSize::Px(14.0),
                        ..default()
                    },
                    TextColor(Color::srgba(0.95, 0.95, 0.92, 0.0)),
                    Pickable::IGNORE,
                ));
            }
        });

    commands
        .spawn((
            ChatInputRoot,
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(10.0),
                bottom: Val::Px(CHAT_BAR_BOTTOM_PX),
                width: Val::Px(420.0),
                height: Val::Px(CHAT_BAR_H),
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                padding: UiRect::horizontal(Val::Px(8.0)),
                border: UiRect::all(Val::Px(1.0)),
                display: Display::None,
                ..default()
            },
            BackgroundColor(Color::srgba(0.06, 0.068, 0.078, 0.94)),
            BorderColor::all(Color::srgba(0.52, 0.58, 0.64, 0.92)),
            Pickable::IGNORE,
            ZIndex(32),
            GlobalZIndex(0),
        ))
        .with_children(|row| {
            row.spawn((
                ChatInputPrefix,
                Text::new("[ALL] > "),
                TextFont {
                    font_size: FontSize::Px(14.0),
                    ..default()
                },
                TextColor(ALL_PARCHMENT),
                Pickable::IGNORE,
            ));
            row.spawn((
                ChatInputBody,
                Text::new(""),
                TextFont {
                    font_size: FontSize::Px(14.0),
                    ..default()
                },
                TextColor(BODY_WHITE),
                Pickable::IGNORE,
            ));
        });
}

/// Hotkeys, chat capture, ping lifetime, and the chat widgets.
///
/// Enter opens `[TEAM]` and Shift+Enter `[ALL]` wherever [`ChatContext`] allows chat. While
/// the bar is open, Enter sends and Escape cancels. In a match, Alt+Left-click or Ctrl+P
/// drops a 6s team ping at `ctrl.hover_world`.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub fn handle_chat_and_pings(
    time: Res<Time>,
    keys: Res<ButtonInput<KeyCode>>,
    mouse: Res<ButtonInput<MouseButton>>,
    mut char_ev: MessageReader<bevy::input::keyboard::KeyboardInput>,
    mut chat: ResMut<ChatState>,
    mut pings: ResMut<TacticalPingState>,
    mut ctrl: ResMut<PlayerControlState>,
    lobby: Option<Res<crate::lobby::LobbyState>>,
    keybinds: Option<Res<crate::keybinds::KeybindConfig>>,
    mut sfx: MessageWriter<GameSfx>,
    mut ping_ctx: PingContext,
    mut history_q: Query<
        (
            &ChatLineSlot,
            &mut Node,
            &mut Text,
            &mut TextColor,
            &mut BackgroundColor,
        ),
        Without<ChatInputRoot>,
    >,
    mut root_q: Query<
        (&mut Node, &mut GlobalZIndex, Has<ChatInputRoot>),
        (Or<(With<ChatInputRoot>, With<ChatHistoryRoot>)>, Without<ChatLineSlot>),
    >,
    mut prefix_q: Query<
        (&mut Text, &mut TextColor),
        (
            With<ChatInputPrefix>,
            Without<ChatLineSlot>,
            Without<ChatInputBody>,
        ),
    >,
    mut body_q: Query<
        &mut Text,
        (
            With<ChatInputBody>,
            Without<ChatLineSlot>,
            Without<ChatInputPrefix>,
        ),
    >,
) {
    let dt = time.delta_secs();
    age_messages(&mut chat, dt);
    age_pings(&mut pings, dt);
    let distinct = ping_ctx
        .options
        .as_deref()
        .is_some_and(|o| o.distinct_tactical_pings);
    if let Some(sim) = ping_ctx.sim.as_deref() {
        let names = |pid: poz2_sim::PlayerId| ping_ctx.names.of(sim, pid).text();
        if ingest_sim_pings(&mut chat, &mut pings, &sim.world, sim.local_player_id, names) > 0 {
            sfx.write(GameSfx::MapPing);
        }
        if ping_ctx.options.as_deref().is_none_or(|o| o.ai_ping_answers) {
            crate::ai_teammates::show_call_answers(&mut chat, &mut pings.last_answer_tick, &sim.world, sim.local_player_id, names);
        }
    }

    let context = ChatContext::of(lobby.as_deref(), keybinds.as_deref(), ping_ctx.options_window.as_deref(), chat.allow_in_lobby);
    // The match takes the keyboard back when the loading screen or the room gives way to it.
    if context == ChatContext::Closed || (context == ChatContext::InMatch && chat.context != context) {
        chat.stop_typing();
    }
    chat.context = context;
    // One text field at a time: a click into a field of the lobby ends the chat line.
    let field_focused = context == ChatContext::Lobby && chat.field_focused;
    if field_focused && chat.typing {
        chat.stop_typing();
    }
    // PT-25: a click on the battlefield closes a chat line nobody typed into. An open, empty
    // line looked like a dead mouse: every click on a squad was dropped until Escape.
    if context == ChatContext::InMatch
        && chat.typing
        && chat.input_buf.trim().is_empty()
        && !ctrl.ui_pointer_busy
        && mouse.any_just_pressed([MouseButton::Left, MouseButton::Right])
    {
        chat.stop_typing();
    }
    let mut opened_this_frame = false;
    if context == ChatContext::Closed || field_focused {
        char_ev.clear();
    } else if !chat.typing {
        let open_team_chat = keybinds
            .as_deref()
            .map(|kb| kb.just_pressed(crate::keybinds::KeyAction::TeamChat, &keys))
            .unwrap_or_else(|| enter_just_pressed(&keys) && !shift_held(&keys));
        let open_all_chat = keybinds
            .as_deref()
            .map(|kb| kb.just_pressed(crate::keybinds::KeyAction::AllChat, &keys))
            .unwrap_or_else(|| enter_just_pressed(&keys) && shift_held(&keys));
        if open_team_chat || open_all_chat {
            chat.typing = true;
            chat.team_only = open_team_chat && !open_all_chat;
            chat.input_buf.clear();
            opened_this_frame = true;
        } else if context == ChatContext::InMatch && !ctrl.ui_pointer_busy {
            let ping_attack = keybinds
                .as_deref()
                .is_some_and(|kb| kb.just_pressed(crate::keybinds::KeyAction::PingAttack, &keys));
            let ping_defend = keybinds
                .as_deref()
                .is_some_and(|kb| kb.just_pressed(crate::keybinds::KeyAction::PingDefend, &keys));
            let ping_capture = keybinds
                .as_deref()
                .is_some_and(|kb| kb.just_pressed(crate::keybinds::KeyAction::PingCapture, &keys));
            let alt_click = alt_held(&keys)
                && mouse.just_pressed(MouseButton::Left)
                && ctrl.mode == PlacementMode::Normal
                && !ctrl.show_tactical_map;
            if distinct && let Some(kind) = crate::input::ping_selector_hotkey(&keys) {
                ctrl.ping_selector = kind;
                chat.push_ping_line(
                    kind,
                    format!(
                        "Alt+click pings {} {}",
                        ping_kind_icon(kind),
                        crate::input::typed_ping_label(kind)
                    ),
                );
            }
            let presses = PingKeyPresses {
                attack: ping_attack,
                defend: ping_defend,
                capture: ping_capture,
                need_help: crate::input::ctrl_chord_just_pressed(&keys, KeyCode::KeyH),
                danger: crate::input::ctrl_chord_just_pressed(&keys, KeyCode::KeyX),
                alt_click,
            };
            let at = match ping_ctx.sim.as_deref() {
                Some(sim) => crate::input::aim_ground(&sim.world, &ctrl),
                None => ctrl.hover_world,
            };
            if let (Some(hit), Some((kind, label))) = (
                at,
                crate::input::resolve_ping_press(distinct, presses, ctrl.ping_selector),
            ) {
                place_local_ping(
                    &mut chat,
                    &mut pings,
                    ping_ctx.sim.as_deref_mut(),
                    kind,
                    label,
                    hit.x,
                    hit.z,
                );
                sfx.write(GameSfx::MapPing);
                if alt_click {
                    ctrl.ui_pointer_busy = true;
                }
            }
        }
    }

    if chat.typing && !opened_this_frame {
        for ev in char_ev.read() {
            if !chat.typing {
                break;
            }
            let moderation = ping_ctx.moderation.as_deref_mut();
            apply_typing_event(&mut chat, &keys, ev, moderation.unwrap_or(&mut ChatModeration::default()));
        }
    } else {
        // Drop the Enter that opened the bar, or it would submit on the next frame.
        char_ev.clear();
    }

    if chat.typing {
        ctrl.ui_pointer_busy = true;
    }

    let canvas_h = ping_ctx.minimap.canvas().y;
    place_chat_widgets(context, chat.typing, ping_ctx.minimap.lift(), canvas_h, &mut root_q);
    sync_chat_widgets(
        &chat,
        time.elapsed_secs(),
        &mut history_q,
        &mut prefix_q,
        &mut body_q,
    );
}

/// The local player's own pings in the moment before the sim echoes them, drawn exactly like
/// the ones that came through it.
pub fn draw_tactical_pings(
    sim: Res<SimResource>,
    pings: Res<TacticalPingState>,
    mut gizmos: Gizmos,
) {
    for ping in &pings.pings {
        let age = (ping.max_secs - ping.remaining_secs).max(0.0);
        let alpha = ping.remaining_secs.clamp(0.0, 1.0);
        crate::draw_ping_mark(&mut gizmos, &sim.world, pings.kind_of(ping), (ping.x, ping.z), age, alpha);
    }
}

fn age_messages(chat: &mut ChatState, dt: f32) {
    for entry in &mut chat.messages {
        entry.age_secs += dt;
    }
    if !chat.typing {
        chat.messages
            .retain(|entry| entry.age_secs < MESSAGE_LIFE_SECS);
    }
    trim_messages(chat);
}

fn trim_messages(chat: &mut ChatState) {
    let len = chat.messages.len();
    if len > VISIBLE_MESSAGES {
        chat.messages.drain(0..len - VISIBLE_MESSAGES);
    }
}

fn age_pings(pings: &mut TacticalPingState, dt: f32) {
    for ping in &mut pings.pings {
        ping.remaining_secs -= dt;
    }
    pings.pings.retain(|ping| ping.remaining_secs > 0.0);
    let live = &pings.pings;
    pings
        .typed
        .retain(|m| live.iter().any(|p| p.x == m.x && p.z == m.z));
}

fn apply_typing_event(
    chat: &mut ChatState,
    keys: &ButtonInput<KeyCode>,
    ev: &bevy::input::keyboard::KeyboardInput,
    moderation: &mut ChatModeration,
) {
    if !ev.state.is_pressed() || !chat.typing {
        return;
    }
    let submit = matches!(ev.logical_key, Key::Enter)
        || ev.key_code == KeyCode::Enter
        || ev.key_code == KeyCode::NumpadEnter;
    let cancel = matches!(ev.logical_key, Key::Escape) || ev.key_code == KeyCode::Escape;
    let erase = matches!(ev.logical_key, Key::Backspace)
        || ev.key_code == KeyCode::Backspace
        || ev.key_code == KeyCode::NumpadBackspace;
    let space = matches!(ev.logical_key, Key::Space) || ev.key_code == KeyCode::Space;
    // Ctrl/Alt belong to ping and other hotkeys. Shift still arrives as `Key::Character`.
    let modified = ctrl_held(keys) || alt_held(keys);

    if submit && !ev.repeat {
        commit_chat(chat, moderation);
    } else if cancel && !ev.repeat {
        chat.stop_typing();
    } else if erase {
        chat.input_buf.pop();
    } else if !modified && space {
        push_chars(&mut chat.input_buf, " ");
    } else if !modified && let Key::Character(text) = &ev.logical_key {
        push_chars(&mut chat.input_buf, text.as_str());
    }
}

/// Send the typed line, or carry it out here when it is a slash command.
fn commit_chat(chat: &mut ChatState, moderation: &mut ChatModeration) {
    let text = chat.input_buf.trim().to_string();
    if let Some(answer) = run_chat_command(&text, moderation) {
        chat.push_incoming("SYSTEM".to_string(), answer, false);
    } else if !text.is_empty() {
        let team_only = chat.team_only;
        chat.outgoing_queue.push((team_only, text.clone()));
        chat.push_incoming(OWN_NAME.to_string(), text, team_only);
    }
    chat.stop_typing();
}

fn push_chars(buf: &mut String, extra: &str) {
    for ch in extra.chars() {
        if ch.is_control() {
            continue;
        }
        if buf.chars().count() >= MAX_CHAT_CHARS {
            break;
        }
        buf.push(ch);
    }
}

fn enter_just_pressed(keys: &ButtonInput<KeyCode>) -> bool {
    keys.just_pressed(KeyCode::Enter) || keys.just_pressed(KeyCode::NumpadEnter)
}

fn shift_held(keys: &ButtonInput<KeyCode>) -> bool {
    keys.pressed(KeyCode::ShiftLeft) || keys.pressed(KeyCode::ShiftRight)
}

fn ctrl_held(keys: &ButtonInput<KeyCode>) -> bool {
    keys.pressed(KeyCode::ControlLeft) || keys.pressed(KeyCode::ControlRight)
}

fn alt_held(keys: &ButtonInput<KeyCode>) -> bool {
    keys.pressed(KeyCode::AltLeft) || keys.pressed(KeyCode::AltRight)
}

struct ShownLine {
    text: String,
    rgb: Color,
    alpha: f32,
}

fn shown_lines(chat: &ChatState) -> Vec<ShownLine> {
    chat.messages
        .iter()
        .filter(|entry| chat.typing || entry.age_secs < MESSAGE_LIFE_SECS)
        .map(|entry| {
            let (text, rgb) = entry_label(entry);
            ShownLine {
                text,
                rgb,
                alpha: line_alpha(entry.age_secs, chat.typing),
            }
        })
        .collect()
}

/// How `entry` reads, and in which colour.
pub(crate) fn entry_label(entry: &ChatEntry) -> (String, Color) {
    if entry.sender.is_empty() {
        return (entry.text.clone(), ping_kind_color(entry.ping_kind.unwrap_or_default()));
    }
    if is_system_sender(&entry.sender) {
        return (format!("[SYSTEM] {}", entry.text), SYSTEM_GOLD);
    }
    let (scope, rgb) = scope_label(entry.team_only);
    (format!("{scope} {}: {}", entry.sender, entry.text), rgb)
}

/// The tag and colour of team chat and of all chat.
pub(crate) fn scope_label(team_only: bool) -> (&'static str, Color) {
    if team_only { ("[TEAM]", TEAM_BLUE) } else { ("[ALL]", ALL_PARCHMENT) }
}

/// The line being typed, with its blinking caret.
pub(crate) fn typed_line(chat: &ChatState, elapsed_secs: f32) -> String {
    let caret = if chat.typing && (elapsed_secs * 2.4).sin() >= 0.0 { "|" } else { "" };
    format!("{}{caret}", chat.input_buf)
}

fn line_alpha(age_secs: f32, typing: bool) -> f32 {
    if typing || age_secs <= MESSAGE_LIFE_SECS - MESSAGE_FADE_SECS {
        1.0
    } else {
        (1.0 - (age_secs - (MESSAGE_LIFE_SECS - MESSAGE_FADE_SECS)) / MESSAGE_FADE_SECS)
            .clamp(0.0, 1.0)
    }
}

/// The log and the bar beside the match's HUD, or the bar alone in the lobby's bottom left
/// corner over its panels: the room shows the newest lines itself. The loading screen covers
/// both and draws its own. In a match both stand on the minimap, over the event feed: `lift` is
/// how much higher the minimap reaches than at its spawned size.
#[allow(clippy::type_complexity)]
/// How high the log may reach, and how much of it there is at least.
const LOG_TOP: f32 = crate::gui::team_status::TEAM_BUTTON_FOOT + 6.0;
const LOG_LEAST_H: f32 = 102.0;

fn place_chat_widgets(
    context: ChatContext,
    typing: bool,
    lift: f32,
    canvas_h: f32,
    root_q: &mut Query<
        (&mut Node, &mut GlobalZIndex, Has<ChatInputRoot>),
        (Or<(With<ChatInputRoot>, With<ChatHistoryRoot>)>, Without<ChatLineSlot>),
    >,
) {
    let in_lobby = context == ChatContext::Lobby;
    for (mut node, mut z, is_bar) in root_q.iter_mut() {
        let bottom = Val::Px(match (is_bar, in_lobby) {
            (true, true) => 12.0,
            (true, false) => CHAT_BAR_BOTTOM_PX + lift,
            (false, _) => CHAT_BAR_BOTTOM_PX + lift + CHAT_BAR_H + 4.0,
        });
        let shown = if is_bar { typing } else { !in_lobby };
        let display = if shown { Display::Flex } else { Display::None };
        // In a match the log ends under the TEAM button.
        let max_height = match (is_bar, bottom) {
            (false, Val::Px(foot)) if canvas_h.is_finite() => Val::Px((canvas_h - foot - LOG_TOP).max(LOG_LEAST_H)),
            _ => Val::Auto,
        };
        if (node.bottom, node.display, node.max_height) != (bottom, display, max_height) {
            (node.bottom, node.display, node.max_height) = (bottom, display, max_height);
        }
        z.set_if_neq(GlobalZIndex(if in_lobby { LOBBY_CHAT_Z } else { 0 }));
    }
}

#[allow(clippy::type_complexity)]
fn sync_chat_widgets(
    chat: &ChatState,
    elapsed_secs: f32,
    history_q: &mut Query<
        (
            &ChatLineSlot,
            &mut Node,
            &mut Text,
            &mut TextColor,
            &mut BackgroundColor,
        ),
        Without<ChatInputRoot>,
    >,
    prefix_q: &mut Query<
        (&mut Text, &mut TextColor),
        (
            With<ChatInputPrefix>,
            Without<ChatLineSlot>,
            Without<ChatInputBody>,
        ),
    >,
    body_q: &mut Query<
        &mut Text,
        (
            With<ChatInputBody>,
            Without<ChatLineSlot>,
            Without<ChatInputPrefix>,
        ),
    >,
) {
    let lines = shown_lines(chat);
    for (slot, mut node, mut text, mut color, mut background) in history_q.iter_mut() {
        if let Some(line) = lines.get(slot.0 as usize) {
            node.display = Display::Flex;
            if text.0 != line.text {
                text.0.clone_from(&line.text);
            }
            *color = TextColor(with_alpha(line.rgb, line.alpha));
            *background = BackgroundColor(Color::srgba(0.03, 0.035, 0.045, 0.62 * line.alpha));
        } else {
            node.display = Display::None;
            text.0.clear();
        }
    }

    let (scope, tint) = scope_label(chat.team_only);
    let prefix = format!("{scope} > ");
    for (mut text, mut color) in prefix_q.iter_mut() {
        if text.0 != prefix {
            text.0.clone_from(&prefix);
        }
        crate::lobby::widgets::set_color(&mut color, tint);
    }

    let body = typed_line(chat, elapsed_secs);
    for mut text in body_q.iter_mut() {
        if text.0 != body {
            text.0.clone_from(&body);
        }
    }
}

fn with_alpha(color: Color, alpha: f32) -> Color {
    let srgba = color.to_srgba();
    Color::srgba(srgba.red, srgba.green, srgba.blue, alpha)
}

#[cfg(test)]
mod m41_chat_ping_tests {
    use super::*;
    use poz2_sim::MatchRules;

    fn sim(world: poz2_sim::SimWorld) -> SimResource {
        SimResource {
            world,
            ais: Vec::new(),
            ai1_model_bridge: None,
            paused: false,
            speed_mult: 1.0,
            accumulator: 0.0,
            fog_pov: crate::FogPov::Team0Blue,
            show_gizmos: false,
            use_splat_ground: false,
            active_net: crate::lobby::NetMode::Offline,
            local_player_id: 0,
            slot_controllers: Vec::new(),
            pending_net_cmds: Vec::new(),
        }
    }

    #[test]
    fn ping_lines_carry_distinct_labels_icons_and_colors() {
        assert_eq!(
            ping_chat_line(TacticalPingKind::Default, "", 12.4, -40.0, None),
            "[TEAM] Pinged position (12, -40)"
        );
        assert_eq!(
            ping_chat_line(TacticalPingKind::Default, "ATTACK", 1.0, 2.0, None),
            "[TEAM] ATTACK ping at (1, 2)"
        );
        assert_eq!(
            ping_chat_line(TacticalPingKind::Danger, "", 1.0, 2.0, Some("Ivan")),
            "[TEAM] Ivan: /!\\ DANGER ping at (1, 2)"
        );
        assert_eq!(
            ping_chat_line(TacticalPingKind::NeedHelp, "NEED HELP", 0.0, 0.0, None),
            "[TEAM] (+) NEED HELP ping at (0, 0)"
        );
        let kinds = [
            TacticalPingKind::Default,
            TacticalPingKind::Attack,
            TacticalPingKind::Defend,
            TacticalPingKind::NeedHelp,
            TacticalPingKind::Danger,
            TacticalPingKind::Capture,
        ];
        for (i, a) in kinds.iter().enumerate() {
            for b in &kinds[i + 1..] {
                assert_ne!(ping_kind_color(*a), ping_kind_color(*b), "{a:?} vs {b:?}");
                assert_ne!(ping_kind_icon(*a), ping_kind_icon(*b));
            }
        }
        let mut chat = ChatState::default();
        chat.push_ping_line(TacticalPingKind::Defend, "x".into());
        assert_eq!(entry_label(&chat.messages[0]).1, ping_kind_color(TacticalPingKind::Defend));
        chat.push_incoming(String::new(), "legacy".into(), true);
        assert_eq!(entry_label(&chat.messages[1]).1, PING_GOLD, "untyped lines stay classic gold");
    }

    #[test]
    fn typed_marks_expire_with_their_ping() {
        let mut pings = TacticalPingState::default();
        pings.push_kind(TacticalPingKind::Danger, 5.0, 6.0, 1.0);
        pings.push_kind(TacticalPingKind::Default, 7.0, 8.0, 3.0);
        assert_eq!(pings.typed.len(), 1, "classic pings carry no mark");
        age_pings(&mut pings, 1.5);
        assert_eq!(pings.pings.len(), 1);
        assert!(pings.typed.is_empty());
        assert_eq!(pings.kind_of(&pings.pings[0]), TacticalPingKind::Default);
    }

    #[test]
    fn a_local_ping_is_sent_to_the_sim_as_a_tactical_ping_command() {
        let world = crate::gui::m41_gui_tests::two_v_two(&MatchRules::default());
        let mut sim = sim(world);
        let mut chat = ChatState::default();
        let mut pings = TacticalPingState::default();
        place_local_ping(&mut chat, &mut pings, Some(&mut sim), TacticalPingKind::Attack, "ATTACK", 10.0, -5.0);
        place_local_ping(&mut chat, &mut pings, Some(&mut sim), TacticalPingKind::Default, "", 3.0, 4.0);
        sim.world.step();
        let sent: Vec<_> = sim.world.last_tactical_pings.iter().map(|p| (p.player, p.kind)).collect();
        assert_eq!(sent, vec![(0, TacticalPingKind::Attack), (0, TacticalPingKind::Default)]);
        assert_eq!(pings.pings.len(), 2);
        assert_eq!(chat.messages.len(), 2);
        assert!(chat.messages[0].text.contains(">> ATTACK"), "{}", chat.messages[0].text);
        assert!(chat.messages[1].text.contains("Pinged position"));
        // The local player's own echo from the sim is not shown twice.
        let shown = ingest_sim_pings(&mut chat, &mut pings, &sim.world, 0, |p| format!("P{p}"));
        assert_eq!(shown, 0);
    }

    #[test]
    fn teammate_pings_from_the_sim_show_once_and_enemy_pings_never() {
        let mut world = crate::gui::m41_gui_tests::two_v_two(&MatchRules::default());
        world.apply_commands(1, &[SimCommand::TacticalPing { kind: TacticalPingKind::NeedHelp, x: 20.0, z: 5.0 }]);
        world.apply_commands(2, &[SimCommand::TacticalPing { kind: TacticalPingKind::Attack, x: -20.0, z: 5.0 }]);
        world.step();
        let mut chat = ChatState::default();
        let mut pings = TacticalPingState::default();
        let shown = ingest_sim_pings(&mut chat, &mut pings, &world, 0, |p| format!("P{p}"));
        assert_eq!(shown, 1, "the enemy's ping stays hidden");
        assert_eq!(pings.pings.len(), 1);
        assert_eq!(pings.kind_of(&pings.pings[0]), TacticalPingKind::NeedHelp);
        assert_eq!(chat.messages[0].ping_kind, Some(TacticalPingKind::NeedHelp));
        assert!(chat.messages[0].text.contains("P1: (+) NEED HELP"), "{}", chat.messages[0].text);
        // The same tick is not shown again.
        assert_eq!(ingest_sim_pings(&mut chat, &mut pings, &world, 0, |p| format!("P{p}")), 0);
        world.step();
        assert_eq!(ingest_sim_pings(&mut chat, &mut pings, &world, 0, |p| format!("P{p}")), 0);
    }
}

#[cfg(test)]
mod moderation_tests {
    use super::*;
    use crate::lobby::LobbyState;
    use bevy::input::ButtonState;
    use bevy::input::keyboard::KeyboardInput;

    #[test]
    fn the_filter_hides_whole_words_only_and_only_when_asked() {
        let rude = "well shit, that fucking FAGGOT sh1t fuuuck you";
        assert_eq!(filter_chat_text(rude, false), rude);
        assert_eq!(filter_chat_text(rude, true), "well ****, that **** **** **** **** you");
        for fine in [
            "assault classic shell cockpit grass",
            "Scunthorpe snigger niggardly Niger spice raccoon",
            "push 455 fuel, then 50 mp @Bob :) $$$",
            "Überfall auf die Straße, пошли!",
            "",
        ] {
            assert_eq!(filter_chat_text(fine, true), fine);
        }
    }

    #[test]
    fn muted_players_are_not_heard_whatever_the_case() {
        let mut moderation = ChatModeration::default();
        assert!(!moderation.profanity_filter, "opt-in");
        assert!(moderation.mute(" Ivan "));
        assert!(!moderation.mute("IVAN"), "once is enough");
        let mut chat = ChatState::default();
        let say = |chat: &mut ChatState, who: &str, m: &ChatModeration| {
            chat.push_incoming_moderated(who.into(), "oh shit".into(), true, m);
        };
        say(&mut chat, "iVaN", &moderation);
        assert!(chat.messages.is_empty());
        say(&mut chat, "Anna", &moderation);
        assert_eq!(chat.messages[0].text, "oh shit");
        moderation.profanity_filter = true;
        say(&mut chat, "Anna", &moderation);
        assert_eq!(chat.messages[1].text, "oh ****");
        assert!(moderation.unmute("ivan"));
        say(&mut chat, "Ivan", &moderation);
        assert_eq!(chat.messages.len(), 3);
        // The client's own lines cannot be muted, by hand in the file either.
        assert!(!moderation.mute("You") && !moderation.mute("system"));
        moderation.muted_players.extend(["you".to_string(), "system".to_string()]);
        say(&mut chat, "You", &moderation);
        say(&mut chat, "SYSTEM", &moderation);
        assert_eq!(chat.messages.len(), 5);
    }

    /// A tag says which of two players of one name is meant. Entries of before the tags are about
    /// the name.
    #[test]
    fn muting_one_player_leaves_their_namesake_audible() {
        let mut moderation = ChatModeration::default();
        assert!(moderation.mute("Ivan#0011"));
        assert!(moderation.is_muted("ivan#0011") && !moderation.is_muted("Ivan#0022") && !moderation.is_muted("Anna#0011"));
        let mut chat = ChatState::default();
        for tag in ["0011", "0022"] {
            let sender = ChatSender { name: "Ivan".into(), full: format!("Ivan#{tag}") };
            chat.push_incoming_from(sender, tag, true, &moderation);
        }
        assert_eq!(chat.messages.iter().map(|m| (m.sender.as_str(), m.text.as_str())).collect::<Vec<_>>(), [("Ivan", "0022")]);
        assert!(!moderation.unmute("Ivan#0022") && moderation.unmute("Ivan#0011"));

        moderation.mute("Ivan");
        assert!(moderation.is_muted("Ivan#0011") && moderation.is_muted("Ivan#0022"));
        assert!(moderation.unmute("Ivan#0022") && !moderation.is_muted("Ivan"));
    }

    #[test]
    fn slash_commands_answer_here_and_are_never_sent() {
        let mut chat = ChatState::default();
        let mut moderation = ChatModeration::default();
        let mut say = |chat: &mut ChatState, text: &str| {
            chat.typing = true;
            chat.input_buf = text.into();
            commit_chat(chat, &mut moderation);
            assert!(!chat.typing && chat.input_buf.is_empty());
            chat.messages.last().map(|m| (m.sender.clone(), m.text.clone())).unwrap()
        };
        assert_eq!(say(&mut chat, "/muted").1, "Nobody is muted.");
        assert!(say(&mut chat, "/mute").1.starts_with("Usage"));
        assert!(say(&mut chat, "/Mute Sgt Rock ").1.starts_with("Muted Sgt Rock."));
        assert!(say(&mut chat, "/mute sgt rock").1.contains("already"));
        assert!(say(&mut chat, "/mute You").1.contains("cannot"));
        assert_eq!(say(&mut chat, "/muted"), ("SYSTEM".into(), "Muted: sgt rock".into()));
        assert_eq!(say(&mut chat, "/unmute SGT ROCK").1, "Unmuted SGT ROCK.");
        assert!(say(&mut chat, "/unmute SGT ROCK").1.contains("not muted"));
        assert!(chat.outgoing_queue.is_empty(), "{:?}", chat.outgoing_queue);
        assert_eq!(say(&mut chat, "/mutes are fun"), ("You".into(), "/mutes are fun".into()));
        assert_eq!(chat.outgoing_queue.len(), 1);
    }

    #[test]
    fn the_settings_survive_a_restart_and_a_damaged_file() {
        let dir = std::env::temp_dir().join(format!("poz2-chat-settings-{}", std::process::id()));
        let path = dir.join("deeper").join(SETTINGS_FILE);
        assert_eq!(ChatModeration::load_from(&path), ChatModeration::default());
        let mut want = ChatModeration { profanity_filter: true, ..default() };
        want.mute("Ivan");
        write_json_atomically(&path, &want).unwrap();
        assert_eq!(ChatModeration::load_from(&path), want);
        assert!(!path.with_extension("json.tmp").exists());
        std::fs::write(&path, br#"{"muted_players":["IVAN"," "],"newer":1}"#).unwrap();
        let read = ChatModeration::load_from(&path);
        assert!(read.is_muted("Ivan") && read.muted_players.len() == 1 && !read.profanity_filter);
        std::fs::write(&path, b"{").unwrap();
        assert_eq!(ChatModeration::load_from(&path), ChatModeration::default());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn each_scope_has_its_own_colour() {
        let mut chat = ChatState::default();
        chat.push_incoming("Anna".into(), "hi".into(), true);
        chat.push_incoming("Anna".into(), "hi".into(), false);
        chat.push_incoming("SYSTEM".into(), "hi".into(), false);
        let shown: Vec<_> = chat.messages.iter().map(entry_label).collect();
        assert_eq!(shown[0], ("[TEAM] Anna: hi".into(), TEAM_BLUE));
        assert_eq!(shown[1], ("[ALL] Anna: hi".into(), ALL_PARCHMENT));
        assert_eq!(shown[2], ("[SYSTEM] hi".into(), SYSTEM_GOLD));
    }

    /// The real input path: key events and pressed keys, through the shield and the bar.
    fn app(open: bool, loading: bool) -> App {
        let mut lobby = LobbyState::new(Vec::new(), "maps/test.sgb", true);
        (lobby.open, lobby.loading_visible) = (open, loading);
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, bevy::input::InputPlugin))
            .insert_resource(lobby)
            .init_resource::<PlayerControlState>()
            .init_resource::<ChatModeration>()
            .add_message::<GameSfx>()
            .add_systems(PreUpdate, shield_chat_keys.after(bevy::input::InputSystems))
            .add_systems(Update, handle_chat_and_pings);
        spawn_chat_ui(&mut app.world_mut().commands());
        app.world_mut().flush();
        app.update();
        app
    }

    fn press(app: &mut App, code: KeyCode, key: Key) {
        for state in [ButtonState::Pressed, ButtonState::Released] {
            app.world_mut().write_message(KeyboardInput {
                text: None,
                key_code: code,
                logical_key: key.clone(),
                state,
                repeat: false,
                window: Entity::PLACEHOLDER,
            });
            app.update();
        }
    }

    fn chat(app: &App) -> &ChatState {
        app.world().resource::<ChatState>()
    }

    #[test]
    fn enter_opens_team_chat_and_shift_enter_all_chat_wherever_chat_works() {
        for (open, loading) in [(false, false), (false, true), (true, false)] {
            let mut app = app(open, loading);
            if open && !loading {
                press(&mut app, KeyCode::Enter, Key::Enter);
                assert!(!chat(&app).typing, "the main menu keeps its keys");
                app.world_mut().resource_mut::<ChatState>().allow_in_lobby = true;
            }
            press(&mut app, KeyCode::Enter, Key::Enter);
            assert!(chat(&app).typing && chat(&app).team_only, "{open} {loading}");
            press(&mut app, KeyCode::KeyG, Key::Character("g".into()));
            press(&mut app, KeyCode::Enter, Key::Enter);
            assert_eq!(chat(&app).outgoing_queue, [(true, "g".to_string())]);
            app.world_mut().write_message(KeyboardInput {
                text: None,
                key_code: KeyCode::ShiftLeft,
                logical_key: Key::Shift,
                state: ButtonState::Pressed,
                repeat: false,
                window: Entity::PLACEHOLDER,
            });
            press(&mut app, KeyCode::Enter, Key::Enter);
            assert!(chat(&app).typing && !chat(&app).team_only, "{open} {loading}");
            press(&mut app, KeyCode::Escape, Key::Escape);
            assert!(!chat(&app).typing);
            assert_eq!(chat(&app).outgoing_queue.len(), 1);
        }
    }

    #[test]
    fn typing_over_a_menu_keeps_the_keys_from_it() {
        #[derive(Resource, Default)]
        struct Leaked(Vec<KeyCode>);
        let mut app = app(false, true);
        app.init_resource::<Leaked>().add_systems(
            Update,
            |keys: Res<ButtonInput<KeyCode>>, mut leaked: ResMut<Leaked>| leaked.0.extend(keys.get_just_pressed()),
        );
        press(&mut app, KeyCode::Enter, Key::Enter);
        app.world_mut().resource_mut::<Leaked>().0.clear();
        press(&mut app, KeyCode::KeyM, Key::Character("m".into()));
        press(&mut app, KeyCode::Escape, Key::Escape);
        assert!(!chat(&app).typing);
        assert_eq!(app.world().resource::<Leaked>().0, []);
        press(&mut app, KeyCode::KeyM, Key::Character("m".into()));
        assert_eq!(app.world().resource::<Leaked>().0, [KeyCode::KeyM], "and gives them back");
    }

    #[test]
    fn the_match_gets_the_keyboard_when_the_loading_screen_closes() {
        let mut app = app(false, true);
        press(&mut app, KeyCode::Enter, Key::Enter);
        press(&mut app, KeyCode::KeyG, Key::Character("g".into()));
        assert_eq!(chat(&app).input_buf, "g");
        app.world_mut().resource_mut::<LobbyState>().loading_visible = false;
        app.update();
        assert!(!chat(&app).typing && chat(&app).input_buf.is_empty());
        assert!(chat(&app).outgoing_queue.is_empty(), "half a line is not sent");
    }

    /// The server sends the player's own line back; the log has it already.
    #[test]
    fn an_echo_of_the_players_own_line_is_recognized() {
        let mut chat = ChatState::default();
        chat.push_incoming(OWN_NAME.into(), "gl  hf".into(), false);
        chat.push_incoming("Bob".into(), "hello".into(), false);
        assert!(chat.shows_own_line("gl hf", false));
        assert!(!chat.shows_own_line("gl hf", true), "said to the team it is another line");
        assert!(!chat.shows_own_line("hello", false), "somebody else's");
    }

    #[test]
    fn enter_in_a_lobby_field_does_not_open_chat() {
        let mut app = app(true, false);
        app.world_mut().resource_mut::<ChatState>().allow_in_lobby = true;
        app.world_mut().resource_mut::<LobbyState>().editing_join_addr = true;
        press(&mut app, KeyCode::Enter, Key::Enter);
        assert!(!chat(&app).typing);
        app.world_mut().resource_mut::<LobbyState>().editing_join_addr = false;
        press(&mut app, KeyCode::Enter, Key::Enter);
        assert!(chat(&app).typing);
        // A click into the field takes the keyboard from the chat bar.
        app.world_mut().resource_mut::<LobbyState>().editing_join_addr = true;
        app.update();
        assert!(!chat(&app).typing);
    }
}
