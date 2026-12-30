//! Company of Heroes 2 main menu and custom-match lobby.
//!
//! Retail custom-game arrangement over the CoH2 loading painting: Team 1 and Team 2
//! riveted-steel seat columns, a square center minimap, a parchment map browser, a
//! mods and tuning-pack manager, and a commander / intel-bulletin loadout picker.
//! Host / join / rejoin still run over [`poz2_net`].
//! The match sim takes [`LobbyState::pending_launch`] and the socket once a game is armed.
//! Launching also raises the brass-bullet [`MapLoadingOverlay`] for 1.2 seconds, on the
//! same painting. Until the launch is consumed and the lobby is marked started, this
//! module polls the host or client every frame. After that, the socket is left unread
//! so live ticks stay queued for the sim.

use std::collections::{BTreeMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Instant;

use bevy::input::keyboard::Key;
use bevy::input::mouse::{MouseScrollUnit, MouseWheel};
use bevy::prelude::*;
use bevy::image::TRANSPARENT_IMAGE_HANDLE;
use bevy::ui::widget::NodeImageMode;
use bevy::ui::{BorderRadius, FlexWrap, FocusPolicy};
use poz2_map::{MapCatalogEntry, RgbaImage};
use poz2_net::{
    ClientMsg, HostEvent, LobbySlot, MatchLobbyConfig, NetClient, NetHost, ServerMsg,
    SlotController, TickBundle,
};
use poz2_sim::ai::AiArchetype;
use poz2_sim::ai_personas::{self, RANDOM_GENERAL_ID, RANDOM_GENERAL_LABEL};
use poz2_sim::protocol::{RetailBulletin, RetailCommander};
use poz2_sim::{
    AiLevel, AttackStance, BulletinSupport, CommanderId, Faction, IntelBulletinId, MatchSetup, PlayerId,
    SIM_TICK_HZ, SimCommand, StanceUnitClass, TeamId,
};

use crate::graphics_presets::{DetailLevel, FpsCap, GraphicsQuality};
use crate::gui::UiIconBank;
use crate::hud_layout::HudLayout;
use crate::hud_scale::{HudScale, MinimapSize, step_choice};
use crate::replay_takeover::Takeover;
use crate::typography::{BodyText, PaperText};
use crate::ui_theme::{DarkGround, Face, OnlyIn, Skin, SteelBox, ThemeRoot, ThemedButton, UiTheme, UiThemeId, Veil, OwnPaint, riveted};
use crate::ui_chrome::{Arrow, Chrome, NoChrome, Plate, Side, Vignette, forged::FRAME_PX};
use poz2_replay::oc2rec;
use poz2_replay::scrub::Scrubber;
use serde::{Deserialize, Serialize};

use crate::input::PlayerControlState;
use crate::ui_button::{Button, Interaction};
use crate::keybinds::KeybindOpenButton;
use hints::Hint;

mod commander_card;
pub(crate) mod loadout_dossier;
mod hidden_armies;
pub(crate) mod match_pane;
pub(crate) mod match_rules_sheet;
mod loading_screen;
pub(crate) mod map_names;
pub(crate) mod loadout_cards;
pub(crate) mod loadout_drag;
pub(crate) mod loadout_slots;
pub(crate) mod profile_setup;
pub(crate) mod seat_names;
mod seats;
pub(crate) mod start_countdown;
mod team_sides;
pub(crate) mod team_panels;
pub(crate) mod online;
pub(crate) mod player_auth;
pub(crate) mod last_setup;
pub(crate) mod rejoin;
pub(crate) mod session_room;
pub(crate) mod widgets;
pub(crate) mod friends_ui;
pub(crate) mod hints;
pub(crate) mod host_mode;
pub(crate) mod rules_card;
pub(crate) mod war_room;
pub(crate) mod veto_modal;
pub(crate) mod search_bar;
pub(crate) mod session_view;
pub(crate) mod escape_stack;
pub(crate) mod leave_prompt;
pub use match_pane::sync_start_warning;
pub use rules_card::sync_rules_card;
pub(crate) use team_panels::sync_team_panel_look;
pub use last_setup::{SavedLobbySetup, default_last_lobby_path, persist_last_lobby_setup};
#[cfg(test)]
mod team_sides_tests;
use team_sides::TeamSide;
use loadout_cards::spawn_loadout_card;
use map_names::map_name;
pub(crate) use loading_screen::LOADING_ICONS;
pub use commander_card::sync_lobby_commander_card;
pub use loading_screen::{LoadingMatch, sync_loading_screen};
pub(crate) use team_sides::sync_team_header_colors;

/// Map rows in the scrolling map browser. Every official map fits on one list; the
/// Prev / Next pager only appears if a catalog ever outgrows it.
const PAGE_SIZE: usize = 192;
/// Height of one map or replay row plus the gap under it, for scroll-to-row.
const LIST_ROW_PITCH: f32 = 32.0;
/// Rows in the Replays list: 20 autosaves plus room for renamed replays.
const REPLAY_ROWS: usize = 96;
const MAX_SLOTS: usize = 8;
/// The arrow in the corner of a seat's card.
const SWITCH_ARROW_PX: f32 = 30.0;
/// Commander cards in the one scrolling page. Soviet and Wehrmacht each field 20.
const COMMANDER_SLOTS: usize = 21;
/// Bulletin cards reserved in each tier section. The fullest section is Soviet support (31).
const TIER_SLOTS: usize = 40;
const TIER_COUNT: usize = 5;
/// Dropdown rows: Standard AI, Random General and the generals of an army.
const ARCHETYPE_MENU_ROWS: usize = 8;
/// Shown in the dropdown while the pointer is on no general.
const GENERALS_HINT: &str = "A general changes the style of play, never the skill level.";
const STANDARD_AI_HINT: &str = "No fixed style: it opens by match size, team mates and enemy armies.";
const RANDOM_GENERAL_HINT: &str = "The match seed picks one of this army's generals.";
const LOADOUT_HINT: &str =
    "Drag a card onto a slot, or click a slot and then a card | Double-click: next open slot | Right-click: choose or clear a slot";
/// Logical pixels for one `MouseScrollUnit::Line` notch. Pixel events are already
/// logical pixels and are not scaled.
const SCROLL_LINE: f32 = 36.0;
const SCROLL_ARROW: f32 = 64.0;
const SCROLL_PAGE: f32 = 280.0;
/// Gap between sections inside the loadout scroller. Matches [`loadout_scroll_node`].
const LOADOUT_SCROLL_GAP: f32 = 4.0;
/// Gap between the rows of a roster column and of the sidebar's scrolling middle.
const PANEL_SCROLL_GAP: f32 = 6.0;
/// Height of [`PanelScrollTail`]. With the row gap over it, a panel scrolled to its end
/// shows 32 px under its last row.
const PANEL_SCROLL_TAIL: f32 = 26.0;
/// Gap between the rows of the generals dropdown.
const ARCHETYPE_SCROLL_GAP: f32 = 3.0;
/// One bulletin section, early infantry through late heavy armor.
struct BulletinTier {
    title: &'static str,
    categories: &'static [&'static str],
}

/// Progression order. A category the roster does not list still lands in the last section.
const BULLETIN_TIERS: [BulletinTier; TIER_COUNT] = [
    BulletinTier {
        title: "Infantry",
        categories: &["infantry"],
    },
    BulletinTier {
        title: "Support & Team Weapons",
        categories: &[
            "support_weapons",
            "hmg",
            "hmgs",
            "at_guns",
            "mortars",
            "team_weapons",
            "snipers",
        ],
    },
    BulletinTier {
        title: "Light Vehicles & Recon",
        categories: &["light_vehicles", "light_tanks", "scout_cars", "halftracks"],
    },
    BulletinTier {
        title: "Medium Armor & Tank Destroyers",
        categories: &["medium_tanks", "tank_destroyers", "assault_guns"],
    },
    BulletinTier {
        title: "Tier 4, Heavy & Call-In Tanks / Artillery",
        categories: &[
            "heavy_tanks",
            "artillery",
            "rocket_artillery",
            "structures",
            "other",
        ],
    },
];
/// Player-card loadout tile. A commander tile stacks a framed portrait over its name; a bulletin
/// is its picture alone, and says the rest under the pointer ([`seats::tell_bulletin_hints`]).
/// The outer heights include the border, see [`chip_stack_height`].
const CHIP_COMMANDER_H: f32 = 134.0;
const CHIP_BULLETIN_H: f32 = 52.0;
const CHIP_BORDER: f32 = 1.0;
const CHIP_PAD: f32 = 3.0;
/// Picture heights: retail portraits are 144x192 and bulletin icons 64x64, so both are
/// drawn below native size.
const CHIP_PORTRAIT: f32 = 84.0;
const CHIP_BULLETIN_ICON: f32 = 36.0;
const CHIP_GAP: f32 = 2.0;
/// Two text lines. Bevy draws each line at `font_size * 1.2`, and that pair fits this band.
const CHIP_LABEL_H: f32 = 32.0;
const CHIP_LABEL_LINES: usize = 2;
const CHIP_FONT: f32 = 13.0;
/// Characters on one chip line, counting the ellipsis. Two lines stay inside [`CHIP_LABEL_H`].
const CHIP_LINE_CHARS: usize = 20;
const CHIP_NARROW_CHARS: usize = 11;
/// Steel bezel around a framed picture.
const PICTURE_FRAME_PAD: f32 = 4.0;
pub(crate) const LOADING_SECS: f32 = 1.2;
/// The longest (s) the loading screen stays on over a battlefield that cannot be drawn whole yet
/// ([`crate::shaders_ready`]). The match itself does not wait.
const LOADING_SHADERS_SECS: f32 = 3.0;

// BUG-144: the retail CoH2 match menu palette: dark gunmetal slate panels (`#12161c`,
// `#1b212a`), weathered steel borders (`#3a4554`), warm military brass (`#c89b3c`) for
// primary actions and selections, steel-blue Allies (`#4d7ea8`) against crimson-rust Axis
// (`#a6443d`).
/// `#12161c`: the deepest gunmetal behind the whole menu.
pub const GUNMETAL_DEEP: Color = Color::srgb(0x12 as f32 / 255.0, 0x16 as f32 / 255.0, 0x1c as f32 / 255.0);
/// `#1b212a`: panel slate.
pub const GUNMETAL_PANEL: Color = Color::srgb(0x1b as f32 / 255.0, 0x21 as f32 / 255.0, 0x2a as f32 / 255.0);
/// `#3a4554`: weathered steel border.
pub const WEATHERED_STEEL: Color = Color::srgb(0x3a as f32 / 255.0, 0x45 as f32 / 255.0, 0x54 as f32 / 255.0);
/// `#c89b3c`: military brass for primary actions and active selections.
pub const MILITARY_BRASS: Color = Color::srgb(0xc8 as f32 / 255.0, 0x9b as f32 / 255.0, 0x3c as f32 / 255.0);
/// `#4d7ea8`: Allied team header steel-blue.
pub const ALLIED_STEEL_BLUE: Color = Color::srgb(0x4d as f32 / 255.0, 0x7e as f32 / 255.0, 0xa8 as f32 / 255.0);
/// `#a6443d`: Axis team header crimson-rust.
pub const AXIS_CRIMSON_RUST: Color = Color::srgb(0xa6 as f32 / 255.0, 0x44 as f32 / 255.0, 0x3d as f32 / 255.0);

pub(crate) const STEEL_BG: Color = GUNMETAL_DEEP;
pub(crate) const PANEL_BG: Color = Color::srgba(0x1b as f32 / 255.0, 0x21 as f32 / 255.0, 0x2a as f32 / 255.0, 0.94);
pub(crate) const ROW_BG: Color = Color::srgba(0.137, 0.165, 0.204, 0.94);
pub(crate) const ROW_ON: Color = Color::srgba(0.42, 0.32, 0.12, 0.96);
pub(crate) const STEEL_EDGE: Color = WEATHERED_STEEL;
/// Dark wash over the full-screen CoH2 painting. Kept light so the artwork stays visible.
const VIGNETTE: Color = Color::srgba(0.02, 0.03, 0.04, 0.42);
const BACKDROP_PRIMARY: &str = "data/art/ui/default_loading_background.rgt";
const BACKDROP_FALLBACK: &str = "data/art/ui/aa/briefingbackground/generic_background.rgt";
pub(crate) const BRASS: Color = MILITARY_BRASS;
pub(crate) const BRASS_DIM: Color = Color::srgb(0.40, 0.31, 0.13);
pub(crate) const PAPER: Color = Color::srgb(0.91, 0.92, 0.88);
/// Label on dark steel plates. Bright enough to stay readable on the chrome.
pub(crate) const BUTTON_TEXT: Color = Color::srgb(0.95, 0.92, 0.84);
pub(crate) const MUTED: Color = Color::srgb(0.68, 0.71, 0.74);
const ALLIES: Color = ALLIED_STEEL_BLUE;
const AXIS: Color = AXIS_CRIMSON_RUST;
/// BUG-144: the Start button is bold military brass, not the old field green.
pub(crate) const GO: Color = Color::srgb(0.52, 0.38, 0.12);
pub(crate) const GO_EDGE: Color = Color::srgb(0.93, 0.74, 0.34);
pub(crate) const DIM: Color = Color::srgba(0.105, 0.11, 0.12, 0.92);
/// Loadout card this build cannot play: shown for reference, never equipped.
pub(crate) const LOCKED_BG: Color = Color::srgba(0.06, 0.062, 0.066, 0.92);
const LOCKED_EDGE: Color = Color::srgb(0.30, 0.31, 0.33);
pub(crate) const LOCKED_TEXT: Color = Color::srgb(0.44, 0.45, 0.47);
/// Tint multiplied into a locked card's picture.
const LOCKED_ART: Color = Color::srgba(0.32, 0.32, 0.34, 0.70);
/// A commander or bulletin of the picker that is equipped.
pub(crate) const EQUIPPED_BG: Color = Color::srgb(0.28, 0.22, 0.08);
/// Under a map preview.
pub(crate) const MAP_BED: Color = Color::srgba(0.025, 0.028, 0.032, 0.94);
pub(crate) const FIELD_BG: Color = Color::srgba(0.05, 0.055, 0.06, 0.98);
pub(crate) const ONLINE: Color = Color::srgb(0.42, 0.82, 0.46);
const OFFLINE: Color = Color::srgb(0.55, 0.56, 0.58);
/// Selected-map bar in the browser. Retail crimson.
pub(crate) const CRIMSON_BAR: Color = Color::srgb(0.45, 0.08, 0.08);
/// Milestone 65: edge of the version-mismatch banner and the blocked Start button.
pub(crate) const VERSION_RED_EDGE: Color = Color::srgb(1.0, 0.36, 0.30);
const PARCHMENT: Color = Color::srgb(0.84, 0.76, 0.60);
const PARCHMENT_DARK: Color = Color::srgb(0.62, 0.50, 0.34);
pub(crate) const INK: Color = Color::srgb(0.23, 0.15, 0.08);
pub(crate) const GOLD: Color = Color::srgb(0.95, 0.78, 0.28);
const CARTRIDGE_OFF: Color = Color::srgb(0.20, 0.16, 0.10);
const CARTRIDGE_LIT: Color = Color::srgb(0.86, 0.68, 0.28);
const MODAL_SCRIM: Color = Color::srgba(0.02, 0.02, 0.025, 0.72);
/// Plain steel: buttons with no state of their own.
const PLATE_BG: Color = Color::srgb(0.58, 0.60, 0.62);
/// High-contrast cream (`#EDE6D6`) for the Mods window's rows on dark steel.
pub const MODS_IVORY: Color = Color::srgb(0.929, 0.902, 0.839);
/// Bright gold for the Mods window's header.
pub const MODS_HEADER_GOLD: Color = Color::srgb(1.0, 0.82, 0.30);

// BUG-144: two-column match menu. The roster area holds Team 1, the versus divider and
// Team 2 on the left; the fixed-width sidebar on the right holds the map, the match rules
// and the Start button.
/// The left side of the lobby body: both team rosters and the divider between them.
#[derive(Component)]
pub struct LobbyRosterArea;
/// One team's roster column (0 = Team 1, 1 = Team 2). Either may field any army (BUG-298).
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub struct LobbyRosterColumn(pub u8);
/// The team-coloured banner at the top of a roster column.
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub struct LobbyTeamHeader(pub u8);
/// The right-hand sidebar: map preview, match rules, menu buttons and Start.
#[derive(Component)]
pub struct LobbySidebar;
/// Base font size of a lobby button label. [`fit_lobby_button_labels`] shrinks the live
/// font from here, never below [`LOBBY_LABEL_MIN_FONT`], so a label never spills out of
/// its button at any window size.
#[derive(Component, Clone, Copy, Debug, PartialEq)]
pub struct LobbyLabelFit {
    pub base: f32,
}

/// Width of the divider between the two rosters, and the height of the button on it.
const VERSUS_DIVIDER_W: f32 = 28.0;
const SWAP_H: f32 = 52.0;
/// Width of the right sidebar where the window has room.
pub const LOBBY_SIDEBAR_W: f32 = 460.0;
/// The sidebar's width (near enough) before M81, and still its width where the window is too narrow
/// for the wide one (4:3 at 1024x768, about 1205 logical px): the two roster columns
/// come first.
pub const LOBBY_SIDEBAR_NARROW_W: f32 = 350.0;
/// Logical width the rosters, the divider and the menu's margins keep before the
/// sidebar may widen past [`LOBBY_SIDEBAR_NARROW_W`].
const LOBBY_ROSTERS_KEEP_W: f32 = 860.0;

/// M81: width of the sidebar in a window `logical_w` logical pixels wide (the window's
/// width divided by the UI scale): [`LOBBY_SIDEBAR_W`] at 720p, 1080p, 1440p and 4K at
/// every HUD Scale, narrowing to [`LOBBY_SIDEBAR_NARROW_W`] only on a 4:3 window.
pub fn lobby_sidebar_width(logical_w: f32) -> f32 {
    (logical_w - LOBBY_ROSTERS_KEEP_W).clamp(LOBBY_SIDEBAR_NARROW_W, LOBBY_SIDEBAR_W)
}

/// M81: fit the sidebar and its map to the window ([`lobby_sidebar_width`],
/// [`match_pane::map_size`]).
#[allow(clippy::type_complexity)]
pub(crate) fn sync_lobby_sidebar_width(
    lobby: Option<Res<LobbyState>>,
    theme: Option<Res<UiTheme>>,
    windows: Query<&Window, With<bevy::window::PrimaryWindow>>,
    ui_scale: Option<Res<UiScale>>,
    mut sidebars: Query<&mut Node, With<LobbySidebar>>,
    mut frames: Query<(&LobbyMapFrame, &mut Node, &Children), Without<LobbySidebar>>,
    mut pictures: Query<&mut Node, (With<LobbyMinimapImage>, Without<LobbySidebar>, Without<LobbyMapFrame>)>,
    cards: Query<&rules_card::RulesCard>,
) {
    let Some(lobby) = lobby.filter(|lobby| lobby.open) else { return };
    let Some(window) = windows.iter().next() else { return };
    let scale = ui_scale.map_or(1.0, |scale| scale.0).max(0.01);
    let sidebar_w = lobby_sidebar_width(window.width() / scale);
    let resize = |node: &mut Mut<Node>, width: Val, height: Option<Val>| {
        if node.width != width || height.is_some_and(|h| node.height != h) {
            node.width = width;
            node.height = height.unwrap_or(node.height);
        }
    };
    for mut node in &mut sidebars {
        resize(&mut node, Val::Px(sidebar_w), None);
    }
    let map = match_pane::map_size(
        sidebar_w,
        window.height() / scale,
        lobby.session_view.is_some(),
        cards.iter().map(rules_card::RulesCard::list_height).sum(),
    );
    let outer = Val::Px(map + 2.0 * MAP_FRAME_PAD);
    let map = if riveted(theme.as_deref()) { map } else { map + 2.0 * (MAP_FRAME_PAD - MAP_OUTLINE) };
    for (_, mut node, inside) in frames.iter_mut().filter(|(frame, ..)| frame.sidebar) {
        resize(&mut node, outer, Some(outer));
        for part in inside {
            if let Ok(mut picture) = pictures.get_mut(*part) {
                resize(&mut picture, Val::Px(map), Some(Val::Px(map)));
            }
        }
    }
}
/// Inner padding of the sidebar and the roster columns.
pub const LOBBY_PANEL_PAD: f32 = 12.0;
/// Border of the sidebar and the roster columns.
pub const LOBBY_PANEL_BORDER: f32 = 2.0;
/// Horizontal padding inside every lobby button.
pub const LOBBY_BUTTON_PAD_X: f32 = 8.0;
/// Smallest font the label fitter will use.
pub const LOBBY_LABEL_MIN_FONT: f32 = 8.5;
/// Width of the value button in a Match Rules row.
pub const RULE_VALUE_W: f32 = 152.0;
/// Height of a Match Rules value button.
pub const RULE_VALUE_H: f32 = 26.0;
/// Font of a Match Rules value.
pub const RULE_VALUE_FONT: f32 = 12.0;

/// Advance of `ch` in the button face (retail PT Serif Bold), in ems, rounded up by class.
fn glyph_em(ch: char) -> f32 {
    match ch {
        'M' | 'W' | 'm' | '%' | '@' => 0.95,
        'i' | 'j' | 'l' | '|' | '.' | ',' | ':' | ';' | '\'' | '!' | '[' | ']' | '/' | ' ' => 0.34,
        'f' | 't' | 'r' | '(' | ')' | '-' | 'I' | 'J' | '_' => 0.42,
        'w' => 0.80,
        'A'..='Z' => 0.72,
        _ => 0.585,
    }
}

/// Width in logical pixels of `text` at `font_size`, measured on its longest line with
/// the advances of the button face. Never less than the drawn width by more than kerning.
pub fn label_width_px(text: &str, font_size: f32) -> f32 {
    text.lines().map(|line| line.chars().map(glyph_em).sum::<f32>()).fold(0.0, f32::max) * font_size
}

/// Font size at which `text` fits `avail` logical pixels: `base` when it already fits,
/// otherwise the largest size that fits, never below `min`.
pub fn fit_label_font(text: &str, base: f32, avail: f32, min: f32) -> f32 {
    let width = label_width_px(text, base);
    if width <= avail || width <= 0.0 {
        return base;
    }
    (base * avail / width).floor().clamp(min.min(base), base)
}

/// Horizontal padding of a lobby button: [`LOBBY_BUTTON_PAD_X`], or a thin 2px on the
/// narrow glyph buttons (`[X]`, `-`, `+`) so their label keeps its room.
fn button_pad_x(width: Val) -> f32 {
    match width {
        Val::Px(w) if w < 64.0 => 2.0,
        _ => LOBBY_BUTTON_PAD_X,
    }
}

/// BUG-144: hover and pressed looks for a lobby button on top of its state colours.
/// Hover lifts the fill and rings it in brass; pressed darkens the fill.
pub fn button_hover_style(bg: Color, edge: Color, interaction: Interaction) -> (Color, Color) {
    match interaction {
        Interaction::None => (bg, edge),
        Interaction::Hovered => (lift_color(bg, 0.07), MILITARY_BRASS),
        Interaction::Pressed => (lift_color(bg, -0.06), GO_EDGE),
    }
}

fn lift_color(color: Color, by: f32) -> Color {
    let c = color.to_srgba();
    if c.alpha <= 0.0 {
        return color;
    }
    Color::srgba(
        (c.red + by).clamp(0.0, 1.0),
        (c.green + by).clamp(0.0, 1.0),
        (c.blue + by).clamp(0.0, 1.0),
        c.alpha,
    )
}

/// BUG-144: shrinks each lobby button label until it fits inside its button, measured on
/// the button's laid-out width less padding and border, and grows it back to its base size
/// when the window widens. Labels never wrap ([`LineBreak::NoWrap`]) and buttons clip, so
/// at worst a label is cut at the edge instead of spilling over its neighbours.
#[allow(clippy::type_complexity)]
pub fn fit_lobby_button_labels(
    mut labels: Query<(&LobbyLabelFit, &Text, &mut TextFont, &ChildOf)>,
    buttons: Query<&ComputedNode, With<Button>>,
    parents: Query<&ChildOf>,
) {
    for (fit, text, mut font, parent) in &mut labels {
        // The caption sits on the button itself or on a full-size overlay inside it.
        let mut owner = parent.parent();
        let mut node = buttons.get(owner).ok();
        for _ in 0..2 {
            if node.is_some() {
                break;
            }
            let Ok(up) = parents.get(owner) else { break };
            owner = up.parent();
            node = buttons.get(owner).ok();
        }
        let Some(node) = node else { continue };
        let scale = node.inverse_scale_factor();
        let inset = node.content_inset();
        let avail = (node.size().x - inset.min_inset.x - inset.max_inset.x) * scale;
        if avail <= 1.0 {
            continue;
        }
        let size = fit_label_font(&text.0, fit.base, avail, LOBBY_LABEL_MIN_FONT);
        if (crate::engine_helpers::font_px(&font) - size).abs() > 0.01 {
            font.font_size = FontSize::Px(size);
        }
    }
}

/// The three base-game commanders of `faction`.
///
/// [`CommanderId`] has no inherent `for_faction` method; this trait supplies the call
/// the loadout grid uses, backed by [`Faction::default_commanders`].
pub trait FactionCommanders {
    fn for_faction(faction: Faction) -> [CommanderId; 3];
}

impl FactionCommanders for CommanderId {
    fn for_faction(faction: Faction) -> [CommanderId; 3] {
        faction.default_commanders()
    }
}

/// Where the custom-match socket lives. The sim takes ownership of the host or client
/// out of [`LobbyState::net`] when it consumes [`LobbyState::pending_launch`].
pub enum NetMode {
    Offline,
    Host(NetHost),
    Client {
        client: NetClient,
        assigned_player_id: Option<u8>,
        rejoin_token: Option<String>,
    },
}

/// Hand-off from the menu into a skirmish, a hosted match, or a mid-game rejoin.
///
/// `rejoin_history` is empty for a fresh start and holds the host's sealed ticks when
/// the local player is catching up to a live match.
#[derive(Debug, Clone)]
pub struct LaunchMatchRequest {
    pub map_path: String,
    pub lobby: MatchLobbyConfig,
    pub local_player_id: u8,
    pub rejoin_history: Vec<TickBundle>,
    /// Came from a rejoin token: `rejoin_history` is the match so far, not a few early ticks.
    pub rejoined: bool,
    /// Legacy sim commanders of the loadout: the retail commander's binding where it has
    /// one, else the army's base commander for that slot.
    pub local_commanders: [CommanderId; 3],
    /// Retail commander `server_id`s in the three loadout slots, any of the army's
    /// commanders. The launch hands these to
    /// [`poz2_sim::SimWorld::set_player_retail_commanders`].
    pub local_retail_commanders: [u32; 3],
    /// Legacy sim bulletins. The lobby leaves these `None` and equips
    /// [`Self::local_retail_bulletins`] instead.
    pub local_bulletins: [Option<IntelBulletinId>; 3],
    /// Retail bulletin `server_id`s in the three loadout slots. The launch hands these to
    /// [`poz2_sim::SimWorld::set_player_retail_bulletins`].
    pub local_retail_bulletins: [Option<u32>; 3],
    /// Milestone 45b: skill level (1-20) of every CPU seat, keyed by seat `player_id`.
    /// A seat missing here (replays, session starts) keeps the caller-paced tactical AI.
    pub ai_levels: BTreeMap<u8, u8>,
}

impl LaunchMatchRequest {
    /// Milestone 45b: the zero-cheat skill level the CPU in seat `player_id` plays at,
    /// or `None` for a seat the lobby gave no level.
    pub fn ai_level(&self, player_id: u8) -> Option<AiLevel> {
        self.ai_levels.get(&player_id).map(|&level| AiLevel::new(level))
    }
}

/// Archetype ids captured when a lobby arms a launch, keyed by match id and seed.
struct ArchetypeSnapshots {
    order: VecDeque<(u64, u64)>,
    rows: BTreeMap<(u64, u64), BTreeMap<u8, String>>,
}

static ARCHETYPE_SNAPSHOTS: Mutex<ArchetypeSnapshots> = Mutex::new(ArchetypeSnapshots {
    order: VecDeque::new(),
    rows: BTreeMap::new(),
});

impl LaunchMatchRequest {
    /// General chosen for lobby seat `player_id` ([`ai_personas`]). `None` is Standard AI.
    ///
    /// The lobby stores the choice when it arms a match. A request built any
    /// other way, including a restart, stays on Standard AI.
    pub fn archetype_id(&self, player_id: u8) -> Option<String> {
        let guard = ARCHETYPE_SNAPSHOTS.lock().ok()?;
        guard
            .rows
            .get(&(self.lobby.match_id, self.lobby.seed))?
            .get(&player_id)
            .cloned()
    }

    /// Every seat that plays as a general, keyed by `player_id`.
    #[cfg(test)]
    pub fn archetype_ids(&self) -> BTreeMap<u8, String> {
        ARCHETYPE_SNAPSHOTS
            .lock()
            .ok()
            .and_then(|guard| {
                guard
                    .rows
                    .get(&(self.lobby.match_id, self.lobby.seed))
                    .cloned()
            })
            .unwrap_or_default()
    }
}

fn remember_archetypes(match_id: u64, seed: u64, seats: &BTreeMap<u8, String>) {
    let Ok(mut guard) = ARCHETYPE_SNAPSHOTS.lock() else {
        return;
    };
    let key = (match_id, seed);
    if !guard.rows.contains_key(&key) {
        guard.order.push_back(key);
    }
    guard.rows.insert(key, seats.clone());
    while guard.order.len() > 64 {
        let Some(old) = guard.order.pop_front() else {
            break;
        };
        if old == key {
            guard.order.push_back(old);
            break;
        }
        guard.rows.remove(&old);
    }
}

/// Last successful join, stored at `last_rejoin.json` in the POZ2 data folder.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SavedRejoinInfo {
    pub addr: String,
    pub player_name: String,
    pub rejoin_token: String,
    pub map_path: String,
}

// ---------------------------------------------------------------------------
// Saved loadout profiles (`profiles.json`)
// ---------------------------------------------------------------------------

/// Schema version written into `profiles.json`.
///
/// 2 (issue #63): custom games start on Team Pick. A file of version 1 holds the old classic
/// default for everyone, so [`UserProfileStore::normalize`] moves it over once.
pub const PROFILE_FILE_VERSION: u32 = 2;
/// The first version whose saved starting positions are the player's own choice.
const TEAM_PICK_DEFAULT_VERSION: u32 = 2;
/// Profile created on first start and auto-loaded afterwards.
pub const DEFAULT_PROFILE_NAME: &str = "Default";
/// Environment override for the profile file (tests and portable installs).
pub const PROFILE_PATH_ENV: &str = "POZ2_PROFILE_PATH";
/// Longest profile or replay name the lobby accepts.
const NAME_CHARS: usize = 32;

/// One army's three commanders and three intel bulletins, by retail `server_id`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct FactionLoadout {
    pub commanders: [u32; 3],
    pub bulletins: [Option<u32>; 3],
}

/// A named preset: a loadout for each army the player has set up.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoadoutProfile {
    pub name: String,
    /// Keyed `Soviet`, `Wehrmacht`, `UsForces`, `Okw`, `British`.
    #[serde(default)]
    pub loadouts: BTreeMap<Faction, FactionLoadout>,
}

impl LoadoutProfile {
    fn named(name: &str) -> Self {
        Self {
            name: name.to_string(),
            loadouts: BTreeMap::new(),
        }
    }
}

/// The version of a file that does not say: the first.
fn profile_file_version() -> u32 {
    1
}

fn default_profile_name() -> String {
    DEFAULT_PROFILE_NAME.to_string()
}

fn default_true() -> bool {
    true
}

fn default_ai_level() -> u8 {
    AiLevel::DEFAULT
}

/// Milestone 45b: hover hint of a CPU seat's skill control.
pub const AI_LEVEL_TOOLTIP: &str = "Zero-cheat AI skill (1=Beginner .. 20=Grandmaster)";
/// Milestone 45b: the levels a click on a seat's `Lvl N` button steps through.
pub const AI_LEVEL_PRESETS: [u8; 9] = [1, 3, 5, 8, 10, 13, 16, 18, 20];
/// Milestone 45b: skill of the AI Copilot that takes over a human seat (hotkey or AFK).
/// A competent club player, so stepping away hands the army to someone who can hold it.
pub const COPILOT_AI_LEVEL: u8 = 13;

/// A short name for AI skill `level` (1-20).
pub fn ai_level_tier(level: u8) -> &'static str {
    match AiLevel::new(level).get() {
        1..=2 => "Beginner",
        3..=5 => "Novice",
        6..=8 => "Casual",
        9..=11 => "Club",
        12..=14 => "Veteran",
        15..=17 => "Expert",
        18..=19 => "Master",
        _ => "Grandmaster",
    }
}

/// Everything the lobby remembers between runs, stored at
/// `profiles.json` in the POZ2 data folder (or `$POZ2_PROFILE_PATH`).
///
/// The active profile is auto-loaded on start and auto-saved whenever a commander or
/// bulletin slot changes, for every army.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UserProfileStore {
    #[serde(default = "profile_file_version")]
    pub version: u32,
    #[serde(default = "default_profile_name")]
    pub active_profile: String,
    #[serde(default)]
    pub profiles: Vec<LoadoutProfile>,
    /// Open each match looking from your base toward the map centre (`true`), or
    /// facing fixed north (`false`).
    #[serde(default = "default_true")]
    pub camera_face_battlefield: bool,
    /// Milestone 41: the custom-match rules the lobby last used (victory mode, resource
    /// rate, starting positions and the "Allied Logistics" flags). Older files have none
    /// and load the lobby's own defaults.
    #[serde(default = "poz2_sim::MatchRules::lobby_default")]
    pub match_rules: poz2_sim::MatchRules,
    /// Milestone 45b: the skill level (1-20) a CPU seat plays at when it has no level of
    /// its own: the level picked last. Older files load the default, 10.
    #[serde(default = "default_ai_level")]
    pub cpu_ai_level: u8,
    /// Milestone 45b: each CPU seat's own skill level (1-20), keyed by seat `player_id`.
    #[serde(default)]
    pub seat_ai_levels: BTreeMap<u8, u8>,
    /// Milestone 54: the Company of Heroes 2 folder picked on the "Locate Company of
    /// Heroes 2" screen (read back by `poz2_vfs` discovery before the Steam search).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub coh2_dir: Option<String>,
    /// Milestone 54: the dedicated-server `host:port` the player last connected to when
    /// it differs from `server.json`'s; it wins over `server.json` on the next start.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server_addr: Option<String>,
    /// PT-39: the name other players see. `None` until the player picks one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub player_name: Option<String>,
    /// The name of the linked Steam account, worn while the player has not picked one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub steam_name: Option<String>,
    /// PT-39: the first launch's Profile Setup was answered.
    #[serde(default)]
    pub profile_setup_dismissed: bool,
}

impl Default for UserProfileStore {
    fn default() -> Self {
        Self {
            version: PROFILE_FILE_VERSION,
            active_profile: DEFAULT_PROFILE_NAME.to_string(),
            profiles: vec![LoadoutProfile::named(DEFAULT_PROFILE_NAME)],
            camera_face_battlefield: true,
            match_rules: poz2_sim::MatchRules::lobby_default(),
            cpu_ai_level: AiLevel::DEFAULT,
            seat_ai_levels: BTreeMap::new(),
            coh2_dir: None,
            server_addr: None,
            player_name: None,
            steam_name: None,
            profile_setup_dismissed: false,
        }
    }
}

impl UserProfileStore {
    /// Read `path`. A missing or unreadable file is a fresh store with one `Default`
    /// profile; a damaged file is never overwritten until the player changes something.
    pub fn load_from(path: &Path) -> Self {
        let Ok(bytes) = std::fs::read(path) else {
            return Self::default();
        };
        match serde_json::from_slice::<Self>(&bytes) {
            Ok(mut store) => {
                store.normalize();
                store
            }
            Err(_) => Self::default(),
        }
    }

    /// Pretty JSON, written to a sibling temp file and renamed over `path`.
    pub fn save_to(&self, path: &Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty() {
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

    /// At least one profile, unique names, and an active name that exists.
    fn normalize(&mut self) {
        // Random starts were picked by hand and stay; the classic default was not.
        if self.version < TEAM_PICK_DEFAULT_VERSION
            && self.match_rules.starting_positions == poz2_sim::StartingPositions::Fixed
        {
            self.match_rules = std::mem::take(&mut self.match_rules).with_team_pick();
        }
        self.version = PROFILE_FILE_VERSION;
        self.player_name = self.player_name.take().map(|n| clean_name(&n)).filter(|n| !n.is_empty());
        self.steam_name = self.steam_name.take().map(|n| clean_name(&n)).filter(|n| !n.is_empty());
        self.match_rules = self.match_rules.sanitized();
        self.cpu_ai_level = AiLevel::new(self.cpu_ai_level).get();
        for level in self.seat_ai_levels.values_mut() {
            *level = AiLevel::new(*level).get();
        }
        let mut seen: Vec<String> = Vec::new();
        self.profiles.retain_mut(|profile| {
            profile.name = clean_name(&profile.name);
            if profile.name.is_empty() || seen.contains(&profile.name) {
                return false;
            }
            seen.push(profile.name.clone());
            true
        });
        if self.profiles.is_empty() {
            self.profiles
                .push(LoadoutProfile::named(DEFAULT_PROFILE_NAME));
        }
        if !self.profiles.iter().any(|p| p.name == self.active_profile) {
            self.active_profile = self.profiles[0].name.clone();
        }
    }

    fn active_index(&self) -> usize {
        self.profiles
            .iter()
            .position(|p| p.name == self.active_profile)
            .unwrap_or(0)
    }

    /// Milestone 45b: the skill level (1-20) the CPU in seat `player_id` plays at.
    pub fn seat_ai_level(&self, player_id: u8) -> u8 {
        let level = self.seat_ai_levels.get(&player_id).copied().unwrap_or(self.cpu_ai_level);
        AiLevel::new(level).get()
    }

    /// Set seat `player_id`'s CPU skill (clamped to 1-20); it also becomes the level new
    /// CPU seats start at. Returns whether anything changed.
    pub fn set_seat_ai_level(&mut self, player_id: u8, level: u8) -> bool {
        let level = AiLevel::new(level).get();
        let before = (self.seat_ai_levels.get(&player_id).copied(), self.cpu_ai_level);
        self.seat_ai_levels.insert(player_id, level);
        self.cpu_ai_level = level;
        before != (Some(level), level)
    }

    /// The profile the lobby is reading and writing.
    pub fn active(&self) -> &LoadoutProfile {
        &self.profiles[self.active_index()]
    }

    fn active_mut(&mut self) -> &mut LoadoutProfile {
        if self.profiles.is_empty() {
            self.normalize();
        }
        let index = self.active_index();
        &mut self.profiles[index]
    }

    /// The active profile's loadout for `faction`, if the player has set one up.
    pub fn loadout(&self, faction: Faction) -> Option<&FactionLoadout> {
        self.active().loadouts.get(&faction)
    }

    /// Store `loadout` for `faction` on the active profile. Returns whether it changed.
    pub fn set_loadout(&mut self, faction: Faction, loadout: FactionLoadout) -> bool {
        let profile = self.active_mut();
        if profile.loadouts.get(&faction) == Some(&loadout) {
            return false;
        }
        profile.loadouts.insert(faction, loadout);
        true
    }

    pub fn profile_names(&self) -> Vec<String> {
        self.profiles.iter().map(|p| p.name.clone()).collect()
    }

    /// Make `name` the active profile. Returns `false` when no such profile exists.
    pub fn select_profile(&mut self, name: &str) -> bool {
        if self.profiles.iter().any(|p| p.name == name) {
            self.active_profile = name.to_string();
            true
        } else {
            false
        }
    }

    /// Name of the profile after the active one, wrapping round.
    pub fn next_profile_name(&self) -> String {
        let next = (self.active_index() + 1) % self.profiles.len().max(1);
        self.profiles
            .get(next)
            .map(|p| p.name.clone())
            .unwrap_or_else(default_profile_name)
    }

    /// `Profile N` for the first `N` not taken yet.
    pub fn suggested_profile_name(&self) -> String {
        (2..)
            .map(|n| format!("Profile {n}"))
            .find(|name| !self.profiles.iter().any(|p| &p.name == name))
            .unwrap_or_else(default_profile_name)
    }

    /// Copy the active profile's loadouts into `name` (created or replaced) and make
    /// it active. Returns the stored name, or `None` when `name` is blank.
    pub fn save_profile_as(&mut self, name: &str) -> Option<String> {
        let name = clean_name(name);
        if name.is_empty() {
            return None;
        }
        let loadouts = self.active().loadouts.clone();
        match self.profiles.iter_mut().find(|p| p.name == name) {
            Some(existing) => existing.loadouts = loadouts,
            None => self.profiles.push(LoadoutProfile {
                name: name.clone(),
                loadouts,
            }),
        }
        self.active_profile = name.clone();
        Some(name)
    }
}

/// Trim, collapse spaces, drop control characters, and cap at [`NAME_CHARS`].
fn clean_name(name: &str) -> String {
    let collapsed = name
        .chars()
        .filter(|ch| !ch.is_control())
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    collapsed.chars().take(NAME_CHARS).collect()
}

/// `$POZ2_PROFILE_PATH` when set, else `profiles.json` in the POZ2 data folder
/// (`data_dir`: [`poz2_vfs::poz2_data_dir`], `~/.local/share/poz2` on Linux,
/// `%APPDATA%\poz2` on Windows).
pub fn profile_path_from(
    env_override: Option<std::ffi::OsString>,
    data_dir: Option<std::ffi::OsString>,
) -> Option<PathBuf> {
    if let Some(path) = env_override.filter(|value| !value.is_empty()) {
        return Some(PathBuf::from(path));
    }
    let dir = data_dir.filter(|value| !value.is_empty())?;
    Some(PathBuf::from(dir).join("profiles.json"))
}

/// Milestone 76 (BUG-430): where to read a data-folder file `name` whose write path is
/// `path`. When `path` is the `poz2` folder's own copy and it does not exist yet, a
/// pre-rebrand `opencoh2` copy is read instead (saving still writes `path`). Any other
/// path (an environment override, a test file) is read as is.
pub fn read_with_legacy_fallback(path: &Path, name: &str) -> PathBuf {
    if cfg!(test) || path.exists() || poz2_vfs::poz2_data_file(name).as_deref() != Some(path) {
        return path.to_path_buf();
    }
    poz2_vfs::poz2_data_file_for_read(name).unwrap_or_else(|| path.to_path_buf())
}

/// The POZ2 data folder as an `OsString` (`None` when no home is known).
fn data_dir_os() -> Option<std::ffi::OsString> {
    poz2_vfs::poz2_data_dir().map(PathBuf::into_os_string)
}

/// Where the running client keeps `profiles.json`. Unit-test builds return `None` so
/// tests never read or write the player's real profile.
pub fn default_profile_path() -> Option<PathBuf> {
    if cfg!(test) {
        return None;
    }
    profile_path_from(std::env::var_os(PROFILE_PATH_ENV), data_dir_os())
}

// ---------------------------------------------------------------------------
// Retail game options (`options.json`)
// ---------------------------------------------------------------------------

/// Environment override for `options.json` (tests and portable installs).
pub const OPTIONS_PATH_ENV: &str = "POZ2_OPTIONS_PATH";

/// The retail CoH2 options POZ2 honours, from the Gameplay, Graphics and Sound tabs
/// (`M25-blueprint.md` section 5). Saved to `options.json` in the POZ2 data folder.
#[derive(Resource, Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GameOptions {
    /// Retail "Show Player Color" (`playerColour`, "Show all players as unique colors").
    pub unique_player_colors: bool,
    /// Retail "HUD Scale" (`hudScale`): automatic, or a percentage of the automatic size.
    pub hud_scale: HudScale,
    /// How big the minimap is drawn, on top of the HUD scale.
    pub minimap_size: MinimapSize,
    /// How large squads and planes are drawn on the minimap and the tactical maps, against
    /// their own size.
    #[serde(deserialize_with = "crate::hud_scale::icon_size_on_file")]
    pub minimap_icon_size: f32,
    /// How much a slow computer leaves out ([`crate::graphics_presets`]).
    #[serde(flatten, with = "crate::graphics_presets::quality_on_file")]
    pub graphics_quality: GraphicsQuality,
    /// The sun's shadows, set by hand. `None` is as the graphics quality has them, and so it is
    /// for the two below.
    #[serde(deserialize_with = "crate::graphics_presets::level_on_file")]
    pub shadow_level: Option<DetailLevel>,
    /// Falling snow and rain.
    #[serde(deserialize_with = "crate::graphics_presets::level_on_file")]
    pub weather_level: Option<DetailLevel>,
    /// Smoke, dust, sparks and flying stones.
    #[serde(deserialize_with = "crate::graphics_presets::level_on_file")]
    pub effects_level: Option<DetailLevel>,
    /// The share of the window's width and height the battlefield is drawn at
    /// ([`crate::render_scale`]). The interface is always drawn at full size.
    #[serde(deserialize_with = "crate::render_scale::scale_on_file")]
    pub render_scale: f32,
    /// The most frames drawn in a second.
    pub fps_cap: FpsCap,
    /// Retail "Mouse Scroll Speed" (`mouseScrollSpeed`): screen-edge panning.
    pub mouse_scroll_speed: f32,
    /// Retail "Key Scroll Speed" (`keyScrollSpeed`): arrow and WASD panning.
    pub key_scroll_speed: f32,
    /// Retail "Show XP Kickers": floating `+XP` tickers over units.
    pub xp_kickers: bool,
    /// Retail "On screen Resource Warnings" (`advancedOrders`).
    pub resource_warnings: bool,
    /// Retail Sound tab "Master" volume.
    pub master_volume: f32,
    /// The music, under the master volume (`1.0` is the mix as it is made).
    pub music_volume: f32,
    /// Speech, the announcer and the alerts, under the master volume.
    pub voice_volume: f32,
    /// Weapons, engines, ambience and clicks, under the master volume.
    pub sfx_volume: f32,
    /// Brightness / gamma of the battlefield; `1.0` leaves the map's own grade alone.
    pub brightness_gamma: f32,
    /// Contrast of the battlefield round mid grey, times the map's own.
    pub color_contrast: f32,
    /// Colour saturation of the battlefield, times the map's own.
    pub color_saturation: f32,
    /// Where the camera looks when a match opens: `true` (the default) faces the
    /// battlefield from your base, `false` is classic fixed north. A per-client
    /// presentation choice: never sent to the sim or the other players. Kept in step with
    /// the player's profile (`UserProfileStore::camera_face_battlefield`).
    pub face_battlefield_camera: bool,
    /// [`CameraZoom::Free`]: zoom out far past retail's `data/camera.lua` maximum.
    pub extended_camera_zoom: bool,
    /// [`CameraZoom::Competitive`]: stop zooming out where retail does. Free wins over it.
    pub competitive_camera: bool,
    /// Seconds of player inactivity before AI Copilot auto-takes over (`0` = Off, else from
    /// [`Self::AFK_AI_TAKEOVER_MIN_SECS`] to [`Self::AFK_AI_TAKEOVER_MAX_SECS`]).
    pub afk_ai_takeover_secs: u32,
    /// Use distinct Attack / Defend / Help / Danger pings instead of only the classic retail ping.
    pub distinct_tactical_pings: bool,
    /// Milestone 55 (BUG-105): moving infantry vault finished sandbag walls on their own.
    /// Off (the default, JD's choice) walks them round the wall end; a right click on the
    /// wall still orders a vault (`SimCommand::VaultBarrier`). Sent to the sim as
    /// `SimCommand::SetAutoVault` at match start and on every change.
    #[serde(default)]
    pub auto_vault: bool,
    /// M75 (BUG-419): how the game window fills the screen (`Windowed` by default).
    pub display_mode: DisplayMode,
    /// The attack stance of every unit whose kind has none in
    /// [`Self::class_attack_stances`]. Always Classic, as in retail: an older file with
    /// another one gives it to each kind of unit when it loads ([`Self::clamped`]).
    pub attack_stance: AttackStance,
    /// The kinds of unit whose default stance is not Classic. Sent as
    /// `SimCommand::SetClassAttackStance` at match start and on every change.
    pub class_attack_stances: BTreeMap<StanceUnitClass, AttackStance>,
    /// Squads reinforce by themselves at a reinforcement point unless a squad is set
    /// otherwise. Sent to the sim as `SimCommand::SetAutoReinforceDefault`; a host can
    /// forbid it for a match (`MatchRules::qol_helpers_allowed`).
    pub auto_reinforce_default: bool,
    /// Idle engineers repair damaged vehicles near them unless a squad is set otherwise
    /// (`SimCommand::SetAutoRepairDefault`), under the same host rule.
    pub auto_repair_default: bool,
    /// A move order close behind a vehicle backs it up instead of turning it round.
    pub smart_short_reverse: bool,
    /// Orders can be given while a match without other players is paused.
    pub offline_tactical_pause: bool,
    /// Unit tooltips give exact armor, penetration, damage and veterancy numbers.
    pub expanded_tooltips: bool,
    /// How the match HUD is laid out. Changes at once, in a match too.
    pub hud_layout: HudLayout,
    /// Where the unit roster stands in the classic layout.
    pub unit_bar_position: crate::qol::UnitBarPosition,
    /// The same in the compact layout, which has it between the corners by default.
    pub compact_unit_bar_position: crate::qol::UnitBarPosition,
    /// The line along the ground from a selected squad to the enemy it is firing at.
    pub show_targeting_line: bool,
    /// Ambient occlusion: soft contact shade under and between things. Drawn at the High
    /// graphics quality only ([`crate::ambient_occlusion`]).
    pub ssao_enabled: bool,
    /// Others may watch this player's Automatch games while they are played. A custom room's
    /// host says it for the room.
    #[serde(default = "default_true")]
    pub allow_live_spectating: bool,
    /// Music during a match. The menus keep theirs either way.
    #[serde(default = "default_true")]
    pub in_match_music: bool,
    /// How much explosions and cannon shake the camera.
    #[serde(default)]
    pub screen_shake: ScreenShake,
    /// The minimap turns with the camera, what is ahead at the top. Off, north is.
    #[serde(default)]
    pub minimap_turns: bool,
    /// Bigger cards in the unit roster.
    #[serde(default)]
    pub large_roster_cards: bool,
    /// Every crew weapon and tank destroyer of the player shows its firing arc, not the
    /// selected ones alone.
    #[serde(default)]
    pub weapon_arcs_always: bool,
    /// The second-monitor map opens by itself when a search for a match starts, or the match
    /// itself does ([`crate::second_monitor_window`]).
    #[serde(default)]
    pub auto_second_map: bool,
    /// Where the player left the second-monitor map. Not in the Options window.
    #[serde(default)]
    pub second_map_place: Option<crate::second_monitor_window::MapWindowPlace>,
    /// Matches begin with the scrollable battle log open. Off, events pop up one by one and
    /// `J` opens the log.
    #[serde(default)]
    pub battle_log_open: bool,
    /// The wallpaper of the main menu: `auto` for another one at each launch, or the slug of
    /// a pinned one ([`crate::menu_themes`]).
    pub menu_theme: String,
    /// How the menus are dressed ([`crate::ui_theme`]).
    #[serde(default)]
    pub ui_theme: crate::ui_theme::UiThemeId,
    /// What the file holds while the Options window is open.
    #[serde(skip)]
    pub(crate) draft: crate::options_draft::OptionsDraft,
}

/// How far the camera may zoom out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CameraZoom {
    /// A little past retail.
    #[default]
    Standard,
    /// As high as the camera goes.
    Free,
    /// Retail's own ceiling.
    Competitive,
}

impl CameraZoom {
    pub const ALL: [Self; 3] = [Self::Standard, Self::Free, Self::Competitive];

    pub fn label(self) -> &'static str {
        match self {
            Self::Standard => "Standard",
            Self::Free => "Free Zoom",
            Self::Competitive => "Competitive",
        }
    }
}

/// How much the camera shakes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ScreenShake {
    Off,
    /// A nudge from the heaviest blasts.
    #[default]
    Subtle,
    Full,
}

impl ScreenShake {
    pub const ALL: [Self; 3] = [Self::Off, Self::Subtle, Self::Full];

    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Subtle => "Subtle",
            Self::Full => "Full",
        }
    }

    /// Share of the shake that is left.
    pub fn share(self) -> f32 {
        match self {
            Self::Off => 0.0,
            Self::Subtle => 0.3,
            Self::Full => 1.0,
        }
    }
}

impl Default for GameOptions {
    fn default() -> Self {
        Self {
            unique_player_colors: true,
            hud_scale: HudScale::Auto,
            minimap_size: MinimapSize::ExtraLarge,
            minimap_icon_size: 1.0,
            graphics_quality: GraphicsQuality::High,
            shadow_level: None,
            weather_level: None,
            effects_level: None,
            render_scale: 1.0,
            fps_cap: FpsCap::Unlimited,
            mouse_scroll_speed: 1.0,
            key_scroll_speed: 1.0,
            xp_kickers: true,
            resource_warnings: true,
            master_volume: Self::VOLUME_DEFAULT,
            music_volume: 1.0,
            voice_volume: 1.0,
            sfx_volume: 1.0,
            brightness_gamma: 1.0,
            color_contrast: 1.0,
            color_saturation: 1.0,
            face_battlefield_camera: true,
            extended_camera_zoom: false,
            competitive_camera: false,
            afk_ai_takeover_secs: 60,
            distinct_tactical_pings: false,
            auto_vault: false,
            display_mode: DisplayMode::Windowed,
            attack_stance: AttackStance::Classic,
            class_attack_stances: BTreeMap::new(),
            auto_reinforce_default: true,
            auto_repair_default: true,
            smart_short_reverse: true,
            offline_tactical_pause: true,
            expanded_tooltips: true,
            hud_layout: HudLayout::Classic,
            unit_bar_position: crate::qol::UnitBarPosition::TopRight,
            compact_unit_bar_position: crate::qol::UnitBarPosition::Bottom,
            show_targeting_line: false,
            ssao_enabled: true,
            allow_live_spectating: true,
            in_match_music: true,
            screen_shake: ScreenShake::Subtle,
            minimap_turns: false,
            large_roster_cards: false,
            weapon_arcs_always: false,
            auto_second_map: false,
            second_map_place: None,
            battle_log_open: false,
            menu_theme: crate::menu_themes::AUTO.to_string(),
            ui_theme: crate::ui_theme::UiThemeId::default(),
            draft: Default::default(),
        }
    }
}

/// M75 (BUG-419): Options → Display Mode, saved in `options.json` and applied to the
/// primary window's `bevy::window::WindowMode`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum DisplayMode {
    #[default]
    Windowed,
    BorderlessFullscreen,
    Fullscreen,
}

impl DisplayMode {
    /// Every choice, in the order `<` and `>` step through them.
    pub const ALL: [DisplayMode; 3] =
        [DisplayMode::Windowed, DisplayMode::BorderlessFullscreen, DisplayMode::Fullscreen];

    pub fn label(self) -> &'static str {
        match self {
            DisplayMode::Windowed => "Windowed",
            DisplayMode::BorderlessFullscreen => "Borderless Fullscreen",
            DisplayMode::Fullscreen => "Fullscreen",
        }
    }

    /// Safe Bevy window mode at initial window creation (`WindowPlugin`).
    ///
    /// Bevy knows no current monitor during window creation, so
    /// `MonitorSelection::Current` cannot find one there (up to 0.15 that ended the
    /// program: `Unable to get monitor.`). We open `BorderlessFullscreen` on `Primary`
    /// (fine even when `Primary` is `None`) and defer exclusive `Fullscreen` until the window & monitors exist
    /// (`display_mode::apply_display_mode`).
    pub fn startup_window_mode(self) -> bevy::window::WindowMode {
        use bevy::window::{MonitorSelection, WindowMode};
        match self {
            DisplayMode::Windowed => WindowMode::Windowed,
            DisplayMode::BorderlessFullscreen | DisplayMode::Fullscreen => {
                WindowMode::BorderlessFullscreen(MonitorSelection::Primary)
            }
        }
    }

    /// The choice `steps` away; `wrap` cycles past either end.
    fn step(self, steps: i32, wrap: bool) -> Self {
        let n = Self::ALL.len() as i32;
        let cur = Self::ALL.iter().position(|m| *m == self).unwrap_or(0) as i32;
        let next = if wrap { (cur + steps).rem_euclid(n) } else { (cur + steps).clamp(0, n - 1) };
        Self::ALL[next as usize]
    }
}

/// A tab of the Options window.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum OptionsTab {
    /// The menus, the HUD, the maps and what is drawn over the field.
    #[default]
    Ui,
    Graphics,
    Gameplay,
    Audio,
    /// The player's name and account, behind a word of its own beside the tabs.
    Profile,
}

impl OptionsTab {
    /// Left to right. Hotkeys has a window of its own and only its button among them.
    pub const ALL: [OptionsTab; 5] =
        [OptionsTab::Ui, OptionsTab::Graphics, OptionsTab::Gameplay, OptionsTab::Audio, OptionsTab::Profile];

    pub fn label(self) -> &'static str {
        match self {
            OptionsTab::Ui => "UI",
            OptionsTab::Graphics => "Graphics",
            OptionsTab::Gameplay => "Gameplay",
            OptionsTab::Audio => "Audio",
            OptionsTab::Profile => "Profile",
        }
    }
}

/// One row of the Options modal.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OptionsRow {
    UniquePlayerColors,
    /// Auto, or 75% to 175% of the automatic HUD size.
    HudScale,
    /// Compact / Extra Large.
    MinimapSize,
    /// Squads and planes on the maps, 70% to 200%.
    MinimapIconSize,
    /// Ultra Low / Potato, Low / Performance, Medium or High.
    GraphicsQuality,
    /// 50% to 100% of the window's resolution, for the battlefield alone.
    RenderScale,
    /// Off, or how fine the sun's shadows are.
    Shadows,
    /// Falling snow and rain: Off, or how much of it.
    WeatherEffects,
    /// Smoke, dust, sparks and debris: Low, Medium or High.
    SmokeAndFx,
    /// 30 / 60 / 120 / Unlimited frames a second.
    FpsCap,
    MouseScrollSpeed,
    KeyScrollSpeed,
    XpKickers,
    ResourceWarnings,
    MasterVolume,
    MusicVolume,
    VoiceVolume,
    SfxVolume,
    /// Brightness / gamma of the battlefield, 80% to 120%.
    Brightness,
    /// Contrast of the battlefield, 80% to 120%.
    Contrast,
    /// Colour saturation of the battlefield, 70% to 130%.
    Saturation,
    /// Classic (CoH2) or Compact (CoH3).
    HudLayout,
    /// Default camera facing at match start: Face Battlefield or Classic (North).
    CameraFacing,
    /// Milestone 39: zoom past retail `data/camera.lua` `DistMax` (`Off (Classic)` / `On (Extended)`).
    ExtendedCameraZoom,
    /// Idle seconds before the AI Copilot takes the army: Off, or 15 s to 5 minutes.
    AfkAiTakeover,
    /// Milestone 39: typed Attack / Defend / Help / Danger pings (`Off (Classic)` / `On (Typed)`).
    DistinctTacticalPings,
    /// Milestone 55 (BUG-105): infantry vault sandbag walls on their own (`Off` / `On`).
    AutoVault,
    /// M75 (BUG-419): Windowed / Borderless Fullscreen / Fullscreen (Graphics tab).
    DisplayMode,
    /// The default stance of one kind of unit (Classic / Smart close-in / No fog chase /
    /// Stand ground).
    ClassAttackStance(StanceUnitClass),
    /// Squads reinforce by themselves (`Off` / `On`).
    AutoReinforce,
    /// Idle engineers repair by themselves (`Off` / `On`).
    AutoRepair,
    /// Short orders behind a vehicle reverse it (`Off` / `On`).
    SmartReverse,
    /// Orders while a match without other players is paused (`Off` / `On`).
    OfflineTacticalPause,
    /// Exact numbers in unit tooltips (`Compact` / `Expanded`).
    ExpandedTooltips,
    /// The unit roster at the top right or in a bar above the command deck.
    UnitBarPosition,
    /// The line from a selected squad to its target (`Off` / `On`).
    TargetingLine,
    /// Ambient occlusion (`Off` / `On`), at the High graphics quality.
    AmbientOcclusion,
    /// Others may watch this player's Automatch games live (`Off` / `On`).
    AllowLiveSpectating,
    /// Music while a match is played (`Off` / `On`).
    InMatchMusic,
    /// How much explosions and cannon shake the camera.
    ScreenShake,
    /// Whether the minimap turns with the camera (`North-up` / `Turns with camera`).
    MinimapRotation,
    /// The size of the unit roster's cards (`Normal` / `Large`).
    RosterCardSize,
    /// Whose firing arcs are drawn (`Selected only` / `Always`).
    WeaponArcs,
    /// Open the second-monitor map by itself in a match (`Off` / `On`).
    AutoSecondMap,
    /// How a match shows its events (`Popup List` / `Open Scrollable List`).
    BattleLog,
    /// How the menus are dressed ([`crate::ui_theme::UiThemeId`]).
    UiTheme,
}

impl OptionsRow {
    /// Every row, tab after tab ([`OptionsRow::tab`]), each tab's rows in the order they are
    /// listed.
    pub const ALL: [OptionsRow; 51] = [
        OptionsRow::UiTheme,
        OptionsRow::HudLayout,
        OptionsRow::HudScale,
        OptionsRow::UnitBarPosition,
        OptionsRow::RosterCardSize,
        OptionsRow::ExpandedTooltips,
        OptionsRow::BattleLog,
        OptionsRow::MinimapSize,
        OptionsRow::MinimapIconSize,
        OptionsRow::MinimapRotation,
        OptionsRow::AutoSecondMap,
        OptionsRow::UniquePlayerColors,
        OptionsRow::TargetingLine,
        OptionsRow::WeaponArcs,
        OptionsRow::ResourceWarnings,
        OptionsRow::XpKickers,
        OptionsRow::DisplayMode,
        OptionsRow::FpsCap,
        OptionsRow::GraphicsQuality,
        OptionsRow::RenderScale,
        OptionsRow::Shadows,
        OptionsRow::AmbientOcclusion,
        OptionsRow::SmokeAndFx,
        OptionsRow::WeatherEffects,
        OptionsRow::Brightness,
        OptionsRow::Contrast,
        OptionsRow::Saturation,
        OptionsRow::ScreenShake,
        OptionsRow::CameraFacing,
        OptionsRow::ExtendedCameraZoom,
        OptionsRow::MouseScrollSpeed,
        OptionsRow::KeyScrollSpeed,
        OptionsRow::AutoVault,
        OptionsRow::AutoReinforce,
        OptionsRow::AutoRepair,
        OptionsRow::SmartReverse,
        OptionsRow::DistinctTacticalPings,
        OptionsRow::AfkAiTakeover,
        OptionsRow::OfflineTacticalPause,
        OptionsRow::ClassAttackStance(StanceUnitClass::Infantry),
        OptionsRow::ClassAttackStance(StanceUnitClass::TeamWeapon),
        OptionsRow::ClassAttackStance(StanceUnitClass::LightVehicle),
        OptionsRow::ClassAttackStance(StanceUnitClass::Tank),
        OptionsRow::ClassAttackStance(StanceUnitClass::TankDestroyer),
        OptionsRow::ClassAttackStance(StanceUnitClass::IndirectFire),
        OptionsRow::MasterVolume,
        OptionsRow::MusicVolume,
        OptionsRow::VoiceVolume,
        OptionsRow::SfxVolume,
        OptionsRow::InMatchMusic,
        OptionsRow::AllowLiveSpectating,
    ];

    /// The tab of the Options window a row is on.
    pub fn tab(self) -> OptionsTab {
        match self {
            OptionsRow::UiTheme
            | OptionsRow::HudLayout
            | OptionsRow::HudScale
            | OptionsRow::UnitBarPosition
            | OptionsRow::RosterCardSize
            | OptionsRow::ExpandedTooltips
            | OptionsRow::BattleLog
            | OptionsRow::MinimapSize
            | OptionsRow::MinimapIconSize
            | OptionsRow::MinimapRotation
            | OptionsRow::AutoSecondMap
            | OptionsRow::UniquePlayerColors
            | OptionsRow::TargetingLine
            | OptionsRow::WeaponArcs
            | OptionsRow::ResourceWarnings
            | OptionsRow::XpKickers => OptionsTab::Ui,
            OptionsRow::DisplayMode
            | OptionsRow::FpsCap
            | OptionsRow::GraphicsQuality
            | OptionsRow::RenderScale
            | OptionsRow::Shadows
            | OptionsRow::WeatherEffects
            | OptionsRow::SmokeAndFx
            | OptionsRow::AmbientOcclusion
            | OptionsRow::Brightness
            | OptionsRow::Contrast
            | OptionsRow::Saturation
            | OptionsRow::ScreenShake => OptionsTab::Graphics,
            OptionsRow::CameraFacing
            | OptionsRow::ExtendedCameraZoom
            | OptionsRow::MouseScrollSpeed
            | OptionsRow::KeyScrollSpeed
            | OptionsRow::AutoVault
            | OptionsRow::AutoReinforce
            | OptionsRow::AutoRepair
            | OptionsRow::SmartReverse
            | OptionsRow::DistinctTacticalPings
            | OptionsRow::AfkAiTakeover
            | OptionsRow::OfflineTacticalPause
            | OptionsRow::ClassAttackStance(_) => OptionsTab::Gameplay,
            OptionsRow::MasterVolume
            | OptionsRow::MusicVolume
            | OptionsRow::VoiceVolume
            | OptionsRow::SfxVolume
            | OptionsRow::InMatchMusic => OptionsTab::Audio,
            OptionsRow::AllowLiveSpectating => OptionsTab::Profile,
        }
    }

    /// Retail English label (`RelicCoH2.English.ucs`).
    pub fn label(self) -> &'static str {
        match self {
            OptionsRow::UniquePlayerColors => "Show Player Color",
            OptionsRow::HudScale => "UI Scale",
            OptionsRow::MinimapSize => "Minimap Size",
            OptionsRow::MinimapIconSize => "Minimap Icon Size",
            OptionsRow::GraphicsQuality => "Graphics Quality",
            OptionsRow::RenderScale => "Render Scale",
            OptionsRow::Shadows => "Shadows",
            OptionsRow::WeatherEffects => "Weather Effects",
            OptionsRow::SmokeAndFx => "Smoke & FX",
            OptionsRow::FpsCap => "FPS Cap",
            OptionsRow::MouseScrollSpeed => "Mouse Scroll Speed",
            OptionsRow::KeyScrollSpeed => "Key Scroll Speed",
            OptionsRow::XpKickers => "Show XP Kickers",
            OptionsRow::ResourceWarnings => "On screen Resource Warnings",
            OptionsRow::MasterVolume => "Master Volume",
            OptionsRow::MusicVolume => "Music Volume",
            OptionsRow::VoiceVolume => "Voice Volume",
            OptionsRow::SfxVolume => "SFX Volume",
            OptionsRow::Brightness => "Brightness / Gamma",
            OptionsRow::Contrast => "Contrast",
            OptionsRow::Saturation => "Color Saturation",
            OptionsRow::HudLayout => "HUD Layout",
            OptionsRow::CameraFacing => "Default Camera Facing",
            OptionsRow::ExtendedCameraZoom => "Max Zoom Out",
            OptionsRow::AfkAiTakeover => "AFK AI Auto-Takeover",
            OptionsRow::DistinctTacticalPings => "Distinct Tactical Pings",
            OptionsRow::AutoVault => "Auto-Vault",
            OptionsRow::DisplayMode => "Display Mode",
            OptionsRow::UiTheme => "UI Theme",
            OptionsRow::ClassAttackStance(class) => match class {
                StanceUnitClass::Infantry => "Stance: Infantry",
                StanceUnitClass::TeamWeapon => "Stance: Team Weapons",
                StanceUnitClass::LightVehicle => "Stance: Light Vehicles",
                StanceUnitClass::Tank => "Stance: Tanks",
                StanceUnitClass::TankDestroyer => "Stance: Tank Destroyers",
                StanceUnitClass::IndirectFire => "Stance: Indirect Fire",
            },
            OptionsRow::AutoReinforce => "Auto-Reinforce",
            OptionsRow::AutoRepair => "Auto-Repair (Idle Engineers)",
            OptionsRow::SmartReverse => "Smart Short-Range Reverse",
            OptionsRow::OfflineTacticalPause => "Offline Tactical Pause",
            OptionsRow::ExpandedTooltips => "Unit Tooltips",
            OptionsRow::UnitBarPosition => "Unit Bar Position",
            OptionsRow::TargetingLine => "Show Targeting Line",
            OptionsRow::AmbientOcclusion => "Ambient Occlusion (SSAO)",
            OptionsRow::AllowLiveSpectating => "Allow Live Spectating (Watch Live)",
            OptionsRow::InMatchMusic => "In-Match Music",
            OptionsRow::ScreenShake => "Screen Shake",
            OptionsRow::MinimapRotation => "Map Rotation (Minimap & TacMap)",
            OptionsRow::RosterCardSize => "Roster Card Size",
            OptionsRow::WeaponArcs => "Weapon Arc Visibility",
            OptionsRow::AutoSecondMap => "Auto-Open 2nd-Monitor TacMap",
            OptionsRow::BattleLog => "Battle Log Mode",
        }
    }

    /// `true` for an On/Off row, `false` for a slider stepped with `<` and `>`.
    pub fn is_toggle(self) -> bool {
        matches!(
            self,
            OptionsRow::UniquePlayerColors
                | OptionsRow::XpKickers
                | OptionsRow::ResourceWarnings
                | OptionsRow::CameraFacing
                | OptionsRow::ExtendedCameraZoom
                | OptionsRow::DistinctTacticalPings
                | OptionsRow::AutoVault
                | OptionsRow::AutoReinforce
                | OptionsRow::AutoRepair
                | OptionsRow::SmartReverse
                | OptionsRow::OfflineTacticalPause
                | OptionsRow::ExpandedTooltips
                | OptionsRow::HudLayout
                | OptionsRow::UnitBarPosition
                | OptionsRow::TargetingLine
                | OptionsRow::AmbientOcclusion
                | OptionsRow::AllowLiveSpectating
                | OptionsRow::InMatchMusic
                | OptionsRow::ScreenShake
                | OptionsRow::MinimapRotation
                | OptionsRow::RosterCardSize
                | OptionsRow::WeaponArcs
                | OptionsRow::AutoSecondMap
                | OptionsRow::BattleLog
        )
    }
}

impl GameOptions {
    pub const SCROLL_SPEED_MIN: f32 = 0.5;
    pub const SCROLL_SPEED_MAX: f32 = 2.0;
    pub const VOLUME_MIN: f32 = 0.0;
    pub const VOLUME_MAX: f32 = 1.0;
    /// The master volume of a fresh install. Full volume was far too loud next to everything
    /// else on a player's desk. A saved `options.json` always holds its own volume.
    pub const VOLUME_DEFAULT: f32 = 0.38;
    /// How far the brightness and contrast sliders go either side of the map's own grade.
    pub const GRADE_REACH: f32 = 0.2;
    /// How far the saturation slider goes either side.
    pub const SATURATION_REACH: f32 = 0.3;
    /// One notch of the brightness, contrast and saturation sliders.
    pub const GRADE_STEP: f32 = 0.05;
    /// How small and how large the minimap's icons go, and one notch between.
    pub const ICON_SIZE_MIN: f32 = 0.7;
    pub const ICON_SIZE_MAX: f32 = 2.0;
    pub const ICON_SIZE_STEP: f32 = 0.1;
    /// The shortest and longest AFK timeout (s). Any time between them can be typed.
    pub const AFK_AI_TAKEOVER_MIN_SECS: u32 = 15;
    pub const AFK_AI_TAKEOVER_MAX_SECS: u32 = 300;
    /// One notch of the AFK timeout (s).
    pub const AFK_AI_TAKEOVER_STEP_SECS: u32 = 10;

    /// A typed or hand-edited AFK timeout as the game takes it: `0` is Off, anything else
    /// lies between the shortest and the longest.
    pub fn clamp_afk_secs(secs: u32) -> u32 {
        match secs {
            0 => 0,
            _ => secs.clamp(Self::AFK_AI_TAKEOVER_MIN_SECS, Self::AFK_AI_TAKEOVER_MAX_SECS),
        }
    }

    /// The AFK idle timeout in seconds, or `None` when the auto-takeover is Off.
    pub fn afk_takeover_timeout_secs(&self) -> Option<f32> {
        self.afk_takeover_timeout_secs_for_match(false)
    }

    /// The AFK idle timeout in seconds for the active match (#154): Ranked matches cap
    /// AFK takeover at 5 minutes (`AFK_AI_TAKEOVER_MAX_SECS`) even when set to Off.
    pub fn afk_takeover_timeout_secs_for_match(&self, ranked: bool) -> Option<f32> {
        match Self::clamp_afk_secs(self.afk_ai_takeover_secs) {
            0 if ranked => Some(Self::AFK_AI_TAKEOVER_MAX_SECS as f32),
            0 => None,
            secs => Some(secs as f32),
        }
    }

    /// Where the unit roster stands in the layout that is on.
    pub fn unit_bar(&self) -> crate::qol::UnitBarPosition {
        match self.hud_layout {
            HudLayout::Classic => self.unit_bar_position,
            HudLayout::Compact => self.compact_unit_bar_position,
        }
    }

    /// Every value pulled back into its retail range (a hand-edited file may hold anything).
    pub fn clamped(mut self) -> Self {
        let fix = |v: f32, lo: f32, hi: f32, default: f32| {
            if v.is_finite() { v.clamp(lo, hi) } else { default }
        };
        self.mouse_scroll_speed = fix(
            self.mouse_scroll_speed,
            Self::SCROLL_SPEED_MIN,
            Self::SCROLL_SPEED_MAX,
            1.0,
        );
        self.key_scroll_speed = fix(
            self.key_scroll_speed,
            Self::SCROLL_SPEED_MIN,
            Self::SCROLL_SPEED_MAX,
            1.0,
        );
        self.master_volume = fix(self.master_volume, Self::VOLUME_MIN, Self::VOLUME_MAX, Self::VOLUME_DEFAULT);
        for bus in [&mut self.music_volume, &mut self.voice_volume, &mut self.sfx_volume] {
            *bus = fix(*bus, Self::VOLUME_MIN, Self::VOLUME_MAX, 1.0);
        }
        for (value, reach) in [
            (&mut self.brightness_gamma, Self::GRADE_REACH),
            (&mut self.color_contrast, Self::GRADE_REACH),
            (&mut self.color_saturation, Self::SATURATION_REACH),
        ] {
            *value = fix(*value, 1.0 - reach, 1.0 + reach, 1.0);
        }
        self.minimap_icon_size = fix(self.minimap_icon_size, Self::ICON_SIZE_MIN, Self::ICON_SIZE_MAX, 1.0);
        self.render_scale = crate::render_scale::nearest(self.render_scale);
        self.effects_level = self.effects_level.map(|level| level.max(DetailLevel::Low));
        self.afk_ai_takeover_secs = Self::clamp_afk_secs(self.afk_ai_takeover_secs);
        self.menu_theme = crate::menu_themes::valid_choice(&self.menu_theme);
        // There is no stance for all units at once any more: an older file's goes to every
        // kind of unit that had none of its own.
        if self.attack_stance != AttackStance::Classic {
            for class in StanceUnitClass::ALL {
                self.class_attack_stances.entry(class).or_insert(self.attack_stance);
            }
            self.attack_stance = AttackStance::Classic;
        }
        self.class_attack_stances.retain(|_, stance| *stance != AttackStance::Classic);
        self
    }

    /// The player's volume for `bus`, to be multiplied by the master volume.
    pub(crate) fn bus_volume(&self, bus: crate::audio::AudioBus) -> f32 {
        use crate::audio::AudioBus;
        let volume = match bus {
            AudioBus::Music => self.music_volume,
            AudioBus::Voice => self.voice_volume,
            AudioBus::Sfx => self.sfx_volume,
        };
        if volume.is_finite() { volume.clamp(Self::VOLUME_MIN, Self::VOLUME_MAX) } else { 1.0 }
    }

    /// Read `path`; a missing or unreadable file gives the defaults.
    pub fn load_from(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|text| serde_json::from_str::<GameOptions>(&text).ok())
            .unwrap_or_default()
            .clamped()
    }

    /// Write `path` as pretty JSON, creating its folder.
    pub fn save_to(&self, path: &Path) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let text = serde_json::to_string_pretty(&self.clone().clamped())
            .map_err(std::io::Error::other)?;
        std::fs::write(path, text)
    }

    /// The player's saved options, or the defaults.
    pub fn load_or_default() -> Self {
        default_options_path()
            .map(|path| Self::load_from(&read_with_legacy_fallback(&path, "options.json")))
            .unwrap_or_default()
    }

    /// Save to the player's `options.json`, without what an open Options window has not saved
    /// yet ([`crate::options_draft`]). Errors are logged, never fatal.
    pub fn save(&self) {
        if let Some(path) = default_options_path()
            && let Err(err) = self.on_file().save_to(&path) {
                eprintln!("Warning: could not save {}: {err}", path.display());
            }
    }

    /// Write everything to the player's `options.json`, the edits of an open Options window too.
    pub(crate) fn save_all(&self) -> std::io::Result<()> {
        default_options_path().map_or(Ok(()), |path| self.save_to(&path))
    }

    /// Flip an On/Off row. Slider rows are untouched.
    pub fn toggle(&mut self, row: OptionsRow) {
        match row {
            OptionsRow::UniquePlayerColors => {
                self.unique_player_colors = !self.unique_player_colors;
            }
            OptionsRow::XpKickers => self.xp_kickers = !self.xp_kickers,
            OptionsRow::ResourceWarnings => self.resource_warnings = !self.resource_warnings,
            OptionsRow::CameraFacing => {
                self.face_battlefield_camera = !self.face_battlefield_camera;
            }
            OptionsRow::ExtendedCameraZoom => {
                self.set_camera_zoom(step_choice(&CameraZoom::ALL, self.camera_zoom(), 1, true));
            }
            OptionsRow::DistinctTacticalPings => {
                self.distinct_tactical_pings = !self.distinct_tactical_pings;
            }
            OptionsRow::AutoVault => self.auto_vault = !self.auto_vault,
            OptionsRow::AutoReinforce => {
                self.auto_reinforce_default = !self.auto_reinforce_default;
            }
            OptionsRow::AutoRepair => self.auto_repair_default = !self.auto_repair_default,
            OptionsRow::SmartReverse => self.smart_short_reverse = !self.smart_short_reverse,
            OptionsRow::OfflineTacticalPause => {
                self.offline_tactical_pause = !self.offline_tactical_pause;
            }
            OptionsRow::ExpandedTooltips => self.expanded_tooltips = !self.expanded_tooltips,
            OptionsRow::HudLayout => self.hud_layout = step_choice(&HudLayout::ALL, self.hud_layout, 1, true),
            OptionsRow::UnitBarPosition => {
                let place = match self.hud_layout {
                    HudLayout::Classic => &mut self.unit_bar_position,
                    HudLayout::Compact => &mut self.compact_unit_bar_position,
                };
                *place = place.other();
            }
            OptionsRow::TargetingLine => self.show_targeting_line = !self.show_targeting_line,
            OptionsRow::AmbientOcclusion => self.ssao_enabled = !self.ssao_enabled,
            OptionsRow::AllowLiveSpectating => self.allow_live_spectating = !self.allow_live_spectating,
            OptionsRow::InMatchMusic => self.in_match_music = !self.in_match_music,
            OptionsRow::ScreenShake => self.screen_shake = step_choice(&ScreenShake::ALL, self.screen_shake, 1, true),
            OptionsRow::MinimapRotation => self.minimap_turns = !self.minimap_turns,
            OptionsRow::RosterCardSize => self.large_roster_cards = !self.large_roster_cards,
            OptionsRow::WeaponArcs => self.weapon_arcs_always = !self.weapon_arcs_always,
            OptionsRow::AutoSecondMap => self.auto_second_map = !self.auto_second_map,
            OptionsRow::BattleLog => self.battle_log_open = !self.battle_log_open,
            // A click on Display Mode cycles Windowed -> Borderless -> Fullscreen -> Windowed.
            OptionsRow::DisplayMode => self.display_mode = self.display_mode.step(1, true),
            OptionsRow::UiTheme => self.ui_theme = step_choice(&UiThemeId::ALL, self.ui_theme, 1, true),
            // ...as do the HUD, minimap and graphics choices.
            OptionsRow::HudScale => self.hud_scale = step_choice(&HudScale::ALL, self.hud_scale, 1, true),
            OptionsRow::MinimapSize => self.minimap_size = step_choice(&MinimapSize::ALL, self.minimap_size, 1, true),
            OptionsRow::GraphicsQuality => {
                self.set_graphics_quality(step_choice(&GraphicsQuality::ALL, self.graphics_quality, 1, true));
            }
            OptionsRow::RenderScale => self.render_scale = crate::render_scale::step(self.render_scale, 1, true),
            OptionsRow::Shadows | OptionsRow::WeatherEffects | OptionsRow::SmokeAndFx => self.step_detail(row, 1, true),
            OptionsRow::FpsCap => self.fps_cap = step_choice(&FpsCap::ALL, self.fps_cap, 1, true),
            OptionsRow::ClassAttackStance(class) => self.step_class_stance(class, 1, true),
            _ => {}
        }
    }

    /// Take a preset whole: what was set by hand goes with the old one. Render Scale stays, as
    /// it belongs to the screen and not to the preset.
    pub fn set_graphics_quality(&mut self, quality: GraphicsQuality) {
        if self.graphics_quality == quality {
            // The arrow at the end of its way: nothing was chosen.
            return;
        }
        self.graphics_quality = quality;
        (self.shadow_level, self.weather_level, self.effects_level) = (None, None, None);
    }

    /// The sun's shadows in force.
    pub fn shadows(&self) -> DetailLevel {
        self.shadow_level.unwrap_or_else(|| self.graphics_quality.shadows())
    }

    /// The falling snow and rain in force.
    pub fn weather(&self) -> DetailLevel {
        self.weather_level.unwrap_or_else(|| self.graphics_quality.weather())
    }

    /// The smoke and effects in force, as the options show them.
    pub fn effects(&self) -> DetailLevel {
        self.effects_level.unwrap_or_else(|| self.graphics_quality.effects())
    }

    /// The preset whose smoke and effects are drawn.
    pub fn effects_quality(&self) -> GraphicsQuality {
        match self.effects_level {
            None => self.graphics_quality,
            Some(DetailLevel::Off | DetailLevel::Low) => GraphicsQuality::Low,
            Some(DetailLevel::Medium) => GraphicsQuality::Medium,
            Some(DetailLevel::High) => GraphicsQuality::High,
        }
    }

    /// Step one of the levels the preset sets. Back at the preset's own, it follows it again.
    fn step_detail(&mut self, row: OptionsRow, steps: i32, wrap: bool) {
        let quality = self.graphics_quality;
        let (now, preset, all) = match row {
            OptionsRow::Shadows => (self.shadows(), quality.shadows(), &DetailLevel::ALL[..]),
            OptionsRow::WeatherEffects => (self.weather(), quality.weather(), &DetailLevel::ALL[..]),
            // Smoke hides units, so there is always some.
            _ => (self.effects(), quality.effects(), &DetailLevel::ALL[1..]),
        };
        let next = step_choice(all, now, steps, wrap);
        let chosen = (next != preset).then_some(next);
        match row {
            OptionsRow::Shadows => self.shadow_level = chosen,
            OptionsRow::WeatherEffects => self.weather_level = chosen,
            _ => self.effects_level = chosen,
        }
    }

    /// The default stance of `class`.
    fn class_stance(&self, class: StanceUnitClass) -> AttackStance {
        self.class_attack_stances.get(&class).copied().unwrap_or(self.attack_stance)
    }

    /// Step the default stance of `class` through the four stances.
    fn step_class_stance(&mut self, class: StanceUnitClass, steps: i32, wrap: bool) {
        match step_attack_stance(self.class_stance(class), steps, wrap) {
            AttackStance::Classic => self.class_attack_stances.remove(&class),
            stance => self.class_attack_stances.insert(class, stance),
        };
    }

    /// How far out the camera may go.
    pub fn camera_zoom(&self) -> CameraZoom {
        match (self.extended_camera_zoom, self.competitive_camera) {
            (true, _) => CameraZoom::Free,
            (false, true) => CameraZoom::Competitive,
            (false, false) => CameraZoom::Standard,
        }
    }

    pub fn set_camera_zoom(&mut self, zoom: CameraZoom) {
        self.extended_camera_zoom = zoom == CameraZoom::Free;
        self.competitive_camera = zoom == CameraZoom::Competitive;
    }

    /// Every kind of unit fights as in retail again.
    pub fn reset_stances(&mut self) {
        self.attack_stance = AttackStance::Classic;
        self.class_attack_stances.clear();
    }

    /// Step the AFK timeout by `steps` notches. It stops at the shortest, as Off has a button
    /// of its own; up from Off is the shortest.
    fn step_afk(&mut self, steps: i32) {
        let (min, notch) = (Self::AFK_AI_TAKEOVER_MIN_SECS as i32, Self::AFK_AI_TAKEOVER_STEP_SECS as i32);
        let next = match Self::clamp_afk_secs(self.afk_ai_takeover_secs) as i32 {
            0 if steps > 0 => min + (steps - 1) * notch,
            0 => 0,
            now => (now + steps * notch).max(min),
        };
        self.afk_ai_takeover_secs = Self::clamp_afk_secs(next as u32);
    }

    /// Step a slider row by `steps` notches (negative steps down); toggles flip instead.
    pub fn nudge(&mut self, row: OptionsRow, steps: i32) {
        let s = steps as f32;
        match row {
            OptionsRow::HudScale => self.hud_scale = step_choice(&HudScale::ALL, self.hud_scale, steps, false),
            OptionsRow::MinimapSize => {
                self.minimap_size = step_choice(&MinimapSize::ALL, self.minimap_size, steps, false);
            }
            OptionsRow::MinimapIconSize => self.minimap_icon_size += Self::ICON_SIZE_STEP * s,
            OptionsRow::GraphicsQuality => {
                self.set_graphics_quality(step_choice(&GraphicsQuality::ALL, self.graphics_quality, steps, false));
            }
            OptionsRow::RenderScale => self.render_scale = crate::render_scale::step(self.render_scale, steps, false),
            OptionsRow::Shadows | OptionsRow::WeatherEffects | OptionsRow::SmokeAndFx => {
                self.step_detail(row, steps, false);
            }
            OptionsRow::FpsCap => self.fps_cap = step_choice(&FpsCap::ALL, self.fps_cap, steps, false),
            OptionsRow::MouseScrollSpeed => self.mouse_scroll_speed += 0.1 * s,
            OptionsRow::KeyScrollSpeed => self.key_scroll_speed += 0.1 * s,
            OptionsRow::MasterVolume => self.master_volume += 0.1 * s,
            OptionsRow::MusicVolume => self.music_volume += 0.1 * s,
            OptionsRow::VoiceVolume => self.voice_volume += 0.1 * s,
            OptionsRow::SfxVolume => self.sfx_volume += 0.1 * s,
            OptionsRow::Brightness => self.brightness_gamma += Self::GRADE_STEP * s,
            OptionsRow::Contrast => self.color_contrast += Self::GRADE_STEP * s,
            OptionsRow::Saturation => self.color_saturation += Self::GRADE_STEP * s,
            OptionsRow::AfkAiTakeover => self.step_afk(steps),
            OptionsRow::DisplayMode => self.display_mode = self.display_mode.step(steps, false),
            OptionsRow::UiTheme => self.ui_theme = step_choice(&UiThemeId::ALL, self.ui_theme, steps, true),
            OptionsRow::ClassAttackStance(class) => self.step_class_stance(class, steps, false),
            toggle => {
                if steps != 0 {
                    self.toggle(toggle);
                }
            }
        }
        // Notches land on clean decimals, not on 0.30000001.
        let round = |v: f32| (v * 100.0).round() / 100.0;
        for value in [
            &mut self.minimap_icon_size,
            &mut self.mouse_scroll_speed,
            &mut self.key_scroll_speed,
            &mut self.master_volume,
            &mut self.music_volume,
            &mut self.voice_volume,
            &mut self.sfx_volume,
            &mut self.brightness_gamma,
            &mut self.color_contrast,
            &mut self.color_saturation,
        ] {
            *value = round(*value);
        }
        *self = self.clone().clamped();
    }

    /// Text shown in the row's value box.
    pub fn value_text(&self, row: OptionsRow) -> String {
        let on_off = |b: bool| if b { "On" } else { "Off" }.to_string();
        let percent = |v: f32| format!("{:.0}%", v * 100.0);
        match row {
            OptionsRow::UniquePlayerColors => on_off(self.unique_player_colors),
            OptionsRow::XpKickers => on_off(self.xp_kickers),
            OptionsRow::ResourceWarnings => on_off(self.resource_warnings),
            OptionsRow::HudScale => self.hud_scale.label().to_string(),
            OptionsRow::MinimapSize => self.minimap_size.label().to_string(),
            OptionsRow::MinimapIconSize => percent(self.minimap_icon_size),
            OptionsRow::GraphicsQuality => self.graphics_quality.label().to_string(),
            OptionsRow::RenderScale => percent(self.render_scale),
            OptionsRow::Shadows => self.shadows().label().to_string(),
            OptionsRow::WeatherEffects => self.weather().label().to_string(),
            OptionsRow::SmokeAndFx => self.effects().label().to_string(),
            OptionsRow::FpsCap => self.fps_cap.label().to_string(),
            OptionsRow::MouseScrollSpeed => format!("{:.1}x", self.mouse_scroll_speed),
            OptionsRow::KeyScrollSpeed => format!("{:.1}x", self.key_scroll_speed),
            OptionsRow::MasterVolume => percent(self.master_volume),
            OptionsRow::MusicVolume => percent(self.music_volume),
            OptionsRow::VoiceVolume => percent(self.voice_volume),
            OptionsRow::SfxVolume => percent(self.sfx_volume),
            OptionsRow::Brightness => percent(self.brightness_gamma),
            OptionsRow::Contrast => percent(self.color_contrast),
            OptionsRow::Saturation => percent(self.color_saturation),
            OptionsRow::HudLayout => self.hud_layout.label().to_string(),
            OptionsRow::CameraFacing => if self.face_battlefield_camera {
                "Face Battlefield"
            } else {
                "Classic (North)"
            }
            .to_string(),
            OptionsRow::ExtendedCameraZoom => self.camera_zoom().label().to_string(),
            OptionsRow::AfkAiTakeover => match Self::clamp_afk_secs(self.afk_ai_takeover_secs) {
                0 => "Off (5m Ranked)".to_string(),
                secs => format!("{secs} s"),
            },
            OptionsRow::DistinctTacticalPings => if self.distinct_tactical_pings {
                "On (Typed)"
            } else {
                "Off (Classic)"
            }
            .to_string(),
            OptionsRow::AutoVault => on_off(self.auto_vault),
            OptionsRow::DisplayMode => self.display_mode.label().to_string(),
            OptionsRow::UiTheme => self.ui_theme.label().to_string(),
            OptionsRow::ClassAttackStance(class) => self.class_stance(class).label().to_string(),
            OptionsRow::AllowLiveSpectating => on_off(self.allow_live_spectating),
            OptionsRow::InMatchMusic => on_off(self.in_match_music),
            OptionsRow::ScreenShake => self.screen_shake.label().to_string(),
            OptionsRow::MinimapRotation => if self.minimap_turns { "Turns with Camera" } else { "North-up" }.to_string(),
            OptionsRow::RosterCardSize => if self.large_roster_cards { "Large" } else { "Normal" }.to_string(),
            OptionsRow::WeaponArcs => if self.weapon_arcs_always { "Always Show" } else { "Selected Only" }.to_string(),
            OptionsRow::AutoSecondMap => on_off(self.auto_second_map),
            OptionsRow::BattleLog => {
                if self.battle_log_open { "Open Scrollable List" } else { "Popup List" }.to_string()
            }
            OptionsRow::AutoReinforce => on_off(self.auto_reinforce_default),
            OptionsRow::AutoRepair => on_off(self.auto_repair_default),
            OptionsRow::SmartReverse => on_off(self.smart_short_reverse),
            OptionsRow::OfflineTacticalPause => on_off(self.offline_tactical_pause),
            OptionsRow::ExpandedTooltips => {
                if self.expanded_tooltips { "Expanded" } else { "Compact (Classic)" }.to_string()
            }
            OptionsRow::UnitBarPosition => self.unit_bar().label().to_string(),
            OptionsRow::TargetingLine => on_off(self.show_targeting_line),
            OptionsRow::AmbientOcclusion => match (self.ssao_enabled, self.graphics_quality) {
                (true, GraphicsQuality::High) => "On".to_string(),
                (true, _) => "High quality only".to_string(),
                (false, _) => "Off".to_string(),
            },
        }
    }
}

/// M75b (BUG-414): the attack stance `steps` away in [`AttackStance::ALL`]; `wrap` cycles past
/// either end.
pub fn step_attack_stance(stance: AttackStance, steps: i32, wrap: bool) -> AttackStance {
    step_choice(&AttackStance::ALL, stance, steps, wrap)
}

/// `$POZ2_OPTIONS_PATH` when set, else `options.json` in the POZ2 data folder
/// (`data_dir`: [`poz2_vfs::poz2_data_dir`], `~/.local/share/poz2` on Linux,
/// `%APPDATA%\poz2` on Windows).
pub fn options_path_from(
    env_override: Option<std::ffi::OsString>,
    data_dir: Option<std::ffi::OsString>,
) -> Option<PathBuf> {
    if let Some(path) = env_override.filter(|value| !value.is_empty()) {
        return Some(PathBuf::from(path));
    }
    let dir = data_dir.filter(|value| !value.is_empty())?;
    Some(PathBuf::from(dir).join("options.json"))
}

#[cfg(test)]
thread_local! {
    /// The `options.json` of one test, seen by the systems it runs on its own thread.
    pub(crate) static TEST_OPTIONS_PATH: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
}

/// Where the running client keeps `options.json`. Unit-test builds honour only
/// `$POZ2_OPTIONS_PATH`, so tests never touch the player's real options.
pub fn default_options_path() -> Option<PathBuf> {
    #[cfg(test)]
    if let Some(path) = TEST_OPTIONS_PATH.with_borrow(|path| path.clone()) {
        return Some(path);
    }
    if cfg!(test) {
        return options_path_from(std::env::var_os(OPTIONS_PATH_ENV), None);
    }
    options_path_from(std::env::var_os(OPTIONS_PATH_ENV), data_dir_os())
}

/// The Lobby's `Options` button: opens the shared Options modal (`crate::gui`).
#[derive(Component)]
pub struct OptionsOpenButton;

// ---------------------------------------------------------------------------
// Saved POZ2 replays (`*.pz2rec`, with legacy `*.oc2rec` read support)
// ---------------------------------------------------------------------------

/// Schema version written into each `.pz2rec`.
pub const REPLAY_FORMAT_VERSION: u32 = oc2rec::OC2REC_VERSION;
/// Autosaves kept on disk. The oldest beyond this is deleted; renamed replays never are.
pub const MAX_AUTOSAVE_REPLAYS: usize = 20;
/// File extension of a POZ2 replay.
pub const REPLAY_EXTENSION: &str = "pz2rec";
/// Legacy replay extension from v0.85.0 and earlier (still listed and loaded seamlessly).
pub const LEGACY_REPLAY_EXTENSION: &str = "oc2rec";
/// Environment override for the replay folder (tests and portable installs).
pub const REPLAYS_DIR_ENV: &str = "POZ2_REPLAYS_DIR";

/// A finished POZ2 match: the roster, the seed, and every command in tick order.
/// Replaying `commands` into a fresh [`poz2_sim::SimWorld`] built from `setup` on
/// `map_path` reproduces the match, since the sim is deterministic. M86: the shared
/// [`poz2_replay::oc2rec`] file, so the client, the tools and the tests read and write one
/// format, a crash never leaves half a file, and a damaged one still plays up to the damage.
pub type SavedReplay = oc2rec::Oc2Replay;

/// One seat's recorded loadout: `(player, retail commanders, retail bulletins)`.
pub type PlayerLoadout = oc2rec::PlayerLoadout;

/// One row of the Replays list. Read without the command stream.
#[derive(Debug, Clone, PartialEq)]
pub struct SavedReplayEntry {
    pub path: PathBuf,
    pub name: String,
    pub is_autosave: bool,
    pub timestamp_unix: u64,
    pub map_name: String,
    pub players: Vec<(TeamId, Faction)>,
    pub total_ticks: u64,
    /// The file is damaged; `total_ticks` is as far as it still plays.
    pub damaged: bool,
    pub map_path: String,
    /// The build that recorded it, empty when unknown.
    pub build: String,
    /// By seat; empty when unknown.
    pub player_names: Vec<String>,
    /// `None` for a match that was left, or when unknown.
    pub winner: Option<TeamId>,
    pub rules: poz2_sim::MatchRules,
    pub computer_players: Vec<PlayerId>,
    /// The seat of whoever recorded it.
    pub local_player_id: PlayerId,
}

impl SavedReplayEntry {
    /// Match length in whole seconds of game time.
    pub fn duration_secs(&self) -> u64 {
        self.total_ticks / u64::from(SIM_TICK_HZ.max(1))
    }

    /// `2v2`, or `3 v 1` for uneven teams.
    pub fn mode(&self) -> String {
        let side = |team: TeamId| self.players.iter().filter(|(t, _)| *t == team).count();
        let (one, two) = (side(0), side(1));
        if one == two { format!("{one}v{two}") } else { format!("{one} v {two}") }
    }

    /// The rules it was played by, in one line.
    pub fn rules_line(&self) -> String {
        match_rules_sheet::rules_line(&self.rules)
    }

    /// `[Auto]` for a rolling autosave, `[Saved]` for a renamed, protected replay, `[Cut]`
    /// for one whose end was lost.
    pub fn tag(&self) -> &'static str {
        if self.damaged {
            "[Cut]"
        } else if self.is_autosave {
            "[Auto]"
        } else {
            "[Saved]"
        }
    }
}

/// Fog-of-war perspective while watching a recorded match replay.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ReplayFowMode {
    /// Reveal the entire battlefield for all teams (observer / caster view).
    #[default]
    ObserverAll,
    /// Show Team 0's fog of war only.
    Team0,
    /// Show Team 1's fog of war only.
    Team1,
    /// M72: sit in this player's chair: their HUD, resources and squads, their team's fog.
    Player(PlayerId),
}

/// Live state for deterministic replay playback (shared between `main.rs` driver and `gui.rs` HUD).
#[derive(Resource, Debug, Clone)]
pub struct ReplayPlaybackState {
    pub active: bool,
    pub paused: bool,
    /// Playback speed multiplier: 1, 2, 4, or 8.
    pub speed: u8,
    pub fow_mode: ReplayFowMode,
    pub replay_name: String,
    pub map_name: String,
    pub total_ticks: u64,
    pub current_tick: u64,
    pub next_cmd_idx: usize,
    pub commands: Vec<(u64, PlayerId, SimCommand)>,
    /// Set by the replay HUD Exit button; consumed by `main.rs` to return to lobby.
    pub request_exit_to_lobby: bool,
    /// Tick to rewind or skip to, set by the HUD and the arrow keys; `main.rs` takes it
    /// each frame and seeks through its keyframe cache.
    pub seek_request: Option<u64>,
    /// Milestone 41: half-speed playback (`0.5x`). When set, [`Self::speed`] stays `1` so
    /// older readers play at 1x; [`Self::speed_multiplier`] gives `0.5`.
    pub half_speed: bool,
    /// Milestone 41: the timeline fraction the scrubber last sought to while the button is
    /// held, so a drag seeks again only when the pointer moves.
    pub scrub_fraction: Option<f32>,
    /// Milestone 41: "Resume Live From Here" was pressed at this tick. `main.rs` takes it
    /// with [`Self::take_resume_live_request`] and hands the world to the local player.
    pub resume_live_request: Option<u64>,
    /// The recorded scenario (`SavedReplay::map_path`), for a resume-live rebuild.
    pub map_path: String,
    /// The recorded roster and seed, for a resume-live rebuild.
    pub setup: Option<MatchSetup>,
    /// The seat the recording player held; resume-live hands control to this seat.
    pub local_player_id: PlayerId,
    /// Rules the recorded match ran under (standard unless `main.rs` sets them).
    pub rules: poz2_sim::MatchRules,
    /// M86: the seats a computer played, for a resume-live rebuild. Without them the rebuilt
    /// match waited for a computer's vote on every surrender it replayed.
    pub computer_players: Vec<PlayerId>,
    /// The build that recorded the match, empty when unknown.
    pub build: String,
    /// Display names by seat; empty when unknown.
    pub player_names: Vec<String>,
    /// The team that won the recorded match, when known.
    pub winner: Option<poz2_sim::TeamId>,
    /// The file was damaged, and this is what could be read of it.
    pub damaged: bool,
}

/// Playback speed steps of the Milestone 41 replay bar.
pub const REPLAY_SPEED_STEPS: [f32; 5] = [0.5, 1.0, 2.0, 4.0, 8.0];

/// "Resume Live From Here": the replay stopped at `tick`, and the local player takes over
/// `local_player_id` in a live match from that moment.
// `main.rs` takes this through `ReplayPlaybackState::take_resume_live_request` (M41 wiring).
#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct ResumeLiveRequest {
    pub tick: u64,
    pub local_player_id: PlayerId,
    pub map_path: String,
    pub setup: Option<MatchSetup>,
    pub rules: poz2_sim::MatchRules,
    /// The seats a computer played: they have no vote on a surrender.
    pub computer_players: Vec<PlayerId>,
    /// Every recorded command stamped before `tick` (what the live world already holds).
    pub commands: Vec<(u64, PlayerId, SimCommand)>,
}

#[allow(dead_code)] // Called by `main.rs` when it rebuilds the resumed world.
impl ResumeLiveRequest {
    /// Rebuild the world at [`Self::tick`] from scratch on `map` with `stats`
    /// ([`rebuild_at_tick`]), a clean live world for a player who wants a verified start
    /// rather than the playback's keyframe world.
    pub fn rebuild_world(
        &self,
        map: poz2_map::ScenarioMap,
        stats: poz2_sim::ArmyStatsDb,
    ) -> Result<poz2_sim::SimWorld, String> {
        let setup = self
            .setup
            .as_ref()
            .ok_or_else(|| "the replay carries no match setup".to_string())?;
        let mut start = poz2_sim::SimWorld::from_map_with_rules(map, stats, setup, &self.rules);
        start.set_computer_players(self.computer_players.iter().copied());
        rebuild_at_tick(start, &self.commands, self.tick)
    }
}

/// M86: play `commands` into `start` (the match at tick 0, CPU seats and loadouts set) and
/// return the world as it stands at `tick`, before that tick's own orders: what the viewer
/// of a replay stopped at `tick` sees.
pub fn rebuild_at_tick(
    start: poz2_sim::SimWorld,
    commands: &[oc2rec::RecordedCommand],
    tick: u64,
) -> Result<poz2_sim::SimWorld, String> {
    let end = commands.partition_point(|c| c.0 < tick);
    // It plays forward once, so it needs no checkpoints to come back to.
    let mut scrub = Scrubber::with_checkpoints(start, commands[..end].to_vec(), tick, u64::MAX, 2)
        .map_err(|e| e.to_string())?;
    let point = scrub.resume_at(tick);
    if point.tick != tick {
        return Err(format!("the match ended at tick {}, before tick {tick}", point.tick));
    }
    Ok(point.world)
}

impl Default for ReplayPlaybackState {
    fn default() -> Self {
        Self {
            active: false,
            paused: false,
            speed: 1,
            fow_mode: ReplayFowMode::ObserverAll,
            replay_name: String::new(),
            map_name: String::new(),
            total_ticks: 0,
            current_tick: 0,
            next_cmd_idx: 0,
            commands: Vec::new(),
            request_exit_to_lobby: false,
            seek_request: None,
            half_speed: false,
            scrub_fraction: None,
            resume_live_request: None,
            map_path: String::new(),
            setup: None,
            local_player_id: 0,
            rules: poz2_sim::MatchRules::default(),
            computer_players: Vec::new(),
            build: String::new(),
            player_names: Vec::new(),
            winner: None,
            damaged: false,
        }
    }
}

impl ReplayPlaybackState {
    /// Team and army of a recorded player.
    pub fn recorded_player(&self, player: PlayerId) -> Option<(u8, Faction)> {
        self.setup.as_ref()?.players.get(player as usize).copied()
    }

    /// Every POV of this replay in the order F7 walks them: the whole field, each team's fog,
    /// then each player.
    pub fn povs(&self) -> Vec<ReplayFowMode> {
        let players = self.setup.as_ref().map_or(0, |s| s.players.len()) as PlayerId;
        let wide = [ReplayFowMode::ObserverAll, ReplayFowMode::Team0, ReplayFowMode::Team1];
        wide.into_iter().chain((0..players).map(ReplayFowMode::Player)).collect()
    }

    /// Step to the next POV, or the previous one.
    pub fn cycle_pov(&mut self, back: bool) {
        let povs = self.povs();
        let at = povs.iter().position(|m| *m == self.fow_mode).unwrap_or(0);
        self.fow_mode = povs[(at + if back { povs.len() - 1 } else { 1 }) % povs.len()];
    }

    /// The team whose fog `mode` shows; `None` sees everything.
    pub fn pov_team(&self, mode: ReplayFowMode) -> Option<u8> {
        match mode {
            ReplayFowMode::ObserverAll => None,
            ReplayFowMode::Team0 => Some(0),
            ReplayFowMode::Team1 => Some(1),
            ReplayFowMode::Player(p) => self.recorded_player(p).map(|(team, _)| team),
        }
    }

    /// Button caption of a POV, players numbered from 1 as in the lobby: `P3 US`.
    pub fn pov_label(&self, mode: ReplayFowMode) -> String {
        match mode {
            ReplayFowMode::ObserverAll => "ALL VISION".to_string(),
            ReplayFowMode::Team0 => "TEAM 1 FOW".to_string(),
            ReplayFowMode::Team1 => "TEAM 2 FOW".to_string(),
            ReplayFowMode::Player(p) => {
                let army = self.recorded_player(p).map_or("", |(_, faction)| faction_badge(faction.code()));
                format!("P{} {army}", p + 1)
            }
        }
    }

    /// The player whose HUD the viewer sees: the POV's, else the one who recorded the match.
    pub fn viewed_player(&self) -> PlayerId {
        match self.fow_mode {
            ReplayFowMode::Player(p) => p,
            _ => self.local_player_id,
        }
    }

    pub fn start(&mut self, replay: SavedReplay) {
        self.active = true;
        self.paused = false;
        self.speed = 1;
        self.fow_mode = ReplayFowMode::ObserverAll;
        self.replay_name = replay.name;
        self.map_name = replay.map_name;
        self.total_ticks = replay.total_ticks;
        self.current_tick = 0;
        self.next_cmd_idx = 0;
        self.commands = replay.commands;
        self.request_exit_to_lobby = false;
        self.seek_request = None;
        self.half_speed = false;
        self.scrub_fraction = None;
        self.resume_live_request = None;
        self.map_path = replay.map_path;
        self.setup = Some(replay.setup.to_setup());
        self.local_player_id = replay.local_player_id;
        self.rules = replay.rules.sanitized();
        self.computer_players = replay.computer_players;
        self.build = replay.build;
        self.player_names = replay.player_names;
        self.winner = replay.winner;
        self.damaged = false;
    }

    /// Sim-time multiplier of playback: `0.5`, `1`, `2`, `4` or `8`. `main.rs` scales the
    /// frame's sim time by this.
    pub fn speed_multiplier(&self) -> f32 {
        if self.half_speed {
            0.5
        } else {
            f32::from(self.speed.clamp(1, 8))
        }
    }

    /// Set playback to the nearest [`REPLAY_SPEED_STEPS`] entry.
    pub fn set_speed_multiplier(&mut self, mult: f32) {
        let mult = if mult.is_finite() { mult } else { 1.0 };
        let step = REPLAY_SPEED_STEPS
            .into_iter()
            .min_by(|a, b| (a - mult).abs().total_cmp(&(b - mult).abs()))
            .unwrap_or(1.0);
        self.half_speed = step < 1.0;
        self.speed = if self.half_speed { 1 } else { step as u8 };
    }

    /// The scrubber is held at `fraction` of the timeline: seek there when it moved from
    /// the last scrub point (a press seeks at once; holding still does not seek again).
    pub fn scrub_to_fraction(&mut self, fraction: f32) -> bool {
        let f = if fraction.is_finite() { fraction.clamp(0.0, 1.0) } else { return false };
        let moved = self
            .scrub_fraction
            .is_none_or(|last| (last - f).abs() > 0.5 / (self.total_ticks.max(1) as f32));
        if moved {
            self.scrub_fraction = Some(f);
            self.request_seek_fraction(f);
        }
        moved
    }

    /// The scrubber was released.
    pub fn end_scrub(&mut self) {
        self.scrub_fraction = None;
    }

    /// "Resume Live From Here": pause playback where it stands and ask `main.rs` to hand
    /// the match to the local player from this tick. A seek still running counts: the
    /// resume lands where the seek lands.
    pub fn request_resume_live(&mut self) {
        if !self.active {
            return;
        }
        self.paused = true;
        self.resume_live_request = Some(self.seek_base_tick().min(self.total_ticks));
    }

    /// Take the pending resume-live hand-off once the playhead stands on its tick (no seek
    /// left). Playback stops (`active = false`); the world the replay built is live from
    /// here and [`ResumeLiveRequest::local_player_id`] commands it.
    pub fn take_resume_live_request(&mut self) -> Option<ResumeLiveRequest> {
        let tick = self.resume_live_request?;
        if self.seek_request.is_some() || self.current_tick != tick {
            if self.seek_request.is_none() {
                self.request_seek_to(tick);
            }
            return None;
        }
        let end = self.commands.partition_point(|(t, _, _)| *t < tick);
        let request = ResumeLiveRequest {
            tick,
            local_player_id: self.local_player_id,
            map_path: self.map_path.clone(),
            setup: self.setup.clone(),
            rules: self.rules.clone(),
            computer_players: self.computer_players.clone(),
            commands: self.commands[..end].to_vec(),
        };
        self.stop();
        Some(request)
    }

    /// The tick a new relative seek counts from: a seek still waiting, else the playhead.
    pub fn seek_base_tick(&self) -> u64 {
        self.seek_request.unwrap_or(self.current_tick)
    }

    /// Ask to jump to `tick`, clamped to `0..=total_ticks`.
    pub fn request_seek_to(&mut self, tick: u64) {
        self.seek_request = Some(tick.min(self.total_ticks));
    }

    /// Ask to jump `delta_secs` of game time back (negative) or forward from
    /// [`Self::seek_base_tick`], clamped to the match.
    pub fn request_seek_by_secs(&mut self, delta_secs: i64) {
        let delta = delta_secs.unsigned_abs().saturating_mul(u64::from(SIM_TICK_HZ));
        let base = self.seek_base_tick();
        let target = if delta_secs < 0 {
            base.saturating_sub(delta)
        } else {
            base.saturating_add(delta)
        };
        self.request_seek_to(target);
    }

    /// Ask to jump to `fraction` (0 = start, 1 = end) of the match, as a timeline click.
    pub fn request_seek_fraction(&mut self, fraction: f32) {
        let f = if fraction.is_finite() {
            fraction.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let tick = (f64::from(f) * self.total_ticks as f64).round() as u64;
        self.request_seek_to(tick);
    }

    pub fn stop(&mut self) {
        *self = Self::default();
    }

    pub fn progress_fraction(&self) -> f32 {
        if self.total_ticks == 0 {
            0.0
        } else {
            (self.current_tick as f32 / self.total_ticks as f32).clamp(0.0, 1.0)
        }
    }
}

/// The header fields of an `.oc2rec`; serde skips the command stream.
#[derive(Deserialize)]
struct SavedReplayHeader {
    #[serde(default)]
    version: u32,
    #[serde(default)]
    name: String,
    #[serde(default)]
    is_autosave: bool,
    #[serde(default)]
    timestamp_unix: u64,
    #[serde(default)]
    map_name: String,
    #[serde(default)]
    map_path: String,
    setup: oc2rec::ReplaySetup,
    #[serde(default)]
    total_ticks: u64,
    #[serde(default)]
    build: String,
    #[serde(default)]
    player_names: Vec<String>,
    #[serde(default)]
    winner: Option<TeamId>,
    #[serde(default)]
    rules: poz2_sim::MatchRules,
    #[serde(default)]
    computer_players: Vec<PlayerId>,
    #[serde(default)]
    local_player_id: PlayerId,
}

impl From<SavedReplay> for SavedReplayHeader {
    fn from(r: SavedReplay) -> Self {
        Self {
            version: r.version,
            name: r.name,
            is_autosave: r.is_autosave,
            timestamp_unix: r.timestamp_unix,
            map_name: r.map_name,
            map_path: r.map_path,
            setup: r.setup,
            total_ticks: r.total_ticks,
            build: r.build,
            player_names: r.player_names,
            winner: r.winner,
            rules: r.rules,
            computer_players: r.computer_players,
            local_player_id: r.local_player_id,
        }
    }
}

/// `$POZ2_REPLAYS_DIR` when set, else `replays` in the POZ2 data folder
/// (`data_dir`: [`poz2_vfs::poz2_data_dir`], `~/.local/share/poz2` on Linux,
/// `%APPDATA%\poz2` on Windows).
pub fn replays_dir_from(
    env_override: Option<std::ffi::OsString>,
    data_dir: Option<std::ffi::OsString>,
) -> Option<PathBuf> {
    if let Some(path) = env_override.filter(|value| !value.is_empty()) {
        return Some(PathBuf::from(path));
    }
    let dir = data_dir.filter(|value| !value.is_empty())?;
    Some(PathBuf::from(dir).join("replays"))
}

/// Where the running client keeps replays. Unit-test builds return `None`.
pub fn default_replays_dir() -> Option<PathBuf> {
    if cfg!(test) {
        return None;
    }
    replays_dir_from(std::env::var_os(REPLAYS_DIR_ENV), data_dir_os())
}

fn replays_dir_or_err() -> anyhow::Result<PathBuf> {
    default_replays_dir().ok_or_else(|| anyhow::anyhow!("no replay folder: no POZ2 data folder (HOME / APPDATA unset)"))
}

/// Seconds since the Unix epoch, for a new replay's `timestamp_unix`.
#[allow(dead_code)] // `main.rs` stamps recorded matches in Milestone 20.
pub fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .unwrap_or(0)
}

/// Write `replay` as a rolling autosave and prune autosaves beyond
/// [`MAX_AUTOSAVE_REPLAYS`]. Renamed replays are never touched.
#[allow(dead_code)] // `main.rs` records matches in Milestone 20.
pub fn save_autosave_replay(replay: &SavedReplay) -> anyhow::Result<PathBuf> {
    save_autosave_replay_in(&replays_dir_or_err()?, replay)
}

/// [`save_autosave_replay`] into `dir`.
pub fn save_autosave_replay_in(dir: &Path, replay: &SavedReplay) -> anyhow::Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let mut replay = replay.clone();
    replay.version = REPLAY_FORMAT_VERSION;
    replay.is_autosave = true;
    if replay.name.trim().is_empty() {
        replay.name = format!("Autosave - {}", replay.map_name);
    }
    let stem = format!("autosave_{}", replay.timestamp_unix);
    let path = unique_replay_path(dir, &stem, None);
    replay.write(&path)?;
    prune_autosaves_in(dir, MAX_AUTOSAVE_REPLAYS)?;
    Ok(path)
}

/// Delete the oldest autosaves until at most `keep` remain. Returns the removed paths.
pub fn prune_autosaves_in(dir: &Path, keep: usize) -> anyhow::Result<Vec<PathBuf>> {
    let mut autosaves: Vec<SavedReplayEntry> = list_saved_replays_in(dir)
        .into_iter()
        .filter(|entry| entry.is_autosave)
        .collect();
    // Oldest first: by timestamp, then file name so equal timestamps stay ordered.
    autosaves.sort_by(|a, b| {
        a.timestamp_unix
            .cmp(&b.timestamp_unix)
            .then_with(|| a.path.cmp(&b.path))
    });
    let excess = autosaves.len().saturating_sub(keep);
    let mut removed = Vec::new();
    for entry in autosaves.into_iter().take(excess) {
        std::fs::remove_file(&entry.path)?;
        removed.push(entry.path);
    }
    Ok(removed)
}

/// Give the replay at `path` a custom name. It stops being an autosave, so pruning
/// never deletes it, and moves to `<name>.oc2rec` beside the original.
pub fn rename_saved_replay(path: &Path, new_name: &str) -> anyhow::Result<PathBuf> {
    let name = clean_name(new_name);
    if name.is_empty() {
        anyhow::bail!("a replay name cannot be blank");
    }
    let mut replay = load_saved_replay(path)?;
    replay.name = name.clone();
    replay.is_autosave = false;
    let dir = path.parent().unwrap_or_else(|| Path::new("."));
    let target = unique_replay_path(dir, &file_stem_for(&name), Some(path));
    replay.write(&target)?;
    if target != path {
        std::fs::remove_file(path)?;
    }
    Ok(target)
}

/// Every replay in the replay folder, newest first.
#[allow(dead_code)] // The lobby lists its own `replays_dir`; kept for `main.rs` and tools.
pub fn list_saved_replays() -> Vec<SavedReplayEntry> {
    default_replays_dir()
        .map(|dir| list_saved_replays_in(&dir))
        .unwrap_or_default()
}

/// Every readable `.pz2rec` (and legacy `.oc2rec`) in `dir`, newest first. A damaged file
/// is listed with the part that still plays; one with nothing left, or from a newer build,
/// is skipped.
pub fn list_saved_replays_in(dir: &Path) -> Vec<SavedReplayEntry> {
    let Ok(read) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut rows: Vec<SavedReplayEntry> = read
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| {
            path.extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| {
                    ext.eq_ignore_ascii_case(REPLAY_EXTENSION)
                        || ext.eq_ignore_ascii_case(LEGACY_REPLAY_EXTENSION)
                })
        })
        .filter_map(|path| {
            let bytes = std::fs::read(&path).ok()?;
            let (header, damaged) = match serde_json::from_slice::<SavedReplayHeader>(&bytes) {
                Ok(header) => (header, false),
                Err(_) => (SavedReplayHeader::from(oc2rec::recover(&bytes).ok()?.0), true),
            };
            if header.version > REPLAY_FORMAT_VERSION {
                return None;
            }
            let map_name = if header.map_name.is_empty() {
                header.map_path.clone()
            } else {
                header.map_name
            };
            Some(SavedReplayEntry {
                path,
                name: header.name,
                is_autosave: header.is_autosave,
                timestamp_unix: header.timestamp_unix,
                map_name,
                players: header.setup.players,
                total_ticks: header.total_ticks,
                damaged,
                map_path: header.map_path,
                build: header.build,
                player_names: header.player_names,
                winner: header.winner,
                rules: header.rules,
                computer_players: header.computer_players,
                local_player_id: header.local_player_id,
            })
        })
        .collect();
    rows.sort_by(|a, b| {
        b.timestamp_unix
            .cmp(&a.timestamp_unix)
            .then_with(|| b.path.cmp(&a.path))
    });
    rows
}

/// Read one replay with its command stream, salvaging a damaged one.
pub fn load_saved_replay(path: &Path) -> anyhow::Result<SavedReplay> {
    Ok(SavedReplay::read_or_recover(path)?.0)
}

/// What the viewer should know before a replay plays: its end is lost, or another build
/// recorded it, whose rules may have played the same orders differently.
fn replay_caution(replay: &SavedReplay, recovery: Option<&oc2rec::Recovery>, build: &str) -> Option<String> {
    let clock = |ticks: u64| {
        let secs = ticks / u64::from(SIM_TICK_HZ.max(1));
        format!("{}:{:02}", secs / 60, secs % 60)
    };
    if let Some(lost) = recovery {
        let of = lost.recorded_ticks.map(|t| format!(" of {}", clock(t))).unwrap_or_default();
        return Some(format!("the file is damaged; {}{of} can be watched", clock(replay.total_ticks)));
    }
    (!replay.build.is_empty() && !poz2_version::builds_match(&replay.build, build)).then(|| {
        format!("recorded by build {}, so it may play out differently", poz2_version::display_wire(&replay.build))
    })
}

/// Remove a replay file.
pub fn delete_saved_replay(path: &Path) -> anyhow::Result<()> {
    std::fs::remove_file(path)?;
    Ok(())
}

/// `My Game (1)` becomes `My_Game_1`. Never empty, never a path.
fn file_stem_for(name: &str) -> String {
    let mut stem = String::new();
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
            stem.push(ch);
        } else if (ch.is_whitespace() || ch == '.') && !stem.ends_with('_') {
            stem.push('_');
        }
    }
    let stem = stem.trim_matches('_').to_string();
    // `autosave_*` is the autosave naming; keep custom names out of it.
    let stem = if stem.is_empty() {
        "replay".to_string()
    } else if stem.to_ascii_lowercase().starts_with("autosave") {
        format!("saved_{stem}")
    } else {
        stem
    };
    stem.chars().take(48).collect()
}

/// `dir/<stem>.oc2rec`, or `<stem>_2`, `<stem>_3`... when taken. `allow` may be reused.
fn unique_replay_path(dir: &Path, stem: &str, allow: Option<&Path>) -> PathBuf {
    let mut candidate = dir.join(format!("{stem}.{REPLAY_EXTENSION}"));
    let mut n = 2;
    while candidate.exists() && Some(candidate.as_path()) != allow {
        candidate = dir.join(format!("{stem}_{n}.{REPLAY_EXTENSION}"));
        n += 1;
    }
    candidate
}

// ---------------------------------------------------------------------------
// AI generals
// ---------------------------------------------------------------------------

/// The curated generals of every army ([`ai_personas`]), as the dropdown lists them.
/// Community players' openings are not offered, so none of their names appear here.
fn load_lobby_archetypes() -> Vec<AiArchetype> {
    ai_personas::all_personas()
        .map(|general| AiArchetype {
            id: general.id.to_string(),
            player_name: general.name.to_string(),
            faction: general.faction,
            games: 0,
            steps: Vec::new(),
            commander: Some(general.commander),
            bulletins: Vec::new(),
        })
        .collect()
}

/// The general every computer seat of `lobby` plays as once the match starts, random picks
/// drawn. The host and its guests draw the same ones: they share the seats and the seed.
fn launch_generals(state: &LobbyState, lobby: &MatchLobbyConfig) -> BTreeMap<u8, String> {
    let seats: Vec<(u8, Faction, &str)> = lobby
        .slots
        .iter()
        .filter(|seat| seat_is_ai(&seat.controller))
        .filter_map(|seat| {
            Some((seat.player_id, Faction::from_code(&seat.faction_code)?, state.seat_general_id(seat)?))
        })
        .collect();
    ai_personas::resolve_seats(&seats, lobby.seed)
        .into_iter()
        .map(|(player_id, general)| (player_id, general.id.to_string()))
        .collect()
}

// ---------------------------------------------------------------------------
// Official-rotation map browser
// ---------------------------------------------------------------------------

/// Path or name fragments of community, mod, test and gimmick layouts.
const COMMUNITY_MAP_MARKERS: &[&str] = &[
    "/community/",
    "deathmatch",
    "archipelago",
    "testrange",
    "ai_battle",
    "aibattle",
    "tree_test",
];

/// `true` for a Relic multiplayer map, `false` for community uploads and test layouts.
pub fn is_official_rotation_map(entry: &MapCatalogEntry) -> bool {
    let path = entry.scenario_path.to_ascii_lowercase();
    let name = entry.display_name.to_ascii_lowercase();
    !COMMUNITY_MAP_MARKERS
        .iter()
        .any(|marker| path.contains(marker) || name.contains(marker))
}

/// Menu, map browser, slot list, and the live socket.
#[derive(Resource)]
pub struct LobbyState {
    /// Open when the app was started with `--menu`, and whenever no match is on screen. Only
    /// leaving the match (Quit Match, the scorecard's exit) opens it over one.
    pub open: bool,
    pub catalog: Vec<MapCatalogEntry>,
    /// `None` is every player count. Otherwise `2`, `4`, `6`, or `8`.
    pub filter_players: Option<u32>,
    /// `None` is every climate. `Some(false)` is summer, `Some(true)` is winter.
    pub filter_winter: Option<bool>,
    /// Zero-based page. Each page shows [`PAGE_SIZE`] maps.
    pub page: usize,
    pub selected_map_path: String,
    pub lobby: MatchLobbyConfig,
    pub host_bind_addr: String,
    pub join_addr: String,
    /// When set, typed characters, Backspace, and Enter edit [`Self::join_addr`].
    pub editing_join_addr: bool,
    pub player_name: String,
    pub saved_rejoin: Option<SavedRejoinInfo>,
    pub status_text: String,
    pub net: NetMode,
    pub pending_launch: Option<LaunchMatchRequest>,
    /// Legacy sim commanders, kept in step with [`Self::local_retail_commanders`].
    pub local_commanders: [CommanderId; 3],
    /// Retail commanders (`server_id`) equipped by the local human: any three of the
    /// army's commanders. Defaults to that army's base trio.
    pub local_retail_commanders: [u32; 3],
    /// Legacy sim bulletins. Kept for the launch request; the lobby stores `None` here
    /// and puts the equipped rows in [`Self::local_retail_bulletins`].
    pub local_bulletins: [Option<IntelBulletinId>; 3],
    /// Retail bulletin `server_id`s equipped by the local human. A `None` slot is empty
    /// because the player cleared it, or because this faction has no further equippable row.
    pub local_retail_bulletins: [Option<u32>; 3],
    /// Map highlighted in the Select Map modal. Accept copies it onto the match.
    pub draft_map_path: String,
    pub map_modal_open: bool,
    /// Native folders and retail `.sga` packs discovered for this process.
    /// Empty until [`Self::with_mod_registry`] replaces it. Disabled records stay listed.
    pub mod_registry: poz2_vfs::ModRegistry,
    /// `poz2-mod.toml` packs and the load order in play.
    pub native_mods: crate::mod_manager::ModManager,
    /// What this game's own unit stats hash to
    /// ([`content_hash`](poz2_sim::ArmyStatsDb::content_hash)), before those packs. Empty
    /// until it is known. The lobby's own `stats_hash` is the host's.
    pub stats_hash: String,
    /// The enabled mods [`Self::stats_hash`] was worked out for; `None` when nobody keeps it
    /// up to date (tests).
    pub stats_hash_mods: Option<Vec<String>>,
    pub mods_modal_open: bool,
    pub loadout_open: bool,
    /// Seat whose army picker is open. A faction button opens it; picking an army or
    /// Cancel closes it.
    pub faction_picker_slot: Option<u8>,
    /// `0` is the commander grid, `1` is the intel-bulletin grid.
    pub loadout_tab: u8,
    /// Kept so older UI state still reads. Commanders and bulletins share one scrolling page, so this stays 0.
    pub loadout_page: usize,
    /// Picker card whose right-click slot menu is open.
    loadout_context: Option<u8>,
    /// AI seat whose personality dropdown is open.
    archetype_menu_slot: Option<u8>,
    /// The loadout list jumps back to the top on the next frame.
    loadout_scroll_reset: bool,
    /// The drag, the last click and the scrolling of the open picker.
    loadout_picker: loadout_slots::LoadoutPicker,
    /// Top-bar slot the next grid click writes. `0..3` commanders, `3..6` bulletins.
    pub loadout_focus: u8,
    /// Seconds the brass-bullet loading overlay has been up. The overlay lasts [`LOADING_SECS`].
    pub loading_timer: f32,
    /// `(map title, 0..1 progress)` while a launch is presenting, including the finished frame.
    pub loading_progress: Option<(String, f32)>,
    /// The loading overlay is on screen while this is set.
    pub loading_visible: bool,
    /// The match is being read ([`crate::match_loading`]): the loading screen stays up and names
    /// this step.
    pub(crate) loading_held: Option<crate::match_loading::LoadStep>,
    /// How full the belt was when the match had been read.
    pub(crate) loading_floor: f32,
    /// Cache key for [`Self::minimap_image`], `"{scenario}\\n{minimap path}"`.
    pub minimap_source: String,
    pub minimap_image: Handle<Image>,
    /// Cache key for the map modal's highlighted scenario.
    pub draft_minimap_source: String,
    pub draft_minimap_image: Handle<Image>,
    /// BUG-298: who plays the match being loaded, when the lobby's own seats are not it.
    pub loading_match: Option<LoadingMatch>,
    /// Shared full-screen painting for [`LobbyRoot`] and [`MapLoadingOverlay`].
    pub backdrop_image: Handle<Image>,
    /// Set after the VFS backdrop load has been attempted.
    pub backdrop_ready: bool,
    /// General's id (or [`RANDOM_GENERAL_ID`]) per seat `player_id`. A missing id is Standard AI.
    pub seat_archetypes: BTreeMap<u8, String>,
    /// Milestone 45b: a hover hint shown on the status line in place of
    /// [`Self::status_text`] while the pointer rests on a control that has one.
    pub hover_hint: Option<&'static str>,
    /// The generals the playstyle button offers for each army.
    pub archetype_catalog: Vec<AiArchetype>,
    /// Saved loadout profiles and the camera preference, from `profiles.json`.
    pub profiles: UserProfileStore,
    /// Where [`Self::profiles`] is written. `None` keeps it in memory (unit tests).
    profile_path: Option<PathBuf>,
    /// What the file holds of [`Self::profiles`] while the Options window is open.
    profile_before: Option<profile_setup::ProfileBefore>,
    /// Army whose loadout is in the `local_retail_*` slots. A different army on the
    /// local seat loads that army's saved loadout.
    loadout_faction: Option<Faction>,
    /// Name field being typed into (a new profile or a replay rename).
    text_edit: Option<TextEditTarget>,
    /// Characters typed into [`Self::text_edit`].
    text_buffer: String,
    /// The old name in [`Self::text_buffer`] is selected: the first letter typed replaces it.
    text_selected: bool,
    /// Show community, mod and test maps in the map browser as well as the official ones.
    pub show_community_maps: bool,
    /// Show only maps in the official automatch lineup (`MapCatalogEntry::is_automatch`).
    /// Composes with the size and climate filters.
    pub show_automatch_maps: bool,
    /// Keep [`MatchLobbyConfig::seed`] for the next offline launch (a deterministic test
    /// or tool run). Off, every launch rolls a fresh seed like retail; replays still
    /// record the seed that was played.
    pub fixed_seed: bool,
    /// The map list scrolls to this offset on the next frame.
    map_scroll_target: Option<f32>,
    pub replays_modal_open: bool,
    /// Replay folder. `None` lists nothing (unit tests).
    replays_dir: Option<PathBuf>,
    /// Rows of the Replays modal, newest first. Refreshed when it opens.
    replay_entries: Vec<SavedReplayEntry>,
    /// Highlighted row of [`Self::replay_entries`].
    replay_selected: Option<usize>,
    /// The replay the player chose to watch. `main.rs` takes it to start playback.
    #[allow(dead_code)] // Read by the Milestone 20 playback path in `main.rs`.
    pub pending_replay: Option<SavedReplay>,
    /// [`Self::pending_replay`] is what could be read of a damaged file.
    pub pending_replay_damaged: bool,
    /// The moment and seat being chosen in the Replays sheet to play on from.
    pub takeover: Option<Takeover>,
    /// [`Self::pending_replay`] is not to be watched but played on from here.
    pub pending_takeover: Option<Takeover>,
    /// Milestone 41: the Ranked Rotation Team & Map Draft and dedicated-server panel.
    pub ranked: RankedDraftPanel,
    /// Milestone 41: a dedicated `poz2-server` session to open (connect or self-host).
    /// `main.rs` takes it with [`LobbyState::take_server_session_request`].
    pub pending_server_session: Option<ServerSessionRequest>,
    /// The player is asked whether they really mean to leave the match they were matched for.
    pub(crate) leave_prompt: Option<leave_prompt::LeavePrompt>,
    /// Milestone 47d: the digits typed into the custom transfer-tax field, while it is open.
    pub tax_edit: Option<String>,
    /// Milestone 47d: start markers of the map the Team Pick picker shows.
    pub start_spots: Option<StartSpotLayout>,
    /// Milestone 47d: offline Team Pick claims, `(lobby player_id, start index on that
    /// player's side)`. A session keeps its picks in [`Self::session_start_picks`].
    pub team_start_picks: Vec<(u8, usize)>,
    /// Milestone 47d: the local seat's team picks inside a dedicated-server session, set by
    /// `main.rs`'s `SessionPeerBridge` from `NetMsg::TeamStartPicks` (own team only).
    pub session_start_picks: Option<SessionStartPicks>,
    /// Milestone 47d: a start spot to claim through `NetMsg::ClaimStartSpot`; `main.rs`
    /// takes it with [`LobbyState::take_start_claim`].
    pub pending_start_claim: Option<usize>,
    /// BUG-016: the local seat in a session's running draft, set by `main.rs` from the
    /// session lobby ([`LobbyState::sync_session_draft`]). While set, the Captains
    /// Draft window shows the session's draft and its buttons send [`poz2_net::NetMsg::Draft`].
    pub session_draft: Option<SessionDraftSeat>,
    /// BUG-016: draft actions waiting to go to the session host; `main.rs` takes them with
    /// [`LobbyState::take_session_draft_actions`].
    pub pending_session_draft: Vec<poz2_net::DraftAction>,
    /// Milestone 65: the dedicated-server session's build check, which `main.rs` refreshes
    /// every frame from the session lobby. `None` outside a session (the LAN lobby is
    /// checked from [`Self::lobby`]'s seats instead).
    pub session_build_check: Option<poz2_version::LobbyBuildCheck>,
    /// Milestone 81: where the lobby keeps its last setup (`last_lobby.json`, see
    /// [`last_setup`]). `None` keeps it in memory only (unit tests, capture runs).
    pub last_lobby_path: Option<PathBuf>,
    /// Milestone 81: the setup last read from or written to [`Self::last_lobby_path`];
    /// the file is rewritten when the lobby stops matching it.
    pub last_lobby_saved: Option<SavedLobbySetup>,
    /// The seat (`player_id`) of the player at this machine while it hosts: seats move, so
    /// neither the first place nor the first player is theirs for certain.
    host_seat: Option<u8>,
    /// When the hosting player last pressed Start with other people in the lobby.
    start_pressed_at: Option<Instant>,
    /// The loadout the lobby was last told ([`seats::tell_loadout`]).
    loadout_told: Option<seats::ToldLoadout>,
    /// Why the last LAN or room-code join came to nothing, for whoever started it to show.
    pub(crate) join_refusal: Option<String>,
    /// The room on a server where the host of this lobby went on with the match
    /// ([`ServerMsg::MovedToServer`]); [`host_mode::drive_host_switch`] takes the player there.
    pub(crate) host_moved_to: Option<poz2_net::ServerRoomCode>,
    /// The ticket of the online room this client joined through: what *Rejoin* dials again.
    pub(crate) joined_room: Option<String>,
    /// A saved room code *Rejoin* wants dialled: the tunnel is [`online`]'s business.
    pub(crate) pending_room_rejoin: Option<SavedRejoinInfo>,
    /// The local seat's own army while an online match borrows the seat for another
    /// ([`session_room::field_army`]).
    army_before_online: Option<String>,
    /// The `poz2-server` session this lobby is the room of, while it gathers its players.
    pub(crate) session_view: Option<session_view::SessionView>,
    /// The Match Rules sheet is open.
    pub(crate) rules_open: bool,
    /// Offline matches start with the fog of war lifted.
    pub(crate) reveal_map: bool,
    /// Who may watch the matches hosted from here on a server.
    pub(crate) watch_policy: poz2_net::SpectatorPolicy,
    /// An offline match that nobody has won stands still behind the menu
    /// ([`crate::menu_scene`]).
    pub(crate) match_behind: bool,
    /// This installation's player key. `None` when the data folder cannot keep one, and in unit
    /// tests.
    pub identity: Option<std::sync::Arc<poz2_net::PlayerIdentity>>,
}

/// BUG-016: who the local player is in a session's draft.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SessionDraftSeat {
    /// The local seat, when it is one of the drafted players (`None` while spectating).
    pub me: Option<PlayerId>,
    /// The local seat is the session's lobby host (swaps).
    pub lobby_host: bool,
}

/// Milestone 47d: the start markers of one map, split into the two sides the sim seats
/// teams on ([`poz2_map::team_start_groups`]), in centred world metres.
#[derive(Debug, Clone, PartialEq)]
pub struct StartSpotLayout {
    /// The scenario these markers belong to (catalog path).
    pub map_path: String,
    pub sides: [Vec<(f32, f32)>; 2],
    pub width: f32,
    pub height: f32,
    /// Where the playable rect lies on the lobby's picture of the map, `[u, v, width, height]`
    /// as parts of the picture: all of it, but for a few long maps on a square sheet.
    pub on_picture: [f32; 4],
}

impl StartSpotLayout {
    /// Read the markers from `<scenario>.info` (cheap: no `.sgb` parse).
    pub fn load(vfs: &poz2_vfs::Vfs, map_path: &str) -> Option<Self> {
        let base = map_path.strip_suffix(".sgb").unwrap_or(map_path);
        let bytes = vfs.read(&format!("{base}.info")).ok()?;
        let info = poz2_map::parse_info_lua(&String::from_utf8_lossy(&bytes));
        let (width, height) = (info.playable_width.max(1.0), info.playable_height.max(1.0));
        // Width and height stand in bytes 12 to 15 of a TGA.
        let on_picture = vfs.read(&format!("{base}_mm.tga")).ok().and_then(|tga| {
            let side = |at: usize| Some(usize::from(u16::from_le_bytes([*tga.get(at)?, *tga.get(at + 1)?])));
            crate::minimap::playable_on_picture(base, (side(12)?, side(14)?), (width, height))
        });
        Some(Self {
            map_path: map_path.to_string(),
            sides: poz2_map::team_start_groups(&info.points),
            width,
            height,
            on_picture: on_picture.unwrap_or(WHOLE_PICTURE),
        })
    }

    /// Where start `index` of `side` sits on the minimap: `(u, v)` in `0..1`, `v = 0` at
    /// the top (engine `-Z`), the same orientation as the in-game minimap.
    pub fn uv(&self, side: u8, index: usize) -> Option<(f32, f32)> {
        let &(x, z) = self.sides.get(usize::from(side.min(1)))?.get(index)?;
        let [u0, v0, across, down] = self.on_picture;
        Some((
            (u0 + (x / self.width + 0.5) * across).clamp(0.0, 1.0),
            (v0 + (z / self.height + 0.5) * down).clamp(0.0, 1.0),
        ))
    }
}

/// [`StartSpotLayout::on_picture`] of a picture that shows the playable rect and nothing else.
const WHOLE_PICTURE: [f32; 4] = [0.0, 0.0, 1.0, 1.0];

/// Milestone 47d: what a dedicated-server session told this seat about Team Pick starts.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SessionStartPicks {
    /// The local seat.
    pub me: PlayerId,
    /// The side of the map the local team starts on (the team, flipped when the session
    /// swapped sides).
    pub side: u8,
    /// Catalog path of the session's map, once it is known.
    pub map_path: Option<String>,
    /// The local team's picks, `(seat, start index)`. The enemy's never arrive.
    pub picks: Vec<(PlayerId, usize)>,
    /// Seat names of the local team, for the marker labels.
    pub names: Vec<(PlayerId, String)>,
    /// The session's own rules let its teams pick their starts.
    pub rule: bool,
}

/// Most start markers one side of a map has (4v4).
pub const MAX_START_SPOTS: u8 = 4;

/// Milestone 47d: map the offline Team Pick claims (lobby `player_id`s) onto sim players
/// for [`poz2_sim::MatchRules::team_start_assignments`]. `seat_ids[sim_pid]` is the lobby
/// seat behind each sim player, as the launch compacts them.
pub fn team_start_assignments_for(seat_ids: &[u8], picks: &[(u8, usize)]) -> Vec<(PlayerId, usize)> {
    picks
        .iter()
        .filter_map(|&(seat, spot)| {
            let pid = seat_ids.iter().position(|&s| s == seat)?;
            Some((pid as PlayerId, spot))
        })
        .collect()
}

/// Which name field the lobby keyboard is typing into.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TextEditTarget {
    /// Name for "Save Profile As".
    ProfileName,
    /// New name for the highlighted replay.
    ReplayName,
    /// PT-39: the name other players see.
    Player,
}

impl LobbyState {
    /// Milestone 45b: the skill level of every tactical CPU seat in `lobby`, keyed by seat
    /// `player_id`, for [`LaunchMatchRequest::ai_levels`].
    pub fn ai_levels_for(&self, lobby: &MatchLobbyConfig) -> BTreeMap<u8, u8> {
        lobby
            .slots
            .iter()
            .filter(|seat| seat.controller == SlotController::TacticalAi)
            .map(|seat| (seat.player_id, self.seat_ai_level_shown(seat)))
            .collect()
    }

    /// A menu is over the battlefield, or the match that comes next is still being read: what
    /// stands there is the match before it.
    pub(crate) fn hides_the_battlefield(&self) -> bool {
        self.open || self.loading_held.is_some()
    }

    /// A menu is open and there is no match to go back to from it: nothing of the battlefield is
    /// needed until the next one is read.
    pub(crate) fn leaves_no_match(&self) -> bool {
        self.open && !self.match_behind && matches!(self.net, NetMode::Offline)
    }

    /// The name of the map at `path`; the path itself for one the catalog lacks.
    pub(crate) fn map_title_of(&self, path: &str) -> String {
        match catalog_entry(self, path) {
            Some(entry) => parchment_map_name(entry),
            None if path.is_empty() => "No map selected".to_string(),
            None => path.to_string(),
        }
    }

    /// Somebody else set the computers' seats up: a LAN host, or the server of the session this
    /// client is loading or playing.
    fn hosted_elsewhere(&self) -> bool {
        let session = || !self.open && self.loading_match.as_ref().is_some_and(|m| m.session);
        matches!(self.net, NetMode::Client { .. }) || self.session_view.is_some() || session()
    }

    /// BUG-028: the skill level of CPU seat `seat`: a client shows the level the host sent
    /// in the lobby ([`LobbySlot::ai_level`]); the host and offline play read their own
    /// `profiles.json`.
    pub fn seat_ai_level_shown(&self, seat: &LobbySlot) -> u8 {
        if self.hosted_elsewhere() {
            AiLevel::new(seat.ai_level).get()
        } else {
            self.profiles.seat_ai_level(seat.player_id)
        }
    }

    /// BUG-028: copy the saved CPU skill levels onto the lobby's CPU seats and, when
    /// hosting a LAN game, onto the `NetHost` lobby every client sees.
    pub fn sync_seat_ai_levels(&mut self) {
        if self.hosted_elsewhere() {
            return;
        }
        for idx in 0..self.lobby.slots.len() {
            let seat = &self.lobby.slots[idx];
            if seat.controller != SlotController::TacticalAi {
                continue;
            }
            let level = self.profiles.seat_ai_level(seat.player_id);
            if seat.ai_level == level {
                continue;
            }
            self.lobby.slots[idx].ai_level = level;
            if let NetMode::Host(host) = &self.net {
                host.set_ai_level(idx, level);
            }
        }
    }

    /// The general picked for the computer in `seat` (an [`ai_personas`] id): the host's pick
    /// ([`LobbySlot::ai_persona`]) on a guest, this player's own anywhere else.
    fn seat_general_id<'a>(&'a self, seat: &'a LobbySlot) -> Option<&'a str> {
        if self.hosted_elsewhere() {
            Some(seat.ai_persona.as_str()).filter(|id| !id.is_empty())
        } else {
            self.seat_archetypes.get(&seat.player_id).map(String::as_str)
        }
    }

    /// BUG-726: copy the picked generals onto the lobby's CPU seats and, when hosting a LAN
    /// game, onto the `NetHost` lobby every guest sees.
    pub fn sync_seat_personas(&mut self) {
        if self.hosted_elsewhere() {
            return;
        }
        for (idx, seat) in self.lobby.slots.iter_mut().enumerate() {
            let picked = self
                .seat_archetypes
                .get(&seat.player_id)
                .filter(|_| seat.controller == SlotController::TacticalAi)
                .map_or("", String::as_str);
            if seat.ai_persona == picked {
                continue;
            }
            seat.ai_persona = picked.to_string();
            if let NetMode::Host(host) = &self.net {
                host.set_ai_persona(idx, picked);
            }
        }
    }

    /// Why this player cannot go online yet: a mod was just switched and its unit stats are
    /// still being read.
    pub fn stats_hash_pending(&self) -> Option<&'static str> {
        let known_for = self.stats_hash_mods.as_ref()?;
        (*known_for != self.enabled_mod_ids()).then_some(STATS_PENDING)
    }

    /// Why this machine may not play the LAN match it is in: its unit stats are no longer the
    /// ones the lobby was agreed on, because a mod was switched since.
    pub fn stats_drift(&self) -> Option<String> {
        if matches!(self.net, NetMode::Offline) {
            return None;
        }
        self.stats_hash_pending().map(str::to_string).or_else(|| {
            poz2_net::stats_conflict(&self.lobby.stats_hash, &self.stats_hash)
                .map(|_| "the mods you switched changed your unit stats; switch them back or leave this game".into())
        })
    }

    /// This machine's unit stats hash to `hash` with the mods `mods` on. A LAN host nobody has
    /// joined announces it; with guests in, [`Self::stats_drift`] keeps the match from starting.
    pub fn set_stats_hash(&mut self, hash: String, mods: Vec<String>) {
        self.stats_hash = hash;
        self.stats_hash_mods = Some(mods);
        if let NetMode::Host(host) = &self.net
            && host.set_stats_hash(self.stats_hash.clone()).is_ok()
        {
            self.lobby.stats_hash.clone_from(&self.stats_hash);
        }
    }

    /// The amber "Non-standard stats" note of a LAN lobby whose unit stats are not the retail
    /// ones though no mod pack says why, or `None`.
    pub fn non_standard_stats_note(&self) -> Option<String> {
        let shown = !matches!(self.net, NetMode::Offline) && self.lobby.has_non_standard_stats();
        shown.then(|| {
            format!(
                "Non-standard stats: {} is not retail CoH2 (local edits, a tuning mod or another patch).",
                poz2_sim::stats_hash::short_hash(&self.lobby.stats_hash)
            )
        })
    }

    /// BUG-056: the rules a LAN host's match launches with on every peer. The starts claimed
    /// under Team Pick are not in them yet: they are the [`NetHost`]'s, which puts them into
    /// the rules of the very `MatchStarted` everybody launches with.
    pub fn lan_launch_rules(&self) -> poz2_sim::MatchRules {
        let mut rules = self.active_match_rules();
        rules.team_start_assignments.clear();
        rules
    }

    /// 1v1 Soviet vs Wehrmacht on `initial_map`. Loads a saved rejoin token when the file exists.
    pub fn new(catalog: Vec<MapCatalogEntry>, initial_map: &str, open_on_start: bool) -> Self {
        let saved_rejoin = load_saved_rejoin();
        let max_players = catalog
            .iter()
            .find(|entry| entry.scenario_path == initial_map)
            .map(|entry| entry.max_players as usize)
            .unwrap_or(2);
        let player_name = profile_setup::DEFAULT_PLAYER_NAME.to_string();
        let lobby = default_lobby(initial_map, &player_name, max_players);
        let status_text = match &saved_rejoin {
            Some(saved) => format!("Rejoin available for {}.", saved.map_path),
            None => "Company of Heroes 2 - custom match.".to_string(),
        };
        let faction = Faction::from_code(
            lobby
                .slots
                .first()
                .map(|slot| slot.faction_code.as_str())
                .unwrap_or("soviet"),
        )
        .unwrap_or(Faction::Soviet);
        let mut state = Self {
            open: open_on_start,
            catalog,
            filter_players: None,
            filter_winter: None,
            page: 0,
            selected_map_path: initial_map.to_string(),
            lobby,
            host_bind_addr: "0.0.0.0:17777".to_string(),
            join_addr: "127.0.0.1:17777".to_string(),
            editing_join_addr: false,
            player_name,
            saved_rejoin,
            status_text,
            net: NetMode::Offline,
            pending_launch: None,
            local_commanders: CommanderId::for_faction(faction),
            local_retail_commanders: faction.default_retail_commanders(),
            local_bulletins: [None, None, None],
            local_retail_bulletins: default_retail_bulletins(faction),
            draft_map_path: initial_map.to_string(),
            map_modal_open: false,
            mod_registry: poz2_vfs::ModRegistry::default(),
            native_mods: Default::default(),
            stats_hash: String::new(),
            stats_hash_mods: None,
            mods_modal_open: false,
            loadout_open: false,
            faction_picker_slot: None,
            loadout_tab: 0,
            loadout_page: 0,
            loadout_context: None,
            archetype_menu_slot: None,
            loadout_scroll_reset: false,
            loadout_picker: Default::default(),
            loadout_focus: 0,
            loading_timer: 0.0,
            loading_progress: None,
            loading_visible: false,
            loading_held: None,
            loading_floor: 0.0,
            minimap_source: String::new(),
            minimap_image: Handle::default(),
            draft_minimap_source: String::new(),
            draft_minimap_image: Handle::default(),
            backdrop_image: Handle::default(),
            backdrop_ready: false,
            seat_archetypes: BTreeMap::new(),
            hover_hint: None,
            archetype_catalog: load_lobby_archetypes(),
            profiles: UserProfileStore::default(),
            profile_path: None,
            profile_before: None,
            loadout_faction: None,
            text_edit: None,
            text_buffer: String::new(),
            text_selected: false,
            show_community_maps: false,
            show_automatch_maps: false,
            fixed_seed: false,
            map_scroll_target: None,
            replays_modal_open: false,
            replays_dir: default_replays_dir(),
            replay_entries: Vec::new(),
            replay_selected: None,
            pending_replay: None,
            pending_replay_damaged: false,
            takeover: None,
            pending_takeover: None,
            ranked: RankedDraftPanel::default(),
            pending_server_session: None,
            leave_prompt: None,
            tax_edit: None,
            start_spots: None,
            start_pressed_at: None,
            team_start_picks: Vec::new(),
            loading_match: None,
            session_start_picks: None,
            session_draft: None,
            pending_session_draft: Vec::new(),
            pending_start_claim: None,
            session_build_check: None,
            last_lobby_path: None,
            last_lobby_saved: None,
            army_before_online: None,
            session_view: None,
            rules_open: false,
            reveal_map: false,
            watch_policy: poz2_net::SpectatorPolicy::default(),
            match_behind: false,
            host_seat: None,
            loadout_told: None,
            join_refusal: None,
            host_moved_to: None,
            joined_room: None,
            pending_room_rejoin: None,
            identity: None,
        };
        state.use_profile_file(default_profile_path());
        reveal_selected(&mut state);
        state
    }

    /// Read saved loadouts from `path` (or keep them in memory for `None`) and put the
    /// local army's saved commanders and bulletins on the seat.
    pub(crate) fn use_profile_file(&mut self, path: Option<PathBuf>) {
        self.profiles = path
            .as_deref()
            .map(|p| UserProfileStore::load_from(&read_with_legacy_fallback(p, "profiles.json")))
            .unwrap_or_default();
        self.profile_path = path;
        self.use_saved_name();
        self.loadout_faction = None;
        reconcile_loadout(self);
    }

    /// Open each match looking from the base toward the battlefield (`true`) or facing
    /// fixed north (`false`). Saved in `profiles.json`.
    pub fn camera_face_battlefield(&self) -> bool {
        self.profiles.camera_face_battlefield
    }

    /// Replace the discovered mod list.
    pub fn with_mod_registry(mut self, registry: poz2_vfs::ModRegistry) -> Self {
        self.mod_registry = registry;
        self
    }

    /// Milestone 54: pre-fill the dedicated-server address: `--server` wins, then the
    /// address the player saved by connecting elsewhere (`profiles.json`), then
    /// `server.json`, then the public server this build was made for. Returns where the address
    /// came from, or `None` to keep the default.
    pub fn prefill_server_addr(
        &mut self,
        cli: Option<&str>,
        server_json: Option<&str>,
    ) -> Option<crate::startup::ServerAddrSource> {
        self.prefill_server_addr_from(cli, server_json, poz2_net::default_server_addr())
    }

    fn prefill_server_addr_from(
        &mut self,
        cli: Option<&str>,
        server_json: Option<&str>,
        build: Option<&str>,
    ) -> Option<crate::startup::ServerAddrSource> {
        self.ranked.build_server = build.and_then(crate::startup::normalize_server_addr);
        self.ranked.friend_server = server_json.and_then(crate::startup::normalize_server_addr);
        let saved = self.profiles.server_addr.clone();
        let (addr, source) = crate::startup::choose_server_addr(
            cli,
            saved.as_deref(),
            self.ranked.friend_server.as_deref(),
            self.ranked.build_server.as_deref(),
        )?;
        self.ranked.server_addr = addr;
        if self.ranked.friend_server.is_some() {
            self.status_text = format!(
                "Server ready: {}. Custom Matches leads there.",
                self.ranked.server_addr
            );
        }
        Some(source)
    }

    /// Fill an address box nobody has an address in with the server this copy came with:
    /// `server.json`'s, else the build's. What the player typed or is typing stays.
    pub(crate) fn fill_empty_server_addr(&mut self) {
        if self.ranked.server_addr.trim().is_empty() && !self.ranked.editing_server_addr {
            let own = self.ranked.friend_server.as_ref().or(self.ranked.build_server.as_ref());
            if let Some(addr) = own.cloned() {
                self.ranked.server_addr = addr;
            }
        }
    }

    /// Milestone 54: remember a server address the player connected to when it differs
    /// from `server.json`'s, so it wins next time; connecting to `server.json`'s address
    /// forgets any older one, so a new `server.json` takes effect.
    fn remember_server_addr(&mut self, addr: &str) {
        let own = self.ranked.friend_server.as_deref().or(self.ranked.build_server.as_deref());
        let keep = (own.unwrap_or(DEFAULT_SERVER_ADDR) != addr).then(|| addr.to_string());
        if self.profiles.server_addr != keep {
            self.profiles.server_addr = keep;
            persist_profiles(self);
        }
    }

    /// Ids of mods whose manifest is enabled, in registry order (highest priority first
    /// when the registry came from discovery).
    pub fn enabled_mod_ids(&self) -> Vec<String> {
        self.mod_registry
            .enabled()
            .map(|record| record.manifest.id.clone())
            .collect()
    }

    /// Flip `manifest.enabled` for `mod_id`. Returns the new enabled flag.
    /// An unknown id is left unchanged and returns `false`.
    pub fn toggle_mod(&mut self, mod_id: &str) -> bool {
        let Some(record) = self
            .mod_registry
            .mods
            .iter_mut()
            .find(|record| record.manifest.id == mod_id)
        else {
            return false;
        };
        record.manifest.enabled = !record.manifest.enabled;
        record.manifest.enabled
    }
}

/// [`LobbyState::stats_hash_pending`].
const STATS_PENDING: &str = "Reading the unit stats of the mods you switched. Try again in a moment.";

#[derive(Component)]
pub struct LobbyRoot;

/// Milestone 65: the red banner across the top of the lobby while a player runs another
/// build. Hidden when every build matches.
#[derive(Component)]
pub struct LobbyVersionBanner;

/// The amber "NON-STANDARD STATS" badge above the pinned buttons, in sight at every window
/// size. The status line has the whole sentence ([`LobbyState::non_standard_stats_note`]).
#[derive(Component)]
pub struct LobbyStatsBadge;

/// Milestone 65: the banner's text.
#[derive(Component)]
pub struct LobbyVersionBannerText;

/// Milestone 65: the `v0.65.0 (abc1234)` stamp in the lobby's bottom-right corner.
#[derive(Component)]
pub struct LobbyVersionStamp;

/// Milestone 65: the lobby's Report Bug button (opens the bug-report site with this build).
#[derive(Component)]
pub struct LobbyReportBugButton;

#[derive(Component, Clone, Copy, PartialEq, Eq, Debug)]
#[allow(dead_code)]
pub enum LobbyButton {
    Players(u8),
    Climate(u8),
    Prev,
    Next,
    Map(u8),
    Team(u8),
    Faction(u8),
    Controller(u8),
    /// BUG-298: the two teams trade places.
    SwapSides,
    /// The host of a server's room makes it one for the next larger size.
    RoomSize,
    /// The same, the next smaller one.
    RoomSizeDown,
    Start,
    Host,
    Join,
    JoinAddr,
    /// Back to the offline match behind the menu.
    Resume,
    /// Give the seat in a server's room up.
    LeaveRoom,
    /// The host of a server's room opens the draft of teams and map.
    StartDraft,
    OpenRules,
    CloseRules,
    ResetRules,
    /// Remove a non-local seat back to Open.
    Remove(u8),
    /// Fill the first open seat on this team (`0` Team 1, `1` Team 2) with a tactical CPU.
    AddCpu(u8),
    OpenMap,
    MapAccept,
    MapCancel,
    /// Open or close the Mods window ([`crate::mod_manager`]).
    OpenMods,
    /// Commander (`which < 3`) or bulletin chip on a player card. Opens the loadout picker.
    LoadoutChip {
        slot: u8,
        which: u8,
    },
    /// Equipped slot along the top of the loadout picker. `0..3` commanders, `3..6` bulletins.
    EquippedSlot(u8),
    LoadoutTab(u8),
    /// Whose commanders and bulletins the window shows: an index into [`Faction::all`].
    LoadoutArmy(u8),
    LoadoutCard(u8),
    LoadoutPrev,
    LoadoutNext,
    /// The scrolling picker list. A press on empty space dismisses the slot menu.
    LoadoutScroll,
    /// The rail beside the picker list: press or drag it to go to that part, without a wheel.
    LoadoutRail,
    /// Right-click menu: put the open card in commander or bulletin slot `0..3`.
    LoadoutContextSlot(u8),
    LoadoutContextUnequip,
    LoadoutContextCancel,
    CloseLoadout,
    /// Army card in the faction picker, indexed into [`Faction::all`].
    FactionPick(u8),
    CloseFactionPicker,
    /// Open the personality dropdown for this AI seat.
    Archetype(u8),
    /// Milestone 45b: step this CPU seat's skill to the next preset (`Lvl N`).
    AiLevel(u8),
    /// Milestone 45b: one skill level down for this CPU seat.
    AiLevelDown(u8),
    /// Milestone 45b: one skill level up for this CPU seat.
    AiLevelUp(u8),
    /// One row of the open personality dropdown. `0` is Standard AI.
    ArchetypeOption(u8),
    /// Empty area of the personality list. Keeps the menu open.
    ArchetypeList,
    /// Click outside the personality dropdown.
    CloseArchetypeMenu,
    /// Show or hide community, mod and test maps in the map browser.
    ToggleCommunityMaps,
    /// Show only the automatch-lineup maps in the map browser.
    ToggleAutomatchMaps,
    /// Open the saved-replays list.
    OpenReplays,
    CloseReplays,
    /// Highlight one row of the replays list.
    ReplayRow(u8),
    /// Start playback of the highlighted replay.
    ReplayWatch,
    /// Type a custom name for the highlighted replay. Enter (or a second click) saves.
    ReplayRename,
    ReplayDelete,
    /// Shows the replays folder in the system's file manager.
    ReplayFolder,
    /// Switch to the next saved loadout profile.
    ProfileCycle,
    /// Type a name and keep the current loadouts as a new profile.
    ProfileSaveAs,
}

#[derive(Component, Clone, Copy, PartialEq, Eq, Debug)]
#[allow(dead_code)]
pub enum LobbyTextRole {
    MapCount,
    MapLine(u8),
    Page,
    MapTitle,
    Faction(u8),
    Controller(u8),
    /// Under a player's name in an online lobby: rank, connection and readiness.
    SeatLine(u8),
    Start,
    /// What keeps the match from starting, over the Start button.
    Blocker,
    /// Who sets the rules, in the Match Rules sheet.
    RulesOwner,
    JoinAddr,
    Status,
    PlayerName(u8),
    FactionBadge(u8),
    FilterPlayers(u8),
    FilterClimate(u8),
    MapInfoName,
    MapInfoPlayers,
    MapInfoClimate,
    LoadoutChipText {
        slot: u8,
        which: u8,
    },
    EquippedSlotText(u8),
    LoadoutCardTitle(u8),
    LoadoutMark(u8),
    /// How many commanders or bulletins this build offers on the open loadout tab.
    LoadoutCount,
    /// `Page n / m` under the loadout grid. The scrolling picker leaves this blank.
    LoadoutPage,
    /// Hint above the commander and bulletin list.
    LoadoutHint,
    /// Section title in the bulletin list. `0..5` follows early infantry through heavy armor.
    LoadoutTier(u8),
    /// `SELECT ARMY | <seat name>` over the faction picker.
    FactionPickerTitle,
    LoadingTitle,
    /// `TEAM 1 (AXIS)`: a roster header.
    TeamTitle(u8),
    /// Whether the roster is the local player's team.
    TeamRelation(u8),
    LoadingProgress,
    LoadingRules,
    /// Center match-controls label: `Mods` or `Mods (N)`.
    ModsButton,
    /// `SIZE: 2v2`, of a server's room.
    RoomSize,
    /// The general on an AI seat, with the style of play.
    Archetype(u8),
    /// Milestone 45b: `Lvl N` on a CPU seat.
    AiLevel(u8),
    /// One row of the generals dropdown. `0` is Standard AI, `1` Random General.
    ArchetypeOption(u8),
    /// What the hovered general is known for, under the dropdown's title.
    ArchetypeTooltip,
    /// `Community` filter toggle in the map browser.
    CommunityMaps,
    /// `Automatch (24)` filter toggle in the map browser.
    AutomatchMaps,
    /// Name, map, armies, length and `[Auto]` / `[Saved]` on a replays row.
    ReplayLine(u8),
    /// Count and the autosave rule over the replays list.
    ReplaysSummary,
    /// The rename field under the replays list.
    ReplayRenameText,
    /// `Profile: <name>` in the loadout picker.
    ProfileName,
    /// `Save Profile As` or the name being typed.
    ProfileSaveAs,
}

#[derive(Component, Clone, Copy)]
pub struct LobbySlotRow(pub u8);

/// Chip row under a player card. Hidden unless that seat is the local human.
#[derive(Component, Clone, Copy)]
pub struct SlotChipRow(pub u8);

/// Faction pip on a player card. `pub` so the style query can name it.
#[derive(Component, Clone, Copy)]
pub struct FactionBadge(pub u8);

/// Which full-screen sheet is painted over the lobby columns.
#[derive(Component, Clone, Copy, PartialEq, Eq)]
pub enum LobbyOverlayLayer {
    MapModal,
    LoadoutModal,
    FactionModal,
    ArchetypeMenu,
    LoadoutContextMenu,
    ReplaysModal,
    RulesSheet,
}

/// Minimap `ImageNode`. `draft` follows the map modal highlight; otherwise the armed map.
#[derive(Component, Clone, Copy)]
pub struct LobbyMinimapImage {
    pub draft: bool,
}

/// Full-screen CoH2 painting behind the lobby columns or the loading screen.
#[derive(Component, Clone, Copy)]
pub struct LobbyBackdrop;

/// Faction crest on a player card. Human seats use the army crest; CPU seats use the monitor crest.
#[derive(Component, Clone, Copy)]
pub struct SeatCrest(pub u8);

/// Commander portrait or intel-bulletin picture. `Chip` is tile `which` (`0..6`) of a
/// seat's card.
/// `Card` is a cell in the loadout picker grid, `Slot` one of its six slots (`0..6`), and
/// `Ghost` what is being dragged there.
#[derive(Component, Clone, Copy)]
pub enum LoadoutArt {
    Chip { slot: u8, which: u8 },
    Card(u8),
    Slot(u8),
    Ghost,
}

/// The scrolling commander / bulletin list.
#[derive(Component)]
struct LoadoutPickerScroll;

/// Commander cards. Hidden while the bulletin tab is open.
#[derive(Component)]
struct LoadoutCommanderPane;

/// One bulletin tier section, in progression order.
#[derive(Component, Clone, Copy)]
struct LoadoutTierPane(u8);

/// The scrolling list inside the personality dropdown.
#[derive(Component)]
struct ArchetypeListScroll;

/// The empty room under the last row of a [`ListScroll::Roster`] or [`ListScroll::Sidebar`].
/// It is only ever seen by scrolling: rows that fit without it do not scroll.
#[derive(Component)]
struct PanelScrollTail;

/// A wheel-scrolled list in a lobby modal, or the Custom Match sidebar's middle.
#[derive(Component, Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum ListScroll {
    Maps,
    Replays,
    /// BUG-269: the sidebar's rules, menu and network controls and status line,
    /// between the pinned map preview and the pinned Resume / Start footer.
    Sidebar,
    /// BUG-269: one team's roster column, now held to the window's height (a 4v4 at
    /// 720p scrolls its last seats into view instead of running off the screen).
    Roster(u8),
}

/// BUG-269: the Custom Match sidebar's footer, Resume Match over Start, pinned to the
/// sidebar's bottom edge however tall the status text above it grows.
#[derive(Component)]
pub struct LobbySidebarFooter;

/// Brass-bullet map loading screen. Spawned beside the lobby, at global Z 240.
#[derive(Component, Clone, Copy)]
pub struct MapLoadingOverlay;

/// One drawn cartridge of the loading bar, used when the install's bullet strip is missing.
/// They light from index 0 up as the match loads.
#[derive(Component, Clone, Copy)]
pub struct BrassCartridge {
    pub index: u8,
}

/// Queries for the lobby, the two modals, and the loading overlay.
///
/// Bundled so [`handle_lobby_ui_and_network`] stays under Bevy's 16-parameter limit.
#[allow(clippy::type_complexity)]
#[derive(bevy::ecs::system::SystemParam)]
pub struct LobbyUi<'w, 's> {
    shaders: Option<Res<'w, crate::shaders_ready::ShadersWaiting>>,
    pub root_q: Query<'w, 's, &'static mut Node, With<LobbyRoot>>,
    pub button_q: Query<
        'w,
        's,
        (
            &'static LobbyButton,
            &'static mut BackgroundColor,
            &'static mut BorderColor,
            &'static mut Node,
            Option<&'static Interaction>,
        ),
        Without<LobbyRoot>,
    >,
    pub click_q: Query<'w, 's, (&'static LobbyButton, &'static Interaction), Changed<Interaction>>,
    pub text_q: Query<
        'w,
        's,
        (
            &'static LobbyTextRole,
            &'static mut Text,
            &'static mut TextColor,
        ),
    >,
    pub row_q: Query<
        'w,
        's,
        (&'static LobbySlotRow, &'static mut Node),
        (
            Without<LobbyButton>,
            Without<LobbyRoot>,
            Without<SlotChipRow>,
            Without<LobbyOverlayLayer>,
            Without<MapLoadingOverlay>,
        ),
    >,
    pub chip_q: Query<
        'w,
        's,
        (&'static SlotChipRow, &'static mut Node),
        (
            Without<LobbyButton>,
            Without<LobbyRoot>,
            Without<LobbySlotRow>,
            Without<LobbyOverlayLayer>,
            Without<MapLoadingOverlay>,
        ),
    >,
    pub layer_q: Query<
        'w,
        's,
        (&'static LobbyOverlayLayer, &'static mut Node),
        (
            Without<LobbyRoot>,
            Without<LobbyButton>,
            Without<LobbySlotRow>,
            Without<MapLoadingOverlay>,
        ),
    >,
    pub loading_q: Query<
        'w,
        's,
        &'static mut Node,
        (
            With<MapLoadingOverlay>,
            Without<LobbyRoot>,
            Without<LobbyButton>,
            Without<LobbySlotRow>,
            Without<LobbyOverlayLayer>,
        ),
    >,
    pub cartridge_q: Query<
        'w,
        's,
        (&'static BrassCartridge, &'static mut BackgroundColor),
        Without<LobbyButton>,
    >,
    pub badge_q: Query<
        'w,
        's,
        (&'static FactionBadge, &'static mut BackgroundColor),
        (Without<LobbyButton>, Without<BrassCartridge>),
    >,
    pub minimap_q: Query<
        'w,
        's,
        (&'static LobbyMinimapImage, &'static mut ImageNode),
        (
            Without<SeatCrest>,
            Without<LoadoutArt>,
            Without<LobbyBackdrop>,
        ),
    >,
    pub crest_q: Query<
        'w,
        's,
        (&'static SeatCrest, &'static mut ImageNode),
        (
            Without<LobbyMinimapImage>,
            Without<LoadoutArt>,
            Without<LobbyBackdrop>,
        ),
    >,
    pub loadout_img_q: Query<
        'w,
        's,
        (&'static LoadoutArt, &'static mut ImageNode),
        (
            Without<LobbyMinimapImage>,
            Without<SeatCrest>,
            Without<LobbyBackdrop>,
        ),
    >,
    pub backdrop_q: Query<
        'w,
        's,
        &'static mut ImageNode,
        (
            With<LobbyBackdrop>,
            Without<LobbyMinimapImage>,
            Without<SeatCrest>,
            Without<LoadoutArt>,
        ),
    >,
    /// Bezel frame queries. Bundled so [`LobbyUi`] stays within Bevy's 16-field limit.
    pub plates: LobbyPlateUi<'w, 's>,
}

/// Loadout customizer bezels. Filters stay disjoint from the other `ImageNode` queries.
#[allow(clippy::type_complexity)]
#[derive(bevy::ecs::system::SystemParam)]
pub struct LobbyPlateUi<'w, 's> {
    pub hover_q: Query<
        'w,
        's,
        (&'static Interaction, Option<&'static LobbyButton>),
        With<Button>,
    >,
    panes: LobbyPaneUi<'w, 's>,
}

/// Scroll lists, bulletin sections, and the slot-badge plates.
///
/// `Node` and `BackgroundColor` filters stay disjoint from the lobby button, row, and badge queries.
#[derive(bevy::ecs::system::SystemParam)]
struct LobbyPaneUi<'w, 's> {
    pub commander_q: Query<
        'w,
        's,
        &'static mut Node,
        (
            With<LoadoutCommanderPane>,
            Without<LoadoutTierPane>,
            Without<LobbyButton>,
            Without<LobbyRoot>,
            Without<LobbySlotRow>,
            Without<SlotChipRow>,
            Without<LobbyOverlayLayer>,
            Without<MapLoadingOverlay>,
        ),
    >,
    pub tier_q: Query<
        'w,
        's,
        (&'static LoadoutTierPane, &'static mut Node),
        (
            Without<LoadoutCommanderPane>,
            Without<LobbyButton>,
            Without<LobbyRoot>,
            Without<LobbySlotRow>,
            Without<SlotChipRow>,
            Without<LobbyOverlayLayer>,
            Without<MapLoadingOverlay>,
        ),
    >,
    pub loadout_scroll: Query<
        'w,
        's,
        (
            &'static mut ScrollPosition,
            Option<&'static ComputedNode>,
            Option<&'static Children>,
        ),
        (
            With<LoadoutPickerScroll>,
            Without<ArchetypeListScroll>,
            Without<ListScroll>,
        ),
    >,
    /// Laid-out size of the scroller and of each section inside it. The section
    /// sizes are the content height the wheel clamp uses.
    pub scroll_nodes: Query<'w, 's, &'static ComputedNode>,
    pub archetype_scroll: Query<
        'w,
        's,
        (
            &'static mut ScrollPosition,
            Option<&'static ComputedNode>,
            Option<&'static Children>,
        ),
        (
            With<ArchetypeListScroll>,
            Without<LoadoutPickerScroll>,
            Without<ListScroll>,
        ),
    >,
    /// Children of a roster column or the sidebar's middle that are not rows: the shade
    /// laid over the part in view, and the room under the last row.
    pub panel_extras: Query<
        'w,
        's,
        Has<PanelScrollTail>,
        Or<(With<team_panels::LobbyPanelVignette>, With<PanelScrollTail>)>,
    >,
    /// The map browser and replays lists.
    pub list_scroll: Query<
        'w,
        's,
        (
            &'static ListScroll,
            &'static mut ScrollPosition,
            Option<&'static ComputedNode>,
            Option<&'static Children>,
        ),
        (Without<LoadoutPickerScroll>, Without<ArchetypeListScroll>),
    >,
    pub wheel: MessageReader<'w, 's, MouseWheel>,
    /// Where each scroll list sits on screen, for wheel hit tests ([`ListScroll::Sidebar`]).
    pub list_rects: Query<'w, 's, (&'static ListScroll, &'static ComputedNode, &'static UiGlobalTransform)>,
    pub windows: Query<'w, 's, &'static Window, With<bevy::window::PrimaryWindow>>,
}

/// Room between the lobby and the sides of the window.
const LOBBY_EDGE: f32 = 28.0;
/// How far the dark reaches in under the teams, under the map and from the top.
const LOBBY_LEFT_VEIL: f32 = 1500.0;
const LOBBY_RIGHT_VEIL: f32 = 830.0;
const LOBBY_TOP_VEIL: f32 = 330.0;
/// The name of the screen.
const TITLE: &str = "CUSTOM MATCH";

/// Build the full-screen lobby and the hidden loading overlay.
/// Call once, after the HUD, while [`LobbyState`] is inserted.
pub fn spawn_lobby_overlay(commands: &mut Commands, state: &LobbyState, icons: &UiIconBank) {
    let display = if state.open {
        Display::Flex
    } else {
        Display::None
    };
    commands
        .spawn((
            LobbyRoot,
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                top: Val::Px(0.0),
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                display,
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                ..default()
            },
            BackgroundColor(STEEL_BG),
            FocusPolicy::Block,
            ZIndex(200),
            GlobalZIndex(200),
        ))
        .with_children(|root| {
            let wall = ImageNode { image_mode: NodeImageMode::Stretch, ..default() };
            root.spawn((LobbyBackdrop, wall, war_room::whole(), FocusPolicy::Pass));
            root.spawn((Skin::Scrim, war_room::whole(), BackgroundColor(Color::NONE), FocusPolicy::Pass, Pickable::IGNORE));
            Veil::Left.spawn(root, Val::Px(LOBBY_LEFT_VEIL));
            Veil::Right.spawn(root, Val::Px(LOBBY_RIGHT_VEIL));
            Veil::Top.spawn(root, Val::Px(LOBBY_TOP_VEIL));
            root.spawn((
                ThemeRoot,
                // Dark in every theme, as the war room is.
                DarkGround,
                Node {
                    width: Val::Percent(100.0),
                    height: Val::Percent(100.0),
                    flex_direction: FlexDirection::Column,
                    align_items: AlignItems::Stretch,
                    // The friends' dock and the version lie along the bottom edge.
                    padding: UiRect::new(Val::Px(LOBBY_EDGE), Val::Px(LOBBY_EDGE), Val::Px(10.0), Val::Px(36.0)),
                    row_gap: Val::Px(8.0),
                    ..default()
                },
            ))
            .with_children(|frame| {
                spawn_title_banner(frame);
                session_view::spawn_session_banner(frame);
                frame
                    .spawn((Node {
                        width: Val::Percent(100.0),
                        flex_grow: 1.0,
                        // BUG-269: exactly the frame's height left under the title. Left
                        // to its content's height, a 4-line status pushed the whole row,
                        // and Start with it, below the bottom of the window.
                        flex_basis: Val::Px(0.0),
                        min_height: Val::Px(0.0),
                        flex_direction: FlexDirection::Row,
                        align_items: AlignItems::Stretch,
                        justify_content: JustifyContent::SpaceBetween,
                        column_gap: Val::Px(8.0),
                        ..default()
                    },))
                    .with_children(|body| {
                        // BUG-144: retail CoH2's Custom Game layout. Left: the two rosters,
                        // Team 1 against Team 2; right: the map preview,
                        // the match rules in a line and the Start button at the bottom.
                        // Seat order is the one `resize_slots` already uses (team = index % 2),
                        // so Team 1 owns 0,2,4,6 and Team 2 owns 1,3,5,7. A 1v1 puts the local
                        // commander on the left and the CPU on the right; a 4v4 fills four rows.
                        body.spawn(left_side_node()).with_children(|left| {
                            left.spawn((LobbyRosterArea, roster_area_node())).with_children(|rosters| {
                                spawn_team_column(rosters, 0, team_sides::team_side(&state.lobby, 0));
                                spawn_versus_divider(rosters);
                                spawn_team_column(rosters, 1, team_sides::team_side(&state.lobby, 1));
                            });
                            match_pane::spawn_utility_bar(left);
                        });
                        match_pane::spawn_match_pane(body);
                    });
            });
            spawn_version_banner(root);
            spawn_version_corner(root);
            spawn_map_modal(root);
            spawn_replays_modal(root);
            online::spawn_online_modals(root);
            spawn_loadout_modal(root);
            spawn_loadout_context_menu(root);
            loadout_drag::spawn_ghost(root);
            spawn_faction_modal(root, icons);
            spawn_archetype_menu(root);
            match_rules_sheet::spawn_rules_sheet(root);
            spawn_m41_draft_modal(root);
        });
    commander_card::spawn_lobby_commander_card(commands);
    loading_screen::spawn_loading_overlay(commands, state, icons);
}

/// Milestone 65: the version-mismatch banner, pinned across the top of the lobby and hidden
/// until [`update_lobby_version_banner`] has something to say.
fn spawn_version_banner(root: &mut ChildSpawnerCommands<'_>) {
    root.spawn((
        LobbyVersionBanner,
        Node {
            position_type: PositionType::Absolute,
            top: Val::Px(6.0),
            left: Val::Percent(8.0),
            right: Val::Percent(8.0),
            padding: UiRect::axes(Val::Px(14.0), Val::Px(8.0)),
            border: UiRect::all(Val::Px(2.0)),
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
            column_gap: Val::Px(14.0),
            display: Display::None,
            ..default()
        },
        BackgroundColor(Color::srgba(0.45, 0.06, 0.05, 0.97)),
        BorderColor::all(VERSION_RED_EDGE),
        ZIndex(30),
        Pickable::IGNORE,
    ))
    .with_children(|banner| {
        banner.spawn((
            LobbyVersionBannerText,
            Text::new(""),
            TextFont {
                font_size: FontSize::Px(16.0),
                ..default()
            },
            TextColor(Color::srgb(1.0, 0.95, 0.90)),
            TextLayout::justify(Justify::Center),
            Pickable::IGNORE,
        ));
        // Milestone 67: shown only when the bundle has an `update.json`
        // (`updater::sync_lobby_update_button`).
        banner
            .spawn((
                Button,
                crate::updater::LobbyUpdateRestartButton,
                Node {
                    height: Val::Px(26.0),
                    padding: UiRect::axes(Val::Px(12.0), Val::Px(0.0)),
                    justify_content: JustifyContent::Center,
                    align_items: AlignItems::Center,
                    border: UiRect::all(Val::Px(1.0)),
                    flex_shrink: 0.0,
                    display: Display::None,
                    ..default()
                },
                BackgroundColor(Color::srgba(0.12, 0.10, 0.08, 0.95)),
                BorderColor::all(Color::srgb(1.0, 0.85, 0.70)),
                FocusPolicy::Block,
            ))
            .with_child((
                Text::new("[Update & Restart]"),
                TextFont {
                    font_size: FontSize::Px(14.0),
                    ..default()
                },
                TextColor(Color::srgb(1.0, 0.95, 0.90)),
                Pickable::IGNORE,
            ));
    });
}

/// The [`LobbyStatsBadge`], hidden until [`update_lobby_stats_badge`] shows it.
fn spawn_stats_badge(col: &mut ChildSpawnerCommands<'_>) {
    col.spawn((
        LobbyStatsBadge,
        Node {
            padding: UiRect::axes(Val::Px(10.0), Val::Px(3.0)),
            justify_content: JustifyContent::Center,
            border: UiRect::all(Val::Px(1.0)),
            flex_shrink: 0.0,
            display: Display::None,
            ..default()
        },
        BackgroundColor(Color::srgba(0.30, 0.20, 0.03, 0.97)),
        BorderColor::all(GOLD),
        Pickable::IGNORE,
    ))
    .with_child((
        Text::new("NON-STANDARD STATS"),
        TextFont { font_size: FontSize::Px(13.0), ..default() },
        TextColor(GOLD),
        Pickable::IGNORE,
    ));
}

/// Milestone 65: bottom-right corner of the Main Menu & Lobby, beside the friends' dock: a small
/// Report Bug button and the build stamp (`v0.65.0 (abc1234)`).
fn spawn_version_corner(root: &mut ChildSpawnerCommands<'_>) {
    root.spawn((
        Node {
            position_type: PositionType::Absolute,
            right: Val::Px(friends_ui::DOCK_ROOM),
            bottom: Val::Px(6.0),
            flex_direction: FlexDirection::Row,
            align_items: AlignItems::Center,
            column_gap: Val::Px(10.0),
            ..default()
        },
        ThemeRoot,
        DarkGround,
        ZIndex(25),
    ))
    .with_children(|corner| {
        corner
            .spawn((
                Button,
                LobbyReportBugButton,
                ThemedButton::Tool,
                Node {
                    height: Val::Px(22.0),
                    padding: UiRect::axes(Val::Px(10.0), Val::Px(0.0)),
                    justify_content: JustifyContent::Center,
                    align_items: AlignItems::Center,
                    border: UiRect::all(Val::Px(1.0)),
                    ..default()
                },
                BackgroundColor(Color::srgba(0.10, 0.12, 0.15, 0.92)),
                BorderColor::all(BRASS_DIM),
                FocusPolicy::Block,
            ))
            .with_child((
                Text::new("Report Bug"),
                TextFont {
                    font_size: FontSize::Px(14.0),
                    ..default()
                },
                TextColor(PAPER),
                Pickable::IGNORE,
            ));
        corner.spawn((
            LobbyVersionStamp,
            Text::new(poz2_version::build_version_label()),
            TextFont {
                font_size: FontSize::Px(13.0),
                ..default()
            },
            TextColor(Color::srgba(0.80, 0.82, 0.84, 0.85)),
            Pickable::IGNORE,
        ));
    });
}

/// Milestone 65: show, hide and fill the version-mismatch banner from
/// [`LobbyState::version_mismatch_banner`].
pub fn update_lobby_version_banner(
    state: Res<LobbyState>,
    updater: Option<Res<crate::updater::Updater>>,
    mut banner_q: Query<&mut Node, With<LobbyVersionBanner>>,
    mut text_q: Query<&mut Text, With<LobbyVersionBannerText>>,
) {
    let mut line = if state.open { state.version_mismatch_banner() } else { None };
    // Milestone 76 (BUG-431): a LAN host on a newer version may offer its signed release.
    if let (Some(text), Some(updater)) = (line.as_mut(), updater.as_deref())
        && let Some(prompt) = crate::updater::lobby_host_prompt(updater, &state)
    {
        text.push('\n');
        text.push_str(&prompt.line);
    }
    for mut node in &mut banner_q {
        let display = if line.is_some() { Display::Flex } else { Display::None };
        if node.display != display {
            node.display = display;
        }
    }
    if let Some(line) = line {
        for mut text in &mut text_q {
            if text.0 != line {
                text.0.clone_from(&line);
            }
        }
    }
}

/// Show or hide the [`LobbyStatsBadge`].
pub fn update_lobby_stats_badge(state: Res<LobbyState>, mut badges: Query<&mut Node, With<LobbyStatsBadge>>) {
    let display = if state.non_standard_stats_note().is_some() { Display::Flex } else { Display::None };
    for mut node in &mut badges {
        if node.display != display {
            node.display = display;
        }
    }
}

/// Show the brass-bullet loading screen for `map_title`. It stays while the match is read
/// ([`LobbyState::loading_held`]) and 1.2 s after that, or till everything in view can be drawn.
///
/// The overlay entity is created by [`spawn_lobby_overlay`]. This arms
/// [`LobbyState::loading_timer`] and [`LobbyState::loading_progress`]; the UI system
/// fills the cartridges and hides the screen when the timer elapses.
pub fn show_loading_screen(state: &mut LobbyState, map_title: impl Into<String>) {
    state.loading_timer = 0.0;
    state.loading_floor = 0.0;
    state.loading_match = None;
    state.loading_progress = Some((map_title.into(), 0.0));
    state.loading_visible = true;
}

/// Drives the menu. While it is open, clicks stay in the overlay and typed keys
/// edit the join address when that field is focused. Host and client sockets are polled
/// until a launch is handed to the sim. The map minimap reloads when `selected_map_path`
/// changes, faction crests and loadout pictures track [`crate::gui::UiIconBank`], and the
/// brass loading overlay advances on its own 1.2s clock. The cards and slots of the loadout
/// picker answer when the button is let go ([`loadout_drag::drive_loadout_drag`]).
#[allow(clippy::too_many_arguments)]
pub fn handle_lobby_ui_and_network(
    keys: Res<ButtonInput<KeyCode>>,
    mut char_ev: MessageReader<bevy::input::keyboard::KeyboardInput>,
    mut lobby: ResMut<LobbyState>,
    mut ctrl: ResMut<PlayerControlState>,
    mut ui: LobbyUi,
    vfs: Option<Res<crate::VfsResource>>,
    icons: Option<Res<crate::gui::UiIconBank>>,
    mut images: ResMut<Assets<Image>>,
    time: Res<Time>,
    mut keybinds: Option<ResMut<crate::keybinds::KeybindConfig>>,
    hotkey_q: Query<&Interaction, (Changed<Interaction>, With<KeybindOpenButton>)>,
    options: Option<ResMut<GameOptions>>,
) {
    if let Some(mut options) = options {
        let (added, changed) = (options.is_added(), options.is_changed());
        let mut copy = options.bypass_change_detection().clone();
        let (_, options_moved) = reconcile_camera_facing(&mut lobby, &mut copy, added, changed);
        if options_moved {
            *options = copy;
            options.save();
        }
    }
    if hotkey_q
        .iter()
        .any(|interaction| *interaction == Interaction::Pressed)
    {
        lobby.mods_modal_open = false;
    }

    if lobby.open {
        let clicks: Vec<LobbyButton> = ui
            .click_q
            .iter()
            .filter_map(|(button, interaction)| {
                (*interaction == Interaction::Pressed).then_some(*button)
            })
            .filter(|button| !matches!(button, LobbyButton::LoadoutCard(_) | LobbyButton::EquippedSlot(_)))
            .collect();
        for button in clicks {
            if !lobby.open {
                break;
            }
            let opening_mods = matches!(button, LobbyButton::OpenMods) && !lobby.mods_modal_open;
            apply_button(&mut lobby, button);
            if opening_mods
                && let Some(keybinds) = keybinds.as_deref_mut() {
                    keybinds.modal_open = false;
                    keybinds.listening_for = None;
                }
        }
    }

    if lobby.open && lobby.editing_join_addr {
        for ev in char_ev.read() {
            if ev.state.is_pressed() {
                type_join_addr(&mut lobby, ev);
            }
        }
    } else if lobby.open && lobby.text_edit.is_some() {
        for ev in char_ev.read() {
            if ev.state.is_pressed() && lobby.text_edit.is_some() {
                type_text_edit(&mut lobby, ev);
            }
        }
    } else {
        char_ev.clear();
    }

    scroll_lobby_lists(&mut lobby, &keys, &mut ui, time.delta_secs());

    poll_network(&mut lobby);
    clamp_page(&mut lobby);
    reconcile_loadout(&mut lobby);
    clamp_loadout_page(&mut lobby);
    close_stale_faction_picker(&mut lobby);
    close_stale_archetype_menu(&mut lobby);
    let whole = ui.shaders.as_ref().is_none_or(|waiting| waiting.count() == 0);
    tick_loading(&mut lobby, time.delta_secs(), whole);
    sync_minimap_cache(&mut lobby, vfs.as_deref(), &mut images);
    sync_start_spots(&mut lobby, vfs.as_deref());
    sync_backdrop(&mut lobby, vfs.as_deref(), &mut images);

    if let Ok(mut root) = ui.root_q.single_mut() {
        set_display(&mut root, lobby.open);
    }
    for (layer, mut node) in &mut ui.layer_q {
        let shown = match layer {
            LobbyOverlayLayer::MapModal => lobby.open && lobby.map_modal_open,
            LobbyOverlayLayer::LoadoutModal => lobby.open && lobby.loadout_open,
            LobbyOverlayLayer::FactionModal => lobby.open && lobby.faction_picker_slot.is_some(),
            LobbyOverlayLayer::ArchetypeMenu => lobby.open && lobby.archetype_menu_slot.is_some(),
            LobbyOverlayLayer::LoadoutContextMenu => {
                lobby.open && lobby.loadout_open && lobby.loadout_context.is_some()
            }
            LobbyOverlayLayer::ReplaysModal => lobby.open && lobby.replays_modal_open,
            LobbyOverlayLayer::RulesSheet => lobby.open && lobby.rules_open,
        };
        set_display(&mut node, shown);
    }
    if let Ok(mut loading) = ui.loading_q.single_mut() {
        set_display(&mut loading, lobby.loading_visible);
    }

    // M83: with the lobby closed and no loading screen up, none of its 3600 nodes is on
    // screen; restyling every button and rewriting every label each frame of a match
    // cost 0.45 ms. They are brought up to date in the frame the lobby opens.
    if !lobby_widgets_need_sync(lobby.open, lobby.loading_visible) {
        return;
    }
    let maps = filtered_maps(&lobby);
    let progress = lobby
        .loading_progress
        .as_ref()
        .map(|(_, value)| *value)
        .unwrap_or(0.0);
    for (button, mut background, mut border, mut node, interaction) in &mut ui.button_q {
        let (bg, edge, shown) = button_style(&lobby, &maps, *button);
        let (bg, edge) =
            button_hover_style(bg, edge, interaction.copied().unwrap_or(Interaction::None));
        background.set_if_neq(BackgroundColor(bg));
        border.set_if_neq(BorderColor::all(edge));
        set_display(&mut node, shown);
    }
    sync_loadout_panes(&mut ui.plates.panes, &lobby);
    for (row, mut node) in &mut ui.row_q {
        let shown = slot_active(&lobby, row.0 as usize) || session_view::open_seat(&lobby, row.0 as usize);
        set_display(&mut node, shown);
    }
    for (chip, mut node) in &mut ui.chip_q {
        set_display(&mut node, seats::shows_loadout(&lobby, chip.0 as usize));
    }
    for (badge, mut background) in &mut ui.badge_q {
        background.set_if_neq(BackgroundColor(badge_color(&lobby, badge.0)));
    }
    for (cartridge, mut background) in &mut ui.cartridge_q {
        let lit = lobby.loading_visible && usize::from(cartridge.index) < loading_screen::bullet_rounds(progress);
        background.set_if_neq(BackgroundColor(if lit { CARTRIDGE_LIT } else { CARTRIDGE_OFF }));
    }
    for (marker, mut image) in &mut ui.minimap_q {
        let handle = if marker.draft {
            &lobby.draft_minimap_image
        } else {
            &lobby.minimap_image
        };
        if image.image != *handle {
            image.image = handle.clone();
        }
    }
    if let Some(icons) = icons.as_deref() {
        for (crest, mut image) in &mut ui.crest_q {
            let symbol = (!hidden_armies::army_hidden(&lobby, crest.0 as usize))
                .then(|| faction_crest_symbol(slot_code(&lobby, crest.0), seat_uses_ai_crest(&lobby, crest.0)));
            apply_icon_symbol(&mut image, icons, symbol);
        }
        for (art, mut image) in &mut ui.loadout_img_q {
            apply_icon_symbol(&mut image, icons, loadout_art_symbol(&lobby, *art));
            let tint = loadout_art_tint(&lobby, *art);
            if image.color != tint {
                image.color = tint;
            }
        }
    }
    if lobby.backdrop_ready && lobby.backdrop_image != Handle::default() {
        for mut image in &mut ui.backdrop_q {
            if image.image != lobby.backdrop_image {
                image.image = lobby.backdrop_image.clone();
            }
        }
    }
    for (role, mut text, mut color) in &mut ui.text_q {
        let (value, tint) = role_text(&lobby, &maps, *role);
        let value = sanitize_display_name(&value);
        if text.0 != value {
            text.0 = value;
        }
        if color.0 != tint {
            color.0 = tint;
        }
    }

    if lobby.open || lobby.loading_visible {
        ctrl.ui_pointer_busy = true;
    }
}

/// M83: whether the lobby's buttons, rows, badges and labels are brought up to date this
/// frame: only while the lobby or its loading screen is on screen.
pub(crate) fn lobby_widgets_need_sync(open: bool, loading_visible: bool) -> bool {
    open || loading_visible
}

pub(crate) fn spawn_atmosphere(parent: &mut ChildSpawnerCommands<'_>) {
    parent.spawn((
        LobbyBackdrop,
        ImageNode {
            image_mode: NodeImageMode::Stretch,
            ..default()
        },
        Node {
            position_type: PositionType::Absolute,
            left: Val::Px(0.0),
            top: Val::Px(0.0),
            width: Val::Percent(100.0),
            height: Val::Percent(100.0),
            ..default()
        },
        FocusPolicy::Pass,
    ));
    parent.spawn((
        Node {
            position_type: PositionType::Absolute,
            left: Val::Px(0.0),
            top: Val::Px(0.0),
            width: Val::Percent(100.0),
            height: Val::Percent(100.0),
            ..default()
        },
        BackgroundColor(VIGNETTE),
        Vignette,
        FocusPolicy::Pass,
    ));
}

fn spawn_title_banner(root: &mut ChildSpawnerCommands<'_>) {
    root.spawn((
        Node {
            width: Val::Percent(100.0),
            height: Val::Px(58.0),
            flex_direction: FlexDirection::Row,
            align_items: AlignItems::Center,
            justify_content: JustifyContent::SpaceBetween,
            // The title stands over the names of the teams, the switch ends with the map.
            padding: UiRect::new(Val::Px(LOBBY_PANEL_PAD + 10.0), Val::Px(LOBBY_PANEL_PAD), Val::Px(4.0), Val::Px(4.0)),
            border: UiRect::all(Val::Px(2.0)),
            column_gap: Val::Px(16.0),
            ..default()
        },
        SteelBox::plated(Chrome::Auto),
        BackgroundColor(GUNMETAL_PANEL),
        BorderColor::all(STEEL_EDGE),
    ))
    .with_children(|banner| {
        label(banner, TITLE, 30.0, PAPER);
        host_mode::spawn_host_switch(banner);
        crate::net_status::spawn_ping_chip(banner);
    });
}

/// The column between the two rosters: a thin line, and halfway down it the arrows that swap the
/// sides, for whoever may.
fn spawn_versus_divider(parent: &mut ChildSpawnerCommands<'_>) {
    let column = Node {
        width: Val::Px(VERSUS_DIVIDER_W),
        flex_shrink: 0.0,
        flex_direction: FlexDirection::Column,
        align_items: AlignItems::Center,
        justify_content: JustifyContent::Center,
        row_gap: Val::Px(6.0),
        ..default()
    };
    let line = Node { width: Val::Px(1.0), flex_grow: 1.0, ..default() };
    parent.spawn(column).with_children(|d| {
        d.spawn((Skin::Hairline, line.clone(), BackgroundColor(Color::NONE)));
        d.spawn((
            Button,
            LobbyButton::SwapSides,
            ThemedButton::Tool,
            Hint::new("Swap sides", "The teams trade the ends of the map they start from."),
            Node {
                width: Val::Px(VERSUS_DIVIDER_W),
                height: Val::Px(SWAP_H),
                flex_direction: FlexDirection::Column,
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                row_gap: Val::Px(2.0),
                border: UiRect::all(Val::Px(1.0)),
                ..default()
            },
            BackgroundColor(ROW_BG),
            BorderColor::all(BRASS),
            FocusPolicy::Block,
        ))
        .with_children(|swap| {
            for left in [false, true] {
                swap.spawn((
                    Arrow { left },
                    Node { width: Val::Px(20.0), height: Val::Px(20.0), ..default() },
                    FocusPolicy::Pass,
                    Pickable::IGNORE,
                ));
            }
        });
        d.spawn((Skin::Hairline, line, BackgroundColor(Color::NONE)));
    });
}

/// BUG-144: a roster's header bar in its side's colour (steel-blue Allies, crimson-rust
/// Axis). BUG-298: title and colour follow the armies seated there
/// ([`team_sides::sync_team_header_colors`]).
fn spawn_team_header(parent: &mut ChildSpawnerCommands<'_>, team: u8, side: TeamSide) {
    parent
        .spawn((
            LobbyTeamHeader(team),
            Node {
                width: Val::Percent(100.0),
                height: Val::Px(34.0),
                flex_shrink: 0.0,
                flex_direction: FlexDirection::Row,
                justify_content: JustifyContent::SpaceBetween,
                align_items: AlignItems::Center,
                padding: UiRect::axes(Val::Px(12.0), Val::Px(0.0)),
                overflow: Overflow::clip(),
                ..default()
            },
            SteelBox::plated(Chrome::Plate(Plate::Banner)),
            BackgroundColor(side.color().with_alpha(0.88)),
            BorderColor::all(MILITARY_BRASS),
        ))
        .with_children(|bar| {
            plain_text(bar, &team_sides::team_title(team, side), 22.0, PAPER, LobbyTextRole::TeamTitle(team));
            plain_text(bar, "", 16.0, PAPER, LobbyTextRole::TeamRelation(team));
        });
    let line = Node { margin: UiRect::horizontal(Val::Px(12.0)), height: Val::Px(2.0), flex_shrink: 0.0, display: Display::None, ..default() };
    parent.spawn((team_sides::LobbyTeamLine(team), OnlyIn::Flat, Skin::SideLine(side.plate_side()), line, BackgroundColor(Color::NONE)));
}

fn spawn_team_column(root: &mut ChildSpawnerCommands<'_>, team: u8, side: TeamSide) {
    root.spawn((
        team_frame_node(),
        SteelBox::plated(Chrome::Plate(Plate::RivetedFrame)),
        BackgroundColor(PANEL_BG),
        BorderColor::all(STEEL_EDGE),
    ))
    .with_children(|frame| spawn_team_panel(frame, team, side));
}

fn spawn_team_panel(frame: &mut ChildSpawnerCommands<'_>, team: u8, side: TeamSide) {
    frame.spawn((
        LobbyRosterColumn(team),
        ListScroll::Roster(team),
        team_column_node(),
        // M75 (BUG-420): flat steel with a sharp tiled grain (`team_panels`), not a
        // retail frame sprite stretched over the whole column.
        crate::ui_chrome::NoChrome,
        BackgroundColor(team_panels::team_panel_base(side)),
    ))
    .with_children(|col| {
        spawn_team_header(col, team, side);
        for row in 0..4u8 {
            spawn_player_card(col, team_seat(team, row));
        }
        spawn_button(
            col,
            (LobbyButton::AddCpu(team), ThemedButton::Tool),
            "+ Add Computer Player",
            None,
            Val::Percent(100.0),
            34.0,
            16.0,
            ROW_BG,
            BRASS_DIM,
        );
        spawn_panel_scroll_tail(col);
        // M81: a soft radial shade under the rows (last child, drawn first).
        col.spawn((
            team_panels::LobbyPanelVignette,
            team_panels::panel_vignette_node(),
            crate::ui_chrome::NoChrome,
            ZIndex(-1),
            FocusPolicy::Pass,
            Pickable::IGNORE,
        ));
    });
}

/// Room under the last row of a wheel-scrolled panel ([`PanelScrollTail`]).
fn spawn_panel_scroll_tail(col: &mut ChildSpawnerCommands<'_>) {
    col.spawn((
        PanelScrollTail,
        Node {
            width: Val::Percent(100.0),
            height: Val::Px(PANEL_SCROLL_TAIL),
            flex_shrink: 0.0,
            ..default()
        },
        FocusPolicy::Pass,
        Pickable::IGNORE,
    ));
}

fn spawn_player_card(col: &mut ChildSpawnerCommands<'_>, slot: u8) {
    col.spawn((
        LobbySlotRow(slot),
        Node {
            width: Val::Percent(100.0),
            flex_direction: FlexDirection::Column,
            align_items: AlignItems::Stretch,
            flex_shrink: 0.0,
            padding: UiRect::axes(Val::Px(12.0), Val::Px(9.0)),
            row_gap: Val::Px(5.0),
            ..default()
        },
        SteelBox::plated(Chrome::Plate(Plate::Seat)),
        BackgroundColor(ROW_BG),
        BorderColor::all(STEEL_EDGE),
    ))
    .with_children(|card| {
        card.spawn(row_node(8.0)).with_children(|line| {
            // It points at the other team, from the corner nearest to it.
            if slot % 2 == 1 {
                spawn_switch_arrow(line, slot);
            }
            spawn_picture(line, SeatCrest(slot), 56.0);
            line.spawn((Node {
                flex_grow: 1.0,
                flex_basis: Val::Px(0.0),
                min_width: Val::Px(0.0),
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::FlexStart,
                justify_content: JustifyContent::Center,
                row_gap: Val::Px(3.0),
                ..default()
            },))
                .with_children(|info| {
                    // The crest says it too, and the button under it.
                    info.spawn((
                        FactionBadge(slot),
                        OnlyIn::Steel,
                        Node {
                            height: Val::Px(18.0),
                            padding: UiRect::axes(Val::Px(6.0), Val::Px(0.0)),
                            justify_content: JustifyContent::Center,
                            align_items: AlignItems::Center,
                            border: UiRect::all(Val::Px(1.0)),
                            ..default()
                        },
                        BackgroundColor(ALLIES),
                        BorderColor::all(STEEL_EDGE),
                    ))
                    .with_children(|badge| {
                        plain_text(badge, "SOV", 11.0, PAPER, LobbyTextRole::FactionBadge(slot));
                    });
                    seat_names::spawn_seat_name(info, slot);
                });
            if slot.is_multiple_of(2) {
                spawn_switch_arrow(line, slot);
            }
            let remove = (LobbyButton::Remove(slot), ThemedButton::Tool, Hint::line("Take this seat out."));
            let node = Node { align_self: AlignSelf::FlexStart, ..pick_node(Val::Px(SWITCH_ARROW_PX), 0.0) };
            line.spawn((Button, remove, node, BackgroundColor(AXIS), BorderColor::all(STEEL_EDGE), FocusPolicy::Block))
                .with_children(|b| pick_label(b, "\u{d7}", 22.0, ()));
        });
        card.spawn(row_node(PICK_GAP)).with_children(|line| {
            spawn_seat_pick(line, LobbyButton::Faction(slot), "Soviet", LobbyTextRole::Faction(slot), ALLIES);
            spawn_seat_pick(line, LobbyButton::Controller(slot), "Human", LobbyTextRole::Controller(slot), STEEL_EDGE);
        });
        card.spawn(row_node(PICK_GAP)).with_children(|line| {
            spawn_seat_pick(line, LobbyButton::Archetype(slot), "Standard AI", LobbyTextRole::Archetype(slot), BRASS);
            // Milestone 45b: the CPU seat's zero-cheat skill, `-` / `Lvl N (tier)` / `+` on one line.
            let half = Node { width: Val::Auto, flex_grow: 1.0, flex_basis: Val::Px(0.0), min_width: Val::Px(0.0), ..row_node(0.0) };
            line.spawn(half).with_children(|level| {
                spawn_level_step(level, LobbyButton::AiLevelDown(slot), "\u{2212}");
                spawn_pick(level, LobbyButton::AiLevel(slot), "Lvl 10 (Club)", LobbyTextRole::AiLevel(slot), BRASS, false);
                spawn_level_step(level, LobbyButton::AiLevelUp(slot), "+");
            });
        });
        card.spawn((
            SlotChipRow(slot),
            Node {
                width: Val::Percent(100.0),
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::FlexStart,
                row_gap: Val::Px(4.0),
                ..default()
            },
        ))
        .with_children(|chips| {
            chips.spawn(row_node(4.0)).with_children(|row| {
                for which in 0..3u8 {
                    spawn_loadout_tile(row, slot, which);
                }
            });
            chips.spawn(row_node(4.0)).with_children(|row| {
                for which in 3..6u8 {
                    spawn_loadout_tile(row, slot, which);
                }
            });
        });
        // Air tells one seat from the next; steel has a plate for each.
        card.spawn((OnlyIn::Flat, Node { height: Val::Px(10.0), display: Display::None, ..default() }));
    });
}

/// Room between two choices beside each other on a seat's card, and their height, px.
const PICK_GAP: f32 = 14.0;
const PICK_H: f32 = 28.0;
const PICK_FONT: f32 = 15.0;

fn pick_node(width: Val, pad: f32) -> Node {
    Node {
        width,
        height: Val::Px(PICK_H),
        flex_shrink: 0.0,
        justify_content: JustifyContent::Center,
        align_items: AlignItems::Center,
        padding: UiRect::horizontal(Val::Px(pad)),
        border: UiRect::bottom(Val::Px(1.0)),
        overflow: Overflow::clip(),
        ..default()
    }
}

fn pick_label(b: &mut ChildSpawnerCommands<'_>, label: &str, size: f32, role: impl Bundle) {
    b.spawn((
        Text::new(label),
        TextFont { font_size: FontSize::Px(size), ..default() },
        TextColor(BUTTON_TEXT),
        TextLayout::linebreak(LineBreak::NoWrap),
        LobbyLabelFit { base: size },
        Face::Strong,
        FocusPolicy::Pass,
        Pickable::IGNORE,
        role,
    ));
}

/// What is chosen on a seat's card: words on a ruled line, half as wide as the card, with an arrow at
/// the end that says there is more to choose from.
fn spawn_seat_pick(line: &mut ChildSpawnerCommands<'_>, button: LobbyButton, label: &str, role: LobbyTextRole, edge: Color) {
    spawn_pick(line, button, label, role, edge, true);
}

fn spawn_pick(line: &mut ChildSpawnerCommands<'_>, button: LobbyButton, label: &str, role: LobbyTextRole, edge: Color, arrow: bool) {
    // Beside an arrow the words begin where their line does.
    let pad = if arrow { 0.0 } else { 2.0 };
    let node = Node { flex_grow: 1.0, flex_shrink: 1.0, flex_basis: Val::Px(0.0), min_width: Val::Px(0.0), ..pick_node(Val::Auto, pad) };
    line.spawn((Button, button, ThemedButton::Pick, node, BackgroundColor(ROW_BG), BorderColor::all(edge), FocusPolicy::Block)).with_children(|b| {
        pick_label(b, label, PICK_FONT, role);
        if arrow {
            b.spawn((
                OnlyIn::Flat,
                Node { display: Display::None, margin: UiRect { left: Val::Auto, right: Val::Px(2.0), ..default() }, ..default() },
                Pickable::IGNORE,
                Text::new("\u{203a}"),
                TextFont { font_size: FontSize::Px(18.0), ..default() },
                TextColor(BRASS),
                Face::Display,
                FocusPolicy::Pass,
            ));
        }
    });
}

/// One level up or down, at an end of the line the level stands on.
fn spawn_level_step(level: &mut ChildSpawnerCommands<'_>, button: LobbyButton, label: &str) {
    let node = pick_node(Val::Px(28.0), 0.0);
    level
        .spawn((Button, button, ThemedButton::Pick, node, BackgroundColor(ROW_BG), BorderColor::all(BRASS_DIM), FocusPolicy::Block))
        .with_children(|b| pick_label(b, label, 18.0, ()));
}

/// The small arrow that sends seat `slot` to the other team.
fn spawn_switch_arrow(line: &mut ChildSpawnerCommands<'_>, slot: u8) {
    line.spawn((
        Button,
        LobbyButton::Team(slot),
        ThemedButton::Tool,
        Node {
            width: Val::Px(SWITCH_ARROW_PX),
            height: Val::Px(SWITCH_ARROW_PX),
            flex_shrink: 0.0,
            align_self: AlignSelf::FlexStart,
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
            border: UiRect::all(Val::Px(1.5)),
            overflow: Overflow::clip(),
            ..default()
        },
        BackgroundColor(ROW_BG),
        BorderColor::all(BRASS),
        FocusPolicy::Block,
    ))
    .with_children(|b| {
        b.spawn((
            Arrow { left: slot % 2 == 1 },
            Node { width: Val::Px(18.0), height: Val::Px(18.0), ..default() },
            FocusPolicy::Pass,
            Pickable::IGNORE,
        ));
    });
}

fn spawn_loadout_tile(parent: &mut ChildSpawnerCommands<'_>, slot: u8, which: u8) {
    let commander = which < 3;
    let (outer, picture) =
        if commander { (CHIP_COMMANDER_H, CHIP_PORTRAIT) } else { (CHIP_BULLETIN_H, CHIP_BULLETIN_ICON) };
    debug_assert!(chip_stack_height(commander) <= outer);
    debug_assert!(CHIP_FONT * 1.2 * CHIP_LABEL_LINES as f32 <= CHIP_LABEL_H);
    parent
        .spawn((
            Button,
            LobbyButton::LoadoutChip { slot, which },
            ThemedButton::Kit(Side::Neutral),
            Chrome::Slot(Side::Neutral),
            Node {
                // The commanders share the card; a bulletin is as wide as it is high.
                flex_grow: if commander { 1.0 } else { 0.0 },
                flex_shrink: 1.0,
                flex_basis: Val::Px(if commander { 0.0 } else { outer }),
                min_width: Val::Px(0.0),
                height: Val::Px(outer),
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Center,
                justify_content: if commander { JustifyContent::SpaceBetween } else { JustifyContent::Center },
                overflow: Overflow::clip(),
                border: UiRect::all(Val::Px(CHIP_BORDER)),
                padding: UiRect::all(Val::Px(CHIP_PAD)),
                row_gap: Val::Px(CHIP_GAP),
                ..default()
            },
            Hint::default(),
            BackgroundColor(FIELD_BG),
            BorderColor::all(BRASS_DIM),
            FocusPolicy::Block,
        ))
        .with_children(|tile| {
            spawn_framed_picture(tile, LoadoutArt::Chip { slot, which }, picture);
            if !commander {
                return;
            }
            let band = Node {
                width: Val::Percent(100.0),
                height: Val::Px(CHIP_LABEL_H),
                min_width: Val::Px(0.0),
                overflow: Overflow::clip(),
                flex_shrink: 0.0,
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            };
            tile.spawn((band, FocusPolicy::Pass)).with_children(|band| {
                band.spawn((
                    Text::new(""),
                    TextFont {
                        font_size: FontSize::Px(CHIP_FONT),
                        ..default()
                    },
                    TextColor(MUTED),
                    Face::Strong,
                    TextLayout::new(Justify::Center, LineBreak::NoWrap),
                    LobbyTextRole::LoadoutChipText { slot, which },
                    BodyText,
                    FocusPolicy::Pass,
                    Pickable::IGNORE,
                ));
            });
        });
}

fn spawn_minimap(parent: &mut ChildSpawnerCommands<'_>, draft: bool, size: f32) {
    spawn_minimap_with(parent, draft, size, false);
}

/// Wood-and-steel border of the retail map frame around the preview.
const MAP_FRAME_PAD: f32 = 16.0;
/// The line round it in a flat theme, where the picture has the room of the frame as well.
const MAP_OUTLINE: f32 = 1.0;

/// The frame of a map preview; the sidebar's follows the window ([`match_pane::map_size`]).
#[derive(Component)]
pub struct LobbyMapFrame {
    sidebar: bool,
}

/// The lobby minimap frame; `start_spots` lays the Team Pick start markers over it.
fn spawn_minimap_with(parent: &mut ChildSpawnerCommands<'_>, draft: bool, size: f32, start_spots: bool) {
    parent
        .spawn((
            LobbyMapFrame { sidebar: start_spots },
            Skin::Map,
            Chrome::Plate(Plate::MapFrame),
            Node {
                width: Val::Px(size + 2.0 * MAP_FRAME_PAD),
                height: Val::Px(size + 2.0 * MAP_FRAME_PAD),
                flex_shrink: 0.0,
                align_self: AlignSelf::Center,
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                border: UiRect::all(Val::Px(MAP_OUTLINE)),
                ..default()
            },
            BackgroundColor(MAP_BED),
            BorderColor::all(STEEL_EDGE),
        ))
        .with_children(|frame| {
            frame.spawn((
                LobbyMinimapImage { draft },
                ImageNode {
                    image_mode: NodeImageMode::Stretch,
                    ..default()
                },
                Node {
                    width: Val::Px(size),
                    height: Val::Px(size),
                    flex_shrink: 0.0,
                    ..default()
                },
                BackgroundColor(Color::srgb(0.05, 0.07, 0.05)),
                FocusPolicy::Pass,
            ))
            .with_children(|image| {
                if start_spots {
                    spawn_enemy_starts(image);
                    spawn_start_spot_markers(image);
                }
            });
        });
}

/// A picture `height` px tall at its sprite's own aspect ratio, so portraits never stretch.
fn spawn_picture(parent: &mut ChildSpawnerCommands<'_>, marker: impl Bundle, height: f32) {
    parent.spawn((
        marker,
        ImageNode::default(),
        Node {
            height: Val::Px(height),
            flex_shrink: 0.0,
            ..default()
        },
        FocusPolicy::Pass,
    ));
}

/// [`spawn_picture`] inside the retail item bezel.
fn spawn_framed_picture(parent: &mut ChildSpawnerCommands<'_>, marker: impl Bundle, height: f32) {
    parent
        .spawn((
            Skin::Frame,
            Chrome::Plate(Plate::Bezel),
            Node {
                height: Val::Px(height + 2.0 * PICTURE_FRAME_PAD),
                padding: UiRect::all(Val::Px(PICTURE_FRAME_PAD - 1.0)),
                border: UiRect::all(Val::Px(1.0)),
                flex_shrink: 0.0,
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            },
            BackgroundColor(Color::srgba(0.04, 0.045, 0.05, 0.80)),
            BorderColor::all(Color::NONE),
            FocusPolicy::Pass,
        ))
        .with_children(|frame| spawn_picture(frame, marker, height));
}

fn spawn_parchment_block(parent: &mut ChildSpawnerCommands<'_>, role: LobbyTextRole, size: f32) {
    parent
        .spawn((
            Node {
                width: Val::Percent(100.0),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                padding: UiRect::axes(Val::Px(12.0), Val::Px(6.0)),
                ..default()
            },
            Chrome::Plate(Plate::PaperStrip),
            BackgroundColor(PARCHMENT),
            BorderColor::all(PARCHMENT_DARK),
        ))
        .with_children(|paper| {
            paper.spawn((
                Text::new(""),
                TextFont { font_size: FontSize::Px(size), ..default() },
                TextColor(INK),
                TextLayout::justify(Justify::Center),
                role,
                PaperText,
                FocusPolicy::Pass,
            ));
        });
}

fn spawn_map_modal(root: &mut ChildSpawnerCommands<'_>) {
    root.spawn((
        LobbyOverlayLayer::MapModal,
        Node {
            position_type: PositionType::Absolute,
            left: Val::Px(0.0),
            top: Val::Px(0.0),
            width: Val::Percent(100.0),
            height: Val::Percent(100.0),
            display: Display::None,
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
            ..default()
        },
        BackgroundColor(MODAL_SCRIM),
        ZIndex(8),
        GlobalZIndex(205),
        FocusPolicy::Block,
    ))
    .with_children(|scrim| {
        scrim
            .spawn((
                // M81: a click on the scrim round this panel closes the picker
                // ([`close_map_picker_on_outside_click`]).
                LobbyMapModalPanel,
                Node {
                    width: Val::Percent(86.0),
                    height: Val::Percent(88.0),
                    flex_direction: FlexDirection::Column,
                    align_items: AlignItems::Stretch,
                    padding: UiRect::all(Val::Px(12.0)),
                    border: UiRect::all(Val::Px(2.0)),
                    row_gap: Val::Px(6.0),
                    ..default()
                },
                BackgroundColor(PANEL_BG),
                BorderColor::all(BRASS_DIM),
            ))
            .with_children(|modal| {
                heading(modal, "SELECT MAP");
                plain_text(modal, "", 12.0, MUTED, LobbyTextRole::MapCount);
                spawn_filter_row(
                    modal,
                    &[
                        (LobbyButton::Players(0), LobbyTextRole::FilterPlayers(0)),
                        (LobbyButton::Players(2), LobbyTextRole::FilterPlayers(2)),
                        (LobbyButton::Players(4), LobbyTextRole::FilterPlayers(4)),
                        (LobbyButton::Players(6), LobbyTextRole::FilterPlayers(6)),
                        (LobbyButton::Players(8), LobbyTextRole::FilterPlayers(8)),
                    ],
                );
                // Lower bar: climate, then the two source toggles. `Automatch` composes
                // with the size row above (a size tab becomes that ranked queue).
                spawn_filter_row(modal, MAP_BROWSER_LOWER_FILTERS);
                // `min_height: 0` lets the list shrink below its rows inside the
                // column, so it scrolls with the wheel instead of pushing the preview
                // off the modal.
                modal
                    .spawn((
                        ListScroll::Maps,
                        ScrollPosition::default(),
                        Node {
                            width: Val::Percent(100.0),
                            flex_grow: 1.0,
                            flex_shrink: 1.0,
                            min_height: Val::Px(0.0),
                            flex_direction: FlexDirection::Column,
                            align_items: AlignItems::Stretch,
                            overflow: Overflow::scroll_y(),
                            row_gap: Val::Px(LOADOUT_SCROLL_GAP),
                            ..default()
                        },
                    ))
                    .with_children(|list| {
                        for row in 0..PAGE_SIZE as u8 {
                            spawn_button(
                                list,
                                LobbyButton::Map(row),
                                "",
                                Some(LobbyTextRole::MapLine(row)),
                                Val::Percent(100.0),
                                28.0,
                                13.0,
                                ROW_BG,
                                STEEL_EDGE,
                            );
                        }
                    });
                modal.spawn(row_node(6.0)).with_children(|pager| {
                    spawn_button(
                        pager,
                        LobbyButton::Prev,
                        "< Prev",
                        None,
                        Val::Px(92.0),
                        28.0,
                        13.0,
                        ROW_BG,
                        STEEL_EDGE,
                    );
                    plain_text(pager, "1 / 1", 13.0, PAPER, LobbyTextRole::Page);
                    spawn_button(
                        pager,
                        LobbyButton::Next,
                        "Next >",
                        None,
                        Val::Px(92.0),
                        28.0,
                        13.0,
                        ROW_BG,
                        STEEL_EDGE,
                    );
                });
                modal.spawn(row_node(8.0)).with_children(|preview| {
                    preview
                        .spawn((Node {
                            width: Val::Px(230.0),
                            height: Val::Px(230.0),
                            flex_shrink: 0.0,
                            justify_content: JustifyContent::Center,
                            align_items: AlignItems::Center,
                            ..default()
                        },))
                        .with_children(|map| {
                            spawn_minimap(map, true, 210.0);
                        });
                    preview
                        .spawn((
                            Node {
                                flex_grow: 1.0,
                                height: Val::Px(230.0),
                                flex_direction: FlexDirection::Column,
                                justify_content: JustifyContent::Center,
                                padding: UiRect::all(Val::Px(10.0)),
                                border: UiRect::all(Val::Px(2.0)),
                                row_gap: Val::Px(4.0),
                                ..default()
                            },
                            BackgroundColor(PARCHMENT),
                            BorderColor::all(PARCHMENT_DARK),
                        ))
                        .with_children(|info| {
                            plain_text(info, "", 15.0, INK, LobbyTextRole::MapInfoName);
                            plain_text(info, "", 14.0, INK, LobbyTextRole::MapInfoPlayers);
                            plain_text(info, "", 14.0, INK, LobbyTextRole::MapInfoClimate);
                        });
                    preview
                        .spawn((Node {
                            width: Val::Px(120.0),
                            height: Val::Px(230.0),
                            flex_direction: FlexDirection::Column,
                            justify_content: JustifyContent::SpaceBetween,
                            ..default()
                        },))
                        .with_children(|actions| {
                            // M81: no Confirm button. A click on a map selects it at
                            // once; Close, Esc or a click outside keeps it.
                            label(actions, MAP_PICKER_HINT, 12.0, MUTED);
                            spawn_button(
                                actions,
                                LobbyButton::MapCancel,
                                "Close",
                                None,
                                Val::Percent(100.0),
                                40.0,
                                14.0,
                                PLATE_BG,
                                STEEL_EDGE,
                            );
                        });
                });
            });
    });
}

/// Saved replays: newest first, `[Auto]` or `[Saved]`, with Watch / Rename / Delete.
fn spawn_replays_modal(root: &mut ChildSpawnerCommands<'_>) {
    root.spawn((
        LobbyOverlayLayer::ReplaysModal,
        Node {
            position_type: PositionType::Absolute,
            left: Val::Px(0.0),
            top: Val::Px(0.0),
            width: Val::Percent(100.0),
            height: Val::Percent(100.0),
            display: Display::None,
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
            ..default()
        },
        BackgroundColor(MODAL_SCRIM),
        ZIndex(208),
        GlobalZIndex(208),
        FocusPolicy::Block,
    ))
    .with_children(|scrim| {
        scrim
            .spawn((
                Node {
                    width: Val::Px(1180.0),
                    max_width: Val::Percent(94.0),
                    height: Val::Percent(91.0),
                    flex_direction: FlexDirection::Column,
                    align_items: AlignItems::Stretch,
                    padding: UiRect::all(Val::Px(FRAME_PX + 10.0)),
                    row_gap: Val::Px(6.0),
                    ..default()
                },
                Chrome::Plate(Plate::RivetedFrame),
                BackgroundColor(PANEL_BG),
                BorderColor::all(STEEL_EDGE),
            ))
            .with_children(|modal| {
                spawn_paper_header(modal, "REPLAYS");
                plain_text(modal, "", 12.0, MUTED, LobbyTextRole::ReplaysSummary);
                modal
                    .spawn(Node {
                        width: Val::Percent(100.0),
                        flex_grow: 1.0,
                        flex_basis: Val::Px(0.0),
                        min_height: Val::Px(0.0),
                        column_gap: Val::Px(10.0),
                        ..default()
                    })
                    .with_children(|panes| {
                        panes
                            .spawn((
                                ListScroll::Replays,
                                ScrollPosition::default(),
                                Node {
                                    flex_grow: 1.0,
                                    flex_basis: Val::Px(0.0),
                                    min_width: Val::Px(0.0),
                                    min_height: Val::Px(0.0),
                                    flex_direction: FlexDirection::Column,
                                    align_items: AlignItems::Stretch,
                                    overflow: Overflow::scroll_y(),
                                    row_gap: Val::Px(LOADOUT_SCROLL_GAP),
                                    ..default()
                                },
                            ))
                            .with_children(|list| {
                                for row in 0..REPLAY_ROWS as u8 {
                                    spawn_button(
                                        list,
                                        LobbyButton::ReplayRow(row),
                                        "",
                                        Some(LobbyTextRole::ReplayLine(row)),
                                        Val::Percent(100.0),
                                        28.0,
                                        13.0,
                                        ROW_BG,
                                        STEEL_EDGE,
                                    );
                                }
                            });
                        crate::replay_takeover::spawn_replay_details(panes);
                    });
                plain_text(modal, "", 13.0, BRASS, LobbyTextRole::ReplayRenameText);
                modal.spawn(row_node(6.0)).with_children(|actions| {
                    for (button, caption) in [
                        (LobbyButton::ReplayRename, "Rename"),
                        (LobbyButton::ReplayDelete, "Delete"),
                        (LobbyButton::ReplayFolder, "Open Replays Folder"),
                    ] {
                        let width = if button == LobbyButton::ReplayFolder { 210.0 } else { 140.0 };
                        spawn_button(
                            actions,
                            button,
                            caption,
                            None,
                            Val::Px(width),
                            36.0,
                            14.0,
                            ROW_BG,
                            BRASS,
                        );
                    }
                    actions.spawn(Node {
                        flex_grow: 1.0,
                        ..default()
                    });
                    spawn_button(
                        actions,
                        LobbyButton::CloseReplays,
                        "Close",
                        None,
                        Val::Px(184.0),
                        40.0,
                        15.0,
                        PLATE_BG,
                        STEEL_EDGE,
                    );
                });
            });
    });
}

/// A sheet's title on torn dossier paper.
pub(crate) fn spawn_paper_header(parent: &mut ChildSpawnerCommands<'_>, text: &str) {
    parent
        .spawn((
            Chrome::Plate(Plate::PaperStrip),
            Node {
                width: Val::Percent(100.0),
                height: Val::Px(40.0),
                flex_shrink: 0.0,
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            },
            BackgroundColor(PARCHMENT),
        ))
        .with_children(|bar| {
            bar.spawn((
                Text::new(text),
                TextFont { font_size: FontSize::Px(20.0), ..default() },
                TextColor(INK),
                PaperText,
                FocusPolicy::Pass,
            ));
        });
}

fn spawn_loadout_modal(root: &mut ChildSpawnerCommands<'_>) {
    root.spawn((
        LobbyOverlayLayer::LoadoutModal,
        loadout_slots::scrim_node(),
        BackgroundColor(loadout_slots::SCRIM),
        ZIndex(210),
        GlobalZIndex(210),
        FocusPolicy::Block,
    ))
    .with_children(|scrim| {
        scrim
            .spawn(loadout_slots::frame())
            .with_children(|modal| {
                loadout_slots::spawn_header(modal);
                loadout_slots::spawn_army_bar(modal);
                loadout_slots::spawn_slot_bar(modal);
                modal
                    .spawn(loadout_picker_body_node())
                    .with_children(|body| {
                        body.spawn(loadout_list_column_node())
                            .with_children(|column| {
                                column
                                    .spawn(loadout_scroll_row_node())
                                    .with_children(|row| {
                                        row.spawn((
                                            Button,
                                            LobbyButton::LoadoutScroll,
                                            LoadoutPickerScroll,
                                            ScrollPosition::default(),
                                            loadout_scroll_node(),
                                            ThemedButton::Bare,
                                            BackgroundColor(Color::NONE),
                                            BorderColor::all(Color::NONE),
                                            FocusPolicy::Block,
                                        ))
                                        .with_children(
                                            |scroll| {
                                                scroll
                                                    .spawn((
                                                        LoadoutCommanderPane,
                                                        loadout_card_grid_node(),
                                                    ))
                                                    .with_children(|grid| {
                                                        for index in 0..COMMANDER_SLOTS as u8 {
                                                            spawn_loadout_card(grid, index);
                                                        }
                                                    });
                                                for tier in 0..TIER_COUNT {
                                                    spawn_bulletin_tier(scroll, tier as u8);
                                                }
                                            },
                                        );
                                        loadout_slots::spawn_rail(row);
                                    });
                            });
                        loadout_dossier::spawn_dossier(body);
                    });
                loadout_slots::spawn_footer(modal);
            });
        // A flat theme has the painting behind it, well in the dark.
        let whole = || Node { display: Display::None, ..war_room::whole() };
        let unseen = || (OnlyIn::Flat, FocusPolicy::Pass, Pickable::IGNORE);
        let wall = ImageNode { image_mode: NodeImageMode::Stretch, ..default() };
        scrim.spawn((LobbyBackdrop, wall, whole(), ZIndex(-2), unseen()));
        scrim.spawn((Skin::Shade, whole(), BackgroundColor(Color::NONE), ZIndex(-1), unseen())).with_children(|shade| {
            Veil::Top.spawn(shade, Val::Px(420.0));
            Veil::Right.spawn(shade, Val::Percent(60.0));
        });
    });
}

/// One army card's width in the picker, px.
pub(crate) const FACTION_CARD_W: f32 = 150.0;
/// The picker's least width: five cards, four 8 px gaps, padding and border.
pub(crate) const FACTION_PICKER_MIN_W: f32 = 5.0 * FACTION_CARD_W + 4.0 * 8.0 + 2.0 * 14.0 + 2.0 * 2.0;

/// The row of army cards in the picker (one row, never wrapped).
#[derive(Component)]
pub struct FactionPickerRow;

/// Army picker: one card per faction, opened from a seat's faction button.
fn spawn_faction_modal(root: &mut ChildSpawnerCommands<'_>, icons: &UiIconBank) {
    root.spawn((
        LobbyOverlayLayer::FactionModal,
        Node {
            position_type: PositionType::Absolute,
            left: Val::Px(0.0),
            top: Val::Px(0.0),
            width: Val::Percent(100.0),
            height: Val::Percent(100.0),
            display: Display::None,
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
            ..default()
        },
        BackgroundColor(MODAL_SCRIM),
        ZIndex(212),
        GlobalZIndex(212),
        FocusPolicy::Block,
    ))
    .with_children(|scrim| {
        scrim
            .spawn((
                Node {
                    flex_direction: FlexDirection::Column,
                    align_items: AlignItems::Center,
                    padding: UiRect::all(Val::Px(14.0)),
                    border: UiRect::all(Val::Px(2.0)),
                    row_gap: Val::Px(10.0),
                    // Wide enough for five 150 px cards and their gaps.
                    min_width: Val::Px(FACTION_PICKER_MIN_W),
                    max_width: Val::Percent(98.0),
                    ..default()
                },
                BackgroundColor(Color::srgb(0.07, 0.075, 0.08)),
                BorderColor::all(BRASS),
            ))
            .with_children(|modal| {
                plain_text(
                    modal,
                    "SELECT ARMY",
                    18.0,
                    BRASS,
                    LobbyTextRole::FactionPickerTitle,
                );
                // M75 (BUG-420): all five armies on one row; the cards narrow before
                // they would wrap the fifth onto a row of its own.
                modal
                    .spawn((
                        FactionPickerRow,
                        Node {
                            flex_direction: FlexDirection::Row,
                            flex_wrap: FlexWrap::NoWrap,
                            justify_content: JustifyContent::Center,
                            column_gap: Val::Px(8.0),
                            row_gap: Val::Px(8.0),
                            ..default()
                        },
                    ))
                    .with_children(|row| {
                        for (index, faction) in Faction::all().into_iter().enumerate() {
                            spawn_faction_card(row, icons, index as u8, faction);
                        }
                    });
                spawn_button(
                    modal,
                    LobbyButton::CloseFactionPicker,
                    "Cancel",
                    None,
                    Val::Px(120.0),
                    32.0,
                    14.0,
                    ROW_BG,
                    BRASS,
                );
            });
    });
}

fn spawn_faction_card(
    parent: &mut ChildSpawnerCommands<'_>,
    icons: &UiIconBank,
    index: u8,
    faction: Faction,
) {
    let side = if faction.is_allies() {
        "Allies"
    } else {
        "Axis"
    };
    let commanders = faction.default_commanders().len();
    parent
        .spawn((
            Button,
            LobbyButton::FactionPick(index),
            Node {
                width: Val::Px(FACTION_CARD_W),
                min_width: Val::Px(0.0),
                flex_shrink: 1.0,
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Center,
                padding: UiRect::all(Val::Px(8.0)),
                border: UiRect::all(Val::Px(2.0)),
                row_gap: Val::Px(4.0),
                ..default()
            },
            BackgroundColor(ROW_BG),
            BorderColor::all(STEEL_EDGE),
            FocusPolicy::Block,
        ))
        .with_children(|card| {
            let crest_node = Node {
                width: Val::Px(96.0),
                height: Val::Px(96.0),
                flex_shrink: 0.0,
                ..default()
            };
            match icons.get(faction_crest_symbol(faction.code(), false)) {
                Some(image) => {
                    card.spawn((ImageNode::new(image), crest_node, Pickable::IGNORE));
                }
                None => {
                    card.spawn((crest_node, Pickable::IGNORE));
                }
            }
            label(card, faction_label(faction.code()), 15.0, PAPER);
            label(card, side, 11.0, BRASS);
            label(card, &format!("{commanders} commanders"), 10.0, MUTED);
        });
}

/// Row under the equipped slots. `flex_basis: 0` plus `min_height: 0` takes the
/// leftover modal height instead of the list's content height.
fn loadout_picker_body_node() -> Node {
    Node {
        width: Val::Percent(100.0),
        flex_grow: 1.0,
        flex_shrink: 1.0,
        flex_basis: Val::Px(0.0),
        min_height: Val::Px(0.0),
        overflow: Overflow::clip_y(),
        flex_direction: FlexDirection::Row,
        align_items: AlignItems::Stretch,
        column_gap: Val::Px(16.0),
        ..default()
    }
}

/// Flex column that owns the scroller. Bounded by the body row, and itself
/// `min_height: 0`, so the scroller clips instead of stretching the modal.
fn loadout_list_column_node() -> Node {
    Node {
        flex_grow: 1.0,
        flex_shrink: 1.0,
        flex_basis: Val::Px(0.0),
        min_width: Val::Px(0.0),
        min_height: Val::Px(0.0),
        height: Val::Percent(100.0),
        max_height: Val::Percent(100.0),
        flex_direction: FlexDirection::Column,
        align_items: AlignItems::Stretch,
        overflow: Overflow::clip_y(),
        ..default()
    }
}

fn loadout_scroll_row_node() -> Node {
    Node {
        width: Val::Percent(100.0),
        height: Val::Percent(100.0),
        flex_grow: 1.0,
        flex_shrink: 1.0,
        flex_basis: Val::Px(0.0),
        min_height: Val::Px(0.0),
        flex_direction: FlexDirection::Row,
        align_items: AlignItems::Stretch,
        column_gap: Val::Px(6.0),
        overflow: Overflow::clip_y(),
        ..default()
    }
}

fn loadout_scroll_node() -> Node {
    Node {
        width: Val::Percent(100.0),
        height: Val::Percent(100.0),
        flex_grow: 1.0,
        flex_shrink: 1.0,
        flex_basis: Val::Px(0.0),
        min_width: Val::Px(0.0),
        min_height: Val::Px(0.0),
        flex_direction: FlexDirection::Column,
        align_items: AlignItems::Stretch,
        row_gap: Val::Px(LOADOUT_SCROLL_GAP),
        overflow: Overflow::scroll_y(),
        ..default()
    }
}

fn loadout_card_grid_node() -> Node {
    Node {
        width: Val::Percent(100.0),
        flex_shrink: 0.0,
        flex_direction: FlexDirection::Row,
        flex_wrap: FlexWrap::Wrap,
        align_content: AlignContent::FlexStart,
        align_items: AlignItems::Stretch,
        column_gap: Val::Px(8.0),
        row_gap: Val::Px(8.0),
        ..default()
    }
}

fn spawn_bulletin_tier(parent: &mut ChildSpawnerCommands<'_>, tier: u8) {
    parent
        .spawn((
            LoadoutTierPane(tier),
            Node {
                width: Val::Percent(100.0),
                flex_shrink: 0.0,
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Stretch,
                row_gap: Val::Px(6.0),
                ..default()
            },
        ))
        .with_children(|section| {
            section
                .spawn((
                    Node {
                        width: Val::Percent(100.0),
                        flex_shrink: 0.0,
                        padding: UiRect::axes(Val::Px(8.0), Val::Px(5.0)),
                        margin: UiRect::top(Val::Px(4.0)),
                        border: UiRect::left(Val::Px(3.0)),
                        ..default()
                    },
                    SteelBox::plain(),
                    BackgroundColor(Color::srgb(0.16, 0.12, 0.05)),
                    BorderColor::all(GOLD),
                ))
                .with_children(|bar| {
                    plain_text(
                        bar,
                        BULLETIN_TIERS[tier as usize].title,
                        16.0,
                        GOLD,
                        LobbyTextRole::LoadoutTier(tier),
                    );
                });
            section
                .spawn(loadout_card_grid_node())
                .with_children(|grid| {
                    for local in 0..TIER_SLOTS {
                        spawn_loadout_card(grid, bulletin_card_index(tier as usize, local));
                    }
                });
        });
}

fn spawn_loadout_context_menu(root: &mut ChildSpawnerCommands<'_>) {
    root.spawn((
        LobbyOverlayLayer::LoadoutContextMenu,
        Node {
            position_type: PositionType::Absolute,
            left: Val::Px(0.0),
            top: Val::Px(0.0),
            width: Val::Percent(100.0),
            height: Val::Percent(100.0),
            display: Display::None,
            ..default()
        },
        BackgroundColor(Color::srgba(0.0, 0.0, 0.0, 0.0)),
        ZIndex(220),
        GlobalZIndex(220),
        FocusPolicy::Block,
    ))
    .with_children(|scrim| {
        scrim.spawn((
            Button,
            LobbyButton::LoadoutContextCancel,
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                top: Val::Px(0.0),
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                ..default()
            },
            BackgroundColor(Color::srgba(0.0, 0.0, 0.0, 0.01)),
            BorderColor::all(Color::srgba(0.0, 0.0, 0.0, 0.0)),
            FocusPolicy::Block,
        ));
        scrim
            .spawn((
                Node {
                    position_type: PositionType::Absolute,
                    right: Val::Percent(8.0),
                    top: Val::Percent(18.0),
                    width: Val::Px(220.0),
                    flex_direction: FlexDirection::Column,
                    padding: UiRect::all(Val::Px(8.0)),
                    border: UiRect::all(Val::Px(2.0)),
                    row_gap: Val::Px(4.0),
                    ..default()
                },
                BackgroundColor(Color::srgb(0.07, 0.075, 0.08)),
                BorderColor::all(GOLD),
                FocusPolicy::Block,
                ZIndex(2),
            ))
            .with_children(|menu| {
                label(menu, "EQUIP INTO", 12.0, GOLD);
                for (slot, name) in ["Equip Slot 1", "Equip Slot 2", "Equip Slot 3"]
                    .into_iter()
                    .enumerate()
                {
                    spawn_button(
                        menu,
                        LobbyButton::LoadoutContextSlot(slot as u8),
                        name,
                        None,
                        Val::Percent(100.0),
                        28.0,
                        13.0,
                        ROW_BG,
                        GOLD,
                    );
                }
                spawn_button(
                    menu,
                    LobbyButton::LoadoutContextUnequip,
                    "Unequip",
                    None,
                    Val::Percent(100.0),
                    28.0,
                    13.0,
                    ROW_BG,
                    BRASS,
                );
                spawn_button(
                    menu,
                    LobbyButton::LoadoutContextCancel,
                    "Cancel",
                    None,
                    Val::Percent(100.0),
                    28.0,
                    13.0,
                    ROW_BG,
                    STEEL_EDGE,
                );
            });
    });
}

/// Stacking layer of the AI personality scrim and its full-screen close button.
const ARCHETYPE_MENU_Z: i32 = 206;
/// The personality list panel sits one global layer above the scrim. Bevy sorts
/// UI stacking roots by `(GlobalZIndex, ZIndex)`: at the scrim's own layer the panel
/// (`ZIndex(2)`) sorted under the scrim (`ZIndex(206)`), so the invisible close button
/// took every click meant for a personality and the seat stayed Standard.
const ARCHETYPE_PANEL_Z: i32 = ARCHETYPE_MENU_Z + 1;

fn spawn_archetype_menu(root: &mut ChildSpawnerCommands<'_>) {
    root.spawn((
        LobbyOverlayLayer::ArchetypeMenu,
        Node {
            position_type: PositionType::Absolute,
            left: Val::Px(0.0),
            top: Val::Px(0.0),
            width: Val::Percent(100.0),
            height: Val::Percent(100.0),
            display: Display::None,
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
            ..default()
        },
        BackgroundColor(Color::srgba(0.02, 0.02, 0.025, 0.35)),
        ZIndex(ARCHETYPE_MENU_Z),
        GlobalZIndex(ARCHETYPE_MENU_Z),
        FocusPolicy::Block,
    ))
    .with_children(|scrim| {
        scrim.spawn((
            Button,
            LobbyButton::CloseArchetypeMenu,
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                top: Val::Px(0.0),
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                ..default()
            },
            BackgroundColor(Color::srgba(0.0, 0.0, 0.0, 0.01)),
            BorderColor::all(Color::srgba(0.0, 0.0, 0.0, 0.0)),
            FocusPolicy::Block,
        ));
        scrim
            .spawn((
                Node {
                    width: Val::Px(360.0),
                    max_height: Val::Percent(70.0),
                    flex_direction: FlexDirection::Column,
                    padding: UiRect::all(Val::Px(10.0)),
                    border: UiRect::all(Val::Px(2.0)),
                    row_gap: Val::Px(6.0),
                    ..default()
                },
                BackgroundColor(Color::srgb(0.07, 0.075, 0.08)),
                BorderColor::all(BRASS),
                FocusPolicy::Block,
                ZIndex(2),
                GlobalZIndex(ARCHETYPE_PANEL_Z),
            ))
            .with_children(|panel| {
                label(panel, "AI GENERAL", 16.0, BRASS);
                panel
                    .spawn(Node { height: Val::Px(34.0), flex_shrink: 0.0, ..default() })
                    .with_children(|line| {
                        line.spawn((
                            Text::new(GENERALS_HINT),
                            TextFont { font_size: FontSize::Px(12.0), ..default() },
                            TextColor(PAPER),
                            LobbyTextRole::ArchetypeTooltip,
                            FocusPolicy::Pass,
                        ));
                    });
                panel
                    .spawn((
                        Button,
                        LobbyButton::ArchetypeList,
                        ArchetypeListScroll,
                        ScrollPosition::default(),
                        Node {
                            width: Val::Percent(100.0),
                            height: Val::Px(250.0),
                            flex_direction: FlexDirection::Column,
                            row_gap: Val::Px(ARCHETYPE_SCROLL_GAP),
                            overflow: Overflow::scroll_y(),
                            ..default()
                        },
                        BackgroundColor(Color::srgba(0.04, 0.045, 0.05, 0.5)),
                        BorderColor::all(STEEL_EDGE),
                        FocusPolicy::Block,
                    ))
                    .with_children(|list| {
                        for index in 0..ARCHETYPE_MENU_ROWS as u8 {
                            spawn_button(
                                list,
                                LobbyButton::ArchetypeOption(index),
                                "",
                                Some(LobbyTextRole::ArchetypeOption(index)),
                                Val::Percent(100.0),
                                28.0,
                                13.0,
                                ROW_BG,
                                STEEL_EDGE,
                            );
                        }
                    });
            });
    });
}

fn spawn_filter_row(
    parent: &mut ChildSpawnerCommands<'_>,
    buttons: &[(LobbyButton, LobbyTextRole)],
) {
    parent.spawn(row_node(4.0)).with_children(|row| {
        for (button, role) in buttons {
            // The two sources carry a count.
            let counted = matches!(button, LobbyButton::ToggleCommunityMaps | LobbyButton::ToggleAutomatchMaps);
            spawn_button(
                row,
                *button,
                "",
                Some(*role),
                Val::Px(if counted { 136.0 } else { 88.0 }),
                26.0,
                12.0,
                ROW_BG,
                STEEL_EDGE,
            );
        }
    });
}

/// The left side of the body: the rosters over the utility bar.
fn left_side_node() -> Node {
    Node {
        flex_grow: 1.0,
        flex_shrink: 1.0,
        flex_basis: Val::Px(0.0),
        min_width: Val::Px(0.0),
        // The painting shows between the teams and the map.
        max_width: Val::Px(2.0 * TEAM_FRAME_MAX_W + VERSUS_DIVIDER_W + 16.0),
        height: Val::Percent(100.0),
        flex_direction: FlexDirection::Column,
        align_items: AlignItems::Stretch,
        row_gap: Val::Px(8.0),
        ..default()
    }
}

/// BUG-144: Team 1 | VS | Team 2.
fn roster_area_node() -> Node {
    Node {
        width: Val::Percent(100.0),
        flex_grow: 1.0,
        flex_shrink: 1.0,
        flex_basis: Val::Px(0.0),
        min_height: Val::Px(0.0),
        flex_direction: FlexDirection::Row,
        align_items: AlignItems::Stretch,
        column_gap: Val::Px(8.0),
        ..default()
    }
}

const TEAM_FRAME_MAX_W: f32 = 440.0;

/// The riveted frame round a roster column.
fn team_frame_node() -> Node {
    Node {
        flex_grow: 1.0,
        flex_shrink: 1.0,
        flex_basis: Val::Px(0.0),
        max_width: Val::Px(TEAM_FRAME_MAX_W),
        height: Val::Percent(100.0),
        padding: UiRect::all(Val::Px(FRAME_PX)),
        ..default()
    }
}

/// The column in its frame. Together they take the room of the sidebar's border and padding.
fn team_column_node() -> Node {
    Node {
        width: Val::Percent(100.0),
        height: Val::Percent(100.0),
        flex_direction: FlexDirection::Column,
        align_items: AlignItems::Stretch,
        padding: UiRect::all(Val::Px(LOBBY_PANEL_BORDER + LOBBY_PANEL_PAD - FRAME_PX)),
        row_gap: Val::Px(PANEL_SCROLL_GAP),
        overflow: Overflow::scroll_y(),
        ..default()
    }
}

/// The Custom Match sidebar: never taller than the body row, its middle scrolling
/// ([`sidebar_scroll_node`]) and its footer pinned (BUG-269).
fn center_column_node() -> Node {
    Node {
        width: Val::Px(LOBBY_SIDEBAR_W),
        flex_grow: 0.0,
        flex_shrink: 0.0,
        height: Val::Percent(100.0),
        min_height: Val::Px(0.0),
        flex_direction: FlexDirection::Column,
        align_items: AlignItems::Stretch,
        padding: UiRect::all(Val::Px(LOBBY_PANEL_PAD)),
        border: UiRect::all(Val::Px(LOBBY_PANEL_BORDER)),
        row_gap: Val::Px(6.0),
        overflow: Overflow::clip(),
        ..default()
    }
}

/// The sidebar's wheel-scrolled middle: it takes whatever height the pinned map
/// preview and footer leave, and scrolls when its controls need more (BUG-269).
fn sidebar_scroll_node() -> Node {
    Node {
        width: Val::Percent(100.0),
        flex_grow: 1.0,
        flex_shrink: 1.0,
        flex_basis: Val::Px(0.0),
        min_height: Val::Px(0.0),
        flex_direction: FlexDirection::Column,
        align_items: AlignItems::Stretch,
        row_gap: Val::Px(PANEL_SCROLL_GAP),
        overflow: Overflow::scroll_y(),
        ..default()
    }
}

/// Resume Match over Start, never shrunk (BUG-225, BUG-269).
fn sidebar_footer_node() -> Node {
    Node {
        width: Val::Percent(100.0),
        flex_grow: 0.0,
        flex_shrink: 0.0,
        flex_direction: FlexDirection::Column,
        align_items: AlignItems::Stretch,
        row_gap: Val::Px(6.0),
        ..default()
    }
}

fn row_node(gap: f32) -> Node {
    Node {
        width: Val::Percent(100.0),
        flex_direction: FlexDirection::Row,
        align_items: AlignItems::Center,
        column_gap: Val::Px(gap),
        ..default()
    }
}

fn heading(parent: &mut ChildSpawnerCommands<'_>, text: &str) {
    parent.spawn((
        Text::new(text),
        TextFont {
            font_size: FontSize::Px(18.0),
            ..default()
        },
        TextColor(BRASS),
    ));
}

fn plain_text(
    parent: &mut ChildSpawnerCommands<'_>,
    text: &str,
    size: f32,
    color: Color,
    role: LobbyTextRole,
) {
    parent.spawn((
        Text::new(text),
        TextFont {
            font_size: FontSize::Px(size),
            ..default()
        },
        TextColor(color),
        role,
        FocusPolicy::Pass,
    ));
}

fn label(parent: &mut ChildSpawnerCommands<'_>, text: &str, size: f32, color: Color) {
    parent.spawn((
        Text::new(text),
        TextFont {
            font_size: FontSize::Px(size),
            ..default()
        },
        TextColor(color),
        FocusPolicy::Pass,
    ));
}

#[allow(clippy::too_many_arguments)]
fn spawn_button(
    parent: &mut ChildSpawnerCommands<'_>,
    button: impl Bundle,
    label: &str,
    role: Option<LobbyTextRole>,
    width: Val,
    height: f32,
    font_size: f32,
    background: Color,
    border: Color,
) {
    spawn_button_at(parent, button, label, role, width, height, font_size, background, border, JustifyContent::Center);
}

/// [`spawn_button`] with its caption at the end `justify_content` says.
#[allow(clippy::too_many_arguments)]
fn spawn_button_at(
    parent: &mut ChildSpawnerCommands<'_>,
    button: impl Bundle,
    label: &str,
    role: Option<LobbyTextRole>,
    width: Val,
    height: f32,
    font_size: f32,
    background: Color,
    border: Color,
    justify_content: JustifyContent,
) {
    parent
        .spawn((
            Button,
            button,
            Node {
                width,
                height: Val::Px(height),
                flex_shrink: 0.0,
                justify_content,
                align_items: AlignItems::Center,
                border: UiRect::all(Val::Px(1.5)),
                padding: UiRect::axes(Val::Px(button_pad_x(width)), Val::Px(0.0)),
                // BUG-144: a label never paints outside its button.
                overflow: Overflow::clip(),
                ..default()
            },
            BackgroundColor(background),
            BorderColor::all(border),
            FocusPolicy::Block,
        ))
        .with_children(|inner| {
            if justify_content == JustifyContent::FlexEnd {
                inner.spawn((Node { flex_grow: 1.0, ..default() }, Pickable::IGNORE));
            }
            let mut text = inner.spawn((
                Text::new(label),
                TextFont {
                    font_size: FontSize::Px(font_size),
                    ..default()
                },
                TextColor(BUTTON_TEXT),
                TextLayout::linebreak(LineBreak::NoWrap),
                LobbyLabelFit { base: font_size },
                FocusPolicy::Pass,
                Pickable::IGNORE,
            ));
            if let Some(role) = role {
                text.insert(role);
            }
            // Letters without a box end where the column does; in a steel button they stand in the middle.
            if justify_content == JustifyContent::FlexEnd {
                inner.spawn((OnlyIn::Steel, Node { flex_grow: 1.0, ..default() }, Pickable::IGNORE));
            }
        });
}

fn spawn_fill_image(parent: &mut ChildSpawnerCommands<'_>, image: Handle<Image>) {
    parent.spawn((
        ImageNode::new(image),
        fill_image_node(),
        Pickable::IGNORE,
    ));
}

/// [`spawn_fill_image`] for a framed picture whose box has another aspect.
fn spawn_sliced_image(parent: &mut ChildSpawnerCommands<'_>, image: Handle<Image>, insets: [f32; 4]) {
    parent.spawn((
        ImageNode { image, image_mode: crate::ui_chrome::nine_slice(insets), ..default() },
        fill_image_node(),
        Pickable::IGNORE,
    ));
}

fn fill_image_node() -> Node {
    Node {
        position_type: PositionType::Absolute,
        left: Val::Px(0.0),
        top: Val::Px(0.0),
        width: Val::Percent(100.0),
        height: Val::Percent(100.0),
        ..default()
    }
}

fn apply_button(state: &mut LobbyState, button: LobbyButton) {
    if !matches!(button, LobbyButton::JoinAddr) {
        state.editing_join_addr = false;
    }
    let keep_text_edit = match state.text_edit {
        Some(TextEditTarget::ProfileName) => matches!(button, LobbyButton::ProfileSaveAs),
        Some(TextEditTarget::ReplayName) => matches!(button, LobbyButton::ReplayRename),
        Some(TextEditTarget::Player) => false,
        None => true,
    };
    if !keep_text_edit {
        state.text_edit = None;
        state.text_buffer.clear();
    }
    let keep_context = matches!(
        button,
        LobbyButton::LoadoutContextSlot(_)
            | LobbyButton::LoadoutContextUnequip
            | LobbyButton::LoadoutContextCancel
    );
    if !keep_context {
        state.loadout_context = None;
    }
    let keep_archetype = matches!(
        button,
        LobbyButton::Archetype(_)
            | LobbyButton::ArchetypeOption(_)
            | LobbyButton::ArchetypeList
            | LobbyButton::CloseArchetypeMenu
    );
    if !keep_archetype {
        state.archetype_menu_slot = None;
    }
    match button {
        LobbyButton::Players(count) => {
            state.filter_players = (count > 0).then_some(u32::from(count));
            map_filter_changed(state);
        }
        LobbyButton::Climate(which) => {
            state.filter_winter = match which {
                1 => Some(false),
                2 => Some(true),
                _ => None,
            };
            map_filter_changed(state);
        }
        LobbyButton::ToggleCommunityMaps => {
            state.show_community_maps = !state.show_community_maps;
            map_filter_changed(state);
        }
        LobbyButton::ToggleAutomatchMaps => {
            state.show_automatch_maps = !state.show_automatch_maps;
            map_filter_changed(state);
        }
        LobbyButton::Prev => {
            state.page = state.page.saturating_sub(1);
            state.map_scroll_target = Some(0.0);
        }
        LobbyButton::Next => {
            let pages = page_count(filtered_maps(state).len());
            if state.page + 1 < pages {
                state.page += 1;
                state.map_scroll_target = Some(0.0);
            }
        }
        LobbyButton::Map(row) => {
            let path = {
                let maps = filtered_maps(state);
                map_on_page(&maps, state.page, row).map(|entry| entry.scenario_path.clone())
            };
            if let Some(path) = path {
                // M81: the click is the selection. The picker stays open on the page
                // the player is browsing; closing it any way keeps the map.
                state.draft_map_path = path;
                select_draft_map(state);
            }
        }
        LobbyButton::Team(slot) => seats::switch_team(state, slot as usize),
        LobbyButton::SwapSides => team_sides::swap_sides(state),
        LobbyButton::RoomSize => session_view::step_size(state, true),
        LobbyButton::RoomSizeDown => session_view::step_size(state, false),
        LobbyButton::Faction(slot) => open_faction_picker(state, slot),
        LobbyButton::FactionPick(index) => pick_faction(state, index),
        LobbyButton::CloseFactionPicker => state.faction_picker_slot = None,
        LobbyButton::Controller(slot) => edit_slot(state, slot as usize, SlotEdit::Controller),
        LobbyButton::Remove(slot) => remove_slot(state, slot as usize),
        LobbyButton::AddCpu(team) => add_cpu(state, team),
        LobbyButton::OpenMap if !may_change_map(state) => state.status_text = "Only the host can change the map.".into(),
        LobbyButton::OpenMap => {
            state.draft_map_path = state.selected_map_path.clone();
            state.map_modal_open = true;
            state.loadout_open = false;
            state.mods_modal_open = false;
            state.replays_modal_open = false;
            state.faction_picker_slot = None;
            reveal_selected(state);
        }
        LobbyButton::MapAccept => accept_draft_map(state),
        LobbyButton::MapCancel => close_map_picker(state),
        LobbyButton::OpenMods if state.hosted_elsewhere() => state.status_text = match_pane::hosts_mods(state),
        LobbyButton::OpenMods => {
            state.mods_modal_open = !state.mods_modal_open;
            if state.mods_modal_open {
                state.map_modal_open = false;
                state.draft_map_path = state.selected_map_path.clone();
                state.loadout_open = false;
                state.replays_modal_open = false;
                state.faction_picker_slot = None;
            }
        }
        LobbyButton::LoadoutChip { slot, which } => {
            if is_local_human(state, slot as usize) {
                open_loadout(state, which);
                state.loadout_picker.slot_chosen = true;
            }
        }
        LobbyButton::EquippedSlot(which) => {
            state.loadout_focus = which;
            set_loadout_tab(state, if which < 3 { 0 } else { 1 });
            state.loadout_picker.slot_chosen = true;
        }
        LobbyButton::LoadoutTab(tab) => set_loadout_tab(state, tab),
        LobbyButton::LoadoutArmy(index) => show_loadout_army(state, index),
        LobbyButton::LoadoutCard(index) => pick_loadout_card(state, index),
        LobbyButton::LoadoutPrev
        | LobbyButton::LoadoutNext
        | LobbyButton::LoadoutScroll
        | LobbyButton::LoadoutRail => {}
        LobbyButton::LoadoutContextSlot(slot) => equip_context_slot(state, slot),
        LobbyButton::LoadoutContextUnequip => unequip_context(state),
        LobbyButton::LoadoutContextCancel => state.loadout_context = None,
        LobbyButton::CloseLoadout => {
            state.loadout_open = false;
            state.loadout_context = None;
        }
        LobbyButton::Start => launch_local_or_host(state),
        LobbyButton::Host => host_match(state),
        LobbyButton::Join => join_match(state, None),
        LobbyButton::JoinAddr => {
            state.editing_join_addr = true;
            state.status_text = "Type the host IP:port. Backspace edits, Enter confirms.".into();
        }
        LobbyButton::LeaveRoom => {
            let risk = leave_prompt::leave_risk(Some(state), None, None);
            leave_prompt::ask_before_leaving(state, risk, leave_prompt::LeaveVia::Room);
        }
        LobbyButton::StartDraft => session_view::start_draft(state),
        LobbyButton::OpenRules => {
            close_lobby_sheets(state);
            state.rules_open = true;
        }
        LobbyButton::CloseRules => match_rules_sheet::close(state),
        LobbyButton::ResetRules => match_rules_sheet::reset(state),
        LobbyButton::Resume => {
            state.open = false;
            state.editing_join_addr = false;
            state.map_modal_open = false;
            state.loadout_open = false;
            state.mods_modal_open = false;
            state.replays_modal_open = false;
            state.text_edit = None;
            state.faction_picker_slot = None;
            state.archetype_menu_slot = None;
            state.loadout_context = None;
            state.status_text = "Resumed the current game.".into();
        }
        LobbyButton::Archetype(slot) => toggle_archetype_menu(state, slot),
        LobbyButton::AiLevel(slot) => step_seat_ai_level(state, slot, AiLevelStep::NextPreset),
        LobbyButton::AiLevelDown(slot) => step_seat_ai_level(state, slot, AiLevelStep::Down),
        LobbyButton::AiLevelUp(slot) => step_seat_ai_level(state, slot, AiLevelStep::Up),
        LobbyButton::ArchetypeOption(index) => pick_archetype_option(state, index),
        LobbyButton::ArchetypeList => {}
        LobbyButton::CloseArchetypeMenu => state.archetype_menu_slot = None,
        LobbyButton::OpenReplays => open_replays(state),
        LobbyButton::CloseReplays => {
            state.replays_modal_open = false;
            state.takeover = None;
            state.text_edit = None;
        }
        LobbyButton::ReplayRow(row) => {
            if (row as usize) < state.replay_entries.len() {
                state.replay_selected = Some(row as usize);
                state.takeover = None;
            }
        }
        LobbyButton::ReplayWatch => watch_selected_replay(state),
        LobbyButton::ReplayRename => {
            if state.text_edit == Some(TextEditTarget::ReplayName) {
                commit_text_edit(state);
            } else if let Some(entry) = selected_replay(state) {
                state.text_buffer = entry.name.clone();
                state.text_selected = true;
                state.text_edit = Some(TextEditTarget::ReplayName);
                state.status_text = "Type a name. Enter saves it; Escape cancels.".into();
            } else {
                state.status_text = "Pick a replay to rename.".into();
            }
        }
        LobbyButton::ReplayDelete => delete_selected_replay(state),
        LobbyButton::ReplayFolder => {
            let shown = replays_folder(state)
                .and_then(|dir| Ok(crate::bug_report::launch(crate::bug_report::folder_command(&dir)).map(|()| dir)?));
            state.status_text = match shown {
                Ok(dir) => format!("Opened {}", dir.display()),
                Err(err) => format!("Could not open the replays folder ({err:#})."),
            };
        }
        LobbyButton::ProfileCycle => cycle_profile(state),
        LobbyButton::ProfileSaveAs => {
            if state.text_edit == Some(TextEditTarget::ProfileName) {
                commit_text_edit(state);
            } else {
                state.text_buffer = state.profiles.suggested_profile_name();
                state.text_selected = true;
                state.text_edit = Some(TextEditTarget::ProfileName);
                state.status_text =
                    "Name the profile. Enter saves every army's loadout; Escape cancels.".into();
            }
        }
    }
}

/// The folder the replays are kept in, made first if no match has been recorded yet.
fn replays_folder(state: &LobbyState) -> anyhow::Result<PathBuf> {
    let dir = state.replays_dir.clone().ok_or_else(|| anyhow::anyhow!("there is no replay folder"))?;
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

/// Refresh the replay list and open the Replays sheet over the lobby.
fn open_replays(state: &mut LobbyState) {
    state.replays_modal_open = true;
    state.map_modal_open = false;
    state.draft_map_path = state.selected_map_path.clone();
    state.mods_modal_open = false;
    state.loadout_open = false;
    state.faction_picker_slot = None;
    refresh_replays(state);
}

/// The Replays sheet over the files in `dir`.
#[cfg(test)]
pub(crate) fn open_replays_in(state: &mut LobbyState, dir: PathBuf) {
    state.replays_dir = Some(dir);
    open_replays(state);
}

/// Re-read the replay folder, keeping the highlighted file when it is still there.
fn refresh_replays(state: &mut LobbyState) {
    let keep = selected_replay(state).map(|entry| entry.path.clone());
    state.takeover = None;
    state.replay_entries = state
        .replays_dir
        .as_deref()
        .map(list_saved_replays_in)
        .unwrap_or_default();
    state.replay_selected = keep
        .and_then(|path| state.replay_entries.iter().position(|e| e.path == path))
        .or(if state.replay_entries.is_empty() {
            None
        } else {
            Some(0)
        });
}

pub(crate) fn selected_replay(state: &LobbyState) -> Option<&SavedReplayEntry> {
    state
        .replay_selected
        .and_then(|index| state.replay_entries.get(index))
}

/// Load the highlighted replay into [`LobbyState::pending_replay`] for playback.
fn watch_selected_replay(state: &mut LobbyState) {
    let Some(entry) = selected_replay(state).cloned() else {
        state.status_text = "Pick a replay to watch.".into();
        return;
    };
    match SavedReplay::read_or_recover(&entry.path) {
        Ok((replay, recovery)) => {
            state.status_text = format!("Loading replay {}...", replay.name);
            if let Some(caution) = replay_caution(&replay, recovery.as_ref(), &poz2_version::wire_version()) {
                eprintln!("Warning: replay {}: {caution}.", replay.name);
                state.status_text = format!("Loading replay {} ({caution})...", replay.name);
            }
            state.pending_replay = Some(replay);
            state.pending_replay_damaged = recovery.is_some();
            state.replays_modal_open = false;
        }
        Err(err) => state.status_text = format!("Could not open {} ({err}).", entry.name),
    }
}

/// Load the highlighted replay to play on from `plan` instead of watching it.
pub(crate) fn take_over_selected_replay(state: &mut LobbyState, plan: Takeover) {
    watch_selected_replay(state);
    if state.pending_replay.is_some() {
        state.pending_takeover = Some(plan);
        state.takeover = None;
    }
}

fn delete_selected_replay(state: &mut LobbyState) {
    let Some(entry) = selected_replay(state).cloned() else {
        state.status_text = "Pick a replay to delete.".into();
        return;
    };
    match delete_saved_replay(&entry.path) {
        Ok(()) => {
            state.status_text = format!("Deleted replay {}.", entry.name);
            let index = state.replay_selected.unwrap_or(0);
            refresh_replays(state);
            if !state.replay_entries.is_empty() {
                state.replay_selected = Some(index.min(state.replay_entries.len() - 1));
            }
        }
        Err(err) => state.status_text = format!("Could not delete {} ({err:#}).", entry.name),
    }
}

/// Enter on a name field: save the profile or rename the replay.
fn commit_text_edit(state: &mut LobbyState) {
    let Some(target) = state.text_edit.take() else {
        return;
    };
    let name = std::mem::take(&mut state.text_buffer);
    match target {
        TextEditTarget::ProfileName => save_profile_as(state, &name),
        TextEditTarget::Player => {
            state.set_player_name(&name);
        }
        TextEditTarget::ReplayName => {
            let Some(entry) = selected_replay(state).cloned() else {
                return;
            };
            match rename_saved_replay(&entry.path, &name) {
                Ok(path) => {
                    refresh_replays(state);
                    state.replay_selected =
                        state.replay_entries.iter().position(|e| e.path == path);
                    state.status_text = format!(
                        "Saved replay as {}. It will never be overwritten.",
                        clean_name(&name)
                    );
                }
                Err(err) => state.status_text = format!("Rename failed ({err:#})."),
            }
        }
    }
}

/// Typed characters for the open name field. Enter saves; Escape is [`escape_stack::step_back`]'s.
fn type_text_edit(state: &mut LobbyState, ev: &bevy::input::keyboard::KeyboardInput) {
    let confirm = matches!(ev.logical_key, Key::Enter) || ev.key_code == KeyCode::NumpadEnter;
    let erase = matches!(ev.logical_key, Key::Backspace) || ev.key_code == KeyCode::Backspace;
    if confirm {
        commit_text_edit(state);
    } else if erase {
        state.text_selected = false;
        pop_char(&mut state.text_buffer);
    } else {
        let text = match &ev.logical_key {
            Key::Space => " ",
            Key::Character(text) => text.as_str(),
            _ => return,
        };
        if std::mem::take(&mut state.text_selected) {
            state.text_buffer.clear();
        }
        push_name_text(&mut state.text_buffer, text);
    }
}

/// Append letters, digits, spaces and `-_.()'` up to the name limit.
fn push_name_text(buffer: &mut String, text: &str) {
    for ch in text.chars() {
        if buffer.chars().count() >= NAME_CHARS {
            break;
        }
        if ch.is_alphanumeric() || matches!(ch, ' ' | '-' | '_' | '.' | '(' | ')' | '\'') {
            buffer.push(ch);
        }
    }
}

pub(crate) fn close_lobby_sheets(state: &mut LobbyState) {
    state.editing_join_addr = false;
    state.text_edit = None;
    state.replays_modal_open = false;
    state.map_modal_open = false;
    state.loadout_open = false;
    state.loadout_context = None;
    state.mods_modal_open = false;
    state.faction_picker_slot = None;
    state.archetype_menu_slot = None;
    state.ranked.open = false;
    state.ranked.editing_server_addr = false;
    state.rules_open = false;
    state.tax_edit = None;
}

fn archetype_list_hovered(
    hover_q: &Query<
        (&Interaction, Option<&LobbyButton>),
        With<Button>,
    >,
) -> bool {
    hover_q.iter().any(|(interaction, button)| {
        matches!(*interaction, Interaction::Hovered | Interaction::Pressed)
            && button.is_some_and(|button| {
                matches!(
                    button,
                    LobbyButton::ArchetypeList | LobbyButton::ArchetypeOption(_)
                )
            })
    })
}

/// Milestone 45b: while the pointer rests on a CPU seat's skill control, the status line
/// explains it ([`AI_LEVEL_TOOLTIP`]). On a general, it says what they are known for.
pub fn update_lobby_hover_hint(
    mut lobby: ResMut<LobbyState>,
    hover_q: Query<(&Interaction, &LobbyButton)>,
) {
    let hint = hover_q
        .iter()
        .filter(|(interaction, _)| matches!(*interaction, Interaction::Hovered | Interaction::Pressed))
        .find_map(|(_, button)| match button {
            LobbyButton::AiLevel(_) | LobbyButton::AiLevelDown(_) | LobbyButton::AiLevelUp(_) => {
                Some(AI_LEVEL_TOOLTIP)
            }
            LobbyButton::ArchetypeOption(index) => archetype_option_tooltip(&lobby, *index),
            LobbyButton::Archetype(slot) => seat_general_tooltip(&lobby, *slot),
            LobbyButton::Team(slot) => Some(seats::switch_label(&lobby, usize::from(*slot))),
            _ => None,
        });
    if lobby.hover_hint != hint {
        lobby.hover_hint = hint;
    }
}

/// The loadout list is the wheel target whenever it is the open sheet.
/// Hover on the scroller is not required: child cards take `Interaction::Hovered`
/// and would otherwise swallow the wheel.
fn loadout_list_scrolls(state: &LobbyState) -> bool {
    state.open
        && state.loadout_open
        && !state.editing_join_addr
        && !state.map_modal_open
        && !state.mods_modal_open
        && !state.replays_modal_open
        && state.faction_picker_slot.is_none()
}

/// `content_h - viewport_h`, or `None` when layout has not measured a viewport yet.
/// Callers pass the summed section heights and the scroller's [`ComputedNode::size`].
fn measured_scroll_limit(
    viewport_h: f32,
    child_heights: impl IntoIterator<Item = f32>,
) -> Option<f32> {
    scroll_limit_with_gap(viewport_h, LOADOUT_SCROLL_GAP, child_heights)
}

/// [`measured_scroll_limit`] for a list whose rows are `gap` apart.
fn scroll_limit_with_gap(
    viewport_h: f32,
    gap: f32,
    child_heights: impl IntoIterator<Item = f32>,
) -> Option<f32> {
    if viewport_h <= 1.0 {
        return None;
    }
    let mut content = 0.0;
    let mut count = 0u32;
    for height in child_heights {
        if height <= 0.5 {
            continue;
        }
        content += height;
        count += 1;
    }
    if count == 0 {
        return None;
    }
    if count > 1 {
        content += gap * (count as f32 - 1.0);
    }
    Some((content - viewport_h).max(0.0))
}

/// How far a roster column or the sidebar's middle scrolls: until its last row and the
/// [`PanelScrollTail`] under it are in view, and not at all while every row fits.
///
/// The column's vignette is no row. It is laid over the part in view, so it moves down
/// with the scroll offset, and Bevy's own clamp counts it as content: each notch of the
/// wheel made room for the next, and the column scrolled on without end.
fn panel_scroll_limit(panes: &LobbyPaneUi, panel: &ComputedNode, children: &Children) -> Option<f32> {
    let height = logical_height(panel);
    let scale = panel.inverse_scale_factor();
    let (pad, border) = (panel.padding(), panel.border());
    let above = (pad.min_inset.y + border.min_inset.y) * scale;
    let below = (pad.max_inset.y + border.max_inset.y) * scale;
    let mut rows = Vec::new();
    let mut tail = 0.0;
    for &child in children {
        let Ok(node) = panes.scroll_nodes.get(child) else { continue };
        match panes.panel_extras.get(child) {
            Ok(true) => tail = logical_height(node),
            Ok(false) => {}
            Err(_) => rows.push(logical_height(node)),
        }
    }
    // Half a pixel: layout rounds each row to whole physical pixels.
    if scroll_limit_with_gap(height - above - below, PANEL_SCROLL_GAP, rows.iter().copied())? <= 0.5 {
        return Some(0.0);
    }
    scroll_limit_with_gap(height - above, PANEL_SCROLL_GAP, rows.into_iter().chain([tail]))
}

fn logical_height(node: &ComputedNode) -> f32 {
    let scale = node.inverse_scale_factor();
    let scale = if scale > 0.0 { scale } else { 1.0 };
    node.size().y * scale
}

fn clamp_scroll_offset(offset: f32, limit: Option<f32>) -> f32 {
    let next = offset.max(0.0);
    match limit {
        Some(max) => next.min(max),
        None => next,
    }
}

/// Wheel, PageUp / PageDown / arrows, and the rail buttons, while the loadout is open.
///
/// Positive wheel `y` moves toward the top (`offset_y` shrinks). The far end clamps to
/// content height minus the viewport once layout has measured both.
fn scroll_lobby_lists(state: &mut LobbyState, keys: &ButtonInput<KeyCode>, ui: &mut LobbyUi, dt: f32) {
    if state.loadout_scroll_reset {
        for (mut scroll, _, _) in &mut ui.plates.panes.loadout_scroll {
            scroll.x = 0.0;
            scroll.y = 0.0;
        }
        state.loadout_scroll_reset = false;
    }
    let mut loadout_delta = 0.0;
    if loadout_list_scrolls(state) {
        if keys.just_pressed(KeyCode::PageDown) {
            loadout_delta += SCROLL_PAGE;
        }
        if keys.just_pressed(KeyCode::PageUp) {
            loadout_delta -= SCROLL_PAGE;
        }
        if keys.just_pressed(KeyCode::ArrowDown) {
            loadout_delta += SCROLL_ARROW;
        }
        if keys.just_pressed(KeyCode::ArrowUp) {
            loadout_delta -= SCROLL_ARROW;
        }
    }
    let modal_list = if !state.open {
        None
    } else if state.map_modal_open {
        Some(ListScroll::Maps)
    } else if state.replays_modal_open {
        Some(ListScroll::Replays)
    } else {
        None
    };
    let mut list_delta = 0.0;
    if modal_list.is_some() && state.text_edit.is_none() {
        if keys.just_pressed(KeyCode::PageDown) {
            list_delta += SCROLL_PAGE;
        }
        if keys.just_pressed(KeyCode::PageUp) {
            list_delta -= SCROLL_PAGE;
        }
    }
    let hover_archetype = archetype_list_hovered(&ui.plates.hover_q);
    // BUG-269: with no sheet open, the wheel over the sidebar's middle or a roster
    // column scrolls that panel.
    let panel_list = if state.open
        && modal_list.is_none()
        && !state.mods_modal_open
        && !loadout_list_scrolls(state)
        && state.archetype_menu_slot.is_none()
    {
        hovered_panel_scroll(&ui.plates.panes)
    } else {
        None
    };
    let wheels: Vec<(MouseScrollUnit, f32)> = ui
        .plates
        .panes
        .wheel
        .read()
        .map(|ev| (ev.unit, ev.y))
        .collect();
    let mut archetype_delta = 0.0;
    let mut panel_delta = 0.0;
    for (unit, y) in wheels {
        let step = match unit {
            MouseScrollUnit::Line => y * SCROLL_LINE,
            MouseScrollUnit::Pixel => y,
        };
        if loadout_list_scrolls(state) {
            loadout_delta -= step;
        } else if hover_archetype && state.archetype_menu_slot.is_some() {
            archetype_delta -= step;
        } else if modal_list.is_some() {
            list_delta -= step;
        } else if panel_list.is_some() {
            panel_delta -= step;
        }
    }
    let map_target = state.map_scroll_target.take();
    if list_delta != 0.0 || map_target.is_some() {
        let LobbyPaneUi {
            list_scroll,
            scroll_nodes,
            ..
        } = &mut ui.plates.panes;
        for (kind, mut scroll, computed, children) in list_scroll.iter_mut() {
            let target = if *kind == ListScroll::Maps {
                map_target
            } else {
                None
            };
            let delta = if Some(*kind) == modal_list {
                list_delta
            } else {
                0.0
            };
            if target.is_none() && delta == 0.0 {
                continue;
            }
            let mut heights = Vec::new();
            if let Some(children) = children {
                for child in children.iter() {
                    if let Ok(node) = scroll_nodes.get(child) {
                        heights.push(logical_height(node));
                    }
                }
            }
            let viewport = computed.map(logical_height).unwrap_or(0.0);
            let limit = measured_scroll_limit(viewport, heights);
            let base = target.unwrap_or(scroll.y);
            scroll.x = 0.0;
            scroll.y = clamp_scroll_offset(base + delta, limit);
        }
    }
    loadout_slots::scroll_cards(state, &mut ui.plates.panes, loadout_delta, dt);
    // These are held to their end every frame, not only on a turn of the wheel: a taller
    // window, a removed seat or a shorter list of generals moves the end up.
    let panes = &mut ui.plates.panes;
    for (mut scroll, computed, children) in &mut panes.archetype_scroll {
        let rows = children.into_iter().flatten().filter_map(|&row| panes.scroll_nodes.get(row).ok());
        let limit = scroll_limit_with_gap(
            computed.map_or(0.0, logical_height),
            ARCHETYPE_SCROLL_GAP,
            rows.map(logical_height),
        );
        let offset = clamp_scroll_offset(scroll.y + archetype_delta, limit);
        if scroll.y != offset {
            scroll.y = offset;
        }
    }
    if !state.open {
        return;
    }
    let moved: Vec<(ListScroll, f32)> = panes
        .list_scroll
        .iter()
        .filter(|(kind, ..)| matches!(kind, ListScroll::Sidebar | ListScroll::Roster(_)))
        .map(|(kind, scroll, computed, children)| {
            let limit = computed.zip(children).and_then(|(node, rows)| panel_scroll_limit(panes, node, rows));
            let delta = if Some(*kind) == panel_list { panel_delta } else { 0.0 };
            (*kind, clamp_scroll_offset(scroll.y + delta, limit))
        })
        .collect();
    for (kind, mut scroll, _, _) in &mut panes.list_scroll {
        let Some(&(_, offset)) = moved.iter().find(|(of, _)| of == kind) else { continue };
        if scroll.y != offset {
            scroll.y = offset;
        }
    }
}

/// The main-screen scroller under the cursor: the sidebar's middle or a roster column.
/// Their buttons block focus, so this tests laid-out rects rather than an
/// [`Interaction`] on the scroller.
fn hovered_panel_scroll(panes: &LobbyPaneUi) -> Option<ListScroll> {
    let cursor = panes
        .windows
        .iter()
        .next()
        .and_then(|w| w.physical_cursor_position())?;
    panel_scroll_at(
        panes.list_rects.iter().map(|(kind, node, at)| {
            (*kind, Rect::from_center_size(at.translation, node.size()))
        }),
        cursor,
    )
}

/// The sidebar or roster scroller whose rect holds `cursor` (physical pixels).
fn panel_scroll_at(
    rects: impl IntoIterator<Item = (ListScroll, Rect)>,
    cursor: Vec2,
) -> Option<ListScroll> {
    rects
        .into_iter()
        .find(|(kind, rect)| {
            matches!(kind, ListScroll::Sidebar | ListScroll::Roster(_)) && rect.contains(cursor)
        })
        .map(|(kind, _)| kind)
}

fn type_join_addr(state: &mut LobbyState, ev: &bevy::input::keyboard::KeyboardInput) {
    let confirm = matches!(ev.logical_key, Key::Enter) || ev.key_code == KeyCode::NumpadEnter;
    let erase = matches!(ev.logical_key, Key::Backspace) || ev.key_code == KeyCode::Backspace;
    if confirm {
        state.editing_join_addr = false;
        state.status_text = format!("Host address set to {}.", state.join_addr);
    } else if erase {
        pop_char(&mut state.join_addr);
    } else if let Key::Character(text) = &ev.logical_key
        && state.join_addr.len() < 240 && addr_chars(text.as_str()) {
            state.join_addr.push_str(text.as_str());
        }
}

fn poll_network(state: &mut LobbyState) {
    if !state.lobby.started && state.pending_launch.is_none() {
        state.sync_seat_ai_levels();
        state.sync_seat_personas();
    }
    poll_host(state);
    // The room of a server is shown: the lobby behind it waits until that is left.
    if state.session_view.is_none() {
        poll_client(state);
        note_client_drop(state);
        seats::tell_loadout(state);
    }
}

fn poll_host(state: &mut LobbyState) {
    if state.pending_launch.is_some() || state.lobby.started {
        return;
    }
    let events = match &state.net {
        NetMode::Host(host) => host.poll_events(),
        _ => return,
    };
    let mut refresh = false;
    let mut started = false;
    for event in events {
        match event {
            HostEvent::PlayerJoined { player_id, name } => {
                state.status_text = format!("{name} joined slot {player_id}.");
                refresh = true;
            }
            HostEvent::PlayerDisconnected { player_id, name } => {
                state.status_text = format!("{name} left slot {player_id}.");
                refresh = true;
            }
            HostEvent::PlayerRejoined { player_id, name } => {
                state.status_text = format!("{name} rejoined slot {player_id}.");
                refresh = true;
            }
            HostEvent::Chat { sender, text } => {
                state.status_text = format!("{sender}: {text}");
            }
            HostEvent::LobbyUpdated => refresh = true,
            HostEvent::StartCancelled { message } => {
                state.status_text = sentence(&message);
                refresh = true;
            }
            HostEvent::MatchStarted => started = true,
            HostEvent::CommandsQueued { .. } => {}
        }
    }
    if started || refresh && state.session_view.is_none() {
        pull_host_lobby(state);
    }
    if started && state.pending_launch.is_none() {
        let lobby = state.lobby.clone();
        arm_launch(state, lobby, Vec::new(), false, None);
        state.status_text = "Match started.".into();
    }
}

fn poll_client(state: &mut LobbyState) {
    // While the match is read its ticks and chat wait on the line for the match itself.
    let polling = matches!(state.net, NetMode::Client { .. })
        && state.loading_held.is_none()
        && (state.pending_launch.is_some() || !state.lobby.started);
    if !polling {
        return;
    }
    let messages = match &state.net {
        NetMode::Client { client, .. } => client.poll_messages(),
        _ => return,
    };
    let mut carried_ticks = Vec::new();
    for message in messages {
        match message {
            ServerMsg::TickAdvance(bundle) => {
                if let Some(launch) = state.pending_launch.as_mut() {
                    launch.rejoin_history.push(bundle);
                } else {
                    carried_ticks.push(bundle);
                }
            }
            ServerMsg::Welcome {
                assigned_player_id,
                rejoin_token,
                lobby,
            } => {
                remember_client(state, assigned_player_id, rejoin_token.clone());
                apply_server_lobby(state, &lobby);
                let map_path = lobby.map_path.clone();
                let saved = persist_rejoin(state, &rejoin_token, &map_path);
                state.status_text = match saved {
                    Ok(()) => format!("Joined slot {assigned_player_id}. Rejoin token saved."),
                    Err(err) => {
                        format!(
                            "Joined slot {assigned_player_id}. Rejoin file was not saved: {err}"
                        )
                    }
                };
            }
            ServerMsg::LobbyUpdated { lobby } => apply_server_lobby(state, &lobby),
            ServerMsg::MatchStarted { lobby } => {
                let player = assigned_id(state).unwrap_or_else(|| first_human(&lobby));
                let mut history = std::mem::take(&mut carried_ticks);
                history.extend(take_pending_ticks(state));
                arm_launch(state, lobby, history, false, Some(player));
                send_guest_loadout(state, player);
                state.status_text = "Host launched the match.".into();
            }
            ServerMsg::RejoinCatchup {
                assigned_player_id,
                rejoin_token,
                lobby,
                current_tick,
                mut history,
                ..
            } => {
                remember_client(state, assigned_player_id, rejoin_token.clone());
                let map_path = lobby.map_path.clone();
                let _ = persist_rejoin(state, &rejoin_token, &map_path);
                history.append(&mut carried_ticks);
                history.extend(take_pending_ticks(state));
                let ticks = history.len();
                arm_launch(
                    state,
                    lobby,
                    history,
                    true,
                    Some(assigned_player_id),
                );
                state.status_text =
                    format!("Rejoin catchup at tick {current_tick} ({ticks} ticks).");
            }
            ServerMsg::Chat { sender, text, .. } => {
                state.status_text = format!("{sender}: {text}");
            }
            ServerMsg::PlayerStatus {
                player_id,
                name,
                connected,
            } => {
                let word = if connected { "online" } else { "offline" };
                state.status_text = format!("{name} is {word} (slot {player_id}).");
            }
            ServerMsg::Pong { .. } => {}
            // A refused order reads as a sentence; a refused join comes back with the closed
            // connection (`note_client_drop`).
            ServerMsg::Error { message } => state.status_text = sentence(&message),
            ServerMsg::MovedToServer { room } => {
                if state.pending_launch.is_none() {
                    state.host_moved_to = poz2_net::ServerRoomCode::decode(&room).ok();
                }
            }
        }
    }
}

/// M72: a guest orders its loadout the moment the match starts. The sim takes one only in the
/// first seconds, and the host's clock does not wait for this machine's map load. A rejoin
/// sends none: the first one is in the history.
fn send_guest_loadout(state: &LobbyState, seat: u8) {
    if let (NetMode::Client { client, .. }, Some(launch)) = (&state.net, state.pending_launch.as_ref()) {
        let _ = client.send_commands(seat, vec![crate::session_loadout::retail_loadout_command(launch)]);
    }
}

fn note_client_drop(state: &mut LobbyState) {
    let NetMode::Client { client, .. } = &state.net else { return };
    if client.is_connected() || state.pending_launch.is_some() || state.lobby.started {
        return;
    }
    let (kind, why) = client.close_reason().map(|(kind, why)| (kind, sentence(&why))).unzip();
    if client.has_joined() {
        let line = why.map_or_else(|| "Connection lost.".to_string(), |why| format!("Connection lost: {why}"));
        state.status_text = line;
        return;
    }
    // Never let in: this lobby is still the player's own, so it is not somebody's guest.
    let why = why.unwrap_or_else(|| "The host closed the connection without a word.".into());
    state.net = NetMode::Offline;
    if kind == Some(poz2_net::RejectKind::BadToken) && state.saved_rejoin.take().is_some()
        && let Some(path) = rejoin_file_path()
    {
        // The match this seat was in is gone; offering it again would end the same way.
        let _ = std::fs::remove_file(path);
    }
    state.status_text = format!("Could not join: {why}");
    state.join_refusal = Some(why);
}

/// `text` with a capital and a full stop, as a line of its own.
pub(crate) fn sentence(text: &str) -> String {
    let text = text.trim();
    let mut chars = text.chars();
    let Some(first) = chars.next() else { return String::new() };
    let end = if text.ends_with(['.', '!', '?']) { "" } else { "." };
    format!("{}{}{end}", first.to_uppercase(), chars.as_str())
}

fn take_pending_ticks(state: &mut LobbyState) -> Vec<TickBundle> {
    state
        .pending_launch
        .as_mut()
        .map(|launch| std::mem::take(&mut launch.rejoin_history))
        .unwrap_or_default()
}

/// A fresh match seed, as retail rolls one for every match.
fn fresh_match_seed() -> u64 {
    nonce().rotate_left(17) ^ 0xC0E2_5EED_5EED_C0E2
}

/// A LAN guest's Ready flag as the host last sent it; `None` for anyone else and until the
/// host assigned a seat.
fn guest_ready(state: &LobbyState) -> Option<bool> {
    let NetMode::Client { assigned_player_id: Some(id), .. } = &state.net else { return None };
    state.lobby.slots.iter().find(|slot| slot.player_id == *id).map(|slot| slot.ready)
}

fn launch_local_or_host(state: &mut LobbyState) {
    if state.session_view.is_some() {
        return session_view::press_main_button(state);
    }
    // While the seconds to the match run, the button is everybody's way out of it.
    if start_countdown::lan_countdown(state).is_some() {
        if !start_countdown::is_double_click(state.start_pressed_at) {
            start_countdown::cancel_lan_start(state);
        }
        return;
    }
    // Milestone 65: a lockstep match between different builds desyncs; refuse to launch.
    if let Some(banner) = state.version_mismatch_banner() {
        state.status_text = format!("Cannot start: {banner}");
        return;
    }
    if let Some(why) = state.stats_drift() {
        state.status_text = format!("Cannot start: {why}");
        return;
    }
    if !matches!(state.net, NetMode::Client { .. })
        && let Some(why) = seats::line_up_problem(state)
    {
        state.status_text = format!("Cannot start: {why}.");
        return;
    }
    // A general picked in this very frame still reaches the guests before the start does.
    state.sync_seat_personas();
    // Retail CoH2 never shows a seed: an offline launch rolls a new one silently unless a
    // deterministic seed was set (`fixed_seed`). Hosts keep the seed locked when the port
    // opened, so every client simulates the same match.
    if matches!(state.net, NetMode::Offline) && !state.fixed_seed {
        state.lobby.seed = fresh_match_seed();
        // The side of the map is a coin toss too, unless a start was picked on the side shown.
        if state.lobby.map_sides_randomized && !state.team_pick_active() {
            state.lobby.swap_map_sides = poz2_net::map_sides_swapped(state.lobby.seed);
        }
    }
    let seed = state.lobby.seed;
    let prepared = match &state.net {
        NetMode::Client { client, assigned_player_id, .. } => {
            // M72: only the host starts a LAN match, so a guest's button is their Ready flag.
            state.status_text = match (*assigned_player_id, guest_ready(state)) {
                (Some(player_id), Some(ready)) => {
                    let sent = client.send(ClientMsg::UpdateSlot {
                        player_id,
                        faction_code: None,
                        team: None,
                        ready: Some(!ready),
                    });
                    match (sent, ready) {
                        (Err(err), _) => format!("Ready was not sent: {err:#}"),
                        (Ok(()), false) => "Ready. Waiting for the host to launch the match.".into(),
                        (Ok(()), true) => "No longer ready.".into(),
                    }
                }
                _ => "Waiting for the host to launch the match.".into(),
            };
            None
        }
        NetMode::Offline => Some((state.lobby.clone(), "Skirmish started.".to_string())),
        NetMode::Host(host) => {
            // BUG-056: the final rules (Team Pick starts included) ride `MatchStarted`, and
            // host and clients both launch with them.
            host.set_rules(state.lan_launch_rules());
            if let Err(reason) = host.begin_start() {
                state.status_text = format!("Cannot start: {reason}");
                return;
            }
            let mut lobby = host.lobby();
            if !lobby.started {
                // Other people are here and may call it off; `poll_host` launches at the end.
                state.start_pressed_at = Some(Instant::now());
                state.status_text = "The match is about to start. Any player can cancel.".into();
                pull_host_lobby(state);
                return;
            }
            lobby.seed = seed;
            Some((
                lobby,
                "Match started. Broadcasting to every player.".to_string(),
            ))
        }
    };
    if let Some((lobby, status)) = prepared {
        arm_launch(state, lobby, Vec::new(), false, None);
        state.status_text = status;
    }
}

fn host_match(state: &mut LobbyState) {
    if matches!(state.net, NetMode::Host(_)) {
        let addr = match &state.net {
            NetMode::Host(host) => host
                .local_addr()
                .map(|addr| addr.to_string())
                .unwrap_or_else(|_| state.host_bind_addr.clone()),
            _ => state.host_bind_addr.clone(),
        };
        state.status_text = format!("Already hosting on {addr}.");
        return;
    }
    if state.lobby.slots.is_empty() {
        resize_slots(&mut state.lobby, 2, &state.player_name);
    }
    if let Some(why) = state.stats_hash_pending() {
        state.status_text = why.into();
        return;
    }
    // BUG-056: clients join a lobby that already carries the host's rules, CPU levels,
    // generals and stats.
    state.lobby.rules = state.active_match_rules();
    state.lobby.stats_hash.clone_from(&state.stats_hash);
    state.sync_seat_ai_levels();
    state.sync_seat_personas();
    state.host_seat = state.lobby.slots.get(local_slot_index(state)).map(|s| s.player_id);
    state.loadout_told = None;
    match NetHost::bind(&state.host_bind_addr, state.lobby.clone()) {
        Ok(host) => {
            let addr = host
                .local_addr()
                .map(|socket| socket.to_string())
                .unwrap_or_else(|_| state.host_bind_addr.clone());
            state.net = NetMode::Host(host);
            state.status_text = format!("Hosting on {addr}.");
            pull_host_lobby(state);
        }
        Err(err) => {
            state.status_text = format!("Host failed: {err:#}");
        }
    }
}

fn join_match(state: &mut LobbyState, rejoin_token: Option<String>) {
    if matches!(state.net, NetMode::Host(_)) {
        state.status_text =
            "Already hosting. Resume or relaunch this session before joining.".into();
        return;
    }
    if let Some(why) = state.stats_hash_pending() {
        state.status_text = why.into();
        return;
    }
    state.join_refusal = None;
    state.host_moved_to = None;
    state.joined_room = None;
    state.loadout_told = None;
    let addr = state.join_addr.clone();
    let name = state.player_name.clone();
    let token_preview = rejoin_token.clone();
    let mods = state.native_mods.mod_set();
    match NetClient::connect_with_setup(&addr, &name, rejoin_token, mods, state.stats_hash.clone()) {
        Ok(client) => {
            state.net = NetMode::Client {
                client,
                assigned_player_id: None,
                rejoin_token: token_preview,
            };
            state.status_text = format!("Connecting to {addr}...");
        }
        Err(err) => {
            let verb = if token_preview.is_some() {
                "Rejoin failed"
            } else {
                "Join failed"
            };
            state.status_text = format!("{verb}: {err:#}");
        }
    }
}

/// `text` leads to an online room (a full `POZ2-...` code or a short one), not to an address.
pub(crate) fn is_room_code(text: &str) -> bool {
    poz2_net::RoomCodeInput::parse(text).is_ok()
}

pub(crate) fn rejoin_last(state: &mut LobbyState) {
    let Some(saved) = state.saved_rejoin.clone() else {
        state.status_text = "No saved match to rejoin.".into();
        return;
    };
    if matches!(state.net, NetMode::Host(_)) {
        state.status_text = "Already hosting. The saved rejoin token is still on disk.".into();
        return;
    }
    state.join_addr.clone_from(&saved.addr);
    state.player_name.clone_from(&saved.player_name);
    state.selected_map_path.clone_from(&saved.map_path);
    if is_room_code(&saved.addr) {
        // A room code is no address: the room is dialled first, then the lobby behind it.
        state.join_refusal = None;
        state.status_text = "Rejoining the room...".into();
        state.pending_room_rejoin = Some(saved);
        return;
    }
    join_match(state, Some(saved.rejoin_token));
}

/// The map is this player's to choose.
fn may_change_map(state: &LobbyState) -> bool {
    match &state.session_view {
        Some(view) => view.takes_setup(),
        None => !matches!(state.net, NetMode::Client { .. }),
    }
}

fn select_map(state: &mut LobbyState, path: String, max_players: usize, display_name: &str) {
    if !may_change_map(state) {
        state.status_text = "Only the host can change the map.".into();
        return;
    }
    if state.session_view.is_some() {
        // The lobby shows it once the server has it.
        return session_view::set_map(state, &path);
    }
    state.selected_map_path.clone_from(&path);
    state.lobby.map_path.clone_from(&path);
    resize_slots(&mut state.lobby, max_players, &state.player_name);
    let seed = state.lobby.seed;
    let slots = state.lobby.slots.clone();
    if let NetMode::Host(host) = &state.net {
        host.set_map(path.clone(), max_players.clamp(2, MAX_SLOTS));
        let host_slots = host.lobby().slots;
        for (idx, local) in slots.iter().enumerate() {
            let Some(host_slot) = host_slots.get(idx) else {
                continue;
            };
            // Whoever is in there keeps their seat and the army they picked.
            if matches!(host_slot.controller, SlotController::Human { connected: true, .. }) {
                continue;
            }
            host.update_slot(idx, local.faction_code.clone(), local.team, local.controller.clone());
        }
    }
    if matches!(state.net, NetMode::Host(_)) {
        pull_host_lobby(state);
        state.lobby.seed = seed;
    }
    reveal_selected(state);
    state.status_text = format!("Map set to {display_name}.");
}

/// Starts a skirmish against the computer on the first map whose path holds `name`; `false` when
/// there is none.
pub(crate) fn play_map(state: &mut LobbyState, name: &str) -> bool {
    let Some(map) = state.catalog.iter().find(|map| map.scenario_path.contains(name)).cloned() else { return false };
    select_map(state, map.scenario_path, map.max_players as usize, &map.display_name);
    let lobby = state.lobby.clone();
    arm_launch(state, lobby, Vec::new(), false, None);
    true
}

enum SlotEdit {
    /// Set the seat to this army directly (the faction picker).
    Faction(Faction),
    Controller,
}

fn edit_slot(state: &mut LobbyState, idx: usize, edit: SlotEdit) {
    if state.session_view.is_some() {
        match edit {
            SlotEdit::Faction(army) if idx == local_slot_index(state) => session_view::choose_army(state, army.code()),
            SlotEdit::Faction(army) if seat_is_tactical_cpu(state, idx as u8) => {
                let level = state.lobby.slots[idx].ai_level;
                session_view::seat_ai(state, idx, level, Some(army.code().to_string()));
            }
            SlotEdit::Controller if session_view::may_set_up(state) => session_view::cycle_seat(state, idx),
            _ => state.status_text = "Only your own seat can be edited.".into(),
        }
        return;
    }
    let Some(mut slot) = state.lobby.slots.get(idx).cloned() else {
        return;
    };
    let authority = match &state.net {
        NetMode::Offline => Authority::Local,
        NetMode::Host(_) => Authority::Host,
        NetMode::Client {
            assigned_player_id, ..
        } => {
            if *assigned_player_id != Some(slot.player_id) {
                state.status_text = "Only your own slot can be edited.".into();
                return;
            }
            if matches!(edit, SlotEdit::Controller) {
                state.status_text = "Only the host can set controllers.".into();
                return;
            }
            Authority::Client
        }
    };
    let faction_edit = matches!(edit, SlotEdit::Faction(_));
    match edit {
        SlotEdit::Faction(faction) => slot.faction_code = faction.code().to_string(),
        SlotEdit::Controller => {
            slot.controller = cycle_controller(&slot.controller, &state.player_name, idx == 0);
        }
    }
    match authority {
        Authority::Local => state.lobby.slots[idx] = slot,
        Authority::Host => {
            let faction = slot.faction_code.clone();
            let team = slot.team;
            let controller = slot.controller.clone();
            if let NetMode::Host(host) = &state.net {
                host.update_slot(idx, faction, team, controller);
            }
            pull_host_lobby(state);
        }
        Authority::Client => {
            let player_id = slot.player_id;
            let faction_code = Some(slot.faction_code.clone());
            let team = Some(slot.team);
            let sent = if let NetMode::Client { client, .. } = &state.net {
                client
                    .send(ClientMsg::UpdateSlot {
                        player_id,
                        faction_code,
                        team,
                        ready: None,
                    })
                    .map_err(|err| format!("{err:#}"))
            } else {
                Ok(())
            };
            state.lobby.slots[idx] = slot;
            if let Err(err) = sent {
                state.status_text = format!("Slot update failed: {err}");
            }
        }
    }
    if faction_edit {
        clear_incompatible_archetype(state, idx);
    }
    if idx == local_slot_index(state) && faction_edit {
        reconcile_loadout(state);
    }
}

enum Authority {
    Local,
    Host,
    Client,
}

// ---------------------------------------------------------------------------
// Milestone 41: Match Rules, Allied Logistics, ranked draft, dedicated server, rematch
// ---------------------------------------------------------------------------

/// One Match Rules selector in the lobby's rules block.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MatchRuleField {
    /// `250 VP` / `500 VP` / `1000 VP` / `Annihilation`.
    VictoryMode,
    /// `Standard` / `High (1.5x)`.
    Resources,
    /// `Fixed` / `Random` / `Team Pick`.
    StartPositions,
    /// "Allied Logistics": teammates may send resources (`Off` / `On`).
    ResourceTransfers,
    /// Share of a transfer lost on the way: `0%` / `10%` / `15%` / `20%` / `30%` / `40%` /
    /// `50%`, or any whole percent `0..=50` typed into the field beside it.
    TransferTax,
    /// "Allied Logistics": players may offer a squad to a teammate (`Off` / `On`).
    UnitTransfers,
    /// M75b (BUG-225, BUG-414): "Allow Orders & Camera While Paused" (`Off` / `On`). A
    /// match rule synced to every seat (`MatchRules::allow_orders_while_paused`), so a
    /// paused match freezes or frees orders and the camera for everyone alike.
    OrdersWhilePaused,
    /// Milestone 77 (BUG-439): "Walk-in Trenches" (`Off` / `On`). Off is the retail rule
    /// (a trench takes a squad only when ordered in); On lets idle infantry settle into a
    /// built Slit Trench they stand in. Synced as `MatchRules::walk_in_trenches`.
    WalkInTrenches,
    /// "Allow Modern QoL Helpers" (`On` / `Off`). Off takes Auto-Reinforce and Auto-Repair
    /// from every player, whatever their own options say. Synced as
    /// `MatchRules::qol_helpers_allowed`.
    QolHelpers,
    /// Co-op Wave Defense and the offline sandbox.
    Extra(crate::coop_hud::ExtraRule),
}

impl MatchRuleField {
    pub const ALL: [MatchRuleField; 12] = [
        MatchRuleField::VictoryMode,
        MatchRuleField::Extra(crate::coop_hud::ExtraRule::CoopWaves),
        MatchRuleField::Extra(crate::coop_hud::ExtraRule::WavesToWin),
        MatchRuleField::Extra(crate::coop_hud::ExtraRule::Sandbox),
        MatchRuleField::Resources,
        MatchRuleField::StartPositions,
        MatchRuleField::ResourceTransfers,
        MatchRuleField::TransferTax,
        MatchRuleField::UnitTransfers,
        MatchRuleField::OrdersWhilePaused,
        MatchRuleField::WalkInTrenches,
        MatchRuleField::QolHelpers,
    ];

    pub fn label(self) -> &'static str {
        match self {
            MatchRuleField::VictoryMode => "Win Condition",
            MatchRuleField::Resources => "Starting Resources & Income",
            MatchRuleField::StartPositions => "Starting Positions",
            MatchRuleField::ResourceTransfers => "Resource Transfers",
            MatchRuleField::TransferTax => "Transfer Tax",
            MatchRuleField::UnitTransfers => "Unit Transfers",
            MatchRuleField::OrdersWhilePaused => "Orders & Camera While Paused",
            MatchRuleField::WalkInTrenches => "Walk-in Trenches",
            MatchRuleField::QolHelpers => "Allow Modern QoL Helpers",
            MatchRuleField::Extra(rule) => rule.label(),
        }
    }
}

/// Heading over the rules most hosts look at.
pub const STANDARD_HEADING: &str = "STANDARD MATCH RULES";
/// Heading over the rules a casual host never needs to touch.
pub const ADVANCED_RULES_HEADING: &str = "ADVANCED MATCH RULES";
/// What the QoL rule covers, under its row.
pub const QOL_RULE_NOTE: &str = "Auto-Reinforce / Auto-Repair, for every player";

/// The lobby's victory choices, in click order.
pub const VICTORY_MODE_STEPS: [poz2_sim::VictoryMode; 4] = [
    poz2_sim::VictoryMode::VictoryPoints(250),
    poz2_sim::VictoryMode::VictoryPoints(500),
    poz2_sim::VictoryMode::VictoryPoints(1000),
    poz2_sim::VictoryMode::Annihilation,
];

/// The lobby's resource-transfer tax choices (%), in click order. Any whole percent up to
/// [`poz2_sim::match_play::allied_logistics::MAX_TRANSFER_TAX_PCT`] can also be typed.
pub const TRANSFER_TAX_STEPS: [u8; 7] = [0, 10, 15, 20, 30, 40, 50];

/// Digits a typed transfer tax may have.
const TAX_EDIT_MAX_DIGITS: usize = 2;

/// Step `field` of `rules` to its next lobby choice (wrapping).
pub fn cycle_match_rule(rules: &mut poz2_sim::MatchRules, field: MatchRuleField) {
    use poz2_sim::{ResourceRate, StartingPositions};
    match field {
        MatchRuleField::VictoryMode => {
            let i = VICTORY_MODE_STEPS
                .iter()
                .position(|m| *m == rules.victory_mode)
                .map_or(0, |i| (i + 1) % VICTORY_MODE_STEPS.len());
            rules.victory_mode = VICTORY_MODE_STEPS[i];
        }
        MatchRuleField::Resources => {
            rules.resource_rate = match rules.resource_rate {
                ResourceRate::Standard => ResourceRate::High,
                ResourceRate::High => ResourceRate::Standard,
            };
        }
        MatchRuleField::StartPositions => {
            // Fixed -> Random -> Team Pick -> Fixed.
            let (positions, team_pick) = match (rules.starting_positions, rules.team_start_pick) {
                (_, true) => (StartingPositions::Fixed, false),
                (StartingPositions::Fixed, false) => (StartingPositions::Random, false),
                (StartingPositions::Random, false) => (StartingPositions::Fixed, true),
            };
            rules.starting_positions = positions;
            rules.team_start_pick = team_pick;
            if !team_pick {
                rules.team_start_assignments.clear();
            }
        }
        MatchRuleField::ResourceTransfers => {
            rules.allow_resource_transfer = !rules.allow_resource_transfer;
        }
        MatchRuleField::TransferTax => {
            // The next preset above the current tax, so a typed 25% steps on to 30%.
            let current = rules.resource_transfer_tax_pct;
            rules.resource_transfer_tax_pct = TRANSFER_TAX_STEPS
                .iter()
                .copied()
                .find(|t| *t > current)
                .unwrap_or(TRANSFER_TAX_STEPS[0]);
        }
        MatchRuleField::UnitTransfers => rules.allow_unit_transfer = !rules.allow_unit_transfer,
        MatchRuleField::OrdersWhilePaused => {
            rules.allow_orders_while_paused = !rules.allow_orders_while_paused;
        }
        MatchRuleField::WalkInTrenches => rules.walk_in_trenches = !rules.walk_in_trenches,
        MatchRuleField::QolHelpers => rules.qol_helpers_allowed = !rules.qol_helpers_allowed,
        MatchRuleField::Extra(rule) => rule.cycle(rules),
    }
}

/// The value a rules selector shows.
pub fn match_rule_value_text(rules: &poz2_sim::MatchRules, field: MatchRuleField) -> String {
    use poz2_sim::{ResourceRate, StartingPositions, VictoryMode};
    let on_off = |b: bool| if b { "On" } else { "Off" }.to_string();
    match field {
        MatchRuleField::VictoryMode => match rules.victory_mode {
            VictoryMode::VictoryPoints(t) => format!("{t} VP"),
            VictoryMode::Annihilation => "Annihilation".to_string(),
        },
        MatchRuleField::Resources => match rules.resource_rate {
            ResourceRate::Standard => "Standard".to_string(),
            ResourceRate::High => "High (1.5x)".to_string(),
        },
        MatchRuleField::StartPositions if rules.team_start_pick => "Team Pick".to_string(),
        MatchRuleField::StartPositions => match rules.starting_positions {
            StartingPositions::Fixed => "Standard".to_string(),
            StartingPositions::Random => "Random".to_string(),
        },
        MatchRuleField::ResourceTransfers => on_off(rules.allow_resource_transfer),
        MatchRuleField::TransferTax => format!("{}%", rules.resource_transfer_tax_pct),
        MatchRuleField::UnitTransfers => on_off(rules.allow_unit_transfer),
        MatchRuleField::OrdersWhilePaused => on_off(rules.allow_orders_while_paused),
        MatchRuleField::WalkInTrenches => on_off(rules.walk_in_trenches),
        MatchRuleField::QolHelpers => on_off(rules.qol_helpers_allowed),
        MatchRuleField::Extra(rule) => rule.value(rules),
    }
}

/// Ask `main.rs` to open a Milestone 40 session on a dedicated `poz2-server` (`addr`)
/// or to self-host one in this process (`self_host`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerSessionRequest {
    /// `host:port` of the server (the bind address when self-hosting).
    pub addr: String,
    pub self_host: bool,
    /// Join as a spectator rather than a seat.
    pub spectator: bool,
    pub player_name: String,
    pub size: poz2_net::TeamSize,
    pub mode: poz2_net::DraftMode,
    /// BUG-016: where a self-hosted session keeps its private ratings (`elo.json`), so
    /// friend-group Elo outlives the game night. `None` rates in memory only.
    pub data_dir: Option<std::path::PathBuf>,
    /// The player's public key. An automatch seat is held for the key that queued for it.
    pub pubkey_hex: Option<String>,
    /// The room meant, on a server where all of them share `addr`. `None` takes its open lobby.
    pub room_id: Option<String>,
}

/// BUG-016: the data directory a self-hosted session rates from
/// ([`poz2_net::default_data_dir`], `~/.local/share/poz2`); none in unit tests.
pub fn self_host_data_dir() -> Option<std::path::PathBuf> {
    if cfg!(test) {
        return None;
    }
    poz2_net::default_data_dir()
}

/// Default dedicated-server address (`poz2-server --bind 0.0.0.0:7777`).
pub const DEFAULT_SERVER_ADDR: &str = "127.0.0.1:7777";
/// Where a self-hosted server listens.
pub const SELF_HOST_BIND_ADDR: &str = "0.0.0.0:7777";
/// First player id handed to CPU placeholders that fill a draft.
const DRAFT_CPU_ID_BASE: u8 = 100;

/// The Ranked Rotation Team & Map Draft panel (backed by [`poz2_net::DraftState`]).
#[derive(Debug, Clone)]
pub struct RankedDraftPanel {
    pub open: bool,
    pub mode: poz2_net::DraftMode,
    pub size: poz2_net::TeamSize,
    pub draft: Option<poz2_net::DraftState>,
    /// The local player watches instead of taking a seat.
    pub spectator: bool,
    /// First player clicked for a manual swap; a click on a player of the other team swaps.
    pub swap_first: Option<PlayerId>,
    /// Dedicated `poz2-server` `host:port`.
    pub server_addr: String,
    pub editing_server_addr: bool,
    /// Milestone 54: the address from `server.json` beside the program (the friend
    /// bundle's server), shown on the main menu's "Connect to Server" button.
    pub friend_server: Option<String>,
    /// The public server this build was made for ([`poz2_net::default_server_addr`]).
    build_server: Option<String>,
    pub status: String,
    /// CPU placeholders seated in the current draft, `(player_id, name)`.
    pub cpu_seats: Vec<(PlayerId, String)>,
    /// The completed draft's teams and map are already on the lobby.
    pub outcome_applied: bool,
    rolls: u64,
}

impl Default for RankedDraftPanel {
    fn default() -> Self {
        Self {
            open: false,
            mode: poz2_net::DraftMode::RollUntilReady,
            size: poz2_net::TeamSize::TwoVTwo,
            draft: None,
            spectator: false,
            swap_first: None,
            server_addr: DEFAULT_SERVER_ADDR.to_string(),
            editing_server_addr: false,
            friend_server: None,
            build_server: None,
            status: "Roll to draft teams and a ranked map.".to_string(),
            cpu_seats: Vec::new(),
            outcome_applied: false,
            rolls: 0,
        }
    }
}

impl RankedDraftPanel {
    fn is_cpu(&self, id: PlayerId) -> bool {
        self.cpu_seats.iter().any(|(cpu, _)| *cpu == id)
    }

    /// The display name of drafted player `id`.
    pub fn player_name(&self, id: PlayerId) -> String {
        self.draft
            .as_ref()
            .and_then(|d| d.players.iter().find(|p| p.player_id == id))
            .map(|p| p.name.clone())
            .unwrap_or_else(|| format!("Player {id}"))
    }
}

/// BUG-016: the Captains Draft window's status line for a session draft: whose pick or strike it is.
pub fn session_draft_turn_text(draft: &poz2_net::DraftState, me: Option<PlayerId>) -> String {
    let name = |id: PlayerId| {
        draft
            .players
            .iter()
            .find(|p| p.player_id == id)
            .map(|p| p.name.clone())
            .unwrap_or_else(|| format!("Player {id}"))
    };
    let turn = |team: u8| draft.captains.map(|c| c[usize::from(team & 1)]);
    let (captain, verb) = match draft.phase {
        poz2_net::DraftPhase::Picking => (
            draft.pick_order.get(draft.pick_index).and_then(|t| turn(*t)),
            "pick a player",
        ),
        poz2_net::DraftPhase::MapVeto => (turn(draft.veto_turn), "strike a map"),
        poz2_net::DraftPhase::Rolling | poz2_net::DraftPhase::Ready => {
            return "Session draft: ready up when the teams and map suit you.".into();
        }
        poz2_net::DraftPhase::Complete => return "Session draft complete.".into(),
    };
    match captain {
        Some(c) if Some(c) == me => format!("Session draft: your turn to {verb}."),
        Some(c) => format!("Session draft: waiting for {} to {verb}.", name(c)),
        None => "Session draft.".into(),
    }
}

/// Which mirrored seats a 1-click "Swap Sides" rematch exchanges: `0<->1`, `2<->3`, ...
pub fn swap_lobby_sides(lobby: &mut MatchLobbyConfig) {
    let n = lobby.slots.len() / 2 * 2;
    for pair in (0..n).step_by(2) {
        let (left, right) = lobby.slots.split_at_mut(pair + 1);
        let a = &mut left[pair];
        let b = &mut right[0];
        std::mem::swap(&mut a.player_id, &mut b.player_id);
        std::mem::swap(&mut a.controller, &mut b.controller);
        std::mem::swap(&mut a.ready, &mut b.ready);
    }
}

/// The scenario stem of a catalog path (`.../2p_langres/langres.sgb` -> `langres`).
fn scenario_stem(path: &str) -> String {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    name.strip_suffix(".sgb").unwrap_or(name).to_ascii_lowercase()
}

impl LobbyState {
    /// The rules the next match runs under (sanitized). `main.rs` hands these to
    /// [`poz2_sim::SimWorld::from_map_with_rules`].
    pub fn active_match_rules(&self) -> poz2_sim::MatchRules {
        let rules = &self.profiles.match_rules;
        let offline = matches!(self.net, NetMode::Offline) && self.session_view.is_none();
        if offline { rules.sanitized() } else { rules.for_network() }
    }

    /// Whether the match rules are this player's to set.
    pub(crate) fn sets_rules(&self) -> bool {
        match &self.session_view {
            Some(view) => view.sets_rules(),
            None => !matches!(self.net, NetMode::Client { .. }),
        }
    }

    /// The rules of the match in this lobby, whoever set them.
    pub(crate) fn shown_rules(&self) -> poz2_sim::MatchRules {
        if self.sets_rules() { self.active_match_rules() } else { self.lobby.rules.clone() }
    }

    /// Replace the match rules and save them with the profile. Clients cannot: the host
    /// owns the rules.
    pub fn set_match_rules(&mut self, rules: poz2_sim::MatchRules) -> bool {
        if !self.sets_rules() {
            self.status_text = "The host sets the match rules.".into();
            return false;
        }
        self.profiles.match_rules = rules.sanitized();
        persist_profiles(self);
        // BUG-056: a LAN host tells its clients at once (not only while the panel is open).
        if let NetMode::Host(host) = &self.net {
            self.lobby.rules = self.active_match_rules();
            host.set_rules(self.lobby.rules.clone());
        }
        true
    }

    /// Step one Match Rules selector and save. Returns whether it changed.
    pub fn cycle_match_rule(&mut self, field: MatchRuleField) -> bool {
        let mut rules = self.active_match_rules();
        cycle_match_rule(&mut rules, field);
        let changed = self.set_match_rules(rules);
        if changed {
            self.status_text = format!(
                "{}: {}.",
                field.label(),
                match_rule_value_text(&self.profiles.match_rules, field)
            );
        }
        changed
    }

    /// One-line rules summary for the loading screen and post-game.
    pub fn match_rules_summary(&self) -> String {
        let r = self.active_match_rules();
        let mut parts = vec![
            match_rule_value_text(&r, MatchRuleField::VictoryMode),
            format!("{} Resources", match_rule_value_text(&r, MatchRuleField::Resources)),
            format!("{} Starts", match_rule_value_text(&r, MatchRuleField::StartPositions)),
        ];
        if r.allow_resource_transfer {
            parts.push(format!("Resource Transfers ({}% tax)", r.resource_transfer_tax_pct));
        }
        if r.allow_unit_transfer {
            parts.push("Unit Transfers".to_string());
        }
        if r.allow_orders_while_paused {
            parts.push("Orders While Paused".to_string());
        }
        if r.walk_in_trenches {
            parts.push("Walk-in Trenches".to_string());
        }
        if !r.qol_helpers_allowed {
            parts.push("No Auto-Reinforce / Auto-Repair".to_string());
        }
        parts.extend(crate::coop_hud::rules_summary(&r));
        parts.join(" | ")
    }

    /// The dedicated-server session the lobby asked for, once (`main.rs` opens it).
    pub fn take_server_session_request(&mut self) -> Option<ServerSessionRequest> {
        self.pending_server_session.take()
    }

    /// 1-click post-game rematch on the same map and roster with a fresh seed;
    /// `swap_sides` first moves every player to the mirrored seat of the other team.
    /// Returns whether a launch was armed (`main.rs` consumes [`Self::pending_launch`]).
    pub fn request_rematch(&mut self, swap_sides: bool) -> bool {
        match &self.net {
            NetMode::Client { .. } => {
                self.status_text = "Only the host can start a rematch.".into();
                return false;
            }
            NetMode::Host(_) if swap_sides => {
                self.status_text = "Swap Sides needs every player back in the lobby.".into();
                return false;
            }
            _ => {}
        }
        if swap_sides {
            swap_lobby_sides(&mut self.lobby);
            reconcile_loadout(self);
        }
        self.lobby.started = false;
        self.lobby.match_id = nonce().wrapping_mul(0x9E37_79B9);
        if matches!(self.net, NetMode::Offline) && self.fixed_seed {
            self.lobby.seed = self.lobby.seed.wrapping_add(1);
        }
        self.pending_launch = None;
        launch_local_or_host(self);
        if self.pending_launch.is_some() {
            self.status_text = if swap_sides {
                "Rematch with sides swapped.".into()
            } else {
                "Rematch started.".into()
            };
        }
        self.pending_launch.is_some()
    }

    /// The lobby player the draft acts for: the local seat, or `None` while spectating.
    fn draft_local_id(&self) -> Option<PlayerId> {
        if let Some(seat) = self.session_draft {
            return seat.me;
        }
        if self.ranked.spectator {
            return None;
        }
        self.lobby.slots.get(local_slot_index(self)).map(|s| s.player_id)
    }

    /// Seats of a fresh draft: every occupied lobby seat (the local one unless spectating),
    /// then CPU placeholders until the team size is full.
    fn draft_roster(&mut self) -> Vec<poz2_net::DraftPlayer> {
        let seats = self.ranked.size.seats();
        let local = self.draft_local_id();
        let local_slot = self.lobby.slots.get(local_slot_index(self)).map(|s| s.player_id);
        let mut players: Vec<poz2_net::DraftPlayer> = Vec::new();
        for slot in &self.lobby.slots {
            if players.len() >= seats {
                break;
            }
            let name = match &slot.controller {
                SlotController::Empty => continue,
                SlotController::Human { name, .. } => name.clone(),
                SlotController::TacticalAi => format!("CPU {}", slot.player_id),
                SlotController::LlmAi { model } => format!("LLM {model}"),
            };
            if local.is_none() && Some(slot.player_id) == local_slot {
                continue;
            }
            players.push(poz2_net::DraftPlayer { player_id: slot.player_id, name, elo: None });
        }
        self.ranked.cpu_seats.clear();
        for slot in &self.lobby.slots {
            if matches!(slot.controller, SlotController::TacticalAi | SlotController::LlmAi { .. })
                && players.iter().any(|p| p.player_id == slot.player_id)
            {
                self.ranked.cpu_seats.push((slot.player_id, format!("CPU {}", slot.player_id)));
            }
        }
        let mut next = DRAFT_CPU_ID_BASE;
        while players.len() < seats {
            while players.iter().any(|p| p.player_id == next)
                || self.lobby.slots.iter().any(|s| s.player_id == next)
            {
                next = next.wrapping_add(1);
            }
            let name = format!("CPU {}", players.len() + 1);
            self.ranked.cpu_seats.push((next, name.clone()));
            players.push(poz2_net::DraftPlayer { player_id: next, name, elo: None });
            next = next.wrapping_add(1);
        }
        players
    }

    /// Roll (or re-roll) the ranked draft. A new draft starts when none runs, when the
    /// mode or size changed, or after one completed.
    pub fn draft_roll(&mut self) {
        if self.session_draft.is_some() {
            if self.ranked.mode == poz2_net::DraftMode::RollUntilReady {
                if self.draft_apply(poz2_net::DraftAction::ReRoll).is_ok() {
                    self.ranked.status = "Re-roll sent to the session host.".into();
                }
            } else {
                self.ranked.status = "Captains pick and strike; the session host runs the draft.".into();
            }
            return;
        }
        let fresh = match &self.ranked.draft {
            None => true,
            Some(d) => {
                d.mode != self.ranked.mode
                    || d.size != self.ranked.size
                    || d.is_complete()
                    || d.mode == poz2_net::DraftMode::CaptainsDraft
            }
        };
        self.ranked.swap_first = None;
        if fresh {
            let players = self.draft_roster();
            self.ranked.rolls += 1;
            let seed = self.lobby.seed ^ self.ranked.rolls.wrapping_mul(0x9E37_79B9_7F4A_7C15);
            match poz2_net::DraftState::new(self.ranked.mode, self.ranked.size, players, seed) {
                Ok(draft) => {
                    self.ranked.draft = Some(draft);
                    self.ranked.outcome_applied = false;
                    self.ranked.status = format!(
                        "{} {} draft rolled.",
                        self.ranked.size.label(),
                        draft_mode_label(self.ranked.mode)
                    );
                }
                Err(err) => {
                    self.ranked.draft = None;
                    self.ranked.status = format!("Draft refused: {err}.");
                }
            }
        } else {
            let _ = self.draft_apply(poz2_net::DraftAction::ReRoll);
            self.ranked.status = "Teams and map re-rolled.".into();
        }
        self.draft_ready_cpus();
        self.finish_draft_if_complete();
    }

    /// Who performs `action`: the local seat, or (lobby host) the CPU captain whose turn it is.
    fn draft_actor(&self, action: &poz2_net::DraftAction) -> Option<PlayerId> {
        let draft = self.ranked.draft.as_ref()?;
        let local = self.draft_local_id();
        let turn_captain = |team: u8| draft.captains.map(|c| c[usize::from(team & 1)]);
        let captain = match (draft.phase, action) {
            (poz2_net::DraftPhase::Picking, poz2_net::DraftAction::Pick { .. }) => draft
                .pick_order
                .get(draft.pick_index)
                .and_then(|team| turn_captain(*team)),
            (poz2_net::DraftPhase::MapVeto, poz2_net::DraftAction::Veto { .. }) => {
                turn_captain(draft.veto_turn)
            }
            _ => None,
        };
        let host = !matches!(self.net, NetMode::Client { .. });
        match captain {
            Some(c) if Some(c) == local => Some(c),
            Some(c) if host && self.ranked.is_cpu(c) => Some(c),
            Some(_) => local,
            None => local.or_else(|| host.then(|| draft.players.first().map(|p| p.player_id)).flatten()),
        }
    }

    /// Apply one draft action for the local player (or the CPU captain it speaks for).
    pub fn draft_apply(&mut self, action: poz2_net::DraftAction) -> Result<(), poz2_net::DraftError> {
        if let Some(seat) = self.session_draft {
            return self.session_draft_send(seat, action);
        }
        let actor = self
            .draft_actor(&action)
            .ok_or(poz2_net::DraftError::WrongPhase)?;
        let is_host = !matches!(self.net, NetMode::Client { .. });
        let draft = self.ranked.draft.as_mut().ok_or(poz2_net::DraftError::WrongPhase)?;
        let result = draft.apply(actor, is_host, action);
        if let Err(err) = &result {
            self.ranked.status = format!("Draft: {err}.");
        }
        self.draft_ready_cpus();
        self.finish_draft_if_complete();
        result
    }

    /// BUG-016: a session draft action: checked against the session's draft for an
    /// immediate answer, then queued for the session host, which applies it and
    /// broadcasts the new draft.
    fn session_draft_send(
        &mut self,
        seat: SessionDraftSeat,
        action: poz2_net::DraftAction,
    ) -> Result<(), poz2_net::DraftError> {
        let Some(me) = seat.me else {
            self.ranked.status = "Spectators watch the draft.".into();
            return Err(poz2_net::DraftError::WrongPhase);
        };
        let mut preview = self.ranked.draft.clone().ok_or(poz2_net::DraftError::WrongPhase)?;
        if let Err(err) = preview.apply(me, seat.lobby_host, action.clone()) {
            self.ranked.status = format!("Draft: {err}.");
            return Err(err);
        }
        self.pending_session_draft.push(action);
        Ok(())
    }

    /// BUG-016: mirror a session's running draft (`main.rs` passes the session lobby and
    /// the local seat every frame) into the Captains Draft window, opening it when the draft
    /// starts; clear it when the draft ends or the session closes.
    pub fn sync_session_draft(&mut self, session: Option<&poz2_net::SessionLobby>, me: Option<PlayerId>) {
        let drafting = session.filter(|l| l.phase == poz2_net::SessionPhase::Drafting);
        let Some(draft) = drafting.and_then(|l| l.draft.as_ref()) else {
            if self.session_draft.take().is_some() {
                self.ranked.draft = None;
                self.ranked.swap_first = None;
                self.ranked.open = false;
                self.pending_session_draft.clear();
            }
            return;
        };
        let seat = SessionDraftSeat {
            me: me.filter(|id| draft.players.iter().any(|p| p.player_id == *id)),
            lobby_host: me.is_some() && drafting.and_then(|l| l.lobby_host) == me,
        };
        let opened = self.session_draft.is_none();
        let changed = self.ranked.draft.as_ref() != Some(draft) || self.session_draft != Some(seat);
        if opened {
            self.ranked.open = true;
            self.ranked.swap_first = None;
            self.ranked.cpu_seats.clear();
        }
        self.session_draft = Some(seat);
        if changed || opened {
            self.ranked.mode = draft.mode;
            self.ranked.size = draft.size;
            // The session host seats the outcome; the lobby never applies it locally.
            self.ranked.outcome_applied = true;
            self.ranked.draft = Some(draft.clone());
            self.ranked.status = session_draft_turn_text(draft, seat.me);
        }
    }

    /// BUG-016: the session draft actions to send, once.
    pub fn take_session_draft_actions(&mut self) -> Vec<poz2_net::DraftAction> {
        std::mem::take(&mut self.pending_session_draft)
    }

    /// CPU placeholders are always ready once the draft reaches its ready check.
    fn draft_ready_cpus(&mut self) {
        let cpus: Vec<PlayerId> = self.ranked.cpu_seats.iter().map(|(id, _)| *id).collect();
        let Some(draft) = self.ranked.draft.as_mut() else {
            return;
        };
        if !matches!(draft.phase, poz2_net::DraftPhase::Rolling | poz2_net::DraftPhase::Ready) {
            return;
        }
        for id in cpus {
            if draft.phase == poz2_net::DraftPhase::Complete {
                break;
            }
            if draft.players.iter().any(|p| p.player_id == id) && !draft.ready.contains(&id) {
                let _ = draft.apply(id, true, poz2_net::DraftAction::Ready { ready: true });
            }
        }
    }

    /// Flip the local player's ready flag.
    pub fn draft_toggle_ready(&mut self) {
        let Some(local) = self.draft_local_id() else {
            self.ranked.status = "Spectators do not ready up.".into();
            return;
        };
        let ready = self
            .ranked
            .draft
            .as_ref()
            .is_some_and(|d| !d.ready.contains(&local));
        // Milestone 65: nobody readies up while someone runs another build.
        if ready && let Some(banner) = self.version_mismatch_banner() {
            self.ranked.status = banner;
            return;
        }
        let _ = self.draft_apply(poz2_net::DraftAction::Ready { ready });
    }

    /// Milestone 65: whether every human in this lobby runs the local build. A dedicated
    /// session uses [`Self::session_build_check`]; a LAN lobby compares the connected
    /// human seats' `client_version` with this binary's; offline there is nobody to differ.
    pub fn build_check(&self) -> poz2_version::LobbyBuildCheck {
        if let Some(check) = &self.session_build_check {
            return check.clone();
        }
        if matches!(self.net, NetMode::Offline) {
            return poz2_version::LobbyBuildCheck::Match;
        }
        let local = local_slot_index(self);
        poz2_version::check_lobby_builds(
            &poz2_version::wire_version(),
            self.lobby.slots.iter().enumerate().filter_map(|(index, slot)| match &slot.controller {
                SlotController::Human { name, connected: true } => Some(poz2_version::SeatBuild {
                    name,
                    client_version: &slot.client_version,
                    is_local: index == local,
                }),
                _ => None,
            }),
        )
    }

    /// Milestone 65: the red `VERSION MISMATCH: ...` lobby banner, or `None`.
    pub fn version_mismatch_banner(&self) -> Option<String> {
        self.build_check().banner(&poz2_version::wire_version())
    }

    /// Veto (or, captains' map phase, strike) map `index` of the ranked pool.
    pub fn draft_veto(&mut self, index: usize) {
        let pool = poz2_net::ranked_map_pool(self.ranked.size);
        let Some(map) = pool.get(index).cloned() else {
            return;
        };
        if self.draft_apply(poz2_net::DraftAction::Veto { map: map.clone() }).is_ok() {
            self.ranked.status = format!("Vetoed {}.", map_name(&self.catalog, &map));
        }
    }

    /// A click on a drafted player: in the captains' pick phase it picks an unpicked
    /// player; otherwise the first click marks a player and a click on a player of the
    /// other team swaps the two (lobby host).
    pub fn draft_player_clicked(&mut self, id: PlayerId) {
        let Some(draft) = self.ranked.draft.as_ref() else {
            return;
        };
        if draft.phase == poz2_net::DraftPhase::Picking {
            if draft.unpicked().contains(&id) {
                let _ = self.draft_apply(poz2_net::DraftAction::Pick { player_id: id });
            }
            return;
        }
        let side = |d: &poz2_net::DraftState, p: PlayerId| d.teams.iter().position(|t| t.contains(&p));
        match self.ranked.swap_first.take() {
            None => {
                self.ranked.swap_first = Some(id);
                self.ranked.status = format!("Swap {} with...", self.ranked.player_name(id));
            }
            Some(first) if first == id => {}
            Some(first) if side(draft, first) == side(draft, id) => {
                self.ranked.swap_first = Some(id);
            }
            Some(first) => {
                if self.draft_apply(poz2_net::DraftAction::Swap { a: first, b: id }).is_ok() {
                    self.ranked.status = format!(
                        "Swapped {} and {}.",
                        self.ranked.player_name(first),
                        self.ranked.player_name(id)
                    );
                }
            }
        }
    }

    /// Once everyone is ready, seat the drafted teams and pick the drafted map.
    fn finish_draft_if_complete(&mut self) {
        if self.ranked.outcome_applied {
            return;
        }
        let Some(outcome) = self.ranked.draft.as_ref().and_then(|d| d.outcome()) else {
            return;
        };
        self.ranked.outcome_applied = true;
        self.apply_draft_outcome(&outcome);
    }

    /// Seat `outcome`'s teams (team 0 on even seats, team 1 on odd ones, armies kept when
    /// they fit the side their captain plays, [`team_sides::draft_sides`]) and select its map when the catalog has it.
    pub fn apply_draft_outcome(&mut self, outcome: &poz2_net::DraftOutcome) {
        if matches!(self.net, NetMode::Client { .. }) {
            return;
        }
        let stem = outcome.map.to_ascii_lowercase();
        if let Some(entry) = self
            .catalog
            .iter()
            .find(|e| scenario_stem(&e.scenario_path) == stem)
            .cloned()
        {
            select_map(self, entry.scenario_path.clone(), entry.max_players as usize, &entry.display_name);
        }
        let old = self.lobby.slots.clone();
        let sides = team_sides::draft_sides(&old, &outcome.teams[0]);
        let mut seated: Vec<LobbySlot> = Vec::new();
        let rows = outcome.teams[0].len().max(outcome.teams[1].len());
        for row in 0..rows {
            for team in 0..2u8 {
                let Some(id) = outcome.teams[usize::from(team)].get(row).copied() else {
                    continue;
                };
                let mut slot = old.iter().find(|s| s.player_id == id).cloned().unwrap_or(LobbySlot {
                    player_id: id,
                    team,
                    faction_code: default_faction(team).to_string(),
                    controller: SlotController::TacticalAi,
                    ready: false,
                    ai_level: poz2_net::default_ai_level(),
                    client_version: String::new(),
                    ai_persona: String::new(),
                    commanders: Vec::new(),
                    bulletins: Vec::new(),
                });
                slot.faction_code = team_sides::fit_side(&slot.faction_code, sides[usize::from(team)], team);
                slot.team = team;
                seated.push(slot);
            }
        }
        // Seats nobody drafted (a spectator, extra seats of a larger map) stay open.
        let max = old.len().max(seated.len()).min(MAX_SLOTS);
        let undrafted: Vec<LobbySlot> = old
            .iter()
            .filter(|s| !seated.iter().any(|t| t.player_id == s.player_id))
            .cloned()
            .collect();
        for slot in &undrafted {
            if seated.len() >= max {
                break;
            }
            let team = (seated.len() % 2) as u8;
            let mut open = slot.clone();
            if matches!(open.controller, SlotController::Human { .. }) {
                // The spectator keeps their player id, off the field.
                open.controller = SlotController::Empty;
            }
            open.team = team;
            open.faction_code = team_sides::fit_side(&open.faction_code, sides[usize::from(team)], team);
            seated.push(open);
        }
        self.lobby.slots = seated;
        if let NetMode::Host(host) = &self.net {
            for (idx, slot) in self.lobby.slots.iter().enumerate() {
                host.update_slot(idx, slot.faction_code.clone(), slot.team, slot.controller.clone());
            }
        }
        reconcile_loadout(self);
        self.ranked.status = format!("Draft complete: {}.", map_name(&self.catalog, &outcome.map));
    }

    /// The public half of the player's key, as servers know this installation.
    pub fn pubkey_hex(&self) -> Option<String> {
        self.identity.as_ref().map(|identity| identity.pubkey_hex())
    }

    /// Ask for a session on the dedicated server at [`RankedDraftPanel::server_addr`].
    pub fn request_server_connect(&mut self) -> bool {
        let addr = self.ranked.server_addr.trim().to_string();
        if addr.is_empty() || !addr.contains(':') {
            self.ranked.status = "Enter the server as host:port.".into();
            return false;
        }
        self.remember_server_addr(&addr);
        self.pending_server_session = Some(ServerSessionRequest {
            addr: addr.clone(),
            self_host: false,
            spectator: self.ranked.spectator,
            player_name: self.player_name.clone(),
            size: self.ranked.size,
            mode: self.ranked.mode,
            data_dir: None,
            pubkey_hex: self.pubkey_hex(),
            room_id: None,
        });
        self.ranked.status = format!("Connecting to poz2-server at {addr}...");
        true
    }

    /// Ask `main.rs` to self-host an `poz2-server` session in this process.
    pub fn request_self_host_server(&mut self) {
        self.pending_server_session = Some(ServerSessionRequest {
            addr: SELF_HOST_BIND_ADDR.to_string(),
            self_host: true,
            spectator: self.ranked.spectator,
            player_name: self.player_name.clone(),
            size: self.ranked.size,
            mode: self.ranked.mode,
            data_dir: self_host_data_dir(),
            pubkey_hex: self.pubkey_hex(),
            room_id: None,
        });
        self.ranked.status = format!("Self-hosting an poz2-server on {SELF_HOST_BIND_ADDR}.");
    }

    /// Apply one Milestone 41 lobby button.
    pub fn apply_m41_button(&mut self, button: M41LobbyButton) {
        if !matches!(button, M41LobbyButton::ServerAddr) {
            self.ranked.editing_server_addr = false;
        }
        if !matches!(button, M41LobbyButton::TransferTaxEdit) {
            self.commit_tax_edit();
        }
        match button {
            M41LobbyButton::Rule(field) => {
                self.cycle_match_rule(field);
            }
            M41LobbyButton::OpenDraft => {
                self.ranked.open = !self.ranked.open;
            }
            M41LobbyButton::CloseDraft => self.ranked.open = false,
            M41LobbyButton::DraftMode | M41LobbyButton::DraftSize | M41LobbyButton::DraftSpectator
                if self.session_draft.is_some() =>
            {
                self.ranked.status = "The session's draft is under way.".into();
            }
            M41LobbyButton::DraftMode => {
                self.ranked.mode = match self.ranked.mode {
                    poz2_net::DraftMode::RollUntilReady => poz2_net::DraftMode::CaptainsDraft,
                    poz2_net::DraftMode::CaptainsDraft => poz2_net::DraftMode::RollUntilReady,
                };
                self.ranked.draft = None;
                self.ranked.status = format!("Mode: {}.", draft_mode_label(self.ranked.mode));
            }
            M41LobbyButton::DraftSize => {
                let all = poz2_net::TeamSize::ALL;
                let i = all.iter().position(|s| *s == self.ranked.size).unwrap_or(0);
                self.ranked.size = all[(i + 1) % all.len()];
                self.ranked.draft = None;
                self.ranked.status = format!("Ranked {}.", self.ranked.size.label());
            }
            M41LobbyButton::DraftRoll => self.draft_roll(),
            M41LobbyButton::DraftReady => self.draft_toggle_ready(),
            M41LobbyButton::DraftSpectator => {
                self.ranked.spectator = !self.ranked.spectator;
                self.ranked.draft = None;
            }
            M41LobbyButton::DraftMap(i) => self.draft_veto(usize::from(i)),
            M41LobbyButton::DraftSeat { team, row } => {
                let id = self
                    .ranked
                    .draft
                    .as_ref()
                    .and_then(|d| d.teams.get(usize::from(team & 1))?.get(usize::from(row)).copied());
                if let Some(id) = id {
                    self.draft_player_clicked(id);
                }
            }
            M41LobbyButton::DraftUnpicked(i) => {
                let id = self.ranked.draft.as_ref().and_then(|d| d.unpicked().get(usize::from(i)).copied());
                if let Some(id) = id {
                    self.draft_player_clicked(id);
                }
            }
            M41LobbyButton::ServerAddr => {
                self.ranked.editing_server_addr = !self.ranked.editing_server_addr;
            }
            M41LobbyButton::ServerConnect => {
                self.request_server_connect();
            }
            M41LobbyButton::MapSides => match_rules_sheet::cycle_map_sides(self),
            M41LobbyButton::Spectating => match_rules_sheet::cycle_watch_policy(self),
            M41LobbyButton::Fog => self.reveal_map = !self.reveal_map,
            M41LobbyButton::ServerSelfHost => self.request_self_host_server(),
            M41LobbyButton::TransferTaxEdit => {
                if self.tax_edit.is_some() {
                    self.commit_tax_edit();
                } else if !self.sets_rules() {
                    self.status_text = "The host sets the match rules.".into();
                } else {
                    self.tax_edit = Some(String::new());
                }
            }
            M41LobbyButton::StartSpot(k) => self.claim_start_spot(usize::from(k)),
        }
    }

    /// Milestone 47d: set the transfer tax to a typed whole percent, clamped to
    /// `0..=50` by [`poz2_sim::MatchRules::sanitized`]. Returns whether it was saved.
    pub fn set_transfer_tax(&mut self, pct: u32) -> bool {
        let mut rules = self.active_match_rules();
        rules.resource_transfer_tax_pct = pct.min(u32::from(u8::MAX)) as u8;
        let saved = self.set_match_rules(rules);
        if saved {
            self.status_text = format!(
                "Transfer Tax: {}%.",
                self.profiles.match_rules.resource_transfer_tax_pct
            );
        }
        saved
    }

    /// Close the typed transfer-tax field, saving the digits typed (an empty field keeps
    /// the current tax).
    fn commit_tax_edit(&mut self) {
        let Some(text) = self.tax_edit.take() else {
            return;
        };
        if let Ok(pct) = text.parse::<u32>() {
            self.set_transfer_tax(pct);
        }
    }

    /// One key in the typed transfer-tax field: digits, Backspace, and Enter, which saves.
    fn type_tax_edit(&mut self, ev: &bevy::input::keyboard::KeyboardInput) {
        let confirm = matches!(ev.logical_key, Key::Enter) || ev.key_code == KeyCode::NumpadEnter;
        let erase = matches!(ev.logical_key, Key::Backspace) || ev.key_code == KeyCode::Backspace;
        if confirm {
            self.commit_tax_edit();
        } else if let Some(buffer) = self.tax_edit.as_mut() {
            if erase {
                buffer.pop();
            } else if let Key::Character(text) = &ev.logical_key {
                for c in text.chars().filter(char::is_ascii_digit) {
                    if buffer.len() < TAX_EDIT_MAX_DIGITS {
                        buffer.push(c);
                    }
                }
            }
        }
    }

    /// Milestone 47d: the lobby `player_id` the Team Pick picker claims for.
    fn start_pick_id(&self) -> Option<u8> {
        if let Some(session) = &self.session_start_picks {
            return Some(session.me);
        }
        self.lobby.slots.get(local_slot_index(self)).map(|s| s.player_id)
    }

    /// Milestone 47d: the side of the map the local team starts on.
    pub fn local_start_side(&self) -> u8 {
        if let Some(session) = &self.session_start_picks {
            return session.side.min(1);
        }
        self.lobby.slots.get(local_slot_index(self)).map_or(0, |s| s.team.min(1)) ^ u8::from(self.lobby.swap_map_sides)
    }

    /// Milestone 47d: the local team's Team Pick claims, `(player_id, start)`.
    pub fn own_team_start_picks(&self) -> Vec<(u8, usize)> {
        if let Some(session) = &self.session_start_picks {
            return session.picks.clone();
        }
        // Online the lobby keeps everybody's claims; offline they are made here.
        let picks =
            if matches!(self.net, NetMode::Offline) { &self.team_start_picks } else { &self.lobby.start_picks };
        let team = self.lobby.slots.get(local_slot_index(self)).map_or(0, |s| s.team);
        let mate = |id: u8| self.lobby.slots.iter().any(|s| s.player_id == id && s.team == team);
        picks.iter().copied().filter(|(id, _)| mate(*id)).collect()
    }

    /// Milestone 47d: whether the Team Pick picker is in use.
    pub fn team_pick_active(&self) -> bool {
        if let Some(session) = &self.session_start_picks {
            return session.rule || self.lobby.rules.team_start_pick || self.profiles.match_rules.team_start_pick;
        }
        let rules = if matches!(self.net, NetMode::Client { .. }) {
            &self.lobby.rules
        } else {
            &self.profiles.match_rules
        };
        rules.team_start_pick
    }

    /// How many starts the local team's side of the selected map has.
    fn own_side_start_count(&self) -> usize {
        self.start_spots
            .as_ref()
            .and_then(|layout| layout.sides.get(usize::from(self.local_start_side())))
            .map_or(0, Vec::len)
            .min(usize::from(MAX_START_SPOTS))
    }

    /// Milestone 47d: claim start `spot` of the local team's side, or give it back when it
    /// is the local player's already. A teammate's start stays theirs. A session asks the server
    /// (`NetMsg::ClaimStartSpot` for the start it holds means "free it"), a LAN or room-code
    /// lobby its host; offline the claim is made here.
    pub fn claim_start_spot(&mut self, spot: usize) {
        if !self.team_pick_active() {
            self.status_text = "Set Start Positions to Team Pick to choose a start.".into();
            return;
        }
        if self.start_spots.is_some() && spot >= self.own_side_start_count() {
            return;
        }
        let Some(me) = self.start_pick_id() else {
            return;
        };
        let pin = self.start_pin(spot);
        let giving_back = pin == StartPin::Mine;
        if let (StartPin::Taken, Some(holder)) = (pin, self.start_spot_holder(spot)) {
            self.status_text = format!("Start {} is {}'s. Pick an open one.", spot + 1, self.start_picker_name(holder));
            return;
        }
        if self.session_start_picks.is_some() {
            self.pending_start_claim = Some(spot);
            let what = if giving_back { "Giving back" } else { "Claiming" };
            self.status_text = format!("{what} Start {}.", spot + 1);
            return;
        }
        if !matches!(self.net, NetMode::Offline) {
            seats::claim_online_start(self, me, spot, giving_back);
            return;
        }
        if giving_back {
            self.team_start_picks.retain(|(id, _)| *id != me);
            self.status_text = format!("Start {} is open again.", spot + 1);
            return;
        }
        self.team_start_picks.retain(|(id, _)| *id != me);
        self.team_start_picks.push((me, spot));
        self.status_text = format!("You start at Start {}.", spot + 1);
    }

    /// The server's session is over: its starts and draft go with it, so that this lobby's own
    /// team and Swap Sides decide where the start pins are, and a click on one claims it here.
    pub fn leave_session(&mut self) {
        self.session_start_picks = None;
        self.pending_start_claim = None;
        if self.session_draft.is_some() {
            self.sync_session_draft(None, None);
        }
    }

    /// Milestone 47d: the start spot the local seat asked to claim in a session, once.
    pub fn take_start_claim(&mut self) -> Option<usize> {
        self.pending_start_claim.take()
    }

    /// Name of lobby player `id` for a start marker.
    fn start_picker_name(&self, id: u8) -> String {
        if let Some(session) = &self.session_start_picks
            && let Some((_, name)) = session.names.iter().find(|(p, _)| *p == id) {
                return name.clone();
            }
        if self.start_pick_id() == Some(id) {
            return "You".to_string();
        }
        self.lobby
            .slots
            .iter()
            .find(|s| s.player_id == id)
            .map(|s| match &s.controller {
                SlotController::Human { name, .. } => name.clone(),
                SlotController::TacticalAi | SlotController::LlmAi { .. } => "CPU".to_string(),
                _ => format!("Player {id}"),
            })
            .unwrap_or_else(|| format!("Player {id}"))
    }

    /// The seat of the local team that holds start `spot`.
    fn start_spot_holder(&self, spot: usize) -> Option<u8> {
        self.own_team_start_picks().into_iter().find(|(_, s)| *s == spot).map(|(id, _)| id)
    }

    /// Whose start `spot` is: the colour of its pin.
    pub fn start_pin(&self, spot: usize) -> StartPin {
        match self.start_spot_holder(spot) {
            Some(id) if Some(id) == self.start_pick_id() => StartPin::Mine,
            Some(_) => StartPin::Taken,
            None => StartPin::Open,
        }
    }

    /// The hover tooltip of a pin: who holds `Start 2` and what a click does.
    fn start_spot_text(&self, k: u8) -> String {
        let n = k + 1;
        match self.start_spot_holder(usize::from(k)) {
            Some(id) if Some(id) == self.start_pick_id() => format!("Start {n} (You) - click to give it back"),
            Some(id) => format!("Start {n} ({})", self.start_picker_name(id)),
            None => format!("Start {n} - click to pick"),
        }
    }

    /// The scenario whose markers the picker shows: the session's map, else the lobby's.
    fn start_spot_map_path(&self) -> String {
        self.session_start_picks
            .as_ref()
            .and_then(|s| s.map_path.clone())
            .unwrap_or_else(|| self.selected_map_path.clone())
    }

    /// Text of one Milestone 41 lobby label.
    pub fn m41_text(&self, role: M41LobbyText) -> String {
        let rules = &self.shown_rules();
        let draft = self.ranked.draft.as_ref();
        match role {
            M41LobbyText::MapSides => match_rules_sheet::map_sides(self).1.to_string(),
            M41LobbyText::Spectating => match_rules_sheet::watch_text(self).to_string(),
            M41LobbyText::Fog => (if self.reveal_map { "Reveal Map" } else { "Standard" }).to_string(),
            M41LobbyText::RuleValue(field) => match_rule_value_text(rules, field),
            M41LobbyText::DraftMode => format!("Mode: {}", draft_mode_label(self.ranked.mode)),
            M41LobbyText::DraftSize => format!("Ranked {}", self.ranked.size.label()),
            M41LobbyText::DraftRoll => if draft.is_some_and(|d| {
                d.mode == poz2_net::DraftMode::RollUntilReady && !d.is_complete()
            }) {
                "Re-Roll"
            } else {
                "Roll"
            }
            .to_string(),
            M41LobbyText::DraftReady => {
                let local = self.draft_local_id();
                let ready = draft.zip(local).is_some_and(|(d, id)| d.ready.contains(&id));
                (if ready { "Ready [x]" } else { "Ready [ ]" }).to_string()
            }
            M41LobbyText::DraftSpectator => format!(
                "Spectator: {}",
                if self.ranked.spectator { "On" } else { "Off" }
            ),
            M41LobbyText::DraftStatus => {
                let phase = draft.map(draft_phase_label).unwrap_or_default();
                if phase.is_empty() {
                    self.ranked.status.clone()
                } else {
                    format!("{phase} | {}", self.ranked.status)
                }
            }
            M41LobbyText::DraftTeamHeader(team) => {
                let elo = draft.map(|d| d.team_elo(usize::from(team & 1))).unwrap_or(0.0);
                // The drafted players' armies name the side once the draft has seated them.
                let side = match draft.and_then(|d| d.teams.get(usize::from(team & 1))) {
                    Some(ids) if self.ranked.outcome_applied => team_sides::draft_side(&self.lobby, ids),
                    _ => TeamSide::Mixed,
                };
                let name = team_sides::team_title(team & 1, side);
                if elo > 0.0 { format!("{name}  {elo:.0}") } else { name }
            }
            M41LobbyText::DraftSeat { team, row } => draft
                .and_then(|d| d.teams.get(usize::from(team & 1))?.get(usize::from(row)).copied())
                .map(|id| {
                    let d = draft.expect("draft");
                    let mut line = self.ranked.player_name(id);
                    if d.captains.is_some_and(|c| c.contains(&id)) {
                        line.push_str(" (C)");
                    }
                    if d.ready.contains(&id) {
                        line.push_str(" [ready]");
                    }
                    if self.ranked.swap_first == Some(id) {
                        line = format!("> {line}");
                    }
                    line
                })
                .unwrap_or_default(),
            M41LobbyText::DraftUnpicked(i) => draft
                .and_then(|d| d.unpicked().get(usize::from(i)).copied())
                .map(|id| format!("Pick {}", self.ranked.player_name(id)))
                .unwrap_or_default(),
            M41LobbyText::DraftMap(i) => {
                let pool = poz2_net::ranked_map_pool(self.ranked.size);
                let Some(map) = pool.get(usize::from(i)) else {
                    return String::new();
                };
                let title = map_name(&self.catalog, map);
                let Some(d) = draft else {
                    return title;
                };
                let vetoed = d.vetoes.values().any(|v| v.contains(map))
                    || (d.mode == poz2_net::DraftMode::CaptainsDraft && !d.pool.contains(map));
                if d.map.as_deref() == Some(map.as_str()) {
                    format!("> {title} <")
                } else if vetoed {
                    format!("x {title} (vetoed)")
                } else {
                    title
                }
            }
            M41LobbyText::RulesSummary => self.match_rules_summary(),
            M41LobbyText::TransferTaxEdit => match &self.tax_edit {
                Some(buffer) => format!("{buffer}|%"),
                None => format!("{}% ...", rules.resource_transfer_tax_pct),
            },
            M41LobbyText::StartSpot(k) => self.start_spot_text(k),
            M41LobbyText::ServerAddr => {
                if self.ranked.editing_server_addr {
                    format!("{}|", self.ranked.server_addr)
                } else {
                    self.ranked.server_addr.clone()
                }
            }
        }
    }

    /// Whether a Milestone 41 button is shown.
    pub(crate) fn m41_button_shown(&self, button: M41LobbyButton) -> bool {
        let draft = self.ranked.draft.as_ref();
        match button {
            M41LobbyButton::DraftSeat { team, row } => {
                draft.is_some_and(|d| d.teams[usize::from(team & 1)].len() > usize::from(row))
            }
            M41LobbyButton::DraftUnpicked(i) => draft.is_some_and(|d| {
                d.phase == poz2_net::DraftPhase::Picking && d.unpicked().len() > usize::from(i)
            }),
            M41LobbyButton::DraftMap(i) => {
                poz2_net::ranked_map_pool(self.ranked.size).len() > usize::from(i)
            }
            M41LobbyButton::DraftReady => draft.is_some_and(|d| {
                matches!(d.phase, poz2_net::DraftPhase::Rolling | poz2_net::DraftPhase::Ready)
            }),
            // Only the local team's own markers: the enemy's side is never drawn.
            M41LobbyButton::StartSpot(k) => {
                self.team_pick_active() && usize::from(k) < self.own_side_start_count()
            }
            M41LobbyButton::Rule(MatchRuleField::Extra(rule)) => rule.shown(&self.net) && (self.session_view.is_none() || rule != crate::coop_hud::ExtraRule::Sandbox),
            M41LobbyButton::Fog => matches!(self.net, NetMode::Offline) && self.session_view.is_none(),
            _ => true,
        }
    }

    /// Whether a Milestone 41 button shows its highlight.
    fn m41_button_on(&self, button: M41LobbyButton) -> bool {
        let rules = &self.shown_rules();
        match button {
            M41LobbyButton::Fog => self.reveal_map,
            M41LobbyButton::Rule(MatchRuleField::ResourceTransfers) => rules.allow_resource_transfer,
            M41LobbyButton::Rule(MatchRuleField::UnitTransfers) => rules.allow_unit_transfer,
            M41LobbyButton::Rule(MatchRuleField::OrdersWhilePaused) => rules.allow_orders_while_paused,
            M41LobbyButton::Rule(MatchRuleField::WalkInTrenches) => rules.walk_in_trenches,
            M41LobbyButton::Rule(MatchRuleField::QolHelpers) => rules.qol_helpers_allowed,
            M41LobbyButton::Rule(MatchRuleField::Extra(rule)) => rule.on(rules),
            M41LobbyButton::Rule(MatchRuleField::TransferTax) => rules.allow_resource_transfer,
            M41LobbyButton::OpenDraft => self.ranked.open,
            M41LobbyButton::DraftSpectator => self.ranked.spectator,
            M41LobbyButton::ServerAddr => self.ranked.editing_server_addr,
            M41LobbyButton::TransferTaxEdit => self.tax_edit.is_some(),
            M41LobbyButton::StartSpot(k) => self.start_pick_id().is_some_and(|me| {
                self.own_team_start_picks()
                    .iter()
                    .any(|&(id, spot)| id == me && spot == usize::from(k))
            }),
            M41LobbyButton::DraftSeat { team, row } => self
                .ranked
                .draft
                .as_ref()
                .and_then(|d| d.teams[usize::from(team & 1)].get(usize::from(row)).copied())
                .is_some_and(|id| self.ranked.swap_first == Some(id)),
            M41LobbyButton::DraftMap(i) => {
                let pool = poz2_net::ranked_map_pool(self.ranked.size);
                self.ranked
                    .draft
                    .as_ref()
                    .zip(pool.get(usize::from(i)))
                    .is_some_and(|(d, m)| d.map.as_deref() == Some(m.as_str()))
            }
            _ => false,
        }
    }
}

fn draft_mode_label(mode: poz2_net::DraftMode) -> &'static str {
    match mode {
        poz2_net::DraftMode::RollUntilReady => "Roll Until Ready",
        poz2_net::DraftMode::CaptainsDraft => "Captains Draft",
    }
}

fn draft_phase_label(d: &poz2_net::DraftState) -> String {
    match d.phase {
        poz2_net::DraftPhase::Rolling => format!("Roll {}", d.rolls.max(1)),
        poz2_net::DraftPhase::Picking => {
            let team = d.pick_order.get(d.pick_index).copied().unwrap_or(0);
            format!("Team {} picks", team + 1)
        }
        poz2_net::DraftPhase::MapVeto => format!("Team {} strikes a map", d.veto_turn + 1),
        poz2_net::DraftPhase::Ready => "Ready check".to_string(),
        poz2_net::DraftPhase::Complete => "Complete".to_string(),
    }
}

/// Map rows the draft panel lists.
const DRAFT_MAP_ROWS: u8 = 16;
/// Player rows per team in the draft panel (4v4).
const DRAFT_TEAM_ROWS: u8 = 4;

/// A Milestone 41 lobby control.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub enum M41LobbyButton {
    Rule(MatchRuleField),
    /// Toggle the Captains Draft panel.
    OpenDraft,
    CloseDraft,
    DraftMode,
    DraftSize,
    DraftRoll,
    DraftReady,
    DraftSpectator,
    /// Veto / strike row `n` of the ranked pool.
    DraftMap(u8),
    /// A drafted player (pick, or swap with a player of the other team).
    DraftSeat { team: u8, row: u8 },
    /// An unpicked player in the captains' pick phase.
    DraftUnpicked(u8),
    /// Edit the dedicated-server `host:port`.
    ServerAddr,
    ServerConnect,
    ServerSelfHost,
    /// Which end of the map Team 1 starts on.
    MapSides,
    /// Who may watch the match on a server.
    Spectating,
    /// The fog of war of an offline match.
    Fog,
    /// Milestone 47d: the typed transfer-tax field beside the Transfer Tax selector.
    TransferTaxEdit,
    /// Milestone 47d: Team Pick start marker `n` of the local team's side on the minimap.
    StartSpot(u8),
}

/// A Milestone 41 lobby label.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub enum M41LobbyText {
    RuleValue(MatchRuleField),
    DraftMode,
    DraftSize,
    DraftRoll,
    DraftReady,
    DraftSpectator,
    DraftStatus,
    DraftTeamHeader(u8),
    DraftSeat { team: u8, row: u8 },
    DraftUnpicked(u8),
    DraftMap(u8),
    ServerAddr,
    MapSides,
    Spectating,
    Fog,
    /// One-line rules summary on the loading screen.
    RulesSummary,
    /// Milestone 47d: the typed transfer-tax field (`25%`, or the digits being typed).
    TransferTaxEdit,
    /// Milestone 47d: `Start n` and who claimed it, the tooltip of a Team Pick marker.
    StartSpot(u8),
}

/// Root of the Captains Draft modal.
#[derive(Component)]
pub struct M41DraftModal;

const M41_ON: Color = Color::srgba(0.34, 0.28, 0.12, 0.96);
const M41_IDLE: Color = Color::srgba(0.11, 0.118, 0.128, 0.94);
const M41_HOVER: Color = Color::srgba(0.18, 0.22, 0.28, 0.96);

fn spawn_m41_button(
    parent: &mut ChildSpawnerCommands<'_>,
    button: M41LobbyButton,
    text: Option<M41LobbyText>,
    label: &str,
    width: Val,
    height: f32,
    font_size: f32,
) {
    parent
        .spawn((
            Button,
            button,
            Node {
                width,
                height: Val::Px(height),
                flex_shrink: 0.0,
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                border: UiRect::all(Val::Px(1.0)),
                padding: UiRect::axes(Val::Px(4.0), Val::Px(0.0)),
                overflow: Overflow::clip(),
                ..default()
            },
            BackgroundColor(M41_IDLE),
            BorderColor::all(STEEL_EDGE),
            FocusPolicy::Block,
        ))
        .with_children(|inner| {
            let mut ent = inner.spawn((
                Text::new(label),
                TextFont { font_size: FontSize::Px(font_size), ..default() },
                TextColor(PAPER),
                TextLayout::linebreak(LineBreak::NoWrap),
                LobbyLabelFit { base: font_size },
                FocusPolicy::Pass,
                Pickable::IGNORE,
            ));
            if let Some(role) = text {
                ent.insert(role);
            }
        });
}

/// The Match Rules sheet's frame ([`match_rules_sheet`]).
#[derive(Component)]
pub struct LobbyRulesPanel;
/// Gap between a rule's label and its value button. M81: 6 px let the longest label
/// run up against its button; 18 px is the least clear space any row now has.
const RULE_ROW_GAP: f32 = 18.0;
/// Space between two Match Rules rows.
const RULE_ROW_SPACING: f32 = 5.0;
/// Font of a rule's label.
pub const RULE_LABEL_FONT: f32 = 12.0;
/// The typed-tax row's label (was "Custom Transfer Tax (type 0-50%)", 278 px of row in
/// a 274 px panel).
pub const CUSTOM_TAX_LABEL: &str = "Custom Tax (0-50%)";

/// One Match Rules row: `text` on the left in a clipped, growing cell, then `value`.
fn spawn_rule_row(
    rules: &mut ChildSpawnerCommands<'_>,
    text: &str,
    value: impl FnOnce(&mut ChildSpawnerCommands<'_>),
) {
    rules
        .spawn((
            LobbyRuleRow,
            Node {
                width: Val::Percent(100.0),
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                column_gap: Val::Px(RULE_ROW_GAP),
                ..default()
            },
        ))
        .with_children(|row| {
            row.spawn(Node {
                flex_grow: 1.0,
                flex_shrink: 1.0,
                flex_basis: Val::Px(0.0),
                min_width: Val::Px(0.0),
                overflow: Overflow::clip(),
                ..default()
            })
            .with_children(|cell| {
                cell.spawn((
                    LobbyRuleLabel,
                    Text::new(text),
                    TextFont {
                        font_size: FontSize::Px(RULE_LABEL_FONT),
                        ..default()
                    },
                    TextColor(PAPER),
                    TextLayout::linebreak(LineBreak::NoWrap),
                    FocusPolicy::Pass,
                ));
            });
            value(row);
        });
}

/// A Match Rules row (label + value button).
#[derive(Component)]
pub struct LobbyRuleRow;

/// A Match Rules row's label.
#[derive(Component)]
pub struct LobbyRuleLabel;

/// The Ranked Rotation Team & Map Draft and dedicated-server modal (hidden until opened).
fn spawn_m41_draft_modal(root: &mut ChildSpawnerCommands<'_>) {
    root.spawn((
        M41DraftModal,
        Node {
            position_type: PositionType::Absolute,
            left: Val::Percent(50.0),
            top: Val::Percent(50.0),
            width: Val::Px(720.0),
            margin: UiRect {
                left: Val::Px(-360.0),
                top: Val::Px(-280.0),
                ..default()
            },
            flex_direction: FlexDirection::Column,
            row_gap: Val::Px(6.0),
            padding: UiRect::all(Val::Px(10.0)),
            border: UiRect::all(Val::Px(2.0)),
            display: Display::None,
            ..default()
        },
        BackgroundColor(Color::srgba(0.05, 0.055, 0.06, 0.97)),
        BorderColor::all(BRASS),
        FocusPolicy::Block,
        ZIndex(240),
        GlobalZIndex(240),
    ))
    .with_children(|modal| {
        label(modal, "RANKED ROTATION - TEAM & MAP DRAFT", 15.0, GOLD);
        modal.spawn(row_node(4.0)).with_children(|row| {
            let w = Val::Px(128.0);
            spawn_m41_button(row, M41LobbyButton::DraftMode, Some(M41LobbyText::DraftMode), "", Val::Px(170.0), 24.0, 11.0);
            spawn_m41_button(row, M41LobbyButton::DraftSize, Some(M41LobbyText::DraftSize), "", Val::Px(96.0), 24.0, 11.0);
            spawn_m41_button(row, M41LobbyButton::DraftRoll, Some(M41LobbyText::DraftRoll), "Roll", Val::Px(80.0), 24.0, 11.0);
            spawn_m41_button(row, M41LobbyButton::DraftReady, Some(M41LobbyText::DraftReady), "Ready", Val::Px(80.0), 24.0, 11.0);
            spawn_m41_button(row, M41LobbyButton::DraftSpectator, Some(M41LobbyText::DraftSpectator), "", w, 24.0, 11.0);
        });
        modal.spawn((
            Text::new(""),
            TextFont { font_size: FontSize::Px(11.0), ..default() },
            TextColor(MUTED),
            M41LobbyText::DraftStatus,
        ));
        modal
            .spawn(Node {
                flex_direction: FlexDirection::Row,
                column_gap: Val::Px(8.0),
                ..default()
            })
            .with_children(|body| {
                for team in 0..2u8 {
                    body.spawn(Node {
                        width: Val::Px(200.0),
                        flex_direction: FlexDirection::Column,
                        row_gap: Val::Px(3.0),
                        ..default()
                    })
                    .with_children(|col| {
                        col.spawn((
                            Text::new(""),
                            TextFont { font_size: FontSize::Px(12.0), ..default() },
                            TextColor(BRASS),
                            M41LobbyText::DraftTeamHeader(team),
                        ));
                        for row in 0..DRAFT_TEAM_ROWS {
                            spawn_m41_button(
                                col,
                                M41LobbyButton::DraftSeat { team, row },
                                Some(M41LobbyText::DraftSeat { team, row }),
                                "",
                                Val::Percent(100.0),
                                22.0,
                                11.0,
                            );
                        }
                    });
                }
                body.spawn(Node {
                    flex_grow: 1.0,
                    flex_direction: FlexDirection::Column,
                    row_gap: Val::Px(2.0),
                    ..default()
                })
                .with_children(|col| {
                    label(col, "Map pool (click to veto)", 11.0, MUTED);
                    col.spawn(Node {
                        flex_direction: FlexDirection::Row,
                        flex_wrap: FlexWrap::Wrap,
                        column_gap: Val::Px(3.0),
                        row_gap: Val::Px(2.0),
                        ..default()
                    })
                    .with_children(|grid| {
                        for i in 0..DRAFT_MAP_ROWS {
                            spawn_m41_button(
                                grid,
                                M41LobbyButton::DraftMap(i),
                                Some(M41LobbyText::DraftMap(i)),
                                "",
                                // Three to a row: the longest map titles need 170 px.
                                Val::Px(188.0),
                                22.0,
                                11.0,
                            );
                        }
                    });
                });
            });
        modal.spawn(row_node(4.0)).with_children(|row| {
            for i in 0..(DRAFT_TEAM_ROWS * 2 - 2) {
                spawn_m41_button(
                    row,
                    M41LobbyButton::DraftUnpicked(i),
                    Some(M41LobbyText::DraftUnpicked(i)),
                    "",
                    Val::Px(110.0),
                    22.0,
                    10.5,
                );
            }
        });
        label(modal, "DEDICATED SERVER (poz2-server)", 12.0, GOLD);
        modal.spawn(row_node(4.0)).with_children(|row| {
            spawn_m41_button(row, M41LobbyButton::ServerAddr, Some(M41LobbyText::ServerAddr), DEFAULT_SERVER_ADDR, Val::Px(240.0), 26.0, 12.0);
            spawn_m41_button(row, M41LobbyButton::ServerConnect, None, "Connect", Val::Px(96.0), 26.0, 12.0);
            spawn_m41_button(row, M41LobbyButton::ServerSelfHost, None, "Self-Host Server", Val::Px(140.0), 26.0, 12.0);
            spawn_m41_button(row, M41LobbyButton::CloseDraft, None, "Close", Val::Px(80.0), 26.0, 12.0);
        });
    });
}

/// Half the size of a Team Pick start marker, px.
const START_SPOT_HALF: f32 = 9.0;
/// The number on a pin and the rim round it: dark, readable on all three colours.
const START_PIN_INK: Color = Color::srgb(0.04, 0.05, 0.05);
/// The hovered pin and its tooltip lie over the other pins.
const START_PIN_Z: (i32, i32) = (5, 6);

/// Whose a start on the Team Pick map is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartPin {
    /// Nobody's yet: a click picks it.
    Open,
    /// The local player's: a click gives it back.
    Mine,
    /// Another player's.
    Taken,
}

impl StartPin {
    /// Yellow, green or red; a colorblind palette's own three hues instead.
    pub fn color(self, hovered: bool) -> Color {
        use crate::accessibility::Health;
        let color = match self {
            StartPin::Open => Health::Hurt.color(Color::srgb(0.98, 0.80, 0.18)),
            StartPin::Mine => Health::Good.color(Color::srgb(0.27, 0.80, 0.33)),
            StartPin::Taken => Health::Critical.color(Color::srgb(0.92, 0.27, 0.22)),
        };
        if hovered { color.mix(&Color::WHITE, 0.30) } else { color }
    }
}

/// Put Team Pick marker `k` over its start on the lobby minimap (only when it moved).
fn place_start_spot(lobby: &LobbyState, k: u8, node: &mut Mut<Node>) {
    place_on_side(lobby, lobby.local_start_side(), k, node);
}

/// Put `node` over start `k` of `side` of the map.
fn place_on_side(lobby: &LobbyState, side: u8, k: u8, node: &mut Mut<Node>) {
    let spot = lobby.start_spots.as_ref().and_then(|layout| layout.uv(side, usize::from(k)));
    let Some((u, v)) = spot else { return };
    let (left, top) = (Val::Percent(u * 100.0), Val::Percent(v * 100.0));
    if node.left != left || node.top != top {
        node.left = left;
        node.top = top;
    }
}

/// A dim red dot on a start of the other team, so that the two halves of the map are told
/// apart at a glance. Nothing to click, and without a number: who starts where over there is
/// not known.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct EnemyStart(u8);

const ENEMY_START_HALF: f32 = 5.0;
const ENEMY_START_ALPHA: f32 = 0.55;

fn spawn_enemy_starts(image: &mut ChildSpawnerCommands<'_>) {
    for k in 0..MAX_START_SPOTS {
        image.spawn((
            EnemyStart(k),
            NoChrome,
            Node {
                position_type: PositionType::Absolute,
                width: Val::Px(ENEMY_START_HALF * 2.0),
                height: Val::Px(ENEMY_START_HALF * 2.0),
                margin: UiRect {
                    left: Val::Px(-ENEMY_START_HALF),
                    top: Val::Px(-ENEMY_START_HALF),
                    ..default()
                },
                border: UiRect::all(Val::Px(1.0)),
                display: Display::None,
                border_radius: BorderRadius::all(Val::Px(ENEMY_START_HALF)),
                ..default()
            },
            BackgroundColor(StartPin::Taken.color(false).with_alpha(ENEMY_START_ALPHA)),
            BorderColor::all(START_PIN_INK.with_alpha(ENEMY_START_ALPHA)),
            FocusPolicy::Pass,
            Pickable::IGNORE,
            ZIndex(START_PIN_Z.0 - 1),
        ));
    }
}

/// Keep the [`EnemyStart`] dots on the side the local team does not start on, while the pins of
/// its own side are up.
pub(crate) fn sync_enemy_starts(
    lobby: Option<Res<LobbyState>>,
    mut dots: Query<(&EnemyStart, &mut Node, &mut BackgroundColor)>,
) {
    let Some(lobby) = lobby.filter(|l| l.open) else { return };
    let side = 1 - lobby.local_start_side();
    let starts = lobby.start_spots.as_ref().map_or(0, |layout| layout.sides[usize::from(side)].len());
    let picking = lobby.team_pick_active();
    // A colorblind palette's own hue, as the pins have.
    let tint = BackgroundColor(StartPin::Taken.color(false).with_alpha(ENEMY_START_ALPHA));
    for (dot, mut node, mut color) in &mut dots {
        set_display(&mut node, picking && usize::from(dot.0) < starts);
        place_on_side(&lobby, side, dot.0, &mut node);
        color.set_if_neq(tint);
    }
}

/// Milestone 47d: the Team Pick start markers laid over the lobby minimap image. Each is
/// a small numbered circle to click, in its [`StartPin`]'s colour; who holds it is a tooltip
/// of the hovered one only. Positions follow [`StartSpotLayout::uv`] each frame.
fn spawn_start_spot_markers(image: &mut ChildSpawnerCommands<'_>) {
    for k in 0..MAX_START_SPOTS {
        image
            .spawn((
                Button,
                M41LobbyButton::StartSpot(k),
                OwnPaint,
                Node {
                    position_type: PositionType::Absolute,
                    width: Val::Px(START_SPOT_HALF * 2.0),
                    height: Val::Px(START_SPOT_HALF * 2.0),
                    margin: UiRect {
                        left: Val::Px(-START_SPOT_HALF),
                        top: Val::Px(-START_SPOT_HALF),
                        ..default()
                    },
                    border: UiRect::all(Val::Px(2.0)),
                    justify_content: JustifyContent::Center,
                    align_items: AlignItems::Center,
                    overflow: Overflow::visible(),
                    display: Display::None,
                    border_radius: BorderRadius::all(Val::Px(START_SPOT_HALF)),
                    ..default()
                },
                BackgroundColor(StartPin::Open.color(false)),
                BorderColor::all(START_PIN_INK),
                FocusPolicy::Block,
                ZIndex(START_PIN_Z.0),
            ))
            .with_children(|flag| {
                flag.spawn((
                    Text::new(format!("{}", k + 1)),
                    TextFont { font_size: FontSize::Px(11.0), ..default() },
                    TextColor(START_PIN_INK),
                    FocusPolicy::Pass,
                    Pickable::IGNORE,
                ));
                flag.spawn((
                    Text::new(""),
                    TextFont { font_size: FontSize::Px(11.0), ..default() },
                    TextColor(PAPER),
                    TextLayout::no_wrap(),
                    Node {
                        position_type: PositionType::Absolute,
                        top: Val::Px(START_SPOT_HALF * 2.0 + 2.0),
                        padding: UiRect::axes(Val::Px(4.0), Val::Px(1.0)),
                        display: Display::None,
                        ..default()
                    },
                    BackgroundColor(Color::srgba(0.0, 0.0, 0.0, 0.88)),
                    M41LobbyText::StartSpot(k),
                    FocusPolicy::Pass,
                    Pickable::IGNORE,
                ));
            });
    }
}

/// Keep [`LobbyState::start_spots`] on the map the Team Pick picker shows (read from the
/// scenario's `.info` once per map, only while Team Pick is on).
fn sync_start_spots(state: &mut LobbyState, vfs: Option<&crate::VfsResource>) {
    if !state.team_pick_active() {
        return;
    }
    let path = state.start_spot_map_path();
    if path.is_empty() || state.start_spots.as_ref().is_some_and(|l| l.map_path == path) {
        return;
    }
    let Some(vfs) = vfs else {
        return;
    };
    state.start_spots = Some(StartSpotLayout::load(&vfs.vfs, &path).unwrap_or(StartSpotLayout {
        map_path: path,
        sides: [Vec::new(), Vec::new()],
        width: 1.0,
        height: 1.0,
        on_picture: WHOLE_PICTURE,
    }));
}

/// Type into the dedicated-server address field.
fn type_server_addr(state: &mut LobbyState, ev: &bevy::input::keyboard::KeyboardInput) {
    let confirm = matches!(ev.logical_key, Key::Enter) || ev.key_code == KeyCode::NumpadEnter;
    let erase = matches!(ev.logical_key, Key::Backspace) || ev.key_code == KeyCode::Backspace;
    if confirm {
        state.ranked.editing_server_addr = false;
    } else if erase {
        pop_char(&mut state.ranked.server_addr);
    } else if let Key::Character(text) = &ev.logical_key
        && state.ranked.server_addr.len() < 80 && addr_chars(text.as_str()) {
            state.ranked.server_addr.push_str(text.as_str());
        }
}

/// Milestone 41 lobby controls: the Match Rules selectors and the Captains Draft
/// modal. Runs after [`handle_lobby_ui_and_network`] (registered by
/// [`crate::gui::M26HudPlugin`]).
#[allow(clippy::type_complexity)]
pub fn handle_m41_lobby_panels(
    lobby: Option<ResMut<LobbyState>>,
    mut char_ev: MessageReader<bevy::input::keyboard::KeyboardInput>,
    presses: Query<(&Interaction, &M41LobbyButton), (Changed<Interaction>, With<Button>)>,
    mut buttons: Query<
        (&M41LobbyButton, &Interaction, &mut BackgroundColor, &mut Node, Option<&mut ZIndex>),
        Without<M41DraftModal>,
    >,
    mut modal: Query<&mut Node, With<M41DraftModal>>,
    mut texts: Query<
        (&M41LobbyText, &mut Text, &mut Node),
        (Without<M41LobbyButton>, Without<M41DraftModal>),
    >,
) {
    let Some(mut lobby) = lobby else {
        char_ev.clear();
        return;
    };
    if lobby.open {
        let clicks: Vec<M41LobbyButton> = presses
            .iter()
            .filter(|(i, _)| **i == Interaction::Pressed)
            .map(|(_, b)| *b)
            .collect();
        for button in clicks {
            lobby.apply_m41_button(button);
        }
    }
    if lobby.open && lobby.ranked.editing_server_addr {
        for ev in char_ev.read() {
            if ev.state.is_pressed() {
                type_server_addr(&mut lobby, ev);
            }
        }
    } else if lobby.open && lobby.tax_edit.is_some() {
        for ev in char_ev.read() {
            if ev.state.is_pressed() {
                lobby.type_tax_edit(ev);
            }
        }
    } else {
        char_ev.clear();
    }
    if !lobby.open {
        lobby.ranked.editing_server_addr = false;
        lobby.tax_edit = None;
    }
    let shown = lobby.open && lobby.ranked.open;
    for mut node in &mut modal {
        let display = if shown { Display::Flex } else { Display::None };
        if node.display != display {
            node.display = display;
        }
    }
    let mut hovered_pin = None;
    for (button, interaction, mut bg, mut node, z) in &mut buttons {
        let display = if lobby.m41_button_shown(*button) {
            Display::Flex
        } else {
            Display::None
        };
        if node.display != display {
            node.display = display;
        }
        let hovered = *interaction != Interaction::None;
        let mut pin = None;
        if let M41LobbyButton::StartSpot(k) = *button {
            place_start_spot(&lobby, k, &mut node);
            if hovered {
                hovered_pin = Some(k);
            }
            if let Some(mut z) = z {
                z.set_if_neq(ZIndex(if hovered { START_PIN_Z.1 } else { START_PIN_Z.0 }));
            }
            pin = Some(lobby.start_pin(usize::from(k)).color(hovered));
        }
        let color = if let Some(pin) = pin {
            pin
        } else if lobby.m41_button_on(*button) {
            M41_ON
        } else if hovered {
            M41_HOVER
        } else {
            M41_IDLE
        };
        if bg.0 != color {
            bg.0 = color;
        }
    }
    for (role, mut text, mut node) in &mut texts {
        if let M41LobbyText::StartSpot(k) = *role {
            set_display(&mut node, hovered_pin == Some(k));
        }
        let value = sanitize_display_name(&lobby.m41_text(*role));
        if text.0 != value {
            text.0 = value;
        }
    }
}

#[cfg(test)]
/// Step the match seed by hand (tests and tools; the lobby shows no seed). A seed set
/// this way is kept for the next launch ([`LobbyState::fixed_seed`]).
fn nudge_seed(state: &mut LobbyState, delta: i64) {
    match &state.net {
        NetMode::Host(_) => {
            state.status_text =
                "Seed is fixed while hosting. It was locked when the port opened.".into();
        }
        NetMode::Client { .. } => {
            state.status_text = "The host controls the match seed.".into();
        }
        NetMode::Offline => {
            if delta < 0 {
                state.lobby.seed = state.lobby.seed.saturating_sub((-delta) as u64);
            } else {
                state.lobby.seed = state.lobby.seed.saturating_add(delta as u64);
            }
            state.fixed_seed = true;
            state.status_text = format!("Seed {}.", state.lobby.seed);
        }
    }
}

fn arm_launch(
    state: &mut LobbyState,
    lobby: MatchLobbyConfig,
    history: Vec<TickBundle>,
    rejoined: bool,
    player_override: Option<u8>,
) {
    // The seat this machine plays, wherever it moved to; the first player's in a lobby that
    // does not know it.
    let own = state.lobby.slots.get(local_slot_index(state)).map(|s| s.player_id);
    let own = own.filter(|id| lobby.slots.iter().any(|s| s.player_id == *id && matches!(s.controller, SlotController::Human { .. })));
    let local_player_id = player_override.or(own).unwrap_or_else(|| first_human(&lobby));
    let map_path = lobby.map_path.clone();
    state.selected_map_path.clone_from(&map_path);
    state.lobby = lobby.clone();
    let local_commanders = state.local_commanders;
    let local_retail_commanders = state.local_retail_commanders;
    let local_bulletins = state.local_bulletins;
    let local_retail_bulletins = state.local_retail_bulletins;
    let title = selected_title(state);
    let ai_levels = state.ai_levels_for(&lobby);
    state.pending_launch = Some(LaunchMatchRequest {
        map_path,
        lobby,
        local_player_id,
        rejoin_history: history,
        rejoined,
        local_commanders,
        local_retail_commanders,
        local_bulletins,
        local_retail_bulletins,
        ai_levels,
    });
    if let Some(launch) = state.pending_launch.as_ref() {
        let generals = launch_generals(state, &launch.lobby);
        remember_archetypes(launch.lobby.match_id, launch.lobby.seed, &generals);
    }
    state.open = false;
    state.editing_join_addr = false;
    state.map_modal_open = false;
    state.loadout_open = false;
    state.mods_modal_open = false;
    show_loading_screen(state, title);
}

fn remember_client(state: &mut LobbyState, player_id: u8, token: String) {
    if let NetMode::Client {
        assigned_player_id,
        rejoin_token,
        ..
    } = &mut state.net
    {
        *assigned_player_id = Some(player_id);
        *rejoin_token = Some(token);
    }
}

fn apply_server_lobby(state: &mut LobbyState, lobby: &MatchLobbyConfig) {
    state.selected_map_path.clone_from(&lobby.map_path);
    state.lobby = lobby.clone();
    reveal_selected(state);
}

fn pull_host_lobby(state: &mut LobbyState) {
    let seed = state.lobby.seed;
    let refreshed = match &state.net {
        NetMode::Host(host) => {
            let mut lobby = host.lobby();
            lobby.seed = seed;
            Some(lobby)
        }
        _ => None,
    };
    if let Some(lobby) = refreshed {
        state.selected_map_path.clone_from(&lobby.map_path);
        state.lobby = lobby;
    }
}

fn assigned_id(state: &LobbyState) -> Option<u8> {
    match &state.net {
        NetMode::Client {
            assigned_player_id, ..
        } => *assigned_player_id,
        _ => None,
    }
}

fn persist_rejoin(state: &mut LobbyState, token: &str, map_path: &str) -> Result<(), String> {
    let info = SavedRejoinInfo {
        addr: state.joined_room.clone().unwrap_or_else(|| state.join_addr.clone()),
        player_name: state.player_name.clone(),
        rejoin_token: token.to_string(),
        map_path: map_path.to_string(),
    };
    state.saved_rejoin = Some(info.clone());
    store_saved_rejoin(&info)
}

fn rejoin_file_path() -> Option<PathBuf> {
    if cfg!(test) {
        return None;
    }
    poz2_vfs::poz2_data_file("last_rejoin.json")
}

/// Where the rejoin file lived before Milestone 54 (`~/.config/opencoh2`), read when the
/// data-folder copy does not exist yet.
fn legacy_rejoin_file_path() -> Option<PathBuf> {
    if cfg!(test) {
        return None;
    }
    let home = std::env::var_os("HOME").filter(|h| !h.is_empty())?;
    Some(PathBuf::from(home).join(".config").join("opencoh2").join("last_rejoin.json"))
}

fn load_saved_rejoin() -> Option<SavedRejoinInfo> {
    let path = rejoin_file_path()?;
    let path = if path.exists() {
        path
    } else {
        legacy_rejoin_file_path().filter(|p| p.exists()).unwrap_or(path)
    };
    let text = std::fs::read_to_string(path).ok()?;
    serde_json::from_str(&text).ok()
}

fn store_saved_rejoin(info: &SavedRejoinInfo) -> Result<(), String> {
    let path = rejoin_file_path().ok_or_else(|| "no POZ2 data folder".to_string())?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|err| err.to_string())?;
    }
    let body = serde_json::to_string_pretty(info).map_err(|err| err.to_string())?;
    std::fs::write(path, body).map_err(|err| err.to_string())
}

fn default_lobby(map_path: &str, player_name: &str, max_players: usize) -> MatchLobbyConfig {
    let mut lobby = MatchLobbyConfig {
        match_id: nonce().wrapping_mul(0x9E37_79B9),
        map_path: map_path.to_string(),
        seed: nonce() ^ 0xC0E2_5EED,
        slots: Vec::new(),
        started: false,
        rules: poz2_sim::MatchRules::default(),
        // Milestone 76 (BUG-431): announce the signed release this host runs, if any.
        host_release: if cfg!(test) { None } else { poz2_net::local_release_offer().map(Box::new) },
        active_mods: Vec::new(),
        mod_set_hash: String::new(),
        stats_hash: String::new(),
        start_picks: Vec::new(),
        map_sides_randomized: true,
        swap_map_sides: false,
        launch_countdown_ms: None,
        tuning_mods: Default::default(),
    };
    resize_slots(&mut lobby, max_players, player_name);
    lobby
}

fn resize_slots(lobby: &mut MatchLobbyConfig, max_players: usize, player_name: &str) {
    let max_players = max_players.clamp(2, MAX_SLOTS);
    if lobby.slots.len() > max_players {
        lobby.slots.truncate(max_players);
    }
    while lobby.slots.len() < max_players {
        let index = lobby.slots.len();
        let team = (index as u8) % 2;
        lobby.slots.push(LobbySlot {
            player_id: fresh_player_id(&lobby.slots),
            team,
            faction_code: team_sides::new_seat_faction(lobby, team).to_string(),
            controller: default_controller(index, player_name),
            ready: false,
            ai_level: poz2_net::default_ai_level(),
            client_version: String::new(),
            ai_persona: String::new(),
            commanders: Vec::new(),
            bulletins: Vec::new(),
        });
    }
}

/// For the capture tour: two players a side on a map for four, a computer in every other seat.
pub(crate) fn stage_lobby_demo(state: &mut LobbyState) {
    let map = state.catalog.iter().find(|map| map.max_players == 4 && map_listed(state, map)).map(|map| (map.scenario_path.clone(), map.display_name.clone()));
    if let Some((path, name)) = map {
        select_map(state, path, 4, &name);
    }
    for team in [1, 0, 1] {
        if seat_for_cpu(state, team).is_some() {
            add_cpu(state, team);
        }
    }
    state.status_text.clear();
}

fn fresh_player_id(slots: &[LobbySlot]) -> u8 {
    (1..=u8::MAX)
        .find(|id| slots.iter().all(|slot| slot.player_id != *id))
        .unwrap_or(1)
}

fn default_controller(index: usize, player_name: &str) -> SlotController {
    match index {
        0 => SlotController::Human {
            name: player_name.to_string(),
            connected: true,
        },
        1 => SlotController::TacticalAi,
        _ => SlotController::Empty,
    }
}

fn default_faction(team: u8) -> &'static str {
    if team == 0 {
        Faction::Soviet.code()
    } else {
        Faction::Wehrmacht.code()
    }
}

/// Open the army picker for `slot`. A client may only open it on its own seat.
fn open_faction_picker(state: &mut LobbyState, slot: u8) {
    let idx = slot as usize;
    let Some(seat) = state.lobby.slots.get(idx) else {
        return;
    };
    if !slot_active(state, idx) {
        return;
    }
    let foreign_seat = matches!(
        &state.net,
        NetMode::Client { assigned_player_id, .. } if *assigned_player_id != Some(seat.player_id)
    );
    if foreign_seat {
        state.status_text = "Only your own slot can be edited.".into();
        return;
    }
    if let Some(why) = session_view::army_is_settled(state, idx) {
        state.status_text = why.into();
        return;
    }
    if hidden_armies::army_hidden(state, idx) {
        state.status_text = "Enemy armies stay hidden until the match starts.".into();
        return;
    }
    state.faction_picker_slot = Some(slot);
    state.archetype_menu_slot = None;
    state.loadout_context = None;
    state.map_modal_open = false;
    state.mods_modal_open = false;
    state.replays_modal_open = false;
    state.loadout_open = false;
    state.editing_join_addr = false;
}

/// Set the picker's seat to the army at `index` in [`Faction::all`] and close the picker.
fn pick_faction(state: &mut LobbyState, index: u8) {
    let Some(slot) = state.faction_picker_slot.take() else {
        return;
    };
    let Some(faction) = Faction::all().get(index as usize).copied() else {
        return;
    };
    edit_slot(state, slot as usize, SlotEdit::Faction(faction));
}

/// Drop the picker when its seat was removed or the menu closed under it.
fn close_stale_faction_picker(state: &mut LobbyState) {
    let stale = state
        .faction_picker_slot
        .is_some_and(|slot| !state.open || !slot_active(state, slot as usize));
    if stale {
        state.faction_picker_slot = None;
    }
}

fn picker_faction(state: &LobbyState) -> Option<Faction> {
    let slot = state.faction_picker_slot?;
    Faction::from_code(slot_code(state, slot))
}

fn faction_picker_title(state: &LobbyState) -> String {
    match state.faction_picker_slot {
        Some(slot) => format!("SELECT ARMY | {}", player_name_text(state, slot).0),
        None => "SELECT ARMY".to_string(),
    }
}

/// What the open loadout tab lists for the local army, and how much of it this build plays.
/// Counts come from the sim's retail rosters.
fn loadout_count_line(state: &LobbyState) -> String {
    let faction = local_faction(state);
    let entries = loadout_entries(state);
    let total = entries.len();
    let playable = entries.iter().filter(|entry| entry.is_playable()).count();
    let locked = total - playable;
    let noun = if state.loadout_tab == 0 {
        "commanders"
    } else {
        "intel bulletins"
    };
    format!(
        "{}: {total} {noun} | {playable} playable in this build | {locked} locked",
        faction.display_name()
    )
}

fn faction_label(code: &str) -> &'static str {
    match Faction::from_code(code) {
        Some(Faction::Soviet) => "Soviet",
        Some(Faction::Wehrmacht) => "Wehrmacht",
        Some(Faction::UsForces) => "US Forces",
        Some(Faction::Okw) => "OKW",
        Some(Faction::British) => "British",
        None => "Soviet",
    }
}

fn cycle_controller(
    current: &SlotController,
    player_name: &str,
    local_seat: bool,
) -> SlotController {
    match current {
        SlotController::Human { .. } => SlotController::TacticalAi,
        SlotController::TacticalAi | SlotController::LlmAi { .. } => SlotController::Empty,
        SlotController::Empty => SlotController::Human {
            name: if local_seat {
                player_name.to_string()
            } else {
                String::new()
            },
            connected: local_seat,
        },
    }
}

fn controller_label(controller: &SlotController) -> &'static str {
    match controller {
        SlotController::Human { .. } => "Human",
        // The name over it says which.
        SlotController::TacticalAi => "Computer",
        SlotController::LlmAi { .. } => "Computer (LLM)",
        SlotController::Empty => "Open",
    }
}

fn seat_is_ai(controller: &SlotController) -> bool {
    matches!(
        controller,
        SlotController::TacticalAi | SlotController::LlmAi { .. }
    )
}

fn archetypes_for_faction(state: &LobbyState, faction: Faction) -> Vec<&AiArchetype> {
    state.archetype_catalog.iter().filter(|arch| arch.faction == faction).collect()
}

/// Milestone 45b: whether seat `slot` is a tactical CPU (the seats with a skill level).
fn seat_is_tactical_cpu(state: &LobbyState, slot: u8) -> bool {
    state
        .lobby
        .slots
        .get(slot as usize)
        .is_some_and(|seat| seat.controller == SlotController::TacticalAi)
}

/// The level of the CPU in seat `slot` has its buttons: in a server's room for the host only.
fn ai_level_visible(state: &LobbyState, slot: u8) -> bool {
    seat_is_tactical_cpu(state, slot) && (state.session_view.is_none() || session_view::may_set_up(state))
}

/// How a click moves a CPU seat's skill level.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AiLevelStep {
    Down,
    Up,
    /// The next of [`AI_LEVEL_PRESETS`] above the current level, wrapping round to 1.
    NextPreset,
}

/// `Lvl N (tier)` for a CPU seat.
fn ai_level_label(state: &LobbyState, slot: u8) -> String {
    let level = state
        .lobby
        .slots
        .get(slot as usize)
        .map(|seat| state.seat_ai_level_shown(seat))
        .unwrap_or(AiLevel::DEFAULT);
    format!("Lvl {level} ({})", ai_level_tier(level))
}

/// Milestone 45b: change the skill level of the CPU in seat `slot` (host or offline only)
/// and save it to `profiles.json`.
fn step_seat_ai_level(state: &mut LobbyState, slot: u8, step: AiLevelStep) {
    if !seat_is_tactical_cpu(state, slot) {
        return;
    }
    if matches!(state.net, NetMode::Client { .. }) {
        state.status_text = "The host sets computer skill levels.".into();
        return;
    }
    let Some((player_id, shown)) = state.lobby.slots.get(slot as usize).map(|seat| (seat.player_id, seat.ai_level)) else {
        return;
    };
    let in_session = state.session_view.is_some();
    let current = if in_session { AiLevel::new(shown).get() } else { state.profiles.seat_ai_level(player_id) };
    let next = match step {
        AiLevelStep::Down => current.saturating_sub(1).max(AiLevel::MIN),
        AiLevelStep::Up => (current + 1).min(AiLevel::MAX),
        AiLevelStep::NextPreset => AI_LEVEL_PRESETS
            .iter()
            .copied()
            .find(|&preset| preset > current)
            .unwrap_or(AI_LEVEL_PRESETS[0]),
    };
    if in_session {
        if !session_view::seat_ai(state, usize::from(slot), next, None) {
            return;
        }
    } else if state.profiles.set_seat_ai_level(player_id, next) {
        persist_profiles(state);
    }
    state.status_text = format!(
        "CPU {player_id}: level {next} ({}). {AI_LEVEL_TOOLTIP}.",
        ai_level_tier(next)
    );
}

fn toggle_archetype_menu(state: &mut LobbyState, slot: u8) {
    let idx = slot as usize;
    let Some(seat) = state.lobby.slots.get(idx) else {
        return;
    };
    if !seat_is_ai(&seat.controller) {
        return;
    }
    if matches!(state.net, NetMode::Client { .. }) {
        state.status_text = "The host sets computer playstyles.".into();
        return;
    }
    if state.archetype_menu_slot == Some(slot) {
        state.archetype_menu_slot = None;
        return;
    }
    state.archetype_menu_slot = Some(slot);
    state.faction_picker_slot = None;
    state.loadout_context = None;
}

fn pick_archetype_option(state: &mut LobbyState, index: u8) {
    let Some(slot) = state.archetype_menu_slot else {
        return;
    };
    let Some(seat) = state.lobby.slots.get(slot as usize) else {
        state.archetype_menu_slot = None;
        return;
    };
    let faction = Faction::from_code(&seat.faction_code).unwrap_or(Faction::Soviet);
    let player_id = seat.player_id;
    if index == 0 {
        state.seat_archetypes.remove(&player_id);
        state.status_text = "Standard AI (Balanced).".into();
    } else if index == 1 {
        state.seat_archetypes.insert(player_id, RANDOM_GENERAL_ID.into());
        state.status_text = format!("{RANDOM_GENERAL_LABEL}: {RANDOM_GENERAL_HINT}");
    } else if let Some(arch) = archetypes_for_faction(state, faction).get(index as usize - 2) {
        let label = archetype_row_label(arch);
        state.seat_archetypes.insert(player_id, arch.id.clone());
        state.status_text = format!("General: {label}.");
    }
    state.archetype_menu_slot = None;
}

fn close_stale_archetype_menu(state: &mut LobbyState) {
    let stale = state.archetype_menu_slot.is_some_and(|slot| {
        !state.open
            || !state.lobby.slots.get(slot as usize).is_some_and(|seat| {
                seat_is_ai(&seat.controller) && slot_active(state, slot as usize)
            })
    });
    if stale {
        state.archetype_menu_slot = None;
    }
}

/// `Zhukov - Combined Arms Assault`.
fn archetype_row_label(arch: &AiArchetype) -> String {
    ai_personas::by_id(&arch.id).map_or_else(|| arch.player_name.clone(), |general| general.row_label())
}

/// What a dropdown row stands for, in one line.
fn archetype_option_tooltip(state: &LobbyState, index: u8) -> Option<&'static str> {
    let slot = state.archetype_menu_slot?;
    match index {
        0 => Some(STANDARD_AI_HINT),
        1 => Some(RANDOM_GENERAL_HINT),
        _ => {
            let seat = state.lobby.slots.get(slot as usize)?;
            let rows = archetypes_for_faction(state, Faction::from_code(&seat.faction_code)?);
            ai_personas::by_id(&rows.get(index as usize - 2)?.id).map(|general| general.tooltip)
        }
    }
}

/// What the general on seat `slot` is known for.
fn seat_general_tooltip(state: &LobbyState, slot: u8) -> Option<&'static str> {
    let seat = state.lobby.slots.get(slot as usize)?;
    match state.seat_general_id(seat)? {
        RANDOM_GENERAL_ID => Some(RANDOM_GENERAL_HINT),
        id => ai_personas::by_id(id).map(|general| general.tooltip),
    }
}

/// Drop a general the seat's army does not have. A lobby saved before the generals names a
/// replay opening instead, and gets the general who stands in for it.
fn clear_incompatible_archetype(state: &mut LobbyState, idx: usize) {
    let Some(seat) = state.lobby.slots.get(idx) else {
        return;
    };
    let faction = Faction::from_code(&seat.faction_code);
    let player_id = seat.player_id;
    let Some(id) = state.seat_archetypes.get(&player_id).cloned() else {
        return;
    };
    let rows = faction.map(|faction| archetypes_for_faction(state, faction)).unwrap_or_default();
    if rows.iter().any(|arch| arch.id == id) || (id == RANDOM_GENERAL_ID && !rows.is_empty()) {
        return;
    }
    let stand_in = faction
        .filter(|_| !ai_personas::is_general_id(&id))
        .map(|faction| ai_personas::from_legacy_id(&id, faction).id)
        .filter(|general| rows.iter().any(|arch| arch.id == *general));
    match stand_in {
        Some(general) => state.seat_archetypes.insert(player_id, general.to_string()),
        None => state.seat_archetypes.remove(&player_id),
    };
}

/// The general of a seat as its card has him: how he fights, since the name over it says who he is.
fn seat_style(state: &LobbyState, slot: u8) -> String {
    let id = state.lobby.slots.get(slot as usize).and_then(|seat| state.seat_general_id(seat));
    let known = |id: &&str| state.archetype_catalog.iter().any(|arch| arch.id == **id);
    id.filter(known).and_then(ai_personas::by_id).map_or_else(|| archetype_label(state, slot), |general| general.style.to_string())
}

fn archetype_label(state: &LobbyState, slot: u8) -> String {
    let Some(id) = state.lobby.slots.get(slot as usize).and_then(|seat| state.seat_general_id(seat)) else {
        return "Standard AI (Balanced)".to_string();
    };
    if id == RANDOM_GENERAL_ID {
        return RANDOM_GENERAL_LABEL.to_string();
    }
    let Some(arch) = state.archetype_catalog.iter().find(|arch| arch.id == id) else {
        return "Standard AI (Balanced)".to_string();
    };
    ellipsize_chars(&archetype_row_label(arch), 36)
}

fn archetype_option_text(state: &LobbyState, index: u8) -> (String, Color) {
    let Some(slot) = state.archetype_menu_slot else {
        return (String::new(), MUTED);
    };
    let Some(seat) = state.lobby.slots.get(slot as usize) else {
        return (String::new(), MUTED);
    };
    let faction = Faction::from_code(&seat.faction_code).unwrap_or(Faction::Soviet);
    let rows = archetypes_for_faction(state, faction);
    let selected = archetype_option_selected(state, slot, index);
    let color = if selected { GOLD } else { PAPER };
    if index == 0 {
        return ("Standard AI (Balanced)".to_string(), color);
    }
    if index == 1 {
        return (RANDOM_GENERAL_LABEL.to_string(), color);
    }
    match rows.get(index as usize - 2) {
        Some(arch) => (archetype_row_label(arch), color),
        None => (String::new(), MUTED),
    }
}

fn archetype_option_selected(state: &LobbyState, slot: u8, index: u8) -> bool {
    let Some(player_id) = state
        .lobby
        .slots
        .get(slot as usize)
        .map(|seat| seat.player_id)
    else {
        return false;
    };
    let current = state.seat_archetypes.get(&player_id);
    if index == 0 {
        return current.is_none();
    }
    if index == 1 {
        return current.is_some_and(|id| id == RANDOM_GENERAL_ID);
    }
    let faction = state
        .lobby
        .slots
        .get(slot as usize)
        .and_then(|seat| Faction::from_code(&seat.faction_code))
        .unwrap_or(Faction::Soviet);
    archetypes_for_faction(state, faction)
        .get(index as usize - 2)
        .is_some_and(|arch| current == Some(&arch.id))
}

fn archetype_option_count(state: &LobbyState) -> usize {
    let Some(slot) = state.archetype_menu_slot else {
        return 0;
    };
    let faction = state
        .lobby
        .slots
        .get(slot as usize)
        .and_then(|seat| Faction::from_code(&seat.faction_code))
        .unwrap_or(Faction::Soviet);
    2 + archetypes_for_faction(state, faction).len()
}

fn presence_label(controller: &SlotController) -> &'static str {
    match controller {
        SlotController::Human {
            connected: true, ..
        } => "ONLINE",
        SlotController::Human {
            connected: false, ..
        } => "OFFLINE",
        SlotController::TacticalAi | SlotController::LlmAi { .. } => "AI",
        SlotController::Empty => "EMPTY",
    }
}

fn presence_color(controller: &SlotController) -> Color {
    match controller {
        SlotController::Human {
            connected: true, ..
        } => ONLINE,
        SlotController::TacticalAi | SlotController::LlmAi { .. } => BRASS,
        _ => OFFLINE,
    }
}

fn first_human(lobby: &MatchLobbyConfig) -> u8 {
    lobby
        .slots
        .iter()
        .find_map(|slot| match &slot.controller {
            SlotController::Human { .. } => Some(slot.player_id),
            _ => None,
        })
        .unwrap_or(1)
}

fn nonce() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos() as u64)
        .unwrap_or(1)
}

/// The map browser's lower filter bar, left to right: `All / Summer / Winter`, then
/// `Community` and `Automatch`.
pub const MAP_BROWSER_LOWER_FILTERS: &[(LobbyButton, LobbyTextRole)] = &[
    (LobbyButton::Climate(0), LobbyTextRole::FilterClimate(0)),
    (LobbyButton::Climate(1), LobbyTextRole::FilterClimate(1)),
    (LobbyButton::Climate(2), LobbyTextRole::FilterClimate(2)),
    (LobbyButton::ToggleCommunityMaps, LobbyTextRole::CommunityMaps),
    (LobbyButton::ToggleAutomatchMaps, LobbyTextRole::AutomatchMaps),
];

/// The maps the browser lists: the automatch rotation first, then the other official maps, then
/// the community's, each in the catalog's own order (size, then name).
fn filtered_maps(state: &LobbyState) -> Vec<&MapCatalogEntry> {
    let mut maps: Vec<&MapCatalogEntry> = state.catalog.iter().filter(|entry| map_listed(state, entry)).collect();
    maps.sort_by_cached_key(|entry| MapSource::of(entry));
    maps
}

/// Whether `entry` passes every filter of the browser.
fn map_listed(state: &LobbyState, entry: &MapCatalogEntry) -> bool {
    map_size_ok(state, entry, state.show_automatch_maps)
        && map_climate_ok(state, entry)
        && (state.show_community_maps || is_official_rotation_map(entry))
        && (!state.show_automatch_maps || entry.is_automatch())
}

fn map_climate_ok(state: &LobbyState, entry: &MapCatalogEntry) -> bool {
    state.filter_winter.is_none_or(|winter| entry.is_winter == winter)
}

/// Where a map comes from, most played first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum MapSource {
    Automatch,
    Official,
    Community,
}

impl MapSource {
    fn of(entry: &MapCatalogEntry) -> Self {
        if entry.is_automatch() {
            Self::Automatch
        } else if is_official_rotation_map(entry) {
            Self::Official
        } else {
            Self::Community
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Automatch => "Automatch",
            Self::Official => "Official",
            Self::Community => "Community",
        }
    }
}

/// After a change of filter the list starts at its top, or at the selected map when that is
/// still listed. The selection itself never changes.
fn map_filter_changed(state: &mut LobbyState) {
    state.page = 0;
    state.map_scroll_target = Some(0.0);
    reveal_selected(state);
}

/// The ranked queue a map-size tab stands for while `Automatch` is on: the `1v1` tab
/// (two players) is the 1v1 queue, up to the `4v4` tab (eight players).
pub fn automatch_bracket_for_players(players: u32) -> Option<poz2_map::AutomatchBracket> {
    poz2_map::AutomatchBracket::ALL
        .into_iter()
        .find(|b| b.team_size() * 2 == players)
}

/// Whether `entry` passes the size tab. With `by_bracket` (the `Automatch` toggle on)
/// a size tab means that ranked queue, so `Automatch` + `4v4` lists the maps the 4v4
/// queue plays (Red Ball Express, Whiteball Express, the six-player Lanzerath Ambush)
/// rather than every eight-player layout.
fn map_size_ok(state: &LobbyState, entry: &MapCatalogEntry, by_bracket: bool) -> bool {
    let Some(count) = state.filter_players else {
        return true;
    };
    match automatch_bracket_for_players(count).filter(|_| by_bracket) {
        Some(bracket) => poz2_map::automatch_brackets(&entry.scenario_path).contains(&bracket),
        None => entry.max_players == count,
    }
}

/// Automatch-lineup maps that match the size (as a ranked queue) and climate filters,
/// whatever the Automatch and Community toggles say (the count on the toggle).
fn automatch_map_count(state: &LobbyState) -> usize {
    state
        .catalog
        .iter()
        .filter(|entry| {
            entry.is_automatch() && map_size_ok(state, entry, true) && map_climate_ok(state, entry)
        })
        .count()
}

/// Community, mod and test maps that match the size and climate filters: what the Community
/// toggle adds.
fn community_map_count(state: &LobbyState) -> usize {
    let extra = |entry: &&MapCatalogEntry| {
        map_size_ok(state, entry, false) && map_climate_ok(state, entry) && !is_official_rotation_map(entry)
    };
    state.catalog.iter().filter(extra).count()
}

/// `Automatch (24)`, with the `+ ` check mark while the filter is on.
fn automatch_filter_label(state: &LobbyState) -> String {
    check_label(
        state.show_automatch_maps,
        &format!("Automatch ({})", automatch_map_count(state)),
    )
}

fn page_count(len: usize) -> usize {
    if len == 0 { 1 } else { len.div_ceil(PAGE_SIZE) }
}

fn clamp_page(state: &mut LobbyState) {
    let pages = page_count(state.catalog.iter().filter(|entry| map_listed(state, entry)).count());
    if state.page >= pages {
        state.page = pages - 1;
    }
}

fn reveal_selected(state: &mut LobbyState) {
    let maps = filtered_maps(state);
    if let Some(index) = maps
        .iter()
        .position(|entry| entry.scenario_path == state.selected_map_path)
    {
        state.page = index / PAGE_SIZE;
        // Two rows of context above the armed map.
        let row = (index % PAGE_SIZE).saturating_sub(2);
        state.map_scroll_target = Some(row as f32 * LIST_ROW_PITCH);
    }
}

fn map_on_page<'a>(
    maps: &[&'a MapCatalogEntry],
    page: usize,
    row: u8,
) -> Option<&'a MapCatalogEntry> {
    maps.get(page * PAGE_SIZE + row as usize).copied()
}

/// Fill and edge of a filter of the map browser: brass-lit steel while it is on.
fn filter_look(on: bool) -> (Color, Color) {
    if on { (ROW_ON, GOLD) } else { (ROW_BG, STEEL_EDGE) }
}

fn button_style(
    state: &LobbyState,
    maps: &[&MapCatalogEntry],
    button: LobbyButton,
) -> (Color, Color, bool) {
    match button {
        LobbyButton::Players(count) => {
            let on = match (count, state.filter_players) {
                (0, None) => true,
                (n, Some(selected)) => u32::from(n) == selected,
                _ => false,
            };
            let (bg, edge) = filter_look(on);
            (bg, edge, true)
        }
        LobbyButton::Climate(which) => {
            let on = matches!((which, state.filter_winter), (0, None) | (1, Some(false)) | (2, Some(true)));
            let (bg, edge) = filter_look(on);
            (bg, edge, true)
        }
        LobbyButton::Map(row) => {
            let entry = map_on_page(maps, state.page, row);
            let on = entry
                .map(|entry| entry.scenario_path == state.draft_map_path)
                .unwrap_or(false);
            (
                if on { CRIMSON_BAR } else { ROW_BG },
                if on { BRASS } else { STEEL_EDGE },
                entry.is_some(),
            )
        }
        LobbyButton::Team(slot) => (ROW_BG, BRASS, seats::may_switch_team(state, slot as usize)),
        LobbyButton::LeaveRoom => (AXIS, STEEL_EDGE, state.session_view.is_some()),
        LobbyButton::StartDraft => (ROW_BG, BRASS, session_view::may_draft(state)),
        LobbyButton::Resume => (ROW_BG, BRASS, match_pane::may_resume(state)),
        LobbyButton::OpenMap => (ROW_BG, BRASS, may_change_map(state)),
        LobbyButton::OpenRules => (ROW_BG, BRASS, true),
        LobbyButton::ResetRules => (ROW_BG, STEEL_EDGE, state.sets_rules()),
        LobbyButton::Faction(slot) => {
            let code = state
                .lobby
                .slots
                .get(slot as usize)
                .map(|seat| seat.faction_code.as_str())
                .unwrap_or("soviet");
            let edge = match Faction::from_code(code) {
                _ if hidden_armies::army_hidden(state, slot as usize) => STEEL_EDGE,
                Some(faction) if faction.is_allies() => ALLIES,
                Some(_) => AXIS,
                None => STEEL_EDGE,
            };
            (ROW_BG, edge, slot_active(state, slot as usize))
        }
        LobbyButton::Controller(slot) => {
            let own_lobby = state.session_view.is_none();
            let shown = if own_lobby {
                slot_active(state, slot as usize) && !is_local_human(state, slot as usize)
            } else {
                session_view::may_set_up(state) && session_view::seat_without_person(state, slot as usize)
            };
            (ROW_BG, STEEL_EDGE, shown)
        }
        LobbyButton::Archetype(slot) => {
            let shown = state
                .lobby
                .slots
                .get(slot as usize)
                .is_some_and(|seat| seat_is_ai(&seat.controller));
            (ROW_BG, BRASS, shown && state.session_view.is_none())
        }
        LobbyButton::AiLevel(slot) => (ROW_BG, BRASS, ai_level_visible(state, slot)),
        LobbyButton::AiLevelDown(slot) | LobbyButton::AiLevelUp(slot) => (ROW_BG, BRASS_DIM, ai_level_visible(state, slot)),
        LobbyButton::Remove(slot) => {
            let shown = match state.session_view.is_none() {
                true => slot_active(state, slot as usize) && !is_local_human(state, slot as usize),
                false => session_view::may_set_up(state) && seat_is_tactical_cpu(state, slot),
            };
            (Color::srgb(0.42, 0.12, 0.10), STEEL_EDGE, shown)
        }
        LobbyButton::RoomSize | LobbyButton::RoomSizeDown => (ROW_BG, BRASS, session_view::may_set_up(state)),
        LobbyButton::AddCpu(team) => (ROW_BG, BRASS_DIM, add_cpu_visible(state, team)),
        LobbyButton::SwapSides => (ROW_BG, BRASS, state.sets_rules()),
        LobbyButton::FactionPick(index) => {
            let faction = Faction::all().get(index as usize).copied();
            let on = faction.is_some() && faction == picker_faction(state);
            let side = match faction {
                Some(faction) if faction.is_allies() => ALLIES,
                Some(_) => AXIS,
                None => STEEL_EDGE,
            };
            (
                if on { ROW_ON } else { ROW_BG },
                if on { GOLD } else { side },
                faction.is_some(),
            )
        }
        LobbyButton::LoadoutChip { slot, which } => {
            let shown = seats::shows_loadout(state, slot as usize);
            let own = is_local_human(state, slot as usize);
            let equipped = if own { chip_filled(state, which) } else { seats::mate_tile_filled(state, slot, which) };
            (
                if equipped { ROW_ON } else { FIELD_BG },
                if equipped { GOLD } else { BRASS_DIM },
                shown,
            )
        }
        LobbyButton::EquippedSlot(which) => {
            let on = state.loadout_focus == which;
            (
                if on { ROW_ON } else { FIELD_BG },
                if on { GOLD } else { BRASS_DIM },
                true,
            )
        }
        LobbyButton::LoadoutTab(tab) => {
            let on = state.loadout_tab == tab;
            (
                if on { BRASS_DIM } else { ROW_BG },
                if on { GOLD } else { STEEL_EDGE },
                true,
            )
        }
        LobbyButton::LoadoutArmy(index) => {
            let on = Faction::all().get(usize::from(index)) == Some(&local_faction(state));
            // In a room the seat's army is the one that is played.
            let shown = on || matches!(state.net, NetMode::Offline) && state.session_view.is_none();
            (if on { BRASS_DIM } else { ROW_BG }, if on { GOLD } else { STEEL_EDGE }, shown)
        }
        LobbyButton::LoadoutCard(index) => {
            let entry = card_entry(state, index);
            let shown = entry.is_some();
            let locked = entry.is_some_and(|entry| !entry.is_playable());
            let equipped = card_equipped(state, index);
            let (bg, edge) = if equipped {
                (EQUIPPED_BG, GOLD)
            } else if locked {
                (LOCKED_BG, LOCKED_EDGE)
            } else {
                (ROW_BG, STEEL_EDGE)
            };
            (bg, edge, shown)
        }
        LobbyButton::LoadoutPrev | LobbyButton::LoadoutNext => (ROW_BG, STEEL_EDGE, false),
        LobbyButton::LoadoutScroll => (Color::NONE, Color::NONE, state.loadout_open),
        LobbyButton::LoadoutRail => (Color::NONE, Color::NONE, state.loadout_open && state.loadout_picker.overflows()),
        LobbyButton::LoadoutContextSlot(_) => {
            let open = state.loadout_open && state.loadout_context.is_some();
            (ROW_BG, GOLD, open)
        }
        LobbyButton::LoadoutContextUnequip => {
            let open = state.loadout_open
                && state
                    .loadout_context
                    .is_some_and(|index| card_equipped(state, index));
            (ROW_BG, BRASS, open)
        }
        LobbyButton::LoadoutContextCancel => {
            let open = state.loadout_open && state.loadout_context.is_some();
            (ROW_BG, STEEL_EDGE, open)
        }
        LobbyButton::ArchetypeOption(index) => {
            let shown = state.archetype_menu_slot.is_some()
                && (index as usize) < archetype_option_count(state);
            let selected = state
                .archetype_menu_slot
                .is_some_and(|slot| archetype_option_selected(state, slot, index));
            (
                if selected { ROW_ON } else { ROW_BG },
                if selected { GOLD } else { STEEL_EDGE },
                shown,
            )
        }
        LobbyButton::ArchetypeList | LobbyButton::CloseArchetypeMenu => (
            Color::srgba(0.0, 0.0, 0.0, 0.01),
            Color::srgba(0.0, 0.0, 0.0, 0.0),
            state.archetype_menu_slot.is_some(),
        ),
        LobbyButton::Start if start_countdown::lan_countdown(state).is_some() => {
            (start_countdown::CANCEL_BG, GO_EDGE, true)
        }
        LobbyButton::Start if state.session_view.is_some() => {
            let look = state.session_view.as_ref().map(|view| session_view::main_button(view).look());
            let (bg, edge) = look.unwrap_or((GO, GO_EDGE));
            (bg, edge, true)
        }
        LobbyButton::Start => {
            let guest = matches!(state.net, NetMode::Client { .. });
            if state.build_check().is_mismatch() || (!guest && seats::line_up_problem(state).is_some()) {
                // Milestone 65: red while a player runs another build, or the armies do not
                // make a match (Start refuses).
                (CRIMSON_BAR, VERSION_RED_EDGE, true)
            } else {
                // Lit while a press is wanted: a guest's goes dark once they are ready.
                let bg = match (&state.net, guest_ready(state)) {
                    (NetMode::Client { .. }, Some(false)) => GO,
                    (NetMode::Client { .. }, _) => DIM,
                    _ => GO,
                };
                (bg, GO_EDGE, true)
            }
        }
        LobbyButton::JoinAddr => {
            let edge = if state.editing_join_addr {
                BRASS
            } else {
                STEEL_EDGE
            };
            (FIELD_BG, edge, true)
        }
        LobbyButton::Host => (Color::srgb(0.15, 0.28, 0.40), STEEL_EDGE, true),
        LobbyButton::Join => (Color::srgb(0.16, 0.26, 0.20), STEEL_EDGE, true),
        LobbyButton::Prev | LobbyButton::Next => (ROW_BG, STEEL_EDGE, page_count(maps.len()) > 1),
        LobbyButton::ToggleAutomatchMaps => {
            let on = state.show_automatch_maps;
            let (bg, edge) = filter_look(on);
            (bg, edge, true)
        }
        LobbyButton::ToggleCommunityMaps => {
            let on = state.show_community_maps;
            let (bg, edge) = filter_look(on);
            (bg, edge, true)
        }
        LobbyButton::ReplayRow(row) => {
            let shown = (row as usize) < state.replay_entries.len();
            let on = state.replay_selected == Some(row as usize);
            (
                if on { CRIMSON_BAR } else { ROW_BG },
                if on { BRASS } else { STEEL_EDGE },
                shown,
            )
        }
        LobbyButton::ReplayWatch | LobbyButton::ReplayDelete => {
            let ready = selected_replay(state).is_some();
            (if ready { ROW_BG } else { DIM }, BRASS, true)
        }
        LobbyButton::ReplayFolder => (ROW_BG, BRASS, state.replays_dir.is_some()),
        LobbyButton::ReplayRename => {
            let typing = state.text_edit == Some(TextEditTarget::ReplayName);
            let ready = selected_replay(state).is_some();
            (
                if typing {
                    ROW_ON
                } else if ready {
                    ROW_BG
                } else {
                    DIM
                },
                if typing { GOLD } else { BRASS },
                true,
            )
        }
        LobbyButton::ProfileSaveAs => {
            let typing = state.text_edit == Some(TextEditTarget::ProfileName);
            (
                if typing { ROW_ON } else { FIELD_BG },
                if typing { GOLD } else { STEEL_EDGE },
                true,
            )
        }
        _ => (ROW_BG, STEEL_EDGE, true),
    }
}

fn role_text(
    state: &LobbyState,
    maps: &[&MapCatalogEntry],
    role: LobbyTextRole,
) -> (String, Color) {
    match role {
        LobbyTextRole::MapCount => (map_count_line(state, maps.len()), MUTED),
        LobbyTextRole::MapLine(row) => match map_on_page(maps, state.page, row) {
            Some(entry) => (map_line(entry), PAPER),
            None => (String::new(), MUTED),
        },
        LobbyTextRole::Page => {
            let pages = page_count(maps.len());
            if pages > 1 {
                (format!("{} / {pages}", state.page + 1), PAPER)
            } else {
                (String::new(), PAPER)
            }
        }
        LobbyTextRole::MapTitle if state.session_view.as_ref().is_some_and(|view| view.map_open()) => {
            ("Map to be drawn".to_string(), INK)
        }
        LobbyTextRole::MapTitle => (selected_title(state), INK),
        LobbyTextRole::Faction(slot) if hidden_armies::army_hidden(state, slot as usize) => {
            (hidden_armies::HIDDEN_LABEL.to_string(), MUTED)
        }
        LobbyTextRole::Faction(slot) => {
            let code = state
                .lobby
                .slots
                .get(slot as usize)
                .map(|seat| seat.faction_code.as_str())
                .unwrap_or("");
            (faction_label(code).to_string(), PAPER)
        }
        LobbyTextRole::Controller(slot) if session_view::is_closed(state, slot as usize) => ("Closed".to_string(), PAPER),
        LobbyTextRole::Controller(slot) => {
            let label = state
                .lobby
                .slots
                .get(slot as usize)
                .map(|seat| controller_label(&seat.controller))
                .unwrap_or("Open");
            (label.to_string(), PAPER)
        }
        LobbyTextRole::SeatLine(slot) => seat_line(state, slot as usize),
        LobbyTextRole::Blocker => (match_pane::start_blocker(state).unwrap_or_default(), PAPER),
        LobbyTextRole::RulesOwner => (match_rules_sheet::owner_line(state).to_string(), MUTED),
        LobbyTextRole::Start if start_countdown::lan_countdown(state).is_some() => {
            (start_countdown::CANCEL_LABEL.to_string(), BUTTON_TEXT)
        }
        LobbyTextRole::Start if state.session_view.is_some() => {
            let label = state.session_view.as_ref().map_or("", |view| session_view::main_button(view).label());
            (label.to_string(), BUTTON_TEXT)
        }
        LobbyTextRole::Start => (
            match (&state.net, guest_ready(state)) {
                (NetMode::Client { .. }, Some(false)) => "Ready Up",
                (NetMode::Client { .. }, Some(true)) => "Ready [x]",
                (NetMode::Client { .. }, None) => "Waiting for Host",
                _ => "START MATCH",
            }
            .to_string(),
            BUTTON_TEXT,
        ),
        LobbyTextRole::JoinAddr => {
            let text = if state.editing_join_addr {
                format!("{}_", state.join_addr)
            } else {
                state.join_addr.clone()
            };
            (
                text,
                if state.editing_join_addr {
                    BRASS
                } else {
                    PAPER
                },
            )
        }
        LobbyTextRole::Status => (status_banner(state), PAPER),
        LobbyTextRole::PlayerName(slot) => player_name_text(state, slot),
        LobbyTextRole::FactionBadge(slot) if hidden_armies::army_hidden(state, slot as usize) => {
            (hidden_armies::HIDDEN_BADGE.to_string(), PAPER)
        }
        LobbyTextRole::FactionBadge(slot) => {
            let code = slot_code(state, slot);
            (faction_badge(code).to_string(), PAPER)
        }
        LobbyTextRole::FilterPlayers(which) => filter_player_text(state, which),
        LobbyTextRole::FilterClimate(which) => filter_climate_text(state, which),
        LobbyTextRole::MapInfoName => (format!("Map Name     {}", draft_entry_name(state)), INK),
        LobbyTextRole::MapInfoPlayers => {
            (format!("Players      {}", draft_players_label(state)), INK)
        }
        LobbyTextRole::MapInfoClimate => (format!("Climate      {}", draft_climate(state)), INK),
        LobbyTextRole::LoadoutChipText { slot, which } if is_local_human(state, slot as usize) => chip_text(state, which),
        LobbyTextRole::LoadoutChipText { slot, which } => seats::mate_tile_text(state, slot, which),
        LobbyTextRole::EquippedSlotText(which) => equipped_slot_text(state, which),
        LobbyTextRole::LoadoutCount => (loadout_count_line(state), MUTED),
        LobbyTextRole::LoadoutPage => (String::new(), MUTED),
        LobbyTextRole::LoadoutHint => loadout_slots::note_line(state),
        LobbyTextRole::LoadoutTier(index) => {
            let title = BULLETIN_TIERS
                .get(index as usize)
                .map(|tier| tier.title)
                .unwrap_or("");
            (title.to_string(), GOLD)
        }
        LobbyTextRole::ArchetypeOption(index) => archetype_option_text(state, index),
        LobbyTextRole::ArchetypeTooltip => (state.hover_hint.unwrap_or(GENERALS_HINT).to_string(), PAPER),
        LobbyTextRole::FactionPickerTitle => (faction_picker_title(state), BRASS),
        LobbyTextRole::LoadoutCardTitle(index) => card_title(state, index),
        LobbyTextRole::LoadoutMark(index) => {
            let (text, color, _) = loadout_cards::card_badge(state, index);
            (text, color)
        }
        LobbyTextRole::TeamTitle(team) => (team_sides::team_title(team, hidden_armies::shown_team_side(state, team)), PAPER),
        LobbyTextRole::TeamRelation(team) => {
            let own = state.lobby.slots.get(local_slot_index(state)).is_some_and(|s| s.team == team);
            ((if own { "YOUR TEAM" } else { "OPPONENTS" }).to_string(), PAPER.with_alpha(0.85))
        }
        LobbyTextRole::LoadingTitle => {
            let title = state
                .loading_progress
                .as_ref()
                .map(|(name, _)| name.clone())
                .unwrap_or_else(|| selected_title(state));
            (title, INK)
        }
        LobbyTextRole::LoadingProgress => {
            let pct = state
                .loading_progress
                .as_ref()
                .map(|(_, value)| (value * 100.0).round() as i32)
                .unwrap_or(0);
            let line = state.loading_held.map_or_else(|| format!("{pct}%"), |step| format!("{}\u{2026} {pct}%", step.label()));
            (line, INK)
        }
        LobbyTextRole::LoadingRules => (loading_rules(state), INK),
        LobbyTextRole::ModsButton => (match_pane::mods_label(state), BUTTON_TEXT),
        LobbyTextRole::RoomSize => (session_view::size_label(state), BUTTON_TEXT),
        LobbyTextRole::Archetype(slot) => (seat_style(state, slot), PAPER),
        LobbyTextRole::AiLevel(slot) => (ai_level_label(state, slot), PAPER),
        LobbyTextRole::CommunityMaps => {
            let on = state.show_community_maps;
            (check_label(on, &format!("Community ({})", community_map_count(state))), if on { GOLD } else { PAPER })
        }
        LobbyTextRole::AutomatchMaps => {
            let on = state.show_automatch_maps;
            (automatch_filter_label(state), if on { GOLD } else { PAPER })
        }
        LobbyTextRole::ReplayLine(row) => match state.replay_entries.get(row as usize) {
            Some(entry) => (replay_line(entry), PAPER),
            None => (String::new(), MUTED),
        },
        LobbyTextRole::ReplaysSummary => (replays_summary(state), MUTED),
        LobbyTextRole::ReplayRenameText => match state.text_edit {
            Some(TextEditTarget::ReplayName) => (
                if state.text_selected {
                    format!("New name: [{}]   (type to replace it, Backspace to edit it, Escape cancels)", state.text_buffer)
                } else {
                    format!("New name: {}_   (Enter saves, Escape cancels)", state.text_buffer)
                },
                GOLD,
            ),
            _ => (String::new(), MUTED),
        },
        LobbyTextRole::ProfileName => {
            let names = state.profiles.profile_names();
            let index = names
                .iter()
                .position(|name| *name == state.profiles.active_profile)
                .unwrap_or(0);
            (
                format!(
                    "Profile: {}  ({}/{})  >",
                    clip(&state.profiles.active_profile, 18),
                    index + 1,
                    names.len()
                ),
                BUTTON_TEXT,
            )
        }
        LobbyTextRole::ProfileSaveAs => match state.text_edit {
            Some(TextEditTarget::ProfileName) => {
                (format!("Name: {}_  (Enter)", state.text_buffer), GOLD)
            }
            _ => ("Save Profile As...".to_string(), PAPER),
        },
    }
}

fn map_count_line(state: &LobbyState, shown: usize) -> String {
    if shown == 0 {
        "No map matches these filters. The selected map stays.".to_string()
    } else if state.show_automatch_maps {
        format!("{shown} automatch maps  |  wheel or PgUp / PgDn scrolls")
    } else if state.show_community_maps {
        format!("{shown} maps, community included  |  wheel or PgUp / PgDn scrolls")
    } else {
        format!("{shown} official maps  |  wheel or PgUp / PgDn scrolls")
    }
}

/// `[Auto]  Red Ball Express  |  2v2  |  23:14  |  name`; the armies are on the details card.
fn replay_line(entry: &SavedReplayEntry) -> String {
    let secs = entry.duration_secs();
    let length = if secs >= 3600 {
        format!("{}:{:02}:{:02}", secs / 3600, (secs / 60) % 60, secs % 60)
    } else {
        format!("{}:{:02}", secs / 60, secs % 60)
    };
    format!(
        "{}  {}  |  {}  |  {}  |  {}",
        entry.tag(),
        clip(&entry.map_name, 26),
        entry.mode(),
        length,
        clip(&entry.name, 30),
    )
}

fn replays_summary(state: &LobbyState) -> String {
    let autos = state
        .replay_entries
        .iter()
        .filter(|e| e.is_autosave)
        .count();
    let saved = state.replay_entries.len() - autos;
    let folder = state
        .replays_dir
        .as_deref()
        .map(|dir| dir.display().to_string())
        .unwrap_or_else(|| "no replay folder".to_string());
    format!(
        "{autos} autosaves (newest {MAX_AUTOSAVE_REPLAYS} kept), {saved} saved  |  Rename keeps a replay for good  |  {folder}"
    )
}

fn map_line(entry: &MapCatalogEntry) -> String {
    format!(
        "{}     {}     {}     {}",
        parchment_map_name(entry),
        players_label(entry.max_players),
        if entry.is_winter { "Winter" } else { "Summer" },
        MapSource::of(entry).label(),
    )
}

fn selected_title(state: &LobbyState) -> String {
    state.map_title_of(&state.selected_map_path)
}

fn status_banner(state: &LobbyState) -> String {
    let link = match &state.net {
        NetMode::Offline => String::new(),
        NetMode::Host(host) => {
            let addr = host
                .local_addr()
                .map(|socket| socket.to_string())
                .unwrap_or_else(|_| state.host_bind_addr.clone());
            format!("HOST {addr}\n")
        }
        NetMode::Client {
            client,
            assigned_player_id,
            rejoin_token,
        } => {
            let link = if client.is_connected() {
                "ONLINE"
            } else {
                "OFFLINE"
            };
            let slot = assigned_player_id
                .map(|id| id.to_string())
                .unwrap_or_else(|| "-".to_string());
            let token = rejoin_token.as_deref().unwrap_or("-");
            format!("CLIENT {link}  |  slot {slot}  |  token {token}\n")
        }
    };
    let armed = state.pending_launch.as_ref().map(|launch| {
        let kind = if launch.rejoined { "rejoin" } else { "fresh" };
        format!(
            "Armed {kind} launch for {} as player {} ({} slots).\n",
            launch.map_path,
            launch.local_player_id,
            launch.lobby.slots.len(),
        )
    });
    let status = state.hover_hint.unwrap_or(state.status_text.as_str());
    let room = state.session_view.as_ref().map(|view| view.status() + "\n").unwrap_or_default();
    let stats = state.non_standard_stats_note().map(|note| note + "\n").unwrap_or_default();
    format!("{link}{room}{}{}{stats}{status}", armed.unwrap_or_default(), crate::mod_manager::lobby_note(&state.lobby))
}

/// Fold Latin-1 umlauts and accents so Bevy's built-in font does not draw a missing-glyph box.
fn sanitize_display_name(s: &str) -> String {
    if s.is_ascii() {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            'ä' | 'à' | 'á' | 'â' | 'ã' | 'å' | 'ā' => out.push('a'),
            'Ä' | 'À' | 'Á' | 'Â' | 'Ã' | 'Å' | 'Ā' => out.push('A'),
            'ö' | 'ò' | 'ó' | 'ô' | 'õ' | 'ø' | 'ō' => out.push('o'),
            'Ö' | 'Ò' | 'Ó' | 'Ô' | 'Õ' | 'Ø' | 'Ō' => out.push('O'),
            'ü' | 'ù' | 'ú' | 'û' | 'ū' => out.push('u'),
            'Ü' | 'Ù' | 'Ú' | 'Û' | 'Ū' => out.push('U'),
            'ë' | 'è' | 'é' | 'ê' | 'ē' => out.push('e'),
            'Ë' | 'È' | 'É' | 'Ê' | 'Ē' => out.push('E'),
            'ï' | 'ì' | 'í' | 'î' | 'ī' => out.push('i'),
            'Ï' | 'Ì' | 'Í' | 'Î' | 'Ī' => out.push('I'),
            'ÿ' | 'ý' => out.push('y'),
            'Ý' => out.push('Y'),
            'ñ' => out.push('n'),
            'Ñ' => out.push('N'),
            'ç' => out.push('c'),
            'Ç' => out.push('C'),
            'ß' => out.push_str("ss"),
            'æ' => out.push_str("ae"),
            'Æ' => out.push_str("AE"),
            'œ' => out.push_str("oe"),
            'Œ' => out.push_str("OE"),
            '\u{0300}'..='\u{036f}' => {}
            // Bevy's built-in font has no curly quotes. Keep the words and the quote marks.
            '\u{201c}' | '\u{201d}' | '\u{201e}' | '\u{201f}' | '\u{00ab}' | '\u{00bb}' => {
                out.push('"')
            }
            '\u{2018}' | '\u{2019}' | '\u{201a}' | '\u{201b}' => out.push('\''),
            // The signs the game's own lines use: a verified mark, a separator, an ellipsis.
            '\u{2605}' | '\u{b7}' | '\u{2026}' => out.push(ch),
            other if other.is_ascii() => out.push(other),
            _ => {}
        }
    }
    out
}

fn clip(text: &str, max_chars: usize) -> String {
    ellipsize_chars(text, max_chars)
}

/// One or two lines that fit a player-card chip: broken early where the whole name still fits,
/// since the tiles of a small window are narrow, and never longer than [`CHIP_LINE_CHARS`].
fn chip_label(text: &str) -> String {
    let narrow = chip_lines(text, CHIP_NARROW_CHARS);
    if narrow.contains("...") { chip_lines(text, CHIP_LINE_CHARS) } else { narrow }
}

fn chip_lines(text: &str, line_chars: usize) -> String {
    let words: Vec<String> = text
        .split_whitespace()
        .map(|word| ellipsize_chars(word, line_chars))
        .collect();
    if words.is_empty() {
        return String::new();
    }
    let mut lines: Vec<String> = Vec::with_capacity(CHIP_LABEL_LINES);
    let mut index = 0;
    while index < words.len() && lines.len() < CHIP_LABEL_LINES {
        let mut line = words[index].clone();
        index += 1;
        let last_line = lines.len() + 1 == CHIP_LABEL_LINES;
        while index < words.len() {
            let candidate = format!("{line} {}", words[index]);
            if candidate.chars().count() <= line_chars {
                line = candidate;
                index += 1;
                continue;
            }
            if last_line {
                let rest = std::iter::once(line.as_str())
                    .chain(words[index..].iter().map(String::as_str))
                    .collect::<Vec<_>>()
                    .join(" ");
                line = ellipsize_chars(&rest, line_chars);
                index = words.len();
            }
            break;
        }
        lines.push(line);
    }
    debug_assert!(lines.len() <= CHIP_LABEL_LINES);
    debug_assert!(
        lines
            .iter()
            .all(|line| line.chars().count() <= line_chars)
    );
    lines.join("\n")
}

pub(crate) fn ellipsize_chars(text: &str, max_chars: usize) -> String {
    if max_chars == 0 {
        return String::new();
    }
    let count = text.chars().count();
    if count <= max_chars {
        return text.to_string();
    }
    if max_chars < 3 {
        return text.chars().take(max_chars).collect();
    }
    let kept: String = text.chars().take(max_chars - 3).collect();
    format!("{kept}...")
}

/// Height a loadout tile's contents need, in pixels. At most the tile's outer height.
fn chip_stack_height(commander: bool) -> f32 {
    let chrome = CHIP_BORDER * 2.0 + CHIP_PAD * 2.0;
    if commander {
        chrome + CHIP_PORTRAIT + 2.0 * PICTURE_FRAME_PAD + CHIP_GAP + CHIP_LABEL_H
    } else {
        chrome + CHIP_BULLETIN_ICON + 2.0 * PICTURE_FRAME_PAD
    }
}

fn pop_char(text: &mut String) {
    if let Some((index, _)) = text.char_indices().next_back() {
        text.truncate(index);
    }
}

fn addr_chars(text: &str) -> bool {
    !text.is_empty()
        && text
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | ':' | '-' | '_' | '[' | ']'))
}

fn team_seat(team: u8, row: u8) -> u8 {
    // `resize_slots` assigns team = index % 2, so each side owns four seats.
    row * 2 + team
}

fn slot_active(state: &LobbyState, idx: usize) -> bool {
    state
        .lobby
        .slots
        .get(idx)
        .is_some_and(|slot| !matches!(slot.controller, SlotController::Empty))
}

fn local_slot_index(state: &LobbyState) -> usize {
    if let Some(view) = &state.session_view {
        // A spectator has no seat: none of them is their own.
        let own = view.me.and_then(|me| state.lobby.slots.iter().position(|slot| slot.player_id == me));
        return own.unwrap_or(state.lobby.slots.len());
    }
    match &state.net {
        NetMode::Client {
            assigned_player_id: Some(id),
            ..
        } => state
            .lobby
            .slots
            .iter()
            .position(|slot| slot.player_id == *id)
            .unwrap_or(0),
        NetMode::Host(_)
            if let Some(at) = state.host_seat.and_then(|id| state.lobby.slots.iter().position(|s| s.player_id == id)) =>
        {
            at
        }
        _ => state
            .lobby
            .slots
            .iter()
            .position(|slot| {
                matches!(
                    slot.controller,
                    SlotController::Human {
                        connected: true,
                        ..
                    }
                )
            })
            .unwrap_or(0),
    }
}

fn is_local_human(state: &LobbyState, idx: usize) -> bool {
    idx == local_slot_index(state)
        && state
            .lobby
            .slots
            .get(idx)
            .is_some_and(|slot| matches!(slot.controller, SlotController::Human { .. }))
}

fn local_faction(state: &LobbyState) -> Faction {
    Faction::from_code(slot_code(state, local_slot_index(state) as u8)).unwrap_or(Faction::Soviet)
}

fn slot_code(state: &LobbyState, slot: u8) -> &str {
    state
        .lobby
        .slots
        .get(slot as usize)
        .map(|seat| seat.faction_code.as_str())
        .unwrap_or("soviet")
}

fn add_cpu_visible(state: &LobbyState, team: u8) -> bool {
    session_view::may_fill_seats(state) && seat_for_cpu(state, team).is_some()
}

/// The first seat of `team` that is open.
fn seat_for_cpu(state: &LobbyState, team: u8) -> Option<u8> {
    (0..4u8).map(|row| team_seat(team, row)).find(|idx| {
        let open = state.lobby.slots.get(*idx as usize).is_some_and(|slot| matches!(slot.controller, SlotController::Empty));
        open && !session_view::is_closed(state, *idx as usize)
    })
}

fn add_cpu(state: &mut LobbyState, team: u8) {
    let Some(idx) = seat_for_cpu(state, team) else {
        state.status_text = "This team has no open seat.".into();
        return;
    };
    if state.session_view.is_some() {
        session_view::add_ai(state, usize::from(idx));
        return;
    }
    // BUG-298: the CPU joins its teammates' side, whichever that is.
    let idx = idx as usize;
    if !matches!(state.net, NetMode::Client { .. }) {
        let side = team_sides::team_side(&state.lobby, team);
        let code = team_sides::fit_side(&state.lobby.slots[idx].faction_code, side, team);
        state.lobby.slots[idx].faction_code = code;
    }
    if assign_controller(state, idx, SlotController::TacticalAi) {
        let side = if team == 0 { "Team 1" } else { "Team 2" };
        state.status_text = format!("Computer player added to {side}.");
    }
}

fn remove_slot(state: &mut LobbyState, idx: usize) {
    if is_local_human(state, idx) {
        state.status_text = "The local commander stays in the match.".into();
        return;
    }
    if state.session_view.is_some() {
        if session_view::empty_seat(state, idx, false) {
            state.status_text = "Opening the seat...".into();
        }
        return;
    }
    if assign_controller(state, idx, SlotController::Empty) {
        state.status_text = format!("Seat {} is open.", idx + 1);
    }
}

fn assign_controller(state: &mut LobbyState, idx: usize, controller: SlotController) -> bool {
    let Some(mut slot) = state.lobby.slots.get(idx).cloned() else {
        return false;
    };
    if state.hosted_elsewhere() {
        state.status_text = "Only the host can add or remove players.".into();
        return false;
    }
    slot.controller = controller;
    if matches!(state.net, NetMode::Host(_)) {
        let faction = slot.faction_code.clone();
        let team = slot.team;
        let controller = slot.controller.clone();
        if let NetMode::Host(host) = &state.net {
            host.update_slot(idx, faction, team, controller);
        }
        pull_host_lobby(state);
    } else {
        state.lobby.slots[idx] = slot;
    }
    true
}

pub(crate) fn open_loadout(state: &mut LobbyState, which: u8) {
    state.loadout_focus = which.min(5);
    state.loadout_tab = if which < 3 { 0 } else { 1 };
    state.loadout_page = 0;
    state.loadout_open = true;
    state.loadout_context = None;
    state.loadout_scroll_reset = true;
    state.loadout_picker = Default::default();
    state.map_modal_open = false;
    state.mods_modal_open = false;
    state.replays_modal_open = false;
    state.faction_picker_slot = None;
    state.archetype_menu_slot = None;
}

/// Turn the open loadout window to another army. The seat plays its own again once the window
/// is closed ([`session_room::publish_session_loadout`]).
fn show_loadout_army(state: &mut LobbyState, index: u8) {
    let Some(faction) = Faction::all().get(usize::from(index)).copied() else { return };
    session_room::field_army(state, faction.code());
    let slot = if state.loadout_tab == 0 { 0 } else { 3 };
    open_loadout(state, slot);
}

/// Equip or unequip the card at `index` on the open page. Locked cards only explain why.
fn pick_loadout_card(state: &mut LobbyState, index: u8) {
    let Some(entry) = card_entry(state, index) else {
        return;
    };
    match entry {
        LoadoutEntry::Commander(row) => {
            if row.is_playable() {
                toggle_commander(state, row.server_id);
                state.status_text = commander_detail(row);
            } else {
                state.status_text = format!(
                    "{} is locked: this build cannot field it yet.",
                    roster_text(row.name)
                );
            }
        }
        LoadoutEntry::RetailBulletin(row, support) => match support.lock_reason() {
            None => {
                let equipped = toggle_retail_bulletin(state, row.server_id);
                state.status_text = if equipped {
                    format!("{}: {}", roster_text(row.name), roster_text(row.effect))
                } else {
                    format!("{} unequipped.", roster_text(row.name))
                };
            }
            Some(reason) => {
                state.status_text = format!("{} is locked: {reason}.", roster_text(row.name));
            }
        },
    }
}

fn set_loadout_tab(state: &mut LobbyState, tab: u8) {
    let tab = if tab == 0 { 0 } else { 1 };
    if state.loadout_tab != tab {
        state.loadout_tab = tab;
        state.loadout_page = 0;
        state.loadout_scroll_reset = true;
        state.loadout_context = None;
        state.loadout_picker = Default::default();
        // The next card goes into a slot of the kind that is listed.
        if (state.loadout_focus < 3) != (tab == 0) {
            state.loadout_focus = tab * 3;
        }
    }
}

#[cfg(test)]
fn loadout_page_count(_: &LobbyState) -> usize {
    1
}

fn clamp_loadout_page(state: &mut LobbyState) {
    state.loadout_page = 0;
}

/// Left-click: unequip a commander that is already slotted, otherwise write it into the
/// focused commander slot (`0` when a bulletin slot is focused).
fn toggle_commander(state: &mut LobbyState, server_id: u32) {
    if let Some(pos) = state
        .local_retail_commanders
        .iter()
        .position(|commander| *commander == server_id)
    {
        unequip_commander_slot(state, pos);
        state.loadout_focus = pos as u8;
        return;
    }
    let focus = if state.loadout_focus < 3 {
        state.loadout_focus as usize
    } else {
        0
    };
    equip_commander_slot(state, server_id, focus);
}

/// Put `server_id` in commander `slot`. A copy in another slot swaps with this one.
fn equip_commander_slot(state: &mut LobbyState, server_id: u32, slot: usize) {
    let slot = slot.min(2);
    if let Some(pos) = state
        .local_retail_commanders
        .iter()
        .position(|commander| *commander == server_id)
    {
        if pos != slot {
            state.local_retail_commanders.swap(pos, slot);
        }
    } else {
        state.local_retail_commanders[slot] = server_id;
    }
    state.loadout_focus = slot as u8;
    sync_legacy_commanders(state);
}

fn commander_taken(state: &LobbyState, id: u32, except_slot: usize) -> bool {
    state
        .local_retail_commanders
        .iter()
        .enumerate()
        .any(|(index, equipped)| index != except_slot && *equipped == id)
}

/// Replace commander `slot` with that slot's faction default, or the first roster id that
/// is not already equipped. The three slots stay filled.
fn unequip_commander_slot(state: &mut LobbyState, slot: usize) {
    let slot = slot.min(2);
    let faction = local_faction(state);
    let current = state.local_retail_commanders[slot];
    let defaults = faction.default_retail_commanders();
    let preferred = defaults
        .get(slot)
        .copied()
        .filter(|id| *id != current && !commander_taken(state, *id, slot));
    let replacement = preferred.or_else(|| {
        faction
            .commander_roster()
            .into_iter()
            .map(|row| row.server_id)
            .find(|id| *id != current && !commander_taken(state, *id, slot))
    });
    if let Some(id) = replacement {
        state.local_retail_commanders[slot] = id;
        sync_legacy_commanders(state);
    }
}

/// Put retail bulletin `server_id` in bulletin `slot`. A copy in another slot swaps.
fn equip_bulletin_slot(state: &mut LobbyState, server_id: u32, slot: usize) {
    let slot = slot.min(2);
    if let Some(pos) = state
        .local_retail_bulletins
        .iter()
        .position(|held| *held == Some(server_id))
    {
        if pos != slot {
            state.local_retail_bulletins.swap(pos, slot);
            state.local_bulletins.swap(pos, slot);
        }
    } else {
        state.local_retail_bulletins[slot] = Some(server_id);
        state.local_bulletins[slot] = None;
    }
    state.loadout_focus = (slot + 3) as u8;
    // The slot clicked for the next bulletin is filled, however it was.
    state.loadout_picker.slot_chosen = false;
}

fn open_loadout_context(state: &mut LobbyState, index: u8) {
    let Some(entry) = card_entry(state, index) else {
        state.loadout_context = None;
        return;
    };
    if !entry.is_playable() {
        let why = match entry {
            LoadoutEntry::Commander(row) => format!(
                "{} is locked: this build cannot field it yet.",
                roster_text(row.name)
            ),
            LoadoutEntry::RetailBulletin(row, support) => {
                let reason = support
                    .lock_reason()
                    .unwrap_or_else(|| "unavailable".to_string());
                format!("{} is locked: {reason}.", roster_text(row.name))
            }
        };
        loadout_slots::say(state, why);
        state.loadout_context = None;
        return;
    }
    state.loadout_context = Some(index);
}

fn equip_context_slot(state: &mut LobbyState, slot: u8) {
    let Some(index) = state.loadout_context.take() else {
        return;
    };
    equip_card(state, index, slot);
}

/// Put the card at `index` in slot `slot` (`0..3`) of its kind. A card that is in another slot
/// already trades places, so nothing is ever equipped twice.
fn equip_card(state: &mut LobbyState, index: u8, slot: u8) {
    let slot = (slot as usize).min(2);
    let Some(entry) = card_entry(state, index) else {
        return;
    };
    match entry {
        LoadoutEntry::Commander(row) if row.is_playable() => {
            equip_commander_slot(state, row.server_id, slot);
            loadout_slots::say(state, format!("{} equipped in Slot {}.", roster_text(row.name), slot + 1));
        }
        LoadoutEntry::RetailBulletin(row, support) if support.is_equippable() => {
            equip_bulletin_slot(state, row.server_id, slot);
            loadout_slots::say(state, format!("{} equipped in Slot {}.", roster_text(row.name), slot + 1));
        }
        _ => loadout_slots::say(state, "That card cannot be equipped.".into()),
    }
}

fn unequip_context(state: &mut LobbyState) {
    let Some(index) = state.loadout_context.take() else {
        return;
    };
    let Some(entry) = card_entry(state, index) else {
        return;
    };
    match entry {
        LoadoutEntry::Commander(row) => {
            if let Some(pos) = state
                .local_retail_commanders
                .iter()
                .position(|id| *id == row.server_id)
            {
                unequip_commander_slot(state, pos);
                loadout_slots::say(state, format!("{} unequipped.", roster_text(row.name)));
            }
        }
        LoadoutEntry::RetailBulletin(row, _) => {
            if let Some(pos) = state
                .local_retail_bulletins
                .iter()
                .position(|slot| *slot == Some(row.server_id))
            {
                state.local_retail_bulletins[pos] = None;
                state.local_bulletins[pos] = None;
                loadout_slots::say(state, format!("{} unequipped.", roster_text(row.name)));
            }
        }
    }
}

/// Legacy commander per slot: the retail commander's binding, or the army's base
/// commander for that slot.
fn sync_legacy_commanders(state: &mut LobbyState) {
    let faction = local_faction(state);
    let base = CommanderId::for_faction(faction);
    for (i, id) in state.local_retail_commanders.iter().enumerate() {
        state.local_commanders[i] = RetailCommander::by_server_id(*id)
            .and_then(|row| row.playable)
            .unwrap_or(base[i]);
    }
}

/// The retail row in commander slot `slot`.
fn slot_retail_commander(state: &LobbyState, slot: usize) -> Option<&'static RetailCommander> {
    state
        .local_retail_commanders
        .get(slot)
        .copied()
        .and_then(RetailCommander::by_server_id)
}

/// Equip or unequip retail bulletin `server_id`. Returns whether it is now equipped.
fn toggle_retail_bulletin(state: &mut LobbyState, server_id: u32) -> bool {
    if let Some(pos) = state
        .local_retail_bulletins
        .iter()
        .position(|slot| *slot == Some(server_id))
    {
        state.local_retail_bulletins[pos] = None;
        state.loadout_picker.slot_chosen = false;
        return false;
    }
    let slot = bulletin_target_slot(state);
    state.loadout_picker.slot_chosen = false;
    state.local_bulletins[slot] = None;
    state.local_retail_bulletins[slot] = Some(server_id);
    true
}

/// Whether bulletin slot `slot` holds neither a legacy nor a retail bulletin.
fn bulletin_slot_empty(state: &LobbyState, slot: usize) -> bool {
    state.local_bulletins[slot].is_none() && state.local_retail_bulletins[slot].is_none()
}

/// The slot a newly picked bulletin goes into: the one that was clicked for it, else the first
/// empty one, else the focused one.
fn bulletin_target_slot(state: &LobbyState) -> usize {
    if state.loadout_picker.slot_chosen && state.loadout_focus >= 3 {
        return usize::from(state.loadout_focus - 3).min(2);
    }
    if let Some(pos) = (0..3).find(|slot| bulletin_slot_empty(state, *slot)) {
        return pos;
    }
    let slot = if state.loadout_focus >= 3 {
        (state.loadout_focus - 3) as usize
    } else {
        0
    };
    slot.min(2)
}

/// The retail row in bulletin slot `slot`, if a retail bulletin sits there.
fn slot_retail_bulletin(state: &LobbyState, slot: usize) -> Option<&'static RetailBulletin> {
    state
        .local_retail_bulletins
        .get(slot)
        .copied()
        .flatten()
        .and_then(RetailBulletin::by_server_id)
}

/// Keep the equipped commanders and bulletins valid for the local army.
///
/// When the local seat changes army, that army's loadout from the active profile goes
/// on the seat; an army the player has never set up gets its defaults. Every change to
/// a slot is written back to the active profile and saved to `profiles.json`.
fn reconcile_loadout(state: &mut LobbyState) {
    let faction = local_faction(state);
    let commanders_foreign = state
        .local_retail_commanders
        .iter()
        .any(|id| RetailCommander::by_server_id(*id).is_none_or(|row| row.faction != faction));
    // The lobby equips retail rows. Legacy `IntelBulletinId` slots are the old guessed
    // defaults and do not belong on the player card.
    state.local_bulletins = [None, None, None];
    let switched = state.loadout_faction != Some(faction);
    if switched || commanders_foreign {
        if let Some(saved) = saved_loadout_for(&state.profiles, faction) {
            state.local_retail_commanders = saved.commanders;
            state.local_retail_bulletins = saved.bulletins;
            sync_legacy_commanders(state);
        } else if commanders_foreign {
            state.local_commanders = CommanderId::for_faction(faction);
            state.local_retail_commanders = faction.default_retail_commanders();
            replace_incompatible_bulletins(state, faction);
        } else {
            drop_incompatible_bulletins(state, faction);
        }
        state.loadout_faction = Some(faction);
    } else {
        drop_incompatible_bulletins(state, faction);
    }
    remember_loadout(state, faction);
}

/// The active profile's loadout for `faction`, repaired for this build: commanders of
/// another army (or repeats) fall back to the army's defaults, and bulletins the army
/// cannot equip are dropped.
fn saved_loadout_for(store: &UserProfileStore, faction: Faction) -> Option<FactionLoadout> {
    let saved = store.loadout(faction)?;
    let defaults = faction.default_retail_commanders();
    let roster: Vec<u32> = faction
        .commander_roster()
        .into_iter()
        .map(|row| row.server_id)
        .collect();
    let mut commanders = [0u32; 3];
    for slot in 0..3 {
        let id = saved.commanders[slot];
        let valid = RetailCommander::by_server_id(id).is_some_and(|row| row.faction == faction)
            && !commanders[..slot].contains(&id);
        commanders[slot] = if valid {
            id
        } else {
            std::iter::once(defaults[slot])
                .chain(defaults)
                .chain(roster.iter().copied())
                .find(|candidate| !commanders[..slot].contains(candidate))
                .unwrap_or(defaults[slot])
        };
    }
    let mut bulletins = [None; 3];
    for slot in 0..3 {
        let id = saved.bulletins[slot];
        if bulletin_equippable(id, faction) && !bulletins[..slot].contains(&id) {
            bulletins[slot] = id;
        }
    }
    Some(FactionLoadout {
        commanders,
        bulletins,
    })
}

/// Write the seat's loadout into the active profile and save the file when it changed.
fn remember_loadout(state: &mut LobbyState, faction: Faction) {
    let loadout = FactionLoadout {
        commanders: state.local_retail_commanders,
        bulletins: state.local_retail_bulletins,
    };
    if state.profiles.set_loadout(faction, loadout) {
        persist_profiles(state);
    }
}

/// Save [`LobbyState::profiles`]. A failure is reported on the status line.
fn persist_profiles(state: &mut LobbyState) {
    let Some(path) = state.profile_path.clone() else {
        return;
    };
    if let Err(err) = state.profile_on_file().save_to(&path) {
        state.status_text = format!("Could not save profile ({err}).");
    }
}

/// Make `name` the active profile and put its loadout for the local army on the seat.
fn switch_profile(state: &mut LobbyState, name: &str) {
    if !state.profiles.select_profile(name) {
        return;
    }
    state.loadout_faction = None;
    reconcile_loadout(state);
    persist_profiles(state);
    state.status_text = format!("Profile: {name}.");
}

fn cycle_profile(state: &mut LobbyState) {
    let next = state.profiles.next_profile_name();
    if next == state.profiles.active_profile {
        state.status_text =
            format!("Only one profile ({next}). Use Save Profile As to keep another preset.");
        return;
    }
    switch_profile(state, &next);
}

/// Copy every army's loadout into a new named profile and switch to it.
fn save_profile_as(state: &mut LobbyState, name: &str) {
    match state.profiles.save_profile_as(name) {
        Some(stored) => {
            persist_profiles(state);
            state.status_text = format!("Saved profile {stored}.");
        }
        None => state.status_text = "A profile name cannot be blank.".into(),
    }
}

/// Keep the Options row "Default Camera Facing" and the player's profile in step.
/// When the options were just loaded (`options_added`) the lobby's saved choice wins (it
/// is the older, per-profile setting); when the player changed the Options row
/// (`options_changed`) the lobby follows it; otherwise the options follow the lobby.
/// Returns `(lobby_changed, options_changed)`.
pub fn reconcile_camera_facing(
    state: &mut LobbyState,
    options: &mut GameOptions,
    options_added: bool,
    options_changed: bool,
) -> (bool, bool) {
    let lobby_face = state.profiles.camera_face_battlefield;
    if lobby_face == options.face_battlefield_camera {
        return (false, false);
    }
    if options_changed && !options_added {
        state.profiles.camera_face_battlefield = options.face_battlefield_camera;
        persist_profiles(state);
        (true, false)
    } else {
        options.face_battlefield_camera = lobby_face;
        (false, true)
    }
}

fn default_retail_bulletins(faction: Faction) -> [Option<u32>; 3] {
    let mut slots = [None, None, None];
    for (slot, row) in faction
        .equippable_bulletins()
        .into_iter()
        .take(3)
        .enumerate()
    {
        slots[slot] = Some(row.server_id);
    }
    slots
}

fn bulletin_equippable(id: Option<u32>, faction: Faction) -> bool {
    id.is_some_and(|id| {
        RetailBulletin::by_server_id(id).is_some_and(|row| row.support(faction).is_equippable())
    })
}

/// Drop retail rows this army cannot equip. Empty slots stay empty, including ones the
/// player cleared.
fn drop_incompatible_bulletins(state: &mut LobbyState, faction: Faction) {
    for slot in &mut state.local_retail_bulletins {
        if !bulletin_equippable(*slot, faction) {
            *slot = None;
        }
    }
}

/// On a faction change, replace rows the new army cannot equip. Slots the player had
/// already emptied stay empty.
fn replace_incompatible_bulletins(state: &mut LobbyState, faction: Faction) {
    let previous = state.local_retail_bulletins;
    drop_incompatible_bulletins(state, faction);
    let roster = faction.equippable_bulletins();
    let mut used: Vec<u32> = state.local_retail_bulletins.into_iter().flatten().collect();
    for (index, was) in previous.into_iter().enumerate() {
        if was.is_none() || state.local_retail_bulletins[index].is_some() {
            continue;
        }
        let Some(row) = roster
            .iter()
            .copied()
            .find(|row| !used.contains(&row.server_id))
        else {
            break;
        };
        state.local_retail_bulletins[index] = Some(row.server_id);
        used.push(row.server_id);
    }
}

fn accept_draft_map(state: &mut LobbyState) {
    select_draft_map(state);
    state.map_modal_open = false;
}

/// The Map Picker's hint, where its Confirm button used to be.
pub const MAP_PICKER_HINT: &str = "Click a map\nto select it.";

/// The Select Map panel itself (not the dark scrim round it).
#[derive(Component)]
pub struct LobbyMapModalPanel;

/// M81: make the map highlighted in the picker the match's map, at once. The picker keeps
/// its page and scroll position (the player is still browsing), and a map that is already
/// selected is left alone, so a second click neither resets the seats nor re-sends the
/// map to a hosted lobby.
fn select_draft_map(state: &mut LobbyState) {
    let path = state.draft_map_path.clone();
    if path.is_empty() || path == state.selected_map_path {
        return;
    }
    let (page, scroll) = (state.page, state.map_scroll_target);
    if let Some(entry) = catalog_entry(state, &path) {
        let players = entry.max_players as usize;
        let name = entry.display_name.clone();
        select_map(state, path, players, &name);
    } else {
        let players = state.lobby.slots.len().clamp(2, MAX_SLOTS);
        select_map(state, path, players, "Custom Map");
    }
    if state.map_modal_open {
        state.page = page;
        state.map_scroll_target = scroll;
    }
    // A client cannot change the map: its highlight goes back to the host's.
    if state.selected_map_path != state.draft_map_path {
        state.draft_map_path = state.selected_map_path.clone();
    }
}

/// Close the Map Picker, keeping the selected map.
fn close_map_picker(state: &mut LobbyState) {
    state.map_modal_open = false;
    state.draft_map_path = state.selected_map_path.clone();
}

/// Whether a click at `cursor` misses the Select Map `panel` (both in physical pixels),
/// which closes the picker.
pub fn map_picker_click_is_outside(panel: Rect, cursor: Vec2) -> bool {
    !panel.contains(cursor)
}

/// M81: a left click on the scrim round the Select Map panel closes the picker and keeps
/// the selected map. The click that opened the picker (on "Select Map", outside the
/// panel) is not one: the picker must have been open the frame before.
pub fn close_map_picker_on_outside_click(
    lobby: Option<ResMut<LobbyState>>,
    mouse: Res<ButtonInput<MouseButton>>,
    windows: Query<&Window, With<bevy::window::PrimaryWindow>>,
    panels: Query<(&ComputedNode, &UiGlobalTransform), With<LobbyMapModalPanel>>,
    mut was_open: Local<bool>,
) {
    let Some(mut lobby) = lobby else { return };
    let open = lobby.open && lobby.map_modal_open;
    let armed = std::mem::replace(&mut *was_open, open);
    if !(open && armed && mouse.just_pressed(MouseButton::Left)) {
        return;
    }
    let Some(cursor) = windows.iter().next().and_then(|w| w.physical_cursor_position()) else { return };
    let mut panel_rects = panels
        .iter()
        .map(|(node, at)| Rect::from_center_size(at.translation, node.size()))
        .filter(|rect| rect.width() > 1.0 && rect.height() > 1.0)
        .peekable();
    if panel_rects.peek().is_none() {
        return;
    }
    if panel_rects.all(|rect| map_picker_click_is_outside(rect, cursor)) {
        close_map_picker(&mut lobby);
        *was_open = false;
    }
}

fn tick_loading(state: &mut LobbyState, dt: f32, whole: bool) {
    if !state.loading_visible {
        return;
    }
    let progress = if let Some(step) = state.loading_held {
        // The belt creeps on within a step, so a slow disk does not look like a hang.
        let from = state.loading_floor.max(step.share());
        state.loading_floor = from + (step.share_after() - from).max(0.0) * (1.0 - (-dt / 2.0).exp());
        state.loading_timer = 0.0;
        state.loading_floor
    } else {
        state.loading_timer += dt;
        let left = (state.loading_timer / LOADING_SECS).clamp(0.0, 1.0);
        state.loading_floor + (1.0 - state.loading_floor) * left
    };
    if let Some(slot) = state.loading_progress.as_mut() {
        slot.1 = progress;
    }
    if state.loading_timer >= if whole { LOADING_SECS } else { LOADING_SECS + LOADING_SHADERS_SECS } {
        state.loading_visible = false;
    }
}

/// `commander_bag.icon` of the retail commander: the `Icons_commander_portrait_*` symbol
/// of all 67 commanders (for the 15 legacy-bound ones it equals
/// `CommanderId::portrait_icon`).
fn commander_portrait_symbol(row: &RetailCommander) -> &'static str {
    row.portrait_icon
}

fn faction_crest_symbol(code: &str, ai: bool) -> &'static str {
    let faction = Faction::from_code(code).unwrap_or(Faction::Soviet);
    match (faction, ai) {
        (Faction::Soviet, false) => "Icons_factions_faction_soviet_128",
        (Faction::Wehrmacht, false) => "Icons_factions_faction_german_128",
        (Faction::UsForces, false) => "Icons_factions_faction_aef_128",
        (Faction::Okw, false) => "Icons_factions_faction_west_german_128",
        (Faction::British, false) => "Icons_factions_faction_british_128",
        (Faction::Soviet, true) => "Icons_factions_faction_soviet_ai_128",
        (Faction::Wehrmacht, true) => "Icons_factions_faction_german_ai_128",
        (Faction::UsForces, true) => "Icons_factions_faction_aef_ai_128",
        (Faction::Okw, true) => "Icons_factions_faction_west_german_ai_128",
        (Faction::British, true) => "Icons_factions_faction_british_ai_128",
    }
}

fn seat_uses_ai_crest(state: &LobbyState, slot: u8) -> bool {
    state.lobby.slots.get(slot as usize).is_some_and(|seat| {
        matches!(
            seat.controller,
            SlotController::TacticalAi | SlotController::LlmAi { .. }
        )
    })
}

fn loadout_art_symbol(state: &LobbyState, art: LoadoutArt) -> Option<&'static str> {
    match art {
        LoadoutArt::Chip { slot, which } if !is_local_human(state, slot as usize) => {
            seats::mate_tile_icon(state, slot, which)
        }
        LoadoutArt::Chip { which, .. } if which < 3 => {
            slot_retail_commander(state, which as usize).map(commander_portrait_symbol)
        }
        LoadoutArt::Chip { which, .. } => {
            let slot = (which - 3) as usize;
            state
                .local_bulletins
                .get(slot)
                .copied()
                .flatten()
                .map(IntelBulletinId::icon_symbol)
                .or_else(|| slot_retail_bulletin(state, slot).map(|row| row.icon))
        }
        LoadoutArt::Card(index) => card_entry(state, index).map(entry_symbol),
        LoadoutArt::Slot(which) => loadout_slots::slot_entry(state, which).map(entry_symbol),
        LoadoutArt::Ghost => loadout_drag::ghost_symbol(state),
    }
}

fn entry_symbol(entry: LoadoutEntry) -> &'static str {
    match entry {
        LoadoutEntry::Commander(row) => commander_portrait_symbol(row),
        LoadoutEntry::RetailBulletin(row, _) => row.icon,
    }
}

/// Picture tint: greyed for a locked card and for a slot whose item is being dragged.
fn loadout_art_tint(state: &LobbyState, art: LoadoutArt) -> Color {
    match art {
        LoadoutArt::Card(index) if card_entry(state, index).is_some_and(|e| !e.is_playable()) => {
            LOCKED_ART
        }
        LoadoutArt::Slot(which) if loadout_drag::lifted_from(state, which) => LOCKED_ART,
        LoadoutArt::Ghost => loadout_drag::GHOST_ART,
        _ => Color::WHITE,
    }
}

fn sync_loadout_panes(panes: &mut LobbyPaneUi, state: &LobbyState) {
    let commanders = state.loadout_tab == 0;
    for mut node in &mut panes.commander_q {
        set_display(&mut node, commanders);
    }
    let groups = grouped_bulletins(local_faction(state));
    for (pane, mut node) in &mut panes.tier_q {
        let count = groups
            .get(pane.0 as usize)
            .map(|rows| rows.len())
            .unwrap_or(0);
        let shown = state.loadout_tab == 1 && count > 0;
        set_display(&mut node, shown);
    }
}

/// Show or hide a UI node, touching it only when the display actually changes.
///
/// A write through `Mut<Node>` marks the node changed even when the value is the same,
/// and Bevy UI then pushes the node into the layout tree again. Doing that for every
/// lobby button and every loadout card each frame re-laid the whole picker each frame.
pub(crate) fn set_display(node: &mut Mut<Node>, shown: bool) {
    let display = if shown { Display::Flex } else { Display::None };
    if node.display != display {
        node.display = display;
    }
}

fn apply_icon_symbol(image: &mut ImageNode, icons: &crate::gui::UiIconBank, symbol: Option<&str>) {
    let next = symbol
        .and_then(|name| icons.get(name))
        .unwrap_or(TRANSPARENT_IMAGE_HANDLE);
    if image.image != next {
        image.image = next;
    }
}

fn sync_backdrop(
    state: &mut LobbyState,
    vfs: Option<&crate::VfsResource>,
    images: &mut Assets<Image>,
) {
    if state.backdrop_ready {
        return;
    }
    let Some(vfs) = vfs else {
        return;
    };
    for path in [BACKDROP_PRIMARY, BACKDROP_FALLBACK] {
        let Ok(bytes) = vfs.vfs.read(path) else {
            continue;
        };
        let Some(rgba) = decode_rgt_rgba(&bytes) else {
            continue;
        };
        state.backdrop_image = images.add(crate::terrain::rgba_to_bevy_image(rgba));
        break;
    }
    state.backdrop_ready = true;
}

fn lobby_minimap_path(
    vfs: &poz2_vfs::Vfs,
    scenario_path: &str,
    catalog_minimap: Option<&str>,
) -> Option<String> {
    let base = scenario_path.strip_suffix(".sgb").unwrap_or(scenario_path);
    if !base.is_empty() {
        let exact_playable = format!("{base}_mm.tga");
        if vfs.get(&exact_playable).is_some() {
            return Some(exact_playable);
        }
    }
    catalog_minimap.map(str::to_string)
}

/// The picture of the map at `scenario`, when the install has one.
pub(crate) fn scenario_minimap(
    state: &LobbyState,
    vfs: &crate::VfsResource,
    images: &mut Assets<Image>,
    scenario: &str,
) -> Option<Handle<Image>> {
    let listed = catalog_entry(state, scenario).and_then(|entry| entry.minimap_path.as_deref());
    load_minimap_handle(vfs, images, &lobby_minimap_path(&vfs.vfs, scenario, listed)?)
}

fn sync_minimap_cache(
    state: &mut LobbyState,
    vfs: Option<&crate::VfsResource>,
    images: &mut Assets<Image>,
) {
    let Some(vfs) = vfs else {
        return;
    };
    let selected_path = state.selected_map_path.clone();
    let selected_catalog_mm = state
        .catalog
        .iter()
        .find(|entry| entry.scenario_path == selected_path)
        .and_then(|entry| entry.minimap_path.clone());
    let selected_mm = lobby_minimap_path(&vfs.vfs, &selected_path, selected_catalog_mm.as_deref());
    let draft_path = state.draft_map_path.clone();
    let draft_catalog_mm = state
        .catalog
        .iter()
        .find(|entry| entry.scenario_path == draft_path)
        .and_then(|entry| entry.minimap_path.clone());
    let draft_mm = lobby_minimap_path(&vfs.vfs, &draft_path, draft_catalog_mm.as_deref());
    refresh_minimap(
        &mut state.minimap_source,
        &mut state.minimap_image,
        &selected_path,
        selected_mm.as_deref(),
        vfs,
        images,
    );
    refresh_minimap(
        &mut state.draft_minimap_source,
        &mut state.draft_minimap_image,
        &draft_path,
        draft_mm.as_deref(),
        vfs,
        images,
    );
}

fn refresh_minimap(
    source: &mut String,
    handle: &mut Handle<Image>,
    scenario: &str,
    minimap_path: Option<&str>,
    vfs: &crate::VfsResource,
    images: &mut Assets<Image>,
) {
    let key = match minimap_path {
        Some(path) => format!("{scenario}\n{path}"),
        None => format!("{scenario}\n"),
    };
    if *source == key {
        return;
    }
    *source = key;
    if let Some(path) = minimap_path
        && let Some(loaded) = load_minimap_handle(vfs, images, path) {
            *handle = loaded;
            return;
        }
    *handle = Handle::default();
}

fn load_minimap_handle(
    vfs: &crate::VfsResource,
    images: &mut Assets<Image>,
    path: &str,
) -> Option<Handle<Image>> {
    let bytes = vfs.vfs.read(path).ok()?;
    let rgba = decode_minimap_bytes(path, &bytes)?;
    Some(images.add(crate::terrain::rgba_to_bevy_image(rgba)))
}

fn decode_minimap_bytes(path: &str, bytes: &[u8]) -> Option<RgbaImage> {
    let lower = path.to_ascii_lowercase();
    if lower.ends_with(".rgt") {
        decode_rgt_rgba(bytes).or_else(|| poz2_map::decode_tga_rgba(bytes))
    } else {
        poz2_map::decode_tga_rgba(bytes).or_else(|| decode_rgt_rgba(bytes))
    }
}

fn decode_rgt_rgba(bytes: &[u8]) -> Option<RgbaImage> {
    let tex = poz2_art::RgtTexture::parse(bytes).ok()?;
    if tex.width == 0 || tex.height == 0 {
        return None;
    }
    let rgba = tex.decode_rgba8();
    let expected = (tex.width as usize)
        .saturating_mul(tex.height as usize)
        .saturating_mul(4);
    if rgba.len() < expected {
        return None;
    }
    Some(RgbaImage {
        width: tex.width,
        height: tex.height,
        rgba,
    })
}

fn catalog_entry<'a>(state: &'a LobbyState, path: &str) -> Option<&'a MapCatalogEntry> {
    state
        .catalog
        .iter()
        .find(|entry| entry.scenario_path == path)
}

fn parchment_map_name(entry: &MapCatalogEntry) -> String {
    let name = entry.display_name.trim();
    if name.starts_with('(') {
        name.to_string()
    } else {
        format!("({}) {name}", entry.max_players)
    }
}

fn players_label(count: u32) -> String {
    match count {
        2 => "1v1".to_string(),
        4 => "2v2".to_string(),
        6 => "3v3".to_string(),
        8 => "4v4".to_string(),
        other => format!("{other} players"),
    }
}

fn draft_entry_name(state: &LobbyState) -> String {
    match catalog_entry(state, &state.draft_map_path) {
        Some(entry) => parchment_map_name(entry),
        None if state.draft_map_path.is_empty() => "No map selected".to_string(),
        None => state.draft_map_path.clone(),
    }
}

fn draft_players_label(state: &LobbyState) -> String {
    catalog_entry(state, &state.draft_map_path)
        .map(|entry| players_label(entry.max_players))
        .unwrap_or_else(|| "-".to_string())
}

fn draft_climate(state: &LobbyState) -> String {
    match catalog_entry(state, &state.draft_map_path) {
        Some(entry) if entry.is_winter => "Winter".to_string(),
        Some(_) => "Summer".to_string(),
        None => "-".to_string(),
    }
}

fn faction_badge(code: &str) -> &'static str {
    match Faction::from_code(code) {
        Some(Faction::Soviet) => "SOV",
        Some(Faction::Wehrmacht) => "GER",
        Some(Faction::UsForces) => "US",
        Some(Faction::Okw) => "OKW",
        Some(Faction::British) => "UK",
        None => "SOV",
    }
}

fn badge_color(state: &LobbyState, slot: u8) -> Color {
    if hidden_armies::army_hidden(state, slot as usize) {
        return STEEL_EDGE;
    }
    match Faction::from_code(slot_code(state, slot)) {
        Some(faction) if faction.is_allies() => ALLIES,
        Some(_) => AXIS,
        None => STEEL_EDGE,
    }
}

fn player_name_text(state: &LobbyState, slot: u8) -> (String, Color) {
    let Some(seat) = state.lobby.slots.get(slot as usize) else {
        return ("Open".to_string(), MUTED);
    };
    let name = match &seat.controller {
        SlotController::Human { name, .. } => {
            if name.is_empty() {
                format!("Player {}", seat.player_id)
            } else {
                name.clone()
            }
        }
        SlotController::TacticalAi => match state.seat_general_id(seat) {
            Some(id) if id == RANDOM_GENERAL_ID => format!("CPU - {RANDOM_GENERAL_LABEL}"),
            Some(id) => ai_personas::by_id(id)
                .map_or_else(|| "CPU - Tactical AI".to_string(), |general| format!("CPU - {}", general.name)),
            None => "CPU - Tactical AI".to_string(),
        },
        SlotController::LlmAi { .. } => "CPU - LLM".to_string(),
        SlotController::Empty if session_view::is_closed(state, slot as usize) => "Closed".to_string(),
        SlotController::Empty => "Open".to_string(),
    };
    (name + session_view::name_suffix(state, slot as usize), PAPER)
}

/// The line under a player's name: nothing to say of a seat in a match of one's own.
fn seat_line(state: &LobbyState, idx: usize) -> (String, Color) {
    if state.session_view.is_some() {
        return session_view::seat_line(state, idx);
    }
    match state.lobby.slots.get(idx) {
        Some(seat) if !matches!(state.net, NetMode::Offline) => match &seat.controller {
            SlotController::Human { connected: true, .. } if seat.ready => ("READY".to_string(), ONLINE),
            SlotController::Human { .. } => (presence_label(&seat.controller).to_string(), presence_color(&seat.controller)),
            _ => (String::new(), MUTED),
        },
        _ => (String::new(), MUTED),
    }
}

fn chip_filled(state: &LobbyState, which: u8) -> bool {
    if which < 3 {
        true
    } else {
        let slot = (which - 3) as usize;
        slot < 3 && !bulletin_slot_empty(state, slot)
    }
}

fn chip_text(state: &LobbyState, which: u8) -> (String, Color) {
    let (label, color) = slot_face(state, which);
    // Which slot the next card goes into matters in the picker alone.
    (chip_label(&label), if color == MUTED { MUTED } else { PAPER })
}

/// The whole name, for the picker's slots. Gold in the slot the next card goes into.
fn equipped_slot_text(state: &LobbyState, which: u8) -> (String, Color) {
    let (name, tint) = slot_face(state, which);
    let picked = if state.loadout_focus == which { GOLD } else { PAPER };
    (name, if tint == MUTED { MUTED } else { picked })
}

fn slot_face(state: &LobbyState, which: u8) -> (String, Color) {
    if which < 3 {
        let name = slot_retail_commander(state, which as usize)
            .map(|row| roster_text(row.name))
            .unwrap_or_default();
        let tint = if state.loadout_focus == which {
            GOLD
        } else {
            PAPER
        };
        return (name, tint);
    }
    let slot = which.saturating_sub(3) as usize;
    if let Some(row) = slot_retail_bulletin(state, slot) {
        return (roster_text(row.name), GOLD);
    }
    if let Some(id) = state.local_bulletins.get(slot).copied().flatten() {
        return (id.title().to_string(), GOLD);
    }
    ("Empty".to_string(), MUTED)
}

/// Retail name, then all five abilities ordered by CP ascending (fewest CP on the left).
fn commander_detail(row: &RetailCommander) -> String {
    let mut ordered: Vec<(usize, _)> = row.doctrine().into_iter().enumerate().collect();
    ordered.sort_by_key(|(idx, slot)| (slot.cp, *idx));
    let abilities: Vec<String> = ordered
        .into_iter()
        .map(|(_, slot)| format!("{} ({} CP)", roster_text(slot.name), slot.cp))
        .collect();
    format!("{} - {}", roster_text(row.name), abilities.join(", "))
}

/// One card in the loadout grid.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LoadoutEntry {
    /// A retail commander of the local army. Equippable only when the sim fields it.
    Commander(&'static RetailCommander),
    /// A retail bulletin the local army can slot, with what this build makes of it for
    /// that army ([`RetailBulletin::support`]). Equippable when that support says so.
    RetailBulletin(&'static RetailBulletin, BulletinSupport),
}

impl LoadoutEntry {
    fn is_playable(self) -> bool {
        match self {
            Self::Commander(row) => row.is_playable(),
            Self::RetailBulletin(_, support) => support.is_equippable(),
        }
    }

    /// The retail `server_id` this card equips, when the army can slot it.
    fn retail_bulletin(self) -> Option<u32> {
        match self {
            Self::RetailBulletin(row, support) if support.is_equippable() => Some(row.server_id),
            _ => None,
        }
    }

    /// The retail commander `server_id` this card equips.
    fn commander(self) -> Option<u32> {
        match self {
            Self::Commander(row) if row.is_playable() => Some(row.server_id),
            _ => None,
        }
    }

    fn bulletin(self) -> Option<IntelBulletinId> {
        match self {
            Self::RetailBulletin(row, _) => row.sim_bulletin,
            Self::Commander(_) => None,
        }
    }
}

/// Section index for a retail `category`. Unknown categories join the last section.
fn bulletin_tier_index(category: &str) -> usize {
    BULLETIN_TIERS
        .iter()
        .position(|tier| tier.categories.contains(&category))
        .unwrap_or(TIER_COUNT - 1)
}

fn category_rank(tier: usize, category: &str) -> usize {
    BULLETIN_TIERS
        .get(tier)
        .and_then(|tier| tier.categories.iter().position(|name| *name == category))
        .unwrap_or(usize::MAX)
}

/// Bulletin card index. Commanders occupy `0..COMMANDER_SLOTS`. Each tier reserves
/// [`TIER_SLOTS`] indices after that, so both tabs can exist in the world at once.
fn bulletin_card_index(tier: usize, local: usize) -> u8 {
    (COMMANDER_SLOTS + tier * TIER_SLOTS + local) as u8
}

/// Slot of `faction` in the per-army roster caches.
fn faction_cache_index(faction: Faction) -> usize {
    match faction {
        Faction::Soviet => 0,
        Faction::Wehrmacht => 1,
        Faction::UsForces => 2,
        Faction::Okw => 3,
        Faction::British => 4,
    }
}

/// This army's bulletins, one vec per [`BULLETIN_TIERS`] entry, category rank then name.
///
/// Built once per army and kept: the picker asks for card entries several times per card
/// per frame, and each fresh build scans the retail roster, the effects table and the unit
/// identities for every bulletin. Doing that per call is what made the Intel Bulletin
/// picker stutter (M47d).
fn grouped_bulletins(faction: Faction) -> &'static [Vec<LoadoutEntry>; TIER_COUNT] {
    static CACHE: [std::sync::OnceLock<[Vec<LoadoutEntry>; TIER_COUNT]>; 5] =
        [const { std::sync::OnceLock::new() }; 5];
    CACHE[faction_cache_index(faction)].get_or_init(|| build_grouped_bulletins(faction))
}

/// This army's commanders in [`Faction::commander_roster`] order, built once per army.
fn cached_commander_roster(faction: Faction) -> &'static [&'static RetailCommander] {
    static CACHE: [std::sync::OnceLock<Vec<&'static RetailCommander>>; 5] =
        [const { std::sync::OnceLock::new() }; 5];
    CACHE[faction_cache_index(faction)].get_or_init(|| faction.commander_roster())
}

fn build_grouped_bulletins(faction: Faction) -> [Vec<LoadoutEntry>; TIER_COUNT] {
    let mut groups: [Vec<LoadoutEntry>; TIER_COUNT] = std::array::from_fn(|_| Vec::new());
    for row in faction.bulletin_roster() {
        let tier = bulletin_tier_index(row.tier_category());
        groups[tier].push(LoadoutEntry::RetailBulletin(row, row.support(faction)));
    }
    for (tier, rows) in groups.iter_mut().enumerate() {
        rows.sort_by(|left, right| {
            let LoadoutEntry::RetailBulletin(a, _) = left else {
                return std::cmp::Ordering::Equal;
            };
            let LoadoutEntry::RetailBulletin(b, _) = right else {
                return std::cmp::Ordering::Equal;
            };
            category_rank(tier, a.tier_category())
                .cmp(&category_rank(tier, b.tier_category()))
                .then_with(|| a.name.cmp(b.name))
                .then_with(|| a.server_id.cmp(&b.server_id))
        });
    }
    groups
}

/// Everything the open tab lists for the local army.
///
/// Commanders follow [`Faction::commander_roster`]. Bulletins follow [`grouped_bulletins`]:
/// infantry first, then support, light vehicles, medium armor, and heavy / call-in tanks.
fn loadout_entries(state: &LobbyState) -> Vec<LoadoutEntry> {
    let faction = local_faction(state);
    if state.loadout_tab == 0 {
        return cached_commander_roster(faction)
            .iter()
            .copied()
            .map(LoadoutEntry::Commander)
            .collect();
    }
    grouped_bulletins(faction).iter().flatten().copied().collect()
}

/// The commander or bulletin under card `index` on the open tab.
///
/// Commander cards are `0..21`. Bulletin cards start at 21, forty per tier. The other
/// tab's indices are hidden.
fn card_entry(state: &LobbyState, index: u8) -> Option<LoadoutEntry> {
    let index = index as usize;
    let faction = local_faction(state);
    if state.loadout_tab == 0 {
        if index >= COMMANDER_SLOTS {
            return None;
        }
        return cached_commander_roster(faction)
            .get(index)
            .copied()
            .map(LoadoutEntry::Commander);
    }
    if index < COMMANDER_SLOTS {
        return None;
    }
    let offset = index - COMMANDER_SLOTS;
    let tier = offset / TIER_SLOTS;
    let local = offset % TIER_SLOTS;
    if tier >= TIER_COUNT {
        return None;
    }
    grouped_bulletins(faction)
        .get(tier)
        .and_then(|rows| rows.get(local))
        .copied()
}

/// `1`, `2`, or `3` when this card's retail id sits in that slot.
fn card_slot_number(state: &LobbyState, index: u8) -> Option<u8> {
    let entry = card_entry(state, index)?;
    let pos = match entry {
        LoadoutEntry::Commander(row) => state
            .local_retail_commanders
            .iter()
            .position(|id| *id == row.server_id),
        LoadoutEntry::RetailBulletin(row, _) => state
            .local_retail_bulletins
            .iter()
            .position(|slot| *slot == Some(row.server_id)),
    }?;
    Some((pos as u8) + 1)
}

fn card_commander(state: &LobbyState, index: u8) -> Option<u32> {
    card_entry(state, index).and_then(LoadoutEntry::commander)
}

fn card_bulletin(state: &LobbyState, index: u8) -> Option<IntelBulletinId> {
    card_entry(state, index).and_then(LoadoutEntry::bulletin)
}

/// Retail UCS text folded to what Bevy's built-in font draws.
fn roster_text(text: &str) -> String {
    sanitize_display_name(text)
        .replace(['\u{201c}', '\u{201d}'], "\"")
        .replace(['\u{2018}', '\u{2019}'], "'")
        .replace('\u{2013}', "-")
}

fn card_equipped(state: &LobbyState, index: u8) -> bool {
    if let Some(id) = card_commander(state, index) {
        state.local_retail_commanders.contains(&id)
    } else if let Some(id) = card_entry(state, index).and_then(LoadoutEntry::retail_bulletin) {
        state.local_retail_bulletins.contains(&Some(id))
    } else if let Some(id) = card_bulletin(state, index) {
        state.local_bulletins.contains(&Some(id))
    } else {
        false
    }
}

fn card_title(state: &LobbyState, index: u8) -> (String, Color) {
    match card_entry(state, index) {
        Some(LoadoutEntry::Commander(row)) => (
            roster_text(row.name),
            if row.is_playable() {
                PAPER
            } else {
                LOCKED_TEXT
            },
        ),
        Some(entry @ LoadoutEntry::RetailBulletin(row, _)) => (
            roster_text(row.name),
            if entry.is_playable() {
                PAPER
            } else {
                LOCKED_TEXT
            },
        ),
        None => (String::new(), MUTED),
    }
}

fn filter_player_text(state: &LobbyState, which: u8) -> (String, Color) {
    let on = match (which, state.filter_players) {
        (0, None) => true,
        (count, Some(selected)) => u32::from(count) == selected,
        _ => false,
    };
    let name = match which {
        2 => "1v1",
        4 => "2v2",
        6 => "3v3",
        8 => "4v4",
        _ => "All",
    };
    (check_label(on, name), if on { GOLD } else { PAPER })
}

fn filter_climate_text(state: &LobbyState, which: u8) -> (String, Color) {
    let on = matches!((which, state.filter_winter), (0, None) | (1, Some(false)) | (2, Some(true)));
    let name = match which {
        1 => "Summer",
        2 => "Winter",
        _ => "All",
    };
    (check_label(on, name), if on { GOLD } else { PAPER })
}

fn check_label(on: bool, name: &str) -> String {
    if on {
        format!("+ {name}")
    } else {
        name.to_string()
    }
}

fn loading_rules(state: &LobbyState) -> String {
    match catalog_entry(state, &state.selected_map_path) {
        Some(entry) => format!(
            "{}   |   {}   |   VP {}  Fuel {}  Mun {}",
            players_label(entry.max_players),
            if entry.is_winter { "Winter" } else { "Summer" },
            entry.vp_count,
            entry.fuel_count,
            entry.mun_count,
        ),
        None => state.match_rules_summary(),
    }
}

#[cfg(test)]
mod tests {
    use crate::ui_button::{Button, Interaction};
    use super::*;

    fn entry(path: &str, name: &str, max_players: u32, winter: bool) -> MapCatalogEntry {
        MapCatalogEntry {
            scenario_path: path.to_string(),
            display_name: name.to_string(),
            max_players,
            is_winter: winter,
            lobby_visible: true,
            vp_count: 3,
            fuel_count: 2,
            mun_count: 1,
            minimap_path: None,
        }
    }

    #[test]
    fn default_lobby_is_soviet_versus_wehrmacht() {
        let state = LobbyState::new(Vec::new(), "data/scenarios/mp/2p_langres/langres.sgb", true);
        assert!(state.open);
        assert_eq!(state.player_name, "Commander");
        assert_eq!(state.host_bind_addr, "0.0.0.0:17777");
        assert_eq!(state.join_addr, "127.0.0.1:17777");
        assert_eq!(state.lobby.slots.len(), 2);
        assert_eq!(state.lobby.slots[0].faction_code, "soviet");
        assert_eq!(state.lobby.slots[0].team, 0);
        assert!(matches!(
            state.lobby.slots[0].controller,
            SlotController::Human {
                connected: true,
                ..
            }
        ));
        assert_eq!(state.lobby.slots[1].faction_code, "german");
        assert_eq!(state.lobby.slots[1].team, 1);
        assert!(matches!(
            state.lobby.slots[1].controller,
            SlotController::TacticalAi
        ));
        assert!(state.pending_launch.is_none());
        assert!(matches!(state.net, NetMode::Offline));
    }

    #[test]
    fn faction_labels_and_controller_cycle_cover_the_armies() {
        let seen: Vec<_> = Faction::all()
            .iter()
            .map(|faction| faction_label(faction.code()))
            .collect();
        assert_eq!(seen, ["Soviet", "Wehrmacht", "US Forces", "OKW", "British"]);

        let mut controller = SlotController::Human {
            name: "Commander".into(),
            connected: true,
        };
        controller = cycle_controller(&controller, "Commander", true);
        assert!(matches!(controller, SlotController::TacticalAi));
        controller = cycle_controller(&controller, "Commander", true);
        assert!(matches!(controller, SlotController::Empty));
        controller = cycle_controller(&controller, "Commander", true);
        assert!(matches!(
            controller,
            SlotController::Human {
                connected: true,
                ..
            }
        ));
    }

    #[test]
    fn map_browser_filters_pages_and_grows_slots() {
        let mut catalog = Vec::new();
        for index in 0..PAGE_SIZE + 2 {
            catalog.push(entry(
                &format!("summer-{index}"),
                &format!("Summer {index}"),
                2,
                false,
            ));
        }
        catalog.push(entry("winter-8", "Tundra", 8, true));
        catalog.push(entry("summer-4", "Semoskiy", 4, false));
        let mut state = LobbyState::new(catalog, "summer-0", false);
        assert!(!state.open);
        state.filter_players = Some(2);
        state.filter_winter = Some(false);
        let maps = filtered_maps(&state);
        assert_eq!(maps.len(), PAGE_SIZE + 2);
        assert!(
            maps.iter()
                .all(|entry| entry.max_players == 2 && !entry.is_winter)
        );
        state.page = 50;
        clamp_page(&mut state);
        assert_eq!(state.page, 1);
        assert_eq!(page_count(0), 1);

        select_map(&mut state, "winter-8".into(), 8, "Tundra");
        assert_eq!(state.lobby.slots.len(), 8);
        assert_eq!(state.lobby.slots[0].faction_code, "soviet");
        assert_eq!(state.lobby.slots[1].faction_code, "german");
        assert!(matches!(
            state.lobby.slots[7].controller,
            SlotController::Empty
        ));
        assert_eq!(state.selected_map_path, "winter-8");
    }

    #[test]
    fn saved_rejoin_json_uses_the_on_disk_names() {
        let info = SavedRejoinInfo {
            addr: "127.0.0.1:17777".into(),
            player_name: "Commander".into(),
            rejoin_token: "p1-abc".into(),
            map_path: "data/scenarios/mp/2p_langres/langres.sgb".into(),
        };
        let value = serde_json::to_value(&info).unwrap();
        assert_eq!(value["addr"], "127.0.0.1:17777");
        assert_eq!(value["player_name"], "Commander");
        assert_eq!(value["rejoin_token"], "p1-abc");
        assert_eq!(
            value["map_path"],
            "data/scenarios/mp/2p_langres/langres.sgb"
        );
        let parsed: SavedRejoinInfo = serde_json::from_value(value).unwrap();
        assert_eq!(parsed, info);
    }

    #[test]
    fn offline_launch_and_slot_edits_stay_local() {
        let mut state = LobbyState::new(Vec::new(), "maps/test.sgb", true);
        edit_slot(&mut state, 1, SlotEdit::Faction(Faction::UsForces));
        assert_eq!(state.lobby.slots[1].faction_code, "aef");
        edit_slot(&mut state, 0, SlotEdit::Controller);
        assert!(matches!(
            state.lobby.slots[0].controller,
            SlotController::TacticalAi
        ));
        let seed = state.lobby.seed;
        nudge_seed(&mut state, 1);
        assert_eq!(state.lobby.seed, seed + 1);
        launch_local_or_host(&mut state);
        assert!(state.pending_launch.is_none(), "two Allied armies do not fight each other");
        assert!(state.status_text.starts_with("Cannot start: "), "{}", state.status_text);
        edit_slot(&mut state, 1, SlotEdit::Faction(Faction::Okw));
        launch_local_or_host(&mut state);
        let launch = state.pending_launch.expect("launch");
        assert_eq!(launch.map_path, "maps/test.sgb");
        assert!(launch.rejoin_history.is_empty());
        assert!(!launch.rejoined);
        assert!(!state.open);
    }

    #[test]
    fn commander_and_bulletin_loadout_equips_and_launches() {
        let mut state = LobbyState::new(Vec::new(), "maps/test.sgb", true);
        assert_eq!(
            state.local_commanders,
            CommanderId::for_faction(Faction::Soviet)
        );
        assert_eq!(state.local_bulletins, [None, None, None]);
        let soviet = Faction::Soviet.equippable_bulletins();
        assert!(soviet.len() >= 4, "soviet equippable rows");
        assert_eq!(
            state.local_retail_bulletins,
            [
                Some(soviet[0].server_id),
                Some(soviet[1].server_id),
                Some(soviet[2].server_id),
            ]
        );

        state.loadout_tab = 1;
        // The first equipped retail row. A click clears that slot. Bulletin cards start at 21.
        let index = show_retail_card(&mut state, soviet[0].server_id);
        apply_button(&mut state, LobbyButton::LoadoutCard(index));
        assert_eq!(state.local_bulletins, [None, None, None]);
        assert_eq!(state.local_retail_bulletins[0], None);
        apply_button(&mut state, LobbyButton::LoadoutCard(index));
        assert_eq!(state.local_retail_bulletins[0], Some(soviet[0].server_id));

        // Every slot is full, so the focused bulletin slot is the one replaced.
        state.loadout_focus = 4;
        let index = show_retail_card(&mut state, soviet[3].server_id);
        apply_button(&mut state, LobbyButton::LoadoutCard(index));
        assert_eq!(state.local_bulletins, [None, None, None]);
        assert_eq!(state.local_retail_bulletins[1], Some(soviet[3].server_id));

        state.loadout_tab = 0;
        state.loadout_page = 0;
        state.loadout_focus = 2;
        let bases = CommanderId::for_faction(Faction::Soviet);
        apply_button(&mut state, LobbyButton::LoadoutCard(3));
        let LoadoutEntry::Commander(picked) = card_entry(&state, 3).unwrap() else {
            panic!("card 3");
        };
        assert_eq!(state.local_retail_commanders[2], picked.server_id);
        assert_eq!(state.local_commanders[2], bases[2]);

        apply_button(&mut state, LobbyButton::Faction(0));
        assert_eq!(state.faction_picker_slot, Some(0));
        assert_eq!(state.lobby.slots[0].faction_code, "soviet");
        apply_button(&mut state, LobbyButton::FactionPick(1));
        assert_eq!(state.faction_picker_slot, None);
        assert_eq!(state.lobby.slots[0].faction_code, "german");
        assert_eq!(
            state.local_commanders,
            CommanderId::for_faction(Faction::Wehrmacht)
        );
        assert_eq!(state.local_bulletins, [None, None, None]);
        for id in state.local_retail_bulletins.into_iter().flatten() {
            let row = RetailBulletin::by_server_id(id).expect("retail row");
            assert!(
                row.support(Faction::Wehrmacht).is_equippable(),
                "{}",
                row.name
            );
        }
        for id in [soviet[0].server_id, soviet[3].server_id] {
            let row = RetailBulletin::by_server_id(id).expect("retail row");
            if !row.support(Faction::Wehrmacht).is_equippable() {
                assert!(
                    !state.local_retail_bulletins.contains(&Some(id)),
                    "{}",
                    row.name
                );
            }
        }

        let armed_commanders = state.local_commanders;
        let armed_retail = state.local_retail_bulletins;
        edit_slot(&mut state, 1, SlotEdit::Faction(Faction::Soviet));
        launch_local_or_host(&mut state);
        let launch = state.pending_launch.expect("launch");
        assert_eq!(launch.local_commanders, armed_commanders);
        assert_eq!(launch.local_bulletins, [None, None, None]);
        assert_eq!(launch.local_retail_bulletins, armed_retail);
        assert!(state.loading_visible);
        assert_eq!(state.loading_timer, 0.0);
        let (title, progress) = state.loading_progress.expect("loading");
        assert!(title.contains("test.sgb") || title.contains("No map") || !title.is_empty());
        assert_eq!(progress, 0.0);
        assert!(!state.open);
    }

    /// The loading screen outlasts its own time while something in view cannot be drawn yet, but
    /// not for ever.
    #[test]
    fn the_loading_screen_waits_for_a_whole_battlefield() {
        let shown_for = |whole_after: f32| {
            let mut state = LobbyState::new(Vec::new(), "maps/test.sgb", true);
            show_loading_screen(&mut state, "Langres");
            let mut at = 0.0;
            while state.loading_visible {
                at += 0.1;
                tick_loading(&mut state, 0.1, at >= whole_after);
                assert!(at < 60.0);
            }
            at
        };
        let close = |a: f32, b: f32| (a - b).abs() < 0.15;
        assert!(close(shown_for(0.0), LOADING_SECS));
        assert!(close(shown_for(2.5), 2.5));
        assert!(close(shown_for(f32::MAX), LOADING_SECS + LOADING_SHADERS_SECS));
    }

    #[test]
    fn display_names_drop_latin1_accents() {
        assert_eq!(sanitize_display_name("Angermünde"), "Angermunde");
        assert_eq!(sanitize_display_name("Straße"), "Strasse");
        assert_eq!(sanitize_display_name("Café à la"), "Cafe a la");
        assert_eq!(sanitize_display_name("Commander"), "Commander");
    }

    #[test]
    fn crests_and_portraits_use_retail_symbol_keys() {
        assert_eq!(
            faction_crest_symbol("soviet", false),
            "Icons_factions_faction_soviet_128"
        );
        assert_eq!(
            faction_crest_symbol("german", true),
            "Icons_factions_faction_german_ai_128"
        );
        assert_eq!(
            faction_crest_symbol("aef", false),
            "Icons_factions_faction_aef_128"
        );
        assert_eq!(
            faction_crest_symbol("west_german", true),
            "Icons_factions_faction_west_german_ai_128"
        );
        assert_eq!(
            faction_crest_symbol("british", false),
            "Icons_factions_faction_british_128"
        );
        let commanders = [
            CommanderId::GuardMotor,
            CommanderId::ShockRifle,
            CommanderId::CombinedArms,
            CommanderId::FestungArmor,
            CommanderId::FestungSupport,
            CommanderId::JaegerArmor,
            CommanderId::AirborneCompany,
            CommanderId::InfantryCompany,
            CommanderId::ArmorCompany,
            CommanderId::SpecialOperations,
            CommanderId::LuftwaffeGround,
            CommanderId::Breakthrough,
            CommanderId::RoyalArtillery,
            CommanderId::CommandoRegiment,
            CommanderId::RoyalEngineer,
        ];
        for id in commanders {
            let symbol = commander_portrait_symbol(id.retail());
            assert_eq!(symbol, id.portrait_icon());
        }
        for row in poz2_sim::protocol::RETAIL_COMMANDERS {
            let symbol = commander_portrait_symbol(row);
            assert!(
                symbol.starts_with("Icons_commander_portrait_"),
                "{} -> {symbol}",
                row.name
            );
        }
        for bulletin in IntelBulletinId::all() {
            assert!(
                bulletin.icon_symbol().starts_with("Icons_intel_bulletins_"),
                "{bulletin:?}"
            );
        }
    }

    #[test]
    fn the_mods_window_counts_what_is_on_and_shares_the_screen_with_no_other_sheet() {
        let record = |id: &str, enabled| poz2_vfs::ModRecord {
            manifest: poz2_vfs::ModManifest {
                id: id.to_string(),
                name: id.to_string(),
                version: "1.0.0".to_string(),
                author: "Local".to_string(),
                description: String::new(),
                priority: 100,
                enabled,
                mod_type: poz2_vfs::ModKind::TuningPack,
            },
            origin: poz2_vfs::ModOrigin::Native,
            root: PathBuf::from("mods").join(id),
            tuning: None,
            sga_paths: Vec::new(),
            loose_overlay: true,
        };
        let mut state = LobbyState::new(Vec::new(), "maps/test.sgb", true);
        assert!(state.enabled_mod_ids().is_empty() && !state.mods_modal_open);
        assert_eq!(match_pane::mods_label(&state), "MODS");
        state = state.with_mod_registry(poz2_vfs::ModRegistry { mods: vec![record("a", true), record("b", false)] });
        assert_eq!(match_pane::mods_label(&state), "MODS (1)");
        let mut maps = record("maps", true);
        maps.manifest.mod_type = poz2_vfs::ModKind::MapPack;
        state.mod_registry.mods.push(maps);
        assert_eq!(match_pane::mods_label(&state), "MODS (1)", "a map archive is on by itself");
        state.mod_registry.mods.pop();
        assert!(state.toggle_mod("b") && !state.toggle_mod("missing"));
        assert_eq!(state.enabled_mod_ids(), ["a", "b"]);
        assert!(!state.toggle_mod("a"));
        assert_eq!(state.enabled_mod_ids(), ["b"]);

        (state.map_modal_open, state.loadout_open) = (true, true);
        apply_button(&mut state, LobbyButton::OpenMods);
        assert!(state.mods_modal_open && !state.map_modal_open && !state.loadout_open);
        assert_eq!(state.draft_map_path, state.selected_map_path);
        apply_button(&mut state, LobbyButton::OpenMods);
        assert!(!state.mods_modal_open);
        state.mods_modal_open = true;
        apply_button(&mut state, LobbyButton::OpenMap);
        assert!(state.map_modal_open && !state.mods_modal_open);
        state.mods_modal_open = true;
        apply_button(&mut state, LobbyButton::LoadoutChip { slot: 0, which: 0 });
        assert!(state.loadout_open && !state.mods_modal_open);
    }

    #[test]
    fn faction_picker_sets_any_army_in_one_click() {
        let mut state = LobbyState::new(Vec::new(), "maps/test.sgb", true);
        // Jump straight from Soviet to British with no cycling through the others.
        apply_button(&mut state, LobbyButton::Faction(0));
        assert_eq!(state.faction_picker_slot, Some(0));
        assert_eq!(picker_faction(&state), Some(Faction::Soviet));
        let british = Faction::all()
            .iter()
            .position(|faction| *faction == Faction::British)
            .unwrap() as u8;
        apply_button(&mut state, LobbyButton::FactionPick(british));
        assert_eq!(state.lobby.slots[0].faction_code, "british");
        assert_eq!(
            state.local_commanders,
            CommanderId::for_faction(Faction::British)
        );
        assert!(state.faction_picker_slot.is_none());

        // The CPU seat gets its own picker; Cancel leaves it unchanged.
        apply_button(&mut state, LobbyButton::Faction(1));
        assert_eq!(state.faction_picker_slot, Some(1));
        apply_button(&mut state, LobbyButton::CloseFactionPicker);
        assert!(state.faction_picker_slot.is_none());
        assert_eq!(state.lobby.slots[1].faction_code, "german");

        // Every army is reachable directly.
        for (index, faction) in Faction::all().into_iter().enumerate() {
            apply_button(&mut state, LobbyButton::Faction(1));
            apply_button(&mut state, LobbyButton::FactionPick(index as u8));
            assert_eq!(state.lobby.slots[1].faction_code, faction.code());
        }

        // Opening another modal closes the picker; a removed seat drops it.
        apply_button(&mut state, LobbyButton::Faction(1));
        apply_button(&mut state, LobbyButton::OpenMap);
        assert!(state.faction_picker_slot.is_none());
        state.faction_picker_slot = Some(7);
        close_stale_faction_picker(&mut state);
        assert!(state.faction_picker_slot.is_none());
    }

    /// Every entry of the open tab, in card-index order. Hidden slots are not entries.
    fn every_card(state: &mut LobbyState) -> Vec<LoadoutEntry> {
        let mut cards = Vec::new();
        for index in 0..=u8::MAX {
            let shown = button_style(state, &[], LobbyButton::LoadoutCard(index)).2;
            assert_eq!(shown, card_entry(state, index).is_some());
            if let Some(entry) = card_entry(state, index) {
                cards.push(entry);
            }
        }
        cards
    }

    /// All 68 retail commanders can be equipped from the picker by their own army, show
    /// their real portrait and five abilities with CP, and reach the launch request.
    #[test]
    fn every_retail_commander_equips_and_launches() {
        let mut state = LobbyState::new(Vec::new(), "maps/test.sgb", true);
        let mut equipped = 0;
        for faction in Faction::all() {
            state.lobby.slots[0].faction_code = faction.code().to_string();
            reconcile_loadout(&mut state);
            assert_eq!(
                state.local_retail_commanders,
                faction.default_retail_commanders()
            );
            state.loadout_tab = 0;
            for index in 0..COMMANDER_SLOTS as u8 {
                let Some(LoadoutEntry::Commander(row)) = card_entry(&state, index) else {
                    continue;
                };
                state.loadout_focus = (equipped % 3) as u8;
                let already = state.local_retail_commanders.contains(&row.server_id);
                pick_loadout_card(&mut state, index);
                if already {
                    // Left-click toggles an equipped commander off. Click again to slot it.
                    pick_loadout_card(&mut state, index);
                }
                assert!(state.local_retail_commanders.contains(&row.server_id));
                assert_eq!(
                    loadout_art_symbol(&state, LoadoutArt::Card(index)),
                    Some(row.portrait_icon)
                );
                let detail = commander_detail(row);
                assert_eq!(detail.matches(" CP)").count(), 5, "{detail}");
                // The equipped three, as the launch hands them to the sim.
                let lobby = state.lobby.clone();
                arm_launch(&mut state, lobby, Vec::new(), false, None);
                let launch = state.pending_launch.take().unwrap();
                assert_eq!(
                    launch.local_retail_commanders,
                    state.local_retail_commanders
                );
                for id in launch.local_retail_commanders {
                    let c = RetailCommander::by_server_id(id).unwrap();
                    assert_eq!(c.faction, faction);
                }
                equipped += 1;
            }
        }
        assert_eq!(equipped, 68);
    }

    #[test]
    fn loadout_picker_lists_every_retail_entry_of_the_army() {
        // (army, retail commanders, retail bulletins) from `commander_roster` / `bulletin_roster`.
        let expected = [
            (Faction::Soviet, 21, 108),
            (Faction::Wehrmacht, 20, 103),
            (Faction::UsForces, 9, 71),
            (Faction::Okw, 9, 58),
            (Faction::British, 9, 40),
        ];
        assert_eq!(IntelBulletinId::all().len(), 12);
        let mut state = LobbyState::new(Vec::new(), "maps/test.sgb", true);
        for (faction, commanders, bulletins) in expected {
            state.lobby.slots[0].faction_code = faction.code().to_string();
            reconcile_loadout(&mut state);

            state.loadout_tab = 0;
            let cards = every_card(&mut state);
            assert_eq!(cards.len(), commanders, "{faction:?}");
            assert_eq!(
                cards,
                faction
                    .commander_roster()
                    .into_iter()
                    .map(LoadoutEntry::Commander)
                    .collect::<Vec<_>>()
            );
            for card in &cards {
                let LoadoutEntry::Commander(row) = card else {
                    panic!("{card:?} on the commander tab");
                };
                assert_eq!(row.faction, faction, "{}", row.name);
            }
            // Every retail commander is playable; the army's base trio leads.
            let playable: Vec<_> = cards.iter().filter_map(|c| c.commander()).collect();
            assert_eq!(playable.len(), commanders);
            assert_eq!(playable[..3], faction.default_retail_commanders());
            assert!(cards.iter().all(|c| c.is_playable()));
            assert_eq!(loadout_page_count(&state), 1);
            assert_eq!(
                loadout_count_line(&state),
                format!(
                    "{}: {commanders} commanders | {commanders} playable in this build | 0 locked",
                    faction.display_name(),
                )
            );

            state.loadout_tab = 1;
            let cards = every_card(&mut state);
            assert_eq!(cards.len(), bulletins, "{faction:?}");
            // One scrolling page, grouped Infantry -> Heavy / Call-In. Locked rows stay in tier.
            let equippable = faction.equippable_bulletins();
            assert!(!equippable.is_empty(), "{faction:?}");
            let mut previous_tier = 0usize;
            let mut ids = Vec::new();
            for card in &cards {
                let LoadoutEntry::RetailBulletin(row, support) = *card else {
                    panic!("legacy bulletin {card:?} for {faction:?}");
                };
                let tier = bulletin_tier_index(row.tier_category());
                assert!(
                    tier >= previous_tier,
                    "{} tier {tier} after {previous_tier}",
                    row.name
                );
                previous_tier = tier;
                assert!(row.serves(faction), "{} for {faction:?}", row.name);
                assert_eq!(support, row.support(faction), "{}", row.name);
                assert_eq!(card.is_playable(), support.is_equippable(), "{}", row.name);
                ids.push(row.server_id);
                assert!(
                    poz2_sim::protocol::RETAIL_BULLETINS
                        .iter()
                        .any(|live| live.server_id == row.server_id),
                    "{}",
                    row.name
                );
                for guessed in GUESSED_BULLETIN_LABELS {
                    assert_ne!(row.effect, *guessed, "{}", row.name);
                    assert_ne!(row.name, *guessed, "{}", row.name);
                }
            }
            let mut sorted = ids.clone();
            sorted.sort_unstable();
            sorted.dedup();
            assert_eq!(sorted.len(), ids.len(), "a bulletin was listed twice");
            let mut roster_ids: Vec<_> = faction
                .bulletin_roster()
                .iter()
                .map(|row| row.server_id)
                .collect();
            roster_ids.sort_unstable();
            assert_eq!(sorted, roster_ids);
            let LoadoutEntry::RetailBulletin(first, _) = cards[0] else {
                panic!("first card");
            };
            assert_eq!(first.category, "infantry");
            if faction == Faction::Soviet {
                let LoadoutEntry::RetailBulletin(last, _) = cards[cards.len() - 1] else {
                    panic!("last card");
                };
                assert_eq!(bulletin_tier_index(last.tier_category()), 4);
            }
            assert_eq!(loadout_page_count(&state), 1);
            assert_eq!(
                loadout_count_line(&state),
                format!(
                    "{}: {bulletins} intel bulletins | {} playable in this build | {} locked",
                    faction.display_name(),
                    equippable.len(),
                    bulletins - equippable.len()
                )
            );
            assert_eq!(state.local_bulletins, [None, None, None]);
            for id in state.local_retail_bulletins.into_iter().flatten() {
                let row = RetailBulletin::by_server_id(id).expect("retail row");
                assert!(row.support(faction).is_equippable(), "{}", row.name);
                assert!(row.serves(faction), "{}", row.name);
            }
        }
    }

    /// Short labels the old lobby invented for [`IntelBulletinId`]. Retail rows must not use them.
    const GUESSED_BULLETIN_LABELS: &[&str] = &[
        "+12% Build",
        "+5% Inf Acc",
        "+6% Inf HP",
        "+8% Suppression",
        "+7% AT Reload",
        "+6% Pen",
        "+6% Armor",
        "+8% Mortar Range",
        "+18% Defenses",
        "+10% Veterancy",
        "-15% Grenade Cost",
        "+15% Repair",
    ];

    #[test]
    fn every_loadout_card_equips_and_inert_bulletins_say_so() {
        let mut state = LobbyState::new(Vec::new(), "maps/test.sgb", true);
        assert_eq!(local_faction(&state), Faction::Soviet);
        let defaults = CommanderId::for_faction(Faction::Soviet);
        apply_button(&mut state, LobbyButton::LoadoutChip { slot: 0, which: 0 });
        assert!(state.loadout_open);
        assert_eq!((state.loadout_tab, state.loadout_page), (0, 0));
        assert_eq!(role_text(&state, &[], LobbyTextRole::LoadoutPage).0, "");
        assert!(!button_style(&state, &[], LobbyButton::LoadoutPrev).2);
        assert!(!button_style(&state, &[], LobbyButton::LoadoutNext).2);
        assert_eq!(loadout_page_count(&state), 1);

        // Card 3 is the first Soviet commander with no legacy binding: playable through the
        // doctrine engine, its real portrait, and a click equips it in the focused slot.
        let doctrine_only = card_entry(&state, 3).unwrap();
        let LoadoutEntry::Commander(row) = doctrine_only else {
            panic!("{doctrine_only:?}");
        };
        assert!(doctrine_only.is_playable() && row.playable.is_none());
        assert_eq!(card_commander(&state, 3), Some(row.server_id));
        assert_eq!(card_title(&state, 3), (roster_text(row.name), PAPER));
        let (bg, edge, shown) = button_style(&state, &[], LobbyButton::LoadoutCard(3));
        assert!(shown);
        assert_ne!((bg, edge), (LOCKED_BG, LOCKED_EDGE));
        assert_eq!(loadout_art_tint(&state, LoadoutArt::Card(3)), Color::WHITE);
        assert_eq!(
            loadout_art_symbol(&state, LoadoutArt::Card(3)),
            Some(row.portrait_icon)
        );
        apply_button(&mut state, LobbyButton::LoadoutCard(3));
        assert_eq!(state.local_retail_commanders[0], row.server_id);
        // No legacy binding: the legacy slot keeps the army's base commander.
        assert_eq!(state.local_commanders, defaults);
        assert_eq!(
            loadout_art_symbol(&state, LoadoutArt::Chip { slot: 0, which: 0 }),
            Some(row.portrait_icon)
        );
        // The detail names all five abilities with their CP.
        let detail = commander_detail(slot_retail_commander(&state, 0).unwrap());
        for slot in row.doctrine() {
            assert!(detail.contains(&format!("({} CP)", slot.cp)), "{detail}");
        }

        // All 21 Soviet commanders sit on this one page. Later cards still equip.
        let shown: Vec<_> = (0..COMMANDER_SLOTS as u8)
            .filter(|i| button_style(&state, &[], LobbyButton::LoadoutCard(*i)).2)
            .collect();
        assert_eq!(shown.len(), 21);
        for index in 12..21u8 {
            apply_button(&mut state, LobbyButton::LoadoutCard(index));
            let id = card_commander(&state, index).unwrap();
            assert!(state.local_retail_commanders.contains(&id));
            assert!(card_equipped(&state, index));
        }
        apply_button(&mut state, LobbyButton::LoadoutNext);
        assert_eq!(
            state.loadout_page, 0,
            "the commander list does not paginate"
        );

        // Switching tab stays on the single bulletin page.
        apply_button(&mut state, LobbyButton::LoadoutTab(1));
        assert_eq!((state.loadout_tab, state.loadout_page), (1, 0));
        assert_eq!(loadout_page_count(&state), 1);
        let soviet = Faction::Soviet.equippable_bulletins();
        let first = show_retail_card(&mut state, soviet[0].server_id);
        apply_button(&mut state, LobbyButton::LoadoutCard(first));
        assert_eq!(state.local_bulletins, [None, None, None]);
        assert_eq!(state.local_retail_bulletins[0], None);
        assert_eq!(state.local_retail_bulletins[1], Some(soviet[1].server_id));
        assert_eq!(state.local_retail_bulletins[2], Some(soviet[2].server_id));

        // Milestone 70 (BUG-290): no army has a locked bulletin left. One that names a unit
        // this build does not field equips like any other and says it does nothing here.
        let mut inert = 0;
        for faction in Faction::all() {
            state.lobby.slots[0].faction_code = faction.code().to_string();
            reconcile_loadout(&mut state);
            apply_button(&mut state, LobbyButton::LoadoutTab(1));
            for index in 0..=u8::MAX {
                let Some(LoadoutEntry::RetailBulletin(row, support)) = card_entry(&state, index) else { continue };
                assert!(support.is_equippable() && support.lock_reason().is_none(), "{} is locked", row.name);
                assert_ne!(card_title(&state, index).1, LOCKED_TEXT, "{}", row.name);
                assert_eq!(card_entry(&state, index).and_then(LoadoutEntry::retail_bulletin), Some(row.server_id));
                let (bg, edge, shown) = button_style(&state, &[], LobbyButton::LoadoutCard(index));
                assert!(shown && (bg, edge) != (LOCKED_BG, LOCKED_EDGE), "{}", row.name);
                if let Some(why) = support.inert_reason() {
                    inert += 1;
                    let effect = roster_text(row.effect);
                    assert_eq!(loadout_dossier::entry_summary(card_entry(&state, index).unwrap()), format!("{effect}\n{why}"));
                    if !card_equipped(&state, index) {
                        apply_button(&mut state, LobbyButton::LoadoutCard(index));
                    }
                    assert!(state.local_retail_bulletins.contains(&Some(row.server_id)), "{}", row.name);
                }
            }
        }
        assert!(inert >= 4, "{inert} bulletins without an effect");
        apply_button(&mut state, LobbyButton::LoadoutNext);
        apply_button(&mut state, LobbyButton::LoadoutPrev);
        assert_eq!(state.loadout_page, 0);

        // A smaller army stays on the same single page.
        state.lobby.slots[0].faction_code = Faction::British.code().to_string();
        reconcile_loadout(&mut state);
        state.loadout_page = 9;
        clamp_loadout_page(&mut state);
        assert_eq!(loadout_page_count(&state), 1);
        assert_eq!(state.loadout_page, 0);
        assert!(card_entry(&state, bulletin_card_index(0, 0)).is_some());

        // Retail text loses the curly quotes Bevy's font cannot draw.
        assert_eq!(
            roster_text("Command Detachment \u{201c}Valentine\u{201d}"),
            "Command Detachment \"Valentine\""
        );
    }

    /// Card index of retail bulletin `server_id` on the open bulletin tab.
    fn show_retail_card(state: &mut LobbyState, server_id: u32) -> u8 {
        state.loadout_page = 0;
        (0..=u8::MAX)
            .find(|index| {
                matches!(
                    card_entry(state, *index),
                    Some(LoadoutEntry::RetailBulletin(row, _)) if row.server_id == server_id
                )
            })
            .unwrap_or_else(|| panic!("bulletin {server_id} not listed"))
    }

    #[test]
    fn supported_retail_bulletins_equip_render_and_launch() {
        let mut state = LobbyState::new(Vec::new(), "maps/test.sgb", true);
        assert_eq!(local_faction(&state), Faction::Soviet);
        let soviet = Faction::Soviet.equippable_bulletins();
        assert!(soviet.len() >= 4);
        let (a, b, c, d) = (soviet[0], soviet[1], soviet[2], soviet[3]);
        assert_eq!(
            state.local_retail_bulletins,
            [Some(a.server_id), Some(b.server_id), Some(c.server_id)]
        );
        assert_eq!(state.local_bulletins, [None, None, None]);
        apply_button(&mut state, LobbyButton::LoadoutChip { slot: 0, which: 3 });
        assert_eq!(state.loadout_tab, 1);

        let index = show_retail_card(&mut state, a.server_id);
        let entry = card_entry(&state, index).unwrap();
        assert!(entry.is_playable());
        assert_eq!(entry.retail_bulletin(), Some(a.server_id));
        assert_eq!(card_title(&state, index), (roster_text(a.name), PAPER));
        assert_eq!(
            loadout_dossier::entry_summary(entry),
            roster_text(a.effect)
        );
        assert_eq!(
            loadout_art_tint(&state, LoadoutArt::Card(index)),
            Color::WHITE
        );
        assert!(card_equipped(&state, index));
        assert_eq!(
            role_text(&state, &[], LobbyTextRole::LoadoutMark(index)).0,
            "Equipped - Slot 1"
        );
        let (bg, edge, _) = button_style(&state, &[], LobbyButton::LoadoutCard(index));
        assert_eq!(edge, GOLD);
        assert_ne!(bg, LOCKED_BG);
        assert_eq!(
            chip_text(&state, 3),
            (chip_label(&roster_text(a.name)), PAPER)
        );
        assert_eq!(
            loadout_art_symbol(&state, LoadoutArt::Chip { slot: 0, which: 3 }),
            Some(a.icon)
        );
        let hint = seats::bulletin_hint(&state, 0, 3);
        assert_eq!((hint.title, hint.body), (roster_text(a.name), roster_text(a.effect)));

        // Clearing a slot stays cleared. The same army does not fill it back in.
        apply_button(&mut state, LobbyButton::LoadoutCard(index));
        assert!(!card_equipped(&state, index));
        assert_eq!(state.local_retail_bulletins[0], None);
        reconcile_loadout(&mut state);
        assert_eq!(
            state.local_retail_bulletins,
            [None, Some(b.server_id), Some(c.server_id)]
        );
        assert_eq!(chip_text(&state, 3), ("Empty".to_string(), MUTED));
        assert_eq!(seats::bulletin_hint(&state, 0, 3).title, "Empty slot");

        // The empty slot takes the next pick. With all three full, focus chooses the slot.
        apply_button(&mut state, LobbyButton::LoadoutCard(index));
        assert_eq!(state.local_retail_bulletins[0], Some(a.server_id));
        state.loadout_focus = 3;
        let index = show_retail_card(&mut state, d.server_id);
        apply_button(&mut state, LobbyButton::LoadoutCard(index));
        assert_eq!(state.local_bulletins, [None, None, None]);
        assert_eq!(
            state.local_retail_bulletins,
            [Some(d.server_id), Some(b.server_id), Some(c.server_id)]
        );
        assert!(state.status_text.contains(&roster_text(d.effect)));
        let index = show_retail_card(&mut state, b.server_id);
        apply_button(&mut state, LobbyButton::LoadoutCard(index));
        assert_eq!(
            state.local_retail_bulletins,
            [Some(d.server_id), None, Some(c.server_id)]
        );

        launch_local_or_host(&mut state);
        let launch = state.pending_launch.take().expect("launch");
        assert_eq!(launch.local_bulletins, [None, None, None]);
        assert_eq!(
            launch.local_retail_bulletins,
            [Some(d.server_id), None, Some(c.server_id)]
        );

        // Another army replaces rows it cannot equip and leaves the emptied slot empty.
        let before = state.local_retail_bulletins;
        state.lobby.slots[0].faction_code = Faction::British.code().to_string();
        reconcile_loadout(&mut state);
        assert_eq!(state.local_bulletins, [None, None, None]);
        assert!(state.local_retail_bulletins[1].is_none());
        for (slot, was) in before.into_iter().enumerate() {
            let now = state.local_retail_bulletins[slot];
            if was.is_none() {
                assert!(now.is_none());
                continue;
            }
            let id = now.expect("incompatible bulletin replaced");
            let row = RetailBulletin::by_server_id(id).unwrap();
            assert!(
                row.support(Faction::British).is_equippable(),
                "{}",
                row.name
            );
            let old = RetailBulletin::by_server_id(was.unwrap()).unwrap();
            if old.support(Faction::British).is_equippable() {
                assert_eq!(now, was, "{}", old.name);
            } else {
                assert_ne!(now, was, "{}", old.name);
            }
        }
        state.loadout_tab = 1;
        let british: Vec<_> = loadout_entries(&state)
            .into_iter()
            .map(|entry| match entry {
                LoadoutEntry::RetailBulletin(row, _) => row.server_id,
                LoadoutEntry::Commander(_) => panic!("commander on the bulletin tab"),
            })
            .collect();
        assert_eq!(british.len(), Faction::British.bulletin_roster().len());
        for row in soviet_only_bulletins() {
            assert!(!british.contains(&row.server_id), "{}", row.name);
        }
    }

    fn soviet_only_bulletins() -> Vec<&'static RetailBulletin> {
        Faction::Soviet
            .bulletin_roster()
            .into_iter()
            .filter(|row| !row.serves(Faction::British))
            .collect()
    }

    #[test]
    fn faction_switch_replaces_incompatible_bulletins() {
        let mut state = LobbyState::new(Vec::new(), "maps/test.sgb", true);
        for faction in Faction::all() {
            let equipped_before = state.local_retail_bulletins;
            state.lobby.slots[0].faction_code = faction.code().to_string();
            reconcile_loadout(&mut state);
            assert_eq!(state.local_bulletins, [None, None, None], "{faction:?}");
            assert_eq!(
                state.local_commanders,
                CommanderId::for_faction(faction),
                "{faction:?}"
            );
            let mut filled = 0;
            for (slot, was) in equipped_before.into_iter().enumerate() {
                let now = state.local_retail_bulletins[slot];
                if was.is_none() {
                    assert!(now.is_none(), "{faction:?} refilled a cleared slot");
                    continue;
                }
                let id = now.unwrap_or_else(|| panic!("{faction:?} dropped a filled slot"));
                let row = RetailBulletin::by_server_id(id).expect("row");
                assert!(
                    row.serves(faction) && row.support(faction).is_equippable(),
                    "{}",
                    row.name
                );
                filled += 1;
                if faction == Faction::Soviet
                    && slot == 0
                    && equipped_before == default_retail_bulletins(Faction::Soviet)
                {
                    assert_eq!(now, was);
                }
            }
            if faction == Faction::Soviet {
                assert_eq!(filled, 3);
            }
            state.loadout_tab = 1;
            let cards = loadout_entries(&state);
            assert_eq!(cards.len(), faction.bulletin_roster().len());
            assert!(cards.iter().all(
                |card| matches!(card, LoadoutEntry::RetailBulletin(row, _) if row.serves(faction))
            ));
        }
    }

    #[test]
    fn chip_labels_stay_inside_the_chip() {
        assert!(chip_stack_height(true) <= CHIP_COMMANDER_H);
        assert!(chip_stack_height(false) <= CHIP_BULLETIN_H);
        // bevy_text uses line height `font_size * 1.2`.
        let line_box = CHIP_FONT * 1.2;
        assert!(line_box * CHIP_LABEL_LINES as f32 <= CHIP_LABEL_H);

        let mut state = LobbyState::new(Vec::new(), "maps/test.sgb", true);
        for faction in Faction::all() {
            state.lobby.slots[0].faction_code = faction.code().to_string();
            reconcile_loadout(&mut state);
            for which in 0..3u8 {
                let (label, _) = chip_text(&state, which);
                assert_label_bounds(&label);
                let (equipped, _) = equipped_slot_text(&state, which);
                let retail_name = roster_text(state.local_commanders[which as usize].retail().name);
                assert_eq!(equipped, retail_name, "the whole name");
            }
            for which in 3..6u8 {
                let (label, _) = chip_text(&state, which);
                assert_label_bounds(&label);
                let (equipped, _) = equipped_slot_text(&state, which);
                assert!(!equipped.contains(['\n', '\u{2026}']), "{equipped}");
                for guessed in GUESSED_BULLETIN_LABELS {
                    assert_ne!(label, *guessed);
                }
                if let Some(row) = slot_retail_bulletin(&state, (which - 3) as usize) {
                    let hint = seats::bulletin_hint(&state, 0, which);
                    assert_eq!(hint.title, roster_text(row.name));
                    assert!(hint.body.contains(&roster_text(row.effect)), "{hint:?}");
                    assert!(GUESSED_BULLETIN_LABELS.iter().all(|guessed| !hint.title.starts_with(guessed)), "{hint:?}");
                }
            }
            for id in CommanderId::for_faction(faction) {
                assert_label_bounds(&chip_label(id.display_name()));
                assert_label_bounds(&chip_label(&roster_text(id.retail().name)));
            }
        }
    }

    fn assert_label_bounds(label: &str) {
        let lines: Vec<_> = if label.is_empty() {
            Vec::new()
        } else {
            label.split('\n').collect()
        };
        assert!(lines.len() <= CHIP_LABEL_LINES, "{label:?}");
        for line in lines {
            assert!(
                line.chars().count() <= CHIP_LINE_CHARS,
                "{line:?} in {label:?}"
            );
        }
    }

    #[test]
    fn ai_playstyle_is_stored_on_the_launch_request() {
        let mut state = LobbyState::new(Vec::new(), "maps/test.sgb", true);
        assert!(!button_style(&state, &[], LobbyButton::Archetype(0)).2);
        assert!(button_style(&state, &[], LobbyButton::Archetype(1)).2);
        let ai_id = state.lobby.slots[1].player_id;
        assert!(!state.seat_archetypes.contains_key(&ai_id));
        apply_button(&mut state, LobbyButton::Archetype(1));
        assert_eq!(state.archetype_menu_slot, Some(1));
        apply_button(&mut state, LobbyButton::ArchetypeOption(2));
        assert!(state.archetype_menu_slot.is_none());
        let picked = state
            .seat_archetypes
            .get(&ai_id)
            .cloned()
            .expect("selected playstyle");
        let arch = state
            .archetype_catalog
            .iter()
            .find(|arch| arch.id == picked)
            .unwrap();
        assert_eq!(arch.faction, Faction::Wehrmacht);
        let (label, _) = role_text(&state, &[], LobbyTextRole::Archetype(1));
        let label = sanitize_display_name(&label);
        assert!(label.is_ascii(), "{label}");
        assert_ne!(label, "Standard AI");
        assert_eq!(label, ai_personas::by_id(&arch.id).unwrap().style, "the name over it says who");
        let human_id = state.lobby.slots[0].player_id;
        let (_, start_color) = role_text(&state, &[], LobbyTextRole::Start);
        assert_eq!(start_color, BUTTON_TEXT);
        let (_, mods_color) = role_text(&state, &[], LobbyTextRole::ModsButton);
        assert_eq!(mods_color, BUTTON_TEXT);
        launch_local_or_host(&mut state);
        let launch = state.pending_launch.expect("launch");
        assert_eq!(launch.archetype_id(ai_id), Some(picked));
        assert_eq!(launch.archetype_id(human_id), None);
    }

    /// Bevy's `ui_stack_system` order, reimplemented over the spawned components:
    /// stacking roots (no parent, or a `GlobalZIndex`) sort by `(global, local)`, then
    /// each root's children by `ZIndex` in spawn order. Returns top-most last.
    fn ui_stack_order(world: &mut World) -> Vec<Entity> {
        fn walk(world: &World, entity: Entity, out: &mut Vec<Entity>) {
            out.push(entity);
            let Some(children) = world.get::<Children>(entity) else {
                return;
            };
            let mut kids: Vec<(Entity, i32)> = children
                .iter()
                .filter(|kid| world.get::<GlobalZIndex>(*kid).is_none())
                .map(|kid| (kid, world.get::<ZIndex>(kid).map_or(0, |z| z.0)))
                .collect();
            kids.sort_by_key(|k| k.1);
            for (kid, _) in kids {
                walk(world, kid, out);
            }
        }
        let mut roots: Vec<(Entity, (i32, i32))> = world
            .query::<(Entity, Option<&ChildOf>, Option<&GlobalZIndex>, Option<&ZIndex>)>()
            .iter(world)
            .filter(|(_, parent, global, _)| parent.is_none() || global.is_some())
            .map(|(e, _, global, local)| {
                (e, (global.map_or(0, |g| g.0), local.map_or(0, |z| z.0)))
            })
            .collect();
        roots.sort_by_key(|r| r.1);
        let mut out = Vec::new();
        for (root, _) in roots {
            walk(world, root, &mut out);
        }
        out
    }

    #[test]
    fn personality_rows_sit_above_the_menu_close_button() {
        use bevy::ecs::world::CommandQueue;
        let mut world = World::new();
        let mut queue = CommandQueue::default();
        {
            let mut commands = Commands::new(&mut queue, &world);
            commands
                .spawn(Node::default())
                .with_children(spawn_archetype_menu);
        }
        queue.apply(&mut world);
        let order = ui_stack_order(&mut world);
        let find = |world: &mut World, wanted: LobbyButton| {
            world
                .query::<(Entity, &LobbyButton)>()
                .iter(world)
                .find(|(_, b)| **b == wanted)
                .map(|(e, _)| e)
                .unwrap()
        };
        let close = find(&mut world, LobbyButton::CloseArchetypeMenu);
        let list = find(&mut world, LobbyButton::ArchetypeList);
        let pos = |e: Entity| order.iter().position(|x| *x == e).unwrap();
        assert!(pos(list) > pos(close), "the list must stack above the close scrim");
        for index in 0..ARCHETYPE_MENU_ROWS as u8 {
            let row = find(&mut world, LobbyButton::ArchetypeOption(index));
            assert!(
                pos(row) > pos(close),
                "personality row {index} is under the close button, so clicks never pick it"
            );
        }
        // Stays under the sheets opened on top of it.
        assert!(ARCHETYPE_PANEL_Z < 208);
    }

    #[test]
    fn picked_personality_sticks_across_frames_and_launch() {
        let mut state = LobbyState::new(Vec::new(), "maps/test.sgb", true);
        state.open = true;
        let ai_id = state.lobby.slots[1].player_id;
        apply_button(&mut state, LobbyButton::Archetype(1));
        let rows = archetypes_for_faction(&state, Faction::Wehrmacht);
        assert!(!rows.is_empty(), "the built-in personalities include German ones");
        let wanted = rows[0].id.clone();
        let style = ai_personas::by_id(&wanted).unwrap().style;
        apply_button(&mut state, LobbyButton::ArchetypeOption(2));
        assert_eq!(state.seat_archetypes.get(&ai_id), Some(&wanted));

        // Several frames of the lobby's per-frame upkeep leave the pick alone.
        for _ in 0..5 {
            poll_network(&mut state);
            clamp_page(&mut state);
            reconcile_loadout(&mut state);
            clamp_loadout_page(&mut state);
            close_stale_faction_picker(&mut state);
            close_stale_archetype_menu(&mut state);
            assert_eq!(state.seat_archetypes.get(&ai_id), Some(&wanted));
            let (label, _) = role_text(&state, &[], LobbyTextRole::Archetype(1));
            assert_eq!(label, style);
        }
        // Reopening the menu shows the pick highlighted, not Standard.
        apply_button(&mut state, LobbyButton::Archetype(1));
        assert!(archetype_option_selected(&state, 1, 2));
        assert!(!archetype_option_selected(&state, 1, 0));
        // Closing the menu without a pick keeps it.
        apply_button(&mut state, LobbyButton::CloseArchetypeMenu);
        assert_eq!(state.seat_archetypes.get(&ai_id), Some(&wanted));
        // Other lobby clicks keep it too.
        apply_button(&mut state, LobbyButton::Players(2));
        apply_button(&mut state, LobbyButton::ToggleAutomatchMaps);
        assert_eq!(state.seat_archetypes.get(&ai_id), Some(&wanted));

        launch_local_or_host(&mut state);
        let launch = state.pending_launch.as_ref().expect("launch");
        assert_eq!(launch.archetype_id(ai_id), Some(wanted));
    }

    #[test]
    fn only_standard_or_a_foreign_army_resets_the_personality() {
        let mut state = LobbyState::new(Vec::new(), "maps/test.sgb", true);
        let ai_id = state.lobby.slots[1].player_id;
        apply_button(&mut state, LobbyButton::Archetype(1));
        apply_button(&mut state, LobbyButton::ArchetypeOption(2));
        assert!(state.seat_archetypes.contains_key(&ai_id));
        // Re-picking the same army keeps it.
        let code = state.lobby.slots[1].faction_code.clone();
        let same = Faction::all()
            .iter()
            .position(|f| Faction::from_code(&code) == Some(*f))
            .expect("seat army is pickable");
        state.faction_picker_slot = Some(1);
        pick_faction(&mut state, same as u8);
        assert!(state.seat_archetypes.contains_key(&ai_id));
        // An explicit Standard pick clears it.
        apply_button(&mut state, LobbyButton::Archetype(1));
        apply_button(&mut state, LobbyButton::ArchetypeOption(0));
        assert!(!state.seat_archetypes.contains_key(&ai_id));
        assert_eq!(
            role_text(&state, &[], LobbyTextRole::Archetype(1)).0,
            "Standard AI (Balanced)"
        );
    }

    #[test]
    fn changing_army_drops_a_playstyle_from_another_faction() {
        let mut state = LobbyState::new(Vec::new(), "maps/test.sgb", true);
        apply_button(&mut state, LobbyButton::Archetype(1));
        apply_button(&mut state, LobbyButton::ArchetypeOption(2));
        let ai_id = state.lobby.slots[1].player_id;
        assert!(state.seat_archetypes.contains_key(&ai_id));
        state.faction_picker_slot = Some(1);
        pick_faction(&mut state, 0);
        assert_eq!(state.lobby.slots[1].faction_code, "soviet");
        assert!(!state.seat_archetypes.contains_key(&ai_id));
        let bare = LaunchMatchRequest {
            map_path: "maps/test.sgb".into(),
            lobby: state.lobby.clone(),
            local_player_id: 1,
            rejoin_history: Vec::new(),
            rejoined: false,
            local_commanders: state.local_commanders,
            local_retail_commanders: state.local_retail_commanders,
            local_bulletins: [None, None, None],
            local_retail_bulletins: [None, None, None],
            ai_levels: BTreeMap::new(),
        };
        assert!(bare.archetype_ids().is_empty());
        assert!(bare.ai_level(1).is_none(), "a request built by hand carries no levels");
    }

    // ---- Milestone 45b: CPU skill level -------------------------------------------------

    #[test]
    fn m45b_cpu_seats_step_their_skill_level_and_carry_it_into_the_launch() {
        let mut state = LobbyState::new(Vec::new(), "maps/test.sgb", true);
        let human_id = state.lobby.slots[0].player_id;
        let ai_id = state.lobby.slots[1].player_id;
        // Only the CPU seat shows the control.
        for button in [LobbyButton::AiLevel(0), LobbyButton::AiLevelDown(0), LobbyButton::AiLevelUp(0)] {
            assert!(!button_style(&state, &[], button).2, "skill control on the human seat");
        }
        for button in [LobbyButton::AiLevel(1), LobbyButton::AiLevelDown(1), LobbyButton::AiLevelUp(1)] {
            assert!(button_style(&state, &[], button).2, "skill control on the CPU seat");
        }
        assert_eq!(role_text(&state, &[], LobbyTextRole::AiLevel(1)).0, "Lvl 10 (Club)", "default level 10");

        apply_button(&mut state, LobbyButton::AiLevelUp(1));
        assert_eq!(state.profiles.seat_ai_level(ai_id), 11);
        apply_button(&mut state, LobbyButton::AiLevelDown(1));
        apply_button(&mut state, LobbyButton::AiLevelDown(1));
        assert_eq!(role_text(&state, &[], LobbyTextRole::AiLevel(1)).0, "Lvl 9 (Club)");
        assert!(state.status_text.contains(AI_LEVEL_TOOLTIP), "{}", state.status_text);

        // `Lvl N` steps through the presets and wraps round.
        let mut seen = Vec::new();
        for _ in 0..AI_LEVEL_PRESETS.len() {
            apply_button(&mut state, LobbyButton::AiLevel(1));
            seen.push(state.profiles.seat_ai_level(ai_id));
        }
        assert_eq!(seen, vec![10, 13, 16, 18, 20, 1, 3, 5, 8]);

        // The ends clamp to 1..=20.
        for _ in 0..30 {
            apply_button(&mut state, LobbyButton::AiLevelUp(1));
        }
        assert_eq!(state.profiles.seat_ai_level(ai_id), 20);
        for _ in 0..30 {
            apply_button(&mut state, LobbyButton::AiLevelDown(1));
        }
        assert_eq!(state.profiles.seat_ai_level(ai_id), 1);
        apply_button(&mut state, LobbyButton::AiLevelUp(1));
        apply_button(&mut state, LobbyButton::AiLevelUp(1));

        // The human seat's buttons do nothing.
        apply_button(&mut state, LobbyButton::AiLevelUp(0));
        assert!(!state.profiles.seat_ai_levels.contains_key(&human_id));

        launch_local_or_host(&mut state);
        let launch = state.pending_launch.expect("launch");
        assert_eq!(launch.ai_level(ai_id), Some(AiLevel(3)));
        assert_eq!(launch.ai_level(human_id), None, "humans get no CPU level");
    }

    #[test]
    fn m45b_a_new_cpu_seat_starts_at_the_level_picked_last() {
        let mut state = LobbyState::new(Vec::new(), "maps/test.sgb", true);
        apply_button(&mut state, LobbyButton::AiLevel(1));
        apply_button(&mut state, LobbyButton::AiLevel(1));
        assert_eq!(state.profiles.cpu_ai_level, 16);
        let fresh = state.lobby.slots.iter().map(|s| s.player_id).max().unwrap_or(0) + 1;
        assert_eq!(state.profiles.seat_ai_level(fresh), 16);
        let levels = state.ai_levels_for(&state.lobby.clone());
        assert_eq!(levels.get(&state.lobby.slots[1].player_id), Some(&16));
        assert_eq!(levels.len(), 1, "one CPU seat: {levels:?}");
    }

    #[test]
    fn m45b_cpu_levels_persist_in_profiles_json() {
        let dir = scratch_dir("m45b-ai-levels");
        let path = dir.join("profiles.json");
        // A file from before Milestone 45b loads level 10 everywhere.
        std::fs::write(&path, br#"{"active_profile":"Default","profiles":[{"name":"Default"}]}"#).unwrap();
        let old = UserProfileStore::load_from(&path);
        assert_eq!(old.cpu_ai_level, AiLevel::DEFAULT);
        assert!(old.seat_ai_levels.is_empty());
        assert_eq!(old.seat_ai_level(2), 10);

        let mut store = UserProfileStore::default();
        assert!(store.set_seat_ai_level(2, 17));
        assert!(!store.set_seat_ai_level(2, 17), "no change, no save");
        assert!(store.set_seat_ai_level(4, 99), "clamped");
        store.save_to(&path).unwrap();
        let back = UserProfileStore::load_from(&path);
        assert_eq!(back.seat_ai_level(2), 17);
        assert_eq!(back.seat_ai_level(4), 20);
        assert_eq!(back.cpu_ai_level, 20);
        assert_eq!(back, store);

        // Hand-edited levels out of range are clamped on load.
        std::fs::write(
            &path,
            br#"{"profiles":[{"name":"Default"}],"cpu_ai_level":0,"seat_ai_levels":{"3":250}}"#,
        )
        .unwrap();
        let fixed = UserProfileStore::load_from(&path);
        assert_eq!(fixed.cpu_ai_level, 1);
        assert_eq!(fixed.seat_ai_level(3), 20);
    }

    #[test]
    fn m45b_hovering_the_skill_control_explains_it_on_the_status_line() {
        let mut app = App::new();
        app.insert_resource(LobbyState::new(Vec::new(), "maps/test.sgb", true));
        app.add_systems(Update, update_lobby_hover_hint);
        let button = app
            .world_mut()
            .spawn((Button, Interaction::Hovered, LobbyButton::AiLevel(1)))
            .id();
        app.update();
        let state = app.world().resource::<LobbyState>();
        assert_eq!(state.hover_hint, Some(AI_LEVEL_TOOLTIP));
        assert!(status_banner(state).ends_with(AI_LEVEL_TOOLTIP));
        *app.world_mut().get_mut::<Interaction>(button).unwrap() = Interaction::None;
        app.update();
        let state = app.world().resource::<LobbyState>();
        assert_eq!(state.hover_hint, None);
        assert!(!status_banner(state).contains(AI_LEVEL_TOOLTIP));
    }

    #[test]
    fn m45b_level_tiers_run_beginner_to_grandmaster() {
        assert_eq!(ai_level_tier(1), "Beginner");
        assert_eq!(ai_level_tier(10), "Club");
        assert_eq!(ai_level_tier(COPILOT_AI_LEVEL), "Veteran");
        assert_eq!(ai_level_tier(20), "Grandmaster");
        assert_eq!(ai_level_tier(0), "Beginner");
        assert!((12..=15).contains(&COPILOT_AI_LEVEL), "a competent copilot");
    }

    /// The loadout window turns to any of the five armies and keeps the tab that is open; the
    /// seat's own army is only lent.
    #[test]
    fn playtest_fix_the_loadout_window_shows_any_army() {
        let mut state = LobbyState::new(Vec::new(), "maps/test.sgb", true);
        let own = local_faction(&state);
        open_loadout(&mut state, 0);
        apply_button(&mut state, LobbyButton::LoadoutTab(1));
        for (index, faction) in Faction::all().into_iter().enumerate() {
            apply_button(&mut state, LobbyButton::LoadoutArmy(index as u8));
            assert_eq!(local_faction(&state), faction);
            assert!(state.loadout_open && state.loadout_tab == 1, "{faction:?}");
            assert!(state.local_retail_commanders.iter().all(|id| {
                RetailCommander::by_server_id(*id).is_none_or(|row| row.faction == faction)
            }));
        }
        let lent = state.army_before_online.clone();
        let moved = own != Faction::all()[4];
        assert_eq!(lent.is_some(), moved, "the seat's own army is kept for when the window closes");
        assert!(lent.is_none_or(|code| Faction::from_code(&code) == Some(own)));
    }

    #[test]
    fn bulletin_tiers_run_infantry_through_heavy_armor() {
        assert_eq!(bulletin_tier_index("infantry"), 0);
        assert_eq!(bulletin_tier_index("hmgs"), 1);
        assert_eq!(bulletin_tier_index("hmg"), 1);
        assert_eq!(bulletin_tier_index("at_guns"), 1);
        assert_eq!(bulletin_tier_index("mortars"), 1);
        assert_eq!(bulletin_tier_index("light_vehicles"), 2);
        assert_eq!(bulletin_tier_index("light_tanks"), 2);
        assert_eq!(bulletin_tier_index("medium_tanks"), 3);
        assert_eq!(bulletin_tier_index("tank_destroyers"), 3);
        assert_eq!(bulletin_tier_index("heavy_tanks"), 4);
        assert_eq!(bulletin_tier_index("artillery"), 4);
        assert_eq!(bulletin_tier_index("not_a_real_category"), 4);
        let mut state = LobbyState::new(Vec::new(), "maps/test.sgb", true);
        state.loadout_tab = 1;
        for (index, tier) in BULLETIN_TIERS.iter().enumerate() {
            let (text, color) = role_text(&state, &[], LobbyTextRole::LoadoutTier(index as u8));
            assert_eq!(text, tier.title);
            assert_eq!(color, GOLD);
        }
        assert_eq!(
            role_text(&state, &[], LobbyTextRole::LoadoutHint).0,
            LOADOUT_HINT
        );
        let mut seen = std::collections::BTreeSet::new();
        for row in poz2_sim::protocol::RETAIL_BULLETINS {
            seen.insert(row.category);
            assert!(
                bulletin_tier_index(row.category) < TIER_COUNT,
                "{}",
                row.category
            );
        }
        assert!(seen.contains("infantry"));
        assert!(seen.contains("hmgs"));
    }

    #[test]
    fn soviet_commanders_and_bulletins_share_one_scrolling_page() {
        let mut state = LobbyState::new(Vec::new(), "maps/test.sgb", true);
        state.loadout_tab = 0;
        let commanders = every_card(&mut state);
        assert_eq!(commanders.len(), 21);
        assert_eq!(loadout_page_count(&state), 1);
        assert!(!button_style(&state, &[], LobbyButton::LoadoutPrev).2);
        assert!(!button_style(&state, &[], LobbyButton::LoadoutNext).2);
        for index in 0..21u8 {
            assert!(button_style(&state, &[], LobbyButton::LoadoutCard(index)).2);
        }
        assert!(!button_style(&state, &[], LobbyButton::LoadoutCard(21)).2);
        apply_button(&mut state, LobbyButton::LoadoutNext);
        assert_eq!(state.loadout_page, 0);

        state.loadout_tab = 1;
        let bulletins = every_card(&mut state);
        assert_eq!(bulletins.len(), 108);
        assert_eq!(loadout_page_count(&state), 1);
        let mut previous = 0usize;
        let mut ids = Vec::new();
        for card in &bulletins {
            let LoadoutEntry::RetailBulletin(row, _) = card else {
                panic!("{card:?}");
            };
            let tier = bulletin_tier_index(row.tier_category());
            assert!(tier >= previous, "{}", row.name);
            previous = tier;
            ids.push(row.server_id);
        }
        let LoadoutEntry::RetailBulletin(first, _) = bulletins[0] else {
            panic!("first");
        };
        let LoadoutEntry::RetailBulletin(last, _) = bulletins[107] else {
            panic!("last");
        };
        assert_eq!(first.category, "infantry");
        assert_eq!(bulletin_tier_index(last.tier_category()), 4);
        let mut unique = ids.clone();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(unique.len(), 108);
        for tier in 0..TIER_COUNT {
            let count = grouped_bulletins(Faction::Soviet)[tier].len();
            assert!(count <= TIER_SLOTS, "tier {tier} has {count}");
            if count > 0 {
                assert!(card_entry(&state, bulletin_card_index(tier, 0)).is_some());
                assert!(card_entry(&state, bulletin_card_index(tier, count - 1)).is_some());
            }
        }
    }

    #[test]
    fn priest_bulletins_group_under_tier_4_and_usf_lists_backbone_of_the_army() {
        let tier4 = TIER_COUNT - 1;
        let groups = grouped_bulletins(Faction::UsForces);
        let tier_of = |server_id: u32| {
            groups
                .iter()
                .position(|rows| {
                    rows.iter().any(|entry| {
                        matches!(entry, LoadoutEntry::RetailBulletin(row, _) if row.server_id == server_id)
                    })
                })
                .unwrap_or_else(|| panic!("bulletin {server_id} missing from the USF picker"))
        };
        // Retail tags these M7B1 Priest bulletins `medium_tanks`; the picker files them
        // with the other artillery under Tier 4.
        for priest in [389802u32, 259809] {
            let row = poz2_sim::protocol::RetailBulletin::by_server_id(priest).expect("priest row");
            assert_eq!(row.category, "medium_tanks", "{}", row.name);
            assert_eq!(row.tier_category(), "artillery", "{}", row.name);
            assert_eq!(tier_of(priest), tier4, "{}", row.name);
        }
        // Every bulletin whose `tier_category` is artillery lands in Tier 4, for every army.
        for faction in [
            Faction::Soviet,
            Faction::Wehrmacht,
            Faction::UsForces,
            Faction::Okw,
            Faction::British,
        ] {
            for (tier, rows) in grouped_bulletins(faction).iter().enumerate() {
                assert!(rows.len() <= TIER_SLOTS, "{faction:?} tier {tier}");
                for entry in rows {
                    let LoadoutEntry::RetailBulletin(row, _) = entry else {
                        panic!("{entry:?}");
                    };
                    if row.tier_category() == "artillery" {
                        assert_eq!(tier, tier4, "{faction:?} {}", row.name);
                    }
                }
            }
        }
        // Lane A's restored Ardennes Assault reward bulletin is in the USF picker.
        let backbone = poz2_sim::protocol::RetailBulletin::by_server_id(395923)
            .expect("Backbone of the Army row");
        assert_eq!(backbone.name, "Backbone of the Army");
        assert!(backbone.serves(Faction::UsForces));
        tier_of(395923);
        let mut state = LobbyState::new(Vec::new(), "maps/test.sgb", true);
        state.lobby.slots[0].faction_code = Faction::UsForces.code().to_string();
        reconcile_loadout(&mut state);
        state.loadout_tab = 1;
        assert!(every_card(&mut state).iter().any(|card| {
            matches!(card, LoadoutEntry::RetailBulletin(row, _) if row.server_id == 395923)
        }));
    }

    #[test]
    fn right_click_equips_a_commander_or_bulletin_into_a_chosen_slot() {
        let mut state = LobbyState::new(Vec::new(), "maps/test.sgb", true);
        state.loadout_open = true;
        let roster = Faction::Soviet.commander_roster();
        let first = roster[0].server_id;
        let extra = roster[3].server_id;
        state.loadout_tab = 0;
        open_loadout_context(&mut state, 3);
        assert_eq!(state.loadout_context, Some(3));
        assert!(button_style(&state, &[], LobbyButton::LoadoutContextSlot(0)).2);
        assert!(button_style(&state, &[], LobbyButton::LoadoutContextSlot(1)).2);
        assert!(button_style(&state, &[], LobbyButton::LoadoutContextSlot(2)).2);
        assert!(!button_style(&state, &[], LobbyButton::LoadoutContextUnequip).2);
        apply_button(&mut state, LobbyButton::LoadoutContextSlot(2));
        assert!(state.loadout_context.is_none());
        assert_eq!(state.local_retail_commanders[2], extra);
        assert_eq!(
            state
                .local_retail_commanders
                .iter()
                .filter(|id| **id == extra)
                .count(),
            1
        );
        open_loadout_context(&mut state, 3);
        assert!(button_style(&state, &[], LobbyButton::LoadoutContextUnequip).2);
        apply_button(&mut state, LobbyButton::LoadoutContextSlot(0));
        assert_eq!(state.local_retail_commanders[0], extra);
        assert_eq!(state.local_retail_commanders[2], first);
        assert_eq!(
            state
                .local_retail_commanders
                .iter()
                .filter(|id| **id == extra)
                .count(),
            1
        );
        assert_eq!(
            role_text(&state, &[], LobbyTextRole::LoadoutMark(3)).0,
            "Equipped - Slot 1"
        );
        open_loadout_context(&mut state, 3);
        apply_button(&mut state, LobbyButton::LoadoutContextUnequip);
        assert!(!state.local_retail_commanders.contains(&extra));
        open_loadout_context(&mut state, 3);
        apply_button(&mut state, LobbyButton::LoadoutContextCancel);
        assert!(state.loadout_context.is_none());
        open_loadout_context(&mut state, 3);
        apply_button(&mut state, LobbyButton::LoadoutScroll);
        assert!(state.loadout_context.is_none());
        assert!(!button_style(&state, &[], LobbyButton::LoadoutContextSlot(1)).2);
        open_loadout_context(&mut state, 3);
        escape_stack::dismiss_escape(&mut state);
        assert!(state.loadout_context.is_none());

        state.loadout_tab = 1;
        let soviet = Faction::Soviet.equippable_bulletins();
        let (kept, bulletin) = (soviet[0], soviet[3]);
        let trailing = soviet[2].server_id;
        let index = show_retail_card(&mut state, bulletin.server_id);
        open_loadout_context(&mut state, index);
        apply_button(&mut state, LobbyButton::LoadoutContextSlot(1));
        assert_eq!(state.local_retail_bulletins[1], Some(bulletin.server_id));
        assert_eq!(
            state
                .local_retail_bulletins
                .iter()
                .filter(|slot| **slot == Some(bulletin.server_id))
                .count(),
            1
        );
        open_loadout_context(&mut state, index);
        apply_button(&mut state, LobbyButton::LoadoutContextSlot(0));
        assert_eq!(
            state.local_retail_bulletins,
            [
                Some(bulletin.server_id),
                Some(kept.server_id),
                Some(trailing)
            ]
        );
        assert_eq!(
            role_text(&state, &[], LobbyTextRole::LoadoutMark(index)).0,
            "Equipped - Slot 1"
        );
        open_loadout_context(&mut state, index);
        apply_button(&mut state, LobbyButton::LoadoutContextSlot(2));
        assert_eq!(state.local_retail_bulletins[2], Some(bulletin.server_id));
        assert_eq!(
            state
                .local_retail_bulletins
                .iter()
                .filter(|slot| **slot == Some(bulletin.server_id))
                .count(),
            1
        );
        open_loadout_context(&mut state, index);
        apply_button(&mut state, LobbyButton::LoadoutContextUnequip);
        assert!(
            !state
                .local_retail_bulletins
                .contains(&Some(bulletin.server_id))
        );
    }

    #[test]
    fn ai_general_dropdown_lists_the_armys_generals_and_selects() {
        let mut state = LobbyState::new(Vec::new(), "maps/test.sgb", true);
        apply_button(&mut state, LobbyButton::Archetype(0));
        assert!(state.archetype_menu_slot.is_none(), "a human has no general");
        let ai_id = state.lobby.slots[1].player_id;
        let text = |state: &LobbyState, role| role_text(state, &[], role).0;
        for faction in Faction::all() {
            state.lobby.slots[1].faction_code = faction.code().to_string();
            apply_button(&mut state, LobbyButton::Archetype(1));
            assert_eq!(state.archetype_menu_slot, Some(1));
            assert_eq!(text(&state, LobbyTextRole::ArchetypeOption(0)), "Standard AI (Balanced)");
            assert_eq!(text(&state, LobbyTextRole::ArchetypeOption(1)), "Random General");
            let generals = ai_personas::personas_for(faction);
            assert_eq!(archetype_option_count(&state), generals.len() + 2);
            assert!(generals.len() + 2 <= ARCHETYPE_MENU_ROWS, "{faction:?} fits the list");
            for (index, general) in (2u8..).zip(generals) {
                assert_eq!(text(&state, LobbyTextRole::ArchetypeOption(index)), general.row_label());
                assert_eq!(archetype_option_tooltip(&state, index), Some(general.tooltip));
                assert!(button_style(&state, &[], LobbyButton::ArchetypeOption(index)).2);
            }
            let spare = generals.len() as u8 + 2;
            assert!(!button_style(&state, &[], LobbyButton::ArchetypeOption(spare)).2);

            apply_button(&mut state, LobbyButton::ArchetypeOption(3));
            assert!(state.archetype_menu_slot.is_none());
            assert_eq!(state.seat_archetypes.get(&ai_id).unwrap(), generals[1].id);
            let label = text(&state, LobbyTextRole::Archetype(1));
            assert_eq!(label, generals[1].style);
            let name = text(&state, LobbyTextRole::PlayerName(1));
            assert_eq!(name, format!("CPU - {}", generals[1].name));
            assert_eq!(seat_general_tooltip(&state, 1), Some(generals[1].tooltip));
        }
        apply_button(&mut state, LobbyButton::Archetype(1));
        apply_button(&mut state, LobbyButton::ArchetypeOption(0));
        assert!(!state.seat_archetypes.contains_key(&ai_id));
        assert_eq!(text(&state, LobbyTextRole::Archetype(1)), "Standard AI (Balanced)");
        assert_eq!(text(&state, LobbyTextRole::PlayerName(1)), "CPU - Tactical AI");
    }

    /// Random General stays a question until launch, survives a change of army, and the
    /// launch names one of the army's generals: the same one for the same seed.
    #[test]
    fn a_random_general_is_drawn_at_launch_by_the_match_seed() {
        let mut state = LobbyState::new(Vec::new(), "maps/test.sgb", true);
        let ai_id = state.lobby.slots[1].player_id;
        apply_button(&mut state, LobbyButton::Archetype(1));
        apply_button(&mut state, LobbyButton::ArchetypeOption(1));
        assert_eq!(state.seat_archetypes.get(&ai_id).unwrap(), RANDOM_GENERAL_ID);
        assert_eq!(role_text(&state, &[], LobbyTextRole::Archetype(1)).0, "Random General");
        let okw = Faction::all().iter().position(|f| *f == Faction::Okw).unwrap();
        state.faction_picker_slot = Some(1);
        pick_faction(&mut state, okw as u8);
        assert_eq!(state.seat_archetypes.get(&ai_id).unwrap(), RANDOM_GENERAL_ID);

        let mut drawn = std::collections::BTreeSet::new();
        for seed in 0..40 {
            state.lobby.seed = seed;
            let generals = launch_generals(&state, &state.lobby);
            assert_eq!(generals, launch_generals(&state, &state.lobby));
            let general = ai_personas::by_id(&generals[&ai_id]).expect("a real general");
            assert_eq!(general.faction, Faction::Okw);
            drawn.insert(general.id);
        }
        assert!(drawn.len() >= 4, "{drawn:?}");

        // A seat a player has taken since keeps no general.
        state.lobby.slots[1].controller = SlotController::Human { name: "Ann".into(), connected: true };
        assert!(launch_generals(&state, &state.lobby).is_empty());
    }

    /// The dropdown's rows and the seat button explain a general under the pointer.
    #[test]
    fn hovering_a_general_says_what_they_are_known_for() {
        let mut state = LobbyState::new(Vec::new(), "maps/test.sgb", true);
        apply_button(&mut state, LobbyButton::Archetype(1));
        let general = &ai_personas::personas_for(Faction::Wehrmacht)[0];
        assert_eq!(role_text(&state, &[], LobbyTextRole::ArchetypeTooltip).0, GENERALS_HINT);
        let mut app = App::new();
        app.insert_resource(state);
        app.add_systems(Update, update_lobby_hover_hint);
        app.world_mut().spawn((Button, Interaction::Hovered, LobbyButton::ArchetypeOption(2)));
        app.update();
        let state = app.world().resource::<LobbyState>();
        assert_eq!(state.hover_hint, Some(general.tooltip));
        assert_eq!(role_text(state, &[], LobbyTextRole::ArchetypeTooltip).0, general.tooltip);
    }

    #[test]
    fn loadout_scroll_follows_the_wheel_and_page_keys() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.init_resource::<ButtonInput<KeyCode>>();
        app.init_resource::<ButtonInput<MouseButton>>();
        app.add_message::<bevy::input::keyboard::KeyboardInput>();
        app.add_message::<MouseWheel>();
        app.insert_resource(LobbyState::new(Vec::new(), "maps/test.sgb", true));
        app.init_resource::<PlayerControlState>();
        app.init_resource::<Assets<Image>>();
        app.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(std::time::Duration::from_millis(16)));
        // The scroller itself is not hovered. A child card is. The wheel must
        // still move the list: cards steal `Interaction::Hovered` from the parent.
        app.world_mut().spawn((
            Button,
            Interaction::None,
            LobbyButton::LoadoutScroll,
            LoadoutPickerScroll,
            ScrollPosition::default(),
            Node::default(),
            BackgroundColor(Color::srgba(0.0, 0.0, 0.0, 0.0)),
            BorderColor::all(Color::srgba(0.0, 0.0, 0.0, 0.0)),
        ));
        app.world_mut()
            .spawn((Button, Interaction::Hovered, LobbyButton::LoadoutCard(0)));
        {
            let mut lobby = app.world_mut().resource_mut::<LobbyState>();
            lobby.open = true;
            lobby.loadout_open = true;
        }
        app.add_systems(Update, handle_lobby_ui_and_network);

        // Where the list comes to rest: it glides there.
        let offset = |app: &mut App| -> f32 {
            for _ in 0..60 {
                app.update();
            }
            let mut query = app
                .world_mut()
                .query_filtered::<&ScrollPosition, With<LoadoutPickerScroll>>();
            query.single(app.world()).unwrap().y
        };
        let send_wheel = |app: &mut App, unit: MouseScrollUnit, y: f32| {
            app.world_mut()
                .resource_mut::<Messages<MouseWheel>>()
                .write(MouseWheel {
                    phase: bevy::input::touch::TouchPhase::Moved,
                    unit,
                    x: 0.0,
                    y,
                    window: Entity::PLACEHOLDER,
                });
            app.update();
        };
        let tap = |app: &mut App, key: KeyCode| {
            {
                let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
                keys.clear();
                keys.press(key);
            }
            app.update();
            app.world_mut()
                .resource_mut::<ButtonInput<KeyCode>>()
                .clear();
        };

        tap(&mut app, KeyCode::PageDown);
        assert_eq!(offset(&mut app), SCROLL_PAGE);
        tap(&mut app, KeyCode::ArrowDown);
        assert_eq!(offset(&mut app), SCROLL_PAGE + SCROLL_ARROW);
        send_wheel(&mut app, MouseScrollUnit::Line, -1.0);
        assert_eq!(offset(&mut app), SCROLL_PAGE + SCROLL_ARROW + SCROLL_LINE);
        send_wheel(&mut app, MouseScrollUnit::Pixel, -40.0);
        assert_eq!(
            offset(&mut app),
            SCROLL_PAGE + SCROLL_ARROW + SCROLL_LINE + 40.0
        );

        // A different open sheet keeps the wheel. The loadout stays put.
        {
            let mut lobby = app.world_mut().resource_mut::<LobbyState>();
            lobby.map_modal_open = true;
        }
        let held = offset(&mut app);
        send_wheel(&mut app, MouseScrollUnit::Line, -1.0);
        assert_eq!(offset(&mut app), held);
        {
            let mut lobby = app.world_mut().resource_mut::<LobbyState>();
            lobby.map_modal_open = false;
        }
        send_wheel(&mut app, MouseScrollUnit::Line, -1.0);
        assert_eq!(offset(&mut app), held + SCROLL_LINE);
    }

    #[test]
    fn scroll_limit_is_content_minus_viewport() {
        assert_eq!(measured_scroll_limit(0.0, [400.0]), None);
        assert_eq!(measured_scroll_limit(200.0, [0.0]), None);
        assert_eq!(measured_scroll_limit(200.0, [500.0]), Some(300.0));
        assert_eq!(
            measured_scroll_limit(100.0, [80.0, 70.0]),
            Some(80.0 + 70.0 + LOADOUT_SCROLL_GAP - 100.0)
        );
        assert_eq!(measured_scroll_limit(400.0, [100.0]), Some(0.0));
        assert_eq!(clamp_scroll_offset(-8.0, None), 0.0);
        assert_eq!(clamp_scroll_offset(50.0, None), 50.0);
        assert_eq!(clamp_scroll_offset(80.0, Some(20.0)), 20.0);
        assert_eq!(clamp_scroll_offset(10.0, Some(20.0)), 10.0);
    }

    #[test]
    fn loadout_scroll_viewport_can_shrink() {
        let frame = loadout_slots::loadout_modal_frame_node();
        assert_eq!(frame.min_height, Val::Px(0.0));
        assert_eq!(frame.height, Val::Percent(100.0));
        assert_eq!(frame.flex_direction, FlexDirection::Column);
        let column = loadout_list_column_node();
        assert_eq!(column.min_height, Val::Px(0.0));
        assert_eq!(column.flex_direction, FlexDirection::Column);
        assert_eq!(column.height, Val::Percent(100.0));
        let body = loadout_picker_body_node();
        assert_eq!(body.min_height, Val::Px(0.0));
        assert_eq!(body.flex_shrink, 1.0);
        let scroll = loadout_scroll_node();
        assert_eq!(scroll.overflow, Overflow::scroll_y());
        assert_eq!(scroll.min_height, Val::Px(0.0));
        assert_eq!(scroll.flex_grow, 1.0);
        assert_eq!(scroll.flex_shrink, 1.0);
    }

    // ----- Milestone 19: profiles, replays, AI filter, map picker, camera setting -----

    /// A fresh, empty folder under the system temp dir (never inside the repo).
    fn scratch_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "poz2-lobby-{tag}-{}-{}",
            std::process::id(),
            nonce()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn set_local_army(state: &mut LobbyState, faction: Faction) {
        state.faction_picker_slot = Some(0);
        let index = Faction::all().iter().position(|f| *f == faction).unwrap() as u8;
        apply_button(state, LobbyButton::FactionPick(index));
        // The UI system reconciles every frame.
        reconcile_loadout(state);
        assert_eq!(local_faction(state), faction);
    }

    /// Three non-default commanders and two bulletins with the third slot cleared.
    fn custom_loadout(faction: Faction) -> FactionLoadout {
        let defaults = faction.default_retail_commanders();
        let picks: Vec<u32> = faction
            .commander_roster()
            .into_iter()
            .map(|row| row.server_id)
            .filter(|id| !defaults.contains(id))
            .rev()
            .take(3)
            .collect();
        assert_eq!(picks.len(), 3, "{faction:?} roster");
        let bulletins: Vec<u32> = faction
            .equippable_bulletins()
            .into_iter()
            .rev()
            .take(2)
            .map(|row| row.server_id)
            .collect();
        assert_eq!(bulletins.len(), 2, "{faction:?} bulletins");
        FactionLoadout {
            commanders: [picks[0], picks[1], picks[2]],
            bulletins: [Some(bulletins[0]), Some(bulletins[1]), None],
        }
    }

    fn equip(state: &mut LobbyState, loadout: FactionLoadout) {
        for (slot, id) in loadout.commanders.into_iter().enumerate() {
            equip_commander_slot(state, id, slot);
        }
        for (slot, id) in loadout.bulletins.into_iter().enumerate() {
            match id {
                Some(id) => equip_bulletin_slot(state, id, slot),
                None => {
                    state.local_retail_bulletins[slot] = None;
                    state.local_bulletins[slot] = None;
                }
            }
        }
        reconcile_loadout(state);
    }

    fn seat_loadout(state: &LobbyState) -> FactionLoadout {
        FactionLoadout {
            commanders: state.local_retail_commanders,
            bulletins: state.local_retail_bulletins,
        }
    }

    #[test]
    fn profile_path_honours_the_env_override_and_defaults_outside_the_repo() {
        let tmp = std::env::temp_dir().join("poz2-profile.json");
        assert_eq!(
            profile_path_from(Some(tmp.clone().into_os_string()), Some("/users/x/.local/share/poz2".into())),
            Some(tmp)
        );
        assert_eq!(
            profile_path_from(None, Some("/users/x/.local/share/poz2".into())),
            Some(PathBuf::from("/users/x/.local/share/poz2/profiles.json"))
        );
        assert_eq!(
            profile_path_from(Some("".into()), Some("/users/x/.local/share/poz2".into())),
            Some(PathBuf::from("/users/x/.local/share/poz2/profiles.json"))
        );
        assert_eq!(profile_path_from(None, None), None);
        assert_eq!(
            replays_dir_from(None, Some("/users/x/.local/share/poz2".into())),
            Some(PathBuf::from("/users/x/.local/share/poz2/replays"))
        );
        let dir = std::env::temp_dir().join("oc2-replays");
        assert_eq!(
            replays_dir_from(Some(dir.clone().into_os_string()), None),
            Some(dir)
        );
        // Test builds never touch the player's real files.
        assert_eq!(default_profile_path(), None);
        assert_eq!(default_replays_dir(), None);
        assert_eq!(PROFILE_PATH_ENV, "POZ2_PROFILE_PATH");
        assert_eq!(REPLAYS_DIR_ENV, "POZ2_REPLAYS_DIR");
    }

    #[test]
    fn every_army_loadout_saves_and_reloads_from_the_profile_file() {
        let dir = scratch_dir("profile");
        // The same resolver the client uses, with `POZ2_PROFILE_PATH` pointing at a
        // temp file. The process environment is not mutated, so parallel tests stay
        // isolated.
        let path = profile_path_from(
            Some(dir.join("profiles.json").into_os_string()),
            std::env::var_os("HOME"),
        )
        .unwrap();
        let mut state = LobbyState::new(Vec::new(), "maps/test.sgb", true);
        state.use_profile_file(Some(path.clone()));
        assert_eq!(state.profiles.active_profile, DEFAULT_PROFILE_NAME);

        let mut expected = BTreeMap::new();
        for faction in Faction::all() {
            set_local_army(&mut state, faction);
            let loadout = custom_loadout(faction);
            equip(&mut state, loadout);
            assert_eq!(seat_loadout(&state), loadout, "{faction:?} equipped");
            expected.insert(faction, loadout);
        }
        // Auto-saved on every change: the file already holds all five armies.
        let on_disk = UserProfileStore::load_from(&path);
        assert_eq!(on_disk.active_profile, DEFAULT_PROFILE_NAME);
        assert_eq!(on_disk.active().loadouts, expected);
        assert!(on_disk.camera_face_battlefield);
        let json: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        let keys: Vec<&str> = json["profiles"][0]["loadouts"]
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(keys, ["British", "Okw", "Soviet", "UsForces", "Wehrmacht"]);
        assert_eq!(json["version"], PROFILE_FILE_VERSION);

        // A new lobby (next start) loads the Soviet loadout at once, and switching army
        // puts that army's saved picks on the seat instead of the defaults.
        let mut fresh = LobbyState::new(Vec::new(), "maps/test.sgb", true);
        fresh.use_profile_file(Some(path.clone()));
        assert_eq!(seat_loadout(&fresh), expected[&Faction::Soviet]);
        for faction in Faction::all().into_iter().rev() {
            set_local_army(&mut fresh, faction);
            assert_eq!(
                seat_loadout(&fresh),
                expected[&faction],
                "{faction:?} reload"
            );
            assert_eq!(fresh.local_bulletins, [None, None, None]);
            let legacy_base = CommanderId::for_faction(faction);
            for (slot, id) in fresh.local_retail_commanders.iter().enumerate() {
                let want = RetailCommander::by_server_id(*id)
                    .and_then(|row| row.playable)
                    .unwrap_or(legacy_base[slot]);
                assert_eq!(fresh.local_commanders[slot], want);
            }
        }
        // The launch carries the saved picks.
        set_local_army(&mut fresh, Faction::Okw);
        edit_slot(&mut fresh, 1, SlotEdit::Faction(Faction::Soviet));
        launch_local_or_host(&mut fresh);
        let launch = fresh.pending_launch.take().expect("launch");
        assert_eq!(
            launch.local_retail_commanders,
            expected[&Faction::Okw].commanders
        );
        assert_eq!(
            launch.local_retail_bulletins,
            expected[&Faction::Okw].bulletins
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn damaged_or_foreign_profile_rows_fall_back_safely() {
        let mut store = UserProfileStore::default();
        let wehrmacht = Faction::Wehrmacht.default_retail_commanders()[0];
        let soviet_bulletin = Faction::Soviet.equippable_bulletins()[0].server_id;
        store.set_loadout(
            Faction::Soviet,
            FactionLoadout {
                // A Wehrmacht commander, an unknown id, and a repeat.
                commanders: [wehrmacht, 999_999_999, wehrmacht],
                bulletins: [
                    Some(soviet_bulletin),
                    Some(soviet_bulletin),
                    Some(999_999_999),
                ],
            },
        );
        let fixed = saved_loadout_for(&store, Faction::Soviet).unwrap();
        for id in fixed.commanders {
            assert_eq!(
                RetailCommander::by_server_id(id).map(|row| row.faction),
                Some(Faction::Soviet)
            );
        }
        let mut unique = fixed.commanders.to_vec();
        unique.dedup();
        unique.sort();
        unique.dedup();
        assert_eq!(unique.len(), 3);
        assert_eq!(fixed.bulletins, [Some(soviet_bulletin), None, None]);
        assert!(saved_loadout_for(&store, Faction::British).is_none());

        let dir = scratch_dir("damaged");
        let path = dir.join("profiles.json");
        std::fs::write(&path, b"{ not json").unwrap();
        assert_eq!(
            UserProfileStore::load_from(&path),
            UserProfileStore::default()
        );
        assert_eq!(
            UserProfileStore::load_from(&dir.join("missing.json")),
            UserProfileStore::default()
        );
        std::fs::write(
            &path,
            br#"{"active_profile":"Gone","profiles":[{"name":"  A  "},{"name":"A"}]}"#,
        )
        .unwrap();
        let store = UserProfileStore::load_from(&path);
        assert_eq!(store.profile_names(), ["A"]);
        assert_eq!(store.active_profile, "A");
        assert!(
            store.camera_face_battlefield,
            "missing field defaults to on"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn key_event(key_code: KeyCode, logical_key: Key) -> bevy::input::keyboard::KeyboardInput {
        bevy::input::keyboard::KeyboardInput {
            text: None,
            key_code,
            logical_key,
            state: bevy::input::ButtonState::Pressed,
            repeat: false,
            window: Entity::PLACEHOLDER,
        }
    }

    fn type_text(state: &mut LobbyState, text: &str) {
        for ch in text.chars() {
            let key = if ch == ' ' {
                Key::Space
            } else {
                Key::Character(ch.to_string().into())
            };
            type_text_edit(state, &key_event(KeyCode::KeyA, key));
        }
    }

    fn clear_text(state: &mut LobbyState) {
        while !state.text_buffer.is_empty() {
            type_text_edit(state, &key_event(KeyCode::Backspace, Key::Backspace));
        }
    }

    fn press_enter(state: &mut LobbyState) {
        type_text_edit(state, &key_event(KeyCode::Enter, Key::Enter));
    }

    #[test]
    fn named_profiles_keep_their_own_loadouts_and_the_camera_setting_persists() {
        let dir = scratch_dir("named");
        let path = dir.join("profiles.json");
        let mut state = LobbyState::new(Vec::new(), "maps/test.sgb", true);
        state.use_profile_file(Some(path.clone()));
        let default_soviet = seat_loadout(&state);

        // Save Profile As: the field opens with a suggestion, typing replaces it,
        // Enter saves every army's loadout under the new name and switches to it.
        apply_button(&mut state, LobbyButton::ProfileSaveAs);
        assert_eq!(state.text_edit, Some(TextEditTarget::ProfileName));
        assert_eq!(state.text_buffer, "Profile 2");
        clear_text(&mut state);
        type_text(&mut state, "Tournament");
        assert_eq!(
            role_text(&state, &[], LobbyTextRole::ProfileSaveAs).0,
            "Name: Tournament_  (Enter)"
        );
        press_enter(&mut state);
        assert!(state.text_edit.is_none());
        assert_eq!(state.profiles.active_profile, "Tournament");
        assert_eq!(state.profiles.profile_names(), ["Default", "Tournament"]);
        assert_eq!(seat_loadout(&state), default_soviet);

        // Change Soviet on the Tournament profile only.
        let tournament = custom_loadout(Faction::Soviet);
        equip(&mut state, tournament);
        assert_eq!(
            UserProfileStore::load_from(&path).loadout(Faction::Soviet),
            Some(&tournament)
        );

        // Cycling profiles swaps the seat between the two presets.
        apply_button(&mut state, LobbyButton::ProfileCycle);
        assert_eq!(state.profiles.active_profile, "Default");
        assert_eq!(seat_loadout(&state), default_soviet);
        assert!(
            role_text(&state, &[], LobbyTextRole::ProfileName)
                .0
                .contains("Default")
        );
        apply_button(&mut state, LobbyButton::ProfileCycle);
        assert_eq!(state.profiles.active_profile, "Tournament");
        assert_eq!(seat_loadout(&state), tournament);
        assert_eq!(
            role_text(&state, &[], LobbyTextRole::ProfileName).0,
            "Profile: Tournament  (2/2)  >"
        );

        // Escape (or another button) cancels a half-typed name.
        apply_button(&mut state, LobbyButton::ProfileSaveAs);
        type_text(&mut state, "x");
        apply_button(&mut state, LobbyButton::LoadoutTab(1));
        assert!(state.text_edit.is_none());
        assert_eq!(state.profiles.profile_names().len(), 2);

        // Camera preference: default on, switched off in the Options window, saved, reloaded.
        assert!(state.camera_face_battlefield());
        let mut options = GameOptions::default();
        options.toggle(OptionsRow::CameraFacing);
        assert_eq!(reconcile_camera_facing(&mut state, &mut options, false, true), (true, false));
        assert!(!state.camera_face_battlefield());
        let mut reopened = LobbyState::new(Vec::new(), "maps/test.sgb", true);
        reopened.use_profile_file(Some(path.clone()));
        assert!(!reopened.camera_face_battlefield());
        assert_eq!(reopened.profiles.active_profile, "Tournament");
        assert_eq!(seat_loadout(&reopened), tournament);
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn sample_replay(timestamp_unix: u64, map_name: &str) -> SavedReplay {
        SavedReplay {
            version: REPLAY_FORMAT_VERSION,
            name: String::new(),
            is_autosave: true,
            timestamp_unix,
            map_path: format!("data/scenarios/mp/{map_name}.sgb"),
            map_name: map_name.to_string(),
            setup: oc2rec::ReplaySetup {
                seed: 0xDEAD_BEEF_0000_0001,
                players: vec![
                    (0, Faction::Soviet),
                    (1, Faction::Wehrmacht),
                    (0, Faction::UsForces),
                    (1, Faction::Okw),
                ],
            },
            build: String::new(),
            player_names: Vec::new(),
            winner: None,
            local_player_id: 0,
            total_ticks: 8 * 754,
            commands: vec![
                (
                    3,
                    0,
                    SimCommand::Move {
                        squad_id: 7,
                        x: 12.5,
                        z: -40.25,
                        facing: Some(1.5),
                    },
                ),
                (9, 1, SimCommand::Stop { squad_id: 2 }),
                (9, 2, SimCommand::Retreat { squad_id: 11 }),
            ],
            player_loadouts: Vec::new(),
            rules: poz2_sim::MatchRules::default(),
            computer_players: Vec::new(),
        }
    }

    #[test]
    fn replay_player_loadouts_round_trip_and_default_when_missing() {
        let mut replay = sample_replay(1_700_000_100, "Kholodny Ferma");
        replay.player_loadouts = vec![
            (0, [Some(2_301), Some(2_302), None], [Some(41), None, Some(43)]),
            (1, [Some(4_100), None, None], [None, None, None]),
        ];
        let json = serde_json::to_string(&replay).unwrap();
        let back: SavedReplay = serde_json::from_str(&json).unwrap();
        assert_eq!(back.player_loadouts, replay.player_loadouts);
        assert_eq!(back.commands, replay.commands);

        // Written to disk and read back through the normal loader.
        let dir = scratch_dir("replay-loadouts");
        let path = save_autosave_replay_in(&dir, &replay).unwrap();
        assert_eq!(load_saved_replay(&path).unwrap().player_loadouts, replay.player_loadouts);

        // An `.oc2rec` from before Milestone 20 has no `player_loadouts` key.
        let mut old: serde_json::Value = serde_json::from_str(&json).unwrap();
        old.as_object_mut().unwrap().remove("player_loadouts");
        let old_json = serde_json::to_string(&old).unwrap();
        assert!(!old_json.contains("player_loadouts"));
        let legacy: SavedReplay = serde_json::from_str(&old_json).unwrap();
        assert!(legacy.player_loadouts.is_empty());
        assert_eq!(legacy.commands, replay.commands);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn replay_seek_requests_clamp_to_the_match() {
        let mut state = ReplayPlaybackState::default();
        state.start(sample_replay(1, "Seek"));
        assert_eq!(state.seek_request, None);
        let hz = u64::from(SIM_TICK_HZ);
        state.current_tick = 10 * hz;
        state.request_seek_by_secs(-15);
        assert_eq!(state.seek_request, Some(0), "clamped at the start");
        state.request_seek_by_secs(15);
        assert_eq!(state.seek_request, Some(15 * hz), "counts from the pending seek");
        state.request_seek_by_secs(-5);
        assert_eq!(state.seek_request, Some(10 * hz));
        state.request_seek_to(u64::MAX);
        assert_eq!(state.seek_request, Some(state.total_ticks), "clamped at the end");
        state.request_seek_by_secs(15);
        assert_eq!(state.seek_request, Some(state.total_ticks));
        state.request_seek_fraction(0.5);
        assert_eq!(state.seek_request, Some(state.total_ticks / 2));
        state.request_seek_fraction(f32::NAN);
        assert_eq!(state.seek_request, Some(0));
        state.request_seek_fraction(7.0);
        assert_eq!(state.seek_request, Some(state.total_ticks));
        state.start(sample_replay(1, "Seek"));
        assert_eq!(state.seek_request, None, "a new replay starts with no seek");
    }

    #[test]
    fn replay_save_and_load_round_trip() {
        let dir = scratch_dir("replay-rt");
        let replay = sample_replay(1_700_000_000, "Red Ball Express");
        let path = save_autosave_replay_in(&dir, &replay).unwrap();
        assert_eq!(
            path.file_name().unwrap().to_str().unwrap(),
            "autosave_1700000000.pz2rec"
        );
        assert!(path.starts_with(&dir));
        let loaded = load_saved_replay(&path).unwrap();
        assert_eq!(loaded.version, REPLAY_FORMAT_VERSION);
        assert!(loaded.is_autosave);
        assert_eq!(loaded.name, "Autosave - Red Ball Express");
        assert_eq!(loaded.timestamp_unix, replay.timestamp_unix);
        assert_eq!(loaded.map_path, replay.map_path);
        assert_eq!(loaded.map_name, replay.map_name);
        assert_eq!(loaded.setup.seed, replay.setup.seed);
        assert_eq!(loaded.setup.players, replay.setup.players);
        assert_eq!(loaded.local_player_id, 0);
        assert_eq!(loaded.total_ticks, replay.total_ticks);
        assert_eq!(loaded.commands, replay.commands);
        // Readable JSON with the documented field names.
        let json: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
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
        ] {
            assert!(json.get(key).is_some(), "{key}");
        }
        assert_eq!(json["setup"]["seed"], 0xDEAD_BEEF_0000_0001u64);
        // Saving the same replay twice is byte-identical (deterministic output).
        let again = save_autosave_replay_in(&dir, &replay).unwrap();
        assert_ne!(again, path);
        assert_eq!(
            std::fs::read(&again).unwrap(),
            std::fs::read(&path).unwrap()
        );

        let rows = list_saved_replays_in(&dir);
        assert_eq!(rows.len(), 2);
        let row = &rows[0];
        assert_eq!(row.duration_secs(), 754);
        assert_eq!(row.tag(), "[Auto]");
        let line = replay_line(row);
        assert!(line.starts_with("[Auto]  Red Ball Express"), "{line}");
        // The armies are on the details card beside the list.
        assert!(line.contains("|  2v2  |"), "{line}");
        assert!(line.contains("12:34"), "{line}");
        // Legacy `.oc2rec` replays from v0.85.0 and earlier are still listed and readable.
        let legacy_path = dir.join("legacy_match.oc2rec");
        std::fs::copy(&path, &legacy_path).unwrap();
        assert_eq!(load_saved_replay(&legacy_path).unwrap().commands, replay.commands);
        assert_eq!(list_saved_replays_in(&dir).len(), 3);
        let _ = std::fs::remove_file(&legacy_path);
        // A newer format is refused rather than misread.
        let mut future = loaded.clone();
        future.version = REPLAY_FORMAT_VERSION + 1;
        let future_path = dir.join("future.pz2rec");
        std::fs::write(&future_path, serde_json::to_vec(&future).unwrap()).unwrap();
        assert!(load_saved_replay(&future_path).is_err());
        assert_eq!(list_saved_replays_in(&dir).len(), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// M86: a replay cut short by a crash is listed, marked and plays up to the cut; no
    /// temporary file is left beside a saved one; a foreign file is refused.
    #[test]
    fn m86_a_damaged_replay_is_listed_and_plays_up_to_the_damage() {
        let dir = scratch_dir("replay-cut");
        let whole = save_autosave_replay_in(&dir, &sample_replay(1_700_000_000, "Red Ball Express")).unwrap();
        let names: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(names, ["autosave_1700000000.pz2rec"], "no temporary file is left behind");
        // Cut inside the last order: the orders of tick 9 are not all known, so 9 is the end.
        let text = String::from_utf8(std::fs::read(&whole).unwrap()).unwrap();
        let cut = text.find("Retreat").unwrap();
        let path = dir.join("cut.pz2rec");
        std::fs::write(&path, &text[..cut]).unwrap();
        std::fs::write(dir.join("noise.pz2rec"), b"{ not a replay").unwrap();

        let rows = list_saved_replays_in(&dir);
        assert_eq!(rows.len(), 2, "the noise is skipped");
        let row = rows.iter().find(|r| r.path == path).expect("the cut one is listed");
        assert_eq!((row.tag(), row.damaged, row.total_ticks), ("[Cut]", true, 9));
        assert_eq!(rows.iter().find(|r| r.path == whole).unwrap().tag(), "[Auto]");

        let back = load_saved_replay(&path).unwrap();
        assert_eq!((back.total_ticks, back.commands.len()), (9, 1));
        let (_, lost) = SavedReplay::read_or_recover(&path).unwrap();
        let note = replay_caution(&back, lost.as_ref(), "any").unwrap();
        assert!(note.contains("0:01 of 12:34"), "{note}");
        assert!(load_saved_replay(&dir.join("noise.pz2rec")).is_err());

        // Another build's recording is played, with a warning; one's own or an old file is not.
        let mut other = load_saved_replay(&whole).unwrap();
        assert_eq!(replay_caution(&other, None, "1.0+a"), None);
        other.build = "1.0+a".into();
        assert_eq!(replay_caution(&other, None, "1.0+a"), None);
        assert!(replay_caution(&other, None, "1.1+b").unwrap().contains("v1.0 (a)"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn twenty_autosaves_roll_over_but_renamed_replays_are_kept() {
        let dir = scratch_dir("replay-roll");
        // Three early autosaves; the oldest is renamed and so protected.
        let mut first = Vec::new();
        for ts in 1_000..1_003u64 {
            first.push(save_autosave_replay_in(&dir, &sample_replay(ts, "Nordwind")).unwrap());
        }
        let keeper = rename_saved_replay(&first[0], "Best Comeback").unwrap();
        assert_eq!(keeper, dir.join("Best_Comeback.pz2rec"));
        assert!(
            !first[0].exists(),
            "the autosave file moved to the custom name"
        );
        let kept = load_saved_replay(&keeper).unwrap();
        assert!(!kept.is_autosave);
        assert_eq!(kept.name, "Best Comeback");
        assert_eq!(kept.commands, sample_replay(1_000, "Nordwind").commands);

        // 25 more autosaves: 2 + 25 = 27, so the 7 oldest autosaves go.
        for ts in 2_000..2_025u64 {
            save_autosave_replay_in(&dir, &sample_replay(ts, "City 17")).unwrap();
        }
        let rows = list_saved_replays_in(&dir);
        let autos: Vec<u64> = rows
            .iter()
            .filter(|row| row.is_autosave)
            .map(|row| row.timestamp_unix)
            .collect();
        assert_eq!(autos.len(), MAX_AUTOSAVE_REPLAYS);
        assert_eq!(MAX_AUTOSAVE_REPLAYS, 20);
        // Newest first, and exactly the newest twenty.
        let want: Vec<u64> = (2_005..2_025u64).rev().collect();
        assert_eq!(autos, want);
        assert!(!first[1].exists() && !first[2].exists());
        // The renamed replay survived the roll-over.
        assert!(keeper.exists());
        let saved: Vec<&SavedReplayEntry> = rows.iter().filter(|row| !row.is_autosave).collect();
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].name, "Best Comeback");
        assert_eq!(saved[0].tag(), "[Saved]");
        assert_eq!(rows.last().unwrap().path, keeper, "oldest listed last");

        // Renaming to a taken name never overwrites; a blank name is refused.
        let other = rows[0].path.clone();
        let second = rename_saved_replay(&other, "Best Comeback").unwrap();
        assert_eq!(second, dir.join("Best_Comeback_2.pz2rec"));
        assert!(keeper.exists());
        assert!(rename_saved_replay(&second, "   ").is_err());
        // Renaming a saved replay to `autosave...` cannot sneak it into the autosave pool.
        let sneaky = rename_saved_replay(&second, "autosave 1").unwrap();
        assert!(
            sneaky
                .file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .starts_with("saved_")
        );
        assert!(!load_saved_replay(&sneaky).unwrap().is_autosave);

        // Many more autosaves still never delete the protected files.
        for ts in 3_000..3_030u64 {
            save_autosave_replay_in(&dir, &sample_replay(ts, "Steppes")).unwrap();
        }
        assert!(keeper.exists() && sneaky.exists());
        let rows = list_saved_replays_in(&dir);
        assert_eq!(rows.iter().filter(|r| r.is_autosave).count(), 20);
        assert_eq!(rows.iter().filter(|r| !r.is_autosave).count(), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn replays_modal_lists_watches_renames_and_deletes() {
        let dir = scratch_dir("replay-ui");
        for (ts, map) in [
            (10u64, "Langreskaya"),
            (30, "Whiteball Express"),
            (20, "Minsk Pocket"),
        ] {
            save_autosave_replay_in(&dir, &sample_replay(ts, map)).unwrap();
        }
        let mut state = LobbyState::new(Vec::new(), "maps/test.sgb", true);
        state.replays_dir = Some(dir.clone());
        assert!(!button_style(&state, &[], LobbyButton::ReplayRow(0)).2);
        apply_button(&mut state, LobbyButton::OpenReplays);
        assert!(state.replays_modal_open);
        assert!(!state.map_modal_open && !state.loadout_open);
        assert_eq!(state.replay_entries.len(), 3);
        assert_eq!(state.replay_selected, Some(0));
        // Newest first.
        let (first, _) = role_text(&state, &[], LobbyTextRole::ReplayLine(0));
        assert!(first.contains("Whiteball Express"), "{first}");
        assert!(button_style(&state, &[], LobbyButton::ReplayRow(2)).2);
        assert!(!button_style(&state, &[], LobbyButton::ReplayRow(3)).2);
        assert!(
            role_text(&state, &[], LobbyTextRole::ReplaysSummary)
                .0
                .starts_with("3 autosaves")
        );

        // Watch hands the replay to main.rs and closes the sheet.
        apply_button(&mut state, LobbyButton::ReplayRow(1));
        apply_button(&mut state, LobbyButton::ReplayWatch);
        let watching = state.pending_replay.take().expect("pending replay");
        assert_eq!(watching.map_name, "Minsk Pocket");
        assert_eq!(watching.commands.len(), 3);
        assert!(!state.replays_modal_open);

        // Rename through the keyboard.
        apply_button(&mut state, LobbyButton::OpenReplays);
        apply_button(&mut state, LobbyButton::ReplayRow(2));
        apply_button(&mut state, LobbyButton::ReplayRename);
        assert_eq!(state.text_edit, Some(TextEditTarget::ReplayName));
        // The field has the focus at once, with the old name selected: typing replaces it.
        assert!(role_text(&state, &[], LobbyTextRole::ReplayRenameText).0.contains("Langreskaya]"));
        type_text(&mut state, "First Win");
        assert!(
            role_text(&state, &[], LobbyTextRole::ReplayRenameText)
                .0
                .contains("First Win_")
        );
        press_enter(&mut state);
        assert!(state.text_edit.is_none());
        let renamed = selected_replay(&state).expect("renamed row stays highlighted");
        assert_eq!(renamed.name, "First Win");
        assert!(!renamed.is_autosave);
        assert!(replay_line(renamed).starts_with("[Saved]"));
        assert!(dir.join("First_Win.pz2rec").exists());

        // Backspace edits the old name instead.
        apply_button(&mut state, LobbyButton::ReplayRename);
        type_text_edit(&mut state, &key_event(KeyCode::Backspace, Key::Backspace));
        assert_eq!(state.text_buffer, "First Wi");
        type_text(&mut state, "n");
        assert_eq!(state.text_buffer, "First Win");
        // Escape cancels a rename before it closes the sheet.
        escape_stack::dismiss_escape(&mut state);
        assert!(state.text_edit.is_none() && state.replays_modal_open);
        escape_stack::dismiss_escape(&mut state);
        assert!(!state.replays_modal_open);

        // Delete removes the file and the row.
        apply_button(&mut state, LobbyButton::OpenReplays);
        let doomed = state.replay_entries[0].path.clone();
        apply_button(&mut state, LobbyButton::ReplayRow(0));
        apply_button(&mut state, LobbyButton::ReplayDelete);
        assert!(!doomed.exists());
        assert_eq!(state.replay_entries.len(), 2);
        let _ = std::fs::remove_dir_all(&dir);

        // The folder button makes the folder when no match was recorded yet, and leaves the
        // sheet without a button where there is no folder to show.
        assert!(!dir.exists());
        assert_eq!(replays_folder(&state).unwrap(), dir);
        assert!(dir.is_dir() && button_style(&state, &[], LobbyButton::ReplayFolder).2);
        let _ = std::fs::remove_dir_all(&dir);
        state.replays_dir = None;
        assert!(replays_folder(&state).is_err() && !button_style(&state, &[], LobbyButton::ReplayFolder).2);
    }

    /// No community player's name reaches the lobby: the list holds the curated generals only,
    /// and a seat saved with a player's opening gets the general who stands in for it.
    #[test]
    fn a_saved_replay_personality_becomes_a_general() {
        let mut state = LobbyState::new(Vec::new(), "maps/test.sgb", true);
        assert_eq!(state.archetype_catalog.len(), ai_personas::all_personas().count());
        for arch in &state.archetype_catalog {
            assert_eq!(ai_personas::by_id(&arch.id).unwrap().name, arch.player_name);
        }
        let ai_id = state.lobby.slots[1].player_id;
        let old = "some_handle__german__3";
        state.seat_archetypes.insert(ai_id, old.into());
        clear_incompatible_archetype(&mut state, 1);
        let general = ai_personas::from_legacy_id(old, Faction::Wehrmacht);
        assert_eq!(state.seat_archetypes.get(&ai_id).unwrap(), general.id);
        let (name, _) = role_text(&state, &[], LobbyTextRole::PlayerName(1));
        assert_eq!(name, format!("CPU - {}", general.name));

        // A general of another army, or one this build does not know, is dropped.
        for id in ["general:aef:patton", "general:german:nobody"] {
            state.seat_archetypes.insert(ai_id, id.into());
            clear_incompatible_archetype(&mut state, 1);
            assert!(!state.seat_archetypes.contains_key(&ai_id), "{id}");
        }
    }

    /// The official maps JD named, plus community / gimmick layouts, as the VFS lists them.
    fn rotation_catalog() -> Vec<MapCatalogEntry> {
        let rows = [
            (
                "data/scenarios/mp/(2-4)_langres/langres.sgb",
                "Langreskaya",
                2,
                false,
            ),
            (
                "data/scenarios/mp/2p_road_to_kharkov/2p_road_to_kharkov.sgb",
                "Road to Kharkov",
                2,
                false,
            ),
            (
                "data/scenarios/mp/2p_minsk_pocket_frontline/2p_minsk_pocket_frontline.sgb",
                "Minsk Pocket",
                2,
                false,
            ),
            (
                "data/scenarios/mp/vilshanka/vilshanka.sgb",
                "Vilshanka",
                2,
                false,
            ),
            (
                "data/scenarios/mp/community/testrangemap/testrangemap.sgb",
                "TestRangeMap",
                2,
                false,
            ),
            (
                "data/scenarios/mp/4p_road_to_kharkov/4p_road_to_kharkov.sgb",
                "Road to Kharkov",
                4,
                false,
            ),
            (
                "data/scenarios/mp/4p_road_to_kharkov/4p_road_to_kharkov_ai_battle.sgb",
                "Road to Kharkov",
                4,
                false,
            ),
            (
                "data/scenarios/mp/2p_road_to_ligneuville/2p_road_to_ligneuville.sgb",
                "Road to Ligneuville",
                4,
                true,
            ),
            (
                "data/scenarios/mp/4p_crossing_in_the_woods/4p_crossing_in_the_woods.sgb",
                "Crossing in the Woods",
                4,
                false,
            ),
            (
                "data/scenarios/mp/4p_semois/4p_semois.sgb",
                "Semoskiy",
                4,
                false,
            ),
            (
                "data/scenarios/mp/2p_don_river/donriveraibattle.sgb",
                "Don River",
                4,
                true,
            ),
            (
                "data/scenarios/mp/4p_hurtgen_forest/4p_hurtgen_forest_tree_test.sgb",
                "Hurtgen Tree Test",
                4,
                false,
            ),
            (
                "data/scenarios/mp/6p_port_of_hamburg/6p_port_of_hamburg.sgb",
                "Port of Hamburg",
                6,
                false,
            ),
            (
                "data/scenarios/mp/community/road to caen_3/road to caen_3.sgb",
                "Road To Caen 3",
                6,
                false,
            ),
            (
                "data/scenarios/mp/8p_redball_express/8p_redball_express.sgb",
                "Red Ball Express",
                8,
                false,
            ),
            (
                "data/scenarios/mp/community/8p_redball_express_remake_final/8p_redball_express_remake_final.sgb",
                "Red Ball Express",
                8,
                false,
            ),
            (
                "data/scenarios/mp/8p_whiteball_express/8p_whiteball_express.sgb",
                "Whiteball Express",
                8,
                true,
            ),
            (
                "data/scenarios/mp/8p_nordwind/8p_nordwind.sgb",
                "Nordwind",
                8,
                true,
            ),
            (
                "data/scenarios/mp/8p_city_17_spring_frontline_primary/8p_coh2_city_17_spring_frontline.sgb",
                "City 17",
                8,
                false,
            ),
            (
                "data/scenarios/mp/8p_thesteppes_frontline_primary/8p_coh2_thesteppes_frontline.sgb",
                "Steppes",
                8,
                false,
            ),
            (
                "data/scenarios/mp/6p_hill_331/6p_hill_331.sgb",
                "Hill 331",
                8,
                false,
            ),
            (
                "data/scenarios/mp/community/deathmatch/deathmatch.sgb",
                "(1v1 1v1 1v1 1v1) Archipelagos",
                8,
                false,
            ),
        ];
        rows.iter()
            .map(|(path, name, players, winter)| entry(path, name, *players, *winter))
            .collect()
    }

    fn shown_names(state: &LobbyState) -> Vec<String> {
        let maps = filtered_maps(state);
        (0..PAGE_SIZE as u8)
            .filter_map(|row| map_on_page(&maps, state.page, row))
            .map(|entry| entry.display_name.clone())
            .collect()
    }

    fn automatch_test_catalog() -> Vec<MapCatalogEntry> {
        vec![
            entry(
                "data/scenarios/mp/2p_crossing_in_the_woods/2p_crossing_in_the_woods.sgb",
                "Crossing in the Woods",
                2,
                false,
            ),
            entry(
                "data/scenarios/mp/2p_faymonville_approach/2p_faymonville_approach.sgb",
                "Faymonville Approach",
                2,
                true,
            ),
            entry(
                "data/scenarios/mp/4p_vaux_farmlands/4p_vaux_farmlands.sgb",
                "Vaux Farmlands",
                4,
                false,
            ),
            entry(
                "data/scenarios/mp/8p_la_gleize/8p_la_gleize.sgb",
                "La Gleize",
                8,
                false,
            ),
            // Played by eight, and ranked in the 3v3 pool as well.
            entry(
                "data/scenarios/mp/8p_whiteball_express/8p_whiteball_express.sgb",
                "Whiteball Express",
                8,
                true,
            ),
            // Official, but it left the ranked lineup.
            entry(
                "data/scenarios/mp/4p_semois/4p_semois.sgb",
                "Semois",
                4,
                false,
            ),
            entry(
                "data/scenarios/mp/8p_redball_express/8p_redball_express.sgb",
                "Red Ball Express",
                8,
                false,
            ),
        ]
    }

    #[test]
    fn automatch_toggle_shows_only_the_ranked_lineup_and_composes_with_size() {
        let catalog = automatch_test_catalog();
        let lineup: Vec<&str> = catalog
            .iter()
            .filter(|e| e.is_automatch())
            .map(|e| e.display_name.as_str())
            .collect();
        assert_eq!(
            lineup,
            [
                "Crossing in the Woods",
                "Faymonville Approach",
                "Vaux Farmlands",
                "La Gleize",
                "Whiteball Express",
                "Red Ball Express"
            ],
            "test catalog assumption: the lineup check in poz2-map"
        );
        let mut state = LobbyState::new(
            catalog,
            "data/scenarios/mp/8p_redball_express/8p_redball_express.sgb",
            true,
        );
        state.show_community_maps = true;
        assert!(!state.show_automatch_maps, "off by default");
        assert_eq!(filtered_maps(&state).len(), 7);
        assert_eq!(
            sanitize_display_name(&role_text(&state, &[], LobbyTextRole::AutomatchMaps).0),
            "Automatch (6)"
        );

        apply_button(&mut state, LobbyButton::ToggleAutomatchMaps);
        assert!(state.show_automatch_maps);
        assert_eq!(state.page, 0);
        let names: Vec<String> = filtered_maps(&state)
            .iter()
            .map(|e| e.display_name.clone())
            .collect();
        assert_eq!(
            names,
            [
                "Crossing in the Woods",
                "Faymonville Approach",
                "Vaux Farmlands",
                "La Gleize",
                "Whiteball Express",
                "Red Ball Express"
            ]
        );
        assert_eq!(
            sanitize_display_name(&role_text(&state, &[], LobbyTextRole::AutomatchMaps).0),
            "+ Automatch (6)"
        );
        assert!(map_count_line(&state, 6).starts_with("6 automatch maps"));

        // A size tab becomes that ranked queue while Automatch is on.
        apply_button(&mut state, LobbyButton::Players(2));
        let one_v_one: Vec<String> = filtered_maps(&state)
            .iter()
            .map(|e| e.display_name.clone())
            .collect();
        assert_eq!(one_v_one, ["Crossing in the Woods", "Faymonville Approach"]);
        assert_eq!(automatch_map_count(&state), 2);
        // 2v2 queue: Semois has room for four as well, but is not ranked.
        apply_button(&mut state, LobbyButton::Players(4));
        let two_v_two: Vec<String> = filtered_maps(&state)
            .iter()
            .map(|e| e.display_name.clone())
            .collect();
        assert_eq!(two_v_two, ["Vaux Farmlands"]);
        // Automatch + 4v4: La Gleize and the two Express maps.
        apply_button(&mut state, LobbyButton::Players(8));
        let four_v_four: Vec<String> = filtered_maps(&state)
            .iter()
            .map(|e| e.display_name.clone())
            .collect();
        assert_eq!(four_v_four, ["La Gleize", "Whiteball Express", "Red Ball Express"]);
        assert_eq!(
            sanitize_display_name(&role_text(&state, &[], LobbyTextRole::AutomatchMaps).0),
            "+ Automatch (3)"
        );
        apply_button(&mut state, LobbyButton::Players(6));
        // By ranked bracket, not player count.
        assert_eq!(filtered_maps(&state).len(), 1, "the eight-player Whiteball Express is in the 3v3 queue");
        assert_eq!(automatch_map_count(&state), 1);

        // Climate composes too.
        apply_button(&mut state, LobbyButton::Players(0));
        state.filter_winter = Some(true);
        assert_eq!(automatch_map_count(&state), 2);
        assert_eq!(filtered_maps(&state)[0].display_name, "Faymonville Approach");
        state.filter_winter = None;

        // Toggling off restores the whole list, and size tabs go back to player counts.
        apply_button(&mut state, LobbyButton::ToggleAutomatchMaps);
        assert!(!state.show_automatch_maps);
        assert_eq!(filtered_maps(&state).len(), 7);
        apply_button(&mut state, LobbyButton::Players(8));
        assert_eq!(filtered_maps(&state).len(), 3, "La Gleize and the two Express maps");
    }

    /// Most played first: the rotation, then the rest of the official maps, then the
    /// community's. A filter never drops the selected map, nor leaves the list on a page or a
    /// line that is gone.
    #[test]
    fn the_browser_lists_common_maps_first_and_a_filter_keeps_the_selection() {
        let mut catalog = vec![entry("data/scenarios/mp/community/arena/arena.sgb", "Arena", 2, true)];
        catalog.extend(automatch_test_catalog());
        let semois = "data/scenarios/mp/4p_semois/4p_semois.sgb";
        let mut state = LobbyState::new(catalog, semois, true);
        apply_button(&mut state, LobbyButton::OpenMap);
        let community = |state: &LobbyState| role_text(state, &[], LobbyTextRole::CommunityMaps).0;
        assert_eq!(community(&state), "Community (1)");
        apply_button(&mut state, LobbyButton::ToggleCommunityMaps);
        let names = shown_names(&state);
        assert_eq!(names[names.len() - 2..], ["Semois", "Arena"], "{names:?}");
        assert_eq!(names[0], "Crossing in the Woods", "each group keeps the catalog's order");
        assert!(role_text(&state, &filtered_maps(&state), LobbyTextRole::MapLine(7)).0.ends_with("Community"));
        assert_eq!(state.map_scroll_target, Some(4.0 * LIST_ROW_PITCH), "Semois is line 6: two lines over it show");

        // A filter that hides it: the list starts at the top, the match keeps its map.
        state.page = 9;
        apply_button(&mut state, LobbyButton::Players(2));
        assert_eq!((state.page, state.map_scroll_target), (0, Some(0.0)));
        assert_eq!((state.selected_map_path.as_str(), state.draft_map_path.as_str()), (semois, semois));
        assert!(!shown_names(&state).contains(&"Semois".to_string()));
        apply_button(&mut state, LobbyButton::Climate(1));
        assert_eq!(community(&state), "+ Community (0)", "the arena is a winter map");
        apply_button(&mut state, LobbyButton::Players(6));
        apply_button(&mut state, LobbyButton::ToggleAutomatchMaps);
        assert_eq!(filtered_maps(&state).len(), 0);
        assert!(role_text(&state, &[], LobbyTextRole::MapCount).0.starts_with("No map matches"));
        apply_button(&mut state, LobbyButton::Map(0));
        assert_eq!(state.selected_map_path, semois, "an empty list selects nothing");
        for button in [LobbyButton::ToggleAutomatchMaps, LobbyButton::Players(0), LobbyButton::Climate(0)] {
            apply_button(&mut state, button);
        }
        let row = shown_names(&state).iter().position(|n| n == "Semois").unwrap() as u8;
        let maps = filtered_maps(&state);
        assert_eq!(button_style(&state, &maps, LobbyButton::Map(row)).0, CRIMSON_BAR, "still the lit line");
    }

    #[test]
    fn automatch_and_4v4_list_red_ball_and_whiteball_express() {
        let mut catalog = automatch_test_catalog();
        catalog.push(entry(
            "data/scenarios/mp/8p_tundra/8p_tundra.sgb",
            "Tundra",
            8,
            false,
        ));
        let mut state = LobbyState::new(catalog, "", true);
        state.show_automatch_maps = true;
        state.filter_players = Some(8);
        let names: Vec<String> = filtered_maps(&state)
            .iter()
            .map(|e| e.display_name.clone())
            .collect();
        assert!(names.contains(&"Red Ball Express".to_string()), "{names:?}");
        assert!(names.contains(&"Whiteball Express".to_string()), "{names:?}");
        assert!(!names.contains(&"Tundra".to_string()), "not a queue map");
    }

    #[test]
    fn automatch_toggle_colours_follow_its_on_off_state() {
        // Toggle colours follow the on/off state like the Community toggle.
        let mut state = LobbyState::new(automatch_test_catalog(), "", true);
        let (off_bg, _, off_enabled) =
            button_style(&state, &[], LobbyButton::ToggleAutomatchMaps);
        apply_button(&mut state, LobbyButton::ToggleAutomatchMaps);
        let (on_bg, _, on_enabled) =
            button_style(&state, &[], LobbyButton::ToggleAutomatchMaps);
        assert!(off_enabled && on_enabled);
        assert_ne!(off_bg, on_bg);
    }

    #[test]
    fn map_picker_lists_the_official_rotation_without_gimmick_maps() {
        let mut state = LobbyState::new(
            rotation_catalog(),
            "data/scenarios/mp/8p_redball_express/8p_redball_express.sgb",
            true,
        );
        assert!(!state.show_community_maps);
        let names = shown_names(&state);
        for wanted in [
            "Red Ball Express",
            "Whiteball Express",
            "Nordwind",
            "Road to Kharkov",
            "Road to Ligneuville",
            "City 17",
            "Steppes",
            "Hill 331",
            "Langreskaya",
            "Crossing in the Woods",
            "Minsk Pocket",
            "Semoskiy",
            "Port of Hamburg",
            "Vilshanka",
        ] {
            assert!(
                names.iter().any(|n| n == wanted),
                "{wanted} missing: {names:?}"
            );
        }
        for unwanted in [
            "Archipelagos",
            "TestRangeMap",
            "Road To Caen 3",
            "Hurtgen Tree Test",
        ] {
            assert!(
                !names.iter().any(|n| n.contains(unwanted)),
                "{unwanted} shown: {names:?}"
            );
        }
        // One official Red Ball Express (the community remake is hidden), and the AI
        // battle copies are gone.
        assert_eq!(names.iter().filter(|n| *n == "Red Ball Express").count(), 1);
        assert_eq!(names.iter().filter(|n| *n == "Road to Kharkov").count(), 2);
        assert!(!names.iter().any(|n| n == "Don River"));
        assert_eq!(
            role_text(&state, &filtered_maps(&state), LobbyTextRole::MapCount).0,
            format!(
                "{} official maps  |  wheel or PgUp / PgDn scrolls",
                names.len()
            )
        );

        // Size tabs: All | 1v1 | 2v2 | 3v3 | 4v4.
        let tabs: Vec<String> = [0u8, 2, 4, 6, 8]
            .into_iter()
            .map(|n| sanitize_display_name(&filter_player_text(&state, n).0))
            .collect();
        assert_eq!(tabs, ["+ All", "1v1", "2v2", "3v3", "4v4"]);
        apply_button(&mut state, LobbyButton::Players(8));
        let four_v_four = shown_names(&state);
        assert_eq!(
            four_v_four,
            [
                "Red Ball Express",
                "Whiteball Express",
                "Nordwind",
                "City 17",
                "Steppes",
                "Hill 331"
            ]
        );
        apply_button(&mut state, LobbyButton::Players(6));
        assert_eq!(shown_names(&state), ["Port of Hamburg"]);
        apply_button(&mut state, LobbyButton::Players(4));
        assert!(shown_names(&state).contains(&"Road to Ligneuville".to_string()));
        apply_button(&mut state, LobbyButton::Players(2));
        // The maps of the automatch rotation stand over the other official ones.
        assert_eq!(
            shown_names(&state),
            [
                "Langreskaya",
                "Vilshanka",
                "Road to Kharkov",
                "Minsk Pocket"
            ]
        );
        apply_button(&mut state, LobbyButton::Players(0));

        // The Community toggle brings the extras back.
        apply_button(&mut state, LobbyButton::ToggleCommunityMaps);
        assert!(state.show_community_maps);
        let all = shown_names(&state);
        assert!(all.iter().any(|n| n.contains("Archipelagos")));
        assert_eq!(all.len(), rotation_catalog().len());
        apply_button(&mut state, LobbyButton::ToggleCommunityMaps);
        assert!(
            !filtered_maps(&state)
                .iter()
                .any(|e| e.display_name.contains("Archipelagos"))
        );
        assert!(!is_official_rotation_map(&entry(
            "data/scenarios/mp/community/deathmatch/deathmatch.sgb",
            "(1v1 1v1 1v1 1v1) Archipelagos",
            8,
            false
        )));

        // Every official map sits in one scrolling list: no pager, nothing cut off.
        assert!(PAGE_SIZE >= 167, "the retail catalog has 167 scenarios");
        let index = {
            let maps = filtered_maps(&state);
            assert_eq!(page_count(maps.len()), 1);
            assert!(!button_style(&state, &maps, LobbyButton::Next).2);
            assert!(!button_style(&state, &maps, LobbyButton::Prev).2);
            assert_eq!(role_text(&state, &maps, LobbyTextRole::Page).0, "");
            maps.iter()
                .position(|e| e.scenario_path == state.selected_map_path)
                .unwrap()
        };
        // Opening the browser scrolls the armed map into view.
        state.map_scroll_target = None;
        apply_button(&mut state, LobbyButton::OpenMap);
        assert_eq!(
            state.map_scroll_target,
            Some(index.saturating_sub(2) as f32 * LIST_ROW_PITCH)
        );
        apply_button(&mut state, LobbyButton::Players(8));
        assert_eq!(state.map_scroll_target, Some(0.0));
    }

    #[test]
    fn lobby_ui_system_accepts_the_mods_queries() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.init_resource::<ButtonInput<KeyCode>>();
        app.init_resource::<ButtonInput<MouseButton>>();
        app.add_message::<bevy::input::keyboard::KeyboardInput>();
        app.add_message::<MouseWheel>();
        app.insert_resource(LobbyState::new(Vec::new(), "maps/test.sgb", false));
        app.init_resource::<PlayerControlState>();
        app.init_resource::<Assets<Image>>();
        app.add_systems(Update, handle_lobby_ui_and_network);
        app.update();
    }
}

#[cfg(test)]
mod m25_options_tests {
    use super::*;

    fn temp_options(tag: &str) -> PathBuf {
        std::env::temp_dir()
            .join(format!("poz2-m25-options-{tag}-{}", std::process::id()))
            .join("options.json")
    }

    #[test]
    fn defaults_match_retail() {
        let o = GameOptions::default();
        assert!(o.unique_player_colors, "Show Player Color starts On");
        assert!(o.face_battlefield_camera, "the camera starts facing the battlefield");
        assert_eq!(o.value_text(OptionsRow::CameraFacing), "Face Battlefield");
        assert_eq!(o.hud_scale, HudScale::Auto);
        assert_eq!(o.mouse_scroll_speed, 1.0);
        assert_eq!(o.key_scroll_speed, 1.0);
        assert!(o.xp_kickers);
        assert!(o.resource_warnings);
        assert_eq!(o.master_volume, 0.38);
        assert!(!o.show_targeting_line, "the targeting line is asked for, never there by itself");
    }

    #[test]
    fn options_round_trip_through_json_file() {
        let path = temp_options("roundtrip");
        let saved = GameOptions {
            unique_player_colors: true,
            hud_scale: HudScale::P150,
            minimap_size: MinimapSize::Compact,
            minimap_icon_size: 1.4,
            graphics_quality: GraphicsQuality::UltraLow,
            shadow_level: Some(DetailLevel::Low),
            weather_level: Some(DetailLevel::High),
            effects_level: Some(DetailLevel::Medium),
            render_scale: 0.7,
            fps_cap: FpsCap::Fps60,
            mouse_scroll_speed: 1.7,
            key_scroll_speed: 0.6,
            xp_kickers: false,
            resource_warnings: false,
            master_volume: 0.4,
            music_volume: 0.0,
            voice_volume: 0.7,
            sfx_volume: 0.9,
            brightness_gamma: 1.15,
            color_contrast: 0.85,
            color_saturation: 1.3,
            hud_layout: HudLayout::Compact,
            face_battlefield_camera: false,
            extended_camera_zoom: true,
            competitive_camera: false,
            afk_ai_takeover_secs: 120,
            distinct_tactical_pings: true,
            auto_vault: true,
            show_targeting_line: true,
            ssao_enabled: !GameOptions::default().ssao_enabled,
            display_mode: DisplayMode::BorderlessFullscreen,
            allow_live_spectating: false,
            in_match_music: false,
            class_attack_stances: BTreeMap::from([
                (StanceUnitClass::Infantry, AttackStance::SmartCloseIn),
                (StanceUnitClass::TankDestroyer, AttackStance::NoFowChase),
            ]),
            ..GameOptions::default()
        };
        saved.save_to(&path).expect("save");
        let loaded = GameOptions::load_from(&path);
        assert_eq!(loaded, saved);
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn missing_corrupt_or_partial_files_fall_back_to_defaults() {
        let path = temp_options("corrupt");
        assert_eq!(GameOptions::load_from(&path), GameOptions::default());
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "{ not json").unwrap();
        assert_eq!(GameOptions::load_from(&path), GameOptions::default());
        // The volume a player saved stays theirs, whatever a fresh install starts with; a file
        // from before the newer options takes those as they come.
        for volume in [1.0, 0.0, 0.7] {
            std::fs::write(&path, format!(r#"{{"master_volume": {volume}}}"#)).unwrap();
            let old = GameOptions::load_from(&path);
            assert!((old.master_volume - volume).abs() < 1e-6, "{volume} became {}", old.master_volume);
            assert_eq!(GameOptions { master_volume: GameOptions::VOLUME_DEFAULT, ..old }, GameOptions::default());
        }
        // An older file without newer keys keeps the defaults for them.
        std::fs::write(&path, r#"{"unique_player_colors": true, "hud_scale": 9.0}"#).unwrap();
        let partial = GameOptions::load_from(&path);
        assert!(partial.unique_player_colors);
        assert_eq!(partial.hud_scale, HudScale::P175, "an old number becomes the nearest choice");
        assert_eq!(partial.minimap_size, MinimapSize::ExtraLarge);
        // The four sizes of older files, and nonsense, beside a volume that has to survive.
        for (old, want) in [
            (r#""Standard""#, MinimapSize::ExtraLarge),
            (r#""Large""#, MinimapSize::Compact),
            (r#""Compact""#, MinimapSize::Compact),
            (r#""ExtraLarge""#, MinimapSize::ExtraLarge),
            (r#""Enormous""#, MinimapSize::ExtraLarge),
            ("3", MinimapSize::ExtraLarge),
            ("null", MinimapSize::ExtraLarge),
        ] {
            std::fs::write(&path, format!(r#"{{"minimap_size": {old}, "master_volume": 0.25}}"#)).unwrap();
            let read = GameOptions::load_from(&path);
            assert_eq!((read.minimap_size, read.master_volume), (want, 0.25), "{old}");
        }
        // The size of the map's icons likewise, which older files do not have.
        assert_eq!(partial.minimap_icon_size, 1.0);
        for (saved, want) in [("1.3", 1.3), ("0", 0.7), ("-4", 0.7), ("50", 2.0), ("1e99", 1.0), (r#""big""#, 1.0), ("null", 1.0)] {
            std::fs::write(&path, format!(r#"{{"minimap_icon_size": {saved}, "master_volume": 0.25}}"#)).unwrap();
            let read = GameOptions::load_from(&path);
            assert_eq!((read.minimap_icon_size, read.master_volume), (want, 0.25), "{saved}");
        }
        assert_eq!((partial.graphics_quality, partial.fps_cap), (GraphicsQuality::High, FpsCap::Unlimited));
        assert_eq!((partial.shadow_level, partial.weather_level, partial.effects_level), (None, None, None));
        assert_eq!(partial.render_scale, 1.0);
        assert!(partial.xp_kickers);
        assert!(partial.class_attack_stances.is_empty());
        assert!(partial.face_battlefield_camera, "older files face the battlefield");
        assert_eq!((partial.music_volume, partial.voice_volume, partial.sfx_volume), (1.0, 1.0, 1.0));
        assert_eq!((partial.brightness_gamma, partial.color_contrast, partial.color_saturation), (1.0, 1.0, 1.0));
        assert_eq!(partial.hud_layout, HudLayout::Classic, "an update leaves the HUD where it was");
        // A hand-edited file cannot black out the picture or blow out the speakers.
        std::fs::write(
            &path,
            r#"{"music_volume": 7.0, "sfx_volume": -1.0, "brightness_gamma": 0.0, "color_contrast": 9.0, "color_saturation": 0.1}"#,
        )
        .unwrap();
        let wild = GameOptions::load_from(&path);
        assert_eq!((wild.music_volume, wild.voice_volume, wild.sfx_volume), (1.0, 1.0, 0.0));
        assert_eq!((wild.brightness_gamma, wild.color_contrast, wild.color_saturation), (0.8, 1.2, 0.7));
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    /// Ultra Low is new, and a build before it drops a whole file over a name it does not know:
    /// it must find its own lowest preset there. Files of those builds, and odd ones, must still
    /// be read here.
    #[test]
    fn older_builds_read_ultra_low_as_low_and_their_files_are_read_here() {
        /// What v0.98 takes the quality for.
        #[derive(Debug, PartialEq, Deserialize)]
        enum Old {
            Low,
            Medium,
            High,
        }
        #[derive(Deserialize)]
        struct OldFile {
            graphics_quality: Old,
            master_volume: f32,
        }
        let path = temp_options("ultra_low");
        for (quality, old) in GraphicsQuality::ALL.into_iter().zip([Old::Low, Old::Low, Old::Medium, Old::High]) {
            let mut mine = GameOptions { master_volume: 0.25, ..Default::default() };
            mine.set_graphics_quality(quality);
            mine.save_to(&path).unwrap();
            let theirs: OldFile = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
            assert_eq!((theirs.graphics_quality, theirs.master_volume), (old, 0.25), "{quality:?}");
            assert_eq!(GameOptions::load_from(&path), mine, "{quality:?}");
        }
        for (file, want) in [
            (r#""graphics_quality": "Low""#, GraphicsQuality::Low),
            (r#""graphics_quality": "Medium""#, GraphicsQuality::Medium),
            (r#""graphics_quality": "Medium", "ultra_low": true"#, GraphicsQuality::Medium),
            (r#""graphics_quality": "Low", "ultra_low": "yes""#, GraphicsQuality::Low),
            (r#""graphics_quality": "Extreme""#, GraphicsQuality::High),
            (r#""graphics_quality": 7"#, GraphicsQuality::High),
            (r#""ultra_low": true"#, GraphicsQuality::High),
        ] {
            std::fs::write(&path, format!(r#"{{{file}, "master_volume": 0.25}}"#)).unwrap();
            let read = GameOptions::load_from(&path);
            assert_eq!((read.graphics_quality, read.master_volume), (want, 0.25), "{file}");
        }
        for (file, scale, shadows, effects) in [
            (r#""render_scale": 0.6, "shadow_level": "Off""#, 0.6, Some(DetailLevel::Off), None),
            (r#""render_scale": 0.68, "shadow_level": "Huge""#, 0.7, None, None),
            (r#""render_scale": "half", "effects_level": "Off""#, 1.0, None, Some(DetailLevel::Low)),
            (r#""render_scale": -3, "effects_level": 2"#, 0.5, None, None),
        ] {
            std::fs::write(&path, format!(r#"{{{file}, "master_volume": 0.25}}"#)).unwrap();
            let read = GameOptions::load_from(&path);
            assert_eq!((read.render_scale, read.shadow_level, read.effects_level), (scale, shadows, effects), "{file}");
            assert_eq!(read.master_volume, 0.25, "{file}");
        }
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    /// The preset sets shadows, weather and smoke until the player does, and choosing a preset
    /// takes them back. There and back again is no change at all.
    #[test]
    fn shadows_weather_and_smoke_follow_the_preset_until_set_by_hand() {
        let shown = |o: &GameOptions| {
            [OptionsRow::Shadows, OptionsRow::WeatherEffects, OptionsRow::SmokeAndFx].map(|row| o.value_text(row))
        };
        let mut o = GameOptions::default();
        assert_eq!(shown(&o), ["High"; 3]);
        for (steps, want) in [(-1, ["Medium"; 3]), (-1, ["Off", "Low", "Low"]), (-1, ["Off", "Off", "Low"])] {
            o.nudge(OptionsRow::GraphicsQuality, steps);
            assert_eq!(shown(&o), want, "{:?}", o.graphics_quality);
        }
        let ultra = o.clone();
        o.nudge(OptionsRow::Shadows, 1);
        o.nudge(OptionsRow::WeatherEffects, 3);
        o.nudge(OptionsRow::SmokeAndFx, 1);
        assert_eq!(shown(&o), ["Low", "High", "Medium"]);
        assert_eq!(o.effects_quality(), GraphicsQuality::Medium);
        assert_eq!(o.graphics_quality, GraphicsQuality::UltraLow, "the preset is still the preset");
        o.nudge(OptionsRow::Shadows, -1);
        o.nudge(OptionsRow::WeatherEffects, -3);
        o.nudge(OptionsRow::SmokeAndFx, -5);
        assert_eq!(o, ultra);
        assert_eq!(o.effects_quality(), GraphicsQuality::UltraLow);
        o.nudge(OptionsRow::Shadows, 2);
        o.nudge(OptionsRow::RenderScale, -2);
        o.nudge(OptionsRow::GraphicsQuality, 3);
        assert_eq!(o, GameOptions { render_scale: 0.75, ..Default::default() }, "the scale belongs to the screen");
        assert_eq!(o.value_text(OptionsRow::RenderScale), "75%");
    }

    #[test]
    fn sliders_step_and_clamp_to_retail_ranges() {
        let mut o = GameOptions::default();
        for _ in 0..20 {
            o.nudge(OptionsRow::HudScale, 1);
            o.nudge(OptionsRow::MouseScrollSpeed, 1);
            o.nudge(OptionsRow::MasterVolume, 1);
            o.nudge(OptionsRow::KeyScrollSpeed, -1);
        }
        assert_eq!(o.hud_scale, HudScale::P175);
        assert_eq!(o.mouse_scroll_speed, 2.0);
        assert_eq!(o.master_volume, 1.0);
        assert_eq!(o.key_scroll_speed, 0.5);
        o.nudge(OptionsRow::HudScale, -1);
        assert_eq!(o.hud_scale, HudScale::P150);
        o.nudge(OptionsRow::UniquePlayerColors, 1);
        assert!(!o.unique_player_colors, "a toggle row flips on a step");
        assert_eq!(o.value_text(OptionsRow::UniquePlayerColors), "Off");
        assert_eq!(o.value_text(OptionsRow::HudScale), "150%");
        assert_eq!(o.value_text(OptionsRow::KeyScrollSpeed), "0.5x");
    }

    /// The bus volumes move 10% a click and the picture sliders 5%, each inside its range.
    #[test]
    fn volume_and_picture_sliders_step_evenly_and_stop_at_their_ends() {
        use OptionsRow::{Brightness, Contrast, MinimapIconSize, MusicVolume, Saturation, SfxVolume, VoiceVolume};
        for (row, step, low, high) in [
            (MusicVolume, "90%", "0%", "100%"),
            (VoiceVolume, "90%", "0%", "100%"),
            (SfxVolume, "90%", "0%", "100%"),
            (Brightness, "95%", "80%", "120%"),
            (Contrast, "95%", "80%", "120%"),
            (Saturation, "95%", "70%", "130%"),
            (MinimapIconSize, "90%", "70%", "200%"),
        ] {
            let mut o = GameOptions::default();
            assert_eq!(o.value_text(row), "100%", "{row:?}");
            o.nudge(row, -1);
            assert_eq!(o.value_text(row), step, "{row:?}");
            o.nudge(row, 1);
            assert_eq!(o, GameOptions::default(), "{row:?} there and back");
            for (steps, end) in [(-1, low), (1, high)] {
                (0..30).for_each(|_| o.nudge(row, steps));
                assert_eq!(o.value_text(row), end, "{row:?}");
            }
        }
    }

    #[test]
    fn options_path_honours_the_env_override() {
        assert_eq!(
            options_path_from(Some("/tmp/x/options.json".into()), Some("/users/p/.local/share/poz2".into())),
            Some(PathBuf::from("/tmp/x/options.json"))
        );
        assert_eq!(
            options_path_from(None, Some("/users/p/.local/share/poz2".into())),
            Some(PathBuf::from("/users/p/.local/share/poz2/options.json"))
        );
        assert_eq!(options_path_from(Some("".into()), None), None);
        assert_eq!(OPTIONS_PATH_ENV, "POZ2_OPTIONS_PATH");
    }

    #[test]
    fn every_row_has_a_retail_label() {
        for row in OptionsRow::ALL {
            assert!(!row.label().is_empty());
        }
        assert_eq!(OptionsRow::UniquePlayerColors.label(), "Show Player Color");
        assert!(OptionsRow::XpKickers.is_toggle());
        assert!(!OptionsRow::HudScale.is_toggle());
        assert!(OptionsRow::CameraFacing.is_toggle());
        assert!(OptionsRow::ALL.contains(&OptionsRow::CameraFacing));
        assert_eq!(OptionsRow::CameraFacing.label(), "Default Camera Facing");
    }

    /// The camera's facing is the player's, not the match's: it has its row in Options under
    /// Graphics, is kept in options.json, and the lobby has no button for it.
    #[test]
    fn camera_facing_lives_in_the_graphics_options_and_is_kept() {
        assert_eq!(OptionsRow::CameraFacing.tab(), OptionsTab::Gameplay);
        let dir = std::env::temp_dir().join(format!("poz2-camera-options-{}", std::process::id()));
        let path = dir.join("options.json");
        let mut options = GameOptions::default();
        options.toggle(OptionsRow::CameraFacing);
        options.save_to(&path).unwrap();
        assert!(!GameOptions::load_from(&path).face_battlefield_camera);
        let _ = std::fs::remove_dir_all(dir);
        assert!(MatchRuleField::ALL.iter().all(|rule| !rule.label().contains("Camera Fac")));
    }

    #[test]
    fn camera_facing_option_flips_between_battlefield_and_classic_north() {
        let mut o = GameOptions::default();
        o.toggle(OptionsRow::CameraFacing);
        assert!(!o.face_battlefield_camera);
        assert_eq!(o.value_text(OptionsRow::CameraFacing), "Classic (North)");
        o.nudge(OptionsRow::CameraFacing, 1);
        assert!(o.face_battlefield_camera);
    }

    #[test]
    fn camera_facing_option_stays_in_step_with_the_profile() {
        let mut state = LobbyState::new(Vec::new(), "maps/test.sgb", true);
        let mut o = GameOptions::default();
        // Startup: the lobby's saved profile wins over freshly loaded options.
        state.profiles.camera_face_battlefield = false;
        assert_eq!(reconcile_camera_facing(&mut state, &mut o, true, true), (false, true));
        assert!(!o.face_battlefield_camera);
        assert_eq!(reconcile_camera_facing(&mut state, &mut o, false, false), (false, false));
        // The Options row changed: the lobby follows.
        o.toggle(OptionsRow::CameraFacing);
        assert_eq!(reconcile_camera_facing(&mut state, &mut o, false, true), (true, false));
        assert!(state.camera_face_battlefield());
        // Another profile came in: the options follow.
        state.profiles.camera_face_battlefield = false;
        assert_eq!(reconcile_camera_facing(&mut state, &mut o, false, false), (false, true));
        assert!(!o.face_battlefield_camera);
    }

    #[test]
    fn lobby_hides_the_seed_and_rolls_a_fresh_one_per_launch() {
        let mut state = LobbyState::new(Vec::new(), "maps/test.sgb", true);
        assert!(!state.fixed_seed, "no seed is pinned by default");
        let before = state.lobby.seed;
        launch_local_or_host(&mut state);
        let rolled = state.pending_launch.as_ref().expect("launch").lobby.seed;
        assert_ne!(rolled, before, "a launch rolls a new seed silently");
        assert_eq!(state.lobby.seed, rolled, "the played seed is what replays record");
        // A deterministic seed (tools, tests) is kept.
        let mut fixed = LobbyState::new(Vec::new(), "maps/test.sgb", true);
        let seed = fixed.lobby.seed;
        nudge_seed(&mut fixed, 1);
        assert!(fixed.fixed_seed);
        launch_local_or_host(&mut fixed);
        assert_eq!(fixed.pending_launch.expect("launch").lobby.seed, seed + 1);
        // The rules panel has no seed text role left.
        for role in [LobbyTextRole::MapTitle, LobbyTextRole::Status, LobbyTextRole::Page] {
            assert!(!role_text(&state, &[], role).0.starts_with("Seed "));
        }
    }

    #[test]
    fn mods_modal_text_is_high_contrast_cream_and_gold() {
        let ivory = MODS_IVORY.to_srgba();
        assert!((ivory.red - 0.929).abs() < 0.002 && (ivory.blue - 0.839).abs() < 0.002, "#EDE6D6");
        let ink = INK.to_srgba();
        assert!(ivory.red + ivory.green + ivory.blue > 2.5 * (ink.red + ink.green + ink.blue));
        assert!(MODS_HEADER_GOLD.to_srgba().red > 0.95);
    }

    #[test]
    fn automatch_sits_on_the_lower_filter_bar_next_to_winter_and_community() {
        let buttons: Vec<LobbyButton> = MAP_BROWSER_LOWER_FILTERS.iter().map(|(b, _)| *b).collect();
        let winter = buttons.iter().position(|b| *b == LobbyButton::Climate(2)).unwrap();
        let community = buttons.iter().position(|b| *b == LobbyButton::ToggleCommunityMaps).unwrap();
        let automatch = buttons.iter().position(|b| *b == LobbyButton::ToggleAutomatchMaps).unwrap();
        assert!(winter < community && community < automatch);
        assert_eq!(automatch_bracket_for_players(8), Some(poz2_map::AutomatchBracket::FourVFour));
        assert_eq!(automatch_bracket_for_players(2), Some(poz2_map::AutomatchBracket::OneVOne));
        assert_eq!(automatch_bracket_for_players(5), None);
    }
}

#[cfg(test)]
mod m39_lane_b1_options_tests {
    use super::*;

    fn temp_options(tag: &str) -> PathBuf {
        std::env::temp_dir()
            .join(format!("poz2-m39-options-{tag}-{}", std::process::id()))
            .join("options.json")
    }

    /// BUG-105: Auto-Vault is a plain Off / On toggle, Off by default, kept in
    /// `options.json`; an older file without the key loads Off.
    #[test]
    fn m55_auto_vault_option_defaults_off_toggles_and_persists() {
        let o = GameOptions::default();
        assert!(!o.auto_vault, "JD: auto-vault is off by default");
        assert_eq!(o.value_text(OptionsRow::AutoVault), "Off");
        assert!(OptionsRow::ALL.contains(&OptionsRow::AutoVault));
        assert!(OptionsRow::AutoVault.is_toggle());
        assert_eq!(OptionsRow::AutoVault.label(), "Auto-Vault");
        let mut on = o.clone();
        on.toggle(OptionsRow::AutoVault);
        assert!(on.auto_vault);
        assert_eq!(on.value_text(OptionsRow::AutoVault), "On");
        on.nudge(OptionsRow::AutoVault, -1);
        assert!(!on.auto_vault, "< flips it back");
        on.nudge(OptionsRow::AutoVault, 1);

        let path = temp_options("m55_auto_vault");
        on.save_to(&path).expect("save");
        assert!(GameOptions::load_from(&path).auto_vault, "On survives a save");
        std::fs::write(&path, r#"{"hud_scale": 1.0, "distinct_tactical_pings": true}"#).unwrap();
        let old = GameOptions::load_from(&path);
        assert!(!old.auto_vault, "a pre-M55 options.json loads Auto-Vault Off");
        assert!(old.distinct_tactical_pings);
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn m39_defaults_are_standard_zoom_sixty_second_afk_and_classic_pings() {
        let o = GameOptions::default();
        assert!(!o.extended_camera_zoom);
        assert_eq!(o.afk_ai_takeover_secs, 60);
        assert!(!o.distinct_tactical_pings);
        assert_eq!(o.value_text(OptionsRow::ExtendedCameraZoom), "Standard");
        assert_eq!(o.value_text(OptionsRow::AfkAiTakeover), "60 s");
        assert_eq!(o.value_text(OptionsRow::DistinctTacticalPings), "Off (Classic)");
        assert_eq!(o.afk_takeover_timeout_secs(), Some(60.0));
    }

    #[test]
    fn m39_rows_are_listed_with_labels_and_kinds() {
        for row in [
            OptionsRow::ExtendedCameraZoom,
            OptionsRow::AfkAiTakeover,
            OptionsRow::DistinctTacticalPings,
        ] {
            assert!(OptionsRow::ALL.contains(&row), "{row:?} is on the modal");
        }
        // Each row once, and the rows of a tab together.
        let tabs: Vec<OptionsTab> = OptionsRow::ALL.iter().map(|row| row.tab()).collect();
        assert_eq!(tabs.chunk_by(|a, b| a == b).count(), 5, "{tabs:?}");
        let rows: std::collections::HashSet<_> = OptionsRow::ALL.into_iter().collect();
        assert_eq!(rows.len(), OptionsRow::ALL.len());
        assert_eq!(OptionsRow::ExtendedCameraZoom.label(), "Max Zoom Out");
        assert_eq!(OptionsRow::AfkAiTakeover.label(), "AFK AI Auto-Takeover");
        assert_eq!(OptionsRow::DistinctTacticalPings.label(), "Distinct Tactical Pings");
        assert!(OptionsRow::ExtendedCameraZoom.is_toggle());
        assert!(OptionsRow::DistinctTacticalPings.is_toggle());
        assert!(!OptionsRow::AfkAiTakeover.is_toggle(), "AFK steps with < and >");
    }

    #[test]
    fn toggles_flip_and_the_afk_time_steps_by_ten_seconds() {
        let mut o = GameOptions::default();
        o.toggle(OptionsRow::ExtendedCameraZoom);
        assert!(o.extended_camera_zoom);
        assert_eq!(o.value_text(OptionsRow::ExtendedCameraZoom), "Free Zoom");
        o.toggle(OptionsRow::ExtendedCameraZoom);
        assert_eq!((o.extended_camera_zoom, o.camera_zoom()), (false, CameraZoom::Competitive));
        o.toggle(OptionsRow::ExtendedCameraZoom);
        assert_eq!(o.camera_zoom(), CameraZoom::Standard);
        o.nudge(OptionsRow::DistinctTacticalPings, 1);
        assert!(o.distinct_tactical_pings);
        assert_eq!(o.value_text(OptionsRow::DistinctTacticalPings), "On (Typed)");

        o.nudge(OptionsRow::AfkAiTakeover, 1);
        assert_eq!((o.afk_ai_takeover_secs, o.value_text(OptionsRow::AfkAiTakeover).as_str()), (70, "70 s"));
        // Down to the shortest, and it stays there.
        for want in [60, 50, 40, 30, 20, 15, 15] {
            o.nudge(OptionsRow::AfkAiTakeover, -1);
            assert_eq!(o.afk_ai_takeover_secs, want);
        }
        o.afk_ai_takeover_secs = 0;
        o.nudge(OptionsRow::AfkAiTakeover, -1);
        assert_eq!(o.value_text(OptionsRow::AfkAiTakeover), "Off (5m Ranked)");
        assert_eq!(o.afk_takeover_timeout_secs(), None);
        assert_eq!(
            o.afk_takeover_timeout_secs_for_match(true),
            Some(GameOptions::AFK_AI_TAKEOVER_MAX_SECS as f32),
            "#154: Ranked enforces 5-minute AFK ceiling even when set to Off"
        );
        o.nudge(OptionsRow::AfkAiTakeover, 1);
        assert_eq!(o.afk_ai_takeover_secs, 15, "up from Off is the shortest");
        o.nudge(OptionsRow::AfkAiTakeover, 10_000);
        assert_eq!(o.afk_ai_takeover_secs, GameOptions::AFK_AI_TAKEOVER_MAX_SECS);
    }

    /// Both newer switches are on for a file that has never heard of them, and an older
    /// file's stance for all units becomes each kind's.
    #[test]
    fn an_older_file_keeps_its_stances_and_gets_the_newer_switches() {
        let path = temp_options("older_stance");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(
            &path,
            r#"{"attack_stance": "StandGround", "class_attack_stances": {"Tank": "Classic", "Infantry": "NoFowChase"}}"#,
        )
        .unwrap();
        let mut o = GameOptions::load_from(&path);
        assert!(o.allow_live_spectating && o.in_match_music);
        assert_eq!(o.attack_stance, AttackStance::Classic);
        let stance = |o: &GameOptions, class| o.value_text(OptionsRow::ClassAttackStance(class));
        assert_eq!(stance(&o, StanceUnitClass::Tank), "Classic");
        assert_eq!(stance(&o, StanceUnitClass::Infantry), "No fog chase");
        assert_eq!(stance(&o, StanceUnitClass::IndirectFire), "Stand ground");
        o.reset_stances();
        assert!(StanceUnitClass::ALL.iter().all(|c| stance(&o, *c) == "Classic"));
        for row in [OptionsRow::AllowLiveSpectating, OptionsRow::InMatchMusic] {
            assert_eq!(o.value_text(row), "On");
            o.toggle(row);
            assert_eq!(o.value_text(row), "Off");
        }
        o.save_to(&path).unwrap();
        assert_eq!(GameOptions::load_from(&path), o);
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    /// The battle log's two ways of showing: under UI, saved, and the popups for a file
    /// from before the option.
    #[test]
    fn the_battle_log_option_is_saved_and_older_files_keep_the_popups() {
        let row = OptionsRow::BattleLog;
        assert_eq!(row.tab(), OptionsTab::Ui);
        assert!(OptionsRow::ALL.contains(&row) && row.is_toggle());
        let path = temp_options("battle_log");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, r#"{"hud_scale": 1.0, "auto_second_map": true}"#).unwrap();
        let mut o = GameOptions::load_from(&path);
        assert!(o.auto_second_map, "the rest of the older file still counts");
        assert_eq!(o.value_text(row), "Popup List");
        o.toggle(row);
        assert_eq!(o.value_text(row), "Open Scrollable List");
        o.save_to(&path).unwrap();
        assert_eq!(GameOptions::load_from(&path), o);
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn m39_options_round_trip_and_odd_afk_values_are_kept() {
        let path = temp_options("roundtrip");
        let saved = GameOptions {
            extended_camera_zoom: true,
            afk_ai_takeover_secs: 120,
            distinct_tactical_pings: true,
            ..GameOptions::default()
        };
        saved.save_to(&path).expect("save");
        assert_eq!(GameOptions::load_from(&path), saved);
        std::fs::write(&path, r#"{"afk_ai_takeover_secs": 100}"#).unwrap();
        let odd = GameOptions::load_from(&path);
        assert_eq!(odd.afk_ai_takeover_secs, 100, "any time in reach is kept");
        for (saved, read) in [(3600, 300), (5, 15), (0, 0)] {
            std::fs::write(&path, format!(r#"{{"afk_ai_takeover_secs": {saved}}}"#)).unwrap();
            assert_eq!(GameOptions::load_from(&path).afk_ai_takeover_secs, read, "an older file's {saved}");
        }
        assert!(!odd.extended_camera_zoom, "missing keys keep their defaults");
        // An older options.json without the M39 keys loads the M39 defaults.
        std::fs::write(&path, r#"{"hud_scale": 1.0}"#).unwrap();
        let old = GameOptions::load_from(&path);
        assert_eq!(old.afk_ai_takeover_secs, 60);
        assert!(!old.distinct_tactical_pings);
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn an_afk_time_is_a_quarter_minute_to_five_minutes() {
        for (typed, kept) in [(0, 0), (1, 15), (14, 15), (15, 15), (16, 16), (90, 90), (300, 300), (99_999, 300)] {
            assert_eq!(GameOptions::clamp_afk_secs(typed), kept, "{typed}");
        }
        // Even an unclamped struct never times out sooner, or later.
        for (raw, used) in [(3, 15.0), (3600, 300.0)] {
            let raw = GameOptions { afk_ai_takeover_secs: raw, ..GameOptions::default() };
            assert_eq!(raw.afk_takeover_timeout_secs(), Some(used));
        }
    }
}

#[cfg(test)]
mod m41_lobby_tests {
    use crate::ui_button::Interaction;
    use super::*;
    use poz2_map::{CoverGrid, Heightfield, MapPoint, ScenarioInfo, ScenarioMap};
    use poz2_net::{DraftMode, DraftPhase, TeamSize};
    use poz2_sim::{MatchRules, ResourceRate, StartingPositions, VictoryMode};

    fn entry(path: &str, max_players: u32) -> MapCatalogEntry {
        MapCatalogEntry {
            scenario_path: path.to_string(),
            display_name: scenario_stem(path),
            max_players,
            is_winter: false,
            lobby_visible: true,
            vp_count: 3,
            fuel_count: 2,
            mun_count: 2,
            minimap_path: None,
        }
    }

    /// A 1v1 lobby whose catalog holds every ranked 2v2 map.
    fn lobby_with_pool() -> LobbyState {
        let mut catalog = vec![entry("data/scenarios/mp/2p_start/start.sgb", 2)];
        for stem in poz2_net::ranked_map_pool(TeamSize::TwoVTwo) {
            catalog.push(entry(&format!("data/scenarios/mp/4p_{stem}/{stem}.sgb"), 4));
        }
        LobbyState::new(catalog, "data/scenarios/mp/2p_start/start.sgb", true)
    }

    fn local_id(state: &LobbyState) -> PlayerId {
        state.lobby.slots[local_slot_index(state)].player_id
    }

    #[test]
    fn m41_match_rules_cycle_through_the_lobby_choices_and_summarize() {
        let mut state = LobbyState::new(Vec::new(), "x.sgb", true);
        assert_eq!(state.active_match_rules(), MatchRules::lobby_default());
        let text = |s: &LobbyState, f| s.m41_text(M41LobbyText::RuleValue(f));
        let want = [
            (MatchRuleField::VictoryMode, "500 VP"),
            (MatchRuleField::Resources, "Standard"),
            (MatchRuleField::StartPositions, "Team Pick"),
            (MatchRuleField::ResourceTransfers, "Off"),
            (MatchRuleField::TransferTax, "15%"),
            (MatchRuleField::UnitTransfers, "Off"),
        ];
        for (field, value) in want {
            assert_eq!(text(&state, field), value, "{field:?}");
        }
        for value in ["1000 VP", "Annihilation", "250 VP", "500 VP"] {
            assert!(state.cycle_match_rule(MatchRuleField::VictoryMode));
            assert_eq!(text(&state, MatchRuleField::VictoryMode), value);
        }
        state.cycle_match_rule(MatchRuleField::Resources);
        // Team Pick -> Standard -> Random.
        state.cycle_match_rule(MatchRuleField::StartPositions);
        state.cycle_match_rule(MatchRuleField::StartPositions);
        state.cycle_match_rule(MatchRuleField::ResourceTransfers);
        state.cycle_match_rule(MatchRuleField::UnitTransfers);
        // Milestone 47d: the presets run up to 50%.
        for value in ["20%", "30%", "40%", "50%", "0%", "10%"] {
            state.cycle_match_rule(MatchRuleField::TransferTax);
            assert_eq!(text(&state, MatchRuleField::TransferTax), value);
        }
        let rules = state.active_match_rules();
        assert_eq!(rules.resource_rate, ResourceRate::High);
        assert_eq!(rules.starting_positions, StartingPositions::Random);
        assert!(rules.allow_resource_transfer && rules.allow_unit_transfer);
        assert_eq!(rules.resource_transfer_tax_pct, 10);
        assert_eq!(text(&state, MatchRuleField::Resources), "High (1.5x)");
        assert_eq!(
            state.match_rules_summary(),
            "500 VP | High (1.5x) Resources | Random Starts | Resource Transfers (10% tax) | Unit Transfers"
        );
        assert_eq!(state.m41_text(M41LobbyText::RulesSummary), state.match_rules_summary());
        assert!(state.m41_button_on(M41LobbyButton::Rule(MatchRuleField::ResourceTransfers)));
        assert!(state.set_match_rules(MatchRules {
            victory_mode: VictoryMode::Annihilation,
            resource_transfer_tax_pct: 99,
            ..MatchRules::default()
        }));
        assert_eq!(state.active_match_rules().resource_transfer_tax_pct, 50, "sanitized");
    }

    #[test]
    fn m41_match_rules_persist_with_the_profile_and_old_files_load_defaults() {
        let dir = std::env::temp_dir().join(format!("oc2-m41-rules-{}", nonce()));
        let path = dir.join("profiles.json");
        let mut store = UserProfileStore::default();
        store.match_rules = MatchRules {
            victory_mode: VictoryMode::VictoryPoints(1000),
            allow_unit_transfer: true,
            resource_transfer_tax_pct: 20,
            ..MatchRules::default()
        };
        store.save_to(&path).expect("save");
        assert_eq!(UserProfileStore::load_from(&path).match_rules, store.match_rules);
        std::fs::write(&path, r#"{"active_profile":"Default","profiles":[{"name":"Default"}]}"#).unwrap();
        assert_eq!(UserProfileStore::load_from(&path).match_rules, MatchRules::lobby_default());
        // Issue #63: a version 1 file moves to Team Pick once and keeps every other rule; its
        // Random starts stay, and so does Standard once a version 2 file says so.
        let load = |json: &str| {
            std::fs::write(&path, json).unwrap();
            UserProfileStore::load_from(&path)
        };
        let old = load(r#"{"version":1,"match_rules":{"allow_unit_transfer":true}}"#);
        assert_eq!(old.version, PROFILE_FILE_VERSION);
        assert!(old.match_rules.team_start_pick && old.match_rules.allow_unit_transfer);
        let random = load(r#"{"version":1,"match_rules":{"starting_positions":"Random"}}"#);
        assert_eq!(random.match_rules.starting_positions, StartingPositions::Random);
        assert!(!random.match_rules.team_start_pick, "a hand-picked choice stays");
        let mut classic = old.clone();
        classic.match_rules.team_start_pick = false;
        classic.save_to(&path).expect("save");
        assert!(!UserProfileStore::load_from(&path).match_rules.team_start_pick, "the choice sticks");
        std::fs::write(
            &path,
            r#"{"profiles":[{"name":"Default"}],"match_rules":{"resource_transfer_tax_pct":90}}"#,
        )
        .unwrap();
        assert_eq!(UserProfileStore::load_from(&path).match_rules.resource_transfer_tax_pct, 50);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn m41_roll_until_ready_fills_cpus_rerolls_vetoes_and_seats_the_drafted_teams() {
        let mut state = lobby_with_pool();
        let me = local_id(&state);
        state.apply_m41_button(M41LobbyButton::OpenDraft);
        assert!(state.ranked.open);
        assert_eq!(state.m41_text(M41LobbyText::DraftRoll), "Roll");
        state.apply_m41_button(M41LobbyButton::DraftRoll);
        let d = state.ranked.draft.clone().expect("draft rolled");
        assert_eq!(d.mode, DraftMode::RollUntilReady);
        assert_eq!(d.players.len(), 4, "the 1v1 lobby is filled with CPUs");
        assert_eq!(state.ranked.cpu_seats.len(), 3);
        assert_eq!(d.ready.len(), 3, "CPUs are ready, the local player is not");
        assert!(!d.ready.contains(&me));
        assert_eq!(state.m41_text(M41LobbyText::DraftRoll), "Re-Roll");
        assert_eq!(state.m41_text(M41LobbyText::DraftReady), "Ready [ ]");

        state.apply_m41_button(M41LobbyButton::DraftRoll);
        let d2 = state.ranked.draft.clone().unwrap();
        assert_eq!(d2.rolls, d.rolls + 1, "a re-roll, not a new draft");

        let pool = poz2_net::ranked_map_pool(TeamSize::TwoVTwo);
        let target = (0..pool.len()).find(|i| d2.map.as_deref() != Some(pool[*i].as_str())).unwrap();
        state.apply_m41_button(M41LobbyButton::DraftMap(target as u8));
        let d3 = state.ranked.draft.clone().unwrap();
        assert!(d3.vetoes.get(&me).is_some_and(|v| v.contains(&pool[target])));
        assert!(state.m41_text(M41LobbyText::DraftMap(target as u8)).ends_with("(vetoed)"));

        state.apply_m41_button(M41LobbyButton::DraftReady);
        let done = state.ranked.draft.clone().unwrap();
        assert_eq!(done.phase, DraftPhase::Complete);
        assert!(state.ranked.outcome_applied);
        let outcome = done.outcome().unwrap();
        assert_eq!(scenario_stem(&state.selected_map_path), outcome.map, "the drafted map is selected");
        let sides = [team_sides::team_side(&state.lobby, 0), team_sides::team_side(&state.lobby, 1)];
        assert!(sides[0] != sides[1] && !sides.contains(&TeamSide::Mixed), "{sides:?}");
        for (i, slot) in state.lobby.slots.iter().enumerate() {
            let team = (i % 2) as u8;
            assert_eq!(slot.team, team, "seat {i}");
            let allied = Faction::from_code(&slot.faction_code).is_some_and(|f| f.is_allies());
            assert_eq!(allied, sides[usize::from(team)] == TeamSide::Allies, "seat {i}: {}", slot.faction_code);
            assert!(outcome.teams[usize::from(team)].contains(&slot.player_id));
        }
        assert!(state.lobby.slots.iter().any(|s| s.player_id == me && matches!(s.controller, SlotController::Human { .. })));
        assert!(state.m41_text(M41LobbyText::DraftStatus).contains("Draft complete"));
    }

    #[test]
    fn m41_captains_draft_picks_strikes_maps_and_readies_with_cpu_captains() {
        let mut state = lobby_with_pool();
        state.apply_m41_button(M41LobbyButton::DraftMode);
        assert_eq!(state.m41_text(M41LobbyText::DraftMode), "Mode: Captains Draft");
        state.apply_m41_button(M41LobbyButton::DraftRoll);
        assert_eq!(state.ranked.draft.as_ref().unwrap().phase, DraftPhase::Picking);
        assert!(state.m41_button_shown(M41LobbyButton::DraftUnpicked(0)));
        assert!(state.m41_text(M41LobbyText::DraftUnpicked(0)).starts_with("Pick "));
        let mut guard = 0;
        while state.ranked.draft.as_ref().unwrap().phase == DraftPhase::Picking {
            state.apply_m41_button(M41LobbyButton::DraftUnpicked(0));
            guard += 1;
            assert!(guard < 10, "picking stalled: {}", state.ranked.status);
        }
        let pool = poz2_net::ranked_map_pool(TeamSize::TwoVTwo);
        while state.ranked.draft.as_ref().unwrap().phase == DraftPhase::MapVeto {
            let next = state.ranked.draft.as_ref().unwrap().pool[0].clone();
            let i = pool.iter().position(|m| *m == next).unwrap();
            state.apply_m41_button(M41LobbyButton::DraftMap(i as u8));
            guard += 1;
            assert!(guard < 40, "striking stalled: {}", state.ranked.status);
        }
        assert_eq!(state.ranked.draft.as_ref().unwrap().phase, DraftPhase::Ready);
        state.apply_m41_button(M41LobbyButton::DraftReady);
        assert!(state.ranked.draft.as_ref().unwrap().is_complete());
        assert!(state.ranked.outcome_applied);
        let active = state.lobby.slots.iter().filter(|s| !matches!(s.controller, SlotController::Empty)).count();
        assert_eq!(active, 4);
    }

    #[test]
    fn m41_seat_clicks_swap_players_across_teams() {
        let mut state = lobby_with_pool();
        state.draft_roll();
        let before = state.ranked.draft.as_ref().unwrap().teams.clone();
        state.apply_m41_button(M41LobbyButton::DraftSeat { team: 0, row: 0 });
        assert!(state.m41_button_on(M41LobbyButton::DraftSeat { team: 0, row: 0 }));
        assert!(state.m41_text(M41LobbyText::DraftSeat { team: 0, row: 0 }).starts_with("> "));
        state.apply_m41_button(M41LobbyButton::DraftSeat { team: 1, row: 1 });
        let after = &state.ranked.draft.as_ref().unwrap().teams;
        assert!(after[0].contains(&before[1][1]) && after[1].contains(&before[0][0]), "{after:?}");
        assert_eq!(state.ranked.swap_first, None);
        assert!(!state.m41_button_shown(M41LobbyButton::DraftSeat { team: 0, row: 2 }), "2v2 has two rows");
    }

    #[test]
    fn m41_spectator_is_left_out_of_the_draft() {
        let mut state = lobby_with_pool();
        let me = local_id(&state);
        state.apply_m41_button(M41LobbyButton::DraftSpectator);
        assert_eq!(state.m41_text(M41LobbyText::DraftSpectator), "Spectator: On");
        state.draft_roll();
        let d = state.ranked.draft.as_ref().unwrap();
        assert!(d.players.iter().all(|p| p.player_id != me));
        assert_eq!(d.players.len(), 4);
        // Every drafted seat is a ready CPU: the draft completes with the spectator off the field.
        assert!(d.is_complete());
        assert!(state.lobby.slots.iter().all(|s| !matches!(s.controller, SlotController::Human { .. })));
    }

    /// The server an official build was made for fills an empty box, and nothing else.
    #[test]
    fn the_builds_server_fills_only_an_empty_address() {
        use crate::startup::ServerAddrSource;
        let build = Some("play.example.org");
        let mut state = LobbyState::new(Vec::new(), "x.sgb", true);
        assert_eq!(state.prefill_server_addr_from(None, None, build), Some(ServerAddrSource::Build));
        assert_eq!(state.ranked.server_addr, "play.example.org:7777");
        assert!(state.request_server_connect());
        assert_eq!(state.profiles.server_addr, None, "a later build may name another server");

        state.ranked.server_addr = "my-own.example:7000".into();
        state.fill_empty_server_addr();
        assert_eq!(state.ranked.server_addr, "my-own.example:7000");
        assert!(state.request_server_connect());
        let mut next = LobbyState::new(Vec::new(), "x.sgb", true);
        next.profiles = state.profiles.clone();
        assert_eq!(next.prefill_server_addr_from(None, None, build), Some(ServerAddrSource::SavedProfile));
        assert_eq!(next.ranked.server_addr, "my-own.example:7000");

        next.ranked.server_addr.clear();
        next.ranked.editing_server_addr = true;
        next.fill_empty_server_addr();
        assert_eq!(next.ranked.server_addr, "", "the player is typing");
        next.ranked.editing_server_addr = false;
        next.fill_empty_server_addr();
        assert_eq!(next.ranked.server_addr, "play.example.org:7777");
        assert_eq!(next.prefill_server_addr_from(None, Some("friends.example"), build), Some(ServerAddrSource::SavedProfile));
        assert_eq!(next.ranked.friend_server.as_deref(), Some("friends.example:7777"));
    }

    #[test]
    fn m54_server_json_prefills_the_address_and_connect_joins_it() {
        use crate::startup::ServerAddrSource;
        // No server.json, no --server: the server this build came with.
        let mut state = LobbyState::new(Vec::new(), "x.sgb", true);
        assert_eq!(state.prefill_server_addr(None, None), Some(ServerAddrSource::Build));
        assert_eq!(Some(state.ranked.server_addr.as_str()), poz2_net::default_server_addr());
        // A build that came with none keeps the local default.
        let mut state = LobbyState::new(Vec::new(), "x.sgb", true);
        assert_eq!(state.prefill_server_addr_from(None, None, None), None);
        assert_eq!(state.ranked.server_addr, DEFAULT_SERVER_ADDR);
        // server.json fills the field.
        let mut state = LobbyState::new(Vec::new(), "x.sgb", true);
        assert_eq!(state.prefill_server_addr(None, Some("friends.example:7777")), Some(ServerAddrSource::ServerJson));
        assert_eq!(state.ranked.server_addr, "friends.example:7777");
        assert!(state.status_text.contains("friends.example:7777"));
        // One click in Custom Matches: the connect request is queued.
        state.apply_m41_button(M41LobbyButton::ServerConnect);
        let req = state.take_server_session_request().expect("quick connect request");
        assert_eq!(req.addr, "friends.example:7777");
        assert!(!req.self_host);
        assert_eq!(state.profiles.server_addr, None, "server.json's own address is not saved over it");
        // Connecting somewhere else is remembered and beats server.json next start...
        state.ranked.server_addr = "lan-host.example:7000".into();
        assert!(state.request_server_connect());
        assert_eq!(state.profiles.server_addr.as_deref(), Some("lan-host.example:7000"));
        let saved = state.profiles.clone();
        let mut next = LobbyState::new(Vec::new(), "x.sgb", true);
        next.profiles = saved;
        assert_eq!(next.prefill_server_addr(None, Some("friends.example:7777")), Some(ServerAddrSource::SavedProfile));
        assert_eq!(next.ranked.server_addr, "lan-host.example:7000");
        assert_eq!(next.ranked.friend_server.as_deref(), Some("friends.example:7777"));
        // ...an explicit --server beats both...
        let mut cli = LobbyState::new(Vec::new(), "x.sgb", true);
        cli.profiles = next.profiles.clone();
        assert_eq!(cli.prefill_server_addr(Some("cli.example"), Some("friends.example:7777")), Some(ServerAddrSource::CommandLine));
        assert_eq!(cli.ranked.server_addr, "cli.example:7777");
        // ...and connecting to server.json's address again forgets the saved one.
        next.ranked.server_addr = "friends.example:7777".into();
        assert!(next.request_server_connect());
        assert_eq!(next.profiles.server_addr, None);
    }

    #[test]
    fn m54_profiles_json_keeps_the_located_coh2_dir_and_server_addr() {
        let mut store = UserProfileStore::default();
        // Older files have neither key and still load; absent keys are not written.
        let json = serde_json::to_string(&store).unwrap();
        assert!(!json.contains("coh2_dir") && !json.contains("server_addr"));
        store.coh2_dir = Some(r"D:\SteamLibrary\steamapps\common\Company of Heroes 2".into());
        store.server_addr = Some("host.example:7777".into());
        let back: UserProfileStore = serde_json::from_str(&serde_json::to_string(&store).unwrap()).unwrap();
        assert_eq!(back.coh2_dir, store.coh2_dir);
        assert_eq!(back.server_addr, store.server_addr);
        // The setup screen's poz2_vfs writer and the lobby agree on the key.
        let dir = std::env::temp_dir().join(format!("poz2-m54-profile-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("profiles.json");
        store.save_to(&path).unwrap();
        assert_eq!(
            poz2_vfs::steam::saved_coh2_dir_from_profiles(&path).as_deref(),
            Some(std::path::Path::new(r"D:\SteamLibrary\steamapps\common\Company of Heroes 2"))
        );
        poz2_vfs::steam::save_coh2_dir_to_profiles(&path, std::path::Path::new("/games/coh2")).unwrap();
        let reloaded = UserProfileStore::load_from(&path);
        assert_eq!(reloaded.coh2_dir.as_deref(), Some("/games/coh2"));
        assert_eq!(reloaded.server_addr.as_deref(), Some("host.example:7777"), "other keys survive");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn m41_server_connect_and_self_host_requests() {
        let mut state = LobbyState::new(Vec::new(), "x.sgb", true);
        assert_eq!(state.m41_text(M41LobbyText::ServerAddr), DEFAULT_SERVER_ADDR);
        state.apply_m41_button(M41LobbyButton::ServerAddr);
        assert!(state.ranked.editing_server_addr);
        assert_eq!(state.m41_text(M41LobbyText::ServerAddr), format!("{DEFAULT_SERVER_ADDR}|"));
        state.ranked.server_addr = "pve-poz2.lan:7777".into();
        state.apply_m41_button(M41LobbyButton::ServerConnect);
        assert!(!state.ranked.editing_server_addr);
        let req = state.take_server_session_request().expect("connect request");
        assert_eq!(req.addr, "pve-poz2.lan:7777");
        assert!(!req.self_host && !req.spectator);
        assert_eq!(req.player_name, "Commander");
        assert!(state.take_server_session_request().is_none(), "taken once");
        state.ranked.server_addr = "no-port".into();
        assert!(!state.request_server_connect());
        assert!(state.pending_server_session.is_none());
        state.ranked.spectator = true;
        state.ranked.size = TeamSize::FourVFour;
        state.apply_m41_button(M41LobbyButton::ServerSelfHost);
        let req = state.take_server_session_request().unwrap();
        assert!(req.self_host && req.spectator);
        assert_eq!(req.addr, SELF_HOST_BIND_ADDR);
        assert_eq!(req.size, TeamSize::FourVFour);
    }

    #[test]
    fn m41_rematch_relaunches_and_swap_sides_moves_the_human_across() {
        let mut state = LobbyState::new(Vec::new(), "x.sgb", true);
        let human = state.lobby.slots[0].player_id;
        let cpu = state.lobby.slots[1].player_id;
        let match_id = state.lobby.match_id;
        assert!(state.request_rematch(false));
        let launch = state.pending_launch.take().unwrap();
        assert_eq!(launch.local_player_id, human);
        assert_ne!(launch.lobby.match_id, match_id, "a new match");
        assert_eq!(launch.lobby.slots[0].faction_code, "soviet");

        assert!(state.request_rematch(true));
        let launch = state.pending_launch.take().unwrap();
        assert_eq!(launch.local_player_id, human, "the human keeps their id");
        assert_eq!(launch.lobby.slots[1].player_id, human);
        assert_eq!(launch.lobby.slots[0].player_id, cpu);
        assert!(matches!(launch.lobby.slots[1].controller, SlotController::Human { .. }));
        assert!(matches!(launch.lobby.slots[0].controller, SlotController::TacticalAi));
        assert_eq!(launch.lobby.slots[1].team, 1, "seat sides stay; players move");
        assert_eq!(launch.lobby.slots[1].faction_code, "german");
        for id in launch.local_retail_commanders {
            let row = RetailCommander::by_server_id(id).expect("commander");
            assert_eq!(row.faction, Faction::Wehrmacht, "the loadout follows the new army");
        }
        assert!(state.status_text.contains("swapped"));

        let mut four = default_lobby("y.sgb", "Commander", 4);
        let ids: Vec<u8> = four.slots.iter().map(|s| s.player_id).collect();
        swap_lobby_sides(&mut four);
        assert_eq!(four.slots.iter().map(|s| s.player_id).collect::<Vec<_>>(), vec![ids[1], ids[0], ids[3], ids[2]]);
    }

    fn flat_map() -> ScenarioMap {
        let start = |x: f32, owner_id: i32| MapPoint { x, y: 0.0, owner_id, ebp_name: "starting_position".into() };
        ScenarioMap {
            vfs_base: "m41_lobby".into(),
            info: ScenarioInfo {
                scenario_name: "m41_lobby".into(),
                max_players: 2,
                playable_width: 256.0,
                playable_height: 256.0,
                points: vec![start(-80.0, 0), start(80.0, 1)],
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
            cover: CoverGrid { width: 32, height: 32, cells: vec![0u8; 32 * 32], objects: Vec::new() },
            placed_entities: Vec::new(),
            terrain_layers: Vec::new(),
            terrain_decals: Vec::new(),
            terrain_splines: Vec::new(),
        }
    }

    fn saved(total_ticks: u64, commands: Vec<(u64, PlayerId, SimCommand)>) -> SavedReplay {
        SavedReplay {
            version: REPLAY_FORMAT_VERSION,
            name: "M41".into(),
            is_autosave: true,
            timestamp_unix: 1,
            map_path: "m41.sgb".into(),
            map_name: "M41".into(),
            setup: oc2rec::ReplaySetup { seed: 9, players: vec![(0, Faction::Soviet), (1, Faction::Wehrmacht)] },
            build: String::new(),
            player_names: Vec::new(),
            winner: None,
            local_player_id: 1,
            total_ticks,
            commands,
            player_loadouts: Vec::new(),
            rules: poz2_sim::MatchRules::default(),
            computer_players: Vec::new(),
        }
    }

    #[test]
    fn m41_replay_speed_steps_and_timeline_scrubbing() {
        let mut r = ReplayPlaybackState::default();
        r.start(saved(800, Vec::new()));
        assert_eq!(r.speed_multiplier(), 1.0);
        r.set_speed_multiplier(0.5);
        assert!(r.half_speed && r.speed == 1);
        assert_eq!(r.speed_multiplier(), 0.5);
        for (ask, got) in [(3.0, 2.0), (8.0, 8.0), (100.0, 8.0), (f32::NAN, 1.0), (0.1, 0.5)] {
            r.set_speed_multiplier(ask);
            assert_eq!(r.speed_multiplier(), got, "asked {ask}");
        }
        assert_eq!(REPLAY_SPEED_STEPS, [0.5, 1.0, 2.0, 4.0, 8.0]);
        assert!(r.scrub_to_fraction(0.5));
        assert_eq!(r.seek_request, Some(400));
        r.seek_request = None;
        assert!(!r.scrub_to_fraction(0.5), "holding still does not seek again");
        assert_eq!(r.seek_request, None);
        assert!(r.scrub_to_fraction(0.75));
        assert_eq!(r.seek_request, Some(600));
        r.end_scrub();
        assert_eq!(r.scrub_fraction, None);
        assert!(!r.scrub_to_fraction(f32::NAN));
    }

    #[test]
    fn m41_resume_live_waits_for_the_playhead_then_hands_off_a_rebuildable_match() {
        let stop = |t: u64| (t, 0u8, SimCommand::Stop { squad_id: 9_999 });
        let mut r = ReplayPlaybackState::default();
        let mut recorded = saved(800, vec![stop(4), stop(12), stop(16), stop(30)]);
        recorded.computer_players = vec![0];
        r.start(recorded);
        r.request_resume_live();
        assert_eq!(r.resume_live_request, Some(0));
        r.resume_live_request = None;
        r.paused = false;
        r.current_tick = 16;
        // A seek in flight: the resume lands where it lands.
        r.request_seek_to(16);
        r.request_resume_live();
        assert!(r.paused);
        assert_eq!(r.resume_live_request, Some(16));
        assert!(r.take_resume_live_request().is_none(), "the seek still owns the world");
        r.seek_request = None;
        let req = r.take_resume_live_request().expect("hand-off");
        assert!(!r.active, "playback stopped");
        assert_eq!(req.tick, 16);
        assert_eq!(req.local_player_id, 1);
        assert_eq!(req.map_path, "m41.sgb");
        assert_eq!(req.computer_players, vec![0], "M86: the computer's seats go along");
        assert_eq!(req.commands.iter().map(|c| c.0).collect::<Vec<_>>(), vec![4, 12], "only orders before the tick");
        // An idle state never hands off.
        assert!(ReplayPlaybackState::default().take_resume_live_request().is_none());

        let world = req.rebuild_world(flat_map(), poz2_sim::ArmyStatsDb::defaults()).expect("rebuilt");
        assert_eq!(world.tick, 16);
        let setup = req.setup.clone().unwrap();
        let mut manual = poz2_sim::SimWorld::from_map_with_rules(
            flat_map(),
            poz2_sim::ArmyStatsDb::defaults(),
            &setup,
            &MatchRules::default(),
        );
        manual.set_computer_players([0]);
        while manual.tick < 16 {
            let due: Vec<SimCommand> = req.commands.iter().filter(|c| c.0 == manual.tick).map(|c| c.2.clone()).collect();
            if !due.is_empty() {
                manual.apply_commands(0, &due);
            }
            manual.step();
        }
        assert_eq!(world.state_hash(), manual.state_hash(), "the rebuild is the deterministic match");
        let no_setup = ResumeLiveRequest { setup: None, ..req };
        assert!(no_setup.rebuild_world(flat_map(), poz2_sim::ArmyStatsDb::defaults()).is_err());
    }

    #[test]
    fn m41_lobby_panel_buttons_cycle_rules_open_the_draft_and_rewrite_labels() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.add_message::<bevy::input::keyboard::KeyboardInput>();
        app.insert_resource(LobbyState::new(Vec::new(), "x.sgb", true));
        app.world_mut()
            .commands()
            .spawn(Node::default())
            .with_children(|root| {
                match_rules_sheet::spawn_rules_sheet(root);
                spawn_m41_button(root, M41LobbyButton::OpenDraft, None, "Draft", Val::Px(100.0), 30.0, 12.0);
                spawn_m41_draft_modal(root);
            });
        app.add_systems(Update, handle_m41_lobby_panels);
        app.update();
        let text = |app: &mut App, role: M41LobbyText| {
            let mut q = app.world_mut().query::<(&M41LobbyText, &Text)>();
            q.iter(app.world()).find(|(r, _)| **r == role).map(|(_, t)| t.0.clone()).unwrap()
        };
        let modal = |app: &mut App| {
            let mut q = app.world_mut().query_filtered::<&Node, With<M41DraftModal>>();
            q.single(app.world()).unwrap().display
        };
        let press = |app: &mut App, button: M41LobbyButton| {
            let ent = {
                let mut q = app.world_mut().query::<(Entity, &M41LobbyButton)>();
                q.iter(app.world()).find(|(_, b)| **b == button).map(|(e, _)| e).unwrap()
            };
            app.world_mut().entity_mut(ent).insert(Interaction::Pressed);
            app.update();
            app.world_mut().entity_mut(ent).insert(Interaction::None);
            app.update();
        };
        assert_eq!(text(&mut app, M41LobbyText::RuleValue(MatchRuleField::VictoryMode)), "500 VP");
        assert_eq!(modal(&mut app), Display::None);
        press(&mut app, M41LobbyButton::Rule(MatchRuleField::VictoryMode));
        assert_eq!(text(&mut app, M41LobbyText::RuleValue(MatchRuleField::VictoryMode)), "1000 VP");
        press(&mut app, M41LobbyButton::Rule(MatchRuleField::UnitTransfers));
        assert!(app.world().resource::<LobbyState>().active_match_rules().allow_unit_transfer);
        press(&mut app, M41LobbyButton::OpenDraft);
        assert_eq!(modal(&mut app), Display::Flex);
        press(&mut app, M41LobbyButton::DraftSize);
        assert_eq!(text(&mut app, M41LobbyText::DraftSize), "Ranked 3v3");
        press(&mut app, M41LobbyButton::CloseDraft);
        assert_eq!(modal(&mut app), Display::None);
        // A closed lobby ignores presses.
        app.world_mut().resource_mut::<LobbyState>().open = false;
        press(&mut app, M41LobbyButton::Rule(MatchRuleField::VictoryMode));
        assert_eq!(text(&mut app, M41LobbyText::RuleValue(MatchRuleField::VictoryMode)), "1000 VP");
    }
}

#[cfg(test)]
mod m47d_lobby_tests {
    use crate::ui_button::{Button, Interaction};
    use super::*;
    use bevy::input::keyboard::KeyboardInput;
    use bevy::input::mouse::MouseWheel;
    use poz2_net::LobbySlot;

    fn key(key_code: KeyCode, logical_key: Key) -> KeyboardInput {
        KeyboardInput {
            text: None,
            key_code,
            logical_key,
            state: bevy::input::ButtonState::Pressed,
            repeat: false,
            window: Entity::PLACEHOLDER,
        }
    }

    fn digit(c: char) -> KeyboardInput {
        key(KeyCode::Digit0, Key::Character(c.to_string().into()))
    }

    /// A 2v2 lobby: seats 1 (local human) and 2 on team 0, seats 3 and 4 on team 1.
    fn two_v_two() -> LobbyState {
        let mut state = LobbyState::new(Vec::new(), "data/scenarios/mp/4p_x/x.sgb", true);
        state.lobby.slots = (1..=4u8)
            .map(|id| LobbySlot {
                player_id: id,
                team: u8::from(id > 2),
                faction_code: if id > 2 { "german" } else { "soviet" }.to_string(),
                controller: if id == 1 {
                    SlotController::Human { name: "JD".into(), connected: true }
                } else {
                    SlotController::TacticalAi
                },
                ready: true,
                ai_level: poz2_net::default_ai_level(),
                client_version: String::new(),
                ai_persona: String::new(),
                commanders: Vec::new(),
                bulletins: Vec::new(),
            })
            .collect();
        state.start_spots = Some(StartSpotLayout {
            map_path: state.selected_map_path.clone(),
            sides: [vec![(-100.0, -50.0), (-100.0, 50.0)], vec![(100.0, -50.0), (100.0, 50.0)]],
            width: 400.0,
            height: 400.0,
            on_picture: WHOLE_PICTURE,
        });
        state
    }

    // ---- 1. Intel Bulletin picker lag ------------------------------------------------

    #[test]
    fn bulletin_cards_read_one_cached_roster_per_army() {
        for faction in Faction::all() {
            let a = grouped_bulletins(faction);
            let b = grouped_bulletins(faction);
            assert!(std::ptr::eq(a, b), "{faction:?} roster is rebuilt per call");
            assert_eq!(*a, build_grouped_bulletins(faction), "{faction:?} cache matches a fresh build");
            assert!(std::ptr::eq(cached_commander_roster(faction), cached_commander_roster(faction)));
            assert_eq!(cached_commander_roster(faction), faction.commander_roster().as_slice());
        }
        // Every bulletin card on the open tab still resolves to the same row.
        let mut state = LobbyState::new(Vec::new(), "x.sgb", true);
        state.loadout_tab = 1;
        let groups = grouped_bulletins(local_faction(&state));
        for (tier, rows) in groups.iter().enumerate() {
            for (local, row) in rows.iter().enumerate() {
                assert_eq!(card_entry(&state, bulletin_card_index(tier, local)), Some(*row));
            }
        }
    }

    /// Counts lobby nodes and colours the frame touched.
    #[derive(Resource, Default)]
    struct Touched(usize);

    fn count_touched(
        mut touched: ResMut<Touched>,
        nodes: Query<(), (With<LobbyButton>, Or<(Changed<Node>, Changed<BackgroundColor>, Changed<BorderColor>)>)>,
        texts: Query<(), (With<LobbyTextRole>, Or<(Changed<Text>, Changed<TextColor>)>)>,
    ) {
        touched.0 = nodes.iter().count() + texts.iter().count();
    }

    #[test]
    fn an_idle_intel_bulletin_picker_frame_touches_no_ui_node() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.init_resource::<ButtonInput<KeyCode>>();
        app.init_resource::<ButtonInput<MouseButton>>();
        app.add_message::<KeyboardInput>();
        app.add_message::<MouseWheel>();
        app.insert_resource(LobbyState::new(Vec::new(), "maps/test.sgb", true));
        app.init_resource::<PlayerControlState>();
        app.init_resource::<Assets<Image>>();
        app.init_resource::<Touched>();
        // Every bulletin card the picker spawns, with its title and summary text.
        let cards = (COMMANDER_SLOTS + TIER_COUNT * TIER_SLOTS) as u8;
        for index in 0..cards {
            app.world_mut().spawn((
                Button,
                Interaction::None,
                LobbyButton::LoadoutCard(index),
                Node::default(),
                BackgroundColor(Color::NONE),
                BorderColor::all(Color::NONE),
            ));
            app.world_mut().spawn((Text::new(""), TextColor(PAPER), LobbyTextRole::LoadoutCardTitle(index)));
        }
        {
            let mut lobby = app.world_mut().resource_mut::<LobbyState>();
            lobby.open = true;
            lobby.loadout_open = true;
            lobby.loadout_tab = 1;
            lobby.loadout_focus = 3;
        }
        app.add_systems(Update, (handle_lobby_ui_and_network, count_touched).chain());
        app.update();
        assert!(app.world().resource::<Touched>().0 > 0, "the first frame lays the picker out");
        app.update();
        app.update();
        assert_eq!(
            app.world().resource::<Touched>().0,
            0,
            "an unchanged picker must not re-lay out its cards every frame"
        );
        // A real change (switching to the commander tab) still reaches the cards.
        app.world_mut().resource_mut::<LobbyState>().loadout_tab = 0;
        app.update();
        assert!(app.world().resource::<Touched>().0 > 0);
    }

    // ---- 2. Transfer tax --------------------------------------------------------------

    #[test]
    fn transfer_tax_presets_reach_fifty_and_any_typed_percent_is_clamped() {
        let mut state = LobbyState::new(Vec::new(), "x.sgb", true);
        let text = |s: &LobbyState| s.m41_text(M41LobbyText::RuleValue(MatchRuleField::TransferTax));
        assert_eq!(text(&state), "15%");
        for want in ["20%", "30%", "40%", "50%", "0%", "10%", "15%"] {
            assert!(state.cycle_match_rule(MatchRuleField::TransferTax));
            assert_eq!(text(&state), want);
        }
        assert_eq!(TRANSFER_TAX_STEPS.last().copied(), Some(poz2_sim::match_play::allied_logistics::MAX_TRANSFER_TAX_PCT));

        // Click the field, type 37, Enter.
        state.apply_m41_button(M41LobbyButton::TransferTaxEdit);
        assert_eq!(state.tax_edit.as_deref(), Some(""));
        assert!(state.m41_button_on(M41LobbyButton::TransferTaxEdit));
        for c in ['3', 'x', '7', '9'] {
            state.type_tax_edit(&digit(c));
        }
        assert_eq!(state.m41_text(M41LobbyText::TransferTaxEdit), "37|%", "two digits, digits only");
        state.type_tax_edit(&key(KeyCode::Enter, Key::Enter));
        assert_eq!(state.tax_edit, None);
        assert_eq!(state.active_match_rules().resource_transfer_tax_pct, 37);
        assert_eq!(text(&state), "37%");
        // A typed value steps on to the next preset above it.
        state.cycle_match_rule(MatchRuleField::TransferTax);
        assert_eq!(text(&state), "40%");

        // Over the cap clamps to 50 through `MatchRules::sanitized`.
        state.apply_m41_button(M41LobbyButton::TransferTaxEdit);
        state.type_tax_edit(&digit('9'));
        state.type_tax_edit(&digit('9'));
        // Clicking anything else saves the field too.
        state.apply_m41_button(M41LobbyButton::Rule(MatchRuleField::ResourceTransfers));
        assert_eq!(state.active_match_rules().resource_transfer_tax_pct, 50);
        assert!(state.set_transfer_tax(250));
        assert_eq!(state.active_match_rules().resource_transfer_tax_pct, 50);
        assert!(state.set_transfer_tax(0));
        assert_eq!(state.active_match_rules().resource_transfer_tax_pct, 0);

        // Escape cancels; an empty field keeps the tax.
        state.apply_m41_button(M41LobbyButton::TransferTaxEdit);
        state.type_tax_edit(&digit('4'));
        escape_stack::dismiss_escape(&mut state);
        assert_eq!(state.active_match_rules().resource_transfer_tax_pct, 0);
        state.apply_m41_button(M41LobbyButton::TransferTaxEdit);
        state.apply_m41_button(M41LobbyButton::TransferTaxEdit);
        assert_eq!(state.active_match_rules().resource_transfer_tax_pct, 0);
    }

    // ---- 3. Team Pick starts ----------------------------------------------------------

    #[test]
    fn start_positions_cycle_fixed_random_team_pick() {
        let mut state = LobbyState::new(Vec::new(), "x.sgb", true);
        let text = |s: &LobbyState| s.m41_text(M41LobbyText::RuleValue(MatchRuleField::StartPositions));
        assert_eq!(text(&state), "Team Pick", "a new lobby starts on Team Pick (issue #63)");
        state.cycle_match_rule(MatchRuleField::StartPositions);
        assert_eq!(text(&state), "Standard");
        state.cycle_match_rule(MatchRuleField::StartPositions);
        assert_eq!(text(&state), "Random");
        assert!(!state.team_pick_active());
        state.cycle_match_rule(MatchRuleField::StartPositions);
        assert_eq!(text(&state), "Team Pick");
        let rules = state.active_match_rules();
        assert!(rules.team_start_pick && rules.is_team_pick());
        assert_eq!(rules.starting_positions, poz2_sim::StartingPositions::Fixed);
        assert!(state.team_pick_active());
        state.cycle_match_rule(MatchRuleField::StartPositions);
        assert_eq!(text(&state), "Standard");
        assert!(!state.active_match_rules().team_start_pick);
    }

    #[test]
    fn team_pick_markers_show_only_the_own_side_and_a_teammates_start_is_not_taken() {
        let mut state = two_v_two();
        // Not Team Pick: no markers, and a click explains why.
        state.cycle_match_rule(MatchRuleField::StartPositions);
        assert!(!state.m41_button_shown(M41LobbyButton::StartSpot(0)));
        state.claim_start_spot(1);
        assert!(state.team_start_picks.is_empty());
        state.cycle_match_rule(MatchRuleField::StartPositions);
        state.cycle_match_rule(MatchRuleField::StartPositions);
        assert!(state.team_pick_active());

        // Team 0's side has two starts; markers 3 and 4 stay hidden.
        assert!(state.m41_button_shown(M41LobbyButton::StartSpot(0)));
        assert!(state.m41_button_shown(M41LobbyButton::StartSpot(1)));
        assert!(!state.m41_button_shown(M41LobbyButton::StartSpot(2)));
        // The markers sit on the local (left) side of the minimap, never the enemy's.
        let layout = state.start_spots.clone().unwrap();
        let side = state.local_start_side();
        assert_eq!(side, 0);
        let (u, v) = layout.uv(side, 1).unwrap();
        assert!((u - 0.25).abs() < 1e-4 && (v - 0.625).abs() < 1e-4, "({u}, {v})");

        state.apply_m41_button(M41LobbyButton::StartSpot(1));
        assert_eq!(state.team_start_picks, vec![(1, 1)]);
        assert_eq!(state.m41_text(M41LobbyText::StartSpot(1)), "Start 2 (You) - click to give it back");
        assert!(state.m41_button_on(M41LobbyButton::StartSpot(1)));
        // The CPU teammate holds Start 1: it cannot be taken from it.
        state.team_start_picks.push((2, 0));
        assert_eq!(state.m41_text(M41LobbyText::StartSpot(0)), "Start 1 (CPU)");
        state.claim_start_spot(0);
        let mut picks = state.team_start_picks.clone();
        picks.sort_unstable();
        assert_eq!(picks, vec![(1, 1), (2, 0)]);
        assert_eq!(state.status_text, "Start 1 is CPU's. Pick an open one.");
        // Enemy claims never show on the local team's markers.
        state.team_start_picks.push((3, 1));
        assert!(state.own_team_start_picks().iter().all(|(id, _)| *id <= 2));
        // A start the side does not have is refused.
        state.claim_start_spot(3);
        assert!(state.team_start_picks.contains(&(1, 1)));

        // The launch maps lobby seats onto sim players.
        let seat_ids = [1u8, 2, 3, 4];
        let mut assigned = team_start_assignments_for(&seat_ids, &state.team_start_picks);
        assigned.sort_unstable();
        assert_eq!(assigned, vec![(0, 1), (1, 0), (2, 1)]);
        assert!(team_start_assignments_for(&[], &state.team_start_picks).is_empty());
    }

    #[test]
    fn a_click_on_your_own_start_gives_it_back() {
        let mut state = two_v_two();
        assert!(state.team_pick_active(), "a new lobby's starts are picked");
        let pins = |s: &LobbyState| [s.start_pin(0), s.start_pin(1)];
        assert_eq!(pins(&state), [StartPin::Open, StartPin::Open]);
        // Every start of the side is taken: the local player's and the teammate's.
        state.team_start_picks.push((2, 0));
        state.apply_m41_button(M41LobbyButton::StartSpot(1));
        assert_eq!(pins(&state), [StartPin::Taken, StartPin::Mine]);
        state.apply_m41_button(M41LobbyButton::StartSpot(1));
        assert_eq!(pins(&state), [StartPin::Taken, StartPin::Open]);
        assert_eq!(state.team_start_picks, vec![(2, 0)], "the teammate keeps theirs");
        assert!(!state.m41_button_on(M41LobbyButton::StartSpot(1)));
        assert_eq!(state.status_text, "Start 2 is open again.");
        // And it can be picked again.
        state.apply_m41_button(M41LobbyButton::StartSpot(1));
        assert_eq!(pins(&state), [StartPin::Taken, StartPin::Mine]);

        // In a session the same second click goes to the server, which owns the picks.
        let session = SessionStartPicks { me: 7, picks: vec![(7, 1), (8, 0)], ..Default::default() };
        state.session_start_picks = Some(session);
        assert_eq!(pins(&state), [StartPin::Taken, StartPin::Mine]);
        state.apply_m41_button(M41LobbyButton::StartSpot(1));
        assert_eq!(state.take_start_claim(), Some(1));
        assert_eq!(state.status_text, "Giving back Start 2.");
        assert_eq!(state.start_pin(1), StartPin::Mine, "until the server frees it");
        state.session_start_picks.as_mut().unwrap().picks.retain(|(id, _)| *id != 7);
        assert_eq!(pins(&state), [StartPin::Taken, StartPin::Open]);
    }

    #[test]
    fn start_pins_are_green_red_and_yellow_circles_with_one_tooltip() {
        // Green, red and yellow by their channels, whatever the exact shade.
        let rgb = |pin: StartPin| pin.color(false).to_srgba();
        let (mine, taken, open) = (rgb(StartPin::Mine), rgb(StartPin::Taken), rgb(StartPin::Open));
        assert!(mine.green > 1.5 * mine.red && mine.green > 1.5 * mine.blue, "{mine:?}");
        assert!(taken.red > 2.0 * taken.green && taken.red > 2.0 * taken.blue, "{taken:?}");
        assert!(open.red > 0.7 && open.green > 0.7 && open.blue < 0.4, "{open:?}");

        let mut state = two_v_two();
        state.open = true;
        assert!(state.team_pick_active(), "a new lobby's starts are picked");
        state.team_start_picks = vec![(2, 0), (1, 1)];
        let mut app = App::new();
        app.add_plugins(MinimalPlugins).add_message::<KeyboardInput>().insert_resource(state);
        let map = app.world_mut().spawn(Node::default()).id();
        app.world_mut().commands().entity(map).with_children(spawn_start_spot_markers);
        app.add_systems(Update, handle_m41_lobby_panels);
        app.update();
        let pin = |app: &mut App, k: u8| {
            let world = app.world_mut();
            let mut q = world.query::<(Entity, &M41LobbyButton, &BackgroundColor)>();
            q.iter(world).find(|(_, b, _)| **b == M41LobbyButton::StartSpot(k)).map(|(e, _, bg)| (e, bg.0)).unwrap()
        };
        let tooltips = |app: &mut App| -> Vec<String> {
            let world = app.world_mut();
            let mut q = world.query::<(&M41LobbyText, &Text, &Node)>();
            q.iter(world).filter(|(_, _, n)| n.display != Display::None).map(|(_, t, _)| t.0.clone()).collect()
        };
        assert_eq!(pin(&mut app, 0).1, StartPin::Taken.color(false));
        assert_eq!(pin(&mut app, 1).1, StartPin::Mine.color(false));
        assert!(tooltips(&mut app).is_empty(), "numbers only until one is hovered");
        // Hovering names the holder, on that pin alone and over its neighbours.
        let (e, _) = pin(&mut app, 0);
        app.world_mut().entity_mut(e).insert(Interaction::Hovered);
        app.update();
        assert_eq!(tooltips(&mut app), ["Start 1 (CPU)"]);
        assert_eq!(app.world().get::<ZIndex>(e), Some(&ZIndex(START_PIN_Z.1)));
        // Two real clicks on the own pin: open again, and yellow.
        let (e, _) = pin(&mut app, 1);
        app.world_mut().entity_mut(e).insert(Interaction::Pressed);
        app.update();
        app.world_mut().entity_mut(e).insert(Interaction::None);
        app.update();
        assert_eq!(pin(&mut app, 1).1, StartPin::Open.color(false));
    }

    #[test]
    fn a_session_claim_goes_to_the_server_and_shows_only_the_own_team() {
        let mut state = two_v_two();
        assert!(state.team_pick_active(), "a new lobby's starts are picked");
        state.session_start_picks = Some(SessionStartPicks {
            me: 7,
            side: 1,
            map_path: None,
            picks: vec![(8, 0)],
            names: vec![(7, "JD".into()), (8, "Ally".into())],
            rule: true,
        });
        assert_eq!(state.local_start_side(), 1);
        assert_eq!(state.m41_text(M41LobbyText::StartSpot(0)), "Start 1 (Ally)");
        state.apply_m41_button(M41LobbyButton::StartSpot(1));
        assert_eq!(state.take_start_claim(), Some(1));
        assert_eq!(state.take_start_claim(), None, "one claim per click");
        assert!(state.team_start_picks.is_empty(), "the server owns session picks");
        // The marker for side 1 sits on the right of the map.
        let (u, _) = state.start_spots.as_ref().unwrap().uv(state.local_start_side(), 1).unwrap();
        assert!(u > 0.5);
    }

    #[test]
    fn live_m82_all_50_ranked_maps_use_exact_playable_minimap_for_start_bubbles() {
        let Ok(dir) = poz2_vfs::discover_coh2_install(None) else {
            return;
        };
        let Ok(vfs) = poz2_vfs::Vfs::mount(&dir, "english") else {
            return;
        };
        let mut checked = 0usize;
        let mut missing_mm = Vec::new();
        let mut oob_spots = Vec::new();
        for &(stem, _) in poz2_map::RETAIL_AUTOMATCH_LINEUP {
            let suffix = format!("/{stem}.sgb");
            let Some(entry) = vfs
                .iter()
                .find(|e| e.vfs_path.to_ascii_lowercase().ends_with(&suffix))
            else {
                continue;
            };
            let path = entry.vfs_path.clone();
            checked += 1;
            let mm = lobby_minimap_path(&vfs, &path, None);
            if !mm.as_deref().is_some_and(|p| p.ends_with("_mm.tga")) {
                missing_mm.push(format!("{stem}: {mm:?}"));
            }
            let layout = StartSpotLayout::load(&vfs, &path)
                .unwrap_or_else(|| panic!("{stem}: missing StartSpotLayout"));
            for side in 0..=1u8 {
                for idx in 0..layout.sides[usize::from(side)].len() {
                    let (u, v) = layout.uv(side, idx).expect("uv");
                    // Every start bubble sits comfortably inside the exact playable `_mm.tga`
                    // (at least 4% inset from every edge, never outside a stylized border).
                    if !(0.04..=0.96).contains(&u) || !(0.04..=0.96).contains(&v) {
                        oob_spots.push(format!("{stem} side {side} spot {idx}: ({u:.3}, {v:.3})"));
                    }
                }
            }
        }
        // The pictures of these three are square sheets with the long map in the middle.
        for stem in ["4p_road_to_kharkov", "4p_trois_pont", "6p_lazenrath_ambush"] {
            let layout = StartSpotLayout::load(&vfs, &format!("data/scenarios/mp/{stem}/{stem}.sgb"));
            let Some(StartSpotLayout { width, height, on_picture: [_, _, across, down], .. }) = layout else {
                panic!("{stem}: no start spots");
            };
            assert!((across / down - width / height).abs() < 0.01, "{stem}: {across} x {down} of the picture");
        }
        assert_eq!(checked, 50, "all 50 ranked maps checked");
        assert!(missing_mm.is_empty(), "maps without _mm.tga: {missing_mm:#?}");
        assert!(oob_spots.is_empty(), "out-of-bounds start bubbles: {oob_spots:#?}");
    }
}

/// Milestone 51: BUG-016 (session Captains Draft in the lobby), BUG-028 (host CPU levels
/// on clients) and BUG-056 (LAN match rules).
#[cfg(test)]
mod m51_net_lobby_tests {
    use super::*;
    use poz2_net::{DraftAction, DraftMode, DraftPhase, SessionLobby, SessionPhase, TeamSize};
    use std::time::{Duration, Instant};

    fn session(phase: SessionPhase, draft: Option<poz2_net::DraftState>) -> SessionLobby {
        SessionLobby {
            session_id: 9,
            team_size: TeamSize::TwoVTwo,
            phase,
            map: None,
            seats: Vec::new(),
            lobby_host: Some(1),
            spectators: Vec::new(),
            draft,
            sides_swapped: false,
            sides_randomized: false,
            match_id: 1,
            seed: 7,
            paused: false,
            tick_hz: 0,
            hash_interval: 8,
            rules: poz2_sim::MatchRules::default(),
            automatch_countdown_ms: None,
            launch_countdown_ms: None,
            is_automatch: false,
            server_build: String::new(),
            listed: true,
        }
    }

    fn captain_to_act(d: &poz2_net::DraftState) -> PlayerId {
        let captains = d.captains.expect("captains draft");
        match d.phase {
            DraftPhase::Picking => captains[usize::from(d.pick_order[d.pick_index])],
            _ => captains[usize::from(d.veto_turn)],
        }
    }

    #[test]
    fn bug016_session_captains_draft_picks_and_strikes_go_to_the_host() {
        let mut state = LobbyState::new(Vec::new(), "x.sgb", true);
        let players = (1..=4u8)
            .map(|id| poz2_net::DraftPlayer { player_id: id, name: format!("p{id}"), elo: None })
            .collect();
        let draft = poz2_net::DraftState::new(DraftMode::CaptainsDraft, TeamSize::TwoVTwo, players, 7).unwrap();
        assert_eq!(draft.phase, DraftPhase::Picking);
        let captain = captain_to_act(&draft);
        let other = draft.captains.unwrap().into_iter().find(|c| *c != captain).unwrap();
        let mut lobby = session(SessionPhase::Drafting, Some(draft.clone()));

        // The other captain: the panel opens on the session draft, a click is refused.
        state.sync_session_draft(Some(&lobby), Some(other));
        assert!(state.ranked.open && state.session_draft.is_some());
        assert_eq!(state.ranked.mode, DraftMode::CaptainsDraft);
        assert!(state.ranked.status.contains("waiting for"), "{}", state.ranked.status);
        state.apply_m41_button(M41LobbyButton::DraftUnpicked(0));
        assert!(state.take_session_draft_actions().is_empty());
        assert!(state.ranked.status.starts_with("Draft:"), "{}", state.ranked.status);

        // The captain whose turn it is picks: the pick goes to the host, the shown draft
        // waits for the host's broadcast.
        state.sync_session_draft(Some(&lobby), Some(captain));
        assert!(state.ranked.status.contains("your turn to pick"), "{}", state.ranked.status);
        let first = draft.unpicked()[0];
        state.apply_m41_button(M41LobbyButton::DraftUnpicked(0));
        assert_eq!(state.take_session_draft_actions(), vec![DraftAction::Pick { player_id: first }]);
        assert!(state.take_session_draft_actions().is_empty(), "taken once");
        assert_eq!(state.ranked.draft.as_ref(), Some(&draft));

        // The host finishes the picks; the map strike is the next captain's.
        let mut d = draft.clone();
        while d.phase == DraftPhase::Picking {
            let c = captain_to_act(&d);
            let target = d.unpicked()[0];
            d.apply(c, false, DraftAction::Pick { player_id: target }).unwrap();
        }
        assert_eq!(d.phase, DraftPhase::MapVeto);
        lobby.draft = Some(d.clone());
        let striker = captain_to_act(&d);
        state.sync_session_draft(Some(&lobby), Some(striker));
        assert!(state.ranked.status.contains("strike a map"), "{}", state.ranked.status);
        let pool = poz2_net::ranked_map_pool(TeamSize::TwoVTwo);
        let i = pool.iter().position(|m| d.pool.contains(m)).unwrap();
        state.apply_m41_button(M41LobbyButton::DraftMap(i as u8));
        assert_eq!(state.take_session_draft_actions(), vec![DraftAction::Veto { map: pool[i].clone() }]);
        // The local draft's settings are locked while the session drafts.
        state.apply_m41_button(M41LobbyButton::DraftMode);
        assert_eq!(state.ranked.mode, DraftMode::CaptainsDraft);
        assert!(state.ranked.draft.is_some());
        // Spectators watch.
        state.sync_session_draft(Some(&lobby), Some(42));
        state.apply_m41_button(M41LobbyButton::DraftMap(i as u8));
        assert!(state.take_session_draft_actions().is_empty());

        // The match starts: the session draft leaves the panel.
        lobby.phase = SessionPhase::InMatch;
        state.sync_session_draft(Some(&lobby), Some(striker));
        assert!(state.session_draft.is_none() && state.ranked.draft.is_none() && !state.ranked.open);
        // A self-host keeps its ratings on disk; a dedicated-server connect does not ask.
        state.request_self_host_server();
        assert_eq!(state.take_server_session_request().unwrap().data_dir, self_host_data_dir());
    }

    /// For a match that starts with the press; `start_countdown` has the tests of the wait.
    fn no_countdown(host: &LobbyState) {
        let NetMode::Host(net) = &host.net else { panic!("{}", host.status_text) };
        net.set_start_countdown_ms(0);
    }

    fn poll_until(state: &mut LobbyState, what: &str, done: impl Fn(&LobbyState) -> bool) {
        let start = Instant::now();
        while !done(state) {
            assert!(
                start.elapsed() < Duration::from_secs(5),
                "timed out waiting for {what}: {} {:?}",
                state.status_text,
                state.lobby.slots
            );
            poll_network(state);
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn humans(state: &LobbyState) -> usize {
        state
            .lobby
            .slots
            .iter()
            .filter(|s| matches!(s.controller, SlotController::Human { connected: true, .. }))
            .count()
    }

    /// M72: a LAN guest's big button is their Ready flag, which the host sees, and their
    /// loadout order is queued on the host the moment the match starts.
    #[test]
    fn m72_a_lan_guest_readies_up_and_orders_its_loadout_at_the_start() {
        let open_seat = |player_id: u8| LobbySlot {
            player_id,
            team: 1,
            faction_code: "german".into(),
            controller: SlotController::Empty,
            ready: false,
            ai_level: poz2_net::default_ai_level(),
            client_version: String::new(),
            ai_persona: String::new(),
            commanders: Vec::new(),
            bulletins: Vec::new(),
        };
        let mut host_state = LobbyState::new(Vec::new(), "data/scenarios/mp/2p_x/x.sgb", true);
        host_state.host_bind_addr = "127.0.0.1:0".into();
        host_state.lobby.slots.truncate(1);
        host_state.lobby.slots.push(open_seat(5));
        host_match(&mut host_state);
        let NetMode::Host(host) = &host_state.net else { panic!("{}", host_state.status_text) };
        let addr = host.local_addr().unwrap().to_string();

        let mut guest = LobbyState::new(Vec::new(), "data/scenarios/mp/2p_x/x.sgb", true);
        guest.net = NetMode::Client {
            client: NetClient::connect(&addr, "Bob", None).unwrap(),
            assigned_player_id: None,
            rejoin_token: None,
        };
        assert_eq!(role_text(&guest, &[], LobbyTextRole::Start).0, "Waiting for Host");
        poll_until(&mut guest, "a seat", |s| assigned_id(s) == Some(5));
        assert_eq!(role_text(&guest, &[], LobbyTextRole::Start).0, "Ready Up");
        apply_button(&mut guest, LobbyButton::Start);
        assert!(guest.pending_launch.is_none());
        poll_until(&mut guest, "own ready flag", |s| guest_ready(s) == Some(true));
        assert_eq!(role_text(&guest, &[], LobbyTextRole::Start).0, "Ready [x]");
        poll_until(&mut host_state, "the guest's ready flag", |s| s.lobby.slots[1].ready);
        assert_eq!(role_text(&host_state, &[], LobbyTextRole::SeatLine(1)).0, "READY");

        no_countdown(&host_state);
        launch_local_or_host(&mut host_state);
        assert!(host_state.pending_launch.is_some(), "{}", host_state.status_text);
        poll_until(&mut guest, "the match", |s| s.pending_launch.is_some());
        assert!(!guest.pending_launch.as_ref().unwrap().rejoined);
        let want = crate::session_loadout::retail_loadout_command(guest.pending_launch.as_ref().unwrap());
        // The host seals the order for sim player 1, though the guest sits in seat 5.
        let NetMode::Host(host) = &host_state.net else { unreachable!() };
        let start = Instant::now();
        let queued = loop {
            let queued = host.poll_events().into_iter().find_map(|e| match e {
                HostEvent::CommandsQueued { player_id, .. } => Some(player_id),
                _ => None,
            });
            if let Some(pid) = queued {
                break pid;
            }
            assert!(start.elapsed() < Duration::from_secs(5), "the loadout never arrived");
            std::thread::sleep(Duration::from_millis(5));
        };
        assert_eq!(queued, 1);
        assert_eq!(host.seal_and_broadcast_tick(0, None).player_commands, vec![(1, vec![want])]);

        // While the guest reads the map, the host's ticks wait on the line: they belong to the
        // match, which takes them up as if the window had stood still.
        let ticks = |s: &LobbyState| s.pending_launch.as_ref().unwrap().rejoin_history.len();
        guest.loading_held = Some(crate::match_loading::LoadStep::Ground);
        let before = ticks(&guest);
        for _ in 0..40 {
            poll_network(&mut guest);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(ticks(&guest), before, "nothing is taken off the line");
        guest.loading_held = None;
        poll_until(&mut guest, "the tick", |s| ticks(s) > before);
    }

    /// Milestone 65: a LAN host sees each joiner's build, shows the red banner and refuses
    /// Start while a client runs another build.
    #[test]
    fn m65_lan_host_blocks_start_while_a_client_runs_another_build() {
        use std::io::Write;
        let mut host_state = LobbyState::new(Vec::new(), "data/scenarios/mp/2p_x/x.sgb", true);
        host_state.host_bind_addr = "127.0.0.1:0".into();
        for id in [3, 4] {
            host_state.lobby.slots.push(LobbySlot {
                player_id: id,
                team: id % 2,
                faction_code: if id % 2 == 0 { "aef" } else { "west_german" }.into(),
                controller: SlotController::Empty,
                ready: false,
                ai_level: poz2_net::default_ai_level(),
                client_version: String::new(),
                ai_persona: String::new(),
                commanders: Vec::new(),
                bulletins: Vec::new(),
            });
        }
        host_match(&mut host_state);
        let addr = match &host_state.net {
            NetMode::Host(host) => host.local_addr().unwrap().to_string(),
            _ => panic!("hosting failed: {}", host_state.status_text),
        };
        assert_eq!(host_state.lobby.slots[0].client_version, poz2_version::wire_version());
        assert_eq!(host_state.build_check(), poz2_version::LobbyBuildCheck::Match);

        // A client on this build: still no banner.
        let _bob = NetClient::connect(&addr, "Bob", None).unwrap();
        poll_until(&mut host_state, "Bob seated", |s| humans(s) == 2);
        assert_eq!(host_state.version_mismatch_banner(), None);
        let (bg, _, _) = button_style(&host_state, &[], LobbyButton::Start);
        assert_eq!(bg, GO);

        // A client from before Milestone 65 (its Hello has no build).
        let mut old = std::net::TcpStream::connect(&addr).unwrap();
        let hello = br#"{"Client":{"Hello":{"player_name":"Oldie","rejoin_token":null,"preferred_slot":null}}}"#;
        old.write_all(&(hello.len() as u32).to_be_bytes()).unwrap();
        old.write_all(hello).unwrap();
        poll_until(&mut host_state, "Oldie seated", |s| humans(s) == 3);
        let banner = host_state.version_mismatch_banner().expect("mismatch banner");
        assert!(
            banner.starts_with("VERSION MISMATCH: Oldie is on an older build (before v0.65)"),
            "{banner}"
        );
        assert!(banner.ends_with(&format!(
            "everyone must run the same build ({}) to avoid desyncs",
            poz2_version::build_version_label()
        )));
        let (bg, edge, shown) = button_style(&host_state, &[], LobbyButton::Start);
        assert_eq!((bg, edge, shown), (CRIMSON_BAR, VERSION_RED_EDGE, true), "Start turns red");

        // Start refuses: nothing launches and the clients are not told to start.
        apply_button(&mut host_state, LobbyButton::Start);
        assert!(host_state.pending_launch.is_none());
        assert!(host_state.status_text.starts_with("Cannot start: VERSION MISMATCH"), "{}", host_state.status_text);
        let NetMode::Host(host) = &host_state.net else { unreachable!() };
        assert!(!host.lobby().started);
    }

    /// Milestone 65: a dedicated-session mismatch shows the banner and turns Start red; an
    /// old server (unchecked) and offline play do not.
    #[test]
    fn m65_session_mismatch_shows_the_banner_and_turns_start_red() {
        let mut state = LobbyState::new(Vec::new(), "x.sgb", true);
        state.session_build_check = Some(poz2_version::LobbyBuildCheck::Mismatch(vec![
            poz2_version::BuildMismatch {
                name: "Bob".into(),
                client_version: "0.64.0+0ddba11".into(),
            },
        ]));
        let banner = state.version_mismatch_banner().unwrap();
        assert!(banner.starts_with("VERSION MISMATCH: Bob is on v0.64.0 (0ddba11)"), "{banner}");
        let (bg, _, _) = button_style(&state, &[], LobbyButton::Start);
        assert_eq!(bg, CRIMSON_BAR);
        state.session_build_check = Some(poz2_version::LobbyBuildCheck::Unchecked);
        assert_eq!(state.version_mismatch_banner(), None, "an old server is not a mismatch");
        state.session_build_check = None;
        assert_eq!(state.build_check(), poz2_version::LobbyBuildCheck::Match, "offline");
    }

    const EDITED_STATS: &str = "deadbeef00000000000000000000000000000000000000000000000000000000";

    /// A lobby on a loopback port with a CPU in seat 2, one in seat 3 and seat 4 open, on a
    /// game whose stats hash to `stats`. Returns it with its address once it is hosted.
    fn hosted(stats: &str) -> (LobbyState, String) {
        let mut host = LobbyState::new(Vec::new(), "data/scenarios/mp/4p_x/x.sgb", true);
        resize_slots(&mut host.lobby, 4, "Commander");
        for (seat, controller) in [SlotController::TacticalAi, SlotController::TacticalAi, SlotController::Empty]
            .into_iter()
            .enumerate()
        {
            host.lobby.slots[seat + 1].controller = controller;
        }
        host.host_bind_addr = "127.0.0.1:0".into();
        host.set_stats_hash(stats.into(), Vec::new());
        host_match(&mut host);
        let NetMode::Host(net) = &host.net else { panic!("{}", host.status_text) };
        let addr = net.local_addr().unwrap().to_string();
        (host, addr)
    }

    fn joining(addr: &str, stats: &str) -> LobbyState {
        let mut guest = LobbyState::new(Vec::new(), "data/scenarios/mp/2p_x/x.sgb", true);
        guest.join_addr = addr.into();
        guest.player_name = "Bob".into();
        guest.set_stats_hash(stats.into(), Vec::new());
        join_match(&mut guest, None);
        guest
    }

    /// BUG-726: guests read the generals the host picked, a random one included, in the lobby
    /// and on the loading screen.
    #[test]
    fn lan_guests_see_the_generals_the_host_picked() {
        let (mut host, addr) = hosted("");
        let mut guest = joining(&addr, "");
        poll_until(&mut guest, "a seat", |s| assigned_id(s).is_some());
        assert_eq!(player_name_text(&guest, 1).0, "CPU - Tactical AI");

        let army = Faction::from_code(&host.lobby.slots[1].faction_code).unwrap();
        let general = &ai_personas::personas_for(army)[1];
        for (seat, option) in [(1, 3), (2, 1)] {
            apply_button(&mut host, LobbyButton::Archetype(seat));
            apply_button(&mut host, LobbyButton::ArchetypeOption(option));
        }
        poll_network(&mut host);
        poll_until(&mut guest, "the generals", |s| s.lobby.slots[2].ai_persona == RANDOM_GENERAL_ID);
        for seat in [1, 2] {
            assert_eq!(player_name_text(&guest, seat), player_name_text(&host, seat));
            assert_eq!(archetype_label(&guest, seat), archetype_label(&host, seat));
            assert_eq!(seat_general_tooltip(&guest, seat), seat_general_tooltip(&host, seat));
        }
        assert_eq!(player_name_text(&guest, 1).0, format!("CPU - {}", general.name));

        // Back to the standard computer, and picked again in the very frame of the start.
        host.seat_archetypes.remove(&host.lobby.slots[1].player_id);
        poll_network(&mut host);
        poll_until(&mut guest, "no general", |s| s.lobby.slots[1].ai_persona.is_empty());
        host.seat_archetypes.insert(host.lobby.slots[1].player_id, general.id.into());
        no_countdown(&host);
        launch_local_or_host(&mut host);
        assert!(host.pending_launch.is_some(), "{}", host.status_text);
        poll_until(&mut guest, "the match", |s| s.pending_launch.is_some());
        let shown = |s: &LobbyState, seat: usize| loading_screen::loading_lines(s, &s.lobby.slots[seat]).0;
        assert_eq!(shown(&guest, 1), general.name);
        let drawn = shown(&guest, 2);
        assert_eq!(drawn, shown(&host, 2), "the random general is the same one");
        assert!(ai_personas::all_personas().any(|g| g.name == drawn), "{drawn}");
        assert_eq!(launch_generals(&guest, &guest.lobby), launch_generals(&host, &host.lobby));
    }

    /// Other stats than the host's end at the lobby's door, with both hashes on screen.
    #[test]
    fn a_lan_guest_with_other_stats_is_told_why_it_cannot_join() {
        let official = poz2_sim::stats_hash::OFFICIAL_VANILLA_STATS_HASH;
        let (mut host, addr) = hosted(official);
        let mut guest = joining(&addr, EDITED_STATS);
        poll_until(&mut guest, "the refusal", |s| s.status_text.contains("Stats mismatch"));
        assert!(guest.status_text.starts_with("Could not join: "), "{}", guest.status_text);
        assert!(matches!(guest.net, NetMode::Offline), "nobody waits for a host that said no");
        for part in [&official[..8], "deadbeef", "AttribArchive.sga", "CoH2 patch"] {
            assert!(guest.status_text.contains(part), "{}", guest.status_text);
        }
        poll_network(&mut host);
        assert_eq!(humans(&host), 1);
        let mut same = joining(&addr, official);
        poll_until(&mut same, "a seat", |s| assigned_id(s).is_some());
    }

    /// The badge names stats that are neither retail's nor a mod pack's, on the host and its
    /// guests alike, and stays away otherwise.
    #[test]
    fn only_unexplained_stats_get_the_non_standard_badge() {
        use crate::ui_chrome_tests::{cut_texts, rect_of, set_in_steel, spawn_screen, ui_app, with};
        let official = poz2_sim::stats_hash::OFFICIAL_VANILLA_STATS_HASH;
        let (host, addr) = hosted(EDITED_STATS);
        let mut guest = joining(&addr, EDITED_STATS);
        poll_until(&mut guest, "a seat", |s| assigned_id(s).is_some());
        for state in [&host, &guest] {
            let line = status_banner(state);
            assert!(line.contains("Non-standard stats: deadbeef is not retail CoH2"), "{line}");
        }
        for stats in [official, ""] {
            let (fine, _) = hosted(stats);
            assert_eq!(fine.non_standard_stats_note(), None);
            assert!(!status_banner(&fine).contains("Non-standard"));
        }
        let (mut modded, _) = hosted(EDITED_STATS);
        modded.lobby.active_mods = vec!["big-guns@1.0.0".into()];
        modded.lobby.mod_set_hash = "ab".into();
        assert_eq!(modded.non_standard_stats_note(), None, "a mod pack is meant to change them");
        let mut offline = LobbyState::new(Vec::new(), "maps/test.sgb", true);
        offline.lobby.stats_hash = EDITED_STATS.into();
        assert_eq!(offline.non_standard_stats_note(), None);

        for (w, h) in [(1280.0, 720.0), (1920.0, 1080.0), (3840.0, 2160.0)] {
            let (state, _) = hosted(EDITED_STATS);
            let mut app = ui_app(w, h);
            set_in_steel(&mut app);
            spawn_screen(&mut app, |c, icons| spawn_lobby_overlay(c, &state, icons));
            let status = with::<LobbyTextRole>(&mut app)
                .into_iter()
                .find(|e| app.world().get::<LobbyTextRole>(*e) == Some(&LobbyTextRole::Status))
                .unwrap();
            app.world_mut().get_mut::<Text>(status).unwrap().0 = status_banner(&state);
            app.insert_resource(state).add_systems(Update, update_lobby_stats_badge);
            for _ in 0..6 {
                app.update();
            }
            let badge = with::<LobbyStatsBadge>(&mut app)[0];
            let screen = Rect::from_corners(Vec2::ZERO, Vec2::new(w, h) / app.world().resource::<UiScale>().0);
            let rect = rect_of(app.world(), badge).expect("the badge shows");
            assert!(screen.contains(rect.min) && screen.contains(rect.max), "{w}x{h}: {rect:?}");
            for button in with::<LobbyButton>(&mut app) {
                let kind = app.world().get::<LobbyButton>(button).copied();
                if matches!(kind, Some(LobbyButton::Start | LobbyButton::Resume))
                    && let Some(other) = rect_of(app.world(), button)
                {
                    assert!(rect.max.y <= other.min.y, "{w}x{h}: badge {rect:?} over {kind:?} {other:?}");
                }
            }
            assert_eq!(cut_texts(&mut app), Vec::<String>::new(), "{w}x{h}");
            app.world_mut().resource_mut::<LobbyState>().lobby.stats_hash = official.into();
            for _ in 0..3 {
                app.update();
            }
            assert_eq!(rect_of(app.world(), badge), None);
        }
    }

    /// A mod switched after the lobby was agreed on: no hosting, joining or starting on a hash
    /// that no longer fits.
    #[test]
    fn a_switched_mod_waits_for_the_new_stats_hash() {
        let (mut host, _addr) = hosted(EDITED_STATS);
        assert_eq!(host.stats_drift(), None);
        // Nobody has joined, so the new hash is simply announced.
        host.set_stats_hash("aa".into(), Vec::new());
        let NetMode::Host(net) = &host.net else { unreachable!() };
        assert_eq!((net.lobby().stats_hash.as_str(), host.lobby.stats_hash.as_str()), ("aa", "aa"));
        assert_eq!(host.stats_drift(), None);
        let guest = {
            let NetMode::Host(net) = &host.net else { unreachable!() };
            let addr = net.local_addr().unwrap().to_string();
            let mut guest = joining(&addr, "aa");
            poll_until(&mut guest, "a seat", |s| assigned_id(s).is_some());
            guest
        };
        host.set_stats_hash("bb".into(), Vec::new());
        assert_eq!(guest.lobby.stats_hash, "aa");
        launch_local_or_host(&mut host);
        assert!(host.pending_launch.is_none());
        assert!(host.status_text.starts_with("Cannot start: the mods you switched"), "{}", host.status_text);

        let mut state = LobbyState::new(Vec::new(), "maps/test.sgb", true);
        assert_eq!(state.stats_hash_pending(), None, "nobody keeps the hash here");
        state.set_stats_hash("aa".into(), vec!["a-mod-turned-off-since".into()]);
        host_match(&mut state);
        assert!(matches!(state.net, NetMode::Offline));
        assert_eq!(state.status_text, STATS_PENDING);
        join_match(&mut state, None);
        assert_eq!(state.status_text, STATS_PENDING);
    }

    #[test]
    fn bug028_bug056_lan_clients_see_the_hosts_cpu_levels_and_launch_with_its_rules() {
        let mut host_state = LobbyState::new(Vec::new(), "data/scenarios/mp/2p_x/x.sgb", true);
        host_state.host_bind_addr = "127.0.0.1:0".into();
        host_state.lobby.slots[1].controller = SlotController::TacticalAi;
        // A free seat for the LAN client.
        host_state.lobby.slots.push(LobbySlot {
            player_id: 3,
            team: 0,
            faction_code: "aef".into(),
            controller: SlotController::Empty,
            ready: false,
            ai_level: poz2_net::default_ai_level(),
            client_version: String::new(),
            ai_persona: String::new(),
            commanders: Vec::new(),
            bulletins: Vec::new(),
        });
        let human = host_state.lobby.slots[0].player_id;
        let cpu = host_state.lobby.slots[1].player_id;
        host_state.profiles.set_seat_ai_level(cpu, 17);
        let rules = poz2_sim::MatchRules {
            allow_resource_transfer: true,
            resource_transfer_tax_pct: 37,
            allow_unit_transfer: true,
            ..poz2_sim::MatchRules::default()
        };
        assert!(host_state.set_match_rules(rules.clone()));
        host_match(&mut host_state);
        let addr = match &host_state.net {
            NetMode::Host(host) => {
                // Bound with the host's rules and CPU levels already in the lobby.
                assert_eq!(host.lobby().rules, rules.sanitized());
                assert_eq!(host.lobby().slots[1].ai_level, 17);
                host.local_addr().unwrap().to_string()
            }
            _ => panic!("hosting failed: {}", host_state.status_text),
        };

        // A level change on the host reaches its NetHost lobby.
        host_state.profiles.set_seat_ai_level(cpu, 4);
        poll_network(&mut host_state);
        let NetMode::Host(host) = &host_state.net else { unreachable!() };
        assert_eq!(host.lobby().slots[1].ai_level, 4);

        // A client shows the host's level, not its own saved one, and its rules.
        let mut client_state = LobbyState::new(Vec::new(), "data/scenarios/mp/2p_x/x.sgb", true);
        client_state.net = NetMode::Client {
            client: NetClient::connect(&addr, "Bob", None).unwrap(),
            assigned_player_id: None,
            rejoin_token: None,
        };
        assert_eq!(client_state.profiles.seat_ai_level(cpu), AiLevel::DEFAULT);
        poll_until(&mut client_state, "host lobby", |s| {
            s.lobby.slots.get(1).is_some_and(|seat| seat.ai_level == 4)
        });
        assert_eq!(ai_level_label(&client_state, 1), format!("Lvl 4 ({})", ai_level_tier(4)));
        assert_eq!(client_state.ai_levels_for(&client_state.lobby).get(&cpu), Some(&4));
        assert_eq!(client_state.lobby.rules, rules.sanitized());

        // A rule change mid-lobby reaches the client at once.
        let annihilation = poz2_sim::MatchRules {
            victory_mode: poz2_sim::VictoryMode::Annihilation,
            team_start_pick: true,
            ..rules.clone()
        };
        assert!(host_state.set_match_rules(annihilation.clone()));
        poll_until(&mut client_state, "new rules", |s| {
            s.lobby.rules.victory_mode == poz2_sim::VictoryMode::Annihilation
        });

        // Team Pick starts claimed in the lobby ride the match start as sim players.
        host_state.claim_start_spot(1);
        assert_eq!(host_state.lobby.start_picks, vec![(human, 1)], "{}", host_state.status_text);
        no_countdown(&host_state);
        launch_local_or_host(&mut host_state);
        let req = host_state.pending_launch.as_ref().expect("host launch");
        let launch = req.lobby.rules.clone();
        assert!(launch.team_start_assignments.contains(&(0, 1)), "{:?}", launch.team_start_assignments);
        poll_until(&mut client_state, "match start", |s| s.pending_launch.is_some());
        let client_req = client_state.pending_launch.as_ref().unwrap();
        assert_eq!(client_req.lobby.rules, launch);
        assert_eq!(client_req.ai_level(cpu).map(AiLevel::get), Some(4));
    }
}

/// BUG-144: the match menu's layout at real window sizes. Bevy lays the UI out against
/// the window's logical size divided by `UiScale` (`height / 1080`, times the "HUD Scale"
/// option), so these tests resolve every lobby node's width the way flexbox would at those
/// sizes and prove no button label spills out of its button and no row is wider than the
/// panel that holds it.
#[cfg(test)]
mod bug144_lobby_layout_tests {
    use crate::ui_button::{Button, Interaction};
    use super::*;
    use std::collections::HashMap;

    /// Logical UI width of a `w`x`h` window at `hud` HUD Scale, by `main.rs`'s formula.
    fn ui_width(w: f32, h: f32, hud: HudScale) -> f32 {
        w / crate::hud_scale::ui_scale_for(Vec2::new(w, h), hud, false)
    }

    /// 1080p, 1440p and 4K at every HUD Scale, plus 720p and 4:3 at the smallest UI scale.
    fn window_widths() -> Vec<(String, f32)> {
        let mut out = Vec::new();
        for (w, h) in [(1920.0, 1080.0), (2560.0, 1440.0), (3840.0, 2160.0)] {
            for hud in [HudScale::P75, HudScale::Auto, HudScale::P175] {
                out.push((format!("{w}x{h} hud {}", hud.label()), ui_width(w, h, hud)));
            }
        }
        out.push(("1280x720".into(), ui_width(1280.0, 720.0, HudScale::Auto)));
        out.push(("1024x768".into(), ui_width(1024.0, 768.0, HudScale::Auto)));
        out
    }

    fn px(v: Val) -> f32 {
        match v {
            Val::Px(p) => p,
            _ => 0.0,
        }
    }

    fn horiz(r: UiRect) -> f32 {
        px(r.left) + px(r.right)
    }

    /// Resolved outer widths, and each node's content (inner) width.
    #[derive(Default)]
    struct Layout {
        outer: HashMap<Entity, f32>,
        inner: HashMap<Entity, f32>,
        /// Rows whose fixed children and gaps exceed the row: (row, needed, available).
        overflows: Vec<(Entity, f32, f32)>,
    }

    fn children_of(world: &World, e: Entity) -> Vec<Entity> {
        world
            .get::<Children>(e)
            .map(|c| c.iter().collect())
            .unwrap_or_default()
    }

    /// Width a node takes at its natural size (Auto, not growing).
    fn intrinsic(world: &World, e: Entity) -> f32 {
        let Some(node) = world.get::<Node>(e) else { return 0.0 };
        if let Val::Px(w) = node.width {
            return w;
        }
        let chrome = horiz(node.border) + horiz(node.padding);
        if let (Some(text), Some(font)) = (world.get::<Text>(e), world.get::<TextFont>(e)) {
            return label_width_px(&text.0, crate::engine_helpers::font_px(font)) + chrome;
        }
        let kids: Vec<Entity> = children_of(world, e)
            .into_iter()
            .filter(|c| {
                world
                    .get::<Node>(*c)
                    .is_some_and(|n| n.position_type != PositionType::Absolute)
                    && world.get::<OnlyIn>(*c) != Some(&OnlyIn::Flat)
            })
            .collect();
        let row = matches!(node.flex_direction, FlexDirection::Row | FlexDirection::RowReverse);
        let widths = kids.iter().map(|c| intrinsic(world, *c));
        let content = if row {
            widths.sum::<f32>() + px(node.column_gap) * kids.len().saturating_sub(1) as f32
        } else {
            widths.fold(0.0, f32::max)
        };
        content + chrome
    }

    fn resolve(world: &World, e: Entity, outer: f32, lay: &mut Layout) {
        let Some(node) = world.get::<Node>(e) else { return };
        let outer = match node.max_width {
            Val::Px(m) => outer.min(m),
            _ => outer,
        };
        lay.outer.insert(e, outer);
        let inner = (outer - horiz(node.border) - horiz(node.padding)).max(0.0);
        lay.inner.insert(e, inner);
        let padding_box = outer - horiz(node.border);
        let kids = children_of(world, e);
        let row = matches!(node.flex_direction, FlexDirection::Row | FlexDirection::RowReverse);
        let stretch = matches!(node.align_items, AlignItems::Stretch | AlignItems::Default);
        let mut flow = Vec::new();
        for kid in kids {
            let Some(child) = world.get::<Node>(kid) else { continue };
            // The lobby is spawned as steel has it: what only the flat themes show takes no room.
            if child.display == Display::None && world.get::<OnlyIn>(kid) == Some(&OnlyIn::Flat) {
                continue;
            }
            if child.position_type == PositionType::Absolute {
                let w = match child.width {
                    Val::Px(p) => p,
                    Val::Percent(p) => p / 100.0 * padding_box,
                    _ => intrinsic(world, kid),
                };
                resolve(world, kid, w, lay);
            } else {
                flow.push(kid);
            }
        }
        if row {
            let gap = px(node.column_gap) * flow.len().saturating_sub(1) as f32;
            let mut fixed = 0.0;
            let mut grow = 0.0;
            let mut widths: Vec<Option<f32>> = Vec::new();
            for kid in &flow {
                let child = world.get::<Node>(*kid).unwrap();
                let w = match child.width {
                    Val::Px(p) => Some(p),
                    Val::Percent(p) => Some(p / 100.0 * inner),
                    _ if child.flex_grow > 0.0 => None,
                    _ => Some(intrinsic(world, *kid)),
                };
                match w {
                    Some(w) => fixed += w,
                    None => grow += child.flex_grow,
                }
                widths.push(w);
            }
            if fixed + gap > inner + 0.5 {
                lay.overflows.push((e, fixed + gap, inner));
            }
            let free = (inner - fixed - gap).max(0.0);
            for (kid, w) in flow.iter().zip(widths) {
                let child = world.get::<Node>(*kid).unwrap();
                let w = w.unwrap_or_else(|| free * child.flex_grow / grow.max(f32::EPSILON));
                resolve(world, *kid, w, lay);
            }
        } else {
            for kid in flow {
                let child = world.get::<Node>(kid).unwrap();
                let w = match child.width {
                    Val::Px(p) => p,
                    Val::Percent(p) => p / 100.0 * inner,
                    _ if stretch => inner,
                    _ => intrinsic(world, kid).min(inner),
                };
                if w > inner + 0.5 {
                    lay.overflows.push((kid, w, inner));
                }
                resolve(world, kid, w, lay);
            }
        }
    }

    fn spawn_menu() -> World {
        use bevy::ecs::world::CommandQueue;
        let mut world = World::new();
        let state = LobbyState::new(Vec::new(), "maps/test.sgb", true);
        let icons = UiIconBank::default();
        let mut queue = CommandQueue::default();
        {
            let mut commands = Commands::new(&mut queue, &world);
            spawn_lobby_overlay(&mut commands, &state, &icons);
        }
        queue.apply(&mut world);
        world
    }

    fn single<T: Component>(world: &mut World) -> Entity {
        let found: Vec<Entity> = world.query_filtered::<Entity, With<T>>().iter(world).collect();
        assert_eq!(found.len(), 1, "expected one {}", std::any::type_name::<T>());
        found[0]
    }

    fn layout_at(world: &mut World, viewport: f32) -> Layout {
        let root = single::<LobbyRoot>(world);
        // M81: what `sync_lobby_sidebar_width` does in a window this wide.
        let sidebar_w = lobby_sidebar_width(viewport);
        let sidebar = single::<LobbySidebar>(world);
        world.get_mut::<Node>(sidebar).unwrap().width = Val::Px(sidebar_w);
        let mut lay = Layout::default();
        resolve(world, root, viewport, &mut lay);
        lay
    }

    /// Every text under the roster area and the sidebar, with its spawned text.
    fn menu_texts(world: &mut World) -> Vec<Entity> {
        let mut out = Vec::new();
        let mut stack = vec![single::<LobbyRosterArea>(world), single::<LobbySidebar>(world)];
        while let Some(e) = stack.pop() {
            // The arrows of the flat themes are not shown in steel, which this lobby is spawned as.
            if world.get::<Text>(e).is_some() && world.get::<OnlyIn>(e) != Some(&OnlyIn::Flat) {
                out.push(e);
            }
            stack.extend(children_of(world, e));
        }
        out
    }

    /// The button a label sits in (itself, its parent or the caption overlay's parent).
    fn owning_button(world: &World, text: Entity) -> Option<Entity> {
        let mut e = text;
        for _ in 0..3 {
            let parent = world.get::<ChildOf>(e)?.parent();
            if world.get::<Button>(parent).is_some() {
                return Some(parent);
            }
            e = parent;
        }
        None
    }

    /// Every value a role-driven button label can show, worst cases included.
    fn dynamic_values(world: &World, text: Entity) -> Option<Vec<String>> {
        if let Some(role) = world.get::<LobbyTextRole>(text) {
            let values: Vec<String> = match role {
                LobbyTextRole::Faction(_) => ["sov", "ger", "aef", "west_german", "british"]
                    .iter()
                    .map(|c| faction_label(c).to_string())
                    .collect(),
                LobbyTextRole::Controller(_) => [
                    SlotController::Human { name: "x".into(), connected: true },
                    SlotController::TacticalAi,
                    SlotController::Empty,
                ]
                .iter()
                .map(|c| controller_label(c).to_string())
                .chain(["Computer (LLM)".to_string()])
                .collect(),
                LobbyTextRole::Archetype(_) => {
                    let styles = ai_personas::all_personas().map(|general| general.style.to_string());
                    styles.chain(["Standard AI (Balanced)".into(), RANDOM_GENERAL_LABEL.into()]).collect()
                }
                LobbyTextRole::AiLevel(_) => (1..=20u8)
                    .map(|l| format!("Lvl {l} ({})", ai_level_tier(l)))
                    .collect(),
                LobbyTextRole::ModsButton => vec!["MODS".into(), "MODS (99)".into()],
                LobbyTextRole::RoomSize => vec!["SIZE: 4v4".into()],
                LobbyTextRole::Start => {
                    ["START MATCH", "Ready Up", "Ready [x]", "Waiting for Host", "CANCEL START", "NOT READY"].map(String::from).to_vec()
                }
                other => panic!("no worst-case labels for lobby button role {other:?}"),
            };
            return Some(values);
        }
        None
    }

    #[test]
    fn bug144_label_helpers_measure_and_shrink() {
        // PT Serif Bold draws "Select Map" 5.36 em wide; the class widths may only round up.
        let width = label_width_px("Select Map", 10.0);
        assert!((53.0..62.0).contains(&width), "{width}");
        // The longest line counts.
        assert_eq!(label_width_px("ab\nabcd", 10.0), label_width_px("abcd", 10.0));
        assert_eq!(label_width_px("", 13.0), 0.0);
        // Already fits: keeps its size.
        assert_eq!(fit_label_font("Mods", 13.0, 200.0, 9.0), 13.0);
        // Too wide: the largest size that fits.
        let f = fit_label_font("Resource Transfers", 10.0, 90.0, 6.0);
        assert!(label_width_px("Resource Transfers", f) <= 90.0 && f < 10.0);
        // Never below the floor.
        assert_eq!(fit_label_font(&"W".repeat(200), 12.0, 50.0, 9.0), 9.0);
    }

    #[test]
    fn bug144_hover_and_press_restyle_buttons_in_brass() {
        let (bg, edge) = (ROW_BG, STEEL_EDGE);
        assert_eq!(button_hover_style(bg, edge, Interaction::None), (bg, edge));
        let (hover_bg, hover_edge) = button_hover_style(bg, edge, Interaction::Hovered);
        assert_eq!(hover_edge, MILITARY_BRASS);
        assert!(hover_bg.to_srgba().red > bg.to_srgba().red, "hover lifts the fill");
        let (press_bg, _) = button_hover_style(bg, edge, Interaction::Pressed);
        assert!(press_bg.to_srgba().red < bg.to_srgba().red, "pressed darkens the fill");
        // A transparent button stays transparent.
        let clear = Color::NONE;
        assert_eq!(button_hover_style(clear, edge, Interaction::Hovered).0, clear);
    }

    #[test]
    fn bug144_retail_palette_is_exact() {
        let hex = |c: Color| {
            let s = c.to_srgba();
            (
                (s.red * 255.0).round() as u8,
                (s.green * 255.0).round() as u8,
                (s.blue * 255.0).round() as u8,
            )
        };
        assert_eq!(hex(GUNMETAL_DEEP), (0x12, 0x16, 0x1c));
        assert_eq!(hex(GUNMETAL_PANEL), (0x1b, 0x21, 0x2a));
        assert_eq!(hex(WEATHERED_STEEL), (0x3a, 0x45, 0x54));
        assert_eq!(hex(MILITARY_BRASS), (0xc8, 0x9b, 0x3c));
        assert_eq!(hex(ALLIED_STEEL_BLUE), (0x4d, 0x7e, 0xa8));
        assert_eq!(hex(AXIS_CRIMSON_RUST), (0xa6, 0x44, 0x3d));
        assert_eq!(STEEL_EDGE, WEATHERED_STEEL);
        assert_eq!(ALLIES, ALLIED_STEEL_BLUE);
        assert_eq!(AXIS, AXIS_CRIMSON_RUST);
    }

    #[test]
    fn bug144_two_columns_rosters_left_sidebar_right_start_at_the_bottom() {
        let mut world = spawn_menu();
        let area = single::<LobbyRosterArea>(&mut world);
        let sidebar = single::<LobbySidebar>(&mut world);
        // Rosters then sidebar, side by side in one row.
        let left = world.get::<ChildOf>(area).unwrap().parent();
        let body = world.get::<ChildOf>(left).unwrap().parent();
        assert_eq!(world.get::<ChildOf>(sidebar).unwrap().parent(), body);
        assert_eq!(world.get::<Node>(body).unwrap().flex_direction, FlexDirection::Row);
        let order = children_of(&world, body);
        let pos = |e| order.iter().position(|x| *x == e).unwrap();
        assert!(pos(left) < pos(sidebar), "rosters left, sidebar right");
        // Team 1 | VS | Team 2.
        let mut columns: Vec<(Entity, u8)> = world
            .query::<(Entity, &LobbyRosterColumn)>()
            .iter(&world)
            .map(|(e, c)| (e, c.0))
            .collect();
        columns.sort_by_key(|c| c.1);
        assert_eq!(columns.iter().map(|c| c.1).collect::<Vec<_>>(), vec![0, 1]);
        let roster = children_of(&world, area);
        assert_eq!(roster.len(), 3);
        // Each column stands in its own riveted frame.
        for (frame, (column, _)) in [roster[0], roster[2]].into_iter().zip(&columns) {
            assert_eq!(world.get::<Chrome>(frame), Some(&Chrome::Plate(Plate::RivetedFrame)));
            assert_eq!(children_of(&world, frame), [*column]);
        }
        // Team headers in the team colours.
        let headers: Vec<(u8, Color)> = world
            .query::<(&LobbyTeamHeader, &BackgroundColor)>()
            .iter(&world)
            .map(|(h, bg)| (h.0, bg.0))
            .collect();
        assert_eq!(headers.len(), 2);
        for (team, bg) in headers {
            let want = if team == 0 { ALLIES } else { AXIS };
            assert_eq!(bg.to_srgba().with_alpha(1.0), want.to_srgba());
        }
        // Sidebar order: the map's name and Change Map, the map, the rules in one line, what
        // scrolls, and the pinned footer with Start (BUG-225, BUG-269).
        let side = children_of(&world, sidebar);
        let holds = |world: &World, root: Entity, hit: &dyn Fn(Entity) -> bool| {
            let mut stack = vec![root];
            while let Some(x) = stack.pop() {
                if hit(x) {
                    return true;
                }
                stack.extend(children_of(world, x));
            }
            false
        };
        let place = |what: &str, hit: &dyn Fn(Entity) -> bool| {
            side.iter().position(|e| holds(&world, *e, hit)).unwrap_or_else(|| panic!("{what} in the sidebar"))
        };
        let is_button = |x: Entity, want: LobbyButton| world.get::<LobbyButton>(x) == Some(&want);
        let order = [
            place("Change Map", &|x| is_button(x, LobbyButton::OpenMap)),
            place("the map", &|x| world.get::<LobbyMinimapImage>(x).is_some()),
            place("Match Rules", &|x| is_button(x, LobbyButton::OpenRules)),
            place("the scrolling middle", &|x| world.get::<ListScroll>(x) == Some(&ListScroll::Sidebar)),
            place("the footer", &|x| world.get::<LobbySidebarFooter>(x).is_some()),
        ];
        assert!(order.is_sorted() && order[0] == 0, "{order:?}");
        assert!(
            !side.iter().any(|e| holds(&world, *e, &|x| world.get::<LobbyRuleRow>(x).is_some())),
            "the rules themselves have a sheet of their own"
        );
        let [_, map, _, middle, footer] = order;
        for fixed in [0, map, order[2]] {
            assert_eq!(world.get::<Node>(side[fixed]).unwrap().flex_shrink, 0.0, "part {fixed} is squeezed");
        }
        assert_eq!(footer + 1, side.len(), "the footer is the sidebar's last child (BUG-225)");
        let mid_node = world.get::<Node>(side[middle]).unwrap();
        assert!(mid_node.flex_grow > 0.0, "the middle fills the sidebar, pushing the footer down");
        assert_eq!(mid_node.overflow, Overflow::scroll_y());
        assert_eq!(world.get::<Node>(side[footer]).unwrap().flex_shrink, 0.0);
        let foot = children_of(&world, side[footer]);
        assert!(world.get::<match_pane::LobbyStartWarning>(foot[0]).is_some(), "the warning stands over Start");
        let buttons: Vec<Option<&LobbyButton>> = foot[1..].iter().map(|e| world.get::<LobbyButton>(*e)).collect();
        assert_eq!(
            buttons,
            [LobbyButton::Resume, LobbyButton::StartDraft, LobbyButton::Start].each_ref().map(Some),
            "Start is the last control (BUG-225)"
        );
        let start_node = world.get::<Node>(foot[3]).unwrap();
        assert_eq!(start_node.width, Val::Percent(100.0));
        assert!(px(start_node.height) >= 50.0, "Start is the bold primary button");
    }

    /// The lobby is for this match: the ways to other matches are on the main menu, and the
    /// ones by address in the Custom Matches window.
    #[test]
    fn the_match_lobby_holds_nothing_but_the_match() {
        use online::{M78Button, M78Layer};
        let mut world = spawn_menu();
        let mut shown = Vec::new();
        let mut stack = vec![single::<LobbyRosterArea>(&mut world), single::<LobbySidebar>(&mut world)];
        stack[0] = world.get::<ChildOf>(stack[0]).unwrap().parent();
        while let Some(e) = stack.pop() {
            shown.push(e);
            stack.extend(children_of(&world, e));
        }
        for e in &shown {
            let lobby = world.get::<LobbyButton>(*e);
            assert!(!matches!(lobby, Some(LobbyButton::Host | LobbyButton::Join | LobbyButton::JoinAddr | LobbyButton::OpenReplays)));
            let online = world.get::<M78Button>(*e);
            assert!(online.is_none_or(|b| matches!(b, M78Button::CopyCode | M78Button::HostP2p)), "{online:?}");
            // The start pins on the map are the only ones of the older panels left.
            let m41 = world.get::<M41LobbyButton>(*e);
            assert!(m41.is_none_or(|b| matches!(b, M41LobbyButton::StartSpot(_))), "{m41:?}");
        }
        let bar = single::<match_pane::LobbyUtilityBar>(&mut world);
        let captions: Vec<String> = children_of(&world, bar)
            .iter()
            .map(|b| world.get::<Text>(children_of(&world, *b)[0]).unwrap().0.clone())
            .collect();
        // The second way out shows itself in a server's room, in the place of the first.
        assert_eq!(captions, ["MAIN MENU", "LEAVE", "OPTIONS", "HOTKEYS", "MODS", "ENCYCLOPEDIA", "-", "SIZE"]);

        let layers: Vec<(Entity, M78Layer)> = world.query::<(Entity, &M78Layer)>().iter(&world).map(|(e, l)| (e, *l)).collect();
        let browser = layers.iter().find(|(_, layer)| *layer == M78Layer::Browser).unwrap().0;
        let (mut stack, mut found, mut servers) = (vec![browser], Vec::new(), Vec::new());
        while let Some(e) = stack.pop() {
            found.extend(world.get::<LobbyButton>(e).copied());
            servers.extend(world.get::<M41LobbyButton>(e).copied());
            stack.extend(children_of(&world, e));
        }
        for wanted in [LobbyButton::Host, LobbyButton::Join, LobbyButton::JoinAddr] {
            assert!(found.contains(&wanted), "{wanted:?}");
        }
        for wanted in [M41LobbyButton::ServerAddr, M41LobbyButton::ServerConnect, M41LobbyButton::ServerSelfHost, M41LobbyButton::OpenDraft] {
            assert!(servers.contains(&wanted), "{wanted:?}");
        }
    }

    #[test]
    fn bug144_every_control_stays_wired() {
        let mut world = spawn_menu();
        let buttons: Vec<LobbyButton> =
            world.query::<&LobbyButton>().iter(&world).copied().collect();
        for wanted in [
            LobbyButton::Start,
            LobbyButton::Resume,
            LobbyButton::Host,
            LobbyButton::Join,
            LobbyButton::JoinAddr,
            LobbyButton::OpenMap,
            LobbyButton::OpenMods,
            LobbyButton::OpenRules,
            LobbyButton::ResetRules,
            LobbyButton::CloseRules,
            LobbyButton::SwapSides,
            LobbyButton::RoomSize,
            LobbyButton::RoomSizeDown,
            LobbyButton::LeaveRoom,
            LobbyButton::AddCpu(0),
            LobbyButton::AddCpu(1),
        ] {
            assert!(buttons.contains(&wanted), "{wanted:?} lost its button");
        }
        for slot in 0..8u8 {
            for wanted in [
                LobbyButton::Team(slot),
                LobbyButton::Faction(slot),
                LobbyButton::Controller(slot),
                LobbyButton::Remove(slot),
                LobbyButton::Archetype(slot),
                LobbyButton::AiLevel(slot),
                LobbyButton::AiLevelDown(slot),
                LobbyButton::AiLevelUp(slot),
            ] {
                assert!(buttons.contains(&wanted), "{wanted:?} lost its button");
            }
        }
        let m41: Vec<M41LobbyButton> =
            world.query::<&M41LobbyButton>().iter(&world).copied().collect();
        for field in MatchRuleField::ALL {
            assert!(m41.contains(&M41LobbyButton::Rule(field)), "{field:?} rule lost");
        }
        for wanted in [
            M41LobbyButton::TransferTaxEdit,
            M41LobbyButton::MapSides,
            M41LobbyButton::Fog,
            M41LobbyButton::OpenDraft,
        ] {
            assert!(m41.contains(&wanted), "{wanted:?} lost its button");
        }
        assert_eq!(world.query::<&KeybindOpenButton>().iter(&world).count(), 1);
        // The lobby's own and the War Room's.
        assert_eq!(world.query::<&OptionsOpenButton>().iter(&world).count(), 2);
        // Milestone 65: the build stamp, the Report Bug button and the hidden banner.
        let stamps: Vec<String> = world
            .query_filtered::<&Text, With<LobbyVersionStamp>>()
            .iter(&world)
            .map(|t| t.0.clone())
            .collect();
        assert_eq!(stamps, vec![poz2_version::build_version_label()]);
        let report: Vec<FocusPolicy> = world
            .query_filtered::<&FocusPolicy, With<LobbyReportBugButton>>()
            .iter(&world)
            .copied()
            .collect();
        assert_eq!(report, vec![FocusPolicy::Block]);
        let banners: Vec<Display> = world
            .query_filtered::<&Node, With<LobbyVersionBanner>>()
            .iter(&world)
            .map(|n| n.display)
            .collect();
        assert_eq!(banners, vec![Display::None]);
        // Milestone 67: the banner's [Update & Restart] button, hidden until an
        // `update.json` makes the bundle able to update itself.
        let update_buttons: Vec<(Display, FocusPolicy)> = world
            .query_filtered::<(&Node, &FocusPolicy), With<crate::updater::LobbyUpdateRestartButton>>()
            .iter(&world)
            .map(|(n, f)| (n.display, *f))
            .collect();
        assert_eq!(update_buttons, vec![(Display::None, FocusPolicy::Block)]);
        // Every lobby button still blocks clicks from reaching the battlefield.
        for (b, focus) in world.query::<(&LobbyButton, &FocusPolicy)>().iter(&world) {
            assert_eq!(*focus, FocusPolicy::Block, "{b:?}");
        }
    }

    #[test]
    fn bug144_no_row_is_wider_than_its_panel_at_any_window_size() {
        let mut world = spawn_menu();
        let area = single::<LobbyRosterArea>(&mut world);
        let sidebar = single::<LobbySidebar>(&mut world);
        let mut menu = std::collections::HashSet::new();
        let mut stack = vec![area, sidebar];
        while let Some(e) = stack.pop() {
            menu.insert(e);
            stack.extend(children_of(&world, e));
        }
        for (name, viewport) in window_widths() {
            let lay = layout_at(&mut world, viewport);
            // The map takes its size from the window, see `sync_lobby_sidebar_width`.
            let sized = |e: &Entity| world.get::<LobbyMapFrame>(*e).is_some();
            // A label alone in its button is fitted to it, see `fit_lobby_button_labels`.
            let fitted = |e: &Entity| {
                let shown: Vec<_> = children_of(&world, *e).into_iter().filter(|c| world.get::<Node>(*c).unwrap().display != Display::None).collect();
                matches!(shown[..], [label] if world.get::<LobbyLabelFit>(label).is_some())
            };
            let bad: Vec<_> = lay.overflows.iter().filter(|(e, _, _)| menu.contains(e) && !sized(e) && !fitted(e)).collect();
            assert!(bad.is_empty(), "{name} ({viewport:.0} px): rows overflow: {bad:?}");
            assert_eq!(lay.outer[&sidebar], lobby_sidebar_width(viewport), "{name}: sidebar width");
            // M81: the wide sidebar everywhere but the 4:3 window.
            assert_eq!(lay.outer[&sidebar] == LOBBY_SIDEBAR_W, name != "1024x768", "{name}");
        }
    }

    #[test]
    fn bug144_every_button_label_fits_its_button_at_1080p_1440p_and_4k() {
        let mut world = spawn_menu();
        let texts = menu_texts(&mut world);
        let mut checked = 0;
        for (name, viewport) in window_widths() {
            let lay = layout_at(&mut world, viewport);
            let mut problems = Vec::new();
            for &text in &texts {
                let spawned = world.get::<Text>(text).unwrap().0.clone();
                let base = crate::engine_helpers::font_px(world.get::<TextFont>(text).unwrap());
                let button = owning_button(&world, text);
                // Loadout chips ellipsize their own two-line captions, and the Team Pick
                // flags on the minimap hang their tooltip under the flag on purpose.
                if button.is_some_and(|b| {
                    matches!(world.get::<LobbyButton>(b), Some(LobbyButton::LoadoutChip { .. }))
                        || matches!(
                            world.get::<M41LobbyButton>(b),
                            Some(M41LobbyButton::StartSpot(_))
                        )
                }) {
                    continue;
                }
                let Some(button) = button else {
                    // Headers and rule labels: static text inside its own cell.
                    if world.get::<LobbyTextRole>(text).is_some() || spawned.is_empty() {
                        continue;
                    }
                    let parent = world.get::<ChildOf>(text).unwrap().parent();
                    let avail = lay.inner[&parent];
                    if label_width_px(&spawned, base) > avail + 0.5 {
                        problems.push(format!("label {spawned:?} {base}px > {avail:.0}px"));
                    }
                    checked += 1;
                    continue;
                };
                assert!(
                    world.get::<LobbyLabelFit>(text).is_some(),
                    "{spawned:?} has no label fitter"
                );
                assert_eq!(
                    world.get::<TextLayout>(text).map(|l| l.linebreak),
                    Some(LineBreak::NoWrap),
                    "{spawned:?} may wrap out of its button"
                );
                assert_eq!(
                    world.get::<Node>(button).unwrap().overflow,
                    Overflow::clip(),
                    "button of {spawned:?} does not clip"
                );
                let avail = lay.inner[&button];
                match dynamic_values(&world, text) {
                    // Static labels fit at their designed size: no shrinking needed.
                    None => {
                        if label_width_px(&spawned, base) > avail + 0.5 {
                            problems.push(format!(
                                "{spawned:?} {base}px needs {:.0}px, button has {avail:.0}px",
                                label_width_px(&spawned, base)
                            ));
                        }
                    }
                    // Live labels fit once the fitter has sized them, never below the floor.
                    Some(values) => {
                        for value in values {
                            // Half a card in a 4:3 window is too narrow for the longest style, which
                            // the tooltip has in full.
                            if name == "1024x768" && matches!(world.get(text), Some(LobbyTextRole::Archetype(_))) && value.len() > 24 {
                                continue;
                            }
                            let size = fit_label_font(&value, base, avail, LOBBY_LABEL_MIN_FONT);
                            if label_width_px(&value, size) > avail + 0.5 {
                                problems.push(format!(
                                    "{value:?} needs {:.0}px at {size}px, button has {avail:.0}px",
                                    label_width_px(&value, size)
                                ));
                            }
                        }
                    }
                }
                checked += 1;
            }
            assert!(problems.is_empty(), "{name} ({viewport:.0} px):\n{}", problems.join("\n"));
        }
        assert!(checked > 100, "only {checked} labels checked");
    }

    /// M81: the Map Picker has no Confirm step. A click on a map makes it the match's map
    /// at once; Close, Esc and a click outside the panel all keep it.
    #[test]
    fn m81_map_picker_click_selects_at_once_and_closing_keeps_it() {
        let entry = |path: &str, name: &str, players: u32| MapCatalogEntry {
            scenario_path: path.to_string(),
            display_name: name.to_string(),
            max_players: players,
            is_winter: false,
            lobby_visible: true,
            vp_count: 3,
            fuel_count: 2,
            mun_count: 1,
            minimap_path: None,
        };
        let catalog = vec![
            entry("maps/duel.sgb", "Duel", 2),
            entry("maps/big.sgb", "Big Field", 6),
            entry("maps/huge.sgb", "Huge", 8),
            entry("maps/pair.sgb", "Pair", 4),
        ];
        let mut state = LobbyState::new(catalog, "maps/duel.sgb", true);
        let row_of = |state: &LobbyState, path: &str| -> u8 {
            let maps = filtered_maps(state);
            let index = maps.iter().position(|map| map.scenario_path == path).expect("listed");
            assert_eq!(index / PAGE_SIZE, state.page, "on the open page");
            (index % PAGE_SIZE) as u8
        };

        // --- Click: selected at once, and the picker stays open for more browsing.
        apply_button(&mut state, LobbyButton::OpenMap);
        assert!(state.map_modal_open);
        let row = row_of(&state, "maps/big.sgb");
        apply_button(&mut state, LobbyButton::Map(row));
        assert_eq!(state.selected_map_path, "maps/big.sgb", "no Confirm needed");
        assert_eq!(state.lobby.map_path, "maps/big.sgb");
        assert_eq!(state.draft_map_path, "maps/big.sgb");
        assert_eq!(state.lobby.slots.len(), 6, "the roster follows the map");
        assert!(state.map_modal_open, "the picker stays open");
        // --- Close keeps it.
        apply_button(&mut state, LobbyButton::MapCancel);
        assert!(!state.map_modal_open);
        assert_eq!(state.selected_map_path, "maps/big.sgb");
        assert_eq!(state.lobby.map_path, "maps/big.sgb");

        // --- Esc keeps it.
        apply_button(&mut state, LobbyButton::OpenMap);
        let row = row_of(&state, "maps/huge.sgb");
        apply_button(&mut state, LobbyButton::Map(row));
        assert_eq!(state.selected_map_path, "maps/huge.sgb");
        escape_stack::dismiss_escape(&mut state);
        assert!(!state.map_modal_open);
        assert_eq!(state.selected_map_path, "maps/huge.sgb");
        assert_eq!(state.lobby.slots.len(), 8);

        // --- A click outside the panel keeps it; a click inside is not "outside".
        apply_button(&mut state, LobbyButton::OpenMap);
        let row = row_of(&state, "maps/pair.sgb");
        apply_button(&mut state, LobbyButton::Map(row));
        let panel = Rect::from_center_size(Vec2::new(960.0, 540.0), Vec2::new(1100.0, 700.0));
        assert!(!map_picker_click_is_outside(panel, Vec2::new(960.0, 540.0)));
        assert!(!map_picker_click_is_outside(panel, Vec2::new(420.0, 200.0)));
        assert!(state.map_modal_open, "a click on the panel leaves the picker open");
        for outside in [Vec2::new(100.0, 540.0), Vec2::new(960.0, 40.0), Vec2::new(1800.0, 1000.0)] {
            assert!(map_picker_click_is_outside(panel, outside), "{outside:?}");
        }
        close_map_picker(&mut state);
        assert!(!state.map_modal_open);
        assert_eq!(state.selected_map_path, "maps/pair.sgb");
        assert_eq!(state.lobby.map_path, "maps/pair.sgb");
        assert_eq!(state.lobby.slots.len(), 4);

        // --- Clicking the map that is already selected changes nothing: the seats the
        // player set up since are not reset.
        add_cpu(&mut state, 0);
        let seats = state.lobby.slots.clone();
        apply_button(&mut state, LobbyButton::OpenMap);
        assert_eq!(state.draft_map_path, "maps/pair.sgb", "the picker opens on the match's map");
        let row = row_of(&state, "maps/pair.sgb");
        apply_button(&mut state, LobbyButton::Map(row));
        assert_eq!(state.lobby.slots, seats);
        // A row past the end of the list is no map and selects nothing.
        apply_button(&mut state, LobbyButton::Map(200));
        assert_eq!(state.selected_map_path, "maps/pair.sgb");
        apply_button(&mut state, LobbyButton::MapCancel);

        // --- Browsing position survives a selection (the player is still looking).
        apply_button(&mut state, LobbyButton::OpenMap);
        state.map_scroll_target = Some(321.0);
        let row = row_of(&state, "maps/duel.sgb");
        apply_button(&mut state, LobbyButton::Map(row));
        assert_eq!(state.selected_map_path, "maps/duel.sgb");
        assert_eq!((state.page, state.map_scroll_target), (0, Some(321.0)), "the list does not jump");

        // --- The menu itself: no Confirm button, a hint in its place, and Close.
        let mut world = spawn_menu();
        let buttons: Vec<LobbyButton> = world.query::<&LobbyButton>().iter(&world).copied().collect();
        assert!(!buttons.contains(&LobbyButton::MapAccept), "no Confirm button is spawned");
        assert_eq!(buttons.iter().filter(|b| **b == LobbyButton::MapCancel).count(), 1);
        let texts: Vec<String> = world.query::<&Text>().iter(&world).map(|t| t.0.clone()).collect();
        assert!(!texts.iter().any(|t| t.eq_ignore_ascii_case("confirm")), "no Confirm caption");
        assert!(texts.iter().any(|t| t == MAP_PICKER_HINT));
        single::<LobbyMapModalPanel>(&mut world);
        // The hint's two lines fit the 120 px column the Confirm button stood in.
        for line in MAP_PICKER_HINT.lines() {
            assert!(label_width_px(line, 12.0) <= 120.0, "{line:?}");
        }
    }

    #[test]
    fn bug144_fitter_shrinks_a_long_label_and_restores_a_short_one() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.add_systems(Update, fit_lobby_button_labels);
        let button = app
            .world_mut()
            .spawn((Button, LobbyButton::JoinAddr, Node::default(), ComputedNode::default()))
            .id();
        let label = app
            .world_mut()
            .spawn((
                Text::new("x"),
                TextFont {
                    font_size: FontSize::Px(13.0),
                    ..default()
                },
                LobbyLabelFit { base: 13.0 },
            ))
            .id();
        app.world_mut().entity_mut(button).add_child(label);
        // A zero-size (not yet laid out) button leaves the label alone.
        app.update();
        assert_eq!(app.world().get::<TextFont>(label).unwrap().font_size, FontSize::Px(13.0));
        // Lay the button out 100px wide by hand (no window in the test).
        let mut computed = ComputedNode::default();
        // `ComputedNode`'s fields are private to bevy_ui; set them through reflection.
        let mut dynamic = bevy::reflect::structs::DynamicStruct::default();
        dynamic.insert("size", Vec2::new(100.0, 30.0));
        dynamic.insert("inverse_scale_factor", 1.0f32);
        bevy::reflect::PartialReflect::apply(&mut computed, &dynamic);
        app.world_mut().entity_mut(button).insert(computed);
        // 11 capitals at 13px need 103px of the 100px button.
        app.world_mut().get_mut::<Text>(label).unwrap().0 = "A".repeat(11);
        app.update();
        let shrunk = crate::engine_helpers::font_px(app.world().get::<TextFont>(label).unwrap());
        assert!((LOBBY_LABEL_MIN_FONT..13.0).contains(&shrunk));
        assert!(label_width_px(&"A".repeat(11), shrunk) <= 100.0);
        app.world_mut().get_mut::<Text>(label).unwrap().0 = "Mods".into();
        app.update();
        assert_eq!(app.world().get::<TextFont>(label).unwrap().font_size, FontSize::Px(13.0));
    }
}

#[cfg(test)]
mod m66_lane_c_options_tests {
    use super::*;

    /// M75b (BUG-225): "Allow Orders & Camera While Paused" is a lobby Match Rule, Off by
    /// default, synced in `MatchRules`; the local Options modal no longer carries it, and an
    /// `options.json` that still has the old key loads cleanly.
    #[test]
    fn bug225_orders_while_paused_is_a_match_rule_not_a_local_option() {
        let field = MatchRuleField::OrdersWhilePaused;
        assert!(MatchRuleField::ALL.contains(&field));
        assert_eq!(field.label(), "Orders & Camera While Paused");
        let mut rules = poz2_sim::MatchRules::default();
        assert!(!rules.allow_orders_while_paused);
        assert_eq!(match_rule_value_text(&rules, field), "Off");
        cycle_match_rule(&mut rules, field);
        assert!(rules.allow_orders_while_paused);
        assert_eq!(match_rule_value_text(&rules, field), "On");
        cycle_match_rule(&mut rules, field);
        assert!(!rules.allow_orders_while_paused);

        let dir = std::env::temp_dir().join(format!("poz2-m66-options-{}", std::process::id()));
        let path = dir.join("options.json");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(&path, r#"{"auto_vault": true, "allow_orders_while_paused": true}"#).unwrap();
        assert!(GameOptions::load_from(&path).auto_vault, "the old key is ignored, the rest loads");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// M77 (BUG-439): "Walk-in Trenches" is a synced lobby Match Rule, Off (retail) by
    /// default, and named in the rules summary only when On.
    #[test]
    fn bug439_walk_in_trenches_is_a_match_rule_off_by_default() {
        let field = MatchRuleField::WalkInTrenches;
        assert!(MatchRuleField::ALL.contains(&field));
        assert_eq!(field.label(), "Walk-in Trenches");
        let mut rules = poz2_sim::MatchRules::default();
        assert!(!rules.walk_in_trenches);
        assert_eq!(match_rule_value_text(&rules, field), "Off");
        cycle_match_rule(&mut rules, field);
        assert!(rules.walk_in_trenches);
        assert_eq!(match_rule_value_text(&rules, field), "On");
        let json = serde_json::to_string(&rules).unwrap();
        let back: poz2_sim::MatchRules = serde_json::from_str(&json).unwrap();
        assert!(back.walk_in_trenches, "the rule travels with MatchRules");
        cycle_match_rule(&mut rules, field);
        assert!(!rules.walk_in_trenches);
    }
}

/// BUG-269: Bevy's own UI layout (taffy and real text measurement, no GPU) of the
/// Custom Match screen, so the sidebar's heights are the ones a player sees.
#[cfg(test)]
mod bug269_sidebar_layout_tests {
    use crate::ui_button::Interaction;
    use super::*;
    use bevy::window::{ExitCondition, WindowResolution};

    /// The rejoin status at its longest: the retail line wraps, then three more.
    const REJOIN_STATUS: &str = "Rejoin available for data/scenarios/mp/8p_whiteball_express/8p_whiteball_express.sgb.\n\
        Host 10.10.100.20:17777 is holding seat 3 of 8.\n\
        The match is paused until you reconnect.\n\
        Press Resume Match to rejoin.";

    /// The lobby laid out in a headless `w`x`h` window at HUD Scale 1, with
    /// [`REJOIN_STATUS`] in the status line and Resume Match shown.
    fn laid_out_lobby(w: f32, h: f32) -> App {
        let mut app = App::new();
        app.add_plugins((
            MinimalPlugins,
            AssetPlugin::default(),
            bevy::window::WindowPlugin {
                primary_window: Some(Window {
                    resolution: WindowResolution::new(w as u32, h as u32).with_scale_factor_override(1.0),
                    ..default()
                }),
                exit_condition: ExitCondition::DontExit,
                close_when_requested: false,
                ..default()
            },
            TransformPlugin,
            bevy::input::InputPlugin,
            crate::engine_helpers::tests::CameraPlugin,
            ImagePlugin::default(),
            bevy::text::TextPlugin,
            bevy::picking::DefaultPickingPlugins,
            bevy::ui::UiPlugin,
            crate::ui_scroll::UiScrollPlugin,
            crate::ui_layout_fixes::UiLayoutFixesPlugin,
        ));
        app.init_asset::<TextureAtlasLayout>();
        let scale = crate::hud_scale::ui_scale_for(Vec2::new(w, h), HudScale::Auto, false);
        app.insert_resource(UiScale(scale));
        app.world_mut().spawn(Camera2d);
        let state = LobbyState::new(Vec::new(), "maps/test.sgb", true);
        {
            let mut commands = app.world_mut().commands();
            spawn_lobby_overlay(&mut commands, &state, &UiIconBank::default());
        }
        app.world_mut().flush();
        let status = role_entity(&mut app, LobbyTextRole::Status);
        app.world_mut().get_mut::<Text>(status).unwrap().0 = REJOIN_STATUS.into();
        app.insert_resource(state);
        app.add_systems(Update, sync_lobby_sidebar_width);
        for _ in 0..3 {
            app.update();
        }
        app
    }

    /// The text of `role` in the sidebar: the status line is in the Custom Matches window too.
    fn role_entity(app: &mut App, role: LobbyTextRole) -> Entity {
        let mut stack = vec![marked::<LobbySidebar>(app)];
        while let Some(e) = stack.pop() {
            if app.world().get::<LobbyTextRole>(e) == Some(&role) {
                return e;
            }
            stack.extend(app.world().get::<Children>(e).into_iter().flatten());
        }
        panic!("{role:?} is not in the sidebar")
    }

    fn button_entity(app: &mut App, button: LobbyButton) -> Entity {
        app.world_mut()
            .query::<(Entity, &LobbyButton)>()
            .iter(app.world())
            .find(|(_, b)| **b == button)
            .map(|(e, _)| e)
            .expect("button spawned")
    }

    fn marked<T: Component>(app: &mut App) -> Entity {
        app.world_mut().query_filtered::<Entity, With<T>>().single(app.world()).unwrap()
    }

    /// Laid-out border box in physical window pixels.
    fn rect(app: &App, e: Entity) -> Rect {
        let node = app.world().get::<ComputedNode>(e).expect("laid out");
        let at = app.world().get::<UiGlobalTransform>(e).expect("placed");
        Rect::from_center_size(at.translation, node.size())
    }

    fn strictly_inside(inner: Rect, outer: Rect) -> bool {
        inner.min.x >= outer.min.x - 0.5
            && inner.max.x <= outer.max.x + 0.5
            && inner.min.y >= outer.min.y - 0.5
            && inner.max.y <= outer.max.y + 0.5
            && inner.height() > 1.0
    }

    /// M81, in Bevy's own layout with its real text measurement: the sidebar takes its
    /// wide form at 1080p, 1440p and 4K, every Match Rules label ends well short of its
    /// value button, the longest value sits inside its button, and a click outside the
    /// Select Map panel closes the picker while a click on it does not.
    #[test]
    fn m81_wide_sidebar_rules_and_map_picker_in_bevys_own_layout() {
        use bevy::input::{ButtonState, mouse::MouseButtonInput};
        for (w, h, wide) in [
            (1280.0, 720.0, true),
            (1920.0, 1080.0, true),
            (2560.0, 1440.0, true),
            (3840.0, 2160.0, true),
            (1024.0, 768.0, false),
        ] {
            let mut app = laid_out_lobby(w, h);
            app.insert_resource(LobbyState::new(Vec::new(), "maps/test.sgb", true));
            app.add_systems(Update, (sync_lobby_sidebar_width, close_map_picker_on_outside_click));
            // The longest value any rule shows, in every value button.
            let values: Vec<Entity> = app
                .world_mut()
                .query::<(Entity, &M41LobbyButton)>()
                .iter(app.world())
                .filter(|(_, button)| {
                    use M41LobbyButton::{Fog, MapSides, Rule, Spectating, TransferTaxEdit};
                    matches!(button, Rule(_) | MapSides | Spectating | Fog | TransferTaxEdit)
                })
                .map(|(e, _)| e)
                .collect();
            assert_eq!(values.len(), MatchRuleField::ALL.len() + 4, "every rule, the typed tax, the sides, the spectators and the fog");
            let rules_layer = app
                .world_mut()
                .query::<(Entity, &LobbyOverlayLayer)>()
                .iter(app.world())
                .find(|(_, layer)| matches!(layer, LobbyOverlayLayer::RulesSheet))
                .map(|(e, _)| e)
                .unwrap();
            app.world_mut().get_mut::<Node>(rules_layer).unwrap().display = Display::Flex;
            for &button in &values {
                let text = app.world().get::<Children>(button).unwrap()[0];
                app.world_mut().get_mut::<Text>(text).unwrap().0 = "Annihilation".into();
            }
            for _ in 0..3 {
                app.update();
            }
            let ui = crate::hud_scale::ui_scale_for(Vec2::new(w, h), HudScale::Auto, false);
            let sidebar = marked::<LobbySidebar>(&mut app);
            let side = rect(&app, sidebar);
            let want = if wide { LOBBY_SIDEBAR_W } else { LOBBY_SIDEBAR_NARROW_W };
            assert!((side.width() / ui - want).abs() < 1.0, "{w}x{h}: sidebar {} px", side.width() / ui);
            assert!(strictly_inside(side, Rect::new(0.0, 0.0, w, h)), "{w}x{h}: sidebar {side:?}");
            let sheet = marked::<LobbyRulesPanel>(&mut app);
            let sheet = rect(&app, sheet);
            assert!(strictly_inside(sheet, Rect::new(0.0, 0.0, w, h)), "{w}x{h}: rules sheet {sheet:?}");

            let rows: Vec<Entity> =
                app.world_mut().query_filtered::<Entity, With<LobbyRuleRow>>().iter(app.world()).collect();
            assert_eq!(rows.len(), values.len());
            for row in rows {
                let kids: Vec<Entity> = app.world().get::<Children>(row).unwrap().iter().collect();
                let (cell, button) = (kids[0], kids[1]);
                let label = app.world().get::<Children>(cell).unwrap()[0];
                let caption = app.world().get::<Text>(label).unwrap().0.clone();
                let (label_box, button_box) = (rect(&app, label), rect(&app, button));
                // Drawn text to button: the row's gap, and clear space besides. (This headless
                // app draws Bevy's built-in face, wider than the game's PT Serif.)
                let room = (button_box.min.x - label_box.max.x.max(rect(&app, cell).min.x)) / ui;
                assert!(room >= RULE_ROW_GAP - 0.5, "{w}x{h}: {caption:?} is {room} px from its button");
                assert!(label_box.width() > 10.0 && label_box.min.x >= sheet.min.x, "{w}x{h}: {caption:?}");
                assert!(button_box.max.x <= sheet.max.x + 0.5, "{w}x{h}: {caption:?} button leaves the sheet");
                assert!((button_box.width() / ui - RULE_VALUE_W).abs() < 1.0, "{w}x{h}: button {}", button_box.width() / ui);
                // The value's text inside its button, with a margin each side (wide).
                let value = rect(&app, app.world().get::<Children>(button).unwrap()[0]);
                let margin = (value.min.x - button_box.min.x).min(button_box.max.x - value.max.x) / ui;
                assert!(margin >= 12.0, "{w}x{h}: {caption:?} value margin {margin} px");
                // Rows do not touch: each button is shorter than the row pitch.
                // (Within a physical pixel's rounding at this UI scale.)
                assert!((button_box.height() / ui - RULE_VALUE_H).abs() <= 1.0 / ui + 0.1, "{w}x{h}: {caption:?} button {} px tall", button_box.height() / ui);
            }
            // In each of the two columns the rows are stacked with space between them.
            let mut places: Vec<(i32, f32)> =
                values.iter().map(|b| rect(&app, *b)).map(|r| (r.min.x.round() as i32, r.min.y / ui)).collect();
            places.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
            let standard = places.iter().filter(|(x, _)| *x == places[0].0).count();
            assert_eq!(standard, match_rules_sheet::STANDARD_RULES.len() + 1, "{w}x{h}: the short column");
            for pair in places.windows(2).filter(|pair| pair[0].0 == pair[1].0) {
                assert!(pair[1].1 - pair[0].1 >= RULE_VALUE_H + RULE_ROW_SPACING - 1.0 / ui, "{w}x{h}: rows {pair:?}");
            }
            app.world_mut().get_mut::<Node>(rules_layer).unwrap().display = Display::None;
            app.update();

            // --- The Map Picker: open it, as `OpenMap` and the layer sync do.
            let layer = app
                .world_mut()
                .query::<(Entity, &LobbyOverlayLayer)>()
                .iter(app.world())
                .find(|(_, layer)| matches!(layer, LobbyOverlayLayer::MapModal))
                .map(|(e, _)| e)
                .unwrap();
            let window = app.world_mut().query_filtered::<Entity, With<bevy::window::PrimaryWindow>>().single(app.world()).unwrap();
            let click = |app: &mut App, at: Vec2| {
                app.world_mut().get_mut::<Window>(window).unwrap().set_cursor_position(Some(at));
                for state in [ButtonState::Pressed, ButtonState::Released] {
                    app.world_mut().write_message(MouseButtonInput { button: MouseButton::Left, state, window });
                    app.update();
                }
            };
            // The click that opens the picker lands outside the panel, and is not a
            // click "outside the open picker".
            app.world_mut().get_mut::<Node>(layer).unwrap().display = Display::Flex;
            app.world_mut().resource_mut::<LobbyState>().map_modal_open = true;
            click(&mut app, Vec2::new(4.0, 4.0));
            assert!(app.world().resource::<LobbyState>().map_modal_open, "{w}x{h}: the opening click");
            let panel = marked::<LobbyMapModalPanel>(&mut app);
            let panel = rect(&app, panel);
            assert!(panel.width() > 300.0 * ui && panel.height() > 200.0 * ui, "{w}x{h}: panel {panel:?}");
            assert!(panel.min.x > 8.0 && panel.min.y > 8.0, "{w}x{h}: scrim shows round the panel: {panel:?}");
            // A click on the panel (choosing a map, scrolling the list) keeps it open.
            click(&mut app, panel.center());
            click(&mut app, panel.min + Vec2::splat(3.0));
            assert!(app.world().resource::<LobbyState>().map_modal_open, "{w}x{h}: a click on the panel");
            // A click on the scrim closes it, and the match's map stays as it was.
            click(&mut app, Vec2::new(panel.min.x * 0.5, panel.center().y));
            let lobby = app.world().resource::<LobbyState>();
            assert!(!lobby.map_modal_open, "{w}x{h}: a click outside closes the picker");
            assert_eq!(lobby.selected_map_path, "maps/test.sgb");
            assert_eq!(lobby.draft_map_path, lobby.selected_map_path);
        }
    }

    #[test]
    fn bug269_start_and_resume_stay_inside_the_sidebar_at_720p_1080p_1440p_and_4k() {
        for (w, h) in [(1280.0, 720.0), (1920.0, 1080.0), (2560.0, 1440.0), (3840.0, 2160.0)] {
            let mut app = laid_out_lobby(w, h);
            let sidebar = marked::<LobbySidebar>(&mut app);
            let start = button_entity(&mut app, LobbyButton::Start);
            let resume = button_entity(&mut app, LobbyButton::Resume);
            let status = role_entity(&mut app, LobbyTextRole::Status);
            let side = rect(&app, sidebar);
            let window = Rect::new(0.0, 0.0, w, h);
            let ui = crate::hud_scale::ui_scale_for(Vec2::new(w, h), HudScale::Auto, false);
            // The status really is four lines or more (13 px text, 1.2 line height).
            let line = 13.0 * 1.2 * ui;
            assert!(
                rect(&app, status).height() >= 4.0 * line - 1.0,
                "{w}x{h}: status only {:.0} px tall",
                rect(&app, status).height()
            );
            assert!(strictly_inside(side, window), "{w}x{h}: sidebar {side:?} leaves the window");
            for (name, e) in [("START", start), ("Resume Match", resume)] {
                let r = rect(&app, e);
                assert!(strictly_inside(r, side), "{w}x{h}: {name} {r:?} outside the sidebar {side:?}");
                assert!(strictly_inside(r, window), "{w}x{h}: {name} {r:?} off the window");
            }
            // Full size, Resume right above Start, Start on the sidebar's bottom padding.
            assert!((rect(&app, start).height() - match_pane::START_H * ui).abs() < 1.5, "{w}x{h}: Start squashed");
            assert!((rect(&app, resume).height() - 36.0 * ui).abs() < 1.5, "{w}x{h}: Resume squashed");
            assert!(rect(&app, resume).max.y <= rect(&app, start).min.y + 0.5);
            let pad = (LOBBY_PANEL_PAD + LOBBY_PANEL_BORDER) * ui;
            assert!(
                (side.max.y - pad - rect(&app, start).max.y).abs() < 1.5,
                "{w}x{h}: Start is not pinned to the sidebar's bottom"
            );
        }
    }

    #[test]
    fn bug269_the_sidebar_middle_scrolls_to_the_status_while_the_footer_stays_put() {
        let mut app = laid_out_lobby(1280.0, 720.0);
        let middle = app
            .world_mut()
            .query::<(Entity, &ListScroll)>()
            .iter(app.world())
            .find(|(_, k)| **k == ListScroll::Sidebar)
            .map(|(e, _)| e)
            .expect("sidebar scroller");
        let start = button_entity(&mut app, LobbyButton::Start);
        let status = role_entity(&mut app, LobbyTextRole::Status);
        let pinned = rect(&app, start);
        let view = rect(&app, middle);
        let seen = |app: &App| {
            let shown = rect(app, status);
            shown.max.y <= view.max.y + 1.0 && shown.min.y >= view.min.y - 1.0
        };
        assert!(seen(&app), "a rejoin notice has room at 720p: {:?} in {view:?}", rect(&app, status));
        // More than there is room for scrolls.
        let long = format!("{}\nthe last line", [REJOIN_STATUS; 4].join("\n"));
        app.world_mut().get_mut::<Text>(status).unwrap().0 = long;
        for _ in 0..2 {
            app.update();
        }
        assert!(rect(&app, status).max.y > view.max.y);
        // Scroll far past the end: layout clamps to the content, which ends at the status.
        app.world_mut().get_mut::<ScrollPosition>(middle).unwrap().y = 10_000.0;
        for _ in 0..2 {
            app.update();
        }
        let offset = app.world().get::<ScrollPosition>(middle).unwrap().y;
        assert!(offset > 0.0 && offset < 10_000.0, "clamped offset {offset}");
        let end = rect(&app, status).max.y;
        assert!(end <= view.max.y + 1.0 && end >= view.min.y, "the last line at {end} is outside the middle {view:?}");
        assert_eq!(rect(&app, start), pinned, "the footer never scrolls");
    }

    /// The lobby in Bevy's own layout with the systems that scroll it and shade its columns:
    /// a 1v1 with `cpus` more players in each team.
    fn scrolling_lobby(w: f32, h: f32, cpus: usize) -> App {
        let mut app = laid_out_lobby(w, h);
        app.init_resource::<PlayerControlState>();
        let mut state = LobbyState::new(Vec::new(), "maps/test.sgb", true);
        resize_slots(&mut state.lobby, 2 * (1 + cpus), "Player");
        for _ in 0..cpus {
            add_cpu(&mut state, 0);
            add_cpu(&mut state, 1);
        }
        if cpus > 0 {
            state.status_text = [REJOIN_STATUS; 4].join("\n");
        }
        app.insert_resource(state);
        app.add_systems(Update, (handle_lobby_ui_and_network, sync_team_panel_look).chain());
        for _ in 0..4 {
            app.update();
        }
        app
    }

    fn scroller(app: &mut App, kind: ListScroll) -> Entity {
        let mut lists = app.world_mut().query::<(Entity, &ListScroll)>();
        lists.iter(app.world()).find(|(_, k)| **k == kind).map(|(e, _)| e).expect("scroller")
    }

    fn offset_of(app: &App, e: Entity) -> f32 {
        app.world().get::<ScrollPosition>(e).unwrap().y
    }

    /// `notches` of the wheel, one a frame, with the pointer in the middle of `over`.
    /// Positive is down. Returns the offset after each.
    fn turn_wheel(app: &mut App, over: Entity, notches: i32) -> Vec<f32> {
        let at = rect(app, over).center();
        let window = marked::<bevy::window::PrimaryWindow>(app);
        app.world_mut().get_mut::<Window>(window).unwrap().set_physical_cursor_position(Some(at.as_dvec2()));
        (0..notches.abs())
            .map(|_| {
                let y = -notches.signum() as f32;
                app.world_mut().write_message(MouseWheel { phase: bevy::input::touch::TouchPhase::Moved, unit: MouseScrollUnit::Line, x: 0.0, y, window });
                app.update();
                offset_of(app, over)
            })
            .collect()
    }

    /// The lowest edge of the scroller's rows, leaving out its vignette and its tail.
    fn rows_end(app: &App, list: Entity) -> f32 {
        let world = app.world();
        let row = |e: &Entity| {
            world.get::<PanelScrollTail>(*e).is_none() && world.get::<team_panels::LobbyPanelVignette>(*e).is_none()
        };
        let rows = world.get::<Children>(list).unwrap().iter().filter(row);
        rows.filter(|e| !world.get::<ComputedNode>(*e).unwrap().is_empty())
            .map(|e| rect(app, e).max.y)
            .fold(f32::MIN, f32::max)
    }

    fn resize(app: &mut App, w: f32, h: f32) {
        let window = marked::<bevy::window::PrimaryWindow>(app);
        app.world_mut().get_mut::<Window>(window).unwrap().resolution.set(w, h);
        app.world_mut().write_message(bevy::window::WindowResized { window, width: w, height: h });
        for _ in 0..4 {
            app.update();
        }
    }

    /// A roster column and the sidebar's middle scroll until their last row is in view with
    /// a small margin, and no further however long the wheel turns.
    #[test]
    fn the_wheel_stops_at_the_end_of_a_roster_column_and_of_the_sidebar() {
        for kind in [ListScroll::Roster(0), ListScroll::Roster(1), ListScroll::Sidebar] {
            // A 4v4 on a low window: every panel has more than it can show.
            let mut app = scrolling_lobby(1280.0, 600.0, 3);
            let ui = app.world().resource::<UiScale>().0;
            let list = scroller(&mut app, kind);
            let went = turn_wheel(&mut app, list, 50);
            let end = *went.last().unwrap();
            assert!(end > 0.0, "{kind:?} scrolls");
            assert!(went.windows(2).all(|w| w[0] <= w[1]), "{kind:?} never jumps back: {went:?}");
            assert!(went[40..].iter().all(|o| *o == end), "{kind:?} stops: {went:?}");
            let left = (rect(&app, list).max.y - rows_end(&app, list)) / ui;
            assert!((24.0..=40.0).contains(&left), "{kind:?}: {left} px under the last row");
            for _ in 0..30 {
                app.update();
            }
            assert_eq!(offset_of(&app, list), end, "{kind:?} stays where it was left");
            assert_eq!(turn_wheel(&mut app, list, -50).last(), Some(&0.0), "{kind:?} goes back to the top");
        }
    }

    #[test]
    fn a_roster_column_whose_seats_all_fit_does_not_scroll() {
        let mut app = scrolling_lobby(1920.0, 1080.0, 0);
        for team in 0..2 {
            let list = scroller(&mut app, ListScroll::Roster(team));
            assert!(rows_end(&app, list) <= rect(&app, list).max.y, "team {team} fits");
            assert_eq!(turn_wheel(&mut app, list, 50), vec![0.0; 50], "team {team}");
        }
    }

    /// A panel left at its end is not stranded there when the end moves up.
    #[test]
    fn a_scrolled_panel_follows_its_end_when_the_window_grows_or_seats_go() {
        // A taller window.
        for kind in [ListScroll::Roster(0), ListScroll::Sidebar] {
            let mut app = scrolling_lobby(1280.0, 720.0, 3);
            let list = scroller(&mut app, kind);
            assert!(*turn_wheel(&mut app, list, 50).last().unwrap() > 0.0, "{kind:?}");
            resize(&mut app, 1280.0, 2400.0);
            assert_eq!(offset_of(&app, list), 0.0, "{kind:?}: everything fits now");
        }
        // Fewer seats.
        let mut app = scrolling_lobby(1280.0, 720.0, 3);
        let list = scroller(&mut app, ListScroll::Roster(0));
        let mut end = *turn_wheel(&mut app, list, 50).last().unwrap();
        let ui = app.world().resource::<UiScale>().0;
        for row in (1..4).rev() {
            remove_slot(&mut app.world_mut().resource_mut::<LobbyState>(), team_seat(0, row) as usize);
            for _ in 0..4 {
                app.update();
            }
            let now = offset_of(&app, list);
            assert!(now < end || now == 0.0, "seat {row} gone: {end} to {now}");
            let left = (rect(&app, list).max.y - rows_end(&app, list)) / ui;
            assert!(now == 0.0 || (24.0..=40.0).contains(&left), "{left} px under the last row");
            end = now;
        }
        assert_eq!(end, 0.0, "one seat fits");
    }

    /// The generals dropdown stops at its last general, and comes back when a shorter list
    /// takes its place.
    #[test]
    fn the_generals_dropdown_stops_at_its_last_row() {
        let mut app = scrolling_lobby(1920.0, 1080.0, 0);
        let list = marked::<ArchetypeListScroll>(&mut app);
        let open = |app: &mut App| {
            app.world_mut().resource_mut::<LobbyState>().archetype_menu_slot = Some(1);
            for _ in 0..4 {
                app.update();
            }
        };
        open(&mut app);
        assert!(!app.world().get::<ComputedNode>(list).unwrap().is_empty(), "the dropdown is open");
        app.world_mut().get_mut::<ScrollPosition>(list).unwrap().y = 10_000.0;
        for _ in 0..3 {
            app.update();
        }
        let ui = app.world().resource::<UiScale>().0;
        let rows: Vec<Entity> = app.world().get::<Children>(list).unwrap().iter().collect();
        let content = rows_end(&app, list) - rect(&app, rows[0]).min.y;
        let want = ((content - rect(&app, list).height()) / ui).max(0.0);
        assert!((offset_of(&app, list) - want).abs() <= 1.0, "{} of {want}", offset_of(&app, list));
        *app.world_mut().get_mut::<Interaction>(list).unwrap() = Interaction::Hovered;
        for _ in 0..50 {
            app.world_mut().write_message(MouseWheel {
                phase: bevy::input::touch::TouchPhase::Moved,
                unit: MouseScrollUnit::Line,
                x: 0.0,
                y: -1.0,
                window: Entity::PLACEHOLDER,
            });
            app.world_mut().run_schedule(Update);
            assert!(offset_of(&app, list) <= want + 1.0, "{} of {want}", offset_of(&app, list));
        }
        for row in &rows[3..] {
            app.world_mut().entity_mut(*row).despawn();
        }
        for _ in 0..3 {
            app.update();
        }
        assert_eq!(offset_of(&app, list), 0.0, "three generals fit");
    }

    #[test]
    fn bug269_the_wheel_finds_the_sidebar_middle_and_roster_columns_but_not_the_footer() {
        let mut app = laid_out_lobby(1280.0, 720.0);
        let rects: Vec<(ListScroll, Rect)> = app
            .world_mut()
            .query::<(Entity, &ListScroll)>()
            .iter(app.world())
            .map(|(e, k)| (e, *k))
            .collect::<Vec<_>>()
            .into_iter()
            .map(|(e, k)| (k, rect(&app, e)))
            .collect();
        let of = |kind: ListScroll| rects.iter().find(|(k, _)| *k == kind).unwrap().1;
        let middle = of(ListScroll::Sidebar);
        assert_eq!(panel_scroll_at(rects.clone(), middle.center()), Some(ListScroll::Sidebar));
        for team in 0..2 {
            let column = of(ListScroll::Roster(team));
            assert_eq!(panel_scroll_at(rects.clone(), column.center()), Some(ListScroll::Roster(team)));
        }
        let start = button_entity(&mut app, LobbyButton::Start);
        assert_eq!(panel_scroll_at(rects.clone(), rect(&app, start).center()), None, "the footer never scrolls");
        assert_eq!(panel_scroll_at(rects, Vec2::new(-5.0, -5.0)), None);
    }
}
