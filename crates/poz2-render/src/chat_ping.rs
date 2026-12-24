//! Match chat bar and tactical map pings.
//!
//! Run [`handle_chat_and_pings`] after the command-card UI writes
//! `PlayerControlState::ui_pointer_busy`, and before [`crate::input::handle_player_rts_input`],
//! so an open chat bar and an Alt-click ping swallow RTS clicks for that frame.
//! [`spawn_chat_ui`] inserts [`ChatState`] and [`TacticalPingState`] once, before the
//! first update.

use bevy::input::keyboard::Key;
use bevy::prelude::*;

use poz2_sim::{SimCommand, TacticalPingKind};

use crate::SimResource;
use crate::audio::GameSfx;
use crate::input::{PingKeyPresses, PlacementMode, PlayerControlState};

const VISIBLE_MESSAGES: usize = 8;
const MESSAGE_LIFE_SECS: f32 = 24.0;
const MESSAGE_FADE_SECS: f32 = 8.0;
const MAX_CHAT_CHARS: usize = 140;
const PING_SECS: f32 = 6.0;
const PING_BEAM_HEIGHT: f32 = 14.0;
const HISTORY_LINES: u8 = 8;

const ALL_BLUE: Color = Color::srgb(0.40, 0.74, 1.0);
const TEAM_BLUE: Color = Color::srgb(0.45, 0.82, 1.0);
const PAPER: Color = Color::srgb(0.95, 0.95, 0.92);
const PING_GOLD: Color = Color::srgb(1.0, 0.84, 0.32);
const BODY_WHITE: Color = Color::srgb(0.96, 0.97, 0.98);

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

/// Local chat bar, the fading log, and messages waiting for `poz2-net`.
///
/// [`ChatState::outgoing_queue`] entries are `(team_only, text)`. The match loop
/// drains them onto the multiplayer socket. Incoming lines arrive through
/// [`ChatState::push_incoming`].
#[derive(Resource, Default, Debug)]
pub struct ChatState {
    pub typing: bool,
    pub team_only: bool,
    pub input_buf: String,
    pub messages: Vec<ChatEntry>,
    pub outgoing_queue: Vec<(bool, String)>,
}

impl ChatState {
    /// Append a line from the local player or from the network.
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
/// Danger orange.
pub fn ping_kind_color(kind: TacticalPingKind) -> Color {
    match kind {
        TacticalPingKind::Default => PING_GOLD,
        TacticalPingKind::Attack => Color::srgb(1.0, 0.30, 0.24),
        TacticalPingKind::Defend => Color::srgb(0.36, 0.62, 1.0),
        TacticalPingKind::NeedHelp => Color::srgb(0.42, 0.95, 0.46),
        TacticalPingKind::Danger => Color::srgb(1.0, 0.58, 0.12),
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

/// The Milestone 41 inputs of [`handle_chat_and_pings`]: the sim (to send and receive
/// pings) and the options (classic or typed pings).
#[derive(bevy::ecs::system::SystemParam)]
pub struct PingContext<'w> {
    sim: Option<ResMut<'w, SimResource>>,
    options: Option<Res<'w, crate::lobby::GameOptions>>,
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

/// Translucent log on the mid-left, and the dark-steel entry bar above the event feed.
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
                top: Val::Px(320.0),
                width: Val::Px(420.0),
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(3.0),
                ..default()
            },
            PickingBehavior::IGNORE,
            ZIndex(30),
        ))
        .with_children(|stack| {
            for slot in 0..HISTORY_LINES {
                stack.spawn((
                    ChatLineSlot(slot),
                    Node {
                        width: Val::Percent(100.0),
                        padding: UiRect::axes(Val::Px(8.0), Val::Px(2.0)),
                        display: Display::None,
                        ..default()
                    },
                    BackgroundColor(Color::srgba(0.03, 0.035, 0.045, 0.0)),
                    Text::new(""),
                    TextFont {
                        font_size: 13.0,
                        ..default()
                    },
                    TextColor(Color::srgba(0.95, 0.95, 0.92, 0.0)),
                    PickingBehavior::IGNORE,
                ));
            }
        });

    commands
        .spawn((
            ChatInputRoot,
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(10.0),
                bottom: Val::Px(356.0),
                width: Val::Px(420.0),
                height: Val::Px(28.0),
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                padding: UiRect::horizontal(Val::Px(8.0)),
                border: UiRect::all(Val::Px(1.0)),
                display: Display::None,
                ..default()
            },
            BackgroundColor(Color::srgba(0.06, 0.068, 0.078, 0.94)),
            BorderColor(Color::srgba(0.52, 0.58, 0.64, 0.92)),
            PickingBehavior::IGNORE,
            ZIndex(32),
        ))
        .with_children(|row| {
            row.spawn((
                ChatInputPrefix,
                Text::new("[ALL] > "),
                TextFont {
                    font_size: 14.0,
                    ..default()
                },
                TextColor(ALL_BLUE),
                PickingBehavior::IGNORE,
            ));
            row.spawn((
                ChatInputBody,
                Text::new(""),
                TextFont {
                    font_size: 14.0,
                    ..default()
                },
                TextColor(BODY_WHITE),
                PickingBehavior::IGNORE,
            ));
        });
}

/// Hotkeys, chat capture, ping lifetime, and the chat widgets.
///
/// Enter opens `[ALL]`. Shift+Enter opens `[TEAM]`. While the bar is open, Enter
/// sends and Escape cancels. Alt+Left-click or Ctrl+P drops a 6s team ping at
/// `ctrl.hover_world`.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub fn handle_chat_and_pings(
    time: Res<Time>,
    keys: Res<ButtonInput<KeyCode>>,
    mouse: Res<ButtonInput<MouseButton>>,
    mut char_ev: EventReader<bevy::input::keyboard::KeyboardInput>,
    mut chat: ResMut<ChatState>,
    mut pings: ResMut<TacticalPingState>,
    mut ctrl: ResMut<PlayerControlState>,
    lobby: Option<Res<crate::lobby::LobbyState>>,
    keybinds: Option<Res<crate::keybinds::KeybindConfig>>,
    mut sfx: EventWriter<GameSfx>,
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
    mut input_root_q: Query<&mut Node, (With<ChatInputRoot>, Without<ChatLineSlot>)>,
    mut prefix_q: Query<
        &mut Text,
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
        let names = |pid: poz2_sim::PlayerId| {
            lobby
                .as_deref()
                .and_then(|l| crate::gui::seat_display_name(l, pid))
                .unwrap_or_else(|| format!("Player {}", u32::from(pid) + 1))
        };
        if ingest_sim_pings(&mut chat, &mut pings, &sim.world, sim.local_player_id, names) > 0 {
            sfx.send(GameSfx::MapPing);
        }
    }

    let lobby_open = lobby.as_deref().is_some_and(|l| l.open)
        || keybinds.as_deref().is_some_and(|k| k.modal_open);
    let mut opened_this_frame = false;
    if lobby_open {
        chat.typing = false;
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
        } else if !ctrl.ui_pointer_busy {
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
            if let (Some(hit), Some((kind, label))) = (
                ctrl.hover_world,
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
                sfx.send(GameSfx::MapPing);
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
            apply_typing_event(&mut chat, &keys, ev);
        }
    } else {
        // Drop the Enter that opened the bar, or it would submit on the next frame.
        char_ev.clear();
    }

    if chat.typing {
        ctrl.ui_pointer_busy = true;
    }

    sync_chat_widgets(
        &chat,
        time.elapsed_secs(),
        &mut history_q,
        &mut input_root_q,
        &mut prefix_q,
        &mut body_q,
    );
}

/// Pulsing gold/cyan rings, a 14m beacon, and a diamond at each live ping.
pub fn draw_tactical_pings(
    sim: Res<SimResource>,
    pings: Res<TacticalPingState>,
    mut gizmos: Gizmos,
) {
    let flat = Quat::from_rotation_x(std::f32::consts::FRAC_PI_2);
    for ping in &pings.pings {
        draw_one_ping(&mut gizmos, &sim, ping, flat, pings.kind_of(ping));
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
        commit_chat(chat);
    } else if cancel && !ev.repeat {
        chat.typing = false;
        chat.input_buf.clear();
    } else if erase {
        chat.input_buf.pop();
    } else if !modified && space {
        push_chars(&mut chat.input_buf, " ");
    } else if !modified && let Key::Character(text) = &ev.logical_key {
        push_chars(&mut chat.input_buf, text.as_str());
    }
}

fn commit_chat(chat: &mut ChatState) {
    let text = chat.input_buf.trim();
    if !text.is_empty() {
        let text = text.to_string();
        let team_only = chat.team_only;
        chat.outgoing_queue.push((team_only, text.clone()));
        chat.push_incoming("You".to_string(), text, team_only);
    }
    chat.typing = false;
    chat.input_buf.clear();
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

fn entry_label(entry: &ChatEntry) -> (String, Color) {
    if entry.sender.is_empty() {
        return (entry.text.clone(), ping_kind_color(entry.ping_kind.unwrap_or_default()));
    }
    let scope = if entry.team_only { "TEAM" } else { "ALL" };
    let text = format!("[{scope}] {}: {}", entry.sender, entry.text);
    let rgb = if entry.team_only { TEAM_BLUE } else { PAPER };
    (text, rgb)
}

fn line_alpha(age_secs: f32, typing: bool) -> f32 {
    if typing || age_secs <= MESSAGE_LIFE_SECS - MESSAGE_FADE_SECS {
        1.0
    } else {
        (1.0 - (age_secs - (MESSAGE_LIFE_SECS - MESSAGE_FADE_SECS)) / MESSAGE_FADE_SECS)
            .clamp(0.0, 1.0)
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
    input_root_q: &mut Query<&mut Node, (With<ChatInputRoot>, Without<ChatLineSlot>)>,
    prefix_q: &mut Query<
        &mut Text,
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

    let bar = if chat.typing {
        Display::Flex
    } else {
        Display::None
    };
    for mut node in input_root_q.iter_mut() {
        node.display = bar;
    }

    let prefix = if chat.team_only {
        "[TEAM] > "
    } else {
        "[ALL] > "
    };
    for mut text in prefix_q.iter_mut() {
        if text.0 != prefix {
            text.0 = prefix.to_string();
        }
    }

    let caret = if chat.typing && (elapsed_secs * 2.4).sin() >= 0.0 {
        "|"
    } else {
        ""
    };
    let body = format!("{}{caret}", chat.input_buf);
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

fn draw_one_ping(
    gizmos: &mut Gizmos,
    sim: &SimResource,
    ping: &TacticalPing,
    flat: Quat,
    kind: TacticalPingKind,
) {
    if kind != TacticalPingKind::Default {
        draw_typed_ping(gizmos, sim, ping, flat, kind);
        return;
    }
    let life = if ping.max_secs <= f32::EPSILON {
        0.0
    } else {
        (ping.remaining_secs / ping.max_secs).clamp(0.0, 1.0)
    };
    let age = 1.0 - life;
    let pulse = 0.82 + 0.18 * (ping.remaining_secs * 8.0).sin();
    let y = sim.world.height_at(ping.x, ping.z) + 0.45;
    let origin = Vec3::new(ping.x, y, ping.z);

    for i in 0..3 {
        let phase = (age * 2.0 + i as f32 * 0.33).fract();
        let radius = (1.15 + phase * 11.0) * (0.92 + 0.08 * pulse);
        let alpha = ((1.0 - phase) * (0.4 + 0.6 * life)).clamp(0.0, 1.0);
        let color = if i % 2 == 0 {
            Color::srgba(1.0, 0.82, 0.28, alpha)
        } else {
            Color::srgba(0.35, 0.95, 1.0, alpha)
        };
        gizmos.circle(Isometry3d::new(origin, flat), radius, color);
    }

    let beam_alpha = (0.35 + 0.65 * life) * pulse.clamp(0.7, 1.0);
    let top = Vec3::new(ping.x, y + PING_BEAM_HEIGHT, ping.z);
    gizmos.line_gradient(
        origin,
        top,
        Color::srgba(1.0, 0.84, 0.28, beam_alpha),
        Color::srgba(0.45, 0.95, 1.0, beam_alpha),
    );

    let marker = (0.85 + 0.35 * pulse) * (0.55 + 0.45 * life);
    draw_ground_diamond(
        gizmos,
        ping.x,
        y + 0.12,
        ping.z,
        2.15 * pulse,
        Color::srgba(1.0, 0.84, 0.28, 0.9 * life.max(0.25)),
    );
    draw_ground_diamond(
        gizmos,
        ping.x,
        y + 0.18,
        ping.z,
        1.05 * pulse,
        Color::srgba(0.40, 0.95, 1.0, 0.85 * life.max(0.25)),
    );
    draw_diamond(
        gizmos,
        Vec3::new(ping.x, y + 3.1, ping.z),
        1.05 * marker,
        Color::srgba(1.0, 0.86, 0.34, 0.95),
    );
    draw_diamond(
        gizmos,
        top,
        0.62 * marker,
        Color::srgba(0.50, 0.95, 1.0, 0.95),
    );
}

fn draw_diamond(gizmos: &mut Gizmos, center: Vec3, radius: f32, color: Color) {
    let up = center + Vec3::Y * radius * 1.45;
    let down = center - Vec3::Y * radius * 1.45;
    let equator = [
        center + Vec3::X * radius,
        center + Vec3::Z * radius,
        center - Vec3::X * radius,
        center - Vec3::Z * radius,
    ];
    let mut prev = equator[3];
    for point in equator {
        gizmos.line(up, point, color);
        gizmos.line(down, point, color);
        gizmos.line(prev, point, color);
        prev = point;
    }
}

fn draw_ground_diamond(gizmos: &mut Gizmos, x: f32, y: f32, z: f32, radius: f32, color: Color) {
    let north = Vec3::new(x, y, z - radius);
    let east = Vec3::new(x + radius, y, z);
    let south = Vec3::new(x, y, z + radius);
    let west = Vec3::new(x - radius, y, z);
    gizmos.line(north, east, color);
    gizmos.line(east, south, color);
    gizmos.line(south, west, color);
    gizmos.line(west, north, color);
}

/// A typed ping: rings and beacon in its kind's color, with a kind glyph on top
/// (Attack chevron, Defend square, Need Help cross, Danger triangle).
fn draw_typed_ping(
    gizmos: &mut Gizmos,
    sim: &SimResource,
    ping: &TacticalPing,
    flat: Quat,
    kind: TacticalPingKind,
) {
    let life = if ping.max_secs <= f32::EPSILON {
        0.0
    } else {
        (ping.remaining_secs / ping.max_secs).clamp(0.0, 1.0)
    };
    let age = 1.0 - life;
    let pulse = 0.82 + 0.18 * (ping.remaining_secs * 8.0).sin();
    let y = sim.world.height_at(ping.x, ping.z) + 0.45;
    let origin = Vec3::new(ping.x, y, ping.z);
    let base = ping_kind_color(kind).to_srgba();
    let tint = |a: f32| Color::srgba(base.red, base.green, base.blue, a.clamp(0.0, 1.0));
    for i in 0..3 {
        let phase = (age * 2.0 + i as f32 * 0.33).fract();
        let radius = (1.15 + phase * 11.0) * (0.92 + 0.08 * pulse);
        gizmos.circle(Isometry3d::new(origin, flat), radius, tint((1.0 - phase) * (0.4 + 0.6 * life)));
    }
    let top = Vec3::new(ping.x, y + PING_BEAM_HEIGHT, ping.z);
    gizmos.line(origin, top, tint((0.35 + 0.65 * life) * pulse.clamp(0.7, 1.0)));
    let r = 1.6 * pulse;
    let c = top + Vec3::Y * 1.2;
    let color = tint(0.95);
    match kind {
        TacticalPingKind::Attack => {
            for dz in [-0.5f32, 0.5] {
                gizmos.line(c + Vec3::new(-r, r, dz), c + Vec3::new(0.0, 0.0, dz), color);
                gizmos.line(c + Vec3::new(0.0, 0.0, dz), c + Vec3::new(r, r, dz), color);
            }
        }
        TacticalPingKind::Defend => {
            let pts = [
                c + Vec3::new(-r, r, 0.0),
                c + Vec3::new(r, r, 0.0),
                c + Vec3::new(r, -r, 0.0),
                c + Vec3::new(-r, -r, 0.0),
            ];
            for k in 0..4 {
                gizmos.line(pts[k], pts[(k + 1) % 4], color);
            }
        }
        TacticalPingKind::NeedHelp => {
            gizmos.line(c + Vec3::new(-r, 0.0, 0.0), c + Vec3::new(r, 0.0, 0.0), color);
            gizmos.line(c + Vec3::new(0.0, -r, 0.0), c + Vec3::new(0.0, r, 0.0), color);
        }
        TacticalPingKind::Danger | TacticalPingKind::Default => {
            let a = c + Vec3::new(0.0, r * 1.2, 0.0);
            let b = c + Vec3::new(-r, -r * 0.8, 0.0);
            let d = c + Vec3::new(r, -r * 0.8, 0.0);
            gizmos.line(a, b, color);
            gizmos.line(b, d, color);
            gizmos.line(d, a, color);
        }
    }
    draw_ground_diamond(gizmos, ping.x, y + 0.12, ping.z, 2.15 * pulse, tint(0.9 * life.max(0.25)));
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
