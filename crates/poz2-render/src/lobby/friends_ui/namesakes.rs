//! Adding a friend by a name that several players have: which of them is meant.
//!
//! The server refuses such a name. Its player card names those it knows ([`PlayerCard::namesakes`]),
//! and the community site says what tells them apart. Both are asked at once and either may be slow
//! or silent: the list shows what has come in, and a click on ADD asks that one. An answer about
//! another name than the one still asked about is dropped.

use std::time::{Duration, Instant};

use poz2_net::{PlayerCard, discriminator_from_player_id, split_tag};
use poz2_version::same_name;

use super::*;
use crate::lobby::online::ask_namesakes;
use crate::lobby::widgets::thousands;
use crate::player_cards::name_and_tag;
use crate::player_names::is_own_name;
use crate::site_ladder::{Ask, Candidate, Career, ask_career};

/// The most the drawer lists, as many as the server names.
const PICKS: usize = 8;
/// A server that has not answered by then does not.
const ANSWER_FOR: Duration = Duration::from_secs(8);

/// One of the players.
#[derive(Debug)]
struct Pick {
    /// `Name#1234`.
    name: String,
    /// What the community site knows of them.
    known: Option<Candidate>,
}

/// The name that was to be added, and who has it.
#[derive(Debug)]
pub(super) struct Which {
    name: String,
    picks: Vec<Pick>,
    /// The site is still thinking.
    site: Option<Ask<Career>>,
    /// Since when the server is, if it is.
    server: Option<Instant>,
    /// Somebody has the name whom the list leaves out: a friend, or the player here.
    left_out: bool,
}

/// The two forms a tag can have, of the player the site describes.
fn is_of(tag: &str, one: &Candidate) -> bool {
    let id = one.player_id.as_deref();
    let short = one.discriminator.clone().or_else(|| discriminator_from_player_id(id?));
    short.as_deref() == Some(tag) || id.is_some_and(|id| id.eq_ignore_ascii_case(tag))
}

impl Which {
    pub(super) fn picked(&self, i: u8) -> Option<&str> {
        self.picks.get(usize::from(i)).map(|pick| pick.name.as_str())
    }

    fn waits(&self) -> bool {
        self.site.is_some() || self.server.is_some()
    }

    /// Put `name` on the list, with what is `known` of them, unless `skip` says no.
    fn add(&mut self, name: &str, known: Option<Candidate>, skip: impl Fn(&str) -> bool) {
        let Some((bare, tag)) = split_tag(name).filter(|(bare, _)| same_name(bare, &self.name)) else { return };
        if skip(name) {
            self.left_out = true;
            return;
        }
        let same = |pick: &Pick| {
            let its = split_tag(&pick.name).map(|(_, its)| its).unwrap_or_default();
            its == tag || [&known, &pick.known].into_iter().flatten().any(|one| is_of(&its, one) && is_of(&tag, one))
        };
        if let Some(i) = self.picks.iter().position(same) {
            let pick = &mut self.picks[i];
            pick.known = known.or(pick.known.take());
        } else if self.picks.len() < PICKS {
            self.picks.push(Pick { name: format!("{bare}#{tag}"), known });
        }
    }
}

impl Pick {
    /// `1,642 ELO · Verified · US`.
    fn line(&self, waits: bool) -> String {
        let Some(known) = &self.known else {
            return if waits { "Looking them up..." } else { "Nothing else is known." }.into();
        };
        let elo = known.global_elo.filter(|elo| elo.is_finite() && *elo > 0.0);
        let parts = [
            Some(elo.map_or_else(|| "Unrated".to_string(), |elo| format!("{} ELO", thousands(elo)))),
            Some(if known.verified { "\u{2605} Verified" } else { "Not verified" }.to_string()),
            known.country_code.clone(),
        ];
        parts.into_iter().flatten().collect::<Vec<_>>().join(" \u{b7} ")
    }
}

/// The name in the server's word that several players have it.
fn name_of_many(message: &str) -> Option<&str> {
    let rest = message.split_once(" players are called \"")?.1;
    // A name may have a quotation mark and a full stop in it.
    Some(rest.split_once("\". Add your friend by name and tag: ")?.0)
}

/// The server refused a friend message. Where that is because several players have the name, find
/// out who they are.
pub(in crate::lobby) fn refused(online: &mut OnlineState, message: String) {
    let name = name_of_many(&message).map(str::to_string);
    online.social.friends.refused(message);
    if let Some(name) = name {
        ask_which(online, &name);
    }
}

fn ask_which(online: &mut OnlineState, name: &str) {
    let site = online.site.origin().and_then(|origin| ask_career(&origin, name));
    let which = Which { name: name.to_string(), picks: Vec::new(), site, server: Some(Instant::now()), left_out: false };
    online.social.friends.which = Some(which);
    // The drawer asks the question itself.
    if online.social.drawer_open() && online.social.drawer_tab == DrawerTab::Friends {
        online.social.friends.note = None;
    } else {
        online.social.friends.say(format!("Several players are called {name}. Pick yours under FRIENDS."), true);
    }
    ask_namesakes(online, name);
}

/// Whom the list leaves out: the player here, and who is a friend already.
fn left_out(friends: &FriendsState, lobby: &LobbyState, name: &str) -> bool {
    is_own_name(name, lobby) || friends.is_friend(name)
}

/// The server's card for the bare `name`: it is of one of them and names the others.
pub(in crate::lobby) fn namesakes_arrived(online: &mut OnlineState, lobby: &LobbyState, name: &str, card: Option<&PlayerCard>) {
    let friends = &mut online.social.friends;
    let Some(mut which) = friends.which.take_if(|which| same_name(&which.name, name)) else { return };
    which.server = None;
    for namesake in card.into_iter().flat_map(|card| std::iter::once(&card.name).chain(&card.namesakes)) {
        which.add(namesake, None, |name| left_out(friends, lobby, name));
    }
    friends.which = Some(which);
    settle(friends);
}

/// Take in what the site says. `true` when something has changed.
fn poll(friends: &mut FriendsState, lobby: &LobbyState) -> bool {
    let Some(mut which) = friends.which.take() else { return false };
    let answer = which.site.as_mut().and_then(Ask::poll);
    let late = which.server.take_if(|since| since.elapsed() >= ANSWER_FOR).is_some();
    let news = answer.is_some() || late;
    if let Some(answer) = answer {
        which.site = None;
        for one in answer.and_then(|career| career.candidates).unwrap_or_default() {
            let name = one.name.clone();
            which.add(&name, Some(one), |name| left_out(friends, lobby, name));
        }
    }
    friends.which = Some(which);
    if news {
        settle(friends);
    }
    news
}

/// Give up once everybody has answered and nobody is left to pick.
fn settle(friends: &mut FriendsState) {
    let Some(which) = friends.which.take_if(|which| !which.waits() && which.picks.is_empty()) else { return };
    let name = &which.name;
    let line = match which.left_out {
        true => format!("Every other {name} the server knows is on your friends list already."),
        false => format!("Several players are called {name}. Ask your friend for their tag and add {name}#1234."),
    };
    friends.say(line, false);
}

// ---------------------------------------------------------------------------------------
// Widgets
// ---------------------------------------------------------------------------------------

/// The list, in the place of the friends.
#[derive(Component)]
pub(crate) struct NamesakeList;

#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PickLine(u8);

#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PickText {
    Title,
    Name(u8),
    Tag(u8),
    Known(u8),
    /// There is nobody to pick yet, or not enough room for them all.
    Rest,
}

pub(super) fn spawn_namesakes(page: &mut ChildSpawnerCommands<'_>) {
    page.spawn((NamesakeList, Node { display: Display::None, ..column(4.0) })).with_children(|list| {
        list.spawn(row(8.0)).with_children(|head| {
            text(head, "", 16.0, BRASS, None, PickText::Title);
            head.spawn(Node { flex_grow: 1.0, ..default() });
            press(head, FriendsButton::PickNobody, "CANCEL", ThemedButton::Link, Val::Px(76.0), 26.0, 15.0, ());
        });
        for i in 0..PICKS as u8 {
            let line = Node { width: Val::Percent(100.0), height: Val::Px(LINE_H), display: Display::None, ..row(7.0) };
            list.spawn((PickLine(i), line, NoChrome)).with_children(|line| {
                line.spawn(Node { flex_grow: 1.0, flex_basis: Val::Px(0.0), overflow: Overflow::clip(), ..column(1.0) })
                    .with_children(|who| {
                        who.spawn(Node { align_items: AlignItems::Baseline, ..row(0.0) }).with_children(|name| {
                            one_line(name, 16.0, PAPER, (PickText::Name(i), Face::Strong));
                            one_line(name, 16.0, MUTED, (PickText::Tag(i), Face::Strong));
                        });
                        one_line(who, 12.0, MUTED, PickText::Known(i));
                    });
                press(line, FriendsButton::Pick(i), "ADD", ThemedButton::Chip, Val::Px(66.0), 26.0, 15.0, ());
            });
        }
        text(list, "", 12.0, MUTED, None, PickText::Rest);
    });
}

/// How many of them the drawer has room for: their title takes the place of a friend.
fn shown(friends: &FriendsState) -> usize {
    friends.room.friends.saturating_sub(1).max(1)
}

/// Whether `i` is a line of the list that is on screen.
pub(super) fn on_screen(friends: &FriendsState, i: u8) -> bool {
    usize::from(i) < shown(friends) && friends.which.as_ref().is_some_and(|which| which.picked(i).is_some())
}

#[allow(clippy::type_complexity)]
pub(super) fn sync_namesakes(
    mut online: ResMut<OnlineState>,
    lobby: Res<LobbyState>,
    mut lists: Query<&mut Node, With<NamesakeList>>,
    mut lines: Query<(&PickLine, &mut Node), Without<NamesakeList>>,
    mut texts: Query<(&PickText, &mut Text, &mut Node), (Without<NamesakeList>, Without<PickLine>)>,
) {
    if poll(&mut online.bypass_change_detection().social.friends, &lobby) {
        online.set_changed();
    }
    let friends = &online.social.friends;
    for mut node in &mut lists {
        set_display(&mut node, friends.which.is_some());
    }
    for (PickLine(i), mut node) in &mut lines {
        set_display(&mut node, on_screen(friends, *i));
    }
    let Some(which) = &friends.which else { return };
    let part = |i: u8| {
        let name = which.picked(i).unwrap_or_default();
        name_and_tag(&clip_name(name, 28), None)
    };
    for (role, mut label, mut node) in &mut texts {
        let line = match *role {
            PickText::Title => format!("WHICH {}?", clip_chars(&which.name, 22).to_uppercase()),
            PickText::Name(i) => part(i).0,
            PickText::Tag(i) => part(i).1,
            PickText::Known(i) => which.picks.get(usize::from(i)).map(|pick| pick.line(which.waits())).unwrap_or_default(),
            PickText::Rest => match which.picks.len().saturating_sub(shown(friends)) {
                0 if which.picks.is_empty() => "Asking who has this name...".into(),
                0 => String::new(),
                more => format!("{more} more. Add yours by name and tag, like Name#1234."),
            },
        };
        if *role == PickText::Rest {
            set_display(&mut node, !line.is_empty());
        }
        set_text(&mut label, line);
    }
}

/// Three players of one name, for the tour.
pub(crate) fn stage_namesakes_demo(online: &mut OnlineState) {
    let one = |(tag, elo, verified, country): (&str, Option<f64>, bool, Option<&str>)| Pick {
        name: format!("Miller#{tag}"),
        known: Some(Candidate {
            name: format!("Miller#{tag}"),
            discriminator: Some(tag.into()),
            verified,
            country_code: country.map(str::to_string),
            global_elo: elo,
            ..default()
        }),
    };
    let picks = [("4821", Some(1642.0), true, Some("US")), ("0937", Some(1388.0), true, Some("DE")), ("7715", None, false, None)];
    online.social.friends.which =
        Some(Which { name: "Miller".into(), picks: picks.into_iter().map(one).collect(), site: None, server: None, left_out: false });
}

#[cfg(test)]
#[path = "namesakes_tests.rs"]
mod tests;
