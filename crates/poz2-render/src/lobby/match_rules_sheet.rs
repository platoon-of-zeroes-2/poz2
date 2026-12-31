//! The Match Rules sheet: every rule of the match in four groups, each with a line of what it
//! does, and the ones that are not standard in brass. The lobby itself lists those that differ
//! ([`super::rules_card`]).
//!
//! The rules are [`poz2_sim::MatchRules`], plus the three of the lobby itself: the side of the map
//! Team 1 starts on, who may watch a server's match, and an offline match with the fog lifted. Only who hosts may change them
//! ([`LobbyState::sets_rules`]); everybody else reads them here.

use poz2_net::{MapSides, SpectatorPolicy};
use poz2_sim::{MatchRules, VictoryMode};

use super::rules_card::differing_rules;
use super::widgets::{set_color, text};
use super::*;
use crate::coop_hud::ExtraRule;
use crate::ui_theme::{hairline, sheet};

const SHEET_W: f32 = 1080.0;
const COLUMN_GAP: f32 = 44.0;
/// A rule with its line of help, and a group's heading, which stands off from the group above it.
const ROW_H: f32 = 40.0;
const HEADING_H: f32 = 34.0;
/// As tall as the taller column is, so that the window stays when a row leaves it.
const COLUMNS_H: f32 = 2.0 * HEADING_H + 8.0 * ROW_H;
const NAME_FONT: f32 = 16.0;
const HELP_FONT: f32 = 12.5;
pub(super) const WATCH_LABEL: &str = "Live Spectating (Watch Live)";

/// The rules a host is likely to change.
pub const STANDARD_RULES: [MatchRuleField; 3] =
    [MatchRuleField::VictoryMode, MatchRuleField::Resources, MatchRuleField::StartPositions];

/// Every other rule of [`MatchRuleField::ALL`], in its order.
pub fn advanced_rules() -> impl Iterator<Item = MatchRuleField> {
    MatchRuleField::ALL.into_iter().filter(|field| !STANDARD_RULES.contains(field))
}

type Row = (&'static str, &'static str, M41LobbyButton, M41LobbyText);

/// A rule of the match, by its own name.
fn field(field: MatchRuleField) -> Row {
    let help = match field {
        MatchRuleField::VictoryMode => "Points to run down, or every base destroyed.",
        MatchRuleField::Resources => "What each army starts with and earns.",
        MatchRuleField::StartPositions => "By seat, drawn at random, or picked on the map.",
        MatchRuleField::ResourceTransfers => "Send manpower, munitions and fuel to an ally.",
        MatchRuleField::TransferTax => "The share that is lost on the way.",
        MatchRuleField::UnitTransfers => "Hand a squad over to an ally.",
        MatchRuleField::OrdersWhilePaused => "Look around and give orders in a pause.",
        MatchRuleField::WalkInTrenches => "A squad that stops in a trench takes it.",
        MatchRuleField::QolHelpers => "Auto-Reinforce and Auto-Repair, for everybody.",
        MatchRuleField::Extra(ExtraRule::CoopWaves) => "All players hold out against waves of the AI.",
        MatchRuleField::Extra(ExtraRule::WavesToWin) => "How many of them have to be beaten.",
        MatchRuleField::Extra(ExtraRule::Sandbox) => "Tools to place units and try things out.",
    };
    (field.label(), help, M41LobbyButton::Rule(field), M41LobbyText::RuleValue(field))
}

/// The two columns of the sheet: what the battle is about, and how the players may behave in it.
fn groups() -> [[(&'static str, Vec<Row>); 2]; 2] {
    let sides = ("Map Sides", "Which end of the map Team 1 starts on.", M41LobbyButton::MapSides, M41LobbyText::MapSides);
    let fog = ("Fog of War (offline)", "Lift it to see the whole battle.", M41LobbyButton::Fog, M41LobbyText::Fog);
    let watch = (WATCH_LABEL, "Who may watch, and how late.", M41LobbyButton::Spectating, M41LobbyText::Spectating);
    // The tax can be typed too, right under its selector.
    let tax = (CUSTOM_TAX_LABEL, "Click, then type a number.", M41LobbyButton::TransferTaxEdit, M41LobbyText::TransferTaxEdit);
    let extra = |rule| field(MatchRuleField::Extra(rule));
    let mut battle: Vec<Row> = STANDARD_RULES.map(field).into();
    battle.push(sides);
    let special = vec![extra(ExtraRule::CoopWaves), extra(ExtraRule::WavesToWin), extra(ExtraRule::Sandbox), fog];
    let trade = vec![
        field(MatchRuleField::ResourceTransfers),
        field(MatchRuleField::TransferTax),
        tax,
        field(MatchRuleField::UnitTransfers),
    ];
    let conduct = vec![
        field(MatchRuleField::OrdersWhilePaused),
        field(MatchRuleField::WalkInTrenches),
        field(MatchRuleField::QolHelpers),
        watch,
    ];
    [[("THE BATTLE", battle), ("SPECIAL MODES", special)], [("BETWEEN ALLIES", trade), ("CONDUCT", conduct)]]
}

pub(super) fn spawn_rules_sheet(root: &mut ChildSpawnerCommands<'_>) {
    root.spawn((
        LobbyOverlayLayer::RulesSheet,
        ThemeRoot,
        Skin::Shade,
        Node {
            position_type: PositionType::Absolute,
            width: Val::Percent(100.0),
            height: Val::Percent(100.0),
            display: Display::None,
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
            ..default()
        },
        BackgroundColor(MODAL_SCRIM),
        FocusPolicy::Block,
        ZIndex(215),
        GlobalZIndex(215),
    ))
    .with_children(|shade| {
        let node = Node {
            width: Val::Px(SHEET_W),
            max_width: Val::Percent(97.0),
            flex_direction: FlexDirection::Column,
            padding: UiRect::axes(Val::Px(28.0), Val::Px(20.0)),
            row_gap: Val::Px(12.0),
            ..default()
        };
        sheet(shade, Skin::Window, node, LobbyRulesPanel, |window| {
            window.spawn(row_node(22.0)).with_children(|head| {
                text(head, "MATCH RULES", 30.0, PAPER, None, ());
                let room = Node { flex_grow: 1.0, flex_basis: Val::Px(0.0), min_width: Val::Px(0.0), padding: UiRect::top(Val::Px(8.0)), ..default() };
                head.spawn(room).with_children(|room| text(room, "", 14.0, MUTED, None, LobbyTextRole::RulesOwner));
            });
            hairline(window);
            window
                .spawn(Node { align_items: AlignItems::FlexStart, height: Val::Px(COLUMNS_H), flex_shrink: 0.0, ..row_node(COLUMN_GAP) })
                .with_children(|columns| {
                    for groups in groups() {
                        let node = Node {
                            flex_grow: 1.0,
                            flex_basis: Val::Px(0.0),
                            min_width: Val::Px(0.0),
                            flex_direction: FlexDirection::Column,
                            ..default()
                        };
                        columns.spawn(node).with_children(|column| {
                            for (heading, rows) in groups {
                                spawn_heading(column, heading);
                                for row in rows {
                                    spawn_rule(column, row);
                                }
                            }
                        });
                    }
                });
            hairline(window);
            window.spawn(Node { justify_content: JustifyContent::SpaceBetween, ..row_node(10.0) }).with_children(|foot| {
                let reset = (LobbyButton::ResetRules, ThemedButton::Tool);
                spawn_button(foot, reset, "RESET TO DEFAULTS", None, Val::Px(176.0), 36.0, 17.0, ROW_BG, STEEL_EDGE);
                foot.spawn(Node { flex_grow: 1.0, ..default() });
                spawn_button(foot, (LobbyButton::CloseRules, ThemedButton::Cta), "DONE", None, Val::Px(200.0), 44.0, 22.0, GO, GO_EDGE);
            });
        });
    });
}

fn spawn_heading(column: &mut ChildSpawnerCommands<'_>, words: &str) {
    let node = Node { height: Val::Px(HEADING_H), align_items: AlignItems::Center, flex_shrink: 0.0, ..default() };
    column.spawn(node).with_children(|line| text(line, words, 15.0, BRASS, None, Face::Display));
}

/// A rule: its name over its line of help, and at the end of the line its value, which a click
/// changes.
fn spawn_rule(column: &mut ChildSpawnerCommands<'_>, (name, help, button, value): Row) {
    let node = Node { height: Val::Px(ROW_H), flex_shrink: 0.0, ..row_node(RULE_ROW_GAP) };
    column.spawn((LobbyRuleRow, node)).with_children(|row| {
        let cell = Node {
            flex_grow: 1.0,
            flex_basis: Val::Px(0.0),
            min_width: Val::Px(0.0),
            flex_direction: FlexDirection::Column,
            align_items: AlignItems::FlexStart,
            overflow: Overflow::clip(),
            ..default()
        };
        row.spawn(cell).with_children(|cell| {
            text(cell, name, NAME_FONT, PAPER, None, (LobbyRuleLabel, Face::Strong));
            text(cell, help, HELP_FONT, MUTED, None, ());
        });
        let node = Node {
            width: Val::Px(RULE_VALUE_W),
            height: Val::Px(RULE_VALUE_H),
            flex_shrink: 0.0,
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
            border: UiRect::bottom(Val::Px(1.0)),
            padding: UiRect::horizontal(Val::Px(16.0)),
            ..default()
        };
        row.spawn((Button, button, ThemedButton::Pick, node, BackgroundColor(ROW_BG), BorderColor::all(STEEL_EDGE), FocusPolicy::Block))
            .with_children(|b| {
                pick_label(b, "", RULE_VALUE_FONT, value);
                let place = Node { position_type: PositionType::Absolute, display: Display::None, right: Val::Px(3.0), ..default() };
                b.spawn((
                    RuleArrow,
                    OnlyIn::Flat,
                    place,
                    Text::new("\u{203a}"),
                    TextFont { font_size: FontSize::Px(18.0), ..default() },
                    TextColor(BRASS),
                    Face::Display,
                    FocusPolicy::Pass,
                    Pickable::IGNORE,
                ));
            });
    });
}

/// The arrow at the end of a value: there is another one to choose.
#[derive(Component)]
pub(crate) struct RuleArrow;

/// Whether the value on `button` of the sheet is not the standard one, or is being typed. `None`
/// for a button of another screen.
pub(super) fn stands_out(state: &LobbyState, button: M41LobbyButton) -> Option<bool> {
    let differs = |field| differing_rules(&state.shown_rules()).contains(&field);
    Some(match button {
        M41LobbyButton::Rule(field) => differs(field),
        M41LobbyButton::TransferTaxEdit => state.tax_edit.is_some() || differs(MatchRuleField::TransferTax),
        M41LobbyButton::MapSides => map_sides(state).0 != standard_sides(state),
        M41LobbyButton::Fog => state.reveal_map,
        M41LobbyButton::Spectating => watch_policy(state).is_some_and(|policy| policy != SpectatorPolicy::default()),
        _ => return None,
    })
}

/// A value that is not the standard one is written in brass, and only who sets the rules sees
/// arrows beside them.
pub fn sync_rule_values(
    lobby: Option<Res<LobbyState>>,
    buttons: Query<(&M41LobbyButton, &Children)>,
    mut inks: Query<&mut TextColor, With<M41LobbyText>>,
    mut arrows: Query<&mut Visibility, With<RuleArrow>>,
) {
    let Some(lobby) = lobby.filter(|lobby| lobby.open && lobby.rules_open) else { return };
    for (button, inside) in &buttons {
        let Some(stands_out) = stands_out(&lobby, *button) else { continue };
        for &child in inside {
            if let Ok(mut ink) = inks.get_mut(child) {
                set_color(&mut ink, if stands_out { GOLD } else { BUTTON_TEXT });
            }
        }
    }
    let arrow = if lobby.sets_rules() { Visibility::Inherited } else { Visibility::Hidden };
    for mut shown in &mut arrows {
        shown.set_if_neq(arrow);
    }
}

pub(crate) fn close(state: &mut LobbyState) {
    state.commit_tax_edit();
    state.rules_open = false;
}

/// For the capture of the sheet: a match with a few rules of its own.
pub(crate) fn stage_rules_demo(state: &mut LobbyState) {
    state.rules_open = true;
    let rules = MatchRules { resource_transfer_tax_pct: 20, walk_in_trenches: true, ..MatchRules::lobby_default() };
    state.set_match_rules(MatchRules { victory_mode: VictoryMode::VictoryPoints(1000), ..rules });
}

/// Back to the rules of a retail match.
pub(super) fn reset(state: &mut LobbyState) {
    state.tax_edit = None;
    if !state.set_match_rules(MatchRules::lobby_default()) {
        return;
    }
    set_map_sides(state, standard_sides(state));
    set_watch_policy(state, SpectatorPolicy::default());
    state.reveal_map = false;
    state.status_text = "The match rules are the standard ones again.".into();
}

// ---------------------------------------------------------------------------------------
// Map sides
// ---------------------------------------------------------------------------------------

/// What a new lobby starts with.
pub(super) fn standard_sides(state: &LobbyState) -> MapSides {
    if state.session_view.is_some() { MapSides::Standard } else { MapSides::Random }
}

/// Which end of the map Team 1 starts on, and its name. The server settles a coin toss at once,
/// so a room never shows one.
pub(super) fn map_sides(state: &LobbyState) -> (MapSides, &'static str) {
    if state.lobby.map_sides_randomized {
        (MapSides::Random, "Randomized")
    } else if state.lobby.swap_map_sides {
        (MapSides::Swapped, "Swapped")
    } else {
        (MapSides::Standard, "Standard")
    }
}

pub(super) fn cycle_map_sides(state: &mut LobbyState) {
    if !state.sets_rules() {
        state.status_text = "The host sets the match rules.".into();
        return;
    }
    let next = match map_sides(state).0 {
        MapSides::Standard => MapSides::Swapped,
        MapSides::Swapped if state.session_view.is_none() => MapSides::Random,
        MapSides::Swapped | MapSides::Random => MapSides::Standard,
    };
    set_map_sides(state, next);
    state.status_text = format!("Map Sides: {}.", map_sides(state).1);
}

fn set_map_sides(state: &mut LobbyState, sides: MapSides) {
    if state.session_view.is_some() {
        return session_view::set_map_sides(state, sides);
    }
    if let NetMode::Host(host) = &state.net {
        host.set_map_sides(sides);
        return pull_host_lobby(state);
    }
    // The coin is tossed at the launch.
    let swapped = sides == MapSides::Swapped;
    if state.lobby.swap_map_sides != swapped {
        // The pins of the other end of the map are other starts.
        state.team_start_picks.clear();
    }
    state.lobby.map_sides_randomized = sides == MapSides::Random;
    state.lobby.swap_map_sides = swapped;
}

// ---------------------------------------------------------------------------------------
// Who may watch
// ---------------------------------------------------------------------------------------

fn watch_policy(state: &LobbyState) -> Option<SpectatorPolicy> {
    state.session_view.as_ref().map_or(Some(state.watch_policy), |view| view.watch)
}

/// Who may watch the match, as the sheet says it. In a session it is what its server keeps to;
/// a server on another build may not know the setting, and says nothing of it.
pub(super) fn watch_text(state: &LobbyState) -> &'static str {
    match watch_policy(state) {
        Some(SpectatorPolicy::Delayed2m) => "2m Delay (Default)",
        Some(SpectatorPolicy::Live) => "Live (0s Delay)",
        Some(SpectatorPolicy::Disabled) => "Disabled (Private)",
        None => "Set by the Server",
    }
}

/// The next of the three settings. Before there is a session it is what the next one hosted
/// from here starts with.
pub(super) fn cycle_watch_policy(state: &mut LobbyState) {
    if !state.sets_rules() {
        state.status_text = "The host decides who may watch.".into();
        return;
    }
    let next = match watch_policy(state) {
        Some(SpectatorPolicy::Delayed2m) => SpectatorPolicy::Live,
        Some(SpectatorPolicy::Live) => SpectatorPolicy::Disabled,
        Some(SpectatorPolicy::Disabled) => SpectatorPolicy::Delayed2m,
        None => {
            state.status_text = "This server has not said that it runs your build: it decides itself who may watch.".into();
            return;
        }
    };
    set_watch_policy(state, next);
    state.status_text = match next {
        SpectatorPolicy::Delayed2m => "Spectators see the match two minutes late.",
        SpectatorPolicy::Live => "Spectators see the match as it happens.",
        SpectatorPolicy::Disabled => "Nobody can watch; the match is not on the Watch Live list.",
    }
    .into();
}

fn set_watch_policy(state: &mut LobbyState, policy: SpectatorPolicy) {
    state.watch_policy = policy;
    session_view::offer_watch_policy(state);
}

// ---------------------------------------------------------------------------------------
// In words
// ---------------------------------------------------------------------------------------

/// Who sets the rules, over the sections.
pub(super) fn owner_line(state: &LobbyState) -> &'static str {
    if state.sets_rules() {
        "Click a value to change it. What is not standard is in brass, and is listed in the lobby."
    } else {
        "The host sets the rules of this match. What is not standard is in brass."
    }
}

/// Advanced rules that differ from a standard match.
fn other_changes(rules: &MatchRules) -> usize {
    let standard = MatchRules::default();
    advanced_rules()
        // The number of waves and the tax say nothing by themselves.
        .filter(|field| !matches!(field, MatchRuleField::TransferTax | MatchRuleField::Extra(ExtraRule::WavesToWin)))
        .filter(|field| match_rule_value_text(rules, *field) != match_rule_value_text(&standard, *field))
        .count()
}

/// The rules a recorded match was played by, for its card.
pub(super) fn rules_line(rules: &MatchRules) -> String {
    let victory = match rules.victory_mode {
        VictoryMode::VictoryPoints(n) => format!("{n} victory points"),
        VictoryMode::Annihilation => "Annihilation".into(),
    };
    let resources = if rules.resource_rate == MatchRules::default().resource_rate { "standard" } else { "high" };
    match other_changes(rules) {
        0 => format!("{victory}  \u{b7}  {resources} resources"),
        n => format!("{victory}  \u{b7}  {resources} resources  \u{b7}  {n} special rules"),
    }
}
