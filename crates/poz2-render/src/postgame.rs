//! Company of Heroes 2 post-match screens.
//!
//! The victory / defeat banner (`ZIndex` 230) covers the battlefield when
//! `sim.world.winner_team` is set, until Continue Playing dismisses it.
//! Match Stats (`ZIndex` 235) is the six-tab parchment dossier.
//!
//! Spawn [`spawn_postgame_ui`] once from setup and run [`handle_postgame_ui`]
//! in `Update` after the command card (so `ui_pointer_busy` is not cleared)
//! and before battlefield picking. Call [`PostgameState::reset`] when a new
//! match is launched.
//!
//! Milestone 77 rebuilt the tabs on the sim's richer scorecard (BUG-434..438):
//! - Personal: the MVP card, a Combat & Efficiency summary, a Macro & Economy grade
//!   and the match's highlights.
//! - Overview: K/D, damage dealt and taken, wipes, vehicles by class, veterancy,
//!   gathered against spent, Float Score and territory for every seat.
//! - Graphs: a large anti-aliased chart with axis labels, a player legend and a
//!   Float Score view. The Victory Point, damage, efficiency and income charts come from
//!   [`crate::scorecard_graphs`]; the legend reads the values under the mouse.
//! - Units: inside the paper's torn edge at every resolution, with Damage Taken,
//!   Kills and Efficiency.
//! - Construction: the full build order from `00:00`, one player or two side by side.
//! - AI Coach: the match's turning points and what to make of them ([`crate::ai_coach`]).

use std::collections::BTreeMap;

use bevy::ecs::message::MessageCursor;
use bevy::image::{ImageFilterMode, ImageSampler, ImageSamplerDescriptor};
use bevy::input::mouse::{MouseScrollUnit, MouseWheel};
use bevy::prelude::*;
use bevy::asset::RenderAssetUsages;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use bevy::image::TRANSPARENT_IMAGE_HANDLE;
use bevy::ui::widget::NodeImageMode;
use bevy::ui::{FlexWrap, FocusPolicy, Overflow};
use poz2_net::SlotController;
use poz2_sim::{
    BuildEntryKind, BuildOrderEntry, Faction, GraphSample, MatchStats, PlayerMatchStats,
    SIM_TICK_HZ, SquadRole, UnitTypeMatchStats, VehicleClass, VehicleClassCounts, score_grade,
};

use crate::SimResource;
use crate::accessibility::{NAME_GROUND, legible};
use crate::gui::UiIconBank;
use crate::input::PlayerControlState;
use crate::observer_hud::ReplayNames;
use crate::player_names::{NameSource, PlayerName, SeatPilot, clip_name};
use crate::lobby::online::STOP_BG;
use crate::lobby::widgets::button;
use crate::lobby::{BRASS_DIM, GO, GO_EDGE, GOLD, MUTED, PAPER, ROW_BG, STEEL_EDGE, button_hover_style};
use crate::ui_button::{Button, Interaction};
use crate::ui_chrome::Chrome;
use crate::ui_theme::{DarkGround, Face, Ground, HudWindow, OnlyIn, PaintedBox, Skin, SteelBox, ThemedButton, UiTheme, hairline, riveted, sheet};
use crate::scorecard_graphs::{Curve, GraphHover, GraphHoverArea, MatchGraphHistory, Timeline};

/// The graph raster: about twice the size it is drawn at 1080p, so 4K shows it near 1:1
/// and smaller windows filter it down smoothly (BUG-436).
const GRAPH_W: u32 = 1760;
const GRAPH_H: u32 = 760;
/// Raster pixels kept clear inside each edge, so a line on the axis keeps its full width.
const PLOT_PAD_X: f32 = 12.0;
const PLOT_PAD_Y: f32 = 16.0;
/// Half the width of a player's line in raster pixels: about 2.8 px on screen at 1080p.
const LINE_HALF_W: f32 = 2.9;
/// Labelled divisions on each axis, and the minor grid lines within one.
const GRID_DIV: usize = 4;
const GRID_MINOR: usize = 5;

const SEATS_PER_TEAM: usize = 4;
const INFANTRY_ROWS: usize = 6;
const VEHICLE_ROWS: usize = 4;
const BUILD_ROWS: usize = 14;
const PERSONAL_ROWS: usize = 8;
const LEGEND_SLOTS: usize = 8;
const TAB_COUNT: u8 = 6;
/// The Graphs tab's place in [`TAB_NAMES`].
pub(crate) const GRAPHS_TAB: u8 = 2;
/// The AI Coach's tab, filled by [`crate::ai_coach`].
pub(crate) const COACH_TAB: u8 = 5;
/// Metrics the sim samples itself; [`Curve::ALL`] follows them.
const SIM_METRICS: u8 = 4;
const METRIC_COUNT: u8 = SIM_METRICS + Curve::ALL.len() as u8;

pub(crate) const TAB_NAMES: [&str; TAB_COUNT as usize] = ["Personal", "Overview", "Graphs", "Units", "Construction", "AI Coach"];
const METRIC_NAMES: [&str; METRIC_COUNT as usize] = [
    "ARMY VALUE",
    "RESOURCE FLOAT",
    "POINTS HELD",
    "FLOAT SCORE",
    "VICTORY POINTS",
    "DAMAGE DEALT",
    "EFFICIENCY",
    "MP INCOME",
    "FUEL INCOME",
];
const METRIC_AXES: [&str; METRIC_COUNT as usize] = [
    "Y: army value (MP + 2.5 x FU of the units on the field)    X: match time",
    "Y: unspent MP + MU + FU in the bank    X: match time",
    "Y: points the team holds    X: match time",
    "Y: Float Score, 0-100 (100 = nothing left idle)    X: match time",
    "Y: Victory Points each team has left    X: match time",
    "Y: damage dealt since the start    X: match time",
    "Y: damage dealt per 100 damage taken    X: match time",
    "Y: manpower income a minute    X: match time",
    "Y: fuel income a minute    X: match time",
];
const SECTION_TITLES: [&str; 3] = ["Combat & Efficiency", "Macro & Economy", "Match Highlights"];
const MVP_STATS: [&str; 8] = [
    "Damage Dealt",
    "Kills",
    "Squad Wipes",
    "Efficiency",
    "Vet Stars",
    "Damage Taken",
    "Deaths",
    "Built",
];
const BUILD_KINDS: [BuildEntryKind; 5] = [
    BuildEntryKind::Building,
    BuildEntryKind::Unit,
    BuildEntryKind::CallIn,
    BuildEntryKind::Research,
    BuildEntryKind::Upgrade,
];

/// Every tab's content sits this far inside the sheet's padding, clear of the paper's
/// torn edge (BUG-435).
const PAGE_INSET_X: f32 = 28.0;
const PAGE_INSET_TOP: f32 = 6.0;
const PAGE_INSET_BOTTOM: f32 = 12.0;

const SCRIM: Color = Color::srgba(0.02, 0.03, 0.04, 0.58);
const DOSSIER_SCRIM: Color = Color::srgba(0.02, 0.03, 0.04, 0.72);
const GOLD_GLOW: Color = Color::srgba(1.0, 0.78, 0.28, 0.48);
const CRIMSON: Color = Color::srgb(0.82, 0.12, 0.10);
const CRIMSON_GLOW: Color = Color::srgba(0.72, 0.08, 0.06, 0.55);
/// The inks of the report. Written on parchment in the riveted theme; the others have an ink of
/// their own for each ([`crate::ui_theme::UiPalette::ink_for`]).
pub(crate) const INK: Color = Color::srgb(0.14, 0.11, 0.09);
pub(crate) const LABEL_INK: Color = Color::srgb(0.36, 0.29, 0.22);
pub(crate) const HEADING_INK: Color = Color::srgb(0.55, 0.12, 0.07);
pub(crate) const CRIMSON_INK: Color = Color::srgb(0.58, 0.10, 0.08);
pub(crate) const GRADE_GOOD: Color = Color::srgb(0.16, 0.40, 0.18);
pub(crate) const GRADE_FAIR: Color = Color::srgb(0.55, 0.37, 0.08);
const PARCHMENT: Color = Color::srgb(0.92, 0.87, 0.76);
const PARCHMENT_DEEP: Color = Color::srgb(0.84, 0.78, 0.64);
const PARCHMENT_EDGE: Color = Color::srgb(0.50, 0.38, 0.24);
const ICON_WELL: Color = Color::srgba(0.06, 0.055, 0.05, 0.94);
const PAGE_WASH: Color = Color::srgba(0.93, 0.87, 0.74, 0.18);
const PAGE_BAND: Color = Color::srgba(0.55, 0.42, 0.24, 0.32);

/// Retail's two-sheet page: a dark torn seam runs across its middle (rows 337-351 of 692),
/// which sliced straight through the Construction and Units tables (BUG-443). No tab draws
/// it any more; it stays named for the seam test.
#[cfg_attr(not(test), allow(dead_code))]
const PAGE_SPLIT: &str = "PostGameStats_Background_Page_Split_1200x692";
/// The single seamless sheet the dossier lays under every tab.
const PAGE_SEAMLESS: &str = "PostGameStats_Background_Page_1_1160x660";
const PAGE_GRAPHS: &str = "PostGameStats_Background_Page_5_1200x692";
const INK_DIVIDER: &str = "PostGameStats_Dossier_Medium_Divider";
const SLOT_MINI: &str = "PostGameStats_PlayerSlotLocalGreyMini";

/// What the chart is drawn on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ChartPaper {
    paper: [u8; 3],
    grid: [u8; 3],
    grid_major: [u8; 3],
    axis: [u8; 3],
    /// Round the end of a line, and its shadow.
    ink: [u8; 3],
}

impl ChartPaper {
    /// The ruled sheet of the riveted theme.
    const MINT: Self = Self {
        paper: [214, 228, 220],
        grid: [184, 204, 196],
        grid_major: [132, 162, 156],
        axis: [176, 36, 32],
        ink: [36, 28, 22],
    };
    const NIGHT: Self =
        Self { paper: [20, 24, 28], grid: [31, 36, 41], grid_major: [55, 61, 67], axis: [148, 123, 76], ink: [6, 8, 10] };
    const SEPIA: Self =
        Self { paper: [214, 198, 162], grid: [198, 180, 142], grid_major: [160, 138, 98], axis: [107, 67, 14], ink: [48, 34, 18] };

    fn of(theme: Option<&UiTheme>) -> Self {
        let Some(palette) = theme.map(|t| t.palette(Ground::Sheet)) else { return Self::MINT };
        match palette {
            p if p.riveted_plates => Self::MINT,
            p if p.paper => Self::SEPIA,
            _ => Self::NIGHT,
        }
    }

    /// A line of this colour, told from the sheet.
    fn line(&self, color: Color) -> Color {
        let [r, g, b] = self.paper;
        legible(color, Color::srgb_u8(r, g, b))
    }
}

/// End-of-match UI flags. [`PostgameState::reset`] starts a fresh match.
#[derive(Resource, Default)]
pub struct PostgameState {
    /// Continue Playing hid the victory / defeat banner.
    pub dismissed_banner: bool,
    /// The Match Stats dossier is open.
    pub stats_open: bool,
    /// `0` Personal, `1` Overview, `2` Graphs, `3` Units, `4` Construction, `5` AI Coach.
    pub active_tab: u8,
    /// `0` Army Value, `1` Resource Float, `2` Points Held, `3` Float Score, then
    /// [`Curve::ALL`].
    pub graph_metric: u8,
    /// Parent should leave the match and return to the lobby.
    pub quit_to_lobby: bool,
    /// Procedural blueprint graph.
    pub graph_image: Option<Handle<Image>>,
    /// `None` forces the graph to redraw on the next sync.
    pub graph_key: Option<u64>,
    /// Construction tab: two players' build orders side by side.
    pub build_compare: bool,
    /// Construction tab: the player each column shows (`None`: you, then your opponent).
    pub build_player: [Option<usize>; 2],
    /// Construction tab: the first entry each column shows.
    pub build_scroll: [usize; 2],
}

impl PostgameState {
    /// Clear the banner, dossier, and tab state. Keeps the graph texture.
    pub fn reset(&mut self) {
        let graph_image = self.graph_image.clone();
        *self = Self {
            graph_image,
            ..Self::default()
        };
    }
}

#[derive(Component)]
struct PgBannerRoot;

#[derive(Component)]
struct PgStatsRoot;

/// The parchment sheet the tabs are drawn on.
#[derive(Component)]
pub(crate) struct PgSheet;

#[derive(Component, Clone, Copy)]
struct PgTabPanel(u8);

#[derive(Component)]
struct PgTitleRule;

/// Gold medal on the local commander card. Shown only after a victory.
#[derive(Component)]
struct PgVictoryMedal;

#[derive(Component)]
struct PgGraph;

/// The vertical line under the mouse on the chart.
#[derive(Component)]
struct PgGraphCursor;

/// A Construction column; the mouse wheel scrolls the one under the cursor.
#[derive(Component, Clone, Copy)]
struct PgBuildColumn(u8);

#[derive(Component, Clone, Copy, PartialEq, Eq, Debug)]
enum PgButton {
    QuitBanner,
    OpenStats,
    Continue,
    CloseStats,
    QuitStats,
    Tab(u8),
    Metric(u8),
    BuildMode,
    BuildPlayer { col: u8, forward: bool },
    BuildScroll { col: u8, down: bool },
}

#[derive(Component, Clone, Copy, PartialEq, Eq)]
enum PgText {
    BannerTitle,
    BannerGlow,
    LocalName,
    LocalFaction,
    LocalKills,
    LocalCaptures,
    OppName,
    OppFaction,
    OppKills,
    OppCaptures,
    DamageDealt,
    UnitsKilled,
    UnitsLost,
    SquadsLost,
    BannerDuration,
    FinalVp,
    FooterMap,
    FooterDuration,
    PersonalName,
    PersonalFaction,
    PersonalGrade,
    PersonalGradeLine,
    MvuName,
    MvuStat(u8),
    PersonalLabel { section: u8, row: u8 },
    PersonalValue { section: u8, row: u8 },
    FolderTab(u8),
    Metric(u8),
    GraphCaption,
    GraphReadout,
    GraphY(u8),
    GraphX(u8),
    LegendName(u8),
    TeamVp(u8),
    TeamWipes(u8),
    OverviewName { team: u8, slot: u8 },
    OverviewCell { team: u8, slot: u8, col: u8 },
    UnitTitle { vehicle: bool },
    UnitName { vehicle: bool, row: u8 },
    UnitCell { vehicle: bool, row: u8, col: u8 },
    UnitTotal { vehicle: bool, col: u8 },
    BuildMode,
    BuildPlayer(u8),
    BuildRange(u8),
    BuildTime { col: u8, row: u8 },
    BuildName { col: u8, row: u8 },
    BuildCost { col: u8, row: u8 },
    BuildFloat { col: u8, row: u8 },
}

#[derive(Component, Clone, Copy)]
enum PgRow {
    Overview { team: u8, slot: u8 },
    Unit { vehicle: bool, row: u8 },
    Build { col: u8, row: u8 },
    BuildColumn(u8),
    Legend(u8),
}

#[derive(Component, Clone, Copy)]
enum PgCrest {
    Local,
    Opponent,
    Personal,
    Overview { team: u8, slot: u8 },
}

#[derive(Component, Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum PgPortrait {
    Mvu,
    Unit { vehicle: bool, row: u8 },
    Build { col: u8, row: u8 },
}

#[derive(Component, Clone, Copy)]
enum PgSwatch {
    Build { col: u8, row: u8 },
    Legend(u8),
}

#[allow(clippy::type_complexity)]
#[derive(bevy::ecs::system::SystemParam)]
pub struct PostgameUi<'w, 's> {
    banner_q: Query<'w, 's, &'static mut Node, With<PgBannerRoot>>,
    stats_q: Query<'w, 's, &'static mut Node, (With<PgStatsRoot>, Without<PgBannerRoot>)>,
    tabs_q: Query<
        'w,
        's,
        (&'static PgTabPanel, &'static mut Node),
        (Without<PgBannerRoot>, Without<PgStatsRoot>, Without<PgRow>),
    >,
    rows_q: Query<
        'w,
        's,
        (&'static PgRow, &'static mut Node),
        (
            Without<PgBannerRoot>,
            Without<PgStatsRoot>,
            Without<PgTabPanel>,
        ),
    >,
    buttons_q: Query<
        'w,
        's,
        (
            &'static PgButton,
            &'static Interaction,
            &'static mut BackgroundColor,
            &'static mut BorderColor,
            &'static PaintedBox,
        ),
        (Without<PgSwatch>, Without<PgTitleRule>),
    >,
    clicks_q: Query<'w, 's, (&'static PgButton, &'static Interaction), Changed<Interaction>>,
    columns_q: Query<'w, 's, (&'static PgBuildColumn, &'static Interaction)>,
    texts_q: Query<'w, 's, (&'static PgText, &'static mut Text, &'static mut TextColor)>,
    crests_q: Query<
        'w,
        's,
        (&'static PgCrest, &'static mut ImageNode),
        (Without<PgPortrait>, Without<PgGraph>),
    >,
    portraits_q: Query<
        'w,
        's,
        (&'static PgPortrait, &'static mut ImageNode),
        (Without<PgCrest>, Without<PgGraph>),
    >,
    graph_q: Query<
        'w,
        's,
        &'static mut ImageNode,
        (With<PgGraph>, Without<PgCrest>, Without<PgPortrait>),
    >,
    swatches_q: Query<
        'w,
        's,
        (&'static PgSwatch, &'static mut BackgroundColor),
        (Without<PgButton>, Without<PgTitleRule>),
    >,
    rule_q: Query<
        'w,
        's,
        &'static mut BackgroundColor,
        (With<PgTitleRule>, Without<PgButton>, Without<PgSwatch>),
    >,
    medal_q: Query<
        'w,
        's,
        &'static mut Node,
        (
            With<PgVictoryMedal>,
            Without<PgBannerRoot>,
            Without<PgStatsRoot>,
            Without<PgTabPanel>,
            Without<PgRow>,
        ),
    >,
    graph_cursor_q: Query<
        'w,
        's,
        &'static mut Node,
        (
            With<PgGraphCursor>,
            Without<PgVictoryMedal>,
            Without<PgBannerRoot>,
            Without<PgStatsRoot>,
            Without<PgTabPanel>,
            Without<PgRow>,
        ),
    >,
}

struct GraphSeries {
    color: [u8; 3],
    values: Vec<f32>,
}

/// The chart on show: its samples, and the evenly spaced lines the raster draws.
struct GraphView {
    timeline: Timeline,
    series: Vec<GraphSeries>,
    ymax: f32,
    /// The two lines are your team and the enemy's, not players.
    per_team: bool,
}

struct LocalCtx {
    pid: usize,
    team: usize,
    enemy: usize,
    ended: bool,
    victory: bool,
}

struct MvuView {
    name: String,
    stats: [String; 8],
    portrait: &'static str,
}

const OVERVIEW_COLS: usize = 10;
const UNIT_COLS: usize = 9;

struct SeatView {
    shown: bool,
    name: String,
    name_color: Color,
    cells: [String; OVERVIEW_COLS],
    crest: &'static str,
}

struct UnitRowView {
    shown: bool,
    name: String,
    cells: [String; UNIT_COLS],
    portrait: &'static str,
}

struct LegendView {
    shown: bool,
    name: String,
    color: Color,
}

#[derive(Clone)]
struct BuildRowView {
    shown: bool,
    time: String,
    name: String,
    cost: String,
    float: String,
    swatch: Color,
    icon: String,
}

struct BuildColumnView {
    player: String,
    player_color: Color,
    range: String,
    rows: [BuildRowView; BUILD_ROWS],
}

/// The Personal tab's grade card and three summaries.
struct PersonalView {
    grade: String,
    grade_color: Color,
    grade_line: String,
    sections: [[(String, String); PERSONAL_ROWS]; 3],
}

struct Dossier {
    ended: bool,
    victory: bool,
    title: String,
    title_color: Color,
    glow_color: Color,
    local_name: PlayerName,
    local_name_color: Color,
    local_faction: String,
    local_kills: String,
    local_captures: String,
    local_crest: &'static str,
    opp_name: String,
    opp_name_color: Color,
    opp_faction: String,
    opp_kills: String,
    opp_captures: String,
    opp_crest: &'static str,
    damage_dealt: String,
    units_killed: String,
    units_lost: String,
    squads_lost: String,
    duration: String,
    vp_line: String,
    map_name: String,
    mvu: MvuView,
    personal: PersonalView,
    team_vp: [String; 2],
    team_wipes: [String; 2],
    seats: [[SeatView; SEATS_PER_TEAM]; 2],
    infantry: [UnitRowView; INFANTRY_ROWS],
    vehicles: [UnitRowView; VEHICLE_ROWS],
    unit_titles: [String; 2],
    inf_totals: [String; UNIT_COLS],
    veh_totals: [String; UNIT_COLS],
    graph_caption: String,
    graph_readout: String,
    graph_y: [String; GRID_DIV + 1],
    graph_x: [String; GRID_DIV + 1],
    legend: [LegendView; LEGEND_SLOTS],
    build_compare: bool,
    build: [BuildColumnView; 2],
    /// Each column's first entry, held inside the list.
    build_scroll: [usize; 2],
}

/// Build both overlays, hidden until the match ends or `stats_open` is set.
pub fn spawn_postgame_ui(
    commands: &mut Commands,
    images: &mut Assets<Image>,
    state: &mut PostgameState,
    icons: &UiIconBank,
) {
    let bytes = raster_match_graph(&[], series_max_for_metric(&[], 0), ChartPaper::MINT);
    let handle = if let Some(handle) = state.graph_image.clone() {
        if let Some(mut image) = images.get_mut(&handle) {
            write_graph_bytes(&mut image, bytes);
        }
        handle
    } else {
        let handle = images.add(blueprint_image(bytes));
        state.graph_image = Some(handle.clone());
        handle
    };
    state.graph_key = None;
    spawn_banner(commands, icons);
    spawn_dossier(commands, handle, icons);
}

/// Show, hide, and fill the post-match screens from the live sim.
///
/// `SimResource` is crate-private, so this signature stays inside the client.
#[allow(private_interfaces, clippy::too_many_arguments)]
pub fn handle_postgame_ui(
    mut state: ResMut<PostgameState>,
    sim: Res<SimResource>,
    icons: Option<Res<UiIconBank>>,
    mut images: ResMut<Assets<Image>>,
    mut ctrl: ResMut<PlayerControlState>,
    lobby: Option<Res<crate::lobby::LobbyState>>,
    history: Option<Res<MatchGraphHistory>>,
    hover: Option<Res<GraphHover>>,
    wheel: Option<Res<Messages<MouseWheel>>>,
    mut wheel_cursor: Local<MessageCursor<MouseWheel>>,
    names: NameSource,
    theme: Option<Res<UiTheme>>,
    mut ui: PostgameUi,
) {
    state.active_tab = state.active_tab.min(TAB_COUNT - 1);
    state.graph_metric = state.graph_metric.min(METRIC_COUNT - 1);
    let players = sim.world.players.len();
    let defaults = default_build_players(&sim);
    for (slot, default) in state.build_player.iter_mut().zip(defaults) {
        if slot.is_none_or(|p| p >= players.max(1)) {
            *slot = Some(default);
        }
    }

    let pressed: Vec<PgButton> = ui
        .clicks_q
        .iter()
        .filter_map(|(button, interaction)| {
            (*interaction == Interaction::Pressed).then_some(*button)
        })
        .collect();
    for button in pressed {
        apply_postgame_button(&mut state, button, players);
    }
    state.active_tab = state.active_tab.min(TAB_COUNT - 1);
    state.graph_metric = state.graph_metric.min(METRIC_COUNT - 1);

    let mut wheel_rows = 0.0f32;
    if let Some(events) = wheel.as_deref() {
        for event in wheel_cursor.read(events) {
            wheel_rows -= match event.unit {
                MouseScrollUnit::Line => event.y * 3.0,
                MouseScrollUnit::Pixel => event.y / 8.0,
            };
        }
    }
    if wheel_rows.abs() >= 1.0 && state.stats_open && state.active_tab == 4 {
        let hovered = ui
            .columns_q
            .iter()
            .find(|(_, interaction)| **interaction != Interaction::None)
            .map(|(column, _)| usize::from(column.0.min(1)));
        if let Some(col) = hovered {
            let next = state.build_scroll[col] as f32 + wheel_rows.round();
            state.build_scroll[col] = next.max(0.0) as usize;
        }
    }

    let ended = sim.world.winner_team.is_some();
    let menu_up = lobby
        .as_deref()
        .is_some_and(|lobby| lobby.open || lobby.loading_visible);
    let (show_banner, show_stats) =
        postgame_layers(ended, state.dismissed_banner, state.stats_open, menu_up);
    if !show_banner && !show_stats {
        for mut node in &mut ui.banner_q {
            set_display(&mut node, false);
        }
        for mut node in &mut ui.stats_q {
            set_display(&mut node, false);
        }
        return;
    }

    let theme = theme.as_deref();
    let paper = ChartPaper::of(theme);
    let mut graph = graph_view(&sim, history.as_deref(), state.graph_metric);
    let hover = hover.and_then(|h| plot_fraction(h.0?));
    let mut snap = build_dossier(&sim, &state, &graph, hover, names.replay());
    if riveted(theme) {
        snap.names_on_plates();
    } else {
        for line in &mut graph.series {
            let [r, g, b] = line.color;
            let c = paper.line(Color::srgb_u8(r, g, b)).to_srgba();
            line.color = [c.red, c.green, c.blue].map(|v| (v * 255.0).round() as u8);
        }
        snap.legend.iter_mut().for_each(|entry| entry.color = paper.line(entry.color));
    }
    if state.build_scroll != snap.build_scroll {
        state.build_scroll = snap.build_scroll;
    }
    let show_banner = show_banner && snap.ended;
    if show_banner || show_stats {
        ctrl.ui_pointer_busy = true;
    }
    for mut node in &mut ui.banner_q {
        set_display(&mut node, show_banner);
    }
    for mut node in &mut ui.stats_q {
        set_display(&mut node, show_stats);
    }
    for mut node in &mut ui.medal_q {
        set_display(&mut node, snap.victory);
    }
    for (panel, mut node) in &mut ui.tabs_q {
        set_display(&mut node, panel.0 == state.active_tab);
    }
    for (row, mut node) in &mut ui.rows_q {
        set_display(&mut node, row_shown(*row, &snap));
    }
    for (button, interaction, mut background, mut border, painted) in &mut ui.buttons_q {
        let (fill, edge) = button_colors(*button, *interaction, &state);
        painted.give(&mut background, fill);
        painted.give_edge(&mut border, edge);
    }
    for (role, mut text, mut color) in &mut ui.texts_q {
        let (value, tint) = text_for(*role, &snap, &state);
        if text.0 != value {
            text.0 = value;
        }
        if color.0 != tint {
            *color = TextColor(tint);
        }
    }
    for mut rule in &mut ui.rule_q {
        rule.set_if_neq(BackgroundColor(snap.title_color));
    }
    for (swatch, mut background) in &mut ui.swatches_q {
        let fill = swatch_color(*swatch, &snap);
        if background.0 != fill {
            *background = BackgroundColor(fill);
        }
    }
    if let Some(icons) = icons.as_deref() {
        for (crest, mut image) in &mut ui.crests_q {
            apply_icon(&mut image, icons, crest_symbol(*crest, &snap));
        }
        for (portrait, mut image) in &mut ui.portraits_q {
            apply_icon(&mut image, icons, portrait_symbol(*portrait, &snap));
        }
    }
    for mut node in &mut ui.graph_cursor_q {
        set_display(&mut node, hover.is_some());
        let left = Val::Percent(plot_pct_x(hover.unwrap_or(0.0)));
        if node.left != left {
            node.left = left;
        }
    }
    sync_graph(&mut state, &graph, paper, &mut images, &mut ui.graph_q);
}

/// `(banner, dossier)` visibility for this frame.
///
/// The banner (`GlobalZIndex` 230) and dossier (235) draw above the main menu (200).
/// Quit Match resets [`PostgameState`] while the sim still holds a winner, so without
/// the `menu_up` check the banner would reappear over the menu and only Continue
/// Playing could clear it. Both layers stay hidden while the menu or the loading
/// screen is up; Resume Match brings the result banner back.
fn postgame_layers(
    ended: bool,
    dismissed_banner: bool,
    stats_open: bool,
    menu_up: bool,
) -> (bool, bool) {
    if menu_up {
        return (false, false);
    }
    let banner = ended && !dismissed_banner && !stats_open;
    (banner, stats_open)
}

/// Apply one click. `players` is the match's seat count, for the build-order selectors.
fn apply_postgame_button(state: &mut PostgameState, button: PgButton, players: usize) {
    match button {
        PgButton::QuitBanner | PgButton::QuitStats => {
            // Hide the overlay immediately; the menu hand-off system consumes the
            // request later in the same frame and resets the rest of this state.
            state.quit_to_lobby = true;
            state.dismissed_banner = true;
            state.stats_open = false;
        }
        PgButton::OpenStats => state.stats_open = !state.stats_open,
        PgButton::Continue => {
            state.dismissed_banner = true;
            state.stats_open = false;
        }
        PgButton::CloseStats => state.stats_open = false,
        PgButton::Tab(tab) => state.active_tab = tab.min(TAB_COUNT - 1),
        PgButton::Metric(metric) => {
            let metric = metric.min(METRIC_COUNT - 1);
            if state.graph_metric != metric {
                state.graph_metric = metric;
                state.graph_key = None;
            }
        }
        PgButton::BuildMode => state.build_compare = !state.build_compare,
        PgButton::BuildPlayer { col, forward } => {
            let col = usize::from(col.min(1));
            if players > 0 {
                let current = state.build_player[col].unwrap_or(0).min(players - 1);
                let next = if forward {
                    (current + 1) % players
                } else {
                    (current + players - 1) % players
                };
                state.build_player[col] = Some(next);
                state.build_scroll[col] = 0;
            }
        }
        PgButton::BuildScroll { col, down } => {
            let col = usize::from(col.min(1));
            let step = BUILD_ROWS - 2;
            state.build_scroll[col] = if down {
                state.build_scroll[col].saturating_add(step)
            } else {
                state.build_scroll[col].saturating_sub(step)
            };
        }
    }
}

/// Squads and vehicles `index` lost for good, as the sim counts them.
fn squads_lost(sim: &SimResource, index: usize) -> u32 {
    sim.world.players.get(index).map_or(0, |player| player.squads_lost)
}

/// A unit table's heading. It says so when the army fielded more types than it has rows for.
fn unit_table_title(vehicle: bool, types: usize) -> String {
    let (title, rows) = if vehicle { ("Vehicle Stats", VEHICLE_ROWS) } else { ("Infantry Stats", INFANTRY_ROWS) };
    if types > rows { format!("{title}  ({rows} of {types} types; the total counts all)") } else { title.to_string() }
}

fn format_hms(total_secs: u64) -> String {
    let hours = total_secs / 3600;
    let minutes = (total_secs % 3600) / 60;
    let seconds = total_secs % 60;
    format!("{hours:02}:{minutes:02}:{seconds:02}")
}

fn format_mmss(total_secs: u64) -> String {
    format!("{:02}:{:02}", total_secs / 60, total_secs % 60)
}

fn format_hms_from_tick(tick: u64) -> String {
    format_hms(tick / u64::from(SIM_TICK_HZ))
}

pub(crate) fn mmss_from_tick(tick: u64) -> String {
    format_mmss(tick / u64::from(SIM_TICK_HZ))
}

fn pretty_map_name(raw: &str) -> String {
    let stem = raw.rsplit(['/', '\\']).next().unwrap_or(raw);
    let stem = stem
        .split('.')
        .next()
        .unwrap_or(stem)
        .trim()
        .replace('_', " ");
    let stem = stem.trim();
    if stem.is_empty() {
        return "Unknown Map".to_string();
    }
    let mut chars = stem.chars();
    let Some(first) = chars.next() else {
        return "Unknown Map".to_string();
    };
    let mut name = first.to_uppercase().collect::<String>();
    name.push_str(chars.as_str());
    name
}

/// How much of a unit's name fits beside its figures in Match Highlights.
const HIGHLIGHT_NAME_CHARS: usize = 21;
/// And of a whole highlight beside its label.
const HIGHLIGHT_CHARS: usize = 32;

pub(crate) fn clip_chars(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let mut out: String = text.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

fn n0(value: f32) -> String {
    let value = if value.is_finite() { value } else { 0.0 };
    // `+ 0.0` turns the `-0.0` of an empty float sum into `0`.
    format!("{:.0}", value.round() + 0.0)
}

pub(crate) fn efficiency_pct(dealt: f32, taken: f32) -> u32 {
    let denom = taken.max(100.0);
    ((dealt / denom) * 100.0).round() as u32
}

/// `light/medium/heavy/support`.
fn class_line(counts: &VehicleClassCounts) -> String {
    let [l, m, h, s] = [
        VehicleClass::Light,
        VehicleClass::Medium,
        VehicleClass::Heavy,
        VehicleClass::Support,
    ]
    .map(|class| counts.get(class));
    format!("{l}/{m}/{h}/{s}")
}

/// `mp/mu/fu`, whole numbers.
fn resource_triple(mp: f32, mu: f32, fu: f32) -> String {
    format!("{}/{}/{}", n0(mp), n0(mu), n0(fu))
}

/// The Macro & Economy score: Float Score weighed with how much of the income was spent.
fn macro_score(stats: &PlayerMatchStats) -> f32 {
    (stats.float_score() * 0.6 + stats.spending_efficiency_pct() * 0.4).clamp(0.0, 100.0)
}

fn grade_color(grade: &str) -> Color {
    match grade {
        "A+" | "A" => GRADE_GOOD,
        "B+" | "B" => INK,
        "C" | "D" => GRADE_FAIR,
        _ => CRIMSON_INK,
    }
}

/// The Most Valuable Unit: damage, kills, wipes and veterancy together (BUG-437).
fn pick_mvu(stats: &PlayerMatchStats) -> Option<&UnitTypeMatchStats> {
    stats.unit_stats.values().max_by(|a, b| {
        a.mvp_score()
            .total_cmp(&b.mvp_score())
            .then(a.kills.cmp(&b.kills))
            .then(a.produced.cmp(&b.produced))
            .then_with(|| b.unit_name.cmp(&a.unit_name))
    })
}

fn pick_assassin(stats: &PlayerMatchStats) -> Option<&UnitTypeMatchStats> {
    stats.unit_stats.values().max_by(|a, b| {
        a.kills
            .cmp(&b.kills)
            .then(a.total_damage().total_cmp(&b.total_damage()))
            .then(a.produced.cmp(&b.produced))
            .then_with(|| b.unit_name.cmp(&a.unit_name))
    })
}

fn pick_destroyer(stats: &PlayerMatchStats) -> Option<&UnitTypeMatchStats> {
    stats.unit_stats.values().max_by(|a, b| {
        a.vehicle_kills
            .cmp(&b.vehicle_kills)
            .then(a.vehicle_damage.total_cmp(&b.vehicle_damage))
            .then(a.total_damage().total_cmp(&b.total_damage()))
            .then_with(|| b.unit_name.cmp(&a.unit_name))
    })
}

fn pick_core_combatant(stats: &PlayerMatchStats) -> Option<&UnitTypeMatchStats> {
    stats.unit_stats.values().max_by(|a, b| {
        a.produced
            .cmp(&b.produced)
            .then(a.total_damage().total_cmp(&b.total_damage()))
            .then(a.kills.cmp(&b.kills))
            .then_with(|| b.unit_name.cmp(&a.unit_name))
    })
}

/// The largest change in the VP lead between two graph samples, seen from `team`:
/// `(swing, tick)`.
fn biggest_vp_swing(samples: &[GraphSample], team: usize) -> Option<(i32, u64)> {
    let lead = |sample: &GraphSample| -> Option<i32> {
        Some(*sample.team_vp.get(team)? - *sample.team_vp.get(1 - team.min(1))?)
    };
    let mut best: Option<(i32, u64)> = None;
    for pair in samples.windows(2) {
        let (Some(before), Some(after)) = (lead(&pair[0]), lead(&pair[1])) else {
            continue;
        };
        let swing = after - before;
        if swing != 0 && best.is_none_or(|(top, _)| swing.abs() > top.abs()) {
            best = Some((swing, pair[1].tick));
        }
    }
    best
}

fn local_ctx(sim: &SimResource) -> LocalCtx {
    let pid = sim.local_player_id as usize;
    let team_id = sim
        .world
        .players
        .get(pid)
        .map(|player| player.team)
        .unwrap_or(0);
    let team = if team_id == 0 { 0 } else { 1 };
    let victory = sim.world.winner_team == Some(team as u8);
    LocalCtx {
        pid,
        team,
        enemy: 1 - team,
        ended: sim.world.winner_team.is_some(),
        victory,
    }
}

/// A computer without a name of its own, told from the others by its seat.
pub(crate) fn cpu_name(index: usize) -> String {
    format!("CPU {}", index + 1)
}

pub(crate) fn seat_name(sim: &SimResource, index: usize, faction: Faction) -> String {
    match sim.slot_controllers.get(index) {
        Some(SlotController::Human { name, .. }) => {
            let name = name.trim();
            if name.is_empty() {
                format!("Player {}", index + 1)
            } else {
                name.to_string()
            }
        }
        // A computer that plays as a general goes by that name.
        Some(SlotController::TacticalAi) => {
            let general = sim.ais.get(index).and_then(|ai| ai.persona());
            general.map_or_else(|| cpu_name(index), |p| p.name.to_string())
        }
        Some(SlotController::LlmAi { model }) => {
            let short = model
                .rsplit(['/', '\\'])
                .next()
                .unwrap_or(model.as_str())
                .trim();
            if short.is_empty() {
                cpu_name(index)
            } else {
                format!("CPU {short}")
            }
        }
        _ => format!("{} Commander", faction.display_name()),
    }
}

/// Put the generals' names in a match's list of player names, as a replay saves it.
pub(crate) fn name_generals(names: &mut [String], ais: &[poz2_sim::TacticalAiController]) {
    for (name, ai) in names.iter_mut().zip(ais) {
        if let Some(general) = ai.persona() {
            general.name.clone_into(name);
        }
    }
}

pub(crate) fn seat_is_ai(sim: &SimResource, index: usize) -> bool {
    matches!(
        sim.slot_controllers.get(index),
        Some(SlotController::TacticalAi | SlotController::LlmAi { .. })
    )
}

pub(crate) fn faction_crest_symbol(faction: Faction, ai: bool) -> &'static str {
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

fn opponent_index(sim: &SimResource, ctx: &LocalCtx) -> Option<usize> {
    sim.world.players.iter().position(|player| {
        let team = if player.team == 0 { 0 } else { 1 };
        team == ctx.enemy
    })
}

/// The Construction columns' players before anyone picks: you, then your opponent.
fn default_build_players(sim: &SimResource) -> [usize; 2] {
    let ctx = local_ctx(sim);
    let last = sim.world.players.len().saturating_sub(1);
    let local = ctx.pid.min(last);
    [local, opponent_index(sim, &ctx).unwrap_or(local)]
}

fn player_color(sim: &SimResource, index: usize, ctx: &LocalCtx) -> Color {
    let Some(player) = sim.world.players.get(index) else {
        return PAPER;
    };
    crate::player_color_srgb(
        player.id,
        player.team,
        ctx.pid.min(u8::MAX as usize) as u8,
        ctx.team as u8,
    )
}

/// A player colour dark enough to read on parchment.
fn ink_tone(color: Color) -> Color {
    let srgba = color.to_srgba();
    let k = 0.62;
    legible(Color::srgb(srgba.red * k, srgba.green * k, srgba.blue * k), PARCHMENT)
}

/// Most characters of a name with a tag: two lines of the narrowest cell.
const TAGGED_NAME_CHARS: usize = 30;

/// The scorecard's name of a player. One with a tag gives up some of the name for it.
fn card_name(name: &PlayerName) -> String {
    let plain = name.pilot == SeatPilot::Own && poz2_net::split_tag(&name.name).is_none();
    if plain { name.name.clone() } else { name.fitted(TAGGED_NAME_CHARS) }
}

fn build_dossier(
    sim: &SimResource,
    state: &PostgameState,
    graph: &GraphView,
    hover: Option<f32>,
    replay: Option<&ReplayNames>,
) -> Dossier {
    let name_of = |index: usize| PlayerName::of(sim, index, replay);
    let ctx = local_ctx(sim);
    let empty = PlayerMatchStats::default();
    let local_player = sim.world.players.get(ctx.pid);
    let local_faction = local_player
        .map(|player| player.faction)
        .unwrap_or(Faction::Soviet);
    let local_stats = sim.world.match_stats.players.get(ctx.pid).unwrap_or(&empty);
    let local_ai = seat_is_ai(sim, ctx.pid);
    let opp_index = opponent_index(sim, &ctx);
    let opp_player = opp_index.and_then(|index| sim.world.players.get(index));
    let opp_faction = opp_player
        .map(|player| player.faction)
        .unwrap_or(Faction::Wehrmacht);
    let opp_stats = opp_index
        .and_then(|index| sim.world.match_stats.players.get(index))
        .unwrap_or(&empty);
    let local_vp = sim.world.team_vp.get(ctx.team).copied().unwrap_or(0).max(0);
    let enemy_vp = sim
        .world
        .team_vp
        .get(ctx.enemy)
        .copied()
        .unwrap_or(0)
        .max(0);

    let mut seats = [
        std::array::from_fn(|_| SeatView::empty()),
        std::array::from_fn(|_| SeatView::empty()),
    ];
    let mut filled = [0usize; 2];
    let mut team_wipes = [0u32; 2];
    for (index, player) in sim.world.players.iter().enumerate() {
        let team = if player.team == 0 { 0 } else { 1 };
        let stats = sim.world.match_stats.players.get(index).unwrap_or(&empty);
        team_wipes[team] += stats.squads_wiped;
        let slot = filled[team];
        if slot >= SEATS_PER_TEAM {
            continue;
        }
        filled[team] = slot + 1;
        seats[team][slot] = SeatView {
            shown: true,
            name: card_name(&name_of(index)),
            name_color: player_color(sim, index, &ctx),
            cells: overview_cells(stats),
            crest: faction_crest_symbol(player.faction, seat_is_ai(sim, index)),
        };
    }

    let mut infantry = std::array::from_fn(|_| UnitRowView::empty());
    let mut vehicles = std::array::from_fn(|_| UnitRowView::empty());
    let inf_units = collect_units(local_stats, false);
    let veh_units = collect_units(local_stats, true);
    fill_unit_rows(local_faction, &inf_units, &mut infantry);
    fill_unit_rows(local_faction, &veh_units, &mut vehicles);

    let metric = state.graph_metric.min(METRIC_COUNT - 1);
    let read_at = graph.timeline.tick_at(hover.unwrap_or(1.0));
    let legend = std::array::from_fn(|slot| {
        let line = if graph.per_team {
            ["Your Team", "Enemy Team"].get(slot).map(|name| (name.to_string(), team_color(sim, slot, &ctx)))
        } else {
            let player = sim.world.players.get(slot);
            player.map(|_| (clip_name(&name_of(slot).name, 14), player_color(sim, slot, &ctx)))
        };
        let (name, color) = line.unwrap_or((String::new(), PARCHMENT_DEEP));
        let index = if graph.per_team { team_line(slot, &ctx) } else { slot };
        LegendView {
            shown: !name.is_empty(),
            name: match graph.timeline.value_at(index, read_at) {
                Some(value) => format!("{name}  {}", metric_text(metric, value)),
                None => name,
            },
            color,
        }
    });

    let defaults = default_build_players(sim);
    let mut build_scroll = [0usize; 2];
    let build = std::array::from_fn(|col| {
        let index = state.build_player[col].unwrap_or(defaults[col]);
        let (view, scroll) = match sim.world.players.get(index) {
            Some(player) => build_column(
                sim.world.match_stats.players.get(index).unwrap_or(&empty),
                player.faction,
                seat_is_ai(sim, index),
                card_name(&name_of(index)),
                player_color(sim, index, &ctx),
                state.build_scroll[col],
            ),
            None => build_column(&empty, local_faction, false, "—".to_string(), INK, 0),
        };
        build_scroll[col] = scroll;
        view
    });

    Dossier {
        ended: ctx.ended,
        victory: ctx.victory,
        title: if ctx.victory {
            "VICTORY!".to_string()
        } else {
            "DEFEAT".to_string()
        },
        title_color: if ctx.victory { GOLD } else { CRIMSON },
        glow_color: if ctx.victory { GOLD_GLOW } else { CRIMSON_GLOW },
        local_name: name_of(ctx.pid),
        local_name_color: player_color(sim, ctx.pid, &ctx),
        local_faction: local_faction.display_name().to_string(),
        local_kills: local_stats.units_killed.to_string(),
        local_captures: local_stats.captures.to_string(),
        local_crest: faction_crest_symbol(local_faction, local_ai),
        opp_name: opp_index
            .map(|index| card_name(&name_of(index)))
            .unwrap_or_else(|| "—".to_string()),
        opp_name_color: opp_index
            .map(|index| player_color(sim, index, &ctx))
            .unwrap_or(MUTED),
        opp_faction: if opp_index.is_some() {
            opp_faction.display_name().to_string()
        } else {
            "—".to_string()
        },
        opp_kills: opp_stats.units_killed.to_string(),
        opp_captures: opp_stats.captures.to_string(),
        opp_crest: if opp_index.is_some() {
            faction_crest_symbol(
                opp_faction,
                opp_index.is_some_and(|index| seat_is_ai(sim, index)),
            )
        } else {
            ""
        },
        damage_dealt: n0(local_stats.damage_dealt),
        units_killed: local_stats.units_killed.to_string(),
        units_lost: local_stats.units_lost.to_string(),
        squads_lost: squads_lost(sim, ctx.pid).to_string(),
        duration: format_hms_from_tick(sim.world.tick),
        vp_line: format!("{local_vp} - {enemy_vp}"),
        map_name: pretty_map_name(&sim.world.map_name),
        mvu: mvu_view(local_stats, local_faction),
        personal: personal_view(
            local_stats,
            &sim.world.match_stats.graph_samples,
            ctx.team,
            sim.world.tick,
        ),
        team_vp: [
            format!("Victory Points {}", sim.world.team_vp[0].max(0)),
            format!("Victory Points {}", sim.world.team_vp[1].max(0)),
        ],
        // What one team lost, the other wiped out.
        team_wipes: team_wipes.map(|n| format!("Squad Wipes {n}")),
        seats,
        infantry,
        vehicles,
        unit_titles: [unit_table_title(false, inf_units.len()), unit_table_title(true, veh_units.len())],
        inf_totals: unit_totals(&inf_units),
        veh_totals: unit_totals(&veh_units),
        graph_caption: METRIC_AXES[usize::from(metric)].to_string(),
        graph_readout: match hover {
            Some(_) => format!("Values at {}", mmss_from_tick(read_at)),
            None => "Final values (point at the chart for any moment)".to_string(),
        },
        graph_y: std::array::from_fn(|i| fmt_axis(graph.ymax * i as f32 / GRID_DIV as f32)),
        graph_x: graph_x_labels(&graph.timeline),
        legend,
        build_compare: state.build_compare,
        build,
        build_scroll,
    }
}

/// One Overview row: K / D, dealt, taken, wiped, vehicles killed and lost by class, vet
/// stars, gathered / spent, Float Score and territory (BUG-437).
fn overview_cells(stats: &PlayerMatchStats) -> [String; OVERVIEW_COLS] {
    [
        format!("{} / {}", stats.units_killed, stats.units_lost),
        n0(stats.damage_dealt),
        n0(stats.damage_taken),
        stats.squads_wiped.to_string(),
        class_line(&stats.vehicles_destroyed),
        class_line(&stats.vehicles_lost),
        stats.vet_stars_earned.to_string(),
        format!("{} / {}", n0(stats.total_gathered()), n0(stats.total_spent())),
        n0(stats.float_score()),
        format!("{}%", n0(stats.territory_pct())),
    ]
}

fn collect_units(stats: &PlayerMatchStats, vehicle: bool) -> Vec<&UnitTypeMatchStats> {
    let mut rows: Vec<&UnitTypeMatchStats> = stats
        .unit_stats
        .values()
        .filter(|unit| unit.is_vehicle == vehicle)
        .collect();
    rows.sort_by(|a, b| {
        b.produced
            .cmp(&a.produced)
            .then(b.total_damage().total_cmp(&a.total_damage()))
            .then_with(|| a.unit_name.cmp(&b.unit_name))
    });
    rows
}

fn fill_unit_rows(faction: Faction, units: &[&UnitTypeMatchStats], out: &mut [UnitRowView]) {
    for (slot, dest) in out.iter_mut().enumerate() {
        *dest = if let Some(unit) = units.get(slot) {
            UnitRowView::from_unit(faction, unit)
        } else {
            UnitRowView::empty()
        };
    }
}

fn unit_totals(units: &[&UnitTypeMatchStats]) -> [String; UNIT_COLS] {
    let produced: u32 = units.iter().map(|unit| unit.produced).sum();
    let lost: u32 = units.iter().map(|unit| unit.lost).sum();
    let kills: u32 = units.iter().map(|unit| unit.kills).sum();
    let inf: f32 = units.iter().map(|unit| unit.infantry_damage).sum();
    let veh: f32 = units.iter().map(|unit| unit.vehicle_damage).sum();
    let taken: f32 = units.iter().map(|unit| unit.damage_taken).sum();
    let vet: u32 = units.iter().map(|unit| unit.vet_stars).sum();
    [
        produced.to_string(),
        lost.to_string(),
        kills.to_string(),
        n0(inf),
        n0(veh),
        n0(taken),
        format!("{}%", efficiency_pct(inf + veh, taken)),
        vet.to_string(),
        summed_source(units),
    ]
}

fn summed_source(units: &[&UnitTypeMatchStats]) -> String {
    let mut totals: BTreeMap<&str, f32> = BTreeMap::new();
    for unit in units {
        for (name, amount) in &unit.damage_from {
            *totals.entry(name.as_str()).or_default() += *amount;
        }
    }
    totals
        .into_iter()
        .max_by(|a, b| a.1.total_cmp(&b.1).then_with(|| b.0.cmp(a.0)))
        .map(|(name, _)| clip_chars(name, 18))
        .unwrap_or_else(|| "None".to_string())
}

fn mvu_view(stats: &PlayerMatchStats, faction: Faction) -> MvuView {
    match pick_mvu(stats) {
        Some(unit) => MvuView {
            name: clip_chars(&unit.unit_name, 28),
            stats: [
                n0(unit.total_damage()),
                unit.kills.to_string(),
                unit.wipes.to_string(),
                format!("{}%", unit.efficiency_pct()),
                unit.vet_stars.to_string(),
                n0(unit.damage_taken),
                unit.lost.to_string(),
                unit.produced.to_string(),
            ],
            portrait: unit_portrait_symbol(faction, unit.role, &unit.unit_name, unit.is_mortar),
        },
        None => MvuView {
            name: "No units fielded".to_string(),
            stats: std::array::from_fn(|i| if i == 3 { "0%".to_string() } else { "0".to_string() }),
            portrait: "",
        },
    }
}

/// The Personal tab's grade and its three summaries (BUG-437).
fn personal_view(
    stats: &PlayerMatchStats,
    samples: &[GraphSample],
    team: usize,
    ticks: u64,
) -> PersonalView {
    let score = macro_score(stats);
    let grade = score_grade(score);
    let kd = if stats.units_lost == 0 {
        stats.units_killed as f32
    } else {
        stats.units_killed as f32 / stats.units_lost as f32
    };
    let [avg_mp, avg_mu, avg_fu] = stats.average_float();
    let row = |label: &str, value: String| (label.to_string(), clip_chars(&value, HIGHLIGHT_CHARS));
    let combat = [
        row("K / D", format!("{} / {} ({kd:.2})", stats.units_killed, stats.units_lost)),
        row("Damage Dealt", n0(stats.damage_dealt)),
        row("Damage Taken", n0(stats.damage_taken)),
        row(
            "Efficiency",
            format!("{}%", efficiency_pct(stats.damage_dealt, stats.damage_taken)),
        ),
        row("Squads Wiped", stats.squads_wiped.to_string()),
        row(
            "Vehicles Killed",
            format!("{} ({})", stats.vehicles_destroyed.total(), class_line(&stats.vehicles_destroyed)),
        ),
        row(
            "Vehicles Lost",
            format!("{} ({})", stats.vehicles_lost.total(), class_line(&stats.vehicles_lost)),
        ),
        row("Vet Stars Earned", stats.vet_stars_earned.to_string()),
    ];
    let economy = [
        row("Macro Grade", format!("{grade} ({})", n0(score))),
        row("Float Score", format!("{} / 100", n0(stats.float_score()))),
        row("Avg Bank MP/MU/FU", resource_triple(avg_mp, avg_mu, avg_fu)),
        row("Gathered", n0(stats.total_gathered())),
        row(
            "Spent",
            format!("{} ({}%)", n0(stats.total_spent()), n0(stats.spending_efficiency_pct())),
        ),
        row("Territory", format!("{}% avg", n0(stats.territory_pct()))),
        row("Cut-off Time", format_mmss(u64::from(stats.cutoff_secs))),
        row("APM", format!("{:.1}", stats.apm(ticks))),
    ];
    let dash = || "—".to_string();
    let highlights = [
        row(
            "First Vehicle",
            stats
                .first_vehicle_tick
                .map(|tick| format!("{} {}", mmss_from_tick(tick), stats.first_vehicle_name))
                .unwrap_or_else(dash),
        ),
        row(
            "First Squad Wipe",
            stats.first_wipe_tick.map(mmss_from_tick).unwrap_or_else(dash),
        ),
        row(
            "Biggest VP Swing",
            biggest_vp_swing(samples, team)
                .map(|(swing, tick)| format!("{swing:+} at {}", mmss_from_tick(tick)))
                .unwrap_or_else(dash),
        ),
        row(
            "Longest Vet Squad",
            stats
                .longest_veteran
                .as_ref()
                .map(|vet| {
                    format!(
                        "{} V{} {}",
                        clip_chars(&vet.name, HIGHLIGHT_NAME_CHARS),
                        vet.vet_level,
                        mmss_from_tick(vet.lifetime_ticks)
                    )
                })
                .unwrap_or_else(dash),
        ),
        row(
            "Assassin",
            pick_assassin(stats)
                .filter(|unit| unit.kills > 0)
                .map(|unit| format!("{}, {} kills", clip_chars(&unit.unit_name, HIGHLIGHT_NAME_CHARS), unit.kills))
                .unwrap_or_else(dash),
        ),
        row(
            "Destroyer",
            pick_destroyer(stats)
                .filter(|unit| unit.vehicle_kills > 0 || unit.vehicle_damage > 0.0)
                .map(|unit| format!("{}, {} veh", clip_chars(&unit.unit_name, HIGHLIGHT_NAME_CHARS), unit.vehicle_kills))
                .unwrap_or_else(dash),
        ),
        row(
            "Core Combatant",
            pick_core_combatant(stats)
                .map(|unit| format!("{}, {} built", clip_chars(&unit.unit_name, HIGHLIGHT_NAME_CHARS), unit.produced))
                .unwrap_or_else(dash),
        ),
        row("Orders Issued", stats.commands_issued.to_string()),
    ];
    PersonalView {
        grade: grade.to_string(),
        grade_color: grade_color(grade),
        grade_line: format!("Float Score {}", n0(stats.float_score())),
        sections: [combat, economy, highlights],
    }
}

/// The colour of a build-order entry's kind.
fn build_kind_color(kind: BuildEntryKind) -> Color {
    match kind {
        BuildEntryKind::Building => Color::srgb(0.38, 0.40, 0.44),
        BuildEntryKind::Unit => Color::srgb(0.36, 0.42, 0.22),
        BuildEntryKind::CallIn => Color::srgb(0.66, 0.50, 0.18),
        BuildEntryKind::Research => Color::srgb(0.22, 0.38, 0.64),
        BuildEntryKind::Upgrade => Color::srgb(0.56, 0.22, 0.20),
    }
}

/// The icon of a build-order entry, or `""`.
fn build_icon(faction: Faction, entry: &BuildOrderEntry) -> String {
    if entry.icon_key.starts_with("Icons_") {
        return entry.icon_key.clone();
    }
    let icon = match entry.kind {
        BuildEntryKind::Unit => entry.role.map(|role| {
            crate::gui::squad_retail_icons(faction, &entry.icon_key, &entry.name)
                .map(|icons| icons.0)
                .unwrap_or_else(|| unit_portrait_symbol(faction, role, &entry.name, entry.is_mortar))
        }),
        BuildEntryKind::Building => entry
            .building
            .map(|kind| crate::gui::production_building_icon(faction, kind)),
        _ => None,
    };
    icon.unwrap_or("").to_string()
}

/// One Construction column: the starting bank at `00:00`, then every purchase, from
/// `scroll` (held inside the list; returned).
fn build_column(
    stats: &PlayerMatchStats,
    faction: Faction,
    ai: bool,
    player: String,
    color: Color,
    scroll: usize,
) -> (BuildColumnView, usize) {
    let total = stats.build_order.len() + 1;
    let scroll = scroll.min(total.saturating_sub(BUILD_ROWS));
    let start = BuildRowView {
        shown: true,
        time: "00:00".to_string(),
        name: "Match Start".to_string(),
        cost: "—".to_string(),
        float: resource_triple(stats.start_bank[0], stats.start_bank[1], stats.start_bank[2]),
        swatch: PARCHMENT_EDGE,
        icon: faction_crest_symbol(faction, ai).to_string(),
    };
    let rows = std::array::from_fn(|slot| {
        let index = scroll + slot;
        if index == 0 {
            return start.clone();
        }
        match stats.build_order.get(index - 1) {
            Some(entry) => BuildRowView {
                shown: true,
                time: mmss_from_tick(entry.tick),
                name: clip_chars(&entry.name, 27),
                cost: if entry.cost_mp + entry.cost_mun + entry.cost_fuel <= 0.0 {
                    "Free".to_string()
                } else {
                    resource_triple(entry.cost_mp, entry.cost_mun, entry.cost_fuel)
                },
                float: resource_triple(entry.float_mp, entry.float_mun, entry.float_fuel),
                swatch: build_kind_color(entry.kind),
                icon: build_icon(faction, entry),
            },
            None => BuildRowView {
                shown: false,
                time: String::new(),
                name: String::new(),
                cost: String::new(),
                float: String::new(),
                swatch: PARCHMENT_DEEP,
                icon: String::new(),
            },
        }
    });
    let last = (scroll + BUILD_ROWS).min(total);
    let view = BuildColumnView {
        player: clip_chars(&player, 22),
        player_color: color,
        range: format!("Entries {}-{last} of {total}  (MP/MU/FU)", scroll + 1),
        rows,
    };
    (view, scroll)
}

impl SeatView {
    fn empty() -> Self {
        Self {
            shown: false,
            name: String::new(),
            name_color: INK,
            cells: std::array::from_fn(|_| String::new()),
            crest: "",
        }
    }
}

impl UnitRowView {
    fn empty() -> Self {
        Self {
            shown: false,
            name: String::new(),
            cells: std::array::from_fn(|_| String::new()),
            portrait: "",
        }
    }

    fn from_unit(faction: Faction, unit: &UnitTypeMatchStats) -> Self {
        Self {
            shown: true,
            name: clip_chars(&unit.unit_name, 30),
            cells: [
                unit.produced.to_string(),
                unit.lost.to_string(),
                unit.kills.to_string(),
                n0(unit.infantry_damage),
                n0(unit.vehicle_damage),
                n0(unit.damage_taken),
                format!("{}%", unit.efficiency_pct()),
                unit.vet_stars.to_string(),
                clip_chars(unit.most_damage_from(), 18),
            ],
            portrait: unit_portrait_symbol(faction, unit.role, &unit.unit_name, unit.is_mortar),
        }
    }
}

fn graph_series_for_metric(stats: &MatchStats, metric: u8, colors: &[[u8; 3]]) -> Vec<GraphSeries> {
    let players = stats
        .graph_samples
        .iter()
        .map(|sample| metric_len(sample, metric))
        .max()
        .unwrap_or(0)
        .max(stats.players.len())
        .min(8);
    let mut series = Vec::with_capacity(players);
    for player in 0..players {
        series.push(GraphSeries {
            color: colors.get(player).copied().unwrap_or([180, 180, 180]),
            values: stats
                .graph_samples
                .iter()
                .map(|sample| metric_value(sample, metric, player))
                .collect(),
        });
    }
    series
}

fn metric_len(sample: &GraphSample, metric: u8) -> usize {
    match metric {
        1 => sample.resource_float.len(),
        2 => sample.points_held.len(),
        3 => sample.float_score.len(),
        _ => sample.army_value.len(),
    }
}

fn metric_value(sample: &GraphSample, metric: u8, player: usize) -> f32 {
    match metric {
        1 => sample.resource_float.get(player).copied().unwrap_or(0.0),
        2 => sample.points_held.get(player).copied().unwrap_or(0) as f32,
        3 => sample.float_score.get(player).copied().unwrap_or(100.0),
        _ => sample.army_value.get(player).copied().unwrap_or(0.0),
    }
}

/// The [`Curve`] of a metric the sim does not sample.
fn curve_of(metric: u8) -> Option<Curve> {
    Curve::ALL.get(usize::from(metric.checked_sub(SIM_METRICS)?)).copied()
}

/// One value of `metric` as the legend shows it.
fn metric_text(metric: u8, value: f32) -> String {
    curve_of(metric).map_or_else(|| n0(value), |curve| curve.format(value))
}

/// The world team drawn as legend entry `slot`: yours first.
fn team_line(slot: usize, ctx: &LocalCtx) -> usize {
    if slot == 0 { ctx.team } else { ctx.enemy }
}

/// A team's colour is its first player's, or yours for your own team.
fn team_color(sim: &SimResource, slot: usize, ctx: &LocalCtx) -> Color {
    let index = if slot == 0 { Some(ctx.pid) } else { opponent_index(sim, ctx) };
    index.map_or(MUTED, |index| player_color(sim, index, ctx))
}

fn graph_view(sim: &SimResource, history: Option<&MatchGraphHistory>, metric: u8) -> GraphView {
    let curve = curve_of(metric);
    let mut colors = player_line_colors(sim);
    let Some(curve) = curve else {
        let stats = &sim.world.match_stats;
        let series = graph_series_for_metric(stats, metric, &colors);
        let timeline = Timeline {
            ticks: stats.graph_samples.iter().map(|s| s.tick).collect(),
            lines: series.iter().map(|line| line.values.clone()).collect(),
        };
        let ymax = series_max_for_metric(&series, metric);
        return GraphView { timeline, series, ymax, per_team: false };
    };
    let timeline = match history {
        Some(history) => curve.timeline(&sim.world, history),
        None => curve.timeline(&sim.world, &MatchGraphHistory::default()),
    };
    if curve.per_team() {
        let ctx = local_ctx(sim);
        colors = [0, 1]
            .map(|team| {
                let c = team_color(sim, usize::from(team != ctx.team), &ctx).to_srgba();
                [c.red, c.green, c.blue].map(|v| (v * 255.0).round() as u8)
            })
            .to_vec();
    }
    let highest = timeline.lines.iter().flatten().copied().filter(|v| v.is_finite()).fold(0.0, f32::max);
    let series = timeline
        .on_even_grid()
        .into_iter()
        .enumerate()
        .map(|(line, values)| GraphSeries { color: colors.get(line).copied().unwrap_or([180, 180, 180]), values })
        .collect();
    GraphView { timeline, series, ymax: curve.axis_max(highest), per_team: curve.per_team() }
}

/// Match time at each labelled division of the X axis.
fn graph_x_labels(timeline: &Timeline) -> [String; GRID_DIV + 1] {
    std::array::from_fn(|i| mmss_from_tick(timeline.tick_at(i as f32 / GRID_DIV as f32)))
}

/// Changes whenever the raster would.
fn graph_cache_key(graph: &GraphView, metric: u8) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    let mut mix = |value: u64| hash = hash.wrapping_mul(0x100_0000_01b3).wrapping_add(value);
    mix(u64::from(metric));
    mix(u64::from(graph.ymax.to_bits()));
    mix(graph.timeline.ticks.len() as u64);
    let (first, last) = graph.timeline.span();
    mix(first);
    mix(last);
    for line in &graph.series {
        line.color.iter().for_each(|c| mix(u64::from(*c)));
        mix(line.values.len() as u64);
        line.values.iter().for_each(|v| mix(u64::from(v.to_bits())));
    }
    hash.wrapping_add(1)
}

fn player_line_colors(sim: &SimResource) -> Vec<[u8; 3]> {
    let ctx = local_ctx(sim);
    let local_pid = ctx.pid.min(u8::MAX as usize) as u8;
    sim.world
        .players
        .iter()
        .map(|player| crate::player_color_rgb8(player.id, player.team, local_pid, ctx.team as u8))
        .collect()
}

/// Exact retail Scaleform `GraphContent::setGraphLabels` floor-and-step scaling
/// parsed from `coh2ui.gfx`:
/// - `GT_ArmyValue` (0): floor 2000, step 1000
/// - `GT_ResourceFloat` (1): floor 3000, step 1500
/// - `PointsHeld` (2): floor 10, step 2
///
/// The Float Score (3, Milestone 77) always runs `0..=100`.
fn series_max_for_metric(series: &[GraphSeries], metric: u8) -> f32 {
    let (floor, step) = match metric {
        1 => (3000.0f32, 1500.0f32),
        2 => (10.0f32, 2.0f32),
        3 => return 100.0,
        _ => (2000.0f32, 1000.0f32),
    };
    let max_v = series
        .iter()
        .flat_map(|line| line.values.iter().copied())
        .filter(|value| value.is_finite())
        .fold(0.0f32, f32::max)
        .max(0.0);
    if max_v < floor {
        floor
    } else {
        (max_v / step).ceil() * step
    }
}

fn fmt_axis(value: f32) -> String {
    let rounded = if value.is_finite() { value.round() } else { 0.0 };
    format!("{}", rounded.clamp(0.0, 999_999.0) as i32)
}

/// Where a fraction `0..=1` of the X axis lies, as a percentage of the graph's width.
fn plot_pct_x(fraction: f32) -> f32 {
    let pad = PLOT_PAD_X / GRAPH_W as f32;
    (pad + fraction * (1.0 - 2.0 * pad)) * 100.0
}

/// The other way round: how far along the X axis a fraction of the graph's width lies.
/// `None` well outside the plot.
fn plot_fraction(width_fraction: f32) -> Option<f32> {
    let pad = PLOT_PAD_X / GRAPH_W as f32;
    let at = (width_fraction - pad) / (1.0 - 2.0 * pad);
    (-0.02..=1.02).contains(&at).then(|| at.clamp(0.0, 1.0))
}

/// Where a fraction `0..=1` of the Y axis (from the bottom) lies, as a percentage of the
/// graph's height from its top.
fn plot_pct_y(fraction: f32) -> f32 {
    let pad = PLOT_PAD_Y / GRAPH_H as f32;
    (pad + (1.0 - fraction) * (1.0 - 2.0 * pad)) * 100.0
}

fn plot_left() -> f32 {
    PLOT_PAD_X
}

fn plot_right() -> f32 {
    GRAPH_W as f32 - 1.0 - PLOT_PAD_X
}

fn plot_top() -> f32 {
    PLOT_PAD_Y
}

fn plot_bottom() -> f32 {
    GRAPH_H as f32 - 1.0 - PLOT_PAD_Y
}

/// The chart: graph paper, axes and one thick anti-aliased line per player. Labels and
/// the legend are UI text over and around it, so they stay sharp at any size.
fn raster_match_graph(series: &[GraphSeries], ymax: f32, on: ChartPaper) -> Vec<u8> {
    let mut buf = vec![0u8; GRAPH_W as usize * GRAPH_H as usize * 4];
    fill_buf(&mut buf, on.paper);
    draw_grid(&mut buf, on);
    draw_axes(&mut buf, on.axis);
    let mut coverage = vec![0.0f32; GRAPH_W as usize * GRAPH_H as usize];
    for line in series {
        let points = series_points(line, ymax);
        let shadow: Vec<(f32, f32)> = points.iter().map(|(x, y)| (x + 2.0, y + 3.0)).collect();
        stroke(&mut buf, &mut coverage, &shadow, LINE_HALF_W + 0.6, on.ink, 0.18);
        stroke(&mut buf, &mut coverage, &points, LINE_HALF_W, line.color, 1.0);
        if let Some(&(x, y)) = points.last() {
            dot(&mut buf, x, y, LINE_HALF_W + 4.4, on.ink, 1.0);
            dot(&mut buf, x, y, LINE_HALF_W + 2.6, line.color, 1.0);
        }
    }
    buf
}

fn series_points(series: &GraphSeries, ymax: f32) -> Vec<(f32, f32)> {
    let count = series.values.len();
    series
        .values
        .iter()
        .enumerate()
        .map(|(index, value)| value_to_xy(index, count, finite_value(*value), ymax))
        .collect()
}

fn blueprint_image(bytes: Vec<u8>) -> Image {
    let mut image = Image::new(
        Extent3d {
            width: GRAPH_W,
            height: GRAPH_H,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        bytes,
        TextureFormat::Rgba8UnormSrgb,
        // Until the page is opened ([`crate::on_first_use`]).
        RenderAssetUsages::MAIN_WORLD,
    );
    image.texture_descriptor.label = Some("post-game graph");
    // Filtered: the raster is drawn at about half its size at 1080p (BUG-436).
    image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        mag_filter: ImageFilterMode::Linear,
        min_filter: ImageFilterMode::Linear,
        mipmap_filter: ImageFilterMode::Linear,
        ..default()
    });
    image
}

fn write_graph_bytes(image: &mut Image, bytes: Vec<u8>) {
    if crate::engine_helpers::pixels(image).len() == bytes.len() {
        image.data = Some(bytes);
    } else {
        let usage = image.asset_usage;
        *image = blueprint_image(bytes);
        image.asset_usage = usage;
    }
}

fn fill_buf(buf: &mut [u8], color: [u8; 3]) {
    for px in buf.as_chunks_mut::<4>().0 {
        px[0] = color[0];
        px[1] = color[1];
        px[2] = color[2];
        px[3] = 255;
    }
}

fn fill_rect(buf: &mut [u8], x0: i32, y0: i32, x1: i32, y1: i32, color: [u8; 3]) {
    let (w, h) = (GRAPH_W as i32, GRAPH_H as i32);
    for y in y0.max(0)..=y1.min(h - 1) {
        for x in x0.max(0)..=x1.min(w - 1) {
            let index = (y as usize * GRAPH_W as usize + x as usize) * 4;
            buf[index..index + 3].copy_from_slice(&color);
            buf[index + 3] = 255;
        }
    }
}

/// Minor lines every fifth of a division, major lines (two pixels) at each label.
fn draw_grid(buf: &mut [u8], on: ChartPaper) {
    let lines = GRID_DIV * GRID_MINOR;
    let (left, right, top, bottom) = (plot_left(), plot_right(), plot_top(), plot_bottom());
    for pass in [false, true] {
        for i in 0..=lines {
            let major = i % GRID_MINOR == 0;
            if major != pass {
                continue;
            }
            let f = i as f32 / lines as f32;
            let (color, half) = if major { (on.grid_major, 1) } else { (on.grid, 0) };
            let x = (left + f * (right - left)).round() as i32;
            fill_rect(buf, x - half, top as i32, x, bottom as i32, color);
            let y = (bottom - f * (bottom - top)).round() as i32;
            fill_rect(buf, left as i32, y - half, right as i32, y, color);
        }
    }
}

/// The axes along the left and bottom edges of the plot.
fn draw_axes(buf: &mut [u8], color: [u8; 3]) {
    let (left, right, top, bottom) = (
        plot_left() as i32,
        plot_right() as i32,
        plot_top() as i32,
        plot_bottom() as i32,
    );
    fill_rect(buf, left - 2, top, left + 1, bottom + 2, color);
    fill_rect(buf, left - 2, bottom - 1, right, bottom + 2, color);
}

fn finite_value(value: f32) -> f32 {
    if value.is_finite() {
        value.max(0.0)
    } else {
        0.0
    }
}

fn value_to_xy(index: usize, count: usize, value: f32, ymax: f32) -> (f32, f32) {
    let span = count.saturating_sub(1).max(1) as f32;
    let x = plot_left() + (index as f32 / span) * (plot_right() - plot_left());
    let t = if ymax <= f32::EPSILON {
        0.0
    } else {
        (value / ymax).clamp(0.0, 1.0)
    };
    let y = plot_bottom() - t * (plot_bottom() - plot_top());
    (x, y)
}

/// Distance from `(px, py)` to the segment `a`-`b`.
fn segment_distance(px: f32, py: f32, a: (f32, f32), b: (f32, f32)) -> f32 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len2 = dx * dx + dy * dy;
    let t = if len2 <= f32::EPSILON {
        0.0
    } else {
        (((px - a.0) * dx + (py - a.1) * dy) / len2).clamp(0.0, 1.0)
    };
    let (cx, cy) = (a.0 + t * dx, a.1 + t * dy);
    ((px - cx).powi(2) + (py - cy).powi(2)).sqrt()
}

/// A round-capped polyline `half_w` wide, anti-aliased by pixel coverage. Coverage is
/// gathered for the whole line first so the joints do not darken.
fn stroke(
    buf: &mut [u8],
    coverage: &mut [f32],
    points: &[(f32, f32)],
    half_w: f32,
    color: [u8; 3],
    alpha: f32,
) {
    if points.is_empty() || points.iter().any(|(x, y)| !x.is_finite() || !y.is_finite()) {
        return;
    }
    let (w, h) = (GRAPH_W as i32, GRAPH_H as i32);
    let reach = half_w + 1.0;
    let mut bounds = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
    let segments: Vec<((f32, f32), (f32, f32))> = if points.len() == 1 {
        vec![(points[0], points[0])]
    } else {
        points.windows(2).map(|pair| (pair[0], pair[1])).collect()
    };
    for (a, b) in segments {
        let x0 = ((a.0.min(b.0) - reach).floor() as i32).max(0);
        let x1 = ((a.0.max(b.0) + reach).ceil() as i32).min(w - 1);
        let y0 = ((a.1.min(b.1) - reach).floor() as i32).max(0);
        let y1 = ((a.1.max(b.1) + reach).ceil() as i32).min(h - 1);
        bounds = (bounds.0.min(x0), bounds.1.min(y0), bounds.2.max(x1), bounds.3.max(y1));
        for y in y0..=y1 {
            for x in x0..=x1 {
                let d = segment_distance(x as f32 + 0.5, y as f32 + 0.5, a, b);
                let c = (half_w + 0.5 - d).clamp(0.0, 1.0);
                let slot = &mut coverage[y as usize * GRAPH_W as usize + x as usize];
                if c > *slot {
                    *slot = c;
                }
            }
        }
    }
    let (x0, y0, x1, y1) = bounds;
    for y in y0..=y1 {
        for x in x0..=x1 {
            let cell = y as usize * GRAPH_W as usize + x as usize;
            let c = std::mem::take(&mut coverage[cell]);
            if c > 0.0 {
                blend(&mut buf[cell * 4..cell * 4 + 4], color, c * alpha);
            }
        }
    }
}

/// A filled, anti-aliased disc.
fn dot(buf: &mut [u8], cx: f32, cy: f32, radius: f32, color: [u8; 3], alpha: f32) {
    let (w, h) = (GRAPH_W as i32, GRAPH_H as i32);
    let x0 = ((cx - radius - 1.0).floor() as i32).max(0);
    let x1 = ((cx + radius + 1.0).ceil() as i32).min(w - 1);
    let y0 = ((cy - radius - 1.0).floor() as i32).max(0);
    let y1 = ((cy + radius + 1.0).ceil() as i32).min(h - 1);
    for y in y0..=y1 {
        for x in x0..=x1 {
            let d = ((x as f32 + 0.5 - cx).powi(2) + (y as f32 + 0.5 - cy).powi(2)).sqrt();
            let c = (radius + 0.5 - d).clamp(0.0, 1.0);
            if c > 0.0 {
                let index = (y as usize * GRAPH_W as usize + x as usize) * 4;
                blend(&mut buf[index..index + 4], color, c * alpha);
            }
        }
    }
}

fn blend(dst: &mut [u8], color: [u8; 3], alpha: f32) {
    let alpha = alpha.clamp(0.0, 1.0);
    if alpha <= 0.0 {
        return;
    }
    if alpha >= 0.999 {
        dst[0] = color[0];
        dst[1] = color[1];
        dst[2] = color[2];
        dst[3] = 255;
        return;
    }
    let inv = 1.0 - alpha;
    for channel in 0..3 {
        dst[channel] = (color[channel] as f32 * alpha + dst[channel] as f32 * inv).round() as u8;
    }
    dst[3] = 255;
}

fn sync_graph(
    state: &mut PostgameState,
    graph: &GraphView,
    paper: ChartPaper,
    images: &mut Assets<Image>,
    graph_q: &mut Query<&mut ImageNode, (With<PgGraph>, Without<PgCrest>, Without<PgPortrait>)>,
) {
    let handle = if let Some(handle) = state.graph_image.clone() {
        handle
    } else {
        let metric = state.graph_metric;
        let handle = images.add(blueprint_image(raster_match_graph(
            &[],
            series_max_for_metric(&[], metric),
            paper,
        )));
        state.graph_image = Some(handle.clone());
        handle
    };
    for mut image in graph_q.iter_mut() {
        if image.image != handle {
            image.image = handle.clone();
        }
    }
    // Another theme draws it on another paper.
    let key = graph_cache_key(graph, state.graph_metric).wrapping_add(u64::from(paper.paper[0]) << 40);
    if state.graph_key == Some(key) {
        return;
    }
    let bytes = raster_match_graph(&graph.series, graph.ymax, paper);
    if let Some(mut image) = images.get_mut(&handle) {
        write_graph_bytes(&mut image, bytes);
        state.graph_key = Some(key);
    }
}

fn set_display(node: &mut Node, shown: bool) {
    let next = if shown { Display::Flex } else { Display::None };
    if node.display != next {
        node.display = next;
    }
}

fn row_shown(row: PgRow, snap: &Dossier) -> bool {
    match row {
        PgRow::Overview { team, slot } => snap
            .seats
            .get(team as usize)
            .and_then(|team| team.get(slot as usize))
            .is_some_and(|seat| seat.shown),
        PgRow::Unit { vehicle, row } => unit_row(snap, vehicle, row).shown,
        PgRow::Build { col, row } => build_row(snap, col, row).shown,
        PgRow::BuildColumn(col) => col == 0 || snap.build_compare,
        PgRow::Legend(slot) => snap.legend.get(usize::from(slot)).is_some_and(|entry| entry.shown),
    }
}

fn unit_row(snap: &Dossier, vehicle: bool, row: u8) -> &UnitRowView {
    let table = if vehicle {
        &snap.vehicles[..]
    } else {
        &snap.infantry[..]
    };
    table.get(row as usize).unwrap_or(&table[0])
}

fn build_row(snap: &Dossier, col: u8, row: u8) -> &BuildRowView {
    let rows = &snap.build[usize::from(col.min(1))].rows;
    rows.get(usize::from(row)).unwrap_or(&rows[0])
}

impl Dossier {
    /// The names that stand on the dark plates of the riveted theme, light enough for them.
    fn names_on_plates(&mut self) {
        let seats = self.seats.iter_mut().flatten().map(|seat| &mut seat.name_color);
        for color in seats.chain([&mut self.local_name_color, &mut self.opp_name_color]) {
            *color = legible(*color, NAME_GROUND);
        }
    }
}

fn swatch_color(swatch: PgSwatch, snap: &Dossier) -> Color {
    match swatch {
        PgSwatch::Build { col, row } => build_row(snap, col, row).swatch,
        PgSwatch::Legend(slot) => snap
            .legend
            .get(usize::from(slot))
            .map_or(PARCHMENT_DEEP, |entry| entry.color),
    }
}

fn crest_symbol(crest: PgCrest, snap: &Dossier) -> &'static str {
    match crest {
        PgCrest::Local | PgCrest::Personal => snap.local_crest,
        PgCrest::Opponent => snap.opp_crest,
        PgCrest::Overview { team, slot } => snap
            .seats
            .get(team as usize)
            .and_then(|team| team.get(slot as usize))
            .map(|seat| seat.crest)
            .unwrap_or(""),
    }
}

fn portrait_symbol(portrait: PgPortrait, snap: &Dossier) -> &str {
    match portrait {
        PgPortrait::Mvu => snap.mvu.portrait,
        PgPortrait::Unit { vehicle, row } => unit_row(snap, vehicle, row).portrait,
        PgPortrait::Build { col, row } => &build_row(snap, col, row).icon,
    }
}

fn apply_icon(image: &mut ImageNode, icons: &UiIconBank, symbol: &str) {
    let next = if symbol.is_empty() {
        TRANSPARENT_IMAGE_HANDLE
    } else {
        icons.get(symbol).unwrap_or(TRANSPARENT_IMAGE_HANDLE)
    };
    if image.image != next {
        image.image = next;
    }
}

fn text_for(role: PgText, snap: &Dossier, state: &PostgameState) -> (String, Color) {
    match role {
        PgText::BannerTitle => (snap.title.clone(), snap.title_color),
        PgText::BannerGlow => (snap.title.clone(), snap.glow_color),
        PgText::LocalName => (card_name(&snap.local_name), snap.local_name_color),
        PgText::PersonalName => (snap.local_name.fitted(22), ink_tone(snap.local_name_color)),
        PgText::LocalFaction => (snap.local_faction.clone(), MUTED),
        PgText::PersonalFaction => (snap.local_faction.clone(), INK),
        PgText::PersonalGrade => (snap.personal.grade.clone(), snap.personal.grade_color),
        PgText::PersonalGradeLine => (snap.personal.grade_line.clone(), INK),
        PgText::LocalKills => (snap.local_kills.clone(), PAPER),
        PgText::LocalCaptures => (snap.local_captures.clone(), PAPER),
        PgText::OppName => (snap.opp_name.clone(), snap.opp_name_color),
        PgText::OppFaction => (snap.opp_faction.clone(), MUTED),
        PgText::OppKills => (snap.opp_kills.clone(), PAPER),
        PgText::OppCaptures => (snap.opp_captures.clone(), PAPER),
        PgText::DamageDealt => (snap.damage_dealt.clone(), GOLD),
        PgText::UnitsKilled => (snap.units_killed.clone(), PAPER),
        PgText::UnitsLost => (snap.units_lost.clone(), PAPER),
        PgText::SquadsLost => (snap.squads_lost.clone(), PAPER),
        PgText::BannerDuration => (snap.duration.clone(), PAPER),
        PgText::FooterDuration => (snap.duration.clone(), INK),
        PgText::FinalVp => (snap.vp_line.clone(), GOLD),
        PgText::FooterMap => (snap.map_name.clone(), INK),
        PgText::MvuName => (snap.mvu.name.clone(), HEADING_INK),
        PgText::MvuStat(index) => (
            snap.mvu.stats.get(usize::from(index)).cloned().unwrap_or_default(),
            INK,
        ),
        PgText::PersonalLabel { section, row } => (
            personal_cell(snap, section, row).map(|cell| cell.0.clone()).unwrap_or_default(),
            LABEL_INK,
        ),
        PgText::PersonalValue { section, row } => {
            figure(personal_cell(snap, section, row).map(|cell| cell.1.clone()).unwrap_or_default())
        }
        PgText::FolderTab(index) => {
            let name = TAB_NAMES.get(index as usize).copied().unwrap_or("");
            let color = if state.active_tab == index { GOLD } else { PAPER };
            (name.to_string(), color)
        }
        PgText::Metric(index) => {
            let name = METRIC_NAMES.get(index as usize).copied().unwrap_or("");
            // The steel button covers the brass fill, so the selected label stays light.
            let color = if state.graph_metric == index { GOLD } else { PAPER };
            (name.to_string(), color)
        }
        PgText::GraphCaption => (snap.graph_caption.clone(), INK),
        PgText::GraphReadout => (snap.graph_readout.clone(), LABEL_INK),
        PgText::GraphY(index) => (snap.graph_y.get(usize::from(index)).cloned().unwrap_or_default(), INK),
        PgText::GraphX(index) => (snap.graph_x.get(usize::from(index)).cloned().unwrap_or_default(), INK),
        PgText::LegendName(slot) => snap
            .legend
            .get(usize::from(slot))
            .map(|entry| (entry.name.clone(), ink_tone(entry.color)))
            .unwrap_or_else(|| (String::new(), INK)),
        PgText::TeamVp(team) => (
            snap.team_vp
                .get(team as usize)
                .cloned()
                .unwrap_or_else(|| "Victory Points 0".into()),
            INK,
        ),
        PgText::TeamWipes(team) => (snap.team_wipes.get(team as usize).cloned().unwrap_or_default(), INK),
        PgText::UnitTitle { vehicle } => (snap.unit_titles[usize::from(vehicle)].clone(), INK),
        PgText::OverviewName { team, slot } => seat_text(snap, team, slot, |seat| {
            (seat.name.clone(), seat.name_color)
        }),
        PgText::OverviewCell { team, slot, col } => seat_text(snap, team, slot, |seat| {
            figure(seat.cells.get(usize::from(col)).cloned().unwrap_or_default())
        }),
        PgText::UnitName { vehicle, row } => (unit_row(snap, vehicle, row).name.clone(), INK),
        PgText::UnitCell { vehicle, row, col } => {
            figure(unit_row(snap, vehicle, row).cells.get(usize::from(col)).cloned().unwrap_or_default())
        }
        PgText::UnitTotal { vehicle, col } => {
            let totals = if vehicle { &snap.veh_totals } else { &snap.inf_totals };
            figure(totals.get(usize::from(col)).cloned().unwrap_or_default())
        }
        PgText::BuildMode => (
            if state.build_compare { "Compare Two: On" } else { "Compare Two: Off" }.to_string(),
            if state.build_compare { GOLD } else { PAPER },
        ),
        PgText::BuildPlayer(col) => {
            let column = &snap.build[usize::from(col.min(1))];
            (column.player.clone(), ink_tone(column.player_color))
        }
        PgText::BuildRange(col) => (snap.build[usize::from(col.min(1))].range.clone(), LABEL_INK),
        PgText::BuildTime { col, row } => (build_row(snap, col, row).time.clone(), INK),
        PgText::BuildName { col, row } => (build_row(snap, col, row).name.clone(), INK),
        PgText::BuildCost { col, row } => (build_row(snap, col, row).cost.clone(), INK),
        PgText::BuildFloat { col, row } => (build_row(snap, col, row).float.clone(), INK),
    }
}

/// A figure of a table. A column of noughts is as good as empty and stays in the background.
fn figure(value: String) -> (String, Color) {
    let counts = value.contains(|c: char| ('1'..='9').contains(&c) || c.is_alphabetic());
    (value, if counts { INK } else { LABEL_INK })
}

fn personal_cell(snap: &Dossier, section: u8, row: u8) -> Option<&(String, String)> {
    snap.personal.sections.get(usize::from(section))?.get(usize::from(row))
}

fn seat_text(
    snap: &Dossier,
    team: u8,
    slot: u8,
    pick: impl FnOnce(&SeatView) -> (String, Color),
) -> (String, Color) {
    snap.seats
        .get(team as usize)
        .and_then(|team| team.get(slot as usize))
        .map(pick)
        .unwrap_or_else(|| (String::new(), INK))
}

fn button_colors(
    button: PgButton,
    interaction: Interaction,
    state: &PostgameState,
) -> (Color, Color) {
    let (fill, edge) = match button {
        PgButton::Tab(index) if state.active_tab == index => (BRASS_DIM, GOLD),
        PgButton::Metric(index) if state.graph_metric == index => (BRASS_DIM, GOLD),
        PgButton::BuildMode if state.build_compare => (BRASS_DIM, GOLD),
        PgButton::Tab(_)
        | PgButton::Metric(_)
        | PgButton::BuildMode
        | PgButton::BuildPlayer { .. }
        | PgButton::BuildScroll { .. }
        | PgButton::OpenStats => (ROW_BG, STEEL_EDGE),
        PgButton::QuitBanner | PgButton::QuitStats => (STOP_BG, STEEL_EDGE),
        PgButton::Continue | PgButton::CloseStats => (GO, GO_EDGE),
    };
    button_hover_style(fill, edge, interaction)
}

/// How a button of the report is drawn.
fn look_of(button: PgButton) -> ThemedButton {
    match button {
        PgButton::Tab(_) | PgButton::Metric(_) => ThemedButton::Segment,
        PgButton::Continue | PgButton::CloseStats => ThemedButton::Cta,
        _ => ThemedButton::Chip,
    }
}

/// The stamped dossier frame around the winner's card.
const DOSSIER_FRAME: &str = "PostGameStats_Dossier_Frame_688x352";

/// A sheet, folder or frame of the retail report. The flat themes write on their own sheet.
fn spawn_bg_chrome(parent: &mut ChildSpawnerCommands<'_>, icons: &UiIconBank, symbol: &str, alpha: f32) {
    if let Some(h) = icons.get(symbol) {
        parent.spawn((
            ImageNode {
                image: h,
                color: Color::srgba(1.0, 1.0, 1.0, alpha),
                // The dossier card is far wider than its frame: keep the stamped edge in
                // proportion.
                image_mode: if symbol == DOSSIER_FRAME {
                    crate::ui_chrome::nine_slice([40.0, 36.0, 40.0, 40.0])
                } else {
                    NodeImageMode::Auto
                },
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
            OnlyIn::Steel,
            Pickable::IGNORE,
        ));
    }
}

/// BUG-443: the extra page a tab lays over the dossier's seamless sheet. Only Graphs has
/// one (its ruled chart paper); the table tabs show the single sheet, so no torn seam can
/// ever cross their rows.
pub(crate) fn tab_page_backing(tab: u8) -> Option<&'static str> {
    (tab == 2).then_some(PAGE_GRAPHS)
}

fn spawn_tab_backing(parent: &mut ChildSpawnerCommands<'_>, icons: &UiIconBank, tab: u8) {
    if let Some(symbol) = tab_page_backing(tab) {
        spawn_bg_chrome(parent, icons, symbol, 0.94);
    }
}

/// BUG-443: rows of `icon` (between `margin` of its height from either edge) where a sharp
/// horizontal edge crosses at least a quarter of the opaque width: a torn seam between
/// stacked sheets. A ruled line counts too, so this is meant for plain backings.
#[cfg(test)]
pub(crate) fn horizontal_seam_rows(icon: &poz2_art::RgbaIcon, margin: f32) -> Vec<u32> {
    let (w, h) = (icon.width, icon.height);
    if w == 0 || h < 3 {
        return Vec::new();
    }
    let lum = |x: u32, y: u32| {
        let i = ((y * w + x) * 4) as usize;
        let p = &icon.rgba[i..i + 4];
        (0.30 * f32::from(p[0]) + 0.59 * f32::from(p[1]) + 0.11 * f32::from(p[2]), p[3])
    };
    let lo = ((h as f32 * margin).ceil() as u32).max(1);
    let hi = h.saturating_sub(lo);
    (lo..hi)
        .filter(|&y| {
            let (mut opaque, mut sharp) = (0u32, 0u32);
            for x in 0..w {
                let (a, alpha_a) = lum(x, y);
                let (b, alpha_b) = lum(x, y - 1);
                if alpha_a < 128 && alpha_b < 128 {
                    continue;
                }
                opaque += 1;
                // A hole in the paper (alpha drop) is as much a seam as a dark line.
                if (a - b).abs() > 20.0 || alpha_a.abs_diff(alpha_b) > 96 {
                    sharp += 1;
                }
            }
            opaque > 0 && sharp * 4 >= w
        })
        .collect()
}

fn spawn_ink_divider(parent: &mut ChildSpawnerCommands<'_>, icons: &UiIconBank) {
    if let Some(image) = icons.get(INK_DIVIDER) {
        parent.spawn((
            ImageNode {
                image,
                color: Color::srgba(1.0, 1.0, 1.0, 0.92),
                image_mode: NodeImageMode::Stretch,
                ..default()
            },
            Node {
                width: Val::Percent(100.0),
                height: Val::Px(16.0),
                flex_shrink: 0.0,
                margin: UiRect::vertical(Val::Px(1.0)),
                ..default()
            },
            OnlyIn::Steel,
            Pickable::IGNORE,
        ));
    }
    parent.spawn((OnlyIn::Flat, Node { height: Val::Px(18.0), flex_shrink: 0.0, ..default() }));
}

fn spawn_victory_medal(parent: &mut ChildSpawnerCommands<'_>, icons: &UiIconBank) {
    let Some(image) = icons.get("BoBGameOver_Medal_Gold_85x116") else {
        return;
    };
    parent.spawn((
        PgVictoryMedal,
        ImageNode {
            image,
            color: Color::srgba(1.0, 1.0, 1.0, 0.95),
            image_mode: NodeImageMode::Stretch,
            ..default()
        },
        Node {
            position_type: PositionType::Absolute,
            right: Val::Px(8.0),
            top: Val::Px(8.0),
            width: Val::Px(40.0),
            height: Val::Px(55.0),
            display: Display::None,
            ..default()
        },
        Pickable::IGNORE,
    ));
}

fn spawn_banner(commands: &mut Commands, icons: &UiIconBank) {
    commands
        .spawn((
            PgBannerRoot,
            (HudWindow, DarkGround),
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                top: Val::Px(0.0),
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                display: Display::None,
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Center,
                justify_content: JustifyContent::FlexStart,
                padding: UiRect::top(Val::Px(22.0)),
                row_gap: Val::Px(14.0),
                ..default()
            },
            BackgroundColor(SCRIM),
            FocusPolicy::Block,
            ZIndex(230),
            GlobalZIndex(230),
        ))
        .with_children(|root| {
            spawn_control_bar(root);
            spawn_banner_title(root, icons);
            root.spawn((
                PgTitleRule,
                Node {
                    width: Val::Px(280.0),
                    height: Val::Px(3.0),
                    ..default()
                },
                BackgroundColor(GOLD),
            ));
            // M78 (BUG-442): the automatch ladder's Rank 1-20 result on the scorecard.
            crate::lobby::online::spawn_postgame_rank_badge(root);
            root.spawn(Node {
                width: Val::Percent(92.0),
                max_width: Val::Px(1080.0),
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Stretch,
                column_gap: Val::Px(12.0),
                ..default()
            })
            .with_children(|row| {
                spawn_commander_card(row, icons, true);
                spawn_score_card(row);
                spawn_commander_card(row, icons, false);
            });
        });
}

fn spawn_control_bar(parent: &mut ChildSpawnerCommands<'_>) {
    let node = Node {
        width: Val::Px(600.0),
        height: Val::Px(64.0),
        flex_direction: FlexDirection::Row,
        align_items: AlignItems::Center,
        justify_content: JustifyContent::SpaceEvenly,
        ..default()
    };
    sheet(parent, Skin::Room, node, (), |bar| {
        spawn_button(bar, PgButton::QuitBanner, "Quit Match", 168.0);
        spawn_button(bar, PgButton::OpenStats, "Match Stats", 168.0);
        spawn_button(bar, PgButton::Continue, "Continue Playing", 196.0);
    });
}

fn spawn_banner_title(parent: &mut ChildSpawnerCommands<'_>, icons: &UiIconBank) {
    parent
        .spawn(Node {
            width: Val::Px(760.0),
            height: Val::Px(96.0),
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
            ..default()
        })
        .with_children(|stack| {
            // Subtle retail ring behind the Victory / Defeat wordmark. Transparent center.
            if let Some(ring) = icons.get("GameOver_OuterRing") {
                stack.spawn((
                    ImageNode {
                        image: ring,
                        color: Color::srgba(1.0, 1.0, 1.0, 0.42),
                        ..default()
                    },
                    Node {
                        position_type: PositionType::Absolute,
                        left: Val::Px(318.0),
                        top: Val::Px(-14.0),
                        width: Val::Px(124.0),
                        height: Val::Px(124.0),
                        ..default()
                    },
                    Pickable::IGNORE,
                ));
            }
            // Retail CoH2 Victory brass eagle wings from coh2ui.gfx!
            if let Some(wl) = icons.get("GameOver_Vic_wing_03_L") {
                stack.spawn((
                    ImageNode {
                        image: wl,
                        color: Color::srgba(1.0, 1.0, 1.0, 0.55),
                        ..default()
                    },
                    Node {
                        position_type: PositionType::Absolute,
                        left: Val::Px(32.0),
                        top: Val::Px(4.0),
                        width: Val::Px(156.0),
                        height: Val::Px(92.0),
                        ..default()
                    },
                    Pickable::IGNORE,
                ));
            }
            if let Some(wr) = icons.get("GameOver_Vic_wing_03") {
                stack.spawn((
                    ImageNode {
                        image: wr,
                        color: Color::srgba(1.0, 1.0, 1.0, 0.55),
                        ..default()
                    },
                    Node {
                        position_type: PositionType::Absolute,
                        right: Val::Px(32.0),
                        top: Val::Px(4.0),
                        width: Val::Px(156.0),
                        height: Val::Px(92.0),
                        ..default()
                    },
                    Pickable::IGNORE,
                ));
            }
            stack
                .spawn((
                    Node {
                        position_type: PositionType::Absolute,
                        left: Val::Px(2.0),
                        right: Val::Px(-2.0),
                        top: Val::Px(5.0),
                        bottom: Val::Px(0.0),
                        justify_content: JustifyContent::Center,
                        align_items: AlignItems::Center,
                        ..default()
                    },
                    Pickable::IGNORE,
                ))
                .with_children(|glow| {
                    spawn_text(
                        glow,
                        "VICTORY!",
                        64.0,
                        GOLD_GLOW,
                        Some(PgText::BannerGlow),
                        None,
                    );
                });
            spawn_text(
                stack,
                "VICTORY!",
                64.0,
                GOLD,
                Some(PgText::BannerTitle),
                None,
            );
        });
}

fn spawn_commander_card(parent: &mut ChildSpawnerCommands<'_>, icons: &UiIconBank, local: bool) {
    parent
        .spawn((
            Node {
                flex_grow: 1.0,
                min_height: Val::Px(176.0),
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                column_gap: Val::Px(12.0),
                padding: UiRect::all(Val::Px(18.0)),
                border: UiRect::all(Val::Px(1.0)),
                ..default()
            },
            Skin::Room,
            BackgroundColor(Color::NONE),
            BorderColor::all(Color::NONE),
        ))
        .with_children(|card| {
            let crest = if local {
                PgCrest::Local
            } else {
                PgCrest::Opponent
            };
            spawn_icon(card, crest, 56.0);
            card.spawn(Node {
                flex_direction: FlexDirection::Column,
                justify_content: JustifyContent::Center,
                row_gap: Val::Px(3.0),
                flex_grow: 1.0,
                margin: if local {
                    UiRect::right(Val::Px(44.0))
                } else {
                    UiRect::default()
                },
                ..default()
            })
            .with_children(|text| {
                if local {
                    spawn_text(
                        text,
                        "Commander",
                        20.0,
                        PAPER,
                        Some(PgText::LocalName),
                        None,
                    );
                    spawn_text(
                        text,
                        "Soviet",
                        15.0,
                        MUTED,
                        Some(PgText::LocalFaction),
                        None,
                    );
                    kv_line(text, "Kills", "0", PgText::LocalKills, PAPER);
                    kv_line(text, "Captures", "0", PgText::LocalCaptures, PAPER);
                } else {
                    spawn_text(text, "CPU", 20.0, PAPER, Some(PgText::OppName), None);
                    spawn_text(
                        text,
                        "Wehrmacht",
                        15.0,
                        MUTED,
                        Some(PgText::OppFaction),
                        None,
                    );
                    kv_line(text, "Kills", "0", PgText::OppKills, PAPER);
                    kv_line(text, "Captures", "0", PgText::OppCaptures, PAPER);
                }
            });
            if local {
                spawn_victory_medal(card, icons);
            }
        });
}

fn spawn_score_card(parent: &mut ChildSpawnerCommands<'_>) {
    parent
        .spawn((
            Node {
                flex_grow: 1.1,
                min_height: Val::Px(176.0),
                flex_direction: FlexDirection::Column,
                justify_content: JustifyContent::Center,
                row_gap: Val::Px(4.0),
                padding: UiRect::all(Val::Px(20.0)),
                border: UiRect::all(Val::Px(1.0)),
                ..default()
            },
            Skin::Room,
            BackgroundColor(Color::NONE),
            BorderColor::all(Color::NONE),
        ))
        .with_children(|card| {
            kv_line(card, "Damage Dealt", "0", PgText::DamageDealt, GOLD);
            kv_line(card, "Units Killed", "0", PgText::UnitsKilled, PAPER);
            kv_line(card, "Units Lost", "0", PgText::UnitsLost, PAPER);
            kv_line(card, "Squads Lost", "0", PgText::SquadsLost, PAPER);
            hairline(card);
            kv_line(
                card,
                "Match Duration",
                "00:00:00",
                PgText::BannerDuration,
                PAPER,
            );
            hairline(card);
            kv_line(card, "Final VP", "0 - 0", PgText::FinalVp, GOLD);
        });
}

fn spawn_dossier(commands: &mut Commands, graph: Handle<Image>, icons: &UiIconBank) {
    commands
        .spawn((
            PgStatsRoot,
            HudWindow,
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
            BackgroundColor(DOSSIER_SCRIM),
            FocusPolicy::Block,
            ZIndex(235),
            GlobalZIndex(235),
        ))
        .with_children(|root| {
            let node = Node {
                width: Val::Percent(94.0),
                max_width: Val::Px(1240.0),
                height: Val::Percent(90.0),
                max_height: Val::Px(800.0),
                flex_direction: FlexDirection::Column,
                padding: UiRect::all(Val::Px(21.0)),
                ..default()
            };
            sheet(root, Skin::Window, node, (), |frame| {
                frame
                    .spawn(Node {
                        width: Val::Percent(100.0),
                        height: Val::Px(44.0),
                        flex_shrink: 0.0,
                        justify_content: JustifyContent::Center,
                        align_items: AlignItems::Center,
                        column_gap: Val::Px(18.0),
                        ..default()
                    })
                    .with_children(|title| {
                        spawn_text(title, "Match Stats", 28.0, GOLD, None, None);
                        // M78 (BUG-442): the automatch ladder's Rank 1-20 result.
                        crate::lobby::online::spawn_postgame_rank_badge(title);
                    });
                spawn_tab_row(frame);
                frame
                    .spawn((
                        PgSheet,
                        Node {
                            width: Val::Percent(100.0),
                            flex_grow: 1.0,
                            min_height: Val::Px(0.0),
                            flex_direction: FlexDirection::Column,
                            padding: UiRect::all(Val::Px(16.0)),
                            border: UiRect::axes(Val::Px(2.0), Val::Px(0.0)),
                            overflow: Overflow::clip(),
                            ..default()
                        },
                        SteelBox::plain(),
                        BackgroundColor(PARCHMENT),
                        BorderColor::all(PARCHMENT_EDGE),
                    ))
                    .with_children(|sheet| {
                        // Authentic CoH2 manila dossier folder + aged parchment paper directly from coh2ui.gfx!
                        spawn_bg_chrome(
                            sheet,
                            icons,
                            "PostGameStats_Dossier_Folder_1288x802_NoTop",
                            0.94,
                        );
                        // BUG-443: one seamless parchment sheet under every tab.
                        spawn_bg_chrome(sheet, icons, PAGE_SEAMLESS, 0.92);
                        spawn_personal(sheet, icons);
                        spawn_overview(sheet, icons);
                        spawn_graphs(sheet, graph, icons);
                        spawn_units(sheet, icons);
                        spawn_construction(sheet, icons);
                        spawn_panel(sheet, COACH_TAB).with_children(crate::ai_coach::spawn_coach_page);
                    });
                spawn_footer(frame);
            });
        });
}

fn spawn_tab_row(parent: &mut ChildSpawnerCommands<'_>) {
    parent
        .spawn(Node {
            width: Val::Percent(100.0),
            height: Val::Px(36.0),
            flex_shrink: 0.0,
            flex_direction: FlexDirection::Row,
            align_items: AlignItems::FlexEnd,
            column_gap: Val::Px(4.0),
            padding: UiRect::horizontal(Val::Px(8.0)),
            ..default()
        })
        .with_children(|row| {
            for (index, name) in TAB_NAMES.iter().enumerate() {
                let index = index as u8;
                row.spawn((
                    Button,
                    PgButton::Tab(index),
                    look_of(PgButton::Tab(index)),
                    Node {
                        flex_grow: 1.0,
                        height: Val::Px(34.0),
                        justify_content: JustifyContent::Center,
                        align_items: AlignItems::Center,
                        border: UiRect::all(Val::Px(1.0)),
                        ..default()
                    },
                    BackgroundColor(ROW_BG),
                    BorderColor::all(STEEL_EDGE),
                    FocusPolicy::Block,
                ))
                .with_children(|tab| {
                    spawn_text(tab, name, 17.0, PAPER, Some(PgText::FolderTab(index)), None);
                });
            }
        });
}

fn spawn_framed_portrait(
    parent: &mut ChildSpawnerCommands<'_>,
    icons: &UiIconBank,
    marker: PgPortrait,
    frame_w: f32,
    frame_h: f32,
    inset: f32,
) {
    parent
        .spawn(Node {
            width: Val::Px(frame_w),
            height: Val::Px(frame_h),
            flex_shrink: 0.0,
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
            ..default()
        })
        .with_children(|slot| {
            // Retail CoH2 torn-edge WWII portrait photo frame (`PostGameStats_PhotoFrame_232x300`)
            spawn_bg_chrome(slot, icons, "PostGameStats_PhotoFrame_232x300", 1.0);
            slot.spawn((
                marker,
                ImageNode::new(TRANSPARENT_IMAGE_HANDLE),
                Node {
                    width: Val::Px((frame_w - inset * 2.0).max(24.0)),
                    height: Val::Px((frame_h - inset * 2.0).max(24.0)),
                    ..default()
                },
                Pickable::IGNORE,
            ));
        });
}

/// Personal: the MVP card and the grade card over three summaries (BUG-437).
fn spawn_personal(parent: &mut ChildSpawnerCommands<'_>, icons: &UiIconBank) {
    spawn_panel(parent, 0).with_children(|panel| {
        panel
            .spawn(Node {
                width: Val::Percent(100.0),
                flex_direction: FlexDirection::Row,
                column_gap: Val::Px(12.0),
                align_items: AlignItems::Stretch,
                flex_shrink: 0.0,
                ..default()
            })
            .with_children(|top| {
                top.spawn(Node {
                    flex_grow: 1.0,
                    flex_direction: FlexDirection::Row,
                    align_items: AlignItems::Center,
                    column_gap: Val::Px(14.0),
                    padding: UiRect::all(Val::Px(14.0)),
                    ..default()
                })
                .with_children(|card| {
                    // Authentic CoH2 MVU dashed-stamp dossier frame (`PostGameStats_Dossier_Frame_688x352`)
                    spawn_bg_chrome(card, icons, DOSSIER_FRAME, 0.98);
                    spawn_framed_portrait(card, icons, PgPortrait::Mvu, 132.0, 164.0, 12.0);
                    card.spawn(Node {
                        flex_direction: FlexDirection::Column,
                        row_gap: Val::Px(4.0),
                        flex_grow: 1.0,
                        ..default()
                    })
                    .with_children(|body| {
                        spawn_text(body, "Most Valuable Unit", 15.0, LABEL_INK, None, None);
                        spawn_text(body, "—", 26.0, HEADING_INK, Some(PgText::MvuName), None);
                        body.spawn(Node {
                            flex_direction: FlexDirection::Row,
                            flex_wrap: FlexWrap::Wrap,
                            column_gap: Val::Px(16.0),
                            row_gap: Val::Px(8.0),
                            margin: UiRect::top(Val::Px(4.0)),
                            ..default()
                        })
                        .with_children(|stats| {
                            for (index, label) in MVP_STATS.iter().enumerate() {
                                stats
                                    .spawn(Node { width: Val::Px(116.0), ..default() })
                                    .with_children(|cell| {
                                        labeled(cell, label, "0", PgText::MvuStat(index as u8));
                                    });
                            }
                        });
                    });
                });
                top.spawn((
                    Node {
                        width: Val::Px(210.0),
                        flex_shrink: 0.0,
                        flex_direction: FlexDirection::Column,
                        align_items: AlignItems::Center,
                        justify_content: JustifyContent::Center,
                        row_gap: Val::Px(2.0),
                        padding: UiRect::all(Val::Px(8.0)),
                        border: UiRect::all(Val::Px(1.5)),
                        ..default()
                    },
                    SteelBox::plated(Chrome::Auto),
                    BackgroundColor(PAGE_WASH),
                    BorderColor::all(PARCHMENT_EDGE),
                ))
                .with_children(|crest| {
                    spawn_icon(crest, PgCrest::Personal, 56.0);
                    spawn_text(crest, "Commander", 16.0, INK, Some(PgText::PersonalName), None);
                    spawn_text(crest, "Soviet", 14.0, INK, Some(PgText::PersonalFaction), None);
                    spawn_text(crest, "Macro Grade", 14.0, LABEL_INK, None, None);
                    spawn_text(crest, "A", 44.0, INK, Some(PgText::PersonalGrade), None);
                    spawn_text(crest, "Float Score 100", 14.0, INK, Some(PgText::PersonalGradeLine), None);
                });
            });
        panel
            .spawn(Node {
                width: Val::Percent(100.0),
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::FlexStart,
                column_gap: Val::Px(12.0),
                margin: UiRect::top(Val::Px(10.0)),
                ..default()
            })
            .with_children(|sections| {
                for section in 0..3u8 {
                    spawn_personal_section(sections, section);
                }
            });
    });
}

fn spawn_personal_section(parent: &mut ChildSpawnerCommands<'_>, section: u8) {
    parent
        .spawn((
            Node {
                flex_grow: 1.0,
                flex_basis: Val::Px(0.0),
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(2.0),
                padding: UiRect::axes(Val::Px(10.0), Val::Px(8.0)),
                border: UiRect::all(Val::Px(1.5)),
                ..default()
            },
            SteelBox::plated(Chrome::Auto),
            BackgroundColor(PAGE_WASH),
            BorderColor::all(PARCHMENT_EDGE),
        ))
        .with_children(|col| {
            spawn_text(col, SECTION_TITLES[usize::from(section)], 18.0, HEADING_INK, None, None);
            hairline(col);
            for row in 0..PERSONAL_ROWS as u8 {
                col.spawn(Node {
                    width: Val::Percent(100.0),
                    height: Val::Px(23.0),
                    flex_direction: FlexDirection::Row,
                    justify_content: JustifyContent::SpaceBetween,
                    align_items: AlignItems::Center,
                    column_gap: Val::Px(6.0),
                    ..default()
                })
                .with_children(|line| {
                    spawn_text(line, "", 14.0, LABEL_INK, Some(PgText::PersonalLabel { section, row }), None);
                    spawn_figure(line, "", 15.0, INK, PgText::PersonalValue { section, row }, None);
                });
            }
        });
}

fn spawn_overview(parent: &mut ChildSpawnerCommands<'_>, icons: &UiIconBank) {
    spawn_panel(parent, 1).with_children(|panel| {
        spawn_tab_backing(panel, icons, 1);
        panel
            .spawn(Node {
                width: Val::Percent(100.0),
                flex_grow: 1.0,
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(10.0),
                ..default()
            })
            .with_children(|teams| {
                for team in 0..2u8 {
                    spawn_team_panel(teams, icons, team);
                }
            });
    });
}

/// The Overview's number columns: heading and width (BUG-437).
const OVERVIEW_COLUMNS: [(&str, f32); OVERVIEW_COLS] = [
    ("K / D", 62.0),
    ("Dealt", 62.0),
    ("Taken", 62.0),
    ("Wiped", 48.0),
    ("Veh Kills\nL/M/H/S", 78.0),
    ("Veh Lost\nL/M/H/S", 78.0),
    ("Vet\nStars", 44.0),
    ("Gathered /\nSpent", 118.0),
    ("Float\nScore", 50.0),
    ("Territory", 66.0),
];
const OVERVIEW_NAME_W: f32 = 236.0;
/// Between two columns of figures.
const TABLE_GAP: f32 = 8.0;

/// The band behind the headings of a table, and the line under them where there is no band.
fn table_head() -> impl Bundle {
    (SteelBox::plain(), BackgroundColor(PAGE_BAND))
}

fn spawn_overview_header(parent: &mut ChildSpawnerCommands<'_>) {
    parent
        .spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Px(36.0),
                align_items: AlignItems::Center,
                column_gap: Val::Px(TABLE_GAP),
                margin: UiRect::top(Val::Px(4.0)),
                padding: UiRect::right(Val::Px(8.0)),
                ..default()
            },
            table_head(),
        ))
        .with_children(|row| {
            row.spawn(Node { width: Val::Px(OVERVIEW_NAME_W), flex_shrink: 0.0, padding: UiRect::left(Val::Px(8.0)), ..default() })
                .with_children(|cell| spawn_text(cell, "Commander", 13.0, LABEL_INK, None, None));
            for (title, width) in OVERVIEW_COLUMNS {
                spawn_heading(row, title, width);
            }
        });
    spawn_flat_rule(parent);
}

fn spawn_team_panel(parent: &mut ChildSpawnerCommands<'_>, icons: &UiIconBank, team: u8) {
    parent
        .spawn((
            Node {
                width: Val::Percent(100.0),
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(1.0),
                padding: UiRect::all(Val::Px(8.0)),
                border: UiRect::all(Val::Px(1.5)),
                ..default()
            },
            SteelBox::plated(Chrome::Auto),
            BackgroundColor(PAGE_WASH),
            BorderColor::all(PARCHMENT_EDGE),
        ))
        .with_children(|col| {
            col.spawn(Node {
                width: Val::Percent(100.0),
                flex_direction: FlexDirection::Row,
                justify_content: JustifyContent::SpaceBetween,
                align_items: AlignItems::Center,
                ..default()
            })
            .with_children(|head| {
                spawn_text(
                    head,
                    if team == 0 { "Team #1" } else { "Team #2" },
                    20.0,
                    INK,
                    None,
                    None,
                );
                head.spawn(Node { column_gap: Val::Px(8.0), ..default() }).with_children(|badges| {
                    for (label, role) in [("Squad Wipes 0", PgText::TeamWipes(team)), ("Victory Points 0", PgText::TeamVp(team))] {
                        badges
                            .spawn((
                                Node {
                                    padding: UiRect::axes(Val::Px(10.0), Val::Px(3.0)),
                                    border: UiRect::all(Val::Px(1.0)),
                                    ..default()
                                },
                                SteelBox::plated(Chrome::Auto),
                                BackgroundColor(PARCHMENT),
                                BorderColor::all(PARCHMENT_EDGE),
                            ))
                            .with_children(|badge| spawn_figure(badge, label, 14.0, INK, role, None));
                    }
                });
            });
            spawn_overview_header(col);
            for slot in 0..SEATS_PER_TEAM as u8 {
                spawn_seat(col, icons, team, slot);
            }
        });
}

fn spawn_seat(parent: &mut ChildSpawnerCommands<'_>, icons: &UiIconBank, team: u8, slot: u8) {
    parent
        .spawn((
            PgRow::Overview { team, slot },
            Node {
                width: Val::Percent(100.0),
                height: Val::Px(35.0),
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                column_gap: Val::Px(TABLE_GAP),
                padding: UiRect::right(Val::Px(8.0)),
                ..default()
            },
        ))
        .with_children(|row| {
            row.spawn(Node {
                width: Val::Px(OVERVIEW_NAME_W),
                height: Val::Px(34.0),
                flex_shrink: 0.0,
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                column_gap: Val::Px(6.0),
                padding: UiRect::horizontal(Val::Px(8.0)),
                ..default()
            })
            .with_children(|bar| {
                spawn_bg_chrome(bar, icons, SLOT_MINI, 0.98);
                spawn_icon(bar, PgCrest::Overview { team, slot }, 24.0);
                let name = PgText::OverviewName { team, slot };
                spawn_text(bar, "", 15.0, PAPER, Some(name), Some(OVERVIEW_NAME_W - 48.0));
            });
            for (col, (_, width)) in OVERVIEW_COLUMNS.iter().enumerate() {
                let role = PgText::OverviewCell { team, slot, col: col as u8 };
                spawn_figure(row, "0", 15.0, INK, role, Some(*width));
            }
        });
}

/// Graphs: metric buttons, the axis caption, the player legend, then the chart with its
/// Y labels to the left and match times below (BUG-436).
fn spawn_graphs(parent: &mut ChildSpawnerCommands<'_>, graph: Handle<Image>, icons: &UiIconBank) {
    const Y_LABEL_W: f32 = 52.0;
    const Y_GAP: f32 = 6.0;
    spawn_panel(parent, 2).with_children(|panel| {
        spawn_tab_backing(panel, icons, 2);
        panel
            .spawn(Node {
                flex_direction: FlexDirection::Row,
                flex_wrap: FlexWrap::Wrap,
                column_gap: Val::Px(6.0),
                row_gap: Val::Px(4.0),
                flex_shrink: 0.0,
                ..default()
            })
            .with_children(|metrics| {
                for (index, name) in METRIC_NAMES.iter().enumerate() {
                    let index = index as u8;
                    let role = Some(PgText::Metric(index));
                    spawn_small_button(metrics, PgButton::Metric(index), name, 116.0, 28.0, role);
                }
            });
        panel
            .spawn(Node {
                width: Val::Percent(100.0),
                flex_direction: FlexDirection::Row,
                column_gap: Val::Px(24.0),
                margin: UiRect::top(Val::Px(6.0)),
                flex_shrink: 0.0,
                ..default()
            })
            .with_children(|head| {
                spawn_text(head, "", 14.0, INK, Some(PgText::GraphCaption), None);
                spawn_text(head, "", 14.0, LABEL_INK, Some(PgText::GraphReadout), None);
            });
        panel
            .spawn(Node {
                width: Val::Percent(100.0),
                flex_direction: FlexDirection::Row,
                flex_wrap: FlexWrap::Wrap,
                align_items: AlignItems::Center,
                column_gap: Val::Px(14.0),
                row_gap: Val::Px(2.0),
                margin: UiRect::vertical(Val::Px(4.0)),
                flex_shrink: 0.0,
                ..default()
            })
            .with_children(|head| {
                for slot in 0..LEGEND_SLOTS as u8 {
                    head.spawn((
                        PgRow::Legend(slot),
                        Node {
                            flex_direction: FlexDirection::Row,
                            align_items: AlignItems::Center,
                            column_gap: Val::Px(4.0),
                            // Wide enough that the values can change without a reflow.
                            min_width: Val::Px(168.0),
                            ..default()
                        },
                    ))
                    .with_children(|entry| {
                        entry.spawn((
                            PgSwatch::Legend(slot),
                            Node {
                                width: Val::Px(12.0),
                                height: Val::Px(12.0),
                                flex_shrink: 0.0,
                                border: UiRect::all(Val::Px(1.0)),
                                ..default()
                            },
                            BackgroundColor(PARCHMENT_DEEP),
                            BorderColor::all(INK),
                            FocusPolicy::Pass,
                        ));
                        spawn_figure(entry, "", 14.0, INK, PgText::LegendName(slot), None);
                    });
                }
            });
        panel
            .spawn(Node {
                width: Val::Percent(100.0),
                flex_grow: 1.0,
                min_height: Val::Px(0.0),
                flex_direction: FlexDirection::Row,
                column_gap: Val::Px(Y_GAP),
                padding: UiRect::right(Val::Px(18.0)),
                ..default()
            })
            .with_children(|chart| {
                chart
                    .spawn(Node {
                        width: Val::Px(Y_LABEL_W),
                        flex_shrink: 0.0,
                        ..default()
                    })
                    .with_children(|axis| {
                        for index in 0..=GRID_DIV as u8 {
                            let fraction = f32::from(index) / GRID_DIV as f32;
                            axis.spawn(Node {
                                position_type: PositionType::Absolute,
                                top: Val::Percent(plot_pct_y(fraction)),
                                right: Val::Px(0.0),
                                width: Val::Px(Y_LABEL_W),
                                height: Val::Px(16.0),
                                margin: UiRect::top(Val::Px(-8.0)),
                                justify_content: JustifyContent::FlexEnd,
                                align_items: AlignItems::Center,
                                ..default()
                            })
                            .with_children(|cell| {
                                spawn_figure(cell, "0", 13.0, INK, PgText::GraphY(index), None);
                            });
                        }
                    });
                chart
                    .spawn((
                        Node {
                            flex_grow: 1.0,
                            min_width: Val::Px(0.0),
                            border: UiRect::all(Val::Px(2.0)),
                            ..default()
                        },
                        BackgroundColor(Color::srgb(0.16, 0.22, 0.24)),
                        BorderColor::all(PARCHMENT_EDGE),
                        SteelBox::plain(),
                    ))
                    .with_children(|frame| {
                        frame.spawn((
                            PgGraph,
                            GraphHoverArea,
                            ImageNode {
                                image: graph,
                                image_mode: NodeImageMode::Stretch,
                                ..default()
                            },
                            Node {
                                width: Val::Percent(100.0),
                                height: Val::Percent(100.0),
                                ..default()
                            },
                            FocusPolicy::Pass,
                        ));
                        frame.spawn((
                            PgGraphCursor,
                            Node {
                                position_type: PositionType::Absolute,
                                top: Val::Px(0.0),
                                width: Val::Px(2.0),
                                height: Val::Percent(100.0),
                                margin: UiRect::left(Val::Px(-1.0)),
                                display: Display::None,
                                ..default()
                            },
                            BackgroundColor(CRIMSON_INK),
                            FocusPolicy::Pass,
                        ));
                    });
            });
        panel
            .spawn(Node {
                width: Val::Percent(100.0),
                height: Val::Px(18.0),
                flex_shrink: 0.0,
                // The times stay clear of the torn foot of the paper.
                margin: UiRect::vertical(Val::Px(6.0)).with_bottom(Val::Px(20.0)),
                padding: UiRect::new(
                    Val::Px(Y_LABEL_W + Y_GAP + 2.0),
                    Val::Px(18.0 + 2.0),
                    Val::Px(0.0),
                    Val::Px(0.0),
                ),
                ..default()
            })
            .with_children(|row| {
                row.spawn(Node {
                    flex_grow: 1.0,
                    height: Val::Percent(100.0),
                    ..default()
                })
                .with_children(|axis| {
                    for index in 0..=GRID_DIV as u8 {
                        let fraction = f32::from(index) / GRID_DIV as f32;
                        axis.spawn(Node {
                            position_type: PositionType::Absolute,
                            left: Val::Percent(plot_pct_x(fraction)),
                            top: Val::Px(0.0),
                            width: Val::Px(48.0),
                            height: Val::Px(18.0),
                            margin: UiRect::left(Val::Px(-24.0)),
                            justify_content: JustifyContent::Center,
                            align_items: AlignItems::Center,
                            ..default()
                        })
                        .with_children(|cell| {
                            spawn_figure(cell, "00:00", 13.0, INK, PgText::GraphX(index), None);
                        });
                    }
                });
            });
    });
}

/// The Units tab's number columns: heading and width (BUG-435). The last holds a name.
const UNIT_COLUMNS: [(&str, f32); UNIT_COLS] = [
    ("Built", 48.0),
    ("Lost", 48.0),
    ("Kills", 48.0),
    ("Inf DMG", 72.0),
    ("Veh DMG", 72.0),
    ("DMG Taken", 76.0),
    ("Eff %", 60.0),
    ("Vet", 48.0),
    ("Most Damage From", 200.0),
];
const UNIT_NAME_W: f32 = 270.0;
const UNIT_ROW_H: f32 = 28.0;

/// The cell of column `col` in a row of units.
fn spawn_unit_cell(line: &mut ChildSpawnerCommands<'_>, role: PgText, col: usize, width: f32) {
    if col + 1 == UNIT_COLS {
        line.spawn(Node { width: Val::Px(8.0), flex_shrink: 0.0, ..default() });
        spawn_text(line, "0", 14.0, INK, Some(role), Some(width));
    } else {
        spawn_figure(line, "0", 15.0, INK, role, Some(width));
    }
}

fn spawn_units(parent: &mut ChildSpawnerCommands<'_>, icons: &UiIconBank) {
    spawn_panel(parent, 3).with_children(|panel| {
        spawn_tab_backing(panel, icons, 3);
        spawn_unit_table(panel, false, INFANTRY_ROWS);
        spawn_ink_divider(panel, icons);
        spawn_unit_table(panel, true, VEHICLE_ROWS);
    });
}

fn spawn_unit_table(parent: &mut ChildSpawnerCommands<'_>, vehicle: bool, rows: usize) {
    parent
        .spawn(Node {
            width: Val::Percent(100.0),
            flex_direction: FlexDirection::Column,
            row_gap: Val::Px(1.0),
            flex_shrink: 0.0,
            ..default()
        })
        .with_children(|table| {
            spawn_text(table, "", 18.0, INK, Some(PgText::UnitTitle { vehicle }), None);
            spawn_unit_header(table);
            for row in 0..rows {
                spawn_unit_row(table, vehicle, row as u8, false);
            }
            spawn_unit_row(table, vehicle, 0, true);
        });
}

fn spawn_unit_header(parent: &mut ChildSpawnerCommands<'_>) {
    parent
        .spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Px(24.0),
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                column_gap: Val::Px(TABLE_GAP),
                padding: UiRect::horizontal(Val::Px(4.0)),
                ..default()
            },
            table_head(),
        ))
        .with_children(|row| {
            spawn_text(row, "Unit", 13.0, LABEL_INK, None, Some(UNIT_NAME_W));
            for (title, width) in &UNIT_COLUMNS[..UNIT_COLS - 1] {
                spawn_heading(row, title, *width);
            }
            let (title, width) = UNIT_COLUMNS[UNIT_COLS - 1];
            row.spawn(Node { width: Val::Px(8.0), flex_shrink: 0.0, ..default() });
            spawn_text(row, title, 13.0, LABEL_INK, None, Some(width));
        });
    spawn_flat_rule(parent);
}

fn spawn_unit_row(parent: &mut ChildSpawnerCommands<'_>, vehicle: bool, row: u8, total: bool) {
    let node = Node {
        width: Val::Percent(100.0),
        height: Val::Px(UNIT_ROW_H),
        flex_shrink: 0.0,
        flex_direction: FlexDirection::Row,
        align_items: AlignItems::Center,
        column_gap: Val::Px(TABLE_GAP),
        padding: UiRect::horizontal(Val::Px(4.0)),
        ..default()
    };
    if total {
        spawn_flat_rule(parent);
        parent
            .spawn((node, table_head()))
            .with_children(|line| {
                spawn_text(line, "Total", 15.0, INK, None, Some(UNIT_NAME_W));
                for (col, (_, width)) in UNIT_COLUMNS.iter().enumerate() {
                    spawn_unit_cell(line, PgText::UnitTotal { vehicle, col: col as u8 }, col, *width);
                }
            });
        return;
    }
    parent
        .spawn((
            PgRow::Unit { vehicle, row },
            node,
            SteelBox::plain(),
            BackgroundColor(PAGE_WASH),
        ))
        .with_children(|line| {
            line.spawn(Node {
                width: Val::Px(UNIT_NAME_W),
                height: Val::Percent(100.0),
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                column_gap: Val::Px(6.0),
                flex_shrink: 0.0,
                overflow: Overflow::clip(),
                ..default()
            })
            .with_children(|name| {
                spawn_icon(name, PgPortrait::Unit { vehicle, row }, 22.0);
                spawn_text(
                    name,
                    "",
                    15.0,
                    INK,
                    Some(PgText::UnitName { vehicle, row }),
                    Some(UNIT_NAME_W - 30.0),
                );
            });
            for (col, (_, width)) in UNIT_COLUMNS.iter().enumerate() {
                spawn_unit_cell(line, PgText::UnitCell { vehicle, row, col: col as u8 }, col, *width);
            }
        });
}

/// Construction: the build order from `00:00`, one player or two side by side (BUG-438).
fn spawn_construction(parent: &mut ChildSpawnerCommands<'_>, icons: &UiIconBank) {
    spawn_panel(parent, 4).with_children(|panel| {
        spawn_tab_backing(panel, icons, 4);
        panel
            .spawn(Node {
                width: Val::Percent(100.0),
                height: Val::Px(28.0),
                flex_shrink: 0.0,
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                column_gap: Val::Px(12.0),
                margin: UiRect::bottom(Val::Px(8.0)),
                ..default()
            })
            .with_children(|bar| {
                spawn_small_button(bar, PgButton::BuildMode, "Compare Two: Off", 170.0, 26.0, Some(PgText::BuildMode));
                bar.spawn(Node { flex_grow: 1.0, ..default() });
                for kind in BUILD_KINDS {
                    bar.spawn(Node {
                        flex_direction: FlexDirection::Row,
                        align_items: AlignItems::Center,
                        column_gap: Val::Px(4.0),
                        ..default()
                    })
                    .with_children(|key| {
                        key.spawn((
                            Node {
                                width: Val::Px(10.0),
                                height: Val::Px(10.0),
                                flex_shrink: 0.0,
                                border: UiRect::all(Val::Px(1.0)),
                                ..default()
                            },
                            BackgroundColor(build_kind_color(kind)),
                            BorderColor::all(INK),
                        ));
                        spawn_text(key, kind.label(), 14.0, LABEL_INK, None, None);
                    });
                }
            });
        panel
            .spawn(Node {
                width: Val::Percent(100.0),
                flex_grow: 1.0,
                min_height: Val::Px(0.0),
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::FlexStart,
                column_gap: Val::Px(12.0),
                ..default()
            })
            .with_children(|cols| {
                spawn_build_column(cols, 0);
                spawn_build_column(cols, 1);
            });
    });
}

const BUILD_TIME_W: f32 = 42.0;
const BUILD_NAME_W: f32 = 190.0;
const BUILD_COST_W: f32 = 92.0;
const BUILD_FLOAT_W: f32 = 104.0;

fn spawn_build_column(parent: &mut ChildSpawnerCommands<'_>, col: u8) {
    parent
        .spawn((
            PgRow::BuildColumn(col),
            PgBuildColumn(col),
            Interaction::default(),
            Node {
                flex_grow: 1.0,
                flex_basis: Val::Px(0.0),
                display: if col == 0 { Display::Flex } else { Display::None },
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(2.0),
                padding: UiRect::all(Val::Px(8.0)),
                border: UiRect::all(Val::Px(1.5)),
                ..default()
            },
            SteelBox::plated(Chrome::Auto),
            BackgroundColor(PAGE_WASH),
            BorderColor::all(PARCHMENT_EDGE),
        ))
        .with_children(|column| {
            column
                .spawn(Node {
                    width: Val::Percent(100.0),
                    height: Val::Px(26.0),
                    flex_direction: FlexDirection::Row,
                    align_items: AlignItems::Center,
                    column_gap: Val::Px(6.0),
                    ..default()
                })
                .with_children(|head| {
                    spawn_small_button(head, PgButton::BuildPlayer { col, forward: false }, "<", 30.0, 24.0, None);
                    head.spawn(Node {
                        flex_grow: 1.0,
                        justify_content: JustifyContent::Center,
                        ..default()
                    })
                    .with_children(|name| {
                        spawn_text(name, "", 17.0, INK, Some(PgText::BuildPlayer(col)), None);
                    });
                    spawn_small_button(head, PgButton::BuildPlayer { col, forward: true }, ">", 30.0, 24.0, None);
                });
            column
                .spawn(Node {
                    width: Val::Percent(100.0),
                    height: Val::Px(24.0),
                    flex_direction: FlexDirection::Row,
                    align_items: AlignItems::Center,
                    column_gap: Val::Px(6.0),
                    ..default()
                })
                .with_children(|scroll| {
                    scroll
                        .spawn(Node { flex_grow: 1.0, ..default() })
                        .with_children(|range| {
                            spawn_text(range, "", 14.0, LABEL_INK, Some(PgText::BuildRange(col)), None);
                        });
                    spawn_small_button(scroll, PgButton::BuildScroll { col, down: false }, "Up", 52.0, 22.0, None);
                    spawn_small_button(scroll, PgButton::BuildScroll { col, down: true }, "Down", 60.0, 22.0, None);
                });
            column
                .spawn((
                    Node {
                        width: Val::Percent(100.0),
                        height: Val::Px(20.0),
                        flex_direction: FlexDirection::Row,
                        align_items: AlignItems::Center,
                        column_gap: Val::Px(6.0),
                        ..default()
                    },
                    table_head(),
                ))
                .with_children(|head| {
                    spawn_heading(head, "Time", BUILD_TIME_W);
                    head.spawn(Node { width: Val::Px(36.0), flex_shrink: 0.0, ..default() });
                    spawn_text(head, "Purchase", 13.0, LABEL_INK, None, Some(BUILD_NAME_W));
                    spawn_heading(head, "Cost", BUILD_COST_W);
                    spawn_heading(head, "Bank After", BUILD_FLOAT_W);
                });
            spawn_flat_rule(column);
            for row in 0..BUILD_ROWS as u8 {
                column
                    .spawn((
                        PgRow::Build { col, row },
                        Node {
                            width: Val::Percent(100.0),
                            height: Val::Px(22.0),
                            flex_shrink: 0.0,
                            flex_direction: FlexDirection::Row,
                            align_items: AlignItems::Center,
                            column_gap: Val::Px(6.0),
                            ..default()
                        },
                    ))
                    .with_children(|line| {
                        spawn_figure(line, "", 14.0, INK, PgText::BuildTime { col, row }, Some(BUILD_TIME_W));
                        line.spawn((
                            PgSwatch::Build { col, row },
                            Node {
                                width: Val::Px(10.0),
                                height: Val::Px(10.0),
                                flex_shrink: 0.0,
                                border: UiRect::all(Val::Px(1.0)),
                                ..default()
                            },
                            BackgroundColor(PARCHMENT_DEEP),
                            BorderColor::all(INK),
                            FocusPolicy::Pass,
                        ));
                        spawn_icon(line, PgPortrait::Build { col, row }, 20.0);
                        spawn_text(line, "", 14.0, INK, Some(PgText::BuildName { col, row }), Some(BUILD_NAME_W));
                        spawn_figure(line, "", 14.0, INK, PgText::BuildCost { col, row }, Some(BUILD_COST_W));
                        spawn_figure(line, "", 14.0, INK, PgText::BuildFloat { col, row }, Some(BUILD_FLOAT_W));
                    });
            }
        });
}

fn spawn_footer(parent: &mut ChildSpawnerCommands<'_>) {
    parent
        .spawn(Node {
            width: Val::Percent(100.0),
            height: Val::Px(56.0),
            flex_shrink: 0.0,
            flex_direction: FlexDirection::Row,
            align_items: AlignItems::Center,
            column_gap: Val::Px(8.0),
            padding: UiRect::top(Val::Px(4.0)),
            ..default()
        })
        .with_children(|footer| {
            spawn_button(footer, PgButton::CloseStats, "Close", 176.0);
            spawn_button(footer, PgButton::QuitStats, "Quit Match", 176.0);
            footer.spawn(Node {
                flex_grow: 1.0,
                ..default()
            });
            footer
                .spawn((
                    Node {
                        flex_direction: FlexDirection::Row,
                        align_items: AlignItems::Center,
                        column_gap: Val::Px(12.0),
                        padding: UiRect::axes(Val::Px(12.0), Val::Px(6.0)),
                        border: UiRect::all(Val::Px(1.5)),
                        ..default()
                    },
                    SteelBox::plated(Chrome::Auto),
                    BackgroundColor(PARCHMENT),
                    BorderColor::all(PARCHMENT_EDGE),
                ))
                .with_children(|strip| {
                    spawn_text(strip, "Map", 15.0, INK, Some(PgText::FooterMap), None);
                    spawn_figure(strip, "00:00:00", 15.0, INK, PgText::FooterDuration, None);
                });
        });
}

fn spawn_panel<'a>(parent: &'a mut ChildSpawnerCommands<'_>, tab: u8) -> EntityCommands<'a> {
    let display = if tab == 0 {
        Display::Flex
    } else {
        Display::None
    };
    parent.spawn((
        PgTabPanel(tab),
        Node {
            width: Val::Percent(100.0),
            flex_grow: 1.0,
            min_height: Val::Px(0.0),
            display,
            flex_direction: FlexDirection::Column,
            // Clear of the paper's torn edge at every resolution (BUG-435).
            padding: UiRect::new(
                Val::Px(PAGE_INSET_X),
                Val::Px(PAGE_INSET_X),
                Val::Px(PAGE_INSET_TOP),
                Val::Px(PAGE_INSET_BOTTOM),
            ),
            ..default()
        },
    ))
}

fn spawn_button(parent: &mut ChildSpawnerCommands<'_>, kind: PgButton, label: &str, width: f32) {
    button(parent, (kind, look_of(kind)), label, (), Val::Px(width), 38.0, 17.0, ROW_BG, STEEL_EDGE);
}

fn spawn_text(
    parent: &mut ChildSpawnerCommands<'_>,
    text: &str,
    size: f32,
    color: Color,
    role: Option<PgText>,
    width: Option<f32>,
) {
    let mut node = Node::default();
    if let Some(width) = width {
        node.width = Val::Px(width);
        node.overflow = Overflow::clip();
        node.flex_shrink = 0.0;
    }
    let mut entity = parent.spawn((
        Text::new(text),
        TextFont {
            font_size: FontSize::Px(size),
            ..default()
        },
        TextColor(color),
        node,
        Pickable::IGNORE,
    ));
    if let Some(role) = role {
        entity.insert(role);
    }
}

/// A figure. In a column it stands at the right, under the heading of [`spawn_heading`].
fn spawn_figure(parent: &mut ChildSpawnerCommands<'_>, text: &str, size: f32, color: Color, role: PgText, width: Option<f32>) {
    let figure = (
        Text::new(text),
        TextFont { font_size: FontSize::Px(size), ..default() },
        TextColor(color),
        TextLayout::no_wrap(),
        Face::Strong,
        role,
        Pickable::IGNORE,
    );
    match width {
        Some(width) => _ = parent.spawn(figure_column(width)).with_child(figure),
        None => _ = parent.spawn((figure, Node { flex_shrink: 0.0, ..default() })),
    }
}

/// What holds a figure at the right of its column: a line that does not wrap has no width of its
/// own to be set right in.
fn figure_column(width: f32) -> impl Bundle {
    let node = Node { width: Val::Px(width), flex_shrink: 0.0, justify_content: JustifyContent::FlexEnd, ..default() };
    (node, Pickable::IGNORE)
}

/// The heading of a column of figures.
fn spawn_heading(parent: &mut ChildSpawnerCommands<'_>, title: &str, width: f32) {
    parent.spawn(figure_column(width)).with_child((
        Text::new(title),
        TextFont { font_size: FontSize::Px(13.0), ..default() },
        TextColor(LABEL_INK),
        TextLayout::no_wrap(),
        Face::Strong,
        Pickable::IGNORE,
    ));
}

/// The line under the headings of a table where they have no band behind them.
fn spawn_flat_rule(parent: &mut ChildSpawnerCommands<'_>) {
    parent.spawn((OnlyIn::Flat, Node { width: Val::Percent(100.0), flex_shrink: 0.0, ..default() })).with_children(hairline);
}

fn kv_line(parent: &mut ChildSpawnerCommands<'_>, label: &str, value: &str, role: PgText, color: Color) {
    parent
        .spawn(Node {
            width: Val::Percent(100.0),
            flex_direction: FlexDirection::Row,
            justify_content: JustifyContent::SpaceBetween,
            align_items: AlignItems::Center,
            ..default()
        })
        .with_children(|row| {
            spawn_text(row, label, 15.0, MUTED, None, None);
            spawn_figure(row, value, 18.0, color, role, None);
        });
}

fn labeled(parent: &mut ChildSpawnerCommands<'_>, label: &str, value: &str, role: PgText) {
    let node = Node { flex_direction: FlexDirection::Column, align_items: AlignItems::FlexStart, ..default() };
    parent.spawn(node).with_children(|col| {
        spawn_text(col, label, 13.0, LABEL_INK, None, None);
        spawn_figure(col, value, 19.0, INK, role, None);
    });
}

fn spawn_icon(parent: &mut ChildSpawnerCommands<'_>, marker: impl Bundle, size: f32) {
    parent.spawn((
        marker,
        ImageNode {
            image_mode: NodeImageMode::Stretch,
            ..default()
        },
        Node {
            width: Val::Px(size),
            height: Val::Px(size),
            flex_shrink: 0.0,
            border: UiRect::all(Val::Px(1.0)),
            ..default()
        },
        BackgroundColor(ICON_WELL),
        BorderColor::all(BRASS_DIM),
        FocusPolicy::Pass,
    ));
}

fn spawn_small_button(
    parent: &mut ChildSpawnerCommands<'_>,
    kind: PgButton,
    label: &str,
    width: f32,
    height: f32,
    role: Option<PgText>,
) {
    parent
        .spawn((
            Button,
            kind,
            look_of(kind),
            Node {
                width: Val::Px(width),
                height: Val::Px(height),
                flex_shrink: 0.0,
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                border: UiRect::all(Val::Px(1.0)),
                ..default()
            },
            BackgroundColor(ROW_BG),
            BorderColor::all(STEEL_EDGE),
            FocusPolicy::Block,
        ))
        .with_children(|button| {
            spawn_text(button, label, 15.0, PAPER, role, None);
        });
}

/// The portrait of a unit type: the client's own retail portrait map.
fn unit_portrait_symbol(
    faction: Faction,
    role: SquadRole,
    name: &str,
    is_mortar: bool,
) -> &'static str {
    crate::gui::portrait_symbol_for_squad(faction, role, name, is_mortar)
}

#[cfg(test)]
mod tests {
    use super::*;
    use poz2_sim::{BuildEntryKind, BuildOrderEntry, BuildingKind, GraphSample, MatchStats, PlayerMatchStats, SquadRole, UnitTypeMatchStats, VeteranSquadRecord};

    fn count_color(bytes: &[u8], color: [u8; 3]) -> usize {
        bytes
            .as_chunks::<4>().0.iter()
            .filter(|px| px[0] == color[0] && px[1] == color[1] && px[2] == color[2])
            .count()
    }

    fn count_blue(bytes: &[u8]) -> usize {
        bytes
            .as_chunks::<4>().0.iter()
            .filter(|px| {
                px[2] > 160 && px[2] > px[0].saturating_add(40) && px[2] > px[1].saturating_add(20)
            })
            .count()
    }

    #[allow(clippy::too_many_arguments)]
    fn unit(
        name: &str,
        vehicle: bool,
        produced: u32,
        lost: u32,
        kills: u32,
        vehicle_kills: u32,
        infantry_damage: f32,
        vehicle_damage: f32,
        damage_taken: f32,
    ) -> UnitTypeMatchStats {
        let role = if vehicle { SquadRole::LightTank } else { SquadRole::LineInfantry };
        let mut unit = UnitTypeMatchStats::new(name, role, false);
        unit.is_vehicle = vehicle;
        unit.produced = produced;
        unit.lost = lost;
        unit.kills = kills;
        unit.vehicle_kills = vehicle_kills;
        unit.infantry_damage = infantry_damage;
        unit.vehicle_damage = vehicle_damage;
        unit.damage_taken = damage_taken;
        unit.damage_from.insert("Pak 40".to_string(), 40.0);
        unit
    }

    fn sample(tick: u64, army: [f32; 2], float: [f32; 2], points: [u32; 2], score: [f32; 2], vp: [i32; 2]) -> GraphSample {
        GraphSample {
            tick,
            army_value: army.to_vec(),
            resource_float: float.to_vec(),
            points_held: points.to_vec(),
            float_score: score.to_vec(),
            team_vp: vp.to_vec(),
        }
    }

    fn pixel(bytes: &[u8], x: usize, y: usize) -> [u8; 3] {
        let i = (y * GRAPH_W as usize + x) * 4;
        [bytes[i], bytes[i + 1], bytes[i + 2]]
    }

    /// BUG-436: blueprint paper, grid and axes, and each player's line drawn thick and
    /// anti-aliased, with no text baked into the raster.
    #[test]
    fn graph_image_draws_blueprint_grid_and_thick_player_lines() {
        let blank = raster_match_graph(&[], 2000.0, ChartPaper::MINT);
        let image = blueprint_image(blank.clone());
        assert_eq!(crate::engine_helpers::pixels(&image).len(), (GRAPH_W * GRAPH_H * 4) as usize);
        assert!(count_color(crate::engine_helpers::pixels(&image), ChartPaper::MINT.paper) > 100_000, "mint blueprint paper");
        assert!(count_color(crate::engine_helpers::pixels(&image), ChartPaper::MINT.grid) > 5_000, "graph-paper grid");
        assert!(count_color(crate::engine_helpers::pixels(&image), ChartPaper::MINT.grid_major) > 5_000, "major grid");
        assert!(count_color(crate::engine_helpers::pixels(&image), ChartPaper::MINT.axis) > 4_000, "red axes");
        assert_eq!(count_color(crate::engine_helpers::pixels(&image), ChartPaper::MINT.ink), 0, "labels are UI text, not raster");
        let ImageSampler::Descriptor(sampler) = &image.sampler else { panic!("sampler") };
        assert!(matches!(sampler.mag_filter, ImageFilterMode::Linear), "filtered, not blocky");

        assert_eq!(series_max_for_metric(&[], 0), 2000.0);
        assert_eq!(series_max_for_metric(&[], 1), 3000.0);
        assert_eq!(series_max_for_metric(&[], 2), 10.0);
        assert_eq!(series_max_for_metric(&[], 3), 100.0);
        let high = [GraphSeries { color: [0, 0, 0], values: vec![2350.0] }];
        assert_eq!(series_max_for_metric(&high, 0), 3000.0);
        assert_eq!(series_max_for_metric(&high, 3), 100.0, "the Float Score keeps its 0-100 scale");

        // A flat line at half height: a full-colour core several pixels thick with
        // partly-covered pixels at its edges.
        let blue = [20, 48, 230];
        let lined = raster_match_graph(&[GraphSeries { color: blue, values: vec![1000.0; 6] }], 2000.0, ChartPaper::MINT);
        assert!(count_blue(&lined) > count_blue(&blank) + 5_000, "a long thick line");
        let x = GRAPH_W as usize / 3;
        let column: Vec<[u8; 3]> = (0..GRAPH_H as usize).map(|y| pixel(&lined, x, y)).collect();
        let core = column.iter().filter(|px| **px == blue).count();
        assert!((5..=7).contains(&core), "line core {core} px");
        let edge = column
            .iter()
            .filter(|px| px[2] > px[0].saturating_add(30) && **px != blue && px[2] < 225)
            .count();
        assert!(edge >= 2, "anti-aliased edges, {edge}");
        let mid = value_to_xy(0, 2, 1000.0, 2000.0).1.round() as usize;
        assert_eq!(pixel(&lined, x, mid), blue, "the line sits where the Y axis says 1000");
        assert!((plot_pct_y(0.5) - mid as f32 / GRAPH_H as f32 * 100.0).abs() < 0.2, "labels line up");
        assert!((plot_pct_x(0.0) - plot_left() / GRAPH_W as f32 * 100.0).abs() < 0.1);
    }

    #[test]
    fn graph_metric_selects_the_matching_sample_channel() {
        let stats = MatchStats {
            graph_samples: vec![
                sample(0, [10.0, 4.0], [1.0, 2.0], [3, 5], [100.0, 90.0], [500, 500]),
                sample(u64::from(SIM_TICK_HZ) * 60, [50.0, 7.0], [9.0, 8.0], [1, 4], [70.0, 40.0], [480, 440]),
            ],
            ..Default::default()
        };
        let colors = [[10, 20, 30], [40, 50, 60]];
        let army = graph_series_for_metric(&stats, 0, &colors);
        assert_eq!(army[0].values, vec![10.0, 50.0]);
        assert_eq!(army[1].values, vec![4.0, 7.0]);
        assert_eq!(army[0].color, [10, 20, 30]);
        let float = graph_series_for_metric(&stats, 1, &colors);
        assert_eq!(float[1].values, vec![2.0, 8.0]);
        let points = graph_series_for_metric(&stats, 2, &colors);
        assert_eq!(points[0].values, vec![3.0, 1.0]);
        assert_eq!(points[1].values, vec![5.0, 4.0]);
        let score = graph_series_for_metric(&stats, 3, &colors);
        assert_eq!(score[1].values, vec![90.0, 40.0]);
        let view = |values: Vec<f32>| GraphView {
            timeline: Timeline { ticks: stats.graph_samples.iter().map(|s| s.tick).collect(), lines: Vec::new() },
            series: vec![GraphSeries { color: colors[0], values }],
            ymax: 100.0,
            per_team: false,
        };
        let shown = view(vec![1.0, 2.0]);
        assert_eq!(
            graph_x_labels(&shown.timeline),
            ["00:00", "00:15", "00:30", "00:45", "01:00"].map(String::from)
        );
        assert_ne!(graph_cache_key(&shown, 3), graph_cache_key(&shown, 0));
        assert_ne!(graph_cache_key(&shown, 3), graph_cache_key(&view(vec![1.0, 3.0]), 3), "new values redraw");
        assert_eq!(graph_cache_key(&shown, 3), graph_cache_key(&view(vec![1.0, 2.0]), 3));
    }

    #[test]
    fn mvu_and_awards_follow_damage_kills_and_production() {
        let mut stats = PlayerMatchStats::default();
        stats.unit_stats.insert(
            "Conscripts".into(),
            unit("Conscripts", false, 4, 3, 2, 0, 120.0, 0.0, 80.0),
        );
        stats.unit_stats.insert(
            "Maxim".into(),
            unit("Maxim", false, 6, 1, 5, 0, 240.0, 10.0, 40.0),
        );
        stats.unit_stats.insert(
            "T-34".into(),
            unit("T-34", true, 2, 1, 4, 3, 30.0, 800.0, 200.0),
        );

        assert_eq!(pick_mvu(&stats).unwrap().unit_name, "T-34");
        assert_eq!(pick_assassin(&stats).unwrap().unit_name, "Maxim");
        assert_eq!(pick_destroyer(&stats).unwrap().unit_name, "T-34");
        assert_eq!(pick_core_combatant(&stats).unwrap().unit_name, "Maxim");
        assert!(pick_mvu(&PlayerMatchStats::default()).is_none());
        assert_eq!(stats.unit_stats["T-34"].most_damage_from(), "Pak 40");
        assert_eq!(stats.unit_stats["T-34"].efficiency_pct(), 415);

        // Wipes and veterancy count toward the MVP, not damage alone (BUG-437).
        let maxim = stats.unit_stats.get_mut("Maxim").unwrap();
        maxim.wipes = 3;
        maxim.vet_stars = 2;
        assert_eq!(pick_mvu(&stats).unwrap().unit_name, "Maxim");
        let view = mvu_view(&stats, Faction::Soviet);
        assert_eq!(view.name, "Maxim");
        assert_eq!(view.stats, ["250", "5", "3", "250%", "2", "40", "1", "6"].map(String::from));
    }

    #[test]
    fn award_ties_break_on_the_next_stat_then_name() {
        let mut stats = PlayerMatchStats::default();
        stats.unit_stats.insert(
            "Zulu".into(),
            unit("Zulu", false, 1, 0, 3, 0, 50.0, 0.0, 10.0),
        );
        stats.unit_stats.insert(
            "Alpha".into(),
            unit("Alpha", false, 1, 0, 3, 1, 50.0, 20.0, 10.0),
        );
        assert_eq!(pick_assassin(&stats).unwrap().unit_name, "Alpha");
        assert_eq!(pick_destroyer(&stats).unwrap().unit_name, "Alpha");
    }

    /// BUG-437: the Overview's ten cells and the Personal tab's grade and summaries.
    #[test]
    fn overview_and_personal_read_the_scorecard() {
        let mut stats = PlayerMatchStats {
            units_killed: 12,
            units_lost: 5,
            damage_dealt: 4321.4,
            damage_taken: 2100.0,
            squads_wiped: 4,
            manpower_gathered: 3000.0,
            munitions_gathered: 600.0,
            fuel_gathered: 400.0,
            manpower_spent: 2800.0,
            munitions_spent: 500.0,
            fuel_spent: 300.0,
            start_bank: [400.0, 0.0, 0.0],
            float_sum: [200.0 * 80.0, 50.0 * 80.0, 20.0 * 80.0],
            float_ticks: 80,
            territory_share_sum: 0.55 * 80.0,
            cutoff_secs: 135,
            vet_stars_earned: 7,
            commands_issued: 240,
            first_vehicle_tick: Some(8 * 192),
            first_vehicle_name: "T-34/76".into(),
            first_wipe_tick: Some(8 * 160),
            longest_veteran: Some(VeteranSquadRecord {
                name: "Conscripts".into(),
                vet_level: 2,
                lifetime_ticks: 8 * 860,
                alive: true,
                ..Default::default()
            }),
            ..Default::default()
        };
        stats.vehicles_destroyed.add(VehicleClass::Light);
        stats.vehicles_destroyed.add(VehicleClass::Heavy);
        stats.vehicles_lost.add(VehicleClass::Medium);
        let cells = overview_cells(&stats);
        assert_eq!(
            cells,
            ["12 / 5", "4321", "2100", "4", "1/0/1/0", "0/1/0/0", "7", "4000 / 3600", "81", "55%"].map(String::from)
        );

        let samples = [
            sample(0, [0.0; 2], [0.0; 2], [0; 2], [100.0; 2], [500, 500]),
            sample(960, [0.0; 2], [0.0; 2], [0; 2], [100.0; 2], [490, 470]),
            sample(1920, [0.0; 2], [0.0; 2], [0; 2], [100.0; 2], [440, 465]),
        ];
        assert_eq!(biggest_vp_swing(&samples, 0), Some((-45, 1920)));
        assert_eq!(biggest_vp_swing(&samples, 1), Some((45, 1920)));
        assert_eq!(biggest_vp_swing(&samples[..1], 0), None);

        let view = personal_view(&stats, &samples, 0, 8 * 600);
        let score = macro_score(&stats);
        assert_eq!(view.grade, score_grade(score));
        assert_eq!(view.grade_line, "Float Score 81");
        let find = |section: usize, label: &str| {
            view.sections[section].iter().find(|(l, _)| l == label).map(|(_, v)| v.clone()).unwrap()
        };
        assert_eq!(find(0, "K / D"), "12 / 5 (2.40)");
        assert_eq!(find(0, "Vehicles Killed"), "2 (1/0/1/0)");
        assert_eq!(find(1, "Avg Bank MP/MU/FU"), "200/50/20");
        assert_eq!(find(1, "Spent"), "3600 (82%)");
        assert_eq!(find(1, "Territory"), "55% avg");
        assert_eq!(find(1, "Cut-off Time"), "02:15");
        assert_eq!(find(1, "APM"), "24.0");
        assert_eq!(find(2, "First Vehicle"), "03:12 T-34/76");
        assert_eq!(find(2, "First Squad Wipe"), "02:40");
        assert_eq!(find(2, "Biggest VP Swing"), "-45 at 04:00");
        assert_eq!(find(2, "Longest Vet Squad"), "Conscripts V2 14:20");
        assert_eq!(find(2, "Destroyer"), "—", "no vehicle killer");
        assert_eq!(find(2, "Assassin"), "—", "nobody killed anything");
        for section in &view.sections {
            for (label, value) in section {
                assert!(label.chars().count() <= 17 && value.chars().count() <= 20, "{label}: {value}");
            }
        }
    }

    /// BUG-438: a column starts at the match's opening bank and lists each purchase with
    /// its cost and the bank left after it, held inside the list when scrolled.
    #[test]
    fn build_column_lists_the_build_order_from_the_start() {
        let mut stats = PlayerMatchStats { start_bank: [400.0, 25.0, 10.0], ..Default::default() };
        let entry = |tick, kind, name: &str, cost: [f32; 3], float: [f32; 3]| BuildOrderEntry {
            tick,
            kind,
            name: name.into(),
            cost_mp: cost[0],
            cost_mun: cost[1],
            cost_fuel: cost[2],
            float_mp: float[0],
            float_mun: float[1],
            float_fuel: float[2],
            ..Default::default()
        };
        stats.build_order.push(BuildOrderEntry {
            role: Some(SquadRole::LineInfantry),
            ..entry(8 * 3, BuildEntryKind::Unit, "Conscripts", [240.0, 0.0, 0.0], [160.0, 25.0, 10.0])
        });
        stats.build_order.push(BuildOrderEntry {
            building: Some(BuildingKind::Barracks),
            ..entry(8 * 75, BuildEntryKind::Building, "Special Rifle Command", [200.0, 0.0, 15.0], [20.0, 40.0, 0.0])
        });
        stats.build_order.push(entry(8 * 200, BuildEntryKind::CallIn, "Radio Intercept", [0.0, 0.0, 0.0], [300.0, 90.0, 30.0]));
        for i in 0..20 {
            stats.build_order.push(entry(8 * (300 + i), BuildEntryKind::Upgrade, "Molotov", [0.0, 15.0, 0.0], [10.0, 5.0, 0.0]));
        }

        let (view, scroll) = build_column(&stats, Faction::Soviet, false, "Player".into(), INK, 0);
        assert_eq!(scroll, 0);
        let first = &view.rows[0];
        assert_eq!((first.time.as_str(), first.name.as_str(), first.float.as_str()), ("00:00", "Match Start", "400/25/10"));
        assert_eq!(first.icon, "Icons_factions_faction_soviet_128");
        let row = &view.rows[1];
        assert_eq!((row.time.as_str(), row.name.as_str(), row.cost.as_str(), row.float.as_str()), ("00:03", "Conscripts", "240/0/0", "160/25/10"));
        assert!(row.icon.starts_with("Icons_"), "{}", row.icon);
        assert_eq!(view.rows[2].time, "01:15");
        assert_eq!(view.rows[2].icon, "Icons_buildings_building_soviet_force_recon");
        assert_eq!(view.rows[3].cost, "Free");
        assert_eq!(view.range, "Entries 1-14 of 24  (MP/MU/FU)");
        assert!(view.rows.iter().all(|row| row.shown));

        let (view, scroll) = build_column(&stats, Faction::Soviet, false, "Player".into(), INK, 99);
        assert_eq!(scroll, 10, "held at the last page");
        assert_eq!(view.range, "Entries 11-24 of 24  (MP/MU/FU)");
        assert_eq!(unit_totals(&[])[3], "0", "an empty float sum is -0.0; it reads 0");
        let (view, _) = build_column(&PlayerMatchStats::default(), Faction::Okw, true, "CPU".into(), INK, 5);
        assert_eq!(view.rows.iter().filter(|row| row.shown).count(), 1, "only the start");
    }

    #[test]
    fn tabs_metrics_build_controls_and_reset() {
        assert_eq!(format_hms(14 * 60 + 3), "00:14:03");
        assert_eq!(format_mmss(14 * 60 + 3), "14:03");
        assert_eq!(format_hms(3600 + 2), "01:00:02");
        assert_eq!(
            pretty_map_name("data/scenarios/mp/2p_coh2_resistance.sgb"),
            "2p coh2 resistance"
        );
        assert_eq!(pretty_map_name("  "), "Unknown Map");

        let mut state = PostgameState::default();
        let press = |state: &mut PostgameState, button| apply_postgame_button(state, button, 4);
        press(&mut state, PgButton::Tab(3));
        assert_eq!(state.active_tab, 3);
        press(&mut state, PgButton::Tab(9));
        assert_eq!(state.active_tab, COACH_TAB, "the last tab");
        assert_eq!(TAB_NAMES[usize::from(COACH_TAB)], "AI Coach");
        press(&mut state, PgButton::Metric(1));
        assert_eq!(state.graph_metric, 1);
        press(&mut state, PgButton::Metric(3));
        assert_eq!(state.graph_metric, 3);
        press(&mut state, PgButton::Metric(METRIC_COUNT + 5));
        assert_eq!(state.graph_metric, METRIC_COUNT - 1);
        press(&mut state, PgButton::BuildMode);
        assert!(state.build_compare);
        state.build_player = [Some(0), Some(1)];
        press(&mut state, PgButton::BuildPlayer { col: 1, forward: true });
        assert_eq!(state.build_player[1], Some(2));
        press(&mut state, PgButton::BuildPlayer { col: 0, forward: false });
        assert_eq!(state.build_player[0], Some(3), "wraps to the last seat");
        press(&mut state, PgButton::BuildScroll { col: 0, down: true });
        assert_eq!(state.build_scroll[0], BUILD_ROWS - 2);
        press(&mut state, PgButton::BuildScroll { col: 0, down: false });
        press(&mut state, PgButton::BuildScroll { col: 0, down: false });
        assert_eq!(state.build_scroll[0], 0);
        press(&mut state, PgButton::OpenStats);
        assert!(state.stats_open);
        press(&mut state, PgButton::OpenStats);
        assert!(!state.stats_open);
        press(&mut state, PgButton::OpenStats);
        press(&mut state, PgButton::Continue);
        assert!(state.dismissed_banner);
        assert!(!state.stats_open);
        press(&mut state, PgButton::QuitBanner);
        assert!(state.quit_to_lobby);
        assert!(state.dismissed_banner);
        assert!(!state.stats_open);
        state.graph_image = Some(Handle::default());
        state.graph_key = Some(7);
        state.reset();
        assert!(state.graph_image.is_some());
        assert!(state.graph_key.is_none());
        assert!(!state.quit_to_lobby);
        assert!(!state.dismissed_banner);
        assert!(!state.build_compare);
        assert_eq!(state.build_player, [None, None]);
        assert_eq!(state.active_tab, 0);
        assert_eq!(state.graph_metric, 0);
    }

    #[test]
    fn quit_match_lands_on_the_menu_without_the_banner() {
        // Match won, nothing clicked yet: banner up.
        assert_eq!(postgame_layers(true, false, false, false), (true, false));
        // Quit Match: the hand-off resets the state while the sim still has a winner
        // and opens the menu. Neither layer may cover the menu.
        let mut state = PostgameState::default();
        apply_postgame_button(&mut state, PgButton::QuitBanner, 2);
        assert!(state.quit_to_lobby);
        state.reset();
        assert_eq!(
            postgame_layers(true, state.dismissed_banner, state.stats_open, true),
            (false, false)
        );
        // Quit from the dossier, too.
        apply_postgame_button(&mut state, PgButton::OpenStats, 2);
        apply_postgame_button(&mut state, PgButton::QuitStats, 2);
        state.reset();
        assert_eq!(
            postgame_layers(true, state.dismissed_banner, state.stats_open, true),
            (false, false)
        );
        // An open dossier stays hidden under the menu as well.
        assert_eq!(postgame_layers(true, false, true, true), (false, false));
        // Resume Match closes the menu and the result banner returns.
        assert_eq!(postgame_layers(true, false, false, false), (true, false));
        // Continue Playing keeps the match running with no overlay.
        assert_eq!(postgame_layers(true, true, false, false), (false, false));
    }

    #[test]
    fn portraits_and_crests_use_coh2_icon_names() {
        let conscripts = unit_portrait_symbol(Faction::Soviet, SquadRole::LineInfantry, "Conscripts", false);
        assert!(conscripts.starts_with("Icons_portraits_") && conscripts.contains("conscript"), "{conscripts}");
        let tiger = unit_portrait_symbol(Faction::Wehrmacht, SquadRole::LightTank, "Tiger I", false);
        assert!(tiger.starts_with("Icons_portraits_") && tiger.contains("tiger"), "{tiger}");
        assert_eq!(
            faction_crest_symbol(Faction::Wehrmacht, true),
            "Icons_factions_faction_german_ai_128"
        );
        assert_eq!(
            faction_crest_symbol(Faction::UsForces, false),
            "Icons_factions_faction_aef_128"
        );
    }

    fn sheet(width: u32, height: u32, seam_at: Option<u32>) -> poz2_art::RgbaIcon {
        let mut rgba = Vec::with_capacity((width * height * 4) as usize);
        for y in 0..height {
            for x in 0..width {
                // A soft top-to-bottom shading with a little grain, as on real paper.
                let mut v = 190.0 + 50.0 * y as f32 / height as f32 + ((x * 7 + y * 13) % 5) as f32;
                if let Some(seam) = seam_at
                    && y.abs_diff(seam) <= 2
                    && (x / 9) % 7 != 0
                {
                    v = 40.0;
                }
                let v = v as u8;
                rgba.extend_from_slice(&[v, v.saturating_sub(12), v.saturating_sub(40), 255]);
            }
        }
        poz2_art::RgbaIcon { width, height, rgba }
    }

    /// BUG-443: the detector finds a torn seam across a page and passes a clean sheet.
    #[test]
    fn bug443_seam_detector_finds_a_torn_crease_and_passes_a_clean_sheet() {
        assert!(horizontal_seam_rows(&sheet(400, 300, None), 0.05).is_empty());
        let rows = horizontal_seam_rows(&sheet(400, 300, Some(150)), 0.05);
        assert!(!rows.is_empty() && rows.iter().all(|r| (146..=154).contains(r)), "{rows:?}");
        // Near the edges (the paper's own torn border) does not count.
        assert!(horizontal_seam_rows(&sheet(400, 300, Some(4)), 0.05).is_empty());
    }

    /// BUG-443: no table tab lays retail's two-sheet page over the dossier, so the
    /// Construction and Units tables (and Overview) sit on one seamless sheet.
    #[test]
    fn bug443_table_tabs_sit_on_one_seamless_sheet() {
        for tab in 0..TAB_COUNT {
            assert_ne!(tab_page_backing(tab), Some(PAGE_SPLIT), "tab {tab} draws the split page");
        }
        for tab in [1u8, 3, 4, COACH_TAB] {
            assert_eq!(tab_page_backing(tab), None, "table tab {tab} shows the seamless sheet only");
        }
        assert_eq!(tab_page_backing(2), Some(PAGE_GRAPHS), "Graphs keeps its ruled chart paper");
        assert_ne!(PAGE_SEAMLESS, PAGE_SPLIT);
    }

    /// BUG-443, pixels (with an install): the sheet under the Construction and Units tables
    /// (`PostGameStats_Background_Page_1` over the `Dialogs_Paper_1` plate) has no
    /// horizontal seam anywhere between its torn top and bottom edges, while retail's split
    /// page, which used to be laid on top, has one across its middle.
    #[test]
    fn bug443_construction_and_units_backing_has_no_mid_table_seam() {
        let Some(vfs) = crate::british_model_tests::live_vfs() else { return };
        let atlas = poz2_art::GfxIconAtlas::parse_from_vfs(&vfs).expect("coh2ui.gfx");
        let icons = atlas.load_icons(&vfs, &[PAGE_SEAMLESS, PAGE_SPLIT]);
        let seamless = icons.get(PAGE_SEAMLESS).expect("seamless page decodes");
        assert_eq!(horizontal_seam_rows(seamless, 0.05), Vec::<u32>::new(), "{PAGE_SEAMLESS}");
        let plates = crate::ui_chrome::load_plates(Some(&vfs));
        let paper = &plates[&crate::ui_chrome::Plate::Paper];
        assert!(paper.retail);
        assert_eq!(horizontal_seam_rows(&paper.full, 0.1), Vec::<u32>::new(), "Dialogs_Paper_1 plate");
        // Control: the old backing has its crease right through the middle of the table.
        let split = icons.get(PAGE_SPLIT).expect("split page decodes");
        let seams = horizontal_seam_rows(split, 0.05);
        assert!(
            seams.iter().any(|&r| (r as f32 / split.height as f32 - 0.5).abs() < 0.05),
            "the split page's mid-sheet seam is found: {seams:?}"
        );
    }
}
