//! Player cards: who the others in a match or a session's room are.
//!
//! [`PlayerCardRegistry`] holds one [`PlayerCardView`] per seat, by `player_id`, as the session's
//! lobby describes them ([`show_session_cards`]). From it come the short badge beside a name
//! ([`compact_badge_text`]), the bar with both teams' chances ([`spawn_odds_bar`]), the card
//! window ([`PlayerNameLink`] opens it on a click, and [`crate::player_profile`] is the longer
//! read behind it) and `current_match.json`, which a stream
//! overlay can read when the player switches the export on.
//!
//! [`MatchFoundAlert`] calls a player who is in another window: a chime, and the taskbar entry
//! asks for attention.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use bevy::prelude::*;
use bevy::ui::FocusPolicy;
use bevy::window::PrimaryWindow;
use bevy::winit::WinitWindows;
use poz2_net::{
    LadderStanding, MAX_RANK_LEVEL, PlayerCard, SessionLobby, SessionSeat, SlotController, faction_label, position_label, rank_title, split_tag,
};
use poz2_sim::Faction;
use poz2_version::same_name;
use serde::Serialize;

use crate::audio::{AudioBank, AudioDirector, play_match_found_chime};
use crate::{SessionPeerBridge, SimResource};
use crate::chat_ping::{ChatModeration, mute_key, write_json_atomically};
use crate::input::{PlayerControlState, claim_ui_pointer};
use crate::lobby::friends_ui::add_friend;
use crate::lobby::online::{OnlineState, ask_about};
use crate::lobby::widgets::{button, row, set_text, text, thousands};
use crate::lobby::{
    BRASS, FIELD_BG, GO_EDGE, GUNMETAL_PANEL, LobbyState, MILITARY_BRASS, MUTED, PANEL_BG, PAPER, ROW_BG, STEEL_EDGE,
    button_hover_style, set_display,
};
use crate::player_names::{NameSource, SeatPilot, clip_name, is_own_name, names_apart, pilot_of_person};
use crate::player_profile::{MatchPlayerName, ProfileView, press_profile_buttons, scroll_profile, show_profile};
use crate::postgame::clip_chars;
use crate::site_ladder::{Career, coh2_match_title};
use crate::ui_button::Interaction;
use crate::ui_chrome::NoChrome;

/// Over the lobby, its sheets, the Tab overlay, Options (236) and the loading screen (240).
pub(crate) const CARD_Z: i32 = 242;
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
    /// 1-based place on the board of the queue being played.
    pub position: Option<u32>,
    /// Their best place on any board, and which queue's it is.
    pub best_position: Option<u32>,
    pub best_position_mode: String,
    /// The player's public ID and the four digits behind `Name#`, of whoever has proven a key.
    /// They are for asking about exactly this player ([`Self::full_name`]).
    #[serde(skip)]
    pub player_id: Option<String>,
    #[serde(skip)]
    pub discriminator: Option<String>,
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
            position: card.position,
            best_position: card.best_position,
            best_position_mode: card.best_position_mode.clone(),
            player_id: card.player_id.clone(),
            discriminator: card.discriminator.clone(),
        }
    }

    /// `Name#1234`, by which the server, the site and the mute list know this player and nobody
    /// else. The name alone where no tag is known, and no second tag behind one that is there.
    pub(crate) fn full_name(&self) -> String {
        let Some(tag) = &self.discriminator else { return self.name.clone() };
        let has_it = split_tag(&self.name).is_some_and(|(_, its)| its == *tag || Some(&its) == self.player_id.as_ref());
        if has_it { self.name.clone() } else { format!("{}#{tag}", self.name.trim()) }
    }

    /// Whether `other` can be about the same player: the same ID, or without one the same name
    /// and no other tag.
    fn may_be(&self, other: &Self) -> bool {
        if let (Some(id), Some(theirs)) = (&self.player_id, &other.player_id) {
            return id == theirs;
        }
        let (a, b) = (self.full_name(), other.full_name());
        let bare = |full: &str| split_tag(full).map(|(name, _)| name.to_string());
        same_name(&a, &b) || bare(&a).is_some_and(|a| same_name(&a, &b)) || bare(&b).is_some_and(|b| same_name(&a, &b))
    }

    /// What one row of the leaderboard tells about its player.
    pub fn from_standing(row: &LadderStanding) -> Self {
        Self {
            mode_elo: row.elo,
            rank: row.rank,
            wins: row.wins,
            losses: row.losses,
            streak: row.streak,
            position: (row.position > 0).then_some(row.position),
            ..Self::new(row.name.clone(), row.faction.clone(), 0)
        }
    }

    /// Whether more is known than a name.
    pub(crate) fn is_known(&self) -> bool {
        self.verified || self.rank > 0 || self.rating().is_some()
    }

    /// With what the community site knows about the player.
    pub(crate) fn with_career(mut self, career: Option<&Career>) -> Self {
        let Some(career) = career else { return self };
        // The site lists their ratings best first.
        if let Some(best) = career.ratings.first().filter(|_| self.rating().is_none()) {
            self.mode_elo = best.elo;
            self.global_elo = best.global_elo;
            (self.rank, self.streak) = (best.rank, best.streak);
            (self.wins, self.losses) = (best.wins, best.losses);
        }
        let place = career.ratings.iter().filter(|r| r.position > 0).min_by_key(|r| r.position);
        if let Some(place) = place.filter(|_| self.position.is_none() && self.best_position.is_none()) {
            self.best_position = Some(place.position);
            self.best_position_mode.clone_from(&place.mode);
        }
        if !career.verified() {
            return self;
        }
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

    /// `[P1] [US]`, where the rank is said elsewhere.
    pub(crate) fn party_and_country(&self) -> String {
        let parts: Vec<String> = [self.party_label(), self.country_tag()].into_iter().flatten().collect();
        parts.join(" ")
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
    /// The open card is of somebody in a seat, whom the server has not verified: they go by a
    /// name the community site knows, which is no proof of who they are.
    name_only: bool,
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
        let names = names_apart(&session.seats);
        for (seat, name) in session.seats.iter().zip(names).filter(|(seat, _)| people().any(|p| p.player_id == seat.player_id)) {
            self.set_card(seat.player_id, PlayerCardView { name, ..PlayerCardView::from_net(seat) });
        }
    }

    /// Open the card of a player from the leaderboard.
    pub fn show_looked_up(&mut self, card: PlayerCardView) {
        self.name_only = false;
        self.inspected_player = Some(card.name.clone());
        self.looked_up = Some(card);
    }

    /// Open the card of the player called `name`, whoever they are.
    pub fn show_named(&mut self, name: &str) {
        let card = self.card_named(name).cloned();
        self.show_looked_up(card.unwrap_or_else(|| PlayerCardView::new(name.trim(), "", 0)));
    }

    /// Open the card of whoever sits in a seat under `name`. Only the server, or being that
    /// player (`me`), makes them the verified player of that name.
    fn show_seated(&mut self, name: &str, me: bool) {
        let proven = me || self.card_named(name).is_some_and(|card| card.verified);
        self.show_named(name);
        self.name_only = !proven;
    }

    /// The open card with what the community site knows about its player.
    pub(crate) fn inspected_with(&self, career: Option<&Career>) -> Option<PlayerCardView> {
        let mut card = self.inspected_card()?.clone().with_career(career);
        card.verified &= !self.name_only;
        card.steam_linked &= !self.name_only;
        Some(card)
    }

    /// The server told more about a player whose card was opened. It changes in place, under the
    /// name it was opened by, and a card closed in the meantime stays closed.
    pub(crate) fn learned(&mut self, card: PlayerCardView) {
        let Some(shown) = self.looked_up.as_mut().filter(|shown| shown.may_be(&card)) else { return };
        let faction = if card.faction.is_empty() { std::mem::take(&mut shown.faction) } else { card.faction.clone() };
        *shown = PlayerCardView { faction, name: std::mem::take(&mut shown.name), team: shown.team, ..card };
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
        let seated = self.card_named(name);
        let looked_up = self.looked_up.as_ref().filter(|card| mute_key(&card.name) == mute_key(name));
        seated.filter(|card| card.is_known()).or(looked_up).or(seated)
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
    links: Query<(&PlayerNameLink, &Interaction, Has<MatchPlayerName>), Changed<Interaction>>,
    mut registry: ResMut<PlayerCardRegistry>,
    online: Option<ResMut<OnlineState>>,
    lobby: Option<Res<LobbyState>>,
) {
    let mut clicked = links.iter().filter(|(_, interaction, _)| **interaction == Interaction::Pressed);
    let Some((PlayerNameLink(name), _, played)) = clicked.find(|(link, ..)| !link.0.trim().is_empty()) else { return };
    if played {
        // From the list of an automatch, whose players were proven.
        registry.show_named(name);
    } else {
        let full = registry.card_named(name).map_or_else(|| name.clone(), PlayerCardView::full_name);
        let me = lobby.as_ref().is_some_and(|lobby| is_own_name(&full, lobby));
        registry.show_seated(name, me);
    }
    if let (Some(mut online), Some(lobby), Some(card)) = (online, lobby, registry.inspected_card()) {
        let (mode, army) = (online.am_mode, registry.card_named(name).map(|card| card.faction.clone()));
        ask_about(&mut online, &lobby, &card.full_name(), mode, &army.unwrap_or_default());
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

pub(crate) fn spawn_odds_bar(parent: &mut ChildSpawnerCommands<'_>, width: Val) {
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

/// The card itself.
#[derive(Component)]
pub(crate) struct CardBody;

/// The parts of the card that change. Each is rebuilt by itself, and only when what it says
/// changes: the card stays as it is on screen while more about the player comes in.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
enum CardPart {
    /// Name, country and army.
    Who,
    Standing,
    Coh2,
    Odds,
}

#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CardButton {
    Close,
    /// The longer read: every standing and match.
    Stats,
    AddFriend,
    /// Mute or unmute the player on the card.
    Mute,
}

/// The caption of a [`CardButton`] that has more than one.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
struct CardLabel(CardButton);

fn elo_text(elo: f64) -> String {
    if elo.is_finite() && elo > 0.0 { format!("{elo:.0}") } else { "Unrated".into() }
}

fn rank_text(rank: u8) -> String {
    match rank.min(MAX_RANK_LEVEL) {
        0 => "Unranked".into(),
        rank => format!("Level {rank}  {}", rank_title(rank)),
    }
}

/// `#1 · 1,642 ELO · Lv 15`: the place in the queue being played, or else the best one
/// anywhere. Without what nobody knows.
pub(crate) fn standing_line(card: &PlayerCardView) -> String {
    let place = match (card.position, card.best_position) {
        (Some(place), _) => Some(position_label(place)),
        (None, Some(best)) => Some(format!("{} {}", position_label(best), card.best_position_mode).trim_end().to_string()),
        (None, None) => None,
    };
    let elo = card.rating().map(|elo| format!("{} ELO", thousands(elo)));
    let level = (card.rank > 0).then(|| format!("Lv {}", card.rank.min(MAX_RANK_LEVEL)));
    let parts: Vec<String> = [place, elo, level].into_iter().flatten().collect();
    if parts.is_empty() { "Unranked".into() } else { parts.join(" \u{b7} ") }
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
        rows.push(("Best level", format!("{}{mode}", rank_text(card.best_rank))));
    }
    if let Some(best) = card.best_position {
        let mode = if card.best_position_mode.is_empty() { String::new() } else { format!(" in {}", card.best_position_mode) };
        rows.push(("Best position", format!("{}{mode}", position_label(best))));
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
            screen
                .spawn((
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
                    BorderColor::all(MILITARY_BRASS),
                    FocusPolicy::Block,
                ))
                .with_children(|body| {
                    body.spawn(Node { align_items: AlignItems::FlexStart, ..row(8.0) }).with_children(|head| {
                        head.spawn((CardPart::Who, Node { flex_grow: 1.0, flex_basis: Val::Px(0.0), ..part_node() }));
                        button(head, CardButton::Close, "X", (), Val::Px(30.0), 26.0, 14.0, ROW_BG, STEEL_EDGE);
                    });
                    body.spawn((CardPart::Standing, part_node()));
                    body.spawn((CardPart::Coh2, Node { min_height: Val::Px(COH2_H), ..part_node() }));
                    body.spawn((CardPart::Odds, part_node()));
                    let full = Val::Percent(100.0);
                    button(body, CardButton::Stats, "ADVANCED STATS", (), full, 34.0, 15.0, ROW_BG, GO_EDGE);
                    body.spawn(row(8.0)).with_children(|r| {
                        for (kind, label) in [(CardButton::AddFriend, "Add Friend"), (CardButton::Mute, "Mute Player")] {
                            let half = Val::Px((CARD_W - 36.0 - 8.0) * 0.5);
                            button(r, kind, label, CardLabel(kind), half, 30.0, 14.0, FIELD_BG, BRASS);
                        }
                    });
                });
            crate::player_profile::spawn_profile(screen);
        });
}

fn part_node() -> Node {
    Node { flex_direction: FlexDirection::Column, row_gap: Val::Px(8.0), flex_shrink: 0.0, ..default() }
}

/// What the community site has to say on the card.
#[derive(Clone, Debug, Default, PartialEq)]
enum Coh2Shown {
    #[default]
    Asking,
    Nothing,
    /// Standings as queue and army, and the line beside; matches won or lost.
    Record(Vec<(String, String)>, Vec<(bool, String)>),
}

impl Coh2Shown {
    fn new(career: Option<&Career>, asking: bool) -> Self {
        let boards: Vec<_> = career.map_or_else(Vec::new, |career| {
            let best = career.best_boards().into_iter().take(CARD_BOARDS);
            best.map(|board| (format!("{} {}", board.mode, board.army), board.line())).collect()
        });
        let matches: Vec<_> = career.map_or_else(Vec::new, |career| {
            let latest = career.coh2_recent_matches.iter().take(CARD_MATCHES);
            latest.map(|played| (played.won, coh2_match_title(played))).collect()
        });
        match (boards.is_empty() && matches.is_empty(), asking) {
            (false, _) => Self::Record(boards, matches),
            (true, true) => Self::Asking,
            (true, false) => Self::Nothing,
        }
    }
}

/// Everything the card window shows.
#[derive(Clone, PartialEq)]
struct CardShown {
    card: PlayerCardView,
    /// The player at this computer sees their own tag.
    own_tag: Option<String>,
    /// Who commands their army in the match that runs, if they play in it.
    pilot: SeatPilot,
    coh2: Coh2Shown,
    team_avg_elo: [Option<f64>; 2],
    win_prob_pct: Option<f64>,
}

impl CardShown {
    /// Whether `part` says the same of `other`.
    fn same(&self, other: &Self, part: CardPart) -> bool {
        match part {
            CardPart::Who => self.card == other.card && self.own_tag == other.own_tag && self.pilot == other.pilot,
            CardPart::Standing => self.card == other.card,
            CardPart::Coh2 => self.coh2 == other.coh2,
            CardPart::Odds => {
                let odds = |s: &Self| (s.team_avg_elo, s.win_prob_pct, s.card.team);
                odds(self) == odds(other)
            }
        }
    }
}

fn spawn_part(part: CardPart, body: &mut ChildSpawnerCommands, shown: &CardShown) {
    match part {
        CardPart::Who => spawn_who(body, &shown.card, shown.own_tag.as_deref(), shown.pilot),
        CardPart::Standing => spawn_standing(body, &shown.card),
        CardPart::Coh2 => spawn_coh2_record(body, &shown.coh2),
        CardPart::Odds => {
            if let ([Some(a), Some(b)], Some(pct)) = (shown.team_avg_elo, shown.win_prob_pct) {
                // From this player's side.
                let (own, other, pct) = if shown.card.team == 0 { (a, b, pct) } else { (b, a, 100.0 - pct) };
                let line = format!("Team average {own:.0} against {other:.0}: {pct:.0}% to win");
                text(body, &line, 12.0, MUTED, None, ());
            }
        }
    }
}

fn spawn_who(body: &mut ChildSpawnerCommands, card: &PlayerCardView, own_tag: Option<&str>, pilot: SeatPilot) {
    let (name, tag) = name_and_tag(&clip_name(&card.name, 24), own_tag);
    body.spawn(Node { align_items: AlignItems::Baseline, ..row(0.0) }).with_children(|line| {
        text(line, &name, 22.0, BRASS, None, ());
        text(line, &tag, 17.0, MUTED, None, ());
    });
    if pilot != SeatPilot::Own {
        text(body, pilot.tag(), 13.0, pilot.color(), None, ());
    }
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
}

/// The parts of a shown name, the tag to be drawn quieter: the one it comes with, or `own`.
pub(crate) fn name_and_tag(name: &str, own: Option<&str>) -> (String, String) {
    match (split_tag(name), own) {
        (Some((bare, tag)), None) => (bare.to_string(), format!("#{tag}")),
        (Some((bare, tag)), Some(own)) if tag == own => (bare.to_string(), format!("#{tag}")),
        (_, own) => (name.to_string(), own.map(|tag| format!("#{tag}")).unwrap_or_default()),
    }
}

fn spawn_standing(body: &mut ChildSpawnerCommands, card: &PlayerCardView) {
    text(body, &standing_line(card), 18.0, PAPER, None, ());
    text(body, &rank_text(card.rank), 13.0, MUTED, None, ());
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
        BorderColor::all(STEEL_EDGE),
    ))
    .with_children(|rows| {
        for (label, value) in card_rows(card) {
            rows.spawn(row(8.0)).with_children(|line| {
                text(line, label, 13.0, MUTED, Some(110.0), ());
                text(line, &value, 13.0, PAPER, None, ());
            });
        }
    });
}

/// Standings and matches of a player's CoH2 career the card has room for.
const CARD_BOARDS: usize = 4;
const CARD_MATCHES: usize = 3;
/// The room all of them take. It is kept from the start, so the card does not grow under the
/// pointer when the answer comes.
const COH2_H: f32 = 176.0;

/// What the player did in Company of Heroes 2, as the community site knows it.
fn spawn_coh2_record(body: &mut ChildSpawnerCommands, shown: &Coh2Shown) {
    let (boards, matches) = match shown {
        Coh2Shown::Asking => return text(body, "Asking the community site for their record...", 13.0, MUTED, None, ()),
        Coh2Shown::Nothing => return text(body, "No Company of Heroes 2 record is known.", 13.0, MUTED, None, ()),
        Coh2Shown::Record(boards, matches) => (boards, matches),
    };
    if !boards.is_empty() {
        text(body, "COH2 STANDINGS", 13.0, BRASS, None, ());
        body.spawn(coh2_list()).with_children(|list| {
            for (queue, line) in boards {
                list.spawn(row(8.0)).with_children(|r| {
                    text(r, queue, 12.0, MUTED, Some(110.0), ());
                    text(r, line, 12.0, PAPER, None, ());
                });
            }
        });
    }
    if !matches.is_empty() {
        text(body, "LATEST COH2 MATCHES", 13.0, BRASS, None, ());
        body.spawn(coh2_list()).with_children(|list| {
            for (won, title) in matches {
                let (result, tint) = if *won { ("Won", GO_EDGE) } else { ("Lost", MUTED) };
                list.spawn(row(8.0)).with_children(|r| {
                    text(r, result, 12.0, tint, Some(34.0), ());
                    text(r, title, 12.0, PAPER, None, ());
                });
            }
        });
    }
}

fn coh2_list() -> Node {
    Node { flex_direction: FlexDirection::Column, row_gap: Val::Px(2.0), ..default() }
}

/// One step back: out of the longer read to the card, then out of the card.
pub(crate) fn close_top_card(registry: &mut PlayerCardRegistry, profile: Option<&mut ProfileView>) {
    if !profile.is_some_and(|profile| std::mem::take(&mut profile.open)) {
        registry.inspected_player = None;
    }
}

#[allow(clippy::type_complexity, clippy::too_many_arguments)]
fn press_card_buttons(
    mut registry: ResMut<PlayerCardRegistry>,
    mut profile: ResMut<ProfileView>,
    mut moderation: ResMut<ChatModeration>,
    mut online: Option<ResMut<OnlineState>>,
    mut lobby: Option<ResMut<LobbyState>>,
    mut ctrl: Option<ResMut<PlayerControlState>>,
    pressed: Query<(&Interaction, Option<&CardButton>), (Changed<Interaction>, Or<(With<CardButton>, With<PlayerCardPopup>)>)>,
) {
    let Some((name, full)) = registry.inspected_card().map(|card| (card.name.clone(), card.full_name())) else { return };
    if let Some(ctrl) = ctrl.as_deref_mut() {
        claim_ui_pointer(ctrl, true);
    }
    let Some((_, kind)) = pressed.iter().find(|(i, _)| **i == Interaction::Pressed) else { return };
    match kind {
        // The dimmed screen round the card.
        None | Some(CardButton::Close) => registry.inspected_player = None,
        Some(CardButton::Stats) => profile.show(&name),
        Some(CardButton::AddFriend) => {
            if let (Some(online), Some(lobby)) = (online.as_deref_mut(), lobby.as_deref_mut()) {
                add_friend(online, lobby, &full);
            }
        }
        Some(CardButton::Mute) => {
            if !moderation.unmute(&full) {
                moderation.mute(&full);
            }
        }
    }
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn show_card(
    mut commands: Commands,
    registry: Res<PlayerCardRegistry>,
    profile: Res<ProfileView>,
    mut online: Option<ResMut<OnlineState>>,
    lobby: Option<Res<LobbyState>>,
    moderation: Res<ChatModeration>,
    mut popups: Query<&mut Node, (With<PlayerCardPopup>, Without<CardBody>, Without<CardButton>)>,
    mut bodies: Query<&mut Node, (With<CardBody>, Without<CardButton>)>,
    parts: Query<(Entity, &CardPart)>,
    mut buttons: Query<(&CardButton, &Interaction, &mut Node, &mut BorderColor, &mut BackgroundColor)>,
    mut labels: Query<(&CardLabel, &mut Text)>,
    mut shown: Local<Option<CardShown>>,
    sim: Option<Res<SimResource>>,
    names: NameSource,
) {
    let inspected = registry.inspected_card();
    for mut node in &mut popups {
        set_display(&mut node, inspected.is_some());
    }
    for mut node in &mut bodies {
        set_display(&mut node, !profile.open);
    }
    let Some(card) = inspected else {
        *shown = None;
        return;
    };
    let playing = lobby.as_deref().is_some_and(|l| !l.open) && names.replay().is_none();
    let pilot = sim.filter(|_| playing).map_or(SeatPilot::Own, |sim| pilot_of_person(&sim, &card.name));
    let full = card.full_name();
    let me = lobby.as_deref().is_some_and(|lobby| is_own_name(&full, lobby));
    // Their own tag, for telling their friends; another player's where the name needs one.
    let own_tag = lobby.as_deref().filter(|_| me).and_then(crate::lobby::own_tag::own_tag).map(|(_, tag)| tag);
    // The community site fills in what the server does not know.
    let site = online.as_mut().map(|online| &mut online.bypass_change_detection().site).zip(lobby.as_deref());
    let want = |career: Option<&Career>, asking| CardShown {
        card: registry.inspected_with(career).unwrap_or_default(),
        own_tag: own_tag.clone(),
        pilot,
        coh2: Coh2Shown::new(career, asking),
        team_avg_elo: registry.team_avg_elo,
        win_prob_pct: registry.win_prob_pct,
    };
    let want = match site {
        Some((site, lobby)) => {
            site.want(&full, lobby);
            want(site.career_of(&full, lobby), site.is_asking(&full))
        }
        None => want(None, false),
    };
    for (entity, part) in &parts {
        if !shown.as_ref().is_some_and(|before| before.same(&want, *part)) {
            commands.entity(entity).despawn_children().with_children(|body| spawn_part(*part, body, &want));
        }
    }

    let muted = moderation.is_muted(&full);
    let friend = online.as_ref().is_some_and(|online| online.social.friends.is_friend_id(card.player_id.as_deref(), &full));
    let asked = online.as_ref().is_some_and(|online| online.social.friends.has_asked(&full));
    for (kind, interaction, mut node, mut edge, mut bg) in &mut buttons {
        let (fill, border, there) = match kind {
            CardButton::Close => (ROW_BG, STEEL_EDGE, true),
            CardButton::Stats => (ROW_BG, GO_EDGE, true),
            CardButton::AddFriend => (FIELD_BG, if friend { STEEL_EDGE } else { BRASS }, online.is_some() && !me),
            CardButton::Mute => (FIELD_BG, if muted { GO_EDGE } else { BRASS }, true),
        };
        set_display(&mut node, there);
        let (fill, border) = button_hover_style(fill, border, *interaction);
        bg.set_if_neq(BackgroundColor(fill));
        edge.set_if_neq(BorderColor::all(border));
    }
    for (CardLabel(kind), mut label) in &mut labels {
        let caption = match kind {
            CardButton::AddFriend if friend => "Your Friend",
            CardButton::AddFriend if asked => "Request Sent",
            CardButton::AddFriend => "Add Friend",
            _ if muted => "Unmute Player",
            _ => "Mute Player",
        };
        set_text(&mut label, caption.into());
    }
    *shown = Some(want);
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

/// Where `current_match.json` is written.
pub(crate) fn export_path() -> Option<PathBuf> {
    poz2_vfs::poz2_data_dir().map(|dir| dir.join(EXPORT_FILE))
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
    if let (Ok((entity, window)), Some(winit)) = (windows.single(), winit)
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
            .init_resource::<ProfileView>()
            .add_message::<bevy::input::mouse::MouseWheel>()
            .add_systems(Startup, spawn_card_popup)
            .add_systems(
                Update,
                (
                    // The card steps aside in the frame its longer read opens.
                    (press_card_buttons, press_profile_buttons, scroll_profile, show_profile, show_card)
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
    use crate::observer_hud::{ObserverHud, ReplayNames, ViewerMode};
    use crate::ui_button::Interaction;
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
            position: Some(3),
            best_position: Some(1),
            best_position_mode: "2v2".into(),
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
        assert_eq!(value("Best level"), Some("Level 16  Senior Captain in 2v2"));
        assert_eq!(value("Best position"), Some("#1 in 2v2"));
        assert_eq!(value("CoH2 rank"), Some("12 (imported)"));
        let rows = card_rows(&PlayerCardView { streak: -1, ..PlayerCardView::default() });
        assert_eq!(rows[0].1, "Unrated");
        assert_eq!(rows[2].1, "No matches yet");
        assert_eq!(rows[3].1, "1 loss");
        assert_eq!(rows.len(), 4, "nothing made up for the rest");
    }

    #[test]
    fn the_place_on_the_board_leads_the_card() {
        assert_eq!(standing_line(&anna()), "#3 \u{b7} 1,612 ELO \u{b7} Lv 14");
        let elsewhere = PlayerCardView { position: None, ..anna() };
        assert_eq!(standing_line(&elsewhere), "#1 2v2 \u{b7} 1,612 ELO \u{b7} Lv 14");
        assert_eq!(standing_line(&PlayerCardView::default()), "Unranked");
        let row = LadderStanding {
            position: 2,
            name: "Anna".into(),
            faction: "soviet".into(),
            mode: poz2_net::TeamSize::OneVOne,
            elo: 1642.0,
            rank: 15,
            wins: 3,
            losses: 1,
            streak: 2,
        };
        assert_eq!(standing_line(&PlayerCardView::from_standing(&row)), "#2 \u{b7} 1,642 ELO \u{b7} Lv 15");
    }

    fn card_app(w: f32, h: f32) -> App {
        let mut app = ui_app(w, h);
        app.init_resource::<PlayerControlState>().add_plugins((PlayerCardsPlugin, crate::lobby::escape_stack::EscapeStackPlugin));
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

    /// In a match the card says under the name who commands that army. In the menu, where a room's
    /// cards open too, and in a replay there is nothing to say.
    #[test]
    fn the_card_says_who_plays_for_its_player() {
        let mut app = card_app(1280.0, 720.0);
        let mut sim = crate::observer_hud::tests::four_v_four();
        sim.slot_controllers[3] = poz2_net::SlotController::Human { name: "Anna".into(), connected: false };
        sim.world.apply_commands(3, &[poz2_sim::SimCommand::SetAiTakeover { enabled: true }]);
        let mut lobby = LobbyState::new(Vec::new(), "maps/test.sgb", true);
        lobby.open = false;
        app.insert_resource(sim).insert_resource(lobby);
        open(&mut app);
        let says = |app: &mut App, tag: &str| app.world_mut().query::<&Text>().iter(app.world()).any(|t| t.0 == tag);
        let has = |app: &mut App, tag: &str| {
            for _ in 0..3 {
                app.update();
            }
            says(app, tag)
        };
        assert!(has(&mut app, "(Dropped - AI)"));
        assert_eq!(cut_texts(&mut app), Vec::<String>::new());
        let mut sim = app.world_mut().resource_mut::<SimResource>();
        sim.slot_controllers[3] = poz2_net::SlotController::Human { name: "Anna".into(), connected: true };
        assert!(has(&mut app, "(AI Copilot)") && !has(&mut app, "(Dropped - AI)"), "she is back");
        app.insert_resource(ObserverHud { mode: ViewerMode::Replay, ..default() }).init_resource::<ReplayNames>();
        assert!(!has(&mut app, "(AI Copilot)"), "nothing in a replay");
        app.insert_resource(ObserverHud::default());
        assert!(has(&mut app, "(AI Copilot)"));
        // Only the card itself is drawn here: the menu forgets the cards of a match by itself.
        app.world_mut().resource_mut::<LobbyState>().open = true;
        app.world_mut().run_system_cached(show_card).unwrap();
        assert!(says(&mut app, "Anna") && !says(&mut app, "(AI Copilot)"), "no match, no pilot");
    }

    /// Anna `n`, as the server tells of her.
    fn one_anna(n: u32) -> PlayerCardView {
        let key = format!("{n:064x}");
        PlayerCardView {
            player_id: poz2_net::player_id_from_pubkey(&key),
            discriminator: poz2_net::discriminator_from_pubkey(&key),
            ..anna()
        }
    }

    #[test]
    fn a_card_is_asked_about_by_name_and_tag() {
        assert_eq!(anna().full_name(), "Anna", "no tag is known");
        let full = format!("Anna#{}", one_anna(1).discriminator.unwrap());
        assert_eq!(one_anna(1).full_name(), full);
        assert_eq!(PlayerCardView { name: full.clone(), ..one_anna(1) }.full_name(), full, "never a second tag");
        let by_id = format!("Anna#{}", one_anna(1).player_id.unwrap());
        assert_eq!(PlayerCardView { name: by_id.clone(), ..one_anna(1) }.full_name(), by_id);
        // Whoever has saved cards has none of it in the file.
        let saved = serde_json::to_string(&one_anna(1)).unwrap();
        assert!(!saved.contains("player_id") && !saved.contains("discriminator"), "{saved}");
    }

    #[test]
    fn news_of_a_namesake_does_not_change_the_open_card() {
        let mut cards = PlayerCardRegistry { looked_up: Some(one_anna(1)), ..PlayerCardRegistry::default() };
        cards.learned(PlayerCardView { rank: 2, ..one_anna(2) });
        assert_eq!(cards.looked_up.as_ref().unwrap().rank, anna().rank);
        let tagged = one_anna(1).full_name();
        cards.learned(PlayerCardView { rank: 3, name: tagged, ..one_anna(1) });
        let shown = cards.looked_up.unwrap();
        assert_eq!((shown.rank, shown.name.as_str()), (3, "Anna"), "in place, under the name it has");
    }

    /// The player's own card is where they find their tag, and a namesake's card says which.
    #[test]
    fn the_tag_stands_quietly_behind_the_name() {
        assert_eq!(name_and_tag("Anna", None), ("Anna".into(), String::new()));
        assert_eq!(name_and_tag("Anna", Some("0011")), ("Anna".into(), "#0011".into()));
        assert_eq!(name_and_tag("Anna#0011", Some("0011")), ("Anna".into(), "#0011".into()));
        assert_eq!(name_and_tag("Anna#0022", None), ("Anna".into(), "#0022".into()));

        let mut app = card_app(1280.0, 720.0);
        let mut lobby = LobbyState::new(Vec::new(), "maps/test.sgb", true);
        lobby.player_name = "Anna".into();
        lobby.identity = poz2_net::PlayerIdentity::generate().ok().map(std::sync::Arc::new);
        let key = lobby.pubkey_hex().unwrap();
        lobby.open = false;
        app.insert_resource(lobby);
        open(&mut app);
        let texts = |app: &mut App| app.world_mut().query::<&Text>().iter(app.world()).map(|t| t.0.clone()).collect::<Vec<_>>();
        let tag = format!("#{}", poz2_net::discriminator_from_pubkey(&key).unwrap());
        let all = texts(&mut app);
        assert!(all.contains(&"Anna".to_string()) && all.contains(&tag), "{all:?}");
        assert!(all.iter().all(|line| !line.contains(&key[..12])), "the key itself is nobody's business");
        app.world_mut().resource_mut::<LobbyState>().identity = None;
        app.update();
        app.update();
        assert!(!texts(&mut app).contains(&tag), "no key, no tag");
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
        let (known, stranger, nobody) = (link(&mut app, "Anna"), link(&mut app, "Zoe"), link(&mut app, ""));
        press(&mut app, nobody);
        assert!(!is_open(&mut app), "an open seat or a computer");
        press(&mut app, stranger);
        assert!(is_open(&mut app), "a player nothing is known about yet");
        assert_eq!(app.world().resource::<PlayerCardRegistry>().inspected_card().unwrap().name, "Zoe");
        press(&mut app, known);
        assert!(is_open(&mut app));
        app.world_mut().resource_mut::<LobbyState>().open = true;
        app.update();
        app.update();
        assert!(!is_open(&mut app), "back in the menu");
        assert!(app.world().resource::<PlayerCardRegistry>().card_named("Anna").is_none());
    }

    /// Whoever sits in a seat may call themselves what they like: the site's record of that name
    /// does not make them the player who proved it. The server's word does.
    #[test]
    fn a_name_in_a_seat_is_no_verified_player() {
        let career: Career =
            serde_json::from_str(r#"{"name": "Anna", "player": {"name": "Anna", "verified": true}}"#).unwrap();
        assert!(career.verified());
        let mut cards = PlayerCardRegistry::default();
        cards.show_seated("Anna", false);
        cards.learned(PlayerCardView { verified: true, rank: 14, ..PlayerCardView::new("Anna", "", 0) });
        let card = cards.inspected_with(Some(&career)).unwrap();
        assert_eq!((card.verified, card.steam_linked, card.rank), (false, false, 14));
        cards.show_seated("Anna", true);
        assert!(cards.inspected_with(Some(&career)).unwrap().verified, "it is this player");
        cards.show_named("Anna");
        assert!(cards.inspected_with(Some(&career)).unwrap().verified, "from the ladder");
        cards.set_card(0, PlayerCardView { verified: true, ..PlayerCardView::new("Anna", "", 0) });
        cards.show_seated("Anna", false);
        assert!(cards.inspected_with(None).unwrap().verified, "the server says so");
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
                app.world_mut().write_message(bevy::input::keyboard::KeyboardInput {
                    text: None,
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
