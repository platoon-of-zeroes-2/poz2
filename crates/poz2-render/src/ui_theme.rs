//! How the menus are dressed: one layout, three skins.
//!
//! A screen marks its root with [`ThemeRoot`], its sheets with a [`Skin`] and, where a plain
//! chip is not what it wants, its buttons with a [`ThemedButton`]. The systems of the lobby go
//! on writing the colours they always wrote ([`crate::lobby`]'s steel, brass and paper): those
//! say what a thing *is*, chosen, blocked, bad news, and the painter here has the last word on
//! how that looks in the theme the player picked ([`UiThemeId`], saved in `options.json`).
//! Another theme therefore shows on the next frame, without anything being built again.
//!
//! [`UiThemeId::ClassicGunmetal`] keeps the riveted plates of [`crate::ui_chrome`]. The other two
//! have no boxes: a screen over a wallpaper stands in the shade that falls in from its edges
//! ([`Veil`]), what is chosen is lit from below in brass, and only the one thing to press is a
//! piece of metal ([`UiKit`]). Paper is for what is read, a dossier or a comparison
//! ([`Skin::Dossier`]); it never lies over an open wallpaper.
//!
//! Headings and buttons are set in a bold condensed face that ships with the program and running
//! text in its wider sister ([`UiFonts`]). Under steel, the running text of the menus keeps the
//! game's own face; that of a match does not, for it is read in the middle of a fight ([`HudWindow`]).

use bevy::ecs::entity::EntityHashMap;
use bevy::prelude::*;
use bevy::asset::RenderAssetUsages;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use bevy::ui::UiSystems;
use bevy::ui::widget::NodeImageMode;
use serde::{Deserialize, Deserializer, Serialize};

use crate::accessibility::{Health, legible};
use crate::engine_helpers::font_px;
use crate::lobby::online::{BAD, GOOD, OFF_BG, STOP_BG, VETO_BG};
use crate::postgame;
use crate::typography::{BodyText, PaperText};
use crate::lobby::loadout_cards::BADGE_INK;
use crate::lobby::start_countdown::CANCEL_BG;
use crate::lobby::{
    BRASS, BRASS_DIM, BUTTON_TEXT, CRIMSON_BAR, DIM, EQUIPPED_BG, FIELD_BG, GO, GO_EDGE, GOLD, GameOptions, INK, LOBBY_LABEL_MIN_FONT,
    LOCKED_BG, LOCKED_TEXT, LobbyLabelFit, MAP_BED, MUTED, ONLINE, PANEL_BG, PAPER, ROW_BG, ROW_ON, STEEL_EDGE, VERSION_RED_EDGE, fit_label_font,
};
use crate::ui_button::{Button, Interaction};
use crate::ui_chrome::{Arrow, Chrome, ChromePaint, HIDDEN, NoChrome, Plate, Side, adopt_flat_boxes};

const PARCHMENT: &[u8] = include_bytes!("../assets/ui_kit/parchment.jpg");
const BRASS_PLATE: &[u8] = include_bytes!("../assets/ui_kit/btn_brass.jpg");
const CRIMSON_PLATE: &[u8] = include_bytes!("../assets/ui_kit/btn_crimson.jpg");
/// Barlow Condensed and Barlow, under the SIL Open Font License (`assets/fonts/OFL-Barlow.txt`).
const DISPLAY_FACE: &[u8] = include_bytes!("../assets/fonts/BarlowCondensed-Bold.ttf");
const STRONG_FACE: &[u8] = include_bytes!("../assets/fonts/BarlowCondensed-SemiBold.ttf");
const BODY_FACE: &[u8] = include_bytes!("../assets/fonts/Barlow-Regular.ttf");
const PAPER_FACE: &[u8] = include_bytes!("../assets/fonts/Barlow-Medium.ttf");
/// The frame of a metal plate, in pixels of its picture: it keeps its width on any button.
const PLATE_RIM: f32 = 11.0;

/// The look a player picks for the menus.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
pub enum UiThemeId {
    /// Smoked glass over the wallpaper, hairlines, antique brass.
    #[default]
    SmokedMinimal,
    /// Aged paper dossiers in a dark room.
    FieldManualParchment,
    /// Riveted steel, as the lobby is built.
    ClassicGunmetal,
}

/// By either of its names. Anything else, like a theme of a later version, is the default and
/// costs the player this one choice, not the file.
impl<'de> Deserialize<'de> for UiThemeId {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = serde_json::Value::deserialize(d)?;
        let named = |id: &Self, s: &str| format!("{id:?}").eq_ignore_ascii_case(s) || id.label().eq_ignore_ascii_case(s);
        Ok(v.as_str().and_then(|s| Self::ALL.into_iter().find(|id| named(id, s))).unwrap_or_default())
    }
}

impl UiThemeId {
    pub const ALL: [Self; 3] = [Self::SmokedMinimal, Self::FieldManualParchment, Self::ClassicGunmetal];

    pub fn label(self) -> &'static str {
        match self {
            Self::SmokedMinimal => "Smoked Minimal",
            Self::FieldManualParchment => "Field Manual Parchment",
            Self::ClassicGunmetal => "Classic Gunmetal",
        }
    }
}

/// The theme on screen.
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct UiTheme {
    pub id: UiThemeId,
}

impl UiTheme {
    /// The colours of what stands on `ground`.
    pub fn palette(self, ground: Ground) -> UiPalette {
        match (self.id, ground) {
            (UiThemeId::SmokedMinimal, Ground::Sheet | Ground::Dark) => UiPalette::smoked(),
            (UiThemeId::SmokedMinimal, Ground::Paper) => UiPalette::parchment(),
            (UiThemeId::FieldManualParchment, Ground::Sheet | Ground::Paper) => UiPalette::parchment(),
            (UiThemeId::FieldManualParchment, Ground::Dark) => UiPalette::parchment_night(),
            (UiThemeId::ClassicGunmetal, _) => UiPalette::gunmetal(),
        }
    }
}

/// What a text or a button stands on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Ground {
    /// A sheet of the theme, which may be paper.
    #[default]
    Sheet,
    /// A picture or a bar that is dark in every theme ([`DarkGround`]).
    Dark,
    /// A page that is paper in every flat theme ([`PaperGround`]).
    Paper,
}

/// Every colour of a theme.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UiPalette {
    /// Between the wallpaper and the sheets.
    pub scrim: Color,
    /// Between a screen and the window over it.
    pub shade: Color,
    /// The dark that falls in from the edges of a screen ([`Veil`]).
    pub veil: Color,
    pub panel: Color,
    /// A window over a screen: nothing of what is behind shows.
    pub window: Color,
    /// Recessed: a field, a row, a card.
    pub well: Color,
    pub well_lit: Color,
    pub hairline: Color,
    pub accent: Color,
    pub ink: Color,
    pub ink_soft: Color,
    pub ink_muted: Color,
    pub good: Color,
    pub bad: Color,
    /// The one thing to press and its ink. In a flat theme it is metal, of about this colour.
    pub go: Color,
    pub go_ink: Color,
    pub stop: Color,
    pub stop_ink: Color,
    /// Sheets are drawn with the aged paper.
    pub paper: bool,
    /// Sheets and buttons wear the plates of [`crate::ui_chrome`], in the lobby's own colours.
    pub riveted_plates: bool,
}

const fn rgb(hex: u32) -> Color {
    rgba(hex, 1.0)
}

const fn rgba(hex: u32, alpha: f32) -> Color {
    Color::srgba(((hex >> 16) & 0xff) as f32 / 255.0, ((hex >> 8) & 0xff) as f32 / 255.0, (hex & 0xff) as f32 / 255.0, alpha)
}

/// What the metal plates come to from afar, and the ink stamped into the brass.
const BRASS_MEAN: Color = rgb(0x94_7b4c);
const CRIMSON_MEAN: Color = rgb(0x68_463b);
const METAL_INK: Color = rgb(0x12_0e07);
/// [`Ink::Rival`] on paper.
const PAPER_RIVAL: Color = rgb(0x5c_7886);

impl UiPalette {
    const fn smoked() -> Self {
        Self {
            scrim: rgba(0x07_090b, 0.16),
            shade: rgba(0x04_0506, 0.80),
            veil: rgba(0x08_0a0c, 0.94),
            panel: rgba(0x0d_1013, 0.978),
            window: rgb(0x10_1316),
            well: rgba(0xed_e6d2, 0.05),
            well_lit: rgba(0xed_e6d2, 0.12),
            hairline: rgba(0xed_e6d2, 0.17),
            accent: rgb(0xc9_a65b),
            ink: rgb(0xf5_efdf),
            ink_soft: rgb(0xc9_c5ba),
            ink_muted: rgb(0xb0_aea6),
            good: rgb(0x9c_c08a),
            bad: rgb(0xe0_7a68),
            go: BRASS_MEAN,
            go_ink: METAL_INK,
            stop: CRIMSON_MEAN,
            stop_ink: rgb(0xf7_e9dc),
            paper: false,
            riveted_plates: false,
        }
    }

    const fn parchment() -> Self {
        Self {
            scrim: rgba(0x1b_130b, 0.20),
            shade: rgba(0x0d_0a06, 0.80),
            veil: rgba(0x17_100a, 0.95),
            panel: rgb(0xcf_bd97),
            window: rgb(0xcf_bd97),
            well: rgba(0x4a_3216, 0.10),
            well_lit: rgba(0x4a_3216, 0.22),
            hairline: rgba(0x3d_2a14, 0.38),
            accent: rgb(0x6b_430e),
            ink: rgb(0x23_1a10),
            ink_soft: rgb(0x3f_3121),
            ink_muted: rgb(0x55_452f),
            good: rgb(0x2b_4f22),
            bad: rgb(0x86_1f17),
            go: BRASS_MEAN,
            go_ink: METAL_INK,
            stop: CRIMSON_MEAN,
            stop_ink: rgb(0xff_f1e2),
            paper: true,
            riveted_plates: false,
        }
    }

    /// The parchment theme where there is no paper: oiled walnut.
    const fn parchment_night() -> Self {
        Self {
            panel: rgba(0x1c_140d, 0.978),
            window: rgb(0x1e_160e),
            ink: rgb(0xf0_e4c8),
            ink_soft: rgb(0xd6_c6a2),
            ink_muted: rgb(0xb0_a080),
            accent: rgb(0xd0_a457),
            well: rgba(0xf0_e4c8, 0.06),
            well_lit: rgba(0xf0_e4c8, 0.14),
            hairline: rgba(0xf0_e4c8, 0.22),
            good: rgb(0xa9_c48c),
            bad: rgb(0xe5_826c),
            paper: false,
            ..Self::parchment()
        }
    }

    const fn gunmetal() -> Self {
        Self {
            scrim: rgba(0x12_161c, 0.55),
            shade: rgba(0x05_0507, 0.76),
            veil: rgba(0x0b_0e12, 0.90),
            panel: PANEL_BG,
            window: PANEL_BG,
            well: rgba(0x0d_0f12, 0.70),
            well_lit: rgba(0x2c_343f, 0.85),
            hairline: rgba(0x5a_6778, 0.60),
            accent: GO_EDGE,
            ink: PAPER,
            ink_soft: BUTTON_TEXT,
            ink_muted: MUTED,
            good: GOOD,
            bad: BAD,
            go: GO,
            go_ink: BUTTON_TEXT,
            stop: STOP_BG,
            stop_ink: BUTTON_TEXT,
            paper: false,
            riveted_plates: true,
        }
    }

    /// A text the lobby writes in `source`, in this theme.
    pub fn ink_for(&self, source: Color) -> Color {
        if self.riveted_plates {
            return source;
        }
        let known = [
            (PAPER, self.ink),
            (BUTTON_TEXT, self.ink),
            (MUTED, self.ink_muted),
            (BRASS, self.accent),
            (GO_EDGE, self.accent),
            (GOLD, self.accent),
            (BADGE_INK, self.accent),
            (GOOD, self.good),
            (ONLINE, self.good),
            (BAD, self.bad),
            (VERSION_RED_EDGE, self.bad),
            (LOCKED_TEXT, self.ink_muted),
            // On a strip of paper in the lobby; only steel has those.
            (INK, self.ink),
            // The match report writes on paper in the riveted theme.
            (postgame::INK, self.ink),
            (postgame::LABEL_INK, self.ink_muted),
            (postgame::HEADING_INK, self.accent),
            (postgame::CRIMSON_INK, self.bad),
            (postgame::GRADE_GOOD, self.good),
            (postgame::GRADE_FAIR, self.accent),
        ];
        match known.into_iter().find(|(lobby, _)| same(*lobby, source)) {
            Some((_, ink)) => ink,
            // A colour with a meaning of its own, like a friend's light or a player's name, keeps it
            // and is made readable here: darker on paper, lighter on the dark.
            None => legible(source, self.window),
        }
    }

    /// Where a value stands, or is written: just off the ground it is in.
    fn dent(&self) -> Color {
        self.well.with_alpha(self.well.alpha() * 0.5)
    }

    /// A button in the state `tone`.
    fn button(&self, look: ThemedButton, tone: Tone, pointer: Interaction) -> ButtonPaint {
        let over = pointer != Interaction::None && tone != Tone::Off;
        let none = Color::NONE;
        let paint = |fill, edge, ink| ButtonPaint { fill, edge, ink, light: None };
        let lit = |edge, ink, light, by| ButtonPaint { fill: none, edge, ink, light: Some((light, by)) };
        let glow = |alpha: f32| self.accent.with_alpha(alpha);
        // Metal answers the pointer with more of the light it stands in.
        let metal = if over { Color::linear_rgb(1.30, 1.27, 1.20) } else { Color::WHITE };
        match (look, tone) {
            // The metal stays, without light on it.
            (ThemedButton::Cta, Tone::Off) => {
                let ink = if self.paper { Self::parchment_night().ink_muted } else { self.ink_muted };
                lit(none, ink, Light::Brass, Color::linear_rgb(0.12, 0.115, 0.105))
            }
            (ThemedButton::Bare, _) => paint(none, none, self.ink),
            (ThemedButton::Pill, _) => {
                let lit = over || matches!(tone, Tone::On | Tone::Go);
                paint(BATTLE_GLASS, if lit { self.accent } else { self.hairline }, if lit { self.accent } else { self.ink })
            }
            (_, Tone::Off) => paint(none, none, self.ink_muted.with_alpha(0.62)),
            (ThemedButton::Link | ThemedButton::Tool, Tone::On) => paint(none, none, self.accent),
            (ThemedButton::Kit(_), _) => paint(none, if over { self.hairline } else { none }, self.ink),
            (ThemedButton::Card(_), Tone::On | Tone::Go) => lit(self.accent, self.ink, Light::Glow, glow(if over { 0.46 } else { 0.32 })),
            (ThemedButton::Card(_), _) => paint(none, if over { self.hairline } else { none }, self.ink),
            (ThemedButton::Link | ThemedButton::Tool, _) => paint(none, none, if over { self.accent } else { self.ink_soft }),
            (ThemedButton::Cta, Tone::Go) => lit(none, self.go_ink, Light::Brass, metal),
            (ThemedButton::Cta, Tone::Stop) => lit(none, self.stop_ink, Light::Crimson, metal),
            // The metal is for the one thing to press.
            (ThemedButton::Chip, Tone::Stop) => lit(none, self.bad, Light::Glow, self.bad.with_alpha(if over { 0.40 } else { 0.22 })),
            (ThemedButton::Chip, Tone::Quiet) => lit(none, if over { self.ink } else { self.accent }, Light::Glow, glow(if over { 0.42 } else { 0.24 })),
            (ThemedButton::Pick, Tone::On) => paint(none, self.accent, self.ink),
            (ThemedButton::Pick, _) if over => lit(self.accent, self.ink, Light::Glow, glow(0.20)),
            (ThemedButton::Pick, _) => paint(none, self.hairline, self.ink),
            // No colour runs into a picture from its edge.
            (ThemedButton::Tile, _) => paint(none, if over { OUTLINE_LIT } else { OUTLINE }, self.ink),
            (ThemedButton::Crest, Tone::On) => lit(self.accent, self.ink, Light::Glow, glow(0.26)),
            (ThemedButton::Crest, _) => {
                paint(none, none, if over { self.ink } else { self.ink_muted })
            }
            (ThemedButton::Segment, Tone::On | Tone::Go) => lit(self.accent, self.ink, Light::Glow, glow(0.42)),
            (ThemedButton::Segment, _) if over => lit(none, self.ink, Light::Glow, glow(0.16)),
            (ThemedButton::Segment, _) => paint(none, none, self.ink_muted),
            (ThemedButton::Line | ThemedButton::Row, Tone::On | Tone::Go) => lit(self.accent, self.ink, Light::Beam, glow(0.34)),
            (ThemedButton::Line | ThemedButton::Row | ThemedButton::Entry, _) if over => lit(none, self.ink, Light::Beam, glow(0.18)),
            (ThemedButton::Line | ThemedButton::Row | ThemedButton::Entry, _) => paint(none, none, self.ink_soft),
            (_, Tone::On | Tone::Go) => lit(self.accent, self.ink, Light::Glow, glow(if over { 0.55 } else { 0.42 })),
            _ => paint(
                if over { self.well_lit } else { self.well },
                if over { self.accent } else { none },
                if over { self.ink } else { self.ink_soft },
            ),
        }
    }
}

/// Round a picture: the light of no lamp in particular.
pub(crate) const OUTLINE: Color = Color::srgba(1.0, 1.0, 1.0, 0.10);
/// The same under the pointer.
const OUTLINE_LIT: Color = Color::srgba(1.0, 1.0, 1.0, 0.55);

/// What a side is told by: the lobby's blue and red, light enough for a thin line.
fn side_ink(side: Side, p: &UiPalette) -> Color {
    match side {
        Side::Allies => rgb(0x5f_93bf),
        Side::Axis => rgb(0xb9_5348),
        Side::Neutral => p.hairline,
    }
}

/// The veto's red: on every map the same, whatever the theme.
pub const CRIMSON: Color = Color::srgb(0.72, 0.16, 0.13);

#[derive(Debug, Clone, Copy, PartialEq)]
struct ButtonPaint {
    fill: Color,
    edge: Color,
    ink: Color,
    light: Option<(Light, Color)>,
}

/// The picture a flat button is drawn with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Light {
    /// From below, behind a chosen tab.
    Glow,
    /// From the left, along a chosen line.
    Beam,
    Brass,
    Crimson,
}

/// What the fill the lobby gave a button says about it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tone {
    Quiet,
    On,
    Go,
    Stop,
    Off,
    /// A map that is vetoed.
    Struck,
}

impl Tone {
    const FILLS: [(Color, Tone); 13] = [
        (ROW_BG, Tone::Quiet),
        (FIELD_BG, Tone::Quiet),
        (BRASS_DIM, Tone::On),
        (ROW_ON, Tone::On),
        (EQUIPPED_BG, Tone::On),
        (GO, Tone::Go),
        (STOP_BG, Tone::Stop),
        (CRIMSON_BAR, Tone::Stop),
        (CANCEL_BG, Tone::Stop),
        (OFF_BG, Tone::Off),
        (DIM, Tone::Off),
        (LOCKED_BG, Tone::Off),
        (VETO_BG, Tone::Struck),
    ];

    /// The pointer lightens or darkens a fill before it gets here.
    fn of(fill: Color) -> Self {
        let pointer = [Interaction::None, Interaction::Hovered, Interaction::Pressed];
        let meant = |known: Color| {
            pointer.into_iter().any(|p| same(crate::lobby::button_hover_style(known, STEEL_EDGE, p).0, fill))
        };
        Self::FILLS.into_iter().find(|(known, _)| meant(*known)).map_or(Tone::Quiet, |(_, tone)| tone)
    }
}

/// What a [`ThemedButton::Pill`] puts between its letters and snow, mud or smoke.
const BATTLE_GLASS: Color = Color::srgba(0.035, 0.032, 0.027, 0.78);

/// The same colour, however see-through.
fn same(a: Color, b: Color) -> bool {
    let (a, b) = (a.to_srgba(), b.to_srgba());
    [a.red - b.red, a.green - b.green, a.blue - b.blue].iter().all(|d| d.abs() < 0.004)
}

/// Everything under this node wears the theme.
#[derive(Component, Debug, Clone, Copy, Default)]
pub(crate) struct ThemeRoot;

/// A window of the match. It wears the theme as every [`ThemeRoot`] does, and its running text is
/// set in the program's own face in all of them, like the rest of the HUD.
#[derive(Component, Debug, Clone, Copy, Default)]
#[require(ThemeRoot)]
pub(crate) struct HudWindow;

/// What stands on this node stands on something dark in every theme.
#[derive(Component, Debug, Clone, Copy, Default)]
pub(crate) struct DarkGround;

/// What stands on this [`Skin::Dossier`] is read on paper, in a dark theme too.
#[derive(Component, Debug, Clone, Copy, Default)]
pub(crate) struct PaperGround;

/// What stands on this node keeps the colours it was given: they say something on every theme.
#[derive(Component, Debug, Clone, Copy, Default)]
pub(crate) struct OwnPaint;

/// A surface of the theme.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
#[require(NoChrome, OwnLines)]
pub(crate) enum Skin {
    Scrim,
    Shade,
    /// Where a [`Veil`] has made it dark enough to write on. Only a riveted theme draws it.
    Rail,
    /// What is read at length: aged paper in the theme that has it.
    Dossier,
    Window,
    /// A commander or bulletin, of the side it is for.
    Card(Side),
    /// Round a picture.
    Frame,
    /// Round a map from the air.
    Map,
    /// A line in the colour of a side, under the name of a team. Steel has a banner instead.
    SideLine(Side),
    /// A window over a screen that goes on, with sheets of its own in it: dark in every theme.
    Room,
    /// What a control says under the pointer: dark in every theme.
    Tip,
    /// Plain dark over a steel plate, which has a bright seam; nothing in a theme without steel.
    Slate,
    /// The line under a value between the arrows that change it. Steel has only the arrows.
    Well,
    /// The whole length of a bar, and the part that is full.
    Track,
    Bar(Ink),
    /// A place in a squad, taken or free.
    Pip(bool),
    Hairline,
}

/// What a bar or a curve is drawn in.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Ink {
    Accent,
    Soft,
    /// The second of two that share one bar: the soft ink, or on paper, where that is about as
    /// dark and brown as the accent, a slate.
    Rival,
    Good,
    Bad,
}

impl Ink {
    fn of(self, p: &UiPalette) -> Color {
        match self {
            Ink::Accent => p.accent,
            Ink::Soft => p.ink_muted,
            Ink::Rival => if p.paper { PAPER_RIVAL } else { p.ink_muted },
            // As the figures beside them, for whoever has chosen other colours to tell them by.
            Ink::Good => p.ink_for(Health::Good.color(GOOD)),
            Ink::Bad => p.ink_for(Health::Critical.color(BAD)),
        }
    }
}

impl Skin {
    /// The plate it wears in a riveted theme.
    fn plate(self) -> Option<Chrome> {
        match self {
            Skin::Rail | Skin::Dossier | Skin::Window | Skin::Room => Some(Chrome::Plate(Plate::RivetedFrame)),
            Skin::Tip => Some(Chrome::Plate(Plate::Tooltip)),
            Skin::Card(side) => Some(Chrome::Slot(side)),
            Skin::Frame => Some(Chrome::Plate(Plate::Bezel)),
            Skin::Map => Some(Chrome::Plate(Plate::MapFrame)),
            Skin::Well | Skin::SideLine(_) | Skin::Scrim | Skin::Shade | Skin::Hairline | Skin::Pip(_) | Skin::Slate | Skin::Track | Skin::Bar(_) => None,
        }
    }

    /// Fill and edge.
    fn paint(self, p: &UiPalette) -> (Color, Color) {
        let none = Color::NONE;
        match self {
            Skin::Scrim => (p.scrim, none),
            Skin::Shade => (p.shade, none),
            Skin::Rail | Skin::Dossier if p.riveted_plates => (p.panel, STEEL_EDGE),
            Skin::Window | Skin::Room if p.riveted_plates => (p.window, STEEL_EDGE),
            Skin::Slate if p.riveted_plates => (crate::gui::OPTIONS_SLATE, none),
            Skin::Slate => (none, none),
            Skin::Well => (none, if p.riveted_plates { none } else { p.hairline }),
            Skin::Room => (p.window, none),
            Skin::Tip if p.riveted_plates => (PANEL_BG, BRASS),
            Skin::Tip => (p.window, p.hairline),
            Skin::Card(_) if p.riveted_plates => (FIELD_BG, STEEL_EDGE),
            // The paper itself is a picture ([`Paper`]).
            Skin::Dossier => (if p.paper { none } else { p.panel }, none),
            Skin::Window => (if p.paper { none } else { p.window }, none),
            // Its pictures and its air tell one card from the next.
            Skin::Rail | Skin::Card(_) => (none, none),
            Skin::Map if p.riveted_plates => (MAP_BED, STEEL_EDGE),
            Skin::Frame | Skin::Map => (Color::srgba(0.02, 0.022, 0.026, 0.85), OUTLINE),
            Skin::SideLine(_) if p.riveted_plates => (none, none),
            Skin::SideLine(side) => (side_ink(side, p), none),
            Skin::Hairline => (p.hairline, none),
            Skin::Track => (p.ink_muted.with_alpha(0.20), none),
            Skin::Bar(ink) => (ink.of(p), none),
            Skin::Pip(true) => (p.accent, p.accent),
            Skin::Pip(false) => (none, p.ink_muted.with_alpha(0.55)),
        }
    }
}

/// How a button of a themed screen is drawn. One without any is a [`Self::Chip`].
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq, Default)]
#[require(NoChrome, PaintedBox, OwnLines)]
pub(crate) enum ThemedButton {
    /// Letters over a low light.
    #[default]
    Chip,
    /// One of several beside each other, like letters cut into a stencil: lit from below, over a
    /// brass bar, while it is chosen.
    Segment,
    /// A line of a list: a brass mark and a beam of light from the left while it is chosen.
    Line,
    /// The same in a list with a line on every row: no plates there, not even in steel.
    Row,
    /// Letters.
    Link,
    /// An army or a rank to tick: its crest or number, and the brass line. No plate, even in steel.
    Crest,
    /// The one thing to press on its screen.
    Cta,
    /// A row that leads somewhere.
    Entry,
    /// A picture that can be struck out.
    Tile,
    /// A setting that opens a list or steps on: words on a ruled line, lit from below under the pointer.
    /// The line is brass while a name is written on it.
    Pick,
    /// Letters on dark glass of their own: one that stands over the battlefield.
    Pill,
    /// Letters that lead somewhere, on a plate of their own where there is steel.
    Tool,
    /// A commander or bulletin to pick, of the side it is for: lit while it is.
    Card(Side),
    /// One a seat of the lobby brings along. All of them are picked, so none is lit.
    Kit(Side),
    /// Nothing to see: a button only for the wheel or the pointer over what is in it.
    Bare,
}

impl ThemedButton {
    /// The plate it wears in a riveted theme.
    fn plate(self) -> Option<Chrome> {
        match self {
            Self::Chip | Self::Segment | Self::Line | Self::Cta | Self::Entry | Self::Pick | Self::Tool | Self::Pill => Some(Chrome::Auto),
            Self::Card(side) | Self::Kit(side) => Some(Chrome::Slot(side)),
            Self::Row | Self::Link | Self::Crest | Self::Tile | Self::Bare => None,
        }
    }

    /// Only its letters or its line change; a caption has no colour of its own.
    fn inks_every_label(self) -> bool {
        matches!(self, Self::Segment | Self::Link | Self::Tool | Self::Pill | Self::Crest | Self::Cta)
    }
}

/// A box that only a riveted theme draws, on this plate and in the colours the lobby gives it. In
/// the others what is in it stands by itself.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
#[require(PaintedBox)]
pub(crate) struct SteelBox(pub Option<Chrome>);

impl SteelBox {
    /// With the plate already on.
    pub(crate) fn plated(plate: Chrome) -> impl Bundle {
        (Self(Some(plate)), plate)
    }

    /// Its colours, and no plate.
    pub(crate) fn plain() -> impl Bundle {
        (Self(None), NoChrome)
    }
}

/// What only one kind of theme has: the riveted ones, or the flat.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OnlyIn {
    Steel,
    Flat,
}

/// Whether the screens are of steel, as they are where no theme was asked for.
pub(crate) fn riveted(theme: Option<&UiTheme>) -> bool {
    theme.is_none_or(|theme| theme.palette(Ground::Sheet).riveted_plates)
}

/// The aged paper of a [`Skin::Dossier`] or [`Skin::Window`]: its first child.
#[derive(Component)]
pub(crate) struct Paper;

/// A colour the lobby wrote, and the one that stands there since.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Swatch {
    source: Option<Color>,
    wrote: Option<Color>,
}

impl Swatch {
    /// Look at what stands there `now`: anything but the last colour written here is news.
    fn read(&mut self, now: Color) -> Color {
        if now != HIDDEN && self.wrote != Some(now) {
            self.source = Some(now);
        }
        self.source.unwrap_or(Color::NONE)
    }
}

/// What the lobby last gave a [`ThemedButton`].
#[derive(Component, Debug, Clone, Copy, Default)]
pub(crate) struct PaintedBox {
    fill: Swatch,
    edge: Swatch,
    ground: Ground,
    light: Option<(Light, Color)>,
}

impl PaintedBox {
    /// Give the button `fill` when it is another than last time. The theme has painted over that
    /// one, so what stands on the button does not tell.
    pub(crate) fn give(&self, on: &mut Mut<BackgroundColor>, fill: Color) {
        if self.fill.source.unwrap_or(on.0) != fill {
            on.0 = fill;
        }
    }

    /// The same for its edge.
    pub(crate) fn give_edge(&self, on: &mut Mut<BorderColor>, edge: Color) {
        if self.edge.source.unwrap_or(on.top) != edge {
            **on = BorderColor::all(edge);
        }
    }
}

/// What the lobby last gave a text of a themed screen.
#[derive(Component, Debug, Clone, Copy, Default)]
pub(crate) struct Inked {
    color: Swatch,
    ground: Ground,
}

/// A sheet of the theme with `body` in it.
pub(crate) fn sheet(parent: &mut ChildSpawnerCommands<'_>, skin: Skin, node: Node, extra: impl Bundle, body: impl FnOnce(&mut ChildSpawnerCommands<'_>)) {
    let node = Node { border: UiRect::all(Val::Px(1.0)), ..node };
    let scrolls = node.overflow != Overflow::visible();
    let mut spawned = parent.spawn((skin, node, BackgroundColor(Color::NONE), BorderColor::all(Color::NONE), extra));
    if scrolls {
        // Or the paper ends where the padding begins.
        spawned.insert(crate::ui_layout_fixes::FillsThePadding);
    }
    spawned.with_children(|sheet| {
        let whole = Node {
            position_type: PositionType::Absolute,
            // Laid out from inside the border but measured by the outer edge: both lines come off here.
            left: Val::Px(0.0),
            right: Val::Px(2.0),
            top: Val::Px(0.0),
            bottom: Val::Px(2.0),
            display: Display::None,
            ..default()
        };
        let picture = ImageNode { image_mode: NodeImageMode::Stretch, ..default() };
        sheet.spawn((Paper, picture, whole, bevy::ui::FocusPolicy::Pass, Pickable::IGNORE));
        body(sheet);
    });
}

/// The dark that falls in from an edge of the screen: full there, and gone, without a line
/// anywhere, before the middle. What is written on it needs no box. A riveted theme has none.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Veil {
    Left,
    Right,
    Top,
    Bottom,
}

impl Veil {
    const ALL: [Self; 4] = [Self::Left, Self::Right, Self::Top, Self::Bottom];
    /// It stays at its darkest over this part of its way. The top has one line to carry, and the
    /// sky behind it.
    fn holds(self) -> f32 {
        if self == Veil::Top { 0.12 } else { 0.52 }
    }

    /// Lay it along its edge of the parent, `reach` far in.
    pub(crate) fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, reach: Val) {
        let zero = Val::Px(0.0);
        let full = Val::Percent(100.0);
        let node = Node { position_type: PositionType::Absolute, ..default() };
        let node = match self {
            Veil::Left => Node { left: zero, top: zero, width: reach, height: full, ..node },
            Veil::Right => Node { right: zero, top: zero, width: reach, height: full, ..node },
            Veil::Top => Node { left: zero, top: zero, width: full, height: reach, ..node },
            Veil::Bottom => Node { left: zero, bottom: zero, width: full, height: reach, ..node },
        };
        let picture = ImageNode { image_mode: NodeImageMode::Stretch, color: Color::NONE, ..default() };
        parent.spawn((self, picture, node, bevy::ui::FocusPolicy::Pass, Pickable::IGNORE));
    }

    /// How dark it is `at` its way in, `0..=1`.
    fn shade(self, at: f32) -> f32 {
        let t = ((at - self.holds()) / (1.0 - self.holds())).clamp(0.0, 1.0);
        // Smooth at both ends to the second derivative: the eye finds any corner in a slope.
        1.0 - t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
    }

    fn picture(self) -> Image {
        const LONG: u32 = 256;
        let alpha = |i: u32| (self.shade((i as f32 + 0.5) / LONG as f32) * 255.0).round() as u8;
        let (width, height) = if matches!(self, Veil::Left | Veil::Right) { (LONG, 1) } else { (1, LONG) };
        let from_far = matches!(self, Veil::Right | Veil::Bottom);
        let rgba = (0..LONG).flat_map(|i| [255, 255, 255, alpha(if from_far { LONG - 1 - i } else { i })]).collect();
        crate::ui_chrome::ui_texture(width, height, rgba, false)
    }
}

/// The light behind a chosen tab: strongest over its brass bar, gone at the top and the sides.
fn glow_picture() -> Image {
    const W: u32 = 128;
    const H: u32 = 48;
    let mut rgba = Vec::with_capacity((W * H * 4) as usize);
    for y in 0..H {
        for x in 0..W {
            let across = ((x as f32 + 0.5) / W as f32 * 2.0 - 1.0).abs();
            let down = (y as f32 + 0.5) / H as f32;
            let light = down.powf(2.2) * (1.0 - across * across).powf(1.2);
            rgba.extend([255, 255, 255, (light * 255.0) as u8]);
        }
    }
    crate::ui_chrome::ui_texture(W, H, rgba, false)
}

/// The light along a chosen line, from its brass mark on.
fn beam_picture() -> Image {
    const W: u32 = 256;
    let rgba = (0..W).flat_map(|x| [255, 255, 255, ((1.0 - (x as f32 + 0.5) / W as f32).powf(1.6) * 255.0) as u8]);
    crate::ui_chrome::ui_texture(W, 1, rgba.collect(), false)
}

fn metal_picture(jpeg: &[u8]) -> Option<Image> {
    let (width, height, rgba) = crate::menu_themes::jpeg::decode(jpeg)?;
    Some(crate::ui_chrome::ui_texture(width, height, rgba, true))
}

/// The pictures the flat themes are drawn with, made once as the program starts.
#[derive(Resource, Debug, Clone)]
pub(crate) struct UiKit {
    veils: [Handle<Image>; 4],
    glow: Handle<Image>,
    beam: Handle<Image>,
    brass: Handle<Image>,
    crimson: Handle<Image>,
}

impl FromWorld for UiKit {
    fn from_world(world: &mut World) -> Self {
        let Some(mut images) = world.get_resource_mut::<Assets<Image>>() else {
            let none = Handle::default;
            return Self { veils: [none(), none(), none(), none()], glow: none(), beam: none(), brass: none(), crimson: none() };
        };
        let mut metal = |jpeg| metal_picture(jpeg).map(|picture| images.add(picture)).unwrap_or_default();
        let (brass, crimson) = (metal(BRASS_PLATE), metal(CRIMSON_PLATE));
        Self {
            veils: Veil::ALL.map(|veil| images.add(veil.picture())),
            glow: images.add(glow_picture()),
            beam: images.add(beam_picture()),
            brass,
            crimson,
        }
    }
}

impl UiKit {
    fn lit(&self, light: Light, color: Color) -> ImageNode {
        let rim = NodeImageMode::Sliced(TextureSlicer {
            border: BorderRect::all(PLATE_RIM),
            max_corner_scale: 1.0,
            ..default()
        });
        let (image, image_mode) = match light {
            Light::Glow => (&self.glow, NodeImageMode::Stretch),
            Light::Beam => (&self.beam, NodeImageMode::Stretch),
            Light::Brass => (&self.brass, rim),
            Light::Crimson => (&self.crimson, rim),
        };
        ImageNode { image: image.clone(), image_mode, color, ..default() }
    }
}

/// The faces of the menus. The game's own is Bevy's default handle.
#[derive(Resource, Debug, Clone)]
pub(crate) struct UiFonts {
    /// Bold condensed: headings, tabs, names of armies and units, the one thing to press.
    pub display: Handle<Font>,
    /// Semibold condensed: figures and small captions.
    pub strong: Handle<Font>,
    /// What is read at length, light on dark.
    pub body: Handle<Font>,
    /// The same in ink on paper, which eats thin strokes, and in the HUD, over a battlefield.
    pub paper: Handle<Font>,
}

impl FromWorld for UiFonts {
    fn from_world(world: &mut World) -> Self {
        let mut fonts = world.get_resource_mut::<Assets<Font>>();
        let mut face = |bytes: &[u8]| {
            let font = Font::from_bytes(crate::ui_font::menu_face(bytes));
            fonts.as_mut().map(|fonts| fonts.add(font)).unwrap_or_default()
        };
        Self { display: face(DISPLAY_FACE), strong: face(STRONG_FACE), body: face(BODY_FACE), paper: face(PAPER_FACE) }
    }
}

impl UiFonts {
    /// The face for a text. `retail` is whether the game's own running face is there.
    fn of(&self, worn: Worn, theme: UiTheme, retail: bool) -> Handle<Font> {
        match worn.face {
            Face::Display => self.display.clone(),
            Face::Strong => self.strong.clone(),
            // Small, light and over a battlefield: the sturdier cut, whatever the theme.
            Face::Body if worn.hud => self.paper.clone(),
            Face::Body => match theme.palette(worn.ground) {
                p if p.riveted_plates && retail => Handle::default(),
                p if p.paper => self.paper.clone(),
                _ => self.body.clone(),
            },
        }
    }
}

/// The face of a text, wherever it stands.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Face {
    Display,
    Strong,
    Body,
}

/// Headings and buttons under this node are set in the display face, as under a [`ThemeRoot`].
#[derive(Component, Debug, Clone, Copy, Default)]
pub(crate) struct DisplayType;

/// The face a text was given and what it stands on, for the day the theme changes.
#[derive(Component, Debug, Clone, Copy)]
pub(crate) struct Worn {
    face: Face,
    ground: Ground,
    /// It belongs to the HUD: no theme sets it in the game's face.
    hud: bool,
}

/// From this size on a line is a heading.
const DISPLAY_PX: f32 = 16.0;

/// Give new text its face before [`crate::typography`] gives it the game's serif. What is no part
/// of a themed screen is the HUD, so nothing in it can be forgotten.
#[allow(clippy::type_complexity, clippy::too_many_arguments)]
fn wear_faces(
    mut commands: Commands,
    fonts: Res<UiFonts>,
    theme: Res<UiTheme>,
    retail: Option<Res<crate::ui_font::RetailBody>>,
    mut texts: Query<(Entity, &mut TextFont, Option<&Face>, Option<&LobbyLabelFit>, Has<PaperText>, Has<BodyText>), Added<TextFont>>,
    grounds: Grounds,
    display_type: Query<(), With<DisplayType>>,
    windows: Query<(), With<HudWindow>>,
    buttons: Query<(), With<Button>>,
) {
    for (entity, mut font, face, fit, on_card, plain) in &mut texts {
        if font.font != FontSource::default() || on_card {
            continue;
        }
        let ground = grounds.of(entity);
        let on_button = || grounds.parents.iter_ancestors(entity).take(3).any(|above| buttons.contains(above));
        let face = match face {
            Some(face) => *face,
            None if !plain && (font_px(&font) >= DISPLAY_PX || on_button()) => Face::Display,
            None => Face::Body,
        };
        let hud = match ground {
            Some(_) => grounds.parents.iter_ancestors(entity).any(|above| windows.contains(above)),
            None => !grounds.parents.iter_ancestors(entity).any(|above| display_type.contains(above)),
        };
        let worn = Worn { face, ground: ground.unwrap_or(Ground::Dark), hud };
        commands.entity(entity).insert(worn);
        let want = fonts.of(worn, *theme, retail.is_some());
        if want != Handle::default() {
            font.font = want.into();
            if let Some(fit) = fit.filter(|_| face != Face::Body) {
                commands.entity(entity).insert(DisplayFit(fit.base)).remove::<LobbyLabelFit>();
            }
        }
    }
}

/// Another theme sets what is already there in its own faces.
fn change_faces(fonts: Res<UiFonts>, theme: Res<UiTheme>, retail: Option<Res<crate::ui_font::RetailBody>>, mut texts: Query<(&Worn, &mut TextFont)>) {
    if !theme.is_changed() {
        return;
    }
    for (worn, mut font) in &mut texts {
        let want = FontSource::from(fonts.of(*worn, *theme, retail.is_some()));
        if font.font != want {
            font.font = want;
        }
    }
}

/// The size a caption in the condensed face has where its button is wide enough for it.
#[derive(Component)]
pub(crate) struct DisplayFit(pub f32);

/// How wide the condensed face runs against the serif [`fit_label_font`] measures with.
const CONDENSED: f32 = 0.74;

fn fit_captions(
    mut captions: Query<(Entity, &DisplayFit, &Text, &mut TextFont, &ChildOf)>,
    buttons: Query<(&ComputedNode, &Children), With<Button>>,
    beside: Query<&ComputedNode, (With<OnlyIn>, With<Text>)>,
) {
    for (caption, fit, text, mut font, parent) in &mut captions {
        let Ok((node, all)) = buttons.get(parent.parent()) else { continue };
        // The arrow at the end of a choice.
        let taken: f32 = all.iter().filter(|e| *e != caption).filter_map(|e| beside.get(e).ok()).map(|n| n.size().x).sum();
        let inset = node.content_inset();
        let room = (node.size().x - inset.min_inset.x - inset.max_inset.x - taken) * node.inverse_scale_factor();
        if room > 1.0 {
            let size = FontSize::Px(fit_label_font(&text.0, fit.0, room / CONDENSED, LOBBY_LABEL_MIN_FONT));
            if font.font_size != size {
                font.font_size = size;
            }
        }
    }
}

/// A small window shrinks the interface, and a line thinner than a pixel is drawn in one place and
/// not in the next. The thin lines of the themes stay a pixel wide there.
fn keep_lines_whole(scale: Option<Res<UiScale>>, mut lines: Query<(&mut Node, Option<&Skin>, Ref<OwnLines>)>) {
    let Some(scale) = scale else { return };
    let width = Val::Px(if scale.0 < 1.0 { 1.001 / scale.0.max(0.7) } else { 1.0 });
    let thin = |side: Val| matches!(side, Val::Px(px) if px > 0.0 && px < 1.49);
    let whole = |side: Val| if thin(side) { width } else { side };
    for (mut node, skin, own) in &mut lines {
        if !scale.is_changed() && !own.is_added() {
            continue;
        }
        let UiRect { left, right, top, bottom } = node.border;
        let border = UiRect { left: whole(left), right: whole(right), top: whole(top), bottom: whole(bottom) };
        if node.border != border {
            node.border = border;
        }
        if skin == Some(&Skin::Hairline) {
            let size = (whole(node.width), whole(node.height));
            if (node.width, node.height) != size {
                (node.width, node.height) = size;
            }
        }
    }
}

/// On what a theme paints: its lines are kept whole, see [`keep_lines_whole`].
#[derive(Component, Default)]
pub(crate) struct OwnLines;

/// A thin line across.
pub(crate) fn hairline(parent: &mut ChildSpawnerCommands<'_>) {
    let node = Node { width: Val::Percent(100.0), height: Val::Px(1.0), flex_shrink: 0.0, ..default() };
    parent.spawn((Skin::Hairline, node, BackgroundColor(Color::NONE)));
}

fn follow_options(options: Option<Res<GameOptions>>, mut theme: ResMut<UiTheme>) {
    if let Some(options) = options {
        theme.set_if_neq(UiTheme { id: options.ui_theme });
    }
}

/// Where in the themed screens a node stands.
#[derive(bevy::ecs::system::SystemParam)]
struct Grounds<'w, 's> {
    parents: Query<'w, 's, &'static ChildOf>,
    roots: Query<'w, 's, (), With<ThemeRoot>>,
    dark: Query<'w, 's, (), With<DarkGround>>,
    paper: Query<'w, 's, (), With<PaperGround>>,
    own: Query<'w, 's, (), With<OwnPaint>>,
}

impl Grounds<'_, '_> {
    /// The ground `entity` stands on, when it is part of a themed screen.
    fn of(&self, entity: Entity) -> Option<Ground> {
        let mut ground = Ground::Sheet;
        for above in std::iter::once(entity).chain(self.parents.iter_ancestors(entity)) {
            if self.own.contains(above) {
                return None;
            }
            if self.dark.contains(above) {
                ground = Ground::Dark;
            } else if self.paper.contains(above) {
                ground = Ground::Paper;
            }
            if self.roots.contains(above) {
                return Some(ground);
            }
        }
        None
    }
}

/// Take in what a themed screen is built of, before the steel does.
#[allow(clippy::type_complexity)]
fn adopt_themed(
    mut commands: Commands,
    texts: Query<Entity, (Added<Text>, Without<Inked>)>,
    buttons: Query<(Entity, Option<&ThemedButton>), Added<Button>>,
    grounds: Grounds,
) {
    for entity in &texts {
        if let Some(ground) = grounds.of(entity) {
            commands.entity(entity).insert(Inked { ground, ..default() });
        }
    }
    for (entity, look) in &buttons {
        if let Some(ground) = grounds.of(entity) {
            let look = look.copied().unwrap_or_default();
            commands.entity(entity).insert((look, PaintedBox { ground, ..default() }));
        }
    }
}

/// Put `plate` on a node, or take the one it wears off.
fn change_plate(commands: &mut Commands, entity: Entity, plate: Option<Chrome>, worn: Option<&Chrome>) {
    if plate.as_ref() == worn {
        return;
    }
    let mut node = commands.entity(entity);
    match plate {
        Some(plate) => node.remove::<NoChrome>().insert(plate),
        None => node.remove::<(Chrome, ChromePaint, ImageNode)>().insert(NoChrome),
    };
}

/// The aged paper, decoded when a player first asks for it.
fn paper_image() -> Option<Image> {
    let (width, height, rgba) = crate::menu_themes::jpeg::decode(PARCHMENT)?;
    Some(Image::new(
        Extent3d { width, height, depth_or_array_layers: 1 },
        TextureDimension::D2,
        rgba,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::RENDER_WORLD | RenderAssetUsages::MAIN_WORLD,
    ))
}

#[allow(clippy::type_complexity, clippy::too_many_arguments)]
fn paint_sheets(
    mut commands: Commands,
    theme: Res<UiTheme>,
    images: Option<ResMut<Assets<Image>>>,
    mut paper: Local<Option<Handle<Image>>>,
    mut sheets: Query<(Entity, &Skin, &mut BackgroundColor, &mut BorderColor, Option<&Chrome>)>,
    mut papers: Query<(Entity, &mut ImageNode, &mut Node), (With<Paper>, Without<Arrow>, Without<Veil>)>,
    mut veils: Query<(&Veil, &mut ImageNode, &mut Node), Without<Arrow>>,
    kit: Res<UiKit>,
    mut arrows: Query<(Entity, &mut ImageNode), With<Arrow>>,
    mut curves: Query<(Entity, &Ink, &mut ImageNode), (Without<Arrow>, Without<Paper>, Without<Veil>)>,
    grounds: Grounds,
) {
    for (entity, skin, mut fill, mut edge, worn) in &mut sheets {
        let ground = if *skin == Skin::Room { Ground::Dark } else { grounds.of(entity).unwrap_or_default() };
        let palette = theme.palette(ground);
        change_plate(&mut commands, entity, skin.plate().filter(|_| palette.riveted_plates), worn);
        let (want, line) = skin.paint(&palette);
        fill.set_if_neq(BackgroundColor(want));
        edge.set_if_neq(BorderColor::all(line));
    }
    // An arrow is drawn in light brass, which paper swallows.
    for (entity, mut image) in &mut arrows {
        let Some(ground) = grounds.of(entity) else { continue };
        let palette = theme.palette(ground);
        let tint = if palette.paper { palette.accent } else { Color::WHITE };
        if image.color != tint {
            image.color = tint;
        }
    }
    for (entity, ink, mut image) in &mut curves {
        let tint = ink.of(&theme.palette(grounds.of(entity).unwrap_or_default()));
        // Its picture says how strong it is where.
        let tint = tint.with_alpha(1.0);
        if image.color != tint {
            image.color = tint;
        }
    }
    let wanted = |entity| theme.palette(grounds.of(entity).unwrap_or_default()).paper;
    if paper.is_none() && papers.iter().any(|(entity, ..)| wanted(entity)) {
        *paper = images.and_then(|mut images| Some(images.add(paper_image()?)));
    }
    let night = theme.palette(Ground::Dark);
    for (veil, mut image, mut node) in &mut veils {
        crate::lobby::set_display(&mut node, !night.riveted_plates);
        let picture = &kit.veils[*veil as usize];
        if image.image != *picture || image.color != night.veil {
            (image.image, image.color) = (picture.clone(), night.veil);
        }
    }
    for (entity, mut image, mut node) in &mut papers {
        let lies = wanted(entity);
        crate::lobby::set_display(&mut node, lies);
        if let Some(paper) = paper.as_ref().filter(|paper| lies && image.image != **paper) {
            image.image = paper.clone();
            // The sheet comes nearly white; the room it lies in is dim.
            image.color = Color::srgb(0.87, 0.83, 0.76);
        }
    }
}

#[allow(clippy::type_complexity)]
fn paint_steel(
    mut commands: Commands,
    theme: Res<UiTheme>,
    mut boxes: Query<
        (Entity, &SteelBox, &mut PaintedBox, &mut BackgroundColor, Option<&mut BorderColor>, Option<&Chrome>),
        (Without<Skin>, Without<ThemedButton>),
    >,
    mut either: Query<(&OnlyIn, &mut Node)>,
) {
    let riveted = riveted(Some(&theme));
    for (only, mut node) in &mut either {
        crate::lobby::set_display(&mut node, (*only == OnlyIn::Steel) == riveted);
    }
    for (entity, steel, mut painted, mut fill, edge, worn) in &mut boxes {
        change_plate(&mut commands, entity, steel.0.filter(|_| riveted), worn);
        let body = painted.fill.read(fill.0);
        let want = if riveted { body } else { Color::NONE };
        fill.set_if_neq(BackgroundColor(want));
        painted.fill.wrote = Some(want);
        if let Some(mut edge) = edge {
            let line = painted.edge.read(edge.top);
            let want = if riveted { line } else { Color::NONE };
            edge.set_if_neq(BorderColor::all(want));
            painted.edge.wrote = Some(want);
        }
    }
}

/// The last word on the buttons and letters of the themed screens.
#[allow(clippy::type_complexity)]
fn paint_buttons_and_inks(
    mut commands: Commands,
    theme: Res<UiTheme>,
    kit: Res<UiKit>,
    mut inks: Local<EntityHashMap<(Color, bool)>>,
    mut buttons: Query<
        (
            Entity,
            &ThemedButton,
            &mut PaintedBox,
            &Interaction,
            &mut BackgroundColor,
            &mut BorderColor,
            Option<&Chrome>,
            Option<&Children>,
        ),
        Without<Skin>,
    >,
    mut texts: Query<(Entity, &mut Inked, &mut TextColor)>,
) {
    inks.clear();
    for (entity, look, mut painted, pointer, mut fill, mut edge, worn, parts) in &mut buttons {
        let palette = theme.palette(painted.ground);
        let (body, line) = (painted.fill.read(fill.0), painted.edge.read(edge.top));
        let plate = look.plate().filter(|_| palette.riveted_plates);
        let plated = plate.is_some();
        change_plate(&mut commands, entity, plate, worn);
        let paint = if plated {
            ButtonPaint { fill: body, edge: line, ink: BUTTON_TEXT, light: None }
        } else {
            let mut paint = palette.button(*look, Tone::of(body), *pointer);
            // A field is a quiet place to write in, over a brass line while it is.
            if *look == ThemedButton::Chip && same(body, FIELD_BG) {
                let edge = if same(line, BRASS) || *pointer != Interaction::None { palette.accent } else { palette.hairline };
                paint = ButtonPaint { fill: palette.dent(), edge, ink: palette.ink, light: None };
            }
            paint
        };
        fill.set_if_neq(BackgroundColor(paint.fill));
        edge.set_if_neq(BorderColor::all(paint.edge));
        (painted.fill.wrote, painted.edge.wrote) = (Some(paint.fill), Some(paint.edge));
        if painted.light != paint.light {
            painted.light = paint.light;
            match paint.light {
                Some((light, color)) => _ = commands.entity(entity).insert(kit.lit(light, color)),
                // A plate brings a picture of its own.
                None if plated => {}
                None => _ = commands.entity(entity).remove::<ImageNode>(),
            }
        }
        if !plated {
            for part in parts.into_iter().flatten() {
                inks.insert(*part, (paint.ink, look.inks_every_label()));
            }
        }
    }
    for (entity, mut inked, mut color) in &mut texts {
        let source = inked.color.read(color.0);
        let plain = same(source, BUTTON_TEXT) || same(source, PAPER);
        let want = match inks.get(&entity) {
            Some((ink, every)) if *every || plain => *ink,
            _ => theme.palette(inked.ground).ink_for(source),
        };
        crate::lobby::widgets::set_color(&mut color, want);
        inked.color.wrote = Some(want);
    }
}

/// The faces of the themed screens, without their paint.
pub(crate) struct UiFacesPlugin;

/// Letters have their face before anything is measured or painted.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
struct SetInType;

impl Plugin for UiFacesPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<UiTheme>().init_resource::<UiFonts>().add_systems(
            PostUpdate,
            (change_faces, wear_faces, fit_captions)
                .chain()
                .in_set(SetInType)
                .before(crate::typography::assign_retail_faces)
                .before(UiSystems::Prepare),
        );
    }
}

pub(crate) struct UiThemePlugin;

impl Plugin for UiThemePlugin {
    fn build(&self, app: &mut App) {
        if !app.is_plugin_added::<UiFacesPlugin>() {
            app.add_plugins(UiFacesPlugin);
        }
        app.insert_resource(UiTheme::default()).init_resource::<UiKit>().add_systems(PostUpdate, follow_options.before(SetInType)).add_systems(
            PostUpdate,
            (keep_lines_whole, adopt_themed, paint_sheets, paint_steel, paint_buttons_and_inks)
                .chain()
                .after(SetInType)
                .before(adopt_flat_boxes)
                .before(crate::typography::assign_retail_faces)
                .before(UiSystems::Prepare),
        );
    }
}

#[cfg(test)]
#[path = "ui_theme_tests.rs"]
mod tests;
