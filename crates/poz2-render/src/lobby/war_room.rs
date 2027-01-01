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
use poz2_net::{AI_BRACKETS, LADDER_FACTIONS, TeamSize, ai_bracket, faction_label};
use poz2_sim::{RetailBulletin, RetailCommander};

use super::friends_ui::DOCK_H;
use super::hints::{Hint, HintClearance};
use super::online::{AiLevelRow, LEADER_ROWS, M78Button, M78Layer, M78Text, OnlineState, chosen};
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
use crate::ui_theme::{DarkGround, DisplayFit, Face, Skin, ThemeRoot, ThemedButton, Veil};

/// Over the main menu, with the other windows of the lobby.
pub(super) const WAR_ROOM_Z: i32 = 209;
/// What the button to the Encyclopedia is for.
pub(crate) const BOOK_HINT: &str = "Browse unit stats, DPS & commanders while searching \u{2014} you'll be pulled into \
                                    the match automatically when found.";
const SIZES_HINT: &str = "Tick as many as you like: the first match found is yours.";
const SIDES_HINT: &str = "With both sides on, the queue that pops first decides which side you play.";
const ARMIES_HINT: &str = "Tick several armies of a side to play one of them at random, with its own loadout.";
const KIT_HINT: &str = "Show what you bring as";
const RANKS_HINT: &str = "Tick as many as you like: the AI's rank is drawn from them when the match is made.";
const RANK_HINT: &str = "Click a rank to play that one alone, then another for every rank between the two.";
const PULSE_HINT: &str = "Flex plays either side. Whoever searches several sizes is counted in each.";
/// From this height on (px) a bulletin's card has room for what it does, and the ladder for
/// more names, with a search running over it and everything on. Below, the pointer brings a
/// bulletin up.
const ROOMY_H: f32 = 1036.0;
/// Below this height the parts of a rail stand closer.
const TIGHT_H: f32 = 800.0;
/// Between the parts of a rail: under [`TIGHT_H`], under [`ROOMY_H`], and from there on.
const RAIL_GAP: [f32; 3] = [5.0, 11.0, 13.0];
/// The left rail in a small window and in one with room for a large one.
const LEFT_W: [f32; 2] = [440.0, 560.0];
/// A window as high as [`ROOMY_H`] has the large left rail from this width on (px).
const ROOMY_W: f32 = 1700.0;
const RIGHT_W: f32 = 480.0;
/// How far the dark reaches in from the side of a rail, and from the top.
const LEFT_VEIL: [f32; 2] = [770.0, 960.0];
const RIGHT_VEIL: f32 = 830.0;
const TOP_VEIL: f32 = 330.0;
const BAR_H: f32 = 56.0;
/// The metal of the way in.
const CTA_H: f32 = 62.0;
/// Room between a rail and the window's edge.
const EDGE: f32 = 16.0;
const CREST: [f32; 2] = [70.0, 100.0];
/// An army's card: four stand beside each other in the rail.
const ARMY_W: [f32; 2] = [96.0, 126.0];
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

/// An army's crest: on the card of army `0..5` of the ladder's, on the button that shows its kit, or
/// beside the title of the kit when there is only one. Without the game's pictures it takes no room.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ArmyCrest {
    Card(u8),
    Kit(u8),
    Title,
}

/// The tick in the corner of an army's card.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ArmyTick(pub u8);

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

/// What a part of the left rail measures in a small window and in one with room for a large rail,
/// px. It is spawned in the first.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub(crate) enum ByRoom {
    Width([f32; 2]),
    Height([f32; 2]),
    Size([f32; 2], [f32; 2]),
    Letters([f32; 2]),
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
        let shade = Node { position_type: PositionType::Absolute, width: Val::Px(LEFT_VEIL[0]), height: Val::Percent(100.0), ..default() };
        screen
            .spawn((shade, ByRoom::Width(LEFT_VEIL), FocusPolicy::Pass, Pickable::IGNORE))
            .with_children(|shade| Veil::Left.spawn(shade, Val::Percent(100.0)));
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
                rail(rails, Rail::Launch, [RIGHT_W; 2], spawn_launch);
            });
    });
}

/// A column from the bar down to the dock. What a player does last stands at its foot.
fn rail(rails: &mut ChildSpawnerCommands<'_>, which: Rail, width: [f32; 2], body: impl FnOnce(&mut ChildSpawnerCommands<'_>)) {
    let node = Node { width: Val::Px(width[0]), max_height: Val::Percent(100.0), padding: UiRect::axes(Val::Px(18.0), Val::Px(14.0)), ..column(RAIL_GAP[2]) };
    let flat = (BackgroundColor(Color::NONE), BorderColor::all(Color::NONE));
    rails.spawn((Skin::Rail, node, flat, which, ByRoom::Width(width))).with_children(body);
}

/// The heading of a part of a rail.
fn heading(parent: &mut ChildSpawnerCommands<'_>, title: &str) {
    text(parent, title, 15.0, BRASS, None, Face::Display);
}

/// One of several choices beside each other; they share the width.
pub(crate) fn segment(r: &mut ChildSpawnerCommands<'_>, kind: impl Bundle, label: &str, width: Val, height: f32, size: f32) {
    segment_as(r, kind, label, (), width, height, size);
}

/// [`segment`] with a caption that carries `role`.
pub(crate) fn segment_as(r: &mut ChildSpawnerCommands<'_>, kind: impl Bundle, label: &str, role: impl Bundle, width: Val, height: f32, size: f32) {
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
    r.spawn((Button, kind, ThemedButton::Segment, node, flat)).with_children(|b| caption(b, label, size, role));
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

/// A [`segment`] of the left rail. Without a `width` those beside each other share it.
fn tab(r: &mut ChildSpawnerCommands<'_>, kind: impl Bundle, label: &str, width: Option<[f32; 2]>, height: [f32; 2], size: [f32; 2]) {
    let (measure, wide) = match width {
        Some(width) => (ByRoom::Size(width, height), Val::Px(width[0])),
        None => (ByRoom::Height(height), Val::Auto),
    };
    segment_as(r, (kind, measure), label, ByRoom::Letters(size), wide, height[0], size[0]);
}

/// Air between two groups of the left rail, the first to go where there is little.
fn air(rail: &mut ChildSpawnerCommands<'_>, height: [f32; 2]) {
    rail.spawn((Node { height: Val::Px(height[0]), flex_shrink: 1.0, min_height: Val::Px(0.0), ..default() }, ByRoom::Height(height)));
}

/// The switches of a bracket of the AI's ranks, and its ranks one by one, in a small window and in
/// one with room.
const BRACKET_H: [f32; 2] = [28.0, 38.0];
const RANK_H: [f32; 2] = [22.0, 30.0];
/// Between the brackets, between them and their ranks, and between those.
const RANKS_GAP: f32 = 2.0;
const RANKS_H: [f32; 2] = [BRACKET_H[0] + RANKS_GAP + RANK_H[0], BRACKET_H[1] + RANKS_GAP + RANK_H[1]];

/// The ranks of the AI to draw from: a switch for each bracket of five, and under it, like the marks
/// of a scale, those five by themselves. In a large window they are larger where that is `roomy`.
pub(crate) fn spawn_ranks(r: &mut ChildSpawnerCommands<'_>, roomy: bool) {
    let by = |sizes: [f32; 2]| if roomy { sizes } else { [sizes[0]; 2] };
    for at in 0..AI_BRACKETS {
        let (ranks, hint) = (ai_bracket(at), (Hint::line(RANKS_HINT), HintClearance(RANKS_GAP + by(RANK_H)[1])));
        let node = Node { flex_grow: 1.0, flex_basis: Val::Px(0.0), ..column(RANKS_GAP) };
        r.spawn(node).with_children(|bracket| {
            let label = format!("{}\u{2013}{}", ranks.start(), ranks.end());
            let kind = (M78Button::AmAiBracket(at as u8), hint);
            bracket.spawn(row(0.0)).with_children(|r| tab(r, kind, &label, None, by(BRACKET_H), by([17.0, 23.0])));
            bracket.spawn(row(RANKS_GAP)).with_children(|r| ranks.for_each(|rank| spawn_rank(r, rank, by(RANK_H), by([13.0, 17.0]))));
        });
    }
}

/// One mark of the scale.
fn spawn_rank(r: &mut ChildSpawnerCommands<'_>, rank: u8, height: [f32; 2], letters: [f32; 2]) {
    let node = Node {
        flex_grow: 1.0,
        flex_basis: Val::Px(0.0),
        min_width: Val::Px(0.0),
        height: Val::Px(height[0]),
        justify_content: JustifyContent::Center,
        align_items: AlignItems::Center,
        border: UiRect::bottom(Val::Px(2.0)),
        ..default()
    };
    let flat = (BackgroundColor(ROW_BG), BorderColor::all(STEEL_EDGE), FocusPolicy::Block);
    let mark = (Button, M78Button::AmAiRank(rank), Hint::line(RANK_HINT), ThemedButton::Crest, ByRoom::Height(height));
    r.spawn((mark, node, flat))
        .with_children(|b| text(b, &rank.to_string(), letters[0], PAPER, None, (Face::Strong, ByRoom::Letters(letters))));
}

fn spawn_search(rail: &mut ChildSpawnerCommands<'_>) {
    rail.spawn(row(4.0)).with_children(|r| {
        for (i, mode) in TeamSize::AUTOMATCH.into_iter().enumerate() {
            tab(r, (M78Button::AmMode(i as u8), Hint::line(SIZES_HINT)), mode.label(), None, [52.0, 72.0], [32.0, 44.0]);
        }
    });
    rail.spawn(row(4.0)).with_children(|r| {
        for (vs_ai, label, width) in [(false, "PLAYERS", [100.0, 136.0]), (true, "VS AI", [80.0, 108.0])] {
            tab(r, M78Button::AmOpponents(vs_ai), label, Some(width), [36.0, 48.0], [20.0, 27.0]);
        }
        grow(r);
        let level = [15.0, 19.0];
        r.spawn((AiLevelRow, Node { display: Display::None, ..default() })).with_children(|line| {
            text(line, "", level[0], MUTED, None, (M78Text::AmAiLevel, Face::Strong, ByRoom::Letters(level)));
        });
    });
    // Its place is kept while no AI is asked for, so nothing under it moves.
    rail.spawn((Node { height: Val::Px(RANKS_H[0]), ..row(0.0) }, ByRoom::Height(RANKS_H))).with_children(|place| {
        place.spawn((AiLevelRow, Node { display: Display::None, ..row(RANKS_GAP) })).with_children(|r| spawn_ranks(r, true));
    });
    for (side, label, width) in [(Side::Allies, "ALLIES", [84.0, 116.0]), (Side::Axis, "AXIS", [64.0, 88.0])] {
        air(rail, [0.0, 12.0]);
        rail.spawn(row(10.0)).with_children(|r| {
            tab(r, (M78Button::AmSide(side), Hint::line(SIDES_HINT)), label, Some(width), [34.0, 46.0], [20.0, 28.0]);
            grow(r);
            let picked = [15.0, 20.0];
            text(r, "", picked[0], GO_EDGE, None, (M78Text::AmSelected(side), Face::Strong, ByRoom::Letters(picked)));
        });
        // As many armies as the ladder knows: a side with more of them wraps, into the room over
        // the squad.
        rail.spawn((ArmyStrip(side), Node { flex_wrap: FlexWrap::Wrap, row_gap: Val::Px(6.0), ..row(6.0) })).with_children(|strip| {
            for (i, code) in LADDER_FACTIONS.into_iter().enumerate().filter(|(_, code)| Side::of(code) == side) {
                spawn_army(strip, i as u8, code);
            }
        });
    }
    // The squad stands at the foot of the rail, whatever is above.
    grow(rail);
    super::friends_ui::spawn_squad_strip(rail);
}

/// The crests of a side.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ArmyStrip(pub Side);

fn spawn_army(strip: &mut ChildSpawnerCommands<'_>, i: u8, code: &str) {
    let node = Node {
        width: Val::Px(ARMY_W[0]),
        flex_shrink: 0.0,
        align_items: AlignItems::Center,
        padding: UiRect::axes(Val::Px(4.0), Val::Px(6.0)),
        border: UiRect::bottom(Val::Px(3.0)),
        ..column(3.0)
    };
    let flat = (BackgroundColor(ROW_BG), BorderColor::all(STEEL_EDGE), FocusPolicy::Block);
    let name = [15.0, 20.0];
    let card = (Button, M78Button::AmFaction(i), Hint::line(ARMIES_HINT), ThemedButton::Crest, ByRoom::Width(ARMY_W));
    strip.spawn((card, node, flat)).with_children(|army| {
        spawn_tick(army, i);
        spawn_crest(army, ArmyCrest::Card(i), CREST);
        text(army, faction_label(code), name[0], PAPER, None, (M78Text::AmFactionName(i), Face::Strong, ByRoom::Letters(name)));
    });
}

/// A box to tick, empty or filled: several armies of a side may be.
fn spawn_tick(card: &mut ChildSpawnerCommands<'_>, i: u8) {
    let node = Node {
        position_type: PositionType::Absolute,
        top: Val::Px(5.0),
        right: Val::Px(5.0),
        width: Val::Px(14.0),
        height: Val::Px(14.0),
        padding: UiRect::all(Val::Px(2.0)),
        border: UiRect::all(Val::Px(1.0)),
        ..default()
    };
    let flat = (BackgroundColor(Color::BLACK.with_alpha(0.45)), BorderColor::all(MUTED));
    card.spawn((node, flat, FocusPolicy::Pass, Pickable::IGNORE)).with_children(|tick| {
        let fill = Node { width: Val::Percent(100.0), height: Val::Percent(100.0), ..default() };
        tick.spawn((ArmyTick(i), fill, BackgroundColor(GO_EDGE), FocusPolicy::Pass, Pickable::IGNORE));
    });
}

fn spawn_crest(parent: &mut ChildSpawnerCommands<'_>, crest: ArmyCrest, size: [f32; 2]) {
    let node = Node { width: Val::Px(size[0]), height: Val::Px(size[0]), flex_shrink: 0.0, display: Display::None, ..default() };
    parent.spawn((crest, ByRoom::Size(size, size), ImageNode::default(), node, FocusPolicy::Pass, Pickable::IGNORE));
}

// ---------------------------------------------------------------------------------------
// Right: what the player brings, who waits, and the way in
// ---------------------------------------------------------------------------------------

fn spawn_launch(rail: &mut ChildSpawnerCommands<'_>) {
    rail.spawn(row(8.0)).with_children(|r| {
        spawn_crest(r, ArmyCrest::Title, [30.0; 2]);
        text(r, "", 20.0, BRASS, None, M78Text::AmArmyTitle);
        grow(r);
        r.spawn(Node { width: Val::Auto, ..row(2.0) }).with_children(spawn_kits);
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

/// Whose kit is shown: a crest for every army ticked, the Allies first.
fn spawn_kits(kits: &mut ChildSpawnerCommands<'_>) {
    for side in [Side::Allies, Side::Axis] {
        for (i, code) in LADDER_FACTIONS.into_iter().enumerate().filter(|(_, code)| Side::of(code) == side) {
            let i = i as u8;
            let node = Node {
                width: Val::Px(36.0),
                height: Val::Px(30.0),
                flex_shrink: 0.0,
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                border: UiRect::bottom(Val::Px(3.0)),
                overflow: Overflow::clip(),
                ..default()
            };
            let flat = (BackgroundColor(ROW_BG), BorderColor::all(STEEL_EDGE), FocusPolicy::Block);
            let hint = Hint::line(&format!("{KIT_HINT} {}.", faction_label(code)));
            kits.spawn((Button, M78Button::AmKit(i), hint, ThemedButton::Segment, node, flat)).with_children(|kit| {
                spawn_crest(kit, ArmyCrest::Kit(i), [24.0; 2]);
                text(kit, "", 12.0, PAPER, None, (M78Text::AmKitName(i), Face::Strong));
            });
        }
    }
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

/// The window in the pixels of the interface.
fn canvas(windows: &Query<&Window, With<bevy::window::PrimaryWindow>>, scale: Option<Res<UiScale>>) -> Vec2 {
    let scale = scale.map_or(1.0, |s| s.0).max(0.01);
    windows.iter().next().map_or(Vec2::new(ROOMY_W, ROOMY_H), |w| Vec2::new(w.width(), w.height()) / scale)
}

/// The left rail is as large as the window has room for.
#[allow(clippy::type_complexity)]
pub(crate) fn size_left_rail(
    windows: Query<&Window, With<bevy::window::PrimaryWindow>>,
    scale: Option<Res<UiScale>>,
    mut boxes: Query<(&ByRoom, &mut Node)>,
    mut letters: Query<(&ByRoom, &mut TextFont, Option<&mut LobbyLabelFit>, Option<&mut DisplayFit>)>,
) {
    let window = canvas(&windows, scale);
    let which = usize::from(window.y >= ROOMY_H && window.x >= ROOMY_W);
    for (measure, mut node) in &mut boxes {
        let (width, height) = match *measure {
            ByRoom::Width(width) => (Val::Px(width[which]), node.height),
            ByRoom::Height(height) => (node.width, Val::Px(height[which])),
            ByRoom::Size(width, height) => (Val::Px(width[which]), Val::Px(height[which])),
            ByRoom::Letters(_) => continue,
        };
        if (node.width, node.height) != (width, height) {
            (node.width, node.height) = (width, height);
        }
    }
    for (measure, mut font, fit, worn) in &mut letters {
        let ByRoom::Letters(size) = *measure else { continue };
        let size = size[which];
        // A caption that shrinks to its button is told the size it may have there.
        if let Some(mut worn) = worn {
            if worn.0 != size {
                worn.0 = size;
            }
        } else if let Some(mut fit) = fit {
            if fit.base != size {
                fit.base = size;
            }
        } else if font.font_size != FontSize::Px(size) {
            font.font_size = FontSize::Px(size);
        }
    }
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
    mut ticks: Query<(&ArmyTick, &mut Visibility)>,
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
    let several = online.ticked_armies().len() > 1;
    let pictured = LADDER_FACTIONS
        .map(|army| icons.as_deref().is_some_and(|icons| icons.get(faction_crest_symbol(army, false)).is_some()));
    for (tick, mut fill) in &mut ticks {
        let on = if chosen(&online, M78Button::AmFaction(tick.0)) { Visibility::Inherited } else { Visibility::Hidden };
        fill.set_if_neq(on);
    }
    for (crest, mut image, mut node) in &mut crests {
        let (army, picked) = match *crest {
            ArmyCrest::Card(i) => (LADDER_FACTIONS[usize::from(i)], chosen(&online, M78Button::AmFaction(i))),
            ArmyCrest::Kit(i) => (LADDER_FACTIONS[usize::from(i)], chosen(&online, M78Button::AmKit(i))),
            ArmyCrest::Title => (online.faction(), true),
        };
        let symbol = faction_crest_symbol(army, false);
        let needed = *crest != ArmyCrest::Title || !several;
        super::set_display(&mut node, needed && icons.as_deref().is_some_and(|icons| icons.get(symbol).is_some()));
        if let Some(icons) = icons.as_deref() {
            apply_icon_symbol(&mut image, icons, Some(symbol));
        }
        let faint = if matches!(crest, ArmyCrest::Kit(_)) { 0.6 } else { 0.38 };
        let tint = Color::WHITE.with_alpha(if picked { 1.0 } else { faint });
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
    let height = canvas(&windows, scale).y;
    let roomy = height >= ROOMY_H;
    let gap = Val::Px(RAIL_GAP[usize::from(height >= TIGHT_H) + usize::from(roomy)]);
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
            M78Text::AmKitName(i) => super::set_display(&mut node, !pictured[usize::from(*i)]),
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
