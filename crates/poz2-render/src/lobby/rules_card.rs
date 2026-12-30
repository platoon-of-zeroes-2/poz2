//! The Match Rules card under the map preview: whether the match is a standard one, and if not,
//! every setting that differs, so that a guest need not open the sheet
//! ([`super::match_rules_sheet`]) to know what is played.
//!
//! [`differing_rules`] and [`lobby_changes`] take the rules, the lobby and the tuning patch apart
//! field by field without `..`: a field added to one of them does not compile until somebody
//! decides here whether players are told of it.

use poz2_net::{SpectatorPolicy, TuningMods};
use poz2_sim::MatchRules;
use poz2_sim::coop_waves::CoopSurvival;
use poz2_vfs::{ModKind, ModTuningPatch};

use super::hints::Hint;
use super::match_rules_sheet::{WATCH_LABEL, map_sides, standard_sides, watch_text};
use super::widgets::{set_color, set_text};
use super::*;
use crate::coop_hud::ExtraRule;
use crate::ui_button::Interaction;
use crate::mod_manager::plain;

/// Lines of changed rules the card has room for in a small window, and the most in a large one.
pub(super) const FEWEST_LINES: usize = 4;
pub(super) const MOST_LINES: usize = 12;
pub(super) const LINE_H: f32 = 16.0;
const LINE_FONT: f32 = 12.0;
const PAD_X: f32 = 10.0;
const PAD_Y: f32 = 3.0;
const BORDER: f32 = 1.0;
const TITLE: &str = "Match Rules:";
const REST: &str = "All other rules default";
/// Between a rule's name and its value.
const GAP: f32 = 6.0;

/// A setting that is not what a new lobby starts with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Change {
    pub name: String,
    pub value: String,
}

impl Change {
    fn new(name: impl Into<String>, value: impl Into<String>) -> Self {
        Self { name: name.into(), value: value.into() }
    }
}

// ---------------------------------------------------------------------------------------
// What differs
// ---------------------------------------------------------------------------------------

/// The rows of the Match Rules sheet whose value is not [`MatchRules::lobby_default`]'s.
fn differing_rules(rules: &MatchRules) -> Vec<MatchRuleField> {
    let standard = MatchRules::lobby_default();
    let MatchRules {
        victory_mode,
        resource_rate,
        starting_positions,
        allow_resource_transfer,
        resource_transfer_tax_pct,
        allow_unit_transfer,
        team_start_pick,
        team_start_assignments,
        allow_orders_while_paused,
        walk_in_trenches,
        qol_helpers_allowed,
        sandbox_mode,
        coop_survival,
    } = rules;
    // Starts that were picked outrank the order of the seats.
    let picked = *team_start_pick || !team_start_assignments.is_empty();
    let moved = picked != standard.is_team_pick() || !picked && *starting_positions != standard.starting_positions;
    // Its difficulty is the value of the wave defense's own row.
    let waves = coop_survival.is_some_and(|CoopSurvival { difficulty: _, victory_wave }| {
        victory_wave != CoopSurvival::default().victory_wave
    });
    [
        (MatchRuleField::VictoryMode, *victory_mode != standard.victory_mode),
        (MatchRuleField::Extra(ExtraRule::CoopWaves), *coop_survival != standard.coop_survival),
        (MatchRuleField::Extra(ExtraRule::WavesToWin), waves),
        (MatchRuleField::Extra(ExtraRule::Sandbox), *sandbox_mode != standard.sandbox_mode),
        (MatchRuleField::Resources, *resource_rate != standard.resource_rate),
        (MatchRuleField::StartPositions, moved),
        (MatchRuleField::ResourceTransfers, *allow_resource_transfer != standard.allow_resource_transfer),
        (MatchRuleField::TransferTax, *resource_transfer_tax_pct != standard.resource_transfer_tax_pct),
        (MatchRuleField::UnitTransfers, *allow_unit_transfer != standard.allow_unit_transfer),
        (MatchRuleField::OrdersWhilePaused, *allow_orders_while_paused != standard.allow_orders_while_paused),
        (MatchRuleField::WalkInTrenches, *walk_in_trenches != standard.walk_in_trenches),
        (MatchRuleField::QolHelpers, *qol_helpers_allowed != standard.qol_helpers_allowed),
    ]
    .into_iter()
    .filter_map(|(field, differs)| differs.then_some(field))
    .collect()
}

/// What the mods' tuning changes for the whole match.
fn tuning_changes(patch: &ModTuningPatch) -> Vec<Change> {
    let ModTuningPatch {
        // Single units: the line of the mods stands for them.
        units: _,
        manpower_income_mult,
        fuel_income_mult,
        munitions_income_mult,
        popcap_override,
        vp_start_override,
        damage_mult,
    } = patch;
    // A LAN host's numbers may be anything.
    let times = |v: &f64| (*v != 1.0).then(|| plain(&format!("{v}x"), 24));
    [
        ("Population Cap", popcap_override.map(|v| plain(&v.to_string(), 24))),
        ("Starting Victory Points", vp_start_override.map(|v| plain(&v.to_string(), 24))),
        ("Manpower Income", manpower_income_mult.as_ref().and_then(times)),
        ("Fuel Income", fuel_income_mult.as_ref().and_then(times)),
        ("Munitions Income", munitions_income_mult.as_ref().and_then(times)),
        ("Damage", damage_mult.as_ref().and_then(times)),
    ]
    .into_iter()
    .filter_map(|(name, value)| Some(Change::new(name, value?)))
    .collect()
}

/// The enabled tuning, game mode and mixed mods of the lobby's own list: what they do reaches the
/// match. Maps and looks change no rule.
fn own_mods(state: &LobbyState) -> impl Iterator<Item = &poz2_vfs::ModRecord> {
    let plays = |kind| match kind {
        ModKind::TuningPack | ModKind::WinCondition | ModKind::Mixed => true,
        ModKind::MapPack | ModKind::AssetOverride => false,
    };
    let own = !state.hosted_elsewhere();
    state.mod_registry.enabled().filter(move |record| own && (record.tuning.is_some() || plays(record.manifest.mod_type)))
}

/// What this lobby's guests are told of those mods.
pub(crate) fn announced_tuning(state: &LobbyState) -> TuningMods {
    let name = |record: &poz2_vfs::ModRecord| format!("{} {}", plain(&record.manifest.name, 48), record.manifest.version);
    let tunes = own_mods(state).any(|record| record.tuning.is_some());
    let patch = if tunes { state.mod_registry.merged_tuning_patch() } else { ModTuningPatch::default() };
    TuningMods::new(own_mods(state).map(name), patch)
}

/// Skill and generals of the computers in `slots`, when not every one is the standard AI.
fn ai_changes(state: &LobbyState, slots: &[LobbySlot]) -> Vec<Change> {
    let mut levels: BTreeMap<u8, usize> = BTreeMap::new();
    let (mut generals, mut models) = (Vec::new(), Vec::new());
    for (i, seat) in slots.iter().enumerate() {
        match &seat.controller {
            SlotController::TacticalAi => {
                *levels.entry(state.seat_ai_level_shown(seat)).or_default() += 1;
                let known = |id: &str| id == RANDOM_GENERAL_ID || state.archetype_catalog.iter().any(|a| a.id == id);
                if state.seat_general_id(seat).is_some_and(known) {
                    generals.push(archetype_label(state, i as u8));
                }
            }
            SlotController::LlmAi { model } => models.push(plain(model, 40)),
            SlotController::Human { .. } | SlotController::Empty => {}
        }
    }
    let mut out = Vec::new();
    if levels.keys().any(|level| *level != AiLevel::DEFAULT) {
        let one = levels.len() == 1;
        let name = |(level, seats): (&u8, &usize)| {
            let skill = format!("Lvl {level} ({})", ai_level_tier(*level));
            if one { skill } else { format!("{seats} x {skill}") }
        };
        out.push(Change::new("AI Skill", levels.iter().map(name).collect::<Vec<_>>().join(", ")));
    }
    if !generals.is_empty() {
        out.push(Change::new("AI Generals", generals.join(", ")));
    }
    if !models.is_empty() {
        out.push(Change::new("LLM Commanders", models.join(", ")));
    }
    out
}

/// Everything about the match in this lobby that is not standard, the most telling first.
pub(super) fn lobby_changes(state: &LobbyState) -> Vec<Change> {
    let MatchLobbyConfig {
        slots,
        active_mods,
        tuning_mods,
        // `shown_rules` has them, whoever hosts.
        rules: _,
        // `map_sides` reads these two.
        map_sides_randomized: _,
        swap_map_sides: _,
        // `active_mods` and `non_standard_stats_note` speak for the hashes.
        mod_set_hash: _,
        stats_hash: _,
        // Which match it is and how far it has come, not how it is played.
        match_id: _,
        map_path: _,
        seed: _,
        started: _,
        host_release: _,
        start_picks: _,
        launch_countdown_ms: _,
    } = &state.lobby;
    let rules = state.shown_rules();
    let mut out: Vec<Change> = differing_rules(&rules)
        .into_iter()
        .map(|field| Change::new(field.label(), match_rule_value_text(&rules, field)))
        .collect();
    if state.reveal_map && state.m41_button_shown(M41LobbyButton::Fog) {
        out.push(Change::new("Fog of War", "Off (map revealed)"));
    }
    // A LAN guest's match is played with the host's mods, not with the guest's own.
    let theirs = matches!(state.net, NetMode::Client { .. }).then_some(tuning_mods);
    if let Some(patch) = theirs.and_then(|mods| mods.patch.as_ref()) {
        out.extend(tuning_changes(patch));
    } else if own_mods(state).any(|record| record.tuning.is_some()) {
        out.extend(tuning_changes(&state.mod_registry.merged_tuning_patch()));
    }
    // The matches of a server are played without this player's packs.
    let packs = if state.session_view.is_some() { &[] } else { active_mods.as_slice() };
    let mods: Vec<String> = packs
        .iter()
        .map(|label| plain(label, 60))
        .chain(theirs.iter().flat_map(|mods| &mods.names).take(16).map(|name| plain(name, 64)))
        .chain(own_mods(state).map(|record| plain(&record.manifest.name, 48)))
        .collect();
    if !mods.is_empty() {
        out.push(Change::new("Active Mods", mods.join(", ")));
    }
    if state.non_standard_stats_note().is_some() {
        out.push(Change::new("Unit Stats", "Not the retail ones"));
    }
    out.extend(ai_changes(state, slots));
    // Both sides of the map are open to a server's room from the start, so swapped ones are no
    // rule that was changed: `sides_note` has them, and whose doing it was.
    let (sides, name) = map_sides(state);
    if state.session_view.is_none() && sides != standard_sides(state) {
        out.push(Change::new("Map Sides", name));
    }
    let watching = match &state.session_view {
        Some(view) => view.watch,
        None => state.sets_rules().then_some(state.watch_policy),
    };
    if watching.is_some_and(|policy| policy != SpectatorPolicy::default()) {
        out.push(Change::new(WATCH_LABEL, watch_text(state)));
    }
    out
}

fn sides_note(state: &LobbyState) -> &'static str {
    let Some(session) = state.session_view.as_ref().map(|view| &view.session).filter(|session| session.sides_swapped) else {
        return "";
    };
    if session.is_automatch {
        "\n\nMap sides are swapped, by the server."
    } else if session.sides_randomized {
        "\n\nMap sides are swapped, by the server's coin."
    } else if session.server_build.is_empty() {
        // It does not tell the two apart.
        "\n\nMap sides are swapped, by the host or by the server's coin."
    } else {
        "\n\nMap sides are swapped, by the host."
    }
}

/// `Match Rules: Standard (All Default)`, or how many differ.
pub(super) fn title(changes: usize) -> String {
    match changes {
        0 => format!("{TITLE} Standard (All Default)"),
        1 => format!("{TITLE} 1 changed"),
        n => format!("{TITLE} {n} changed"),
    }
}

/// The lines under the title: every change, or the first ones and how many more there are when
/// there is `room` for no more, and what holds for the rest.
pub(super) fn lines(changes: &[Change], room: usize) -> Vec<Change> {
    if changes.is_empty() {
        return Vec::new();
    }
    let mut out = changes.to_vec();
    if changes.len() > room {
        out.truncate(room - 1);
        out.push(Change::new(format!("+{} more", changes.len() - out.len()), ""));
    }
    out.push(Change::new(REST, ""));
    out
}

/// The whole list, for the pointer.
fn hint(state: &LobbyState, changes: &[Change]) -> Hint {
    let body = if changes.is_empty() {
        "Every rule is what a new lobby starts with.".to_string()
    } else {
        let list: Vec<String> = changes.iter().map(|c| format!("{}: {}", c.name, c.value)).collect();
        format!("{}\n\n{REST}.", list.join("\n"))
    };
    Hint::new("MATCH RULES", body + sides_note(state))
}

// ---------------------------------------------------------------------------------------
// The card
// ---------------------------------------------------------------------------------------

/// The card, and how many lines it shows under its title.
#[derive(Component, Default)]
pub struct RulesCard {
    lines: usize,
}

impl RulesCard {
    /// What the lines add to the height of a card without any; the map gives way to them.
    pub(super) fn list_height(&self) -> f32 {
        self.lines as f32 * LINE_H
    }
}

#[derive(Component, Clone, Copy, PartialEq, Eq, Debug)]
pub enum RulesCardText {
    Title,
    /// The rule on this line, or a remark.
    Name(usize),
    Value(usize),
}

/// The line itself, gone while the card does not need it.
#[derive(Component)]
pub struct RulesCardLine(usize);

pub(super) fn spawn_rules_card(col: &mut ChildSpawnerCommands<'_>) {
    col.spawn((
        RulesCard::default(),
        Hint::default(),
        Interaction::default(),
        Node {
            width: Val::Percent(100.0),
            flex_shrink: 0.0,
            flex_direction: FlexDirection::Column,
            padding: UiRect::axes(Val::Px(PAD_X), Val::Px(PAD_Y)),
            border: UiRect::all(Val::Px(BORDER)),
            ..default()
        },
        SteelBox::plain(),
        BackgroundColor(crate::gui::OPTIONS_SLATE),
        BorderColor::all(STEEL_EDGE),
        FocusPolicy::Pass,
    ))
    .with_children(|card| {
        // A pixel under the button: a box is rounded in place and size, and may end one lower.
        card.spawn(Node { flex_shrink: 0.0, margin: UiRect::bottom(Val::Px(1.0)), ..row_node(8.0) }).with_children(|head| {
            let room = Node { flex_grow: 1.0, flex_basis: Val::Px(0.0), min_width: Val::Px(0.0), ..default() };
            head.spawn(room).with_children(|cell| card_text(cell, RulesCardText::Title, 15.0, LineBreak::WordBoundary));
            let rules = (LobbyButton::OpenRules, ThemedButton::Tool);
            spawn_button_at(head, rules, "RULES\u{2026}", None, Val::Px(88.0), 28.0, 16.0, ROW_BG, BRASS, JustifyContent::FlexEnd);
        });
        for n in 0..=MOST_LINES {
            let line = Node { height: Val::Px(LINE_H), flex_shrink: 0.0, display: Display::None, overflow: Overflow::clip(), ..row_node(GAP) };
            card.spawn((RulesCardLine(n), line)).with_children(|line| {
                card_text(line, RulesCardText::Name(n), LINE_FONT, LineBreak::NoWrap);
                card_text(line, RulesCardText::Value(n), LINE_FONT, LineBreak::NoWrap);
            });
        }
    });
}

fn card_text(parent: &mut ChildSpawnerCommands<'_>, role: RulesCardText, size: f32, wrap: LineBreak) {
    parent.spawn((
        Text::new(""),
        TextFont { font_size: FontSize::Px(size), ..default() },
        TextColor(PAPER),
        TextLayout::linebreak(wrap),
        role,
        FocusPolicy::Pass,
        Pickable::IGNORE,
    ));
}

/// `text` cut to `room` pixels.
fn fit(text: &str, room: f32) -> String {
    let width = label_width_px(text, LINE_FONT);
    if width <= room {
        return text.to_string();
    }
    let mut chars = (text.chars().count() as f32 * room / width) as usize;
    loop {
        let cut = ellipsize_chars(text, chars);
        if chars == 0 || label_width_px(&cut, LINE_FONT) <= room {
            return cut;
        }
        chars -= 1;
    }
}

/// Write the rules of the lobby's match onto the card.
pub fn sync_rules_card(
    lobby: Res<LobbyState>,
    windows: Query<&Window, With<bevy::window::PrimaryWindow>>,
    ui_scale: Option<Res<UiScale>>,
    theme: Option<Res<UiTheme>>,
    mut cards: Query<(&mut RulesCard, &mut Hint, &ComputedNode, &mut BorderColor, &mut Node)>,
    mut rows: Query<(&RulesCardLine, &mut Node), Without<RulesCard>>,
    mut texts: Query<(&RulesCardText, &mut Text, &mut TextColor)>,
) {
    let Ok((mut card, mut tip, node, mut edge, mut layout)) = cards.single_mut() else { return };
    if !lobby.open {
        return;
    }
    // Without a box round it the card begins where the map over it does.
    let pad = if riveted(theme.as_deref()) { PAD_X } else { 0.0 };
    let padding = UiRect::axes(Val::Px(pad), Val::Px(PAD_Y));
    if layout.padding != padding {
        layout.padding = padding;
    }
    let changes = lobby_changes(&lobby);
    let size = windows.iter().next().map_or(Vec2::ZERO, Window::size) / ui_scale.map_or(1.0, |scale| scale.0).max(0.01);
    let room = match_pane::rule_lines(lobby_sidebar_width(size.x), size.y, lobby.session_view.is_some());
    let shown = lines(&changes, room);
    if card.lines != shown.len() {
        card.lines = shown.len();
    }
    tip.set_if_neq(hint(&lobby, &changes));
    edge.set_if_neq(BorderColor::all(if changes.is_empty() { STEEL_EDGE } else { BRASS_DIM }));
    let inner = node.size().x * node.inverse_scale_factor() - 2.0 * (pad + BORDER);
    for (row, mut node) in &mut rows {
        set_display(&mut node, row.0 < shown.len());
    }
    for (role, mut text, mut color) in &mut texts {
        let (want, tint) = match *role {
            RulesCardText::Title => (title(changes.len()), if changes.is_empty() { PAPER } else { GOLD }),
            RulesCardText::Name(n) => match shown.get(n) {
                Some(line) if line.value.is_empty() => (line.name.clone(), MUTED),
                Some(line) => (format!("{}:", line.name), PAPER),
                None => (String::new(), PAPER),
            },
            RulesCardText::Value(n) => match shown.get(n) {
                Some(line) => {
                    let name = label_width_px(&line.name, LINE_FONT) + LINE_FONT;
                    (fit(&sanitize_display_name(&line.value), inner - name - GAP), GOLD)
                }
                None => (String::new(), GOLD),
            },
        };
        set_text(&mut text, want);
        set_color(&mut color, tint);
    }
}

#[cfg(test)]
#[path = "rules_card_tests.rs"]
pub(super) mod tests;
