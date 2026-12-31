//! Modern quality-of-life options on the client.
//!
//! * **Auto-Reinforce and Auto-Repair** ([`poz2_sim::qol`]). Options set the player's default
//!   ([`sync_helper_defaults`]); a right click on the Reinforce or Repair tile sets the
//!   selected squads ([`helper_right_click`]). An `AUTO` tag on the tile and a small badge on
//!   the roster card show who uses them. A host can forbid both for the match
//!   (`MatchRules::qol_helpers_allowed`); nothing is sent then and the tooltips say so.
//! * **One-click garrison orders.** With a garrisoned house or fighting position selected, a
//!   right click on the ground or the Retreat key orders the squad inside
//!   ([`take_command_of_garrison`]).
//! * **Client-only choices**: the unit bar at the top right or above the command deck, exact
//!   numbers in tooltips, the short reverse, and orders during an offline pause.

use std::sync::atomic::{AtomicBool, Ordering};

use bevy::prelude::*;
use poz2_sim::combat::weapon_cycle::{fielded_band_distance, fielded_cyclic_dps};
use poz2_sim::stats::{UnitBlueprintStats, WeaponStats};
use poz2_sim::{PlayerId, SimCommand, SimWorld, Squad, SquadId};
use serde::{Deserialize, Serialize};

use crate::SimResource;
use crate::gui::{GuiAction, RosterEntryUi};
use crate::input::PlayerControlState;
use crate::ui_button::Button;
use crate::lobby::{GameOptions, LobbyState};

// ---------------------------------------------------------------------------------------
// Client options read outside systems
// ---------------------------------------------------------------------------------------

static SMART_REVERSE: AtomicBool = AtomicBool::new(true);
static EXPANDED_TOOLTIPS: AtomicBool = AtomicBool::new(true);
static LARGE_ROSTER_CARDS: AtomicBool = AtomicBool::new(false);

/// Options → Smart Short Reverse: a short move order behind a vehicle backs it up.
pub fn smart_reverse() -> bool {
    SMART_REVERSE.load(Ordering::Relaxed)
}

/// Options → Expanded Tooltips: exact numbers in unit tooltips.
pub fn expanded_tooltips() -> bool {
    EXPANDED_TOOLTIPS.load(Ordering::Relaxed)
}

/// Mirror the options that plain functions read.
pub(crate) fn mirror_client_options(options: Option<Res<GameOptions>>) {
    if let Some(o) = options.filter(|o| o.is_changed()) {
        SMART_REVERSE.store(o.smart_short_reverse, Ordering::Relaxed);
        EXPANDED_TOOLTIPS.store(o.expanded_tooltips, Ordering::Relaxed);
        LARGE_ROSTER_CARDS.store(o.large_roster_cards, Ordering::Relaxed);
    }
}

/// How much bigger than normal a Large roster card is.
pub(crate) const LARGE_ROSTER_CARD: f32 = 1.35;

/// Options → Roster Card Size, as a factor on every length of a card.
pub(crate) fn roster_card_scale() -> f32 {
    if LARGE_ROSTER_CARDS.load(Ordering::Relaxed) { LARGE_ROSTER_CARD } else { 1.0 }
}

/// Whether hand orders may be given while the match is paused: the match rule allows it, or
/// the player turned Offline Tactical Pause on and nobody else is in the match.
pub fn orders_allowed_while_paused(rule: bool, option: bool, single_player: bool, replay: bool) -> bool {
    rule || (option && single_player && !replay)
}

// ---------------------------------------------------------------------------------------
// Auto-Reinforce and Auto-Repair
// ---------------------------------------------------------------------------------------

/// Ticks (8 Hz) before an unanswered default is sent again.
const HELPER_RESEND_TICKS: u64 = 24;

/// The two helpers that play for the player.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Helper {
    Reinforce,
    Repair,
}

impl Helper {
    /// The command card tile that carries the helper.
    pub fn of_tile(action: GuiAction) -> Option<Self> {
        match action {
            GuiAction::Reinforce => Some(Helper::Reinforce),
            GuiAction::RepairVehicle => Some(Helper::Repair),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Helper::Reinforce => "Auto-Reinforce",
            Helper::Repair => "Auto-Repair",
        }
    }

    fn enabled(self, world: &SimWorld, id: SquadId) -> bool {
        match self {
            Helper::Reinforce => world.auto_reinforce_enabled(id),
            Helper::Repair => world.auto_repair_enabled(id),
        }
    }

    fn default_on(self, world: &SimWorld, pid: PlayerId) -> bool {
        match self {
            Helper::Reinforce => world.auto_reinforce_default(pid),
            Helper::Repair => world.auto_repair_default(pid),
        }
    }

    fn set_default(self, enabled: bool) -> SimCommand {
        match self {
            Helper::Reinforce => SimCommand::SetAutoReinforceDefault { enabled },
            Helper::Repair => SimCommand::SetAutoRepairDefault { enabled },
        }
    }

    fn set_squad(self, squad_id: SquadId, enabled: bool) -> SimCommand {
        match self {
            Helper::Reinforce => SimCommand::SetAutoReinforce { squad_id, enabled },
            Helper::Repair => SimCommand::SetAutoRepair { squad_id, enabled },
        }
    }

    /// The player's selected squads the helper is for, in id order.
    fn squads(self, world: &SimWorld, pid: PlayerId, ctrl: &PlayerControlState) -> Vec<SquadId> {
        crate::input::sorted_selection(&ctrl.selected)
            .into_iter()
            .filter(|id| {
                world.squads.get(id).is_some_and(|s| {
                    s.owner == pid
                        && s.models > 0
                        && match self {
                            Helper::Reinforce => !s.role.is_vehicle(),
                            Helper::Repair => world.can_squad_repair_vehicles(*id),
                        }
                })
            })
            .collect()
    }
}

/// The command that brings the sim's default for `helper` in line with the option, or `None`
/// when it already is, the host forbids the helpers, or the same one was sent just before
/// (`last_sent`: value and tick).
pub fn helper_sync_command(
    world: &SimWorld,
    pid: PlayerId,
    helper: Helper,
    want: bool,
    last_sent: Option<(bool, u64)>,
) -> Option<SimCommand> {
    world.players.get(pid as usize)?;
    if !world.qol_helpers_allowed() || helper.default_on(world, pid) == want {
        return None;
    }
    let waiting = last_sent.is_some_and(|(sent, at)| {
        sent == want && (at..at + HELPER_RESEND_TICKS).contains(&world.tick)
    });
    (!waiting).then(|| helper.set_default(want))
}

/// Keep the sim's defaults for both helpers in step with Options, from match start on.
pub(crate) fn sync_helper_defaults(
    options: Option<Res<GameOptions>>,
    lobby: Option<Res<LobbyState>>,
    mut sim: ResMut<SimResource>,
    mut last_sent: Local<[Option<(bool, u64)>; 2]>,
) {
    let Some(options) = options else { return };
    if lobby.is_some_and(|l| l.open) || crate::replay_playback_active() {
        return;
    }
    let pid = sim.local_player_id;
    let wants = [
        (Helper::Reinforce, options.auto_reinforce_default),
        (Helper::Repair, options.auto_repair_default),
    ];
    for ((helper, want), last) in wants.into_iter().zip(last_sent.iter_mut()) {
        if let Some(cmd) = helper_sync_command(&sim.world, pid, helper, want, *last) {
            *last = Some((want, sim.world.tick));
            sim.issue_local_commands(&[cmd]);
        }
    }
}

/// What a right click on a helper's tile does.
#[derive(Debug, Clone, PartialEq)]
enum TileRightClick {
    /// Turn the helper on or off for these squads.
    Set(bool, Vec<SquadId>),
    /// Take back one queued model (retail).
    CancelReinforce(SquadId),
    /// The host forbids the helpers and nothing is queued.
    Forbidden,
}

/// A right click turns the helper off when every selected squad uses it and on otherwise. A
/// squad that reinforces by hand gives back its queued models first, as in retail.
fn tile_right_click(
    world: &SimWorld,
    pid: PlayerId,
    ctrl: &PlayerControlState,
    helper: Helper,
) -> Option<TileRightClick> {
    let squads = helper.squads(world, pid, ctrl);
    if squads.is_empty() {
        return None;
    }
    let (on, off): (Vec<SquadId>, Vec<SquadId>) =
        squads.into_iter().partition(|id| helper.enabled(world, *id));
    if helper == Helper::Reinforce
        && let Some(id) = off
            .iter()
            .find(|id| world.squads.get(id).is_some_and(|s| s.reinforce_queue > 0))
    {
        return Some(TileRightClick::CancelReinforce(*id));
    }
    Some(if !world.qol_helpers_allowed() {
        TileRightClick::Forbidden
    } else if off.is_empty() {
        TileRightClick::Set(false, on)
    } else {
        TileRightClick::Set(true, off)
    })
}

/// The orders a right click on `helper`'s tile sends.
pub fn helper_right_click(
    world: &SimWorld,
    pid: PlayerId,
    ctrl: &PlayerControlState,
    helper: Helper,
) -> Vec<SimCommand> {
    match tile_right_click(world, pid, ctrl, helper) {
        Some(TileRightClick::Set(on, squads)) => {
            squads.into_iter().map(|id| helper.set_squad(id, on)).collect()
        }
        Some(TileRightClick::CancelReinforce(squad_id)) => {
            vec![SimCommand::CancelReinforce { squad_id }]
        }
        Some(TileRightClick::Forbidden) | None => Vec::new(),
    }
}

/// The tooltip line about the helper on its tile: whether it runs and what a right click does.
pub fn helper_tooltip_line(
    world: &SimWorld,
    pid: PlayerId,
    ctrl: &PlayerControlState,
    helper: Helper,
) -> Option<String> {
    let name = helper.label();
    Some(match tile_right_click(world, pid, ctrl, helper)? {
        TileRightClick::Set(false, _) => format!("{name}: ON. Right-click to turn it off."),
        TileRightClick::Set(true, _) => format!("{name}: OFF. Right-click to turn it on."),
        TileRightClick::CancelReinforce(_) => crate::gui::REINFORCE_CANCEL_LINE.to_string(),
        TileRightClick::Forbidden => format!("{name}: turned off by the host for this match."),
    })
}

/// The tag on a helper's tile: `AUTO` when every selected squad uses it, `AUTO*` when some do.
fn tile_tag(world: &SimWorld, pid: PlayerId, ctrl: &PlayerControlState, helper: Helper) -> &'static str {
    let squads = helper.squads(world, pid, ctrl);
    match squads.iter().filter(|id| helper.enabled(world, **id)).count() {
        0 => "",
        n if n == squads.len() => "AUTO",
        _ => "AUTO*",
    }
}

/// The badge on a roster card: `A` reinforces by itself, `R` repairs by itself, `AR` both.
fn roster_badge(world: &SimWorld, id: SquadId) -> &'static str {
    match (world.auto_reinforce_enabled(id), world.auto_repair_enabled(id)) {
        (true, true) => "AR",
        (true, false) => "A",
        (false, true) => "R",
        (false, false) => "",
    }
}

/// The helper tag of a command card tile.
#[derive(Component)]
pub(crate) struct TileHelperTag(Helper);

/// The helper badge of a roster card.
#[derive(Component)]
pub(crate) struct RosterHelperBadge(SquadId);

/// The tile or card already has its tag.
#[derive(Component)]
pub(crate) struct HelperTagged;

const TAG_GREEN: Color = Color::srgb(0.46, 0.95, 0.50);
const TAG_BG: Color = Color::srgba(0.03, 0.10, 0.05, 0.90);

/// Give every Reinforce and Repair tile and every roster card its (hidden) tag. The HUD and
/// the roster rebuild their nodes, so this looks for new ones every frame.
#[allow(clippy::type_complexity)]
pub(crate) fn spawn_helper_tags(
    mut commands: Commands,
    tiles: Query<(Entity, &GuiAction), (With<Button>, Without<RosterEntryUi>, Without<HelperTagged>)>,
    cards: Query<(Entity, &RosterEntryUi), Without<HelperTagged>>,
) {
    for (tile, action) in &tiles {
        if let Some(helper) = Helper::of_tile(*action) {
            let node = Node { top: Val::Px(1.0), left: Val::Px(1.0), ..tag_node() };
            commands.queue(tag_command(tile, node, 12.0, TileHelperTag(helper)));
        }
    }
    for (card, entry) in &cards {
        // Close under the warning sign: the number of the control group comes next.
        let node = Node { top: Val::Px(29.0), right: Val::Px(-3.0), ..tag_node() };
        commands.queue(tag_command(card, node, 12.0, RosterHelperBadge(entry.squad_id)));
    }
}

fn tag_node() -> Node {
    Node {
        position_type: PositionType::Absolute,
        padding: UiRect::horizontal(Val::Px(2.0)),
        display: Display::None,
        ..default()
    }
}

/// Hang a tag on `parent`, unless it was despawned in the meantime.
fn tag_command(parent: Entity, node: Node, font_size: f32, tag: impl Component) -> impl Command {
    move |world: &mut World| {
        if world.get_entity(parent).is_err() {
            return;
        }
        let tag = world
            .spawn((
                Text::new(""),
                TextFont { font_size: FontSize::Px(font_size), ..default() },
                crate::ui_theme::Face::Strong,
                // No air over and under the capitals: the marks of a card stand close.
                bevy::text::LineHeight::Px(font_size + 1.0),
                TextColor(TAG_GREEN),
                BackgroundColor(TAG_BG),
                node,
                ZIndex(3),
                Pickable::IGNORE,
                tag,
            ))
            .id();
        world.entity_mut(parent).insert(HelperTagged).add_child(tag);
    }
}

/// Keep the tags true to the sim.
#[allow(clippy::type_complexity)]
pub(crate) fn update_helper_tags(
    sim: Res<SimResource>,
    ctrl: Res<PlayerControlState>,
    mut tiles: Query<(&TileHelperTag, &mut Text, &mut Node), Without<RosterHelperBadge>>,
    mut cards: Query<(&RosterHelperBadge, &mut Text, &mut Node), Without<TileHelperTag>>,
) {
    let pid = sim.local_player_id;
    for (tag, text, node) in &mut tiles {
        show_tag(tile_tag(&sim.world, pid, &ctrl, tag.0), text, node);
    }
    for (badge, text, node) in &mut cards {
        show_tag(roster_badge(&sim.world, badge.0), text, node);
    }
}

fn show_tag(label: &str, mut text: Mut<Text>, mut node: Mut<Node>) {
    let display = if label.is_empty() { Display::None } else { Display::Flex };
    if node.display != display {
        node.display = display;
    }
    if text.0 != label {
        text.0 = label.to_string();
    }
}

// ---------------------------------------------------------------------------------------
// One-click garrison orders
// ---------------------------------------------------------------------------------------

/// The local player's squads in the selected house or fighting position, in id order.
pub fn selected_garrison(world: &SimWorld, pid: PlayerId, ctrl: &PlayerControlState) -> Vec<SquadId> {
    let mine = |id: SquadId| world.squads.get(&id).is_some_and(|s| s.owner == pid && s.models > 0);
    if let Some(defense) = ctrl.selected_defense {
        return world.fighting_position_occupant(defense).filter(|id| mine(*id)).into_iter().collect();
    }
    let Some(house) = ctrl.selected_house.and_then(|id| world.world_buildings.iter().find(|b| b.id == id))
    else {
        return Vec::new();
    };
    crate::gui::house_occupants(world, house)
        .into_iter()
        .map(|s| s.id)
        .filter(|id| mine(*id))
        .collect()
}

/// Select the player's squads inside the selected building in its place, so the order that
/// follows goes to them. Does nothing while a squad is selected or nobody of theirs is inside.
pub fn take_command_of_garrison(world: &SimWorld, pid: PlayerId, ctrl: &mut PlayerControlState) -> bool {
    if !ctrl.selected.is_empty() || ctrl.selected_building.is_some() {
        return false;
    }
    let inside = selected_garrison(world, pid, ctrl);
    if inside.is_empty() {
        return false;
    }
    ctrl.selected.extend(inside);
    ctrl.selected_house = None;
    ctrl.selected_defense = None;
    true
}

// ---------------------------------------------------------------------------------------
// Unit bar position
// ---------------------------------------------------------------------------------------

/// Where the unit roster stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum UnitBarPosition {
    /// CoH2: infantry over vehicles at the top right.
    #[default]
    TopRight,
    /// CoH3: one bar above the command deck.
    Bottom,
}

impl UnitBarPosition {
    pub fn label(self) -> &'static str {
        match self {
            UnitBarPosition::TopRight => "Top (Classic)",
            UnitBarPosition::Bottom => "Bottom Bar",
        }
    }

    pub fn other(self) -> Self {
        match self {
            UnitBarPosition::TopRight => UnitBarPosition::Bottom,
            UnitBarPosition::Bottom => UnitBarPosition::TopRight,
        }
    }

    /// The roster container at this position. The bottom bar stands clear of the event feed
    /// on its left and the command card on its right; vehicles wrap to a second line above
    /// the infantry when both do not fit.
    pub fn node(self) -> Node {
        let gap = Val::Px(6.0);
        match self {
            UnitBarPosition::TopRight => Node {
                position_type: PositionType::Absolute,
                top: Val::Px(20.0),
                // Never under the VP ticker: a longer row breaks (`hud_layout::fit_roster_lines`).
                left: Val::Percent(50.0),
                margin: UiRect::left(Val::Px(crate::hud_layout::TOP_ROSTER_FROM_MIDDLE)),
                right: Val::Px(5.0),
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::FlexEnd,
                row_gap: gap,
                ..default()
            },
            UnitBarPosition::Bottom => Node {
                position_type: PositionType::Absolute,
                bottom: Val::Px(crate::gui::COMMAND_DECK_TOP_PX + 4.0),
                left: Val::Px(BOTTOM_BAR_LEFT_PX),
                right: Val::Px(crate::gui::FIXED_CARD_W + 6.0),
                flex_direction: FlexDirection::Row,
                flex_wrap: FlexWrap::WrapReverse,
                align_items: AlignItems::FlexEnd,
                // Against the command card, where the field is open: the feed is on the left.
                justify_content: JustifyContent::FlexEnd,
                column_gap: Val::Px(14.0),
                row_gap: gap,
                ..default()
            },
        }
    }
}

/// Right of the battlefield event feed (4 px in, 248 px wide).
const BOTTOM_BAR_LEFT_PX: f32 = 258.0;

/// The container of the unit roster.
#[derive(Component)]
pub struct UnitBarRoot;

/// Stand the unit roster where Options puts it, also after the HUD is rebuilt. The Compact
/// layout has its own place for it ([`crate::hud_layout::place_compact`]). The bottom bar stays
/// clear of the minimap too, which reaches higher than the deck it stands on.
pub(crate) fn place_unit_bar(
    options: Option<Res<GameOptions>>,
    minimap: crate::hud_scale::MinimapPlace,
    mut bars: Query<&mut Node, With<UnitBarRoot>>,
) {
    if options.as_ref().is_some_and(|o| o.hud_layout == crate::hud_layout::HudLayout::Compact) {
        return;
    }
    let position = options.map_or(UnitBarPosition::default(), |o| o.unit_bar_position);
    let mut want = position.node();
    if position == UnitBarPosition::Bottom {
        want.left = Val::Px(BOTTOM_BAR_LEFT_PX.max(minimap.right() + crate::hud_layout::GAP));
    }
    for mut node in &mut bars {
        if *node != want {
            *node = want.clone();
        }
    }
}

/// The size a roster card (or a queued squad's tile beside it) is drawn at; none is 1.
#[derive(Component)]
pub(crate) struct CardScale(f32);

/// Grow the roster's cards, and the queue tiles that share their row, to the size Options
/// asks for. A card is built at normal size; every length inside it follows from there.
#[allow(clippy::type_complexity)]
pub(crate) fn size_roster_cards(
    mut commands: Commands,
    options: Option<Res<GameOptions>>,
    cards: Query<(Entity, Option<&CardScale>, &GuiAction)>,
    children: Query<&Children>,
    mut nodes: Query<&mut Node>,
    mut fonts: Query<&mut TextFont>,
) {
    let want = if options.is_some_and(|o| o.large_roster_cards) { LARGE_ROSTER_CARD } else { 1.0 };
    for (card, now, action) in &cards {
        if !matches!(action, GuiAction::SelectSquad(_) | GuiAction::CancelGlobalTraining(_)) {
            continue;
        }
        let k = want / now.map_or(1.0, |s| s.0);
        if (k - 1.0).abs() < 1e-4 {
            continue;
        }
        commands.entity(card).insert(CardScale(want));
        for piece in std::iter::once(card).chain(children.iter_descendants(card)) {
            if let Ok(mut node) = nodes.get_mut(piece) {
                scale_node(&mut node, k);
            }
            if let Ok(mut font) = fonts.get_mut(piece) {
                font.font_size = font.font_size * k;
            }
        }
    }
}

fn scale_node(node: &mut Node, k: f32) {
    let px = |v: &mut Val| {
        if let Val::Px(p) = v {
            *p *= k;
        }
    };
    for v in [
        &mut node.left,
        &mut node.right,
        &mut node.top,
        &mut node.bottom,
        &mut node.width,
        &mut node.height,
        &mut node.row_gap,
        &mut node.column_gap,
    ] {
        px(v);
    }
    for r in [&mut node.margin, &mut node.padding] {
        for v in [&mut r.left, &mut r.right, &mut r.top, &mut r.bottom] {
            px(v);
        }
    }
}

// ---------------------------------------------------------------------------------------
// Tooltip numbers
// ---------------------------------------------------------------------------------------

/// The exact numbers under a unit's description, or nothing with compact tooltips.
pub fn stat_block(unit: &UnitBlueprintStats) -> String {
    stat_block_for(expanded_tooltips(), unit)
}

pub(crate) fn stat_block_for(expanded: bool, unit: &UnitBlueprintStats) -> String {
    if !expanded {
        return String::new();
    }
    join_block(&[unit.better_info_stats_line(), dps_line(&unit.weapon), unit.better_info_vet_line()])
}

fn join_block(lines: &[String]) -> String {
    let lines: Vec<&str> = lines.iter().map(String::as_str).filter(|l| !l.is_empty()).collect();
    if lines.is_empty() { String::new() } else { format!("\n\n{}", lines.join("\n")) }
}

/// Damage a second of one main weapon at its near, middle and far range against a target of
/// size 1 it penetrates. Empty for a weapon that only scatters shells.
fn dps_line(w: &WeaponStats) -> String {
    let dps: [f32; 3] = std::array::from_fn(|band| fielded_cyclic_dps(w, fielded_band_distance(w, band)));
    if dps.iter().all(|d| !d.is_finite() || *d < 0.05) {
        return String::new();
    }
    format!("DPS per weapon {:.1}/{:.1}/{:.1} (near/mid/far)", dps[0], dps[1], dps[2])
}

/// Tooltip of a roster card: the squad's live numbers. Compact tooltips have none, as in
/// retail.
pub fn roster_card_tooltip(world: &SimWorld, id: SquadId) -> Option<(String, String)> {
    roster_card_tooltip_for(expanded_tooltips(), world, world.squads.get(&id)?)
}

pub(crate) fn roster_card_tooltip_for(expanded: bool, world: &SimWorld, sq: &Squad) -> Option<(String, String)> {
    if !expanded {
        return None;
    }
    let mut lines = vec![sq.better_info_stats_line(), dps_line(&sq.weapon), sq.better_info_vet_line()];
    for helper in [Helper::Reinforce, Helper::Repair] {
        if helper.enabled(world, sq.id) {
            lines.push(format!("{}: ON", helper.label()));
        }
    }
    let body = join_block(&lines).trim_start().to_string();
    Some((format!("{} (Vet {})", sq.display_name, sq.vet_level), body))
}
