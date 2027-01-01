//! The retail loading screen (BUG-298): player cards on both sides, the map between them, and
//! the cartridge bar. Every card shows what that player brought: army, three commanders and
//! three intel bulletins, which stayed hidden from the enemy until the match locked, and the
//! rank badge of its [`crate::player_cards::PlayerCardView`] if the registry has one.
//!
//! The chat box in the bottom left corner shows [`ChatState`]; the typing itself is
//! [`crate::chat_ping::handle_chat_and_pings`]'s.

use super::team_sides::{team_side, team_title};
use super::*;
use crate::chat_ping::{ChatState, entry_label, scope_label, typed_line};
use crate::hud_panels::HudTitle;
use crate::player_cards::{PlayerCardRegistry, compact_badge_text};
use crate::ui_chrome::PortraitCrop;
use crate::ui_theme::{DarkGround, OnlyIn, Skin, SteelBox, ThemeRoot, Veil};

/// Retail cartridge strip: 101 upright rounds.
const BULLET_STRIP: &str = "COH2StylesMisc_Loading_Bullet_Strip_860x56";
const BULLET_STRIP_PX: Vec2 = Vec2::new(860.0, 56.0);
/// Left edge of the first round and of the gap after the last one, pixels.
const BULLET_STRIP_SPAN: (f32, f32) = (5.0, 859.0);
pub(super) const BULLET_ROUNDS: usize = 101;
/// The steel trough the rounds fill, 900 px wide.
const BULLET_TROUGH: &str = "COH2StylesMisc_Loading_Background_900x48";
const BULLET_TROUGH_W: f32 = 900.0;
const TOP_BANNER: &str = "LoadingScreen_Loading_Top_Banner";
const MAP_FRAME: &str = "LoadingScreen_MapFrame";
const SEAT_PLATE: &str = "LoadingScreen_PlayerSlotLocalGrey";
const TIP_FRAME: &str = "LoadingScreen_Tooltip_Frame_896x108";

/// Shortest a player card gets (a 4v4 on a 720p window), and what its loadout rows need.
const CARD_MIN_H: f32 = 84.0;
const COMMANDER_PX: f32 = 46.0;
const BULLETIN_PX: f32 = 26.0;
const LOADOUT_GAP: f32 = 3.0;
const _: () = assert!(COMMANDER_PX + LOADOUT_GAP + BULLETIN_PX + 8.0 <= CARD_MIN_H);

/// Retail `coh2ui.gfx` symbols of the loading screen, preloaded with the HUD's.
pub(crate) const LOADING_ICONS: [&str; 6] = [BULLET_STRIP, BULLET_TROUGH, TOP_BANNER, MAP_FRAME, SEAT_PLATE, TIP_FRAME];

/// Newest chat lines the chat box shows, and the height they get: a long line wraps and
/// pushes the oldest out.
const CHAT_LINES: usize = 5;
const CHAT_LOG_H: f32 = 88.0;
const CHAT_HINT: &str = "Enter: team chat   Shift+Enter: all chat";

const TIPS: [&str; 5] = [
    "Scout the approaches before you spend your first fuel.",
    "Heavy cover keeps a squad alive. Look for the green dots before you stop.",
    "A machine gun only covers its arc. Pin it from the front and walk around the side.",
    "Cut a sector off from its headquarters and everything behind it stops paying.",
    "Retreat early. A squad that gets home keeps its veterancy.",
];

/// Who plays the match being loaded. A session or a replay loads a match the lobby's own
/// seats know nothing about.
#[derive(Debug, Clone)]
pub struct LoadingMatch {
    pub lobby: MatchLobbyConfig,
    /// The seat (`player_id`) at this machine, if any.
    pub local: Option<u8>,
    /// A session server seated its computers, not this player's lobby.
    pub session: bool,
}

/// The whole rounds of the belt shown at `progress`.
pub(super) fn bullet_rounds(progress: f32) -> usize {
    ((progress.clamp(0.0, 1.0) * BULLET_ROUNDS as f32) + 1e-3) as usize
}

/// Width of the strip shown at `progress`, pixels of the retail sprite. It always ends
/// between two rounds, so no cartridge is ever cut in half.
pub(super) fn bullet_strip_px(progress: f32) -> f32 {
    match bullet_rounds(progress) {
        0 => 0.0,
        BULLET_ROUNDS => BULLET_STRIP_PX.x,
        n => BULLET_STRIP_SPAN.0 + (BULLET_STRIP_SPAN.1 - BULLET_STRIP_SPAN.0) * n as f32 / BULLET_ROUNDS as f32,
    }
}

/// The filled part of the retail cartridge strip.
#[derive(Component)]
pub struct LoadingBulletStrip;

/// A player's card on the loading screen.
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub struct LoadingSeat {
    pub team: u8,
    pub row: u8,
}

/// The live parts of a [`LoadingSeat`].
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoadingSeatPart {
    Card,
    Crest,
    Name,
    Army,
    /// Party, rank, verified mark and country. Filled from [`PlayerCardRegistry`].
    Badge,
    /// Loadout commander `n`.
    Commander(u8),
    /// Intel bulletin `n`.
    Bulletin(u8),
}

/// What one player brought into the match, as far as this machine knows it.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(super) struct SeatLoadout {
    pub commanders: [Option<&'static RetailCommander>; 3],
    pub bulletins: [Option<&'static RetailBulletin>; 3],
}

impl SeatLoadout {
    /// The rows of `army` among these retail ids; another army's picks are dropped.
    fn from_ids(army: Faction, commanders: [Option<u32>; 3], bulletins: [Option<u32>; 3]) -> Self {
        Self {
            commanders: commanders.map(|id| RetailCommander::by_server_id(id?).filter(|row| row.faction == army)),
            bulletins: bulletins
                .map(|id| RetailBulletin::by_server_id(id?).filter(|row| row.support(army).is_equippable())),
        }
    }

    /// The loadout a session seat published ([`super::session_room`] sends retail ids).
    fn from_seat(army: Faction, seat: &poz2_net::SessionSeat) -> Self {
        let ids = |list: &[String]| std::array::from_fn(|i| list.get(i).and_then(|id| id.parse().ok()));
        Self::from_ids(army, ids(&seat.commanders), ids(&seat.bulletins))
    }

    fn is_empty(&self) -> bool {
        self.commanders.iter().all(Option::is_none) && self.bulletins.iter().all(Option::is_none)
    }
}

/// Where the other players' loadouts come from: the session's unmasked lobby, then the
/// match's own world, where a LAN player's order equips them in the first ticks.
#[derive(Clone, Copy, Default)]
pub(super) struct LoadoutSources<'a> {
    pub session: Option<&'a poz2_net::SessionLobby>,
    pub players: &'a [poz2_sim::PlayerState],
}

/// A team's header on the loading screen.
#[derive(Component, Clone, Copy)]
pub struct LoadingTeamHeader(pub u8);

#[derive(Component)]
pub struct LoadingTeamTitle(pub u8);

/// The line under a team's name, in a theme without banners.
#[derive(Component)]
pub struct LoadingTeamLine(pub u8);

#[derive(Component)]
pub struct LoadingTip;

/// The chat box of the loading screen.
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoadingChatPart {
    Box,
    /// Line `n`, oldest first.
    Line(u8),
    /// The line being typed, or how to start one.
    Input,
}

fn loading_lobby(state: &LobbyState) -> &MatchLobbyConfig {
    state.loading_match.as_ref().map_or(&state.lobby, |m| &m.lobby)
}

fn loading_local(state: &LobbyState) -> Option<u8> {
    match &state.loading_match {
        Some(m) => m.local,
        None => state.lobby.slots.get(local_slot_index(state)).map(|s| s.player_id),
    }
}

/// The player on card `seat`: row `row` of the players on `team`.
pub(super) fn loading_player(state: &LobbyState, seat: LoadingSeat) -> Option<&LobbySlot> {
    loading_lobby(state)
        .slots
        .iter()
        .filter(|s| s.team == seat.team && !matches!(s.controller, SlotController::Empty))
        .nth(usize::from(seat.row))
}

/// What the player on card `seat` brought.
pub(super) fn loading_loadout(state: &LobbyState, sources: LoadoutSources, seat: LoadingSeat) -> SeatLoadout {
    let Some(slot) = loading_player(state, seat) else { return SeatLoadout::default() };
    let Some(army) = Faction::from_code(&slot.faction_code) else { return SeatLoadout::default() };
    if Some(slot.player_id) == loading_local(state) {
        let own = SeatLoadout::from_ids(army, state.local_retail_commanders.map(Some), state.local_retail_bulletins);
        if !own.is_empty() {
            return own;
        }
    }
    let match_id = loading_lobby(state).match_id;
    if let Some(session) = sources.session.filter(|s| s.match_id == match_id)
        && let Some(seat) = session.seat(slot.player_id).filter(|s| s.faction_code == slot.faction_code)
    {
        let published = SeatLoadout::from_seat(army, seat);
        if !published.is_empty() {
            return published;
        }
    }
    // Before the launch builds the new world, `players` are the last match's. The match is known
    // a while before that when it is read behind this screen.
    let seats = loading_lobby(state).sim_seats();
    let player = seats
        .iter()
        .position(|&id| id == slot.player_id)
        .filter(|_| state.loading_match.is_some() && state.loading_held.is_none())
        .filter(|_| sources.players.len() == seats.len())
        .map(|i| &sources.players[i])
        .filter(|p| p.faction == army);
    player.map_or_else(SeatLoadout::default, |p| SeatLoadout::from_ids(army, p.retail_commanders, p.retail_bulletins))
}

/// Whether anybody else in the match could read a chat line.
fn has_company(state: &LobbyState) -> bool {
    let slots = &loading_lobby(state).slots;
    slots.iter().filter(|s| matches!(s.controller, SlotController::Human { .. })).count() > 1
}

impl LobbyState {
    /// Whether a text field of the lobby has the keyboard, so chat must leave it alone.
    pub(crate) fn text_field_focused(&self) -> bool {
        self.editing_join_addr
            || self.text_edit.is_some()
            || self.tax_edit.is_some()
            || self.ranked.editing_server_addr
    }

    /// The WWII general the computer in seat `player_id` plays as, a random pick drawn. A
    /// guest sees whom the host picked (BUG-726). `None` for a standard computer.
    pub(crate) fn general_name(&self, player_id: u8) -> Option<String> {
        let general = launch_generals(self, loading_lobby(self)).remove(&player_id)?;
        ai_personas::by_id(&general).map(|general| general.name.to_string())
    }
}

/// A card's name and army lines.
pub(super) fn loading_lines(state: &LobbyState, slot: &LobbySlot) -> (String, String) {
    let army = faction_label(&slot.faction_code);
    let name = match &slot.controller {
        SlotController::Human { name, .. } if !name.is_empty() => sanitize_display_name(name),
        SlotController::Human { .. } => format!("Player {}", slot.player_id),
        SlotController::LlmAi { .. } => "CPU - LLM".to_string(),
        _ => state.general_name(slot.player_id).unwrap_or_else(|| {
            // The number the player list and the Tab overlay give this seat in the match.
            let seat = loading_lobby(state).sim_seats().iter().position(|&id| id == slot.player_id);
            seat.map_or_else(|| "CPU".to_string(), |i| format!("CPU {}", i + 1))
        }),
    };
    let line = if slot.controller == SlotController::TacticalAi {
        let level = state.seat_ai_level_shown(slot);
        format!("{army}  |  Level {level} ({})", ai_level_tier(level))
    } else {
        army.to_string()
    };
    (name, line)
}

/// A retail sprite stretched over its parent, or nothing when the install lacks it.
fn spawn_skin(parent: &mut ChildSpawnerCommands<'_>, icons: &UiIconBank, symbol: &str) -> bool {
    let Some(image) = icons.get(symbol) else { return false };
    // The belt of cartridges fills up in every theme; plates, paper and frames are the steel's.
    let theme = (symbol != BULLET_TROUGH).then_some(OnlyIn::Steel);
    // The seat plate, the tip note and the bullet trough are framed pictures in boxes of
    // another aspect: their frames stay in proportion.
    match symbol {
        SEAT_PLATE => spawn_sliced_image(parent, image, [48.0, 44.0, 48.0, 44.0], theme),
        TIP_FRAME => spawn_sliced_image(parent, image, [32.0, 28.0, 32.0, 32.0], theme),
        BULLET_TROUGH => spawn_sliced_image(parent, image, [16.0, 8.0, 16.0, 8.0], theme),
        _ => spawn_fill_image(parent, image, theme),
    }
    true
}

fn column(gap: f32) -> Node {
    Node {
        flex_direction: FlexDirection::Column,
        align_items: AlignItems::Stretch,
        row_gap: Val::Px(gap),
        ..default()
    }
}

pub(super) fn spawn_loading_overlay(commands: &mut Commands, state: &LobbyState, icons: &UiIconBank) {
    commands
        .spawn((
            MapLoadingOverlay,
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                top: Val::Px(0.0),
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                display: if state.loading_visible { Display::Flex } else { Display::None },
                ..default()
            },
            BackgroundColor(STEEL_BG),
            FocusPolicy::Block,
            ZIndex(240),
            GlobalZIndex(240),
            ThemeRoot,
            DarkGround,
        ))
        .with_children(|root| {
            spawn_atmosphere(root);
            // Where there are no plates, the dark falls in from every edge and the letters stand on it.
            Veil::Top.spawn(root, Val::Px(260.0));
            Veil::Bottom.spawn(root, Val::Px(330.0));
            Veil::Left.spawn(root, Val::Percent(50.0));
            Veil::Right.spawn(root, Val::Percent(50.0));
            root.spawn(Node {
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::SpaceBetween,
                padding: UiRect::axes(Val::Px(28.0), Val::Px(20.0)),
                ..column(14.0)
            })
            .with_children(|page| {
                spawn_title(page, icons);
                page.spawn(Node {
                    width: Val::Percent(100.0),
                    flex_grow: 1.0,
                    min_height: Val::Px(0.0),
                    flex_direction: FlexDirection::Row,
                    align_items: AlignItems::Center,
                    justify_content: JustifyContent::SpaceBetween,
                    column_gap: Val::Px(18.0),
                    ..default()
                })
                .with_children(|body| {
                    spawn_team(body, 0, icons);
                    spawn_map(body, icons);
                    spawn_team(body, 1, icons);
                });
                spawn_footer(page, icons);
            });
            spawn_chat_box(root);
        });
}

/// The chat box, left of the footer. On a canvas too narrow for both it covers the end of the
/// tip.
fn spawn_chat_box(root: &mut ChildSpawnerCommands<'_>) {
    root.spawn((
        LoadingChatPart::Box,
        Node {
            position_type: PositionType::Absolute,
            left: Val::Px(14.0),
            // Up to 12 px short of the centred footer.
            right: Val::Percent(50.0),
            margin: UiRect::right(Val::Px(BULLET_TROUGH_W / 2.0 + 12.0)),
            bottom: Val::Px(20.0),
            min_width: Val::Px(260.0),
            max_width: Val::Px(470.0),
            padding: UiRect::all(Val::Px(8.0)),
            border: UiRect::all(Val::Px(1.0)),
            display: Display::None,
            ..column(4.0)
        },
        SteelBox::plain(),
        BackgroundColor(Color::srgba(0.03, 0.035, 0.045, 0.62)),
        BorderColor::all(STEEL_EDGE.with_alpha(0.45)),
        Pickable::IGNORE,
    ))
    .with_children(|chat| {
        let line = |part, size: f32, color| {
            // A word longer than the box breaks inside it.
            let wrap = TextLayout::linebreak(bevy::text::LineBreak::WordOrCharacter);
            (part, Text::new(""), TextFont { font_size: FontSize::Px(size), ..default() }, TextColor(color), wrap, Pickable::IGNORE)
        };
        chat.spawn(Node {
            height: Val::Px(CHAT_LOG_H),
            justify_content: JustifyContent::FlexEnd,
            overflow: Overflow::clip(),
            ..column(2.0)
        })
        .with_children(|log| {
            for n in 0..CHAT_LINES as u8 {
                log.spawn(line(LoadingChatPart::Line(n), 12.0, PAPER)).insert(Node { flex_shrink: 0.0, ..default() });
            }
        });
        chat.spawn(line(LoadingChatPart::Input, 13.0, MUTED));
    });
}

/// The paper banner with the map's name over its rules.
fn spawn_title(page: &mut ChildSpawnerCommands<'_>, icons: &UiIconBank) {
    page.spawn((
        Node {
            width: Val::Px(632.0),
            height: Val::Px(92.0),
            flex_shrink: 0.0,
            align_items: AlignItems::Center,
            justify_content: JustifyContent::Center,
            ..column(3.0)
        },
        SteelBox::plain(),
        BackgroundColor(if icons.get(TOP_BANNER).is_some() { Color::NONE } else { PARCHMENT }),
    ))
    .with_children(|banner| {
        spawn_skin(banner, icons, TOP_BANNER);
        plain_text(banner, "", 32.0, INK, LobbyTextRole::LoadingTitle);
        plain_text(banner, "", 15.0, INK, LobbyTextRole::LoadingRules);
    });
}

fn spawn_team(body: &mut ChildSpawnerCommands<'_>, team: u8, icons: &UiIconBank) {
    body.spawn(Node {
        flex_grow: 1.0,
        flex_basis: Val::Px(0.0),
        max_width: Val::Px(624.0),
        // Four cards of a 4v4 shrink to a short window instead of running over the title.
        max_height: Val::Percent(100.0),
        ..column(8.0)
    })
    .with_children(|col| {
        col.spawn((
            LoadingTeamHeader(team),
            Node {
                height: Val::Px(34.0),
                flex_shrink: 0.0,
                align_items: AlignItems::Center,
                // Each title sits on its team's outer edge, like retail's mirrored lists.
                justify_content: if team == 0 { JustifyContent::FlexStart } else { JustifyContent::FlexEnd },
                padding: UiRect::axes(Val::Px(14.0), Val::Px(0.0)),
                ..default()
            },
            SteelBox::plated(Chrome::Plate(Plate::Banner)),
            BackgroundColor(TeamSide::Mixed.color()),
            BorderColor::all(MILITARY_BRASS),
        ))
        .with_children(|bar| {
            bar.spawn((
                LoadingTeamTitle(team),
                Text::new(""),
                TextFont { font_size: FontSize::Px(22.0), ..default() },
                TextColor(PAPER),
                HudTitle,
            ));
        });
        let line = Node { height: Val::Px(2.0), flex_shrink: 0.0, display: Display::None, ..default() };
        let side = TeamSide::Mixed.plate_side();
        col.spawn((LoadingTeamLine(team), OnlyIn::Flat, Skin::SideLine(side), line, BackgroundColor(Color::NONE)));
        for row in 0..4 {
            spawn_seat(col, LoadingSeat { team, row }, icons);
        }
    });
}

fn spawn_seat(col: &mut ChildSpawnerCommands<'_>, seat: LoadingSeat, icons: &UiIconBank) {
    let skinned = icons.get(SEAT_PLATE).is_some();
    let line = |part, size: f32, color| {
        (seat, part, Text::new(""), TextFont { font_size: FontSize::Px(size), ..default() }, TextColor(color))
    };
    col.spawn((
        seat,
        LoadingSeatPart::Card,
        Node {
            width: Val::Percent(100.0),
            height: Val::Px(126.0),
            min_height: Val::Px(CARD_MIN_H),
            display: Display::None,
            flex_direction: if seat.team == 0 { FlexDirection::Row } else { FlexDirection::RowReverse },
            align_items: AlignItems::Center,
            column_gap: Val::Px(14.0),
            padding: UiRect::axes(Val::Px(34.0), Val::Px(4.0)),
            ..default()
        },
        SteelBox::plain(),
        BackgroundColor(if skinned { Color::NONE } else { PANEL_BG }),
    ))
    .with_children(|card| {
        spawn_skin(card, icons, SEAT_PLATE);
        let picture = |size: f32| {
            (
                ImageNode::new(TRANSPARENT_IMAGE_HANDLE),
                Node { width: Val::Px(size), height: Val::Px(size), flex_shrink: 0.0, ..default() },
            )
        };
        card.spawn((seat, LoadingSeatPart::Crest, picture(72.0)));
        card.spawn(Node {
            flex_grow: 1.0,
            // A long name gives way to the pictures beside it.
            flex_basis: Val::Px(0.0),
            min_width: Val::Px(0.0),
            overflow: Overflow::clip_x(),
            align_items: if seat.team == 0 { AlignItems::FlexStart } else { AlignItems::FlexEnd },
            ..column(4.0)
        })
        .with_children(|info| {
            info.spawn((line(LoadingSeatPart::Name, 21.0, PAPER), HudTitle));
            info.spawn(line(LoadingSeatPart::Army, 14.0, BRASS));
            info.spawn(line(LoadingSeatPart::Badge, 12.0, GOLD)).insert(Node { display: Display::None, ..default() });
        });
        // The loadout: commanders over intel bulletins. Both rows fit the shortest card.
        card.spawn(Node { flex_shrink: 0.0, align_items: AlignItems::Center, ..column(LOADOUT_GAP) }).with_children(
            |loadout| {
                let row = || Node { flex_direction: FlexDirection::Row, column_gap: Val::Px(6.0), ..default() };
                loadout.spawn(row()).with_children(|row| {
                    for which in 0..3 {
                        row.spawn((seat, LoadingSeatPart::Commander(which), PortraitCrop, picture(COMMANDER_PX)));
                    }
                });
                loadout.spawn(row()).with_children(|row| {
                    for which in 0..3 {
                        row.spawn((seat, LoadingSeatPart::Bulletin(which), picture(BULLETIN_PX)));
                    }
                });
            },
        );
    });
}

fn spawn_map(body: &mut ChildSpawnerCommands<'_>, icons: &UiIconBank) {
    body.spawn(Node {
        flex_shrink: 0.0,
        align_items: AlignItems::Center,
        justify_content: JustifyContent::Center,
        ..column(10.0)
    })
    .with_children(|center| {
        // Retail: the 308 px preview sits in the middle of the 356x352 frame.
        center
            .spawn(Node {
                width: Val::Px(356.0),
                height: Val::Px(352.0),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                ..default()
            })
            .with_children(|frame| {
                spawn_minimap(frame, false, 292.0);
                spawn_skin(frame, icons, MAP_FRAME);
            });
        center
            .spawn((
                Node {
                    width: Val::Px(356.0),
                    justify_content: JustifyContent::Center,
                    padding: UiRect::axes(Val::Px(10.0), Val::Px(6.0)),
                    border: UiRect::all(Val::Px(1.0)),
                    ..default()
                },
                SteelBox::plain(),
                BackgroundColor(PANEL_BG),
                BorderColor::all(STEEL_EDGE),
            ))
            .with_children(|rules| {
                rules.spawn((
                    Text::new(""),
                    TextFont { font_size: FontSize::Px(13.0), ..default() },
                    TextColor(PAPER),
                    TextLayout::justify(Justify::Center),
                    M41LobbyText::RulesSummary,
                ));
            });
        crate::player_cards::spawn_odds_bar(center, Val::Px(356.0));
    });
}

/// The tip on its paper strip over the cartridge bar.
fn spawn_footer(page: &mut ChildSpawnerCommands<'_>, icons: &UiIconBank) {
    page.spawn(Node {
        width: Val::Percent(100.0),
        max_width: Val::Px(BULLET_TROUGH_W),
        flex_shrink: 0.0,
        ..column(10.0)
    })
    .with_children(|footer| {
        footer
            .spawn((
                Node {
                    width: Val::Percent(100.0),
                    height: Val::Px(76.0),
                    align_items: AlignItems::Center,
                    justify_content: JustifyContent::Center,
                    padding: UiRect::axes(Val::Px(30.0), Val::Px(8.0)),
                    ..default()
                },
                SteelBox::plain(),
                BackgroundColor(if icons.get(TIP_FRAME).is_some() { Color::NONE } else { PARCHMENT }),
            ))
            .with_children(|tip| {
                spawn_skin(tip, icons, TIP_FRAME);
                tip.spawn((LoadingTip, Text::new(TIPS[0]), TextFont { font_size: FontSize::Px(16.0), ..default() }, TextColor(INK)));
            });
        footer
            .spawn((
                Node {
                    width: Val::Percent(100.0),
                    height: Val::Px(BULLET_STRIP_PX.y),
                    align_items: AlignItems::Center,
                    // The strip sits centred in the trough: 20 px of steel each side.
                    padding: UiRect::axes(Val::Percent(20.0 / BULLET_TROUGH_W * 100.0), Val::Px(0.0)),
                    ..default()
                },
                BackgroundColor(if icons.get(BULLET_TROUGH).is_some() { Color::NONE } else { FIELD_BG }),
            ))
            .with_children(|trough| {
                spawn_skin(trough, icons, BULLET_TROUGH);
                match icons.get(BULLET_STRIP) {
                    Some(strip) => {
                        trough.spawn((
                            LoadingBulletStrip,
                            ImageNode {
                                image: strip,
                                rect: Some(Rect::from_corners(Vec2::ZERO, Vec2::new(0.0, BULLET_STRIP_PX.y))),
                                image_mode: NodeImageMode::Stretch,
                                ..default()
                            },
                            Node { width: Val::Percent(0.0), height: Val::Percent(100.0), ..default() },
                        ));
                    }
                    None => spawn_drawn_rounds(trough),
                }
            });
        footer
            .spawn(Node { justify_content: JustifyContent::Center, ..default() })
            .with_children(|line| plain_text(line, "", 16.0, PAPER, LobbyTextRole::LoadingProgress));
    });
}

/// Without the install's art: the same belt from plain brass rectangles.
fn spawn_drawn_rounds(trough: &mut ChildSpawnerCommands<'_>) {
    for index in 0..BULLET_ROUNDS as u8 {
        trough.spawn((
            BrassCartridge { index },
            Node {
                flex_grow: 1.0,
                height: Val::Px(34.0),
                margin: UiRect::right(Val::Px(2.0)),
                border: UiRect::top(Val::Px(9.0)),
                border_radius: BorderRadius::top(Val::Px(3.0)),
                ..default()
            },
            BackgroundColor(CARTRIDGE_OFF),
            BorderColor::all(Color::srgb(0.45, 0.32, 0.14)),
        ));
    }
}

/// Players, sides, chat and the cartridge bar of the visible loading screen.
#[allow(clippy::type_complexity, clippy::too_many_arguments)]
pub fn sync_loading_screen(
    lobby: Res<LobbyState>,
    icons: Option<Res<UiIconBank>>,
    sim: Option<Res<crate::SimResource>>,
    bridge: Option<Res<crate::SessionPeerBridge>>,
    cards: Option<Res<PlayerCardRegistry>>,
    chat: Option<Res<ChatState>>,
    time: Option<Res<Time>>,
    mut strip_q: Query<(&mut Node, &mut ImageNode), (With<LoadingBulletStrip>, Without<LoadingSeat>)>,
    mut header_q: Query<(&LoadingTeamHeader, &mut BackgroundColor)>,
    mut line_q: Query<(&LoadingTeamLine, &mut Skin)>,
    mut text_q: ParamSet<(
        Query<(&LoadingTeamTitle, &mut Text)>,
        Query<(&LoadingSeat, &LoadingSeatPart, &mut Text, &mut Node)>,
        Query<&mut Text, With<LoadingTip>>,
        Query<
            (&LoadingChatPart, &mut Node, Option<&mut Text>, Option<&mut TextColor>),
            (Without<LoadingSeat>, Without<LoadingBulletStrip>),
        >,
    )>,
    mut seat_q: Query<(&LoadingSeat, &LoadingSeatPart, &mut Node, Option<&mut ImageNode>), Without<Text>>,
) {
    if !lobby.loading_visible {
        return;
    }
    let state = &*lobby;
    let sources = LoadoutSources {
        session: bridge.as_deref().and_then(|b| b.lobby.as_ref()),
        players: sim.as_deref().map_or(&[], |s| &s.world.players),
    };
    let progress = state.loading_progress.as_ref().map_or(0.0, |(_, p)| *p);
    let px = bullet_strip_px(progress);
    for (mut node, mut image) in &mut strip_q {
        let width = Val::Percent(px / BULLET_STRIP_PX.x * 100.0);
        if node.width != width {
            node.width = width;
            image.rect = Some(Rect::from_corners(Vec2::ZERO, Vec2::new(px, BULLET_STRIP_PX.y)));
        }
    }
    let side = |team| team_side(loading_lobby(state), team);
    for (header, mut bg) in &mut header_q {
        bg.set_if_neq(BackgroundColor(side(header.0).color().with_alpha(0.88)));
    }
    for (line, mut skin) in &mut line_q {
        skin.set_if_neq(Skin::SideLine(side(line.0).plate_side()));
    }
    let set = |text: &mut Mut<Text>, want: String| {
        if text.0 != want {
            text.0 = want;
        }
    };
    for (title, mut text) in &mut text_q.p0() {
        set(&mut text, team_title(title.0, side(title.0)));
    }
    for (seat, part, mut text, mut node) in &mut text_q.p1() {
        let player = loading_player(state, *seat);
        let (name, army) = player.map(|s| loading_lines(state, s)).unwrap_or_default();
        let want = match part {
            LoadingSeatPart::Name => name,
            LoadingSeatPart::Badge => {
                let raw = player.and_then(|s| match &s.controller {
                    SlotController::Human { name, .. } => Some(name),
                    _ => None,
                });
                let card = player
                    .zip(cards.as_deref())
                    .and_then(|(s, cards)| cards.card_for_seat(s.player_id, raw.unwrap_or(&name)));
                let badge = card.map(compact_badge_text).unwrap_or_default();
                set_display(&mut node, !badge.is_empty());
                badge
            }
            _ => army,
        };
        set(&mut text, want);
    }
    for mut text in &mut text_q.p2() {
        let tip = TIPS[(loading_lobby(state).match_id % TIPS.len() as u64) as usize];
        set(&mut text, tip.to_string());
    }
    if let Some(chat) = chat.as_deref() {
        let recent = &chat.messages[chat.messages.len().saturating_sub(CHAT_LINES)..];
        let hint = has_company(state);
        let elapsed = time.map_or(0.0, |t| t.elapsed_secs());
        for (part, mut node, text, color) in &mut text_q.p3() {
            let (shown, want, tint) = match part {
                LoadingChatPart::Box => (chat.typing || hint || !recent.is_empty(), String::new(), PAPER),
                LoadingChatPart::Line(n) => match recent.get(usize::from(*n)).map(entry_label) {
                    Some((line, tint)) => (true, line, tint),
                    None => (false, String::new(), PAPER),
                },
                LoadingChatPart::Input if chat.typing => {
                    let (scope, tint) = scope_label(chat.team_only);
                    (true, format!("{scope} > {}", typed_line(chat, elapsed)), tint)
                }
                LoadingChatPart::Input => (true, CHAT_HINT.to_string(), MUTED),
            };
            set_display(&mut node, shown);
            if let (Some(mut text), Some(mut color)) = (text, color) {
                set(&mut text, want);
                widgets::set_color(&mut color, tint);
            }
        }
    }
    for (seat, part, mut node, image) in &mut seat_q {
        let player = loading_player(state, *seat);
        let symbol = match part {
            LoadingSeatPart::Card => {
                set_display(&mut node, player.is_some());
                continue;
            }
            LoadingSeatPart::Crest => player.map(|s| {
                let ai = !matches!(s.controller, SlotController::Human { .. });
                faction_crest_symbol(&s.faction_code, ai)
            }),
            LoadingSeatPart::Commander(which) => {
                let row = loading_loadout(state, sources, *seat).commanders[usize::from(*which)];
                set_display(&mut node, row.is_some());
                row.map(commander_portrait_symbol)
            }
            LoadingSeatPart::Bulletin(which) => {
                let row = loading_loadout(state, sources, *seat).bulletins[usize::from(*which)];
                set_display(&mut node, row.is_some());
                row.map(|b| b.icon)
            }
            LoadingSeatPart::Name | LoadingSeatPart::Army | LoadingSeatPart::Badge => continue,
        };
        if let (Some(mut image), Some(icons)) = (image, icons.as_deref()) {
            apply_icon_symbol(&mut image, icons, symbol);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui_chrome_tests::{cut_texts, rect_of, spawn_screen, ui_app, with};

    /// A 2v2 with a general in the second seat, a random one in the third and a standard
    /// computer in the last.
    fn state() -> LobbyState {
        let mut state = LobbyState::new(Vec::new(), "maps/test.sgb", true);
        resize_slots(&mut state.lobby, 4, "Commander");
        for slot in &mut state.lobby.slots[1..] {
            slot.controller = SlotController::TacticalAi;
        }
        let picks = [(1, longest_name(&state, 1)), (2, RANDOM_GENERAL_ID.to_string())];
        for (seat, pick) in picks {
            let id = state.lobby.slots[seat].player_id;
            state.seat_archetypes.insert(id, pick);
        }
        state
    }

    fn army(state: &LobbyState, seat: usize) -> Faction {
        Faction::from_code(&state.lobby.slots[seat].faction_code).unwrap()
    }

    fn longest_name(state: &LobbyState, seat: usize) -> String {
        ai_personas::personas_for(army(state, seat)).iter().max_by_key(|g| g.name.len()).unwrap().id.to_string()
    }

    fn name(state: &LobbyState, seat: usize) -> String {
        loading_lines(state, &state.lobby.slots[seat]).0
    }

    /// BUG-725: the general's name, and "CPU n" for a standard computer.
    #[test]
    fn cards_name_the_general_or_number_the_computer() {
        let mut state = state();
        let picked = ai_personas::by_id(&longest_name(&state, 1)).unwrap();
        assert_eq!(name(&state, 0), "Commander");
        assert_eq!(name(&state, 1), picked.name);
        let drawn = name(&state, 2);
        assert!(ai_personas::personas_for(army(&state, 2)).iter().any(|g| g.name == drawn), "{drawn}");
        assert_eq!(drawn, name(&state, 2), "one draw");
        assert_eq!(name(&state, 3), "CPU 4");
        state.seat_archetypes.clear();
        assert_eq!([name(&state, 1), name(&state, 2)], ["CPU 2", "CPU 3"]);
    }

    /// The match that starts brings the general the screen has named.
    #[test]
    fn a_random_general_is_the_one_the_match_gets() {
        let state = state();
        let slot = &state.lobby.slots[2];
        let launched = launch_generals(&state, &state.lobby)[&slot.player_id].clone();
        assert_eq!(state.general_name(slot.player_id).as_deref(), ai_personas::by_id(&launched).map(|g| g.name));
    }

    #[test]
    fn the_names_fit_their_cards_at_every_size() {
        for (w, h) in [(1280.0, 720.0), (1920.0, 1080.0), (2560.0, 1440.0), (3840.0, 2160.0)] {
            let mut state = state();
            state.loading_visible = true;
            state.loading_progress = Some(("Langres".into(), 0.5));
            let want = [name(&state, 1), name(&state, 2), name(&state, 3)];
            let mut app = ui_app(w, h);
            spawn_screen(&mut app, |c, icons| spawn_loading_overlay(c, &state, icons));
            app.insert_resource(state).add_systems(Update, sync_loading_screen);
            for _ in 0..6 {
                app.update();
            }
            let screen = Rect::from_corners(Vec2::ZERO, Vec2::new(w, h) / app.world().resource::<UiScale>().0);
            for want in want {
                let found = with::<Text>(&mut app).into_iter().find(|e| app.world().get::<Text>(*e).unwrap().0 == want);
                let rect = found.and_then(|e| rect_of(app.world(), e)).unwrap_or_else(|| panic!("{w}x{h}: no {want}"));
                assert!(screen.contains(rect.min) && screen.contains(rect.max), "{w}x{h}: {want} {rect:?}");
            }
            assert_eq!(cut_texts(&mut app), Vec::<String>::new(), "{w}x{h}");
        }
    }

    /// The 2v2 of [`state`] on a loading screen, with a longest-possible badge in each seat.
    fn screen(w: f32, h: f32, chat: ChatState) -> App {
        let mut state = state();
        state.loading_visible = true;
        state.loading_progress = Some(("Langres".into(), 0.5));
        let mut cards = PlayerCardRegistry::default();
        for slot in &state.lobby.slots {
            let card = crate::player_cards::PlayerCardView {
                verified: true,
                country_code: Some("US".into()),
                party_tag: Some(1),
                rank: 14,
                ..crate::player_cards::PlayerCardView::new(loading_lines(&state, slot).0, &slot.faction_code, slot.team)
            };
            cards.set_card(slot.player_id, card);
        }
        let mut app = ui_app(w, h);
        spawn_screen(&mut app, |c, icons| spawn_loading_overlay(c, &state, icons));
        app.insert_resource(state).insert_resource(cards).insert_resource(chat);
        app.add_systems(Update, sync_loading_screen);
        for _ in 0..6 {
            app.update();
        }
        app
    }

    fn part_text(app: &mut App, want: LoadingChatPart) -> Option<String> {
        let world = app.world_mut();
        let mut found = world.query::<(&LoadingChatPart, &Node, &Text)>();
        let (_, node, text) = found.iter(world).find(|(part, ..)| **part == want)?;
        (node.display != Display::None).then(|| text.0.clone())
    }

    fn box_rect(app: &mut App) -> Option<Rect> {
        let boxed = with::<LoadingChatPart>(app)
            .into_iter()
            .find(|e| app.world().get::<LoadingChatPart>(*e) == Some(&LoadingChatPart::Box))?;
        rect_of(app.world(), boxed)
    }

    #[test]
    fn the_chat_box_shows_the_newest_lines_and_the_typed_one() {
        let mut chat = ChatState { typing: true, team_only: true, input_buf: "left flank".into(), ..default() };
        for n in 0..7 {
            chat.push_incoming("Anna".into(), format!("line {n}"), n % 2 == 0);
        }
        for (w, h) in [(1280.0, 720.0), (1920.0, 1080.0), (2560.0, 1440.0), (3840.0, 2160.0)] {
            let copy = ChatState { typing: true, team_only: true, input_buf: chat.input_buf.clone(), messages: chat.messages.clone(), ..default() };
            let mut app = screen(w, h, copy);
            assert_eq!(part_text(&mut app, LoadingChatPart::Line(0)).as_deref(), Some("[TEAM] Anna: line 2"));
            assert_eq!(part_text(&mut app, LoadingChatPart::Line(4)).as_deref(), Some("[TEAM] Anna: line 6"));
            let typed = part_text(&mut app, LoadingChatPart::Input).unwrap();
            assert!(typed.starts_with("[TEAM] > left flank"), "{typed}");
            let chat_box = box_rect(&mut app).expect("the box shows");
            let screen = Rect::from_corners(Vec2::ZERO, Vec2::new(w, h) / app.world().resource::<UiScale>().0);
            assert!(screen.contains(chat_box.min) && screen.contains(chat_box.max), "{w}x{h}: {chat_box:?}");
            for tip in with::<LoadingTip>(&mut app) {
                let tip = rect_of(app.world(), tip).unwrap();
                assert!(!crate::ui_chrome_tests::overlap(tip, chat_box), "{w}x{h}: {tip:?} {chat_box:?}");
            }
            assert_eq!(cut_texts(&mut app), Vec::<String>::new(), "{w}x{h}");
        }
    }

    #[test]
    fn the_chat_box_stays_away_from_a_lone_player() {
        let mut app = screen(1920.0, 1080.0, ChatState::default());
        assert_eq!(box_rect(&mut app), None);
        let human = SlotController::Human { name: "Anna".into(), connected: true };
        app.world_mut().resource_mut::<LobbyState>().lobby.slots[2].controller = human;
        for _ in 0..3 {
            app.update();
        }
        assert!(box_rect(&mut app).is_some());
        assert_eq!(part_text(&mut app, LoadingChatPart::Input).as_deref(), Some(CHAT_HINT));
    }

    /// A card in the registry is a badge on its player's row; one left over from another match
    /// is not.
    #[test]
    fn seats_carry_the_badge_of_their_card() {
        let mut app = screen(1920.0, 1080.0, ChatState::default());
        let badges = |app: &mut App| {
            let world = app.world_mut();
            let mut q = world.query::<(&LoadingSeatPart, &Node, &Text)>();
            let shown = q.iter(world).filter(|(p, n, _)| **p == LoadingSeatPart::Badge && n.display != Display::None);
            shown.map(|(.., t)| t.0.clone()).collect::<Vec<_>>()
        };
        let shown = badges(&mut app);
        assert_eq!(shown.len(), 4);
        assert!(shown.iter().all(|b| b.starts_with("[P1] R14 ") && b.ends_with(" [US]")), "{shown:?}");
        let name = SlotController::Human { name: "Somebody Else".into(), connected: true };
        app.world_mut().resource_mut::<LobbyState>().lobby.slots[0].controller = name;
        app.update();
        assert_eq!(badges(&mut app).len(), 3);
    }
}
