//! A player's whole record: the wide sheet behind *Advanced Stats* on their card.
//!
//! One page has every queue and army, what the player earned here beside what they brought along
//! from Company of Heroes 2. The other lists their matches in both games, and a match played
//! here opens into its two teams, where a click on a name goes on to that player's card. All of
//! it is the community site's word ([`crate::site_ladder`]); of matches `poz2-server` knows too.

use bevy::input::mouse::{MouseScrollUnit, MouseWheel};
use bevy::prelude::*;
use bevy::ui::FocusPolicy;
use poz2_net::{
    LADDER_FACTIONS, MAX_RANK_LEVEL, TeamSize, faction_is_allied, faction_label, normalize_faction, position_label,
};

use crate::lobby::online::OnlineState;
use crate::lobby::widgets::{button, row, set_color, set_text, text, thousands};
use crate::lobby::{
    BRASS, GO_EDGE, LobbyState, MILITARY_BRASS, MUTED, PANEL_BG, PAPER, ROW_BG, STEEL_EDGE, button_hover_style, set_display, unix_now,
};
use crate::party_and_ladder::{ago, clock};
use crate::player_cards::{PlayerCardRegistry, PlayerNameLink, name_and_tag, standing_line};
use crate::lobby::own_tag::own_tag;
use crate::player_names::{clip_name, is_own_name};
use crate::postgame::clip_chars;
use crate::site_ladder::{Career, Coh2Match, Rating, SiteMatch};
use crate::ui_button::{Button, Interaction};
use crate::ui_chrome::{Chrome, Plate, forged::FRAME_PX};

const SHEET_W: f32 = 1_200.0;
/// Of the window's height.
const SHEET_H: f32 = 88.0;
/// Notches of the wheel move this far.
const NOTCH: f32 = 60.0;
const WON: Color = GO_EDGE;
const LOST: Color = Color::srgb(0.85, 0.42, 0.34);
const LIT_BG: Color = Color::srgb(0.27, 0.22, 0.11);

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Tab {
    #[default]
    Standings,
    Matches,
}

impl Tab {
    const ALL: [(Self, &'static str); 2] = [(Self::Standings, "STANDINGS & ARMIES"), (Self::Matches, "MATCH HISTORY")];
}

/// Which game a match was played in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Game {
    Poz2,
    Coh2,
}

/// What the sheet is set to.
#[derive(Resource, Debug, Default, Clone, PartialEq)]
pub(crate) struct ProfileView {
    pub open: bool,
    /// Whose sheet it is.
    player: String,
    tab: Tab,
    game: Option<Game>,
    mode: Option<TeamSize>,
    /// The match whose teams are listed, by when it ended.
    unfolded: Option<u64>,
}

impl ProfileView {
    /// Open the sheet of the player called `name`.
    pub fn show(&mut self, name: &str) {
        *self = Self { open: true, player: name.to_string(), ..Self::default() };
    }
}

#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ProfileButton {
    Tab(Tab),
    Game(Option<Game>),
    Mode(Option<TeamSize>),
    /// List the teams of the match that ended then, or fold it up again.
    Match(u64),
    /// To the card.
    Back,
    Close,
}

/// The sheet.
#[derive(Component)]
pub(crate) struct ProfileSheet;

/// The filters of the match list.
#[derive(Component)]
pub(crate) struct ProfileFilters;

/// The part that scrolls, and what is in it.
#[derive(Component)]
pub(crate) struct ProfilePane;
#[derive(Component)]
pub(crate) struct ProfilePage;

/// A name among the teams of a match.
#[derive(Component)]
pub(crate) struct MatchPlayerName;

#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ProfileText {
    Name,
    /// The tag behind the name, quieter than it: the player's own, or one the name needs.
    Tag,
    Star,
    Standing,
}

// ---------------------------------------------------------------------------------------
// The matches of both games
// ---------------------------------------------------------------------------------------

/// A finished match, from the player's side.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Played<'a> {
    Poz2(&'a SiteMatch),
    Coh2(&'a Coh2Match),
}

impl Played<'_> {
    fn ended(&self) -> u64 {
        match self {
            Self::Poz2(m) => m.ended_unix,
            Self::Coh2(m) => m.finished_epoch_secs,
        }
    }

    fn mode(&self) -> &str {
        match self {
            Self::Poz2(m) => &m.mode,
            Self::Coh2(m) => &m.mode,
        }
    }

    fn game(&self) -> Game {
        match self {
            Self::Poz2(_) => Game::Poz2,
            Self::Coh2(_) => Game::Coh2,
        }
    }
}

/// The matches `view` asks for, newest first.
fn listed<'a>(view: &ProfileView, here: &'a [SiteMatch], career: Option<&'a Career>) -> Vec<Played<'a>> {
    let coh2 = career.map_or(&[][..], |c| &c.coh2_recent_matches);
    let mut all: Vec<Played> = here.iter().map(Played::Poz2).chain(coh2.iter().map(Played::Coh2)).collect();
    all.retain(|m| view.game.is_none_or(|game| m.game() == game) && view.mode.is_none_or(|mode| m.mode() == mode.label()));
    all.sort_by_key(|m| std::cmp::Reverse(m.ended()));
    all
}

// ---------------------------------------------------------------------------------------
// Tables
// ---------------------------------------------------------------------------------------

/// A line of cells, each as wide as its heading.
fn cells<const N: usize>(parent: &mut ChildSpawnerCommands, widths: [f32; N], cells: [(String, Color); N]) {
    parent.spawn(Node { width: Val::Auto, ..row(8.0) }).with_children(|line| {
        for (width, (cell, tint)) in widths.into_iter().zip(cells) {
            text(line, &cell, 13.0, tint, Some(width), ());
        }
    });
}

fn heads<const N: usize>(parent: &mut ChildSpawnerCommands, columns: [(&str, f32); N]) {
    cells(parent, columns.map(|(_, width)| width), columns.map(|(name, _)| (name.to_string(), BRASS)));
}

fn column(gap: f32) -> Node {
    Node { flex_direction: FlexDirection::Column, row_gap: Val::Px(gap), flex_shrink: 0.0, ..default() }
}

fn share(wins: u32, losses: u32) -> String {
    let (wins, losses) = (f64::from(wins), f64::from(losses));
    if wins + losses == 0.0 { "-".into() } else { format!("{:.0}%", wins / (wins + losses) * 100.0) }
}

fn streak(n: i32) -> (String, Color) {
    match n {
        0 => ("-".into(), MUTED),
        n if n > 0 => (format!("{n} won"), WON),
        n => (format!("{} lost", n.unsigned_abs()), LOST),
    }
}

const RATING_COLS: [(&str, f32); 8] = [
    ("Mode", 40.0),
    ("Army", 86.0),
    ("Pos", 56.0),
    ("ELO", 52.0),
    ("Level", 50.0),
    ("W-L", 82.0),
    ("Win %", 46.0),
    ("Streak", 70.0),
];
const COH2_COLS: [(&str, f32); 8] = [
    ("Mode", 40.0),
    ("Army", 86.0),
    ("Best", 50.0),
    ("Rank", 50.0),
    ("Place", 64.0),
    ("W-L", 92.0),
    ("Win %", 46.0),
    ("Drops", 50.0),
];

/// What the player has in `mode` with `army`, or a line that says they never played it.
fn rating_cells(rating: Option<&Rating>, mode: TeamSize, army: &str) -> [(String, Color); 8] {
    let blank = || ("-".to_string(), MUTED);
    let head = |tint| [(mode.label().to_string(), MUTED), (faction_label(army).to_string(), tint)];
    let Some(r) = rating else {
        let [queue, army] = head(MUTED);
        return [queue, army, blank(), blank(), blank(), blank(), blank(), blank()];
    };
    let [queue, army] = head(PAPER);
    [
        queue,
        army,
        if r.position > 0 { (position_label(r.position), BRASS) } else { blank() },
        (thousands(r.elo), PAPER),
        (format!("Lv {}", r.rank.min(MAX_RANK_LEVEL)), PAPER),
        (format!("{}-{}", r.wins, r.losses), PAPER),
        (share(r.wins, r.losses), PAPER),
        streak(r.streak),
    ]
}

fn spawn_standings(page: &mut ChildSpawnerCommands, career: Option<&Career>, asking: bool) {
    page.spawn(Node { align_items: AlignItems::FlexStart, ..row(22.0) }).with_children(|cols| {
        cols.spawn(column(3.0)).with_children(|left| {
            text(left, "POZ2 AUTOMATCH", 15.0, MILITARY_BRASS, None, ());
            heads(left, RATING_COLS);
            for mode in TeamSize::AUTOMATCH {
                for army in LADDER_FACTIONS {
                    let here = |r: &&Rating| r.mode == mode.label() && normalize_faction(&r.faction).as_deref() == Some(army);
                    let rating = career.and_then(|c| c.ratings.iter().find(here));
                    cells(left, RATING_COLS.map(|(_, width)| width), rating_cells(rating, mode, army));
                }
            }
        });
        cols.spawn(column(3.0)).with_children(|right| {
            text(right, "COH2 CAREER", 15.0, MILITARY_BRASS, None, ());
            let mut boards: Vec<_> = career.map_or_else(Vec::new, |c| c.coh2_boards.iter().collect());
            if boards.is_empty() {
                let line = if asking { ASKING } else { "No Company of Heroes 2 record is known. Linking Steam brings it along." };
                return text(right, line, 13.0, MUTED, None, ());
            }
            heads(right, COH2_COLS);
            boards.sort_by_key(|b| (b.mode.clone(), std::cmp::Reverse((b.rank, b.best_rank, b.wins))));
            for b in boards {
                let some = |value: Option<String>, tint| value.map_or(("-".to_string(), MUTED), |v| (v, tint));
                let line = [
                    (clip_chars(&b.mode, 5), MUTED),
                    (clip_chars(&b.army, 10), PAPER),
                    some(b.best_rank.map(|n| n.to_string()), BRASS),
                    some(b.rank.map(|n| n.to_string()), PAPER),
                    some(b.leaderboard_rank.map(position_label), PAPER),
                    (format!("{}-{}", b.wins, b.losses), PAPER),
                    (share(b.wins, b.losses), PAPER),
                    (b.drops.to_string(), if b.drops > 0 { PAPER } else { MUTED }),
                ];
                cells(right, COH2_COLS.map(|(_, width)| width), line);
            }
        });
    });
}

const MATCH_COLS: [(&str, f32); 8] = [
    ("Game", 54.0),
    ("Map", 330.0),
    ("Mode", 50.0),
    ("Army", 110.0),
    ("Result", 70.0),
    ("Length", 76.0),
    ("ELO", 60.0),
    ("Played", 120.0),
];

fn signed(change: f64) -> (String, Color) {
    match change.round() {
        n if n > 0.0 => (format!("+{n:.0}"), WON),
        n if n < 0.0 => (format!("{n:.0}"), LOST),
        _ => ("0".into(), MUTED),
    }
}

/// Whose matches they are: the name with its tag, and the public player ID where it is known.
type Whose<'a> = (&'a str, Option<&'a str>);

fn match_cells(played: &Played, player: Whose, now: u64) -> [(String, Color); 8] {
    let result = |won| if won { ("Won".to_string(), WON) } else { ("Lost".to_string(), LOST) };
    let nothing = || ("-".to_string(), MUTED);
    let (badge, map, army, result, secs, elo) = match played {
        Played::Poz2(m) => {
            let me = m.player(player.0, player.1);
            let army = me.map_or("-", |p| faction_label(&p.faction));
            let won = me.map_or_else(nothing, |p| result(p.team == m.winning_team));
            let elo = me.map_or_else(nothing, |p| signed(p.elo_change));
            (("POZ2", GO_EDGE), &m.map, army, won, m.duration_secs, elo)
        }
        Played::Coh2(m) => (("CoH2", BRASS), &m.map_name, m.army.as_str(), result(m.won), m.duration_secs, nothing()),
    };
    [
        (badge.0.into(), badge.1),
        (clip_chars(map, 36), PAPER),
        (played.mode().into(), PAPER),
        (clip_chars(army, 12), PAPER),
        result,
        (clock(secs), PAPER),
        elo,
        (ago(played.ended(), now), MUTED),
    ]
}

/// Both teams of a match, the Allies on the left.
fn spawn_teams(page: &mut ChildSpawnerCommands, m: &SiteMatch) {
    let allied = |team: u8| m.players.iter().find(|p| p.team == team).and_then(|p| faction_is_allied(&p.faction)) == Some(true);
    let sides = if allied(1) && !allied(0) { [1, 0] } else { [0, 1] };
    let frame = Node { padding: UiRect::new(Val::Px(62.0), Val::Px(10.0), Val::Px(4.0), Val::Px(8.0)), align_items: AlignItems::FlexStart, ..row(30.0) };
    page.spawn(frame).with_children(|cols| {
        for (title, team) in ["ALLIES", "AXIS"].into_iter().zip(sides) {
            cols.spawn(Node { width: Val::Px(480.0), ..column(3.0) }).with_children(|side| {
                let (word, tint) = if m.winning_team == team { ("won", WON) } else { ("lost", LOST) };
                text(side, &format!("{title}  \u{b7}  {word}"), 13.0, tint, None, ());
                for p in m.players.iter().filter(|p| p.team == team) {
                    side.spawn(row(8.0)).with_children(|line| {
                        let link = (MatchPlayerName, PlayerNameLink(p.name.clone()), Interaction::default());
                        text(line, &clip_name(&p.name, 24), 13.0, PAPER, Some(190.0), link);
                        text(line, faction_label(&p.faction), 13.0, MUTED, Some(90.0), ());
                        text(line, &format!("{} ELO", thousands(p.elo)), 13.0, PAPER, Some(82.0), ());
                        let (change, tint) = signed(p.elo_change);
                        text(line, &change, 13.0, tint, Some(50.0), ());
                    });
                }
            });
        }
    });
}

const ASKING: &str = "Asking the community site for their record...";

fn spawn_matches(page: &mut ChildSpawnerCommands, player: Whose, view: &ProfileView, rows: &[Played], asking: bool) {
    if rows.is_empty() {
        let line = if asking { ASKING } else { "No match of theirs is known here." };
        return text(page, line, 14.0, MUTED, None, ());
    }
    let now = unix_now();
    let widths = MATCH_COLS.map(|(_, width)| width);
    page.spawn(Node { padding: UiRect::horizontal(Val::Px(8.0)), ..row(0.0) }).with_children(|head| heads(head, MATCH_COLS));
    for played in rows {
        let frame = (
            Node {
                min_height: Val::Px(27.0),
                padding: UiRect::axes(Val::Px(8.0), Val::Px(2.0)),
                border: UiRect::all(Val::Px(1.0)),
                ..row(0.0)
            },
            BackgroundColor(ROW_BG),
            BorderColor::all(STEEL_EDGE),
        );
        let line = |line: &mut ChildSpawnerCommands| cells(line, widths, match_cells(played, player, now));
        match played {
            Played::Poz2(m) => {
                page.spawn((Button, ProfileButton::Match(m.ended_unix), frame)).with_children(line);
                if view.unfolded == Some(m.ended_unix) {
                    spawn_teams(page, m);
                }
            }
            Played::Coh2(_) => drop(page.spawn(frame).with_children(line)),
        }
    }
}

// ---------------------------------------------------------------------------------------
// The sheet
// ---------------------------------------------------------------------------------------

/// The sheet, on the dimmed screen of the player card.
pub(crate) fn spawn_profile(screen: &mut ChildSpawnerCommands) {
    screen
        .spawn((
            ProfileSheet,
            // A click on it is not one on the screen behind, which closes everything.
            Interaction::default(),
            Node {
                width: Val::Px(SHEET_W),
                max_width: Val::Percent(96.0),
                height: Val::Percent(SHEET_H),
                display: Display::None,
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(10.0),
                padding: UiRect::axes(Val::Px(FRAME_PX + 14.0), Val::Px(FRAME_PX + 10.0)),
                ..default()
            },
            Chrome::Plate(Plate::RivetedFrame),
            BackgroundColor(PANEL_BG),
            BorderColor::all(MILITARY_BRASS),
            FocusPolicy::Block,
        ))
        .with_children(|sheet| {
            sheet.spawn(row(10.0)).with_children(|head| {
                head.spawn(Node { flex_grow: 1.0, flex_basis: Val::Px(0.0), ..column(2.0) }).with_children(|who| {
                    who.spawn(Node { align_items: AlignItems::Baseline, ..row(0.0) }).with_children(|line| {
                        text(line, "", 24.0, BRASS, None, ProfileText::Name);
                        text(line, "", 18.0, MUTED, None, ProfileText::Tag);
                        line.spawn(Node { width: Val::Px(12.0), ..default() });
                        text(line, "", 20.0, BRASS, None, ProfileText::Star);
                    });
                    text(who, "", 14.0, PAPER, None, ProfileText::Standing);
                });
                button(head, ProfileButton::Back, "Back to Card", (), Val::Px(140.0), 34.0, 14.0, ROW_BG, STEEL_EDGE);
                button(head, ProfileButton::Close, "X", (), Val::Px(36.0), 34.0, 15.0, ROW_BG, STEEL_EDGE);
            });
            sheet.spawn(row(8.0)).with_children(|tabs| {
                for (tab, label) in Tab::ALL {
                    button(tabs, ProfileButton::Tab(tab), label, (), Val::Px(230.0), 36.0, 15.0, ROW_BG, STEEL_EDGE);
                }
            });
            sheet.spawn((ProfileFilters, row(6.0))).with_children(|pills| {
                for (game, label) in [(None, "All"), (Some(Game::Poz2), "POZ2"), (Some(Game::Coh2), "CoH2")] {
                    button(pills, ProfileButton::Game(game), label, (), Val::Px(74.0), 28.0, 13.0, ROW_BG, STEEL_EDGE);
                }
                pills.spawn(Node { width: Val::Px(26.0), ..default() });
                button(pills, ProfileButton::Mode(None), "All", (), Val::Px(64.0), 28.0, 13.0, ROW_BG, STEEL_EDGE);
                for mode in TeamSize::AUTOMATCH {
                    let kind = ProfileButton::Mode(Some(mode));
                    button(pills, kind, mode.label(), (), Val::Px(64.0), 28.0, 13.0, ROW_BG, STEEL_EDGE);
                }
                pills.spawn(Node { width: Val::Px(14.0), ..default() });
                text(pills, "Click a POZ2 match for its teams.", 12.0, MUTED, None, ());
            });
            sheet
                .spawn((
                    ProfilePane,
                    ScrollPosition::default(),
                    Node {
                        flex_grow: 1.0,
                        flex_basis: Val::Px(0.0),
                        min_height: Val::Px(0.0),
                        flex_direction: FlexDirection::Column,
                        overflow: Overflow::scroll_y(),
                        ..default()
                    },
                ))
                .with_children(|pane| {
                    pane.spawn((ProfilePage, Node { width: Val::Percent(100.0), ..column(4.0) }));
                });
        });
}

pub(crate) fn press_profile_buttons(
    mut view: ResMut<ProfileView>,
    mut registry: ResMut<PlayerCardRegistry>,
    pressed: Query<(&ProfileButton, &Interaction), Changed<Interaction>>,
) {
    if !view.open {
        return;
    }
    let Some((kind, _)) = pressed.iter().find(|(_, i)| **i == Interaction::Pressed) else { return };
    match *kind {
        ProfileButton::Tab(tab) => view.tab = tab,
        ProfileButton::Game(game) => view.game = game,
        ProfileButton::Mode(mode) => view.mode = mode,
        ProfileButton::Match(ended) => view.unfolded = (view.unfolded != Some(ended)).then_some(ended),
        ProfileButton::Back => view.open = false,
        ProfileButton::Close => {
            view.open = false;
            registry.inspected_player = None;
        }
    }
}

/// The wheel moves the page, never past its end.
pub(crate) fn scroll_profile(
    view: Res<ProfileView>,
    mut wheel: MessageReader<MouseWheel>,
    mut panes: Query<(&mut ScrollPosition, &ComputedNode), With<ProfilePane>>,
    pages: Query<&ComputedNode, With<ProfilePage>>,
) {
    let turned: f32 = wheel.read().map(|e| if e.unit == MouseScrollUnit::Line { e.y * NOTCH } else { e.y }).sum();
    let (Ok((mut at, pane)), Ok(page)) = (panes.single_mut(), pages.single()) else { return };
    if !view.open || pane.is_empty() {
        return;
    }
    let most = ((page.size().y - pane.size().y) * pane.inverse_scale_factor()).max(0.0);
    let want = (at.y - turned).clamp(0.0, most);
    if at.y != want {
        at.y = want;
    }
}

/// What the page was built from.
#[derive(Clone, PartialEq)]
pub(crate) struct Shown {
    view: ProfileView,
    news: u32,
    asking: bool,
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub(crate) fn show_profile(
    mut commands: Commands,
    mut view: ResMut<ProfileView>,
    registry: Res<PlayerCardRegistry>,
    online: Option<Res<OnlineState>>,
    lobby: Option<Res<LobbyState>>,
    mut sheets: Query<&mut Node, (With<ProfileSheet>, Without<ProfileFilters>)>,
    mut filters: Query<&mut Node, (With<ProfileFilters>, Without<ProfileSheet>)>,
    pages: Query<Entity, With<ProfilePage>>,
    mut panes: Query<&mut ScrollPosition, With<ProfilePane>>,
    mut buttons: Query<(&ProfileButton, &Interaction, &mut BackgroundColor, &mut BorderColor)>,
    mut texts: Query<(&ProfileText, &mut Text)>,
    mut names: Query<(&Interaction, &mut TextColor), With<MatchPlayerName>>,
    mut shown: Local<Option<Shown>>,
) {
    let card = registry.inspected_card();
    // The card has gone, or it is another player's now: this sheet goes with it.
    if view.open && card.is_none_or(|card| card.name != view.player) {
        view.open = false;
    }
    for mut node in &mut sheets {
        set_display(&mut node, view.open);
    }
    let (Some(card), true) = (card, view.open) else {
        *shown = None;
        return;
    };
    for mut node in &mut filters {
        set_display(&mut node, view.tab == Tab::Matches);
    }
    for (kind, interaction, mut bg, mut edge) in &mut buttons {
        let on = match kind {
            ProfileButton::Tab(tab) => *tab == view.tab,
            ProfileButton::Game(game) => *game == view.game,
            ProfileButton::Mode(mode) => *mode == view.mode,
            ProfileButton::Match(ended) => Some(*ended) == view.unfolded,
            ProfileButton::Back | ProfileButton::Close => false,
        };
        let (fill, border) = if on { (LIT_BG, GO_EDGE) } else { (ROW_BG, STEEL_EDGE) };
        let (fill, border) = button_hover_style(fill, border, *interaction);
        bg.set_if_neq(BackgroundColor(fill));
        edge.set_if_neq(BorderColor::all(border));
    }
    for (interaction, mut tint) in &mut names {
        set_color(&mut tint, if *interaction == Interaction::None { PAPER } else { BRASS });
    }

    let site = online.as_deref().map(|online| &online.site).zip(lobby.as_deref());
    let full = card.full_name();
    let own_tag = lobby.as_deref().filter(|lobby| is_own_name(&full, lobby)).and_then(own_tag).map(|(_, tag)| tag);
    let career = site.and_then(|(site, lobby)| site.career_of(&full, lobby));
    let asking = site.is_some_and(|(site, _)| site.is_asking(&full));
    let id = card.player_id.clone().or_else(|| career.and_then(|c| c.player_id.clone()));
    let card = registry.inspected_with(career).unwrap_or_else(|| card.clone());
    let (name, tag) = name_and_tag(&clip_name(&card.name, 32), own_tag.as_deref());
    for (part, mut label) in &mut texts {
        let line = match part {
            ProfileText::Name => name.clone(),
            ProfileText::Tag => tag.clone(),
            ProfileText::Star => if card.verified { "\u{2605}".into() } else { String::new() },
            ProfileText::Standing => standing_line(&card),
        };
        set_text(&mut label, line);
    }
    let want = Shown { view: view.clone(), news: site.map_or(0, |(site, _)| site.news), asking };
    if shown.as_ref() == Some(&want) {
        return;
    }
    // Another page or list starts at its top; a match that opens stays where it is.
    let page_of = |s: &Shown| (s.view.player.clone(), s.view.tab, s.view.game, s.view.mode);
    if shown.as_ref().map(page_of) != Some(page_of(&want)) {
        for mut at in &mut panes {
            at.y = 0.0;
        }
    }
    if let Ok(page) = pages.single() {
        commands.entity(page).despawn_children().with_children(|page| match view.tab {
            Tab::Standings => spawn_standings(page, career, asking),
            Tab::Matches => {
                let here = site.map_or(&[][..], |(site, lobby)| site.matches_of(&full, lobby));
                let whose = (full.as_str(), id.as_deref());
                spawn_matches(page, whose, &view, &listed(&view, here, career), asking);
            }
        });
    }
    *shown = Some(want);
}

#[cfg(test)]
#[path = "player_profile_tests.rs"]
mod tests;
