//! What the commander or bulletin under the pointer does, at length, beside the grid of the
//! loadout picker: the five abilities with their prices, or the words of the bulletin. It keeps
//! showing the last one until the pointer rests on another.

use super::*;
use crate::gui::{
    CommanderCardHost, CommanderCardParts, CommanderPreview, CommanderPreviewIcon, CommanderPreviewPortrait, CommanderPreviewText,
    commander_preview_of,
};
use crate::ui_button::Interaction;
use crate::ui_theme::{PaperGround, sheet};

const PORTRAIT: f32 = 104.0;
const ICON: f32 = 44.0;
/// In a window lower than this (px) the abilities go without their descriptions.
const ROOMY_H: f32 = 1000.0;

/// The sheet itself.
#[derive(Component)]
pub(crate) struct LoadoutDossier;

/// The half of it that is about commanders, or about bulletins.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DossierPage {
    Commander,
    Bulletin,
}

/// What a bulletin does, and why it may do nothing.
#[derive(Component)]
pub(crate) struct DossierEffect;

/// What only a tall window has room for.
#[derive(Component)]
pub(crate) struct DossierBlurb;

fn words(parent: &mut ChildSpawnerCommands<'_>, size: f32, color: Color, role: CommanderPreviewText, extra: impl Bundle) {
    parent.spawn((
        Text::new(""),
        TextFont { font_size: FontSize::Px(size), ..default() },
        TextColor(color),
        Node::default(),
        FocusPolicy::Pass,
        Pickable::IGNORE,
        CommanderCardHost::Dossier,
        role,
        extra,
    ));
}

fn column(gap: f32) -> Node {
    Node { flex_direction: FlexDirection::Column, row_gap: Val::Px(gap), flex_grow: 1.0, flex_basis: Val::Px(0.0), min_width: Val::Px(0.0), ..default() }
}

fn picture(parent: &mut ChildSpawnerCommands<'_>, height: f32, marker: impl Bundle) {
    let node = Node { border: UiRect::all(Val::Px(1.0)), flex_shrink: 0.0, ..default() };
    let flat = (BackgroundColor(Color::NONE), BorderColor::all(Color::NONE), FocusPolicy::Pass);
    parent.spawn((Skin::Frame, node, flat)).with_children(|frame| spawn_picture(frame, (marker, CommanderCardHost::Dossier), height));
}

pub(super) fn spawn_dossier(body: &mut ChildSpawnerCommands<'_>) {
    let node = Node {
        width: Val::Percent(26.0),
        min_width: Val::Px(340.0),
        flex_shrink: 0.0,
        height: Val::Percent(100.0),
        overflow: Overflow::clip(),
        ..default()
    };
    // The room at the edge is inside the paper, which only fills what the padding leaves.
    let page = Node { padding: UiRect::all(Val::Px(18.0)), height: Val::Percent(100.0), ..column(14.0) };
    // Paper in every theme but the steel one, in a window that is dark in all of them.
    sheet(body, Skin::Dossier, node, (ThemeRoot, PaperGround, LoadoutDossier, FocusPolicy::Pass), |sheet| {
        sheet.spawn((page, FocusPolicy::Pass)).with_children(spawn_page);
    });
}

fn spawn_page(page: &mut ChildSpawnerCommands<'_>) {
    page.spawn(Node { flex_shrink: 0.0, ..row_node(14.0) }).with_children(|head| {
        picture(head, PORTRAIT, CommanderPreviewPortrait);
        head.spawn(column(4.0)).with_children(|titles| {
            words(titles, 26.0, PAPER, CommanderPreviewText::Title, ());
            words(titles, 14.0, MUTED, CommanderPreviewText::Subtitle, ());
        });
    });
    crate::ui_theme::hairline(page);
    page.spawn((DossierPage::Commander, Node { flex_shrink: 0.0, ..column(14.0) })).with_children(|list| (0..5).for_each(|i| spawn_ability(list, i)));
    page.spawn((DossierPage::Bulletin, Node { display: Display::None, ..column(10.0) })).with_children(|about| {
        about.spawn((
            DossierEffect,
            Text::new(""),
            TextFont { font_size: FontSize::Px(18.0), ..default() },
            TextColor(PAPER),
            BodyText,
            Node { width: Val::Percent(100.0), ..default() },
            FocusPolicy::Pass,
            Pickable::IGNORE,
        ));
    });
}

fn spawn_ability(list: &mut ChildSpawnerCommands<'_>, i: usize) {
    list.spawn(Node { align_items: AlignItems::FlexStart, flex_shrink: 0.0, ..row_node(12.0) }).with_children(|row| {
        picture(row, ICON, CommanderPreviewIcon(i));
        row.spawn(column(1.0)).with_children(|lines| {
            words(lines, 17.0, PAPER, CommanderPreviewText::Name(i), Face::Strong);
            words(lines, 13.0, MUTED, CommanderPreviewText::Terms(i), ());
            words(lines, 14.0, PAPER, CommanderPreviewText::Blurb(i), DossierBlurb);
        });
        // The points stand under each other.
        row.spawn(Node { width: Val::Px(48.0), flex_shrink: 0.0, justify_content: JustifyContent::FlexEnd, ..default() })
            .with_children(|cell| words(cell, 20.0, GO_EDGE, CommanderPreviewText::Cp(i), Face::Display));
    });
}

/// What `button` of the picker holds.
fn entry_of(state: &LobbyState, button: LobbyButton) -> Option<LoadoutEntry> {
    match button {
        LobbyButton::LoadoutCard(index) => card_entry(state, index),
        LobbyButton::EquippedSlot(which) => loadout_slots::slot_entry(state, which),
        _ => None,
    }
}

/// The line under the name of a bulletin: where it is, or what a click does.
fn bulletin_line(state: &LobbyState, button: LobbyButton) -> String {
    let what = match button {
        LobbyButton::EquippedSlot(which) => format!("Slot {} of your loadout. Click to change it", which % 3 + 1),
        LobbyButton::LoadoutCard(index) => match card_slot_number(state, index) {
            Some(slot) => format!("Equipped in slot {slot}. Click to remove it"),
            None if card_entry(state, index).is_some_and(|entry| entry.is_playable()) => "Click to equip".to_string(),
            None => "Unavailable".to_string(),
        },
        _ => String::new(),
    };
    format!("Intel Bulletin  |  {what}")
}

/// What the dossier shows now: the name, the line under it, and what of the rest there is.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct DossierView {
    army: Faction,
    tab: u8,
    button: LobbyButton,
    entry: Option<LoadoutEntry>,
    line: String,
}

impl DossierView {
    fn of(state: &LobbyState, button: LobbyButton) -> Self {
        let entry = entry_of(state, button);
        let line = match entry {
            Some(LoadoutEntry::Commander(_)) => commander_card::commander_of_button(state, button).map(|(_, line)| line).unwrap_or_default(),
            Some(LoadoutEntry::RetailBulletin(..)) => bulletin_line(state, button),
            None if matches!(button, LobbyButton::EquippedSlot(0..3)) => "Click a commander to put them here".to_string(),
            None => "Click a bulletin to put it here".to_string(),
        };
        Self { army: local_faction(state), tab: state.loadout_tab, button, entry, line }
    }
}

/// Fill the dossier with what the pointer rests on, else with the last such, and with the slot
/// the next card goes into when a list is opened.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub(crate) fn sync_loadout_dossier(
    lobby: Res<LobbyState>,
    sim: Option<Res<crate::SimResource>>,
    icons: Option<Res<UiIconBank>>,
    windows: Query<&Window, With<bevy::window::PrimaryWindow>>,
    ui_scale: Option<Res<UiScale>>,
    pointed: Query<(&Interaction, &LobbyButton)>,
    mut pages: Query<(&DossierPage, &mut Node), Without<DossierBlurb>>,
    mut blurbs: Query<&mut Node, With<DossierBlurb>>,
    mut effect: Query<&mut Text, (With<DossierEffect>, Without<CommanderPreviewText>)>,
    mut parts: CommanderCardParts,
    mut shown: Local<Option<DossierView>>,
) {
    if !lobby.loadout_open || pages.is_empty() {
        *shown = None;
        return;
    }
    let height = windows.iter().next().map_or(f32::MAX, Window::height) / ui_scale.map_or(1.0, |scale| scale.0).max(0.01);
    for mut node in &mut blurbs {
        set_display(&mut node, height >= ROOMY_H);
    }
    let quiet = lobby.loadout_context.is_some() || loadout_drag::drag_open(&lobby);
    let told = |button: LobbyButton| matches!(button, LobbyButton::EquippedSlot(_)) || entry_of(&lobby, button).is_some();
    let under = pointed.iter().find(|(pointer, button)| **pointer != Interaction::None && !quiet && told(**button));
    let last = shown.as_ref().filter(|last| last.army == local_faction(&lobby) && last.tab == lobby.loadout_tab);
    let button = under.map(|(_, button)| *button).or(last.map(|last| last.button)).unwrap_or(LobbyButton::EquippedSlot(lobby.loadout_focus));
    let view = DossierView::of(&lobby, button);
    if shown.as_ref() == Some(&view) {
        return;
    }
    let preview = match view.entry {
        Some(LoadoutEntry::Commander(row)) => commander_preview_of(sim.as_deref().map(|sim| &sim.world.stats), row),
        Some(LoadoutEntry::RetailBulletin(row, _)) => CommanderPreview { name: roster_text(row.name), portrait: row.icon, abilities: Vec::new() },
        None => CommanderPreview { name: "Empty slot".into(), portrait: "", abilities: Vec::new() },
    };
    let none = UiIconBank::default();
    parts.fill(CommanderCardHost::Dossier, &preview, &view.line, icons.as_deref().unwrap_or(&none));
    let of_commander = matches!(view.entry, Some(LoadoutEntry::Commander(_)));
    for (page, mut node) in &mut pages {
        set_display(&mut node, (*page == DossierPage::Commander) == of_commander);
    }
    let words = view.entry.filter(|_| !of_commander).map(entry_summary).unwrap_or_default();
    for mut text in &mut effect {
        widgets::set_text(&mut text, words.clone());
    }
    *shown = Some(view);
}

/// What an entry does: the words of a bulletin, and why they may not hold here.
pub(super) fn entry_summary(entry: LoadoutEntry) -> String {
    match entry {
        LoadoutEntry::Commander(row) => commander_detail(row),
        LoadoutEntry::RetailBulletin(row, support) => {
            let effect = roster_text(row.effect);
            match support.lock_reason().or_else(|| support.inert_reason().map(String::from)) {
                Some(why) => format!("{effect}\n{why}"),
                None => effect,
            }
        }
    }
}

#[cfg(test)]
#[path = "loadout_dossier_tests.rs"]
pub(crate) mod tests;
