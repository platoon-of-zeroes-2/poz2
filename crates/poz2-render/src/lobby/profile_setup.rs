//! PT-39: who the player is. The first visit to the main menu asks for a name and offers to
//! link Steam; the head of the Options window shows both from then on.
//!
//! The name lives in `profiles.json`. A linked Steam account is the community site's
//! business: the game opens its page, then asks it now and then whether the sign-in went
//! through (`/api/identity/status`). It asks again whenever the menu is up, so an account linked
//! on the website, or while no `poz2-server` answered, shows too. A player who has not picked a
//! name goes by the one found there; a name typed in the Options window always wins.

use std::borrow::Cow;
use std::sync::Mutex;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

use bevy::prelude::*;
use poz2_net::SlotController;
use serde::Deserialize;

use super::online::OnlineState;
use super::widgets::{button, row, set_color, set_text, text};
use super::window::{column, shade};
use super::{
    OptionsTab,
    BRASS, BRASS_DIM, BUTTON_TEXT, FIELD_BG, GO, GO_EDGE, LobbyState, MUTED, NetMode, PAPER, ROW_BG, STEEL_EDGE, TextEditTarget,
    UserProfileStore, button_hover_style, clean_name, local_slot_index, persist_profiles, sanitize_display_name, set_display,
};
use crate::gui::OptionsModalState;
use crate::ui_button::Interaction;
use crate::main_menu::MainMenu;
use crate::ui_theme::{Skin, ThemedButton, hairline, sheet};

/// The name of a player who never picked one.
pub(crate) const DEFAULT_PLAYER_NAME: &str = "Commander";
/// Over the menu (203) and the lobby, under the Options window (236).
const SETUP_Z: i32 = 206;
/// The linked account is asked for this often, for this long after the page was opened.
const ASK_EVERY: Duration = Duration::from_secs(5);
const ASK_FOR: Duration = Duration::from_secs(600);
const STATUS_LIMIT: u64 = 16 * 1024;
/// While the menu is up the site is asked again this long after it said the account is linked,
/// after it said it is not, and after it did not answer.
const AGAIN_LINKED: Duration = Duration::from_secs(600);
const AGAIN_UNLINKED: Duration = Duration::from_secs(60);
const AGAIN_FAILED: Duration = Duration::from_secs(20);

pub(crate) fn is_default_name(name: &str) -> bool {
    name.trim().is_empty() || name.trim().eq_ignore_ascii_case(DEFAULT_PLAYER_NAME)
}

/// What the Options window changes in the profile, as it was when the window opened.
#[derive(Debug, Clone)]
pub(super) struct ProfileBefore {
    player_name: Option<String>,
    camera_face_battlefield: bool,
    /// The name others saw: the player's own, the Steam account's or the default one.
    worn: String,
}

impl LobbyState {
    /// The name saved in `profiles.json` becomes the player's.
    pub(super) fn use_saved_name(&mut self) {
        let typed = self.profiles.player_name.clone().filter(|name| !is_default_name(name));
        if let Some(name) = typed.or_else(|| self.profiles.steam_name.clone()) {
            self.wear_name(&name);
        }
    }

    pub(crate) fn has_default_name(&self) -> bool {
        is_default_name(&self.player_name)
    }

    /// The player typed this name themselves.
    pub(super) fn has_own_name(&self) -> bool {
        self.profiles.player_name.as_deref().is_some_and(|name| !is_default_name(name))
    }

    /// Go by the linked account's `name`, unless the player picked one. It is not their pick:
    /// it follows the account until they type a name.
    fn use_steam_name(&mut self, name: &str) -> bool {
        let name = clean_name(&sanitize_display_name(name));
        // The names of a match under way stay.
        if name.is_empty() || self.has_own_name() || !self.open {
            return false;
        }
        let new = self.player_name != name;
        if new {
            self.wear_name(&name);
        }
        if self.profiles.steam_name.as_ref() != Some(&name) {
            self.profiles.steam_name = Some(name);
            persist_profiles(self);
        }
        new
    }

    fn wants_profile_setup(&self) -> bool {
        self.has_default_name() && !self.profiles.profile_setup_dismissed
    }

    /// Play as `name` from now on and remember it. `false`, and no change, without a letter.
    pub(super) fn set_player_name(&mut self, name: &str) -> bool {
        let name = clean_name(&sanitize_display_name(name));
        if name.is_empty() {
            return false;
        }
        // Closing the field on the Steam name as it stood picks nothing.
        if !self.has_own_name() && self.profiles.steam_name.as_ref() == Some(&name) {
            return true;
        }
        self.wear_name(&name);
        self.profiles.player_name = Some(name);
        persist_profiles(self);
        true
    }

    /// Put `name` on the player and on their seat. A guest's seat belongs to the host, who
    /// hears the new name when the guest joins the next time.
    pub(super) fn wear_name(&mut self, name: &str) {
        self.player_name = name.to_string();
        if matches!(self.net, NetMode::Client { .. }) {
            return;
        }
        let idx = local_slot_index(self);
        let Some(slot) = self.lobby.slots.get_mut(idx) else { return };
        let SlotController::Human { name: seat_name, .. } = &mut slot.controller else { return };
        *seat_name = name.to_string();
        if let NetMode::Host(host) = &self.net {
            host.update_slot(idx, slot.faction_code.clone(), slot.team, slot.controller.clone());
        }
    }

    fn dismiss_profile_setup(&mut self) {
        self.profiles.profile_setup_dismissed = true;
        persist_profiles(self);
    }

    pub(crate) fn typing_name(&self) -> bool {
        self.text_edit == Some(TextEditTarget::Player)
    }

    /// The name being typed counts as entered.
    pub(crate) fn finish_name(&mut self) {
        if self.typing_name() {
            super::commit_text_edit(self);
        }
    }

    /// The Options window is open: until it saves, the file keeps the name and the camera
    /// facing as they are now.
    pub(crate) fn hold_profile(&mut self) {
        self.profile_before = Some(ProfileBefore {
            player_name: self.profiles.player_name.clone(),
            camera_face_battlefield: self.profiles.camera_face_battlefield,
            worn: self.player_name.clone(),
        });
    }

    /// The name became another one for good while the Options window is open: that is what it
    /// puts back from now on.
    pub(super) fn rebase_profile(&mut self) {
        if let Some(before) = self.profile_before.take() {
            self.profile_before =
                Some(ProfileBefore { player_name: self.profiles.player_name.clone(), worn: self.player_name.clone(), ..before });
        }
    }

    /// What belongs in the file.
    pub(super) fn profile_on_file(&self) -> Cow<'_, UserProfileStore> {
        self.profile_before.as_ref().map_or(Cow::Borrowed(&self.profiles), |before| {
            Cow::Owned(UserProfileStore {
                player_name: before.player_name.clone(),
                camera_face_battlefield: before.camera_face_battlefield,
                ..self.profiles.clone()
            })
        })
    }

    /// The name was changed in the open Options window. The camera facing is an option there.
    pub(crate) fn profile_edited(&self) -> bool {
        self.profile_before.as_ref().is_some_and(|before| before.player_name != self.profiles.player_name)
    }

    /// The Options window saves.
    pub(crate) fn keep_profile(&mut self) {
        let changed = *self.profile_on_file() != self.profiles;
        self.profile_before = None;
        if changed {
            persist_profiles(self);
        }
    }

    /// The Options window puts the name and the camera facing back.
    pub(crate) fn drop_profile_edits(&mut self) {
        if self.typing_name() {
            self.text_edit = None;
            self.text_buffer.clear();
        }
        let edited = self.profile_edited();
        let Some(before) = self.profile_before.take() else { return };
        self.profiles.camera_face_battlefield = before.camera_face_battlefield;
        if edited {
            self.profiles.player_name = before.player_name;
            // The Steam name may have come while the window was open.
            let steam = self.profiles.steam_name.clone().filter(|_| !self.has_own_name());
            self.wear_name(&steam.unwrap_or(before.worn));
        }
    }

    fn type_name(&mut self) {
        self.text_buffer = if self.has_default_name() { String::new() } else { self.player_name.clone() };
        self.text_edit = Some(TextEditTarget::Player);
        // The keys go to one field at a time.
        self.editing_join_addr = false;
        self.ranked.editing_server_addr = false;
    }
}

/// What the community site says about this player's key.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub(crate) struct LinkStatus {
    #[serde(default)]
    pub steam_linked: bool,
    #[serde(default)]
    pub display_name: Option<String>,
    #[serde(default)]
    pub steam_name: Option<String>,
    #[serde(default)]
    pub coh2_imported_rank: Option<u8>,
    /// The key of the account this computer is of; its own, unless it was added to another's.
    #[serde(default)]
    pub account_key: Option<String>,
}

impl LinkStatus {
    /// The name the site has for the player, if somebody chose it.
    fn name(&self) -> Option<&str> {
        [&self.display_name, &self.steam_name].into_iter().flatten().map(|n| n.trim()).find(|n| !is_default_name(n))
    }

    fn line(&self) -> String {
        let rank = self.coh2_imported_rank.map(|rank| format!("  |  CoH2 Rank {rank}")).unwrap_or_default();
        format!("\u{2605} Verified  |  Steam linked{rank}")
    }
}

/// Asks the community site about one key, off the frame loop.
pub(crate) struct LinkWatch {
    url: String,
    next: Instant,
    until: Instant,
    answer: Option<Mutex<Receiver<Option<LinkStatus>>>>,
}

impl LinkWatch {
    /// Ask for `how_long`; zero asks once.
    fn new(origin: &str, pubkey_hex: &str, how_long: Duration) -> Self {
        let now = Instant::now();
        let url = format!("{origin}/api/identity/status?pubkey={pubkey_hex}");
        Self { url, next: now, until: now + how_long, answer: None }
    }

    /// Asks nobody, and keeps others from asking: for the tour.
    pub(super) fn quiet() -> Self {
        let never = Instant::now() + Duration::from_secs(86_400);
        Self { url: String::new(), next: never, until: never, answer: None }
    }

    /// The newest answer, and whether there is more to come.
    fn poll(&mut self, now: Instant) -> (Option<LinkStatus>, bool) {
        if let Some(answer) = self.answer.as_mut().and_then(|a| a.get_mut().ok()) {
            let status = match answer.try_recv() {
                Err(TryRecvError::Empty) => return (None, true),
                Ok(status) => status,
                Err(TryRecvError::Disconnected) => None,
            };
            self.answer = None;
            self.next = now + ASK_EVERY;
            let more = now < self.until && !status.as_ref().is_some_and(|s| s.steam_linked);
            return (status, more);
        }
        if now >= self.next {
            let (tx, rx) = mpsc::channel();
            let url = self.url.clone();
            let ask = move || {
                let text = crate::updater::fetch_text(&url, STATUS_LIMIT);
                let _ = tx.send(text.ok().and_then(|t| serde_json::from_str(&t).ok()));
            };
            if std::thread::Builder::new().name("poz2-link-status".into()).spawn(ask).is_err() {
                return (None, false);
            }
            self.answer = Some(Mutex::new(rx));
        }
        (None, true)
    }
}

/// Where the community site is: `update.json`'s, else the one this build was made for.
pub(crate) fn community_origin() -> Option<String> {
    // Unit tests open no browser and ask no server.
    if cfg!(test) {
        return None;
    }
    crate::updater::find_live_update_json()
        .and_then(|(_, cfg)| cfg.ok())
        .and_then(|cfg| cfg.web_origin())
        .or_else(|| poz2_version::baked_web_origin().map(str::to_string))
}

/// The site has not said yet whether the account is linked, or it is time to ask again.
fn time_to_ask(setup: &ProfileSetup, online: &OnlineState, now: Instant) -> bool {
    online.link_watch.is_none() && setup.ask_again.is_none_or(|at| now >= at)
}

/// Ask the site for the link status for `how_long`.
fn watch_link(online: &mut OnlineState, lobby: &LobbyState, origin: Option<&str>, how_long: Duration) {
    if let Some((origin, key)) = origin.zip(lobby.pubkey_hex()) {
        online.link_watch = Some(LinkWatch::new(origin, &key, how_long));
    }
}

/// Ask the site once what it knows about this player.
pub(super) fn look_up_link(online: &mut OnlineState, lobby: &LobbyState) {
    let origin = online.site.origin();
    watch_link(online, lobby, origin.as_deref(), Duration::ZERO);
}

/// *Link Steam*, wherever it is pressed.
pub(super) fn open_link_page(online: &mut OnlineState, lobby: &LobbyState) {
    let origin = community_origin();
    online.link_note = super::online::link_steam(lobby, origin.as_deref(), crate::bug_report::open_in_browser);
    watch_link(online, lobby, origin.as_deref(), ASK_FOR);
}

/// The site answered.
fn link_answer(online: &mut OnlineState, lobby: &mut LobbyState, status: LinkStatus) {
    if let Some(key) = &status.account_key {
        lobby.learn_account(key);
    }
    if status.steam_linked {
        let news = online.link_status.as_ref().is_none_or(|before| !before.steam_linked);
        if news {
            online.link_note.clear();
            if online.auth_verified() {
                super::online::ask_own_card(online, lobby);
            }
        }
        online.site.ask_own(lobby);
        if let Some(name) = status.name()
            && !lobby.take_account_name(name)
        {
            let typed_nothing = lobby.typing_name() && is_default_name(&lobby.text_buffer);
            if lobby.use_steam_name(name) && typed_nothing {
                lobby.type_name();
            }
        }
    }
    online.link_status = Some(status);
}

/// The Steam link in a line, and whether it stands.
fn link_line(online: &OnlineState, lobby: &LobbyState) -> (String, Color) {
    if let Some(status) = online.link_status.as_ref().filter(|s| s.steam_linked) {
        return (status.line(), GO_EDGE);
    }
    if !online.link_note.is_empty() {
        return (online.link_note.clone(), PAPER);
    }
    if online.link_status.is_some() && !online.auth_verified() {
        return ("Not verified  |  Steam not linked".into(), MUTED);
    }
    online.identity_line(lobby)
}

/// Where a name field stands.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ProfileHost {
    Setup,
    Options,
}

#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ProfileButton {
    Name,
    /// Opens the community site's page: links the account, or once it is linked asks for the
    /// CoH2 rank again.
    LinkSteam,
    /// Save & Continue.
    Save,
    Later,
}

#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ProfileText {
    Name,
    Link,
    /// What is wrong with the name.
    Note,
    /// The caption of [`ProfileButton::LinkSteam`] in Options.
    LinkButton,
}

const LINK_CAPTION: &str = "LINK STEAM ACCOUNT";

#[derive(Component)]
pub(crate) struct ProfileSetupRoot;

/// The popup of the first launch.
#[derive(Resource, Default)]
pub(crate) struct ProfileSetup {
    pub open: bool,
    note: &'static str,
    /// The Profile tab of the Options window was showing last frame.
    options_seen: bool,
    /// When to ask the community site about the Steam account the next time.
    ask_again: Option<Instant>,
}

impl ProfileSetup {
    /// *Later*: close the popup without a name.
    fn put_off(&mut self, lobby: &mut LobbyState) {
        super::escape_stack::cancel_text_edit(lobby);
        lobby.dismiss_profile_setup();
        self.open = false;
    }

    /// Escape: out of the name field, then out of the popup.
    pub(super) fn step_back(&mut self, lobby: &mut LobbyState) {
        if lobby.typing_name() {
            super::escape_stack::cancel_text_edit(lobby);
        } else {
            self.put_off(lobby);
        }
    }
}

/// Open the popup for the tour, or keep it from opening by itself.
pub(crate) fn stage_profile_setup(lobby: &mut LobbyState, setup: &mut ProfileSetup, open: bool) {
    lobby.profiles.profile_setup_dismissed = true;
    setup.open = open;
}

pub(crate) fn spawn_profile_setup(mut commands: Commands) {
    commands.spawn((ProfileSetupRoot, shade(SETUP_Z))).with_children(|root| {
        let node = Node {
            width: Val::Px(660.0),
            max_width: Val::Percent(96.0),
            padding: UiRect::all(Val::Px(crate::gui::OPTIONS_FRAME_PX)),
            ..column(0.0)
        };
        sheet(root, Skin::Window, node, (), |frame| {
            let node = Node { padding: UiRect::axes(Val::Px(22.0), Val::Px(16.0)), ..column(10.0) };
            frame.spawn((Skin::Slate, node, BackgroundColor(Color::NONE))).with_children(|p| {
                let full = Val::Percent(100.0);
                let host = ProfileHost::Setup;
                text(p, "PROFILE SETUP", 30.0, PAPER, None, ());
                hairline(p);
                text(p, "DISPLAY NAME", 17.0, BRASS, None, ());
                text(p, "What other players see in lobbies, matches and on the ladder.", 14.0, PAPER, None, ());
                button(p, (ProfileButton::Name, host), "", (ProfileText::Name, host), full, 46.0, 20.0, ROW_BG, BRASS);
                text(p, "", 14.0, BRASS, None, (ProfileText::Note, host));
                text(p, "STEAM (RECOMMENDED)", 17.0, BRASS, None, ());
                let why = "Imports your CoH2 rank, reserves your name and lets you play on several computers.";
                text(p, why, 14.0, PAPER, None, ());
                button(p, (ProfileButton::LinkSteam, host), LINK_CAPTION, (), full, 46.0, 18.0, ROW_BG, BRASS);
                text(p, "", 14.0, MUTED, None, (ProfileText::Link, host));
                hairline(p);
                p.spawn(Node { justify_content: JustifyContent::FlexEnd, ..row(10.0) }).with_children(|r| {
                    let later = (ProfileButton::Later, host, ThemedButton::Tool);
                    button(r, later, "LATER", (), Val::Px(120.0), 48.0, 17.0, ROW_BG, STEEL_EDGE);
                    let save = (ProfileButton::Save, host, ThemedButton::Cta);
                    button(r, save, "SAVE & CONTINUE", (), Val::Px(260.0), 48.0, 22.0, GO, GO_EDGE);
                });
            });
        });
    });
}

/// The Profile tab of the Options window: the name, the Steam link and what it is worth, and
/// `rows`, the switches that go with them; beside it the player's computers
/// ([`super::devices`]).
pub(crate) fn spawn_options_profile(page: &mut ChildSpawnerCommands<'_>, rows: impl FnOnce(&mut ChildSpawnerCommands<'_>)) {
    let host = ProfileHost::Options;
    let full = Val::Percent(100.0);
    page.spawn(Node {
        flex_direction: FlexDirection::Column,
        flex_grow: 1.0,
        flex_basis: Val::Px(0.0),
        min_width: Val::Px(0.0),
        row_gap: Val::Px(8.0),
        ..default()
    })
    .with_children(|p| {
        text(p, "DISPLAY NAME", 15.0, BRASS, None, ());
        text(p, "What other players see. A match under way keeps the name it started with.", 13.0, PAPER, None, ());
        button(p, (ProfileButton::Name, host), "", (ProfileText::Name, host), full, 44.0, 18.0, ROW_BG, BRASS);
        super::own_tag::spawn_own_tag(p, 17.0);
        p.spawn(Node { height: Val::Px(6.0), ..default() });
        text(p, "STEAM ACCOUNT", 15.0, BRASS, None, ());
        text(p, "Imports your CoH2 rank and reserves your name.", 13.0, PAPER, None, ());
        let caption = (ProfileText::LinkButton, host);
        button(p, (ProfileButton::LinkSteam, host), LINK_CAPTION, caption, full, 44.0, 17.0, ROW_BG, BRASS);
        text(p, "", 13.0, MUTED, None, (ProfileText::Link, host));
        p.spawn(Node { height: Val::Px(6.0), ..default() });
        rows(p);
    });
    super::devices::spawn_devices(page);
}

/// Clicks, the first launch's question and what the community site answers. Typing goes
/// through the lobby's own name fields ([`TextEditTarget`]).
pub(crate) fn drive_profile_setup(
    mut setup: ResMut<ProfileSetup>,
    mut lobby: ResMut<LobbyState>,
    mut online: ResMut<OnlineState>,
    menu: Res<MainMenu>,
    options: Option<Res<OptionsModalState>>,
    clicks: Query<(&ProfileButton, &ProfileHost, &Interaction), Changed<Interaction>>,
) {
    let (lobby, online) = (&mut *lobby, &mut *online);
    if menu.shown && lobby.open && !setup.open && lobby.wants_profile_setup() {
        setup.open = true;
        lobby.type_name();
    }
    let options_open = options.is_some_and(|o| o.open && o.tab == OptionsTab::Profile);
    let now = Instant::now();
    let unlinked = !online.link_status.as_ref().is_some_and(|s| s.steam_linked);
    let looks_it_up = options_open && !setup.options_seen && unlinked && online.link_watch.is_none();
    if looks_it_up || lobby.open && time_to_ask(&setup, online, now) {
        setup.ask_again = Some(now + AGAIN_FAILED);
        look_up_link(online, lobby);
    }
    if !options_open && setup.options_seen && !setup.open && lobby.typing_name() {
        // Closing the window or leaving the tab keeps what was typed.
        super::commit_text_edit(lobby);
    }
    setup.options_seen = options_open;
    for (button, host, _) in clicks.iter().filter(|(.., i)| **i == Interaction::Pressed) {
        match button {
            // A match under way keeps the names it started with.
            ProfileButton::Name if lobby.open && !lobby.typing_name() => lobby.type_name(),
            ProfileButton::Name if *host == ProfileHost::Options && lobby.open => super::commit_text_edit(lobby),
            ProfileButton::Name => {}
            ProfileButton::LinkSteam => open_link_page(online, lobby),
            ProfileButton::Save => {
                if lobby.typing_name() && !lobby.text_buffer.trim().is_empty() {
                    super::commit_text_edit(lobby);
                }
                if lobby.has_default_name() {
                    setup.note = "Type a name first, or choose Later.";
                    lobby.type_name();
                    continue;
                }
                lobby.text_edit = None;
                lobby.dismiss_profile_setup();
                setup.open = false;
            }
            ProfileButton::Later => setup.put_off(lobby),
        }
    }
    if !lobby.text_buffer.is_empty() {
        setup.note = "";
    }
    if let Some(watch) = &mut online.link_watch {
        let (answer, more) = watch.poll(now);
        if !more {
            online.link_watch = None;
        }
        if let Some(status) = answer {
            setup.ask_again = Some(now + if status.steam_linked { AGAIN_LINKED } else { AGAIN_UNLINKED });
            link_answer(online, lobby, status);
        }
    }
}

/// What the popup and the Profile tab of the Options window show.
#[allow(clippy::type_complexity)]
pub(crate) fn sync_profile_ui(
    setup: Res<ProfileSetup>,
    lobby: Res<LobbyState>,
    online: Res<OnlineState>,
    mut roots: Query<&mut Node, With<ProfileSetupRoot>>,
    mut buttons: Query<(&ProfileButton, &Interaction, &mut BackgroundColor, &mut BorderColor)>,
    mut texts: Query<(&ProfileText, &mut Text, &mut TextColor)>,
) {
    for mut node in &mut roots {
        set_display(&mut node, setup.open && lobby.open);
    }
    let typing = lobby.typing_name();
    for (kind, interaction, mut bg, mut edge) in &mut buttons {
        let (fill, border) = match kind {
            ProfileButton::Save => (GO, GO_EDGE),
            ProfileButton::Later => (ROW_BG, STEEL_EDGE),
            ProfileButton::Name => (FIELD_BG, if typing { BRASS } else { BRASS_DIM }),
            ProfileButton::LinkSteam => (ROW_BG, BRASS),
        };
        let (fill, border) = button_hover_style(fill, border, *interaction);
        bg.set_if_neq(BackgroundColor(fill));
        edge.set_if_neq(BorderColor::all(border));
    }
    for (kind, mut label, mut color) in &mut texts {
        let (line, want) = match kind {
            ProfileText::Name if typing => (format!("{}_", lobby.text_buffer), BRASS),
            ProfileText::Name => (lobby.player_name.clone(), BUTTON_TEXT),
            ProfileText::Link => link_line(&online, &lobby),
            ProfileText::Note => (setup.note.to_string(), BRASS),
            ProfileText::LinkButton if online.steam_linked() => ("REFRESH COH2 RANK / RELINK".into(), BUTTON_TEXT),
            ProfileText::LinkButton => (LINK_CAPTION.into(), BUTTON_TEXT),
        };
        set_text(&mut label, line);
        set_color(&mut color, want);
    }
}

#[cfg(test)]
#[path = "profile_setup_tests.rs"]
mod tests;
