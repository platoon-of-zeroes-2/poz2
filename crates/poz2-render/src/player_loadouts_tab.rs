//! The Players tab: who is in the match and what they brought.
//!
//! For every player of both teams it shows the army, and the three commanders and three intel
//! bulletins they equipped. Retail prints the loadouts on the loading screen, so they are fair
//! to show in any match. Which commander a player went on to pick shows for the viewer's own
//! side, and for everybody in a replay or to a spectator. In an online match a
//! rank badge stands beside each name, a click on the name opens the player's card, and a bar
//! compares both teams.
//!
//! **What it must not show.** An enemy's bank, army, production and pick of commander are
//! secret in a live match. [`LoadoutCard`] has no field for the first three and is told of the
//! last only where the viewer may know it, so this tab cannot leak them; the
//! caster overlay ([`crate::observer_hud`]) is where a replay or spectator sees those.

use bevy::prelude::*;
use bevy::ui::FocusPolicy;
use poz2_net::SlotController;
use poz2_sim::{PlayerState, RetailBulletin, RetailCommander};

use crate::SimResource;
use crate::gui::{self, PauseMenuState, UiIconBank};
use crate::input::{PlayerControlState, claim_ui_pointer, handle_player_rts_input};
use crate::lobby::LobbyState;
use crate::player_cards::{OddsBar, PlayerCardRegistry, PlayerCardView, PlayerNameLink, compact_badge_text, spawn_odds_bar};
use crate::observer_hud::{
    HudChip, ObserverHud, ReplayNames, STRIPS, ViewerMode, bare_key, in_match, seat_color, seats_by_side, set_picture,
    set_text, spawn_line, spawn_picture, viewer_seat_is_ai, viewer_seat_name,
};
use crate::player_names::SeatPilot;
use crate::ui_button::{Button, Interaction};
use crate::postgame::{clip_chars, faction_crest_symbol};

/// Shows or hides the tab.
pub const LOADOUTS_KEY: KeyCode = KeyCode::KeyL;

/// Commanders, and bulletins, a player brings.
const LOADOUT: usize = 3;
/// Above the HUD and its hints, below the pause menu and every dialog.
const LOADOUTS_Z: i32 = 120;
const PANEL_W: f32 = 1448.0;
const CARD_W: f32 = 706.0;
const CELL_W: f32 = 226.0;

const WINDOW_BG: Color = Color::srgba(0.045, 0.055, 0.065, 0.97);
const CARD_BG: Color = Color::srgba(0.10, 0.115, 0.13, 0.92);
const CELL_BG: Color = Color::srgba(0.0, 0.0, 0.0, 0.35);
const ACTIVE_BG: Color = Color::srgba(0.42, 0.32, 0.10, 0.90);
const EDGE: Color = Color::srgb(0.62, 0.58, 0.40);
const GOLD: Color = Color::srgb(0.98, 0.82, 0.32);
const TEXT: Color = Color::srgb(0.90, 0.92, 0.90);
const DIM: Color = Color::srgb(0.62, 0.66, 0.68);

/// Whether the tab is open.
#[derive(Resource, Debug, Default)]
pub struct LoadoutsTab {
    pub open: bool,
}

/// A commander as the tab draws it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CommanderBadge {
    pub name: &'static str,
    pub icon: &'static str,
}

impl From<&'static RetailCommander> for CommanderBadge {
    fn from(row: &'static RetailCommander) -> Self {
        Self { name: row.name, icon: row.portrait_icon }
    }
}

/// An intel bulletin as the tab draws it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BulletinBadge {
    pub name: &'static str,
    pub effect: &'static str,
    pub icon: &'static str,
}

/// The commander `player` has picked for this match, if any.
pub fn commander_badge(player: &PlayerState) -> Option<CommanderBadge> {
    let retail = player.active_retail_commander.and_then(RetailCommander::by_server_id);
    retail.or_else(|| player.commander.map(|id| id.retail())).map(CommanderBadge::from)
}

/// Everything the tab tells about one player.
#[derive(Debug, Clone, PartialEq)]
pub struct LoadoutCard {
    pub name: String,
    /// Whether the AI plays for them, and whether they are still there.
    pub pilot: SeatPilot,
    /// The name a person plays under, `None` for a computer and in a replay.
    pub player: Option<String>,
    pub color: Color,
    pub crest: &'static str,
    pub faction: &'static str,
    /// The three they brought, in loadout order.
    pub commanders: [Option<CommanderBadge>; LOADOUT],
    /// The one they picked. `None` as well when the viewer may not know.
    pub active: Option<CommanderBadge>,
    /// An enemy's pick is their secret until their abilities give it away.
    pub secret_pick: bool,
    pub bulletins: [Option<BulletinBadge>; LOADOUT],
}

impl LoadoutCard {
    fn read(sim: &SimResource, index: usize, replay: Option<&ReplayNames>, sees_everything: bool) -> Self {
        let player = &sim.world.players[index];
        let ours = sim.world.players.get(usize::from(sim.local_player_id)).is_some_and(|p| p.team == player.team);
        let secret_pick = !ours && !sees_everything;
        let mut commanders =
            player.retail_commanders.map(|id| id.and_then(RetailCommander::by_server_id).map(CommanderBadge::from));
        if commanders.iter().all(Option::is_none) {
            commanders = player.loadout_commanders.map(|id| Some(id.retail().into()));
        }
        let mut bulletins = player.retail_bulletins.map(|id| {
            let row = RetailBulletin::by_server_id(id?)?;
            Some(BulletinBadge { name: row.name, effect: row.effect, icon: row.icon })
        });
        if bulletins.iter().all(Option::is_none) {
            bulletins =
                player.bulletins.map(|b| b.map(|b| BulletinBadge { name: b.title(), effect: "", icon: b.icon_symbol() }));
        }
        Self {
            name: viewer_seat_name(sim, index, replay),
            pilot: SeatPilot::of(sim, index, replay),
            player: match sim.slot_controllers.get(index) {
                Some(SlotController::Human { name, .. }) if replay.is_none() => Some(name.clone()),
                _ => None,
            },
            color: seat_color(sim, index),
            crest: faction_crest_symbol(player.faction, viewer_seat_is_ai(sim, index, replay)),
            faction: player.faction.display_name(),
            commanders,
            active: commander_badge(player).filter(|_| !secret_pick),
            secret_pick,
            bulletins,
        }
    }

    pub fn is_active(&self, slot: usize) -> bool {
        self.active.is_some() && self.commanders.get(slot).copied().flatten() == self.active
    }

    /// The line under the player's name.
    pub fn commander_line(&self) -> String {
        match self.active {
            Some(active) => format!("Commander: {}", active.name),
            // Neither yes nor no.
            None if self.secret_pick => String::new(),
            None => "Commander not picked yet".to_string(),
        }
    }
}

/// Every player's card, the local (or viewed) player's team first, as `mode` may see them.
pub fn loadout_cards(sim: &SimResource, replay: Option<&ReplayNames>, mode: ViewerMode) -> [Vec<LoadoutCard>; 2] {
    let all = mode.sees_everything();
    seats_by_side(sim).map(|side| side.into_iter().map(|i| LoadoutCard::read(sim, i, replay, all)).collect())
}

// =======================================================================================
// Widgets
// =======================================================================================

#[derive(Component)]
struct LoadoutsRoot;

/// The window itself: a pointer over it gives no orders.
#[derive(Component)]
struct LoadoutsWindow;

#[derive(Component)]
struct LoadoutsClose;

#[derive(Component, Clone, Copy)]
struct CardBox(u8, u8);

/// A commander's cell, gold once picked.
#[derive(Component, Clone, Copy)]
struct CommanderCell(u8, u8, u8);

#[derive(Component, Clone, Copy)]
enum CardText {
    TeamTitle(u8),
    Name(u8, u8),
    Badge(u8, u8),
    Faction(u8, u8),
    Status(u8, u8),
    Commander(u8, u8, u8),
    Bulletin(u8, u8, u8),
    Effect(u8, u8, u8),
}

/// The small line under a name that says who plays for them; gone while they play themselves.
#[derive(Component, Clone, Copy)]
struct PilotTag(u8, u8);

#[derive(Component, Clone, Copy)]
enum CardIcon {
    Crest(u8, u8),
    Commander(u8, u8, u8),
    Bulletin(u8, u8, u8),
}

fn spawn_loadouts_tab(mut commands: Commands) {
    commands
        .spawn((
            LoadoutsRoot,
            crate::ui_clicks::ClicksLikeAWindow,
            Node {
                position_type: PositionType::Absolute,
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                display: Display::None,
                ..default()
            },
            GlobalZIndex(LOADOUTS_Z),
            FocusPolicy::Pass,
        ))
        .with_children(|root| {
            root.spawn((
                LoadoutsWindow,
                Interaction::default(),
                Node {
                    width: Val::Px(PANEL_W),
                    flex_direction: FlexDirection::Column,
                    row_gap: Val::Px(6.0),
                    padding: UiRect::all(Val::Px(12.0)),
                    border: UiRect::all(Val::Px(2.0)),
                    ..default()
                },
                BackgroundColor(WINDOW_BG),
                BorderColor::all(EDGE),
                FocusPolicy::Block,
            ))
            .with_children(|window| {
                spawn_title_row(window);
                spawn_odds_bar(window, Val::Percent(100.0));
                window.spawn(Node { column_gap: Val::Px(8.0), ..default() }).with_children(|teams| {
                    for side in 0..2u8 {
                        teams
                            .spawn(Node {
                                width: Val::Px(CARD_W),
                                flex_direction: FlexDirection::Column,
                                row_gap: Val::Px(6.0),
                                ..default()
                            })
                            .with_children(|column| {
                                spawn_line(column, CardText::TeamTitle(side), 14.0, GOLD, None);
                                for slot in 0..STRIPS as u8 {
                                    spawn_card(column, side, slot);
                                }
                            });
                    }
                });
            });
        });
}

fn spawn_title_row(window: &mut ChildSpawnerCommands<'_>) {
    window
        .spawn(Node {
            width: Val::Percent(100.0),
            justify_content: JustifyContent::SpaceBetween,
            align_items: AlignItems::Center,
            ..default()
        })
        .with_children(|title| {
            title.spawn((
                Text::new("PLAYERS & LOADOUTS"),
                TextFont { font_size: FontSize::Px(18.0), ..default() },
                TextColor(TEXT),
                crate::hud_panels::HudTitle,
            ));
            title
                .spawn((
                    Button,
                    LoadoutsClose,
                    Node {
                        height: Val::Px(26.0),
                        padding: UiRect::horizontal(Val::Px(12.0)),
                        border: UiRect::all(Val::Px(1.0)),
                        align_items: AlignItems::Center,
                        ..default()
                    },
                    BackgroundColor(CARD_BG),
                    BorderColor::all(EDGE),
                ))
                .with_children(|button| {
                    button.spawn((Text::new("CLOSE [L]"), TextFont { font_size: FontSize::Px(12.0), ..default() }, TextColor(TEXT)));
                });
        });
}

fn spawn_card(column: &mut ChildSpawnerCommands<'_>, side: u8, slot: u8) {
    let cells = || Node { column_gap: Val::Px(5.0), ..default() };
    let cell = |height: f32| Node {
        width: Val::Px(CELL_W),
        height: Val::Px(height),
        padding: UiRect::all(Val::Px(3.0)),
        column_gap: Val::Px(5.0),
        align_items: AlignItems::Center,
        ..default()
    };
    column
        .spawn((
            CardBox(side, slot),
            Node {
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(4.0),
                padding: UiRect::axes(Val::Px(6.0), Val::Px(5.0)),
                border: UiRect::left(Val::Px(4.0)),
                display: Display::None,
                ..default()
            },
            BackgroundColor(CARD_BG),
            BorderColor::all(DIM),
        ))
        .with_children(|card| {
            card.spawn(Node { column_gap: Val::Px(6.0), align_items: AlignItems::Center, ..default() }).with_children(
                |head| {
                    spawn_picture(head, CardIcon::Crest(side, slot), 24.0);
                    let link = (CardText::Name(side, slot), PlayerNameLink::default(), Interaction::default());
                    head.spawn(Node { flex_direction: FlexDirection::Column, ..default() }).with_children(|name| {
                        spawn_line(name, link, 14.0, TEXT, Some(200.0));
                        spawn_line(name, PilotTag(side, slot), 10.0, TEXT, None);
                    });
                    spawn_line(head, CardText::Badge(side, slot), 12.0, GOLD, Some(104.0));
                    spawn_line(head, CardText::Faction(side, slot), 11.0, DIM, Some(104.0));
                    spawn_line(head, CardText::Status(side, slot), 11.0, DIM, Some(230.0));
                },
            );
            card.spawn(cells()).with_children(|row| {
                for i in 0..LOADOUT as u8 {
                    row.spawn((CommanderCell(side, slot, i), cell(40.0), BackgroundColor(CELL_BG))).with_children(
                        |cell| {
                            spawn_picture(cell, CardIcon::Commander(side, slot, i), 34.0);
                            wrapped(cell, CardText::Commander(side, slot, i), 11.0, TEXT, CELL_W - 46.0);
                        },
                    );
                }
            });
            card.spawn(cells()).with_children(|row| {
                for i in 0..LOADOUT as u8 {
                    row.spawn((cell(50.0), BackgroundColor(CELL_BG))).with_children(|cell| {
                        spawn_picture(cell, CardIcon::Bulletin(side, slot, i), 26.0);
                        cell.spawn(Node { flex_direction: FlexDirection::Column, ..default() }).with_children(|text| {
                            spawn_line(text, CardText::Bulletin(side, slot, i), 10.5, TEXT, Some(CELL_W - 38.0));
                            wrapped(text, CardText::Effect(side, slot, i), 9.0, DIM, CELL_W - 38.0);
                        });
                    });
                }
            });
        });
}

/// Text that wraps inside `width`.
fn wrapped(parent: &mut ChildSpawnerCommands<'_>, marker: CardText, size: f32, color: Color, width: f32) {
    parent.spawn((
        Text::default(),
        TextFont { font_size: FontSize::Px(size), ..default() },
        TextColor(color),
        Node { width: Val::Px(width), ..default() },
        marker,
    ));
}

// =======================================================================================
// Systems
// =======================================================================================

/// Open and close the tab, and keep clicks on it off the battlefield.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn control_loadouts_tab(
    mut tab: ResMut<LoadoutsTab>,
    mut ctrl: ResMut<PlayerControlState>,
    lobby: Option<Res<LobbyState>>,
    pause: Option<Res<PauseMenuState>>,
    keys: Res<ButtonInput<KeyCode>>,
    keybinds: Option<Res<crate::keybinds::KeybindConfig>>,
    chat: Option<Res<crate::chat_ping::ChatState>>,
    chip_q: Query<(&HudChip, &Interaction), Changed<Interaction>>,
    close_q: Query<&Interaction, (With<LoadoutsClose>, Changed<Interaction>)>,
    window_q: Query<&Interaction, Or<(With<LoadoutsWindow>, With<LoadoutsClose>)>>,
    mut root_q: Query<&mut Node, With<LoadoutsRoot>>,
) {
    let blocked = !in_match(lobby.as_deref()) || pause.is_some_and(|p| p.open);
    if blocked {
        tab.open = false;
    } else {
        let chip = chip_q.iter().any(|(c, i)| *c == HudChip::Loadouts && *i == Interaction::Pressed);
        if chip || bare_key(&keys, LOADOUTS_KEY, keybinds.as_deref(), chat.as_deref()) {
            tab.open = !tab.open;
        }
        if close_q.iter().any(|i| *i == Interaction::Pressed) {
            tab.open = false;
        }
    }
    let want = if tab.open { Display::Flex } else { Display::None };
    for mut node in &mut root_q {
        if node.display != want {
            node.display = want;
        }
    }
    claim_ui_pointer(&mut ctrl, tab.open && window_q.iter().any(|i| *i != Interaction::None));
}

#[allow(clippy::type_complexity)]
fn paint_loadouts_tab(
    tab: Res<LoadoutsTab>,
    sim: Res<SimResource>,
    hud: Res<ObserverHud>,
    names: Res<ReplayNames>,
    icons: Option<Res<UiIconBank>>,
    mut card_q: Query<(&CardBox, &mut Node, &mut BorderColor)>,
    mut cell_q: Query<(&CommanderCell, &mut BackgroundColor)>,
    mut text_q: Query<(&CardText, &mut Text, &mut TextColor, Option<&Interaction>, Option<&mut PlayerNameLink>)>,
    mut icon_q: Query<(&CardIcon, &mut ImageNode)>,
    registry: Option<Res<PlayerCardRegistry>>,
    mut odds_q: Query<&mut OddsBar>,
    mut tag_q: Query<(&PilotTag, &mut Text, &mut TextColor, &mut Node), (Without<CardText>, Without<CardBox>)>,
) {
    if !tab.open {
        return;
    }
    // The viewer's team stands on the left.
    let mirrored = sim.world.players.get(usize::from(sim.local_player_id)).is_some_and(|p| p.team != 0);
    for mut bar in &mut odds_q {
        bar.set_if_neq(OddsBar { mirrored });
    }
    let registry = registry.as_deref();
    let cards = loadout_cards(&sim, (hud.mode == ViewerMode::Replay).then_some(&*names), hud.mode);
    let card = |side: u8, slot: u8| cards[usize::from(side)].get(usize::from(slot));
    for (at, mut node, mut border) in &mut card_q {
        let card = card(at.0, at.1);
        let want = if card.is_some() { Display::Flex } else { Display::None };
        if node.display != want {
            node.display = want;
        }
        border.set_if_neq(BorderColor::all(card.map_or(DIM, |c| c.color)));
    }
    for (at, mut text, mut color, mut node) in &mut tag_q {
        let pilot = card(at.0, at.1).map_or(SeatPilot::Own, |c| c.pilot);
        let want = if pilot == SeatPilot::Own { Display::None } else { Display::Flex };
        if node.display != want {
            node.display = want;
        }
        set_text(&mut text, &mut color, pilot.tag().to_string(), pilot.color());
    }
    for (at, mut fill) in &mut cell_q {
        let active = card(at.0, at.1).is_some_and(|c| c.is_active(usize::from(at.2)));
        fill.set_if_neq(BackgroundColor(if active { ACTIVE_BG } else { CELL_BG }));
    }
    for (which, mut text, mut color, interaction, link) in &mut text_q {
        let (want, mut tint) = card_text(&cards, *which, hud.mode, registry);
        if let (CardText::Name(side, slot), Some(mut link)) = (*which, link) {
            let known = card(side, slot).and_then(|c| c.player.as_deref()).filter(|p| card_of(registry, p).is_some());
            link.set_if_neq(PlayerNameLink(known.unwrap_or_default().to_string()));
            if known.is_some() && interaction.is_some_and(|i| *i != Interaction::None) {
                tint = GOLD;
            }
        }
        set_text(&mut text, &mut color, want, tint);
    }
    let Some(icons) = icons else { return };
    for (which, mut image) in &mut icon_q {
        let symbol = match *which {
            CardIcon::Crest(side, slot) => card(side, slot).map(|c| c.crest),
            CardIcon::Commander(side, slot, i) => {
                card(side, slot).and_then(|c| c.commanders[usize::from(i)]).map(|c| c.icon)
            }
            CardIcon::Bulletin(side, slot, i) => {
                card(side, slot).and_then(|c| c.bulletins[usize::from(i)]).map(|b| b.icon)
            }
        };
        set_picture(&mut image, &icons, symbol);
    }
}

fn card_of<'a>(registry: Option<&'a PlayerCardRegistry>, player: &str) -> Option<&'a PlayerCardView> {
    registry?.card_named(player)
}

fn card_text(
    cards: &[Vec<LoadoutCard>; 2],
    which: CardText,
    mode: ViewerMode,
    registry: Option<&PlayerCardRegistry>,
) -> (String, Color) {
    let card = |side: u8, slot: u8| cards[usize::from(side)].get(usize::from(slot));
    let bulletin = |side, slot, i: u8| card(side, slot).and_then(|c| c.bulletins[usize::from(i)]);
    let blank = (String::new(), DIM);
    match which {
        CardText::TeamTitle(side) => {
            let title = match (mode, side) {
                (ViewerMode::Player, 0) => "YOUR TEAM",
                (ViewerMode::Player, _) => "ENEMY TEAM",
                (_, 0) => "TEAM 1",
                (_, _) => "TEAM 2",
            };
            (title.to_string(), GOLD)
        }
        CardText::Name(side, slot) => card(side, slot).map_or(blank, |c| (clip_chars(&c.name, 22), c.color)),
        CardText::Badge(side, slot) => {
            let known = card(side, slot).and_then(|c| card_of(registry, c.player.as_deref()?));
            (known.map(compact_badge_text).unwrap_or_default(), GOLD)
        }
        CardText::Faction(side, slot) => card(side, slot).map_or(blank, |c| (c.faction.to_string(), DIM)),
        CardText::Status(side, slot) => card(side, slot)
            .map_or(blank, |c| (c.commander_line(), if c.active.is_some() { GOLD } else { DIM })),
        CardText::Commander(side, slot, i) => card(side, slot).map_or(blank, |c| {
            let name = c.commanders[usize::from(i)].map_or("Empty slot", |c| c.name);
            (clip_chars(name, 44), if c.is_active(usize::from(i)) { GOLD } else { TEXT })
        }),
        CardText::Bulletin(side, slot, i) => match bulletin(side, slot, i) {
            Some(b) => (clip_chars(b.name, 26), TEXT),
            None => ("No bulletin".to_string(), DIM),
        },
        CardText::Effect(side, slot, i) => {
            (bulletin(side, slot, i).map_or(String::new(), |b| clip_chars(b.effect, 84)), DIM)
        }
    }
}

pub struct PlayerLoadoutsPlugin;

impl Plugin for PlayerLoadoutsPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<LoadoutsTab>().add_systems(Startup, spawn_loadouts_tab).add_systems(
            Update,
            (control_loadouts_tab, paint_loadouts_tab)
                .chain()
                .after(gui::handle_command_gui_clicks)
                .before(handle_player_rts_input),
        );
    }
}

#[cfg(test)]
#[path = "player_loadouts_tab_tests.rs"]
mod tests;
