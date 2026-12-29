//! The Match Rules sheet: every rule of the match, the few everybody sets over the many nobody
//! has to touch, and the line in the lobby that sums them up.
//!
//! The rules are [`poz2_sim::MatchRules`], plus the three of the lobby itself: the side of the map
//! Team 1 starts on, who may watch a server's match, and an offline match with the fog lifted. Only who hosts may change them
//! ([`LobbyState::sets_rules`]); everybody else reads them here.

use poz2_net::{MapSides, SpectatorPolicy};
use poz2_sim::{MatchRules, VictoryMode};

use super::*;
use crate::coop_hud::ExtraRule;

/// Parts of the summary line: points, resources, starts, fog, and how many more rules differ.
pub(super) const SUMMARY_PARTS: usize = 5;
const SHEET_W: f32 = 900.0;
const WATCH_LABEL: &str = "Live Spectating (Watch Live)";

/// The rules a host is likely to change.
pub const STANDARD_RULES: [MatchRuleField; 3] =
    [MatchRuleField::VictoryMode, MatchRuleField::Resources, MatchRuleField::StartPositions];

/// Every other rule of [`MatchRuleField::ALL`], in its order.
pub fn advanced_rules() -> impl Iterator<Item = MatchRuleField> {
    MatchRuleField::ALL.into_iter().filter(|field| !STANDARD_RULES.contains(field))
}

pub(super) fn spawn_rules_sheet(root: &mut ChildBuilder<'_>) {
    root.spawn((
        LobbyOverlayLayer::RulesSheet,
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
    .with_children(|scrim| {
        scrim
            .spawn((
                LobbyRulesPanel,
                Node {
                    width: Val::Px(SHEET_W),
                    max_width: Val::Percent(96.0),
                    flex_direction: FlexDirection::Column,
                    padding: UiRect::all(Val::Px(20.0)),
                    row_gap: Val::Px(12.0),
                    ..default()
                },
                Chrome::Plate(Plate::RivetedFrame),
                BackgroundColor(PANEL_BG),
                BorderColor(STEEL_EDGE),
            ))
            .with_children(|sheet| {
                label(sheet, "MATCH RULES", 24.0, MILITARY_BRASS);
                plain_text(sheet, "", 12.0, MUTED, LobbyTextRole::RulesOwner);
                sheet
                    .spawn(Node { align_items: AlignItems::FlexStart, ..row_node(28.0) })
                    .with_children(|columns| {
                        section(columns, STANDARD_HEADING, |rules| {
                            for field in STANDARD_RULES {
                                rule(rules, field.label(), M41LobbyButton::Rule(field), M41LobbyText::RuleValue(field));
                            }
                            rule(rules, "Map Sides", M41LobbyButton::MapSides, M41LobbyText::MapSides);
                        });
                        section(columns, ADVANCED_RULES_HEADING, |rules| {
                            rule(rules, WATCH_LABEL, M41LobbyButton::Spectating, M41LobbyText::Spectating);
                            rule(rules, "Fog of War (offline)", M41LobbyButton::Fog, M41LobbyText::Fog);
                            for field in advanced_rules() {
                                rule(rules, field.label(), M41LobbyButton::Rule(field), M41LobbyText::RuleValue(field));
                                // The tax can be typed too, right under its selector.
                                if field == MatchRuleField::TransferTax {
                                    rule(rules, CUSTOM_TAX_LABEL, M41LobbyButton::TransferTaxEdit, M41LobbyText::TransferTaxEdit);
                                }
                            }
                            label(rules, QOL_RULE_NOTE, 11.0, MUTED);
                        });
                    });
                sheet
                    .spawn(Node { justify_content: JustifyContent::SpaceBetween, ..row_node(10.0) })
                    .with_children(|foot| {
                        spawn_button(foot, LobbyButton::ResetRules, "Reset to Defaults", None, Val::Px(200.0), 40.0, 14.0, ROW_BG, STEEL_EDGE);
                        foot.spawn(Node { flex_grow: 1.0, ..default() });
                        spawn_button(foot, LobbyButton::CloseRules, "DONE", None, Val::Px(200.0), 40.0, 16.0, GO, GO_EDGE);
                    });
            });
    });
}

fn section(columns: &mut ChildBuilder<'_>, heading: &str, body: impl FnOnce(&mut ChildBuilder<'_>)) {
    columns
        .spawn(Node {
            flex_grow: 1.0,
            flex_basis: Val::Px(0.0),
            min_width: Val::Px(0.0),
            flex_direction: FlexDirection::Column,
            row_gap: Val::Px(RULE_ROW_SPACING),
            ..default()
        })
        .with_children(|rules| {
            label(rules, heading, 14.0, BRASS);
            body(rules);
        });
}

fn rule(rules: &mut ChildBuilder<'_>, name: &str, button: M41LobbyButton, value: M41LobbyText) {
    spawn_rule_row(rules, name, |row| {
        spawn_m41_button(row, button, Some(value), "", Val::Px(RULE_VALUE_W), RULE_VALUE_H, RULE_VALUE_FONT);
    });
}

pub(super) fn close(state: &mut LobbyState) {
    state.commit_tax_edit();
    state.rules_open = false;
}

/// Back to the rules of a retail match.
pub(super) fn reset(state: &mut LobbyState) {
    state.tax_edit = None;
    if !state.set_match_rules(MatchRules::lobby_default()) {
        return;
    }
    let sides = if state.session_view.is_some() { MapSides::Standard } else { MapSides::Random };
    set_map_sides(state, sides);
    set_watch_policy(state, SpectatorPolicy::default());
    state.reveal_map = false;
    state.status_text = "The match rules are the standard ones again.".into();
}

// ---------------------------------------------------------------------------------------
// Map sides
// ---------------------------------------------------------------------------------------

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

/// Who may watch the match, as the sheet says it. In a session it is what its server keeps to;
/// a server on another build may not know the setting, and says nothing of it.
pub(super) fn watch_text(state: &LobbyState) -> &'static str {
    let policy = match &state.session_view {
        Some(view) => view.watch,
        None => Some(state.watch_policy),
    };
    match policy {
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
    let now = match &state.session_view {
        Some(view) => view.watch,
        None => Some(state.watch_policy),
    };
    let next = match now {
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
// The summary
// ---------------------------------------------------------------------------------------

/// Who sets the rules, over the sections.
pub(super) fn owner_line(state: &LobbyState) -> &'static str {
    if state.sets_rules() {
        "Click a value to change it. Rules that differ from a standard match are gold in the lobby."
    } else {
        "The host sets the rules of this match; they are here to read."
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

/// The parts of `VP 500 \u{b7} Standard Res \u{b7} Standard Start \u{b7} Fog ON \u{b7} +2`, and whether each
/// differs from a standard match.
pub(super) fn summary(state: &LobbyState) -> Vec<(String, bool)> {
    let (rules, standard) = (state.shown_rules(), MatchRules::lobby_default());
    let points = match rules.victory_mode {
        VictoryMode::VictoryPoints(n) => format!("VP {n}"),
        VictoryMode::Annihilation => "Annihilation".into(),
    };
    let resources = if rules.resource_rate == standard.resource_rate { "Standard Res" } else { "High Res" };
    let start = match match_rule_value_text(&rules, MatchRuleField::StartPositions).as_str() {
        picked if rules.team_start_pick => picked.to_string(),
        order => format!("{order} Start"),
    };
    let moved = (rules.team_start_pick, rules.starting_positions) != (standard.team_start_pick, standard.starting_positions);
    let fog = if state.reveal_map && state.m41_button_shown(M41LobbyButton::Fog) { ("Fog OFF", true) } else { ("Fog ON", false) };
    let mut parts = vec![
        (points, rules.victory_mode != standard.victory_mode),
        (resources.to_string(), rules.resource_rate != standard.resource_rate),
        (start, moved),
        (fog.0.to_string(), fog.1),
    ];
    let more = other_changes(&rules);
    if more > 0 {
        parts.push((format!("+{more}"), true));
    }
    parts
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

pub(super) fn summary_part(state: &LobbyState, n: usize) -> (String, Color) {
    let parts = summary(state);
    let Some((part, changed)) = parts.get(n) else { return (String::new(), MUTED) };
    let gap = if n + 1 < parts.len() { "  \u{b7}  " } else { "" };
    (format!("{part}{gap}"), if *changed { GOLD } else { PAPER })
}
