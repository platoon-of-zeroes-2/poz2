//! Player cards: who the others in a match or a session's room are.
//!
//! [`PlayerCardRegistry`] holds one [`PlayerCardView`] per seat, by `player_id`, as the session's
//! lobby describes them ([`show_session_cards`]). From it come the short badge beside a name
//! ([`compact_badge_text`]), the bar with both teams' chances ([`spawn_odds_bar`]), the card
//! window ([`PlayerNameLink`] opens it on a click) and `current_match.json`, which a stream
//! overlay can read when the player switches the export on.
//!
//! [`MatchFoundAlert`] calls a player who is in another window: a chime, and the taskbar entry
//! asks for attention.

use std::collections::BTreeMap;
use std::path::Path;

use bevy::prelude::*;
use bevy::ui::FocusPolicy;
use bevy::window::PrimaryWindow;
use bevy::winit::WinitWindows;
use poz2_net::{LadderStanding, MAX_RANK_LEVEL, PlayerCard, SessionLobby, SessionSeat, SlotController, faction_label, rank_title};
use poz2_sim::Faction;
use serde::Serialize;

use crate::audio::{AudioBank, AudioDirector, play_match_found_chime};
use crate::SessionPeerBridge;
use crate::chat_ping::{ChatModeration, ChatState, mute_key, write_json_atomically};
use crate::input::{PlayerControlState, claim_ui_pointer};
use crate::lobby::online::OnlineState;
use crate::lobby::widgets::{button, row, set_text, text};
use crate::lobby::{
    BRASS, FIELD_BG, GO_EDGE, GUNMETAL_PANEL, LobbyState, MILITARY_BRASS, MUTED, PANEL_BG, PAPER, ROW_BG, STEEL_EDGE,
    button_hover_style, set_display,
};
use crate::postgame::clip_chars;
use crate::site_ladder::{Career, coh2_match_title};
use crate::ui_chrome::NoChrome;

/// Over the lobby, its sheets, the Tab overlay, Options (236) and the loading screen (240).
const CARD_Z: i32 = 242;
const CARD_W: f32 = 420.0;
/// The file a stream overlay reads, in the POZ2 data folder.
const EXPORT_FILE: &str = "current_match.json";

// ---------------------------------------------------------------------------------------
// The cards
// ---------------------------------------------------------------------------------------

/// What anybody may know about a player. All of it is public: it is shown to the others in
/// the match and written to `current_match.json`.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct PlayerCardView {
    pub name: String,
    /// Faction key such as `"soviet"`.
    pub faction: String,
    pub team: u8,
    pub verified: bool,
    pub steam_linked: bool,
    /// Two letters, such as `US`.
    pub country_code: Option<String>,
    /// The premade party this player came with.
    pub party_tag: Option<u8>,
    /// Elo over every mode, 0 when unrated.
    pub global_elo: f64,
    /// Elo in the mode being played, 0 when unrated.
    pub mode_elo: f64,
    /// `1..=20`, 0 when unranked.
    pub rank: u8,
    pub wins: u32,
    pub losses: u32,
    /// Matches won in a row, or lost when negative.
    pub streak: i32,
    pub best_rank: u8,
    pub best_mode: String,
    pub best_team: Option<String>,
    /// The rank the player brought from Company of Heroes 2.
    pub coh2_imported_rank: Option<u8>,
}

impl PlayerCardView {
    /// An unranked player nothing else is known about.
    pub fn new(name: impl Into<String>, faction: impl Into<String>, team: u8) -> Self {
        Self { name: name.into(), faction: faction.into(), team, ..Self::default() }
    }

    /// The player in `seat`, with what the server knows about them.
    pub fn from_net(seat: &SessionSeat) -> Self {
        let bare = Self::new(seat.name.clone(), seat.faction_code.clone(), seat.team);
        match &seat.card {
            Some(card) => Self { name: bare.name, faction: bare.faction, team: bare.team, ..Self::from_card(card) },
            None => bare,
        }
    }

    /// A player the server was asked about, who sits in no seat.
    pub fn from_card(card: &PlayerCard) -> Self {
        Self {
            name: card.name.clone(),
            faction: String::new(),
            team: 0,
            verified: card.verified,
            steam_linked: card.steam_linked,
            country_code: card.country_code.clone(),
            party_tag: card.party_tag,
            global_elo: card.global_elo,
            mode_elo: card.mode_elo,
            rank: card.rank,
            wins: card.wins,
            losses: card.losses,
            streak: card.streak,
            best_rank: card.best_rank,
            best_mode: card.best_mode.clone(),
            best_team: card.best_team.clone(),
            coh2_imported_rank: card.coh2_imported_rank,
        }
    }

    /// What one row of the leaderboard tells about its player.
    pub fn from_standing(row: &LadderStanding) -> Self {
        Self {
            mode_elo: row.elo,
            rank: row.rank,
            wins: row.wins,
            losses: row.losses,
            streak: row.streak,
            ..Self::new(row.name.clone(), row.faction.clone(), 0)
        }
    }

    /// With what the community site knows about the player.
    fn with_career(mut self, career: Option<&Career>) -> Self {
        let Some(career) = career.filter(|c| c.verified()) else { return self };
        self.verified = true;
        self.steam_linked = true;
        self.country_code = self.country_code.or_else(|| career.country_code().map(str::to_string));
        self.coh2_imported_rank = self.coh2_imported_rank.or(career.coh2_rank());
        self
    }

    /// The Elo to weigh this player by: the mode's, or the global one before the first match in
    /// it.
    fn rating(&self) -> Option<f64> {
        [self.mode_elo, self.global_elo].into_iter().find(|elo| elo.is_finite() && *elo > 0.0)
    }

    /// `[US]`. Anything but two or three letters is no country.
    fn country_tag(&self) -> Option<String> {
        let code = self.country_code.as_deref()?.trim();
        let valid = (2..=3).contains(&code.len()) && code.bytes().all(|b| b.is_ascii_alphabetic());
        valid.then(|| format!("[{}]", code.to_ascii_uppercase()))
    }

    fn party_label(&self) -> Option<String> {
        self.party_tag.map(|tag| format!("[P{tag}]"))
    }
}

/// `[P1] R14 ★ [US]`: party, rank, verified mark and country, without the parts nobody knows.
/// A font without the star draws it as `*`.
pub fn compact_badge_text(card: &PlayerCardView) -> String {
    let rank = (card.rank > 0).then(|| format!("R{}", card.rank.min(MAX_RANK_LEVEL)));
    let mark = card.verified.then(|| "\u{2605}".to_string());
    let parts: Vec<String> = [card.party_label(), rank, mark, card.country_tag()].into_iter().flatten().collect();
    parts.join(" ")
}

/// The chance, in percent, that a team averaging `avg_a` beats one averaging `avg_b`: the Elo
/// expectation.
pub fn team_win_prob_pct(avg_a: f64, avg_b: f64) -> f64 {
    let pct = 100.0 * poz2_net::team_win_probability(avg_a, avg_b);
    if pct.is_finite() { pct } else { 50.0 }
}

/// The cards of the match or room on screen.
#[derive(Resource, Debug, Default, Clone, PartialEq)]
pub struct PlayerCardRegistry {
    /// By the seat's `player_id`.
    cards: BTreeMap<u8, PlayerCardView>,
    /// Average Elo of the rated players of each team, `None` without any.
    pub team_avg_elo: [Option<f64>; 2],
    /// The first team's chance to win, percent. `None` until both teams have a rating.
    pub win_prob_pct: Option<f64>,
    /// The player whose card window is open, by name.
    pub inspected_player: Option<String>,
    /// Somebody from the leaderboard, who sits in no seat here.
    looked_up: Option<PlayerCardView>,
}

impl PlayerCardRegistry {
    /// Put `card` on the seat `player_id`, and bring the averages up to date. Cheap when
    /// nothing changed, so it may be called every frame.
    pub fn set_card(&mut self, player_id: u8, card: PlayerCardView) {
        if self.cards.get(&player_id) != Some(&card) {
            self.cards.insert(player_id, card);
            self.average();
        }
    }

    /// Forget everybody, on the way out of a room or into another match.
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// The people in `session`'s seats, and nobody else.
    pub fn show_session(&mut self, session: &SessionLobby) {
        let people = || session.occupied().filter(|seat| seat.ai_difficulty.is_none());
        if self.cards.keys().any(|id| !people().any(|seat| seat.player_id == *id)) {
            self.cards.retain(|id, _| people().any(|seat| seat.player_id == *id));
            self.average();
        }
        for seat in people() {
            self.set_card(seat.player_id, PlayerCardView::from_net(seat));
        }
    }

    /// Open the card of a player from the leaderboard.
    pub fn show_looked_up(&mut self, card: PlayerCardView) {
        self.inspected_player = Some(card.name.clone());
        self.looked_up = Some(card);
    }

    /// The card of the player called `name` in this match or room.
    pub fn card_named(&self, name: &str) -> Option<&PlayerCardView> {
        let name = mute_key(name);
        self.cards.values().find(|card| mute_key(&card.name) == name)
    }

    /// The card of the seat `player_id`, if it is `name`'s: another match may have put
    /// somebody else there.
    pub fn card_for_seat(&self, player_id: u8, name: &str) -> Option<&PlayerCardView> {
        self.cards.get(&player_id).filter(|card| mute_key(&card.name) == mute_key(name))
    }

    /// The card whose window is open.
    pub fn inspected_card(&self) -> Option<&PlayerCardView> {
        let name = self.inspected_player.as_deref()?;
        let looked_up = || self.looked_up.as_ref().filter(|card| mute_key(&card.name) == mute_key(name));
        self.card_named(name).or_else(looked_up)
    }

    fn average(&mut self) {
        self.team_avg_elo = [0, 1].map(|team| {
            let ratings: Vec<f64> =
                self.cards.values().filter(|c| c.team == team).filter_map(PlayerCardView::rating).collect();
            (!ratings.is_empty()).then(|| ratings.iter().sum::<f64>() / ratings.len() as f64)
        });
        self.win_prob_pct = match self.team_avg_elo {
            [Some(a), Some(b)] => Some(team_win_prob_pct(a, b)),
            _ => None,
        };
    }
}

/// Keep the registry on the session this client is in, from its room to the end of the match.
fn show_session_cards(
    bridge: Option<Res<SessionPeerBridge>>,
    lobby: Option<Res<LobbyState>>,
    mut registry: ResMut<PlayerCardRegistry>,
) {
    let session = bridge.as_deref().filter(|b| b.is_attached()).and_then(|b| b.lobby.as_ref());
    match session {
        Some(session) => registry.show_session(session),
        // A match whose server is gone keeps its cards until the player leaves it.
        None if lobby.is_some_and(|l| l.open) && !registry.cards.is_empty() => registry.clear(),
        None => {}
    }
}

/// On the text of a player's name: a click opens the card of the player called this.
#[derive(Component, Debug, Clone, Default, PartialEq)]
pub(crate) struct PlayerNameLink(pub String);

fn open_clicked_cards(
    links: Query<(&PlayerNameLink, &Interaction), Changed<Interaction>>,
    mut registry: ResMut<PlayerCardRegistry>,
) {
    let clicked = links.iter().find(|(_, interaction)| **interaction == Interaction::Pressed);
    if let Some((link, _)) = clicked.filter(|(link, _)| registry.card_named(&link.0).is_some()) {
        registry.inspected_player = Some(link.0.clone());
    }
}

// ---------------------------------------------------------------------------------------
// Both teams' chances
// ---------------------------------------------------------------------------------------

/// Average Elo and chance to win of both teams over a two-coloured bar. Hidden until each team
/// has a rated player.
#[derive(Component, Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct OddsBar {
    /// The second team stands on the left.
    pub mirrored: bool,
}

#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OddsPart {
    Left,
    Right,
    Fill,
}

const ODDS_LEFT: Color = Color::srgb(0.30, 0.52, 0.80);
const ODDS_RIGHT: Color = Color::srgb(0.72, 0.28, 0.22);

pub(crate) fn spawn_odds_bar(parent: &mut ChildBuilder<'_>, width: Val) {
    let node = Node {
        width,
        flex_shrink: 0.0,
        flex_direction: FlexDirection::Column,
        row_gap: Val::Px(3.0),
        display: Display::None,
        ..default()
    };
    parent.spawn((OddsBar::default(), node)).with_children(|bar| {
        bar.spawn(Node { justify_content: JustifyContent::SpaceBetween, ..row(8.0) }).with_children(|line| {
            text(line, "", 13.0, PAPER, None, OddsPart::Left);
            text(line, "", 13.0, PAPER, None, OddsPart::Right);
        });
        let trough = Node { width: Val::Percent(100.0), height: Val::Px(8.0), ..default() };
        bar.spawn((trough, NoChrome, BackgroundColor(ODDS_RIGHT))).with_children(|trough| {
            let fill = Node { width: Val::Percent(50.0), height: Val::Percent(100.0), ..default() };
            trough.spawn((OddsPart::Fill, fill, NoChrome, BackgroundColor(ODDS_LEFT)));
        });
    });
}

pub(crate) fn sync_odds_bars(
    registry: Option<Res<PlayerCardRegistry>>,
    mut bars: Query<(Entity, &OddsBar, &mut Node), Without<OddsPart>>,
    children: Query<&Children>,
    mut parts: Query<(&OddsPart, &mut Node, Option<&mut Text>), Without<OddsBar>>,
) {
    let odds = registry.as_deref().and_then(|r| match (r.team_avg_elo, r.win_prob_pct) {
        ([Some(a), Some(b)], Some(pct)) => Some(([a, b], pct)),
        _ => None,
    });
    for (bar, OddsBar { mirrored }, mut node) in &mut bars {
        set_display(&mut node, odds.is_some());
        let Some((elo, pct)) = odds else { continue };
        let (elo, pct) = if *mirrored { ([elo[1], elo[0]], 100.0 - pct) } else { (elo, pct) };
        // Rounded once, so that the two add up to 100.
        let left = pct.round();
        for part in children.iter_descendants(bar) {
            let Ok((part, mut node, label)) = parts.get_mut(part) else { continue };
            let want = match part {
                OddsPart::Left => format!("Average ELO {:.0}  |  {left:.0}% to win", elo[0]),
                OddsPart::Right => format!("{:.0}% to win  |  Average ELO {:.0}", 100.0 - left, elo[1]),
                OddsPart::Fill => {
                    let width = Val::Percent(pct as f32);
                    if node.width != width {
                        node.width = width;
                    }
                    continue;
                }
            };
            if let Some(mut label) = label {
                set_text(&mut label, want);
            }
        }
    }
}

// ---------------------------------------------------------------------------------------
// The card window
// ---------------------------------------------------------------------------------------

/// The card window: a dimmed screen that closes it on a click, with the card in the middle.
#[derive(Component)]
pub struct PlayerCardPopup;

/// The card itself. Its contents are rebuilt when they change.
#[derive(Component)]
struct CardBody;

#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
enum CardButton {
    Close,
    /// Mute or unmute the player on the card.
    Mute,
}

fn elo_text(elo: f64) -> String {
    if elo.is_finite() && elo > 0.0 { format!("{elo:.0}") } else { "Unrated".into() }
}

fn rank_text(rank: u8) -> String {
    match rank.min(MAX_RANK_LEVEL) {
        0 => "Unranked".into(),
        rank => format!("Rank {rank}  {}", rank_title(rank)),
    }
}

fn record_text(card: &PlayerCardView) -> String {
    let (wins, losses) = (u64::from(card.wins), u64::from(card.losses));
    match wins + losses {
        0 => "No matches yet".into(),
        total => format!("{wins} W / {losses} L ({:.0}%)", wins as f64 / total as f64 * 100.0),
    }
}

fn streak_text(streak: i32) -> String {
    let of = |n: u32, one: &str, many: &str| format!("{n} {}", if n == 1 { one } else { many });
    match streak {
        0 => "None".into(),
        n if n > 0 => of(n.unsigned_abs(), "win", "wins"),
        n => of(n.unsigned_abs(), "loss", "losses"),
    }
}

/// The rows of the card under its name.
fn card_rows(card: &PlayerCardView) -> Vec<(&'static str, String)> {
    let mut rows = vec![
        ("Mode ELO", elo_text(card.mode_elo)),
        ("Global ELO", elo_text(card.global_elo)),
        ("Record", record_text(card)),
        ("Streak", streak_text(card.streak)),
    ];
    if card.best_rank > 0 {
        let mode = if card.best_mode.is_empty() { String::new() } else { format!(" in {}", card.best_mode) };
        rows.push(("Best rank", format!("{}{mode}", rank_text(card.best_rank))));
    }
    rows.extend(card.best_team.clone().map(|team| ("Best team", clip_chars(&team, 36))));
    rows.extend(card.coh2_imported_rank.map(|rank| ("CoH2 rank", format!("{rank} (imported)"))));
    rows
}

fn spawn_card_popup(mut commands: Commands) {
    commands
        .spawn((
            PlayerCardPopup,
            Interaction::default(),
            Node {
                position_type: PositionType::Absolute,
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                display: Display::None,
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            },
            BackgroundColor(Color::srgba(0.02, 0.02, 0.025, 0.60)),
            FocusPolicy::Block,
            GlobalZIndex(CARD_Z),
        ))
        .with_children(|screen| {
            screen.spawn((
                CardBody,
                // Takes the clicks on the card, which would close it on the screen behind.
                Interaction::default(),
                Node {
                    width: Val::Px(CARD_W),
                    max_width: Val::Percent(96.0),
                    flex_direction: FlexDirection::Column,
                    row_gap: Val::Px(8.0),
                    padding: UiRect::all(Val::Px(16.0)),
                    border: UiRect::all(Val::Px(2.0)),
                    ..default()
                },
                NoChrome,
                BackgroundColor(GUNMETAL_PANEL),
                BorderColor(MILITARY_BRASS),
                FocusPolicy::Block,
            ));
        });
}

/// Everything the card window shows. It is rebuilt when any of it changes.
#[derive(Clone, PartialEq)]
struct CardShown {
    card: PlayerCardView,
    career: Option<Career>,
    muted: bool,
    team_avg_elo: [Option<f64>; 2],
    win_prob_pct: Option<f64>,
}

fn spawn_card(body: &mut ChildBuilder, shown: &CardShown) {
    let card = &shown.card;
    body.spawn(Node { justify_content: JustifyContent::SpaceBetween, ..row(8.0) }).with_children(|head| {
        text(head, &clip_chars(&card.name, 24), 22.0, BRASS, None, ());
        button(head, CardButton::Close, "X", (), Val::Px(30.0), 26.0, 14.0, ROW_BG, STEEL_EDGE);
    });
    body.spawn(row(10.0)).with_children(|tags| {
        let (mark, tint) = if card.verified { ("\u{2605} Verified", GO_EDGE) } else { ("Not verified", MUTED) };
        text(tags, mark, 13.0, tint, None, ());
        for tag in [card.country_tag(), card.party_label()].into_iter().flatten() {
            text(tags, &tag, 13.0, PAPER, None, ());
        }
        if card.steam_linked {
            text(tags, "Steam linked", 13.0, MUTED, None, ());
        }
        // Neither a hidden army nor none at all.
        if Faction::from_code(&card.faction).is_some() {
            text(tags, faction_label(&card.faction), 13.0, MUTED, None, ());
        }
    });
    text(body, &rank_text(card.rank), 18.0, PAPER, None, ());
    body.spawn((
        Node {
            flex_direction: FlexDirection::Column,
            row_gap: Val::Px(4.0),
            padding: UiRect::all(Val::Px(10.0)),
            border: UiRect::all(Val::Px(1.0)),
            ..default()
        },
        NoChrome,
        BackgroundColor(PANEL_BG),
        BorderColor(STEEL_EDGE),
    ))
    .with_children(|rows| {
        for (label, value) in card_rows(card) {
            rows.spawn(row(8.0)).with_children(|line| {
                text(line, label, 13.0, MUTED, Some(110.0), ());
                text(line, &value, 13.0, PAPER, None, ());
            });
        }
    });
    if let Some(career) = &shown.career {
        spawn_coh2_record(body, career);
    }
    if let ([Some(a), Some(b)], Some(pct)) = (shown.team_avg_elo, shown.win_prob_pct) {
        // From this player's side.
        let (own, other, pct) = if card.team == 0 { (a, b, pct) } else { (b, a, 100.0 - pct) };
        let line = format!("Team average {own:.0} against {other:.0}: {pct:.0}% to win");
        text(body, &line, 12.0, MUTED, None, ());
    }
    let label = if shown.muted { "Unmute Player" } else { "Mute Player" };
    let edge = if shown.muted { GO_EDGE } else { BRASS };
    button(body, CardButton::Mute, label, (), Val::Percent(100.0), 30.0, 14.0, FIELD_BG, edge);
}

/// Standings and matches of a player's CoH2 career the card has room for.
const CARD_BOARDS: usize = 4;
const CARD_MATCHES: usize = 3;

/// What the player did in Company of Heroes 2, as the community site knows it.
fn spawn_coh2_record(body: &mut ChildBuilder, career: &Career) {
    let boards = career.best_boards();
    if !boards.is_empty() {
        text(body, "COH2 STANDINGS", 13.0, BRASS, None, ());
        body.spawn(coh2_list()).with_children(|list| {
            for board in boards.into_iter().take(CARD_BOARDS) {
                list.spawn(row(8.0)).with_children(|line| {
                    text(line, &format!("{} {}", board.mode, board.army), 12.0, MUTED, Some(110.0), ());
                    text(line, &board.line(), 12.0, PAPER, None, ());
                });
            }
        });
    }
    if !career.coh2_recent_matches.is_empty() {
        text(body, "LATEST COH2 MATCHES", 13.0, BRASS, None, ());
        body.spawn(coh2_list()).with_children(|list| {
            for played in career.coh2_recent_matches.iter().take(CARD_MATCHES) {
                let (result, tint) = if played.won { ("Won", GO_EDGE) } else { ("Lost", MUTED) };
                list.spawn(row(8.0)).with_children(|line| {
                    text(line, result, 12.0, tint, Some(34.0), ());
                    text(line, &coh2_match_title(played), 12.0, PAPER, None, ());
                });
            }
        });
    }
}

fn coh2_list() -> Node {
    Node { flex_direction: FlexDirection::Column, row_gap: Val::Px(2.0), ..default() }
}

/// Escape closes the card and nothing behind it, so this takes the key before the menus read
/// it. A chat line being typed is cancelled first.
fn close_card_on_escape(
    mut registry: ResMut<PlayerCardRegistry>,
    chat: Option<Res<ChatState>>,
    mut keys: ResMut<ButtonInput<KeyCode>>,
) {
    let typing = chat.is_some_and(|c| c.typing);
    if keys.just_pressed(KeyCode::Escape) && !typing && registry.inspected_card().is_some() {
        registry.inspected_player = None;
        keys.clear_just_pressed(KeyCode::Escape);
    }
}

#[allow(clippy::type_complexity)]
fn press_card_buttons(
    mut registry: ResMut<PlayerCardRegistry>,
    mut moderation: ResMut<ChatModeration>,
    mut ctrl: Option<ResMut<PlayerControlState>>,
    pressed: Query<(&Interaction, Option<&CardButton>), (Changed<Interaction>, Or<(With<CardButton>, With<PlayerCardPopup>)>)>,
) {
    let Some(name) = registry.inspected_card().map(|card| card.name.clone()) else { return };
    if let Some(ctrl) = ctrl.as_deref_mut() {
        claim_ui_pointer(ctrl, true);
    }
    let Some((_, kind)) = pressed.iter().find(|(i, _)| **i == Interaction::Pressed) else { return };
    match kind {
        // The dimmed screen round the card.
        None | Some(CardButton::Close) => registry.inspected_player = None,
        Some(CardButton::Mute) => {
            if !moderation.unmute(&name) {
                moderation.mute(&name);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn show_card(
    mut commands: Commands,
    registry: Res<PlayerCardRegistry>,
    online: Option<ResMut<OnlineState>>,
    lobby: Option<Res<LobbyState>>,
    moderation: Res<ChatModeration>,
    mut popups: Query<&mut Node, With<PlayerCardPopup>>,
    bodies: Query<Entity, With<CardBody>>,
    mut buttons: Query<(&CardButton, &Interaction, &mut BorderColor, &mut BackgroundColor)>,
    mut shown: Local<Option<CardShown>>,
) {
    let inspected = registry.inspected_card();
    // The community site fills in what the server does not know.
    let career = inspected.zip(online).zip(lobby).and_then(|((card, mut online), lobby)| {
        online.site.want(&card.name, &lobby);
        online.site.career_of(&card.name, &lobby).cloned()
    });
    let want = inspected.map(|card| CardShown {
        muted: moderation.is_muted(&card.name),
        card: card.clone().with_career(career.as_ref()),
        career: career.clone(),
        team_avg_elo: registry.team_avg_elo,
        win_prob_pct: registry.win_prob_pct,
    });
    for mut node in &mut popups {
        set_display(&mut node, want.is_some());
    }
    let muted = want.as_ref().is_some_and(|w| w.muted);
    for (kind, interaction, mut edge, mut bg) in &mut buttons {
        let (fill, border) = match kind {
            CardButton::Close => (ROW_BG, STEEL_EDGE),
            CardButton::Mute => (FIELD_BG, if muted { GO_EDGE } else { BRASS }),
        };
        let (fill, border) = button_hover_style(fill, border, *interaction);
        bg.set_if_neq(BackgroundColor(fill));
        edge.set_if_neq(BorderColor(border));
    }
    if *shown == want {
        return;
    }
    if let (Some(want), Ok(body)) = (&want, bodies.get_single()) {
        commands.entity(body).despawn_descendants().with_children(|body| spawn_card(body, want));
    }
    *shown = want;
}

// ---------------------------------------------------------------------------------------
// The stream overlay's file
// ---------------------------------------------------------------------------------------

#[derive(Serialize, PartialEq, Clone, Debug)]
struct MatchExport {
    version: u32,
    map: String,
    /// `2v2`.
    mode: String,
    teams: [TeamExport; 2],
}

#[derive(Serialize, PartialEq, Clone, Debug)]
struct TeamExport {
    average_elo: Option<f64>,
    win_probability_pct: Option<f64>,
    players: Vec<PlayerCardView>,
}

/// The match on the loading screen: the registry's cards, and the lobby's bare names for the
/// seats without one. `None` for a replay and before the match is known.
fn match_export(lobby: &LobbyState, registry: &PlayerCardRegistry) -> Option<MatchExport> {
    let loading = lobby.loading_match.as_ref().filter(|_| lobby.loading_visible)?;
    loading.local?;
    let mut all = PlayerCardRegistry::default();
    for slot in loading.lobby.slots.iter().filter(|s| s.controller != SlotController::Empty) {
        let name = match &slot.controller {
            SlotController::Human { name, .. } if !name.is_empty() => name.clone(),
            SlotController::Human { .. } => format!("Player {}", slot.player_id),
            _ => lobby.general_name(slot.player_id).unwrap_or_else(|| "CPU".to_string()),
        };
        let bare = PlayerCardView::new(name, slot.faction_code.clone(), slot.team);
        // The seat decides army and side: a card may be from before the draft.
        let card = registry.card_for_seat(slot.player_id, &bare.name).map_or(bare.clone(), |known| PlayerCardView {
            faction: bare.faction,
            team: bare.team,
            ..known.clone()
        });
        all.cards.insert(slot.player_id, card);
    }
    all.average();
    let teams = [0, 1].map(|team: u8| TeamExport {
        average_elo: all.team_avg_elo[usize::from(team)],
        win_probability_pct: all.win_prob_pct.map(|pct| if team == 0 { pct } else { 100.0 - pct }),
        players: all.cards.values().filter(|c| c.team == team).cloned().collect(),
    });
    Some(MatchExport {
        version: 1,
        map: lobby.loading_progress.as_ref().map(|(title, _)| title.clone()).unwrap_or_default(),
        mode: format!("{}v{}", teams[0].players.len(), teams[1].players.len()),
        teams,
    })
}

/// Write `current_match.json` when a match starts, if the player asked for it. A card that
/// arrives while the match loads is written too.
fn export_current_match(
    lobby: Option<Res<LobbyState>>,
    registry: Res<PlayerCardRegistry>,
    moderation: Res<ChatModeration>,
    mut written: Local<Option<MatchExport>>,
    mut warned: Local<bool>,
) {
    if !moderation.export_match_stats {
        return;
    }
    let Some(export) = lobby.and_then(|lobby| match_export(&lobby, &registry)) else {
        *written = None;
        return;
    };
    // Unit tests leave the player's folder alone.
    let Some(dir) = poz2_vfs::poz2_data_dir().filter(|_| !cfg!(test)) else { return };
    if written.as_ref() == Some(&export) {
        return;
    }
    match write_export(&dir, &export) {
        Ok(()) => *written = Some(export),
        // An overlay may hold the file open for a moment: the next frame tries again.
        Err(e) if !*warned => {
            *warned = true;
            warn!("{EXPORT_FILE} could not be written: {e}");
        }
        Err(_) => {}
    }
}

fn write_export(dir: &Path, export: &MatchExport) -> std::io::Result<()> {
    write_json_atomically(&dir.join(EXPORT_FILE), export)
}

// ---------------------------------------------------------------------------------------
// Match found
// ---------------------------------------------------------------------------------------

/// Calls the player back when the queue found a match.
#[derive(Resource, Debug, Default)]
pub struct MatchFoundAlert {
    pending: bool,
}

impl MatchFoundAlert {
    /// Ring the chime once and ask for attention on the taskbar.
    pub fn trigger(&mut self) {
        self.pending = true;
    }

    #[cfg(test)]
    pub(crate) fn is_ringing(&self) -> bool {
        self.pending
    }
}

#[allow(clippy::too_many_arguments)]
fn sound_match_found(
    mut commands: Commands,
    mut alert: ResMut<MatchFoundAlert>,
    bank: Option<Res<AudioBank>>,
    director: Option<Res<AudioDirector>>,
    sources: Option<ResMut<Assets<AudioSource>>>,
    windows: Query<(Entity, &Window), With<PrimaryWindow>>,
    winit: Option<NonSend<WinitWindows>>,
    mut made_up: Local<Option<Handle<AudioSource>>>,
) {
    if !alert.pending {
        return;
    }
    alert.pending = false;
    if let Some(mut sources) = sources {
        play_match_found_chime(&mut commands, bank.as_deref(), director.as_deref(), &mut sources, &mut made_up);
    }
    // Bevy's own `Window` has no such request. The default kind is the informational one: the
    // taskbar entry flashes until the window has the focus.
    if let (Ok((entity, window)), Some(winit)) = (windows.get_single(), winit)
        && !window.focused
        && let Some(native) = winit.get_window(entity)
    {
        native.request_user_attention(Some(Default::default()));
    }
}

// ---------------------------------------------------------------------------------------
// Plugin
// ---------------------------------------------------------------------------------------

pub(crate) struct PlayerCardsPlugin;

impl Plugin for PlayerCardsPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<PlayerCardRegistry>()
            .init_resource::<MatchFoundAlert>()
            .init_resource::<ChatModeration>()
            .add_systems(Startup, spawn_card_popup)
            .add_systems(PreUpdate, close_card_on_escape.after(bevy::input::InputSystem))
            .add_systems(
                Update,
                (
                    (press_card_buttons, show_card)
                        .chain()
                        .after(crate::gui::handle_command_gui_clicks)
                        .before(crate::input::handle_player_rts_input),
                    (show_session_cards, open_clicked_cards, sync_odds_bars).chain().before(press_card_buttons),
                    export_current_match,
                    sound_match_found,
                ),
            );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lobby::LoadingMatch;
    use crate::ui_chrome_tests::{cut_texts, flat_boxes, rect_of, spawn_screen, ui_app, with};

    fn anna() -> PlayerCardView {
        PlayerCardView {
            verified: true,
            steam_linked: true,
            country_code: Some("us".into()),
            party_tag: Some(1),
            global_elo: 1480.0,
            mode_elo: 1612.4,
            rank: 14,
            wins: 60,
            losses: 40,
            streak: 3,
            best_rank: 16,
            best_mode: "2v2".into(),
            best_team: Some("Anna + Boris".into()),
            coh2_imported_rank: Some(12),
            ..PlayerCardView::new("Anna", "soviet", 0)
        }
    }

    fn rated(name: &str, team: u8, elo: f64) -> PlayerCardView {
        PlayerCardView { mode_elo: elo, ..PlayerCardView::new(name, "german", team) }
    }

    #[test]
    fn the_badge_leaves_out_what_nobody_knows() {
        assert_eq!(compact_badge_text(&anna()), "[P1] R14 \u{2605} [US]");
        assert_eq!(compact_badge_text(&PlayerCardView::default()), "");
        let odd = PlayerCardView { rank: 200, country_code: Some("U<S".into()), ..anna() };
        assert_eq!(compact_badge_text(&odd), "[P1] R20 \u{2605}");
    }

    #[test]
    fn win_chances_add_up_and_follow_the_ratings() {
        assert_eq!(team_win_prob_pct(1500.0, 1500.0), 50.0);
        assert!((team_win_prob_pct(1900.0, 1500.0) - 90.909).abs() < 0.01);
        assert!((team_win_prob_pct(1600.0, 1450.0) + team_win_prob_pct(1450.0, 1600.0) - 100.0).abs() < 1e-9);
        assert_eq!(team_win_prob_pct(f64::NAN, 1500.0), 50.0);
    }

    #[test]
    fn averages_count_rated_players_only() {
        let mut cards = PlayerCardRegistry::default();
        cards.set_card(1, rated("A", 0, 1600.0));
        cards.set_card(2, rated("B", 0, 0.0));
        assert_eq!((cards.team_avg_elo, cards.win_prob_pct), ([Some(1600.0), None], None));
        cards.set_card(3, PlayerCardView { global_elo: 1400.0, ..rated("C", 1, 0.0) });
        assert_eq!(cards.team_avg_elo, [Some(1600.0), Some(1400.0)]);
        assert!(cards.win_prob_pct.unwrap() > 70.0);
        assert!(cards.card_for_seat(1, "a").is_some() && cards.card_for_seat(1, "C").is_none());
        cards.clear();
        assert_eq!(cards, PlayerCardRegistry::default());
    }

    #[test]
    fn the_rows_spell_the_numbers_out() {
        let rows = card_rows(&anna());
        let value = |label: &str| rows.iter().find(|(l, _)| *l == label).map(|(_, v)| v.as_str());
        assert_eq!(value("Mode ELO"), Some("1612"));
        assert_eq!(value("Record"), Some("60 W / 40 L (60%)"));
        assert_eq!(value("Streak"), Some("3 wins"));
        assert_eq!(value("Best rank"), Some("Rank 16  Lieutenant in 2v2"));
        assert_eq!(value("CoH2 rank"), Some("12 (imported)"));
        let rows = card_rows(&PlayerCardView { streak: -1, ..PlayerCardView::default() });
        assert_eq!(rows[0].1, "Unrated");
        assert_eq!(rows[2].1, "No matches yet");
        assert_eq!(rows[3].1, "1 loss");
        assert_eq!(rows.len(), 4, "nothing made up for the rest");
    }

    fn card_app(w: f32, h: f32) -> App {
        let mut app = ui_app(w, h);
        app.init_resource::<PlayerControlState>().add_plugins(PlayerCardsPlugin);
        app.world_mut().resource_mut::<PlayerCardRegistry>().set_card(1, anna());
        app.world_mut().resource_mut::<PlayerCardRegistry>().set_card(2, rated("Boris", 1, 1500.0));
        spawn_screen(&mut app, |_, _| {});
        app
    }

    fn open(app: &mut App) {
        app.world_mut().resource_mut::<PlayerCardRegistry>().inspected_player = Some("anna".into());
        for _ in 0..4 {
            app.update();
        }
    }

    fn press(app: &mut App, entity: Entity) {
        app.world_mut().entity_mut(entity).insert(Interaction::Pressed);
        app.world_mut().run_schedule(Update);
        for _ in 0..3 {
            app.update();
        }
    }

    fn card_button(app: &mut App, want: CardButton) -> Entity {
        let world = app.world_mut();
        world.query::<(Entity, &CardButton)>().iter(world).find(|(_, b)| **b == want).unwrap().0
    }

    fn is_open(app: &mut App) -> bool {
        let popup = with::<PlayerCardPopup>(app)[0];
        let shown = app.world().get::<Node>(popup).unwrap().display != Display::None;
        assert_eq!(shown, app.world().resource::<PlayerCardRegistry>().inspected_card().is_some());
        shown
    }

    #[test]
    fn the_card_fits_every_window() {
        for (w, h) in [(1280.0, 720.0), (1920.0, 1080.0), (3840.0, 2160.0)] {
            let mut app = card_app(w, h);
            assert!(!is_open(&mut app));
            open(&mut app);
            assert!(is_open(&mut app));
            let screen = Rect::from_corners(Vec2::ZERO, Vec2::new(w, h) / app.world().resource::<UiScale>().0);
            let body = with::<CardBody>(&mut app)[0];
            let body = rect_of(app.world(), body).unwrap();
            assert!(screen.contains(body.min) && screen.contains(body.max), "{w}x{h}: {body:?}");
            assert_eq!(cut_texts(&mut app), Vec::<String>::new(), "{w}x{h}");
            assert_eq!(flat_boxes(&mut app), Vec::<String>::new(), "{w}x{h}");
        }
    }

    /// The cards follow the session's seats, a click on a name opens one, and the menu forgets
    /// them.
    #[test]
    fn a_session_fills_the_cards_and_a_click_on_a_name_opens_one() {
        let session = || {
            let cfg = poz2_net::SessionConfig {
                team_size: poz2_net::TeamSize::OneVOne,
                automatch: Some(poz2_net::AutomatchPlan {
                    map: "2p_langres".into(),
                    seats: ["Anna", "Boris"]
                        .iter()
                        .enumerate()
                        .map(|(i, name)| poz2_net::ReservedSeat {
                            name: (*name).into(),
                            team: i as u8,
                            faction_code: ["soviet", "german"][i].into(),
                            card: Some(PlayerCard { name: (*name).into(), mode_elo: 1600.0 - 200.0 * i as f64, rank: 14, ..PlayerCard::default() }),
                            ..Default::default()
                        })
                        .collect(),
                    ..Default::default()
                }),
                ..Default::default()
            };
            poz2_net::SessionCore::new(cfg, poz2_net::PrivateEloStore::in_memory()).lobby()
        };
        let mut seated = session();
        for seat in &mut seated.seats {
            seat.status = poz2_net::SeatStatus::Connected;
        }
        let mut cards = PlayerCardRegistry::default();
        cards.show_session(&seated);
        assert_eq!(cards.card_named("anna").unwrap().rank, 14);
        assert_eq!(cards.team_avg_elo, [Some(1600.0), Some(1400.0)]);
        // A computer has no card, and a seat somebody left has none either.
        seated.seats[0].ai_difficulty = Some(12);
        seated.seats[1].status = poz2_net::SeatStatus::Open;
        cards.show_session(&seated);
        assert_eq!(cards, PlayerCardRegistry::default());

        let mut app = card_app(1920.0, 1080.0);
        app.insert_resource(LobbyState::new(Vec::new(), "maps/test.sgb", true));
        app.world_mut().resource_mut::<LobbyState>().open = false;
        let link = |app: &mut App, name: &str| {
            app.world_mut().spawn((Node::default(), PlayerNameLink(name.into()), Interaction::default())).id()
        };
        let (known, unknown) = (link(&mut app, "Anna"), link(&mut app, "CPU 1"));
        press(&mut app, unknown);
        assert!(!is_open(&mut app));
        press(&mut app, known);
        assert!(is_open(&mut app));
        app.world_mut().resource_mut::<LobbyState>().open = true;
        app.update();
        app.update();
        assert!(!is_open(&mut app), "back in the menu");
        assert!(app.world().resource::<PlayerCardRegistry>().card_named("Anna").is_none());
    }

    #[test]
    fn the_x_a_click_outside_and_escape_close_the_card() {
        let mut app = card_app(1920.0, 1080.0);
        open(&mut app);
        let x = card_button(&mut app, CardButton::Close);
        press(&mut app, x);
        assert!(!is_open(&mut app));
        open(&mut app);
        let body = with::<CardBody>(&mut app)[0];
        press(&mut app, body);
        assert!(is_open(&mut app), "a click on the card is not outside it");
        let outside = with::<PlayerCardPopup>(&mut app)[0];
        press(&mut app, outside);
        assert!(!is_open(&mut app));

        #[derive(Resource, Default)]
        struct EscapesBehind(u32);
        app.init_resource::<EscapesBehind>().add_systems(
            Update,
            |keys: Res<ButtonInput<KeyCode>>, mut seen: ResMut<EscapesBehind>| {
                seen.0 += u32::from(keys.just_pressed(KeyCode::Escape));
            },
        );
        open(&mut app);
        for behind in [0, 1] {
            for state in [bevy::input::ButtonState::Pressed, bevy::input::ButtonState::Released] {
                app.world_mut().send_event(bevy::input::keyboard::KeyboardInput {
                    key_code: KeyCode::Escape,
                    logical_key: bevy::input::keyboard::Key::Escape,
                    state,
                    repeat: false,
                    window: Entity::PLACEHOLDER,
                });
                app.update();
            }
            assert!(!is_open(&mut app));
            assert_eq!(app.world().resource::<EscapesBehind>().0, behind, "one press closes one window");
        }
    }

    #[test]
    fn the_card_mutes_and_unmutes_its_player() {
        let mut app = card_app(1920.0, 1080.0);
        open(&mut app);
        for (muted, label) in [(true, "Unmute Player"), (false, "Mute Player")] {
            let mute = card_button(&mut app, CardButton::Mute);
            press(&mut app, mute);
            assert_eq!(app.world().resource::<ChatModeration>().is_muted("Anna"), muted);
            let world = app.world_mut();
            assert!(world.query::<&Text>().iter(world).any(|t| t.0 == label), "{label}");
            assert!(is_open(&mut app));
        }
    }

    #[test]
    fn the_export_is_the_match_and_nothing_private() {
        let mut lobby = LobbyState::new(Vec::new(), "maps/test.sgb", true);
        let mut config = lobby.lobby.clone();
        config.slots[0].controller = SlotController::Human { name: "Anna".into(), connected: true };
        let seat = config.slots[0].player_id;
        let mut cards = PlayerCardRegistry::default();
        cards.set_card(seat, anna());
        assert_eq!(match_export(&lobby, &cards), None, "nothing is loading");
        lobby.loading_visible = true;
        lobby.loading_progress = Some(("Langres".into(), 0.0));
        lobby.loading_match = Some(LoadingMatch { lobby: config, local: Some(seat), session: false });
        let export = match_export(&lobby, &cards).unwrap();
        assert_eq!((export.map.as_str(), export.mode.as_str()), ("Langres", "1v1"));
        assert_eq!(export.teams[0].average_elo, Some(1612.4));
        assert_eq!(export.teams[1].win_probability_pct, None, "the computer has no rating");

        let dir = std::env::temp_dir().join(format!("poz2-match-export-{}", std::process::id()));
        write_export(&dir, &export).unwrap();
        let json: serde_json::Value = serde_json::from_slice(&std::fs::read(dir.join(EXPORT_FILE)).unwrap()).unwrap();
        assert_eq!(json["teams"][0]["players"][0]["name"], "Anna");
        assert_eq!(json["teams"][0]["players"][0]["rank"], 14);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1, "no half-written file stays");
        let _ = std::fs::remove_dir_all(dir);

        lobby.loading_match.as_mut().unwrap().local = None;
        assert_eq!(match_export(&lobby, &cards), None, "a replay is not a match being played");
    }

    #[test]
    fn the_alert_rings_once_without_an_install_or_a_window() {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, AssetPlugin::default()))
            .init_asset::<AudioSource>()
            .init_resource::<MatchFoundAlert>()
            .add_systems(Update, sound_match_found);
        let ringing = |app: &mut App| with::<AudioPlayer>(app).len();
        app.update();
        assert_eq!(ringing(&mut app), 0);
        app.world_mut().resource_mut::<MatchFoundAlert>().trigger();
        for _ in 0..3 {
            app.update();
        }
        assert_eq!(ringing(&mut app), 1);
        let mut director = AudioDirector::default();
        director.muted = true;
        app.insert_resource(director);
        app.world_mut().resource_mut::<MatchFoundAlert>().trigger();
        app.update();
        assert_eq!(ringing(&mut app), 1, "the sound switch silences it like everything else");
    }
}
