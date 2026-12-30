//! The Automatch War Room: a whole screen to set a search up in, two rails beside the wallpaper.
//! The rails have no edges: the dark falls in from the sides of the window ([`Veil`]) and what is
//! written stands in it.
//!
//! The left rail says what is searched for: any number of match sizes, players or the AI or
//! both, and an army for one side or for both, so the queue that pops first decides; under it
//! one line for the squad ([`super::friends_ui`]). The right rail says what
//! the player brings, the commanders and bulletins of the army looked at with all they do under
//! the pointer and the way to the maps to veto ([`super::veto_modal`]), then who waits in the
//! queues, the top of the ladder, and the one button that starts it. Where the player stands
//! is told in the bar above. Between the rails there is nothing but the wallpaper.
//!
//! The buttons and texts are [`super::online`]'s ([`M78Button`], [`M78Text`]), which also holds
//! what they are set to; [`crate::ui_theme`] paints them. A search goes on when the room is
//! closed ([`super::search_bar`]). Every army wears its retail crest ([`ArmyCrest`]).

use bevy::prelude::*;
use bevy::ui::FocusPolicy;
use bevy::ui::widget::NodeImageMode;
use poz2_net::{LADDER_FACTIONS, TeamSize, faction_label};
use poz2_sim::{RetailBulletin, RetailCommander};

use super::friends_ui::DOCK_H;
use super::hints::Hint;
use super::online::{AI_PRESETS, AiLevelRow, LEADER_ROWS, M78Button, M78Layer, M78Text, OnlineState, chosen};
use super::widgets::{button, row, text};
use super::{BRASS, GO_EDGE, MUTED, PAPER, ROW_BG, STEEL_BG, STEEL_EDGE};
use super::{
    LobbyBackdrop, LobbyLabelFit, LobbyState, OptionsOpenButton, apply_icon_symbol, commander_portrait_symbol, faction_crest_symbol,
    roster_text, session_room, spawn_picture,
};
use crate::encyclopedia::BookButton;
use crate::gui::UiIconBank;
use crate::ui_chrome::{Arrow, Side};
use super::veto_modal::MiniVeto;
use crate::ui_button::{Button, Interaction};
use crate::ui_theme::{DarkGround, Face, Skin, ThemeRoot, ThemedButton, Veil};

/// Over the main menu, with the other windows of the lobby.
pub(super) const WAR_ROOM_Z: i32 = 209;
/// What the button to the Encyclopedia is for.
pub(crate) const BOOK_HINT: &str = "Browse unit stats, DPS & commanders while searching \u{2014} you'll be pulled into \
                                    the match automatically when found.";
const SIZES_HINT: &str = "Tick as many as you like: the first match found is yours.";
const SIDES_HINT: &str = "With both sides on, the queue that pops first decides which of your two armies you play.";
const PULSE_HINT: &str = "Flex plays either side. Whoever searches several sizes is counted in each.";
/// From this height on (px) a bulletin's card has room for what it does, and the ladder for
/// more names, with a search running over it and everything on. Below, the pointer brings a
/// bulletin up.
const ROOMY_H: f32 = 1036.0;
/// Below this height the parts of a rail stand closer.
const TIGHT_H: f32 = 800.0;
/// Between the parts of a rail, in a small window and in any other.
const RAIL_GAP: [f32; 2] = [5.0, 14.0];
const LEFT_W: f32 = 440.0;
const RIGHT_W: f32 = 480.0;
/// How far the dark reaches in from the side of a rail, and from the top.
const LEFT_VEIL: f32 = 770.0;
const RIGHT_VEIL: f32 = 830.0;
const TOP_VEIL: f32 = 330.0;
const BAR_H: f32 = 56.0;
/// The metal of the way in.
const CTA_H: f32 = 62.0;
/// Room between a rail and the window's edge.
const EDGE: f32 = 16.0;
const CREST: f32 = 52.0;
/// Struck maps shown beside the way to all of them.
pub(super) const MINI_VETOES: u8 = 3;
/// A commander's portrait, in a small window and in one with room.
const PORTRAIT: [f32; 2] = [62.0, 112.0];

/// A commander (`0..3`) or bulletin (`3..6`) of the army looked at: its card wears that army's
/// colour, and says everything about it under the pointer.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct WarCard(pub u8);

/// The picture on a [`WarCard`].
#[derive(Component)]
pub(crate) struct WarPicture(u8);

/// An army's crest: on the card of army `0..5` of the ladder's, or beside the title of the kit,
/// where it is the army's that is looked at. Without the game's pictures it takes no room.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ArmyCrest {
    Card(u8),
    Title,
}

/// The name badge of a player with nothing left to link.
#[derive(Component)]
pub(crate) struct LinkedBadge;

/// The top of the ladder: the first to go when a small window needs the room for a search.
#[derive(Component)]
pub(crate) struct LadderPeek;

/// One of the two columns.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Rail {
    Search,
    Launch,
}

fn column(gap: f32) -> Node {
    Node { flex_direction: FlexDirection::Column, row_gap: Val::Px(gap), min_width: Val::Px(0.0), flex_shrink: 0.0, ..default() }
}

fn grow(parent: &mut ChildSpawnerCommands<'_>) {
    parent.spawn(Node { flex_grow: 1.0, ..default() });
}

/// All of the window, under whatever comes after it.
pub(super) fn whole() -> Node {
    Node {
        position_type: PositionType::Absolute,
        left: Val::Px(0.0),
        top: Val::Px(0.0),
        width: Val::Percent(100.0),
        height: Val::Percent(100.0),
        ..default()
    }
}

pub(super) fn spawn_war_room(root: &mut ChildSpawnerCommands<'_>) {
    root.spawn((
        M78Layer::Automatch,
        ThemeRoot,
        // Dark in every theme: the wallpaper is a winter as often as not.
        DarkGround,
        Node {
            display: Display::None,
            flex_direction: FlexDirection::Column,
            // The friends' dock lies along the bottom edge.
            padding: UiRect::bottom(Val::Px(DOCK_H)),
            ..whole()
        },
        // Only until a wallpaper is there. The menu behind has one too, and a rail on it.
        BackgroundColor(STEEL_BG),
        ZIndex(WAR_ROOM_Z),
        GlobalZIndex(WAR_ROOM_Z),
        FocusPolicy::Block,
    ))
    .with_children(|screen| {
        let wall = ImageNode { image_mode: NodeImageMode::Stretch, ..default() };
        screen.spawn((LobbyBackdrop, wall, whole(), FocusPolicy::Pass, Pickable::IGNORE));
        screen.spawn((Skin::Scrim, whole(), BackgroundColor(Color::NONE), FocusPolicy::Pass, Pickable::IGNORE));
        Veil::Left.spawn(screen, Val::Px(LEFT_VEIL));
        Veil::Right.spawn(screen, Val::Px(RIGHT_VEIL));
        Veil::Top.spawn(screen, Val::Px(TOP_VEIL));
        spawn_header(screen);
        screen
            .spawn(Node {
                width: Val::Percent(100.0),
                flex_grow: 1.0,
                flex_basis: Val::Px(0.0),
                min_height: Val::Px(0.0),
                align_items: AlignItems::Stretch,
                justify_content: JustifyContent::SpaceBetween,
                padding: UiRect::axes(Val::Px(EDGE), Val::Px(12.0)),
                ..default()
            })
            .with_children(|rails| {
                rail(rails, Rail::Search, LEFT_W, spawn_search);
                rail(rails, Rail::Launch, RIGHT_W, spawn_launch);
            });
    });
}

/// A column under the bar. The one with the way in reaches down to the dock, the other ends with
/// what is in it.
fn rail(rails: &mut ChildSpawnerCommands<'_>, which: Rail, width: f32, body: impl FnOnce(&mut ChildSpawnerCommands<'_>)) {
    let align_self = if which == Rail::Launch { AlignSelf::Stretch } else { AlignSelf::FlexStart };
    let node = Node { width: Val::Px(width), align_self, max_height: Val::Percent(100.0), padding: UiRect::axes(Val::Px(18.0), Val::Px(14.0)), ..column(RAIL_GAP[1]) };
    rails.spawn((Skin::Rail, node, BackgroundColor(Color::NONE), BorderColor::all(Color::NONE), which)).with_children(body);
}

/// The heading of a part of a rail.
fn heading(parent: &mut ChildSpawnerCommands<'_>, title: &str) {
    text(parent, title, 15.0, BRASS, None, Face::Display);
}

/// One of several choices beside each other; they share the width.
pub(crate) fn segment(r: &mut ChildSpawnerCommands<'_>, kind: impl Bundle, label: &str, width: Val, height: f32, size: f32) {
    let node = Node {
        width,
        flex_grow: if width == Val::Auto { 1.0 } else { 0.0 },
        flex_basis: if width == Val::Auto { Val::Px(0.0) } else { Val::Auto },
        height: Val::Px(height),
        flex_shrink: 0.0,
        justify_content: JustifyContent::Center,
        align_items: AlignItems::Center,
        border: UiRect::bottom(Val::Px(3.0)),
        padding: UiRect::horizontal(Val::Px(8.0)),
        overflow: Overflow::clip(),
        ..default()
    };
    let flat = (BackgroundColor(ROW_BG), BorderColor::all(STEEL_EDGE), FocusPolicy::Block);
    r.spawn((Button, kind, ThemedButton::Segment, node, flat)).with_children(|b| caption(b, label, size, ()));
}

/// The letters of a button, shrunk to fit it.
fn caption(b: &mut ChildSpawnerCommands<'_>, label: &str, size: f32, role: impl Bundle) {
    b.spawn((
        Text::new(label),
        TextFont { font_size: FontSize::Px(size), ..default() },
        TextColor(PAPER),
        TextLayout::linebreak(bevy::text::LineBreak::NoWrap),
        LobbyLabelFit { base: size },
        FocusPolicy::Pass,
        Pickable::IGNORE,
        role,
    ));
}

/// Letters that lead somewhere.
fn link(r: &mut ChildSpawnerCommands<'_>, kind: impl Bundle, label: &str, width: f32, height: f32) {
    button(r, (kind, ThemedButton::Link), label, (), Val::Px(width), height, 16.0, ROW_BG, STEEL_EDGE);
}

fn spawn_header(screen: &mut ChildSpawnerCommands<'_>) {
    let node = Node {
        width: Val::Percent(100.0),
        height: Val::Px(BAR_H),
        flex_shrink: 0.0,
        align_items: AlignItems::Center,
        column_gap: Val::Px(18.0),
        padding: UiRect::horizontal(Val::Px(EDGE + 18.0)),
        ..default()
    };
    screen
        // Riveted themes have no dark of their own to write in.
        .spawn((Skin::Slate, node, BackgroundColor(Color::NONE), BorderColor::all(Color::NONE)))
        .with_children(|bar| {
            text(bar, "AUTOMATCH WAR ROOM", 30.0, PAPER, None, ());
            grow(bar);
            let line = Node { align_items: AlignItems::Center, column_gap: Val::Px(12.0), flex_shrink: 0.0, ..default() };
            bar.spawn(line.clone()).with_children(|who| {
                // Only while there is something to link.
                who.spawn(Node { max_width: Val::Px(270.0), ..column(0.0) })
                    .with_children(|line| text(line, "", 12.0, MUTED, None, M78Text::AmIdentity));
                button(who, M78Button::LinkSteam, "Link Steam Rank", (), Val::Px(126.0), 28.0, 15.0, ROW_BG, BRASS);
                // Back from the browser: ask whether it worked.
                button(who, M78Button::AmRefresh, "Refresh", (), Val::Px(74.0), 28.0, 15.0, ROW_BG, STEEL_EDGE);
                who.spawn((LinkedBadge, Node { display: Display::None, ..default() }))
                    .with_children(|badge| text(badge, "", 14.0, PAPER, None, M78Text::AmBadge));
            });
            divider(bar);
            bar.spawn(line.clone()).with_children(|standing| {
                text(standing, "", 28.0, GO_EDGE, None, M78Text::AmPosition);
                standing.spawn(column(1.0)).with_children(|lines| {
                    text(lines, "", 15.0, PAPER, None, (M78Text::AmStanding, Face::Strong));
                    text(lines, "", 13.0, MUTED, None, (M78Text::AmRank, Face::Strong));
                });
            });
            divider(bar);
            bar.spawn(Node { column_gap: Val::Px(2.0), ..line }).with_children(|ways| {
                link(ways, (BookButton::Open, Hint::line(BOOK_HINT)), "ENCYCLOPEDIA", 124.0, 32.0);
                link(ways, OptionsOpenButton, "OPTIONS", 78.0, 32.0);
                link(ways, M78Button::CloseAutomatch, "MAIN MENU", 94.0, 32.0);
            });
        });
}

/// A thin line between two parts of the bar.
fn divider(bar: &mut ChildSpawnerCommands<'_>) {
    let node = Node { width: Val::Px(1.0), height: Val::Px(26.0), flex_shrink: 0.0, ..default() };
    bar.spawn((Skin::Hairline, node, BackgroundColor(Color::NONE)));
}

// ---------------------------------------------------------------------------------------
// Left: what is searched for
// ---------------------------------------------------------------------------------------

fn spawn_search(rail: &mut ChildSpawnerCommands<'_>) {
    rail.spawn(row(4.0)).with_children(|r| {
        for (i, mode) in TeamSize::AUTOMATCH.into_iter().enumerate() {
            segment(r, (M78Button::AmMode(i as u8), Hint::line(SIZES_HINT)), mode.label(), Val::Auto, 48.0, 30.0);
        }
    });
    rail.spawn(row(4.0)).with_children(|r| {
        for (vs_ai, label, width) in [(false, "PLAYERS", 100.0), (true, "VS AI", 80.0)] {
            segment(r, M78Button::AmOpponents(vs_ai), label, Val::Px(width), 36.0, 20.0);
        }
        grow(r);
        r.spawn((AiLevelRow, Node { display: Display::None, ..default() }))
            .with_children(|level| text(level, "", 15.0, MUTED, None, (M78Text::AmAiLevel, Face::Strong)));
    });
    rail.spawn((AiLevelRow, Node { display: Display::None, ..row(2.0) })).with_children(|r| {
        for (i, (label, _)) in AI_PRESETS.into_iter().enumerate() {
            segment(r, M78Button::AmAiPreset(i as u8), label, Val::Auto, 28.0, 15.0);
        }
        segment(r, M78Button::AmAiLower, "-", Val::Px(28.0), 28.0, 18.0);
        segment(r, M78Button::AmAiHigher, "+", Val::Px(28.0), 28.0, 18.0);
    });
    for (side, label, width) in [(Side::Allies, "ALLIES", 84.0), (Side::Axis, "AXIS", 64.0)] {
        rail.spawn(Node { padding: UiRect::top(Val::Px(4.0)), ..row(10.0) }).with_children(|r| {
            segment(r, (M78Button::AmSide(side), Hint::line(SIDES_HINT)), label, Val::Px(width), 34.0, 20.0);
            grow(r);
            text(r, "", 15.0, GO_EDGE, None, (M78Text::AmSelected(side), Face::Strong));
        });
        // As many armies as the ladder knows: a side with more of them wraps.
        rail.spawn(Node { flex_wrap: FlexWrap::Wrap, row_gap: Val::Px(6.0), ..row(6.0) }).with_children(|strip| {
            for (i, code) in LADDER_FACTIONS.into_iter().enumerate().filter(|(_, code)| Side::of(code) == side) {
                spawn_army(strip, i as u8, code);
            }
        });
    }
    super::friends_ui::spawn_squad_strip(rail);
}

fn spawn_army(strip: &mut ChildSpawnerCommands<'_>, i: u8, code: &str) {
    let node = Node {
        min_width: Val::Px(104.0),
        flex_shrink: 0.0,
        align_items: AlignItems::Center,
        padding: UiRect::axes(Val::Px(10.0), Val::Px(4.0)),
        border: UiRect::bottom(Val::Px(3.0)),
        ..column(2.0)
    };
    let flat = (BackgroundColor(ROW_BG), BorderColor::all(STEEL_EDGE), FocusPolicy::Block);
    strip.spawn((Button, M78Button::AmFaction(i), ThemedButton::Crest, node, flat)).with_children(|army| {
        spawn_crest(army, ArmyCrest::Card(i), CREST);
        text(army, faction_label(code), 15.0, PAPER, None, (M78Text::AmFactionName(i), Face::Strong));
    });
}

fn spawn_crest(parent: &mut ChildSpawnerCommands<'_>, crest: ArmyCrest, size: f32) {
    let node = Node { width: Val::Px(size), height: Val::Px(size), flex_shrink: 0.0, display: Display::None, ..default() };
    parent.spawn((crest, ImageNode::default(), node, FocusPolicy::Pass, Pickable::IGNORE));
}

// ---------------------------------------------------------------------------------------
// Right: what the player brings, who waits, and the way in
// ---------------------------------------------------------------------------------------

fn spawn_launch(rail: &mut ChildSpawnerCommands<'_>) {
    rail.spawn(row(8.0)).with_children(|r| {
        spawn_crest(r, ArmyCrest::Title, 30.0);
        text(r, "", 20.0, BRASS, None, M78Text::AmArmyTitle);
        grow(r);
        for (side, label) in [(Side::Allies, "ALLIES"), (Side::Axis, "AXIS")] {
            segment(r, M78Button::AmTab(side), label, Val::Px(66.0), 28.0, 16.0);
        }
        link(r, M78Button::AmLoadout, "EDIT LOADOUT", 112.0, 28.0);
    });
    cards(rail, 0, |card, i| {
        spawn_portrait(card, WarPicture(i), PORTRAIT[0]);
        card.spawn(Node { width: Val::Percent(100.0), justify_content: JustifyContent::Center, ..default() })
            .with_children(|line| centred(line, 15.0, M78Text::AmCommander(i)));
    });
    cards(rail, 3, |card, i| {
        card.spawn(row(8.0)).with_children(|line| {
            spawn_portrait(line, WarPicture(3 + i), 32.0);
            line.spawn(Node { flex_grow: 1.0, flex_basis: Val::Px(0.0), ..column(0.0) })
                .with_children(|words| text(words, "", 14.0, PAPER, None, (M78Text::AmBulletin(i), Face::Strong)));
        });
        text(card, "", 12.0, MUTED, None, M78Text::AmBulletinEffect(i));
    });
    spawn_veto_entry(rail);
    spawn_pulse(rail);
    rail.spawn((LadderPeek, Node { width: Val::Percent(100.0), ..column(3.0) })).with_children(|peek| {
        heading(peek, "TOP LADDER");
        for i in 0..LEADER_ROWS as u8 {
            text(peek, "", 13.0, PAPER, None, M78Text::AmLeader(i));
        }
    });
    // The way in stands at the foot of the rail, whatever is above.
    grow(rail);
    rail.spawn(Node { width: Val::Percent(100.0), ..column(7.0) }).with_children(|foot| {
        text(foot, "", 14.0, GO_EDGE, None, M78Text::AmNotice);
        text(foot, "", 14.0, PAPER, None, M78Text::AmStatus);
        spawn_cta(foot, M78Button::AmFind, "FIND MATCH");
        spawn_cta(foot, M78Button::AmCancel, "CANCEL SEARCH");
        let full = Val::Percent(100.0);
        button(foot, M78Button::AmLaunchNow, "LAUNCH NOW WITH AI", (), full, 34.0, 17.0, ROW_BG, BRASS);
        foot.spawn(Node { min_height: Val::Px(22.0), ..row(8.0) }).with_children(|r| {
            text(r, "", 12.0, MUTED, None, M78Text::AmServer);
            grow(r);
            button(r, (M78Button::AmServer, ThemedButton::Link), "NEXT SERVER", (), Val::Px(84.0), 22.0, 14.0, ROW_BG, STEEL_EDGE);
        });
    });
}

/// The one thing to press.
fn spawn_cta(foot: &mut ChildSpawnerCommands<'_>, kind: M78Button, label: &str) {
    button(foot, (kind, ThemedButton::Cta), label, (), Val::Percent(100.0), CTA_H, 32.0, ROW_BG, STEEL_EDGE);
}

/// A name in the middle of its card, on as many lines as it takes.
fn centred(parent: &mut ChildSpawnerCommands<'_>, size: f32, role: M78Text) {
    parent.spawn((
        Text::new(""),
        TextFont { font_size: FontSize::Px(size), ..default() },
        TextColor(PAPER),
        TextLayout::justify(Justify::Center),
        FocusPolicy::Pass,
        Pickable::IGNORE,
        Face::Strong,
        role,
    ));
}

/// A picture in a thin frame.
fn spawn_portrait(parent: &mut ChildSpawnerCommands<'_>, which: WarPicture, height: f32) {
    let node = Node {
        padding: UiRect::all(Val::Px(1.0)),
        border: UiRect::all(Val::Px(1.0)),
        flex_shrink: 0.0,
        justify_content: JustifyContent::Center,
        align_items: AlignItems::Center,
        ..default()
    };
    let flat = (BackgroundColor(Color::NONE), BorderColor::all(Color::NONE), FocusPolicy::Pass);
    parent.spawn((Skin::Frame, node, flat)).with_children(|frame| spawn_picture(frame, which, height));
}

/// Three cards beside each other from `first` on.
fn cards(rail: &mut ChildSpawnerCommands<'_>, first: u8, body: impl Fn(&mut ChildSpawnerCommands<'_>, u8)) {
    rail.spawn(Node { align_items: AlignItems::Stretch, ..row(7.0) }).with_children(|r| {
        for i in 0..3 {
            let node = Node {
                flex_grow: 1.0,
                flex_basis: Val::Px(0.0),
                align_items: AlignItems::Center,
                padding: UiRect::axes(Val::Px(4.0), Val::Px(4.0)),
                border: UiRect::all(Val::Px(1.0)),
                ..column(6.0)
            };
            let flat = (BackgroundColor(Color::NONE), BorderColor::all(Color::NONE));
            r.spawn((WarCard(first + i), Hint::default(), Interaction::default(), Skin::Card(Side::Neutral), node, flat))
                .with_children(|card| body(card, i));
        }
    });
}

/// The way to the maps, how many of them are struck, and the first of those from the air.
fn spawn_veto_entry(rail: &mut ChildSpawnerCommands<'_>) {
    let node = Node {
        height: Val::Px(52.0),
        padding: UiRect::horizontal(Val::Px(8.0)),
        border: UiRect::left(Val::Px(3.0)),
        ..row(6.0)
    };
    let flat = (BackgroundColor(ROW_BG), BorderColor::all(STEEL_EDGE), FocusPolicy::Block);
    rail.spawn((Button, M78Button::AmOpenVetoes, ThemedButton::Entry, node, flat)).with_children(|entry| {
        entry.spawn((column(1.0), FocusPolicy::Pass)).with_children(|words| {
            text(words, "MAP VETOES", 19.0, BRASS, None, ());
            text(words, "", 13.0, PAPER, None, (M78Text::AmVetoSummary, Face::Strong));
        });
        grow(entry);
        for i in 0..MINI_VETOES {
            super::veto_modal::spawn_mini_veto(entry, MiniVeto(i));
        }
        let tip = Node { width: Val::Px(10.0), height: Val::Px(10.0), flex_shrink: 0.0, margin: UiRect::left(Val::Px(6.0)), ..default() };
        entry.spawn((Arrow { left: false }, tip, FocusPolicy::Pass, Pickable::IGNORE));
    });
}

/// Who waits in which queue: four quiet lines.
fn spawn_pulse(rail: &mut ChildSpawnerCommands<'_>) {
    let cell = Some(84.0);
    let node = Node { width: Val::Percent(100.0), ..column(2.0) };
    rail.spawn((node, Interaction::default(), Hint::line(PULSE_HINT))).with_children(|table| {
        table.spawn(row(4.0)).with_children(|head| {
            head.spawn(Node { width: Val::Px(150.0), ..default() }).with_children(|title| heading(title, "LIVE QUEUES"));
            for label in ["ALLIES", "AXIS", "FLEX"] {
                text(head, label, 13.0, MUTED, cell, Face::Strong);
            }
        });
        for (i, mode) in TeamSize::AUTOMATCH.into_iter().enumerate() {
            table.spawn(row(4.0)).with_children(|line| {
                text(line, mode.label(), 16.0, PAPER, Some(150.0), ());
                for col in 0..3 {
                    text(line, "-", 16.0, MUTED, cell, M78Text::AmPulse { row: i as u8, col });
                }
            });
        }
    });
}

/// The commander on a [`WarCard`] of the army looked at.
pub(super) fn commander_on(lobby: &LobbyState, online: &OnlineState, card: WarCard) -> Option<&'static RetailCommander> {
    let commanders = session_room::army_commander_rows(lobby, online.faction());
    commanders.get(usize::from(card.0)).copied()
}

/// Everything about a bulletin.
fn bulletin_hint(row: &RetailBulletin) -> Hint {
    let armies: Vec<&str> = row.factions.iter().map(|army| army.display_name()).collect();
    let kind = row.category.replace('_', " ");
    let about = format!("{}  |  {kind}  |  {}", armies.join(", "), row.rarity);
    Hint::new(roster_text(row.name), format!("{}\n\n{about}\nEdit Loadout changes it.", roster_text(row.effect)))
}

/// The loadout's cards show the army looked at, the armies wear their crests, dimmed where they are
/// not picked, a linked player their badge, and a small window only what it has room for.
#[allow(clippy::type_complexity)]
pub(crate) fn dress_war_room(
    online: Res<OnlineState>,
    lobby: Option<Res<LobbyState>>,
    icons: Option<Res<UiIconBank>>,
    windows: Query<&Window, With<bevy::window::PrimaryWindow>>,
    scale: Option<Res<UiScale>>,
    mut cards: Query<(&WarCard, &mut Skin, &mut Hint)>,
    mut pictures: Query<
        (&WarPicture, &mut ImageNode, &mut Node),
        (Without<ArmyCrest>, Without<M78Text>, Without<LinkedBadge>, Without<LadderPeek>),
    >,
    mut crests: Query<(&ArmyCrest, &mut ImageNode, &mut Node), (Without<M78Text>, Without<LinkedBadge>, Without<LadderPeek>)>,
    mut lines: Query<(&M78Text, &mut Node), (Without<LinkedBadge>, Without<LadderPeek>)>,
    mut badges: Query<&mut Node, (With<LinkedBadge>, Without<LadderPeek>)>,
    mut peeks: Query<&mut Node, With<LadderPeek>>,
    mut rails: Query<
        &mut Node,
        (With<Rail>, Without<LadderPeek>, Without<LinkedBadge>, Without<M78Text>, Without<ArmyCrest>, Without<WarPicture>),
    >,
) {
    if !online.automatch_open {
        return;
    }
    let bulletins = lobby.as_deref().map_or_else(Vec::new, |lobby| session_room::army_bulletins(lobby, online.faction()));
    let bulletin = |which: u8| which.checked_sub(3).and_then(|i| bulletins.get(usize::from(i)).copied());
    for (card, mut skin, mut hint) in &mut cards {
        skin.set_if_neq(Skin::Card(online.am_side()));
        // A commander has a card of their own (`commander_card`).
        hint.set_if_neq(bulletin(card.0).map_or_else(Hint::default, bulletin_hint));
    }
    for (crest, mut image, mut node) in &mut crests {
        let (army, picked) = match *crest {
            ArmyCrest::Card(i) => (LADDER_FACTIONS[usize::from(i)], chosen(&online, M78Button::AmFaction(i))),
            ArmyCrest::Title => (online.faction(), true),
        };
        let symbol = faction_crest_symbol(army, false);
        super::set_display(&mut node, icons.as_deref().is_some_and(|icons| icons.get(symbol).is_some()));
        if let Some(icons) = icons.as_deref() {
            apply_icon_symbol(&mut image, icons, Some(symbol));
        }
        let tint = Color::WHITE.with_alpha(if picked { 1.0 } else { 0.38 });
        if image.color != tint {
            image.color = tint;
        }
    }
    if let (Some(icons), Some(lobby)) = (icons, lobby) {
        for (picture, mut image, _) in &mut pictures {
            let commander = commander_on(&lobby, &online, WarCard(picture.0)).map(commander_portrait_symbol);
            apply_icon_symbol(&mut image, &icons, commander.or_else(|| bulletin(picture.0).map(|row| row.icon)));
        }
    }
    let height = windows.iter().next().map_or(ROOMY_H, |w| w.height() / scale.map_or(1.0, |s| s.0).max(0.01));
    let roomy = height >= ROOMY_H;
    let gap = Val::Px(RAIL_GAP[usize::from(height >= TIGHT_H)]);
    for mut node in &mut rails {
        if node.row_gap != gap {
            node.row_gap = gap;
        }
    }
    for (picture, _, mut node) in &mut pictures {
        let high = Val::Px(PORTRAIT[usize::from(roomy)]);
        if picture.0 < 3 && node.height != high {
            node.height = high;
        }
    }
    for (role, mut node) in &mut lines {
        match role {
            M78Text::AmBulletinEffect(_) => super::set_display(&mut node, roomy),
            M78Text::AmLeader(i) => {
                let there = *i == 0 || online.army_row(usize::from(*i)).is_some();
                super::set_display(&mut node, there && (roomy || *i < 3));
            }
            // An empty line takes no room.
            M78Text::AmNotice => super::set_display(&mut node, online.am_notice.is_some()),
            _ => {}
        }
    }
    for mut node in &mut peeks {
        super::set_display(&mut node, roomy || !online.searching());
    }
    for mut node in &mut badges {
        super::set_display(&mut node, online.steam_linked());
    }
}
