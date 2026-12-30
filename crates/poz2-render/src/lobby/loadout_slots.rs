//! The active loadout along the top of the picker: three commander and three bulletin slots that
//! look like the tiles on a seat, what empties one of them, and the flat frame and scroll rail
//! of the window round it all. [`super::loadout_drag`] carries cards between them.

use crate::ui_button::{Button, Interaction};
use super::*;
use bevy::ui::RelativeCursorPosition;

/// The dark over the whole screen: no line of the main menu is read beside the window.
pub(super) const SCRIM: Color = Color::srgba(0.02, 0.02, 0.025, 0.95);
/// Room between the window and the edges of the screen, the same on every side.
const OUTER: f32 = 32.0;
/// Room between the window's border and what is in it.
const INNER: f32 = 24.0;
const HAIRLINE: Color = Color::srgba(0.93, 0.90, 0.82, 0.16);

/// Height of a slot: a portrait in its bezel, or a slot number over four lines of a name.
const SLOT_H: f32 = 86.0;
const PORTRAIT: f32 = 60.0;
const ICON: f32 = 48.0;
/// An army's badge in the bar over them.
const BADGE: f32 = 40.0;

/// Width of the rail beside the cards. The room is kept while the rail is hidden, so the cards
/// never move because of it.
const RAIL_W: f32 = 40.0;
/// How fast the list follows the wheel: nine tenths of the way in an eighth of a second.
const GLIDE: f32 = 18.0;

/// What the open picker remembers between frames.
#[derive(Default)]
pub(crate) struct LoadoutPicker {
    pub(super) grab: Option<loadout_drag::Grab>,
    pub(super) last_click: Option<loadout_drag::CardClick>,
    /// The focused slot was clicked, so the next bulletin goes there even past an empty one.
    pub(super) slot_chosen: bool,
    /// What the last pick, drop or refusal did, in the window's own bottom line.
    pub(super) note: String,
    /// Where the list is still gliding to.
    scroll_to: Option<f32>,
    view: ScrollView,
}

/// How much of the card list is in view.
#[derive(Default, Clone, Copy)]
struct ScrollView {
    offset: f32,
    /// How far the list scrolls. Nothing while every card fits.
    limit: f32,
    height: f32,
}

impl LoadoutPicker {
    /// Whether there are cards to scroll to.
    pub(super) fn overflows(&self) -> bool {
        // Layout rounds each section to whole pixels of the screen.
        self.view.limit > 1.0
    }
}

/// Say what happened: in the window, and on the lobby's status line behind it.
pub(super) fn say(state: &mut LobbyState, line: String) {
    state.loadout_picker.note.clone_from(&line);
    state.status_text = line;
}

/// The bottom line of the window: what just happened, else how to use it.
pub(super) fn note_line(state: &LobbyState) -> (String, Color) {
    match state.loadout_picker.note.as_str() {
        "" => (LOADOUT_HINT.to_string(), MUTED),
        note => (note.to_string(), PAPER),
    }
}

// ---------------------------------------------------------------------------------------
// The window
// ---------------------------------------------------------------------------------------

/// The full-screen dark the window floats on. Its padding is the window's outer margin.
pub(super) fn scrim_node() -> Node {
    Node {
        position_type: PositionType::Absolute,
        left: Val::Px(0.0),
        top: Val::Px(0.0),
        width: Val::Percent(100.0),
        height: Val::Percent(100.0),
        display: Display::None,
        justify_content: JustifyContent::Center,
        align_items: AlignItems::Center,
        padding: UiRect::all(Val::Px(OUTER)),
        ..default()
    }
}

/// Matte slate in a one-pixel line. No plate: the retail one has a second frame baked into it,
/// which ran through the first and last words of every row. A flat theme has no box here at all.
pub(super) fn frame() -> impl Bundle {
    (loadout_modal_frame_node(), SteelBox::plain(), ThemeRoot, DarkGround, BackgroundColor(crate::gui::OPTIONS_SLATE), BorderColor::all(WEATHERED_STEEL))
}

/// Modal column. The percent height is the bound; `min_height: 0` lets the
/// picker row shrink instead of growing with the card list.
pub(super) fn loadout_modal_frame_node() -> Node {
    Node {
        width: Val::Percent(100.0),
        // An ultra-wide screen gets no wider lines than a 16:9 one.
        max_width: Val::Px(1880.0),
        height: Val::Percent(100.0),
        min_height: Val::Px(0.0),
        flex_direction: FlexDirection::Column,
        flex_shrink: 1.0,
        overflow: Overflow::clip_y(),
        padding: UiRect::all(Val::Px(INNER)),
        border: UiRect::all(Val::Px(1.0)),
        row_gap: Val::Px(12.0),
        ..default()
    }
}

/// The title, the two lists, what the open one holds, and the way out.
pub(super) fn spawn_header(modal: &mut ChildSpawnerCommands<'_>) {
    modal.spawn(Node { flex_shrink: 0.0, ..row_node(20.0) }).with_children(|line| {
        label(line, "LOADOUTS", 30.0, PAPER);
        line.spawn(Node { column_gap: Val::Px(4.0), flex_shrink: 0.0, ..default() }).with_children(|tabs| {
            war_room::segment(tabs, (LobbyButton::LoadoutTab(0), Chrome::Auto), "COMMANDERS", Val::Px(150.0), 40.0, 21.0);
            war_room::segment(tabs, (LobbyButton::LoadoutTab(1), Chrome::Auto), "INTEL BULLETINS", Val::Px(172.0), 40.0, 21.0);
        });
        line.spawn(Node { flex_grow: 1.0, flex_basis: Val::Px(0.0), min_width: Val::Px(0.0), ..default() })
            .with_children(|count| plain_text(count, "", 14.0, MUTED, LobbyTextRole::LoadoutCount));
        spawn_button(line, (LobbyButton::CloseLoadout, ThemedButton::Tool), "CLOSE", None, Val::Px(84.0), 36.0, 18.0, ROW_BG, BRASS);
    });
}

/// Whose loadout it is, and the profile it is kept in.
pub(super) fn spawn_army_bar(modal: &mut ChildSpawnerCommands<'_>) {
    modal.spawn(Node { flex_shrink: 0.0, ..row_node(8.0) }).with_children(|line| {
        line.spawn(Node { column_gap: Val::Px(4.0), flex_shrink: 0.0, ..default() }).with_children(|armies| {
            for (index, faction) in Faction::all().into_iter().enumerate() {
                spawn_army_badge(armies, index as u8, poz2_net::ladder::faction_label(faction.code()));
            }
        });
        let rest = Node { flex_grow: 1.0, flex_basis: Val::Px(0.0), min_width: Val::Px(0.0), justify_content: JustifyContent::FlexEnd, ..default() };
        line.spawn(rest).with_children(|cell| label(cell, "Every army's picks save automatically.", 13.0, MUTED));
        let (cycle, named) = (LobbyTextRole::ProfileName, LobbyTextRole::ProfileSaveAs);
        spawn_profile_pick(line, LobbyButton::ProfileCycle, "Profile: Default", cycle, 200.0);
        spawn_profile_pick(line, LobbyButton::ProfileSaveAs, "Save Profile As...", named, 220.0);
    });
}

fn spawn_profile_pick(line: &mut ChildSpawnerCommands<'_>, button: LobbyButton, label: &str, role: LobbyTextRole, width: f32) {
    let node = Node { overflow: Overflow::clip(), ..pick_node(Val::Px(width), 4.0) };
    line.spawn((Button, button, ThemedButton::Pick, node, BackgroundColor(ROW_BG), BorderColor::all(STEEL_EDGE), FocusPolicy::Block))
        .with_children(|b| pick_label(b, label, PICK_FONT, role));
}

/// What an army of the bar is told by: its badge, or its name where the game's pictures are missing.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ArmyBadge {
    Picture(u8),
    Name,
}

fn spawn_army_badge(armies: &mut ChildSpawnerCommands<'_>, index: u8, name: &str) {
    let node = Node {
        min_width: Val::Px(64.0),
        height: Val::Px(50.0),
        justify_content: JustifyContent::Center,
        align_items: AlignItems::Center,
        padding: UiRect::horizontal(Val::Px(8.0)),
        border: UiRect::bottom(Val::Px(3.0)),
        flex_shrink: 0.0,
        ..default()
    };
    let flat = (BackgroundColor(ROW_BG), BorderColor::all(STEEL_EDGE), FocusPolicy::Block);
    armies.spawn((Button, LobbyButton::LoadoutArmy(index), ThemedButton::Crest, Hint::line(name), node, flat)).with_children(|army| {
        let picture = Node { width: Val::Px(BADGE), height: Val::Px(BADGE), flex_shrink: 0.0, display: Display::None, ..default() };
        army.spawn((ArmyBadge::Picture(index), ImageNode::default(), picture, FocusPolicy::Pass, Pickable::IGNORE));
        army.spawn((
            ArmyBadge::Name,
            Text::new(name),
            TextFont { font_size: FontSize::Px(17.0), ..default() },
            TextColor(PAPER),
            Face::Strong,
            Node::default(),
            FocusPolicy::Pass,
            Pickable::IGNORE,
        ));
    });
}

/// Put the retail badges on the army bar, dimmed but for the army that is looked at.
pub(crate) fn dress_army_badges(
    state: Res<LobbyState>,
    icons: Option<Res<UiIconBank>>,
    armies: Query<&Interaction, With<LobbyButton>>,
    mut badges: Query<(&ArmyBadge, &ChildOf, &mut Node, Option<&mut ImageNode>)>,
) {
    if !state.loadout_open {
        return;
    }
    let badge = |army: Faction| faction_crest_symbol(army.code(), false);
    let icons = icons.as_deref().filter(|icons| Faction::all().into_iter().all(|army| icons.get(badge(army)).is_some()));
    for (part, army, mut node, image) in &mut badges {
        set_display(&mut node, matches!(part, ArmyBadge::Picture(_)) == icons.is_some());
        let (&ArmyBadge::Picture(index), Some(icons), Some(mut image)) = (part, icons, image) else { continue };
        let Some(&faction) = Faction::all().get(usize::from(index)) else { continue };
        apply_icon_symbol(&mut image, icons, Some(badge(faction)));
        let over = armies.get(army.parent()).is_ok_and(|pointer| *pointer != Interaction::None);
        let tint = Color::WHITE.with_alpha(if faction == local_faction(&state) { 1.0 } else if over { 0.8 } else { 0.42 });
        if image.color != tint {
            image.color = tint;
        }
    }
}

/// The last thing that happened, or how it is done.
pub(super) fn spawn_footer(modal: &mut ChildSpawnerCommands<'_>) {
    let node = Node { width: Val::Percent(100.0), height: Val::Px(20.0), flex_shrink: 0.0, overflow: Overflow::clip(), ..default() };
    modal.spawn(node).with_children(|foot| plain_text(foot, LOADOUT_HINT, 14.0, MUTED, LobbyTextRole::LoadoutHint));
}

// ---------------------------------------------------------------------------------------
// The slots
// ---------------------------------------------------------------------------------------

/// The row of slots. An item let go between two of them stays where it was.
#[derive(Component)]
pub(crate) struct SlotBar;

/// Laid over a slot while something that fits it is carried.
#[derive(Component)]
pub(crate) struct DropMark(pub u8);

pub(super) fn spawn_slot_bar(modal: &mut ChildSpawnerCommands<'_>) {
    modal
        .spawn((SlotBar, Node { flex_shrink: 0.0, align_items: AlignItems::Stretch, ..row_node(20.0) }))
        .with_children(|bar| {
            spawn_slot_group(bar, "ACTIVE COMMANDERS", 0);
            bar.spawn((
                Node { width: Val::Px(1.0), flex_shrink: 0.0, ..default() },
                BackgroundColor(HAIRLINE),
            ));
            spawn_slot_group(bar, "ACTIVE BULLETINS", 3);
        });
}

fn spawn_slot_group(bar: &mut ChildSpawnerCommands<'_>, title: &str, first: u8) {
    bar.spawn(Node {
        flex_grow: 1.0,
        flex_basis: Val::Px(0.0),
        min_width: Val::Px(0.0),
        flex_direction: FlexDirection::Column,
        row_gap: Val::Px(6.0),
        ..default()
    })
    .with_children(|group| {
        label(group, title, 16.0, BRASS);
        group.spawn(row_node(8.0)).with_children(|row| {
            for which in first..first + 3 {
                spawn_slot(row, which);
            }
        });
    });
}

fn spawn_slot(row: &mut ChildSpawnerCommands<'_>, which: u8) {
    let picture = if which < 3 { PORTRAIT } else { ICON };
    row.spawn((
        Button,
        LobbyButton::EquippedSlot(which),
        ThemedButton::Card(Side::Neutral),
        Chrome::Slot(Side::Neutral),
        Node {
            flex_grow: 1.0,
            flex_shrink: 1.0,
            flex_basis: Val::Px(0.0),
            min_width: Val::Px(0.0),
            height: Val::Px(SLOT_H),
            align_items: AlignItems::Center,
            border: UiRect::all(Val::Px(1.0)),
            padding: UiRect::all(Val::Px(6.0)),
            column_gap: Val::Px(8.0),
            ..default()
        },
        BackgroundColor(FIELD_BG),
        BorderColor::all(BRASS_DIM),
        FocusPolicy::Block,
    ))
    .with_children(|tile| {
        spawn_framed_picture(tile, LoadoutArt::Slot(which), picture);
        tile.spawn((
            Node {
                flex_grow: 1.0,
                flex_basis: Val::Px(0.0),
                min_width: Val::Px(0.0),
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(2.0),
                ..default()
            },
            FocusPolicy::Pass,
        ))
        .with_children(|lines| {
            label(lines, &format!("SLOT {}", which % 3 + 1), 12.0, MUTED);
            lines.spawn((
                Text::new(""),
                TextFont { font_size: FontSize::Px(15.0), ..default() },
                TextLayout::new(Justify::Left, LineBreak::WordBoundary),
                TextColor(PAPER),
                Face::Strong,
                LobbyTextRole::EquippedSlotText(which),
                BodyText,
                Node { width: Val::Percent(100.0), flex_shrink: 0.0, ..default() },
                FocusPolicy::Pass,
                Pickable::IGNORE,
            ));
        });
        tile.spawn((
            DropMark(which),
            NoChrome,
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                top: Val::Px(0.0),
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                display: Display::None,
                border: UiRect::all(Val::Px(2.0)),
                ..default()
            },
            BackgroundColor(Color::NONE),
            BorderColor::all(GO_EDGE),
            FocusPolicy::Pass,
            Pickable::IGNORE,
        ));
    });
}

/// What lies in slot `which`.
pub(super) fn slot_entry(state: &LobbyState, which: u8) -> Option<LoadoutEntry> {
    if which < 3 {
        return slot_retail_commander(state, usize::from(which)).map(LoadoutEntry::Commander);
    }
    let row = slot_retail_bulletin(state, usize::from(which - 3))?;
    Some(LoadoutEntry::RetailBulletin(row, row.support(local_faction(state))))
}

pub(super) fn entry_name(entry: LoadoutEntry) -> String {
    match entry {
        LoadoutEntry::Commander(row) => roster_text(row.name),
        LoadoutEntry::RetailBulletin(row, _) => roster_text(row.name),
    }
}

/// The next card goes into slot `which`, if cards of its kind are the ones listed.
fn choose(state: &mut LobbyState, which: u8) {
    if (which < 3) == (state.loadout_tab == 0) {
        state.loadout_focus = which;
    }
}

/// Take the item out of slot `which`. A bulletin slot is empty afterwards. A commander slot never
/// is: the profile, the launch and the match all carry three commanders. It goes back to the one
/// the army brings there, or to another of its three that is free, and a slot that holds that one
/// already is left alone.
pub(super) fn clear_slot(state: &mut LobbyState, which: u8) {
    let Some(name) = slot_entry(state, which).map(entry_name) else { return };
    if which >= 3 {
        let slot = usize::from(which - 3);
        state.local_retail_bulletins[slot] = None;
        state.local_bulletins[slot] = None;
        choose(state, which);
        say(state, format!("{name} unequipped."));
        return;
    }
    let slot = usize::from(which);
    let defaults = local_faction(state).default_retail_commanders();
    let mut standard = std::iter::once(defaults[slot]).chain(defaults);
    let standard = standard.find(|id| !commander_taken(state, *id, slot)).unwrap_or(defaults[slot]);
    if standard == state.local_retail_commanders[slot] {
        say(state, format!("{name} stays: a match needs three commanders. Pick or drag another one here instead."));
        return;
    }
    state.local_retail_commanders[slot] = standard;
    choose(state, which);
    sync_legacy_commanders(state);
    let back = slot_entry(state, which).map(entry_name).unwrap_or_default();
    say(state, format!("{name} unequipped. Slot {} has {back} again: a match needs three commanders.", which + 1));
}

/// Trade what is in two slots of one kind. Either bulletin slot may be empty.
pub(super) fn swap_slots(state: &mut LobbyState, from: u8, to: u8) {
    let Some(name) = slot_entry(state, from).map(entry_name) else { return };
    let (a, b) = (usize::from(from % 3), usize::from(to % 3));
    if from < 3 {
        state.local_retail_commanders.swap(a, b);
        sync_legacy_commanders(state);
    } else {
        state.local_retail_bulletins.swap(a, b);
        state.local_bulletins.swap(a, b);
        state.loadout_picker.slot_chosen = false;
    }
    choose(state, to);
    say(state, format!("{name} moved to Slot {}.", b + 1));
}

// ---------------------------------------------------------------------------------------
// Scrolling
// ---------------------------------------------------------------------------------------

#[derive(Component)]
pub(crate) struct RailTrack;

#[derive(Component)]
pub(crate) struct RailThumb;

/// Where in the list the cards on show are, for a mouse without a wheel too: a press or a drag on
/// it goes there. Hidden while every card is in view.
pub(super) fn spawn_rail(parent: &mut ChildSpawnerCommands<'_>) {
    let place = Node { width: Val::Px(RAIL_W), height: Val::Percent(100.0), flex_shrink: 0.0, ..default() };
    parent.spawn(place).with_children(|place| {
        // The line is thin; what answers the pointer is as wide as the rail's place.
        let node = Node {
            width: Val::Percent(100.0),
            height: Val::Percent(100.0),
            justify_content: JustifyContent::Center,
            display: Display::None,
            ..default()
        };
        let flat = (BackgroundColor(Color::NONE), BorderColor::all(Color::NONE), FocusPolicy::Block);
        place
            .spawn((Button, LobbyButton::LoadoutRail, ThemedButton::Bare, RelativeCursorPosition::default(), node, flat))
            .with_children(|rail| {
                let node = Node { width: Val::Px(4.0), height: Val::Percent(100.0), ..default() };
                rail.spawn((RailTrack, node, BackgroundColor(HAIRLINE), FocusPolicy::Pass)).with_children(|track| {
                    let node = Node { position_type: PositionType::Absolute, width: Val::Percent(100.0), ..default() };
                    track.spawn((RailThumb, node, BackgroundColor(BRASS), FocusPolicy::Pass));
                });
            });
    });
}

/// While the rail is held, bring the part of the list the pointer is at into the middle.
pub(crate) fn drag_loadout_rail(mut state: ResMut<LobbyState>, rails: Query<(&LobbyButton, &Interaction, &RelativeCursorPosition)>) {
    let held = |(button, pointer, _): &(&LobbyButton, &Interaction, &RelativeCursorPosition)| {
        **button == LobbyButton::LoadoutRail && **pointer == Interaction::Pressed
    };
    let Some(at) = rails.iter().find(held).and_then(|(.., at)| crate::engine_helpers::cursor_share(at)).filter(|at| at.y.is_finite()) else { return };
    if !state.loadout_open {
        return;
    }
    let ScrollView { limit, height, .. } = state.loadout_picker.view;
    let goal = (at.y * (height + limit) - height / 2.0).clamp(0.0, limit);
    state.loadout_picker.scroll_to = Some(goal);
}

/// Send the cards `by` px further and carry them towards where they are sent. The end is looked
/// up every frame: another tab, army or window size moves it.
pub(super) fn scroll_cards(state: &mut LobbyState, panes: &mut LobbyPaneUi, by: f32, dt: f32) {
    if !state.loadout_open {
        state.loadout_picker.scroll_to = None;
        return;
    }
    let LobbyPaneUi { loadout_scroll, scroll_nodes, .. } = panes;
    let picker = &mut state.loadout_picker;
    for (mut scroll, computed, children) in loadout_scroll.iter_mut() {
        let sections = children.into_iter().flatten().filter_map(|&section| scroll_nodes.get(section).ok());
        let height = computed.map_or(0.0, logical_height);
        // A pixel of the screen more: the layout drops the part of one, and holds the list to its
        // true end.
        let pixel = computed.map_or(0.0, ComputedNode::inverse_scale_factor);
        let limit = measured_scroll_limit(height, sections.map(logical_height)).map(|l| if l > 0.0 { l + pixel } else { l });
        // The layout holds the list to an end of its own, a rounding away from this one.
        if scroll.y < picker.view.offset {
            picker.scroll_to = None;
        }
        let goal = clamp_scroll_offset(picker.scroll_to.unwrap_or(scroll.y) + by, limit);
        let left = goal - scroll.y;
        let step = left * (1.0 - (-GLIDE * dt).exp());
        let offset = if (left - step).abs() < 0.5 { goal } else { scroll.y + step };
        if scroll.y != offset {
            scroll.y = offset;
        }
        picker.scroll_to = (offset != goal).then_some(goal);
        picker.view = ScrollView { offset, limit: limit.unwrap_or(0.0), height };
    }
}

/// Show the part in view on the rail.
pub(crate) fn sync_loadout_rail(
    state: Res<LobbyState>,
    mut thumbs: Query<&mut Node, With<RailThumb>>,
) {
    let ScrollView { offset, limit, height } = state.loadout_picker.view;
    let whole = (height + limit).max(1.0);
    let (top, size) = (Val::Percent(100.0 * offset / whole), Val::Percent(100.0 * height / whole));
    for mut thumb in &mut thumbs {
        if (thumb.top, thumb.height) != (top, size) {
            (thumb.top, thumb.height) = (top, size);
        }
    }
}

#[cfg(test)]
#[path = "loadout_slots_tests.rs"]
mod tests;
