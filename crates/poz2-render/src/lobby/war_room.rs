//! The Automatch War Room: a whole screen to set a search up in, in three columns.
//!
//! Left what is searched for: any number of match sizes, players or the AI or both, and an army
//! for one side or for both, so the queue that pops first decides. In the middle what the player
//! brings: the commanders and bulletins of the army looked at, with their pictures and all they
//! do under the pointer, the maps struck from each size's queue, and the party and the friends
//! to fill it with ([`super::friends_ui`]).
//! Right where the player stands on the ladder, who waits in the queues, and the way in.
//!
//! The buttons and texts are [`super::online`]'s ([`M78Button`], [`M78Text`]), which also holds
//! what they are set to. A search goes on when the room is closed ([`super::search_bar`]).
//! Every army wears its retail crest ([`ArmyCrest`]).

use bevy::prelude::*;
use bevy::ui::FocusPolicy;
use poz2_net::{LADDER_FACTIONS, TeamSize, faction_label};
use poz2_sim::{RetailBulletin, RetailCommander};

use super::friends_ui::DOCK_H;
use super::hints::Hint;
use super::online::{
    LEADER_ROWS, M78Button, M78Layer, M78Text, OnlineState, STOP_BG, VETO_BUTTONS, check_button, chosen, spawn_ai_level_row, spawn_check_box,
    spawn_launch_now, spawn_link_steam, spawn_opponents,
};
use super::widgets::{button, button_as_high, row, text};
use super::{LobbyState, OptionsOpenButton, apply_icon_symbol, commander_portrait_symbol, faction_crest_symbol, roster_text, session_room, spawn_framed_picture};
use super::{BRASS, FIELD_BG, GO, GO_EDGE, MILITARY_BRASS, MUTED, PANEL_BG, PAPER, ROW_BG, STEEL_BG, STEEL_EDGE, spawn_atmosphere};
use crate::encyclopedia::BookButton;
use crate::gui::UiIconBank;
use crate::ui_chrome::{Chrome, Plate, Side};

/// Over the main menu, with the other windows of the lobby.
const WAR_ROOM_Z: i32 = 209;
/// Height of a map's button, in hundredths of the window's: all of them fit the smallest one.
const VETO_VH: f32 = 2.7;
/// What the vetoes can and cannot do.
const VETO_NOTE: &str = "Soft vetoes (3 per size) \u{2014} never blocks a match if all maps are struck.";
/// What the button to the Encyclopedia is for.
pub(crate) const BOOK_HINT: &str = "Browse unit stats, DPS & commanders while searching \u{2014} you'll be pulled into \
                                    the match automatically when found.";
/// From this height on (px) a bulletin's card has room for what it does. Below, the pointer
/// brings it up.
const ROOMY_H: f32 = 960.0;
const LEFT_W: f32 = 480.0;
const RIGHT_W: f32 = 400.0;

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

fn column(gap: f32) -> Node {
    Node { flex_direction: FlexDirection::Column, row_gap: Val::Px(gap), min_width: Val::Px(0.0), ..default() }
}

/// A dark sheet in a riveted steel frame.
fn sheet(parent: &mut ChildBuilder<'_>, node: Node, body: impl FnOnce(&mut ChildBuilder<'_>)) {
    let node = Node {
        width: Val::Percent(100.0),
        flex_shrink: 0.0,
        padding: UiRect::axes(Val::Px(17.0), Val::Px(15.0)),
        ..node
    };
    parent
        .spawn((node, Chrome::Plate(Plate::RivetedFrame), BackgroundColor(PANEL_BG), BorderColor(STEEL_EDGE)))
        .with_children(body);
}

pub(super) fn spawn_war_room(root: &mut ChildBuilder<'_>) {
    root.spawn((
        M78Layer::Automatch,
        Node {
            position_type: PositionType::Absolute,
            left: Val::Px(0.0),
            top: Val::Px(0.0),
            width: Val::Percent(100.0),
            height: Val::Percent(100.0),
            display: Display::None,
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
            // The friends' dock lies along the bottom edge.
            padding: UiRect::bottom(Val::Px(DOCK_H)),
            ..default()
        },
        BackgroundColor(STEEL_BG),
        ZIndex(WAR_ROOM_Z),
        GlobalZIndex(WAR_ROOM_Z),
        FocusPolicy::Block,
    ))
    .with_children(|screen| {
        spawn_atmosphere(screen);
        screen
            .spawn(Node { width: Val::Percent(97.0), max_width: Val::Px(1800.0), height: Val::Percent(97.0), ..column(9.0) })
            .with_children(|room| {
                spawn_header(room);
                room.spawn(Node {
                    width: Val::Percent(100.0),
                    column_gap: Val::Px(12.0),
                    align_items: AlignItems::FlexStart,
                    ..default()
                })
                .with_children(|cols| {
                    cols.spawn(Node { width: Val::Px(LEFT_W), flex_shrink: 0.0, ..column(9.0) }).with_children(spawn_search);
                    cols.spawn(Node { flex_grow: 1.0, flex_basis: Val::Px(0.0), ..column(9.0) }).with_children(spawn_kit);
                    cols.spawn(Node { width: Val::Px(RIGHT_W), flex_shrink: 0.0, ..column(9.0) }).with_children(spawn_launch);
                });
            });
    });
}

fn spawn_header(room: &mut ChildBuilder<'_>) {
    let node = Node {
        justify_content: JustifyContent::SpaceBetween,
        min_height: Val::Px(60.0),
        ..row(14.0)
    };
    sheet(room, node, |head| {
        text(head, "AUTOMATCH WAR ROOM", 30.0, MILITARY_BRASS, None, ());
        head.spawn(Node { flex_direction: FlexDirection::Row, align_items: AlignItems::Center, column_gap: Val::Px(14.0), ..default() })
            .with_children(|who| {
                // Only while there is something to link.
                who.spawn(Node { max_width: Val::Px(560.0), ..column(0.0) })
                    .with_children(|line| text(line, "", 13.0, MUTED, None, M78Text::AmIdentity));
                spawn_link_steam(who);
                // Back from the browser: ask whether it worked.
                button(who, M78Button::AmRefresh, "Refresh", (), Val::Px(84.0), 30.0, 13.0, ROW_BG, STEEL_EDGE);
                who.spawn((
                    LinkedBadge,
                    Node {
                        display: Display::None,
                        height: Val::Px(40.0),
                        align_items: AlignItems::Center,
                        padding: UiRect::horizontal(Val::Px(16.0)),
                        border: UiRect::all(Val::Px(1.0)),
                        ..default()
                    },
                    Chrome::Plate(Plate::SteelLit),
                    BackgroundColor(ROW_BG),
                    BorderColor(BRASS),
                ))
                .with_children(|badge| text(badge, "", 16.0, PAPER, None, M78Text::AmBadge));
            });
    });
}

// ---------------------------------------------------------------------------------------
// Left: what is searched for
// ---------------------------------------------------------------------------------------

fn spawn_search(col: &mut ChildBuilder<'_>) {
    sheet(col, column(8.0), |s| {
        text(s, "MATCH SIZES", 15.0, BRASS, None, ());
        s.spawn(row(6.0)).with_children(|r| {
            for (i, mode) in TeamSize::AUTOMATCH.into_iter().enumerate() {
                check_button(r, M78Button::AmMode(i as u8), mode.label(), Val::Px(106.0), 42.0, 17.0);
            }
        });
        text(s, "Tick as many as you like: the first match found is yours.", 12.0, MUTED, None, ());
        text(s, "OPPONENTS", 15.0, BRASS, None, ());
        s.spawn(row(6.0)).with_children(spawn_opponents);
        s.spawn(Node { flex_wrap: FlexWrap::Wrap, ..column(4.0) }).with_children(spawn_ai_level_row);
    });
    for (side, label) in [(Side::Allies, "Search as Allies"), (Side::Axis, "Search as Axis")] {
        sheet(col, column(8.0), |s| {
            s.spawn(Node { justify_content: JustifyContent::SpaceBetween, ..row(10.0) }).with_children(|r| {
                check_button(r, M78Button::AmSide(side), label, Val::Px(210.0), 42.0, 16.0);
                text(r, "", 15.0, GO_EDGE, None, M78Text::AmSelected(side));
            });
            s.spawn(row(8.0)).with_children(|r| {
                for (i, code) in LADDER_FACTIONS.into_iter().enumerate().filter(|(_, code)| Side::of(code) == side) {
                    spawn_army_card(r, i as u8, code, side);
                }
            });
        });
    }
    text(col, "With both sides on, the queue that pops first decides which of your two armies you play.", 12.0, MUTED, None, ());
}

fn spawn_army_card(r: &mut ChildBuilder<'_>, i: u8, code: &str, side: Side) {
    let node = Node {
        flex_grow: 1.0,
        flex_basis: Val::Px(0.0),
        min_width: Val::Px(0.0),
        height: Val::Px(74.0),
        align_items: AlignItems::Center,
        column_gap: Val::Px(8.0),
        padding: UiRect { left: Val::Px(12.0), right: Val::Px(6.0), top: Val::Px(6.0), bottom: Val::Px(2.0) },
        ..default()
    };
    let kind = M78Button::AmFaction(i);
    r.spawn((Button, kind, node, Chrome::Slot(side), BackgroundColor(ROW_BG), BorderColor(STEEL_EDGE), FocusPolicy::Block))
        .with_children(|card| {
            spawn_crest(card, ArmyCrest::Card(i), 48.0);
            text(card, faction_label(code), 17.0, PAPER, None, M78Text::AmFactionName(i));
            // In the corner, clear of the name, which has the width of the card to itself.
            let corner = Node {
                position_type: PositionType::Absolute,
                right: Val::Px(7.0),
                top: Val::Px(7.0),
                ..default()
            };
            card.spawn((corner, PickingBehavior::IGNORE)).with_children(|corner| spawn_check_box(corner, kind));
        });
}

fn spawn_crest(parent: &mut ChildBuilder<'_>, crest: ArmyCrest, size: f32) {
    let node = Node { width: Val::Px(size), height: Val::Px(size), flex_shrink: 0.0, display: Display::None, ..default() };
    parent.spawn((crest, ImageNode::default(), node, FocusPolicy::Pass, PickingBehavior::IGNORE));
}

// ---------------------------------------------------------------------------------------
// Middle: what the player brings
// ---------------------------------------------------------------------------------------

fn spawn_kit(col: &mut ChildBuilder<'_>) {
    sheet(col, column(10.0), |s| {
        s.spawn(row(8.0)).with_children(|r| {
            spawn_crest(r, ArmyCrest::Title, 30.0);
            text(r, "", 17.0, BRASS, None, M78Text::AmArmyTitle);
            r.spawn(Node { flex_grow: 1.0, ..default() });
            for (side, label) in [(Side::Allies, "Allies"), (Side::Axis, "Axis")] {
                button(r, M78Button::AmTab(side), label, (), Val::Px(68.0), 30.0, 14.0, ROW_BG, STEEL_EDGE);
            }
            button(r, M78Button::AmLoadout, "Edit Loadout", (), Val::Px(116.0), 30.0, 14.0, ROW_BG, BRASS);
        });
        cards(s, 0, 56.0, |card, i| text(card, "", 14.0, PAPER, None, M78Text::AmCommander(i)));
        cards(s, 3, 44.0, |card, i| text(card, "", 13.0, PAPER, None, M78Text::AmBulletin(i)));
    });
    sheet(col, column(6.0), |s| {
        s.spawn(row(6.0)).with_children(|r| {
            text(r, "Map vetoes", 15.0, BRASS, None, M78Text::AmVetoTitle);
            r.spawn(Node { flex_grow: 1.0, ..default() });
            for (i, mode) in TeamSize::AUTOMATCH.into_iter().enumerate() {
                button(r, M78Button::AmVetoTab(i as u8), mode.label(), (), Val::Px(62.0), 26.0, 13.0, ROW_BG, STEEL_EDGE);
            }
        });
        // Three beside each other: a map's name fits the smallest window.
        let columns =
            Node { flex_wrap: FlexWrap::Wrap, column_gap: Val::Px(5.0), row_gap: Val::Px(3.0), ..default() };
        s.spawn(columns).with_children(|grid| {
            for i in 0..VETO_BUTTONS as u8 {
                let (kind, name) = (M78Button::AmVeto(i), M78Text::AmVeto(i));
                button_as_high(grid, kind, "", name, Val::Percent(32.5), Val::Vh(VETO_VH), 12.0, ROW_BG, STEEL_EDGE);
            }
        });
        text(s, VETO_NOTE, 12.0, MUTED, None, ());
    });
    sheet(col, column(6.0), super::friends_ui::spawn_party_strip);
}

/// Three cards beside each other from `first` on, each a picture `size` high and a name.
fn cards(s: &mut ChildBuilder<'_>, first: u8, size: f32, name: impl Fn(&mut ChildBuilder<'_>, u8)) {
    let kind = if first == 0 { "COMMANDER" } else { "BULLETIN" };
    s.spawn(Node { align_items: AlignItems::Stretch, ..row(7.0) }).with_children(|r| {
        for i in 0..3 {
            let which = first + i;
            r.spawn((
                WarCard(which),
                Hint::default(),
                Interaction::default(),
                Node {
                    flex_grow: 1.0,
                    flex_basis: Val::Px(0.0),
                    padding: UiRect { left: Val::Px(9.0), right: Val::Px(6.0), top: Val::Px(8.0), bottom: Val::Px(6.0) },
                    ..column(3.0)
                },
                Chrome::Slot(Side::Neutral),
                BackgroundColor(FIELD_BG),
                BorderColor(STEEL_EDGE),
            ))
            .with_children(|card| {
                card.spawn(row(7.0)).with_children(|line| {
                    spawn_framed_picture(line, WarPicture(which), size);
                    line.spawn(Node { flex_grow: 1.0, flex_basis: Val::Px(0.0), ..column(2.0) }).with_children(|words| {
                        text(words, &format!("{kind} {}", i + 1), 10.0, MUTED, None, ());
                        name(words, i);
                    });
                });
                if first > 0 {
                    text(card, "", 12.0, MUTED, None, M78Text::AmBulletinEffect(i));
                }
            });
        }
    });
}

// ---------------------------------------------------------------------------------------
// Right: where the player stands, who waits, and the way in
// ---------------------------------------------------------------------------------------

fn spawn_launch(col: &mut ChildBuilder<'_>) {
    sheet(col, column(3.0), |s| {
        text(s, "YOUR STANDING", 13.0, MUTED, None, ());
        s.spawn(row(16.0)).with_children(|r| {
            text(r, "", 42.0, GO_EDGE, None, M78Text::AmPosition);
            r.spawn(Node { flex_grow: 1.0, flex_basis: Val::Px(0.0), ..column(2.0) }).with_children(|lines| {
                text(lines, "", 20.0, PAPER, None, M78Text::AmStanding);
                text(lines, "", 13.0, BRASS, None, M78Text::AmRank);
            });
        });
        for i in 0..LEADER_ROWS as u8 {
            text(s, "", 12.0, PAPER, None, M78Text::AmLeader(i));
        }
    });
    sheet(col, column(4.0), |s| {
        s.spawn(row(4.0)).with_children(|head| {
            text(head, "LIVE QUEUES", 13.0, BRASS, Some(98.0), ());
            for label in ["Allies", "Axis", "Flex"] {
                text(head, label, 13.0, MUTED, Some(84.0), ());
            }
        });
        for (i, mode) in TeamSize::AUTOMATCH.into_iter().enumerate() {
            s.spawn(row(4.0)).with_children(|line| {
                text(line, mode.label(), 16.0, PAPER, Some(98.0), ());
                for col in 0..3 {
                    text(line, "-", 16.0, MUTED, Some(84.0), M78Text::AmPulse { row: i as u8, col });
                }
            });
        }
        text(s, "Flex plays either side. Whoever searches several sizes is counted in each.", 11.0, MUTED, None, ());
    });
    sheet(col, column(8.0), |s| {
        text(s, "", 14.0, GO_EDGE, None, M78Text::AmNotice);
        text(s, "", 13.0, PAPER, None, M78Text::AmStatus);
        let full = Val::Percent(100.0);
        button(s, M78Button::AmFind, "FIND MATCH", (), full, 64.0, 26.0, GO, GO_EDGE);
        button(s, M78Button::AmCancel, "CANCEL SEARCH", (), full, 64.0, 24.0, STOP_BG, GO_EDGE);
        spawn_launch_now(s);
        s.spawn(row(8.0)).with_children(|r| {
            text(r, "", 12.0, MUTED, None, M78Text::AmServer);
            r.spawn(Node { flex_grow: 1.0, ..default() });
            button(r, M78Button::AmServer, "Next Server", (), Val::Px(110.0), 28.0, 12.0, ROW_BG, STEEL_EDGE);
        });
    });
    let full = Val::Percent(100.0);
    let book = (BookButton::Open, Hint::line(BOOK_HINT));
    button(col, book, "Browse Encyclopedia", (), full, 42.0, 16.0, ROW_BG, BRASS);
    col.spawn(row(8.0)).with_children(|ways| {
        let half = Val::Percent(50.0);
        button(ways, M78Button::CloseAutomatch, "Main Menu", (), half, 42.0, 16.0, ROW_BG, STEEL_EDGE);
        button(ways, OptionsOpenButton, "Options", (), half, 42.0, 16.0, ROW_BG, STEEL_EDGE);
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

/// The loadout's cards show the army looked at in its colour, the armies wear their crests, dimmed
/// where they are not picked, and a linked player their badge.
#[allow(clippy::type_complexity)]
pub(crate) fn dress_war_room(
    online: Res<OnlineState>,
    lobby: Option<Res<LobbyState>>,
    icons: Option<Res<UiIconBank>>,
    windows: Query<&Window, With<bevy::window::PrimaryWindow>>,
    scale: Option<Res<UiScale>>,
    mut cards: Query<(&WarCard, &mut Chrome, &mut Hint)>,
    mut pictures: Query<(&WarPicture, &mut ImageNode), Without<ArmyCrest>>,
    mut crests: Query<(&ArmyCrest, &mut ImageNode, &mut Node), (Without<M78Text>, Without<LinkedBadge>)>,
    mut effects: Query<(&M78Text, &mut Node), Without<LinkedBadge>>,
    mut badges: Query<&mut Node, With<LinkedBadge>>,
) {
    if !online.automatch_open {
        return;
    }
    let bulletins = lobby.as_deref().map_or_else(Vec::new, |lobby| session_room::army_bulletins(lobby, online.faction()));
    let bulletin = |which: u8| which.checked_sub(3).and_then(|i| bulletins.get(usize::from(i)).copied());
    for (card, mut chrome, mut hint) in &mut cards {
        chrome.set_if_neq(Chrome::Slot(online.am_side()));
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
        let tint = Color::WHITE.with_alpha(if picked { 1.0 } else { 0.45 });
        if image.color != tint {
            image.color = tint;
        }
    }
    if let (Some(icons), Some(lobby)) = (icons, lobby) {
        for (picture, mut image) in &mut pictures {
            let commander = commander_on(&lobby, &online, WarCard(picture.0)).map(commander_portrait_symbol);
            apply_icon_symbol(&mut image, &icons, commander.or_else(|| bulletin(picture.0).map(|row| row.icon)));
        }
    }
    let height = windows.iter().next().map_or(ROOMY_H, |w| w.height() / scale.map_or(1.0, |s| s.0).max(0.01));
    for (role, mut node) in &mut effects {
        if matches!(role, M78Text::AmBulletinEffect(_)) {
            super::set_display(&mut node, height >= ROOMY_H);
        }
    }
    for mut node in &mut badges {
        super::set_display(&mut node, online.steam_linked());
    }
}
